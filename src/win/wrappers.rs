// src/win/wrappers.rs
//
// The wrapper layer: small owning types that uphold an invariant the floor
// violates. The test for each one: can safe code above it, used however
// naively, cause a leak or undefined behavior? If not, the wrapper is sound.

use windows::core::Result;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH};

/// A solid brush that deletes itself.
///
/// [PAIN] #7: GDI objects are allocated in a finite per-process budget and
/// leak unless you call DeleteObject. `Drop` makes forgetting impossible.
pub struct AutoBrush(HBRUSH);

impl AutoBrush {
    pub fn solid(color: COLORREF) -> Result<Self> {
        // SAFETY: plain Win32 call; `color` is a plain value.
        let brush = unsafe { CreateSolidBrush(color) };
        // It returns NULL on failure rather than an error code.
        if brush.0.is_null() {
            return Err(windows::core::Error::empty());
        }
        Ok(Self(brush))
    }

    /// For passing to the GDI functions that take an `HBRUSH` by value.
    pub fn handle(&self) -> HBRUSH {
        self.0
    }
}

impl Drop for AutoBrush {
    fn drop(&mut self) {
        // A failed delete during drop has no good response, and panicking
        // in drop is worse than ignoring it.
        // SAFETY: `self.0` is a live brush created in `solid`.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}
