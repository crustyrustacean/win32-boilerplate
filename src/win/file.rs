// src/win/file.rs
//
// Sub-system: file I/O. The floor's half: the only code in the crate that
// touches the disk. The app decides WHICH text and WHICH path (app.rs,
// `handle_load` / `handle_save_done`); this module moves the bytes.
//
// Public API, in full:
//
//   read(path)         -> Result<Text>   the decoded document
//   write(path, &Text) -> Result<()>     the encoded bytes
//   decode(bytes)      -> Result<Text>   pure; what read does
//   encode(&Text)      -> Vec<u8>        pure; what write does
//
// `std::fs`, on purpose: no unsafe, and honest at this scale. The reads
// block the UI thread - which is fine for a file a human just chose, and
// is the thing the worker-thread bridge (win/bridge.rs) exists to fix
// when it stops being fine.
//
// THE TEXT POLICY, stated once: in memory, a document is UTF-8, LF, no
// BOM. The floor translates at the edges.
//
//   read:   a UTF-8 BOM is stripped; CRLF and a lone CR become LF. The
//           file's line-ending style and BOM are REMEMBERED in `Text`, so
//           writing it back does not silently change the file.
//   write:  the remembered style is restored (CRLF for a file that had
//           CRLF; LF stays LF; a BOM if there was one). A new file gets
//           the Windows convention: CRLF, no BOM.
//
// Encoding is UTF-8 or an error: a UTF-16 file (Notepad's old default)
// reads as an error rather than a page of nulls. The right fix is a real
// encoding probe, which is Notepad-grade and deferred (README).

use std::path::Path;

/// The failure, classified where it happens. The std error is consumed
/// here and its kind carried as plain data: by the time it reaches the
/// airlock it would be a `windows_core::Error` with the kind lost, and the
/// app could not word it.
pub(super) type Failure = std::io::ErrorKind;

/// How a file's bytes were laid out, remembered from the read so the
/// write can put them back the way they were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineEndings {
    /// LF only (Unix, and most source files).
    Lf,
    /// CRLF (the Windows convention; what a new file gets).
    Crlf,
}

/// Everything about a file EXCEPT its text: how the bytes were laid out.
/// The floor keeps this (win/airlock.rs, `WindowBundle::file_layout`) so
/// that saving restores it - the app never sees it, because it is a fact
/// about bytes, not about meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    /// The line endings the file had. `Crlf` for a new file.
    pub line_endings: LineEndings,
    /// Whether the file began with a UTF-8 BOM.
    pub bom: bool,
}

impl Layout {
    /// A new file's layout: the Windows convention.
    pub const NEW: Layout = Layout {
        line_endings: LineEndings::Crlf,
        bom: false,
    };
}

impl Default for Layout {
    fn default() -> Self {
        Self::NEW
    }
}

/// A document as the floor sees it: the text (always LF, no BOM) plus
/// how the file it came from was laid out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Text {
    /// The text. UTF-8, LF line endings, no BOM - by construction.
    pub text: String,
    /// How the file was laid out.
    pub layout: Layout,
}

/// The UTF-8 BOM, as bytes.
const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Decodes file bytes by the policy above. Pure, so it is tested.
pub(super) fn decode(bytes: &[u8]) -> Result<Text, Failure> {
    let bom = bytes.starts_with(BOM);
    let body = if bom { &bytes[BOM.len()..] } else { bytes };
    let raw = std::str::from_utf8(body).map_err(|_| Failure::InvalidData)?;
    // A NUL is valid UTF-8 and never appears in a text file: its presence
    // means this is really UTF-16 (or binary) - Notepad's old default is
    // UTF-16LE, which decodes as "h\0i\0". Treat it as not-text.
    if raw.contains('\0') {
        return Err(Failure::InvalidData);
    }
    let line_endings = if raw.contains("\r\n") {
        LineEndings::Crlf
    } else {
        LineEndings::Lf
    };
    // CRLF -> LF first, then any lone CR (classic Mac) -> LF.
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    Ok(Text {
        text,
        layout: Layout { line_endings, bom },
    })
}

/// Encodes a document by the policy above. Pure, so it is tested.
pub(super) fn encode(doc: &Text) -> Vec<u8> {
    let mut out = Vec::with_capacity(doc.text.len() + 3);
    if doc.layout.bom {
        out.extend_from_slice(BOM);
    }
    match doc.layout.line_endings {
        LineEndings::Lf => out.extend_from_slice(doc.text.as_bytes()),
        LineEndings::Crlf => {
            for (i, line) in doc.text.split('\n').enumerate() {
                if i > 0 {
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(line.as_bytes());
            }
        }
    }
    out
}

/// Reads a UTF-8 text file by the policy above.
pub(super) fn read(path: &Path) -> Result<Text, Failure> {
    decode(&std::fs::read(path).map_err(|e| e.kind())?)
}

/// Writes the document to `path`, laid out the way it was read.
pub(super) fn write(path: &Path, doc: &Text) -> Result<(), Failure> {
    std::fs::write(path, encode(doc)).map_err(|e| e.kind())
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_bom_is_stripped_and_remembered() {
        let t = decode(b"\xEF\xBB\xBFhello").unwrap();
        assert_eq!(t.text, "hello");
        assert!(t.layout.bom);
        assert_eq!(t.layout.line_endings, LineEndings::Lf);
    }

    #[test]
    fn crlf_and_lone_cr_become_lf_and_crlf_is_remembered() {
        let t = decode(b"a\r\nb\rc").unwrap();
        assert_eq!(t.text, "a\nb\nc");
        assert_eq!(
            t.layout.line_endings,
            LineEndings::Crlf,
            "any CRLF means CRLF"
        );
        let lf = decode(b"a\nb").unwrap();
        assert_eq!(lf.layout.line_endings, LineEndings::Lf);
    }

    #[test]
    fn a_file_round_trips_byte_for_byte() {
        for bytes in [b"a\r\nb".as_slice(), b"a\nb", b"\xEF\xBB\xBFa\r\n"] {
            let t = decode(bytes).unwrap();
            assert_eq!(
                encode(&t),
                bytes,
                "read then write must not change the file"
            );
        }
    }

    #[test]
    fn a_new_file_is_crlf_without_bom() {
        let doc = Text {
            text: "a\nb".to_owned(),
            layout: Layout::NEW,
        };
        assert_eq!(encode(&doc), b"a\r\nb");
        assert!(!doc.layout.bom);
    }

    #[test]
    fn not_utf8_is_an_error_not_a_page_of_nulls() {
        // UTF-16LE "hi" - Notepad's old default. The honest answer is an
        // error the app can word, until a real encoding probe lands.
        assert!(decode(b"h\x00i\x00").is_err());
        assert!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]).is_err());
    }

    #[test]
    fn an_empty_file_is_empty() {
        let t = decode(b"").unwrap();
        assert_eq!(t.text, "");
        assert!(!t.layout.bom);
        assert_eq!(encode(&t), b"");
    }
}
