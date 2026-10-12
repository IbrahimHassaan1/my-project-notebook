//! E4-T8 acceptance: one artwork built with the whole vector toolset.
//!
//! Flow (T8.1): author representative artwork by recording one history
//! transaction per tool — rectangle and ellipse shapes resolved through
//! snapping, a boolean union replacing two objects, a Bezier pen path,
//! node editing, a gradient mesh, centered text and a freehand stroke
//! from the input pipeline. Then verify the composite through:
//!
//! 1. content assertions — every tool's output is in the scene (T8.1);
//! 2. a boolean operation and its persistence in the model (T8.2);
//! 3. frame planning and export readiness (mesh flattening, text
//!    outlines);
//! 4. the storage round trip — byte-faithful model, bit-identical draw
//!    data after save -> reopen (T8.2);
//! 5. two full undo -> empty -> redo -> artwork cycles restoring the
//!    page exactly (T8.3, the epics' M2 integrity check).

use ink_core::{
    Fill, Gradient, GradientStop, LineCap, LineJoin, NotebookId, ObjectKind, Page, Paint, Stroke,
    Style, TextAlign, TextSpec, VectorObject, Viewport,
};
use ink_geometry::{Affine, NodeKind, PathOp, Rect, Rgba8, Vec2};
use ink_rendering::{FrameRenderer, SurfaceSize, flatten_mesh};
use ink_state::{Change, History, HistoryLimits, Transaction};
use ink_storage::NotebookStore;
use ink_tools::{
    NodeEditSession, PenTool, SnapConfig, SnapEngine, StrokeBuilder, StrokeConfig, StrokeSample,
    boolean_objects, ellipse_path, mesh_from_rect_colored, rect_path, text_object, to_outlines,
};

/// Records one user action (a labeled transaction) and applies it.
fn record(history: &mut History, page: &mut Page, label: &str, changes: Vec<Change>) {
    history
        .record(page, Transaction::of(label, changes))
        .expect("record transaction");
}

