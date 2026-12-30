//! Commands shared by the menus, toolbar, keyboard shortcuts and the embedded editor.

use std::path::PathBuf;

use cpui::Appearance;

/// The text encoding a document is saved with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8-BOM",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
        }
    }

    /// Decodes a file and detects its encoding from a byte order mark.
    pub fn decode(bytes: &[u8]) -> (String, Self) {
        if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            (String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom)
        } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            (decode_utf16(rest, true), Encoding::Utf16Le)
        } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            (decode_utf16(rest, false), Encoding::Utf16Be)
        } else {
            (String::from_utf8_lossy(bytes).into_owned(), Encoding::Utf8)
        }
    }

    /// Encodes text for saving, including the byte order mark when needed.
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf8Bom => {
                let mut out = Vec::with_capacity(text.len() + 3);
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
                out.extend_from_slice(text.as_bytes());
                out
            }
            Encoding::Utf16Le => {
                let mut out = Vec::with_capacity(text.len() * 2 + 2);
                out.extend_from_slice(&[0xFF, 0xFE]);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_le_bytes());
                }
                out
            }
            Encoding::Utf16Be => {
                let mut out = Vec::with_capacity(text.len() * 2 + 2);
                out.extend_from_slice(&[0xFE, 0xFF]);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
                out
            }
        }
    }
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// Everything the shell can ask the editor or window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    // File
    New,
    OpenFile,
    OpenPath(PathBuf),
    OpenFolderDialog,
    Reload,
    Save,
    SaveAs,
    SaveAll,
    CloseTab,
    CloseTabId(usize),
    CloseAll,
    Exit,
    OpenContainingFolder,
    // Edit
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    DuplicateLine,
    DeleteLine,
    MoveLineUp,
    MoveLineDown,
    TransposeLine,
    UpperCase,
    LowerCase,
    Indent,
    Outdent,
    // Search
    Find,
    FindNext,
    FindPrev,
    Replace,
    ReplaceOne,
    ReplaceAll,
    GotoLine,
    GotoLineSubmit,
    CloseFindBar,
    // View
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleWrap,
    ToggleWhitespace,
    ToggleEol,
    ToggleLineNumbers,
    ToggleSidebar,
    ToggleToolbar,
    ToggleFullscreen,
    ToggleAlwaysOnTop,
    // Encoding / language / appearance
    SetEncoding(Encoding),
    SetLanguage(&'static str),
    SetAppearance(Appearance),
    // Tabs
    NextTab,
    PrevTab,
    // Help
    About,
    Shortcuts,
}
