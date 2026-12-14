// src/win/mod.rs
//
// The floor: the only directory that names windows::Win32. Raw, `unsafe`,
// C rules.
//
// [PAIN] #1: the `windows` crate is feature-gated by Win32 namespace. A
// missing feature gives an "unresolved import" error that does not name the
// feature to add. Look the API up in the feature search:
// https://microsoft.github.io/windows-rs/features
// Each feature costs compile time.

mod airlock;
mod d2d;
mod paint;

use windows::core::{HSTRING, Result, w};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, LoadCursorW, RegisterClassExW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, IDC_ARROW, MSG, SW_SHOW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW, WNDCLASS_STYLES, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

use crate::app::AppState;
use airlock::WindowBundle;
use d2d::D2dRenderer;

/// Creates one window that owns `state` (and its renderer), and pumps
/// messages until the app quits.
pub fn run(title: &str, width: i32, height: i32, state: AppState) -> Result<()> {
    // The renderer is device-independent until first paint: factories and
    // text format here, render target only once there is a window to bind
    // one to.
    let renderer = D2dRenderer::new()?;

    // SAFETY: plain Win32 calls with checked arguments.
    unsafe {
        // [PAIN] #8: GetModuleHandleW(None) is "my own exe".
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("RustWin32Boilerplate");

        // A window class is the template windows are created from. Register
        // once per process.
        let wcex = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Repaint the whole window on any resize.
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
            lpfnWndProc: Some(airlock::wndproc),
            hInstance: hinstance.into(),
            // [PAIN] #9: a resource ID (IDC_ARROW is a MAKEINTRESOURCE) that
            // the type system calls a wide string.
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // No background brush: WM_PAINT draws everything.
            hbrBackground: HBRUSH::default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wcex);

        // Box the bundle — state plus its renderer — and pass the raw
        // pointer. It comes back in WM_NCCREATE, which parks it.
        let bundle = Box::new(WindowBundle { state, renderer });
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            &HSTRING::from(title),
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0),
            CW_USEDEFAULT, // let Windows place it
            CW_USEDEFAULT,
            width,
            height,
            None,
            None,
            Some(hinstance.into()),
            Some(Box::into_raw(bundle).cast()),
        )?;
        // Returns the previous show state, which is not needed.
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    // The message loop: events are pulled from a queue and handed to WndProc.
    //
    // [PAIN] #11: GetMessageW returns -1 on error, not just 0 on quit. Tests
    // like `!= WM_QUIT` or `.as_bool()` read -1 as true and spin forever.
    // https://learn.microsoft.com/en-us/windows/win32/winmsg/about-messages-and-message-queues
    //
    // [PAIN] #10: nothing checks that this loop, WM_QUIT, and WM_DESTROY's
    // PostQuitMessage agree. All three must be present.
    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` is a valid out-pointer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break; // 0 = WM_QUIT, -1 = error
        }
        // SAFETY: `msg` was filled in by GetMessageW.
        let _ = unsafe { TranslateMessage(&msg) }; // WM_KEYDOWN -> WM_CHAR
        // SAFETY: as above.
        unsafe { DispatchMessageW(&msg) };
    }
    Ok(())
}