#[test]
fn toolset_artwork_survives_booleans_persistence_and_undo_redo_cycles() {
    // Setup: the notebook id lands before the empty snapshot so a full
    // undo compares equal to the pristine page.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store.create_notebook("Toolset").expect("create notebook");
    let mut page = Page::new(NotebookId::new(), "Toolset");
    page.notebook_id = notebook.id;
    let empty = page.clone();
    let mut history = History::new(HistoryLimits::default());

    // 1) Rectangle with a linear gradient (shape + styling tools).
    let mut rect = VectorObject::new_path(rect_path(&Rect::new(0.0, 0.0, 160.0, 100.0)));
    rect.style = Style {
        fills: vec![Fill {
            paint: Paint::LinearGradient(Gradient {
                stops: vec![
                    GradientStop::new(0.0, Rgba8::new(220, 40, 40, 255)),
                    GradientStop::new(1.0, Rgba8::new(40, 80, 220, 255)),
                ],
                start: Vec2::ZERO,
                end: Vec2::new(160.0, 0.0),
            }),
            ..Fill::solid(Rgba8::new(0, 0, 0, 255))
        }],
        ..Style::empty()
    };
    record(
        &mut history,
        &mut page,
        "Draw rectangle",
        vec![Change::InsertObject {
            object: rect.clone(),
        }],
    );

    // 2) Ellipse whose center resolves through the snapping tool.
    let mut snap = SnapEngine::new(SnapConfig {
        grid_step: Some(10.0),
        point_radius: 6.0,
        angle_step_deg: 15.0,
    });
    snap.set_candidates(vec![Vec2::new(160.0, 100.0)]);
    assert_eq!(
        snap.snap(Vec2::new(158.0, 98.0)),
        Vec2::new(160.0, 100.0),
        "candidate anchors win inside the radius"
    );
    let center = snap.snap(Vec2::new(142.0, 48.0));
    assert_eq!(
        center,
        Vec2::new(140.0, 50.0),
        "free points round to the grid"
    );
    let mut ellipse = VectorObject::new_path(ellipse_path(center, 60.0, 70.0));
    ellipse.style = Style::filled(Rgba8::new(40, 160, 80, 255));
    ellipse.z_index = 1;
    let ellipse_id = ellipse.id;
    record(
        &mut history,
        &mut page,
        "Add ellipse",
        vec![Change::InsertObject { object: ellipse }],
    );

    // 3) Boolean union: the ellipse is consumed and the rectangle takes
    // the merged outline — one transaction, two changes (T8.2).
    let ellipse_now = page
        .scene
        .get(ellipse_id)
        .expect("ellipse in scene")
        .clone();
    let union = boolean_objects(PathOp::Union, &rect, &ellipse_now, 0.1).expect("union resolves");
    assert_eq!(union.id, rect.id, "the union stays in the rectangle's lane");
    assert_eq!(union.kind, ObjectKind::Path);
    assert_ne!(
        union.path, rect.path,
        "the union outline differs from the bare rectangle"
    );
    let union_path = union.path.clone();
    let ellipse_index = page
        .scene
        .objects()
        .iter()
        .position(|object| object.id == ellipse_id)
        .expect("ellipse position");
    record(
        &mut history,
        &mut page,
        "Union",
        vec![
            Change::RemoveObject {
                object: ellipse_now,
                index: ellipse_index,
            },
            Change::SetPath {
                id: rect.id,
                to: union.path,
            },
        ],
    );

    // 4) Bezier pen path, closed by clicking the first anchor.
    let mut pen = PenTool::new();
    assert!(pen.pointer_down(Vec2::new(300.0, 0.0)));
    assert!(
        pen.drag_handle(Vec2::new(340.0, -40.0)),
        "handle drag makes the first anchor smooth"
    );
    assert!(pen.pointer_down(Vec2::new(380.0, 0.0)));
    assert!(pen.pointer_down(Vec2::new(340.0, 80.0)));
    assert!(
        !pen.pointer_down(Vec2::new(300.0, 0.0)),
        "clicking the first anchor closes the path, adding nothing"
    );
    assert!(pen.is_closed());
    let pen_path = pen.finish().expect("a closed path commits");
    let mut pen_object = VectorObject::new_path(pen_path.clone());
    pen_object.style = Style {
        fills: vec![Fill::solid(Rgba8::new(250, 250, 245, 255))],
        strokes: vec![Stroke {
            paint: Paint::Solid(Rgba8::new(20, 20, 20, 255)),
            width: 3.0,
            cap: LineCap::Round,
            join: LineJoin::Round,
            miter_limit: 4.0,
            dash: vec![8.0, 4.0],
        }],
        ..Style::empty()
    };
    pen_object.z_index = 2;
    let pen_id = pen_object.id;
    record(
        &mut history,
        &mut page,
        "Draw pen path",
        vec![Change::InsertObject { object: pen_object }],
    );

    // 5) Node editing: add a node on the nearest segment, drag it and
    // convert it to smooth.
    let mut session = NodeEditSession::new(&pen_path).expect("the pen path edits");
    let added = session
        .add_node_at(Vec2::new(340.0, 40.0))
        .expect("a node lands on the nearest segment");
    assert_eq!(session.selection(), Some(added), "the new node is selected");
    assert_eq!(session.node_count(), 4);
    assert!(session.move_selected(Vec2::new(6.0, 4.0)));
    assert!(session.convert_selected(NodeKind::Smooth));
    let edited_path = session.path();
    assert_ne!(edited_path, pen_path, "editing changes the geometry");
    record(
        &mut history,
        &mut page,
        "Edit nodes",
        vec![Change::SetPath {
            id: pen_id,
            to: edited_path,
        }],
    );

    // 6) Gradient mesh (mesh tool).
    let mesh_bounds = Rect::new(260.0, 120.0, 120.0, 80.0);
    let mesh = mesh_from_rect_colored(&mesh_bounds, 2, 2, |u, v| {
        if u + v < 0.5 {
            Rgba8::new(230, 60, 60, 255)
        } else if u + v < 1.5 {
            Rgba8::new(60, 230, 120, 255)
        } else {
            Rgba8::new(60, 120, 230, 255)
        }
    });
    let mut mesh_object = VectorObject::new_path(rect_path(&mesh_bounds));
    mesh_object.style = Style {
        fills: vec![Fill {
            paint: Paint::Mesh(mesh),
            ..Fill::solid(Rgba8::new(0, 0, 0, 255))
        }],
        ..Style::empty()
    };
    mesh_object.z_index = 3;
    record(
        &mut history,
        &mut page,
        "Add mesh",
        vec![Change::InsertObject {
            object: mesh_object,
        }],
    );

    // 7) Centered text placed with a transform (typography tool).
    let spec = TextSpec::new("Inkfinity", 24.0)
        .with_font("Inter, Ink Matrix")
        .with_align(TextAlign::Center);
    let mut text = text_object(spec);
    text.transform = Affine::translation(320.0, 240.0);
    text.z_index = 4;
    let text_id = text.id;
    record(
        &mut history,
        &mut page,
        "Add text",
        vec![Change::InsertObject { object: text }],
    );

    // 8) Freehand stroke through the input pipeline (smoothed + fitted).
    let wave: Vec<Vec2> = (0..=8)
        .map(|i| {
            let t = f64::from(i);
            Vec2::new(520.0 + 20.0 * t, 340.0 + 28.0 * (t * 0.8).sin())
        })
        .collect();
    let mut builder = StrokeBuilder::new(StrokeConfig::default());
    builder.begin(1, StrokeSample::new(wave[0], 0.5));
    for sample in &wave[1..] {
        assert!(builder.extend(1, StrokeSample::new(*sample, 0.6)));
    }
    let stroke = builder
        .finish(&Viewport::DEFAULT, 800.0, 600.0)
        .expect("a stroke with real travel finishes");
    assert!(!stroke.is_dot(), "a 160 px wave is no tap");
    let mut stroke_object = VectorObject::new_path(stroke.path().clone());
    stroke_object.style = Style::stroked(Rgba8::new(15, 15, 60, 255), 2.5);
    stroke_object.z_index = 5;
    record(
        &mut history,
        &mut page,
        "Draw stroke",
        vec![Change::InsertObject {
            object: stroke_object,
        }],
    );

    let final_page = page.clone();

    // --- T8.1: every tool's output lives in the scene. ---
    assert_eq!(page.scene.len(), 5, "the union consumed the ellipse");
    let mut has_text = false;
    let mut has_mesh = false;
    let mut has_gradient = false;
    let mut has_dash = false;
    for object in page.scene.objects() {
        has_text |= matches!(object.kind, ObjectKind::Text { .. });
        for fill in &object.style.fills {
            has_mesh |= matches!(fill.paint, Paint::Mesh(_));
            has_gradient |= matches!(fill.paint, Paint::LinearGradient(_));
        }
        for stroke in &object.style.strokes {
            has_dash |= !stroke.dash.is_empty();
        }
    }
    assert!(
        has_text && has_mesh && has_gradient && has_dash,
        "text, mesh, gradient and dashes are all present"
    );
    assert_eq!(
        page.scene.get(rect.id).expect("union rect").path,
        union_path,
        "the boolean result persisted in the model (T8.2)"
    );

    // --- Render: all five objects submit and produce geometry. ---
    let renderer = FrameRenderer::default();
    let surface = SurfaceSize::new(800.0, 600.0);
    let plan = renderer.plan(&page, surface);
    assert_eq!(plan.stats.submitted_objects, 5);
    assert!(plan.stats.triangles > 0);
    assert!(
        plan.batches
            .iter()
            .any(|batch| !batch.mesh.vertices.is_empty())
    );

    // --- Export readiness: the mesh flattens, the text outlines. ---
    let mesh_paint = page
        .scene
        .objects()
        .iter()
        .find_map(|object| {
            object
                .style
                .fills
                .iter()
                .find_map(|fill| match &fill.paint {
                    Paint::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
        })
        .expect("the mesh fill is in the scene");
    assert_eq!(
        flatten_mesh(mesh_paint).len(),
        8,
        "a 2x2 mesh flattens to 8 export triangles"
    );
    let stored_text = page.scene.get(text_id).expect("text object");
    assert!(
        to_outlines(stored_text).is_some(),
        "text converts to outlines for export"
    );

    // --- T8.2: byte-faithful persistence, bit-identical replays. ---
    store.save_page(&page).expect("save page");
    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    let loaded = reopened.load_page(notebook.id, page.id).expect("load page");
    assert_eq!(
        loaded, page,
        "the finished artwork round-trips byte-faithfully"
    );
    let reopened_plan = renderer.plan(&loaded, surface);
    assert_eq!(
        reopened_plan.batches, plan.batches,
        "reopened artwork draws bit-identically"
    );

    // --- T8.3: two full undo -> empty -> redo -> artwork cycles. ---
    assert_eq!(history.undo_len(), 8, "one transaction per tool step");
    assert_eq!(history.undo_label(), Some("Draw stroke"));
    for _ in 0..2 {
        while history.can_undo() {
            assert!(history.undo(&mut page).expect("undo").is_some());
        }
        assert_eq!(page, empty, "full undo restores the pristine page exactly");
        while history.can_redo() {
            assert!(history.redo(&mut page).expect("redo").is_some());
        }
        assert_eq!(
            page, final_page,
            "full redo restores the finished artwork exactly"
        );
    }
    assert_eq!(
        page.scene.get(rect.id).expect("union rect").path,
        union_path,
        "the boolean result survives the undo/redo cycles"
    );
    let cycled_plan = renderer.plan(&page, surface);
    assert_eq!(
        cycled_plan.batches, plan.batches,
        "post-cycle draw data is bit-identical"
    );
}
