//! Scintilla child window embedded in the CPUI window.

use std::cell::Cell;
use std::ffi::CString;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use cpui::{Rect, Waker};
use lbf_editor::languages::Lang;
use lbf_editor::{Editor, languages, msg, style};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWL_STYLE, GWLP_WNDPROC, GetWindowLongPtrW, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, ShowWindow, WNDPROC,
};

use windows::core::{PCWSTR, w};

use crate::command::Command;

// Scintilla messages not all re-exported by lbf-editor's small msg module.
const SCI_SETSAVEPOINT: u32 = 2014;
const SCI_GETCURRENTPOS: u32 = 2008;
const SCI_GETANCHOR: u32 = 2009;
const SCI_GOTOPOS: u32 = 2025;
const SCI_GOTOLINE: u32 = 2024;
const SCI_GETEOLMODE: u32 = 2030;
const SCI_SETEOLMODE: u32 = 2031;
const SCI_SETTABWIDTH: u32 = 2036;
const SCI_MARKERDEFINE: u32 = 2040;
const SCI_MARKERSETFORE: u32 = 2041;
const SCI_MARKERSETBACK: u32 = 2042;
const SCI_SETCARETLINEVISIBLE: u32 = 2096;
const SCI_SETINDENT: u32 = 2122;
const SCI_SETUSETABS: u32 = 2124;
const SCI_GETCOLUMN: u32 = 2129;
const SCI_GETLINECOUNT: u32 = 2154;
const SCI_GETMODIFY: u32 = 2159;
const SCI_LINEFROMPOSITION: u32 = 2166;
const SCI_EMPTYUNDOBUFFER: u32 = 2175;
const SCI_SETMARGINTYPEN: u32 = 2240;
const SCI_SETMARGINWIDTHN: u32 = 2242;
const SCI_SETSCROLLWIDTH: u32 = 2274;
const SCI_SETFOLDMARGINCOLOUR: u32 = 2290;
const SCI_SETFOLDMARGINHICOLOUR: u32 = 2291;
const SCI_SETMARGINMASKN: u32 = 2244;
const SCI_SETMARGINSENSITIVEN: u32 = 2246;
const SCI_SETSCROLLWIDTHTRACKING: u32 = 2516;
const SCI_SETMULTIPLESELECTION: u32 = 2563;
const SCI_SETADDITIONALSELECTIONTYPING: u32 = 2565;
const SCI_SETRECTANGULARSELECTIONMODIFIER: u32 = 2598;
const SCI_SETAUTOMATICFOLD: u32 = 2663;
const SCI_COLOURISE: u32 = 4003;
const SCI_SETPROPERTY: u32 = 4004;

// Editing, view, document and search messages used by the shell.
const SCI_UNDO: u32 = 2176;
const SCI_REDO: u32 = 2011;
const SCI_CUT: u32 = 2177;
const SCI_COPY: u32 = 2178;
const SCI_PASTE: u32 = 2179;
const SCI_CLEAR: u32 = 2180;
const SCI_SELECTALL: u32 = 2013;
const SCI_LINEDELETE: u32 = 2338;
const SCI_LINEDUPLICATE: u32 = 2404;
const SCI_MOVESELECTEDLINESUP: u32 = 2620;
const SCI_MOVESELECTEDLINESDOWN: u32 = 2621;
const SCI_LINETRANSPOSE: u32 = 2339;
const SCI_UPPERCASE: u32 = 2341;
const SCI_LOWERCASE: u32 = 2340;
const SCI_TAB: u32 = 2327;
const SCI_BACKTAB: u32 = 2328;
const SCI_COUNTCHARACTERS: u32 = 2633;
const SCI_ZOOMIN: u32 = 2333;
const SCI_ZOOMOUT: u32 = 2334;
const SCI_SETZOOM: u32 = 2373;
const SCI_SETVIEWWS: u32 = 2021;
const SCI_SETVIEWEOL: u32 = 2356;
const SCI_SETWRAPMODE: u32 = 2268;
const SCI_GETOVERWRITE: u32 = 2187;
const SCI_GETSELECTIONSTART: u32 = 2143;
const SCI_GETSELECTIONEND: u32 = 2145;
const SCI_SETSEL: u32 = 2160;
const SCI_SCROLLCARET: u32 = 2169;
const SCI_LENGTH: u32 = 2006;
const SCI_SETDOCPOINTER: u32 = 2358;
const SCI_CREATEDOCUMENT: u32 = 2375;
const SCI_RELEASEDOCUMENT: u32 = 2377;
const SCI_SETTARGETSTART: u32 = 2190;
const SCI_GETTARGETSTART: u32 = 2191;
const SCI_SETTARGETEND: u32 = 2192;
const SCI_GETTARGETEND: u32 = 2193;
const SCI_REPLACETARGET: u32 = 2194;
const SCI_REPLACETARGETRE: u32 = 2195;
const SCI_SEARCHINTARGET: u32 = 2197;
const SCI_SETSEARCHFLAGS: u32 = 2198;

