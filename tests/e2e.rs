//! End-to-end: the real window, driven from outside the process.
//!
//! `#[ignore]`d by default - it needs a visible, UNLOCKED desktop (a
//! locked one composites nothing; every pixel check reads black). The
//! gate runs it: `cargo test --test e2e -- --ignored`. The plumbing is
//! `support/`: `app` (one `App` per scenario, and `wait_for`), `win`
//! (the typed Win32 calls, and `Bitmap`'s pixel vocabulary), `theme`
//! (the registry, and the guard that restores it).
//!
//! `E2E_REPEAT=N` runs every scenario N times and reports each
//! attempt - a timing claim is N of N, written down.
#![cfg(windows)]

#[macro_use]
mod support;

use support::win;
use support::{App, secs, wait_for};
use win32_boilerplate::app::{DARK, LIGHT};
use windows::Win32::Foundation::RECT;

/// The harness testing itself: the capture is the client area at the
/// client's size, the paper is a palette colour, and the click marker
/// lands where the click was. A capture bug would fail every pixel
/// check in every scenario; this one fails first, and says so. The
/// marker check is the PS1 harness's `ClickMarker` ([PAIN] #36: it drew
/// 60 DIPs below every click): click at DIP (200, 150), find the gold,
/// and its box's centre must be the click, exactly. Measured as a
/// bounding box, not a sampled pixel: at 125% the old bug shifts by 75
/// px and the window frame is ~72 px tall, so one pixel can be right
/// for the wrong reason. Exact, because the box's centre also pins the
/// capture's ORIGIN, which the size check above cannot.
///
/// No `SetForegroundWindow` here, where the PS1 harness needed it and a
/// 400 ms sleep: `PrintWindow(PW_RENDERFULLCONTENT)` is the compositor's
/// view, and whatever is on top on screen does not matter.
#[test]
#[ignore]
fn harness_capture_is_the_client_area() {
    support::run("harness: capture is the client area", || {
        let mut app = App::launch(&[])?;
        let bmp = win::capture(app.hwnd)?;
        let cr = app.client_rect();
        check!(
            "the capture is the client area, in physical pixels",
            bmp.w == cr.right - cr.left && bmp.h == cr.bottom - cr.top,
            "captured {}x{}, client {}x{}",
            bmp.w,
            bmp.h,
            cr.right - cr.left,
            cr.bottom - cr.top
        );
        let paper = bmp.rgb(bmp.w / 2, bmp.h / 2);
        // EXACTLY the two papers the app's palettes define - imported,
        // not spelled. "Anything dark" passed on a LOCKED desktop, whose
        // captures are black. A capture that is neither palette is not a
        // capture of this app.
        check!(
            "the paper is a palette colour",
            app.palette()?.is_some(),
            "got {paper:?}, which is neither LIGHT's nor DARK's paper"
        );
        // The marker is the same gold in both palettes.
        let gold = win::rgb(LIGHT.marker);
        check!(
            "both palettes draw the same marker",
            gold == win::rgb(DARK.marker),
            "LIGHT {:?}, DARK {:?}",
            gold,
            win::rgb(DARK.marker)
        );

        // Click at DIP (200, 150), in physical pixels.
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        let (cx, cy) = ((200.0 * scale) as i32, (150.0 * scale) as i32);
        win::click(app.hwnd, cx, cy);
        let whole = RECT {
            left: 0,
            top: 0,
            right: bmp.w,
            bottom: bmp.h,
        };
        let bbox = wait_for("the click marker to be painted", secs(5), || {
            win::capture(app.hwnd).ok()?.colour_bbox(whole, gold, 12)
        })?;
        eprintln!(
            "  capture {}x{} at dpi {}; paper {paper:?}; marker bbox L{} T{} R{} B{}; click ({cx}, {cy})",
            bmp.w,
            bmp.h,
            win::dpi(app.hwnd),
            bbox.left,
            bbox.top,
            bbox.right,
            bbox.bottom
        );
        // EXACT, not "within 3 px" as the PS1 harness had it: the marker
        // is a hard-edged square the app draws centred on the click it was
        // given, and a bounding box has no sampling rounding. A 1 px crop
        // offset passes a 3 px tolerance - which a sabotage showed - and
        // the crop's origin is exactly what this probe pins, on top of
        // the size check above.
        let (mx, my) = ((bbox.left + bbox.right) / 2, (bbox.top + bbox.bottom) / 2);
        check!(
            "marker centred on the click",
            mx == cx && my == cy,
            "marker centre ({mx}, {my}), click ({cx}, {cy}) (scale {scale})"
        );
        // `MARKER_RADIUS` is 12 DIPs (d2d.rs, private): spelled here,
        // with the one place it mirrors named. The marker is 2r square.
        const MARKER_SIDE_DIP: f32 = 24.0;
        let side = bbox.right - bbox.left;
        check!(
            "the marker is 2 * MARKER_RADIUS square",
            side == bbox.bottom - bbox.top && (side as f32 - MARKER_SIDE_DIP * scale).abs() <= 1.0,
            "{}x{} at scale {scale}",
            side,
            bbox.bottom - bbox.top
        );
        check!(
            "marker NOT 60 DIPs below the click",
            bbox.bottom < cy + (60.0 * scale) as i32,
            "bottom {} vs click {cy} + 60 DIPs",
            bbox.bottom
        );

        app.close()?;
        Ok(())
    });
}
