// src/app.rs
//
// The app layer: what the program *is*, with no knowledge of Win32. The
// compiler enforces that (see the line below), so everything here runs in
// `cargo test` with no window attached.
//
// Handlers take `&mut AppState` and return an `Effect`: a description of
// what should happen, not the action itself. The floor (src/win/) turns
// effects into Win32 calls.

#![forbid(unsafe_code)]

/// Everything the window shows. The window is a pure function of this.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AppState {
    /// How many times the client area has been clicked.
    pub clicks: u32,
    /// The last click, in client-area pixels. `None` until the first.
    pub last_click: Option<(i32, i32)>,
    /// The client-area size, kept current on resize.
    pub size: (u32, u32),
}

/// What a handler wants done. The floor executes these; the app never does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Repaint the window.
    Repaint,
    /// Nothing to do.
    Nothing,
}

/// The client area was resized to `width` x `height` pixels.
pub fn handle_resize(s: &mut AppState, width: u32, height: u32) -> Effect {
    s.size = (width, height);
    // The window class repaints the whole window on any resize
    // (CS_HREDRAW | CS_VREDRAW), so there is nothing to request here.
    Effect::Nothing
}

/// The client area was clicked at (`x`, `y`), in pixels.
pub fn handle_click(s: &mut AppState, x: i32, y: i32) -> Effect {
    s.clicks += 1;
    s.last_click = Some((x, y));
    Effect::Repaint
}

/// The text in the header strip.
pub fn header_text(s: &AppState) -> String {
    format!("Native Win32 from Rust \u{2014} clicks: {}", s.clicks)
}

// The app layer runs with no window attached. These tests are the proof,
// and the pattern to copy: drive a handler, assert on the state it returned.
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
