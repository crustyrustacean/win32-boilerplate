// src/win/paint.rs
//
// Sub-system: the paint pipeline. The WM_PAINT contract, as a sequence:
//
//   frame()   - snapshot the app state into an owned `Frame`
//               (the reentrancy rule in data form: no reference into
//               AppState survives this call)
//   layout()  - build the retained IDWriteTextLayout for the frame's text
//               (device-independent: no window or GPU involved)
//   draw()    - present the frame; recover device loss here, once
//
// The renderer (win/d2d.rs) owns HOW; this module owns the ORDER, and the
// order is the contract ([PAIN] #12 - see d2d.rs).

use windows::Win32::Foundation::HWND;
use windows::core::Result;

use super::d2d::{self, D2dRenderer};

// The snapshot lives with the renderer's types; the airlock calls it.
pub(super) use d2d::{Frame, frame};

/// Lays out the frame. The layout is retained by the renderer — it is the
/// upgrade surface for caret and selection queries (see [`super::d2d`]).
pub(super) fn layout(r: &mut D2dRenderer, hwnd: HWND, frame: &Frame) -> Result<()> {
    let (dpi_x, dpi_y) = r.dpi(hwnd);
    let Some((w, h)) = client_dip(hwnd, dpi_x, dpi_y)? else {
        return Ok(()); // minimized
    };
    r.layout(frame, w, h)
}

/// Draws one frame. Device loss is recovered here: rebuild the target and
/// redraw once, in the same WM_PAINT, so the user never sees a blank frame.
pub(super) fn draw(r: &mut D2dRenderer, hwnd: HWND, frame: &Frame) -> Result<()> {
    match r.draw(hwnd, frame) {
        Ok(()) => Ok(()),
        Err(e) => {
            r.recreate(hwnd)?;
            // One retry, same frame. A second failure is real and reported.
            r.draw(hwnd, frame).map_err(|_| e)
        }
    }
}

/// The client area in DIPs, or None when there is nothing to draw.
fn client_dip(hwnd: HWND, dpi_x: f32, dpi_y: f32) -> Result<Option<(f32, f32)>> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut rect = RECT::default();
    // SAFETY: out-pointer to an initialized local.
    unsafe { GetClientRect(hwnd, &mut rect)? };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return Ok(None);
    }
    Ok(Some((w as f32 * 96.0 / dpi_x, h as f32 * 96.0 / dpi_y)))
}
