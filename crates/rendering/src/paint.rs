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

use ink_core::{Gradient, Paint};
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
        Paint::Mesh(mesh) => mesh
            .vertices
            .first()
            .map_or(Rgba8::BLACK, |vertex| vertex.color),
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
/// - [`Paint::Mesh`](Paint::Mesh) returns the representative color until
///   the mesh render stage samples the grid (E4-T6).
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
        Paint::Mesh(_) => with_opacity(representative_color(paint), opacity),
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

#[cfg(test)]
mod tests {
    use super::{representative_color, sample_paint};
    use ink_core::{Gradient, GradientStop, Paint};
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
}
