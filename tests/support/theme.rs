//! The user's "app mode" (Settings > Personalize > Colors > Choose your
//! mode), as the app reads it - and a guard that puts it back.
//!
//! `HKCU\...\Themes\Personalize\AppsUseLightTheme`: 1 light, 0 dark. The
//! theme scenario flips it under a running window, and the desktop is the
//! user's: a scenario that panics mid-flip must not leave them in the
//! wrong mode. `AppModeGuard` is the restore, on every path.

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetValueExW,
};
use windows::core::PCWSTR;

const PERSONALIZE: PCWSTR =
    windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const APPS_USE_LIGHT_THEME: PCWSTR = windows::core::w!("AppsUseLightTheme");

/// `Some(true)` light, `Some(false)` dark, `None` if the value is not set
/// on this machine - in which case the scenario skips.
pub fn app_mode_light() -> Option<bool> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: out-pointers are sized correctly; HKEY_CURRENT_USER is
    // implicit; the call does not touch the file system.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            APPS_USE_LIGHT_THEME,
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&mut size),
        )
    };
    (err == windows::Win32::Foundation::ERROR_SUCCESS).then_some(value != 0)
}

/// Sets the mode. Windows does NOT broadcast a change for a programmatic
/// write - the scenario must, see `broadcast_change`.
pub fn set_app_mode_light(light: bool) -> super::Result<()> {
    use windows::Win32::System::Registry::{KEY_SET_VALUE, RegCloseKey, RegOpenKeyExW};
    // SAFETY: the key is opened, written, and closed in this scope; the
    // data pointer is a u32 passed as exactly 4 bytes.
    unsafe {
        let mut key = HKEY::default();
        let err = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if err != windows::Win32::Foundation::ERROR_SUCCESS {
            return Err(super::Failure(format!("opening Personalize: {err:?}")));
        }
        let value: u32 = light.into();
        let bytes = value.to_le_bytes();
        let err = RegSetValueExW(key, APPS_USE_LIGHT_THEME, None, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(key);
        (err == windows::Win32::Foundation::ERROR_SUCCESS)
            .then_some(())
            .ok_or_else(|| super::Failure(format!("setting AppsUseLightTheme: {err:?}")))
    }
}

/// Announces the change the way Windows does: `WM_SETTINGCHANGE` with
/// "ImmersiveColorSet", broadcast to every top-level window. This is the
/// ONLY way the running app learns of a programmatic write - the
/// `WM_SETTINGCHANGE` arm in the airlock re-reads the registry on it.
/// `[PAIN] #15`: `lParam` is a POINTER to the UTF-16 text, not the text.
/// `SMTO_ABORTIFHUNG` so one hung window on the desktop cannot hang the
/// harness; the timeout bounds the whole broadcast.
pub fn broadcast_change() {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let text: Vec<u16> = "ImmersiveColorSet".encode_utf16().chain(Some(0)).collect();
    // SAFETY: `text` is null-terminated and outlives the call; every
    // other argument is a constant.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(text.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            3000,
            None,
        );
    }
}

/// Restores the app mode to what it was when constructed. `None` when the
/// value is not set - the scenario skips, and a `None` guard does nothing.
pub struct AppModeGuard {
    original: Option<bool>,
}

impl AppModeGuard {
    pub fn capture() -> Self {
        Self {
            original: app_mode_light(),
        }
    }

    /// The scenario cannot run without a value to flip and restore.
    pub fn original(&self) -> Option<bool> {
        self.original
    }
}

impl Drop for AppModeGuard {
    fn drop(&mut self) {
        if let Some(light) = self.original {
            let _ = set_app_mode_light(light);
            // Announce it, or every app left running - the user's own
            // scratchpad, say - keeps painting the scenario's mode.
            broadcast_change();
        }
    }
}
