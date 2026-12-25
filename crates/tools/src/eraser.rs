//! Eraser hit-testing: a swept eraser path cut against a page's objects so
//! a shell can erase *parts* of drawings, not just whole steps.
//!
//! Freehand ink is *cut*, never deleted wholesale where cutting is
//! meaningful: sweeping over part of an open stroke removes only the
//! covered length and leaves the surviving ends as new fragments; a closed
//! stroked ring (an unfilled outline) is sliced into arcs along the sweep;
//! and a filled region has the eraser's swept capsule boolean-subtracted
//! from it ([`ink_geometry::boolean_paths`]), so only the touched part of
//! the fill disappears. What is left — text, groups, compound or
//! transformed geometry the cut path cannot express — keeps the
//! object-eraser behavior where a touch marks the entire [`VectorObject`]
//! for removal (the state layer records it as an invertible
//! delete/restore). Everything here is pure geometry with no page
//! mutation, so the exact same test drives the native shell and the wasm
//! demo.
//!
//! Coordinates are world space throughout: callers convert screen samples to
//! canvas coordinates (see [`ink_core::Viewport::screen_to_canvas`]) and turn
//! a screen-pixel eraser radius into world units by dividing by the zoom.

use ink_core::{ObjectId, ObjectKind, VectorObject};
use ink_geometry::{Affine, Path, PathOp, Rect, Vec2, boolean_paths, point_segment_distance};

/// Curve-flattening tolerance as a fraction of the effective hit radius.
/// Keeping the chord error well under the distance that actually decides a
/// hit means the flattening never turns a clear miss into a false touch (or
/// the reverse) for ordinary stroke and shape geometry.
const FLATTEN_RATIO: f64 = 0.25;

