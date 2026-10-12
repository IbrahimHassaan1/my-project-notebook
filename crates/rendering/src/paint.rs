//! Paint sampling: turning [`Paint`] sources into vertex colors (E4-T5).
//!
//! The v1 GPU path is vertex-color only (`backend/wgpu_backend.rs`): there
//! are no textures and no fragment-shader gradient evaluation, so gradient
//! paints are sampled **per vertex at tessellation time** and interpolated
//! across the triangles by the rasterizer. Tessellation density therefore
//! controls gradient fidelity, exactly like curve fidelity.
//!
//! Coordinate space: gradient [`Gradient::start`] / [`Gradient::end`] are in
//! the object's local space — the same space as the path points and the
//! [`ink_core::MeshVertex`] positions — so sampling happens at each
//! vertex's object-space position, independent of the object transform.
//!
//! Mesh paints (E4-T6) sample their control-point grid **bilinearly** at
//! the same object-space positions (E4-T6.3); [`flatten_mesh`] provides
//! the SVG-subset export approximation for them (E4-T6.4, contract
//! `svg-subset.md` §4.2).

use ink_core::{Gradient, MeshGradient, Paint};
use ink_geometry::{Rgba8, Vec2};

/// Straight-alpha `f32` RGBA components of an 8-bit color.
fn rgba_f32(color: Rgba8) -> [f32; 4] {
    [
        f32::from(color.r) / 255.0,
        f32::from(color.g) / 255.0,
        f32::from(color.b) / 255.0,
        f32::from(color.a) / 255.0,
    ]
}

fn with_opacity(color: Rgba8, opacity: f32) -> [f32; 4] {
    let mut c = rgba_f32(color);
    c[3] *= opacity;
    c
}

/// The color a paint contributes without sampling: the paint's own solid
/// color, or a representative color for gradients (first stop / first mesh
/// vertex). Used for batch keys and as the fallback when a vertex cannot be
/// mapped into paint space.
#[must_use]
pub fn representative_color(paint: &Paint) -> Rgba8 {
    match paint {
        Paint::None => Rgba8::BLACK,
        Paint::Solid(color) => *color,
        Paint::LinearGradient(g) | Paint::RadialGradient(g) => {
            g.stops.first().map_or(Rgba8::BLACK, |stop| stop.color)
        }
        Paint::Mesh(mesh) => mesh_first_color(mesh),
    }
}

/// Samples `paint` at an object-space point, folding `opacity` into the
/// alpha channel (E4-T5.2, E4-T5.4).
///
/// - [`Paint::Solid`]: the solid color.
/// - [`Paint::LinearGradient`]: position along `start -> end`, clamped
///   (`pad` spread, the SVG default).
/// - [`Paint::RadialGradient`]: distance from `start` relative to the
///   radius `|end - start|`, clamped.
/// - Degenerate axes (zero length or radius) paint the last stop color,
///   matching the SVG degenerate-gradient rules.
/// - [`Paint::Mesh`](Paint::Mesh): bilinear blend of the surrounding
///   control-point colors, clamped to the grid hull (E4-T6.3);
///   degenerate or invalid grids fall back to the representative color.
///
/// Stops interpolate per channel with straight (non-premultiplied) alpha;
/// `opacity` multiplies the sampled alpha.
#[must_use]
pub fn sample_paint(paint: &Paint, point: Vec2, opacity: f32) -> [f32; 4] {
    let opacity = opacity.clamp(0.0, 1.0);
    match paint {
        Paint::None => [0.0; 4],
        Paint::Solid(color) => with_opacity(*color, opacity),
        Paint::LinearGradient(gradient) => {
            let axis = gradient.end - gradient.start;
            let len_sq = axis.length_sq();
            let t = if len_sq > 0.0 && len_sq.is_finite() {
                Some((point - gradient.start).dot(axis) / len_sq)
            } else {
                None
            };
            gradient_color(gradient, t, opacity)
        }
        Paint::RadialGradient(gradient) => {
            let radius = (gradient.end - gradient.start).length();
            let t = if radius > 0.0 && radius.is_finite() {
                Some((point - gradient.start).length() / radius)
            } else {
                None
            };
            gradient_color(gradient, t, opacity)
        }
        Paint::Mesh(mesh) => mesh_color(mesh, point, opacity),
    }
}

