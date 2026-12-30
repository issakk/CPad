//! CPUI shell around the embedded Scintilla editor.

use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use cpui::{
    App, Appearance, FileDialog, IconName, Key, Rect, Shortcut, Style, TreeUi, Ui, Window,
};
use lbf_editor::languages::{self, Lang};
use lbf_editor::msg;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_OK, MB_YESNO, MessageBoxW};
use windows::core::PCWSTR;

use crate::command::{Command, Encoding};
use crate::editor::{self, ScintillaEditor};

const LANG_COMMON: &[(&str, &str)] = &[
    ("普通文本", "a.txt"),
    ("C/C++", "a.cpp"),
    ("C#", "a.cs"),
    ("Java", "a.java"),
    ("JavaScript", "a.js"),
    ("TypeScript", "a.ts"),
    ("Go", "a.go"),
    ("Rust", "a.rs"),
    ("Python", "a.py"),
];

const LANG_MARKUP: &[(&str, &str)] = &[
    ("JSON", "a.json"),
    ("Markdown", "a.md"),
    ("HTML", "a.html"),
    ("XML", "a.xml"),
    ("CSS", "a.css"),
];

const LANG_SCRIPT: &[(&str, &str)] = &[
    ("Batch", "a.bat"),
    ("PowerShell", "a.ps1"),
    ("Shell", "a.sh"),
    ("Lua", "a.lua"),
    ("SQL", "a.sql"),
];

const LANG_CONFIG: &[(&str, &str)] = &[
    ("YAML", "a.yaml"),
    ("TOML", "a.toml"),
    ("INI", "a.ini"),
    ("Makefile", "Makefile"),
    ("CMake", "a.cmake"),
    ("Diff", "a.diff"),
];

/// Files larger than this are refused instead of being loaded into memory.
const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

type DirListing = Result<Vec<Entry>, String>;

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
}

struct Doc {
    id: usize,
    doc: isize,
    path: Option<PathBuf>,
    /// Number shown for unsaved documents ("未命名 1", "未命名 2", ...).
    untitled_no: usize,
    encoding: Encoding,
    saved_encoding: Encoding,
    /// A synthetic file name (e.g. "a.json") when the language was chosen manually.
    lang_override: Option<&'static str>,
    modified: bool,
    /// Selection anchor and caret remembered for this tab; Scintilla clears them
    /// when switching documents.
    sel_anchor: usize,
    sel_caret: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindMode {
    Find,
    Replace,
    Goto,
}

struct FindBar {
    mode: Option<FindMode>,
    query: String,
    goto_input: String,
    replacement: String,
    match_case: bool,
    whole_word: bool,
    regex: bool,
    status: String,
    status_error: bool,
    focus_requested: bool,
}

impl Default for FindBar {
    fn default() -> Self {
        Self {
            mode: None,
            query: String::new(),
            goto_input: String::new(),
            replacement: String::new(),
            match_case: false,
            whole_word: false,
            regex: false,
            status: String::new(),
            status_error: false,
            focus_requested: false,
        }
    }
}

pub struct CpadApp {
    editor: Option<ScintillaEditor>,
    window: Option<HWND>,
    docs: Vec<Doc>,
    active_id: usize,
    next_doc_id: usize,
    next_untitled: usize,
    root: PathBuf,
    expanded: BTreeSet<PathBuf>,
    cache: HashMap<PathBuf, Rc<DirListing>>,
    sidebar_selected: Option<PathBuf>,
    sidebar_visible: bool,
    toolbar_visible: bool,
    sidebar_width: f32,
    line: usize,
    column: usize,
    line_count: usize,
    eol: &'static str,
    selection_chars: usize,
    overwrite: bool,
    find: FindBar,
    wrap: bool,
    whitespace: bool,
    view_eol: bool,
    line_numbers: bool,
    fullscreen: bool,
    always_on_top: bool,
    appearance: Appearance,
    menu_open: bool,
    error: Option<String>,
    focus_pending: bool,
    ui_focus_pending: bool,
    last_window_size: Option<(f32, f32)>,
    save_all_pending: bool,
    save_all_restore: Option<usize>,
}

impl Default for CpadApp {
    fn default() -> Self {
        let root = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            editor: None,
            window: None,
            docs: Vec::new(),
            active_id: 0,
            next_doc_id: 1,
            next_untitled: 1,
            root,
            expanded: BTreeSet::new(),
            cache: HashMap::new(),
            sidebar_selected: None,
            sidebar_visible: true,
            toolbar_visible: true,
            sidebar_width: 260.0,
            line: 0,
            column: 0,
            line_count: 1,
            eol: "Windows (CR LF)",
            selection_chars: 0,
            overwrite: false,
            find: FindBar::default(),
            wrap: false,
            whitespace: false,
            view_eol: false,
            line_numbers: true,
            fullscreen: false,
            always_on_top: false,
            appearance: Appearance::System,
            menu_open: false,
            error: None,
            focus_pending: true,
            ui_focus_pending: false,
            last_window_size: None,
            save_all_pending: false,
            save_all_restore: None,
        }
    }
}

impl CpadApp {
    fn active_index(&self) -> Option<usize> {
        self.docs.iter().position(|doc| doc.id == self.active_id)
    }

