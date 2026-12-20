//! The harness's plumbing. One `App` per scenario; everything else is
//! a free function. The rules are in `AGENTS.md`, "Harness, in one
//! screen".
#![allow(unsafe_code)]
// TEMPORARY, during the port: the scenarios land one commit each, and
// until the last one does, the plumbing they will call is "never used".
// This line comes off in the commit that lands the last scenario, so the
// tree ends lint-strict; until then it is what keeps every intermediate
// commit gate-clean.
#![allow(dead_code)]

pub mod app;
pub mod theme;
pub mod win;

pub use app::{App, Failure, Result, Scratch, fail, id_of, run, secs, wait_for};

#[macro_use]
mod macros;