/// Samples the gradient ramp at `t`. `None` marks a degenerate axis and
/// paints the last stop (SVG rule).
fn gradient_color(gradient: &Gradient, t: Option<f64>, opacity: f32) -> [f32; 4] {
    let stops = &gradient.stops;
    if stops.is_empty() {
        // Invalid paint: render nothing rather than guessing a color.
        return [0.0; 4];
    }
    let Some(t) = t else {
        return with_opacity(stops[stops.len() - 1].color, opacity);
    };
    let t = t.clamp(0.0, 1.0);
    // Stops are ordered by contract: first hit before the leading offset,
    // then the bracketing pair, then the trailing stop.
    if t <= f64::from(stops[0].offset) {
        return with_opacity(stops[0].color, opacity);
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (a_offset, b_offset) = (f64::from(a.offset), f64::from(b.offset));
        if t <= b_offset {
            let span = b_offset - a_offset;
            let local = if span > 0.0 {
                ((t - a_offset) / span) as f32
            } else {
                1.0
            };
            let (ca, cb) = (rgba_f32(a.color), rgba_f32(b.color));
            let mut out = [0.0; 4];
            for i in 0..4 {
                out[i] = ca[i] + (cb[i] - ca[i]) * local;
            }
            out[3] *= opacity;
            return out;
        }
    }
    with_opacity(stops[stops.len() - 1].color, opacity)
}

/// The first vertex color of a mesh, or black for an empty vertex list —
/// the mesh paint's representative color.
fn mesh_first_color(mesh: &MeshGradient) -> Rgba8 {
    mesh.vertices
        .first()
        .map_or(Rgba8::BLACK, |vertex| vertex.color)
}

/// Samples a mesh paint at an object-space point (E4-T6.3).
///
/// The grid's first row and first column edges span an affine frame; the
/// point is expressed in grid fractions (clamped to the hull — `pad`
/// semantics like the gradients), then the four surrounding control-point
/// colors are blended bilinearly. Degenerate or invalid grids fall back
/// to the representative color; nothing here can panic on a hand-built
/// mesh.
fn mesh_color(mesh: &MeshGradient, point: Vec2, opacity: f32) -> [f32; 4] {
    let fallback = with_opacity(mesh_first_color(mesh), opacity);
    if !point.is_finite() || !mesh.is_valid() {
        return fallback;
    }
    let cols = mesh.cols as usize;
    let rows = mesh.rows as usize;
    let origin = mesh.vertices[0].pos;
    // Full-width right edge (row 0) and full-height bottom edge (column 0)
    // of the grid frame.
    let x_edge = mesh.vertices[cols].pos - origin;
    let y_edge = mesh.vertices[rows * (cols + 1)].pos - origin;
    let det = x_edge.x * y_edge.y - y_edge.x * x_edge.y;
    let scale = x_edge.length() * y_edge.length();
    if !det.is_finite() || det.abs() <= scale * 1e-12 {
        return fallback;
    }
    let d = point - origin;
    let u = (d.x * y_edge.y - y_edge.x * d.y) / det;
    let v = (x_edge.x * d.y - d.x * x_edge.y) / det;
    if !u.is_finite() || !v.is_finite() {
        return fallback;
    }
    // Grid coordinates in cell units, clamped onto the hull, then the
    // enclosing cell and the fractions inside it.
    let gc = u.clamp(0.0, 1.0) * cols as f64;
    let gr = v.clamp(0.0, 1.0) * rows as f64;
    let col = (gc.floor() as usize).min(cols - 1);
    let row = (gr.floor() as usize).min(rows - 1);
    let fu = gc - col as f64;
    let fv = gr - row as f64;
    let index = row * (cols + 1) + col;
    let corners = [
        mesh.vertices[index].color,
        mesh.vertices[index + 1].color,
        mesh.vertices[index + cols + 1].color,
        mesh.vertices[index + cols + 2].color,
    ];
    let weights = [
        (1.0 - fu) * (1.0 - fv),
        fu * (1.0 - fv),
        (1.0 - fu) * fv,
        fu * fv,
    ];
    let mut out = [0.0f32; 4];
    for (corner, weight) in corners.iter().zip(&weights) {
        let rgba = rgba_f32(*corner);
        for (channel, value) in out.iter_mut().zip(rgba) {
            *channel += value * *weight as f32;
        }
    }
    out[3] *= opacity;
    out
}