    fn lang_for_doc(doc: &Doc) -> &'static Lang {
        if let Some(fake) = doc.lang_override {
            languages::for_path(Path::new(fake))
        } else if let Some(path) = &doc.path {
            languages::for_path(path)
        } else {
            &languages::PLAIN
        }
    }

    fn current_lang(&self) -> &'static Lang {
        self.active_index()
            .map(|idx| Self::lang_for_doc(&self.docs[idx]))
            .unwrap_or(&languages::PLAIN)
    }

    fn active_path(&self) -> Option<PathBuf> {
        self.active_index()
            .and_then(|idx| self.docs[idx].path.clone())
    }

    fn doc_name(doc: &Doc) -> String {
        if let Some(path) = &doc.path {
            if let Some(name) = path.file_name() {
                return name.to_string_lossy().into_owned();
            }
        }
        if doc.untitled_no > 0 {
            format!("未命名 {}", doc.untitled_no)
        } else {
            "未命名".to_string()
        }
    }

    fn display_title(&self) -> String {
        let doc = self.active_index().map(|idx| &self.docs[idx]);
        let name = doc.map(Self::doc_name).unwrap_or_else(|| "未命名".to_string());
        let mark = if doc.is_some_and(|doc| doc.modified) { "*" } else { "" };
        format!("{mark}{name} - CPad")
    }

    fn ensure_editor(&mut self, ui: &mut Ui<'_>) {
        if self.editor.is_some() || self.error.is_some() {
            return;
        }
        let Ok(handle) = ui.window_handle() else {
            return;
        };
        // The crate only builds on Windows, so the raw handle is always Win32.
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(win32.hwnd.get() as *mut c_void);
        self.window = Some(hwnd);
        match ScintillaEditor::create(hwnd) {
            Some(editor) => {
                self.editor = Some(editor);
                self.next_doc_id = 1;
                self.next_untitled = 1;
                if self
                    .add_new_document(ui, None, "", Encoding::Utf8, &languages::PLAIN)
                    .is_none()
                {
                    self.editor = None;
                    self.error = Some("无法初始化 Scintilla 编辑器。".to_string());
                    return;
                }
                self.focus_pending = true;
            }
            None => {
                self.error = Some("无法初始化 Scintilla 编辑器。".to_string());
            }
        }
    }

    /// Creates a fresh Scintilla document, styles it and registers it as the active tab.
    fn add_new_document(
        &mut self,
        ui: &mut Ui<'_>,
        path: Option<PathBuf>,
        text: &str,
        encoding: Encoding,
        lang: &'static Lang,
    ) -> Option<usize> {
        let dark = ui.theme().is_dark();
        let scale = ui.scale_factor();
        let editor = self.editor.as_mut()?;
        let doc = editor.new_document();
        editor.load_text(text);
        editor.force_style(lang, dark, scale);
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        let untitled_no = if path.is_none() {
            let number = self.next_untitled;
            self.next_untitled += 1;
            number
        } else {
            0
        };
        self.docs.push(Doc {
            id,
            doc,
            path,
            untitled_no,
            encoding,
            saved_encoding: encoding,
            lang_override: None,
            modified: false,
            sel_anchor: 0,
            sel_caret: 0,
        });
        self.active_id = id;
        Some(id)
    }

    fn sync_active(&mut self) {
        if let Some(editor) = self.editor.as_ref() {
            editor.fit_scroll_width();
            editor.fit_line_number_width();
        }
        let stats = self.editor.as_ref().map(|editor| {
            let modified = editor.is_modified();
            let (line, column) = editor.line_col();
            let line_count = editor.line_count();
            let eol = editor.eol_name();
            let overwrite = editor.overwrite();
            let (sel_anchor, sel_caret) = editor.selection_anchor_caret();
            let (start, end) = if sel_anchor <= sel_caret {
                (sel_anchor, sel_caret)
            } else {
                (sel_caret, sel_anchor)
            };
            let selection_chars = if start != end {
                editor.selection_char_count(start, end)
            } else {
                0
            };
            (
                modified,
                line,
                column,
                line_count,
                eol,
                overwrite,
                selection_chars,
                sel_anchor,
                sel_caret,
            )
        });
        if let Some((
            modified,
            line,
            column,
            line_count,
            eol,
            overwrite,
            selection_chars,
            sel_anchor,
            sel_caret,
        )) = stats
        {
            if let Some(idx) = self.active_index() {
                let encoding_dirty = self.docs[idx].encoding != self.docs[idx].saved_encoding;
                let doc = &mut self.docs[idx];
                doc.modified = modified || encoding_dirty;
                doc.sel_anchor = sel_anchor;
                doc.sel_caret = sel_caret;
            }
            self.line = line;
            self.column = column;
            self.line_count = line_count;
            self.eol = eol;
            self.overwrite = overwrite;
            self.selection_chars = selection_chars;
        }
    }

    fn expand_to(&mut self, path: &Path) {
        let mut current = path.parent().map(Path::to_path_buf);
        while let Some(dir) = current {
            if dir == self.root || !dir.starts_with(&self.root) {
                break;
            }
            self.expanded.insert(dir.clone());
            current = dir.parent().map(Path::to_path_buf);
        }
    }

    fn sync_sidebar_to_active(&mut self) {
        if let Some(idx) = self.active_index() {
            if let Some(path) = self.docs[idx].path.clone() {
                if path.starts_with(&self.root) {
                    self.expand_to(&path);
                    self.sidebar_selected = Some(path);
                }
            } else {
                self.sidebar_selected = None;
            }
        }
    }

    fn activate_active(&mut self, ui: &mut Ui<'_>) {
        let Some(idx) = self.active_index() else {
            return;
        };
        let doc_ptr = self.docs[idx].doc;
        let lang = Self::lang_for_doc(&self.docs[idx]);
        let sel_anchor = self.docs[idx].sel_anchor;
        let sel_caret = self.docs[idx].sel_caret;
        let dark = ui.theme().is_dark();
        let scale = ui.scale_factor();
        if let Some(editor) = self.editor.as_mut() {
            editor.use_document(doc_ptr);
            editor.force_style(lang, dark, scale);
            // Scintilla clears the selection on SCI_SETDOCPOINTER; restore this tab's caret.
            editor.restore_selection(sel_anchor, sel_caret);
        }
    }

    fn new_document(&mut self, ui: &mut Ui<'_>) {
        self.sync_active();
        if self
            .add_new_document(ui, None, "", Encoding::Utf8, &languages::PLAIN)
            .is_none()
        {
            return;
        }
        self.sidebar_selected = None;
        self.focus_pending = true;
    }

    fn ask_open(&mut self, ui: &mut Ui<'_>) {
        let mut dialog = FileDialog::open_file().title("打开文件");
        if self.root.is_dir() {
            dialog = dialog.directory(self.root.clone());
        }
        ui.show_file_dialog("open_file", dialog);
    }

    fn open_path(&mut self, path: &Path, ui: &mut Ui<'_>) {
        self.sync_active();
        if let Some(idx) = self.docs.iter().position(|doc| {
            doc.path
                .as_deref()
                .is_some_and(|open| same_path(open, path))
        }) {
            self.active_id = self.docs[idx].id;
            self.activate_active(ui);
            self.sync_sidebar_to_active();
            self.focus_pending = true;
            ui.request_repaint();
            return;
        }
        let (text, encoding) = match read_text_file(path) {
            Ok(loaded) => loaded,
            Err(error) => {
                self.show_error(&format!("无法打开文件：\n{}\n\n{}", path.display(), error));
                return;
            }
        };
        let lang = languages::for_path(path);
        let dark = ui.theme().is_dark();
        let scale = ui.scale_factor();
        let reuse = self
            .active_index()
            .is_some_and(|idx| self.docs[idx].path.is_none() && !self.docs[idx].modified);
        if reuse {
            if let Some(editor) = self.editor.as_mut() {
                editor.load_text(&text);
                editor.force_style(lang, dark, scale);
            }
            if let Some(idx) = self.active_index() {
                let doc = &mut self.docs[idx];
                doc.path = Some(path.to_path_buf());
                doc.encoding = encoding;
                doc.saved_encoding = encoding;
                doc.lang_override = None;
                doc.modified = false;
                doc.sel_anchor = 0;
                doc.sel_caret = 0;
            }
        } else if self
            .add_new_document(ui, Some(path.to_path_buf()), &text, encoding, lang)
            .is_none()
        {
            return;
        }
        self.note_saved_path(path);
        self.focus_pending = true;
        ui.request_repaint();
    }

    /// Expands the sidebar to show `path` and refreshes its cached listing.
    fn note_saved_path(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            if !path.starts_with(&self.root) {
                self.root = parent.to_path_buf();
                self.expanded.clear();
                self.cache.clear();
            } else {
                self.expand_to(path);
            }
            self.cache.remove(parent);
        }
        self.sidebar_selected = Some(path.to_path_buf());
    }

    fn ask_save_as(&mut self, ui: &mut Ui<'_>) {
        let (default_name, directory) = match self.active_index() {
            Some(idx) => {
                let path = self.docs[idx].path.as_ref();
                (
                    path.and_then(|path| path.file_name())
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "untitled.txt".to_string()),
                    path.and_then(|path| path.parent())
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| self.root.clone()),
                )
            }
            None => ("untitled.txt".to_string(), self.root.clone()),
        };
        let dialog = FileDialog::save_file()
            .title("另存为")
            .file_name(default_name)
            .directory(directory);
        ui.show_file_dialog("save_file", dialog);
    }

    fn save(&mut self, ui: &mut Ui<'_>) {
        if let Some(path) = self.active_path() {
            self.save_to_path(&path, ui);
        } else {
            self.ask_save_as(ui);
        }
    }

    /// Saves the active document to `path`. Returns whether the write succeeded.
    fn save_to_path(&mut self, path: &Path, ui: &mut Ui<'_>) -> bool {
        let Some(idx) = self.active_index() else {
            return false;
        };
        let encoding = self.docs[idx].encoding;
        let text = match self.editor.as_ref() {
            Some(editor) => editor.text(),
            None => return false,
        };
        match write_atomic(path, &encoding.encode(&text)) {
            Ok(()) => {
                if let Some(editor) = self.editor.as_ref() {
                    editor.set_savepoint();
                }
                if let Some(idx) = self.docs.iter().position(|doc| doc.id == self.active_id) {
                    let doc = &mut self.docs[idx];
                    doc.path = Some(path.to_path_buf());
                    doc.saved_encoding = encoding;
                    doc.modified = false;
                }
                self.focus_pending = true;
                self.note_saved_path(path);
                ui.request_repaint();
                true
            }
            Err(error) => {
                self.show_error(&format!("无法保存文件：\n{}\n\n{}", path.display(), error));
                false
            }
        }
    }

    fn save_all(&mut self, ui: &mut Ui<'_>) {
        self.sync_active();
        self.save_all_restore = Some(self.active_id);
        self.save_all_pending = true;
        let pending: Vec<(usize, PathBuf)> = self
            .docs
            .iter()
            .filter(|doc| doc.modified)
            .filter_map(|doc| doc.path.clone().map(|path| (doc.id, path)))
            .collect();
        for (id, path) in pending {
            if !self.docs.iter().any(|doc| doc.id == id) {
                continue;
            }
            self.active_id = id;
            self.activate_active(ui);
            self.save_to_path(&path, ui);
        }
        self.continue_save_all(ui);
        ui.request_repaint();
    }

    /// Asks for a path for the next modified untitled document, or finishes the batch.
    fn continue_save_all(&mut self, ui: &mut Ui<'_>) {
        let next_untitled = self
            .docs
            .iter()
            .find(|doc| doc.modified && doc.path.is_none())
            .map(|doc| doc.id);
        if let Some(id) = next_untitled {
            self.active_id = id;
            self.activate_active(ui);
            self.ask_save_as(ui);
        } else {
            self.finish_save_all(ui);
        }
    }

    /// Ends a Save All batch, restoring the tab that was active before it started.
    fn finish_save_all(&mut self, ui: &mut Ui<'_>) {
        self.save_all_pending = false;
        if let Some(original) = self.save_all_restore.take() {
            if self.docs.iter().any(|doc| doc.id == original) {
                self.active_id = original;
                self.activate_active(ui);
                self.sync_sidebar_to_active();
                self.focus_pending = true;
            }
        }
    }

    fn reload(&mut self, ui: &mut Ui<'_>) {
        self.sync_active();
        let Some(idx) = self.active_index() else {
            return;
        };
        let Some(path) = self.docs[idx].path.clone() else {
            return;
        };
        if self.docs[idx].modified && !self.confirm_discard_name(&Self::doc_name(&self.docs[idx])) {
            return;
        }
        match read_text_file(&path) {
            Ok((text, encoding)) => {
                let lang = Self::lang_for_doc(&self.docs[idx]);
                let dark = ui.theme().is_dark();
                let scale = ui.scale_factor();
                if let Some(editor) = self.editor.as_mut() {
                    editor.load_text(&text);
                    editor.force_style(lang, dark, scale);
                }
                if let Some(idx) = self.docs.iter().position(|doc| doc.id == self.active_id) {
                    let doc = &mut self.docs[idx];
                    doc.encoding = encoding;
                    doc.saved_encoding = encoding;
                    doc.modified = false;
                    doc.sel_anchor = 0;
                    doc.sel_caret = 0;
                }
                self.focus_pending = true;
                ui.request_repaint();
            }
            Err(error) => {
                self.show_error(&format!("无法重新载入文件：\n{}\n\n{}", path.display(), error));
            }
        }
    }

    fn confirm_discard_name(&self, name: &str) -> bool {
        let text = wide(&format!("“{name}”有未保存的修改，确定要放弃吗？"));
        let caption = wide("CPad");
        let result = unsafe {
            MessageBoxW(
                self.window,
                PCWSTR(text.as_ptr()),
                PCWSTR(caption.as_ptr()),
                MB_YESNO,
            )
        };
        result.0 == IDYES.0
    }

    fn confirm_close_all(&mut self) -> bool {
        self.sync_active();
        let dirty: Vec<String> = self
            .docs
            .iter()
            .filter(|doc| doc.modified)
            .map(Self::doc_name)
            .collect();
        for name in dirty {
            if !self.confirm_discard_name(&name) {
                return false;
            }
        }
        true
    }

    fn show_error(&self, message: &str) {
        let text = wide(message);
        let caption = wide("CPad");
        unsafe {
            MessageBoxW(
                self.window,
                PCWSTR(text.as_ptr()),
                PCWSTR(caption.as_ptr()),
                MB_OK,
            );
        }
    }

    fn close_tab(&mut self, id: usize, ui: &mut Ui<'_>) {
        self.sync_active();
        let Some(idx) = self.docs.iter().position(|doc| doc.id == id) else {
            return;
        };
        if self.docs[idx].modified && !self.confirm_discard_name(&Self::doc_name(&self.docs[idx])) {
            return;
        }
        let closing_active = self.active_id == id;
        if closing_active {
            if self.docs.len() == 1 {
                if self
                    .add_new_document(ui, None, "", Encoding::Utf8, &languages::PLAIN)
                    .is_none()
                {
                    return;
                }
            } else {
                let neighbor = if idx + 1 < self.docs.len() {
                    self.docs[idx + 1].id
                } else {
                    self.docs[idx - 1].id
                };
                self.active_id = neighbor;
                self.activate_active(ui);
            }
        }
        if let Some(pos) = self.docs.iter().position(|doc| doc.id == id) {
            let removed = self.docs.remove(pos);
            if let Some(editor) = self.editor.as_ref() {
                editor.release_document(removed.doc);
            }
        }
        if closing_active {
            self.sync_sidebar_to_active();
        }
        self.focus_pending = true;
        ui.request_repaint();
    }

    fn close_all(&mut self, ui: &mut Ui<'_>) {
        let ids: Vec<usize> = self.docs.iter().map(|doc| doc.id).collect();
        for id in ids {
            if !self.docs.iter().any(|doc| doc.id == id) {
                continue;
            }
            self.close_tab(id, ui);
            if self.docs.iter().any(|doc| doc.id == id) {
                break;
            }
        }
    }

    fn switch_tab(&mut self, delta: isize, ui: &mut Ui<'_>) {
        self.sync_active();
        if self.docs.len() <= 1 {
            return;
        }
        let Some(idx) = self.active_index() else {
            return;
        };
        let len = self.docs.len() as isize;
        let next = (idx as isize + delta).rem_euclid(len) as usize;
        self.active_id = self.docs[next].id;
        self.activate_active(ui);
        self.sync_sidebar_to_active();
        self.focus_pending = true;
    }

    fn set_find_status(&mut self, text: impl Into<String>, error: bool) {
        self.find.status = text.into();
        self.find.status_error = error;
    }

    fn clear_find_status(&mut self) {
        self.find.status.clear();
        self.find.status_error = false;
    }

    fn open_find(&mut self, mode: FindMode) {
        if matches!(mode, FindMode::Find | FindMode::Replace) {
            let selected = self.editor.as_ref().and_then(|editor| {
                let (start, end) = editor.selection();
                if start == end {
                    return None;
                }
                let text = editor.selected_text();
                if text.chars().count() <= 200 && !text.contains(['\r', '\n']) {
                    Some(text)
                } else {
                    None
                }
            });
            if let Some(text) = selected {
                self.find.query = text;
            }
        }
        self.find.mode = Some(mode);
        self.clear_find_status();
        self.find.focus_requested = true;
        if mode == FindMode::Goto {
            self.find.goto_input.clear();
        }
        self.focus_pending = false;
        self.ui_focus_pending = true;
    }

    fn search_flags(&self) -> usize {
        let mut flags = 0;
        if self.find.match_case {
            flags |= msg::SCFIND_MATCHCASE;
        }
        if self.find.whole_word {
            flags |= msg::SCFIND_WHOLEWORD;
        }
        if self.find.regex {
            flags |= msg::SCFIND_REGEXP | msg::SCFIND_CXX11REGEX;
        }
        flags
    }

    fn find_step(&mut self, forward: bool) -> bool {
        let query = self.find.query.clone();
        if query.is_empty() {
            let mode = match self.find.mode {
                Some(FindMode::Replace) => FindMode::Replace,
                Some(FindMode::Goto) => FindMode::Goto,
                _ => FindMode::Find,
            };
            self.open_find(mode);
            return false;
        }
        if query.contains('\0') {
            self.set_find_status("查找内容不能包含空字符", true);
            return false;
        }
        let flags = self.search_flags();
        let result = {
            let Some(editor) = self.editor.as_ref() else {
                return false;
            };
            let len = editor.text_length();
            let (sel_start, sel_end) = editor.selection();
            if forward {
                let from = sel_end.min(len);
                editor
                    .find_match(&query, flags, from, len)
                    .or_else(|| {
                        if from > 0 {
                            editor.find_match(&query, flags, 0, from)
                        } else {
                            None
                        }
                    })
            } else {
                let last_in = |start_range: usize, end_range: usize| -> Option<(usize, usize)> {
                    let mut pos = start_range;
                    let mut last = None;
                    while pos <= end_range {
                        let Some((start, end)) = editor.find_match(&query, flags, pos, end_range)
                        else {
                            break;
                        };
                        last = Some((start, end));
                        let next = if end > start { end } else { start + 1 };
                        if next <= pos {
                            break;
                        }
                        pos = next;
                    }
                    last
                };
                let limit = sel_start.min(len);
                last_in(0, limit).or_else(|| last_in(limit, len))
            }
        };
        if let Some((start, end)) = result {
            if let Some(editor) = self.editor.as_ref() {
                editor.select_range(start, end);
            }
            self.clear_find_status();
            true
        } else {
            if self.find.mode.is_some() {
                self.set_find_status("未找到匹配项", true);
            } else {
                self.show_error(&format!("找不到“{query}”"));
            }
            false
        }
    }

    fn replace_one(&mut self) {
        if self.find.query.is_empty() {
            self.set_find_status("请输入查找内容", true);
            return;
        }
        if self.find.query.contains('\0') || self.find.replacement.contains('\0') {
            self.set_find_status("查找或替换内容不能包含空字符", true);
            return;
        }
        let query = self.find.query.clone();
        let replacement = self.find.replacement.clone();
        let regex = self.find.regex;
        let flags = self.search_flags();
        let current_matches = {
            let Some(editor) = self.editor.as_ref() else {
                return;
            };
            let (start, end) = editor.selection();
            if start == end {
                false
            } else if regex {
                editor.find_match(&query, flags, start, end) == Some((start, end))
            } else {
                let selected = editor.selected_text();
                if self.find.match_case {
                    selected == query
                } else {
                    selected.to_lowercase() == query.to_lowercase()
                }
            }
        };
        if !current_matches && !self.find_step(true) {
            return;
        }
        let replaced = if let Some(editor) = self.editor.as_ref() {
            let (start, end) = editor.selection();
            editor.set_target(start, end);
            if editor.replace_target(&replacement, regex).is_some() {
                let end = editor.target_end();
                editor.select_range(end, end);
                true
            } else {
                false
            }
        } else {
            false
        };
        if !replaced {
            self.set_find_status("替换失败", true);
            return;
        }
        let more = self.find_step(true);
        if more {
            self.set_find_status("已替换 1 处", false);
        } else {
            self.set_find_status("已替换 1 处，已到末尾", false);
        }
    }

    fn replace_all(&mut self) {
        if self.find.query.is_empty() {
            self.set_find_status("请输入查找内容", true);
            return;
        }
        if self.find.query.contains('\0') || self.find.replacement.contains('\0') {
            self.set_find_status("查找或替换内容不能包含空字符", true);
            return;
        }
        let query = self.find.query.clone();
        let replacement = self.find.replacement.clone();
        let flags = self.search_flags();
        let regex = self.find.regex;
        let mut count = 0usize;
        let mut pos = 0usize;
        if let Some(editor) = self.editor.as_ref() {
            loop {
                let len = editor.text_length();
                let Some((start, end)) = editor.find_match(&query, flags, pos, len) else {
                    break;
                };
                editor.set_target(start, end);
                if editor.replace_target(&replacement, regex).is_none() {
                    break;
                }
                count += 1;
                let new_end = editor.target_end();
                if start == end {
                    pos = new_end + 1;
                } else {
                    pos = new_end;
                }
                if count > 1_000_000 || pos > editor.text_length() {
                    break;
                }
            }
        }
        if count > 0 {
            self.set_find_status(format!("已替换 {count} 处"), false);
        } else {
            self.set_find_status("未找到匹配项", true);
        }
    }

    fn run_command(&mut self, command: Command, ui: &mut Ui<'_>) {
        match command {
            Command::New => self.new_document(ui),
            Command::OpenFile => self.ask_open(ui),
            Command::OpenPath(path) => self.open_path(&path, ui),
            Command::OpenFolderDialog => {
                let dialog = FileDialog::open_folder()
                    .title("打开文件夹")
                    .directory(self.root.clone());
                ui.show_file_dialog("open_folder", dialog);
            }
            Command::Reload => self.reload(ui),
            Command::Save => self.save(ui),
            Command::SaveAs => self.ask_save_as(ui),
            Command::SaveAll => self.save_all(ui),
            Command::CloseTab => {
                let id = self.active_id;
                self.close_tab(id, ui);
            }
            Command::CloseTabId(id) => self.close_tab(id, ui),
            Command::CloseAll => self.close_all(ui),
            Command::Exit => {
                if self.confirm_close_all() {
                    ui.quit();
                }
            }
            Command::OpenContainingFolder => {
                if let Some(path) = self.active_path() {
                    let folder = path
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| path.clone());
                    let explorer = std::env::var_os("SystemRoot")
                        .map(|root| PathBuf::from(root).join("explorer.exe"))
                        .filter(|exe| exe.is_file())
                        .unwrap_or_else(|| PathBuf::from("explorer.exe"));
                    if let Err(error) =
                        std::process::Command::new(&explorer).arg(&folder).spawn()
                    {
                        self.show_error(&format!(
                            "无法打开文件夹：\n{}\n\n{}",
                            folder.display(),
                            error
                        ));
                    }
                }
                self.focus_pending = true;
            }
            Command::Undo => self.editor_cmd(ScintillaEditor::undo),
            Command::Redo => self.editor_cmd(ScintillaEditor::redo),
            Command::Cut => self.editor_cmd(ScintillaEditor::cut),
            Command::Copy => self.editor_cmd(ScintillaEditor::copy),
            Command::Paste => self.editor_cmd(ScintillaEditor::paste),
            Command::Delete => self.editor_cmd(ScintillaEditor::clear),
            Command::SelectAll => self.editor_cmd(ScintillaEditor::select_all),
            Command::DuplicateLine => self.editor_cmd(ScintillaEditor::duplicate_line),
            Command::DeleteLine => self.editor_cmd(ScintillaEditor::delete_line),
            Command::MoveLineUp => self.editor_cmd(ScintillaEditor::move_lines_up),
            Command::MoveLineDown => self.editor_cmd(ScintillaEditor::move_lines_down),
            Command::TransposeLine => self.editor_cmd(ScintillaEditor::transpose_line),
            Command::UpperCase => self.editor_cmd(ScintillaEditor::uppercase),
            Command::LowerCase => self.editor_cmd(ScintillaEditor::lowercase),
            Command::Indent => self.editor_cmd(ScintillaEditor::indent),
            Command::Outdent => self.editor_cmd(ScintillaEditor::outdent),
            Command::Find => self.open_find(FindMode::Find),
            Command::FindNext => {
                self.find_step(true);
            }
            Command::FindPrev => {
                self.find_step(false);
            }
            Command::Replace => self.open_find(FindMode::Replace),
            Command::ReplaceOne => self.replace_one(),
            Command::ReplaceAll => self.replace_all(),
            Command::GotoLine => self.open_find(FindMode::Goto),
            Command::GotoLineSubmit => {
                let input = self.find.goto_input.trim().to_string();
                match input.parse::<usize>() {
                    Ok(number) if number >= 1 => {
                        let count = self
                            .editor
                            .as_ref()
                            .map(|editor| editor.line_count())
                            .unwrap_or(0);
                        if number > count {
                            self.set_find_status("行号超出范围", true);
                        } else {
                            if let Some(editor) = self.editor.as_ref() {
                                editor.goto_line(number - 1);
                            }
                            self.find.mode = None;
                            self.clear_find_status();
                            self.focus_pending = true;
                        }
                    }
                    _ => {
                        self.set_find_status("无效的行号", true);
                    }
                }
            }
            Command::CloseFindBar => {
                self.find.mode = None;
                self.clear_find_status();
                self.ui_focus_pending = false;
                self.focus_pending = true;
            }
            Command::ZoomIn => self.editor_cmd(ScintillaEditor::zoom_in),
            Command::ZoomOut => self.editor_cmd(ScintillaEditor::zoom_out),
            Command::ZoomReset => self.editor_cmd(ScintillaEditor::zoom_reset),
            Command::ToggleWrap => {
                self.wrap = !self.wrap;
                let wrap = self.wrap;
                if let Some(editor) = self.editor.as_mut() {
                    editor.set_wrap(wrap);
                }
                self.focus_pending = true;
            }
            Command::ToggleWhitespace => {
                self.whitespace = !self.whitespace;
                let show = self.whitespace;
                if let Some(editor) = self.editor.as_mut() {
                    editor.set_whitespace(show);
                }
                self.focus_pending = true;
            }
            Command::ToggleEol => {
                self.view_eol = !self.view_eol;
                let show = self.view_eol;
                if let Some(editor) = self.editor.as_mut() {
                    editor.set_view_eol(show);
                }
                self.focus_pending = true;
            }
            Command::ToggleLineNumbers => {
                self.line_numbers = !self.line_numbers;
                let show = self.line_numbers;
                if let Some(editor) = self.editor.as_mut() {
                    editor.set_line_numbers(show);
                }
                self.focus_pending = true;
            }
            Command::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                self.focus_pending = true;
            }
            Command::ToggleToolbar => {
                self.toolbar_visible = !self.toolbar_visible;
                self.focus_pending = true;
            }
            Command::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                let fullscreen = self.fullscreen;
                ui.set_fullscreen(fullscreen);
                self.focus_pending = true;
            }
            Command::ToggleAlwaysOnTop => {
                self.always_on_top = !self.always_on_top;
                let on_top = self.always_on_top;
                ui.set_always_on_top(on_top);
                self.focus_pending = true;
            }
            Command::SetEncoding(encoding) => {
                if let Some(idx) = self.active_index() {
                    self.docs[idx].encoding = encoding;
                }
                self.focus_pending = true;
            }
            Command::SetLanguage(fake) => {
                if let Some(idx) = self.active_index() {
                    self.docs[idx].lang_override = Some(fake);
                    let lang = languages::for_path(Path::new(fake));
                    let dark = ui.theme().is_dark();
                    let scale = ui.scale_factor();
                    if let Some(editor) = self.editor.as_mut() {
                        editor.force_style(lang, dark, scale);
                    }
                }
                self.focus_pending = true;
            }
            Command::SetAppearance(appearance) => {
                self.appearance = appearance;
                ui.set_appearance(appearance);
                self.focus_pending = true;
            }
            Command::NextTab => self.switch_tab(1, ui),
            Command::PrevTab => self.switch_tab(-1, ui),
            Command::About => {
                self.show_error("CPad 0.1.0\n\n使用 CPUI 外壳嵌入 Scintilla 的 Windows 文本编辑器。");
                self.focus_pending = true;
            }
            Command::Shortcuts => {
                self.show_error(&shortcuts_help());
                self.focus_pending = true;
            }
        }
        ui.request_repaint();
    }

    fn editor_cmd(&mut self, f: fn(&ScintillaEditor)) {
        if let Some(editor) = self.editor.as_ref() {
            f(editor);
        }
        self.focus_pending = true;
    }

    fn handle_editor_commands(&mut self, ui: &mut Ui<'_>) {
        let commands = editor::take_commands();
        for command in commands {
            self.run_command(command, ui);
        }
    }

    fn handle_dialogs(&mut self, ui: &mut Ui<'_>) {
        for key in ["open_file", "save_file", "open_folder"] {
            if ui.file_dialog_outcome(key).is_some() {
                self.focus_pending = true;
            }
        }
        if let Some(path) = ui
            .file_dialog_result("open_file")
            .and_then(|paths| paths.first().cloned())
        {
            self.open_path(&path, ui);
            ui.request_repaint();
        }
        if let Some(path) = ui
            .file_dialog_result("save_file")
            .and_then(|paths| paths.first().cloned())
        {
            let saved = self.save_to_path(&path, ui);
            if self.save_all_pending {
                if saved {
                    self.continue_save_all(ui);
                } else {
                    self.finish_save_all(ui);
                }
            }
        } else if self.save_all_pending && ui.file_dialog_outcome("save_file").is_some() {
            // The Save As dialog closed without a path (cancelled or unavailable).
            self.finish_save_all(ui);
        }
        if let Some(path) = ui
            .file_dialog_result("open_folder")
            .and_then(|paths| paths.first().cloned())
        {
            if path.is_dir() {
                self.root = path;
                self.expanded.clear();
                self.cache.clear();
                self.sidebar_selected = None;
                ui.request_repaint();
            } else {
                self.show_error(&format!(
                    "无法打开文件夹：\n{}\n\n不是有效的文件夹。",
                    path.display()
                ));
            }
        }
    }

    fn menus(
        &self,
        ui: &mut Ui<'_>,
        commands: &mut Vec<Command>,
        menu_open: &mut bool,
    ) {
        let has_path = self.active_path().is_some();
        let encoding = self
            .active_index()
            .map(|idx| self.docs[idx].encoding)
            .unwrap_or(Encoding::Utf8);
        let lang_name = self.current_lang().name;
        let lang_key = self.active_index().and_then(|idx| self.docs[idx].lang_override);
        let multi_tab = self.docs.len() > 1;

        ui.menu_bar().children(|ui| {
            let _ = ui.menu("文件").children(|ui| {
                *menu_open = true;
                menu_cmd(ui, "新建", Some(Shortcut::command('n')), Command::New, commands);
                menu_cmd(ui, "打开...", Some(Shortcut::command('o')), Command::OpenFile, commands);
                menu_cmd_enabled(
                    ui,
                    "重新载入",
                    Some(Shortcut::command('r')),
                    has_path,
                    Command::Reload,
                    commands,
                );
                menu_cmd_enabled(
                    ui,
                    "打开所在文件夹",
                    None,
                    has_path,
                    Command::OpenContainingFolder,
                    commands,
                );
                ui.menu_separator();
                menu_cmd(ui, "保存", Some(Shortcut::command('s')), Command::Save, commands);
                menu_cmd(
                    ui,
                    "另存为...",
                    Some(Shortcut::command('s').alt()),
                    Command::SaveAs,
                    commands,
                );
                menu_cmd(
                    ui,
                    "保存全部",
                    Some(Shortcut::command('s').shift()),
                    Command::SaveAll,
                    commands,
                );
                ui.menu_separator();
                menu_cmd(ui, "关闭", Some(Shortcut::command('w')), Command::CloseTab, commands);
                menu_cmd(
                    ui,
                    "关闭全部",
                    Some(Shortcut::command('w').shift()),
                    Command::CloseAll,
                    commands,
                );
                ui.menu_separator();
                menu_cmd(
                    ui,
                    "退出",
                    Some(Shortcut::new(Key::F4).alt()),
                    Command::Exit,
                    commands,
                );
            });

            let _ = ui.menu("编辑").children(|ui| {
                *menu_open = true;
                menu_cmd(ui, "撤销", Some(Shortcut::command('z')), Command::Undo, commands);
                menu_cmd(ui, "重做", Some(Shortcut::command('y')), Command::Redo, commands);
                ui.menu_separator();
                menu_cmd(ui, "剪切", Some(Shortcut::command('x')), Command::Cut, commands);
                menu_cmd(ui, "复制", Some(Shortcut::command('c')), Command::Copy, commands);
                menu_cmd(ui, "粘贴", Some(Shortcut::command('v')), Command::Paste, commands);
                menu_cmd(
                    ui,
                    "删除",
                    Some(Shortcut::new(Key::Delete)),
                    Command::Delete,
                    commands,
                );
                ui.menu_separator();
                menu_cmd(ui, "全选", Some(Shortcut::command('a')), Command::SelectAll, commands);
                ui.menu_separator();
                let _ = ui.submenu("行操作").children(|ui| {
                    menu_cmd(
                        ui,
                        "复制当前行",
                        Some(Shortcut::command('d')),
                        Command::DuplicateLine,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "删除当前行",
                        Some(Shortcut::command('l')),
                        Command::DeleteLine,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "上移当前行",
                        Some(Shortcut::command(Key::Up).shift()),
                        Command::MoveLineUp,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "下移当前行",
                        Some(Shortcut::command(Key::Down).shift()),
                        Command::MoveLineDown,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "转置行",
                        Some(Shortcut::command('t')),
                        Command::TransposeLine,
                        commands,
                    );
                });
                let _ = ui.submenu("大小写转换").children(|ui| {
                    menu_cmd(
                        ui,
                        "转为大写",
                        Some(Shortcut::command('u').shift()),
                        Command::UpperCase,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "转为小写",
                        Some(Shortcut::command('u')),
                        Command::LowerCase,
                        commands,
                    );
                });
                let _ = ui.submenu("缩进").children(|ui| {
                    menu_cmd(
                        ui,
                        "增加缩进",
                        Some(Shortcut::new(Key::Tab)),
                        Command::Indent,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "减少缩进",
                        Some(Shortcut::new(Key::Tab).shift()),
                        Command::Outdent,
                        commands,
                    );
                });
            });

            let _ = ui.menu("搜索").children(|ui| {
                *menu_open = true;
                menu_cmd(ui, "查找...", Some(Shortcut::command('f')), Command::Find, commands);
                menu_cmd(ui, "查找下一个", Some(Shortcut::new(Key::F3)), Command::FindNext, commands);
                menu_cmd(
                    ui,
                    "查找上一个",
                    Some(Shortcut::new(Key::F3).shift()),
                    Command::FindPrev,
                    commands,
                );
                menu_cmd(ui, "替换...", Some(Shortcut::command('h')), Command::Replace, commands);
                ui.menu_separator();
                menu_cmd(ui, "转到行...", Some(Shortcut::command('g')), Command::GotoLine, commands);
            });

            let _ = ui.menu("视图").children(|ui| {
                *menu_open = true;
                menu_checked(
                    ui,
                    "总是置顶",
                    None,
                    self.always_on_top,
                    Command::ToggleAlwaysOnTop,
                    commands,
                );
                menu_checked(
                    ui,
                    "全屏",
                    Some(Shortcut::new(Key::F11)),
                    self.fullscreen,
                    Command::ToggleFullscreen,
                    commands,
                );
                ui.menu_separator();
                menu_checked(
                    ui,
                    "自动换行",
                    None,
                    self.wrap,
                    Command::ToggleWrap,
                    commands,
                );
                let _ = ui.submenu("显示符号").children(|ui| {
                    menu_checked(
                        ui,
                        "显示空格与制表符",
                        None,
                        self.whitespace,
                        Command::ToggleWhitespace,
                        commands,
                    );
                    menu_checked(
                        ui,
                        "显示行尾符",
                        None,
                        self.view_eol,
                        Command::ToggleEol,
                        commands,
                    );
                    menu_checked(
                        ui,
                        "显示行号",
                        None,
                        self.line_numbers,
                        Command::ToggleLineNumbers,
                        commands,
                    );
                });
                ui.menu_separator();
                let _ = ui.submenu("缩放").children(|ui| {
                    menu_cmd(ui, "放大", Some(Shortcut::command('=')), Command::ZoomIn, commands);
                    menu_cmd(ui, "缩小", Some(Shortcut::command('-')), Command::ZoomOut, commands);
                    menu_cmd(
                        ui,
                        "还原默认大小",
                        Some(Shortcut::command('0')),
                        Command::ZoomReset,
                        commands,
                    );
                });
                let _ = ui.submenu("标签页").children(|ui| {
                    menu_cmd(
                        ui,
                        "下一个标签页",
                        Some(Shortcut::command(Key::Tab)),
                        Command::NextTab,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "上一个标签页",
                        Some(Shortcut::command(Key::Tab).shift()),
                        Command::PrevTab,
                        commands,
                    );
                    menu_cmd(
                        ui,
                        "关闭当前标签页",
                        Some(Shortcut::command('w')),
                        Command::CloseTab,
                        commands,
                    );
                });
                ui.menu_separator();
                menu_checked(
                    ui,
                    "文件夹面板",
                    None,
                    self.sidebar_visible,
                    Command::ToggleSidebar,
                    commands,
                );
                menu_checked(
                    ui,
                    "工具栏",
                    None,
                    self.toolbar_visible,
                    Command::ToggleToolbar,
                    commands,
                );
            });

            let _ = ui.menu("编码").children(|ui| {
                *menu_open = true;
                ui.menu_label("文档编码");
                for (label, value) in [
                    ("UTF-8", Encoding::Utf8),
                    ("UTF-8-BOM", Encoding::Utf8Bom),
                    ("UTF-16 LE", Encoding::Utf16Le),
                    ("UTF-16 BE", Encoding::Utf16Be),
                ] {
                    menu_checked(
                        ui,
                        label,
                        None,
                        encoding == value,
                        Command::SetEncoding(value),
                        commands,
                    );
                }
            });

            let _ = ui.menu("语言").children(|ui| {
                *menu_open = true;
                ui.menu_label("文档语言");
                let _ = ui.submenu("常用").children(|ui| {
                    language_items(ui, LANG_COMMON, lang_name, lang_key, commands);
                });
                let _ = ui.submenu("标记与数据").children(|ui| {
                    language_items(ui, LANG_MARKUP, lang_name, lang_key, commands);
                });
                let _ = ui.submenu("脚本").children(|ui| {
                    language_items(ui, LANG_SCRIPT, lang_name, lang_key, commands);
                });
                let _ = ui.submenu("配置与构建").children(|ui| {
                    language_items(ui, LANG_CONFIG, lang_name, lang_key, commands);
                });
            });

            let _ = ui.menu("设置").children(|ui| {
                *menu_open = true;
                let _ = ui.submenu("外观").children(|ui| {
                    menu_checked(
                        ui,
                        "跟随系统",
                        None,
                        self.appearance == Appearance::System,
                        Command::SetAppearance(Appearance::System),
                        commands,
                    );
                    menu_checked(
                        ui,
                        "浅色",
                        None,
                        self.appearance == Appearance::Light,
                        Command::SetAppearance(Appearance::Light),
                        commands,
                    );
                    menu_checked(
                        ui,
                        "深色",
                        None,
                        self.appearance == Appearance::Dark,
                        Command::SetAppearance(Appearance::Dark),
                        commands,
                    );
                });
                ui.menu_separator();
                menu_disabled(ui, "首选项...", None);
                menu_disabled(ui, "样式配置器...", None);
                menu_disabled(ui, "快捷键映射...", None);
            });

            let _ = ui.menu("工具").children(|ui| {
                *menu_open = true;
                menu_cmd_enabled(
                    ui,
                    "在资源管理器中打开",
                    None,
                    has_path,
                    Command::OpenContainingFolder,
                    commands,
                );
                ui.menu_separator();
                menu_disabled(ui, "MD5/SHA-256 生成...", None);
                menu_disabled(ui, "重复行检查...", None);
            });

            let _ = ui.menu("宏").children(|ui| {
                *menu_open = true;
                menu_disabled(ui, "开始录制", None);
                menu_disabled(ui, "停止录制", None);
                menu_disabled(ui, "播放录制", None);
                ui.menu_separator();
                menu_disabled(ui, "保存当前宏...", None);
            });

            let _ = ui.menu("运行").children(|ui| {
                *menu_open = true;
                menu_disabled(ui, "运行...", Some(Shortcut::new(Key::F5)));
            });

            let _ = ui.menu("窗口").children(|ui| {
                *menu_open = true;
                menu_disabled(ui, "新建窗口", None);
                menu_disabled(ui, "管理标签页...", None);
                ui.menu_separator();
                menu_cmd_enabled(
                    ui,
                    "下一个标签页",
                    Some(Shortcut::command(Key::Tab)),
                    multi_tab,
                    Command::NextTab,
                    commands,
                );
                menu_cmd_enabled(
                    ui,
                    "上一个标签页",
                    Some(Shortcut::command(Key::Tab).shift()),
                    multi_tab,
                    Command::PrevTab,
                    commands,
                );
            });

            let _ = ui.menu("?").children(|ui| {
                *menu_open = true;
                menu_cmd(ui, "快捷键列表", None, Command::Shortcuts, commands);
                ui.menu_separator();
                menu_cmd(ui, "关于 CPad", None, Command::About, commands);
            });
        });
    }

    fn toolbar(&self, ui: &mut Ui<'_>, commands: &mut Vec<Command>) {
        if !self.toolbar_visible {
            return;
        }
        let t = ui.theme();
        ui.row()
            .w_fill()
            .px(8)
            .py(4)
            .gap(2)
            .items_center()
            .bg(t.surface)
            .children(|ui| {
                tool_button(ui, IconName::FilePlus, "新建 (Ctrl+N)", Command::New, commands);
                tool_button(ui, IconName::FolderOpen, "打开 (Ctrl+O)", Command::OpenFile, commands);
                tool_button(ui, IconName::Save, "保存 (Ctrl+S)", Command::Save, commands);
                tool_button(ui, IconName::Close, "关闭标签页 (Ctrl+W)", Command::CloseTab, commands);
                ui.vertical_separator();
                tool_button(ui, IconName::Scissors, "剪切 (Ctrl+X)", Command::Cut, commands);
                tool_button(ui, IconName::Copy, "复制 (Ctrl+C)", Command::Copy, commands);
                tool_button(ui, IconName::Clipboard, "粘贴 (Ctrl+V)", Command::Paste, commands);
                ui.vertical_separator();
                tool_button(ui, IconName::Undo, "撤销 (Ctrl+Z)", Command::Undo, commands);
                tool_button(ui, IconName::Redo, "重做 (Ctrl+Y)", Command::Redo, commands);
                ui.vertical_separator();
                tool_button(ui, IconName::Search, "查找 (Ctrl+F)", Command::Find, commands);
                tool_button(ui, IconName::Replace, "替换 (Ctrl+H)", Command::Replace, commands);
                ui.vertical_separator();
                tool_button(ui, IconName::ZoomOut, "缩小", Command::ZoomOut, commands);
                tool_button(ui, IconName::ZoomIn, "放大", Command::ZoomIn, commands);
                ui.vertical_separator();
                tool_toggle(
                    ui,
                    IconName::Text,
                    "自动换行",
                    self.wrap,
                    Command::ToggleWrap,
                    commands,
                );
                tool_toggle(
                    ui,
                    IconName::Sidebar,
                    "显示/隐藏文件夹面板",
                    self.sidebar_visible,
                    Command::ToggleSidebar,
                    commands,
                );
            });
        ui.separator();
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>, commands: &mut Vec<Command>) {
        let root = self.root.clone();
        let root_label = root.display().to_string();
        let t = ui.theme();

        ui.column()
            .w_fill()
            .h_fill()
            .bg(t.muted.alpha(0.35))
            .children(|ui| {
                let mut open_folder = false;
                let mut refresh = false;
                let mut collapse_all = false;
                ui.row()
                    .w_fill()
                    .px(10)
                    .py(6)
                    .gap(4)
                    .items_center()
                    .children(|ui| {
                        ui.icon(IconName::Folders)
                            .size(16)
                            .text_color(t.muted_foreground);
                        ui.text("文件夹").font_semibold().text_sm();
                        ui.spacer();
                        if ui
                            .button("打开文件夹")
                            .icon(IconName::FolderPlus)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("打开文件夹...")
                            .clicked()
                        {
                            open_folder = true;
                        }
                        if ui
                            .button("刷新")
                            .icon(IconName::Refresh)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("刷新")
                            .clicked()
                        {
                            refresh = true;
                        }
                        if ui
                            .button("折叠全部")
                            .icon(IconName::CollapseAll)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("折叠全部")
                            .clicked()
                        {
                            collapse_all = true;
                        }
                    });
                if open_folder {
                    commands.push(Command::OpenFolderDialog);
                }
                if refresh {
                    self.cache.clear();
                }
                if collapse_all {
                    self.expanded.clear();
                }
                ui.row().w_fill().px(10).pb(6).children(|ui| {
                    ui.text(root_label)
                        .text_sm()
                        .muted()
                        .truncate()
                        .w_fill();
                });
                ui.separator();

                let root_entries = load_dir_cached(&mut self.cache, &root);
                match root_entries.as_ref() {
                    Err(message) => {
                        let message = message.clone();
                        ui.column()
                            .w_fill()
                            .px(10)
                            .py(28)
                            .gap(6)
                            .items_center()
                            .children(|ui| {
                                ui.text("无法读取文件夹").text_sm().muted();
                                ui.text(message)
                                    .text_sm()
                                    .muted()
                                    .truncate()
                                    .w_fill();
                            });
                    }
                    Ok(entries) if entries.is_empty() => {
                        ui.column()
                            .w_fill()
                            .py(28)
                            .gap(6)
                            .items_center()
                            .children(|ui| {
                                ui.icon(IconName::Folder)
                                    .size(28)
                                    .text_color(t.muted_foreground);
                                ui.text("此文件夹为空").text_sm().muted();
                            });
                    }
                    Ok(_) => {
                        let expanded_snapshot = self.expanded.clone();
                        let cache = &mut self.cache;
                        let selected = &mut self.sidebar_selected;
                        let expanded = &mut self.expanded;
                        let mut open_file = None;
                        ui.scroll().w_fill().h_fill().p(4).children(|ui| {
                            ui.tree(selected)
                                .expanded(expanded)
                                .children(|tree| {
                                    build_tree(
                                        tree,
                                        &root,
                                        cache,
                                        &expanded_snapshot,
                                        &mut open_file,
                                    );
                                });
                        });
                        if let Some(path) = open_file {
                            commands.push(Command::OpenPath(path));
                        }
                    }
                }
            });
    }

    fn tab_bar(&mut self, ui: &mut Ui<'_>, commands: &mut Vec<Command>) {
        let items: Vec<(usize, String)> = self
            .docs
            .iter()
            .map(|doc| {
                let name = Self::doc_name(doc);
                let label = if doc.modified {
                    format!("● {name}")
                } else {
                    name
                };
                (doc.id, label)
            })
            .collect();
        let before = self.active_id;
        let mut closed = None;
        let _ = ui
            .tabs(&mut self.active_id, &items)
            .line()
            .closable(&mut closed)
            .response();
        if self.active_id != before {
            self.activate_active(ui);
            self.sync_sidebar_to_active();
            self.sync_active();
            self.focus_pending = true;
            ui.request_repaint();
        }
        if let Some(id) = closed {
            commands.push(Command::CloseTabId(id));
        }
    }

    fn find_bar(&mut self, ui: &mut Ui<'_>, commands: &mut Vec<Command>, menu_open: bool) {
        let Some(mode) = self.find.mode else {
            return;
        };
        let t = ui.theme();
        ui.column()
            .w_fill()
            .px(10)
            .py(6)
            .gap(6)
            .bg(t.surface)
            .children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let placeholder = if mode == FindMode::Goto { "行号" } else { "查找" };
                    let input = if mode == FindMode::Goto {
                        &mut self.find.goto_input
                    } else {
                        &mut self.find.query
                    };
                    let response = ui
                        .text_input(input)
                        .placeholder(placeholder)
                        .small()
                        .mono()
                        .w_fill()
                        .response();
                    if response.changed() {
                        self.clear_find_status();
                    }
                    if self.find.focus_requested {
                        if response.focused() {
                            self.find.focus_requested = false;
                        } else if !menu_open {
                            ui.focus(&response);
                        }
                    }
                    if response.submitted() {
                        commands.push(match mode {
                            FindMode::Goto => Command::GotoLineSubmit,
                            _ => Command::FindNext,
                        });
                    }
                    if mode == FindMode::Goto {
                        if ui.button("转到").small().outline().clicked() {
                            commands.push(Command::GotoLineSubmit);
                        }
                    } else {
                        if ui
                            .button("查找上一个")
                            .icon(IconName::ChevronUp)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("查找上一个 (Shift+F3)")
                            .clicked()
                        {
                            commands.push(Command::FindPrev);
                        }
                        if ui
                            .button("查找下一个")
                            .icon(IconName::ChevronDown)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("查找下一个 (F3)")
                            .clicked()
                        {
                            commands.push(Command::FindNext);
                        }
                        ui.toggle(&mut self.find.match_case, "Aa")
                            .small()
                            .outline()
                            .tooltip("区分大小写");
                        ui.toggle(&mut self.find.whole_word, "全词")
                            .small()
                            .outline()
                            .tooltip("全字匹配");
                        ui.toggle(&mut self.find.regex, ".*")
                            .small()
                            .outline()
                            .tooltip("正则表达式");
                    }
                    if !self.find.status.is_empty() {
                        let color = if self.find.status_error {
                            t.danger
                        } else {
                            t.muted_foreground
                        };
                        ui.text(&self.find.status).text_sm().text_color(color);
                    }
                    if ui
                        .button("关闭")
                        .icon(IconName::Close)
                        .icon_only()
                        .ghost()
                        .small()
                        .tooltip("关闭 (Esc)")
                        .clicked()
                    {
                        commands.push(Command::CloseFindBar);
                    }
                });
                if mode == FindMode::Replace {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        let response = ui
                            .text_input(&mut self.find.replacement)
                            .placeholder("替换为")
                            .small()
                            .mono()
                            .w_fill()
                            .response();
                        if response.submitted() {
                            commands.push(Command::ReplaceOne);
                        }
                        if ui.button("替换").small().outline().clicked() {
                            commands.push(Command::ReplaceOne);
                        }
                        if ui.button("全部替换").small().outline().clicked() {
                            commands.push(Command::ReplaceAll);
                        }
                    });
                }
                if ui.shortcut_pressed(Shortcut::new(Key::F3)) {
                    commands.push(Command::FindNext);
                }
                if ui.shortcut_pressed(Shortcut::new(Key::F3).shift()) {
                    commands.push(Command::FindPrev);
                }
                if ui.take_key(Key::Escape) {
                    commands.push(Command::CloseFindBar);
                }
            });
        ui.separator();
    }

    fn right_panel(
        &mut self,
        ui: &mut Ui<'_>,
        commands: &mut Vec<Command>,
        area_rect: &mut Option<Rect>,
        menu_open: bool,
    ) {
        ui.column().w_fill().h_fill().children(|ui| {
            self.tab_bar(ui, commands);
            self.find_bar(ui, commands, menu_open);
            if self.editor.is_some() {
                let ((), area) = ui
                    .container(Style::column().w_fill().h_fill())
                    .children_with_response(|_| {});
                *area_rect = Some(area.rect());
            } else {
                let failed = self.error.is_some();
                let message = self
                    .error
                    .clone()
                    .unwrap_or_else(|| "正在初始化编辑器...".to_string());
                ui.column().fill().center().children(|ui| {
                    ui.text(message);
                    if failed && ui.button("重试").small().clicked() {
                        self.error = None;
                        self.focus_pending = true;
                        ui.request_repaint();
                    }
                });
            }
        });
    }

    fn status_bar(&self, ui: &mut Ui<'_>) {
        let encoding = self
            .active_index()
            .map(|idx| self.docs[idx].encoding.label())
            .unwrap_or("UTF-8");
        let lang_name = match self.current_lang().name {
            "Text" => "普通文本",
            name => name,
        };
        ui.row()
            .w_fill()
            .px(10)
            .py(4)
            .gap(12)
            .items_center()
            .text_sm()
            .muted()
            .children(|ui| {
                ui.text(format_args!("行 {}，列 {}", self.line + 1, self.column + 1));
                ui.text(format_args!("共 {} 行", self.line_count));
                if self.selection_chars > 0 {
                    ui.text(format_args!("选择 {}", self.selection_chars));
                }
                ui.spacer();
                ui.text(self.eol);
                ui.text(encoding);
                ui.text(if self.overwrite { "OVR" } else { "INS" });
                ui.text(lang_name);
            });
    }
}

