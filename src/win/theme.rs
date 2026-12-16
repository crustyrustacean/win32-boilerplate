// src/win/theme.rs
//
// Sub-system: the theme probes. The floor's half of theming: read the
// user's settings as PLAIN DATA (`ThemeChoice`), and set the window
// chrome. The app layer decides what the choices mean (app.rs owns the
// palettes and `theme_for`); nothing here returns a color.
//
// Public API, in full:
//
//   read()         - the user's preference, as `app::ThemeChoice`
//   set_dark_mode  - dark title bar; best-effort, ignores old builds
//
// [PAIN] #14: the theme booleans live in the registry, at
// HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize -
// `AppsUseLightTheme` (apps) and `SystemUsesLightTheme` (shell). There is
// no friendlier exported Win32 call; the WinRT alternative (`UISettings`)
// needs a COM apartment this starter deliberately does not create.
//
// [PAIN] #15: `WM_SETTINGCHANGE`'s lParam is a masquerading pointer: at
// 0x001A it points at UTF-16 text naming the setting that changed
// ("ImmersiveColorSet" for a theme flip) - a contract Microsoft's own
// samples read. See airlock.rs.
//
// The read is the ordinary choreography ([PAIN] #4's territory):
// RegGetValueW with RRF_RT_REG_DWORD, out-pointers sized before the call.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};
use windows::core::PCWSTR;

use crate::app::ThemeChoice;

/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`.
/// [PAIN] #14: this path IS the supported API for the light/dark choice.
const PERSONALIZE: PCWSTR =
    windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// Reads the user's theme-related settings. Defaults to light on ANY
/// failure: the API can fail (old Windows, stripped key) and the fallback
/// must be silent, not a dialog at startup.
pub fn read() -> ThemeChoice {
    let dark = read_dword(windows::core::w!("AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(false);
    let high_contrast = high_contrast_on();
    // In High Contrast the palette is the USER's, from Windows' own
    // settings - they chose those colors for a reason. Read them while
    // HC is on; `None` otherwise (and the app uses its own palettes).
    let system = high_contrast.then(system_palette);
    ThemeChoice {
        dark,
        high_contrast,
        system,
    }
}

/// The user's High Contrast colors, mapped onto the app's palette.
///
/// The mapping is the floor's to make because it is about WINDOWS' color
/// roles, not about what the app wants: the window is COLOR_WINDOW, its
/// text COLOR_WINDOWTEXT, the header is the "button face" chrome with
/// its own text, and the marker is the highlight (the one color HC users
/// expect to stand out). [PAIN] #8 again: GetSysColor returns a COLORREF,
/// which is 0x00BBGGRR - blue first.
fn system_palette() -> crate::app::Theme {
    use crate::app::{Rgba, Theme};
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
    };
    let rgba = |index| {
        // SAFETY: plain Win32 call; cannot fail (returns a color for any index).
        let c = unsafe { GetSysColor(index) };
        Rgba(
            (c & 0xFF) as u8,
            ((c >> 8) & 0xFF) as u8,
            ((c >> 16) & 0xFF) as u8,
            255,
        )
    };
    Theme {
        paper: rgba(COLOR_WINDOW),
        ink: rgba(COLOR_WINDOWTEXT),
        header: rgba(COLOR_BTNFACE),
        header_text: rgba(COLOR_BTNTEXT),
        marker: rgba(COLOR_HIGHLIGHT),
    }
}

/// Sets the window chrome (title bar / caption) to dark. Best-effort: the
/// attribute is Windows 10 1809+; older builds return an error and are
/// deliberately ignored, because a light title bar on a dark window is a
/// cosmetic flaw, not a failed launch.
pub(super) fn set_dark_mode(hwnd: windows::Win32::Foundation::HWND, dark: bool) {
    let value = windows::core::BOOL::from(dark);
    // SAFETY: plain Win32 call; `value` outlives the call.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE, // 20; pre-1809 builds wanted 19
            std::ptr::from_ref(&value).cast(),
            std::mem::size_of::<windows::core::BOOL>() as u32,
        );
    }
}

/// One DWORD from the Personalize key, by value name.
fn read_dword(name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: out-pointers are sized correctly; HKEY_CURRENT_USER is
    // implicit, and the call does not touch the file system.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&mut size),
        )
    };
    (err == ERROR_SUCCESS).then_some(value)
}

/// True when the user's High Contrast mode is on.
fn high_contrast_on() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        dwFlags: Default::default(),
        lpszDefaultScheme: windows::core::PWSTR::null(),
    };
    // SAFETY: `hc` is a valid out-struct, sized by cbSize, as the API
    // requires; SPI_GETHIGHCONTRAST writes dwFlags and nothing else.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            0,
            Some(std::ptr::from_mut(&mut hc).cast()),
            Default::default(),
        )
    };
    ok.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}