/// One triangle of a flattened mesh paint, in object space (E4-T6.4).
///
/// Produced by [`flatten_mesh`] for the SVG-subset approximation defined
/// in `specs/001-infinite-drawing-notebook/contracts/svg-subset.md` §4.2
/// (`EXP_MESH_PAINT_FLATTENED`): the caller maps [`Self::points`] through
/// the object transform (and, for export, the viewport) and emits one
/// `<path>` per triangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshTriangle {
    /// Corner positions, object space.
    pub points: [Vec2; 3],
    /// Solid fill: the rounded per-vertex average of the corner colors.
    pub color: Rgba8,
}

/// Flattens a mesh paint into object-space triangles: two per grid cell
/// (diagonal corner `00` to corner `11`), in row-major cell order, each
/// carrying its per-vertex-averaged solid color — the contract's
/// "approximate" export behavior for meshes. Invalid grids flatten to
/// nothing: broken data is not approximated.
#[must_use]
pub fn flatten_mesh(mesh: &MeshGradient) -> Vec<MeshTriangle> {
    if !mesh.is_valid() {
        return Vec::new();
    }
    let cols = mesh.cols as usize;
    let rows = mesh.rows as usize;
    let stride = cols + 1;
    let mut triangles = Vec::with_capacity(cols * rows * 2);
    for row in 0..rows {
        for col in 0..cols {
            let corner = row * stride + col;
            let v00 = mesh.vertices[corner];
            let v10 = mesh.vertices[corner + 1];
            let v01 = mesh.vertices[corner + stride];
            let v11 = mesh.vertices[corner + stride + 1];
            triangles.push(MeshTriangle {
                points: [v00.pos, v10.pos, v11.pos],
                color: average_color([v00.color, v10.color, v11.color]),
            });
            triangles.push(MeshTriangle {
                points: [v00.pos, v11.pos, v01.pos],
                color: average_color([v00.color, v11.color, v01.color]),
            });
        }
    }
    triangles
}

/// The per-channel average of three colors, rounded to the nearest value.
fn average_color(colors: [Rgba8; 3]) -> Rgba8 {
    let channel = |values: [u8; 3]| {
        let sum: u32 = values.iter().map(|v| u32::from(*v)).sum();
        ((sum + 1) / 3) as u8
    };
    Rgba8::new(
        channel([colors[0].r, colors[1].r, colors[2].r]),
        channel([colors[0].g, colors[1].g, colors[2].g]),
        channel([colors[0].b, colors[1].b, colors[2].b]),
        channel([colors[0].a, colors[1].a, colors[2].a]),
    )
}

#[cfg(test)]
mod tests {
    use super::{MeshTriangle, flatten_mesh, representative_color, sample_paint};
    use ink_core::{Gradient, GradientStop, MeshGradient, MeshVertex, Paint};
    use ink_geometry::{Rgba8, Vec2};

    fn ramp() -> Gradient {
        Gradient {
            stops: vec![
                GradientStop::new(0.0, Rgba8::new(0, 0, 0, 255)),
                GradientStop::new(1.0, Rgba8::new(255, 255, 255, 255)),
            ],
            start: Vec2::new(10.0, 0.0),
            end: Vec2::new(20.0, 0.0),
        }
    }