impl App for CpadApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        editor::set_waker(ui.waker());
        editor::set_ui_overlay(self.find.mode.is_some());
        self.ensure_editor(ui);
        self.sync_active();
        self.handle_editor_commands(ui);
        self.handle_dialogs(ui);
        self.sync_active();

        let dark = ui.theme().is_dark();
        let scale = ui.scale_factor();
        let lang = self.current_lang();
        if let Some(editor) = self.editor.as_mut() {
            editor.ensure_style(lang, dark, scale);
        }

        let (window_width, window_height) = ui.window_size();
        let size_changed = self.last_window_size != Some((window_width, window_height));
        self.last_window_size = Some((window_width, window_height));
        let title = self.display_title();
        ui.set_title(format_args!("{title}"));

        let mut commands: Vec<Command> = Vec::new();
        let mut area_rect: Option<Rect> = None;
        let mut menu_open_now = false;
        let started_width = self.sidebar_width;

        ui.column().fill().children(|ui| {
            self.menus(ui, &mut commands, &mut menu_open_now);
            if self.toolbar_visible {
                self.toolbar(ui, &mut commands);
            }
            ui.row().w_fill().h_fill().children(|ui| {
                if self.sidebar_visible {
                    let mut width = self.sidebar_width;
                    ui.resizable(&mut width)
                        .min(180)
                        .max(480)
                        .first(|ui| {
                            self.sidebar(ui, &mut commands);
                        })
                        .second(|ui| {
                            self.right_panel(ui, &mut commands, &mut area_rect, menu_open_now);
                        });
                    self.sidebar_width = width;
                } else {
                    self.right_panel(ui, &mut commands, &mut area_rect, menu_open_now);
                }
            });
            ui.separator();
            self.status_bar(ui);
        });

        let mut repaint = size_changed || (self.sidebar_width - started_width).abs() > 0.01;
        if self.editor.is_some() {
            match area_rect {
                Some(rect) if rect.w > 1.0 && rect.h > 1.0 => {
                    if let Some(editor) = self.editor.as_mut() {
                        if editor.set_rect(rect, scale) {
                            repaint = true;
                        }
                    }
                }
                _ => repaint = true,
            }
        }

        if !commands.is_empty() {
            repaint = true;
        }
        for command in commands {
            self.run_command(command, ui);
        }

        let menu_was_open = self.menu_open;
        self.menu_open = menu_open_now;
        if let Some(editor) = self.editor.as_mut() {
            editor.set_visible(!menu_open_now);
        }
        if menu_was_open != menu_open_now {
            repaint = true;
        }
        if menu_was_open && !menu_open_now && !self.ui_focus_pending {
            self.focus_pending = true;
        }
        if menu_open_now {
            if !menu_was_open {
                if let Some(editor) = self.editor.as_ref() {
                    editor.focus_parent();
                }
            }
        } else if self.ui_focus_pending {
            if let Some(editor) = self.editor.as_ref() {
                editor.focus_parent();
            }
            self.ui_focus_pending = false;
        } else if self.focus_pending {
            if let Some(editor) = self.editor.as_ref() {
                editor.focus();
            }
            self.focus_pending = false;
        }

        if repaint {
            ui.request_repaint();
        }
    }

    fn close_requested(&mut self, _window: Window) -> bool {
        self.confirm_close_all()
    }
}

