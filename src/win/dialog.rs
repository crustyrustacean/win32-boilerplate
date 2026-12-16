// src/win/dialog.rs
//
// Sub-system: the file dialogs. The floor's half of "which file?": the
// common dialogs' Open and Save boxes, returning a path as plain data.
//
// Public API, in full:
//
//   Which            Open or Save
//   choose(hwnd, which, current) -> Option<PathBuf>
//                    None when the user cancels; the dialog's own errors
//                    are logged and treated as a cancel
//
// [PAIN] #19: the filter is ONE string with a double null terminator -
// "Text\0*.txt\0All files\0*.*\0\0" - pairs of (description, pattern). A
// single-null-terminated string silently truncates the list; `w!` cannot
// express the embedded nulls, so the buffer is built by hand. And
// `lStructSize` must be exactly size_of::<OPENFILENAMEW>(): the dialog
// versions by it, and a wrong size fails with no visible symptom.
//
// [PAIN] #20: the dialog is MODAL and pumps messages, so WndProc re-enters
// while it is up - the most concrete case of [PAIN] #3. No borrow of the
// bundle may be live across `choose`; the caller (airlock.rs) snapshots
// what it needs as owned data first. Everything here is owned or copied.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PCWSTR, PWSTR};

/// Which common dialog to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    /// Open an existing file.
    Open,
    /// Save, prompting before an overwrite.
    Save,
}

/// The file buffer the dialog writes into. Wide characters; generous,
/// because the dialog fails outright if the path does not fit.
const MAX_PATH_UNITS: usize = 32 * 1024;

/// Shows the dialog. `current` pre-fills the file box (Save) and sets the
/// starting directory; `None` starts wherever the user last was.
pub(super) fn choose(
    hwnd: HWND,
    which: Which,
    current: Option<&std::path::Path>,
) -> Option<PathBuf> {
    // The filter: pairs of (description, pattern), double-null terminated.
    let filter: Vec<u16> = "Text files\0*.txt\0All files\0*.*\0\0"
        .encode_utf16()
        .collect();

    // The file box: pre-filled with the current name, if any.
    let mut file = vec![0u16; MAX_PATH_UNITS];
    if let Some(name) = current.and_then(|p| p.file_name()).and_then(|n| n.to_str()) {
        for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
            *slot = unit;
        }
    }

    let mut ofn = OPENFILENAMEW {
        // [PAIN] #19: the dialog versions by this size.
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR::from_raw(filter.as_ptr()),
        lpstrFile: PWSTR::from_raw(file.as_mut_ptr()),
        nMaxFile: MAX_PATH_UNITS as u32,
        // The default extension when the user types a bare name on Save.
        lpstrDefExt: windows::core::w!("txt"),
        Flags: match which {
            Which::Open => OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            Which::Save => OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        },
        ..Default::default()
    };

    // SAFETY: `ofn` is fully initialized, sized correctly, and every
    // pointer in it outlives the call. The dialog pumps messages
    // ([PAIN] #20); nothing is borrowed across it.
    let ok = unsafe {
        match which {
            Which::Open => GetOpenFileNameW(&mut ofn),
            Which::Save => GetSaveFileNameW(&mut ofn),
        }
    };
    if !ok.as_bool() {
        // FALSE is both "cancelled" and "failed". Tell them apart, so a
        // broken dialog is not mistaken for a change of mind.
        // SAFETY: plain query, no arguments.
        let err = unsafe { windows::Win32::UI::Controls::Dialogs::CommDlgExtendedError() };
        if err.0 != 0 {
            eprintln!("file dialog failed: CommDlgExtendedError = {:#x}", err.0);
        }
        return None;
    }

    // The dialog wrote a null-terminated path into `file`.
    let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}
