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

/// The decoded contents of a file, along with whether decoding lost information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    pub encoding: Encoding,
    /// True when the bytes are not valid in the detected encoding (for example
    /// ANSI/GBK text, malformed UTF-16, or a binary file). Callers should refuse
    /// to load such a file rather than overwrite it on save.
    pub lossy: bool,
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
    pub fn decode(bytes: &[u8]) -> DecodedText {
        if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            let (text, lossy) = decode_utf8(rest);
            DecodedText {
                text,
                encoding: Encoding::Utf8Bom,
                lossy,
            }
        } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            let (text, lossy) = decode_utf16(rest, true);
            DecodedText {
                text,
                encoding: Encoding::Utf16Le,
                lossy,
            }
        } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            let (text, lossy) = decode_utf16(rest, false);
            DecodedText {
                text,
                encoding: Encoding::Utf16Be,
                lossy,
            }
        } else {
            let (text, lossy) = decode_utf8(bytes);
            DecodedText {
                text,
                encoding: Encoding::Utf8,
                lossy,
            }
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

fn decode_utf8(bytes: &[u8]) -> (String, bool) {
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            // A NUL byte in valid UTF-8 means the file is almost certainly binary.
            let lossy = text.contains('\0');
            (text.to_string(), lossy)
        }
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> (String, bool) {
    if bytes.len() % 2 != 0 {
        return (String::new(), true);
    }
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
    match String::from_utf16(&units) {
        Ok(text) => {
            let lossy = text.contains('\0');
            (text, lossy)
        }
        Err(_) => (String::from_utf16_lossy(&units), true),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_bom_encodings() {
        let text = "Hello\r\n中文 😀\r\n";
        for encoding in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let bytes = encoding.encode(text);
            let decoded = Encoding::decode(&bytes);
            assert_eq!(decoded.text, text);
            assert_eq!(decoded.encoding, encoding);
            assert!(!decoded.lossy);
        }
    }

    #[test]
    fn decodes_empty_file() {
        let decoded = Encoding::decode(&[]);
        assert_eq!(decoded.text, "");
        assert_eq!(decoded.encoding, Encoding::Utf8);
        assert!(!decoded.lossy);
    }

    #[test]
    fn flags_invalid_utf8_as_lossy() {
        // GBK-encoded "你好" is not valid UTF-8.
        let decoded = Encoding::decode(&[0xC4, 0xE3, 0xBA, 0xC3]);
        assert!(decoded.lossy);
        assert!(decoded.text.contains('\u{FFFD}'));
    }

    #[test]
    fn flags_nul_bytes_as_binary() {
        let decoded = Encoding::decode(b"abc\0def");
        assert!(decoded.lossy);
    }

    #[test]
    fn flags_odd_length_utf16_as_lossy() {
        let decoded = Encoding::decode(&[0xFF, 0xFE, 0x41, 0x00, 0x20]);
        assert!(decoded.lossy);
        assert_eq!(decoded.encoding, Encoding::Utf16Le);
    }

    #[test]
    fn flags_lone_surrogate_as_lossy() {
        let decoded = Encoding::decode(&[0xFF, 0xFE, 0x00, 0xD8]);
        assert!(decoded.lossy);
        assert_eq!(decoded.encoding, Encoding::Utf16Le);
    }
}
