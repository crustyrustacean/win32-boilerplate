// ---------------------------------------------------------------------------
// SUB-SYSTEM: the application icon
//
// The icon is a RESOURCE, compiled into the executable by build.rs from
// res/app.rc, and this module is the only code that loads it. Two
// consumers share it: Explorer, the taskbar pin and "Open with" read the
// first icon resource in the .exe for the FILE, and the window class
// reads the same one for the title bar and the taskbar button. One
// resource, two readers, one ID.
//
// PUBLIC API, in full:
//
//   IDI_APP   - the resource ID. Must match `#define IDI_APP` in
//               res/app.rc: the one integer two files must agree on.
//   load      - the icon at a size, from this module's resources.
//
// The .ico (assets/icon.ico) holds a drawing PER SIZE, so each size
// Windows asks for is loaded from its own entry and never scaled: the
// 16px entry is drawn bold because a 16px title bar is where the icon
// is seen most.
//
// THE ICON HERE IS A PLACEHOLDER - a dashed frame and a pencil, on
// purpose. To make the app yours: replace assets/icon.svg (48px and up)
// and assets/icon-small.svg (16-32px) with your own drawings, run
// `bash tools/render-icon.sh`, rebuild. Nothing in this file changes.
//
// [PAIN] #47: LoadImageW's `name` is a PCWSTR, but for a resource
// made from an integer ID it is MAKEINTRESOURCE(i) - the integer AS the
// pointer's value, not a string at that address. There is no helper in
// the windows crate; `PCWSTR(id as usize as *const u16)` is the idiom.
//
// [PAIN] #48: WM_GETICON reports only WINDOW-level icons (set with
// WM_SETICON) and returns 0 for a class icon - by design. A test that
// wants to know whether the class has one reads GCLP_HICON /
// GCLP_HICONSM - which is what the e2e harness does.
// ---------------------------------------------------------------------------

use windows::Win32::Foundation::HMODULE;
use windows::Win32::UI::WindowsAndMessaging::{HICON, IMAGE_ICON, LR_SHARED, LoadImageW};
use windows::core::{PCWSTR, Result};

/// The icon's resource ID. Must match `#define IDI_APP` in res/app.rc -
/// the one integer two files must agree on; the .rc's comment says so too.
pub const IDI_APP: u16 = 1;

/// The icon `id` from this module's resources, at `size` px, square.
///
/// `LR_SHARED`: the system caches the handle and keeps it for the life
/// of the module, like the class cursor - so nothing here destroys it,
/// and two loads of the same size return the same handle.
pub fn load(hinstance: HMODULE, id: u16, size: i32) -> Result<HICON> {
    let name = PCWSTR(id as usize as *const u16);
    // SAFETY: `hinstance` is this process's module; `name` is a
    // MAKEINTRESOURCE integer the resource compiler bound; LR_SHARED makes
    // the handle the system's to keep, so nothing here destroys it.
    let handle = unsafe {
        LoadImageW(
            Some(hinstance.into()),
            name,
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
    }?;
    Ok(HICON(handle.0))
}
