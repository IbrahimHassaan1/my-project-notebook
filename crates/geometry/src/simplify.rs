//! Polyline simplification (Ramer–Douglas–Peucker) and path-level
//! simplification for stroke input and the large-artwork optimizer
//! (E3-T3.3, E3-T7.3).

use crate::path::Path;
use crate::vec2::Vec2;

/// Simplifies a polyline with the Ramer–Douglas–Peucker algorithm,
/// preserving the first and last point exactly. `epsilon <= 0` or
/// non-finite returns a copy of the input.
///
/// The implementation is iterative (an explicit stack), so very long
/// polylines cannot overflow the call stack.
#[must_use]
pub fn simplify_polyline(points: &[Vec2], epsilon: f64) -> Vec<Vec2> {
    let n = points.len();
    if n < 3 || !epsilon.is_finite() || epsilon <= 0.0 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((first, last)) = stack.pop() {
        if last <= first + 1 {
            continue;
        }
        let (a, b) = (points[first], points[last]);
        let mut worst = 0.0;
        let mut worst_index = first;
        for (i, p) in points.iter().enumerate().take(last).skip(first + 1) {
            let d = point_segment_distance(*p, a, b);
            if d > worst {
                worst = d;
                worst_index = i;
            }
        }
        if worst > epsilon {
            keep[worst_index] = true;
            stack.push((first, worst_index));
            stack.push((worst_index, last));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| if k { Some(*p) } else { None })
        .collect()
}

/// Distance from `p` to the segment `a..b` (0 when the segment is
/// degenerate and `p == a`).
#[must_use]
pub fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 0.0 || len_sq.is_nan() {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// What one path simplification pass changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimplifyReport {
    /// Points before simplification (curves count as one point per
    /// control point).
    pub before: usize,
    /// Points after simplification.
    pub after: usize,
    /// Subpaths whose geometry changed.
    pub changed_subpaths: usize,
}

impl SimplifyReport {
    /// Points removed by the pass.
    #[must_use]
    pub fn removed(&self) -> usize {
        self.before.saturating_sub(self.after)
    }

    /// Whether the pass changed nothing.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        self.changed_subpaths == 0
    }
}

/// Simplifies a path: curves are flattened at `flatten_tolerance` (world
/// units), polylines are simplified with `epsilon`, and the result is
/// rebuilt from straight segments. Closed subpaths stay closed.
///
/// This is deliberately lossy for curved input: it exists for the
/// large-artwork optimizer (E3-T7.3), not for ordinary editing. Degenerate
/// subpaths (fewer than two distinct points after simplification) keep
/// their original geometry.
#[must_use]
pub fn simplify_path(path: &Path, epsilon: f64, flatten_tolerance: f64) -> (Path, SimplifyReport) {
    let mut changed_subpaths = 0usize;
    let mut out = Path::new();
    for subpath in path.flatten_subpaths(flatten_tolerance) {
        if subpath.points.len() < 2 {
            out.move_to(subpath.points[0]);
            continue;
        }
        let simplified = simplify_polyline(&subpath.points, epsilon);
        let simplified_changed = simplified.len() != subpath.points.len();
        if simplified.len() < 2 {
            // Refuse to flatten a subpath into nothing.
            push_polyline(&mut out, &subpath.points, subpath.closed);
            continue;
        }
        if simplified_changed || subpath.closed {
            // Rebuilding drops curve structure; a closed subpath must be
            // re-closed explicitly.
            if subpath.closed {
                // `flatten_subpaths` repeats the start point for closed
                // rings; the rebuilt ring must not repeat it before Close.
                let mut ring = simplified;
                if ring.len() >= 2 && ring[0].distance(ring[ring.len() - 1]) <= epsilon {
                    ring.pop();
                }
                push_ring(&mut out, &ring);
            } else {
                push_polyline(&mut out, &simplified, false);
            }
            if simplified_changed {
                changed_subpaths += 1;
            }
        } else {
            push_polyline(&mut out, &subpath.points, false);
        }
    }
    let report = SimplifyReport {
        before: path.point_count(),
        after: out.point_count(),
        changed_subpaths,
    };
    (out, report)
}

fn push_polyline(path: &mut Path, points: &[Vec2], closed: bool) {
    if points.is_empty() {
        return;
    }
    path.move_to(points[0]);
    for p in &points[1..] {
        path.line_to(*p);
    }
    if closed {
        path.close();
    }
}

