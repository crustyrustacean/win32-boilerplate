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
// - [`Command`], [`MENU`], [`command`]  the File menu, as data, and its lookup
// - [`Doc`], [`handle_command`]  a document, and what a menu command does to it
// - [`handle_load`], [`handle_save_done`]  file I/O results, as pure rules
// - [`Incident`], [`describe`], [`AppError`], [`Severity`]  errors: what went
//   wrong, as data, and the pure rule that words it for the user
// - [`handle_fetch_started`], [`handle_fetch_done`], [`handle_fetch_failed`]
//   networking: a fetch's lifecycle, as pure rules
//
// Contract for every handler: take `&mut AppState`, return an `Effect` -
// what should happen, never how. `src/win/` decides how.
//
// To add state: a field on [`AppState`], a rule as a function here with a
// test, and if it must reach the screen, a field on `Frame` (win/paint.rs)
// drawn in win/d2d.rs. Nothing else changes.

#![forbid(unsafe_code)]

// ---------------------------------------------------------------------------
// The document, and the menu
//
// Every app needs a way to get information in. The File menu is that
// contract, stated once as data below: the floor builds both the HMENU and
// the accelerator table from MENU, so labels, ids and shortcuts cannot
// drift. To add an item: one line in MENU, one arm in `command`'s match.
// ---------------------------------------------------------------------------

/// A document: what the app is about, as distinct from how it is viewed
/// (the window) or changed (commands). Defaults to empty, unsaved, clean.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Doc {
    /// The text.
    pub text: String,
    /// Where it came from, once opened or saved. `None` until then.
    pub path: Option<std::path::PathBuf>,
    /// Changed since the last load or save.
    pub dirty: bool,
}

impl Doc {
    /// True once the document has a path: Open or Save has named it.
    pub fn is_named(&self) -> bool {
        self.path.is_some()
    }

    /// The name to show: the file's, or "Untitled".
    pub fn display_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Untitled".to_owned())
    }
}

/// What the user asked the app to do, by menu item or accelerator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Discard the document and start a new one.
    New,
    /// Open a file (file I/O sub-system pending).
    Open,
    /// Save the document (file I/O sub-system pending).
    Save,
    /// Fetch the example URL into the document (networking sub-system).
    Fetch,
    /// Close the window, which ends the message loop.
    Exit,
}

/// A shortcut key with modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    /// The letter, upper or lower case; the floor uppercases it.
    pub key: char,
    /// Ctrl held.
    pub ctrl: bool,
    /// Shift held.
    pub shift: bool,
}

impl Shortcut {
    /// Ctrl + a key.
    pub const fn ctrl(key: char) -> Self {
        Self { key, ctrl: true, shift: false }
    }
}

/// One line of the File menu.
#[derive(Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// The label, without the shortcut text: the floor appends that.
    pub label: &'static str,
    /// The accelerator, if any.
    pub shortcut: Option<Shortcut>,
    /// What it does.
    pub command: Command,
}

/// The File menu. The building standard for "information in": a new,
/// empty document; open an existing one; save this one; leave.
///
/// Ids are not written here. The floor numbers the items by position
/// (`command` inverts that), so adding an item is one line and nothing
/// else moves.
pub const MENU: &[MenuItem] = &[
    MenuItem { label: "New", shortcut: Some(Shortcut::ctrl('N')), command: Command::New },
    MenuItem { label: "Open...", shortcut: Some(Shortcut::ctrl('O')), command: Command::Open },
    MenuItem { label: "Save", shortcut: Some(Shortcut::ctrl('S')), command: Command::Save },
    MenuItem { label: "Fetch example", shortcut: Some(Shortcut::ctrl('F')), command: Command::Fetch },
    MenuItem { label: "Exit", shortcut: None, command: Command::Exit },
];

/// The command for a menu id. Ids are indices into [`MENU`] plus one, so
/// id 0 never names an item (Win32 uses 0 for "no command").
pub fn command(id: u16) -> Option<Command> {
    // `checked_sub`: id 0 is "no command" in Win32, and `0 - 1` on a u16
    // would wrap to 65535 - which `get` would reject anyway, but a
    // subtraction that cannot underflow is the clearer contract.
    MENU.get((id as usize).checked_sub(1)?).map(|item| item.command)
}

// ---------------------------------------------------------------------------
// Errors
//
// Two jobs, kept apart on purpose:
//
//   REPORTING   "something failed; tell the human." The floor hits the
//               error (a file would not read); the app words the message.
//               An error message is user-facing text, and user-facing text
//               is the app's - exactly like the menu labels.
//   POLICY      "given that it failed, what next?" Keep the document
//               dirty; do not pretend the save happened. The handlers
//               already do this by not running: handle_save_done is only
//               called after a successful write.
//
// The floor never words an error. It classifies the failure into an
// `Incident` - plain data; no std::io::Error crosses - and `describe`
// turns that into an `AppError`, a pure function with tests.
// ---------------------------------------------------------------------------

