//! The harness's plumbing. One `App` per scenario; everything else is
//! a free function. The rules are in `AGENTS.md`, "Harness, in one
//! screen".
#![allow(unsafe_code)]

pub mod app;
pub mod theme;
pub mod win;

pub use app::{App, Failure, Result, Scratch, fail, id_of, run, secs, wait_for};

#[macro_use]
mod macros;
