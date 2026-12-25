//! Native C-ABI entry surface for the Flutter shell (`apps/flutter`).
//!
//! This crate embeds the untouched Inkfinity engine by wrapping
//! [`ink_wasm::demo::Demo`] — the same demo session the web shell drives —
//! behind a process-global, mutex-guarded session and a flat `ink_flutter_*`
//! export set that mirrors the web shell's `ink_demo_*` signatures exactly.
//! The shell (Dart `dart:ffi`) never implements engine semantics: scalars go
//! in, engine-allocated flat buffers come back out as pointers, and every
//! frame/sample/export buffer is read from the returned address.
//!
//! Two exports have no `ink_demo_*` twin because the browser shell never
//! needed them: [`ink_flutter_page_load`] (open a saved `.inkp` page from
//! disk) and [`ink_flutter_page_title`] (label the page manager). Both are
//! the only entry points that touch a caller-provided pointer, and only ever
//! read a length-bounded slice whose lifetime is the call.
//!
//! Native targets need no host clock or entropy import: `ink-wasm` gates the
//! wasm32 `getrandom`/`ink_host_now_ms` glue behind `cfg(wasm32)`, and
//! [`Demo`]'s `ensure_host_clock` is a no-op off-wasm (reads `SystemTime`).

use std::sync::{Mutex, MutexGuard};

use ink_wasm::demo::{Demo, MAX_STROKE_SAMPLES};

/// One session per process; every export serializes through this lock. The
/// Flutter shell calls everything on the platform thread, matching the web
/// shell's single-threaded model, but the mutex keeps the contract honest if
/// a background isolate ever reaches the same symbols.
static SESSION: Mutex<Option<Demo>> = Mutex::new(None);

/// Acquires the session lock, recovering the guard if a previous call
/// panicked while holding it (a panic can't corrupt `Demo`, and losing the
/// session would be worse than replaying on it).
fn lock_session() -> MutexGuard<'static, Option<Demo>> {
    SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `f` against the live session, or returns `fallback` before
/// [`ink_flutter_init`] / [`ink_flutter_init_blank`] has run.
fn with_demo<R>(fallback: R, f: impl FnOnce(&mut Demo) -> R) -> R {
    match lock_session().as_mut() {
        Some(demo) => f(demo),
        None => fallback,
    }
}

/// C-ABI entry points for the Flutter shell.
///
/// `#[unsafe(no_mangle)]` is an unsafe attribute in Rust 2024 even where the
/// body is safe, so the module carries its own allow; the two genuinely
/// unsafe reads ([`ink_flutter_page_load`], [`ink_flutter_page_title`]) are
/// the crate's audited pointer-in exceptions, mirroring the wasm crate's
/// audited host-import island.
#[allow(unsafe_code)]
pub mod ffi {
    use super::{Demo, MAX_STROKE_SAMPLES, SESSION, with_demo};
    use ink_geometry::{Rect, Vec2};