fn push_ring(path: &mut Path, points: &[Vec2]) {
    if points.is_empty() {
        return;
    }
    path.move_to(points[0]);
    for p in &points[1..] {
        path.line_to(*p);
    }
    path.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collinear_points_collapse() {
        let points: Vec<Vec2> = (0..=10).map(|i| Vec2::new(f64::from(i), 0.0)).collect();
        let simplified = simplify_polyline(&points, 0.01);
        assert_eq!(simplified.len(), 2);
        assert_eq!(simplified[0], points[0]);
        assert_eq!(simplified[1], points[10]);
    }

    #[test]
    fn corners_are_preserved_within_tolerance() {
        let points = vec![
            Vec2::ZERO,
            Vec2::new(5.0, 0.01), // noise on the way to the corner
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
        ];
        let simplified = simplify_polyline(&points, 0.1);
        assert_eq!(simplified.len(), 3, "corner kept, noise dropped");
        assert_eq!(simplified[2], Vec2::new(10.0, 10.0));
    }

    #[test]
    fn tolerance_zero_is_identity() {
        let points = vec![Vec2::ZERO, Vec2::new(1.0, 1.0), Vec2::new(2.0, 0.0)];
        assert_eq!(simplify_polyline(&points, 0.0), points);
    }

    #[test]
    fn closed_ring_simplifies_and_stays_closed() {
        // A rectangle scanned with midpoints on every edge.
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(5.0, 0.0));
        path.line_to(Vec2::new(10.0, 0.0));
        path.line_to(Vec2::new(10.0, 5.0));
        path.line_to(Vec2::new(10.0, 10.0));
        path.line_to(Vec2::new(5.0, 10.0));
        path.line_to(Vec2::new(0.0, 10.0));
        path.line_to(Vec2::new(0.0, 5.0));
        path.close();
        let (simplified, report) = simplify_path(&path, 0.01, 0.1);
        assert_eq!(report.before, 8, "MoveTo + 7 lines");
        assert_eq!(report.after, 4, "MoveTo + 3 lines + Close");
        assert_eq!(report.removed(), 4);
        assert_eq!(report.changed_subpaths, 1);
        assert_eq!(simplified.verb_count(), 5, "MoveTo + 3 lines + Close");
        assert_eq!(
            *simplified.verbs().last().unwrap(),
            crate::path::Verb::Close
        );
    }

    #[test]
    fn curves_flatten_to_simplified_lines() {
        let mut path = Path::new();
        path.push_ellipse(Vec2::ZERO, 10.0, 10.0);
        let (simplified, report) = simplify_path(&path, 0.5, 0.1);
        assert_eq!(report.changed_subpaths, 1, "the curve was rebuilt");
        assert!(
            simplified.verbs().iter().all(|v| matches!(
                v,
                crate::path::Verb::MoveTo | crate::path::Verb::LineTo | crate::path::Verb::Close
            )),
            "simplified output must be polygonal"
        );
        // Strictly fewer points than the dense flattening of the source.
        let dense: usize = path.flatten(0.01).iter().map(Vec::len).sum();
        assert!(
            simplified.point_count() < dense,
            "{} vs dense {dense}",
            simplified.point_count()
        );
        // Geometry stays close to the original ellipse.
        let original = path.flatten(0.005);
        let ring = simplified.flatten(0.005);
        for p in &ring[0] {
            let closest = original[0]
                .iter()
                .map(|q| q.distance(*p))
                .fold(f64::INFINITY, f64::min);
            assert!(
                closest < 0.6,
                "simplified point deviates too far: {closest}"
            );
        }
    }

    #[test]
    fn degenerate_subpaths_survive() {
        let mut path = Path::new();
        path.move_to(Vec2::new(1.0, 1.0));
        path.move_to(Vec2::new(2.0, 2.0));
        path.line_to(Vec2::new(3.0, 3.0));
        let (simplified, _) = simplify_path(&path, 1.0, 0.1);
        assert!(simplified.point_count() >= 2);
    }

    #[test]
    fn point_segment_distance_clamps_to_endpoints() {
        let d = point_segment_distance(Vec2::new(-5.0, 0.0), Vec2::ZERO, Vec2::new(10.0, 0.0));
        assert!((d - 5.0).abs() < 1e-12);
        let d = point_segment_distance(Vec2::new(5.0, 3.0), Vec2::ZERO, Vec2::new(10.0, 0.0));
        assert!((d - 3.0).abs() < 1e-12);
    }
}
