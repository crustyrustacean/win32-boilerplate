// ============================================================================
// win32-boilerplate — a minimal native Win32 starter in Rust.
// ============================================================================
//
// This is the smallest honest Win32 app: window class, WndProc, message loop,
// GDI painting, one input handler. No framework, no dependencies beyond the
// Microsoft `windows` crate (which is just typed bindings over the real API).
//
// WHAT IS MARKED WITH [PAIN]:
// every place we hit friction building this, annotated at the exact line.
// Read the comments top to bottom and you've had the real tour.
//
// ABSORBED from the rusty-notepad project (its good ideas, merged back here):
//   • Result-returning handlers with a visible error path (their idea, our fix:
//     errors are logged + DefWindowProcW'd, never silently swallowed)
//   • the `state()` recovery helper (one definition of "how state is found")
//   • the `<= 0` message-loop termination test (they were right; see PAIN #11)
//   • AutoBrush RAII — PAIN #7 is now FIXED in the starter, not just flagged
//   • a WM_SIZE handler showing the second lparam packing convention
//
// WORKS ON: rustc 1.100, windows crate 0.62.2, edition 2024.
// (Signatures below are version-specific; the windows crate reshapes them
// between minor releases. See "VERSION DRIFT" at the bottom.)
//
// Build:  cargo build --release   (~6s, ~134 KB exe, links system DLLs only)
// Run:    cargo run --release

// The `windows` crate is feature-gated by Win32 *namespace*. You enable the
// parent feature of every type/function you touch. Missing features produce
// "unresolved import" errors that don't tell you which feature to add —
// [PAIN] #1: you discover the right feature by grepping the crate source in
// ~/.cargo/registry/src/.../windows-0.62.2/src/Windows/Win32/...
// Four features cover a basic GUI app; each adds compile time, so resist
// enabling everything.
use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
            InvalidateRect, SetBkMode, SetTextColor, DT_NOPREFIX, DT_SINGLELINE,
            DRAW_TEXT_FORMAT, HBRUSH, PAINTSTRUCT, TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
            GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassExW,
            SetWindowLongPtrW, ShowWindow, TranslateMessage, CREATESTRUCTW, CS_HREDRAW,
            CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, IDC_ARROW, MSG, SW_SHOW,
            WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROY, WM_LBUTTONDOWN, WM_NCCREATE, WM_PAINT,
            WM_SIZE, WNDCLASSEXW, WNDCLASS_STYLES, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};

// ----------------------------------------------------------------------------
// Per-window state.
//
// [PAIN] #2: WndProc has no `&mut self`. It is a bare C callback:
//   fn(hwnd, msg, wparam, lparam) -> result
// Rust gives you no `self`, no closure, no captured state. The OS hands you an
// opaque window handle and you must recover your state from it. The idiomatic
// pattern is below: Box the state, smuggle the raw pointer through
// CreateWindowExW's `lpparam`, catch it in WM_NCCREATE, park it in the
// window's GWLP_USERDATA slot, and pull it back out on every message.
//
// The old tutorial trick — a `static mut` global — is now DENIED by Rust 2024
// (`static_mut_refs`): creating references to `static mut` is a hard error,
// not a warning. Which is good: the static pattern breaks the moment you have
// two windows.
struct AppState {
    clicks: u32,
    last_click: (i32, i32),
    width: i32,  // client size, kept current by WM_SIZE
    height: i32,
}

// Recover the parked state pointer from a window handle. Doing this through a
// named helper (absorbed from the rusty-notepad project) beats inlining the
// cast at every handler: one definition of "how state is found".
// [PAIN] #4: this cast is unverifiable — an isize claims to be a pointer.
unsafe fn state(hwnd: HWND) -> *mut AppState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState }
}

// ----------------------------------------------------------------------------
// A tiny RAII wrapper — the first brick of the "wrapper layer" this project's
// README describes. The windows crate hands you raw HBRUSHs; Drop turns
// "must remember to DeleteObject" (PAIN #7) into "impossible to forget".
//
// The wrapper test from the README: can safe code above this, used naively,
// cause a resource leak? No — the handle is consumed at construction and
// released exactly once, on drop. (Absorbed lesson: boilerplate code that
// knowingly leaks is a teaching point ONCE; a starter you copy from should
// start you on the habit.)
struct AutoBrush(HBRUSH);

impl AutoBrush {
    fn solid(color: COLORREF) -> Result<Self> {
        // CreateSolidBrush returns NULL on failure rather than an Err —
        // a Win32 convention (many GDI functions do this). We surface it.
        let brush = unsafe { CreateSolidBrush(color) };
        if brush.0.is_null() {
            return Err(Error::empty());
        }
        Ok(Self(brush))
    }
}

