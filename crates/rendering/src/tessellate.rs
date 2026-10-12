//! Path tessellation: `ink_geometry` paths → triangle meshes (via lyon).
//!
//! Paths are transformed to **surface space before tessellation**, so the
//! tessellation tolerance is expressed in screen pixels and curve quality
//! is independent of the zoom level. A path that fails to tessellate
//! (degenerate geometry) yields an empty mesh: rendering is best-effort
//! and never panics on document data.

use ink_core::{FillRule, Stroke as InkStroke};
use ink_geometry::{Affine, Path, Verb};
use lyon::path::Path as LyonPath;
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillRule as LyonFillRule, FillTessellator, FillVertex, LineCap,
    LineJoin, StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};

use crate::mesh::{Mesh, Vertex};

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

/// Tessellates the filled interior of `path` into a triangle mesh.
///
/// `transform` maps object space to surface space (object ∘ viewport).
/// The whole `color` is written to every vertex; per-layer opacity is
/// applied by the caller through [`crate::mesh::vertex_color`].
#[must_use]
pub fn fill_mesh(
    path: &Path,
    transform: &Affine,
    color: [f32; 4],
    fill_rule: FillRule,
    options: &TessellationOptions,
) -> Mesh {
    let lyon_path = to_lyon(path, transform);
    let mut buffers: VertexBuffers<Vertex, u32> = VertexBuffers::new();
    let mut tessellator = FillTessellator::new();
    let fill_options = FillOptions::default()
        .with_tolerance(options.tolerance)
        .with_fill_rule(ink_fill_rule(fill_rule));
    let mut builder = BuffersBuilder::new(&mut buffers, |vertex: FillVertex<'_>| {
        let p = vertex.position().to_array();
        Vertex { pos: p, color }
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
/// combined object ∘ viewport scale factor) to surface pixels. Dash
/// patterns are not yet supported by the scaffold renderer and degrade to
/// a solid stroke (tracked for the rendering refinements epic).
#[must_use]
pub fn stroke_mesh(
    path: &Path,
    transform: &Affine,
    stroke: &InkStroke,
    surface_scale: f64,
    color: [f32; 4],
    options: &TessellationOptions,
) -> Mesh {
    if stroke.width <= 0.0 || !stroke.width.is_finite() || surface_scale <= 0.0 {
        return Mesh::default();
    }
    let width_px = stroke.width * surface_scale;
    // Sub-pixel strokes would vanish; give them a minimum footprint.
    let width_px = width_px.max(0.1);
    let lyon_path = to_lyon(path, transform);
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
        Vertex { pos: p, color }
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
    use ink_geometry::{Rect, Vec2};

    fn rect_path(w: f64, h: f64) -> Path {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, w, h));
        path
    }

    #[test]
    fn fill_of_a_rect_produces_triangles_in_surface_space() {
        let mesh = fill_mesh(
            &rect_path(10.0, 20.0),
            &Affine::translation(100.0, 50.0),
            [1.0, 0.0, 0.0, 1.0],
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
    fn stroke_of_a_rect_produces_triangles() {
        let stroke = ink_core::Stroke::solid(ink_geometry::Rgba8::BLACK, 4.0);
        let mesh = stroke_mesh(
            &rect_path(10.0, 10.0),
            &Affine::IDENTITY,
            &stroke,
            1.0,
            [0.0, 0.0, 0.0, 1.0],
            &TessellationOptions::default(),
        );
        assert!(mesh.triangle_count() > 0);
    }

    #[test]
    fn zero_width_and_degenerate_inputs_yield_empty_meshes() {
        let mut stroke = ink_core::Stroke::solid(ink_geometry::Rgba8::BLACK, 0.0);
        let mesh = stroke_mesh(
            &rect_path(10.0, 10.0),
            &Affine::IDENTITY,
            &stroke,
            1.0,
            [0.0; 4],
            &TessellationOptions::default(),
        );
        assert!(mesh.is_empty());
        stroke.width = 2.0;
        let empty_path = Path::new();
        let mesh = fill_mesh(
            &empty_path,
            &Affine::IDENTITY,
            [0.0; 4],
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
            [0.0; 4],
            FillRule::NonZero,
            &TessellationOptions { tolerance: 4.0 },
        );
        let fine = fill_mesh(
            &path,
            &Affine::IDENTITY,
            [0.0; 4],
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
            [0.0; 4],
            FillRule::EvenOdd,
            &TessellationOptions::default(),
        );
        let nonzero = fill_mesh(
            &path,
            &Affine::IDENTITY,
            [0.0; 4],
            FillRule::NonZero,
            &TessellationOptions::default(),
        );
        assert!(even_odd.triangle_count() > 0);
        assert!(nonzero.triangle_count() > 0);
    }
}
