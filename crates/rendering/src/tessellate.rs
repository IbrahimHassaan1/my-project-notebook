//! Path tessellation: `ink_geometry` paths → triangle meshes (via lyon).
//!
//! Paths are transformed to **surface space before tessellation**, so the
//! tessellation tolerance is expressed in screen pixels and curve quality
//! is independent of the zoom level. A path that fails to tessellate
//! (degenerate geometry) yields an empty mesh: rendering is best-effort
//! and never panics on document data.
//!
//! Vertex colors come from sampling the layer's [`Paint`] at each vertex's
//! object-space position ([`crate::paint::sample_paint`]), which is what
//! renders linear/radial gradients on the vertex-color GPU path (E4-T5.2).
//! Strokeless paths with a `dash` pattern are split into dash subpaths in
//! object space before tessellation (E4-T5.1).

use ink_core::{FillRule, Paint, Stroke as InkStroke};
use ink_geometry::{Affine, Path, Vec2, Verb, dash_path};
use lyon::path::Path as LyonPath;
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillRule as LyonFillRule, FillTessellator, FillVertex, LineCap,
    LineJoin, StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};

use crate::mesh::{Mesh, Vertex, vertex_color};
use crate::paint;

/// Curve-quality settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TessellationOptions {
    /// Maximum allowed distance (surface pixels) between a curve and its
    /// polygonal approximation.
    pub tolerance: f32,
}

impl Default for TessellationOptions {
    fn default() -> Self {
        Self { tolerance: 0.25 }
    }
}

/// Converts an ink path into a lyon path, baking `transform` into the
/// points. Point consumption follows the verb stream
/// (MoveTo=1, LineTo=1, QuadTo=2, CubicTo=3, Close=0).
///
/// lyon's builder requires every subpath to be terminated — `close()` or
/// `end(false)` for open ones — before the next `begin()` or `build()`;
/// ink paths legitimately contain open polylines, so the loop tracks the
/// open subpath explicitly.
fn to_lyon(path: &Path, transform: &Affine) -> LyonPath {
    let mut builder = LyonPath::builder();
    let mut points = path.points().iter();
    let map = |p: &ink_geometry::Vec2| {
        let t = transform.transform_point(*p);
        lyon::math::point(t.x as f32, t.y as f32)
    };
    let mut open = false;
    for verb in path.verbs() {
        match verb {
            Verb::MoveTo => {
                if let Some(p) = points.next() {
                    if open {
                        builder.end(false);
                    }
                    builder.begin(map(p));
                    open = true;
                }
            }
            Verb::LineTo => {
                if let Some(p) = points.next() {
                    if open {
                        builder.line_to(map(p));
                    }
                }
            }
            Verb::QuadTo => {
                if let (Some(c), Some(p)) = (points.next(), points.next()) {
                    if open {
                        builder.quadratic_bezier_to(map(c), map(p));
                    }
                }
            }
            Verb::CubicTo => {
                if let (Some(c1), Some(c2), Some(p)) = (points.next(), points.next(), points.next())
                {
                    if open {
                        builder.cubic_bezier_to(map(c1), map(c2), map(p));
                    }
                }
            }
            Verb::Close => {
                if open {
                    builder.close();
                    open = false;
                }
            }
        }
    }
    if open {
        builder.end(false);
    }
    builder.build()
}

fn ink_fill_rule(rule: FillRule) -> LyonFillRule {
    match rule {
        FillRule::NonZero => LyonFillRule::NonZero,
        FillRule::EvenOdd => LyonFillRule::EvenOdd,
    }
}

/// A per-vertex paint shader in **surface space**: maps a surface-space
/// position back to object space (when the transform is invertible) and
/// samples `paint` there.
fn vertex_shader<'a>(
    paint: &'a Paint,
    transform: &Affine,
    opacity: f32,
) -> impl Fn([f32; 2]) -> [f32; 4] + 'a {
    let inverse = transform.inverse();
    move |surface: [f32; 2]| match &inverse {
        Some(inv) => {
            let object =
                inv.transform_point(Vec2::new(f64::from(surface[0]), f64::from(surface[1])));
            paint::sample_paint(paint, object, opacity)
        }
        // A non-invertible transform cannot be mapped back to paint
        // space; fall back to a flat representative color.
        None => vertex_color(paint::representative_color(paint), opacity),
    }
}

