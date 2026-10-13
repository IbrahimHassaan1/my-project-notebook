//! Frame-timing helper.
//!
//! `std::time::Instant` panics on `wasm32-unknown-unknown`. The stats clock
//! measures planning durations for observability only, so on wasm32 the
//! stamps are inert and every duration reads zero.

use std::time::Duration;

/// A measurement point produced by [`stamp`].
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Stamp = std::time::Instant;

/// Inert stamp: `wasm32-unknown-unknown` has no clock in `std`.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub(crate) struct Stamp;

/// Takes a measurement point.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stamp() -> Stamp {
    std::time::Instant::now()
}

/// Takes a measurement point (inert on wasm32).
#[cfg(target_arch = "wasm32")]
pub(crate) fn stamp() -> Stamp {
    Stamp
}

/// Time since `start` (always zero on wasm32).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn since(start: Stamp) -> Duration {
    start.elapsed()
}

/// Time since `start` (always zero on wasm32).
#[cfg(target_arch = "wasm32")]
pub(crate) fn since(_start: Stamp) -> Duration {
    Duration::ZERO
}
