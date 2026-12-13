// src/app.rs
//
// The app layer: what the program is. It cannot name a Win32 type (the next
// line forbids it), so all of it runs in `cargo test` with no window.
//
// Handlers take `&mut AppState` and return an `Effect`: what should happen,
// not how. src/win/ executes effects.

#![forbid(unsafe_code)]

/// The window is a pure function of this.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AppState {
    /// Clicks so far.
    pub clicks: u32,
    /// Last click, in client pixels. `None` until the first.
    pub last_click: Option<(i32, i32)>,
    /// Client size, kept current on resize.
    pub size: (u32, u32),
}

/// What a handler asks the floor to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Repaint.
    Repaint,
    /// Do nothing.
    Nothing,
}

/// Resized to `width` x `height` pixels.
pub fn handle_resize(s: &mut AppState, width: u32, height: u32) -> Effect {
    s.size = (width, height);
    // The window class repaints on resize (CS_HREDRAW | CS_VREDRAW).
    Effect::Nothing
}

/// Clicked at (`x`, `y`), in client pixels.
pub fn handle_click(s: &mut AppState, x: i32, y: i32) -> Effect {
    s.clicks += 1;
    s.last_click = Some((x, y));
    Effect::Repaint
}

/// The text in the header strip.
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
