//! E3-T7: large-artwork guidance, end to end.
//!
//! The engine loop under test: measure the active page (object count plus
//! serialized size), classify it with the [`ink_core`] guidance thresholds,
//! and — when the user accepts the prompt — reduce the metrics with the
//! tools-crate layer optimizer. The optimized artwork must stay faithful
//! through persistence.

use ink_core::{ArtworkAction, GuidanceLevel, NotebookId, Page, Style, VectorObject, assess};
use ink_geometry::{Path, Rgba8, Vec2};
use ink_storage::{NotebookStore, encode_page};
use ink_tools::{merge_same_style, simplify_scene};

/// A tiny two-point path so every object serializes predictably.
fn segment(x: f64, y: f64, z: i64, style: &Style) -> VectorObject {
    let mut path = Path::new();
    path.move_to(Vec2::new(x, y));
    path.line_to(Vec2::new(x + 10.0, y + 4.0));
    let mut object = VectorObject::new_path(path);
    object.z_index = z;
    object.style = style.clone();
    object
}

/// Serialized page size, the second metric of [`assess`].
fn encoded_len(page: &Page) -> u64 {
    encode_page(page).expect("encode page").len() as u64
}

#[test]
fn large_artwork_is_detected_optimized_and_persisted() {
    let mut page = Page::new(NotebookId::new(), "Large artwork");
    let black = Style::stroked(Rgba8::BLACK, 1.0);
    let red = Style::stroked(Rgba8::new(255, 0, 0, 255), 1.0);

    // Three mergeable runs (1600 objects each, distinct z bands) plus 300
    // objects with unique z values that must survive the merge untouched.
    for i in 0..1600 {
        page.scene.insert(segment(i as f64, 0.0, 0, &black));
    }
    for i in 0..1600 {
        page.scene.insert(segment(i as f64, 20.0, 1, &black));
    }
    for i in 0..1600 {
        page.scene.insert(segment(i as f64, 40.0, 2, &red));
    }
    for i in 0..300 {
        page.scene.insert(segment(i as f64, 60.0, 10_000 + i, &red));
    }
    assert_eq!(page.scene.len(), 5_100);

    // E3-T7.1/T7.2: crossing the large threshold produces the prompt.
    let guidance = assess(page.scene.len(), encoded_len(&page));
    assert_eq!(guidance.level, GuidanceLevel::Large);
    assert!(guidance.at_least(GuidanceLevel::Large));
    let prompt = guidance.prompt_message().expect("prompt is due");
    assert!(prompt.contains("5100"), "prompt states the count: {prompt}");
    assert!(guidance.actions.contains(&ArtworkAction::MergeSameStyle));

    // E3-T7.3: the offered merge collapses each style run into one path.
    let (optimized, report) = merge_same_style(&page.scene);
    assert_eq!(report.merged_groups, 3);
    assert_eq!(report.merged_objects, 4_797);
    assert_eq!(optimized.len(), 303);
    assert!(!report.is_noop());

    // The optimized artwork falls back below the threshold, so the prompt
    // disappears.
    let mut optimized_page = page.clone();
    optimized_page.scene = optimized;
    let after = assess(optimized_page.scene.len(), encoded_len(&optimized_page));
    assert_eq!(after.level, GuidanceLevel::Normal);
    assert_eq!(after.prompt_message(), None);

    // Persistence integrity: the optimized page survives save and reopen.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store.create_notebook("Big").expect("create notebook");
    optimized_page.notebook_id = notebook.id;
    store
        .save_page(&optimized_page)
        .expect("save optimized page");

    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    assert_eq!(
        reopened
            .load_page(notebook.id, optimized_page.id)
            .expect("load optimized page"),
        optimized_page,
        "optimization output must round-trip byte-faithfully"
    );
}

#[test]
fn simplify_action_removes_redundant_points_from_dense_paths() {
    let mut page = Page::new(NotebookId::new(), "Dense");
    // 200 exactly collinear points: one straight segment stored wastefully.
    let mut path = Path::new();
    path.move_to(Vec2::new(0.0, 0.0));
    for i in 1..200 {
        path.line_to(Vec2::new(i as f64, 0.0));
    }
    let before_points = path.point_count();
    page.scene.insert(VectorObject::new_path(path));

    let (optimized, report) = simplify_scene(&page.scene, 0.5, 0.1);
    assert_eq!(report.paths_simplified, 1);
    assert_eq!(report.points_removed, before_points - 2);

    // The dense straight run collapses to its two endpoints.
    let simplified = &optimized.objects()[0].path;
    assert_eq!(simplified.point_count(), 2);

    // Scene-level metrics drop accordingly, and the optimized page still
    // encodes and decodes to an identical model.
    let optimized_page = {
        let mut page = page.clone();
        page.scene = optimized;
        page
    };
    assert!(encoded_len(&optimized_page) < encoded_len(&page));
    let bytes = encode_page(&optimized_page).expect("encode");
    assert_eq!(
        ink_storage::decode_page(&bytes).expect("decode"),
        optimized_page
    );
}
