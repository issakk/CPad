//! CPUI shell around the embedded Scintilla editor.

use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use cpui::{App, FileDialog, IconName, Rect, Style, Ui, Window};
use lbf_editor::languages::{self, Lang};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_OK, MB_YESNO, MessageBoxW};
use windows::core::PCWSTR;

use crate::editor::{self, Command, ScintillaEditor};

struct Entry {
    path: PathBuf,
    is_dir: bool,
}

struct Row {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
}

enum Action {
    New,
    OpenDialog,
    Save,
    SaveAs,
    OpenFolderDialog,
    OpenPath(PathBuf),
    ToggleDir(PathBuf),
}

pub struct CpadApp {
    editor: Option<ScintillaEditor>,
    window: Option<HWND>,
    current_path: Option<PathBuf>,
    root: PathBuf,
    expanded: BTreeSet<PathBuf>,
    cache: HashMap<PathBuf, Rc<Vec<Entry>>>,
    sidebar_width: f32,
    modified: bool,
    line: usize,
    column: usize,
    line_count: usize,
    eol: &'static str,
    lang_name: &'static str,
    error: Option<String>,
    focus_pending: bool,
    last_window_size: Option<(f32, f32)>,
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
            current_path: None,
            root,
            expanded: BTreeSet::new(),
            cache: HashMap::new(),
            sidebar_width: 240.0,
            modified: false,
            line: 0,
            column: 0,
            line_count: 1,
            eol: "CRLF",
            lang_name: "Text",
            error: None,
            focus_pending: true,
            last_window_size: None,
        }
    }
}