    fn assert_close(got: [f32; 4], want: [f32; 4]) {
        for i in 0..4 {
            assert!(
                (got[i] - want[i]).abs() < 1e-4,
                "channel {i}: got {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn solid_samples_are_flat_and_fold_opacity_into_alpha() {
        let paint = Paint::Solid(Rgba8::new(255, 128, 0, 200));
        let a = sample_paint(&paint, Vec2::ZERO, 1.0);
        let b = sample_paint(&paint, Vec2::new(999.0, -999.0), 1.0);
        assert_eq!(a, b, "solid is position-independent");
        assert_close(a, [1.0, 128.0 / 255.0, 0.0, 200.0 / 255.0]);
        let half = sample_paint(&paint, Vec2::ZERO, 0.5);
        assert!((half[3] - 200.0 / 255.0 * 0.5).abs() < 1e-6);
        assert_eq!(sample_paint(&Paint::None, Vec2::ZERO, 1.0), [0.0; 4]);
    }

    #[test]
    fn linear_ramp_projects_onto_the_axis_and_clamps() {
        let paint = Paint::LinearGradient(ramp());
        // Before the axis start and after the axis end: padded.
        assert_close(
            sample_paint(&paint, Vec2::new(0.0, 5.0), 1.0),
            [0.0, 0.0, 0.0, 1.0],
        );
        assert_close(
            sample_paint(&paint, Vec2::new(99.0, -5.0), 1.0),
            [1.0, 1.0, 1.0, 1.0],
        );
        // Midpoint of the axis, off-axis: the perpendicular offset is
        // ignored (projection onto the axis).
        let mid = sample_paint(&paint, Vec2::new(15.0, 123.0), 1.0);
        assert!((mid[0] - 0.5).abs() < 1e-4, "mid grey at the midpoint");
        // Quarter point.
        let quarter = sample_paint(&paint, Vec2::new(12.5, 0.0), 1.0);
        assert!((quarter[0] - 0.25).abs() < 1e-4);
    }

    #[test]
    fn radial_ramp_uses_distance_over_radius() {
        let mut gradient = ramp();
        gradient.start = Vec2::ZERO;
        gradient.end = Vec2::new(100.0, 0.0); // radius 100
        let paint = Paint::RadialGradient(gradient);
        assert_close(sample_paint(&paint, Vec2::ZERO, 1.0), [0.0, 0.0, 0.0, 1.0]);
        let mid = sample_paint(&paint, Vec2::new(50.0, 0.0), 1.0);
        assert!((mid[0] - 0.5).abs() < 1e-4);
        // Direction-independent: the same distance vertically.
        let mid_v = sample_paint(&paint, Vec2::new(0.0, -50.0), 1.0);
        assert!((mid_v[0] - 0.5).abs() < 1e-4);
        // Beyond the radius: padded to the last stop.
        assert_close(
            sample_paint(&paint, Vec2::new(1000.0, 0.0), 1.0),
            [1.0, 1.0, 1.0, 1.0],
        );
    }

    #[test]
    fn degenerate_and_deranged_gradients_do_not_panic() {
        // Zero-length linear axis: last stop (SVG rule).
        let mut flat = ramp();
        flat.end = flat.start;
        let paint = Paint::LinearGradient(flat);
        assert_close(
            sample_paint(&paint, Vec2::new(3.0, 4.0), 1.0),
            [1.0, 1.0, 1.0, 1.0],
        );

        // Zero radius radial: last stop too.
        let mut dot = ramp();
        dot.end = dot.start;
        let paint = Paint::RadialGradient(dot);
        assert_close(
            sample_paint(&paint, Vec2::new(3.0, 4.0), 1.0),
            [1.0, 1.0, 1.0, 1.0],
        );

        // Empty stop list: fully transparent (nothing to paint).
        let empty = Paint::LinearGradient(Gradient {
            stops: Vec::new(),
            start: Vec2::ZERO,
            end: Vec2::new(1.0, 0.0),
        });
        assert_eq!(sample_paint(&empty, Vec2::ZERO, 1.0), [0.0; 4]);

        // Single stop: that color everywhere.
        let single = Paint::RadialGradient(Gradient {
            stops: vec![GradientStop::new(0.5, Rgba8::new(7, 8, 9, 255))],
            start: Vec2::ZERO,
            end: Vec2::new(10.0, 0.0),
        });
        assert_close(
            sample_paint(&single, Vec2::new(500.0, 500.0), 1.0),
            [7.0 / 255.0, 8.0 / 255.0, 9.0 / 255.0, 1.0],
        );

        // Non-finite NaN sample point: no panics, well-defined output.
        let paint = Paint::LinearGradient(ramp());
        let nan = sample_paint(&paint, Vec2::new(f64::NAN, 0.0), 1.0);
        assert!(nan.iter().all(|c| c.is_finite()), "NaN input sanitized");
    }

    #[test]
    fn multi_stop_ramps_interpolate_between_neighbors() {
        let paint = Paint::LinearGradient(Gradient {
            stops: vec![
                GradientStop::new(0.0, Rgba8::new(255, 0, 0, 255)),
                GradientStop::new(0.5, Rgba8::new(0, 255, 0, 255)),
                GradientStop::new(1.0, Rgba8::new(0, 0, 255, 255)),
            ],
            start: Vec2::ZERO,
            end: Vec2::new(100.0, 0.0),
        });
        let mid = sample_paint(&paint, Vec2::new(50.0, 0.0), 1.0);
        assert_close(mid, [0.0, 1.0, 0.0, 1.0]);
        let quarter = sample_paint(&paint, Vec2::new(25.0, 0.0), 1.0);
        assert!(quarter[0] > 0.4 && quarter[0] < 0.6, "red-to-green blend");
        assert!(quarter[1] > 0.4 && quarter[1] < 0.6);
        assert!(quarter[2].abs() < 1e-4);
    }

    #[test]
    fn representative_color_prefers_the_first_stop() {
        assert_eq!(
            representative_color(&Paint::LinearGradient(ramp())),
            Rgba8::new(0, 0, 0, 255)
        );
        assert_eq!(
            representative_color(&Paint::Solid(Rgba8::new(1, 2, 3, 4))),
            Rgba8::new(1, 2, 3, 4)
        );
    }

    /// A 1x1 mesh over `10x10` with four distinct corner colors.
    fn quad_mesh() -> MeshGradient {
        MeshGradient {
            cols: 1,
            rows: 1,
            vertices: vec![
                MeshVertex {
                    pos: Vec2::ZERO,
                    color: Rgba8::new(255, 0, 0, 255),
                },
                MeshVertex {
                    pos: Vec2::new(10.0, 0.0),
                    color: Rgba8::new(0, 255, 0, 255),
                },
                MeshVertex {
                    pos: Vec2::new(0.0, 10.0),
                    color: Rgba8::new(0, 0, 255, 255),
                },
                MeshVertex {
                    pos: Vec2::new(10.0, 10.0),
                    color: Rgba8::new(255, 255, 255, 255),
                },
            ],
        }
    }

    #[test]
    fn mesh_sampling_blends_the_grid_bilinearly() {
        let paint = Paint::Mesh(quad_mesh());
        // Corners sample their own colors exactly.
        assert_close(sample_paint(&paint, Vec2::ZERO, 1.0), [1.0, 0.0, 0.0, 1.0]);
        assert_close(
            sample_paint(&paint, Vec2::new(10.0, 0.0), 1.0),
            [0.0, 1.0, 0.0, 1.0],
        );
        assert_close(
            sample_paint(&paint, Vec2::new(0.0, 10.0), 1.0),
            [0.0, 0.0, 1.0, 1.0],
        );
        assert_close(
            sample_paint(&paint, Vec2::new(10.0, 10.0), 1.0),
            [1.0, 1.0, 1.0, 1.0],
        );
        // Center: equal blend of all four corners.
        assert_close(
            sample_paint(&paint, Vec2::new(5.0, 5.0), 1.0),
            [0.5, 0.5, 0.5, 1.0],
        );
        // Opacity folds into the blended alpha.
        let half = sample_paint(&paint, Vec2::new(5.0, 5.0), 0.5);
        assert!((half[3] - 0.5).abs() < 1e-6);

        // Outside the hull the sample clamps to the nearest edge/corner.
        assert_close(
            sample_paint(&paint, Vec2::new(-50.0, 100.0), 1.0),
            [0.0, 0.0, 1.0, 1.0],
        );
        assert_close(
            sample_paint(&paint, Vec2::new(1000.0, 5.0), 1.0),
            [0.5, 1.0, 0.5, 1.0],
        );

        // Two cells: the correct cell is selected per axis (2x1 grid with
        // a red -> green -> blue ramp, duplicated on both rows).
        let strip = MeshGradient {
            cols: 2,
            rows: 1,
            vertices: vec![
                MeshVertex {
                    pos: Vec2::new(0.0, 0.0),
                    color: Rgba8::new(255, 0, 0, 255),
                },
                MeshVertex {
                    pos: Vec2::new(10.0, 0.0),
                    color: Rgba8::new(0, 255, 0, 255),
                },
                MeshVertex {
                    pos: Vec2::new(20.0, 0.0),
                    color: Rgba8::new(0, 0, 255, 255),
                },
                MeshVertex {
                    pos: Vec2::new(0.0, 10.0),
                    color: Rgba8::new(255, 0, 0, 255),
                },
                MeshVertex {
                    pos: Vec2::new(10.0, 10.0),
                    color: Rgba8::new(0, 255, 0, 255),
                },
                MeshVertex {
                    pos: Vec2::new(20.0, 10.0),
                    color: Rgba8::new(0, 0, 255, 255),
                },
            ],
        };
        let strip = Paint::Mesh(strip);
        assert_close(
            sample_paint(&strip, Vec2::new(5.0, 5.0), 1.0),
            [0.5, 0.5, 0.0, 1.0],
        );
        assert_close(
            sample_paint(&strip, Vec2::new(15.0, 5.0), 1.0),
            [0.0, 0.5, 0.5, 1.0],
        );
    }

    #[test]
    fn degenerate_meshes_fall_back_to_the_first_vertex_color() {
        // Every vertex at the same position: zero-area frame.
        let collapsed = Paint::Mesh(MeshGradient {
            cols: 1,
            rows: 1,
            vertices: vec![
                MeshVertex {
                    pos: Vec2::new(3.0, 4.0),
                    color: Rgba8::new(7, 8, 9, 255),
                };
                4
            ],
        });
        assert_close(
            sample_paint(&collapsed, Vec2::new(50.0, 50.0), 1.0),
            [7.0 / 255.0, 8.0 / 255.0, 9.0 / 255.0, 1.0],
        );

        // Invalid grid (vertex count mismatch).
        let broken = Paint::Mesh(MeshGradient {
            cols: 1,
            rows: 1,
            vertices: vec![MeshVertex {
                pos: Vec2::ZERO,
                color: Rgba8::new(1, 2, 3, 4),
            }],
        });
        assert_close(
            sample_paint(&broken, Vec2::ZERO, 1.0),
            [1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 4.0 / 255.0],
        );

        // Non-finite data: vertex positions and the sample point itself.
        let mut nan_mesh = quad_mesh();
        nan_mesh.vertices[1].pos = Vec2::new(f64::NAN, 0.0);
        let nan_pos = Paint::Mesh(nan_mesh);
        assert!(
            sample_paint(&nan_pos, Vec2::new(5.0, 5.0), 1.0)
                .iter()
                .all(|c| c.is_finite())
        );
        let finite = Paint::Mesh(quad_mesh());
        let nan_point = sample_paint(&finite, Vec2::new(f64::NAN, 0.0), 1.0);
        assert!(nan_point.iter().all(|c| c.is_finite()));
    }

    #[test]
    fn flatten_mesh_emits_two_triangles_per_cell_with_averaged_colors() {
        let triangles = flatten_mesh(&quad_mesh());
        assert_eq!(triangles.len(), 2);
        assert_eq!(
            triangles[0],
            MeshTriangle {
                points: [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)],
                // avg(red, green, white), rounded per channel.
                color: Rgba8::new(170, 170, 85, 255),
            }
        );
        assert_eq!(
            triangles[1],
            MeshTriangle {
                points: [Vec2::ZERO, Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)],
                // avg(red, white, blue).
                color: Rgba8::new(170, 85, 170, 255),
            }
        );

        // Row-major cell order on a 2x2 grid: eight triangles, and the
        // third pair starts at the first vertex of the second row's first
        // cell.
        let grid = MeshGradient {
            cols: 2,
            rows: 2,
            vertices: (0..9)
                .map(|i| MeshVertex {
                    pos: Vec2::new(f64::from(i % 3), f64::from(i / 3)),
                    color: Rgba8::BLACK,
                })
                .collect(),
        };
        let grid = flatten_mesh(&grid);
        assert_eq!(grid.len(), 8);
        assert_eq!(grid[0].points[0], Vec2::ZERO);
        assert_eq!(grid[4].points[0], Vec2::new(0.0, 1.0));
        assert!(grid.iter().all(|t| t.color == Rgba8::BLACK));

        // Invalid grids are not approximated.
        let broken = MeshGradient {
            cols: 1,
            rows: 1,
            vertices: vec![MeshVertex {
                pos: Vec2::ZERO,
                color: Rgba8::BLACK,
            }],
        };
        assert!(flatten_mesh(&broken).is_empty());
    }
}