/// How serious an [`AppError`] is. The app picks the severity; the floor
/// picks the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Something failed; nothing was lost.
    Error,
    /// Something might be wrong; the user decides.
    Warning,
}

/// A message for the user, as data: everything the floor needs to show a
/// dialog, and nothing that names a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    /// The dialog's title: the operation that failed ("Open").
    pub title: String,
    /// What happened, in the user's terms.
    pub message: String,
    /// Drives the icon.
    pub severity: Severity,
}

/// What went wrong, in the app's vocabulary. The floor's job is to
/// classify a failure into one of these; `describe` does the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incident {
    /// A file could not be read.
    OpenFailed {
        /// The file, for the message.
        path: std::path::PathBuf,
        /// The std classification, carried as plain data.
        kind: std::io::ErrorKind,
    },
    /// A file could not be written.
    SaveFailed {
        /// The file, for the message.
        path: std::path::PathBuf,
        /// The std classification, carried as plain data.
        kind: std::io::ErrorKind,
    },
    /// A fetch failed: the URL would not parse, the connection failed,
    /// the server said no, or the body was not text.
    FetchFailed {
        /// The URL, for the message.
        url: String,
        /// What the floor learned, already in plain words ("connection
        /// failed", "HTTP 404", "not UTF-8 text"). The floor reports what
        /// happened; `describe` decides how to say it.
        reason: String,
    },
}

