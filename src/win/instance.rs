// ---------------------------------------------------------------------------
// SUB-SYSTEM: single instance (the floor's half of "one app, one window")
//
// Launching the app a second time - from Explorer, from "Open with", from
// a shortcut - should focus the window that is already open and, if a
// file was passed, open it THERE, not start a second process with a second
// window. This module is that handoff. It has two halves, run in order:
//
// PUBLIC API
//   instance::claim()  -> Claim        call first thing in run(). Either
//                                        this process is the first
//                                        (`Claim::First`, and the mutex is
//                                        held until the process exits) or
//                                        it is not (`Claim::Second(path)`:
//                                        the launch argument, if any)
//   instance::handoff(path)            a Second calls this: find the First's
//                                        window and send it the path. Then
//                                        the Second exits.
//
// The mechanism is two Win32 facts:
//
// - A NAMED MUTEX is the standard "is one already running" probe:
//   CreateMutexW returns ERROR_ALREADY_EXISTS in every process after the
//   first. The kernel closes it when the process exits, so a crash does
//   not leave a stale "running" flag - which is why a lock file is the
//   wrong tool here.
//
// - WM_COPYDATA is THE sanctioned way to send bytes to another process's
//   window: Windows copies the buffer across the process boundary for the
//   duration of the call, so - for once in this codebase - the pointer in
//   lParam is genuinely valid where it lands. The receiver's arm is in
//   win/airlock.rs. It is a SendMessage (synchronous), not a Post: the
//   sender must wait for the receiver to finish reading the buffer.
//
// The window is found by CLASS name, not title: the title is the document
// ("notes.txt*"), the class is the app.
//
// [PAIN] #31: COPYDATASTRUCT lives in Win32::System::DataExchange, not in
// UI::WindowsAndMessaging with WM_COPYDATA - its own Cargo feature. The
// compiler finds it; memory does not.
// ---------------------------------------------------------------------------

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SendMessageW, SetForegroundWindow, WM_COPYDATA,
};

/// Whether this process is the one that runs the window.
pub enum Claim {
    /// No other instance: run the window. The mutex handle is held for
    /// the life of the process; dropping it would let a third launch in.
    First(#[allow(dead_code)] HANDLE),
    /// Another instance is running. Do not make a window; hand off and exit.
    Second,
}

/// The name of the mutex and the window class: one app, one of each.
const CLASS: PCWSTR = w!("RustWin32Boilerplate");
const MUTEX: PCWSTR = w!("Local\\RustWin32Boilerplate.SingleInstance");

/// Call before anything else in `run()`.
pub fn claim() -> Claim {
    // SAFETY: plain Win32 call; no security attributes; not initially owned
    // (ownership is not what is being asked - existence is).
    match unsafe { CreateMutexW(None, false, MUTEX) } {
        Ok(handle) => {
            // CreateMutexW succeeds even when the mutex already existed; the
            // error code says which. (GetLastError semantics: the Result
            // carries it.)
            // SAFETY: plain Win32 call; reads the thread's last error.
            if unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS {
                Claim::Second
            } else {
                Claim::First(handle)
            }
        }
        Err(_) => {
            // Cannot even ask: the honest choice is to run as the first
            // rather than refuse to start.
            Claim::First(HANDLE::default())
        }
    }
}

/// A `Second` sends `path` to the `First`'s window and asks it forward.
/// Returns false if no window was found (the First is mid-shutdown, say):
/// the caller may then choose to run as a First after all.
pub fn handoff(path: Option<&std::path::Path>) -> bool {
    // SAFETY: plain Win32 call.
    let Ok(hwnd) = (unsafe { FindWindowW(CLASS, PCWSTR::null()) }) else {
        return false;
    };
    let Some(path) = path else {
        // Nothing to open: just bring the First forward.
        // SAFETY: plain Win32 call on a window we just found.
        let _ = unsafe { SetForegroundWindow(hwnd) };
        return true;
    };
    // UTF-8 across the boundary; the receiver decodes it. (A path the
    // user can type is UTF-16 natively; the lossy step is the one place
    // an unpaired surrogate would be replaced, and that is a name no
    // dialog produced.)
    let mut bytes: Vec<u8> = path.to_string_lossy().as_bytes().to_vec();
    bytes.push(0);
    let data = COPYDATASTRUCT {
        dwData: 1, // COPYDATA_OPEN_PATH in airlock.rs - the receiver checks it
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    // SAFETY: `data` and `bytes` outlive the call; WM_COPYDATA copies the
    // buffer before returning, which is why this is a Send, not a Post.
    let _ = unsafe {
        SendMessageW(
            hwnd,
            WM_COPYDATA,
            Some(WPARAM(0)),
            Some(LPARAM(&data as *const COPYDATASTRUCT as isize)),
        )
    };
    // SAFETY: as above.
    let _ = unsafe { SetForegroundWindow(hwnd) };
    true
}