/// Whether `object` is touched by an eraser sweeping along `path` (a
/// world-space polyline of the pointer positions) with world-space `radius`.
///
/// Rules, matching what users expect from a vector object eraser:
/// - A stroked path is hit when the eraser comes within `radius` of its
///   centerline, plus half the stroke width so thin ink stays easy to grab.
/// - A filled closed shape is hit both by grazing its edge and by landing
///   anywhere inside its outline.
/// - Groups and unoutlined text fall back to their (radius-grown) bounding
///   box, the most faithful test available before outlines are generated.
#[must_use]
pub fn object_touched(object: &VectorObject, path: &[Vec2], radius: f64) -> bool {
    if path.is_empty() || !radius.is_finite() {
        return false;
    }
    let stroke_half = object
        .style
        .strokes
        .iter()
        .map(|s| s.width.max(0.0) * 0.5)
        .fold(0.0_f64, f64::max);
    let hit = radius.max(0.0) + stroke_half;

    let Some(bounds) = object.world_bounds() else {
        return false;
    };
    // Conservative disjoint-bounds reject before any curve work: the eraser's
    // swept bounding box grown by the hit radius must overlap the object.
    let Some(swept) = Rect::from_points(path).map(|b| b.expand(hit)) else {
        return false;
    };
    if !swept.intersects(&bounds) {
        return false;
    }

    let world = object.path.transformed(&object.transform);
    if world.is_empty() {
        // Groups carry no geometry and unoutlined text reports estimated
        // bounds: a point-in-(grown)-bounds test is the honest answer.
        let grown = bounds.expand(hit);
        return path.iter().any(|p| grown.contains(*p));
    }

    let tol = (hit * FLATTEN_RATIO).max(1e-3);
    let has_fill = object
        .style
        .fills
        .iter()
        .any(|f| !f.paint.is_none() && f.opacity > 0.0);

    // The swept path as segments; a lone tap is a degenerate zero-length
    // segment, so a single probe stays a valid polyline for the tests below.
    let strokes: Vec<(Vec2, Vec2)> = if path.len() == 1 {
        vec![(path[0], path[0])]
    } else {
        path.windows(2).map(|w| (w[0], w[1])).collect()
    };

    for sub in world.flatten_subpaths(tol) {
        let pts = sub.points;
        if pts.len() < 2 {
            continue;
        }
        // Segment-to-segment proximity: symmetric, so a fast swipe that
        // crosses a thin stroke between two samples is caught even when
        // neither sample sits near it.
        for g in pts.windows(2) {
            for &(a, b) in &strokes {
                if segments_within(a, b, g[0], g[1], hit) {
                    return true;
                }
            }
        }
        // A filled closed region is erased by touching its interior, not just
        // its outline.
        if sub.closed && has_fill {
            for &p in path {
                if point_in_polygon(p, &pts) {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether segments `a..b` and `c..d` come within `r` of each other. In 2D
/// the closest approach of two non-crossing segments is always one of the
/// four endpoint-to-segment distances, so those tests plus a proper-crossing
/// check are exact.
fn segments_within(a: Vec2, b: Vec2, c: Vec2, d: Vec2, r: f64) -> bool {
    point_segment_distance(a, c, d) <= r
        || point_segment_distance(b, c, d) <= r
        || point_segment_distance(c, a, b) <= r
        || point_segment_distance(d, a, b) <= r
        || segments_cross(a, b, c, d)
}

/// Strict proper-intersection test for two segments (endpoint touches are
/// already covered by the endpoint-distance checks in [`segments_within`]).
fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o1 = (b - a).cross(c - a);
    let o2 = (b - a).cross(d - a);
    let o3 = (d - c).cross(a - c);
    let o4 = (d - c).cross(b - c);
    ((o1 > 0.0) != (o2 > 0.0)) && ((o3 > 0.0) != (o4 > 0.0))
}

/// The ids of the objects touched by the eraser, in paint order (bottom
/// first). Callers removing them should iterate the result from the end so
/// the recorded paint-order indices stay exact (see `ink_state::Change`).
#[must_use]
pub fn erase_hits(objects: &[VectorObject], path: &[Vec2], radius: f64) -> Vec<ObjectId> {
    objects
        .iter()
        .filter(|object| object_touched(object, path, radius))
        .map(|object| object.id)
        .collect()
}

/// Even-odd ray-cast point-in-polygon test over a flattened ring.
fn point_in_polygon(p: Vec2, poly: &[Vec2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[j], poly[i]);
        if (a.y > p.y) != (b.y > p.y) {
            let x_hit = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if p.x < x_hit {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// What one eraser sweep does to a single object.
#[derive(Clone, Debug, PartialEq)]
pub enum EraseEdit {
    /// The sweep never reached the object.
    Miss,
    /// The whole object goes: it is fully covered, or it is not geometry the
    /// cut path can express (text and groups are removed intact).
    Remove,
    /// An open stroke or a closed outline ring is cut: the sweep removed
    /// some of its length and the surviving pieces are these world-space
    /// polylines (each ≥ two points), in the original direction order.
    Split {
        /// The stroke fragments that remain.
        fragments: Vec<Path>,
    },
    /// A filled region was partially covered: this world-space path is the
    /// fill minus the eraser's swept capsule (closed loops, holes wound
    /// against their container). The object's identity, style and z-order
    /// stay; only its geometry is replaced.
    Carve {
        /// The carved world-space path.
        path: Path,
    },
}

/// A single source segment is never split into more pieces than this, and a
/// stroke never grows past [`MAX_DENSE_POINTS`], bounding the work for
/// pathological geometry.
const MAX_SEGMENT_SPLITS: usize = 256;
const MAX_DENSE_POINTS: usize = 16_384;

/// Erases by *cutting* rather than always deleting whole objects: a sweep
/// over part of a pen line removes only the covered length, a closed
/// outline ring is sliced into arcs, and a filled region is boolean-
/// subtracted along the swept capsule ([`EraseEdit::Carve`]). Text, groups
/// and geometry the cuts cannot express keep whole-object removal
/// ([`EraseEdit::Remove`] when [`object_touched`] fires); a fully covered
/// fill is removed too.
#[must_use]
pub fn erase_object(object: &VectorObject, path: &[Vec2], radius: f64) -> EraseEdit {
    if path.is_empty() || !radius.is_finite() {
        return EraseEdit::Miss;
    }
    let stroke_half = object
        .style
        .strokes
        .iter()
        .map(|s| s.width.max(0.0) * 0.5)
        .fold(0.0_f64, f64::max);
    let hit = radius.max(0.0) + stroke_half;

    let Some(bounds) = object.world_bounds() else {
        return EraseEdit::Miss;
    };
    let Some(swept) = Rect::from_points(path).map(|b| b.expand(hit)) else {
        return EraseEdit::Miss;
    };
    if !swept.intersects(&bounds) {
        return EraseEdit::Miss;
    }

    let world = object.path.transformed(&object.transform);
    let tol = (hit * FLATTEN_RATIO).max(1e-3);
    let subpaths = world.flatten_subpaths(tol);

    let plain_path = matches!(object.kind, ObjectKind::Path)
        && object.transform == Affine::IDENTITY
        && subpaths.len() == 1
        && subpaths[0].points.len() >= 2;
    let stroked = object
        .style
        .strokes
        .iter()
        .any(|s| !s.paint.is_none() && s.width > 0.0);
    let filled = object
        .style
        .fills
        .iter()
        .any(|f| !f.paint.is_none() && f.opacity > 0.0);

    let eraser: Vec<(Vec2, Vec2)> = if path.len() == 1 {
        vec![(path[0], path[0])]
    } else {
        path.windows(2).map(|w| (w[0], w[1])).collect()
    };

    // A single open, unfilled, untransformed stroke is cut by runs: remove
    // the covered length, keep the surviving ends as fragments.
    if plain_path && stroked && !filled && !subpaths[0].closed {
        let dense = densify(&subpaths[0].points, (hit * 0.5).max(1e-3));
        let (touched, fragments) = cut_runs(&dense, &eraser, hit, false);
        return match (touched, fragments.is_empty()) {
            (false, _) => EraseEdit::Miss,
            (true, true) => EraseEdit::Remove,
            (true, false) => EraseEdit::Split { fragments },
        };
    }

    // A single closed stroked ring (an unfilled outline): the same run cut
    // on the cyclic point sequence slices it into open arcs.
    if plain_path && stroked && !filled && subpaths[0].closed && subpaths[0].points.len() >= 3 {
        let mut cyclic = densify(&subpaths[0].points, (hit * 0.5).max(1e-3));
        // Re-close the loop so a sweep across the start/end seam cuts there
        // too; the duplicate anchor is dropped by the run scan.
        if let (Some(&first), Some(&last)) = (cyclic.first(), cyclic.last()) {
            if first != last {
                cyclic.push(first);
            }
        }
        let (touched, fragments) = cut_runs(&cyclic, &eraser, hit, true);
        return match (touched, fragments.is_empty()) {
            (false, _) => EraseEdit::Miss,
            (true, true) => EraseEdit::Remove,
            (true, false) => EraseEdit::Split { fragments },
        };
    }

    // A filled region loses exactly the area the eraser disc swept over:
    // boolean Subtract against the swept capsule. Identity transforms only:
    // the carve is computed and stored in world space. A sweep that covers
    // no fill area at all is a miss for a carvable object — grazing a fill
    // erases nothing — while geometry the kernel cannot express falls back
    // to whole-object removal below.
    let carvable = matches!(object.kind, ObjectKind::Path)
        && object.transform == Affine::IDENTITY
        && filled
        && !world.is_empty();
    if carvable {
        let kept = decimate_sweep(path, radius.max(0.0));
        let swept_windows: Vec<(Vec2, Vec2)> = if kept.len() == 1 {
            vec![(kept[0], kept[0])]
        } else {
            kept.windows(2).map(|w| (w[0], w[1])).collect()
        };
        if let Some(edit) = carve_fill(&world, &swept_windows, radius.max(0.0)) {
            return edit;
        }
        if subpaths.len() == 1 {
            // Single-region fill the sweep never bit into: nothing to erase,
            // and there is no separate stroke length to cut.
            return EraseEdit::Miss;
        }
    }

    if object_touched(object, path, radius) {
        EraseEdit::Remove
    } else {
        EraseEdit::Miss
    }
}

/// Walks a dense point sequence, dropping the points covered by the eraser
/// segments and collecting the surviving runs into polyline paths. With
/// `cyclic`, a run reaching the end of an implicitly closed sequence (last
/// point equals the first) continues into the head run, so a ring with an
/// untouched seam yields one arc spanning the seam instead of two broken
/// ones. Returns whether anything was covered and the runs of length ≥ 2.
fn cut_runs(dense: &[Vec2], eraser: &[(Vec2, Vec2)], hit: f64, cyclic: bool) -> (bool, Vec<Path>) {
    let covered: Vec<bool> = dense
        .iter()
        .map(|p| {
            eraser
                .iter()
                .any(|&(a, b)| point_segment_distance(*p, a, b) <= hit)
        })
        .collect();
    let touched = covered.iter().any(|&c| c);
    if !touched {
        return (false, Vec::new());
    }
    let mut fragments: Vec<Path> = Vec::new();
    // For a cyclic sequence start the walk at a covered point, so no run
    // ever wraps around the end of the array.
    let start = if cyclic {
        covered.iter().position(|&c| c).unwrap_or(0)
    } else {
        0
    };
    let mut current: Vec<Vec2> = Vec::new();
    for k in 0..dense.len() {
        let i = (start + k) % dense.len();
        if covered[i] {
            if current.len() >= 2 {
                fragments.push(polyline(&current));
            }
            current.clear();
        } else if current.last() != Some(&dense[i]) {
            // Skip the duplicated closing anchor (and any zero-length repeat).
            current.push(dense[i]);
        }
    }
    if cyclic {
        // The ring closes on itself: the head and tail runs are the same
        // arc when nothing was cut between them.
        if !current.is_empty() && fragments.first().is_some_and(|f| f.point_count() >= 2) {
            let mut merged = std::mem::take(&mut current);
            let head = fragments.remove(0);
            for p in head.points() {
                if merged.last() != Some(p) {
                    merged.push(*p);
                }
            }
            fragments.insert(0, polyline(&merged));
        } else if current.len() >= 2 {
            fragments.push(polyline(&current));
        }
    } else if current.len() >= 2 {
        fragments.push(polyline(&current));
    }
    (touched, fragments)
}

/// Thins a sweep polyline for the (quadratic) boolean kernel: a stretch is
/// replaced by its chord whenever every dropped point still lies within
/// `radius` of it — the capsule of the chord then covers the capsule of the
/// stretch. When a bend pushes a drop out of the capsule the joints since
/// the anchor are kept and a new chord starts; endpoints always survive.
/// A lone tap (or a degenerate radius) decimates to the polyline itself.
fn decimate_sweep(path: &[Vec2], radius: f64) -> Vec<Vec2> {
    let mut kept: Vec<Vec2> = Vec::with_capacity(path.len());
    if path.len() < 2 {
        return path.to_vec();
    }
    kept.push(path[0]);
    let mut pending: Vec<Vec2> = Vec::new();
    for &p in &path[1..path.len().saturating_sub(1)] {
        let chord_ok = radius > 0.0
            && pending
                .iter()
                .all(|&q| point_segment_distance(q, *kept.last().unwrap(), p) <= radius);
        if chord_ok {
            pending.push(p);
        } else {
            kept.extend(std::mem::take(&mut pending));
            kept.push(p);
        }
    }
    let last = *path.last().unwrap();
    let chord_ok = radius > 0.0
        && pending
            .iter()
            .all(|&q| point_segment_distance(q, *kept.last().unwrap(), last) <= radius);
    if chord_ok {
        kept.push(last);
    } else {
        kept.extend(pending);
        if kept.last() != Some(&last) {
            kept.push(last);
        }
    }
    kept
}

/// Subtracts the eraser's swept capsule from a filled world-space path.
///
/// Returns `None` when the sweep physically covers no fill area (a pure
/// graze of a companion stroke line), leaving the caller's fallback to
/// decide; `Remove` when the eraser eats the whole region; `Carve` with the
/// resulting world path otherwise.
fn carve_fill(world: &Path, eraser: &[(Vec2, Vec2)], radius: f64) -> Option<EraseEdit> {
    if radius <= 0.0 {
        return None;
    }
    // Cheap physical-coverage probe: the disc must either cross the region
    // boundary or land inside the region itself (non-zero winding, matching
    // how the renderer fills self-overlapping contours).
    let boundary: Vec<(Vec2, Vec2)> = world
        .flatten_subpaths((radius * 0.25).max(1e-3))
        .into_iter()
        .flat_map(|sub| {
            let mut pts = sub.points;
            if sub.closed && pts.len() >= 2 {
                let first = pts[0];
                pts.push(first);
            }
            pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
        })
        .collect();
    let crosses_boundary = boundary.iter().any(|&(a, b)| {
        eraser
            .iter()
            .any(|&(c, d)| segments_within(a, b, c, d, radius))
    });
    let inside = eraser.iter().any(|&(a, b)| {
        [a, b]
            .into_iter()
            .any(|p| crate::fill::path_contains(world, p, false))
    });
    if !crosses_boundary && !inside {
        return None;
    }

    let swept = swept_region(eraser, radius);
    let tol = (radius * 0.02).max(1e-4);
    let carved = boolean_paths(PathOp::Subtract, world, &swept, tol);
    let removed_area = net_signed_area(world, tol) - net_signed_area(&carved, tol);
    if carved.is_empty() {
        return Some(EraseEdit::Remove);
    }
    // A cut smaller than a thousandth of the disc's area lives below the
    // flattening noise: treat it as no visible change.
    if removed_area <= radius * radius * 1e-3 {
        return Some(EraseEdit::Miss);
    }
    Some(EraseEdit::Carve { path: carved })
}

/// Signed area of every flattened loop summed without absolutes, so holes
/// (wound against their container by the boolean kernel) subtract from their
/// container. Matches what the non-zero fill rule actually paints; self
/// overlapping contours count twice, which is exactly the painted area.
fn net_signed_area(path: &Path, tol: f64) -> f64 {
    path.flatten_subpaths(tol)
        .into_iter()
        .map(|sub| {
            let pts = sub.points;
            if pts.len() < 3 {
                return 0.0;
            }
            let origin = pts[0];
            let mut sum = 0.0;
            for pair in pts.windows(2) {
                sum += (pair[0] - origin).cross(pair[1] - origin);
            }
            if sub.closed {
                sum += (pts[pts.len() - 1] - origin).cross(pts[0] - origin);
            }
            sum * 0.5
        })
        .sum()
}

/// Discs used to round the capsule ends: a 20-gon keeps the chord error at
/// ~1.2% of the radius, invisible for an eraser bite.
const DISC_SIDES: usize = 20;

/// Builds the eraser's swept region as one compound path: a stadium per
/// sweep segment plus a disc at every segment endpoint, all wound the same
/// way so the boolean kernel's non-zero test unions them into one capsule.
/// Repeated coincident discs at interior joints cost nothing (the kernel
/// classifies the duplicated edges as one region).
fn swept_region(eraser: &[(Vec2, Vec2)], radius: f64) -> Path {
    let mut path = Path::new();
    for &(a, b) in eraser {
        push_disc(&mut path, a, radius);
        push_disc(&mut path, b, radius);
        if a.distance(b) <= radius * 1e-6 {
            continue; // A degenerate window is just its disc.
        }
        let d = b - a;
        let Some(n) = Vec2::new(-d.y, d.x).normalize().map(|n| n * radius) else {
            continue; // Non-finite sweep points already rejected upstream.
        };
        // CCW stadium: -n side forward, +n side back.
        path.move_to(a - n);
        path.line_to(b - n);
        path.line_to(b + n);
        path.line_to(a + n);
        path.close();
    }
    path
}

/// Appends a CCW regular polygon approximating a disc at `center`.
fn push_disc(path: &mut Path, center: Vec2, radius: f64) {
    let mut first = true;
    for i in 0..DISC_SIDES {
        let a = std::f64::consts::TAU * (i as f64) / (DISC_SIDES as f64);
        let p = center + Vec2::new(a.cos(), a.sin()) * radius;
        if first {
            path.move_to(p);
            first = false;
        } else {
            path.line_to(p);
        }
    }
    path.close();
}

/// Splits every segment longer than `step` so a sweep crossing a stroke
/// between two original samples still registers as a cut point.
fn densify(points: &[Vec2], step: f64) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(points.len());
    if points.is_empty() {
        return out;
    }
    out.push(points[0]);
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let splits = if step > 0.0 {
            (a.distance(b) / step).ceil() as usize
        } else {
            1
        };
        let splits = splits.clamp(1, MAX_SEGMENT_SPLITS);
        for k in 1..=splits {
            if out.len() >= MAX_DENSE_POINTS {
                return out;
            }
            out.push(a.lerp(b, k as f64 / splits as f64));
        }
    }
    out
}

/// Builds an open world-space polyline from a run of points.
fn polyline(points: &[Vec2]) -> Path {
    let mut path = Path::new();
    if let Some(first) = points.first() {
        path.move_to(*first);
        for p in &points[1..] {
            path.line_to(*p);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::{
        EraseEdit, cut_runs, decimate_sweep, erase_hits, erase_object, net_signed_area,
        object_touched,
    };
    use ink_core::{NotebookId, Page, Style, VectorObject};
    use ink_geometry::{Path, Rect, Rgba8, Vec2, point_segment_distance};

    fn stroked(width: f64) -> Style {
        Style::stroked(Rgba8::new(0, 0, 0, 255), width)
    }

    fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> VectorObject {
        let mut path = Path::new();
        path.move_to(Vec2::new(x0, y0));
        path.line_to(Vec2::new(x1, y1));
        VectorObject::new_path(path).with_style(stroked(2.0))
    }

    fn filled_rect() -> VectorObject {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 100.0, 100.0));
        VectorObject::new_path(path).with_style(Style::filled(Rgba8::new(10, 10, 10, 255)))
    }

    #[test]
    fn a_point_on_a_stroke_hits_it() {
        let object = line(0.0, 0.0, 100.0, 0.0);
        assert!(object_touched(&object, &[Vec2::new(50.0, 0.0)], 4.0));
    }

    #[test]
    fn distance_beyond_the_radius_misses() {
        let object = line(0.0, 0.0, 100.0, 0.0);
        // 30 world units away, a 4-unit eraser plus 1-unit half width misses.
        assert!(!object_touched(&object, &[Vec2::new(50.0, 30.0)], 4.0));
        // A wide eraser still reaches it.
        assert!(object_touched(&object, &[Vec2::new(50.0, 30.0)], 40.0));
    }

    #[test]
    fn stroke_width_widens_the_grab() {
        let thin = line(0.0, 0.0, 100.0, 0.0);
        let fat = VectorObject::new_path({
            let mut p = Path::new();
            p.move_to(Vec2::new(0.0, 0.0));
            p.line_to(Vec2::new(100.0, 0.0));
            p
        })
        .with_style(stroked(40.0));
        let probe = [Vec2::new(50.0, 12.0)];
        assert!(!object_touched(&thin, &probe, 2.0));
        assert!(object_touched(&fat, &probe, 2.0));
    }

    #[test]
    fn a_fast_swipe_across_a_thin_stroke_still_hits() {
        let object = line(0.0, 0.0, 0.0, 100.0);
        // Two samples that jump over the vertical line; the segment between
        // them crosses it.
        let path = [Vec2::new(-20.0, 50.0), Vec2::new(20.0, 50.0)];
        assert!(object_touched(&object, &path, 1.0));
    }

    #[test]
    fn touching_a_fill_interior_erases_it() {
        let object = filled_rect();
        // Inside the shape, far from any edge.
        assert!(object_touched(&object, &[Vec2::new(50.0, 50.0)], 1.0));
        // Outside the shape and beyond the radius.
        assert!(!object_touched(&object, &[Vec2::new(400.0, 400.0)], 2.0));
    }

    #[test]
    fn an_unstroked_interior_is_left_alone_when_only_outlined() {
        // A closed path with only a stroke (no fill): the interior is empty,
        // so a center point must not hit it.
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 100.0, 100.0));
        let object = VectorObject::new_path(path).with_style(stroked(2.0));
        assert!(!object_touched(&object, &[Vec2::new(50.0, 50.0)], 2.0));
        // But the edge is grabbable.
        assert!(object_touched(&object, &[Vec2::new(50.0, 0.0)], 2.0));
    }

    #[test]
    fn empty_paths_never_hit() {
        let object = line(0.0, 0.0, 10.0, 0.0);
        assert!(!object_touched(&object, &[], 10.0));
    }

    #[test]
    fn hits_are_reported_in_paint_order() {
        let mut page = Page::new(NotebookId::new(), "P");
        let mut a = line(0.0, 0.0, 10.0, 0.0);
        a.z_index = 0;
        let mut b = line(0.0, 5.0, 10.0, 5.0);
        b.z_index = 1;
        let (ia, ib) = (a.id, b.id);
        page.scene.insert(a);
        page.scene.insert(b);
        let hits = erase_hits(page.scene.objects(), &[Vec2::new(5.0, 2.0)], 4.0);
        assert_eq!(
            hits,
            vec![ia, ib],
            "both lines are within reach, bottom first"
        );

        // A tighter eraser reaches only the near line.
        let hits = erase_hits(page.scene.objects(), &[Vec2::new(5.0, 0.0)], 1.0);
        assert_eq!(hits, vec![ia]);
    }

    #[test]
    fn cutting_a_stroke_leaves_the_untouched_ends() {
        let object = line(0.0, 0.0, 100.0, 0.0);
        // A short vertical sweep crossing the middle of the horizontal line.
        let edit = erase_object(
            &object,
            &[Vec2::new(50.0, -10.0), Vec2::new(50.0, 10.0)],
            5.0,
        );
        match edit {
            EraseEdit::Split { fragments } => {
                assert_eq!(fragments.len(), 2, "both ends survive as fragments");
                for fragment in &fragments {
                    assert!(fragment.validate().is_ok());
                    assert!(
                        fragment.point_count() >= 2,
                        "each fragment is a fresh polyline"
                    );
                }
            }
            other => panic!("expected a split, got {other:?}"),
        }
    }

    #[test]
    fn a_fully_covered_stroke_is_removed_not_split() {
        let object = line(0.0, 0.0, 10.0, 0.0);
        // A fat eraser laid right along the whole line.
        let edit = erase_object(&object, &[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)], 20.0);
        assert_eq!(edit, EraseEdit::Remove);
    }

    #[test]
    fn a_miss_leaves_the_stroke_whole() {
        let object = line(0.0, 0.0, 100.0, 0.0);
        let edit = erase_object(&object, &[Vec2::new(50.0, 50.0)], 5.0);
        assert_eq!(edit, EraseEdit::Miss);
    }

    #[test]
    fn a_center_tap_carves_a_hole_instead_of_removing_the_fill() {
        let object = filled_rect();
        let edit = erase_object(&object, &[Vec2::new(50.0, 50.0)], 2.0);
        let EraseEdit::Carve { path } = edit else {
            panic!("a tap inside a fill should carve, got {edit:?}");
        };
        assert!(path.validate().is_ok());
        assert!(
            path.flatten_subpaths(0.1).len() >= 2,
            "the outline plus a hole loop"
        );
        // The bite is gone, the far corners are not.
        assert!(!crate::fill::path_contains(
            &path,
            Vec2::new(50.0, 50.0),
            false
        ));
        assert!(crate::fill::path_contains(
            &path,
            Vec2::new(5.0, 5.0),
            false
        ));
        // Most of the area survives.
        let before = net_signed_area(&object.path, 0.1);
        let after = net_signed_area(&path, 0.1);
        assert!(
            after > before * 0.9 && after < before,
            "only the disc's area was removed: {before} -> {after}"
        );
    }

    #[test]
    fn a_swipe_across_a_corner_removes_only_the_bit() {
        let object = filled_rect();
        // A short diagonal sweep over the top-right corner, reaching past
        // both edges so the bite detaches fully.
        let edit = erase_object(
            &object,
            &[Vec2::new(90.0, 90.0), Vec2::new(115.0, 115.0)],
            6.0,
        );
        let EraseEdit::Carve { path } = edit else {
            panic!("expected a carve, got {edit:?}");
        };
        // Inside the swept band: gone. Elsewhere in the rect: intact.
        assert!(!crate::fill::path_contains(
            &path,
            Vec2::new(98.0, 98.0),
            false
        ));
        for corner in [(2.0, 2.0), (98.0, 2.0), (2.0, 98.0)] {
            assert!(
                crate::fill::path_contains(&path, Vec2::new(corner.0, corner.1), false),
                "{corner:?} should survive the corner bite",
            );
        }
        let removed = net_signed_area(&object.path, 0.1) - net_signed_area(&path, 0.1);
        assert!(
            removed > 0.0 && removed < 10_000.0 * 0.2,
            "the bite is a local fraction of the fill: {removed}"
        );
    }

    #[test]
    fn a_fully_covered_fill_is_removed_not_carved() {
        let object = filled_rect();
        // A fat sweep laid diagonally across the whole square.
        let edit = erase_object(
            &object,
            &[Vec2::new(-10.0, 0.0), Vec2::new(110.0, 100.0)],
            100.0,
        );
        assert_eq!(edit, EraseEdit::Remove);
    }

    #[test]
    fn grazing_a_fill_without_covering_any_of_it_erases_nothing() {
        let object = filled_rect();
        // Just outside the top edge, never entering the region.
        let edit = erase_object(
            &object,
            &[Vec2::new(20.0, -2.0), Vec2::new(80.0, -2.0)],
            1.0,
        );
        assert_eq!(edit, EraseEdit::Miss);
    }

    #[test]
    fn a_closed_outline_ring_is_sliced_into_arcs() {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 100.0, 100.0));
        path.close();
        let object = VectorObject::new_path(path).with_style(stroked(2.0));
        // Cut through the right edge only: one arc from the seam, around
        // the left side, back to the seam.
        let edit = erase_object(
            &object,
            &[Vec2::new(100.0, 40.0), Vec2::new(100.0, 60.0)],
            5.0,
        );
        let EraseEdit::Split { fragments } = edit else {
            panic!("expected an arc split, got {edit:?}");
        };
        assert_eq!(fragments.len(), 1, "one seam-to-seam arc survives");
        let dense = fragments[0].points();
        assert!(dense.len() >= 4, "the arc spans most of the perimeter");
        // The removed span hugs the cut on the right edge; the far corners
        // stay in the fragment.
        assert!(
            dense.iter().all(|p| point_segment_distance(
                *p,
                Vec2::new(100.0, 40.0),
                Vec2::new(100.0, 60.0)
            ) > 5.0),
            "no surviving point sits inside the cut"
        );
        assert!(
            dense
                .iter()
                .any(|p| (*p - Vec2::new(0.0, 0.0)).length() < 1.0),
            "the arc reaches the far corner"
        );
    }

    #[test]
    fn cutting_a_bite_out_of_a_donut_leaves_both_rings_notched() {
        // Outer square wound CCW-on-screen, inner hole wound the other way.
        let mut donut = Path::new();
        donut.push_rect(&Rect::new(0.0, 0.0, 100.0, 100.0));
        donut.move_to(Vec2::new(30.0, 30.0));
        donut.line_to(Vec2::new(30.0, 70.0));
        donut.line_to(Vec2::new(70.0, 70.0));
        donut.line_to(Vec2::new(70.0, 30.0));
        donut.close();
        let object =
            VectorObject::new_path(donut).with_style(Style::filled(Rgba8::new(10, 10, 10, 255)));
        // Bite through the ring band on the right side.
        let edit = erase_object(
            &object,
            &[Vec2::new(85.0, 40.0), Vec2::new(85.0, 60.0)],
            6.0,
        );
        let EraseEdit::Carve { path } = edit else {
            panic!("expected a carve, got {edit:?}");
        };
        // The band above and below the bite remains; the bitten point and
        // the hole do not fill.
        assert!(crate::fill::path_contains(
            &path,
            Vec2::new(85.0, 20.0),
            false
        ));
        assert!(crate::fill::path_contains(
            &path,
            Vec2::new(85.0, 80.0),
            false
        ));
        assert!(!crate::fill::path_contains(
            &path,
            Vec2::new(85.0, 50.0),
            false
        ));
        assert!(!crate::fill::path_contains(
            &path,
            Vec2::new(50.0, 50.0),
            false
        ));
    }

    #[test]
    fn a_long_straight_sweep_decimates_to_its_endpoints() {
        let line: Vec<Vec2> = (0..50).map(|k| Vec2::new(k as f64, 0.0)).collect();
        let kept = decimate_sweep(&line, 5.0);
        assert_eq!(kept, vec![line[0], *line.last().unwrap()]);
    }

    #[test]
    fn a_sweep_around_a_tight_bend_keeps_the_corner() {
        let bend = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
        ];
        let kept = decimate_sweep(&bend, 1.0);
        assert_eq!(kept, bend.to_vec(), "the corner point must survive");
    }

    #[test]
    fn cut_runs_on_a_ring_keep_the_arc_across_the_seam() {
        // Square ring with a midpoint on the top edge, plus the duplicated
        // closing anchor: the cut covers only that midpoint.
        let ring = [
            Vec2::new(0.0, 1.0),
            Vec2::new(0.5, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 1.0),
        ];
        let eraser = [(Vec2::new(0.4, 1.0), Vec2::new(0.6, 1.0))];
        let (touched, fragments) = cut_runs(&ring, &eraser, 0.05, true);
        assert!(touched);
        assert_eq!(fragments.len(), 1, "one arc spanning the start");
        let pts: Vec<Vec2> = fragments[0].points().to_vec();
        assert_eq!(
            pts,
            vec![
                Vec2::new(1.0, 1.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 1.0),
            ],
            "the arc runs from just after the cut, past the seam, to just before it"
        );
    }
}
