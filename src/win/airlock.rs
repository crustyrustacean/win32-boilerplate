// src/win/airlock.rs
//
// The one place the floor reaches up into the app: the window procedure.
//
// [PAIN] #2: WndProc has no `self`. It is a bare C callback,
//   fn(hwnd, msg, wparam, lparam) -> result
// with no closure and no captured state. The state is boxed, the raw pointer
// is passed to CreateWindowExW, and it arrives in WM_NCCREATE, where it is
// parked in the window's GWLP_USERDATA slot and recovered for each message.
// (The tutorial trick of a `static mut` global is a hard error to reference
// in edition 2024, which is good: it breaks with two windows.)
//
// [PAIN] #3, two layers:
//   Tedium: wparam and lparam are packed values with a different layout per
//   message. Each handler decodes its own.
//   Danger: WndProc is a REENTRANT callback. Some Win32 calls pump messages
//   synchronously (MessageBox, menu tracking, window dragging) and re-enter
//   this function on the same call stack. A `&mut AppState` held across such
//   a call would be aliased by the inner call: undefined behavior, invisible
//   to the compiler because the pointer arrives as an isize.
//
// THE RULE: owned data crosses every boundary. Each arm copies what it needs
// out of the state, lets the borrow end, and only then calls anything that
// could reenter. No reference from the raw pointer is alive across a call.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetWindowLongPtrW, PostQuitMessage, SetWindowLongPtrW,
    CREATESTRUCTW, GWLP_USERDATA, WM_DESTROY, WM_LBUTTONDOWN, WM_NCCREATE,
    WM_NCDESTROY, WM_PAINT, WM_SIZE,
};

use super::paint;
use crate::app::{self, AppState, Effect};

/// The state pointer parked in the window.
///
/// It is valid from WM_NCCREATE (parked) to WM_NCDESTROY (freed), and null
/// outside that window. Calls for one window arrive on one thread, so only
/// one is ever in progress and a reference derived from the pointer cannot be
/// aliased except by reentrancy, which the rule above forbids.
#[derive(Clone, Copy)]
struct StatePtr(*mut AppState);

impl StatePtr {
    /// [PAIN] #4: the cast is unverifiable. An isize claims to be a pointer.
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

    /// Runs `f` with the state if it is parked. The borrow ends when `f`
    /// returns, so `R` must not borrow from the state.
    fn with<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: non-null, and valid for the lifetime documented above.
        Some(f(unsafe { &mut *self.0 }))
    }

    /// As `with`, but read-only. For taking a snapshot.
    fn read<R>(&self, f: impl FnOnce(&AppState) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: as `with`.
        Some(f(unsafe { &*self.0 }))
    }
}

/// The window procedure: an `unsafe extern "system"` trampoline around a
/// `Result`-returning body, so handler code can use `?` on Win32 calls.
///
/// SAFETY: must be registered as the WndProc of a window whose creation
/// passed a `*mut AppState` from `Box::into_raw` as lpParam.
pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // The first message a window receives. It MUST fall through to
        // DefWindowProcW: returning early fails window creation, silently.
        //
        // [PAIN] #4: `lparam` points at a CREATESTRUCTW whose lpCreateParams
        // is the pointer given to CreateWindowExW. Cast, park, move on.
        // SAFETY: Win32 defines lparam as *const CREATESTRUCTW for WM_NCCREATE.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        StatePtr(cs.lpCreateParams.cast::<AppState>()).park(hwnd);
    }

    // SAFETY: every dereference inside is guarded by the StatePtr lifetime.
    match unsafe { dispatch(hwnd, msg, wparam, lparam, StatePtr::get(hwnd)) } {
        Ok(result) => result,
        // A handler error is logged and then given the default handling. A
        // real app would also show a dialog or write a log file.
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            // SAFETY: plain Win32 call.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Decodes one message, asks the app what it means, and executes the result.
///
/// SAFETY: `state` must be the pointer parked in `hwnd`, as `StatePtr::get`
/// returns. Each arm's borrow of the state ends before anything that could
/// pump messages.
unsafe fn dispatch(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    state: StatePtr,
) -> windows::core::Result<LRESULT> {
    match msg {
        WM_PAINT => {
            // An owned snapshot: the borrow ends at the semicolon, and
            // `paint` holds no reference into the state.
            let frame = state.read(paint::frame);
            match frame {
                Some(frame) => paint::paint(hwnd, &frame)?,
                // Before WM_NCCREATE there is no state to paint with. The
                // region is still validated, or WM_PAINT repeats forever.
                None => {
                    // SAFETY: plain Win32 call.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            Ok(LRESULT(0))
        }

        // Sent after the window's size changes. Width and height are
        // *unsigned* here: the low 16 bits and the high 16 bits.
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let effect = state.with(|s| app::handle_resize(s, width, height));
            execute(hwnd, effect.unwrap_or(Effect::Nothing));
            Ok(LRESULT(0))
        }

        WM_LBUTTONDOWN => {
            // [PAIN] #3: decode lparam by hand. Coordinates are *signed*
            // 16-bit (they can be negative across monitors), so each half is
            // sign-extended. Compare WM_SIZE: same packing, no sign.
            let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let effect = state.with(|s| app::handle_click(s, x, y));
            execute(hwnd, effect.unwrap_or(Effect::Nothing));
            Ok(LRESULT(0))
        }

        // Only the app posts WM_QUIT. DefWindowProcW never does, and without
        // it GetMessageW would wait forever after the window closes.
        WM_DESTROY => {
            // SAFETY: plain Win32 call.
            unsafe { PostQuitMessage(0) };
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        // The last message a window receives. Messages can still arrive
        // between WM_DESTROY and this one, so the state is freed here.
        WM_NCDESTROY => {
            if !state.is_null() {
                // SAFETY: the pointer came from Box::into_raw in `run`, is
                // freed exactly once (the slot is cleared below), and no
                // reference into it is live at this point.
                drop(unsafe { Box::from_raw(state.0) });
                // A stray late message now finds null, not freed memory.
                StatePtr::unpark(hwnd);
            }
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        // Everything else (move, focus, keyboard, and thousands more) must
        // reach the default procedure, or the window misbehaves in ways
        // that are hard to trace back to this line.
        _ => {
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
    }
}

/// Turns an effect into Win32 calls. The only place effects are executed.
fn execute(hwnd: HWND, effect: Effect) {
    match effect {
        // Through the queue, never UpdateWindow: that paints NOW and
        // re-enters WndProc on this stack ([PAIN] #3, danger layer).
        Effect::Repaint => {
            // SAFETY: plain Win32 call.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        Effect::Nothing => {}
    }
}
