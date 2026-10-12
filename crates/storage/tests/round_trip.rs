//! Round-trip and format-stability tests for the `INKF` codec (E2-T1).
//!
//! The central property: for every valid document,
//! `decode(encode(doc)) == doc`, and `encode(doc)` is byte-deterministic.
//! A golden test pins exact `(length, CRC-32)` pairs so any accidental
//! change to the v1 encoding is caught; an intentional change must bump
//! [`ink_storage::CURRENT_VERSION`] and regenerate the constants below.

use ink_core::{
    Notebook, NotebookId, ObjectId, ObjectKind, Page, PageId, Style, TextAlign, TextSpec,
    VectorObject, Viewport,
};
use ink_geometry::{Affine, Path as GPath, Rgba8, Vec2};
use ink_storage::{crc32, decode_notebook, decode_page, encode_notebook, encode_page};
use proptest::prelude::*;

/// Golden fixtures: regenerate only together with a format version bump.
const GOLDEN_PAGE_LEN: usize = 305;
const GOLDEN_PAGE_CRC: u32 = 81_277_594;
const GOLDEN_NOTEBOOK_LEN: usize = 82;
const GOLDEN_NOTEBOOK_CRC: u32 = 1_883_501_361;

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
fn text_objects_round_trip_with_metrics_and_alignment() {
    let mut page = Page::new(NotebookId::from_bytes([0x44; 16]), "Text page");
    let spec = TextSpec::new("Hello\nInkfinity", 14.0)
        .with_font("Inter, sans-serif")
        .with_align(TextAlign::Center);
    let mut object = VectorObject::new_text(spec.clone());
    object.id = ObjectId::from_bytes([0x55; 16]);
    object.z_index = 3;
    page.scene.insert(object);

    let bytes = encode_page(&page).unwrap();
    let decoded = decode_page(&bytes).unwrap();
    assert_eq!(page, decoded);
    let decoded_object = decoded
        .scene
        .get(ObjectId::from_bytes([0x55; 16]))
        .expect("text object survives");
    assert_eq!(decoded_object.kind.type_tag(), 2);
    match &decoded_object.kind {
        ObjectKind::Text { text } => {
            assert_eq!(**text, spec);
            assert_eq!(text.align, TextAlign::Center);
            assert!(text.estimated_bounds().is_finite());
        }
        other => panic!("expected a text object, got {other:?}"),
    }
}

#[test]
fn mixed_kinds_groups_and_z_order_round_trip() {
    // E4-T1 verification: the serializer covers every object kind the
    // toolset produces — including groups — and the decode preserves the
    // scene's exact paint order (z-index with stable ties).
    let mut page = Page::new(NotebookId::from_bytes([0x66; 16]), "Mixed page");

    let line = |from: Vec2, to: Vec2| {
        let mut path = GPath::new();
        path.move_to(from);
        path.line_to(to);
        path
    };

    let mut child_a = VectorObject::new_path(line(Vec2::ZERO, Vec2::new(10.0, 0.0)));
    child_a.id = ObjectId::from_bytes([0xA1; 16]);
    child_a.name = Some("child-a".into());
    child_a.z_index = 5;

    let mut child_b = VectorObject::new_path(line(Vec2::new(0.0, 5.0), Vec2::new(10.0, 5.0)));
    child_b.id = ObjectId::from_bytes([0xA2; 16]);
    child_b.z_index = 5; // tie with child_a: stable order must survive
    child_b.style = Style::filled(Rgba8::rgb(1, 2, 3));

    let mut group = VectorObject::new_group(vec![child_a.id, child_b.id]);
    group.id = ObjectId::from_bytes([0xA3; 16]);
    group.transform = Affine::translation(5.0, 6.0);
    group.z_index = 7;

    let mut text = VectorObject::new_text(
        TextSpec::new("Mixed", 12.0)
            .with_font("Inter")
            .with_align(TextAlign::Right),
    );
    text.id = ObjectId::from_bytes([0xA4; 16]);
    text.z_index = -2;

    let mut under = VectorObject::new_path(line(Vec2::new(-3.0, -3.0), Vec2::new(3.0, 3.0)));
    under.id = ObjectId::from_bytes([0xA5; 16]);
    under.z_index = -5;

    for object in [under, child_a, child_b, text, group] {
        page.scene.insert(object);
    }

    let decoded = decode_page(&encode_page(&page).unwrap()).unwrap();
    assert_eq!(page, decoded, "mixed-kind pages round-trip byte-faithfully");

    let order: Vec<ObjectId> = decoded.scene.objects().iter().map(|o| o.id).collect();
    assert_eq!(
        order,
        vec![
            ObjectId::from_bytes([0xA5; 16]),
            ObjectId::from_bytes([0xA4; 16]),
            ObjectId::from_bytes([0xA1; 16]),
            ObjectId::from_bytes([0xA2; 16]),
            ObjectId::from_bytes([0xA3; 16]),
        ],
        "paint order (z-index, stable ties) survives the round trip"
    );

    let decoded_group = decoded
        .scene
        .get(ObjectId::from_bytes([0xA3; 16]))
        .expect("group survives");
    match &decoded_group.kind {
        ObjectKind::Group { children } => {
            assert_eq!(
                children,
                &vec![
                    ObjectId::from_bytes([0xA1; 16]),
                    ObjectId::from_bytes([0xA2; 16])
                ]
            );
        }
        other => panic!("expected a group, got {other:?}"),
    }
    assert_eq!(decoded_group.transform, Affine::translation(5.0, 6.0));

    let decoded_text = decoded
        .scene
        .get(ObjectId::from_bytes([0xA4; 16]))
        .expect("text survives");
    match &decoded_text.kind {
        ObjectKind::Text { text } => {
            assert_eq!(text.font_family, "Inter");
            assert_eq!(text.align, TextAlign::Right);
        }
        other => panic!("expected a text object, got {other:?}"),
    }
}

#[test]
fn v1_files_decode_through_the_identity_migration() {
    let notebook = golden_notebook();
    let mut bytes = encode_notebook(&notebook).unwrap();
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        ink_storage::CURRENT_VERSION
    );
    // Rewind the version field to 1; the v1 payload is byte-identical to v2
    // for any document without text objects, so it must still decode.
    bytes[4] = 1;
    bytes[5] = 0;
    assert_eq!(decode_notebook(&bytes).unwrap(), notebook);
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
