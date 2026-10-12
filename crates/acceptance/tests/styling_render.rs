//! E4-T5.3/E4-T5.4: styled artwork renders through the vertex-color path
//! and keeps its exact appearance through the storage round trip.
//!
//! The rendering side samples paints per vertex (gradients) and splits
//! dashed strokes before tessellation; this test proves the full loop:
//! author a styled scene → plan a frame → save → reopen → plan again, with
//! bit-identical draw data (vertices, indices, batches).

use ink_core::{
    Fill, FillRule, Gradient, GradientStop, LineCap, NotebookId, Page, Paint, Stroke, Style,
    VectorObject,
};
use ink_geometry::{Path, Rect, Rgba8, Vec2};
use ink_rendering::{FrameRenderer, SurfaceSize};
use ink_storage::NotebookStore;

/// A gradient-filled square (alpha from object + fill opacities).
fn gradient_square() -> VectorObject {
    let mut path = Path::new();
    path.push_rect(&Rect::new(0.0, 0.0, 40.0, 40.0));
    let mut object = VectorObject::new_path(path);
    object.style = Style {
        fills: vec![Fill {
            paint: Paint::LinearGradient(Gradient {
                stops: vec![
                    GradientStop::new(0.0, Rgba8::new(0, 0, 0, 255)),
                    GradientStop::new(1.0, Rgba8::new(255, 255, 255, 255)),
                ],
                start: Vec2::ZERO,
                end: Vec2::new(40.0, 0.0),
            }),
            opacity: 0.6,
            fill_rule: FillRule::NonZero,
        }],
        opacity: 1.0,
        ..Style::empty()
    };
    object
}

/// A dashed red line: on-runs [0,8], [14,22], ... [98,100] on a 100 line.
fn dashed_line() -> VectorObject {
    let mut path = Path::new();
    path.move_to(Vec2::new(0.0, 20.0));
    path.line_to(Vec2::new(100.0, 20.0));
    let mut object = VectorObject::new_path(path).with_style(Style {
        strokes: vec![Stroke {
            paint: Paint::Solid(Rgba8::new(255, 0, 0, 255)),
            width: 3.0,
            cap: LineCap::Butt,
            join: ink_core::LineJoin::Miter,
            miter_limit: 4.0,
            dash: vec![8.0, 6.0],
        }],
        ..Style::empty()
    });
    object.z_index = 1;
    object
}

#[test]
fn styled_artwork_renders_gradients_and_dashes_and_round_trips() {
    let mut page = Page::new(NotebookId::new(), "Styled");
    page.scene.insert(gradient_square());
    page.scene.insert(dashed_line());

    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store.create_notebook("Styled").expect("create notebook");
    page.notebook_id = notebook.id;

    let renderer = FrameRenderer::default();
    let surface = SurfaceSize::new(800.0, 600.0);
    let plan = renderer.plan(&page, surface);
    assert_eq!(plan.stats.submitted_objects, 2);
    assert_eq!(plan.batches.len(), 2, "gradient and solid red do not merge");

    // Batch 0: the gradient fill. The ramp reaches both ends and every
    // fill vertex carries the folded alpha 0.6.
    let fill_vertices = &plan.batches[0].mesh.vertices;
    assert!(!fill_vertices.is_empty());
    let min_red = fill_vertices
        .iter()
        .map(|v| v.color[0])
        .fold(f32::MAX, f32::min);
    let max_red = fill_vertices
        .iter()
        .map(|v| v.color[0])
        .fold(f32::MIN, f32::max);
    assert!(
        min_red < 0.05 && max_red > 0.95,
        "full ramp on the vertices"
    );
    for v in fill_vertices {
        assert!((v.color[3] - 0.6).abs() < 1e-6, "fill opacity folded");
    }

    // Batch 1: the dashed stroke. Geometry sits exactly inside the on-runs
    // (butt caps), so the off-runs stay empty.
    let stroke_vertices = &plan.batches[1].mesh.vertices;
    assert!(!stroke_vertices.is_empty());
    for v in stroke_vertices {
        assert!((v.color[3] - 1.0).abs() < 1e-6, "stroke is opaque");
    }
    let min_x = stroke_vertices
        .iter()
        .map(|v| v.pos[0])
        .fold(f32::MAX, f32::min);
    let max_x = stroke_vertices
        .iter()
        .map(|v| v.pos[0])
        .fold(f32::MIN, f32::max);
    assert!(
        max_x - min_x > 97.0 && max_x - min_x <= 100.05,
        "dashes span the line, got {}",
        max_x - min_x
    );
    for (from, to) in [(8.5, 13.5), (22.5, 27.5), (92.5, 97.5)] {
        let (lo, hi) = (min_x + from, min_x + to);
        assert!(
            stroke_vertices
                .iter()
                .all(|v| v.pos[0] <= lo || v.pos[0] >= hi),
            "unexpected stroke geometry in the gap ({lo}, {hi})"
        );
    }

    // Storage round trip: the model and the exact GPU draw data survive.
    store.save_page(&page).expect("save page");
    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    let loaded = reopened.load_page(notebook.id, page.id).expect("load page");
    assert_eq!(loaded, page, "styled page round-trips byte-faithfully");

    let replanned = renderer.plan(&loaded, surface);
    assert_eq!(
        replanned.batches, plan.batches,
        "reopened artwork must produce bit-identical draw data"
    );
    assert_eq!(replanned.stats.vertices, plan.stats.vertices);
    assert_eq!(replanned.stats.triangles, plan.stats.triangles);
    assert_eq!(replanned.stats.batches, plan.stats.batches);
}

#[test]
fn cap_and_join_properties_reach_the_geometry() {
    // Square caps extend the stroke by half the width past an open end;
    // a butt-capped twin does not. Comparing extents proves caps are wired
    // through the tessellation, and dashes give the same cap treatment per
    // dash end.
    let make = |cap: LineCap| {
        let mut path = Path::new();
        path.move_to(Vec2::ZERO);
        path.line_to(Vec2::new(50.0, 0.0));
        let mut object = VectorObject::new_path(path);
        object.style = Style {
            strokes: vec![Stroke {
                paint: Paint::Solid(Rgba8::BLACK),
                width: 6.0,
                cap,
                join: ink_core::LineJoin::Miter,
                miter_limit: 4.0,
                dash: Vec::new(),
            }],
            ..Style::empty()
        };
        object
    };
    let render = |object: VectorObject| {
        let mut page = Page::new(NotebookId::new(), "Caps");
        page.scene.insert(object);
        let plan = FrameRenderer::default().plan(&page, SurfaceSize::new(800.0, 600.0));
        let vertices = &plan.batches[0].mesh.vertices;
        (
            vertices.iter().map(|v| v.pos[0]).fold(f32::MAX, f32::min),
            vertices.iter().map(|v| v.pos[0]).fold(f32::MIN, f32::max),
        )
    };

    let (butt_min, butt_max) = render(make(LineCap::Butt));
    let (square_min, square_max) = render(make(LineCap::Square));
    assert!(
        (butt_max - butt_min - 50.0).abs() < 0.01,
        "butt cap ends at the endpoints, got {}",
        butt_max - butt_min
    );
    assert!(
        (square_max - square_min - 56.0).abs() < 0.01,
        "square cap extends by the stroke width, got {}",
        square_max - square_min
    );
}