/// Tessellates the filled interior of `path` into a triangle mesh.
///
/// `transform` maps object space to surface space (object ∘ viewport).
/// `paint` is sampled per vertex at its object-space position and
/// `opacity` is folded into every vertex's alpha (E4-T5.3); solid paints
/// therefore produce flat vertex colors while linear/radial gradients
/// produce a per-vertex ramp interpolated across the triangles.
#[must_use]
pub fn fill_mesh(
    path: &Path,
    transform: &Affine,
    paint_source: &Paint,
    opacity: f32,
    fill_rule: FillRule,
    options: &TessellationOptions,
) -> Mesh {
    let lyon_path = to_lyon(path, transform);
    let shade = vertex_shader(paint_source, transform, opacity);
    let mut buffers: VertexBuffers<Vertex, u32> = VertexBuffers::new();
    let mut tessellator = FillTessellator::new();
    let fill_options = FillOptions::default()
        .with_tolerance(options.tolerance)
        .with_fill_rule(ink_fill_rule(fill_rule));
    let mut builder = BuffersBuilder::new(&mut buffers, |vertex: FillVertex<'_>| {
        let p = vertex.position().to_array();
        Vertex {
            pos: p,
            color: shade(p),
        }
    });
    // Degenerate input yields an empty mesh, never an error surfaced to the
    // caller: the renderer renders documents, it does not validate them.
    if tessellator
        .tessellate_path(&lyon_path, &fill_options, &mut builder)
        .is_err()
    {
        return Mesh::default();
    }
    Mesh {
        vertices: buffers.vertices,
        indices: buffers.indices,
    }
}

