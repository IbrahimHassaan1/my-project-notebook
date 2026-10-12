//! E4-T7 acceptance: typography end to end.
//!
//! Flow (test 1): author an aligned text object (`ink_tools::text_object`),
//! edit its content through a `TextSession`, relayout, render a frame,
//! save -> reopen and assert bit-identical draw data, then convert to
//! outlines and assert the conversion is render-identical.
//!
//! Flow (test 2): text-on-path layout is deterministic, and font fallback
//! (unknown families, unknown characters, lowercase) renders through the
//! built-in deterministic face.

use ink_core::{NotebookId, ObjectKind, Page, TextAlign, TextSpec};
use ink_geometry::{Path, Vec2};
use ink_rendering::{FrameRenderer, SurfaceSize};
use ink_storage::NotebookStore;
use ink_tools::{TextSession, layout_on_path, layout_path, relayout, text_object, to_outlines};

#[test]
fn typography_renders_edits_converts_and_round_trips_bit_exactly() {
    // Author: a centered "Ink" with a font chain the engine renders via
    // its built-in face (fallback documented in svg-subset.md §4.3).
    let spec = TextSpec::new("Ink", 24.0)
        .with_font("Inter, Ink Matrix")
        .with_align(TextAlign::Center);
    let mut object = text_object(spec);
    assert!(matches!(object.kind, ObjectKind::Text { .. }));
    assert!(!object.path.is_empty(), "authoring lays out outlines");
    assert_eq!(
        object.world_bounds(),
        object.path.bounds(),
        "text with outline geometry bounds by its real ink"
    );
    let authored = object.path.clone();

    // Edit: append via the session, write the spec back, relayout.
    let ObjectKind::Text { text } = &mut object.kind else {
        unreachable!("kind checked above")
    };
    let mut session = TextSession::new((**text).clone());
    session.insert_str("finity");
    assert_eq!(session.text(), "Inkfinity");
    **text = session.into_spec();
    assert!(relayout(&mut object));
    let edited = object.path.clone();
    assert_ne!(edited, authored, "relayout reflects the edit");
    assert!(
        edited.verb_count() > authored.verb_count(),
        "longer text draws more glyph rectangles"
    );

    let object_id = object.id;
    let mut page = Page::new(NotebookId::new(), "Typography");
    page.scene.insert(object);

    let renderer = FrameRenderer::default();
    let surface = SurfaceSize::new(800.0, 600.0);
    let plan = renderer.plan(&page, surface);
    assert_eq!(plan.stats.submitted_objects, 1);
    assert_eq!(plan.batches.len(), 1);
    let vertices = &plan.batches[0].mesh.vertices;
    assert!(!vertices.is_empty());
    assert!(plan.stats.triangles > 0);
    // The default text style is an opaque black fill.
    assert_eq!(vertices[0].color, [0.0, 0.0, 0.0, 1.0]);

    // Storage round trip: model equality and bit-identical draw data.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store
        .create_notebook("Typography")
        .expect("create notebook");
    page.notebook_id = notebook.id;
    store.save_page(&page).expect("save page");
    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    let loaded = reopened.load_page(notebook.id, page.id).expect("load page");
    assert_eq!(loaded, page, "text artwork round-trips byte-faithfully");

    let replanned = renderer.plan(&loaded, surface);
    assert_eq!(
        replanned.batches, plan.batches,
        "reopened text must produce bit-identical draw data"
    );

    // Convert-to-outlines: same id, plain path, render-identical output.
    let stored = loaded.scene.get(object_id).expect("stored text");
    let outlined = to_outlines(stored).expect("text converts to outlines");
    assert_eq!(outlined.kind, ObjectKind::Path);
    assert_eq!(outlined.id, object_id);
    assert_eq!(outlined.path, stored.path);
    let mut outlined_page = loaded.clone();
    outlined_page.scene.remove(object_id).expect("remove text");
    outlined_page.scene.insert(outlined);
    let outlined_plan = renderer.plan(&outlined_page, surface);
    assert_eq!(
        outlined_plan.batches, plan.batches,
        "outlines keep the exact same draw data"
    );
}

#[test]
fn on_path_layout_and_font_fallback_are_deterministic() {
    // Basic text-on-path: glyphs follow the curve's tangent.
    let mut baseline = Path::new();
    baseline.move_to(Vec2::new(0.0, 0.0));
    baseline.quad_to(Vec2::new(50.0, 40.0), Vec2::new(100.0, 0.0));
    let spec = TextSpec::new("Curve", 14.0).with_font("Helvetica");
    let on_path = layout_on_path(&spec, &baseline, 4.0, 0.1);
    assert!(!on_path.is_empty());
    assert_eq!(
        on_path,
        layout_on_path(&spec, &baseline, 4.0, 0.1),
        "on-path layout is deterministic"
    );
    let bounds = on_path.bounds().expect("on-path ink");
    assert!(bounds.is_finite() && bounds.h > 0.0);

    // Font fallback: unknown families and characters resolve to the
    // built-in deterministic face (svg-subset.md §4.3).
    assert_eq!(
        layout_path(&TextSpec::new("Hi", 12.0).with_font("Helvetica")),
        layout_path(&TextSpec::new("Hi", 12.0).with_font("Ink Matrix")),
        "unknown families fall back to the built-in face"
    );
    assert_eq!(
        layout_path(&TextSpec::new("héllo", 12.0)),
        layout_path(&TextSpec::new("H?LLO", 12.0)),
        "unknown characters draw the fallback glyph; lowercase maps to uppercase"
    );
    // Empty content lays out to nothing (nothing to render or export).
    assert!(layout_path(&TextSpec::new("", 12.0)).is_empty());
}
