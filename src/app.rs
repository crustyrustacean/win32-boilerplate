// src/app.rs
//
// Sub-system: the app. What the program IS, as opposed to how it is drawn or
// driven: the state and the rules for changing it. It cannot name a Win32
// type (the next line forbids it), so all of it runs in `cargo test` with no
// window - the reason for the layer.
//
// Public API, in full:
//
// - [`AppState`]     the state; the window is a pure function of it
// - [`Effect`]       what a handler asks the floor to do
// - [`handle_resize`]  the window was resized (pixels)
// - [`handle_click`]   the user clicked (client pixels)
// - [`header_text`]    the text the header strip shows
//
// Contract for every handler: take `&mut AppState`, return an `Effect` -
// what should happen, never how. `src/win/` decides how.
//
// To add state: a field on [`AppState`], a rule as a function here with a
// test, and if it must reach the screen, a field on `Frame` (win/paint.rs)
// drawn in win/d2d.rs. Nothing else changes.

#![forbid(unsafe_code)]

/// The state of the app, as distinct from the state of the window: no
/// handles, no pixels, no windowing types. Every field is data a test can
/// construct and inspect.
///
/// The window is a pure function of this: `WM_PAINT` renders from it and
/// nothing else, and no handler ever draws in response to input - handlers
/// mutate this and return an [`Effect`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AppState {
    /// Clicks so far.
    pub clicks: u32,
    /// Last click, in client pixels. `None` until the first.
    pub last_click: Option<(i32, i32)>,
    /// Client size in pixels, kept current on resize.
    pub size: (u32, u32),
}

/// What a handler asks the floor to do: an intention, not an action. The
/// floor (win/airlock.rs) is the only code that turns one into a Win32 call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Repaint.
    Repaint,
    /// Do nothing.
    Nothing,
}

/// The window was resized to `width` x `height` pixels.
///
/// Records the size and asks for no repaint: the window class carries
/// `CS_HREDRAW | CS_VREDRAW`, so the OS invalidates on resize itself.
pub fn handle_resize(s: &mut AppState, width: u32, height: u32) -> Effect {
    s.size = (width, height);
    // The window class repaints on resize (CS_HREDRAW | CS_VREDRAW).
    Effect::Nothing
}

/// The user clicked at (`x`, `y`), in client pixels, negative across
/// monitors.
///
/// Counts the click, remembers where, and asks for a repaint - the window
/// is a pure function of [`AppState`], so the marker appears on the next
/// `WM_PAINT`, not during this call.
pub fn handle_click(s: &mut AppState, x: i32, y: i32) -> Effect {
    s.clicks += 1;
    s.last_click = Some((x, y));
    Effect::Repaint
}

/// The text in the header strip. A pure function of the state: the floor
/// snapshots it into the frame, so no borrow of `AppState` ever crosses a
/// draw call.
pub fn header_text(s: &AppState) -> String {
    format!("Native Win32 from Rust \u{2014} clicks: {}", s.clicks)
}

// No window needed: call a handler, check the state and the effect.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_is_counted_and_remembered() {
        let mut s = AppState::default();
        assert_eq!(handle_click(&mut s, 10, 20), Effect::Repaint);
        assert_eq!(handle_click(&mut s, 30, 40), Effect::Repaint);
        assert_eq!(s.clicks, 2);
        assert_eq!(s.last_click, Some((30, 40)));
    }

    #[test]
    fn the_header_shows_the_click_count() {
        let mut s = AppState::default();
        assert_eq!(header_text(&s), "Native Win32 from Rust \u{2014} clicks: 0");
        handle_click(&mut s, 0, 0);
        assert_eq!(header_text(&s), "Native Win32 from Rust \u{2014} clicks: 1");
    }

    #[test]
    fn a_resize_records_the_size_and_requests_no_repaint() {
        let mut s = AppState::default();
        assert_eq!(handle_resize(&mut s, 640, 480), Effect::Nothing);
        assert_eq!(s.size, (640, 480));
    }

    #[test]
    fn a_new_state_has_no_clicks() {
        let s = AppState::default();
        assert_eq!(s.clicks, 0);
        assert_eq!(s.last_click, None);
        assert_eq!(s.size, (0, 0));
    }
}