fn menu_cmd(
    ui: &mut Ui<'_>,
    label: &str,
    shortcut: Option<Shortcut>,
    command: Command,
    commands: &mut Vec<Command>,
) {
    let mut item = ui.menu_item(label);
    if let Some(shortcut) = shortcut {
        item = item.shortcut(shortcut);
    }
    if item.clicked() {
        commands.push(command);
    }
}

fn menu_cmd_enabled(
    ui: &mut Ui<'_>,
    label: &str,
    shortcut: Option<Shortcut>,
    enabled: bool,
    command: Command,
    commands: &mut Vec<Command>,
) {
    let mut item = ui.menu_item(label);
    if let Some(shortcut) = shortcut {
        item = item.shortcut(shortcut);
    }
    if !enabled {
        item = item.disabled(true);
    }
    if item.clicked() {
        commands.push(command);
    }
}

fn menu_checked(
    ui: &mut Ui<'_>,
    label: &str,
    shortcut: Option<Shortcut>,
    checked: bool,
    command: Command,
    commands: &mut Vec<Command>,
) {
    let mut item = ui.menu_item(label);
    if let Some(shortcut) = shortcut {
        item = item.shortcut(shortcut);
    }
    if item.checked(checked).clicked() {
        commands.push(command);
    }
}

fn menu_disabled(ui: &mut Ui<'_>, label: &str, shortcut: Option<Shortcut>) {
    let mut item = ui.menu_item(label);
    if let Some(shortcut) = shortcut {
        item = item.shortcut(shortcut);
    }
    let _ = item.disabled(true);
}

