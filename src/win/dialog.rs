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
//   encode_filters   pure: the app's FILE_FILTERS as the buffer Win32 wants
//
// [PAIN] #19: the filter is ONE string with a double null terminator -
// "Text\0*.txt\0All files\0*.*\0\0" - pairs of (description, pattern). A
// single-null-terminated string silently truncates the list; `w!` cannot
// express the embedded nulls, so `encode_filters` builds the buffer from
// the app's data, unit by unit, with tests. And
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
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::app;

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

/// The dialog's filter list as the buffer Win32 wants ([PAIN] #19):
/// each (label, pattern) pair NUL-terminated, then one more NUL to end
/// the list. Built by walking the app's data; nothing here names a file
/// type.
fn encode_filters(filters: &[app::FileFilter]) -> Vec<u16> {
    let mut out = Vec::new();
    for f in filters {
        out.extend(f.label.encode_utf16());
        out.push(0);
        out.extend(f.pattern.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}
/// Shows the dialog. `current` pre-fills the file box (Save) and sets the
/// starting directory; `None` starts wherever the user last was.
pub(super) fn choose(
    hwnd: HWND,
    which: Which,
    current: Option<&std::path::Path>,
) -> Option<PathBuf> {
    // The filter list and the default extension: the app's data ([PAIN]
    // #19 for the encoding). Both are owned here, so they outlive the
    // pointers the dialog borrows.
    let filter = encode_filters(app::FILE_FILTERS);
    let def_ext = HSTRING::from(app::DEFAULT_EXT);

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
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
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

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::FileFilter;

    // encode_filters is the one place the dialog's filter string is
    // built, and the format is unforgiving ([PAIN] #19): pairs of
    // (label, pattern), each NUL-terminated, then ONE more NUL for the
    // list. These tests write the expected units out by hand.

    /// Two filters: four NUL-terminated runs, then the list's own NUL.
    #[test]
    fn two_filters_are_four_runs_and_a_double_terminator() {
        let filters = [
            FileFilter {
                label: "Text files",
                pattern: "*.txt",
            },
            FileFilter {
                label: "All files",
                pattern: "*.*",
            },
        ];
        let got = encode_filters(&filters);
        let want: Vec<u16> = "Text files\0*.txt\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
        assert_eq!(got, want);
        // The last two units are the terminator, whatever came before.
        assert_eq!(&got[got.len() - 2..], &[0, 0]);
    }

    /// One filter still gets the list terminator: label, NUL, pattern,
    /// NUL, NUL.
    #[test]
    fn one_filter_is_still_a_list() {
        let got = encode_filters(&[FileFilter {
            label: "Images",
            pattern: "*.png",
        }]);
        let want: Vec<u16> = "Images\0*.png\0\0".encode_utf16().collect();
        assert_eq!(got, want);
    }

    /// No filters: the list terminator alone - ONE NUL, because the
    /// contract is "each string NUL-terminated, then one more", and
    /// there are no strings. (The double NUL everyone remembers is
    /// "last string's NUL, then the list's"; with no strings there is
    /// only the list's.) Unreachable from the starter, honest anyway.
    #[test]
    fn no_filters_is_just_the_terminator() {
        assert_eq!(encode_filters(&[]), vec![0]);
    }

    /// The app's data, through the floor's encoder, is exactly the string
    /// the dialog was hand-built from before this was data. A change to
    /// FILE_FILTERS that is not deliberate fails here.
    #[test]
    fn the_starters_filters_encode_to_the_documented_string() {
        let got = encode_filters(app::FILE_FILTERS);
        let want: Vec<u16> = "Text files\0*.txt\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
        assert_eq!(got, want);
    }
}