impl CpadApp {
    fn current_lang(&self) -> &'static Lang {
        match &self.current_path {
            Some(path) => languages::for_path(path),
            None => &languages::PLAIN,
        }
    }

    fn display_title(&self) -> String {
        let name = self
            .current_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string());
        let mark = if self.modified { "*" } else { "" };
        format!("{mark}{name} - CPad")
    }

    fn ensure_editor(&mut self, ui: &mut Ui<'_>) {
        if self.editor.is_some() || self.error.is_some() {
            return;
        }
        let Ok(handle) = ui.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            self.error = Some("CPad 仅支持 Windows。".to_string());
            return;
        };
        let hwnd = HWND(win32.hwnd.get() as *mut c_void);
        self.window = Some(hwnd);
        match ScintillaEditor::create(hwnd) {
            Some(editor) => {
                self.editor = Some(editor);
                self.focus_pending = true;
            }
            None => {
                self.error = Some("无法初始化 Scintilla 编辑器。".to_string());
            }
        }
    }

    fn handle_commands(&mut self, ui: &mut Ui<'_>) {
        for command in editor::take_commands() {
            match command {
                Command::New => self.new_document(ui),
                Command::Open => self.ask_open(ui),
                Command::Save => self.save(ui),
                Command::SaveAs => self.ask_save_as(ui),
            }
        }
    }

    fn handle_dialogs(&mut self, ui: &mut Ui<'_>) {
        for key in ["open_file", "save_file", "open_folder"] {
            if ui.file_dialog_outcome(key).is_some() {
                self.focus_pending = true;
            }
        }
        if let Some(paths) = ui.file_dialog_result("open_file") {
            if let Some(path) = paths.first().cloned() {
                self.open_path(&path);
                ui.request_repaint();
            }
        }
        if let Some(paths) = ui.file_dialog_result("save_file") {
            if let Some(path) = paths.first().cloned() {
                self.save_to_path(&path, ui);
            }
        }
        if let Some(paths) = ui.file_dialog_result("open_folder") {
            if let Some(path) = paths.first().cloned() {
                self.set_root(path);
                ui.request_repaint();
            }
        }
    }

    fn confirm_discard(&self) -> bool {
        if !self.editor.as_ref().is_some_and(|e| e.is_modified()) {
            return true;
        }
        let text = wide("当前文件有未保存的修改，确定要放弃吗？");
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

    fn new_document(&mut self, ui: &mut Ui<'_>) {
        if !self.confirm_discard() {
            return;
        }
        if let Some(editor) = self.editor.as_mut() {
            editor.load_text("");
        }
        self.current_path = None;
        self.modified = false;
        self.focus_pending = true;
        ui.request_repaint();
    }

    fn ask_open(&mut self, ui: &mut Ui<'_>) {
        if !self.confirm_discard() {
            return;
        }
        let mut dialog = FileDialog::open_file().title("打开文件");
        if self.root.is_dir() {
            dialog = dialog.directory(self.root.clone());
        }
        ui.show_file_dialog("open_file", dialog);
    }

    fn open_path(&mut self, path: &Path) {
        match fs::read(path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if let Some(editor) = self.editor.as_mut() {
                    editor.load_text(&text);
                }
                self.current_path = Some(path.to_path_buf());
                self.modified = false;
                self.focus_pending = true;
                if let Some(parent) = path.parent() {
                    if !path.starts_with(&self.root) {
                        self.set_root(parent.to_path_buf());
                    } else {
                        self.cache.remove(parent);
                        self.expand_to(path);
                    }
                }
            }
            Err(error) => {
                self.show_error(&format!("无法打开文件：\n{}\n\n{}", path.display(), error));
            }
        }
    }

    fn save(&mut self, ui: &mut Ui<'_>) {
        if let Some(path) = self.current_path.clone() {
            self.save_to_path(&path, ui);
        } else {
            self.ask_save_as(ui);
        }
    }

    fn ask_save_as(&mut self, ui: &mut Ui<'_>) {
        let default_name = self
            .current_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled.txt".to_string());
        let directory = self
            .current_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.root.clone());
        let dialog = FileDialog::save_file()
            .title("另存为")
            .file_name(default_name)
            .directory(directory);
        ui.show_file_dialog("save_file", dialog);
    }

    fn save_to_path(&mut self, path: &Path, ui: &mut Ui<'_>) {
        let text = match self.editor.as_ref() {
            Some(editor) => editor.text(),
            None => return,
        };
        match fs::write(path, text.as_bytes()) {
            Ok(()) => {
                if let Some(editor) = self.editor.as_ref() {
                    editor.set_savepoint();
                }
                self.current_path = Some(path.to_path_buf());
                self.modified = false;
                self.focus_pending = true;
                if let Some(parent) = path.parent() {
                    if !path.starts_with(&self.root) {
                        self.set_root(parent.to_path_buf());
                    } else {
                        self.cache.remove(parent);
                        self.expand_to(path);
                    }
                }
                ui.request_repaint();
            }
            Err(error) => {
                self.show_error(&format!("无法保存文件：\n{}\n\n{}", path.display(), error));
            }
        }
    }

    fn run_action(&mut self, action: Action, ui: &mut Ui<'_>) {
        match action {
            Action::New => self.new_document(ui),
            Action::OpenDialog => self.ask_open(ui),
            Action::Save => self.save(ui),
            Action::SaveAs => self.ask_save_as(ui),
            Action::OpenFolderDialog => {
                let dialog = FileDialog::open_folder()
                    .title("打开文件夹")
                    .directory(self.root.clone());
                ui.show_file_dialog("open_folder", dialog);
            }
            Action::OpenPath(path) => {
                if self.confirm_discard() {
                    self.open_path(&path);
                    ui.request_repaint();
                }
            }
            Action::ToggleDir(path) => {
                if self.expanded.remove(&path) {
                    // Collapsed.
                } else {
                    self.cache.remove(&path);
                    self.expanded.insert(path);
                }
                self.focus_pending = true;
                ui.request_repaint();
            }
        }
    }

    fn set_root(&mut self, root: PathBuf) {
        self.root = root;
        self.expanded.clear();
        self.cache.clear();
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

    fn visible_rows(&mut self) -> Vec<Row> {
        let mut rows = Vec::new();
        let root = self.root.clone();
        self.collect_rows(&root, 0, &mut rows);
        rows
    }

    fn collect_rows(&mut self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        let entries = self.load_dir(dir);
        for entry in entries.iter() {
            let name = entry
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            rows.push(Row {
                path: entry.path.clone(),
                name,
                depth,
                is_dir: entry.is_dir,
            });
            if entry.is_dir && self.expanded.contains(&entry.path) {
                self.collect_rows(&entry.path, depth + 1, rows);
            }
        }
    }

    fn load_dir(&mut self, dir: &Path) -> Rc<Vec<Entry>> {
        if let Some(entries) = self.cache.get(dir) {
            return entries.clone();
        }
        let mut entries = Vec::new();
        if let Ok(read_dir) = fs::read_dir(dir) {
            for item in read_dir.flatten() {
                let path = item.path();
                let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
                entries.push(Entry { path, is_dir });
            }
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.path.file_name().cmp(&b.path.file_name()))
        });
        let entries = Rc::new(entries);
        self.cache.insert(dir.to_path_buf(), entries.clone());
        entries
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>) {
        let rows = self.visible_rows();
        let root_label = self.root.display().to_string();
        let current_path = self.current_path.clone();

        ui.column().w_fill().h_fill().children(|ui| {
            ui.row()
                .w_fill()
                .px(8)
                .py(6)
                .gap(6)
                .items_center()
                .children(|ui| {
                    ui.text("文件").text_sm().muted();
                    ui.spacer();
                    if ui.button("打开文件夹").small().ghost().clicked() {
                        *action = Some(Action::OpenFolderDialog);
                    }
                });
            ui.row().w_fill().px(8).pb(4).children(|ui| {
                ui.text(root_label).text_sm().muted().truncate();
            });
            ui.separator();
            ui.scroll()
                .w_fill()
                .h_fill()
                .p(4)
                .gap(1)
                .children(|ui| {
                    for row in &rows {
                        let indent = row.depth as f32 * 14.0;
                        ui.row().w_fill().pl(indent).children(|ui| {
                            let selected = !row.is_dir
                                && current_path.as_deref() == Some(row.path.as_path());
                            let label = if row.is_dir {
                                let marker = if self.expanded.contains(&row.path) {
                                    "▾"
                                } else {
                                    "▸"
                                };
                                format!("{marker} {}", row.name)
                            } else {
                                row.name.clone()
                            };
                            let response = ui
                                .button(label)
                                .when(selected, |b| b.outline())
                                .when(!selected, |b| b.ghost())
                                .small()
                                .w_fill()
                                .response();
                            if response.clicked() {
                                if row.is_dir {
                                    *action = Some(Action::ToggleDir(row.path.clone()));
                                } else {
                                    *action = Some(Action::OpenPath(row.path.clone()));
                                }
                            }
                        });
                    }
                });
        });
    }
}

