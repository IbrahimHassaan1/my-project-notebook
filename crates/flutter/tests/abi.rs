//! ABI-level tests for the Flutter entry crate: they exercise the exact
//! `ink_flutter_*` surface the Dart shell binds against, on the host target
//! (no device). Everything runs in one `#[test]` because the crate keeps a
//! process-global session; splitting across parallel tests would race on it.
//!
//! These tests intentionally contain `unsafe` pointer reads of the engine's
//! flat buffers — that is precisely the shell contract under audit.
#![allow(unsafe_code)]

use ink_core::{NotebookId, Page};
use ink_storage::encode_page;

/// Reads the packed frame header `[vertex_count, triangle_count]`.
fn frame_header(pointer: usize) -> (u32, u32) {
    assert_ne!(pointer, 0, "frame pointer is live");
    // SAFETY: the engine returns a valid `*const u32` header of two words.
    unsafe {
        let header = pointer as *const u32;
        (*header, *header.add(1))
    }
}

#[test]
fn flutter_abi_surface_end_to_end() {
    // ---- Blank session, staged stroke, frame carries triangles ----
    assert_eq!(ink_flutter::ink_flutter_init_blank(800.0, 600.0), 1);
    assert_eq!(ink_flutter::ink_flutter_page_count(), 1);
    assert_eq!(ink_flutter::ink_flutter_object_count(), 0);

    let samples = ink_flutter::ink_flutter_samples_ptr();
    assert_ne!(samples, 0);
    assert!(ink_flutter::ink_flutter_samples_capacity() >= 24);
    // SAFETY: the staging buffer is at least `capacity * 3` f64 long.
    unsafe {
        let buffer = samples as *mut f64;
        for index in 0..24u32 {
            let t = f64::from(index);
            *buffer.add((index * 3) as usize) = 300.0 + 9.0 * t;
            *buffer.add((index * 3 + 1) as usize) = 300.0 + (t * 0.5).sin() * 40.0;
            *buffer.add((index * 3 + 2) as usize) = 0.5;
        }
    }
    assert_eq!(ink_flutter::ink_flutter_stroke_submit(24), 1);
    assert_eq!(ink_flutter::ink_flutter_object_count(), 1);
    assert_eq!(ink_flutter::ink_flutter_can_undo(), 1);
    let (vertices, triangles) = frame_header(ink_flutter::ink_flutter_frame());
    assert!(vertices > 0 && triangles > 0, "frame carries a mesh");

    // Undo / redo round-trip through the ABI.
    assert_eq!(ink_flutter::ink_flutter_undo(), 1);
    assert_eq!(ink_flutter::ink_flutter_object_count(), 0);
    assert_eq!(ink_flutter::ink_flutter_redo(), 1);
    assert_eq!(ink_flutter::ink_flutter_object_count(), 1);

    // ---- Load a saved page, export re-encodes it byte-for-byte ----
    let page = Page::new(NotebookId::new(), "Loaded page");
    let encoded = encode_page(&page).expect("encode blank page");
    let before = ink_flutter::ink_flutter_page_count();
    let loaded = ink_flutter::ink_flutter_page_load(encoded.as_ptr(), encoded.len());
    assert_eq!(loaded, before + 1, "load appends a page");
    assert_eq!(ink_flutter::ink_flutter_active_page(), loaded - 1);

    // Title read-back: probe the length, then copy into an exact buffer.
    let index = ink_flutter::ink_flutter_active_page();
    let title_len = ink_flutter::ink_flutter_page_title(index, std::ptr::null_mut(), 0);
    assert_eq!(title_len as usize, page.title.len());
    let mut title_buf = vec![0u8; title_len as usize];
    let written = ink_flutter::ink_flutter_page_title(index, title_buf.as_mut_ptr(), title_len);
    assert_eq!(written, title_len);
    assert_eq!(
        String::from_utf8(title_buf).expect("utf-8 title"),
        page.title,
    );

    // The active page is now the loaded one; its export must match the
    // bytes we fed in (decode is id-stable, encode is deterministic).
    let export = ink_flutter::ink_flutter_export_ptr();
    assert_ne!(export, 0);
    // SAFETY: engine returns `*const u8` with a `[u32 len][len bytes]` header.
    let exported = unsafe {
        let head = export as *const u8;
        let len = u32::from_le_bytes([*head, *head.add(1), *head.add(2), *head.add(3)]) as usize;
        std::slice::from_raw_parts(head.add(4), len).to_vec()
    };
    assert_eq!(exported, encoded, "loaded page re-encodes identically");

    // ---- Garbage load is rejected and leaves state untouched ----
    let garbage = b"not an inkf page at all";
    let count_before = ink_flutter::ink_flutter_page_count();
    assert_eq!(
        ink_flutter::ink_flutter_page_load(garbage.as_ptr(), garbage.len()),
        0
    );
    assert_eq!(ink_flutter::ink_flutter_page_count(), count_before);

    // Null pointer is a clean rejection, not a crash.
    assert_eq!(ink_flutter::ink_flutter_page_load(std::ptr::null(), 0), 0);
}