fn language_items(
    ui: &mut Ui<'_>,
    items: &[(&str, &'static str)],
    current: &str,
    selected_key: Option<&'static str>,
    commands: &mut Vec<Command>,
) {
    for &(label, fake) in items {
        let checked = match selected_key {
            Some(key) => key == fake,
            None => languages::for_path(Path::new(fake)).name == current,
        };
        let item = ui.menu_item(label);
        if item.checked(checked).clicked() {
            commands.push(Command::SetLanguage(fake));
        }
    }
}

fn tool_button(
    ui: &mut Ui<'_>,
    icon: IconName,
    tip: &str,
    command: Command,
    commands: &mut Vec<Command>,
) {
    if ui
        .button(tip)
        .icon(icon)
        .icon_only()
        .ghost()
        .small()
        .tooltip(tip)
        .clicked()
    {
        commands.push(command);
    }
}

fn tool_toggle(
    ui: &mut Ui<'_>,
    icon: IconName,
    tip: &str,
    active: bool,
    command: Command,
    commands: &mut Vec<Command>,
) {
    if active {
        let t = ui.theme();
        ui.row()
            .rounded(t.radius)
            .bg(t.secondary)
            .children(|ui| {
                tool_button(ui, icon, tip, command, commands);
            });
    } else {
        tool_button(ui, icon, tip, command, commands);
    }
}

fn load_dir_cached(
    cache: &mut HashMap<PathBuf, Rc<DirListing>>,
    dir: &Path,
) -> Rc<DirListing> {
    if let Some(listing) = cache.get(dir) {
        return listing.clone();
    }
    let listing = fs::read_dir(dir)
        .map_err(|error| error.to_string())
        .and_then(|read_dir| {
            let mut entries = Vec::new();
            for item in read_dir {
                let item = item.map_err(|error| error.to_string())?;
                let path = item.path();
                // Follow junctions and symlinks so directory links show as folders, and skip
                // hidden system reparse points (e.g. "Application Data") that Explorer hides.
                let metadata = match fs::metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(_) => continue,
                };
                let link_metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(_) => continue,
                };
                const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
                const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
                let attributes = link_metadata.file_attributes();
                if attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)
                    == (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)
                {
                    continue;
                }
                let is_dir = metadata.is_dir();
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                entries.push(Entry { path, name, is_dir });
            }
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| {
                        a.name
                            .to_ascii_lowercase()
                            .cmp(&b.name.to_ascii_lowercase())
                    })
            });
            Ok(entries)
        });
    let listing = Rc::new(listing);
    cache.insert(dir.to_path_buf(), listing.clone());
    listing
}

