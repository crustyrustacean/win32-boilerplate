// src/win/paint.rs
//
// WM_PAINT. Win32 painting is on-demand: the OS decides when the window
// needs redrawing (resize, uncover, an InvalidateRect) and sends WM_PAINT.
// There is no retained scene, so everything visible is redrawn from state
// on every call.

use windows::core::Result;
use windows::Win32::Foundation::{COLORREF, RECT, HWND};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, FillRect, SetBkMode, SetTextColor,
    DT_NOPREFIX, DT_SINGLELINE, DRAW_TEXT_FORMAT, PAINTSTRUCT, TRANSPARENT,
};

use super::wrappers::AutoBrush;
use crate::app;

const HEADER_HEIGHT: i32 = 60;
const MARKER_RADIUS: i32 = 12;

// [PAIN] #5: COLORREF is 0x00BBGGRR. The byte order is BGR, and nothing in
// the API says so.
const HEADER_COLOR: COLORREF = COLORREF(0x0020A0E8);
const BODY_COLOR: COLORREF = COLORREF(0x00F0F0F0);
const MARKER_COLOR: COLORREF = COLORREF(0x0000D7FF);
const HEADER_TEXT_COLOR: COLORREF = COLORREF(0x00FFFFFF);

/// Everything one frame draws that comes from the app state, copied out of
/// it. Painting works only from this, so it holds no reference into it.
#[derive(Clone)]
pub(super) struct Frame {
    /// [PAIN] #6: the wide-string API. `w!` covers literals only, so a
    /// built string is encoded to UTF-16 by hand.
    header_text: Vec<u16>,
    last_click: Option<(i32, i32)>,
}

/// Snapshots the app state. Called inside a short borrow; the frame is
/// owned and borrows nothing.
pub(super) fn frame(state: &app::AppState) -> Frame {
    Frame {
        header_text: app::header_text(state).encode_utf16().collect(),
        last_click: state.last_click,
    }
}

/// The client rectangle, in pixels.
fn client_rect(hwnd: HWND) -> Result<RECT> {
    let mut rect = RECT::default();
    // SAFETY: out-pointer to an initialized local.
    unsafe { GetClientRect(hwnd, &mut rect)? };
    Ok(rect)
}

/// Paints one frame. Must only be called from WM_PAINT.
pub(super) fn paint(hwnd: HWND, frame: &Frame) -> Result<()> {
    // Everything that can fail happens BEFORE BeginPaint. An early `?`
    // between BeginPaint and EndPaint would skip EndPaint, the dirty region
    // would never be validated, and Windows would resend WM_PAINT forever.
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
        // Header strip, then body wash.
        FillRect(hdc, &RECT { bottom: HEADER_HEIGHT, ..client }, header_brush.handle());
        FillRect(hdc, &RECT { top: HEADER_HEIGHT, ..client }, body_brush.handle());

        // Header text. DrawTextW's flags are fiddly; one line and no '&'
        // accelerator processing covers the common case.
        SetTextColor(hdc, HEADER_TEXT_COLOR);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(
            hdc,
            &mut header_text,
            &mut text_rect,
            DRAW_TEXT_FORMAT(DT_SINGLELINE.0 | DT_NOPREFIX.0),
        );

        // Click marker.
        if let (Some((x, y)), Some(brush)) = (frame.last_click, marker_brush.as_ref()) {
            let r = MARKER_RADIUS;
            FillRect(
                hdc,
                &RECT { left: x - r, top: y - r, right: x + r, bottom: y + r },
                brush.handle(),
            );
        }

        // Validates the dirty region. Without it, WM_PAINT repeats forever.
        let _ = EndPaint(hwnd, &ps);
    }
    Ok(())
}
