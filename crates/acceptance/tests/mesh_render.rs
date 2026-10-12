//! E4-T6 acceptance: mesh gradients authored with the tools render through
//! the bilinear sampler, flatten per the SVG-subset contract, and survive
//! the storage round trip bit-exactly.
//!
//! Flow: create a 2x2 mesh over a 40x40 square with a bilinear color field
//! (`ink_tools::mesh_from_rect_colored`), edit control points (recolor a
//! corner, move the center vertex), render a frame, flatten the mesh for
//! export, then save -> reopen -> replan and compare draw data byte for
//! byte.

use ink_core::{Fill, FillRule, MeshGradient, NotebookId, Page, Paint, Style, VectorObject};
use ink_geometry::{Path, Rect, Rgba8, Vec2};
use ink_rendering::{FrameRenderer, SurfaceSize, flatten_mesh};
use ink_storage::NotebookStore;
use ink_tools::{mesh_from_rect_colored, move_vertex, set_vertex_color};

/// A bilinear field: red ramps 0..255 left-to-right, green 0..255
/// top-to-bottom, constant mid blue.
fn color_field(u: f64, v: f64) -> Rgba8 {
    Rgba8::new((u * 255.0) as u8, (v * 255.0) as u8, 128, 255)
}

/// The rounded per-channel average of three colors — recomputed here to
/// check the flattened output against the model.
fn average(colors: [Rgba8; 3]) -> Rgba8 {
    let channel = |values: [u8; 3]| {
        ((u32::from(values[0]) + u32::from(values[1]) + u32::from(values[2]) + 1) / 3) as u8
    };
    Rgba8::new(
        channel([colors[0].r, colors[1].r, colors[2].r]),
        channel([colors[0].g, colors[1].g, colors[2].g]),
        channel([colors[0].b, colors[1].b, colors[2].b]),
        channel([colors[0].a, colors[1].a, colors[2].a]),
    )
}

/// Builds the mesh (with edits) and the path object carrying it.
fn mesh_object() -> (VectorObject, MeshGradient) {
    let mut mesh = mesh_from_rect_colored(&Rect::new(0.0, 0.0, 40.0, 40.0), 2, 2, color_field);
    // Control-point edits the renderer must see: the (0,0) corner gets a
    // unique color and the center vertex moves off the regular grid.
    assert!(set_vertex_color(
        &mut mesh,
        0,
        0,
        Rgba8::new(10, 20, 30, 255)
    ));
    assert!(move_vertex(&mut mesh, 1, 1, Vec2::new(30.0, 20.0)));

    let mut path = Path::new();
    path.push_rect(&Rect::new(0.0, 0.0, 40.0, 40.0));
    let mut object = VectorObject::new_path(path);
    object.style = Style {
        fills: vec![Fill {
            paint: Paint::Mesh(mesh.clone()),
            opacity: 1.0,
            fill_rule: FillRule::NonZero,
        }],
        ..Style::empty()
    };
    (object, mesh)
}

#[test]
fn mesh_artwork_samples_bilinearly_flattens_and_round_trips_bit_exactly() {
    let (object, mesh) = mesh_object();
    let mut page = Page::new(NotebookId::new(), "Mesh artwork");
    page.scene.insert(object);

    let renderer = FrameRenderer::default();
    let surface = SurfaceSize::new(800.0, 600.0);
    let plan = renderer.plan(&page, surface);
    assert_eq!(plan.stats.submitted_objects, 1);
    assert_eq!(plan.batches.len(), 1);
    let vertices = &plan.batches[0].mesh.vertices;
    assert!(!vertices.is_empty());

    // Default viewport (center 0,0, zoom 1) at 800x600 maps the world
    // origin to surface (400, 300); a fill keeps a vertex exactly on each
    // object corner, so the corner colors are directly checkable. A
    // representative-color fallback would paint one flat color everywhere.
    let corner = |x: f32, y: f32| {
        vertices
            .iter()
            .find(|v| v.pos == [x, y])
            .unwrap_or_else(|| panic!("missing corner vertex at ({x}, {y})"))
    };
    let near = |got: f32, want: f32| (got - want).abs() < 1e-6;
    let c00 = corner(400.0, 300.0); // object (0,0) — the edited corner
    let c11 = corner(440.0, 340.0); // object (40,40) — far field end
    assert!(
        near(c00.color[0], 10.0 / 255.0)
            && near(c00.color[1], 20.0 / 255.0)
            && near(c00.color[2], 30.0 / 255.0),
        "edited corner color, got {:?}",
        c00.color
    );
    assert!(
        near(c11.color[0], 1.0) && near(c11.color[1], 1.0) && near(c11.color[2], 128.0 / 255.0),
        "sampled field corner color, got {:?}",
        c11.color
    );
    let min_r = vertices.iter().map(|v| v.color[0]).fold(f32::MAX, f32::min);
    let max_r = vertices.iter().map(|v| v.color[0]).fold(f32::MIN, f32::max);
    assert!(
        min_r < 0.05 && max_r > 0.95,
        "the full red range proves real grid sampling"
    );
    for v in vertices {
        assert!(near(v.color[3], 1.0), "fill is opaque");
    }

    // SVG-subset contract: two triangles per cell, row-major, each with
    // the rounded per-vertex-averaged fill of its corner colors.
    let flattened = flatten_mesh(&mesh);
    assert_eq!(flattened.len(), 8, "4 cells x 2 triangles");
    let vertex_color_at = |p: Vec2| {
        mesh.vertices
            .iter()
            .find(|v| v.pos == p)
            .map(|v| v.color)
            .unwrap_or_else(|| panic!("no mesh vertex at {p:?}"))
    };
    for triangle in &flattened {
        let colors = [
            vertex_color_at(triangle.points[0]),
            vertex_color_at(triangle.points[1]),
            vertex_color_at(triangle.points[2]),
        ];
        assert_eq!(
            triangle.color,
            average(colors),
            "averaged fill for {triangle:?}"
        );
    }
    // First cell's first triangle: the corner-00 -> corner-11 diagonal form.
    assert_eq!(flattened[0].points[0], Vec2::ZERO);
    assert_eq!(flattened[0].points[1], Vec2::new(20.0, 0.0));
    assert_eq!(flattened[0].points[2], Vec2::new(30.0, 20.0));

    // Storage round trip: model equality and bit-identical draw data.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store.create_notebook("Mesh").expect("create notebook");
    page.notebook_id = notebook.id;
    store.save_page(&page).expect("save page");
    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    let loaded = reopened.load_page(notebook.id, page.id).expect("load page");
    assert_eq!(loaded, page, "mesh artwork round-trips byte-faithfully");

    let replanned = renderer.plan(&loaded, surface);
    assert_eq!(
        replanned.batches, plan.batches,
        "reopened mesh art must produce bit-identical draw data"
    );
    assert_eq!(replanned.stats.vertices, plan.stats.vertices);
    assert_eq!(replanned.stats.triangles, plan.stats.triangles);
}
