// src/win/mod.rs
//
// The floor: the only directory that names windows::Win32. Raw, `unsafe`,
// C rules. Everything above it (src/app.rs) is safe Rust.
//
// [PAIN] #1: the `windows` crate is feature-gated by Win32 *namespace*. You
// enable the parent feature of every type and function you touch, and a
// missing feature produces an "unresolved import" error that does not name
// the feature to add. Find it by grepping the crate's generated source under
// the cargo registry (the path is in the README), and trust that source over
// your memory of the C API. Each feature adds compile time, so resist
// enabling everything.

mod airlock;
mod paint;
mod wrappers;

use windows::core::{HSTRING, Result, w};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, LoadCursorW, RegisterClassExW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, IDC_ARROW, MSG, SW_SHOW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW, WNDCLASS_STYLES, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::app::AppState;

/// Creates one window that owns `state`, and pumps messages until the app
/// quits. Fails only if the window class or the window cannot be created.
pub fn run(title: &str, width: i32, height: i32, state: AppState) -> Result<()> {
    // SAFETY: plain Win32 calls with checked arguments.
    unsafe {
        // [PAIN] #8: GetModuleHandleW(None) means "my own exe".
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("RustWin32Boilerplate");

        // A window CLASS is the template (cursor, WndProc) that windows are
        // created from. Register once per process; windows are instances.
        let wcex = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Repaint the whole window on any resize.
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
            lpfnWndProc: Some(airlock::wndproc),
            hInstance: hinstance.into(),
            // [PAIN] #9: the second argument is a resource ID (IDC_ARROW is a
            // MAKEINTRESOURCE) that the type system calls a wide string.
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // No background brush: WM_PAINT draws everything, and a class
            // brush would flicker on resize.
            hbrBackground: HBRUSH::default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wcex);

        // Box the state and hand Win32 the raw pointer. Win32 treats it as an
        // opaque isize and echoes it back in WM_NCCREATE, which parks it.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            &HSTRING::from(title),
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0),
            CW_USEDEFAULT, // x and y: let Windows place it
            CW_USEDEFAULT,
            width,
            height,
            None, // no parent
            None, // no menu
            Some(hinstance.into()),
            Some(Box::into_raw(Box::new(state)).cast()),
        )?;
        // Returns the previous show state, which is not needed.
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    // THE MESSAGE LOOP. The OS never calls the app on its own; events are
    // pulled from a queue and handed to WndProc.
    //
    // [PAIN] #11: GetMessageW returns BOOL, but that is -1 on error, not
    // just 0 on quit. `while msg.message != WM_QUIT` and `.as_bool()` both
    // read -1 as true, and spin hot forever on an error. `<= 0` stops on both.
    //
    // [PAIN] #10: nothing type-checks this loop against WM_DESTROY's
    // PostQuitMessage. Three rituals (loop, quit message, post) that must all
    // be present.
    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` is a valid out-pointer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break; // 0 = WM_QUIT (clean exit); -1 = error
        }
        // SAFETY: `msg` was filled in by GetMessageW.
        let _ = unsafe { TranslateMessage(&msg) }; // WM_KEYDOWN -> WM_CHAR
        // SAFETY: as above.
        unsafe { DispatchMessageW(&msg) };
    }
    Ok(())
}
