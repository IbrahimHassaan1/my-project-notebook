//! E3-T6: 10,000-object acceptance for the infinite canvas.
//!
//! The whole-stack check for epic E3's acceptance criteria (T014):
//! a 10,000-object scene with ~10% of objects ~1e9 units from the origin
//! survives every persistence and export path without data loss, frame
//! planning keeps culling correct at that scale, and the camera stays
//! stable and reversible at extreme coordinates.

use ink_core::{NotebookId, Viewport, testkit::random_page};
use ink_geometry::Vec2;
use ink_rendering::{FrameConfig, FrameRenderer, SurfaceSize};
use ink_storage::{NotebookStore, decode_page, encode_page};

const OBJECTS: usize = 10_000;
const SURFACE: (f64, f64) = (1280.0, 800.0);

#[test]
fn ten_thousand_objects_survive_save_reopen_and_export() {
    // E3-T6.1: deterministic 10k scene, ~10% of objects at ~1e9 units.
    let mut page = random_page(NotebookId::new(), 7, OBJECTS, 300.0, true);
    assert_eq!(page.scene.len(), OBJECTS);
    page.validate().expect("generated page is valid");

    // The scene really does contain far-from-origin objects.
    let far = page
        .scene
        .objects()
        .iter()
        .filter(|o| {
            o.world_bounds()
                .is_some_and(|b| b.x.abs() > 1.0e8 || b.y.abs() > 1.0e8)
        })
        .count();
    assert!(far >= 500, "expected ~10% extreme objects, found {far}");

    // E3-T6.2: native export → import is exact.
    let encoded = encode_page(&page).expect("encode");
    assert_eq!(decode_page(&encoded).expect("decode"), page);

    // Store round trip: save, reopen from a fresh handle, compare the
    // complete page — scene and camera — with zero data loss.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store.create_notebook("10k").expect("create notebook");
    page.notebook_id = notebook.id;
    store.save_page(&page).expect("save 10k page");

    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    let loaded = reopened
        .load_page(notebook.id, page.id)
        .expect("load 10k page");
    assert_eq!(loaded, page, "save/reopen must lose nothing");
    assert_eq!(loaded.scene.len(), OBJECTS);
}

#[test]
fn frame_plans_account_for_every_object_with_culling_on_and_off() {
    let page = random_page(NotebookId::new(), 11, OBJECTS, 300.0, true);
    let surface = SurfaceSize::new(SURFACE.0, SURFACE.1);

    // Culling on: statistics account for every object exactly once, the
    // camera sees content, and the far-away objects are culled.
    let renderer = FrameRenderer::new(FrameConfig::default());
    let plan = renderer.plan(&page, surface);
    let stats = &plan.stats;
    assert_eq!(stats.total_objects, OBJECTS);
    assert_eq!(stats.culled_objects + stats.submitted_objects, OBJECTS);
    assert!(stats.submitted_objects > 0, "the camera must see content");
    assert!(
        stats.culled_objects > 0,
        "1e9-away objects must be culled at this camera"
    );

    // Culling off: viewport culling drops nothing — every object is either
    // submitted or accounted as unpaintable (e.g. zero-opacity styles), and
    // far fewer objects are dropped than with viewport culling on.
    let all = FrameRenderer::new(FrameConfig {
        cull: false,
        ..FrameConfig::default()
    })
    .plan(&page, surface);
    assert_eq!(all.stats.total_objects, OBJECTS);
    assert_eq!(
        all.stats.submitted_objects + all.stats.culled_objects,
        OBJECTS
    );
    assert!(
        all.stats.culled_objects < stats.culled_objects,
        "without viewport culling far fewer objects are dropped ({} vs {})",
        all.stats.culled_objects,
        stats.culled_objects
    );
    assert!(!all.batches.is_empty());
}

#[test]
fn camera_transforms_stay_stable_and_reversible_at_extreme_coordinates() {
    let mut viewport = Viewport::new(Vec2::new(1.0e9 + 123.456, -2.5e9 + 789.012), 2.0);
    viewport.renormalize();

    // E3-T6.3: screen → world → screen at the surface corners and center
    // stays sub-pixel (f64 dust at 1e9 is ~1e-7 world units).
    for screen in [
        Vec2::new(0.0, 0.0),
        Vec2::new(SURFACE.0, 0.0),
        Vec2::new(0.0, SURFACE.1),
        Vec2::new(SURFACE.0, SURFACE.1),
        Vec2::new(SURFACE.0 * 0.5, SURFACE.1 * 0.5),
    ] {
        let world = viewport.screen_to_canvas(screen, SURFACE.0, SURFACE.1);
        let back = viewport.canvas_to_screen(world, SURFACE.0, SURFACE.1);
        assert!(
            (back.x - screen.x).abs() < 1e-5 && (back.y - screen.y).abs() < 1e-5,
            "round trip drifted: {screen:?} -> {world:?} -> {back:?}"
        );
    }
    assert!(viewport.reversible_error(SURFACE.0, SURFACE.1) < 1e-5);

    // A zoom sweep from the minimum to the maximum stays reversible at the
    // same extreme position.
    for zoom in [0.0001, 0.01, 0.1, 1.0, 10.0, 640.0] {
        let mut stepped = Viewport::new(Vec2::new(1.0e9, -2.5e9), 1.0);
        stepped.zoom = zoom;
        stepped.renormalize();
        assert!(
            stepped.reversible_error(SURFACE.0, SURFACE.1) < 1e-3,
            "zoom {zoom} is not reversible at 1e9"
        );
    }
}
