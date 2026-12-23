// src/win/airlock.rs
//
// Sub-system: the message boundary. The window procedure - the one place
// the OS calls back into the app - and the effects engine.
//
// Public API, as seen by the OS: [`wndproc`]. As seen by this crate:
// [`WindowBundle`], the pair (app state + renderer) a window owns, and
// `execute`, the ONLY place an [`Effect`] becomes a Win32 call.
//
// The contract every arm must keep:
//
// 1. Decode the message's `wparam`/`lparam` (their layout is per-message;
//    [PAIN] #4-style bit work stays inside this file).
// 2. Ask the app: one call into `app`, the borrow ended by the time the
//    arm proceeds. Owned data crosses every boundary - the paint arm
//    snapshots a `Frame` rather than holding a reference.
// 3. Execute the `Effect` here, and return the `LRESULT` the message
//    contract demands. Unknown messages MUST fall through to
//    `DefWindowProcW`, or the window misbehaves in ways unrelated to this
//    app (a constant that failed to import matches as a binding and
//    swallows every message - README, Traps).
//
// [PAIN] #2: WndProc has no `self`. It is a bare C callback with no captured
// state, so the state is boxed, passed to CreateWindowExW as a pointer, and
// parked in the window's GWLP_USERDATA slot at WM_NCCREATE.
//
// [PAIN] #3: WndProc is reentrant. Calls such as MessageBox, menu tracking
// and window dragging pump messages and re-enter it on the same stack. A
// reference into the state held across such a call would be aliased; hence
// rule 2 above.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
    PostQuitMessage, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_DPICHANGED,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
    WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SIZE,
};
use windows::core::HSTRING;

use super::bridge;
use super::d2d::D2dRenderer;
use super::dialog::{self, Which};
use super::file;
use super::http;
use super::menu::Menu;
use super::message;
use super::paint;
use super::theme;
use crate::app::{
    self, AppState, Command, Effect, Effects, Key, KeyEvent, Modifiers, MouseButton, Point,
    PointerEvent,
};

/// What one window owns: the app state and the renderer that draws it.
///
/// Parked in the window's GWLP_USERDATA slot from `WM_NCCREATE` to
/// `WM_NCDESTROY`; every dereference in this file is justified by that.
pub(super) struct WindowBundle {
    pub state: AppState,
    pub renderer: D2dRenderer,
    /// The menu bar and its accelerators; the pump reads `accel()`.
    pub menu: Menu,
    /// How the file at `state.doc.path` was laid out on disk when it was
    /// read (line endings, BOM), so saving puts it back that way. The
    /// app has no use for this - it is a fact about bytes, not meaning -
    /// so it lives here, beside the renderer, and not in `AppState`.
    pub file_layout: file::Layout,
    /// The high half of a UTF-16 surrogate pair, held between one WM_CHAR
    /// and the next until the low half arrives ([`decode_char`]). A fact
    /// about encoding, not about meaning - so it is the floor's.
    pub pending_surrogate: Option<u16>,
}

/// The bundle pointer parked in the window, recovered per message.
///
/// Valid from WM_NCCREATE to WM_NCDESTROY, null outside that. A window's
/// messages arrive on one thread, so only one call is in progress at a time.
///
/// NOT `Copy`, on purpose, and never passed across a call that can pump
/// messages ([PAIN] #32). A modal call - `message::ask`, `dialog::choose`,
/// any MessageBox or common dialog - runs a nested message loop, and
/// that loop can deliver `WM_NCDESTROY`: the bundle is freed and the
/// slot nulled while an outer frame still holds a pointer to it. A null
/// check on that STALE copy passes (the copy is not null; the slot is),
/// and the next dereference is a use-after-free. So the rule is:
///
///   fetch `bundle(hwnd)` fresh  -  use it in one straight run  -  done.
///
/// and any function that pumps re-fetches afterwards. The raw pointer is
/// private to this type: every access goes through a checked method, so
/// the null check cannot be forgotten ([PAIN] #33 - a SAFETY comment
/// asserting "is parked" was, four times, all that stood between a
/// message arriving early and undefined behaviour).
pub(super) struct BundlePtr(*mut WindowBundle);

/// The bundle parked in `hwnd`, freshly read. The ONLY way to get one.
/// `pub(super)`: win/mod.rs records the DPI after creating the window.
pub(super) fn bundle(hwnd: HWND) -> BundlePtr {
    BundlePtr::get(hwnd)
}

impl BundlePtr {
    /// [PAIN] #4: an isize claims to be a pointer, and nothing verifies it.
    fn get(hwnd: HWND) -> Self {
        // SAFETY: plain Win32 call.
        Self(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowBundle)
    }

    fn park(self, hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, self.0 as isize) };
    }

    fn unpark(hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    }

    /// Runs `f` with the whole bundle if it is parked. The one checked
    /// door to the raw pointer; `R` must not borrow from the bundle.
    pub(super) fn with_bundle<R>(&self, f: impl FnOnce(&mut WindowBundle) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: non-null, and valid for the lifetime documented above -
        // and this type is never held across a pump, so "valid" holds for
        // the whole call.
        Some(f(unsafe { &mut *self.0 }))
    }

    /// Runs `f` with the state if it is parked. `R` must not borrow from it.
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        self.with_bundle(|b| f(&mut b.state))
    }

    /// Teardown: frees the boxed bundle, if parked. The one place the
    /// pointer is consumed; call it once, at `WM_NCDESTROY`, then
    /// `unpark` so late messages find null.
    fn free(self) {
        if !self.0.is_null() {
            // SAFETY: from `Box::into_raw` in `run`; freed once, because
            // the caller unparks the slot immediately after; not aliased,
            // because nothing holds a `BundlePtr` across a message.
            drop(unsafe { Box::from_raw(self.0) });
        }
    }

    /// As `with`, but read-only: for taking a snapshot.
    fn read<R>(&self, f: impl FnOnce(&AppState) -> R) -> Option<R> {
        self.with_bundle(|b| f(&b.state))
    }
}

