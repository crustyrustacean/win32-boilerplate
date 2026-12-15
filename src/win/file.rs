// src/win/file.rs
//
// Sub-system: file I/O. The floor's half: the only code in the crate that
// touches the disk. The app decides WHICH text and WHICH path (app.rs,
// `handle_load` / `handle_save_done`); this module moves the bytes.
//
// Public API, in full:
//
//   read(path)   -> Result<String>   UTF-8 text
//   write(path, text) -> Result<()>
//
// `std::fs`, on purpose: no unsafe, and honest at this scale. The reads
// block the UI thread - which is fine for a file a human just chose, and
// is the thing the worker-thread bridge (arriving with networking) exists
// to fix when it stops being fine.
//
// Encoding is UTF-8 or an error. BOM handling, CRLF policy, and fallback
// to the system code page are Notepad-grade concerns, deferred: the
// README's Directions say so.

use std::path::Path;

/// The failure, classified where it happens. The std error is consumed
/// here and its kind carried as plain data: by the time it reaches the
/// airlock it would be a `windows_core::Error` with the kind lost, and the
/// app could not word it.
pub(super) type Failure = std::io::ErrorKind;

/// Reads a UTF-8 text file.
pub(super) fn read(path: &Path) -> Result<String, Failure> {
    std::fs::read_to_string(path).map_err(|e| e.kind())
}

/// Writes `text` to `path` as UTF-8, creating or truncating it.
pub(super) fn write(path: &Path, text: &str) -> Result<(), Failure> {
    std::fs::write(path, text).map_err(|e| e.kind())
}
