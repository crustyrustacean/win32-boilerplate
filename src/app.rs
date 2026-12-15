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
// - [`Rgba`]         a color as data
// - [`Theme`]        a named palette; LIGHT / DARK / HIGH_CONTRAST below
// - [`ThemeChoice`]  what the floor reports about the user's settings
// - [`theme_for`]    pure: pick the palette for a ThemeChoice
// - [`wants_dark_chrome`]  pure: does this palette call for dark chrome?
// - [`handle_resize`]  the window was resized (pixels)
// - [`handle_click`]   the user clicked (client pixels)
// - [`header_text`]    the text the header strip shows
// - [`handle_settings_changed`]  the user changed a system setting
//
// Contract for every handler: take `&mut AppState`, return an `Effect` -
// what should happen, never how. `src/win/` decides how.
//
// To add state: a field on [`AppState`], a rule as a function here with a
// test, and if it must reach the screen, a field on `Frame` (win/paint.rs)
// drawn in win/d2d.rs. Nothing else changes.

#![forbid(unsafe_code)]

// ---------------------------------------------------------------------------
// Theme
//
// A theme is a decision the app makes; the OS only reports what the user
// prefers (win/theme.rs probes, this module decides). Colors are u8 RGBA so
// palettes compare with `==` in tests and convert to D2D floats at the
// boundary - owned data crossing, as everywhere else in this crate.
// ---------------------------------------------------------------------------

/// A color: red, green, blue, alpha, 0-255 each.
///
/// Not a Win32 type on purpose. GDI's COLORREF was BGR with no note in the
/// type (former \[PAIN\] #5); this one is RGBA, documented, and `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

/// A named palette: every color the window draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// The window's background, the "paper".
    pub paper: Rgba,
    /// Text and the caret-color reserve, drawn on the paper.
    pub ink: Rgba,
    /// The header strip's background.
    pub header: Rgba,
    /// Text drawn on the header strip.
    pub header_text: Rgba,
    /// The click marker.
    pub marker: Rgba,
}

/// The classic Windows light palette.
pub const LIGHT: Theme = Theme {
    paper: Rgba(240, 240, 240, 255),
    ink: Rgba(16, 16, 16, 255),
    header: Rgba(33, 160, 232, 255),
    header_text: Rgba(255, 255, 255, 255),
    marker: Rgba(255, 215, 0, 255),
};

/// The dark palette, for the user's `AppsUseLightTheme = 0`.
pub const DARK: Theme = Theme {
    paper: Rgba(32, 32, 32, 255),
    ink: Rgba(240, 240, 240, 255),
    header: Rgba(20, 70, 120, 255),
    header_text: Rgba(240, 240, 240, 255),
    marker: Rgba(255, 215, 0, 255),
};

/// The high-contrast palette, per the accessibility guidance: pure black on
/// white, bold accent. Built from scratch, not from the system palette -
/// a deliberate simplification for this starter.
pub const HIGH_CONTRAST: Theme = Theme {
    paper: Rgba(0, 0, 0, 255),
    ink: Rgba(255, 255, 255, 255),
    header: Rgba(0, 0, 255, 255),
    header_text: Rgba(255, 255, 255, 255),
    marker: Rgba(255, 255, 0, 255),
};

/// What the floor learned from the user's settings. Plain data: `app`
/// cannot name the registry, and the floor cannot decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeChoice {
    /// The user asked for dark apps (registry `AppsUseLightTheme = 0`).
    pub dark: bool,
    /// High Contrast mode is on (`SPI_GETHIGHCONTRAST`).
    pub high_contrast: bool,
}

/// The palette for a [`ThemeChoice`]. High Contrast wins: accessibility
/// beats preference.
pub fn theme_for(choice: ThemeChoice) -> Theme {
    if choice.high_contrast {
        HIGH_CONTRAST
    } else if choice.dark {
        DARK
    } else {
        LIGHT
    }
}

/// Rec.709 luma of a color, 0.0-1.0. The entire color-science budget this
/// app needs: enough to tell a dark palette from a light one.
fn luma(c: Rgba) -> f32 {
    (0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32) / 255.0
}

