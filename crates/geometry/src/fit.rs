//! Curve fitting, smoothing and arc-length helpers for stroke input and
//! path editing (E3-T3.3, E4-T3).
//!
//! Everything here is deterministic pure `f64` math with no external
//! dependencies, so the algorithms run identically in tests, benchmarks and
//! on every platform target.

use crate::path::Path;
use crate::vec2::Vec2;

/// Smooths a polyline with a centered moving average (window `window`,
/// forced odd). The first and last points are preserved exactly so the
/// stroke keeps its capture endpoints.
///
/// `window <= 1`, non-finite windows or inputs shorter than three points
/// return a copy of the input.
#[must_use]
pub fn moving_average(points: &[Vec2], window: usize) -> Vec<Vec2> {
    if points.len() < 3 || window < 2 {
        return points.to_vec();
    }
    let half = (window / 2).max(1);
    let n = points.len();
    let mut out = Vec::with_capacity(n);
    out.push(points[0]);
    for i in 1..n - 1 {
        let lo = i.saturating_sub(half);
        let hi = (i + half).min(n - 1);
        let mut sum = Vec2::ZERO;
        let mut count = 0.0;
        for p in &points[lo..=hi] {
            sum = sum + *p;
            count += 1.0;
        }
        out.push(sum / count);
    }
    out.push(points[n - 1]);
    out
}

/// Builds a smooth path of cubic Beziers passing through every input point
/// (Catmull-Rom / cardinal spline converted to Bezier form).
///
/// `tension` in `0..=1`: 0 produces straight segments, 1 is the standard
/// Catmull-Rom tangent (`(p[i+1] - p[i-1]) / 6`). Endpoint tangents use the
/// adjacent point as the missing neighbour. Closed rings wrap around.
///
/// Fewer than two points yield an empty path; exactly two yield a single
/// straight cubic-equivalent segment.
#[must_use]
pub fn catmull_rom_path(points: &[Vec2], closed: bool, tension: f64) -> Path {
    let mut path = Path::new();
    let n = points.len();
    if n == 0 {
        return path;
    }
    if n == 1 {
        path.move_to(points[0]);
        return path;
    }
    let tension = if tension.is_finite() {
        tension.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let scale = tension / 6.0;
    let at = |i: isize| -> Vec2 {
        if closed {
            let m = n as isize;
            points[(((i % m) + m) % m) as usize]
        } else {
            let idx = i.clamp(0, n as isize - 1) as usize;
            points[idx]
        }
    };
    path.move_to(points[0]);
    let segments = if closed { n } else { n - 1 };
    for i in 0..segments {
        let p0 = at(i as isize);
        let p1 = at(i as isize + 1);
        let prev = at(i as isize - 1);
        let next = at(i as isize + 2);
        let c1 = p0 + (p1 - prev) * scale;
        let c2 = p1 - (next - p0) * scale;
        path.cubic_to(c1, c2, p1);
    }
    if closed {
        path.close();
    }
    path
}

/// Fits a single cubic Bezier to `points` with chord-length
/// parameterization, returning `[p0, ctrl1, ctrl2, p3]`.
///
/// Fewer than two points return a degenerate cubic at the first point (or
/// the origin for an empty slice). A nearly-singular normal-equation system
/// falls back to the uniform control placement (`p0 + (p3 - p0) / 3`),
/// which reproduces the straight line through the endpoints.
#[must_use]
pub fn fit_cubic(points: &[Vec2]) -> [Vec2; 4] {
    match points.len() {
        0 => return [Vec2::ZERO; 4],
        1 => return [points[0]; 4],
        2 => return linear_span(points[0], points[1]),
        _ => {}
    }
    let p0 = points[0];
    let p3 = points[points.len() - 1];
    // Chord-length parameterization.
    let mut us = Vec::with_capacity(points.len());
    us.push(0.0);
    let mut total = 0.0;
    for pair in points.windows(2) {
        total += pair[0].distance(pair[1]);
        us.push(total);
    }
    if !total.is_finite() || total <= 0.0 {
        return linear_span(p0, p3);
    }
    for u in us.iter_mut() {
        *u /= total;
    }
    fit_cubic_with_params(points, &us)
}

/// Fits a single cubic through `points` at explicit normalized parameters
/// `params` (one per point), returning `[p0, ctrl1, ctrl2, p3]`.
///
/// [`fit_cubic`] passes chord-length parameters; callers holding a better
/// parameterization (for example uniform samples of a de Casteljau split)
/// reconstruct the source curve exactly through this entry point.
///
/// Degenerate input — fewer than two points, mismatched or non-finite
/// parameters, or a nearly-singular system — falls back to the uniform
/// control placement, which reproduces the straight line through the
/// endpoints.
#[must_use]
pub fn fit_cubic_with_params(points: &[Vec2], params: &[f64]) -> [Vec2; 4] {
    match points.len() {
        0 => return [Vec2::ZERO; 4],
        1 => return [points[0]; 4],
        _ => {}
    }
    let p0 = points[0];
    let p3 = points[points.len() - 1];
    let linear = linear_span(p0, p3);
    if points.len() == 2 || params.len() != points.len() {
        return linear;
    }
    // Normal equations for c1, c2 (Bernstein basis, p0/p3 fixed).
    let (mut c00, mut c01, mut c11) = (0.0, 0.0, 0.0);
    let (mut x0, mut x1) = (Vec2::ZERO, Vec2::ZERO);
    for (point, u) in points.iter().zip(params) {
        if !u.is_finite() {
            return linear;
        }
        let u = u.clamp(0.0, 1.0);
        let b0 = b0(u);
        let b1 = b1(u);
        let b2 = b2(u);
        let b3 = b3(u);
        let r = *point - p0 * b0 - p3 * b3;
        c00 += b1 * b1;
        c01 += b1 * b2;
        c11 += b2 * b2;
        x0 = x0 + r * b1;
        x1 = x1 + r * b2;
    }
    let det = c00 * c11 - c01 * c01;
    if det.abs() <= f64::EPSILON * (c00 * c11).abs().max(1.0) {
        return linear;
    }
    let c1 = (x0 * c11 - x1 * c01) / det;
    let c2 = (x1 * c00 - x0 * c01) / det;
    [p0, c1, c2, p3]
}

fn linear_span(p0: Vec2, p3: Vec2) -> [Vec2; 4] {
    [
        p0,
        p0 + (p3 - p0) * (1.0 / 3.0),
        p0 + (p3 - p0) * (2.0 / 3.0),
        p3,
    ]
}

/// Recursively fits cubics to `points` until every span stays within
/// `tolerance` of its samples (splitting at the worst sample on failure).
///
/// Returns the control points of each span in order, sharing endpoints.
#[must_use]
pub fn fit_cubics(points: &[Vec2], tolerance: f64) -> Vec<[Vec2; 4]> {
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.5
    };
    let mut spans = Vec::new();
    if points.len() >= 2 {
        fit_cubics_rec(points, tolerance, 0, &mut spans);
    }
    spans
}

