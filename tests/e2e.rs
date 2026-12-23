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
use support::{App, Scratch, id_of, secs, wait_for};
use win32_boilerplate::app::{self, Command, DARK, LIGHT};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDNO};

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
        // The marker is `2 * MARKER_RADIUS` square, read from the app -
        // the same constant the renderer draws from and the hit test
        // reads, so this cannot drift from either.
        let marker_side_dip = 2.0 * app::MARKER_RADIUS;
        let side = bbox.right - bbox.left;
        check!(
            "the marker is 2 * MARKER_RADIUS square",
            side == bbox.bottom - bbox.top && (side as f32 - marker_side_dip * scale).abs() <= 1.0,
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

/// The canvas floor, end to end on the real window: a marker is placed,
/// DRAGGED - which needs mouse capture, WM_MOUSEMOVE, and a repaint per
/// move - and cleared with a key. The drag goes out of the client area
/// and back, so a release that never arrived in the right place still
/// ends the drag where the pointer is. Every step reads the window's
/// pixels, not its state.
#[test]
#[ignore]
fn canvas_drag_and_clear() {
    support::run("canvas: drag the marker, then clear it", || {
        let mut app = App::launch(&[])?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        let px = |dips: f32| (dips * scale).round() as i32;
        let gold = win::rgb(LIGHT.marker);
        let whole = app.client_rect();
        let centre = |r: RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        // Wait until the marker's CENTRE is within `tol` px of (x, y) -
        // not merely until some gold exists, which the marker's PREVIOUS
        // position already satisfies. The wait is the claim.
        let marker_at = |what: &str, x: i32, y: i32, tol: i32| -> support::Result<RECT> {
            wait_for(what, secs(5), || {
                let r = win::capture(app.hwnd).ok()?.colour_bbox(whole, gold, 12)?;
                let (cx, cy) = centre(r);
                ((cx - x).abs() <= tol && (cy - y).abs() <= tol).then_some(r)
            })
        };

        // 1. Press on empty canvas: the marker appears under the pointer.
        // The capture request is part of the press, so the button is
        // still down here - this IS the start of a drag.
        win::button_down(app.hwnd, px(200.0), px(150.0));
        let r = marker_at("the marker under the press", px(200.0), px(150.0), 1)?;
        let (mx, my) = centre(r);
        win::button_up(app.hwnd, mx, my);

        // 2. Press ON the marker and drag: the marker follows, move by move.
        win::button_down(app.hwnd, mx, my);
        win::mouse_move(app.hwnd, px(260.0), px(190.0));
        marker_at("the marker to follow the pointer", px(260.0), px(190.0), 2)?;
        // Out of the client area and back: capture keeps the moves coming,
        // so the marker ends exactly where the pointer is released.
        let cr = app.client_rect();
        win::mouse_move(app.hwnd, cr.right + 40, cr.bottom + 40);
        win::mouse_move(app.hwnd, px(320.0), px(220.0));
        marker_at("the marker at the drag's end", px(320.0), px(220.0), 1)?;
        win::button_up(app.hwnd, px(320.0), px(220.0));

        // 3. A move after the release must NOT drag: the marker stays
        // where the release left it. (The move is fenced, so a marker that
        // had followed it is a marker at the wrong place.)
        win::mouse_move(app.hwnd, px(80.0), px(80.0));
        marker_at(
            "the marker to stay put after a move with no button down",
            px(320.0),
            px(220.0),
            1,
        )?;

        // 4. Delete clears it: no gold anywhere in the client area.
        win::key(app.hwnd, 0x2E); // VK_DELETE
        wait_for("the marker to be cleared", secs(5), || {
            let bmp = win::capture(app.hwnd).ok()?;
            (bmp.colour_bbox(whole, gold, 12).is_none()).then_some(())
        })?;
        app.close()?;
        Ok(())
    });
}
/// `WM_MOUSEWHEEL` is the one mouse message whose position is in SCREEN
/// coordinates, not client. [PAIN] #55: the floor converts before the app
/// is asked. This scenario posts the wheel the way Windows does - with
/// screen coordinates, and the window NOT at the origin - and reads
/// where the app thought the pointer was, from the marker it places there.
/// A floor that forgot ScreenToClient puts the marker off by the window's
/// whole screen offset, and fails here by name.
#[test]
#[ignore]
fn wheel_position_is_client() {
    support::run(
        "canvas: the wheel's position arrives in client coordinates",
        || {
            let mut app = App::launch(&[])?;
            let scale = win::dpi(app.hwnd) as f32 / 96.0;
            let px = |dips: f32| (dips * scale).round() as i32;
            let gold = win::rgb(LIGHT.marker);
            let whole = app.client_rect();
            // Where the client area's (200, 150) is on the SCREEN: the
            // window is not at the origin (CW_USEDEFAULT), so this is not
            // the client position, and the difference is the whole test.
            let origin = win::client_origin(app.hwnd)?;
            let (sx, sy) = (origin.0 + px(200.0), origin.1 + px(150.0));
            check!(
                "the window is not at the screen origin (or this probe is blind)",
                origin.0 > 0 || origin.1 > 0,
                "client origin is ({}, {})",
                origin.0,
                origin.1
            );
            win::wheel(app.hwnd, sx, sy, 120);
            let r = wait_for("the marker under the wheel", secs(5), || {
                win::capture(app.hwnd).ok()?.colour_bbox(whole, gold, 12)
            })?;
            let (mx, my) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            check!(
                "the marker is at the wheel's CLIENT position",
                (mx - px(200.0)).abs() <= 1 && (my - px(150.0)).abs() <= 1,
                "marker centre ({mx}, {my}), wheel at client ({}, {}) / screen ({sx}, {sy})",
                px(200.0),
                px(150.0)
            );
            app.close()?;
            Ok(())
        },
    );
}
/// The window exists, is titled from state, carries ITS OWN icon on the
/// class, and a fetch is visible in the title from start to finish.
///
/// The icons: `GCLP_HICON` / `GCLP_HICONSM` are the class's, and must be
/// set and must not be the system default ([PAIN] #48: `WM_GETICON`
/// reports window icons only, and truthfully says "none" here). The
/// check is that the RESOURCE PIPELINE works, so it has teeth even while
/// the icon is a placeholder.
///
/// The fetch is the one scenario that needs the network (example.com):
/// the title carries ` (fetching...)` while it is in flight and `*`
/// once the body is the document. The busy title may be gone before the
/// first poll - example.com is fast - so "visible" is: busy, OR already
/// done. Two waits, two names, so a dead network reads as "the fetch to
/// start", not as a mystery. The document is dirty afterwards, so the
/// close answers the question.
#[test]
#[ignore]
fn launch_and_title() {
    support::run("launch and title", || {
        let mut app = App::launch(&[])?;
        check!(
            "a fresh document is titled Untitled",
            app.title() == "Untitled",
            "got '{}'",
            app.title()
        );

        let (big, small) = win::class_icons(app.hwnd);
        let default = win::default_icon();
        check!(
            "the window class has a large icon, and it is ours",
            big != 0 && big != default,
            "GCLP_HICON is {}",
            if big == 0 {
                "null"
            } else {
                "the system default"
            }
        );
        check!(
            "the window class has a small icon, and it is ours",
            small != 0 && small != default,
            "GCLP_HICONSM is {}",
            if small == 0 {
                "null"
            } else {
                "the system default"
            }
        );

        app.command(id_of(Command::Fetch));
        let busy = wait_for(
            "the fetch to start (busy) or finish (dirty)",
            secs(10),
            || {
                let t = app.title();
                (t == "Untitled* (fetching...)" || t == "Untitled*").then_some(t)
            },
        )?;
        eprintln!("  fetch first seen as: {busy:?}");
        check!(
            "the fetch is dirty or busy, never clean",
            busy != "Untitled",
            "got '{busy}'"
        );
        wait_for(
            "the fetch to finish (the busy title to go)",
            secs(15),
            || (app.title() == "Untitled*").then_some(()),
        )?;

        let status = app.discard_and_close()?;
        check!(
            "a dirty document closes cleanly after No",
            status.code() == Some(0),
            "exit code {:?}",
            status.code()
        );
        Ok(())
    });
}

/// Dirty the document (a fetch - the only way, in this app), then File >
/// New must ASK: the triad, not a silent clear. While the box is up, a
/// second New and an Open are both REFUSED - one question wins ([PAIN]
/// #27: the box pumps messages, so the menu works under it). Cancel
/// keeps the document; No discards it.
///
/// The "no second box / no Open dialog" check is a NEGATIVE, and a fence
/// cannot prove a negative: `sync()` returns from inside the first box's
/// message loop. So it is given time, and the sleep says why.
#[test]
#[ignore]
fn unsaved_triad() {
    support::run("unsaved changes: the triad, and reentrancy", || {
        let mut app = App::launch(&[])?;
        app.command(id_of(Command::Fetch));
        app.wait_dirty()?;
        wait_for("the fetch to finish", secs(15), || {
            (!app.title().contains("fetching")).then_some(())
        })?;

        app.command(id_of(Command::New));
        let d = app.expect_dialog("New on a dirty document to ask")?;
        check!(
            "the question names the document",
            win::dialog_text(d).contains("Save changes to Untitled"),
            "got {:?}",
            win::dialog_text(d)
        );
        let buttons = win::dialog_buttons(d);
        check!(
            "the question is the triad (Yes / No / Cancel)",
            buttons.len() == 3,
            "{buttons:?}"
        );

        // While the box is up: New and Open must both be refused.
        app.command(id_of(Command::New));
        app.command(id_of(Command::Open));
        // ABOUT TIME: a negative cannot be fenced (see the doc comment).
        std::thread::sleep(std::time::Duration::from_millis(400));
        check!(
            "the first box is still up",
            !win::gone(d),
            "a second request closed it"
        );
        check!(
            "no second box, no Open dialog while the box is up",
            win::dialogs(app.pid()).len() == 1,
            "{:?}",
            win::dialogs(app.pid()).len()
        );
        win::press(d, IDCANCEL.0 as u32)?;
        app.wait_dirty()?;
        check!("Cancel keeps the window", app.alive(), "it exited");

        app.command(id_of(Command::New));
        let d = app.expect_dialog("New on a dirty document to ask, again")?;
        win::press(d, IDNO.0 as u32)?;
        app.wait_clean()?;
        check!(
            "No discards: the document is Untitled, clean",
            app.title() == "Untitled",
            "got '{}'",
            app.title()
        );

        app.close()?;
        Ok(())
    });
}

/// Help > About: a pure command - `handle_command` returns
/// `Effect::Report(about())` and the floor shows it - reaches the real
/// window. The title and the body's two facts are the app's own words,
/// imported from `app::about()`, so this cannot drift from what is shown.
#[test]
#[ignore]
fn about_box() {
    support::run("about box", || {
        let mut app = App::launch(&[])?;
        let notice = app::about();
        app.command(id_of(Command::About));
        let d = app.expect_dialog("the About box")?;
        let (got, wanted) = (win::text(d), notice.title.clone());
        check!(
            "the About box is titled as the app worded it",
            got == wanted,
            "got {got:?}, wanted {wanted:?}"
        );
        let body = win::dialog_text(d);
        check!(
            "the body names the app and the version",
            body.contains(app::APP_NAME) && body.contains(env!("CARGO_PKG_VERSION")),
            "got {body:?}"
        );
        let buttons = win::buttons(d);
        check!(
            "it only acknowledges: one button",
            buttons.len() == 1,
            "{buttons:?}"
        );
        win::press_only_button(d)?;
        app.close()?;
        Ok(())
    });
}

/// A clean document closes on WM_CLOSE without asking, exit code 0.
/// "No dialog" is a negative, but here the process EXITING is the
/// condition: a question would hold it open, and `close` would time out.
#[test]
#[ignore]
fn clean_close() {
    support::run("clean document closes without a prompt", || {
        let mut app = App::launch(&[])?;
        let status = app.close()?;
        check!(
            "exited cleanly",
            status.code() == Some(0),
            "exit code {:?}",
            status.code()
        );
        Ok(())
    });
}

/// One app, one window. A second launch hands its path to the first and
/// exits without making a window; the first opens it. A second launch
/// with no path just exits. And the handoff is gated like any Open: a
/// DIRTY first is asked about, not discarded - and the second instance
/// is held by the handoff (it is a SendMessage) until the question is
/// answered.
///
/// The document's CONTENT is not checked here: this app has no Copy.
/// The title is the app's account of the document's NAME; content is
/// `save_and_open`'s job.
#[test]
#[ignore]
fn single_instance() {
    support::run("single instance", || {
        let scratch = Scratch::new("single")?;
        let one = scratch.path("handoff.txt");
        let two = scratch.path("handoff2.txt");
        std::fs::write(&one, "handed off")?;
        std::fs::write(&two, "second file")?;
        let a = one.as_os_str();
        let b = two.as_os_str();

        // 1. A FIRST launched with a file opens it.
        let mut first = App::launch(&[a])?;
        check!(
            "a first launch with a path opens it",
            first.title() == "handoff.txt",
            "got {:?}",
            first.title()
        );

        // 2. A SECOND with a path: exits at once, makes no window; the
        //    first opens it.
        let mut second = first.second_instance(&[b])?;
        wait_for("a second launch with a path to exit", secs(10), || {
            second.exited().then_some(())
        })?;
        check!(
            "the second launch made no window",
            win::find_by_class(second.id(), support::app::CLASS).is_none(),
            "a window was made"
        );
        wait_for("the first to open the handed-off file", secs(5), || {
            (first.title() == "handoff2.txt").then_some(())
        })?;

        // 3. A SECOND with no path: exits, changes nothing.
        let mut third = first.second_instance(&[])?;
        wait_for("a second launch with no path to exit", secs(10), || {
            third.exited().then_some(())
        })?;
        check!(
            "and it leaves the first's document alone",
            first.title() == "handoff2.txt",
            "got {:?}",
            first.title()
        );

        // 4. The gate: a DIRTY first, handed a path, is asked - not
        //    discarded. Cancel keeps the dirty document; "No" would
        //    DISCARD it, which is why Cancel is the answer here. The
        //    second instance is inside the handoff until then: expect it
        //    to still be running while the box is up.
        // The fetched body IS the document now - unnamed, so "Untitled*"
        // (a fetch replaces the document; the file's name goes with it).
        first.command(id_of(Command::Fetch));
        wait_for("the fetch to finish (dirty, not busy)", secs(15), || {
            (first.title() == "Untitled*").then_some(())
        })?;
        std::fs::write(&one, "should not appear")?;
        let mut fourth = first.second_instance(&[a])?;
        let dialog = first.expect_dialog("a dirty first to be asked before the handoff opens")?;
        check!(
            "the question is the unsaved-changes one",
            win::dialog_text(dialog).contains("Save changes"),
            "got {:?}",
            win::dialog_text(dialog)
        );
        check!(
            "the second instance waits for the answer",
            !fourth.exited(),
            "it exited while the box was up"
        );
        first.answer_unsaved(IDCANCEL.0 as u32)?;
        wait_for("the fourth launch to exit too", secs(10), || {
            fourth.exited().then_some(())
        })?;
        check!(
            "Cancel kept the dirty document, not the handed-off one",
            first.title() == "Untitled*",
            "got {:?}",
            first.title()
        );

        first.discard_and_close()?;
        Ok(())
    });
}
/// The [PAIN] #40 check, stronger than smoke.ps1's: New forgets the
/// file's layout. Launch on a BOM + CRLF file; File > New (clean, so no
/// prompt); Save (unnamed, so Save As); name a scratch file; and the
/// bytes that land are NOTHING. Not "no BOM" - not a single byte,
/// because the new document is empty and starts with the app's own
/// layout, not the file it came from.
#[test]
#[ignore]
fn new_forgets_the_files_layout() {
    support::run("new forgets the file's layout", || {
        let scratch = Scratch::new("layout")?;
        let bom = scratch.path("bom.txt");
        std::fs::write(&bom, b"\xef\xbb\xbfhello\r\n")?;
        let mut app = App::launch(&[bom.as_os_str()])?;
        check!(
            "launched on the file",
            app.title() == "bom.txt",
            "got {:?}",
            app.title()
        );

        app.command(id_of(Command::New));
        app.sync();
        check!(
            "New on a clean document asks nothing",
            win::dialogs(app.pid()).is_empty(),
            "{:?}",
            win::dialogs(app.pid())
        );
        check!(
            "it is Untitled",
            app.title() == "Untitled",
            "got '{}'",
            app.title()
        );

        // Save on an unnamed document is Save As.
        app.command(id_of(Command::Save));
        let d = app.expect_dialog("Save As, for an unnamed document")?;
        let edit = wait_for("the Save As dialog's file-name Edit", secs(5), || {
            win::file_dialog_edit(app.pid())
        })?;
        let target = scratch.path("fresh.txt");
        check!(
            "the scratch file does not exist yet",
            !target.exists(),
            "{} exists",
            target.display()
        );
        win::file_dialog_answer(d, edit, &target.to_string_lossy())?;
        wait_for("the file to be written", secs(5), || {
            std::fs::read(&target).ok()
        })?;

        let bytes = std::fs::read(&target)?;
        check!(
            "the new document's file is EMPTY: no BOM, no bytes",
            bytes.is_empty(),
            "{} bytes: {bytes:?}",
            bytes.len()
        );
        check!(
            "and the title follows the save",
            app.title() == "fresh.txt",
            "got {:?}",
            app.title()
        );

        app.close()?;
        Ok(())
    });
}

/// Save As to a new path: what layout does the new file get? Launch on
/// a BOM + CRLF file; Fetch (the document is now unnamed and dirty -
/// the only route to a new path, since New empties it); Save, which is
/// Save As; name a new path. The new file is the NEW-FILE layout - no
/// BOM, CRLF - NOT the old file's: the fetched body came from no file,
/// and [PAIN] #40's rule is that a document takes the shape of the file
/// it was READ from, which this one was not. (The scenario was written
/// expecting the old layout to carry; the run said otherwise, and
/// airlock.rs:425 agrees.) The old file is untouched. The title follows.
/// The app launches on the new file.
///
/// Network-dependent: the content is example.com's.
#[test]
#[ignore]
fn save_and_open() {
    support::run("save as to a new path takes the new-file layout", || {
        let scratch = Scratch::new("saveas")?;
        let a = scratch.path("a.txt");
        let b = scratch.path("b.txt");
        let a_bytes = b"\xef\xbb\xbfold\r\n";
        std::fs::write(&a, a_bytes)?;
        let mut app = App::launch(&[a.as_os_str()])?;
        check!(
            "launched on a",
            app.title() == "a.txt",
            "got {:?}",
            app.title()
        );

        app.command(id_of(Command::Fetch));
        wait_for("the fetch to finish (dirty, not busy)", secs(15), || {
            (app.title() == "Untitled*").then_some(())
        })?;

        app.command(id_of(Command::Save));
        let d = app.expect_dialog("Save As for the fetched document")?;
        let edit = wait_for("the Save As Edit", secs(5), || {
            win::file_dialog_edit(app.pid())
        })?;
        win::file_dialog_answer(d, edit, &b.to_string_lossy())?;
        wait_for("b to be written", secs(5), || std::fs::read(&b).ok())?;

        let b_bytes = std::fs::read(&b)?;
        check!(
            "b is the new-file layout: NO BOM",
            !b_bytes.starts_with(b"\xef\xbb\xbf"),
            "{} bytes, starts {:?}",
            b_bytes.len(),
            &b_bytes[..b_bytes.len().min(3)]
        );
        check!(
            "b's line endings are CRLF",
            b_bytes
                .iter()
                .enumerate()
                .all(|(i, &c)| c != b'\n' || (i > 0 && b_bytes[i - 1] == b'\r')),
            "{:?}",
            &b_bytes[..b_bytes.len().min(40)]
        );
        check!(
            "b holds the fetched body, not a's text",
            !b_bytes.ends_with(b"old\r\n"),
            "{:?}",
            &b_bytes[..b_bytes.len().min(40)]
        );
        check!(
            "title follows to b, clean",
            app.title() == "b.txt",
            "got {:?}",
            app.title()
        );
        check!(
            "a is untouched",
            std::fs::read(&a)? == a_bytes,
            "{:?}",
            std::fs::read(&a)?
        );
        app.close()?;

        let mut app = App::launch(&[b.as_os_str()])?;
        check!(
            "the app launches on b",
            app.title() == "b.txt",
            "got {:?}",
            app.title()
        );
        app.close()?;
        Ok(())
    });
}

/// The menu the window CARRIES is the menu the app DECLARED: read back
/// row by row: bar labels, row labels, ids, shortcut hints, separators,
/// read back against `app::MENUS`. And the ids ASCEND with position: the floor
/// numbers items by their place in the flattened list, which is the
/// contract `id_of` and `app::command` both rely on. This is the claim
/// a posted `WM_COMMAND` id can never make: every other scenario says
/// "id N does X"; this one says "the thing the user clicks IS id N".
///
/// The hint's format is the floor's (`menu.rs: shortcut_text`, private);
/// mirrored here so a change to either side fails this scenario.
#[test]
#[ignore]
fn menu_matches_the_data() {
    support::run("menu matches the data", || {
        let mut app = App::launch(&[])?;
        let top = win::menu_rows(app.hwnd())?;
        check!(
            "as many top-level menus as declared",
            top.len() == app::MENUS.len(),
            "window: {}, declared: {}",
            top.len(),
            app::MENUS.len()
        );

        // The floor's hint format, mirrored: win::shortcut_text, whose
        // doc says why the mirror is on purpose.
        let hint = |s: &app::Shortcut| win::shortcut_text(s.key, s.ctrl, s.shift);

        let mut last_id = 0u32;
        for (w, d) in top.iter().zip(app::MENUS.iter()) {
            check!(
                "bar label",
                w.label == d.name,
                "window {:?}, declared {:?}",
                w.label,
                d.name
            );
            check!(
                "{}: as many rows as declared",
                w.rows.len() == d.items.len(),
                "{}: window {}, declared {}",
                d.name,
                w.rows.len(),
                d.items.len()
            );
            for (r, item) in w.rows.iter().zip(d.items.iter()) {
                let id = id_of(item.command);
                check!(
                    "{}: the row carries its command's id",
                    r.id == id && !r.separator,
                    "{} > {:?}: window id {}, declared {}",
                    d.name,
                    item.label,
                    r.id,
                    id
                );
                check!(
                    "{}: the row's label, then the hint",
                    r.text == item.label && r.hint == item.shortcut.as_ref().map(&hint),
                    "{} > {:?}: window {:?} hint {:?}, declared {:?} hint {:?}",
                    d.name,
                    item.label,
                    r.text,
                    r.hint,
                    item.label,
                    item.shortcut.as_ref().map(&hint)
                );
                check!(
                    "{}: ids ascend with position",
                    r.id > last_id,
                    "{} > {:?}: id {} after {}",
                    d.name,
                    item.label,
                    r.id,
                    last_id
                );
                last_id = r.id;
            }
        }
        app.close()?;
        Ok(())
    });
}

/// An idle window paints nothing: no WM_PAINT storm. The app is up and
/// ready (a condition - `launch` waits for it), then its CPU time over
/// two seconds is read from the kernel. A storming paint loop is ~90
/// frames/s of Direct2D work - hundreds of ms over 2 s. An idle app
/// wakes for nothing: a few ms at most. The 2 s IS the measurement, so
/// it is the one sleep here that is about time.
#[test]
#[ignore]
fn idle_is_idle() {
    support::run("idle window paints nothing", || {
        let mut app = App::launch(&[])?;
        // Let the first paint and the title settle into the steady state
        // before the clock starts: a fence, not a sleep.
        app.sync();
        let t0 = win::process_cpu_ms(app.pid())?;
        std::thread::sleep(std::time::Duration::from_secs(2));
        let cpu = win::process_cpu_ms(app.pid())? - t0;
        // A bool, not a float compare: `check!` negates its condition, and
        // clippy refuses `!(a < b)` on partially ordered types.
        let quiet = cpu < 60.0;
        check!(
            "idle CPU under 2 s is negligible",
            quiet,
            "used {} ms of CPU while idle",
            cpu.round()
        );
        app.close()?;
        Ok(())
    });
}

/// The status strip is where the theme says, in the theme's colours:
/// the bottom 24 DIPs are `theme.header`, a one-DIP rule in
/// `header_text` runs along its top edge, the paper stops above it, and
/// the panes have ink. `STATUS_HEIGHT` is private to d2d.rs; the 24
/// here mirrors it, and this scenario fails if either moves.
#[test]
#[ignore]
fn status_bar() {
    support::run("status strip: where, what colour, with ink", || {
        let mut app = App::launch(&[])?;
        let theme = app.require_palette()?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        // STATUS_HEIGHT (d2d.rs), in pixels.
        let strip = (24.0 * scale).round() as i32;
        let b = win::capture(app.hwnd())?;
        let rule = (b.h - strip, b.h - strip + 1);

        let strip_body = (rule.1, b.h);
        let paper = (0, b.h - strip - 2);

        check!(
            "the strip's bottom row is the chrome colour",
            b.rgb(b.w / 2, b.h - 1) == win::rgb(theme.header),
            "{:?}, wanted {:?}",
            b.rgb(b.w / 2, b.h - 1),
            win::rgb(theme.header)
        );
        check!(
            "the row just above the strip is paper",
            b.rgb(b.w / 2, paper.1) == win::rgb(theme.paper),
            "{:?}, wanted {:?}",
            b.rgb(b.w / 2, paper.1),
            win::rgb(theme.paper)
        );
        let rule_row = b.count_ink(
            windows::Win32::Foundation::RECT {
                left: 0,
                top: rule.0,
                right: b.w,
                bottom: rule.1,
            },
            win::rgb(theme.header),
        );
        check!(
            "a rule in header_text runs the strip's top edge",
            rule_row as i32 == b.w,
            "{} of {} px differ from the chrome",
            rule_row,
            b.w
        );
        let third = b.w / 3;
        let ink = b.count_ink(
            windows::Win32::Foundation::RECT {
                left: 0,
                top: strip_body.0,
                right: third,
                bottom: strip_body.1,
            },
            win::rgb(theme.header),
        );
        check!(
            "the left pane has ink",
            ink > 40,
            "{ink} px in the left third of the strip"
        );
        app.close()?;
        Ok(())
    });
}

/// The theme follows the system, and the chrome follows the theme.
/// Flips the registry the way Settings does, announces it the way
/// Windows does (WM_SETTINGCHANGE, "ImmersiveColorSet"), and reads back
/// what the app CONTROLS: the paper it paints, the status strip's
/// colour, and the dark-mode attribute it sends DWM ([PAIN] #38: the
/// dark-to-light flip once left the title bar dark). `AppModeGuard`
/// restores the user's setting on drop, pass or fail. Rule 12: if the
/// paper never changes, look at the desktop before the code.
#[test]
#[ignore]
fn theme_follows_system() {
    support::run("theme follows system", || {
        let _guard = support::theme::AppModeGuard::capture();
        let Some(original_light) = _guard.original() else {
            eprintln!("SKIP: AppsUseLightTheme is not set");
            return Ok(());
        };
        let app = App::launch(&[])?;
        let want_dark = !original_light;
        let before = app.require_palette()?;
        check!(
            "the app starts in the system's mode",
            app.chrome_dark() == Some(want_dark),
            "registry says light={original_light}, chrome_dark={:?}",
            app.chrome_dark()
        );

        support::theme::set_app_mode_light(!original_light)?;
        support::theme::broadcast_change();

        // The palette, the chrome attribute, and the strip - all three.
        let (after, chrome, strip) = wait_for("the palette to flip", secs(5), || {
            let after = app.palette().ok()??;
            let chrome = app.chrome_dark()?;
            let b = win::capture(app.hwnd()).ok()?;
            let strip = b.rgb(b.w / 2, b.h - 1);
            (chrome == !want_dark && after != before && strip == win::rgb(after.header))
                .then_some((after, chrome, strip))
        })?;
        check!(
            "the paper is the other palette's",
            after != before,
            "before {before:?}, after {after:?}"
        );
        check!(
            "the chrome followed the palette",
            chrome == !want_dark,
            "wanted {}, got {chrome}",
            !want_dark
        );
        check!(
            "the status strip repainted in the new theme's chrome",
            strip == win::rgb(after.header),
            "strip {strip:?}, wanted {:?}",
            win::rgb(after.header)
        );
        Ok(())
    });
}