fn build_tree(
    tree: &mut TreeUi<'_, '_, PathBuf>,
    dir: &Path,
    cache: &mut HashMap<PathBuf, Rc<DirListing>>,
    expanded: &BTreeSet<PathBuf>,
    open_file: &mut Option<PathBuf>,
) {
    let entries = load_dir_cached(cache, dir);
    let Ok(entries) = &*entries else {
        return;
    };
    for entry in entries.iter() {
        let path = entry.path.clone();
        if entry.is_dir {
            let icon = if expanded.contains(&path) {
                IconName::FolderOpen
            } else {
                IconName::Folder
            };
            tree.item(path.clone(), entry.name.clone())
                .icon(icon)
                .children(|tree| {
                    build_tree(tree, &path, cache, expanded, open_file);
                });
        } else {
            let response = tree
                .item(path.clone(), entry.name.clone())
                .icon(file_icon(&path))
                .show();
            if response.submitted() {
                *open_file = Some(path);
            }
        }
    }
}

fn file_icon(path: &Path) -> IconName {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(name.as_str(), "makefile" | "gnumakefile" | "cmakelists.txt") {
        return IconName::FileConfig;
    }
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "hh" | "cs" | "java" | "js"
        | "jsx" | "ts" | "tsx" | "go" | "py" | "lua" | "css" | "scss" | "less" | "html"
        | "htm" | "xml" | "sql" => IconName::FileCode,
        "json" => IconName::FileJson,
        "md" | "markdown" => IconName::FileMarkdown,
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "lock" | "env" => {
            IconName::FileConfig
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" => IconName::FileImage,
        "bat" | "cmd" | "ps1" | "sh" | "bash" | "zsh" => IconName::FileShell,
        "diff" | "patch" => IconName::FileDiff,
        "zip" | "gz" | "tar" | "7z" | "rar" => IconName::FileArchive,
        "ttf" | "otf" | "woff" | "woff2" => IconName::FileFont,
        "txt" | "log" => IconName::FileText,
        _ => IconName::File,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads and decodes a text file, refusing oversized, binary or lossy files so
/// that saving can never silently replace the original bytes.
fn read_text_file(path: &Path) -> Result<(String, Encoding), String> {
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(format!(
            "文件过大（{} MB），最大支持 {} MB。",
            metadata.len() / (1024 * 1024),
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let decoded = Encoding::decode(&bytes);
    if decoded.lossy {
        return Err(
            "文件不是受支持的 UTF-8/UTF-16 编码（可能是 ANSI/GBK 或二进制文件），\
             已拒绝打开以免保存时破坏原文件。"
                .to_string(),
        );
    }
    Ok((decoded.text, decoded.encoding))
}

/// Writes `bytes` to a temporary file in the destination directory and renames it
/// over `path`, so a failed write never truncates the existing file.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let existing_permissions = match fs::metadata(path) {
        Ok(metadata) => {
            if metadata.permissions().readonly() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "目标文件为只读",
                ));
            }
            Some(metadata.permissions())
        }
        Err(_) => None,
    };
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cpad".to_string());
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = directory.join(format!(
        ".{file_name}.cpad-{}-{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        if let Some(permissions) = existing_permissions {
            let _ = fs::set_permissions(path, permissions);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

const SHORTCUTS: &[(&str, &str)] = &[
    ("新建", "Ctrl+N"),
    ("打开", "Ctrl+O"),
    ("保存", "Ctrl+S"),
    ("另存为", "Ctrl+Alt+S"),
    ("保存全部", "Ctrl+Shift+S"),
    ("关闭标签页", "Ctrl+W"),
    ("关闭全部", "Ctrl+Shift+W"),
    ("重新载入", "Ctrl+R"),
    ("撤销", "Ctrl+Z"),
    ("重做", "Ctrl+Y"),
    ("全选", "Ctrl+A"),
    ("复制当前行", "Ctrl+D"),
    ("删除当前行", "Ctrl+L"),
    ("转置行", "Ctrl+T"),
    ("上移当前行", "Ctrl+Shift+↑"),
    ("下移当前行", "Ctrl+Shift+↓"),
    ("转为大写", "Ctrl+Shift+U"),
    ("转为小写", "Ctrl+U"),
    ("查找", "Ctrl+F"),
    ("替换", "Ctrl+H"),
    ("查找下一个", "F3"),
    ("查找上一个", "Shift+F3"),
    ("转到行", "Ctrl+G"),
    ("放大", "Ctrl+="),
    ("缩小", "Ctrl+-"),
    ("还原", "Ctrl+0"),
    ("下一个标签页", "Ctrl+Tab"),
    ("上一个标签页", "Ctrl+Shift+Tab"),
    ("全屏", "F11"),
];

fn shortcuts_help() -> String {
    let mut out = String::from("常用快捷键\n\n");
    for chunk in SHORTCUTS.chunks(3) {
        let row: Vec<String> = chunk
            .iter()
            .map(|(name, keys)| format!("{name} {keys}"))
            .collect();
        out.push_str(&row.join("    "));
        out.push('\n');
    }
    out
}
