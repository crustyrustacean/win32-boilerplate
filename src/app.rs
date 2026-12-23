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
// - [`Point`]         a position in the client area, in DIPs
// - [`Modifiers`], [`MouseButton`], [`PointerEvent`]  the mouse's vocabulary, decoded
// - [`handle_pointer`]  the canvas's mouse policy: a press places or drags, a move carries, the release ends
// - [`MARKER_RADIUS`]  the marker's half-width in DIPs; the hit test and the renderer share it
// - [`Key`], [`KeyEvent`], [`handle_key`]  a key press; Delete clears, Escape cancels a drag
// - [`handle_char`]    a typed character, decoded from UTF-16
// - [`title_text`], [`header_text`], [`status_text`]    the window title, the header strip, the status bar
// - [`handle_settings_changed`]  the user changed a system setting
// - [`Command`], [`MENUS`], [`command`]  the menu bar, as data, and its lookup
// - [`FileFilter`], [`FILE_FILTERS`], [`DEFAULT_EXT`]  what the file dialog offers, as data
// - [`Doc`], [`handle_command`]  a document, and what a menu command does to it
// - [`handle_load`], [`handle_save_done`]  file I/O results, as pure rules
// - [`Incident`], [`describe`], [`Notice`], [`Severity`]  errors: what went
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
// the accelerator table from MENUS, so labels, ids and shortcuts cannot
// drift. To add an item: one line in MENUS, one arm in handle_command.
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
    /// Show the About box: what this is, which version.
    About,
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
        Self {
            key,
            ctrl: true,
            shift: false,
        }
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

/// One top-level menu: a name on the bar, and its items.
pub struct Menu {
    /// The bar's label ("File", "Help").
    pub name: &'static str,
    /// The items, in order.
    pub items: &'static [MenuItem],
}

/// The menu bar, as data. The building standard for "information in":
/// File is a new, empty document; open an existing one; save this one;
/// leave. Help is the Windows convention: an About box with the version.
///
/// Ids are not written here. The floor numbers the items by position
/// across all menus, flattened in order (`command` inverts that), so
/// adding an item - or a whole menu - is data and nothing else moves.
pub const MENUS: &[Menu] = &[
    Menu {
        name: "File",
        items: &[
            MenuItem {
                label: "New",
                shortcut: Some(Shortcut::ctrl('N')),
                command: Command::New,
            },
            MenuItem {
                label: "Open...",
                shortcut: Some(Shortcut::ctrl('O')),
                command: Command::Open,
            },
            MenuItem {
                label: "Save",
                shortcut: Some(Shortcut::ctrl('S')),
                command: Command::Save,
            },
            MenuItem {
                label: "Fetch example",
                shortcut: Some(Shortcut::ctrl('F')),
                command: Command::Fetch,
            },
            MenuItem {
                label: "Exit",
                shortcut: None,
                command: Command::Exit,
            },
        ],
    },
    Menu {
        name: "Help",
        items: &[MenuItem {
            label: "About...",
            shortcut: None,
            command: Command::About,
        }],
    },
];

/// Every item on the bar, in id order (ids are this index plus one).
pub fn menu_items() -> impl Iterator<Item = &'static MenuItem> {
    MENUS.iter().flat_map(|m| m.items.iter())
}

// ---------------------------------------------------------------------------
// File filters
//
// "Which files does the dialog offer?" is a question about what the app
// edits, so it is answered here, as data - the same shape as MENUS. An
// app that edits something else changes these two constants and the
// Open and Save boxes follow; the floor never names an extension.
// ---------------------------------------------------------------------------

/// One row of the file dialog's "Save as type" list: what the user
/// reads (`label`) and what matches (`pattern`), a Win32 wildcard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFilter {
    pub label: &'static str,
    pub pattern: &'static str,
}

/// The starter is a text editor: text files, then everything.
pub const FILE_FILTERS: &[FileFilter] = &[
    FileFilter {
        label: "Text files",
        pattern: "*.txt",
    },
    FileFilter {
        label: "All files",
        pattern: "*.*",
    },
];

/// What a bare name gets on Save ("notes" -> "notes.txt"), and what the
/// dialog appends when the user omits it. No dot.
pub const DEFAULT_EXT: &str = "txt";

/// What the About box says. The version is read from `Cargo.toml` at
/// compile time (`env!`), so it cannot drift from the real one.
pub fn about() -> Notice {
    Notice::info(
        &format!("About {}", APP_NAME),
        format!(
            "{} {}

A Win32 starter in Rust: Direct2D and DirectWrite on the windowing floor, and a windowless app layer above it.",
            APP_NAME,
            env!("CARGO_PKG_VERSION"),
        ),
    )
}

/// The app's name, from `Cargo.toml` at compile time.
pub const APP_NAME: &str = env!("CARGO_PKG_NAME");

/// The command for a menu id. Ids are indices into the flattened
/// [`MENUS`] (see [`menu_items`]) plus one, so id 0 never names an item
/// (Win32 uses 0 for "no command").
pub fn command(id: u16) -> Option<Command> {
    // `checked_sub`: id 0 is "no command" in Win32, and `0 - 1` on a u16
    // subtraction that cannot underflow is the clearer contract.
    let index = (id as usize).checked_sub(1)?;
    menu_items().nth(index).map(|item| item.command)
}

/// A position in the window's client area, in DIPs (1/96 inch): the
/// coordinate space the app reasons in and the renderer draws in.
///
/// The floor hands these over already converted from the pixels Win32
/// reports (`WM_LBUTTONDOWN` and friends), so a rule about WHERE
/// something is - a hit-test, a drag, a double-click - never learns
/// about the monitor's scale. Not `Eq`: `f32` is not, and a position
/// that compared equal to itself would be a lie about NaN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Right from the client area's left edge.
    pub x: f32,
    /// Down from the client area's top edge.
    pub y: f32,
}

/// Which modifier keys were down at the moment of an input event.
///
/// Read by the floor from the keyboard state at the event, not tracked
/// from key messages: a user who pressed Shift before the window had
/// focus still gets the right answer. `NONE` is the common case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
    };
}

/// The marker's half-width, in DIPs. The marker is a square of side
/// `2 * MARKER_RADIUS`, centred on [`AppState::last_click`], and the
/// hit test is "within this on both axes". The one definition: the
/// renderer draws from it and the hit test reads it.
pub const MARKER_RADIUS: f32 = 12.0;

/// The mouse button an event belongs to. `Middle` is the wheel-click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// A key, as far as an app needs to name it: navigation and editing keys
/// by name, everything else `Other(vk)`, the raw virtual-key code. Letters
/// and digits are deliberately `Other` - an app that wants typed text
/// wants [`handle_char`], not this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Space,
    Other(u16),
}

/// A key event: which key, which modifiers, and whether this is the
/// auto-repeat of a held key (so an app can choose to ignore it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
    pub repeat: bool,
}

/// A pointer event, already in DIPs with its modifiers, decoded by the
/// floor from Win32's packed coordinates and key-state bits. One type
/// for everything the mouse can say, so a handler takes the whole
/// vocabulary at once and the `match` must be exhaustive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    /// A button went down at `pos`.
    Down {
        pos: Point,
        button: MouseButton,
        modifiers: Modifiers,
    },
    /// A button came up at `pos`.
    Up {
        pos: Point,
        button: MouseButton,
        modifiers: Modifiers,
    },
    /// The pointer moved to `pos`.
    Move { pos: Point, modifiers: Modifiers },
    /// The wheel turned over `pos`. `delta` is Win32's: 120 per notch,
    /// positive away from the user. Some mice report fractions of a
    /// notch; accumulate.
    Wheel {
        pos: Point,
        delta: i16,
        modifiers: Modifiers,
    },
    /// A double-click: the second press within the system's double-click
    /// time, on the system's clock, not ours.
    DoubleClick {
        pos: Point,
        button: MouseButton,
        modifiers: Modifiers,
    },
    /// The window lost mouse capture without an Up. A drag in progress
    /// should end here, and end clean.
    CaptureLost,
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
// turns that into a `Notice`, a pure function with tests.
// ---------------------------------------------------------------------------