/// Words an incident for the user. Pure: same incident, same message.
///
/// This is where the user-facing text lives, so it is where a test can
/// read it. The floor's `execute` renders the result; it never invents a
/// word.
pub fn describe(incident: &Incident) -> AppError {
    if let Incident::FetchFailed { url, reason } = incident {
        return AppError {
            title: "Fetch".to_owned(),
            message: format!("Could not fetch {url}: {reason}."),
            severity: Severity::Error,
        };
    }
    let (title, verb, path, kind) = match incident {
        Incident::OpenFailed { path, kind } => ("Open", "open", path, *kind),
        Incident::SaveFailed { path, kind } => ("Save", "save", path, *kind),
        Incident::FetchFailed { .. } => unreachable!("handled above"),
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let writing = matches!(incident, Incident::SaveFailed { .. });
    AppError {
        title: title.to_owned(),
        message: format!("Could not {verb} {name}: {}.", reason_for(kind, writing)),
        severity: Severity::Error,
    }
}

/// The reason in the user's terms. `writing` selects the phrasing when one
/// kind reads differently for a write (NotFound on save means the FOLDER
/// is gone, not the file).
fn reason_for(kind: std::io::ErrorKind, writing: bool) -> String {
    use std::io::ErrorKind::*;
    match kind {
        NotFound if writing => "the folder does not exist".to_owned(),
        NotFound => "the file does not exist".to_owned(),
        PermissionDenied => "access is denied".to_owned(),
        _ => "the system reported an error".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Networking
//
// A fetch has a lifecycle, and the lifecycle is the app's: STARTED (the
// request is on its way; the UI shows "fetching..."), DONE (bytes arrived;
// the app decides what they mean), FAILED (the floor classified the
// failure; `describe` words it). The floor owns the thread and the socket
// (win/bridge.rs, win/http.rs); none of it is visible here except as
// effects and handlers.
//
// The example: the body becomes the document's text. A real app replaces
// EXAMPLE_URL and the "what the bytes mean" rule in handle_fetch_done.
// ---------------------------------------------------------------------------

/// The URL the example fetches. Something small and stable.
pub const EXAMPLE_URL: &str = "https://example.com/";

/// The user asked for a fetch. One at a time: while one is in flight the
/// request is ignored - a second would deliver two results for one
/// `fetching` flag, and the app, not the floor, owns that rule.
pub fn handle_fetch(s: &mut AppState) -> Effect {
    if s.fetching {
        return Effect::Nothing;
    }
    s.fetching = true;
    Effect::Fetch(EXAMPLE_URL.to_owned())
}

/// A fetch began: the floor has started the worker. The UI shows that
/// work is in flight.
pub fn handle_fetch_started(s: &mut AppState) -> Effect {
    s.fetching = true;
    Effect::Repaint
}

/// The fetch finished; `body` is what came back. The app decides what it
/// means: here, it is the document's new text.
pub fn handle_fetch_done(s: &mut AppState, body: String) -> Effect {
    s.fetching = false;
    s.doc = Doc { text: body, path: None, dirty: true };
    Effect::Repaint
}

/// The fetch failed; `error` is already worded for the user.
pub fn handle_fetch_failed(s: &mut AppState, error: AppError) -> Effect {
    s.fetching = false;
    Effect::Report(error)
}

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
    /// The document.
    pub doc: Doc,
    /// A fetch is in flight. The window is a pure function of this too.
    pub fetching: bool,
}

/// A fresh app: no clicks, no size, and the light palette - the explicit
/// decision `#[derive(Default)]` would have papered over with black.
impl Default for AppState {
    fn default() -> Self {
        Self {
            clicks: 0,
            last_click: None,
            size: (0, 0),
            theme: LIGHT,
            doc: Doc::default(),
            fetching: false,
        }
    }
}

/// What a handler asks the floor to do: an intention, not an action. The
/// floor (win/airlock.rs) is the only code that turns one into a Win32 call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Repaint.
    Repaint,
    /// Show an error to the user. Owned data by construction (\[PAIN\] #21:
    /// the box pumps messages, so nothing may be borrowed across it).
    Report(AppError),
    /// Fetch a URL off the UI thread. The floor runs it on a worker and
    /// posts the result back as a message, which becomes a call to
    /// [`handle_fetch_done`] or [`handle_fetch_failed`]. Owned: the URL
    /// moves to the worker, and the state is never borrowed across the
    /// wait (the UI thread keeps pumping meanwhile).
    Fetch(String),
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

/// The text in the header strip: the document's name, a `*` when it has
/// unsaved changes, and the click count. A pure function of the state: the
/// floor snapshots it into the frame, so no borrow of `AppState` ever
/// crosses a draw call.
pub fn header_text(s: &AppState) -> String {
    let dirty = if s.doc.dirty { "*" } else { "" };
    let status = if s.fetching { " (fetching...)" } else { "" };
    format!("{}{dirty}{status} \u{2014} clicks: {}", s.doc.display_name(), s.clicks)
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

/// The user chose a menu command.
///
/// Pure: it changes the state and returns an [`Effect`]. The floor
/// performs whatever platform work the effect implies - except for the
/// commands whose whole meaning IS platform work, which the floor
/// intercepts before calling here (see win/airlock.rs, WM_COMMAND):
/// `Open` and `Save` become file dialogs and I/O; `Exit` becomes
/// `DestroyWindow`. The app still names them, so the menu is the app's
/// data and the floor's behaviour follows it.
pub fn handle_command(s: &mut AppState, command: Command) -> Effect {
    match command {
        Command::New => {
            // A fresh document. (An unsaved-changes prompt is a future
            // concern; see the README's Directions.)
            s.doc = Doc::default();
            Effect::Repaint
        }
        // Intercepted by the floor; reaching here means the floor has no
        // implementation yet, so the honest answer is "nothing happened".
        Command::Fetch => handle_fetch(s),
        Command::Open | Command::Save | Command::Exit => Effect::Nothing,
    }
}

/// The floor read a file: replace the document with its `text`, remember
/// `path`, and the document is clean.
///
/// Pure - the floor did the reading (win/file.rs) and hands over owned
/// data; the app decides what it means. Repaints, because the window is a
/// pure function of the state and the state just changed.
pub fn handle_load(s: &mut AppState, text: String, path: std::path::PathBuf) -> Effect {
    s.doc = Doc { text, path: Some(path), dirty: false };
    Effect::Repaint
}

/// The floor wrote the file: the document is now clean.
pub fn handle_save_done(s: &mut AppState) -> Effect {
    s.doc.dirty = false;
    Effect::Repaint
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
        assert_eq!(header_text(&s), "Untitled \u{2014} clicks: 0");
        handle_click(&mut s, 0, 0);
        assert_eq!(header_text(&s), "Untitled \u{2014} clicks: 1");
    }

    #[test]
    fn loading_replaces_the_document_and_makes_it_clean() {
        let mut s = AppState {
            doc: Doc { text: "old".into(), dirty: true, ..Doc::default() },
            ..AppState::default()
        };
        let path = std::path::PathBuf::from("notes.txt");
        assert_eq!(handle_load(&mut s, "new".into(), path.clone()), Effect::Repaint);
        assert_eq!(s.doc, Doc { text: "new".into(), path: Some(path), dirty: false });
    }

    #[test]
    fn saving_clears_the_dirty_mark_and_the_header_shows_both() {
        let mut s = AppState::default();
        assert_eq!(s.doc.display_name(), "Untitled");
        assert!(!s.doc.is_named());
        // Unnamed and clean: bare name.
        assert!(header_text(&s).starts_with("Untitled \u{2014}"));

        // Dirty, still unnamed: the star comes first.
        s.doc.dirty = true;
        assert!(header_text(&s).starts_with("Untitled* \u{2014}"));

        // Saved: the star goes.
        assert_eq!(handle_save_done(&mut s), Effect::Repaint);
        assert!(!s.doc.dirty);

        // Named: the file's name.
        let path = std::path::PathBuf::from("notes.txt");
        handle_load(&mut s, String::new(), path);
        assert!(s.doc.is_named());
        assert_eq!(s.doc.display_name(), "notes.txt");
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
    fn menu_ids_round_trip_and_zero_is_never_a_command() {
        assert_eq!(command(0), None);
        for (i, item) in MENU.iter().enumerate() {
            let id = (i + 1) as u16;
            assert_eq!(command(id), Some(item.command), "id {id} must map back to {}", item.label);
        }
        // One past the end is not a command either.
        assert_eq!(command(MENU.len() as u16 + 1), None);
    }

    #[test]
    fn new_clears_the_document_and_the_rest_are_no_ops() {
        let mut s = AppState {
            doc: Doc { text: "notes".into(), path: Some("n.txt".into()), dirty: true },
            ..AppState::default()
        };
        assert_eq!(handle_command(&mut s, Command::New), Effect::Repaint);
        assert_eq!(s.doc, Doc::default());
        for c in [Command::Open, Command::Save, Command::Exit] {
            assert_eq!(handle_command(&mut s, c), Effect::Nothing);
        }
        assert_eq!(s.doc, Doc::default(), "the pending commands change nothing");
    }

    #[test]
    fn an_incident_is_worded_for_the_user_and_names_the_file() {
        let e = describe(&Incident::OpenFailed {
            path: "C:\\notes\\todo.txt".into(),
            kind: std::io::ErrorKind::PermissionDenied,
        });
        assert_eq!(e.title, "Open");
        assert_eq!(e.message, "Could not open todo.txt: access is denied.");
        assert_eq!(e.severity, Severity::Error);
    }

    #[test]
    fn the_same_kind_words_differently_for_a_write() {
        // NotFound on save: the folder is gone, not the file.
        let save = describe(&Incident::SaveFailed {
            path: "C:\\gone\\todo.txt".into(),
            kind: std::io::ErrorKind::NotFound,
        });
        assert_eq!(save.title, "Save");
        assert_eq!(save.message, "Could not save todo.txt: the folder does not exist.");
        let open = describe(&Incident::OpenFailed {
            path: "todo.txt".into(),
            kind: std::io::ErrorKind::NotFound,
        });
        assert_eq!(open.message, "Could not open todo.txt: the file does not exist.");
    }

    #[test]
    fn an_unknown_kind_still_gets_a_message() {
        let e = describe(&Incident::SaveFailed {
            path: "x.txt".into(),
            kind: std::io::ErrorKind::Unsupported,
        });
        assert!(e.message.ends_with("the system reported an error."), "{}", e.message);
    }

    #[test]
    fn a_fetch_lifecycle_is_pure_state() {
        let mut s = AppState::default();
        assert!(!s.fetching);
        assert_eq!(handle_fetch_started(&mut s), Effect::Repaint);
        assert!(s.fetching);
        assert!(header_text(&s).contains("(fetching...)"));

        assert_eq!(handle_fetch_done(&mut s, "hello".into()), Effect::Repaint);
        assert!(!s.fetching);
        assert_eq!(s.doc.text, "hello");
        assert!(s.doc.dirty, "a fetched document is unsaved");
        assert!(!s.doc.is_named());

        let err = describe(&Incident::OpenFailed { path: "x".into(), kind: std::io::ErrorKind::Other });
        s.fetching = true;
        assert_eq!(handle_fetch_failed(&mut s, err.clone()), Effect::Report(err));
        assert!(!s.fetching);
    }

    #[test]
    fn fetch_is_a_menu_command_that_returns_the_effect() {
        let mut s = AppState::default();
        assert_eq!(handle_command(&mut s, Command::Fetch), Effect::Fetch(EXAMPLE_URL.to_owned()));
        assert!(s.fetching, "asking marks it in flight");
    }

    #[test]
    fn a_second_fetch_while_one_is_in_flight_is_ignored() {
        let mut s = AppState::default();
        assert!(matches!(handle_command(&mut s, Command::Fetch), Effect::Fetch(_)));
        assert_eq!(handle_command(&mut s, Command::Fetch), Effect::Nothing);
    }

    #[test]
    fn a_fetch_failure_is_worded_with_its_url_and_reason() {
        let e = describe(&Incident::FetchFailed {
            url: "https://example.com/".into(),
            reason: "HTTP 404".into(),
        });
        assert_eq!(e.title, "Fetch");
        assert_eq!(e.message, "Could not fetch https://example.com/: HTTP 404.");
    }

    #[test]
    fn a_new_state_has_no_clicks() {
        let s = AppState::default();
        assert_eq!(s.clicks, 0);
        assert_eq!(s.last_click, None);
        assert_eq!(s.size, (0, 0));
    }
}