    /// Creates (or resets) the session for a `surface_w`×`surface_h` pixel
    /// surface with the engine showcase page. Call once before anything else.
    /// Returns `1`.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_init(surface_w: f64, surface_h: f64) -> u32 {
        *SESSION.lock().unwrap_or_else(|p| p.into_inner()) = Some(Demo::new(surface_w, surface_h));
        1
    }

    /// Creates (or resets) the session with one blank page (the "New
    /// Notebook" / open flow). Returns `1`.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_init_blank(surface_w: f64, surface_h: f64) -> u32 {
        *SESSION.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(Demo::new_blank(surface_w, surface_h));
        1
    }

    /// Resizes the render surface in pixels (orientation / window changes).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_resize(surface_w: f64, surface_h: f64) {
        with_demo((), |demo| demo.resize(surface_w, surface_h));
    }

    /// Pointer to the packed frame buffer (`[vertex_count][triangle_count]`
    /// header + six `f32` per vertex: `x, y, r, g, b, a`). `0` when the
    /// session is missing; stays valid until the next frame-rebuilding call.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_frame() -> usize {
        with_demo(0, |demo| demo.frame_ptr())
    }

    /// Pointer to the stroke sample staging buffer (`x, y, pressure` `f64`
    /// triplets; capacity [`ink_flutter_samples_capacity`]).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_samples_ptr() -> usize {
        with_demo(0, |demo| demo.samples_ptr())
    }

    /// Sample capacity of the staging buffer.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_samples_capacity() -> u32 {
        u32::try_from(MAX_STROKE_SAMPLES).unwrap_or(u32::MAX)
    }

    /// Submits `count` staged samples as one stroke. Returns `1` when a new
    /// object was created.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_stroke_submit(count: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.submit_stroke(count as usize)))
    }

    /// Submits `count` staged samples as one eraser sweep. Returns `1` when
    /// at least one object was erased.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_erase_submit(count: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.erase(count as usize)))
    }

    /// Pans the camera by a screen-space delta.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_pan(dx: f64, dy: f64) {
        with_demo((), |demo| demo.pan(dx, dy));
    }

    /// Zooms keeping the world point under the screen anchor fixed.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_zoom(factor: f64, anchor_x: f64, anchor_y: f64) {
        with_demo((), |demo| demo.zoom_at(factor, anchor_x, anchor_y));
    }

    /// Ends the current continuous gesture run.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_gesture_end() {
        with_demo((), |demo| demo.gesture_end());
    }

    /// Resets the camera to the default view.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_reset_view() {
        with_demo((), |demo| demo.reset_view());
    }

    /// Undoes the most recent transaction. Returns `1` when something changed.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_undo() -> u32 {
        with_demo(0, |demo| u32::from(demo.undo()))
    }

    /// Redoes the most recently undone transaction. Returns `1` on change.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_redo() -> u32 {
        with_demo(0, |demo| u32::from(demo.redo()))
    }

    /// `1` when anything is undoable.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_can_undo() -> u32 {
        with_demo(0, |demo| u32::from(demo.can_undo()))
    }

    /// `1` when anything is redoable.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_can_redo() -> u32 {
        with_demo(0, |demo| u32::from(demo.can_redo()))
    }

    /// Number of objects on the active page.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_object_count() -> u32 {
        with_demo(0, |demo| demo.object_count())
    }

    /// Current zoom (pixels per world unit).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_zoom_level() -> f64 {
        with_demo(1.0, |demo| demo.zoom_level())
    }

    /// Pointer to the packed active-page `.inkp` export
    /// (`[byte_len u32][bytes…]`). `0` on failure.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_export_ptr() -> usize {
        with_demo(0, |demo| demo.export())
    }

    /// Sets the pointer-drawn stroke color (`0..=255` per channel, clamped)
    /// and width in world units (clamped to `0.25..=64`).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_set_pen(r: u32, g: u32, b: u32, a: u32, width: f64) {
        with_demo((), |demo| demo.set_pen(r, g, b, a, width));
    }

    /// Sets the eraser radius in surface pixels (clamped to `1..=512`).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_set_eraser(radius_px: f64) {
        with_demo((), |demo| demo.set_eraser(radius_px));
    }

    /// Sets the current pen's character: `cap` 0 butt / 1 round / 2 square,
    /// dash `on`/`off` world units (0 disables), smoothing window (`0` =
    /// default) and Catmull-Rom tension.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub extern "C" fn ink_flutter_set_pen_style(
        cap: u32,
        dash_on: f64,
        dash_off: f64,
        smooth: u32,
        tension: f64,
    ) {
        with_demo((), |demo| {
            demo.set_pen_style(cap, dash_on, dash_off, smooth, tension);
        });
    }

    /// Sets the paint character of bucket fills: 0 solid, 1 diagonal
    /// gradient, 2 soft radial wash.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_set_fill_variant(variant: u32) {
        with_demo((), |demo| demo.set_fill_variant(variant));
    }

    /// Fills the closed shape under the surface point (`x`, `y`). Returns `1`
    /// when a fill was inserted.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_fill(x: f64, y: f64) -> u32 {
        with_demo(0, |demo| u32::from(demo.fill_at(Vec2::new(x, y))))
    }

    /// Camera zoom of the active page (pixels per world unit).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_camera_zoom() -> f64 {
        with_demo(1.0, |demo| demo.camera().0)
    }

    /// Camera center x of the active page (world units).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_camera_x() -> f64 {
        with_demo(0.0, |demo| demo.camera().1)
    }

    /// Camera center y of the active page (world units).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_camera_y() -> f64 {
        with_demo(0.0, |demo| demo.camera().2)
    }

    /// Number of pages (always at least one).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_page_count() -> u32 {
        with_demo(0, |demo| demo.page_count())
    }

    /// Index of the page shown on the canvas.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_active_page() -> u32 {
        with_demo(0, |demo| demo.active_page())
    }

    /// Appends a blank page and shows it. Returns the new page count.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_page_add() -> u32 {
        with_demo(0, |demo| demo.add_page())
    }

    /// Shows the page at `index`. Returns `1` when the active page changed.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_page_select(index: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.select_page(index as usize)))
    }

    /// Removes the page at `index`. Returns the new count, or `0` when
    /// nothing changed (the last page is never removed).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_page_remove(index: u32) -> u32 {
        with_demo(0, |demo| demo.remove_page(index as usize))
    }

    /// Decodes `bytes` (`ptr`/`len`, a complete `.inkp` page file) and
    /// appends it as a new active page. Returns the new page count (`>= 1`)
    /// on success, or `0` when the buffer is null, the session is missing,
    /// or the bytes are rejected — a rejected load leaves the session
    /// untouched.
    #[unsafe(no_mangle)]
    #[allow(clippy::not_unsafe_ptr_arg_deref)] // Validates `ptr`/`len` itself.
    pub extern "C" fn ink_flutter_page_load(ptr: *const u8, len: usize) -> u32 {
        if ptr.is_null() {
            return 0;
        }
        // SAFETY: the shell promises `ptr` addresses `len` readable bytes of
        // a page buffer that stays alive for the duration of this call.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        with_demo(0, |demo| demo.load_page_bytes(bytes).unwrap_or_default())
    }

    /// Copies the UTF-8 title of page `index` into `buf` (at most `cap`
    /// bytes, not NUL-terminated) and returns the title's full byte length,
    /// which may exceed `cap` to signal the shell should retry with a larger
    /// buffer. Returns `0` for an out-of-range index. `buf` may be null to
    /// probe the length without writing.
    #[unsafe(no_mangle)]
    #[allow(clippy::not_unsafe_ptr_arg_deref)] // Null-checked before any write.
    pub extern "C" fn ink_flutter_page_title(index: u32, buf: *mut u8, cap: u32) -> u32 {
        with_demo(0, |demo| {
            let Some(title) = demo.page_title(index as usize) else {
                return 0;
            };
            let src = title.as_bytes();
            let full = u32::try_from(src.len()).unwrap_or(u32::MAX);
            if !buf.is_null() {
                let take = (cap as usize).min(src.len());
                // SAFETY: `buf` points to at least `cap` writable bytes and
                // `take <= cap`; `src` is borrowed from the locked demo.
                unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), buf, take) };
            }
            full
        })
    }

    /// Plans page `index` as a `width`×`height` thumbnail and returns the
    /// pointer to its packed frame (same layout as [`ink_flutter_frame`]).
    /// `0` on invalid index or size.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_thumb(index: u32, width: f64, height: f64) -> usize {
        with_demo(0, |demo| demo.thumb(index as usize, width, height))
    }

    /// Plans page `index` fitted to its content into a `width`×`height`
    /// buffer and returns its packed-frame pointer. `0` on invalid input.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_thumb_fit(index: u32, width: f64, height: f64) -> usize {
        with_demo(0, |demo| demo.thumb_fit(index as usize, width, height))
    }

    /// Plans page `index` fitted to an explicit world frame (`x, y, w, h`)
    /// into a `width`×`height` buffer; degenerate frames fall back to the
    /// page's content bounds. `0` on invalid index or size.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub extern "C" fn ink_flutter_thumb_fit_rect(
        index: u32,
        width: f64,
        height: f64,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    ) -> usize {
        with_demo(0, |demo| {
            let rect = (x.is_finite()
                && y.is_finite()
                && w.is_finite()
                && h.is_finite()
                && w > 0.0
                && h > 0.0)
                .then_some(Rect::new(x, y, w, h));
            demo.thumb_fit_rect(index as usize, width, height, rect)
        })
    }

    /// Pointer to four `f64` values (`x, y, w, h`): the world-space content
    /// bounds of page `index`, or four zeros for an empty page.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_page_bounds(index: u32) -> usize {
        with_demo(0, |demo| demo.content_bounds(index as usize))
    }

    /// Encodes every page as one vector PDF into the export buffer and
    /// returns its pointer (`[byte_len u32][bytes…]`). `0` on failure.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_export_pdf() -> usize {
        with_demo(0, |demo| demo.export_pdf())
    }

    /// Number of drawing layers on the shown page (always at least one).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_count() -> u32 {
        with_demo(0, |demo| demo.layer_count())
    }

    /// Index of the layer receiving new ink (0-based).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_active() -> u32 {
        with_demo(0, |demo| demo.active_layer())
    }

    /// Whether layer `index` shows its ink: `1` shown, `0` hidden.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_visible(index: u32) -> u32 {
        with_demo(1, |demo| u32::from(demo.layer_visible(index as usize)))
    }

    /// Pushes a new visible layer on top and makes it active. Returns the
    /// new layer count.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_add() -> u32 {
        with_demo(0, |demo| demo.add_layer())
    }

    /// Makes layer `index` active (and shows it). `1` when the index is known.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_select(index: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.select_layer(index as usize)))
    }

    /// Shows or hides layer `index` (`visible` non-zero = shown). `0` when
    /// the index is unknown or the last visible layer would hide.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_set_visible(index: u32, visible: u32) -> u32 {
        with_demo(0, |demo| {
            u32::from(demo.set_layer_visible(index as usize, visible != 0))
        })
    }

    /// Shifts layer `index` by `delta` positions (`+1` up, `-1` down). `0`
    /// when the move would leave the stack.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_move(index: u32, delta: i32) -> u32 {
        with_demo(0, |demo| u32::from(demo.move_layer(index as usize, delta)))
    }

    /// Deletes layer `index` and its ink. Returns the new layer count, or
    /// `0` when the last layer would be removed or the index is unknown.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_flutter_layer_remove(index: u32) -> u32 {
        with_demo(0, |demo| demo.remove_layer(index as usize))
    }
}

pub use ffi::*;
