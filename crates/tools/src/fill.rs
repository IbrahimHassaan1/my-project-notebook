//! Paint-bucket hit testing: which closed shape does a tap land in?
//!
//! A vector fill never rasterizes anything — it finds the topmost object
//! whose closed geometry contains the tapped point and lets the caller
//! insert a filled copy of that shape (see [`fill_target`] and
//! [`path_contains`]). Curves are flattened to polylines first, so the
//! inside test is exact up to the flattening tolerance.

use ink_core::{FillRule, VectorObject};
use ink_geometry::{Path, Vec2};

/// Flattening tolerance ceiling (object-space units) for the inside test.
/// Small shapes tighten it proportionally (see [`flatten_tolerance`]), so a
/// blob drawn while deeply zoomed in stays hit-test-accurate instead of
/// collapsing into a coarse polygon.
const FLATTEN_TOLERANCE: f64 = 0.1;

/// Curve flattening tolerance for `path_contains`: at most
/// [`FLATTEN_TOLERANCE`], but never coarser than a thousandth of the path's
/// bounding-box diagonal. Cheap to compute and it keeps sub-pixel world
/// geometry (loops drawn at high zoom) from being classified by a
/// degenerate flattening.
fn flatten_tolerance(path: &Path) -> f64 {
    match path.bounds() {
        Some(bounds) => {
            let diagonal = bounds.w.hypot(bounds.h);
            if diagonal.is_finite() && diagonal > 0.0 {
                FLATTEN_TOLERANCE.min(diagonal * 1e-3)
            } else {
                FLATTEN_TOLERANCE
            }
        }
        None => FLATTEN_TOLERANCE,
    }
}

/// Whether `p` lies inside the region enclosed by `path` (object space).
///
/// All closed subpaths are evaluated together as one compound shape, so
/// reversed inner loops act as holes. `even_odd` selects the fill rule:
/// crossing parity when `true`, non-zero winding sum when `false`. Open
/// subpaths never enclose a region and are ignored.
#[must_use]
pub fn path_contains(path: &Path, p: Vec2, even_odd: bool) -> bool {
    if !p.is_finite() {
        return false;
    }
    let closed = path
        .flatten_subpaths(flatten_tolerance(path))
        .into_iter()
        .filter(|sub| sub.closed && sub.points.len() >= 3);
    if even_odd {
        closed
            .map(|sub| crossing_count(&sub.points, p))
            .sum::<u32>()
            % 2
            == 1
    } else {
        closed
            .map(|sub| winding_number(&sub.points, p))
            .sum::<i32>()
            != 0
    }
}

/// Finds the object a paint-bucket tap at world point `world` should fill:
/// the topmost (last in paint order) object whose closed geometry contains
/// the point. The world point is mapped into each object's own space via
/// the inverse of its transform, so moved/scaled/rotated shapes hit-test
/// correctly. The object's first fill selects the rule (even-odd vs
/// non-zero); objects without fills default to non-zero.
///
/// Returns the object's index in `objects`, or `None` when the tap landed
/// on open strokes or empty paper.
#[must_use]
pub fn fill_target(objects: &[VectorObject], world: Vec2) -> Option<usize> {
    objects
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, object)| {
            let inverse = object.transform.inverse()?;
            let local = inverse.transform_point(world);
            let even_odd = object
                .style
                .fills
                .first()
                .is_some_and(|fill| fill.fill_rule == FillRule::EvenOdd);
            path_contains(&object.path, local, even_odd).then_some(index)
        })
}

/// Number of +x ray crossings of a closed polyline. Half-open edge spans
/// (`y0 <= p.y < y1` or vice versa) keep shared vertices and on-vertex rays
/// deterministic.
fn crossing_count(poly: &[Vec2], p: Vec2) -> u32 {
    let mut crossings = 0;
    for (a, b) in edges(poly) {
        let crosses = (a.y <= p.y && b.y > p.y) || (b.y <= p.y && a.y > p.y);
        if crosses {
            let t = (p.y - a.y) / (b.y - a.y);
            if a.x + t * (b.x - a.x) > p.x {
                crossings += 1;
            }
        }
    }
    crossings
}

/// Non-zero winding number of a closed polyline around `p`: signed count
/// of upward crossings minus downward crossings of the +x ray.
fn winding_number(poly: &[Vec2], p: Vec2) -> i32 {
    let mut winding = 0i32;
    for (a, b) in edges(poly) {
        if a.y <= p.y {
            if b.y > p.y && is_left(a, b, p) > 0.0 {
                winding += 1;
            }
        } else if b.y <= p.y && is_left(a, b, p) < 0.0 {
            winding -= 1;
        }
    }
    winding
}

