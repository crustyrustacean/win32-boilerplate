// src/bin/main.rs
//
// The binary entry point, and nothing more: make the state, hand it to the
// window, pump until the app quits. Everything else lives in the library.
//
// Returning `Result` from `main` makes a setup error print via `Debug` and
// set a nonzero exit code.

// A GUI app, not a console app: no terminal window beside it. Release only,
// so error output still has somewhere to go during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> win32_boilerplate::Result<()> {
    win32_boilerplate::win::run("win32-boilerplate", 800, 500, Default::default())
}