const SC_EOL_CRLF: isize = 0;
const SC_EOL_CR: isize = 1;
const SC_EOL_LF: isize = 2;

const SC_MARGIN_SYMBOL: isize = 0;
const SC_MASK_FOLDERS: isize = 0xFE00_0000;
const SC_AUTOMATICFOLD_SHOW: isize = 0x0001;
const SC_AUTOMATICFOLD_CLICK: isize = 0x0002;
const SC_AUTOMATICFOLD_CHANGE: isize = 0x0004;

const SC_MARK_VLINE: isize = 9;
const SC_MARK_LCORNER: isize = 10;
const SC_MARK_TCORNER: isize = 11;
const SC_MARK_BOXPLUS: isize = 12;
const SC_MARK_BOXPLUSCONNECTED: isize = 13;
const SC_MARK_BOXMINUS: isize = 14;
const SC_MARK_BOXMINUSCONNECTED: isize = 15;

const SC_MARKNUM_FOLDEREND: usize = 25;
const SC_MARKNUM_FOLDEROPENMID: usize = 26;
const SC_MARKNUM_FOLDERMIDTAIL: usize = 27;
const SC_MARKNUM_FOLDERTAIL: usize = 28;
const SC_MARKNUM_FOLDERSUB: usize = 29;
const SC_MARKNUM_FOLDER: usize = 30;
const SC_MARKNUM_FOLDEROPEN: usize = 31;

// SCMOD_* bit values used by SCI_SETRECTANGULARSELECTIONMODIFIER.
const SCMOD_ALT: usize = 4;

const WS_CLIPCHILDREN: isize = 0x0200_0000;

const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSCHAR: u32 = 0x0106;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_PASTE: u32 = 0x0302;

const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;

static PENDING: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);
static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
static OLD_PARENT_PROC: AtomicIsize = AtomicIsize::new(0);
static SWALLOW_CHAR: AtomicBool = AtomicBool::new(false);
static UI_OVERLAY: AtomicBool = AtomicBool::new(false);

pub fn set_waker(waker: Waker) {
    if let Ok(mut slot) = WAKER.lock() {
        *slot = Some(waker);
    }
}

/// Tells the editor window that a find/goto bar is open so Escape can close it.
pub fn set_ui_overlay(active: bool) {
    UI_OVERLAY.store(active, Ordering::Relaxed);
}

pub fn take_commands() -> Vec<Command> {
    match PENDING.lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    }
}

fn wake_ui() {
    let waker = WAKER.lock().ok().and_then(|slot| slot.clone());
    if let Some(waker) = waker {
        waker.wake();
    }
}

fn push_command(command: Command) {
    if let Ok(mut queue) = PENDING.lock() {
        queue.push(command);
    }
    wake_ui();
}

fn key_down(vk: i32) -> bool {
    unsafe { (GetKeyState(vk) as u16 & 0x8000) != 0 }
}