impl Drop for AutoBrush {
    fn drop(&mut self) {
        // BOOL return ignored: nothing sensible to do if deletion fails
        // during drop (and panicking in drop is worse).
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

// ============================================================================
// THE WNDPROC.
//
// [PAIN] #3 — the true origin of evil, in two layers:
//
// Layer 1 (tedium): raw wparam/lparam decoding. Mouse coords arrive packed
// into one isize: x = low 16 bits, y = high 16 bits, sign-extended. Every
// message has its own packing convention. You will hand-decode them or write
// helpers. The `match` below is also your entire "event system".
//
// Layer 2 (genuinely dangerous): this is a REENTRANT callback into untracked
// mutable state. Certain Win32 calls pump messages SYNCHRONOUSLY and re-enter
// this function down the same call stack — UpdateWindow, MessageBox, menu
// tracking, window dragging. If you are holding `&mut AppState` (we always
// are: see `state_ptr`) and you call one, the re-entrant message handler
// creates a SECOND `&mut` to the same state: aliasing mutable references,
// undefined behavior by Rust's rules. The compiler cannot see any of this —
// the pointer arrives via an isize round-trip through the OS.
//
// THE RULE this boilerplate follows: never hold the state reference across a
// call that might pump messages. Use "post-style" APIs that defer work through
// the message queue instead — InvalidateRect (paint later) not UpdateWindow
// (paint NOW, re-entrantly). PostMessage not SendMessage.
// ============================================================================
unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM, // message-specific payload, packing varies per message
    lparam: LPARAM, // ... ditto. u32 msg + two isize payloads = the whole API.
) -> LRESULT {
    // --- WM_NCCREATE: the first message a window ever receives. --------------
    // This is where the state pointer gets parked. cs.lpCreateParams is the
    // `Some(Box::into_raw(state).cast())` we passed to CreateWindowExW below.
    if msg == WM_NCCREATE {
        // [PAIN] #4: raw pointer choreography, by hand, with no help.
        // `lparam.0` is the pointer; cast, deref, extract, re-park. `unsafe`
        // because this is the exact spot where Rust stops checking anything.
        // (Edition 2024: `unsafe fn` bodies no longer imply an unsafe block —
        // you mark each operation explicitly. Keep them tight.)
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        let state = cs.lpCreateParams.cast::<AppState>();
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize) };
        // MUST fall through to DefWindowProcW here — returning early would
        // fail window creation. (Silently. Welcome to Win32.)
    }

    // Recover the state pointer. It is null before WM_NCCREATE parks it
    // (messages can arrive in that gap; each handler guards this).
    let state_ptr = unsafe { state(hwnd) };

    // THE WNDPROC INNER — handlers return Result. (Absorbed from
    // rusty-notepad, with one fix: their outer trampoline turned any Err
    // into `LRESULT(0)` — a silent swallow. We surface failures the one way
    // WndProc allows: log to stderr, then still fall back to DefWindowProcW.
    // A real app would route this to a dialog or a log file.)
    let outcome = wndproc_inner(hwnd, msg, wparam, lparam, state_ptr);
    match outcome {
        Ok(lresult) => lresult,
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

// The safe-ish dispatch body. Receives the raw state pointer; each handler
// decides (and documents) how it borrows. Returns Result so handler code can
// use `?` against Win32 calls that return windows_core::Result — the
// alternative is silent Ok(0) on failure, which hides bugs.
fn wndproc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    state_ptr: *mut AppState,
) -> Result<LRESULT> {
    match msg {
        // --- PAINT -----------------------------------------------------------
        // Win32 painting is on-demand: the OS decides when your window needs
        // redrawing (resize, uncover, explicit InvalidateRect) and sends this.
        // You must handle it; there is no retained scene. Anything you want
        // visible must be redrawn here, every time, from scratch.
        WM_PAINT => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0)); // pre-NCCREATE message; nothing to draw with
            }
            // [PAIN] #4 (continued): dereferencing the parked pointer is the
            // moment we reassert "this isize really points at our AppState" —
            // a claim nothing has verified. This `&mut` lives only inside this
            // handler; do NOT let it cross a message-pumping call.
            let state = unsafe { &mut *state_ptr };

            // BeginPaint/EndPaint bracket all painting; they also validate the
            // dirty region — skip EndPaint and Windows will keep re-sending
            // WM_PAINT forever.
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rc = RECT::default();
            unsafe { GetClientRect(hwnd, &mut rc)? };

            // Header strip (blue). COLORREF is 0x00BBGGRR — [PAIN] #5: BGR
            // byte order, not RGB, and nobody warns you. AutoBrush frees each
            // brush at scope exit — no leak, no DeleteObject choreography.
            let header_brush = AutoBrush::solid(COLORREF(0x0020A0E8))?;
            unsafe { FillRect(hdc, &RECT { bottom: 60, ..rc }, header_brush.0) };

            // Body wash (light gray).
            let body_brush = AutoBrush::solid(COLORREF(0x00F0F0F0))?;
            unsafe { FillRect(hdc, &RECT { top: 60, ..rc }, body_brush.0) };

            // Text. Wide strings (UTF-16) everywhere — [PAIN] #6: you encode
            // with .encode_utf16() by hand (the `w!` macro covers literals
            // only). DrawTextW's slicing/format flags are fiddly; DT_SINGLELINE
            // + DT_NOPREFIX covers the common case.
            unsafe { SetTextColor(hdc, COLORREF(0x00FFFFFF)) }; // white
            unsafe { SetBkMode(hdc, TRANSPARENT) };
            let mut wide: Vec<u16> =
                format!("Native Win32 from Rust — clicks: {}", state.clicks)
                    .encode_utf16()
                    .collect();
            let mut header_text = RECT {
                left: 16,
                top: 14,
                right: rc.right,
                bottom: 50,
            };
            unsafe {
                DrawTextW(
                    hdc,
                    &mut wide,
                    &mut header_text,
                    DRAW_TEXT_FORMAT(DT_SINGLELINE.0 | DT_NOPREFIX.0),
                )
            };

            // Click marker (orange) at last click — same AutoBrush pattern.
            let (x, y) = state.last_click;
            if x > 0 {
                let marker_brush = AutoBrush::solid(COLORREF(0x0000D7FF))?;
                let r = 12;
                unsafe {
                    FillRect(
                        hdc,
                        &RECT {
                            left: x - r,
                            top: y - r,
                            right: x + r,
                            bottom: y + r,
                        },
                        marker_brush.0,
                    )
                };
            }
            // PAIN #7 (brush leaks) is now FIXED by AutoBrush above, not
            // merely documented. The fix cost ~20 lines and is the model for
            // every "Win32 makes it YOUR problem" resource in a real app.

            let _ = unsafe { EndPaint(hwnd, &ps) };
            Ok(LRESULT(0))
        }

        // --- RESIZE -----------------------------------------------------------
        // Sent after the user (or layout) changes the window size. Note the
        // lparam packing differs from WM_LBUTTONDOWN: here BOTH halves are
        // unsigned — width in the low 16, height in the high 16. Same isize,
        // opposite signedness, per-message conventions (PAIN #3, layer 1).
        WM_SIZE => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };
            state.width = (lparam.0 & 0xFFFF) as u16 as i32;        // new width
            state.height = ((lparam.0 >> 16) & 0xFFFF) as u16 as i32; // new height
            // Size Changes don't automatically repaint when the class style
            // has CS_HREDRAW|CS_VREDRAW — those flags force full repaints on
            // any horizontal/vertical resize, which is why the window stays
            // correct with no work here. Drop those flags and you'd need
            // InvalidateRect yourself.
            Ok(LRESULT(0))
        }

        // --- INPUT ------------------------------------------------------------
        WM_LBUTTONDOWN => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };

            state.clicks += 1;
            // [PAIN] #3 in action: decode lparam by hand. Low 16 bits = x,
            // high 16 = y, each needing u16→i16 sign-extension (click coords
            // CAN be negative — multi-monitor layouts). Compare WM_SIZE above:
            // same packing, no sign-extension. Conventions are per-message.
            state.last_click = (
                (lparam.0 & 0xFFFF) as u16 as i16 as i32,         // x
                ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32, // y
            );
            // Request a repaint — via the QUEUE, not synchronously. If we
            // called UpdateWindow here we'd re-enter WndProc while holding
            // `state` (see Layer 2 above). InvalidateRect just marks the
            // window dirty; WM_PAINT arrives later, at top of stack. Safe.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        // --- TEARDOWN ----------------------------------------------------------
        WM_DESTROY => {
            // Free the boxed state. (Box::from_raw of the parked pointer.)
            // [PAIN] #4 again: everything the type system would do for you,
            // done by hand, and forgetting it is a silent memory leak.
            let ptr = unsafe { state(hwnd) };
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
            // Ask the message loop (below) to exit. Without PostQuitMessage,
            // GetMessageW never returns false and the process hangs around
            // forever after the window closes.
            unsafe { PostQuitMessage(0) };
            Ok(LRESULT(0))
        }

        // EVERYTHING else — move/resize/focus/keyboard/thousands more —
        // MUST be forwarded or the window misbehaves in ways that are hard
        // to connect to the missing default.
        _ => Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
    }
}

