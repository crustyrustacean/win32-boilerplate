// src/bin/main.rs
//
// The entry point: make the state, hand it to the window, pump until the app
// quits. Returning `Result` prints a setup error and sets a nonzero exit code.

// A GUI app, not a console app: no terminal beside the window. Release only,
// so errors from `cargo run` still print.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> win32_boilerplate::Result<()> {
    win32_boilerplate::win::run("win32-boilerplate", 800, 500, Default::default())
}
