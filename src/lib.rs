// src/lib.rs
//
// Two modules, one rule between them: `app` is safe Rust and cannot name a
// Win32 type; `win` is the only code that can, and it executes the effects
// that `app` returns.

pub mod app;
pub mod win;

pub use windows::core::Result;