fn main() -> Result<()> {
    // Nearly every Win32 function is `unsafe`: it's a C API with C's rules.
    // The crate does not — and cannot — make the API safe. The `unsafe` here
    // is honest signage: it says "the borrow checker's guarantees end at this
    // boundary." Real apps tend to shrink these blocks per-handler.
    unsafe {
        // [PAIN] #8: GetModuleHandleW(None) = "my own exe". Returns
        // windows_core::Result here (the crate's one ergonomic kindness).
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("RustWin32Boilerplate"); // w! = UTF-16 literal macro

        // A window CLASS is the template (icon, cursor, WndProc) a window is
        // created from. Register once per process; windows are instances.
        let wcex = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0), // repaint on resize
            lpfnWndProc: Some(wndproc),                          // the callback
            hInstance: hinstance.into(),
            // [PAIN] #9: LoadCursorW's second arg is a resource ID masquerading
            // as a wide string (IDC_ARROW is a MAKEINTRESOURCE). The type
            // system just calls it PCWSTR and lets you find out at runtime.
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // NULL background brush: we paint everything ourselves in
            // WM_PAINT. A class brush here would flicker on resize anyway.
            hbrBackground: HBRUSH(std::ptr::null_mut()),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wcex);

        // Box the state; hand Win32 the raw pointer via lpparam. Win32 treats
        // it as an opaque isize — it just echoes it back in WM_NCCREATE.
        let state = Box::new(AppState {
            clicks: 0,
            last_click: (0, 0),
            width: 0,
            height: 0,
        });

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),                    // no extended styles
            class_name,
            w!("win32-boilerplate"),               // title bar text
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0), // normal window
            CW_USEDEFAULT,                         // x: let Windows place it
            CW_USEDEFAULT,                         // y
            800,                                   // width
            500,                                   // height
            None,                                  // parent: none (top-level)
            None,                                  // menu: none
            Some(hinstance.into()),
            Some(Box::into_raw(state).cast()), // → arrives as WM_NCCREATE's lparam
        )?;

        // BOOL return (prior SW_* value) — irrelevant here, hence `let _`.
        let _ = ShowWindow(hwnd, SW_SHOW);

        // THE MESSAGE LOOP. Your app's real "main". The OS never calls you;
        // you pull events from a queue and dispatch them to WndProc.
        //
        // [PAIN] #11 (absorbed from rusty-notepad, which got this RIGHT and
        // saved this boilerplate from a latent bug): GetMessageW returns
        // BOOL — but it returns -1 (0xFFFFFFFF) ON ERROR, not just 0 on quit.
        // The common `while msg.message != WM_QUIT` or `.as_bool()` patterns
        // treat -1 as TRUE: an error (e.g. an invalid hwnd filter) spins the
        // loop hot, forever. Test `.0 == -1` explicitly and bail.
        //
        // [PAIN] #10: nothing type-checks this dance — the loop, the quit
        // message, and WM_DESTROY's PostQuitMessage are three loosely-coupled
        // rituals that must all be present and correct.
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                break; // 0 = WM_QUIT (clean exit); -1 = error (log-or-die, NEVER spin)
            }
            let _ = TranslateMessage(&msg); // keyboard: WM_KEYDOWN → WM_CHAR
            DispatchMessageW(&msg); // → your WndProc
        }
    }
    Ok(()) // exit code; WM_QUIT's wParam (a real exit code) is ignored here
}

