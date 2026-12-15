// ---------------------------------------------------------------------------
// SUB-SYSTEM: message boxes (the floor's half of the error sub-system)
//
// The app words every message the user reads (app.rs: AppError); this
// module only shows it. It owns exactly one Win32 call and one landmine.
//
// PUBLIC API
//   show(hwnd, &AppError)            -> ()            acknowledge an error
//   ask(hwnd, &AppError)             -> Answer         a question needs an
//                                                     answer; Answer is
//                                                     plain data the app
//                                                     interprets (Yes / No /
//                                                     Cancel; X and Escape
//                                                     are Cancel)
//
// The landmine ([PAIN] #21): MessageBoxW RUNS A MESSAGE LOOP. While the
// box is up, WndProc keeps receiving messages - the menu works, clicks
// arrive, WM_PAINT runs - so nothing may borrow the app state across it.
// Everything here is owned data by construction: the AppError is passed by
// reference and copied into HSTRINGs before the call, and Answer is a
// plain enum returned by value.
// ---------------------------------------------------------------------------

use windows::core::HSTRING;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDNO, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING,
    MB_OK, MB_SETFOREGROUND, MB_YESNO, MB_YESNOCANCEL, MESSAGEBOX_STYLE,
};

use crate::app::{AppError, Question, Severity};

/// What the user answered, as plain data. The app decides what it means
/// (app.rs: handle_consent) - the floor only reports which button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    Yes,
    No,
    /// The third button of a Yes/No/Cancel question; also what the X and
    /// Escape mean for any question box.
    Cancel,
}

/// Shows the message; one button, so the answer is not interesting.
pub(super) fn show(hwnd: HWND, error: &AppError) {
    // SAFETY: plain Win32 call; the strings live for the call, and the
    // box pumps messages - but nothing is borrowed across it ([PAIN] #21).
    let _ = unsafe {
        MessageBoxW(
            Some(hwnd),
            &HSTRING::from(error.message.as_str()),
            &HSTRING::from(error.title.as_str()),
            style(error.severity, None),
        )
    };
}

/// Asks, and reports which button. [PAIN] #21 applies here too: the box
/// pumps, and a second request arriving while it is up is the app's
/// problem to refuse (app.rs: `pending`).
pub(super) fn ask(hwnd: HWND, error: &AppError) -> Answer {
    let question = error.question.unwrap_or(Question::YesNo);
    // SAFETY: as above.
    let answer = unsafe {
        MessageBoxW(
            Some(hwnd),
            &HSTRING::from(error.message.as_str()),
            &HSTRING::from(error.title.as_str()),
            style(error.severity, Some(question)),
        )
    };
    match answer {
        IDYES => Answer::Yes,
        IDNO => Answer::No,
        // Includes the X and Escape, which Windows reports as Cancel.
        _ => Answer::Cancel,
    }
}

fn style(severity: Severity, question: Option<Question>) -> MESSAGEBOX_STYLE {
    let icon = match severity {
        Severity::Error => MB_ICONERROR,
        Severity::Warning => MB_ICONWARNING,
        Severity::Question => MB_ICONQUESTION,
        Severity::Info => MB_ICONINFORMATION,
    };
    // No question: one button, acknowledge. A question: the buttons the
    // app asked for. (Only YesNo exists today; the arm is here so adding
    // a shape is a match failure, not a silent MB_OK.)
    let buttons = match question {
        None => MB_OK,
        Some(Question::YesNo) => MB_YESNO,
        Some(Question::YesNoCancel) => MB_YESNOCANCEL,
    };
    MB_SETFOREGROUND | icon | buttons
}
