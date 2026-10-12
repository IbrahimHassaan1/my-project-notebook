//! Round-trip and format-stability tests for the `INKF` codec (E2-T1).
//!
//! The central property: for every valid document,
//! `decode(encode(doc)) == doc`, and `encode(doc)` is byte-deterministic.
//! A golden test pins exact `(length, CRC-32)` pairs so any accidental
//! change to the v1 encoding is caught; an intentional change must bump
//! [`ink_storage::CURRENT_VERSION`] and regenerate the constants below.

use ink_core::{Notebook, NotebookId, ObjectId, Page, PageId, Style, VectorObject, Viewport};
use ink_geometry::{Path as GPath, Rgba8, Vec2};
use ink_storage::{crc32, decode_notebook, decode_page, encode_notebook, encode_page};
use proptest::prelude::*;

/// Golden fixtures: regenerate only together with a format version bump.
const GOLDEN_PAGE_LEN: usize = 305;
const GOLDEN_PAGE_CRC: u32 = 315_927_071;
const GOLDEN_NOTEBOOK_LEN: usize = 82;
const GOLDEN_NOTEBOOK_CRC: u32 = 2_916_601_631;

fn sample_page(seed: u64, object_count: usize, extent: f64, extreme: bool) -> Page {
    let notebook_id = NotebookId::from_bytes([seed as u8; 16]);
    ink_core::testkit::random_page(notebook_id, seed, object_count, extent, extreme)
}

/// A handcrafted fixture with every id, timestamp and coordinate pinned, so
/// the golden fingerprints depend only on the v1 format itself (generated
/// fixtures contain random UUIDs and wall-clock timestamps).
fn golden_page() -> Page {
    let mut page = Page::new(NotebookId::from_bytes([0x11; 16]), "Golden page");
    page.id = PageId::from_bytes([0x22; 16]);
    page.created_at = 1_700_000_000_000;
    page.viewport = Viewport::new(Vec2::new(12.5, -480_000.0), 2.0);

    let mut path = GPath::new();
    path.move_to(Vec2::new(0.0, 0.0));
    path.line_to(Vec2::new(100.25, 0.0));
    path.cubic_to(
        Vec2::new(120.0, 10.0),
        Vec2::new(120.0, 90.0),
        Vec2::new(100.25, 100.0),
    );
    path.close();

    let mut object = VectorObject::new_path(path);
    object.id = ObjectId::from_bytes([0x33; 16]);
    object.name = Some("golden".into());
    object.z_index = 7;
    object.style = Style::filled_and_stroked(
        Rgba8::rgb(0x10, 0x20, 0x30),
        Rgba8::rgb(0xAA, 0xBB, 0xCC),
        2.5,
    );
    page.scene.insert(object);
    page
}

/// The notebook-side counterpart of [`golden_page`].
fn golden_notebook() -> Notebook {
    let mut notebook = Notebook::new("Golden notebook");
    notebook.id = NotebookId::from_bytes([0x11; 16]);
    notebook.created_at = 1_700_000_000_000;
    notebook.metadata.insert("k".into(), "v".into());
    notebook.page_ids = vec![PageId::from_bytes([0x22; 16])];
    notebook
}

#[test]
fn page_round_trip_over_seed_matrix() {
    for seed in 0..24u64 {
        for object_count in [0, 1, 7, 64] {
            for extreme in [false, true] {
                let page = sample_page(seed, object_count, 500.0, extreme);
                let bytes = encode_page(&page).expect("encode");
                let decoded = decode_page(&bytes).expect("decode");
                assert_eq!(
                    page, decoded,
                    "round trip failed for seed {seed}, {object_count} objects, extreme={extreme}"
                );
            }
        }
    }
}

#[test]
fn page_round_trip_preserves_extreme_coordinates_exactly() {
    let page = sample_page(3, 250, 1_000.0, true);
    let far_before = page
        .scene
        .objects()
        .iter()
        .filter(|o| o.world_bounds().is_some_and(|b| b.x.abs() > 1e8))
        .count();
    assert!(
        far_before > 0,
        "fixture must contain far-from-origin objects"
    );
    let decoded = decode_page(&encode_page(&page).unwrap()).unwrap();
    assert_eq!(page, decoded);
}

#[test]
fn encoding_is_byte_deterministic() {
    let page = sample_page(5, 40, 800.0, true);
    assert_eq!(encode_page(&page).unwrap(), encode_page(&page).unwrap());

    let notebook = ink_core::testkit::random_notebook("Determinism", 8);
    assert_eq!(
        encode_notebook(&notebook).unwrap(),
        encode_notebook(&notebook).unwrap()
    );
}

#[test]
fn notebook_round_trip() {
    let mut notebook = ink_core::testkit::random_notebook("Journal", 5);
    notebook.metadata.insert("schema".into(), "1".into());
    notebook
        .metadata
        .insert("author".into(), "round-trip".into());
    let bytes = encode_notebook(&notebook).unwrap();
    assert_eq!(notebook, decode_notebook(&bytes).unwrap());
}

#[test]
fn notebook_round_trip_empty_and_large() {
    let empty = Notebook::new("Empty");
    assert_eq!(
        empty,
        decode_notebook(&encode_notebook(&empty).unwrap()).unwrap()
    );

    let large = ink_core::testkit::random_notebook("Big", 1_024);
    assert_eq!(
        large,
        decode_notebook(&encode_notebook(&large).unwrap()).unwrap()
    );
}

#[test]
fn golden_page_file_is_pinned() {
    let page = golden_page();
    let bytes = encode_page(&page).unwrap();
    assert_eq!(
        (bytes.len(), crc32(&bytes)),
        (GOLDEN_PAGE_LEN, GOLDEN_PAGE_CRC),
        "v1 page encoding changed; bump CURRENT_VERSION and regenerate the golden constants"
    );
}

#[test]
fn golden_notebook_file_is_pinned() {
    let bytes = encode_notebook(&golden_notebook()).unwrap();
    assert_eq!(
        (bytes.len(), crc32(&bytes)),
        (GOLDEN_NOTEBOOK_LEN, GOLDEN_NOTEBOOK_CRC),
        "v1 notebook encoding changed; bump CURRENT_VERSION and regenerate the golden constants"
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// The round-trip property over generated documents.
    #[test]
    fn page_round_trip_property(
        seed in any::<u64>(),
        object_count in 0usize..48,
        extent in 20.0f64..20_000.0,
        extreme in any::<bool>(),
    ) {
        let page = sample_page(seed, object_count, extent, extreme);
        let bytes = encode_page(&page).unwrap();
        prop_assert_eq!(page, decode_page(&bytes).unwrap());
    }
}
