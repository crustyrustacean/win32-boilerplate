// src/win/paint.rs
//
// WM_PAINT. Painting is on-demand and nothing is retained: the OS asks for a
// redraw (resize, uncover, InvalidateRect) and the whole window is drawn
// again from state.

use windows::core::Result;
use windows::Win32::Foundation::{COLORREF, RECT, HWND};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, FillRect, SetBkMode, SetTextColor, DT_NOPREFIX, DT_SINGLELINE,
    DRAW_TEXT_FORMAT, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use super::wrappers::AutoBrush;
use crate::app;

const HEADER_HEIGHT: i32 = 60;
const MARKER_RADIUS: i32 = 12;

// [PAIN] #5: COLORREF is 0x00BBGGRR. Byte order is BGR, and nothing says so.
const HEADER_COLOR: COLORREF = COLORREF(0x0020A0E8);
const BODY_COLOR: COLORREF = COLORREF(0x00F0F0F0);
const MARKER_COLOR: COLORREF = COLORREF(0x0000D7FF);
const HEADER_TEXT_COLOR: COLORREF = COLORREF(0x00FFFFFF);

/// What one frame draws, copied out of the app state. Painting uses only
/// this, so it holds no reference into the state.
#[derive(Clone)]
pub(super) struct Frame {
    // [PAIN] #6: wide strings everywhere. `w!` covers literals only.
    header_text: Vec<u16>,
    last_click: Option<(i32, i32)>,
}

/// Snapshots the state. Called inside a short borrow; borrows nothing.
pub(super) fn frame(state: &app::AppState) -> Frame {
    Frame {
        header_text: app::header_text(state).encode_utf16().collect(),
        last_click: state.last_click,
    }
}

fn client_rect(hwnd: HWND) -> Result<RECT> {
    let mut rect = RECT::default();
    // SAFETY: out-pointer to an initialized local.
    unsafe { GetClientRect(hwnd, &mut rect)? };
    Ok(rect)
}

/// Paints one frame. Call only from WM_PAINT.
pub(super) fn paint(hwnd: HWND, frame: &Frame) -> Result<()> {
    // Everything that can fail runs before BeginPaint. An early return
    // between BeginPaint and EndPaint would skip EndPaint, leave the dirty
    // region unvalidated, and WM_PAINT would repeat forever.
    // https://learn.microsoft.com/en-us/windows/win32/learnwin32/painting-the-window
    let client = client_rect(hwnd)?;
    let header_brush = AutoBrush::solid(HEADER_COLOR)?;
    let body_brush = AutoBrush::solid(BODY_COLOR)?;
    let marker_brush = match frame.last_click {
        Some(_) => Some(AutoBrush::solid(MARKER_COLOR)?),
        None => None,
    };
    let mut header_text = frame.header_text.clone();
    let mut text_rect = RECT { left: 16, top: 14, right: client.right, bottom: 50 };

    // Nothing from here to EndPaint can fail.
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: `hwnd` is the window being painted; `ps` is an out-pointer.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    // SAFETY: `hdc` is valid until EndPaint; the brushes live to scope exit.
    unsafe {
        FillRect(hdc, &RECT { bottom: HEADER_HEIGHT, ..client }, header_brush.handle());
        FillRect(hdc, &RECT { top: HEADER_HEIGHT, ..client }, body_brush.handle());

        SetTextColor(hdc, HEADER_TEXT_COLOR);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(
            hdc,
            &mut header_text,
            &mut text_rect,
            DRAW_TEXT_FORMAT(DT_SINGLELINE.0 | DT_NOPREFIX.0),
        );

        if let (Some((x, y)), Some(brush)) = (frame.last_click, marker_brush.as_ref()) {
            let r = MARKER_RADIUS;
            FillRect(
                hdc,
                &RECT { left: x - r, top: y - r, right: x + r, bottom: y + r },
                brush.handle(),
            );
        }

        // Validates the dirty region.
        let _ = EndPaint(hwnd, &ps);
    }
    Ok(())
}