const MAX_FIT_DEPTH: usize = 16;

fn fit_cubics_rec(points: &[Vec2], tolerance: f64, depth: usize, out: &mut Vec<[Vec2; 4]>) {
    if points.len() <= 2 {
        out.push(fit_cubic(points));
        return;
    }
    let span = fit_cubic(points);
    // Parameterize by chord length exactly as the fit does.
    let mut total = 0.0;
    let mut us: Vec<f64> = Vec::with_capacity(points.len());
    us.push(0.0);
    for pair in points.windows(2) {
        total += pair[0].distance(pair[1]);
        us.push(total);
    }
    if total <= 0.0 || total.is_nan() {
        out.push(span);
        return;
    }
    let mut worst = 0usize;
    let mut worst_err = 0.0;
    for (i, point) in points.iter().enumerate() {
        let u = us[i] / total;
        let on_curve = eval_cubic(&span, u);
        let err = point.distance(on_curve);
        if err > worst_err {
            worst_err = err;
            worst = i;
        }
    }
    if worst_err <= tolerance || depth >= MAX_FIT_DEPTH || worst == 0 || worst == points.len() - 1 {
        out.push(span);
        return;
    }
    fit_cubics_rec(&points[..=worst], tolerance, depth + 1, out);
    fit_cubics_rec(&points[worst..], tolerance, depth + 1, out);
}

/// Evaluates a cubic Bezier at parameter `t` (clamped to `0..=1`).
#[must_use]
pub fn eval_cubic(span: &[Vec2; 4], t: f64) -> Vec2 {
    let t = t.clamp(0.0, 1.0);
    let mt = 1.0 - t;
    let w0 = mt * mt * mt;
    let w1 = 3.0 * mt * mt * t;
    let w2 = 3.0 * mt * t * t;
    let w3 = t * t * t;
    span[0] * w0 + span[1] * w1 + span[2] * w2 + span[3] * w3
}

