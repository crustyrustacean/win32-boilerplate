// src/win/wrappers.rs
//
// The wrapper layer: owning types that uphold an invariant the floor doesn't.
// The test of each: could safe code above it, used however naively, leak or
// cause undefined behavior?

use windows::core::Result;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH};

/// A solid brush that deletes itself.
///
/// [PAIN] #7: GDI objects come from a finite process budget and leak unless
/// DeleteObject is called.
pub struct AutoBrush(HBRUSH);

impl AutoBrush {
    pub fn solid(color: COLORREF) -> Result<Self> {
        // SAFETY: plain Win32 call.
        let brush = unsafe { CreateSolidBrush(color) };
        // It returns NULL on failure rather than an error code.
        if brush.0.is_null() {
            return Err(windows::core::Error::empty());
        }
        Ok(Self(brush))
    }

    /// For GDI functions that take an `HBRUSH` by value.
    pub fn handle(&self) -> HBRUSH {
        self.0
    }
}

impl Drop for AutoBrush {
    fn drop(&mut self) {
        // A failed delete during drop has no good response.
        // SAFETY: `self.0` is a brush created in `solid`.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}