/// Translates a key press in the editor into a shell command, following Notepad++ shortcuts.
fn shortcut_command(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Command> {
    use Command::*;
    if ctrl && !alt {
        match vk {
            0xBB | 0x6B => return Some(ZoomIn),
            0xBD | 0x6D => return Some(ZoomOut),
            0x30 | 0x60 => return Some(ZoomReset),
            _ => {}
        }
        if shift {
            match vk {
                0x53 => return Some(SaveAll),
                0x57 => return Some(CloseAll),
                0x55 => return Some(UpperCase),
                0x09 => return Some(PrevTab),
                0x26 => return Some(MoveLineUp),
                0x28 => return Some(MoveLineDown),
                _ => {}
            }
        } else {
            match vk {
                0x4E => return Some(New),
                0x4F => return Some(OpenFile),
                0x53 => return Some(Save),
                0x57 => return Some(CloseTab),
                0x52 => return Some(Reload),
                0x44 => return Some(DuplicateLine),
                0x4C => return Some(DeleteLine),
                0x54 => return Some(TransposeLine),
                0x55 => return Some(LowerCase),
                0x46 => return Some(Find),
                0x48 => return Some(Replace),
                0x47 => return Some(GotoLine),
                0x09 => return Some(NextTab),
                _ => {}
            }
        }
    }
    if ctrl && alt && !shift && vk == 0x53 {
        return Some(SaveAs);
    }
    if !ctrl && !alt {
        if vk == 0x72 {
            return Some(if shift { FindPrev } else { FindNext });
        }
        if vk == 0x7A && !shift {
            return Some(ToggleFullscreen);
        }
    }
    if !ctrl && !shift && !alt && vk == 0x1B && UI_OVERLAY.load(Ordering::Relaxed) {
        return Some(CloseFindBar);
    }
    None
}

unsafe extern "system" fn editor_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wparam.0 & 0xFF) as u32;
            let ctrl = key_down(VK_CONTROL);
            let shift = key_down(VK_SHIFT);
            let alt = key_down(VK_MENU);
            if let Some(command) = shortcut_command(vk, ctrl, shift, alt) {
                SWALLOW_CHAR.store(true, Ordering::Relaxed);
                push_command(command);
                return LRESULT(0);
            }
            SWALLOW_CHAR.store(false, Ordering::Relaxed);
        }
        WM_CHAR | WM_SYSCHAR => {
            if SWALLOW_CHAR.swap(false, Ordering::Relaxed) {
                return LRESULT(0);
            }
            wake_ui();
        }
        WM_KEYUP | WM_SYSKEYUP => {
            SWALLOW_CHAR.store(false, Ordering::Relaxed);
            wake_ui();
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_COMMAND | WM_PASTE => wake_ui(),
        _ => {}
    }

    let old = OLD_PROC.load(Ordering::Relaxed);
    if old != 0 {
        let prev: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(old) };
        unsafe { CallWindowProcW(prev, hwnd, message, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
}

/// Gives keyboard focus to the CPUI window when the user clicks a CPUI-drawn widget.
unsafe extern "system" fn parent_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_LBUTTONDOWN {
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
    }
    let old = OLD_PARENT_PROC.load(Ordering::Relaxed);
    if old != 0 {
        let prev: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(old) };
        unsafe { CallWindowProcW(prev, hwnd, message, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
}

/// The embedded Scintilla control.
pub struct ScintillaEditor {
    ed: Editor,
    parent: HWND,
    styled: Option<(String, bool, u32)>,
    applied_rect: Option<(i32, i32, i32, i32)>,
    visible: bool,
    wrap: bool,
    whitespace: bool,
    view_eol: bool,
    line_numbers: bool,
    line_number_digits: Cell<usize>,
    scroll_width_fit: Cell<Option<usize>>,
}

impl ScintillaEditor {
    pub fn create(parent: HWND) -> Option<Self> {
        let ed = Editor::create(parent, 1)?;

        unsafe {
            // Keep the parent from painting over the child window.
            let parent_style = GetWindowLongPtrW(parent, GWL_STYLE);
            SetWindowLongPtrW(parent, GWL_STYLE, parent_style | WS_CLIPCHILDREN);

            if OLD_PARENT_PROC.load(Ordering::Relaxed) == 0 {
                let parent_ptr: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
                    parent_proc;
                let previous =
                    SetWindowLongPtrW(parent, GWLP_WNDPROC, parent_ptr as usize as isize);
                OLD_PARENT_PROC.store(previous, Ordering::Relaxed);
            }

            let proc_ptr: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
                editor_proc;
            let previous = SetWindowLongPtrW(ed.0, GWLP_WNDPROC, proc_ptr as usize as isize);
            OLD_PROC.store(previous, Ordering::Relaxed);
        }

        let mut editor = Self {
            ed,
            parent,
            styled: None,
            applied_rect: None,
            visible: true,
            wrap: false,
            whitespace: false,
            view_eol: false,
            line_numbers: true,
            line_number_digits: Cell::new(0),
            scroll_width_fit: Cell::new(None),
        };
        editor.apply_style(&languages::PLAIN, false, 1.0);
        Some(editor)
    }

    pub fn focus(&self) {
        unsafe {
            let _ = SetFocus(Some(self.ed.0));
        }
    }

    pub fn focus_parent(&self) {
        unsafe {
            let _ = SetFocus(Some(self.parent));
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        unsafe {
            let _ = ShowWindow(self.ed.0, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn ensure_style(&mut self, lang: &'static Lang, dark: bool, scale: f32) {
        let key = (lang.name.to_string(), dark, scale.to_bits());
        if self.styled.as_ref() == Some(&key) {
            return;
        }
        self.apply_style(lang, dark, scale);
        self.styled = Some(key);
    }

    /// Applies the style even if the language/theme key looks unchanged, as after a document switch.
    pub fn force_style(&mut self, lang: &'static Lang, dark: bool, scale: f32) {
        self.apply_style(lang, dark, scale);
        self.styled = Some((lang.name.to_string(), dark, scale.to_bits()));
    }

    fn apply_style(&mut self, lang: &'static Lang, dark: bool, scale: f32) {
        let ed = self.ed;
        let font_size = ((11.0 * scale).round() as usize).max(8);

        // Set the lexer properties before applying the lexer so the first colourise
        // already computes fold levels.
        send_pair(ed, SCI_SETPROPERTY, "fold", "1");
        send_pair(ed, SCI_SETPROPERTY, "fold.compact", "0");
        style::apply(ed, lang, dark, "Consolas", font_size);

        // Muted gray line numbers that match the shell palette (Scintilla defaults to teal).
        let line_number_fore = if dark { 0x00aa_a1_a1 } else { 0x00_7a_71_71 };
        ed.send(msg::SCI_STYLESETFORE, msg::STYLE_LINENUMBER, line_number_fore);

        // Native scrollbars follow the active explorer theme; switch it with the UI theme.
        unsafe {
            let theme = if dark {
                w!("DarkMode_Explorer")
            } else {
                w!("Explorer")
            };
            let _ = SetWindowTheme(ed.0, theme, PCWSTR::null());
        }

        ed.send(SCI_SETTABWIDTH, 4, 0);
        ed.send(SCI_SETINDENT, 4, 0);
        ed.send(SCI_SETUSETABS, 1, 0);
        ed.send(
            SCI_SETWRAPMODE,
            if self.wrap { msg::SC_WRAP_WORD } else { msg::SC_WRAP_NONE },
            0,
        );
        ed.send(SCI_SETVIEWWS, if self.whitespace { 1 } else { 0 }, 0);
        ed.send(SCI_SETVIEWEOL, if self.view_eol { 1 } else { 0 }, 0);
        ed.send(SCI_SETCARETLINEVISIBLE, 1, 0);
        ed.send(SCI_SETSCROLLWIDTHTRACKING, 1, 0);
        ed.send(SCI_SETSCROLLWIDTH, 1, 0);
        self.scroll_width_fit.set(Some(self.text_length()));

        self.apply_line_number_width();

        // Multi-cursor and rectangular (column) selection.
        ed.send(SCI_SETMULTIPLESELECTION, 1, 0);
        ed.send(SCI_SETADDITIONALSELECTIONTYPING, 1, 0);
        ed.send(SCI_SETRECTANGULARSELECTIONMODIFIER, SCMOD_ALT, 0);

        ed.send(
            SCI_SETAUTOMATICFOLD,
            (SC_AUTOMATICFOLD_SHOW | SC_AUTOMATICFOLD_CLICK | SC_AUTOMATICFOLD_CHANGE) as usize,
            0,
        );

        ed.send(SCI_SETMARGINTYPEN, 2, SC_MARGIN_SYMBOL);
        ed.send(SCI_SETMARGINMASKN, 2, SC_MASK_FOLDERS);
        ed.send(
            SCI_SETMARGINWIDTHN,
            2,
            ((16.0 * scale).round() as isize).max(12),
        );
        ed.send(SCI_SETMARGINSENSITIVEN, 2, 1);

        let markers: [(usize, isize); 7] = [
            (SC_MARKNUM_FOLDEREND, SC_MARK_BOXPLUSCONNECTED),
            (SC_MARKNUM_FOLDEROPENMID, SC_MARK_BOXMINUSCONNECTED),
            (SC_MARKNUM_FOLDERMIDTAIL, SC_MARK_TCORNER),
            (SC_MARKNUM_FOLDERTAIL, SC_MARK_LCORNER),
            (SC_MARKNUM_FOLDERSUB, SC_MARK_VLINE),
            (SC_MARKNUM_FOLDER, SC_MARK_BOXPLUS),
            (SC_MARKNUM_FOLDEROPEN, SC_MARK_BOXMINUS),
        ];
        let palette = style::palette(dark);
        ed.send(SCI_SETFOLDMARGINCOLOUR, 1, palette.margin_bg as isize);
        ed.send(SCI_SETFOLDMARGINHICOLOUR, 1, palette.margin_bg as isize);
        for (marker, symbol) in markers {
            ed.send(SCI_MARKERDEFINE, marker, symbol);
            ed.send(SCI_MARKERSETFORE, marker, palette.margin_fg as isize);
            ed.send(SCI_MARKERSETBACK, marker, palette.margin_bg as isize);
        }

        ed.send(SCI_COLOURISE, 0, -1);
    }

    fn apply_line_number_width(&self) {
        let width = if self.line_numbers {
            let digits = line_number_digits(self.line_count());
            self.line_number_digits.set(digits);
            let sample = "9".repeat(digits);
            self.ed
                .send_str(msg::SCI_TEXTWIDTH, msg::STYLE_LINENUMBER, &sample)
        } else {
            self.line_number_digits.set(0);
            0
        };
        self.ed.send(SCI_SETMARGINWIDTHN, 0, width);
    }

    /// Widens the line-number margin only when the line count gains a digit.
    pub fn fit_line_number_width(&self) {
        if self.line_numbers
            && self.line_number_digits.get() != line_number_digits(self.line_count())
        {
            self.apply_line_number_width();
        }
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.wrap = wrap;
        self.scroll_width_fit.set(None);
        self.ed.send(
            SCI_SETWRAPMODE,
            if wrap { msg::SC_WRAP_WORD } else { msg::SC_WRAP_NONE },
            0,
        );
    }

    pub fn set_whitespace(&mut self, show: bool) {
        self.whitespace = show;
        self.ed.send(SCI_SETVIEWWS, if show { 1 } else { 0 }, 0);
    }

    pub fn set_view_eol(&mut self, show: bool) {
        self.view_eol = show;
        self.ed.send(SCI_SETVIEWEOL, if show { 1 } else { 0 }, 0);
    }

    pub fn set_line_numbers(&mut self, show: bool) {
        self.line_numbers = show;
        self.apply_line_number_width();
    }

    /// Creates a fresh Scintilla document and makes it current. The shell keeps one reference.
    pub fn new_document(&mut self) -> isize {
        let doc = self.ed.send(SCI_CREATEDOCUMENT, 0, 0);
        self.ed.send(SCI_SETDOCPOINTER, 0, doc);
        self.styled = None;
        self.scroll_width_fit.set(None);
        doc
    }

    /// Switches the control to an existing document.
    pub fn use_document(&mut self, doc: isize) {
        self.ed.send(SCI_SETDOCPOINTER, 0, doc);
        self.styled = None;
        self.scroll_width_fit.set(None);
    }

    /// Releases the shell's reference to a document that is no longer shown.
    pub fn release_document(&self, doc: isize) {
        if doc != 0 {
            self.ed.send(SCI_RELEASEDOCUMENT, 0, doc);
        }
    }

    /// Replaces the document with `text` and resets the undo/save state.
    pub fn load_text(&mut self, text: &str) {
        let ed = self.ed;
        ed.set_text(text);
        ed.send(SCI_EMPTYUNDOBUFFER, 0, 0);

        // Keep the file's existing line ending style; default to CRLF for new text.
        let eol = if text.contains("\r\n") {
            SC_EOL_CRLF
        } else if text.contains('\n') {
            SC_EOL_LF
        } else if text.contains('\r') {
            SC_EOL_CR
        } else {
            SC_EOL_CRLF
        };
        ed.send(SCI_SETEOLMODE, eol as usize, 0);
        ed.send(SCI_SETSAVEPOINT, 0, 0);
        ed.send(SCI_COLOURISE, 0, -1);
        ed.send(SCI_GOTOPOS, 0, 0);
        self.scroll_width_fit.set(None);
    }

    /// Fits the horizontal scroll range to the text. Scintilla starts with a 2000px
    /// scroll width and only grows while tracking, which leaves a large empty range
    /// (and a misleading scrollbar thumb) on short or empty documents.
    pub fn fit_scroll_width(&self) {
        let len = self.text_length();
        if self.scroll_width_fit.get() == Some(len) {
            return;
        }
        self.scroll_width_fit.set(Some(len));
        self.ed.send(SCI_SETSCROLLWIDTH, 1, 0);
    }

    pub fn text(&self) -> String {
        self.ed.text()
    }

    pub fn text_length(&self) -> usize {
        self.ed.send(SCI_LENGTH, 0, 0).max(0) as usize
    }

    pub fn set_savepoint(&self) {
        self.ed.send(SCI_SETSAVEPOINT, 0, 0);
    }

    pub fn is_modified(&self) -> bool {
        self.ed.send(SCI_GETMODIFY, 0, 0) != 0
    }

    pub fn line_col(&self) -> (usize, usize) {
        let pos = self.ed.send(SCI_GETCURRENTPOS, 0, 0).max(0) as usize;
        let line = self
            .ed
            .send(SCI_LINEFROMPOSITION, pos, 0)
            .max(0) as usize;
        let column = self.ed.send(SCI_GETCOLUMN, pos, 0).max(0) as usize;
        (line, column)
    }

    pub fn line_count(&self) -> usize {
        self.ed.send(SCI_GETLINECOUNT, 0, 0).max(1) as usize
    }

    pub fn eol_name(&self) -> &'static str {
        match self.ed.send(SCI_GETEOLMODE, 0, 0) {
            0 => "Windows (CR LF)",
            1 => "Macintosh (CR)",
            2 => "Unix (LF)",
            _ => "Windows (CR LF)",
        }
    }

    pub fn overwrite(&self) -> bool {
        self.ed.send(SCI_GETOVERWRITE, 0, 0) != 0
    }

    pub fn selection(&self) -> (usize, usize) {
        let start = self.ed.send(SCI_GETSELECTIONSTART, 0, 0).max(0) as usize;
        let end = self.ed.send(SCI_GETSELECTIONEND, 0, 0).max(0) as usize;
        (start, end)
    }

    /// Returns the selection anchor and caret positions, preserving direction.
    pub fn selection_anchor_caret(&self) -> (usize, usize) {
        let anchor = self.ed.send(SCI_GETANCHOR, 0, 0).max(0) as usize;
        let caret = self.ed.send(SCI_GETCURRENTPOS, 0, 0).max(0) as usize;
        (anchor, caret)
    }

    /// Restores a selection saved by [`selection_anchor_caret`].
    pub fn restore_selection(&self, anchor: usize, caret: usize) {
        self.ed.send(SCI_SETSEL, anchor, caret as isize);
        self.ed.send(SCI_SCROLLCARET, 0, 0);
    }

    pub fn selected_text(&self) -> String {
        self.ed.selected_text()
    }

    /// Counts characters in `start..end` without copying the text out of Scintilla.
    pub fn selection_char_count(&self, start: usize, end: usize) -> usize {
        self.ed
            .send(SCI_COUNTCHARACTERS, start, end as isize)
            .max(0) as usize
    }

    pub fn select_range(&self, start: usize, end: usize) {
        self.ed.send(SCI_SETSEL, start, end as isize);
        self.ed.send(SCI_SCROLLCARET, 0, 0);
    }

    pub fn goto_line(&self, line: usize) {
        self.ed.send(SCI_GOTOLINE, line, 0);
        self.ed.send(SCI_SCROLLCARET, 0, 0);
    }

    pub fn undo(&self) {
        self.ed.send(SCI_UNDO, 0, 0);
    }

    pub fn redo(&self) {
        self.ed.send(SCI_REDO, 0, 0);
    }

    pub fn cut(&self) {
        self.ed.send(SCI_CUT, 0, 0);
    }

    pub fn copy(&self) {
        self.ed.send(SCI_COPY, 0, 0);
    }

    pub fn paste(&self) {
        self.ed.send(SCI_PASTE, 0, 0);
    }

    pub fn clear(&self) {
        self.ed.send(SCI_CLEAR, 0, 0);
    }

    pub fn select_all(&self) {
        self.ed.send(SCI_SELECTALL, 0, 0);
    }

    pub fn duplicate_line(&self) {
        self.ed.send(SCI_LINEDUPLICATE, 0, 0);
    }

    pub fn delete_line(&self) {
        self.ed.send(SCI_LINEDELETE, 0, 0);
    }

    pub fn move_lines_up(&self) {
        self.ed.send(SCI_MOVESELECTEDLINESUP, 0, 0);
    }

    pub fn move_lines_down(&self) {
        self.ed.send(SCI_MOVESELECTEDLINESDOWN, 0, 0);
    }

    pub fn transpose_line(&self) {
        self.ed.send(SCI_LINETRANSPOSE, 0, 0);
    }

    pub fn uppercase(&self) {
        self.ed.send(SCI_UPPERCASE, 0, 0);
    }

    pub fn lowercase(&self) {
        self.ed.send(SCI_LOWERCASE, 0, 0);
    }

    pub fn indent(&self) {
        self.ed.send(SCI_TAB, 0, 0);
    }

    pub fn outdent(&self) {
        self.ed.send(SCI_BACKTAB, 0, 0);
    }

    pub fn zoom_in(&self) {
        self.ed.send(SCI_ZOOMIN, 0, 0);
        self.apply_line_number_width();
        self.scroll_width_fit.set(None);
    }

    pub fn zoom_out(&self) {
        self.ed.send(SCI_ZOOMOUT, 0, 0);
        self.apply_line_number_width();
        self.scroll_width_fit.set(None);
    }

    pub fn zoom_reset(&self) {
        self.ed.send(SCI_SETZOOM, 0, 0);
        self.apply_line_number_width();
        self.scroll_width_fit.set(None);
    }

    /// Searches for `query` inside `start..end`. Returns the match range in document positions.
    pub fn find_match(&self, query: &str, flags: usize, start: usize, end: usize) -> Option<(usize, usize)> {
        let query = CString::new(query).ok()?;
        let end = end.max(start);
        self.ed.send(SCI_SETSEARCHFLAGS, flags, 0);
        self.ed.send(SCI_SETTARGETSTART, start, 0);
        self.ed.send(SCI_SETTARGETEND, end, 0);
        let found = self
            .ed
            .send(SCI_SEARCHINTARGET, query.as_bytes().len(), query.as_ptr() as isize);
        if found < 0 {
            return None;
        }
        let match_start = self.ed.send(SCI_GETTARGETSTART, 0, 0).max(0) as usize;
        let match_end = self.ed.send(SCI_GETTARGETEND, 0, 0).max(0) as usize;
        Some((match_start, match_end))
    }

    pub fn set_target(&self, start: usize, end: usize) {
        self.ed.send(SCI_SETTARGETSTART, start, 0);
        self.ed.send(SCI_SETTARGETEND, end, 0);
    }

    /// Replaces the current target range. Returns the number of bytes inserted,
    /// or `None` if `replacement` contains an interior NUL byte.
    pub fn replace_target(&self, replacement: &str, regex: bool) -> Option<usize> {
        let text = CString::new(replacement).ok()?;
        let message = if regex { SCI_REPLACETARGETRE } else { SCI_REPLACETARGET };
        Some(
            self.ed
                .send(message, text.as_bytes().len(), text.as_ptr() as isize)
                .max(0) as usize,
        )
    }

    pub fn target_end(&self) -> usize {
        self.ed.send(SCI_GETTARGETEND, 0, 0).max(0) as usize
    }

    /// Moves the child window onto `rect` (logical pixels). Returns whether it moved.
    pub fn set_rect(&mut self, rect: Rect, scale: f32) -> bool {
        let x = (rect.x * scale).round() as i32;
        let y = (rect.y * scale).round() as i32;
        let w = (rect.w * scale).round().max(1.0) as i32;
        let h = (rect.h * scale).round().max(1.0) as i32;
        let target = (x, y, w, h);
        if self.applied_rect == Some(target) {
            return false;
        }
        unsafe {
            let _ = SetWindowPos(
                self.ed.0,
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.applied_rect = Some(target);
        true
    }
}

/// Digits needed for line numbers in a document of `lines` lines (at least 2).
fn line_number_digits(lines: usize) -> usize {
    let mut digits = 1;
    let mut n = lines.max(1);
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits.max(2)
}

/// Sends a Scintilla message whose two arguments are NUL-terminated strings.
fn send_pair(ed: Editor, message: u32, key: &str, value: &str) {
    let key = CString::new(key).unwrap_or_default();
    let value = CString::new(value).unwrap_or_default();
    ed.send(message, key.as_ptr() as usize, value.as_ptr() as isize);
}