/// Whether this palette calls for dark window chrome (title bar).
///
/// A property of the PALETTE, decided here - "dark paper is a dark app" -
/// not of a message or a probe. The floor (`win/theme.rs`) owns the
/// mechanism (`DwmSetWindowAttribute`); the system's High Contrast
/// handling overrides the hint regardless, so no special case is made.
///
/// Derived from the paper's luma rather than `theme == DARK` so a future
/// custom palette gets the right chrome for free: no new decision, no
/// second policy to drift away from `theme_for`.
pub fn wants_dark_chrome(theme: Theme) -> bool {
    luma(theme.paper) < 0.5
}

/// The state of the app, as distinct from the state of the window: no
/// handles, no pixels, no windowing types. Every field is data a test can
/// construct and inspect.
///
/// The window is a pure function of this: `WM_PAINT` renders from it and
/// nothing else, and no handler ever draws in response to input - handlers
/// mutate this and return an [`Effect`].
#[derive(Debug, PartialEq, Eq)]
pub struct AppState {
    /// Clicks so far.
    pub clicks: u32,
    /// Last click, in client pixels. `None` until the first.
    pub last_click: Option<(i32, i32)>,
    /// Client size in pixels, kept current on resize.
    pub size: (u32, u32),
    /// The palette the window is drawn with. Set at startup from the
    /// user's settings and on every `WM_SETTINGCHANGE` that means a theme
    /// change; the window is a pure function of it like everything else.
    pub theme: Theme,
}

/// A fresh app: no clicks, no size, and the light palette - the explicit
/// decision `#[derive(Default)]` would have papered over with black.
impl Default for AppState {
    fn default() -> Self {
        Self { clicks: 0, last_click: None, size: (0, 0), theme: LIGHT }
    }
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

/// The user changed a system setting. `choice` is the floor's fresh probe
/// (win/theme.rs); the app decides what it means.
///
/// Returns [`Effect::Repaint`] only when the palette actually changed, so
/// an unrelated settings broadcast does not repaint the world. A future
/// setting (locale, text scaling) extends this handler; it does not get a
/// new message arm.
pub fn handle_settings_changed(s: &mut AppState, choice: ThemeChoice) -> Effect {
    let theme = theme_for(choice);
    if s.theme == theme {
        Effect::Nothing
    } else {
        s.theme = theme;
        Effect::Repaint
    }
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
    fn high_contrast_beats_dark_which_beats_light() {
        assert_eq!(theme_for(ThemeChoice { dark: false, high_contrast: false }), LIGHT);
        assert_eq!(theme_for(ThemeChoice { dark: true, high_contrast: false }), DARK);
        assert_eq!(theme_for(ThemeChoice { dark: false, high_contrast: true }), HIGH_CONTRAST);
        assert_eq!(theme_for(ThemeChoice { dark: true, high_contrast: true }), HIGH_CONTRAST);
    }

    #[test]
    fn a_theme_change_repaints_and_an_echo_does_not() {
        let mut s = AppState { theme: LIGHT, ..Default::default() };
        // The user flips to dark: state changes, repaint requested.
        assert_eq!(handle_settings_changed(&mut s, ThemeChoice { dark: true, high_contrast: false }), Effect::Repaint);
        assert_eq!(s.theme, DARK);
        // The same broadcast again (apps get echoes): no repaint.
        assert_eq!(handle_settings_changed(&mut s, ThemeChoice { dark: true, high_contrast: false }), Effect::Nothing);
        // High Contrast wins over the running dark theme.
        assert_eq!(handle_settings_changed(&mut s, ThemeChoice { dark: true, high_contrast: true }), Effect::Repaint);
        assert_eq!(s.theme, HIGH_CONTRAST);
    }

    #[test]
    fn the_chrome_follows_the_palette_not_the_probe() {
        assert!(!wants_dark_chrome(LIGHT));
        assert!(wants_dark_chrome(DARK));
        assert!(wants_dark_chrome(HIGH_CONTRAST));
        // A future palette needs no new decision: dark paper, dark chrome.
        let midnight = Theme { paper: Rgba(16, 24, 48, 255), ..DARK };
        assert!(wants_dark_chrome(midnight));
    }

    #[test]
    fn a_new_state_has_no_clicks() {
        let s = AppState::default();
        assert_eq!(s.clicks, 0);
        assert_eq!(s.last_click, None);
        assert_eq!(s.size, (0, 0));
    }
}
