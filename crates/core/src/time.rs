use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch, as a signed 64-bit value.
///
/// Stored and exchanged as `i64` everywhere (models, binary format) so that
/// timestamps are comparable, compact and free of timezone concerns.
pub type TimestampMs = i64;

/// Returns the current wall-clock time in milliseconds since the epoch.
///
/// Values before the epoch (clock skew) are clamped to 0 rather than
/// producing negative timestamps.
#[must_use]
pub fn now_ms() -> TimestampMs {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => TimestampMs::try_from(d.as_millis()).unwrap_or(TimestampMs::MAX),
        Err(_) => 0,
    }
}