/// How serious a [`Notice`] is. The app picks the severity; the floor
/// picks the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Something failed; nothing was lost.
    Error,
    /// Something might be wrong; the user decides.
    Warning,
    /// The app needs an answer before it can continue.
    Question,
    /// Nothing is wrong; the user asked to know something (About).
    Info,
}

/// A message for the user, as data: everything the floor needs to show a
/// dialog, and nothing that names a window. One type for every message
/// the app words - a failure, a question, a piece of information - with
/// [`Severity`] saying which; the name is deliberately neutral, because
/// an error report and the About box are the same kind of thing here: a
/// notice the app words and the floor only shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The dialog's title: the operation that failed ("Open"), or the
    /// subject ("About win32-boilerplate").
    pub title: String,
    /// What happened, in the user's terms.
    pub message: String,
    /// Drives the icon.
    pub severity: Severity,
    /// For a [`Severity::Question`]: which buttons. The app picks them
    /// so the wording AND the choices are testable in one place.
    pub question: Option<Question>,
}

/// A question's shape, as the app specifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Two buttons: do it, or back out.
    YesNo,
    /// Three buttons, in the order the OS shows them: Yes, No, Cancel.
    /// The app's wording decides what Yes and No MEAN; see
    /// [`Incident::UnsavedChanges`], where Yes = save, No = don't.
    YesNoCancel,
}