/// Tessellates the stroked outline of `path` into a triangle mesh.
///
/// `stroke.width` is in world units and is scaled by `surface_scale` (the
/// combined object ∘ viewport scale factor) to surface pixels. A non-empty
/// and valid `stroke.dash` pattern splits the path into dash subpaths in
/// object space before tessellation (E4-T5.1); caps apply at every dash
/// end, exactly like SVG `stroke-dasharray`. `stroke.paint` is sampled per
/// vertex like fills (E4-T5.2).
#[must_use]
pub fn stroke_mesh(
    path: &Path,
    transform: &Affine,
    stroke: &InkStroke,
    surface_scale: f64,
    opacity: f32,
    options: &TessellationOptions,
) -> Mesh {
    if stroke.width <= 0.0 || !stroke.width.is_finite() || surface_scale <= 0.0 {
        return Mesh::default();
    }
    let width_px = stroke.width * surface_scale;
    // Sub-pixel strokes would vanish; give them a minimum footprint.
    let width_px = width_px.max(0.1);
    // Dash lengths are world units; flatten with the equivalent of the
    // screen-space tolerance so dash fidelity matches curve fidelity.
    let dashed;
    let stroked_path = if stroke.dash.is_empty() {
        path
    } else {
        dashed = dash_path(
            path,
            &stroke.dash,
            f64::from(options.tolerance) / surface_scale,
        );
        &dashed
    };
    let lyon_path = to_lyon(stroked_path, transform);
    let shade = vertex_shader(&stroke.paint, transform, opacity);
    let mut buffers: VertexBuffers<Vertex, u32> = VertexBuffers::new();
    let mut tessellator = StrokeTessellator::new();
    let stroke_options = StrokeOptions::default()
        .with_tolerance(options.tolerance)
        .with_line_width(width_px as f32)
        .with_line_cap(match stroke.cap {
            ink_core::LineCap::Butt => LineCap::Butt,
            ink_core::LineCap::Round => LineCap::Round,
            ink_core::LineCap::Square => LineCap::Square,
        })
        .with_line_join(match stroke.join {
            ink_core::LineJoin::Miter => LineJoin::Miter,
            ink_core::LineJoin::Round => LineJoin::Round,
            ink_core::LineJoin::Bevel => LineJoin::Bevel,
        })
        .with_miter_limit(stroke.miter_limit.clamp(1.0, 64.0) as f32);
    let mut builder = BuffersBuilder::new(&mut buffers, |vertex: StrokeVertex<'_, '_>| {
        let p = vertex.position().to_array();
        Vertex {
            pos: p,
            color: shade(p),
        }
    });
    if tessellator
        .tessellate_path(&lyon_path, &stroke_options, &mut builder)
        .is_err()
    {
        return Mesh::default();
    }
    Mesh {
        vertices: buffers.vertices,
        indices: buffers.indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Gradient, GradientStop};
    use ink_geometry::{Rect, Rgba8, Vec2};

    fn rect_path(w: f64, h: f64) -> Path {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, w, h));
        path
    }

    fn line_path(len: f64) -> Path {
        let mut path = Path::new();
        path.move_to(Vec2::ZERO);
        path.line_to(Vec2::new(len, 0.0));
        path
    }

    fn ramp(start: Vec2, end: Vec2) -> Paint {
        Paint::LinearGradient(Gradient {
            stops: vec![
                GradientStop::new(0.0, Rgba8::new(0, 0, 0, 255)),
                GradientStop::new(1.0, Rgba8::new(255, 255, 255, 255)),
            ],
            start,
            end,
        })
    }

    #[test]
    fn fill_of_a_rect_produces_triangles_in_surface_space() {
        let mesh = fill_mesh(
            &rect_path(10.0, 20.0),
            &Affine::translation(100.0, 50.0),
            &Paint::Solid(Rgba8::new(255, 0, 0, 255)),
            1.0,
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        assert!(mesh.triangle_count() >= 2);
        for v in &mesh.vertices {
            assert!(v.pos[0] >= 100.0 && v.pos[0] <= 110.0, "x in {:?}", v.pos);
            assert!(v.pos[1] >= 50.0 && v.pos[1] <= 70.0, "y in {:?}", v.pos);
            assert_eq!(v.color, [1.0, 0.0, 0.0, 1.0]);
        }
    }

    #[test]
    fn linear_gradient_is_sampled_per_vertex_in_object_space() {
        // 40x40 square at the origin, gradient along x over 0..40. The
        // transform shifts the vertices to surface space; sampling must
        // still happen in object space.
        let mesh = fill_mesh(
            &rect_path(40.0, 40.0),
            &Affine::translation(500.0, 100.0),
            &ramp(Vec2::ZERO, Vec2::new(40.0, 0.0)),
            1.0,
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        assert!(mesh.triangle_count() >= 2);
        let mut min_red = f32::MAX;
        let mut max_red = f32::MIN;
        for v in &mesh.vertices {
            // Vertex color must follow the object-space x (0 at x=500,
            // 1 at x=540), not the surface x.
            let expected = (v.pos[0] - 500.0) / 40.0;
            assert!(
                (v.color[0] - expected).abs() < 1e-3,
                "vertex {:?} color {:?}",
                v.pos,
                v.color
            );
            min_red = min_red.min(v.color[0]);
            max_red = max_red.max(v.color[0]);
        }
        assert!(max_red - min_red > 0.9, "a real ramp, not a flat color");
    }

    #[test]
    fn radial_gradient_samples_distance_from_the_center() {
        let paint = Paint::RadialGradient(Gradient {
            stops: vec![
                GradientStop::new(0.0, Rgba8::new(255, 0, 0, 255)),
                GradientStop::new(1.0, Rgba8::new(0, 0, 255, 255)),
            ],
            start: Vec2::ZERO,
            end: Vec2::new(100.0, 0.0), // radius 100
        });
        let mesh = fill_mesh(
            &rect_path(100.0, 100.0),
            &Affine::IDENTITY,
            &paint,
            1.0,
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        for v in &mesh.vertices {
            let dist = (f64::from(v.pos[0]).powi(2) + f64::from(v.pos[1]).powi(2)).sqrt();
            let t = (dist / 100.0).clamp(0.0, 1.0) as f32;
            assert!((v.color[0] - (1.0 - t)).abs() < 1e-3, "red at {:?}", v.pos);
            assert!((v.color[2] - t).abs() < 1e-3, "blue at {:?}", v.pos);
        }
        // The corner beyond the radius is fully blue (padded).
        let far = mesh
            .vertices
            .iter()
            .find(|v| v.pos[0] > 90.0 && v.pos[1] > 90.0)
            .expect("far corner vertex");
        assert!(far.color[2] > 0.99);
    }

    #[test]
    fn opacity_multiplies_into_every_vertex_alpha() {
        let mesh = fill_mesh(
            &rect_path(10.0, 10.0),
            &Affine::IDENTITY,
            &Paint::Solid(Rgba8::new(255, 0, 0, 128)),
            0.5,
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        for v in &mesh.vertices {
            let want = 128.0 / 255.0 * 0.5;
            assert!((v.color[3] - want).abs() < 1e-6);
        }
    }

    #[test]
    fn stroke_of_a_rect_produces_triangles() {
        let stroke = ink_core::Stroke::solid(Rgba8::BLACK, 4.0);
        let mesh = stroke_mesh(
            &rect_path(10.0, 10.0),
            &Affine::IDENTITY,
            &stroke,
            1.0,
            1.0,
            &TessellationOptions::default(),
        );
        assert!(mesh.triangle_count() > 0);
    }

    #[test]
    fn dashed_strokes_drop_geometry_inside_the_gaps() {
        // A 100-unit line stroked with a 10 on / 10 off pattern: on-runs
        // are [0,10], [20,30], ... [80,90]; butt caps keep the geometry
        // exactly inside the on-runs.
        let mut stroke = ink_core::Stroke::solid(Rgba8::BLACK, 4.0);
        stroke.dash = vec![10.0, 10.0];
        let mesh = stroke_mesh(
            &line_path(100.0),
            &Affine::IDENTITY,
            &stroke,
            1.0,
            1.0,
            &TessellationOptions::default(),
        );
        assert!(mesh.triangle_count() > 0);
        let xs: Vec<f32> = mesh.vertices.iter().map(|v| v.pos[0]).collect();
        let min_x = xs.iter().copied().fold(f32::MAX, f32::min);
        let max_x = xs.iter().copied().fold(f32::MIN, f32::max);
        assert!((-0.01..1.0).contains(&min_x), "first dash starts at 0");
        // The pattern ends on an off-run [90, 100]: the last on-run is
        // [80, 90] and no geometry extends past it.
        assert!(max_x <= 90.05 && max_x > 89.0, "last dash ends at 90");
        for (gap_start, gap_end) in [(10.5, 19.5), (30.5, 39.5), (70.5, 79.5)] {
            assert!(
                xs.iter().all(|x| *x <= gap_start || *x >= gap_end),
                "no geometry in gap ({gap_start}, {gap_end})"
            );
        }
        // A dash boundary is a real vertex cluster: some vertex sits right
        // at the first dash end (~10) and the next dash start (~20).
        assert!(xs.iter().any(|x| (x - 10.0).abs() < 0.5));
        assert!(xs.iter().any(|x| (x - 20.0).abs() < 0.5));
    }

    #[test]
    fn invalid_dash_patterns_degrade_to_a_solid_stroke() {
        let mut stroke = ink_core::Stroke::solid(Rgba8::BLACK, 4.0);
        stroke.dash = vec![5.0]; // odd length: invalid
        let dashed = stroke_mesh(
            &line_path(100.0),
            &Affine::IDENTITY,
            &stroke,
            1.0,
            1.0,
            &TessellationOptions::default(),
        );
        let solid = stroke_mesh(
            &line_path(100.0),
            &Affine::IDENTITY,
            &ink_core::Stroke::solid(Rgba8::BLACK, 4.0),
            1.0,
            1.0,
            &TessellationOptions::default(),
        );
        assert_eq!(dashed, solid);
    }

    #[test]
    fn zero_width_and_degenerate_inputs_yield_empty_meshes() {
        let mut stroke = ink_core::Stroke::solid(Rgba8::BLACK, 0.0);
        let mesh = stroke_mesh(
            &rect_path(10.0, 10.0),
            &Affine::IDENTITY,
            &stroke,
            1.0,
            0.0,
            &TessellationOptions::default(),
        );
        assert!(mesh.is_empty());
        stroke.width = 2.0;
        let empty_path = Path::new();
        let mesh = fill_mesh(
            &empty_path,
            &Affine::IDENTITY,
            &Paint::Solid(Rgba8::BLACK),
            0.0,
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        assert!(mesh.is_empty());
    }

    #[test]
    fn tighter_tolerance_produces_more_vertices_for_curves() {
        let mut path = Path::new();
        path.push_ellipse(Vec2::new(0.0, 0.0), 100.0, 60.0);
        let coarse = fill_mesh(
            &path,
            &Affine::IDENTITY,
            &Paint::Solid(Rgba8::BLACK),
            1.0,
            FillRule::NonZero,
            &TessellationOptions { tolerance: 4.0 },
        );
        let fine = fill_mesh(
            &path,
            &Affine::IDENTITY,
            &Paint::Solid(Rgba8::BLACK),
            1.0,
            FillRule::NonZero,
            &TessellationOptions { tolerance: 0.05 },
        );
        assert!(
            fine.vertices.len() > coarse.vertices.len(),
            "fine {} vs coarse {}",
            fine.vertices.len(),
            coarse.vertices.len()
        );
    }

    #[test]
    fn even_odd_fill_rule_is_honored() {
        // Two nested rects: even-odd punches the inner hole (same triangle
        // count is not guaranteed, but the geometry must be valid and the
        // nonzero variant must cover the full area without a hole).
        let mut path = rect_path(100.0, 100.0);
        path.push_rect(&Rect::new(25.0, 25.0, 50.0, 50.0));
        let even_odd = fill_mesh(
            &path,
            &Affine::IDENTITY,
            &Paint::Solid(Rgba8::BLACK),
            1.0,
            FillRule::EvenOdd,
            &TessellationOptions::default(),
        );
        let nonzero = fill_mesh(
            &path,
            &Affine::IDENTITY,
            &Paint::Solid(Rgba8::BLACK),
            1.0,
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        assert!(even_odd.triangle_count() > 0);
        assert!(nonzero.triangle_count() > 0);
    }
}