impl App for CpadApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        editor::set_waker(ui.waker());
        self.ensure_editor(ui);
        self.handle_commands(ui);
        self.handle_dialogs(ui);

        let dark = ui.theme().is_dark();
        let scale = ui.scale_factor();
        let lang = self.current_lang();
        if let Some(editor) = self.editor.as_mut() {
            editor.ensure_style(lang, dark, scale);
            self.modified = editor.is_modified();
            let (line, column) = editor.line_col();
            self.line = line;
            self.column = column;
            self.line_count = editor.line_count();
            self.eol = editor.eol_name();
        }
        self.lang_name = lang.name;

        let (window_width, window_height) = ui.window_size();
        let size_changed = self.last_window_size != Some((window_width, window_height));
        self.last_window_size = Some((window_width, window_height));

        let title = self.display_title();
        ui.set_title(format_args!("{title}"));

        let mut action: Option<Action> = None;
        let mut area_rect: Option<Rect> = None;
        let started_width = self.sidebar_width;

        ui.column().fill().children(|ui| {
            let t = ui.theme();
            ui.row()
                .w_fill()
                .px(8)
                .py(6)
                .gap(6)
                .items_center()
                .border(1, t.border)
                .children(|ui| {
                    if ui
                        .button("新建")
                        .icon(IconName::FilePlus)
                        .ghost()
                        .clicked()
                    {
                        action = Some(Action::New);
                    }
                    if ui
                        .button("打开")
                        .icon(IconName::FileOpen)
                        .ghost()
                        .clicked()
                    {
                        action = Some(Action::OpenDialog);
                    }
                    if ui.button("保存").icon(IconName::Save).ghost().clicked() {
                        action = Some(Action::Save);
                    }
                    if ui.button("另存为").ghost().clicked() {
                        action = Some(Action::SaveAs);
                    }
                    ui.spacer();
                    ui.text(self.display_title())
                        .text_sm()
                        .muted()
                        .truncate();
                });

            let mut sidebar_width = self.sidebar_width;
            ui.resizable(&mut sidebar_width)
                .min(160)
                .max(460)
                .first(|ui| {
                    self.sidebar(ui, &mut action);
                })
                .second(|ui| {
                    if self.editor.is_some() {
                        let ((), area) = ui
                            .container(Style::column().w_fill().h_fill())
                            .children_with_response(|_| {});
                        area_rect = Some(area.rect());
                    } else {
                        let message = self
                            .error
                            .as_deref()
                            .unwrap_or("正在初始化编辑器…");
                        ui.column().fill().center().children(|ui| {
                            ui.text(message);
                        });
                    }
                });
            self.sidebar_width = sidebar_width;

            let t = ui.theme();
            ui.row()
                .w_fill()
                .px(8)
                .py(4)
                .gap(14)
                .items_center()
                .border(1, t.border)
                .text_sm()
                .muted()
                .children(|ui| {
                    ui.text(format_args!("行 {}，列 {}", self.line + 1, self.column + 1));
                    ui.text(format_args!("共 {} 行", self.line_count));
                    ui.text(self.eol);
                    ui.text("UTF-8");
                    ui.spacer();
                    ui.text(self.lang_name);
                    if self.modified {
                        ui.text("● 已修改");
                    } else {
                        ui.text("就绪");
                    }
                });
        });

        let mut repaint = size_changed || (self.sidebar_width - started_width).abs() > 0.01;
        if self.editor.is_some() {
            if let Some(rect) = area_rect {
                if rect.w > 1.0 && rect.h > 1.0 {
                    if let Some(editor) = self.editor.as_mut() {
                        if editor.set_rect(rect, scale) {
                            repaint = true;
                        }
                    }
                } else {
                    repaint = true;
                }
            } else {
                repaint = true;
            }
        }

        if let Some(action) = action {
            self.run_action(action, ui);
            repaint = true;
        }

        if self.focus_pending {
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
        self.confirm_discard()
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
