// src/bin/main.rs
//
// The entry point: make the state, hand it to the window, pump until the app
// quits. Returning `Result` prints a setup error and sets a nonzero exit code.

// A GUI app, not a console app: no terminal beside the window. Release only,
// so errors from `cargo run` still print.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> win32_boilerplate::Result<()> {
    // A path on the command line is a file to open ("Open with", a
    // shortcut). Everything after the program's name, if anything.
    let launch = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    win32_boilerplate::win::run("win32-boilerplate", 800, 500, Default::default(), launch)
}
