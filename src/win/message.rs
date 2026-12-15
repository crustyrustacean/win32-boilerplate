// src/win/message.rs
//
// Sub-system: the message box. The floor's half of error reporting: show
// an `AppError` the app has already worded.
//
// Public API, in full:
//
//   show(hwnd, &AppError)   - one button (OK); returns when dismissed
//
// [PAIN] #21: MessageBoxW is THE canonical message pump - it runs its own
// loop until dismissed, so WndProc re-enters while the box is up (the
// case [PAIN] #3 was written about). The design makes this safe by
// construction: an AppError is owned data (`Effect::Report` carries it by
// value), the handler's borrow ended before `execute` ran, and nothing
// here touches the bundle. Any future variant that must READ the answer
// (a Yes/No prompt) returns the answer as owned data too - never a
// callback into the state.

use windows::core::HSTRING;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MESSAGEBOX_STYLE,
};

use crate::app::{AppError, Severity};

/// Shows the message; one button, so the answer is not interesting.
pub(super) fn show(hwnd: HWND, error: &AppError) {
    // SAFETY: plain Win32 call; the strings live for the call, and the
    // box pumps messages - but nothing is borrowed across it ([PAIN] #21).
    let _ = unsafe {
        MessageBoxW(
            Some(hwnd),
            &HSTRING::from(error.message.as_str()),
            &HSTRING::from(error.title.as_str()),
            style(error.severity),
        )
    };
}

fn style(severity: Severity) -> MESSAGEBOX_STYLE {
    let icon = match severity {
        Severity::Error => MB_ICONERROR,
        Severity::Warning => MB_ICONWARNING,
    };
    MB_OK | icon | MB_SETFOREGROUND
}