/// The window procedure: a trampoline around a `Result`-returning body, so
/// handler code can use `?`.
///
/// SAFETY: must be the WndProc of a window created with a `*mut WindowBundle`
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
        BundlePtr(cs.lpCreateParams.cast::<WindowBundle>()).park(hwnd);
    }

    // SAFETY: `bundle` is the pointer parked in `hwnd`.
    match unsafe { dispatch(hwnd, msg, wparam, lparam) } {
        Ok(result) => result,
        // A handler error is logged, then given the default handling.
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            // For WM_PAINT, DefWindowProcW validates the region, which is
            // what stops a persistent failure from becoming a storm. The
            // device-loss retry is paint.rs's, same frame; a persistent
            // failure here is logged and the window stays as last drawn.
            // (This used to InvalidateRect first - a re-request that
            // DefWindowProc then validated away, i.e. nothing.)
            // SAFETY: plain Win32 call.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Decodes one message, asks the app what it means, and executes the effect.
///
/// Every access to the bundle in here is a fresh `bundle(hwnd)` at the
/// point of use - so a pump earlier in the same arm can never leave a
/// stale pointer in a local ([PAIN] #32).
unsafe fn dispatch(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::core::Result<LRESULT> {
    match msg {
        WM_PAINT => on_paint(hwnd),
        WM_SIZE => on_size(hwnd, lparam),
        WM_COPYDATA => Ok(on_copydata(hwnd, lparam)),
        WM_DPICHANGED => {
            // SAFETY: for a genuine WM_DPICHANGED, a non-null lParam points
            // at a RECT owned by the sender for the duration of the call.
            unsafe { on_dpi_changed(hwnd, wparam, lparam) };
            Ok(LRESULT(0))
        }
        // The mouse: one helper, every message. Each returns 0 (handled).
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP
        | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK | WM_MOUSEMOVE => {
            on_pointer(hwnd, msg, lparam);
            Ok(LRESULT(0))
        }
        WM_MOUSEWHEEL => {
            on_wheel(hwnd, wparam, lparam);
            Ok(LRESULT(0))
        }
        // The system took capture back; tell the app, so a drag ends.
        WM_CAPTURECHANGED => {
            on_capture_lost(hwnd);
            Ok(LRESULT(0))
        }
        WM_KEYDOWN => {
            on_key(hwnd, wparam, lparam);
            Ok(LRESULT(0))
        }
        WM_CHAR => {
            on_char(hwnd, wparam);
            Ok(LRESULT(0))
        }
        WM_SETTINGCHANGE => {
            on_setting_change(hwnd, lparam);
            // Must always reach the default procedure: every window in the
            // system receives this broadcast.
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        WM_COMMAND => on_command(hwnd, msg, wparam, lparam),
        bridge::MSG_DONE => {
            // SAFETY: every MSG_DONE comes from bridge::spawn with a boxed
            // outcome in lParam; taken exactly once.
            unsafe { on_worker_done(hwnd, lparam) };
            Ok(LRESULT(0))
        }
        // Only the app posts WM_QUIT. DefWindowProcW never does.
        // The X button or Alt+F4. The app decides whether a dirty document
        // stands in the way (same path as File > Exit).
        WM_CLOSE => {
            close(hwnd)?;
            Ok(LRESULT(0))
        }
        WM_DESTROY => {
            // SAFETY: plain Win32 call.
            unsafe { PostQuitMessage(0) };
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        // The last message. Messages can arrive after WM_DESTROY, so the
        // bundle is freed here.
        WM_NCDESTROY => {
            bundle(hwnd).free();
            // A late message now finds null, not freed memory.
            BundlePtr::unpark(hwnd);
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

/// `WM_PAINT`: snapshot the state into a `Frame`, lay out, and draw.
fn on_paint(hwnd: HWND) -> windows::core::Result<LRESULT> {
    // An owned snapshot: the borrow ends here, and nothing below
    // holds a reference into the state.
    let frame = bundle(hwnd).read(paint::frame);
    if let Some(frame) = frame {
        // Nothing here pumps: one fetch, one straight run.
        // (Checked door: a null slot is `None`, never a deref.)
        let drawn = bundle(hwnd).with_bundle(|b| -> windows::core::Result<()> {
            paint::layout(&mut b.renderer, hwnd, &frame)?;
            paint::draw(&mut b.renderer, hwnd, &frame)
        });
        drawn.unwrap_or(Ok(()))?;
    } else {
        // No bundle yet (before WM_NCCREATE parked one, or after
        // WM_NCDESTROY freed it). The region must still be
        // VALIDATED, or WM_PAINT repeats forever ([PAIN] #12).
        // [PAIN] #37: this said InvalidateRect - the exact
        // opposite - with a comment describing ValidateRect, from
        // the D2D swap until the audit.
        // SAFETY: plain Win32 call.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };
    }
    Ok(LRESULT(0))
}

/// `WM_SIZE`: width and height are unsigned here.
fn on_size(hwnd: HWND, lparam: LPARAM) -> windows::core::Result<LRESULT> {
    let width = (lparam.0 & 0xFFFF) as u32;
    let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
    decide(hwnd, |s| app::handle_resize(s, width, height));
    // The render target resizes in pixels; the app reasons in DIPs.
    if let Some(px) = nonzero(D2D_SIZE_U { width, height }) {
        bundle(hwnd)
            .with_bundle(|b| b.renderer.resize(px))
            .unwrap_or(Ok(()))?;
    }
    Ok(LRESULT(0))
}

/// `WM_COPYDATA`: a second instance found this window and asked it to open a
/// file (single-instance handoff, win/instance.rs). WM_COPYDATA is the
/// sanctioned cross-process message: Windows marshals the buffer, so - for
/// once - the pointer in lParam IS valid here, for the duration of the call.
/// It is a discard if the document is dirty, so it goes through the same
/// question as File > Open.
fn on_copydata(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    // [PAIN] #34: WM_COPYDATA can be sent by ANY process on the
    // desktop, and every field arrives untrusted. The struct
    // pointer itself, the payload pointer, the length, and the
    // type tag are all the sender's word. Windows marshals the
    // payload for this call - so, for once, the pointer in lParam
    // IS valid - but "valid" means "readable", not "sane":
    // from_raw_parts on a null pointer is UB even at length 0.
    let Some(path) = copydata_path(lparam) else {
        return LRESULT(0); // not ours, malformed, or hostile: ignored
    };
    if may_discard(hwnd, app::Pending::Open) {
        match open_path(hwnd, path) {
            Ok(effect) => act(hwnd, effect),
            Err(e) => eprintln!("open handoff: {e}"),
        }
    }
    LRESULT(1)
}

/// `WM_DPICHANGED`: the window moved to a monitor with a different scale, or
/// the user changed the scale. [PAIN] #30: wParam's HIWORD is the new DPI,
/// and lParam is a POINTER to a RECT - Windows' suggestion for the window at
/// the new scale (the third pointer to ride an LPARAM in this file, after
/// CREATESTRUCTW and the worker's result). Resizing to the suggestion is the
/// expected behaviour; ignoring it leaves the window the wrong size for its
/// content.
///
/// SAFETY: if `lparam.0 != 0`, it must point to a valid `RECT` for the
/// duration of this call.
unsafe fn on_dpi_changed(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let dpi = ((wparam.0 >> 16) & 0xFFFF) as u32;
    let effect = bundle(hwnd).with(|s| app::handle_dpi_changed(s, dpi));
    act(hwnd, effect.unwrap_or_else(Effects::none));
    // The target is rebuilt on the next paint, at the new DPI.
    bundle(hwnd).with_bundle(|b| b.renderer.dpi_changed());
    // The suggested RECT. A null lParam is not a RECT: a message
    // posted from outside the process (a test harness, say) cannot
    // pass a pointer that is valid here, so this is ignored rather
    // than dereferenced - the DPI is recorded either way.
    if lparam.0 != 0 {
        // SAFETY: for a genuine WM_DPICHANGED lParam points at a
        // RECT owned by the sender, valid for this call.
        let suggested = unsafe { &*(lparam.0 as *const RECT) };
        // SAFETY: plain Win32 call; the RECT is a plain struct.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

/// Down, Up or DoubleClick: the three things a button can do, before the
/// button is known.
#[derive(Debug, Clone, Copy)]
enum Press {
    Down,
    Up,
    DoubleClick,
}

/// A mouse message's button, and whether it is a press, a release, or the
/// second press of a double-click. `None` for a message that is not a
/// button message - the caller decides what Move and Wheel are.
fn button_message(msg: u32) -> Option<(Press, MouseButton)> {
    Some(match msg {
        WM_LBUTTONDOWN => (Press::Down, MouseButton::Left),
        WM_LBUTTONUP => (Press::Up, MouseButton::Left),
        WM_LBUTTONDBLCLK => (Press::DoubleClick, MouseButton::Left),
        WM_RBUTTONDOWN => (Press::Down, MouseButton::Right),
        WM_RBUTTONUP => (Press::Up, MouseButton::Right),
        WM_RBUTTONDBLCLK => (Press::DoubleClick, MouseButton::Right),
        WM_MBUTTONDOWN => (Press::Down, MouseButton::Middle),
        WM_MBUTTONUP => (Press::Up, MouseButton::Middle),
        WM_MBUTTONDBLCLK => (Press::DoubleClick, MouseButton::Middle),
        _ => return None,
    })
}

/// The mouse, in the app's vocabulary. Every mouse message funnels here:
/// the position is decoded from LPARAM, converted to DIPs at the door,
/// and the app is asked with a value it can reason about. Coordinates
/// are signed 16-bit (negative across monitors, or during a captured
/// drag); WM_SIZE's are not ([PAIN] #3).
fn on_pointer(hwnd: HWND, msg: u32, lparam: LPARAM) {
    let (x, y) = signed_i16_pair(lparam.0);
    let modifiers = modifiers_now();
    // Pixels -> DIPs at the door. The DPI is copied out of the renderer
    // through the checked door before the app is asked anything, so no
    // borrow is alive across the two `with` calls.
    let pos = px_to_dip(x, y, dpi_at(hwnd));
    let event = match button_message(msg) {
        Some((Press::Down, button)) => PointerEvent::Down {
            pos,
            button,
            modifiers,
        },
        Some((Press::Up, button)) => PointerEvent::Up {
            pos,
            button,
            modifiers,
        },
        Some((Press::DoubleClick, button)) => PointerEvent::DoubleClick {
            pos,
            button,
            modifiers,
        },
        None => match msg {
            WM_MOUSEMOVE => PointerEvent::Move { pos, modifiers },
            _ => return, // not a mouse message; nothing to say
        },
    };
    decide(hwnd, |s| app::handle_pointer(s, event));
}
/// `WM_MOUSEWHEEL`: the delta from WPARAM, the position from LPARAM -
/// and the position is in SCREEN coordinates, unlike every other mouse
/// message. [PAIN] #55: the wheel's LPARAM is the pointer's screen
/// position, not its client position, so it must go through
/// ScreenToClient before px_to_dip, or a window that is not at the
/// origin scrolls as if the pointer were somewhere else entirely.
fn on_wheel(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let (x, y) = signed_i16_pair(lparam.0);
    let mut screen = POINT { x, y };
    // SAFETY: hwnd is the window this message was delivered to, so it is
    // valid for this call; `screen` is a live, writable POINT.
    let _ = unsafe { ScreenToClient(hwnd, &mut screen) };
    let event = PointerEvent::Wheel {
        pos: px_to_dip(screen.x, screen.y, dpi_at(hwnd)),
        delta: wheel_delta(wparam.0),
        modifiers: modifiers_now(),
    };
    decide(hwnd, |s| app::handle_pointer(s, event));
}
/// `WM_CAPTURECHANGED`: the window lost mouse capture without an Up.
/// The app decides what that means (a drag in progress should end).
fn on_capture_lost(hwnd: HWND) {
    decide(hwnd, |s| app::handle_pointer(s, PointerEvent::CaptureLost));
}

/// Which modifier keys are down right now, read from the keyboard state
/// rather than tracked from key messages: Shift pressed before this
/// window had focus still counts.
fn modifiers_now() -> Modifiers {
    // SAFETY: GetKeyState has no preconditions; it reads thread-local
    // state that is valid on the window's thread, which this is.
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) } < 0;
    Modifiers {
        ctrl: down(VK_CONTROL.0),
        shift: down(VK_SHIFT.0),
        alt: down(VK_MENU.0),
    }
}

/// `WM_KEYDOWN`: a key, its modifiers, and whether it is auto-repeat.
/// Everything that is not a named key is `Key::Other(vk)`, for an app
/// that wants a shortcut table.
fn on_key(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let event = KeyEvent {
        key: vk_to_key(wparam.0 as u16),
        modifiers: modifiers_now(),
        repeat: is_repeat(lparam.0),
    };
    decide(hwnd, |s| app::handle_key(s, event));
}

/// `WM_CHAR`: one UTF-16 unit at a time, decoded - control characters
/// are not text, and a surrogate pair spans two messages.
fn on_char(hwnd: HWND, wparam: WPARAM) {
    // Not `decide`: the pending half of a surrogate pair is the
    // floor's own state, so this is the one arm that needs the whole
    // bundle, not just the app's half of it.
    let effects = bundle(hwnd).with_bundle(|b| {
        // Disjoint fields of the one bundle: the floor's pending half,
        // and the app's state.
        match decode_char(wparam.0 as u16, &mut b.pending_surrogate) {
            Some(ch) => app::handle_char(&mut b.state, ch),
            None => Effects::none(),
        }
    });
    act(hwnd, effects.unwrap_or_else(Effects::none));
}

/// `WM_SETTINGCHANGE`: a system setting changed. lParam masquerades as a
/// pointer to UTF-16 naming the setting ([PAIN] #15); "ImmersiveColorSet"
/// means a theme change. Re-probe, ask the app, repaint on change. Other
/// settings fall through - the arm is the funnel for ALL of them, per
/// `handle_settings_changed`'s contract.
fn on_setting_change(hwnd: HWND, lparam: LPARAM) {
    let setting = decode_setting_name(lparam);
    // Two settings mean a palette change: the light/dark flip
    // ("ImmersiveColorSet") and the High Contrast toggle (which
    // Windows announces as "Accessibility" on some builds and
    // "HighContrast" on others). Either way the app is asked the
    // same question - what do the settings mean now - and repaints
    // only if the answer changed.
    let means_palette = matches!(
        setting.as_deref(),
        Some("ImmersiveColorSet" | "Accessibility" | "HighContrast")
    );
    if !means_palette {
        return;
    }
    let choice = theme::read();
    let Some(effect) = bundle(hwnd).with(|s| app::handle_settings_changed(s, choice)) else {
        return;
    };
    // The chrome follows the PALETTE, and the palette is the app's: the
    // policy lives in app::wants_dark_chrome, the mechanism here. Read the
    // resolved palette back out of the state, never the raw probe - the
    // floor reports, the app decides.
    // [PAIN] #38: this used to send `true` and only `true` - dark chrome was
    // set, never unset, so a dark -> light flip repainted the client and
    // left the title bar dark. The hint is a boolean: send both values.
    if let Some(dark) = bundle(hwnd).read(|s| app::wants_dark_chrome(s.theme)) {
        theme::set_dark_mode(hwnd, dark);
    }
    act(hwnd, effect);
}

/// `WM_COMMAND`: a menu item or accelerator fired. LOWORD(wparam) is the id
/// the floor assigned from `app::MENUS`' flattened position; `app::command`
/// inverts it. Platform-work commands are intercepted here; pure app
/// commands (About, Fetch, and whatever comes next) go straight to
/// `app::handle_command`.
fn on_command(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::core::Result<LRESULT> {
    let id = (wparam.0 & 0xFFFF) as u16;
    match app::command(id) {
        Some(Command::Exit) => {
            // Same path as the X button and Alt+F4 (WM_CLOSE);
            // the menu just gets there by name.
            close(hwnd)?;
        }
        Some(Command::Open) => {
            if may_discard(hwnd, app::Pending::Open) {
                act(hwnd, open_file(hwnd)?);
            }
        }
        Some(Command::Save) => act(hwnd, save_file(hwnd)?),
        Some(Command::New) => new_document(hwnd),
        // A pure app command (About, Fetch, and whatever comes next):
        // ask the app, act on the effect. Only the commands whose
        // whole meaning IS platform work are intercepted by name
        // above, so a new pure command needs no floor edit at all.
        Some(command) => decide(hwnd, |s| app::handle_command(s, command)),
        None => {
            // Not ours: an id from some other source.
            // SAFETY: plain Win32 call.
            return Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
        }
    }
    Ok(LRESULT(0))
}

/// `bridge::MSG_DONE`: a worker finished (win/bridge.rs). [PAIN] #22: the
/// lParam is a boxed outcome; `take` frees it whether or not there is a
/// state to deliver to - a message can arrive after WM_NCDESTROY.
///
/// SAFETY: `lparam` must be a pointer posted by `bridge::spawn`, taken once.
unsafe fn on_worker_done(hwnd: HWND, lparam: LPARAM) {
    // SAFETY: every MSG_DONE comes from bridge::spawn with a boxed
    // outcome in lParam; taken exactly once, here.
    let Some(outcome) = (unsafe { bridge::take(lparam) }) else {
        return;
    };
    match outcome.result {
        Ok(body) => {
            // The body is a new document that came from no file: the
            // Windows convention, and NOT the last file's layout ([PAIN] #40).
            bundle(hwnd)
                .with(app::handle_fetch_done)
                .unwrap_or_else(Effects::none);
            act(hwnd, install_document(hwnd, body, None, file::Layout::NEW));
        }
        Err(reason) => {
            // The URL comes back WITH the answer - it is not EXAMPLE_URL
            // hard-coded here - so a second kind of fetch cannot be reported
            // under the wrong name.
            let effect = bundle(hwnd).with(|s| {
                app::handle_fetch_failed(
                    s,
                    app::describe(&app::Incident::FetchFailed {
                        url: outcome.subject,
                        reason,
                    }),
                )
            });
            if let Some(effect) = effect {
                act(hwnd, effect);
            }
        }
    }
}

/// The setting name a WM_SETTINGCHANGE broadcast carries, decoded from the
/// lParam pointer ([PAIN] #15). None when absent or unrepresentable - and
/// every arm decision treats None as "not ours".
fn decode_setting_name(lparam: LPARAM) -> Option<String> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: per the broadcast contract, lParam points at UTF-16 data
    // owned by the sender for the duration of the call. A bounded read:
    // up to 256 units, stopping at the terminator.
    let wide = unsafe {
        let ptr = lparam.0 as *const u16;
        (0..256)
            .map(|i| *ptr.add(i))
            .take_while(|&u| u != 0)
            .collect::<Vec<u16>>()
    };
    String::from_utf16(&wide).ok()
}

/// Whether the way is clear to discard the document for `intent`.
///
/// The app decides (`discard_verdict`); if it wants a question asked,
/// this asks it and reports the answer back (`handle_consent`). Returns
/// true when the caller should go ahead with what it was doing.
///
/// [PAIN] #21: MessageBoxW pumps messages, so a second request can arrive
/// while the box is up - File > New while the "save changes?" box for a
/// close is showing, say. Nothing is borrowed across `ask` (the question
/// is owned data), and the app refuses the second request because the
/// verdict put the intent on record (`pending`) BEFORE the box appeared.
/// Two boxes answered for one document is the bug this prevents.
fn may_discard(hwnd: HWND, intent: app::Pending) -> bool {
    let verdict = bundle(hwnd)
        .with(|s| app::discard_verdict(s, intent))
        .unwrap_or(app::Verdict::Refused);
    match verdict {
        app::Verdict::Proceed => true,
        app::Verdict::Refused => false,
        app::Verdict::Ask(question) => {
            // PUMPS. The window may be gone when this returns; every
            // access below is a fresh fetch, never a copy from above.
            let consent = match message::ask(hwnd, &question) {
                message::Answer::Yes => app::Consent::SaveAndProceed,
                message::Answer::No => app::Consent::DiscardAndProceed,
                message::Answer::Cancel => app::Consent::Cancel,
            };
            // If the window died under the box, `with` is None -> not
            // Proceed -> the caller does nothing to a freed window.
            let outcome = bundle(hwnd).with(|s| app::handle_consent(s, consent));
            match outcome {
                Some(app::ConsentOutcome::Proceed)
                    if matches!(consent, app::Consent::SaveAndProceed) =>
                {
                    // Yes = save first. save_file is the same path as
                    // File > Save: for an unnamed document it asks for a
                    // name (Save As), and if the user backs out of THAT,
                    // nothing was saved - so the whole request is off, the
                    // way Windows' own apps behave. The document is still
                    // dirty and still here.
                    // `requests_repaint`: a save that wrote something
                    // repaints (the star leaves the title); a cancelled Save As
                    // returns the empty list and the whole request is off.
                    matches!(save_file(hwnd), Ok(e) if e.requests_repaint())
                }
                Some(app::ConsentOutcome::Proceed) => true,
                _ => false,
            }
        }
    }
}

/// File > New: start a clean document after checking unsaved changes.
fn new_document(hwnd: HWND) {
    // NOT a match guard in `on_command`: a false guard falls through to the
    // next arm, which would run New anyway. [PAIN] #28.
    if may_discard(hwnd, app::Pending::New) {
        // A new document is a new FILE-to-be: the Windows convention,
        // whatever the last file looked like.
        let effect = bundle(hwnd).with_bundle(|b| {
            b.file_layout = file::Layout::NEW;
            app::handle_command(&mut b.state, Command::New)
        });
        act(hwnd, effect.unwrap_or_else(Effects::none));
    }
}

/// Close the window (X, Alt+F4, File > Exit), asking first if the app
/// wants to.
fn close(hwnd: HWND) -> windows::core::Result<()> {
    if may_discard(hwnd, app::Pending::Close) {
        // SAFETY: plain Win32 call.
        unsafe { DestroyWindow(hwnd)? };
    }
    Ok(())
}

/// File > Open: ask which file, read it, hand the text to the app.
///
/// The rule this flow exists to demonstrate: the dialog PUMPS MESSAGES
/// ([PAIN] #20), so no borrow of the bundle may be alive while it is up.
/// Everything the dialog needs is copied out first; the bundle is touched
/// again only after the dialog has returned.
fn open_file(hwnd: HWND) -> windows::core::Result<Effects> {
    // Owned copy; the borrow ends here.
    let current = bundle(hwnd).read(|s| s.doc.path.clone()).flatten();
    // PUMPS. Fresh fetches afterwards.
    let Some(path) = dialog::choose(hwnd, Which::Open, current.as_deref()) else {
        return Ok(Effects::none()); // cancelled, or failed (already logged)
    };
    open_path(hwnd, path)
}

/// The launch path (win/mod.rs): read it and load it, reporting a failure
/// the normal way. The document is empty at launch, so no discard
/// question. `pub(super)` for mod.rs, which owns the window's creation.
pub(super) fn open_at_launch(hwnd: HWND, path: std::path::PathBuf) {
    match open_path(hwnd, path) {
        Ok(effect) => act(hwnd, effect),
        Err(e) => eprintln!("launch open: {e}"),
    }
}

/// THE door through which text becomes the document. Every path that
/// replaces the document - open, New, a fetched body - goes through
/// here, so the floor's record of how the file was laid out
/// (`file_layout`) can never be left over from the previous document.
///
/// [PAIN] #40: it used to be set on open and nowhere else. New or Fetch
/// left the OLD file's line endings and BOM in place, so "New, type
/// nothing, Save As" wrote the new file in the previous file's layout -
/// a BOM on a file that never had one, CRLF on a file that never had
/// them. Nothing showed it until the bytes were compared.
///
/// `layout` is `Layout::NEW` for a document that did not come from a
/// file; the caller decides, because the caller knows where it came from.
fn install_document(
    hwnd: HWND,
    text: String,
    path: Option<std::path::PathBuf>,
    layout: file::Layout,
) -> Effects {
    let effect = bundle(hwnd).with_bundle(|b| {
        b.file_layout = layout;
        match path {
            Some(path) => app::handle_load(&mut b.state, text, path),
            None => app::handle_replace(&mut b.state, text),
        }
    });
    effect.unwrap_or_else(Effects::none)
}

/// Opens a specific file: the dialog path above, a launch argument, or a
/// handoff from a second instance. Reads it (the floor), hands the app
/// owned data. Same error wording as every other open.
fn open_path(hwnd: HWND, path: std::path::PathBuf) -> windows::core::Result<Effects> {
    // The floor classifies; the app words it.
    let file = match file::read(&path) {
        Ok(file) => file,
        Err(kind) => {
            return Ok(Effects::one(Effect::Report(app::describe(
                &app::Incident::OpenFailed { path, kind },
            ))));
        }
    };
    let file::Text { text, layout } = file;
    Ok(install_document(hwnd, text, Some(path), layout))
}

/// File > Save: ask for a name if the document has none, write it, tell
/// the app. Same borrow discipline as `open_file`.
fn save_file(hwnd: HWND) -> windows::core::Result<Effects> {
    // Owned copy; the borrow ends here.
    let (current, text, layout) = bundle(hwnd)
        .with_bundle(|b| {
            (
                b.state.doc.path.clone(),
                b.state.doc.text.clone(),
                b.file_layout,
            )
        })
        .unwrap_or_default();
    let path = match current {
        Some(path) => path,
        None => {
            // Unnamed: this is "Save As" by another name.
            // PUMPS. Nothing below uses a pointer from above.
            let Some(path) = dialog::choose(hwnd, Which::Save, None) else {
                return Ok(Effects::none());
            };
            path
        }
    };
    // The floor classifies; the app words it. The layout is the one
    // remembered from the read, if this is the file that was read.
    let doc = file::Text { text, layout };
    if let Err(kind) = file::write(&path, &doc) {
        return Ok(Effects::one(Effect::Report(app::describe(
            &app::Incident::SaveFailed { path, kind },
        ))));
    }
    // The app remembers the path, so the next Save does not ask again.
    let effect = bundle(hwnd).with(|s| app::handle_save_done(s, path));
    Ok(effect.unwrap_or_else(Effects::none))
}

/// The `dwData` tag of the one WM_COPYDATA message this app sends: a
/// UTF-8, NUL-terminated path to open. Anything else is not ours.
const COPYDATA_OPEN_PATH: usize = 1;

/// The most a handed-off path may weigh. Longer than this is not a path
/// anybody typed; the sender is hostile or broken.
const COPYDATA_MAX: usize = 32 * 1024;

/// Decodes a WM_COPYDATA lParam into the path it carries, or None if it
/// is not our message, is malformed, or is hostile. Every pointer and
/// length is checked before use.
///
/// SAFETY contract, in order: `lparam` non-null; the struct readable;
/// `dwData` our tag; `cbData` within the cap AND nonzero; `lpData`
/// non-null; then - and only then - the slice. The struct and payload are
/// valid for the duration of the message, which is the duration of this
/// call, and no longer.
///
/// The bytes half is `decode_copydata`, pure and tested; this wrapper
/// only reads the struct the OS vouches for.
fn copydata_path(lparam: LPARAM) -> Option<std::path::PathBuf> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: non-null, and for WM_COPYDATA Windows guarantees a
    // COPYDATASTRUCT at lParam for the duration of the call.
    let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    if data.dwData != COPYDATA_OPEN_PATH || data.cbData == 0 || data.cbData as usize > COPYDATA_MAX
    {
        return None;
    }
    if data.lpData.is_null() {
        return None;
    }
    // SAFETY: `lpData` non-null and `cbData` bytes readable - both
    // checked above, and Windows marshals exactly `cbData` bytes.
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    decode_copydata(bytes)
}

/// The bytes of a WM_COPYDATA payload -> the path, or None. Pure.
fn decode_copydata(bytes: &[u8]) -> Option<std::path::PathBuf> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.trim_end_matches('\0');
    // A path with an embedded NUL is not a path (and would be silently
    // truncated by the Win32 call that opens it).
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    Some(std::path::PathBuf::from(text))
}

/// A size that is not zero in either dimension (minimised gives 0x0,
/// and D2D will not resize to that).
fn nonzero(size: D2D_SIZE_U) -> Option<D2D_SIZE_U> {
    (size.width > 0 && size.height > 0).then_some(size)
}

/// A client-area position in pixels -> the same position in DIPs.
///
/// The ONE place a pointer position changes units. Win32 reports
/// physical pixels (`WM_LBUTTONDOWN` and friends); the app reasons in
/// DIPs and so does the renderer, so the conversion happens here, at the
/// door, and nothing above it ever learns the monitor's scale. Pure: the
/// caller supplies the DPI (`renderer.dpi(hwnd)`), so this is testable
/// with no window.
fn px_to_dip(x: i32, y: i32, dpi: (f32, f32)) -> Point {
    Point {
        x: x as f32 * 96.0 / dpi.0,
        y: y as f32 * 96.0 / dpi.1,
    }
}

/// Acts on an effect, then brings the window's title back in line with
/// the state. Every dispatch arm goes through here, so the title (the
/// document, dirty, busy - what the taskbar and Alt+Tab show) can never
/// go stale after a handler, whatever changed it.
fn act(hwnd: HWND, effects: Effects) {
    execute(hwnd, effects);
    refresh_title(hwnd);
}

/// Asks the app to decide, then acts: the whole body of the message
/// arms whose only job is to hand the app something and do what it
/// says. The state is borrowed for the decision and released before
/// `act` runs (the reentrancy rule). A window with no bundle yet
/// (between `CreateWindowExW` and its first message) is simply not
/// asked, so it is not acted on either.
fn decide(hwnd: HWND, ask: impl FnOnce(&mut AppState) -> Effects) {
    if let Some(effects) = bundle(hwnd).with(ask) {
        act(hwnd, effects);
    }
}

/// The renderer's DPI, copied out through the bundle: what turns a
/// client pixel into a `Point` in DIPs. No bundle yet means the
/// system default, which is what the first `WM_SIZE` is sized in.
fn dpi_at(hwnd: HWND) -> (f32, f32) {
    bundle(hwnd)
        .with_bundle(|b| b.renderer.dpi(hwnd))
        .unwrap_or((96.0, 96.0))
}

/// The window title is a pure function of the state (`app::title_text`);
/// this copies it out and sets it. Owned data; no borrow across the call.
fn refresh_title(hwnd: HWND) {
    let title = bundle(hwnd).read(app::title_text);
    if let Some(title) = title {
        // SAFETY: plain Win32 call; the HSTRING lives for the call.
        let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
    }
}

/// The only place an [`Effect`] becomes a Win32 call: the effects engine.
/// Every arm above funnels through `act`, so adding an effect variant
/// means exactly one new arm below and a rule (with a test) in `app.rs`.
///
/// Executes the list in order, one call per effect - and nothing else.
/// The old `Fetch` arm used to hide an `InvalidateRect` here; a handler
/// now SAYS it wants a repaint (`[Repaint, Fetch]`), so the floor adds
/// nothing the app did not ask for.
fn execute(hwnd: HWND, effects: Effects) {
    for effect in effects.into_iter() {
        execute_one(hwnd, effect);
    }
}

/// One effect -> one Win32 call.
fn execute_one(hwnd: HWND, effect: Effect) {
    match effect {
        // Through the queue, never UpdateWindow: that paints now, on this
        // stack ([PAIN] #3).
        Effect::Repaint => {
            // SAFETY: plain Win32 call.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        // The box pumps messages ([PAIN] #21); it is safe because the
        // effect is owned data and no borrow is live here.
        Effect::Report(error) => message::show(hwnd, &error),
        Effect::Fetch(url) => {
            // Off the UI thread ([PAIN] #22): the worker fetches and
            // posts MSG_DONE; nothing is borrowed across the wait. The
            // handler already set `fetching` AND asked for the repaint
            // that shows it - this arm only hands the URL to the worker.
            bridge::spawn(
                hwnd,
                Box::new(move || bridge::Outcome {
                    subject: url.clone(),
                    result: http::get(&url).map_err(|e| e.to_string()),
                }),
            );
        }
        Effect::Capture(take) => {
            // Mouse capture, for a drag that leaves the client area: with
            // it, the window keeps receiving `WM_MOUSEMOVE` and the
            // matching `WM_LBUTTONUP` wherever the pointer is. Released
            // on `Up`, on `Escape`, and `WM_CAPTURECHANGED` tells the app
            // if Windows took it away first (so drag state cannot stick).
            if take {
                // SAFETY: plain Win32 call; any window of this thread may
                // take the capture. Fails harmlessly if it is not ours to take.
                let _ = unsafe { SetCapture(hwnd) };
            } else {
                // SAFETY: plain Win32 call; releases only if THIS window
                // holds the capture, and is a no-op otherwise.
                let _ = unsafe { ReleaseCapture() };
            }
        }
    }
}

/// The two 16-bit words of a mouse message's LPARAM, as client
/// pixels. Signed: during a captured drag the pointer can be left of or
/// above the client area's origin, and the words are i16.
fn signed_i16_pair(lparam: isize) -> (i32, i32) {
    let words = (lparam as u32).to_le_bytes();
    let x = i16::from_le_bytes([words[0], words[1]]);
    let y = i16::from_le_bytes([words[2], words[3]]);
    (x as i32, y as i32)
}

/// WM_MOUSEWHEEL's delta: the HIGH word of WPARAM, as i16 - +120 is a
/// notch away from the user, -120 toward.
fn wheel_delta(wparam: usize) -> i16 {
    ((wparam >> 16) & 0xFFFF) as i16
}
/// A virtual-key code to the app's [`Key`]. Navigation and editing keys
/// by name; every other key (letters, digits, F-keys, modifiers) as
/// Other(vk), for an app that wants a shortcut table.
fn vk_to_key(vk: u16) -> Key {
    use windows::Win32::UI::Input::KeyboardAndMouse as vk;
    const NAMED: [(u16, Key); 12] = [
        (vk::VK_ESCAPE.0, Key::Escape),
        (vk::VK_RETURN.0, Key::Enter),
        (vk::VK_BACK.0, Key::Backspace),
        (vk::VK_DELETE.0, Key::Delete),
        (vk::VK_TAB.0, Key::Tab),
        (vk::VK_LEFT.0, Key::Left),
        (vk::VK_RIGHT.0, Key::Right),
        (vk::VK_UP.0, Key::Up),
        (vk::VK_DOWN.0, Key::Down),
        (vk::VK_HOME.0, Key::Home),
        (vk::VK_END.0, Key::End),
        (vk::VK_SPACE.0, Key::Space),
    ];
    NAMED
        .iter()
        .find(|(code, _)| *code == vk)
        .map_or(Key::Other(vk), |(_, key)| *key)
}
/// Bit 30 of WM_KEYDOWN's LPARAM: set when this is the auto-repeat of a
/// held key rather than the first press.
fn is_repeat(lparam: isize) -> bool {
    (lparam as u32) & (1 << 30) != 0
}
/// One WM_CHAR unit, decoded. The starter's whole text-input policy:
/// control characters are not text (Esc, Backspace and Tab want
/// [`app::handle_key`]), and a character outside the BMP arrives as a
/// surrogate pair across two messages, so the first unit is held in
/// `pending` until the second completes it. An orphaned half is
/// dropped rather than passed on as garbage.
fn decode_char(unit: u16, pending: &mut Option<u16>) -> Option<char> {
    // A held high surrogate, now completed by a low one: the pair.
    if let Some(high) = pending.take()
        && (0xDC00..=0xDFFF).contains(&unit)
    {
        let high_part = u32::from(high - 0xD800) << 10;
        let code = 0x1_0000 + high_part + u32::from(unit - 0xDC00);
        return char::from_u32(code);
    }
    // A held high surrogate with no low to follow: dropped above, and
    // this unit is judged on its own, below.
    match unit {
        // A high surrogate: hold it for the next unit.
        0xD800..=0xDBFF => {
            *pending = Some(unit);
            None
        }
        // A lone low surrogate, or a control character: not text.
        0xDC00..=0xDFFF | 0..=0x1F | 0x7F => None,
        _ => char::from_u32(unit as u32),
    }
}
#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // --- the decoders: Win32's packed words, made into the app's types ----
    //
    // Each is pure - bits in, a Point, a Key or a char out - so each is
    // tested here with the bits written out, which is also the only way
    // to see what Win32 actually packs.

    /// WM_*BUTTON*/MOUSEMOVE pack the client pixel as two unsigned
    /// 16-bit words, but a client coordinate CAN be negative (the
    /// pointer is over the window, left of its client area's origin
    /// during a captured drag). The words are i16, not u16.
    #[test]
    fn a_lparam_is_two_signed_words() {
        assert_eq!(signed_i16_pair(0xFFFF_FFFF), (-1, -1));
        assert_eq!(signed_i16_pair(0x0001_FFFF), (-1, 1));
        assert_eq!(signed_i16_pair(0x0140_00F0), (240, 320));
    }
    /// WM_MOUSEWHEEL's delta is the HIGH word of WPARAM, signed: +120 is
    /// a notch away from the user, -120 is a notch toward.
    #[test]
    fn the_wheel_delta_is_the_high_word_signed() {
        assert_eq!(wheel_delta(0x0078_0000), 120);
        assert_eq!(wheel_delta(0xFF88_0000), -120);
    }

    /// A navigation or editing key comes back by name; anything else is
    /// the app's to interpret, as Other(vk).
    #[test]
    fn virtual_keys_map_to_named_keys_or_other() {
        assert_eq!(vk_to_key(0x1B), Key::Escape);
        assert_eq!(vk_to_key(0x0D), Key::Enter);
        assert_eq!(vk_to_key(0x2E), Key::Delete);
        assert_eq!(vk_to_key(0x25), Key::Left);
        assert_eq!(vk_to_key(0x41), Key::Other(0x41));
    }

    /// Bit 30 of WM_KEYDOWN's LPARAM is set when this is the auto-repeat
    /// of a held key, not the first press.
    #[test]
    fn bit_30_says_repeat() {
        assert!(!is_repeat(0));
        assert!(is_repeat(1 << 30));
    }
    /// WM_CHAR delivers one UTF-16 code unit at a time. A character in
    /// the Basic Multilingual Plane is one unit: straight through.
    #[test]
    fn a_bmp_char_decodes_to_itself() {
        let mut pending = None;
        assert_eq!(decode_char(0x0061, &mut pending), Some('a'));
        assert_eq!(decode_char(0x00E9, &mut pending), Some('é'));
        assert_eq!(pending, None);
    }

    /// Control characters arrive as WM_CHAR too (Esc is 0x1B, Backspace
    /// is 0x08) and are NOT text: an app that wants them wants
    /// handle_key. Filtered here, before the app ever sees them.
    #[test]
    fn control_chars_are_not_text() {
        let mut pending = None;
        for unit in [0x1B, 0x08, 0x09, 0x0A, 0x7F] {
            assert_eq!(decode_char(unit, &mut pending), None, "{unit:#04x}");
        }
    }
    /// A character outside the BMP (an emoji, most of CJK's rarer
    /// ideographs) is a SURROGATE PAIR: a high unit then a low one, in
    /// two WM_CHAR messages. The first is held; the second completes it.
    #[test]
    fn a_surrogate_pair_is_joined_into_one_char() {
        let mut pending = None;
        // U+1F600 GRINNING FACE = D83D DE00
        assert_eq!(decode_char(0xD83D, &mut pending), None);
        assert_eq!(pending, Some(0xD83D));
        assert_eq!(decode_char(0xDE00, &mut pending), Some('\u{1F600}'));
        assert_eq!(pending, None);
    }

    /// A high surrogate with no low to follow is dropped, and does not
    /// swallow the character that came after it.
    #[test]
    fn an_orphan_high_surrogate_is_dropped() {
        let mut pending = Some(0xD83D);
        assert_eq!(decode_char(0x0061, &mut pending), Some('a'));
        assert_eq!(pending, None);
    }

    /// A low surrogate that arrives alone has nothing to join.
    #[test]
    fn a_lone_low_surrogate_is_dropped() {
        let mut pending = None;
        assert_eq!(decode_char(0xDE00, &mut pending), None);
        assert_eq!(pending, None);
    } // The pixel -> DIP conversion: Win32 reports physical pixels, the
    // app reasons in DIPs (1/96 inch), and this is the one place the
    // two meet for a pointer position.

    #[test]
    fn px_to_dip_at_96_dpi_is_identity() {
        let p = px_to_dip(200, 150, (96.0, 96.0));
        assert_eq!(p, Point { x: 200.0, y: 150.0 });
    }

    #[test]
    fn px_to_dip_at_144_dpi_divides_by_the_scale() {
        // 150%: 300 physical px is 200 DIPs.
        let p = px_to_dip(300, 225, (144.0, 144.0));
        assert_eq!(p, Point { x: 200.0, y: 150.0 });
    }

    #[test]
    fn px_to_dip_keeps_negative_coordinates_signed() {
        // Across monitors, left of the origin: -144 px at 144 dpi is -96 DIPs.
        let p = px_to_dip(-144, -288, (144.0, 144.0));
        assert_eq!(
            p,
            Point {
                x: -96.0,
                y: -192.0
            }
        );
    }

    // The WM_COPYDATA decoder: untrusted bytes in, a path or nothing out.
    // The pointer checks live in `copydata_path` and cannot be tested
    // without a sender; these pin the policy that comes after them.

    #[test]
    fn a_terminated_utf8_path_decodes() {
        let p = decode_copydata(b"C:\\notes\\a.txt\0").unwrap();
        assert_eq!(p, std::path::PathBuf::from(r"C:\notes\a.txt"));
    }

    #[test]
    fn an_unterminated_path_decodes_too() {
        // cbData is authoritative; a sender that omits the NUL is fine.
        assert_eq!(
            decode_copydata(b"C:\\a.txt").unwrap(),
            std::path::PathBuf::from(r"C:\a.txt")
        );
    }

    #[test]
    fn empty_or_only_a_nul_is_nothing() {
        assert!(decode_copydata(b"").is_none());
        assert!(decode_copydata(b"\0").is_none());
    }

    #[test]
    fn an_embedded_nul_is_not_a_path() {
        // Win32 would open "C:\\a" and never see the rest.
        assert!(decode_copydata(b"C:\\a.txt\0C:\\b.txt\0").is_none());
    }

    #[test]
    fn not_utf8_is_nothing() {
        assert!(decode_copydata(&[0xFF, 0xFE, b'a', 0]).is_none());
        assert!(decode_copydata(b"\xE9\x75").is_none());
    }
}
