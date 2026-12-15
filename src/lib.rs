// src/lib.rs
//
// The map. Three sub-systems, one dependency direction:
//
//   bin/main.rs ──► windowing ──► app
//        └─────────► rendering ──┘   (rendering reads app's state via Frame)
//
//   app            what the program is. Plain Rust, `#![forbid(unsafe_code)]`,
//                  unit-tested with no window. State + rules + Effects.
//   win            the windowing floor. Raw Win32, `unsafe`, C rules. Owns
//                  the message pump and the WndProc. Its whole public API
//                  is one function: `run`.
//   win::d2d       the rendering floor. Direct2D draws, DirectWrite shapes.
//                  One type, `D2dRenderer`; its retained text layout is the
//                  hook for caret, selection, and scrolling.
//   win::theme     the theme probes. Reads the user's settings as plain
//                  data (`ThemeChoice`); the app's palettes and
//                  `theme_for` decide what they mean.
//   win::menu      the menu bar. Builds it and the accelerator table from
//                  the app's `MENUS` data, so labels, ids and shortcuts
//                  cannot drift.
//   win::dialog    the Open / Save file dialogs, returning a path as data
//   win::file      the only code that touches the disk (read, write)
//   win::message   the message box: shows an AppError the app has worded
//   win::bridge    the worker bridge: a thread, and its result posted back
//                  as a message. Anything slow goes through it.
//   win::http      a blocking GET over WinHTTP, meant for the bridge
//   win::instance  one app, one window: the named mutex, and a second
//                  launch handing its path to the first
//
// The rule that shapes everything: **the app decides, the floor acts.**
// Handlers in `app` take `&mut AppState` and return an `Effect` — an
// intention (`Repaint`, `Nothing`). Only `win` executes effects as Win32
// calls. A reference into the state never crosses a call that could
// re-enter the WndProc ([PAIN] #3): owned data (`Frame`) crosses instead.
// The window shows ONLY what is in `Frame`: a new piece of state needs a
// Frame field and a draw call, or the user never sees it.
//
// Read in this order: `bin/main.rs`, `app`, `win` (the pump), `win::airlock`
// (the boundary), `win::paint` (the pipeline), `win::d2d` (the pixels).
// [PAIN] markers in the source sit at the line each pain bit; the catalog
// lives in the README.

pub mod app;
pub mod win;

/// Every fallible call in this crate returns this.
pub use windows::core::Result;
