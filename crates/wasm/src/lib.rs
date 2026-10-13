//! WebAssembly entry points for the Inkfinity core.
//!
//! The crate exposes a C-ABI surface for the web shell and deliberately avoids
//! `wasm-bindgen`, so the module can be instantiated like any other `.wasm`
//! library. [`demo`] carries the document and rendering entry points the
//! tablet shell (`apps/web`) drives — page, tools, history and frame planning
//! over flat buffers; this module adds the platform glue the core needs to
//! compile and run on `wasm32-unknown-unknown`: entropy for UUID generation
//! and a wall clock (`std` has none on that target). Hosts must supply the
//! `ink_host_entropy_fill` and `ink_host_now_ms` imports when instantiating
//! the module; instantiation fails if either is missing.

pub mod demo;

/// Entropy source for `wasm32-unknown-unknown`, wired through `getrandom`'s
/// custom backend (selected for this target in `.cargo/config.toml`).
///
/// The host shell must supply the `ink_host_entropy_fill` import when
/// instantiating the module: it fills `dest[..len]` with cryptographically
/// random bytes and returns `0` on success or a non-zero error code otherwise.
/// Instantiation fails if the import is missing.
#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
#[allow(unsafe_code)] // The workspace's single audited unsafe island (C-ABI glue).
mod entropy {
    // Host-provided entropy import, filled in by the embedding shell (C ABI).
    unsafe extern "C" {
        fn ink_host_entropy_fill(dest: *mut u8, len: usize) -> i32;
    }

    /// The symbol `getrandom`'s custom backend resolves at link time.
    ///
    /// # Safety
    ///
    /// Matches `getrandom`'s contract: `dest` points to `len` writable bytes
    /// and every one of them is initialized when `Ok(())` is returned.
    #[unsafe(no_mangle)]
    unsafe extern "Rust" fn __getrandom_v03_custom(
        dest: *mut u8,
        len: usize,
    ) -> Result<(), getrandom::Error> {
        // SAFETY: `getrandom` invokes this with a pointer/length pair derived
        // from its own `&mut [MaybeUninit<u8>]`; the host contract requires it
        // to fill `dest[..len]` before returning 0.
        let code = unsafe { ink_host_entropy_fill(dest, len) };
        if code == 0 {
            Ok(())
        } else {
            // Only the low 16 bits fit `Error::new_custom`, per its `u16` arg.
            Err(getrandom::Error::new_custom(code as u16))
        }
    }
}

/// Wall clock for `wasm32-unknown-unknown` (`std` has none on this target).
///
/// The host shell must supply the `ink_host_now_ms` import when
/// instantiating the module: it returns the current wall-clock time in
/// milliseconds since the Unix epoch as an `f64` (the web shell answers
/// with `Date.now()`). Instantiation fails if the import is missing.
/// [`demo`] installs it into the core before the first page is created.
#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
#[allow(unsafe_code)] // Audited C-ABI glue, same island as the entropy import.
pub(crate) mod clock {
    // Host-provided wall clock (C ABI): epoch milliseconds as `f64`.
    unsafe extern "C" {
        fn ink_host_now_ms() -> f64;
    }

    /// Epoch milliseconds per the host clock; non-finite, negative or
    /// out-of-range reads become 0 (mirrors the before-epoch clamp).
    pub(crate) fn host_now_ms() -> i64 {
        // SAFETY: pure clock read; the host contract returns finite epoch
        // milliseconds as `f64` (the web shell answers with `Date.now()`).
        // The guarded cast is a well-defined saturating float-to-int cast;
        // any epoch stamp is far inside `i64`.
        let ms = unsafe { ink_host_now_ms() };
        if ms.is_finite() && ms > 0.0 {
            ms as i64
        } else {
            0
        }
    }
}