// ============================================================================
// VERSION DRIFT — read before upgrading the `windows` crate.
//
// Building this against an earlier from-memory draft, 0.62 changed:
//   • FillRect now takes HBRUSH BY VALUE (was &HBRUSH)
//   • WNDCLASSEXW.hCursor is HCURSOR, not Option<HCURSOR>
//   • GetClientRect lives in UI::WindowsAndMessaging, not Graphics::Gdi
//   • ShowWindow takes HWND by value
//   • WNDCLASSEXW.hbrBackground is HBRUSH, not Option<HBRUSH>
// The crate reshapes nullability, ownership, and module placement between
// minor releases. When a signature "can't be right", grep the generated
// source: ~/.cargo/registry/src/*/windows-0.62.2/src/Windows/Win32/...
// and trust the source over your memory of the C API.
//
// NEXT STEPS for a real app (in the order you'll feel the need):
//   1. DPI awareness manifest — without it your window renders at 96-DPI
//      size and BLURS on scaled displays. embed-resource/winres in build.rs.
//   2. Direct2D/DirectWrite (features Win32_Graphics_Direct2D/_DirectWrite)
//      — GDI is fine for utility UI, painful for anything richer.
//   3. A dispatch macro or RefCell-based state to turn reentrancy mistakes
//      into loud panics instead of silent UB.
// ============================================================================