impl Notice {
    /// An error, which only acknowledges.
    pub fn error(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Error,
            question: None,
        }
    }

    /// Information, which only acknowledges: the About box.
    pub fn info(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Info,
            question: None,
        }
    }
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
    /// A dirty document is about to be discarded, and the user has not
    /// said whether that is fine.
    UnsavedChanges {
        /// What to call the document ("Untitled", or its file name).
        name: String,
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
pub fn describe(incident: &Incident) -> Notice {
    if let Incident::FetchFailed { url, reason } = incident {
        return Notice::error("Fetch", format!("Could not fetch {url}: {reason}."));
    }
    if let Incident::UnsavedChanges { name } = incident {
        return Notice {
            title: "Unsaved changes".to_owned(),
            message: format!("Save changes to {name}?"),
            severity: Severity::Question,
            // The Notepad triad. Yes = save first, No = discard, Cancel =
            // back out; the message is a question so Yes is unambiguously
            // "save", not "go ahead".
            question: Some(Question::YesNoCancel),
        };
    }
    let (title, verb, path, kind) = match incident {
        Incident::OpenFailed { path, kind } => ("Open", "open", path, *kind),
        Incident::SaveFailed { path, kind } => ("Save", "save", path, *kind),
        Incident::UnsavedChanges { .. } | Incident::FetchFailed { .. } => {
            unreachable!("handled above")
        }
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let writing = matches!(incident, Incident::SaveFailed { .. });
    Notice::error(
        title,
        format!("Could not {verb} {name}: {}.", reason_for(kind, writing)),
    )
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
pub fn handle_fetch(s: &mut AppState) -> Effects {
    if s.fetching {
        return Effects::none();
    }
    s.fetching = true;
    // BOTH, said here: the repaint that shows "fetching...", then the
    // work. The floor's `Fetch` arm no longer sneaks an InvalidateRect in.
    Effects::many([Effect::Repaint, Effect::Fetch(EXAMPLE_URL.to_owned())])
}

/// The fetch finished. The body is installed as the document by the
/// floor through the same door as every other replacement (see
/// `handle_replace`); this only ends the "fetching" state.
pub fn handle_fetch_done(s: &mut AppState) -> Effects {
    s.fetching = false;
    Effects::one(Effect::Repaint)
}

/// A document that came from no file - a fetched body - with no path,
/// and dirty (it exists nowhere on disk). New is NOT this: New is
/// `handle_command(Command::New)`, which yields the clean, empty
/// default document (a fresh window must not ask "save changes?").
pub fn handle_replace(s: &mut AppState, text: String) -> Effects {
    s.doc = Doc {
        text,
        path: None,
        dirty: true,
    };
    Effects::one(Effect::Repaint)
}

/// The fetch failed; `error` is already worded for the user.
pub fn handle_fetch_failed(s: &mut AppState, notice: Notice) -> Effects {
    s.fetching = false;
    Effects::one(Effect::Report(notice))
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

/// The High Contrast palette of LAST RESORT: what to use when High
/// Contrast is on and the user's system colors could not be read. The
/// real colors come from `GetSysColor` via [`ThemeChoice::system`].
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
    /// In High Contrast: the user's own system colors (`GetSysColor`),
    /// as a palette. `None` otherwise, or if the floor could not read
    /// them - then the fallback is ours.
    pub system: Option<Theme>,
}

impl ThemeChoice {
    /// Light, no High Contrast, no system palette.
    pub const LIGHT: ThemeChoice = ThemeChoice {
        dark: false,
        high_contrast: false,
        system: None,
    };

    /// Dark, no High Contrast, no system palette.
    pub const DARK: ThemeChoice = ThemeChoice {
        dark: true,
        high_contrast: false,
        system: None,
    };
}

/// The palette for a [`ThemeChoice`]. High Contrast wins: accessibility
/// beats preference. And in High Contrast the colors are the USER's, not
/// ours - they chose them in Windows settings, often to a specific need
/// (a yellow-on-black reader, say) - so `system` is used when the floor
/// could read it, and [`HIGH_CONTRAST`] is only the fallback.
pub fn theme_for(choice: ThemeChoice) -> Theme {
    if choice.high_contrast {
        choice.system.unwrap_or(HIGH_CONTRAST)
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
///
/// Not `Eq`: it holds a [`Point`], whose `f32` coordinates are not.
#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    /// Clicks so far.
    pub clicks: u32,
    /// Where the marker is, in client-area DIPs - placed by a press,
    /// carried by a drag, moved to the pointer by the wheel, cleared by
    /// Delete. `None` until the first, and after a clear.
    pub last_click: Option<Point>,
    /// A drag is in progress: the button went down on (or placed) the
    /// marker and has not come up. Moves carry the marker only while
    /// this is set. The floor holds mouse capture for exactly as long,
    /// because the app asked it to ([`Effect::Capture`]).
    pub dragging: bool,
    /// Client size in pixels, kept current on resize.
    pub size: (u32, u32),
    /// The palette the window is drawn with. Set at startup from the
    /// user's settings and on every `WM_SETTINGCHANGE` that means a theme
    /// change; the window is a pure function of it like everything else.
    pub theme: Theme,
    /// Whether that theme is the user's High Contrast palette. A fact
    /// about the environment, recorded when the settings were read -
    /// NOT derived from the colours. \[PAIN\] #43: the status bar used to
    /// say "high contrast" only if `theme == HIGH_CONTRAST`, the
    /// last-resort CONSTANT; with the user's own system colours in
    /// force the palette is never that constant, so the bar said "dark"
    /// or "light" while the screen was in High Contrast.
    pub high_contrast: bool,
    /// The document.
    pub doc: Doc,
    /// A fetch is in flight. The window is a pure function of this too.
    pub fetching: bool,
    /// The window's current DPI (dots per inch; 96 = 100%). Changes when
    /// the window moves to a monitor with a different scale
    /// (`WM_DPICHANGED`); the floor resizes, the app remembers and may
    /// show it.
    pub dpi: u32,
    /// A question is being asked: what we were trying to do when the
    /// dirty document stopped us. The app remembers it (not the floor),
    /// so the answer is matched against the app's own memory and a
    /// second request arriving while the box is up can be refused.
    pub pending: Option<Pending>,
}

/// What was interrupted by an unsaved-changes question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    /// A new document was requested.
    New,
    /// A file open was requested.
    Open,
    /// The window was asked to close (X, Alt+F4, File > Exit).
    Close,
}

/// A fresh app: no clicks, no size, and the light palette - the explicit
/// decision `#[derive(Default)]` would have papered over with black.
impl Default for AppState {
    fn default() -> Self {
        Self {
            clicks: 0,
            last_click: None,
            dragging: false,
            size: (0, 0),
            theme: LIGHT,
            high_contrast: false,
            doc: Doc::default(),
            fetching: false,
            pending: None,
            dpi: 96,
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
    Report(Notice),
    /// Fetch a URL off the UI thread. The floor runs it on a worker and
    /// posts the result back as a message, which becomes a call to
    /// [`handle_fetch_done`] or [`handle_fetch_failed`]. Owned: the URL
    /// moves to the worker, and the state is never borrowed across the
    /// wait (the UI thread keeps pumping meanwhile).
    Fetch(String),
    /// Take (`true`) or release (`false`) the mouse capture, so a drag
    /// keeps reporting `Move` after the pointer leaves the client area.
    /// Paired by construction: the app releases on `Up`, on `Escape`, and
    /// is told `CaptureLost` if Windows takes it away.
    Capture(bool),
}

/// A handler's whole answer: zero or more [`Effect`]s, in the order the
/// floor executes them. Owned data, like a single `Effect`.
///
/// There is no `Nothing` variant any more - "do nothing" is the empty
/// list - so the floor has no arm it can forget to handle, and a handler
/// that wants a repaint AND some work says both. The smell this
/// removed: an `InvalidateRect` hiding inside the floor's `Fetch` arm,
/// which no test could see and no reader expected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effects(Vec<Effect>);

impl Effects {
    /// Do nothing.
    pub fn none() -> Self {
        Self(Vec::new())
    }

    /// Exactly one effect.
    pub fn one(effect: Effect) -> Self {
        Self(vec![effect])
    }

    /// Several, in order.
    pub fn many(effects: impl IntoIterator<Item = Effect>) -> Self {
        Self(effects.into_iter().collect())
    }

    /// Append one more; the builder shape for a handler with branches.
    pub fn push(&mut self, effect: Effect) {
        self.0.push(effect);
    }

    /// Appends another handler's effects in order: the composition a
    /// wrapper needs ("capture, then whatever the placement asks for").
    pub fn extend(&mut self, effects: impl IntoIterator<Item = Effect>) {
        self.0.extend(effects);
    }

    /// The list, to execute in order.
    pub fn as_slice(&self) -> &[Effect] {
        &self.0
    }

    /// Whether there is nothing to execute.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a [`Effect::Repaint`] is among them. The floor asks this
    /// after a file dialog ("did anything change?") instead of matching a
    /// single value.
    pub fn requests_repaint(&self) -> bool {
        self.0.contains(&Effect::Repaint)
    }
}

/// By value: `for effect in effects` consumes the list - what `execute`
/// does. A real trait impl rather than an inherent `into_iter`, so the
/// name means what every Rust reader expects (and clippy agrees).
impl IntoIterator for Effects {
    type Item = Effect;
    type IntoIter = std::vec::IntoIter<Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// By reference: iterate without consuming, for a test or a reader.
impl<'a> IntoIterator for &'a Effects {
    type Item = &'a Effect;
    type IntoIter = std::slice::Iter<'a, Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// The window was resized to `width` x `height` pixels.
///
/// Records the size and asks for no repaint: the window class carries
/// `CS_HREDRAW | CS_VREDRAW`, so the OS invalidates on resize itself.
pub fn handle_resize(s: &mut AppState, width: u32, height: u32) -> Effects {
    s.size = (width, height);
    // The window class repaints on resize (CS_HREDRAW | CS_VREDRAW).
    Effects::none()
}

/// A pointer event, in the app's vocabulary ([`PointerEvent`]). The
/// canvas's whole mouse policy:
///
/// - a left press ON the marker starts a drag; a press elsewhere places
///   the marker there and starts a drag from it. Either way the app asks
///   for capture, so the drag survives leaving the window.
/// - a move carries the marker while dragging, and is nothing otherwise.
/// - the release ends the drag and gives capture back.
/// - the wheel moves the marker to the pointer.
/// - losing capture ends a drag, cleanly: no release is sent, because
///   capture is already gone.
///
/// No wildcard arm: a variant added to `PointerEvent` fails this `match`
/// until it has been decided.
pub fn handle_pointer(s: &mut AppState, event: PointerEvent) -> Effects {
    match event {
        PointerEvent::Down {
            pos,
            button: MouseButton::Left,
            ..
        } => {
            let on_marker = s.last_click.is_some_and(|m| hit(m, pos));
            if on_marker {
                // A drag of what is there: no click counted, no move yet.
                s.dragging = true;
                Effects::one(Effect::Capture(true))
            } else {
                // A new placement, draggable from the press.
                s.dragging = true;
                let mut effects = Effects::one(Effect::Capture(true));
                effects.extend(handle_click(s, pos));
                effects
            }
        }
        PointerEvent::Move { pos, .. } if s.dragging => {
            s.last_click = Some(pos);
            Effects::one(Effect::Repaint)
        }
        PointerEvent::Up {
            button: MouseButton::Left,
            ..
        } if s.dragging => {
            s.dragging = false;
            Effects::one(Effect::Capture(false))
        }
        PointerEvent::Wheel { pos, .. } => {
            s.last_click = Some(pos);
            Effects::one(Effect::Repaint)
        }
        PointerEvent::CaptureLost if s.dragging => {
            s.dragging = false;
            Effects::none()
        }
        PointerEvent::Down { .. }
        | PointerEvent::Up { .. }
        | PointerEvent::Move { .. }
        | PointerEvent::DoubleClick { .. }
        | PointerEvent::CaptureLost => Effects::none(),
    }
}

/// Is `p` inside the marker centred at `m`? The square of half-width
/// [`MARKER_RADIUS`], edges included.
fn hit(m: Point, p: Point) -> bool {
    (p.x - m.x).abs() <= MARKER_RADIUS && (p.y - m.y).abs() <= MARKER_RADIUS
}
/// Places the marker at `pos`, in client-area DIPs (the floor converted
/// from the pixels Win32 reported, so this never sees the monitor's
/// scale): counts the click, remembers where, and asks for a repaint -
/// the window is a pure function of [`AppState`], so the marker appears
/// on the next `WM_PAINT`, not during this call.
///
/// The placement half of a press; [`handle_pointer`] decides when a
/// press is a placement and when it is the start of a drag.
///
/// Public, and kept public on purpose: it is the one entry point a
/// copied app can call from somewhere that is not a mouse press - a
/// "centre on selection" command, a jump-to-line, a test - without
/// re-deriving the three things a placement must do (count, remember,
/// ask for the repaint). It does NOT take capture: that belongs to the
/// press, so a caller that wants the marker to follow the pointer
/// after this must say `Capture(true)` itself.
pub fn handle_click(s: &mut AppState, pos: Point) -> Effects {
    s.clicks += 1;
    s.last_click = Some(pos);
    Effects::one(Effect::Repaint)
}
/// A key event. The canvas binds three: Delete or Backspace clears the
/// marker (and releases capture if a drag was in progress); Escape
/// cancels a drag, keeping the marker where it was last drawn. Every
/// other key is the app's to bind.
pub fn handle_key(s: &mut AppState, event: KeyEvent) -> Effects {
    match event.key {
        Key::Delete | Key::Backspace => {
            let mut effects = Effects::none();
            if s.dragging {
                s.dragging = false;
                effects.push(Effect::Capture(false));
            }
            if s.last_click.take().is_some() {
                effects.push(Effect::Repaint);
            }
            effects
        }
        Key::Escape if s.dragging => {
            s.dragging = false;
            Effects::one(Effect::Capture(false))
        }
        Key::Escape
        | Key::Enter
        | Key::Tab
        | Key::Left
        | Key::Right
        | Key::Up
        | Key::Down
        | Key::Home
        | Key::End
        | Key::Space
        | Key::Other(_) => Effects::none(),
    }
}
/// A typed character, already decoded from UTF-16 by the floor. The
/// starter has no text input.
pub fn handle_char(_s: &mut AppState, _ch: char) -> Effects {
    Effects::none()
}

/// The window title: the document, whether it is dirty, and whether work
/// is in flight - the convention every Windows app follows, and what the
/// taskbar and Alt+Tab show. Pure, so it is testable; the floor sets it
/// on the window after every handler.
pub fn title_text(s: &AppState) -> String {
    let dirty = if s.doc.dirty { "*" } else { "" };
    let status = if s.fetching { " (fetching...)" } else { "" };
    format!("{}{dirty}{status}", s.doc.display_name())
}

/// The header strip: the app's name and the click count.
/// The text in the header strip: the app's name and the click count. A
/// pure function of the state - the document's name and its dirty mark
/// are the title's job ([`title_text`]), not the header's.
pub fn header_text(s: &AppState) -> String {
    format!("{} \u{2014} clicks: {}", APP_NAME, s.clicks)
}

/// The status bar: transient facts about the document and the app that
/// do not belong in the title. Pure; the floor draws it in a strip at the
/// bottom of the window.
///
/// This is where "what is the app doing right now" lives. The first
/// pane is the busy state (empty when idle), so it never says "Ready" -
/// a status bar that always says Ready is a status bar nobody reads.
pub fn status_text(s: &AppState) -> Vec<String> {
    let mut panes = Vec::with_capacity(3);
    if s.fetching {
        panes.push("fetching...".to_owned());
    }
    let (chars, lines) = s.doc.text.chars().fold((0usize, 1usize), |(c, l), ch| {
        if ch == '\n' {
            (c + 1, l + 1)
        } else {
            (c + 1, l)
        }
    });
    panes.push(format!(
        "{lines} line{}, {chars} characters",
        if lines == 1 { "" } else { "s" }
    ));
    if s.dpi != 96 {
        panes.push(format!("{}%", s.dpi * 100 / 96));
    }
    panes.push(if s.high_contrast {
        "high contrast".to_owned()
    } else if wants_dark_chrome(s.theme) {
        "dark".to_owned()
    } else {
        "light".to_owned()
    });
    panes
}

/// The user changed a system setting. `choice` is the floor's fresh probe
/// (win/theme.rs); the app decides what it means.
///
/// Returns [`Effect::Repaint`] only when the palette actually changed, so
/// an unrelated settings broadcast does not repaint the world. A future
/// setting (locale, text scaling) extends this handler; it does not get a
/// new message arm.
pub fn handle_settings_changed(s: &mut AppState, choice: ThemeChoice) -> Effects {
    let theme = theme_for(choice);
    if s.theme == theme && s.high_contrast == choice.high_contrast {
        Effects::none()
    } else {
        s.theme = theme;
        s.high_contrast = choice.high_contrast;
        Effects::one(Effect::Repaint)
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
pub fn handle_command(s: &mut AppState, command: Command) -> Effects {
    match command {
        // The floor asks `discard_prompt` first; reaching here means the
        // document was clean (or the user already said yes).
        Command::New => {
            s.doc = Doc::default();
            Effects::one(Effect::Repaint)
        }
        // Intercepted by the floor; reaching here means the floor has no
        // implementation yet, so the honest answer is "nothing happened".
        Command::Fetch => handle_fetch(s),
        Command::Open | Command::Save | Command::Exit => Effects::none(),
        // The box is platform work; the WORDS are the app's, as an owned
        // Notice ([PAIN] #21, handled by construction, as ever).
        Command::About => Effects::one(Effect::Report(about())),
    }
}

/// Whether a dirty document stands in the way of `intent`.
///
/// This is the app's whole answer about an unsaved document; the floor
/// acts on it at the call site it already knows (New, Open, close):
///
/// - `Proceed`  - nothing to ask; go ahead.
/// - `Refused`  - a question is already pending, so this request is
///   ignored. MessageBoxW pumps messages (\[PAIN\] #21): a second request
///   can arrive while the first box is up, and two boxes answered for one
///   document is the bug this prevents. The FIRST question wins.
/// - `Ask`     - show this question, then call [`handle_consent`] with the
///   answer.
///
/// Pure, and the app remembers the pending intent itself (`pending`), so
/// the answer is matched against the app's memory rather than a floor-side
/// variable that could disagree with it.
pub fn discard_verdict(s: &mut AppState, intent: Pending) -> Verdict {
    if s.pending.is_some() {
        return Verdict::Refused;
    }
    if !s.doc.dirty {
        return Verdict::Proceed;
    }
    let question = describe(&Incident::UnsavedChanges {
        name: s.doc.display_name(),
    });
    s.pending = Some(intent);
    Verdict::Ask(question)
}

/// What the app decided about a request that would discard the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing stands in the way; do it.
    Proceed,
    /// Not now: a question is already pending.
    Refused,
    /// Ask this first, then report the answer with [`handle_consent`].
    Ask(Notice),
}

/// The user answered the unsaved-changes question. Pure: the floor only
/// reports which button; the app remembers what was being attempted
/// (`pending`) and says whether to go ahead.
pub fn handle_consent(s: &mut AppState, consent: Consent) -> ConsentOutcome {
    let Some(_intent) = s.pending.take() else {
        // No question was pending (a stale answer). Nothing to finish.
        return ConsentOutcome::Stale;
    };
    match consent {
        Consent::SaveAndProceed | Consent::DiscardAndProceed => ConsentOutcome::Proceed,
        Consent::Cancel => ConsentOutcome::Cancelled,
    }
}

/// What [`handle_consent`] made of an answer: the caller goes ahead only
/// on `Proceed` - and if the answer was [`Consent::SaveAndProceed`], the
/// floor saves BEFORE going ahead (see `may_discard` in win/airlock.rs).
/// `Stale` means no question was pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentOutcome {
    Proceed,
    Cancelled,
    Stale,
}

/// The user's answer to a pending question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    /// Yes: for an unsaved document, save it first, then go ahead.
    /// The floor performs the save (it is platform work) and comes back
    /// through [`handle_save_done`]; [`handle_consent`] only authorises.
    SaveAndProceed,
    /// No: discard the document and go ahead.
    DiscardAndProceed,
    /// Cancel: do nothing; the document stays as it is.
    Cancel,
}

/// The window's DPI changed (it moved to a monitor with a different
/// scale, or the user changed the scale). The floor has already resized
/// the window to Windows' suggestion; the app records the fact and
/// repaints - every layout depends on it.
pub fn handle_dpi_changed(s: &mut AppState, dpi: u32) -> Effects {
    s.dpi = dpi;
    Effects::one(Effect::Repaint)
}

/// The floor read a file: replace the document with its `text`, remember
/// `path`, and the document is clean.
///
/// Pure - the floor did the reading (win/file.rs) and hands over owned
/// data; the app decides what it means. Repaints, because the window is a
/// pure function of the state and the state just changed.
pub fn handle_load(s: &mut AppState, text: String, path: std::path::PathBuf) -> Effects {
    s.doc = Doc {
        text,
        path: Some(path),
        dirty: false,
    };
    Effects::one(Effect::Repaint)
}

/// The floor wrote the file at `path`: the document is clean, and the
/// path is remembered so the next Save does not ask again. The path
/// comes in here rather than being poked into the state by the floor -
/// every mutation of `AppState` is an app function (\[PAIN\] #41).
pub fn handle_save_done(s: &mut AppState, path: std::path::PathBuf) -> Effects {
    s.doc.path = Some(path);
    s.doc.dirty = false;
    Effects::one(Effect::Repaint)
}

// No window needed: call a handler, check the state and the effect.
#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_click_is_counted_and_remembered() {
        let mut s = AppState::default();
        let p = |x, y| Point { x, y };
        assert_eq!(
            handle_click(&mut s, p(10.0, 20.0)),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(
            handle_click(&mut s, p(30.0, 40.0)),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.clicks, 2);
        assert_eq!(s.last_click, Some(p(30.0, 40.0)));
    }

    #[test]
    fn the_title_is_the_document_dirty_and_busy_state() {
        let mut s = AppState::default();
        assert_eq!(title_text(&s), "Untitled");
        s.doc.dirty = true;
        assert_eq!(title_text(&s), "Untitled*");
        s.fetching = true;
        assert_eq!(title_text(&s), "Untitled* (fetching...)");
        s.doc = Doc {
            text: String::new(),
            path: Some("C:/notes.txt".into()),
            dirty: false,
        };
        s.fetching = false;
        assert_eq!(title_text(&s), "notes.txt");
    }

    #[test]
    fn the_status_bar_shows_busy_size_and_theme() {
        let mut s = AppState::default();
        // Idle: no busy pane at all.
        assert_eq!(status_text(&s), ["1 line, 0 characters", "light"]);
        s.fetching = true;
        assert_eq!(status_text(&s)[0], "fetching...");
        s.fetching = false;
        s.doc.text = "a
b
c"
        .to_owned();
        assert_eq!(status_text(&s)[0], "3 lines, 5 characters");
        s.theme = DARK;
        assert_eq!(status_text(&s)[1], "dark");
        // The label is a FACT the app was told, not a guess from colours:
        // it goes through the settings handler, like the real app.
        handle_settings_changed(
            &mut s,
            ThemeChoice {
                dark: false,
                high_contrast: true,
                system: None,
            },
        );
        assert_eq!(status_text(&s)[1], "high contrast");
        // A scaled monitor shows its scale; 100% shows nothing.
        assert_eq!(
            handle_dpi_changed(&mut s, 144),
            Effects::one(Effect::Repaint)
        );
        let panes = status_text(&s);
        assert_eq!(panes, ["3 lines, 5 characters", "150%", "high contrast"]);
    }

    #[test]
    fn the_header_shows_the_click_count() {
        let mut s = AppState::default();
        // APP_NAME is the crate's, so this is true for every app copied
        // from this one - the test must not spell the name.
        assert_eq!(header_text(&s), format!("{APP_NAME} \u{2014} clicks: 0"));
        handle_click(&mut s, Point { x: 0.0, y: 0.0 });
        assert_eq!(header_text(&s), format!("{APP_NAME} \u{2014} clicks: 1"));
    }

    #[test]
    fn loading_replaces_the_document_and_makes_it_clean() {
        let mut s = AppState {
            doc: Doc {
                text: "old".into(),
                dirty: true,
                ..Doc::default()
            },
            ..AppState::default()
        };
        let path = std::path::PathBuf::from("notes.txt");
        assert_eq!(
            handle_load(&mut s, "new".into(), path.clone()),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(
            s.doc,
            Doc {
                text: "new".into(),
                path: Some(path),
                dirty: false
            }
        );
    }

    #[test]
    fn saving_clears_the_dirty_mark_and_the_title_shows_both() {
        let mut s = AppState::default();
        assert_eq!(s.doc.display_name(), "Untitled");
        assert!(!s.doc.is_named());
        // Unnamed and clean: bare name.
        assert_eq!(title_text(&s), "Untitled");

        // Dirty, still unnamed: the star comes first.
        s.doc.dirty = true;
        assert_eq!(title_text(&s), "Untitled*");

        // Saved: the star goes, and the path is remembered by the app.
        assert_eq!(
            handle_save_done(&mut s, "saved.txt".into()),
            Effects::one(Effect::Repaint)
        );
        assert!(!s.doc.dirty);
        assert_eq!(
            s.doc.path.as_deref(),
            Some(std::path::Path::new("saved.txt"))
        );

        // Named: the file's name.
        let path = std::path::PathBuf::from("notes.txt");
        handle_load(&mut s, String::new(), path);
        assert!(s.doc.is_named());
        assert_eq!(s.doc.display_name(), "notes.txt");
    }

    #[test]
    fn a_resize_records_the_size_and_requests_no_repaint() {
        let mut s = AppState::default();
        assert_eq!(handle_resize(&mut s, 640, 480), Effects::none());
        assert_eq!(s.size, (640, 480));
    }

    #[test]
    fn high_contrast_beats_dark_which_beats_light() {
        assert_eq!(theme_for(ThemeChoice::LIGHT), LIGHT);
        assert_eq!(theme_for(ThemeChoice::DARK), DARK);
        let hc = |dark| ThemeChoice {
            dark,
            high_contrast: true,
            system: None,
        };
        assert_eq!(theme_for(hc(false)), HIGH_CONTRAST);
        assert_eq!(theme_for(hc(true)), HIGH_CONTRAST);
    }

    #[test]
    fn high_contrast_is_reported_even_with_the_users_own_colors() {
        // [PAIN] #43: with the system palette in force, the theme is not
        // the HIGH_CONTRAST constant - and the bar still must say so.
        let mut s = AppState::default();
        let theirs = Theme {
            paper: Rgba(1, 2, 3, 255),
            ink: Rgba(250, 250, 250, 255),
            ..HIGH_CONTRAST
        };
        assert_ne!(theirs, HIGH_CONTRAST);
        handle_settings_changed(
            &mut s,
            ThemeChoice {
                dark: false,
                high_contrast: true,
                system: Some(theirs),
            },
        );
        assert_eq!(
            status_text(&s).last().map(String::as_str),
            Some("high contrast")
        );
        // and back to light: the fact clears too.
        handle_settings_changed(&mut s, ThemeChoice::LIGHT);
        assert_eq!(status_text(&s).last().map(String::as_str), Some("light"));
    }

    #[test]
    fn in_high_contrast_the_users_own_colors_win() {
        // The floor read the user's system colors: those ARE the palette,
        // whatever our fallback says - they were chosen for a need.
        let theirs = Theme {
            paper: Rgba(1, 2, 3, 255),
            ..HIGH_CONTRAST
        };
        let hc = ThemeChoice {
            dark: false,
            high_contrast: true,
            system: Some(theirs),
        };
        assert_eq!(theme_for(hc), theirs);
        // Outside High Contrast the system palette is irrelevant even if
        // a stale one were passed: the user's light/dark choice rules.
        let not_hc = ThemeChoice {
            dark: true,
            high_contrast: false,
            system: Some(theirs),
        };
        assert_eq!(theme_for(not_hc), DARK);
    }

    #[test]
    fn a_theme_change_repaints_and_an_echo_does_not() {
        let mut s = AppState {
            theme: LIGHT,
            ..Default::default()
        };
        // The user flips to dark: state changes, repaint requested.
        assert_eq!(
            handle_settings_changed(&mut s, ThemeChoice::DARK),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.theme, DARK);
        // The same broadcast again (apps get echoes): no repaint.
        assert_eq!(
            handle_settings_changed(&mut s, ThemeChoice::DARK),
            Effects::none()
        );
        // High Contrast wins over the running dark theme.
        let hc = ThemeChoice {
            dark: true,
            high_contrast: true,
            system: None,
        };
        assert_eq!(
            handle_settings_changed(&mut s, hc),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.theme, HIGH_CONTRAST);
    }

    #[test]
    fn the_chrome_follows_the_palette_not_the_probe() {
        assert!(!wants_dark_chrome(LIGHT));
        assert!(wants_dark_chrome(DARK));
        assert!(wants_dark_chrome(HIGH_CONTRAST));
        // A future palette needs no new decision: dark paper, dark chrome.
        let midnight = Theme {
            paper: Rgba(16, 24, 48, 255),
            ..DARK
        };
        assert!(wants_dark_chrome(midnight));
    }

    #[test]
    fn menu_ids_round_trip_and_zero_is_never_a_command() {
        assert_eq!(command(0), None);
        for (i, item) in menu_items().enumerate() {
            let id = (i + 1) as u16;
            assert_eq!(
                command(id),
                Some(item.command),
                "id {id} must map back to {}",
                item.label
            );
        }
        // One past the end is not a command either.
        assert_eq!(
            command(MENUS.iter().map(|m| m.items.len()).sum::<usize>() as u16 + 1),
            None
        );
    }

    /// The two constructors are the two severities that only acknowledge:
    /// `error` is a failure, `info` is the About box. Same shape, one field
    /// apart - which is the whole reason one type carries both.
    #[test]
    fn notice_constructors_differ_only_in_severity() {
        let error = Notice::error("Open", "Could not open x.".to_owned());
        let info = Notice::info("About", "Some information.".to_owned());
        assert_eq!(error.severity, Severity::Error);
        assert_eq!(info.severity, Severity::Info);
        assert_eq!(error.question, None);
        assert_eq!(info.question, None);
        assert_eq!(error.title, "Open");
        assert_eq!(info.title, "About");
        assert_eq!(info.message, "Some information.");
    }

    #[test]
    fn about_names_the_app_and_the_cargo_version() {
        let a = about();
        assert!(a.title.starts_with("About "), "{}", a.title);
        assert!(a.message.contains(APP_NAME), "{}", a.message);
        assert!(
            a.message.contains(env!("CARGO_PKG_VERSION")),
            "{}",
            a.message
        );
        assert_eq!(a.question, None, "information, not a question");
        // And it rides the effects engine like every other message.
        let mut s = AppState::default();
        assert_eq!(
            handle_command(&mut s, Command::About),
            Effects::one(Effect::Report(a))
        );
    }

    #[test]
    fn new_clears_the_document_and_the_rest_are_no_ops() {
        let mut s = AppState {
            doc: Doc {
                text: "notes".into(),
                path: Some("n.txt".into()),
                dirty: true,
            },
            ..AppState::default()
        };
        assert_eq!(
            handle_command(&mut s, Command::New),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.doc, Doc::default());
        for c in [Command::Open, Command::Save, Command::Exit] {
            assert_eq!(handle_command(&mut s, c), Effects::none());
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
        assert_eq!(
            save.message,
            "Could not save todo.txt: the folder does not exist."
        );
        let open = describe(&Incident::OpenFailed {
            path: "todo.txt".into(),
            kind: std::io::ErrorKind::NotFound,
        });
        assert_eq!(
            open.message,
            "Could not open todo.txt: the file does not exist."
        );
    }

    #[test]
    fn an_unknown_kind_still_gets_a_message() {
        let e = describe(&Incident::SaveFailed {
            path: "x.txt".into(),
            kind: std::io::ErrorKind::Unsupported,
        });
        assert!(
            e.message.ends_with("the system reported an error."),
            "{}",
            e.message
        );
    }

    #[test]
    fn a_new_document_is_empty_and_replaces_the_old() {
        let mut s = AppState::default();
        handle_load(&mut s, "old".into(), "old.txt".into());
        assert_eq!(
            handle_command(&mut s, Command::New),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.doc.text, "");
        assert!(!s.doc.is_named(), "New forgets the old path");
        assert!(!s.doc.dirty, "an empty new document is not dirty");
        // and a FETCHED body: no path, and dirty.
        assert_eq!(
            handle_replace(&mut s, "body".into()),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.doc.text, "body");
        assert!(!s.doc.is_named());
        assert!(s.doc.dirty);
    }

    #[test]
    fn a_fetch_lifecycle_is_pure_state() {
        let mut s = AppState::default();
        assert!(!s.fetching);
        assert_eq!(
            handle_fetch(&mut s),
            Effects::many([Effect::Repaint, Effect::Fetch(EXAMPLE_URL.to_owned())])
        );
        assert!(s.fetching);
        assert!(title_text(&s).contains("(fetching...)"));

        // The floor ends the fetch, then installs the body through the
        // same door as every other replacement.
        assert_eq!(handle_fetch_done(&mut s), Effects::one(Effect::Repaint));
        assert!(!s.fetching);
        assert_eq!(
            handle_replace(&mut s, "hello".into()),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.doc.text, "hello");
        assert!(s.doc.dirty, "a fetched document is unsaved");
        assert!(!s.doc.is_named());

        let err = describe(&Incident::OpenFailed {
            path: "x".into(),
            kind: std::io::ErrorKind::Other,
        });
        s.fetching = true;
        assert_eq!(
            handle_fetch_failed(&mut s, err.clone()),
            Effects::one(Effect::Report(err))
        );
        assert!(!s.fetching);
    }

    #[test]
    fn fetch_is_a_menu_command_that_returns_the_effect() {
        let mut s = AppState::default();
        // The menu command carries BOTH effects, in order: the repaint
        // that shows the busy state, then the work - said by the handler,
        // not hidden in the floor's Fetch arm.
        assert_eq!(
            handle_command(&mut s, Command::Fetch),
            Effects::many([Effect::Repaint, Effect::Fetch(EXAMPLE_URL.to_owned())])
        );
        assert!(s.fetching, "asking marks it in flight");
    }

    #[test]
    fn a_second_fetch_while_one_is_in_flight_is_ignored() {
        let mut s = AppState::default();
        assert!(matches!(
            handle_command(&mut s, Command::Fetch).as_slice(),
            [Effect::Repaint, Effect::Fetch(_)]
        ));
        assert_eq!(handle_command(&mut s, Command::Fetch), Effects::none());
    }

    // --- unsaved changes -----------------------------------------------

    /// A state with a dirty document, as after a fetch or an edit.
    fn dirty() -> AppState {
        let mut s = AppState::default();
        s.doc.text = "unsaved work".to_owned();
        s.doc.dirty = true;
        s
    }

    #[test]
    fn a_clean_document_proceeds_without_asking() {
        let mut s = AppState::default();
        assert_eq!(discard_verdict(&mut s, Pending::New), Verdict::Proceed);
        assert!(s.pending.is_none(), "nothing put on record");
    }

    #[test]
    fn a_dirty_document_is_a_question_naming_the_document() {
        let mut s = dirty();
        let Verdict::Ask(q) = discard_verdict(&mut s, Pending::New) else {
            panic!("expected a question");
        };
        assert_eq!(q.title, "Unsaved changes");
        assert!(q.message.contains("Untitled"), "{}", q.message);
        assert_eq!(q.severity, Severity::Question);
        assert_eq!(q.question, Some(Question::YesNoCancel));
        assert_eq!(s.pending, Some(Pending::New), "the intent is on record");
    }

    #[test]
    fn cancel_keeps_the_document_and_clears_the_question() {
        let mut s = dirty();
        assert!(matches!(
            discard_verdict(&mut s, Pending::Close),
            Verdict::Ask(_)
        ));
        assert_eq!(
            handle_consent(&mut s, Consent::Cancel),
            ConsentOutcome::Cancelled
        );
        assert!(s.doc.dirty, "the document is untouched");
        assert_eq!(s.doc.text, "unsaved work");
        assert!(s.pending.is_none(), "and the question is over");
    }

    #[test]
    fn proceed_authorises_the_caller() {
        let mut s = dirty();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::DiscardAndProceed),
            ConsentOutcome::Proceed
        );
        assert!(s.pending.is_none());
        // The document is still dirty: the CALLER discards it (New) or
        // destroys the window (Close); the app only said yes.
        assert!(s.doc.dirty);
    }

    #[test]
    fn a_stale_answer_is_ignored() {
        let mut s = dirty();
        assert_eq!(
            handle_consent(&mut s, Consent::DiscardAndProceed),
            ConsentOutcome::Stale,
            "no question was pending"
        );
        assert!(s.doc.dirty, "and nothing was authorised");
    }

    #[test]
    fn a_second_request_while_a_question_is_pending_is_refused() {
        // The reentrancy case: the box is up (pending is set) and a
        // second request arrives through the pumped message loop.
        let mut s = dirty();
        assert!(matches!(
            discard_verdict(&mut s, Pending::Close),
            Verdict::Ask(_)
        ));
        assert_eq!(discard_verdict(&mut s, Pending::New), Verdict::Refused);
        assert_eq!(discard_verdict(&mut s, Pending::Open), Verdict::Refused);
        assert_eq!(s.pending, Some(Pending::Close), "the FIRST question wins");
        // And when it is answered, the way is clear again.
        assert_eq!(
            handle_consent(&mut s, Consent::Cancel),
            ConsentOutcome::Cancelled
        );
        assert_eq!(
            handle_consent(&mut s, Consent::Cancel),
            ConsentOutcome::Stale
        );
        assert!(matches!(
            discard_verdict(&mut s, Pending::New),
            Verdict::Ask(_)
        ));
    }

    #[test]
    fn yes_means_save_then_proceed() {
        let mut s = dirty();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::SaveAndProceed),
            ConsentOutcome::Proceed
        );
        // The app does NOT mark it clean - the floor has not saved yet.
        // Only handle_save_done does that, after the write.
        assert!(s.doc.dirty, "still dirty until the floor reports the save");
    }

    #[test]
    fn the_question_names_a_named_document() {
        let mut s = dirty();
        s.doc.path = Some(std::path::PathBuf::from("C:/notes/todo.txt"));
        let Verdict::Ask(q) = discard_verdict(&mut s, Pending::Open) else {
            panic!()
        };
        assert!(q.message.contains("todo.txt"), "{}", q.message);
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

    // --- Effects: a handler's whole answer, in order --------------------

    /// The empty answer is a value, not a variant: nothing to execute is
    /// an empty list, so `execute` has no `Nothing` arm to forget.
    #[test]
    fn effects_none_is_empty_and_one_holds_its_effect() {
        assert!(Effects::none().is_empty());
        let one = Effects::one(Effect::Repaint);
        assert_eq!(one.as_slice(), &[Effect::Repaint]);
        assert!(!one.is_empty());
    }

    /// Order is part of the answer: `Fetch` must be asked for AFTER the
    /// repaint that shows "fetching...", and the list preserves it.
    #[test]
    fn effects_many_keeps_order_and_push_appends() {
        let mut e = Effects::many([Effect::Repaint, Effect::Fetch("u".into())]);
        assert_eq!(e.as_slice(), &[Effect::Repaint, Effect::Fetch("u".into())]);
        e.push(Effect::Capture(true));
        assert_eq!(e.as_slice().last(), Some(&Effect::Capture(true)));
    }

    /// The floor asks this after a file dialog: "did anything change?"
    /// It must be true only when a Repaint is in the list.
    #[test]
    fn effects_requests_repaint_iff_a_repaint_is_in_it() {
        assert!(Effects::one(Effect::Repaint).requests_repaint());
        assert!(!Effects::none().requests_repaint());
        assert!(!Effects::one(Effect::Capture(true)).requests_repaint());
        let both = Effects::many([Effect::Capture(true), Effect::Repaint]);
        assert!(both.requests_repaint());
    }

    /// A fetch asks for BOTH: the repaint that shows the busy state, and
    /// the work itself. The floor no longer hides an InvalidateRect inside
    /// `execute(Fetch)` - a handler says everything it wants.
    #[test]
    fn a_fetch_is_a_repaint_then_the_work() {
        let mut s = AppState::default();
        assert_eq!(
            handle_fetch(&mut s),
            Effects::many([Effect::Repaint, Effect::Fetch(EXAMPLE_URL.to_owned())])
        );
    }

    // --- pointer, key, char: the input floor's app half -----------------

    /// The other buttons are delivered and are not clicks: nothing
    /// changes, nothing is asked for. (A context menu would go here.)
    #[test]
    fn other_buttons_are_not_clicks() {
        let mut s = AppState::default();
        for button in [MouseButton::Right, MouseButton::Middle] {
            assert_eq!(
                handle_pointer(
                    &mut s,
                    PointerEvent::Down {
                        pos: Point { x: 5.0, y: 5.0 },
                        button,
                        modifiers: Modifiers::NONE,
                    }
                ),
                Effects::none()
            );
        }
        assert_eq!(
            s,
            AppState::default(),
            "no button but Left changes anything"
        );
    }

    // --- the canvas: place, drag, clear ----------------------------------
    //
    // The marker is the demo's one 2D object. It is placed by a press,
    // dragged by a move while the button is down (which needs mouse
    // capture, asked for as an effect), and cleared by a key. The rules
    // are pure: event in, state and effects out.

    fn at(x: f32, y: f32) -> Point {
        Point { x, y }
    }
    fn down_at(p: Point) -> PointerEvent {
        PointerEvent::Down {
            pos: p,
            button: MouseButton::Left,
            modifiers: Modifiers::NONE,
        }
    }
    fn up_at(p: Point) -> PointerEvent {
        PointerEvent::Up {
            pos: p,
            button: MouseButton::Left,
            modifiers: Modifiers::NONE,
        }
    }
    fn move_to(p: Point) -> PointerEvent {
        PointerEvent::Move {
            pos: p,
            modifiers: Modifiers::NONE,
        }
    }

    /// A press on empty canvas places the marker under the pointer AND
    /// takes capture: the user may drag straight from the press, and a
    /// drag that leaves the window must keep receiving moves.
    #[test]
    fn a_press_places_the_marker_and_takes_capture() {
        let mut s = AppState::default();
        assert_eq!(
            handle_pointer(&mut s, down_at(at(10.0, 20.0))),
            Effects::many([Effect::Capture(true), Effect::Repaint])
        );
        assert_eq!(s.last_click, Some(at(10.0, 20.0)));
        assert!(s.dragging);
        assert_eq!(s.clicks, 1);
    }

    /// A press ON the marker does not move it or count a click; it only
    /// takes capture, ready to drag.
    #[test]
    fn a_press_on_the_marker_starts_a_drag_without_moving_it() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(100.0, 100.0)));
        let before = s.clone();
        // Inside the marker's half-width, not at its centre.
        assert_eq!(
            handle_pointer(&mut s, down_at(at(100.0 + MARKER_RADIUS - 1.0, 100.0))),
            Effects::one(Effect::Capture(true))
        );
        assert_eq!(s.last_click, before.last_click);
        assert_eq!(s.clicks, before.clicks);
        assert!(s.dragging);
    }

    /// The hit test is the marker's square: inside is a drag, exactly on
    /// the edge is a drag (<=), outside by any amount places a new one.
    #[test]
    fn the_hit_test_is_the_markers_square() {
        let r = MARKER_RADIUS;
        for (dx, dy, hits) in [
            (r, 0.0, true),
            (0.0, -r, true),
            (r + 0.5, 0.0, false),
            (0.0, -r - 0.5, false),
            (r * 0.7, r * 0.7, true),
        ] {
            // Place a marker at (100, 100), release, press at the offset.
            let mut s = AppState::default();
            let c = at(100.0, 100.0);
            handle_pointer(&mut s, down_at(c));
            handle_pointer(&mut s, up_at(c));
            handle_pointer(&mut s, down_at(at(100.0 + dx, 100.0 + dy)));
            // A hit drags (marker unmoved); a miss places (marker moved).
            assert_eq!(s.last_click == Some(c), hits, "offset ({dx}, {dy})");
        }
    }
    /// A move while dragging carries the marker to the pointer, and asks
    /// for a repaint each time - the window is a pure function of state.
    #[test]
    fn a_move_while_dragging_carries_the_marker() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        assert_eq!(
            handle_pointer(&mut s, move_to(at(50.0, 60.0))),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.last_click, Some(at(50.0, 60.0)));
    }

    /// A move with no button down is nothing: the marker stays, nothing
    /// is asked for. This is what makes "drag" mean "button down".
    #[test]
    fn a_move_with_no_drag_changes_nothing() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        handle_pointer(&mut s, up_at(at(10.0, 20.0)));
        let before = s.clone();
        assert_eq!(
            handle_pointer(&mut s, move_to(at(99.0, 99.0))),
            Effects::none()
        );
        assert_eq!(s, before);
    }

    /// The release ends the drag and gives capture back. The marker
    /// stays where the last move left it.
    #[test]
    fn the_release_ends_the_drag_and_releases_capture() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        handle_pointer(&mut s, move_to(at(50.0, 60.0)));
        assert_eq!(
            handle_pointer(&mut s, up_at(at(50.0, 60.0))),
            Effects::one(Effect::Capture(false))
        );
        assert!(!s.dragging);
        assert_eq!(s.last_click, Some(at(50.0, 60.0)));
    }

    /// A release when nothing is being dragged is nothing - capture is
    /// not the app's to give back if it never took it.
    #[test]
    fn a_release_with_no_drag_is_nothing() {
        let mut s = AppState::default();
        assert_eq!(handle_pointer(&mut s, up_at(at(1.0, 1.0))), Effects::none());
        assert!(!s.dragging);
    }

    /// The system took capture back mid-drag (the user clicked another
    /// window). The drag ends - but capture is already gone, so there is
    /// nothing to release. The marker stays where it was last drawn.
    #[test]
    fn capture_lost_ends_the_drag_without_releasing() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        handle_pointer(&mut s, move_to(at(50.0, 60.0)));
        assert_eq!(
            handle_pointer(&mut s, PointerEvent::CaptureLost),
            Effects::none()
        );
        assert!(!s.dragging);
        assert_eq!(s.last_click, Some(at(50.0, 60.0)));
        // And the move that would have been the drag's next step is now
        // nothing, because the drag is over.
        assert_eq!(
            handle_pointer(&mut s, move_to(at(80.0, 90.0))),
            Effects::none()
        );
    }

    /// CaptureLost when not dragging is noise, and is nothing.
    #[test]
    fn capture_lost_with_no_drag_is_nothing() {
        let mut s = AppState::default();
        assert_eq!(
            handle_pointer(&mut s, PointerEvent::CaptureLost),
            Effects::none()
        );
    }

    /// The wheel moves the marker to the pointer: the 2D canvas's
    /// "scroll to where I am". The position is the client position - the
    /// floor's [PAIN] #55 - and the delta is not interpreted (one notch
    /// or three, the marker goes to the pointer).
    #[test]
    fn the_wheel_moves_the_marker_to_the_pointer() {
        let mut s = AppState::default();
        assert_eq!(
            handle_pointer(
                &mut s,
                PointerEvent::Wheel {
                    pos: at(200.0, 150.0),
                    delta: 120,
                    modifiers: Modifiers::NONE,
                }
            ),
            Effects::one(Effect::Repaint)
        );
        assert_eq!(s.last_click, Some(at(200.0, 150.0)));
    }
    fn key_press(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            modifiers: Modifiers::NONE,
            repeat: false,
        }
    }

    /// Delete (or Backspace) clears the marker: no capture to give back
    /// when nothing is being dragged, just the repaint.
    #[test]
    fn delete_clears_the_marker() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        handle_pointer(&mut s, up_at(at(10.0, 20.0)));
        for key in [Key::Delete, Key::Backspace] {
            handle_pointer(&mut s, down_at(at(10.0, 20.0)));
            handle_pointer(&mut s, up_at(at(10.0, 20.0)));
            assert_eq!(
                handle_key(&mut s, key_press(key)),
                Effects::one(Effect::Repaint),
                "{key:?}"
            );
            assert_eq!(s.last_click, None, "{key:?}");
            assert!(!s.dragging);
        }
    }

    /// Delete in the middle of a drag clears AND releases: the drag is
    /// over, and capture must go back with it.
    #[test]
    fn delete_during_a_drag_clears_and_releases_capture() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        assert_eq!(
            handle_key(&mut s, key_press(Key::Delete)),
            Effects::many([Effect::Capture(false), Effect::Repaint])
        );
        assert_eq!(s.last_click, None);
        assert!(!s.dragging);
    }

    /// Escape cancels a drag: capture goes back, the marker stays where
    /// it was last drawn, and no repaint is needed (nothing moved).
    #[test]
    fn escape_cancels_a_drag_and_keeps_the_marker() {
        let mut s = AppState::default();
        handle_pointer(&mut s, down_at(at(10.0, 20.0)));
        handle_pointer(&mut s, move_to(at(50.0, 60.0)));
        assert_eq!(
            handle_key(&mut s, key_press(Key::Escape)),
            Effects::one(Effect::Capture(false))
        );
        assert!(!s.dragging);
        assert_eq!(s.last_click, Some(at(50.0, 60.0)));
    }

    /// Escape with nothing in progress is nothing.
    #[test]
    fn escape_with_no_drag_is_nothing() {
        let mut s = AppState::default();
        assert_eq!(handle_key(&mut s, key_press(Key::Escape)), Effects::none());
    }

    /// Every OTHER key is still unbound - and the complete list is
    /// iterated, so a Key added later fails here until it is decided.
    #[test]
    fn no_other_key_is_bound() {
        let mut s = AppState::default();
        let keys = [
            Key::Enter,
            Key::Tab,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Home,
            Key::End,
            Key::Space,
            Key::Other(0xFF),
        ];
        for key in keys {
            assert_eq!(
                handle_key(&mut s, key_press(key)),
                Effects::none(),
                "{key:?}"
            );
        }
        assert_eq!(s, AppState::default());
    }
    /// A typed character: the starter has no text input. Derived apps
    /// start here.
    #[test]
    fn no_char_is_consumed_in_the_starter() {
        let mut s = AppState::default();
        assert_eq!(handle_char(&mut s, 'a'), Effects::none());
        assert_eq!(handle_char(&mut s, '\u{1F600}'), Effects::none());
        assert_eq!(s, AppState::default());
    }

    // --- file filters: the app's, as data -------------------------------

    /// The starter is a text editor: it offers text files, then
    /// everything, and a bare name on Save gets `.txt`. An app that
    /// edits something else changes THESE, and the dialog follows.
    #[test]
    fn the_starter_filters_text_and_everything() {
        assert_eq!(
            FILE_FILTERS,
            &[
                FileFilter {
                    label: "Text files",
                    pattern: "*.txt",
                },
                FileFilter {
                    label: "All files",
                    pattern: "*.*",
                },
            ]
        );
        assert_eq!(DEFAULT_EXT, "txt");
    }

    /// The dialog builds its buffer by walking pairs; a filter with an
    /// embedded NUL would end the string early and silently truncate
    /// every filter after it. Caught here, where it is a unit test,
    /// not at the dialog, where it is a mystery.
    #[test]
    fn no_filter_contains_a_nul() {
        for f in FILE_FILTERS {
            assert!(!f.label.contains('\0'), "{f:?}");
            assert!(!f.pattern.contains('\0'), "{f:?}");
        }
        assert!(!DEFAULT_EXT.contains('\0'));
    }
}