fn b0(u: f64) -> f64 {
    let m = 1.0 - u;
    m * m * m
}

fn b1(u: f64) -> f64 {
    let m = 1.0 - u;
    3.0 * m * m * u
}

fn b2(u: f64) -> f64 {
    let m = 1.0 - u;
    3.0 * m * u * u
}

fn b3(u: f64) -> f64 {
    u * u * u
}

/// Builds an open path through `points`, fitting cubics within `tolerance`.
///
/// Fewer than two points yield an empty path; two points yield a straight
/// segment.
#[must_use]
pub fn fit_path(points: &[Vec2], tolerance: f64) -> Path {
    let mut path = Path::new();
    if points.is_empty() {
        return path;
    }
    path.move_to(points[0]);
    if points.len() == 1 {
        return path;
    }
    for span in fit_cubics(points, tolerance) {
        path.cubic_to(span[1], span[2], span[3]);
    }
    path
}

/// Total length of a polyline.
#[must_use]
pub fn polyline_length(points: &[Vec2]) -> f64 {
    points.windows(2).map(|p| p[0].distance(p[1])).sum()
}

/// Walks `distance` along a polyline, returning the point and the local
/// tangent direction. Distances outside `0..=length` clamp to the ends;
/// the tangent falls back to `(1, 0)` for degenerate input.
#[must_use]
pub fn walk_polyline(points: &[Vec2], distance: f64) -> Option<(Vec2, Vec2)> {
    if points.len() < 2 {
        return None;
    }
    let total = polyline_length(points);
    if !total.is_finite() || total <= 0.0 {
        let dir = (points[points.len() - 1] - points[0])
            .normalize()
            .unwrap_or(Vec2::new(1.0, 0.0));
        return Some((points[0], dir));
    }
    let target = distance.clamp(0.0, total);
    let mut walked = 0.0;
    for pair in points.windows(2) {
        let seg = pair[0].distance(pair[1]);
        if seg <= 0.0 {
            continue;
        }
        if walked + seg >= target {
            let t = (target - walked) / seg;
            let dir = (pair[1] - pair[0])
                .normalize()
                .unwrap_or(Vec2::new(1.0, 0.0));
            return Some((pair[0].lerp(pair[1], t), dir));
        }
        walked += seg;
    }
    let last = points[points.len() - 1];
    let dir = (last - points[points.len() - 2])
        .normalize()
        .unwrap_or(Vec2::new(1.0, 0.0));
    Some((last, dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jittery_line() -> Vec<Vec2> {
        // A noisy straight line: y alternates around 0.
        (0..21)
            .map(|i| Vec2::new(f64::from(i), if i % 2 == 0 { 0.4 } else { -0.4 }))
            .collect()
    }

    #[test]
    fn moving_average_preserves_endpoints_and_halves_jitter() {
        let points = jittery_line();
        let smoothed = moving_average(&points, 5);
        assert_eq!(smoothed.len(), points.len());
        assert_eq!(smoothed[0], points[0]);
        assert_eq!(smoothed[smoothed.len() - 1], points[points.len() - 1]);
        let before: f64 = points.iter().map(|p| p.y.abs()).sum();
        let after: f64 = smoothed.iter().map(|p| p.y.abs()).sum();
        assert!(after < before * 0.5, "before {before} after {after}");
    }

    #[test]
    fn moving_average_short_inputs_pass_through() {
        let points = vec![Vec2::ZERO, Vec2::new(1.0, 1.0)];
        assert_eq!(moving_average(&points, 5), points);
    }

    #[test]
    fn catmull_rom_passes_through_all_points() {
        let points = vec![
            Vec2::ZERO,
            Vec2::new(10.0, 10.0),
            Vec2::new(20.0, -5.0),
            Vec2::new(30.0, 0.0),
        ];
        let path = catmull_rom_path(&points, false, 1.0);
        assert_eq!(path.verb_count(), 4); // MoveTo + 3 cubics
        // Start and end points are exact.
        assert_eq!(path.points()[0], points[0]);
        let last = path.points()[path.point_count() - 1];
        assert_eq!(last, points[3]);
        // Evaluating the first cubic at t=1 hits the second input point.
        let span = [
            points[0],
            path.points()[1],
            path.points()[2],
            path.points()[3],
        ];
        assert!(eval_cubic(&span, 1.0).distance(points[1]) < 1e-12);
    }

    #[test]
    fn catmull_rom_closed_wraps_around() {
        let points = vec![
            Vec2::ZERO,
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let path = catmull_rom_path(&points, true, 1.0);
        assert_eq!(*path.verbs().last().unwrap(), crate::path::Verb::Close);
        assert_eq!(path.verb_count(), 6); // MoveTo + 4 cubics + Close
    }

    #[test]
    fn fit_cubic_reproduces_straight_lines() {
        let points: Vec<Vec2> = (0..10)
            .map(|i| Vec2::new(f64::from(i), f64::from(i) * 2.0))
            .collect();
        let span = fit_cubic(&points);
        // Control points must stay on the line for a perfectly straight fit.
        for c in &span {
            assert!((c.y - c.x * 2.0).abs() < 1e-9, "off-line control {c:?}");
        }
        for (i, p) in points.iter().enumerate() {
            let u = i as f64 / 9.0;
            assert!(eval_cubic(&span, u).distance(*p) < 1e-6);
        }
    }

    #[test]
    fn fit_cubic_with_params_recovers_the_source_cubic() {
        let source = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 20.0),
            Vec2::new(30.0, 20.0),
            Vec2::new(40.0, 0.0),
        ];
        let points: Vec<Vec2> = (0..=16)
            .map(|i| eval_cubic(&source, f64::from(i) / 16.0))
            .collect();
        let params: Vec<f64> = (0..=16).map(|i| f64::from(i) / 16.0).collect();
        let fitted = fit_cubic_with_params(&points, &params);
        for (get, want) in fitted.iter().zip(&source) {
            assert!(get.distance(*want) < 1e-9, "{get:?} vs {want:?}");
        }
    }

    #[test]
    fn fit_cubics_splits_until_within_tolerance() {
        // Quarter circle arc: a single cubic can't stay within 0.01.
        let points: Vec<Vec2> = (0..=32)
            .map(|i| {
                let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 32.0;
                Vec2::new(a.cos() * 100.0, a.sin() * 100.0)
            })
            .collect();
        let coarse = fit_cubics(&points, 5.0);
        let fine = fit_cubics(&points, 0.01);
        assert!(
            fine.len() > coarse.len(),
            "fine {} coarse {}",
            fine.len(),
            coarse.len()
        );
        // Every original sample must lie within the tolerance of the fitted
        // curve. The nearest-point search runs a coarse grid per span and
        // refines locally, so the measurement's own slack stays far below
        // the tolerance.
        for p in &points {
            let mut closest = f64::INFINITY;
            for span in &fine {
                let mut best_k = 0usize;
                let mut best_d = f64::INFINITY;
                for k in 0..=128 {
                    let d = eval_cubic(span, k as f64 / 128.0).distance(*p);
                    if d < best_d {
                        best_d = d;
                        best_k = k;
                    }
                }
                let lo = (best_k as f64 - 1.0).max(0.0) / 128.0;
                let hi = (best_k as f64 + 1.0).min(128.0) / 128.0;
                for k in 0..=128 {
                    let t = lo + (hi - lo) * k as f64 / 128.0;
                    closest = closest.min(eval_cubic(span, t).distance(*p));
                }
            }
            assert!(closest < 0.05, "sample too far: {closest}");
        }
    }

    #[test]
    fn fit_path_from_scratch_keeps_endpoints() {
        let points = jittery_line();
        let path = fit_path(&points, 0.05);
        assert_eq!(path.points()[0], points[0]);
        assert_eq!(*path.verbs().first().unwrap(), crate::path::Verb::MoveTo);
        let last = path.points()[path.point_count() - 1];
        assert!(last.distance(points[points.len() - 1]) < 1e-9);
    }

    #[test]
    fn walk_polyline_interpolates_and_tangents() {
        let points = vec![Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)];
        let (p, d) = walk_polyline(&points, 5.0).unwrap();
        assert!(p.distance(Vec2::new(5.0, 0.0)) < 1e-12);
        assert!(d.distance(Vec2::new(1.0, 0.0)) < 1e-12);
        let (p, d) = walk_polyline(&points, 15.0).unwrap();
        assert!(p.distance(Vec2::new(10.0, 5.0)) < 1e-12);
        assert!(d.distance(Vec2::new(0.0, 1.0)) < 1e-12);
        // Clamping beyond the end.
        let (p, _) = walk_polyline(&points, 100.0).unwrap();
        assert!(p.distance(Vec2::new(10.0, 10.0)) < 1e-12);
    }
}
