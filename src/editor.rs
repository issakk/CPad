//! Scintilla child window embedded in the CPUI window.

use std::ffi::CString;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};

use cpui::{Rect, Waker};
use lbf_editor::languages::Lang;
use lbf_editor::{Editor, languages, msg, style};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWL_STYLE, GWLP_WNDPROC, GetWindowLongPtrW, SetWindowLongPtrW,
    SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, WNDPROC,
};

// Scintilla messages not all re-exported by lbf-editor's small msg module.
const SCI_SETSAVEPOINT: u32 = 2014;
const SCI_GETCURRENTPOS: u32 = 2008;
const SCI_GOTOPOS: u32 = 2025;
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
const SCI_SETMARGINMASKN: u32 = 2244;
const SCI_SETMARGINSENSITIVEN: u32 = 2246;
const SCI_SETWRAPMODE: u32 = 2268;
const SCI_SETSCROLLWIDTHTRACKING: u32 = 2516;
const SCI_SETMULTIPLESELECTION: u32 = 2563;
const SCI_SETADDITIONALSELECTIONTYPING: u32 = 2565;
const SCI_SETRECTANGULARSELECTIONMODIFIER: u32 = 2598;
const SCI_SETAUTOMATICFOLD: u32 = 2663;
const SCI_COLOURISE: u32 = 4003;
const SCI_SETPROPERTY: u32 = 4004;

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
const WM_CHAR: u32 = 0x0102;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_PASTE: u32 = 0x0302;

const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
}

static PENDING: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);
static OLD_PROC: AtomicIsize = AtomicIsize::new(0);

pub fn set_waker(waker: Waker) {
    if let Ok(mut slot) = WAKER.lock() {
        *slot = Some(waker);
    }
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

unsafe extern "system" fn editor_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_KEYDOWN => {
            if key_down(VK_CONTROL) {
                let vk = (wparam.0 & 0xFF) as u32;
                let command = match vk {
                    0x4E => Some(Command::New),  // N
                    0x4F => Some(Command::Open), // O
                    0x53 => Some(if key_down(VK_SHIFT) {
                        Command::SaveAs
                    } else {
                        Command::Save
                    }), // S
                    _ => None,
                };
                if let Some(command) = command {
                    push_command(command);
                    return LRESULT(0);
                }
            }
        }
        WM_CHAR => {
            let ch = (wparam.0 & 0xFF) as u32;
            if key_down(VK_CONTROL) && matches!(ch, 0x0E | 0x0F | 0x13) {
                // Character translations of Ctrl+N / Ctrl+O / Ctrl+S.
                return LRESULT(0);
            }
            wake_ui();
        }
        WM_KEYUP | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_COMMAND | WM_PASTE => wake_ui(),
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

/// The embedded Scintilla control.
pub struct ScintillaEditor {
    ed: Editor,
    styled: Option<(String, bool, u32)>,
    applied_rect: Option<(i32, i32, i32, i32)>,
}

impl ScintillaEditor {
    pub fn create(parent: HWND) -> Option<Self> {
        let ed = Editor::create(parent, 1)?;

        // Keep the parent from painting over the child window.
        unsafe {
            let parent_style = GetWindowLongPtrW(parent, GWL_STYLE);
            SetWindowLongPtrW(parent, GWL_STYLE, parent_style | WS_CLIPCHILDREN);

            let proc_ptr: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
                editor_proc;
            let previous = SetWindowLongPtrW(ed.0, GWLP_WNDPROC, proc_ptr as usize as isize);
            OLD_PROC.store(previous, Ordering::Relaxed);
        }

        let mut editor = Self {
            ed,
            styled: None,
            applied_rect: None,
        };
        editor.apply_style(&languages::PLAIN, false, 1.0);
        Some(editor)
    }

    pub fn hwnd(&self) -> HWND {
        self.ed.0
    }

    pub fn focus(&self) {
        unsafe {
            let _ = SetFocus(Some(self.ed.0));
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

    fn apply_style(&mut self, lang: &'static Lang, dark: bool, scale: f32) {
        let ed = self.ed;
        let font_size = ((11.0 * scale).round() as usize).max(8);

        // Set the lexer properties before applying the lexer so the first colourise
        // already computes fold levels.
        send_pair(ed, SCI_SETPROPERTY, "fold", "1");
        send_pair(ed, SCI_SETPROPERTY, "fold.compact", "0");
        style::apply(ed, lang, dark, "Consolas", font_size);

        ed.send(SCI_SETTABWIDTH, 4, 0);
        ed.send(SCI_SETINDENT, 4, 0);
        ed.send(SCI_SETUSETABS, 1, 0);
        ed.send(SCI_SETWRAPMODE, msg::SC_WRAP_NONE, 0);
        ed.send(SCI_SETCARETLINEVISIBLE, 1, 0);
        ed.send(SCI_SETSCROLLWIDTHTRACKING, 1, 0);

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
        for (marker, symbol) in markers {
            ed.send(SCI_MARKERDEFINE, marker, symbol);
            ed.send(SCI_MARKERSETFORE, marker, palette.margin_fg as isize);
            ed.send(SCI_MARKERSETBACK, marker, palette.margin_bg as isize);
        }

        ed.send(SCI_COLOURISE, 0, -1);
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
    }

    pub fn text(&self) -> String {
        self.ed.text()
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
            0 => "CRLF",
            1 => "CR",
            2 => "LF",
            _ => "CRLF",
        }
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

/// Sends a Scintilla message whose two arguments are NUL-terminated strings.
fn send_pair(ed: Editor, message: u32, key: &str, value: &str) {
    let key = CString::new(key).unwrap_or_default();
    let value = CString::new(value).unwrap_or_default();
    ed.send(message, key.as_ptr() as usize, value.as_ptr() as isize);
}
