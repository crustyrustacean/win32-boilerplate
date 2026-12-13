// src/win/airlock.rs
//
// The window procedure: the one place the OS calls back into the app.
//
// [PAIN] #2: WndProc has no `self`. It is a bare C callback with no captured
// state, so the state is boxed, passed to CreateWindowExW as a pointer, and
// parked in the window's GWLP_USERDATA slot at WM_NCCREATE.
//
// [PAIN] #3: WndProc is reentrant. Calls such as MessageBox, menu tracking
// and window dragging pump messages and re-enter it on the same stack. A
// reference into the state held across such a call would be aliased.
//
// Rule: owned data crosses every boundary. Each arm copies what it needs out
// of the state, the borrow ends, and only then may anything that can pump
// messages run.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetWindowLongPtrW, PostQuitMessage, SetWindowLongPtrW, CREATESTRUCTW,
    GWLP_USERDATA, WM_DESTROY, WM_LBUTTONDOWN, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SIZE,
};

use super::paint;
use crate::app::{self, AppState, Effect};

/// The state pointer parked in the window.
///
/// Valid from WM_NCCREATE to WM_NCDESTROY, null outside that. A window's
/// messages arrive on one thread, so only one call is in progress at a time.
#[derive(Clone, Copy)]
struct StatePtr(*mut AppState);

impl StatePtr {
    /// [PAIN] #4: an isize claims to be a pointer, and nothing verifies it.
    fn get(hwnd: HWND) -> Self {
        // SAFETY: plain Win32 call.
        Self(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut AppState)
    }

    fn park(self, hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, self.0 as isize) };
    }

    fn unpark(hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    }

    fn is_null(&self) -> bool {
        self.0.is_null()
    }

    /// Runs `f` with the state if it is parked. `R` must not borrow from it.
    fn with<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: non-null, and valid for the lifetime documented above.
        Some(f(unsafe { &mut *self.0 }))
    }

    /// As `with`, but read-only: for taking a snapshot.
    fn read<R>(&self, f: impl FnOnce(&AppState) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: as `with`.
        Some(f(unsafe { &*self.0 }))
    }
}

/// The window procedure: a trampoline around a `Result`-returning body, so
/// handler code can use `?`.
///
/// SAFETY: must be the WndProc of a window created with a `*mut AppState`
/// from `Box::into_raw` as lpParam.
pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // The first message. Must fall through to DefWindowProcW: returning
        // early fails window creation, silently.
        // [PAIN] #4: lparam points at a CREATESTRUCTW carrying our pointer.
        // SAFETY: Win32 defines lparam as *const CREATESTRUCTW here.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        StatePtr(cs.lpCreateParams.cast::<AppState>()).park(hwnd);
    }

    // SAFETY: `state` is the pointer parked in `hwnd`.
    match unsafe { dispatch(hwnd, msg, wparam, lparam, StatePtr::get(hwnd)) } {
        Ok(result) => result,
        // A handler error is logged, then given the default handling.
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            // SAFETY: plain Win32 call.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Decodes one message, asks the app what it means, and executes the effect.
///
/// SAFETY: `state` must be the pointer parked in `hwnd`.
unsafe fn dispatch(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    state: StatePtr,
) -> windows::core::Result<LRESULT> {
    match msg {
        WM_PAINT => {
            // An owned snapshot: the borrow ends here, and `paint` then holds
            // no reference into the state.
            let frame = state.read(paint::frame);
            match frame {
                Some(frame) => paint::paint(hwnd, &frame)?,
                // No state yet. The region is still validated, or WM_PAINT
                // repeats forever.
                None => {
                    // SAFETY: plain Win32 call.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            Ok(LRESULT(0))
        }

        // Width and height are unsigned here.
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let effect = state.with(|s| app::handle_resize(s, width, height));
            execute(hwnd, effect.unwrap_or(Effect::Nothing));
            Ok(LRESULT(0))
        }

        WM_LBUTTONDOWN => {
            // [PAIN] #3: decode lparam by hand. Coordinates are signed 16-bit
            // (negative across monitors); WM_SIZE's are not.
            let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let effect = state.with(|s| app::handle_click(s, x, y));
            execute(hwnd, effect.unwrap_or(Effect::Nothing));
            Ok(LRESULT(0))
        }

        // Only the app posts WM_QUIT. DefWindowProcW never does.
        WM_DESTROY => {
            // SAFETY: plain Win32 call.
            unsafe { PostQuitMessage(0) };
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        // The last message. Messages can arrive after WM_DESTROY, so the
        // state is freed here.
        WM_NCDESTROY => {
            if !state.is_null() {
                // SAFETY: from Box::into_raw in `run`; freed once, because the
                // slot is cleared below; not aliased, because nothing borrows it.
                drop(unsafe { Box::from_raw(state.0) });
                // A late message now finds null, not freed memory.
                StatePtr::unpark(hwnd);
            }
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        // Everything else must reach the default procedure.
        _ => {
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
    }
}

/// The only place an effect becomes a Win32 call.
fn execute(hwnd: HWND, effect: Effect) {
    match effect {
        // Through the queue, never UpdateWindow: that paints now, on this
        // stack ([PAIN] #3).
        Effect::Repaint => {
            // SAFETY: plain Win32 call.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        Effect::Nothing => {}
    }
}
