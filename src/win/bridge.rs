// src/win/bridge.rs
//
// Sub-system: the worker bridge. The one way work leaves the UI thread and
// its result comes back. The message loop is single-threaded, WndProc
// blocks the whole window, and there is no async runtime: anything slow
// runs on a std::thread and posts its result home as a message.
//
// Public API, in full:
//
//   MSG_DONE      the message a finished job posts (WM_APP + 1)
//   spawn(hwnd, job)   run `job` on a worker; its Result is delivered
//                      as MSG_DONE's lParam (see below)
//   take(lparam) -> Option<Result<String>>    the arm's half: reclaim it
//
// [PAIN] #22: ownership crosses a C boundary as a raw pointer in an
// LPARAM. This is the WM_NCCREATE parking dance again, by design: the
// worker boxes the result, `Box::into_raw` makes it a pointer, PostMessage
// carries it, and the arm MUST `take` it - which frees the box even when
// the bundle is gone and the result is refused. Two hazards, named:
//
//   (a) A message can arrive after WM_NCDESTROY. The arm still frees the
//       box; it just has no state to deliver to.
//   (b) PostMessageW to a destroyed window fails, and the box leaks.
//       Bounded: one box per in-flight job, at shutdown only. Said out
//       loud rather than hidden behind an Arc<AtomicBool> handshake.
//
// The job is `FnOnce() -> Result<String> + Send + 'static`: today that is
// http::get plus a UTF-8 decode; the bridge neither knows nor cares.
// The result is String, not Vec<u8>, because the app decides what bytes
// MEAN - and a fetch that is not text is a failure the app should hear
// about as a classified incident, not a buffer it cannot read.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// The message a finished job posts. WM_APP and up are the application's
/// own range: no window class, no control, and nothing in the OS sends it.
pub(super) const MSG_DONE: u32 = WM_APP + 1;

/// What a finished job hands back: the SUBJECT it was about, and the
/// outcome. The subject comes along so the UI thread never has to
/// remember what it sent - the answer names itself, and a second job
/// of the same kind cannot be confused with the first (\[PAIN] #42].
pub(super) struct Outcome {
    /// What was asked for - the URL, for a fetch. Already the user's text.
    pub subject: String,
    /// The text that came back, or the failure in the user's words.
    /// The bridge is generic on purpose: it knows how to run something
    /// elsewhere and bring the result back, not what the result means.
    /// `http::get`'s typed error is rendered to words at the spawn site.
    pub result: std::result::Result<String, String>,
}

/// A job: runs on a worker, produces an `Outcome`.
pub(super) type Job = Box<dyn FnOnce() -> Outcome + Send + 'static>;

/// Runs `job` on a worker thread and posts its result to `hwnd` as
/// MSG_DONE. Returns immediately.
pub(super) fn spawn(hwnd: HWND, job: Job) {
    // HWND is a raw pointer in a newtype, so it is not `Send`: the closure
    // cannot capture it. Carry it as the isize it always was underneath
    // and rebuild it on the worker - the handle is a plain number as far
    // as the OS is concerned, and the window outlives the post (or the
    // post fails harmlessly, [PAIN] #22b).
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        let result = job();
        // A fresh box; ownership passes to the message, and the arm's
        // `take` is the only thing that frees it.
        let raw = Box::into_raw(Box::new(result));
        // SAFETY: plain Win32 call. On failure the box leaks ([PAIN] #22b).
        let _ = unsafe {
            PostMessageW(
                Some(HWND(hwnd as *mut _)),
                MSG_DONE,
                Default::default(),
                LPARAM(raw as isize),
            )
        };
    });
}

/// The arm's half of [PAIN] #22: reclaims the result from MSG_DONE's
/// lParam, freeing the box. Call it for every MSG_DONE, deliverable or
/// not - or the box leaks.
///
/// SAFETY: `lparam` must be exactly the value a `spawn`ed worker posted,
/// and `take` must be called exactly once per message.
pub(super) unsafe fn take(lparam: LPARAM) -> Option<Outcome> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: from Box::into_raw in `spawn`; freed here, once.
    Some(*unsafe { Box::from_raw(lparam.0 as *mut Outcome) })
}
