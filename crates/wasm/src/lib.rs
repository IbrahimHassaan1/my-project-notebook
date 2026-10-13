//! WebAssembly entry points for the Inkfinity core.
//!
//! The crate exposes a C-ABI surface for the web shell and deliberately avoids
//! `wasm-bindgen`, so the module can be instantiated like any other `.wasm`
//! library. [`demo`] carries the document and rendering entry points the
//! tablet shell (`apps/web`) drives — page, tools, history and frame planning
//! over flat buffers; this module adds the one piece of platform glue the
//! core needs to compile and run on `wasm32-unknown-unknown`: entropy for
//! UUID generation.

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
