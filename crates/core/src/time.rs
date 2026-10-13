use std::sync::OnceLock;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch, as a signed 64-bit value.
///
/// Stored and exchanged as `i64` everywhere (models, binary format) so that
/// timestamps are comparable, compact and free of timezone concerns.
pub type TimestampMs = i64;

/// Host clock override, installed by embedding shells on targets whose
/// standard library has no clock (`wasm32-unknown-unknown`). See
/// [`set_host_clock`].
static HOST_CLOCK: OnceLock<fn() -> TimestampMs> = OnceLock::new();

/// Installs the host clock that [`now_ms`] reads instead of `SystemTime`.
///
/// Only the first installation wins; later calls are ignored. The wasm
/// entry crate installs one before the first page is created, because
/// `wasm32-unknown-unknown` has no clock in `std`.
pub fn set_host_clock(clock: fn() -> TimestampMs) {
    let _ = HOST_CLOCK.set(clock);
}

/// Returns the current wall-clock time in milliseconds since the epoch.
///
/// A host clock installed with [`set_host_clock`] takes precedence. Without
/// one, native targets read `SystemTime` and `wasm32` targets read 0.
/// Values before the epoch (clock skew) are clamped to 0 rather than
/// producing negative timestamps.
#[must_use]
pub fn now_ms() -> TimestampMs {
    if let Some(clock) = HOST_CLOCK.get() {
        return clock().max(0);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => TimestampMs::try_from(d.as_millis()).unwrap_or(TimestampMs::MAX),
            Err(_) => 0,
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        0
    }
}