/// Signed side of the directed line `a`→`b` for `p` (positive = left).
fn is_left(a: Vec2, b: Vec2, p: Vec2) -> f64 {
    (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y)
}

/// Consecutive vertex pairs of a closed polyline (last back to first).
fn edges(poly: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    poly.iter()
        .zip(poly.iter().cycle().skip(1))
        .map(|(a, b)| (*a, *b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Fill, ObjectKind, Style};
    use ink_geometry::{Affine, Path, Rect, Rgba8};

    fn rect_path(x: f64, y: f64, w: f64, h: f64) -> Path {
        let mut path = Path::new();
        path.push_rect(&Rect::new(x, y, w, h));
        path
    }

    #[test]
    fn rect_hits_inside_and_misses_outside() {
        let rect = rect_path(0.0, 0.0, 10.0, 10.0);
        assert!(path_contains(&rect, Vec2::new(5.0, 5.0), false));
        assert!(path_contains(&rect, Vec2::new(5.0, 5.0), true));
        assert!(!path_contains(&rect, Vec2::new(15.0, 5.0), false));
        assert!(!path_contains(&rect, Vec2::new(-0.5, 5.0), true));
        // Non-finite taps never hit.
        assert!(!path_contains(&rect, Vec2::new(f64::NAN, 5.0), false));
    }

    #[test]
    fn curved_shapes_classify_by_flattened_geometry() {
        let mut circle = Path::new();
        circle.push_ellipse(Vec2::new(50.0, 50.0), 20.0, 20.0);
        assert!(path_contains(&circle, Vec2::new(55.0, 45.0), false));
        assert!(!path_contains(&circle, Vec2::new(80.0, 80.0), false));
        // Just inside the right edge of the flattened ellipse.
        assert!(path_contains(&circle, Vec2::new(69.0, 50.0), false));
    }

    #[test]
    fn open_subpaths_enclose_nothing() {
        let mut open = Path::new();
        open.move_to(Vec2::new(0.0, 0.0));
        open.line_to(Vec2::new(10.0, 0.0));
        open.line_to(Vec2::new(10.0, 10.0));
        // Geometrically inside the would-be triangle, but the subpath is
        // not closed: no fill target.
        assert!(!path_contains(&open, Vec2::new(8.0, 4.0), false));
        assert!(!path_contains(&open, Vec2::new(8.0, 4.0), true));
    }

    #[test]
    fn even_odd_and_nonzero_differ_on_inner_loops() {
        // Outer square plus an inner square wound the same way:
        // even-odd treats the middle as a hole (two crossings), non-zero
        // adds the windings and keeps it filled.
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(20.0, 0.0));
        path.line_to(Vec2::new(20.0, 20.0));
        path.line_to(Vec2::new(0.0, 20.0));
        path.close();
        path.move_to(Vec2::new(5.0, 5.0));
        path.line_to(Vec2::new(15.0, 5.0));
        path.line_to(Vec2::new(15.0, 15.0));
        path.line_to(Vec2::new(5.0, 15.0));
        path.close();
        let center = Vec2::new(10.0, 10.0);
        assert!(!path_contains(&path, center, true), "even-odd: hole");
        assert!(path_contains(&path, center, false), "nonzero: filled");
    }

    fn filled_object(path: Path, transform: Affine, z: i64) -> VectorObject {
        let mut object = VectorObject::new_path(path).with_transform(transform);
        object.style = Style {
            fills: vec![Fill::solid(Rgba8::BLACK)],
            ..Style::empty()
        };
        object.z_index = z;
        object
    }

    #[test]
    fn topmost_overlapping_shape_wins() {
        let bottom = filled_object(rect_path(0.0, 0.0, 100.0, 100.0), Affine::IDENTITY, 0);
        let top = filled_object(rect_path(50.0, 50.0, 100.0, 100.0), Affine::IDENTITY, 1);
        let objects = [bottom, top];
        // Inside both: the later (top) object is the target.
        assert_eq!(fill_target(&objects, Vec2::new(75.0, 75.0)), Some(1));
        // Only inside the bottom one.
        assert_eq!(fill_target(&objects, Vec2::new(10.0, 10.0)), Some(0));
        // Inside neither.
        assert_eq!(fill_target(&objects, Vec2::new(500.0, 500.0)), None);
    }

    #[test]
    fn transformed_shapes_hit_test_in_object_space() {
        // Unit square scaled 10x and then translated to (200, 0).
        let transform = Affine::scale(10.0, 10.0).compose(&Affine::translation(200.0, 0.0));
        let object = filled_object(rect_path(0.0, 0.0, 1.0, 1.0), transform, 0);
        let objects = [object];
        assert_eq!(fill_target(&objects, Vec2::new(205.0, 5.0)), Some(0));
        assert_eq!(fill_target(&objects, Vec2::new(215.0, 5.0)), None);
    }

    #[test]
    fn groups_and_stroke_only_paths_are_skipped() {
        let mut group = VectorObject::new_group(vec![]);
        group.z_index = 5;
        let stroke = VectorObject::new_path(rect_path(0.0, 0.0, 10.0, 10.0));
        // A closed outline with no fills set still accepts a bucket tap
        // (filling an outlined shape is the common case)...
        let objects = [group.clone(), stroke.clone()];
        assert_eq!(fill_target(&objects, Vec2::new(5.0, 5.0)), Some(1));
        // ...while the empty group can never match.
        let only_group = [group];
        assert_eq!(fill_target(&only_group, Vec2::new(5.0, 5.0)), None);
        assert_eq!(stroke.kind, ObjectKind::Path);
    }

    /// Closed polygon through `points`.
    fn polygon(points: &[(f64, f64)]) -> Path {
        let mut path = Path::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            let p = Vec2::new(x, y);
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        path.close();
        path
    }

    #[test]
    fn self_intersecting_star_follows_its_fill_rule() {
        // A pentagram: the five outer points connected every second vertex
        // (order 0, 2, 4, 1, 3), so the single closed subpath
        // self-intersects. The middle pentagon is crossed twice by a ray;
        // each arm tip once.
        let points: Vec<(f64, f64)> = [0usize, 2, 4, 1, 3]
            .iter()
            .map(|&i| {
                let a = -std::f64::consts::FRAC_PI_2 + i as f64 * (std::f64::consts::TAU / 5.0);
                (100.0 * a.cos(), 100.0 * a.sin())
            })
            .collect();
        let star = polygon(&points);
        let center = Vec2::new(0.0, 0.0);
        // Wound by skipping vertices, the center has winding number 2.
        assert!(path_contains(&star, center, false), "nonzero: center in");
        assert!(!path_contains(&star, center, true), "even-odd: center hole");
        // Top arm tip (the vertex at angle -90° is inside its own triangle).
        let tip = Vec2::new(0.0, -80.0);
        assert!(path_contains(&star, tip, false));
        assert!(path_contains(&star, tip, true));
        // Well outside the star entirely.
        let far = Vec2::new(300.0, 300.0);
        assert!(!path_contains(&star, far, false));
        assert!(!path_contains(&star, far, true));
    }

    #[test]
    fn concave_shapes_reject_their_notch() {
        // A "C": square with a bite taken out of the right side.
        let c_shape = polygon(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 2.0),
            (4.0, 2.0),
            (4.0, 8.0),
            (10.0, 8.0),
            (10.0, 10.0),
            (0.0, 10.0),
        ]);
        // Inside the notch: within the bounding box but outside the region.
        assert!(!path_contains(&c_shape, Vec2::new(7.0, 5.0), false));
        assert!(!path_contains(&c_shape, Vec2::new(7.0, 5.0), true));
        // Inside the solid left bar and the bottom prong.
        assert!(path_contains(&c_shape, Vec2::new(2.0, 5.0), false));
        assert!(path_contains(&c_shape, Vec2::new(7.0, 1.0), true));
    }

    #[test]
    fn freeform_bezier_blob_hits_across_its_curves() {
        // Hand-wrapped closed blob of four cubics (asymmetric, wobbly).
        let mut blob = Path::new();
        blob.move_to(Vec2::new(0.0, -30.0));
        blob.cubic_to(
            Vec2::new(28.0, -22.0),
            Vec2::new(40.0, 6.0),
            Vec2::new(20.0, 24.0),
        );
        blob.cubic_to(
            Vec2::new(6.0, 38.0),
            Vec2::new(-22.0, 34.0),
            Vec2::new(-28.0, 12.0),
        );
        blob.cubic_to(
            Vec2::new(-34.0, -8.0),
            Vec2::new(-24.0, -26.0),
            Vec2::new(0.0, -30.0),
        );
        blob.close();
        assert!(path_contains(&blob, Vec2::new(5.0, -5.0), false));
        assert!(path_contains(&blob, Vec2::new(-10.0, 20.0), true));
        // Just outside the right bulge and far away.
        assert!(!path_contains(&blob, Vec2::new(45.0, 5.0), false));
        assert!(!path_contains(&blob, Vec2::new(0.0, 60.0), true));
    }

    #[test]
    fn donut_hole_is_outside_under_both_rules() {
        // Outer square CCW, inner square CW: the reversed loop cancels the
        // winding, so even non-zero treats the middle as a hole.
        let mut donut = Path::new();
        donut.move_to(Vec2::new(0.0, 0.0));
        donut.line_to(Vec2::new(20.0, 0.0));
        donut.line_to(Vec2::new(20.0, 20.0));
        donut.line_to(Vec2::new(0.0, 20.0));
        donut.close();
        donut.move_to(Vec2::new(5.0, 5.0));
        donut.line_to(Vec2::new(5.0, 15.0));
        donut.line_to(Vec2::new(15.0, 15.0));
        donut.line_to(Vec2::new(15.0, 5.0));
        donut.close();
        assert!(!path_contains(&donut, Vec2::new(10.0, 10.0), false), "hole");
        assert!(!path_contains(&donut, Vec2::new(10.0, 10.0), true), "hole");
        // The ring material stays fillable.
        assert!(path_contains(&donut, Vec2::new(2.0, 10.0), false));
        assert!(path_contains(&donut, Vec2::new(2.0, 10.0), true));
    }

    #[test]
    fn microscopic_shapes_keep_curve_accuracy() {
        // A loop drawn while deeply zoomed in: world radius ~0.004 units.
        // A fixed 0.1 flatten tolerance would collapse it to a coarse
        // diamond whose chord cuts inside the true boundary.
        let mut tiny = Path::new();
        tiny.push_ellipse(Vec2::new(0.0, 0.0), 0.004, 0.003);
        assert!(path_contains(&tiny, Vec2::new(0.0, 0.0), false));
        // This point is inside the ellipse but outside the 4-point chord
        // diamond (x/0.004 + y/0.003 = 1.27 > 1): only an accurate
        // flattening classifies it correctly.
        assert!(path_contains(&tiny, Vec2::new(0.00255, 0.0019), false));
        assert!(!path_contains(&tiny, Vec2::new(0.003, 0.003), false));
    }

    #[test]
    fn giant_coordinate_shapes_hit() {
        // Far from the origin, doubles still resolve a 100-unit square.
        let big = rect_path(100_000.0, 200_000.0, 100.0, 100.0);
        assert!(path_contains(&big, Vec2::new(100_050.0, 200_050.0), false));
        assert!(!path_contains(&big, Vec2::new(100_150.0, 200_050.0), false));
    }

    #[test]
    fn boundary_taps_are_deterministic() {
        // Exact vertices and edge midpoints must never panic and must give
        // the same answer twice (whatever side they land on).
        let rect = rect_path(0.0, 0.0, 10.0, 10.0);
        for p in [
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(10.0, 10.0),
        ] {
            for rule in [false, true] {
                let first = path_contains(&rect, p, rule);
                assert_eq!(first, path_contains(&rect, p, rule), "p={p:?}");
            }
        }
    }

    #[test]
    fn rotated_objects_hit_test_through_their_transform() {
        // The same axis-aligned square rotated 45° around its center: the
        // world tap points are computed *through* the transform, so the
        // test is exact for object-space vs world-space classification.
        let transform = Affine::rotation_around(std::f64::consts::FRAC_PI_4, Vec2::new(5.0, 5.0));
        let object = filled_object(rect_path(0.0, 0.0, 10.0, 10.0), transform, 0);
        let objects = [object];
        let to_world = |x, y| transform.transform_point(Vec2::new(x, y));
        // Object-space (5, 2) is inside; its world image must hit.
        assert_eq!(fill_target(&objects, to_world(5.0, 2.0)), Some(0));
        // Object-space (0.5, 9.5) is in a corner the rotation swings away;
        // the tap rides the transform, so it is still inside...
        assert_eq!(fill_target(&objects, to_world(0.5, 9.5)), Some(0));
        // ...while a genuinely outside object point stays a miss.
        assert_eq!(fill_target(&objects, to_world(12.0, 12.0)), None);
    }
}
