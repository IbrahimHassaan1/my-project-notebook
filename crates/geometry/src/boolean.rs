//! Boolean path operations: union, subtract, intersect and exclude (E4-T4).
//!
//! The kernel is an arrangement-based boolean on flattened polygons:
//!
//! 1. both paths are flattened to polylines; open subpaths are treated as
//!    closed (matching how Illustrator's Pathfinder closes open paths);
//! 2. every edge is split at every intersection — including self-
//!    intersections within one path and coincident (overlapping) edges;
//! 3. each resulting sub-edge is classified by evaluating the operation's
//!    membership on both sides of its midpoint (probing along the normal),
//!    where "inside" is a non-zero winding number over the original edges;
//! 4. kept sub-edges are deduplicated (coincident boundaries collapse) and
//!    chained into closed loops with the interior on the left, so holes are
//!    wound opposite to their containing boundary and render empty under
//!    non-zero fill.
//!
//! Robustness comes from scale-aware tolerances: the snap/probe tolerance is
//! `max(|coordinate|) × 1e-12` (clamped to `[1e-12, 1e-3]`), which tracks
//! f64 noise at extreme coordinates — booleans of 100-unit squares a billion
//! units from the origin behave exactly like ones at the origin.
//!
//! Cost is O(E²) in the total flattened edge count, the documented trade-off
//! for hand-authored boolean inputs. Output curves are polylines (flattening
//! is inherent to polygon booleans); callers choose flatness through
//! `flatten_tolerance`.

use std::collections::HashMap;

use crate::path::Path;
use crate::vec2::Vec2;

/// Which boolean operation to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathOp {
    /// A ∪ B.
    Union,
    /// A − B (B carves A).
    Subtract,
    /// A ∩ B.
    Intersect,
    /// A △ B (symmetric difference).
    Exclude,
}

/// Applies `op` to two paths (E4-T4.1).
///
/// Curves are flattened so the chord error stays below `flatten_tolerance`
/// (defaults to `0.25` when not finite or not positive); open subpaths are
/// treated as closed. The result holds closed polyline subpaths with holes
/// wound opposite to their containing boundary. An empty path is returned
/// when the operation leaves nothing (e.g. subtracting a shape from itself).
#[must_use]
pub fn boolean_paths(op: PathOp, a: &Path, b: &Path, flatten_tolerance: f64) -> Path {
    let tolerance = if flatten_tolerance.is_finite() && flatten_tolerance > 0.0 {
        flatten_tolerance
    } else {
        0.25
    };
    let loops = boolean_loops(op, &a.flatten(tolerance), &b.flatten(tolerance));
    let mut path = Path::new();
    for points in loops {
        path.move_to(points[0]);
        for p in &points[1..] {
            path.line_to(*p);
        }
        path.close();
    }
    path
}

/// [`boolean_paths`] on already-flattened polylines; every polyline is
/// implicitly closed. Exposed for callers that keep flattened geometry
/// around (repeated operations on the same artwork) and for tests.
#[must_use]
pub fn boolean_loops(op: PathOp, a: &[Vec<Vec2>], b: &[Vec<Vec2>]) -> Vec<Vec<Vec2>> {
    let edges_a = collect_edges(a);
    let edges_b = collect_edges(b);
    if edges_a.is_empty() || edges_b.is_empty() {
        return passthrough(op, a, b, edges_a.is_empty(), edges_b.is_empty());
    }
    let scale = compute_scale(&edges_a, &edges_b);

    // Combined edge list; split points are gathered per edge, so a crossing
    // between any two edges (same or different path) ends up as a vertex on
    // both — this is what makes shared sub-edges comparable in step 3.
    let mut edges: Vec<Edge> = Vec::with_capacity(edges_a.len() + edges_b.len());
    edges.extend_from_slice(&edges_a);
    edges.extend_from_slice(&edges_b);

    let mut splits: Vec<Vec<(f64, Vec2)>> = vec![Vec::new(); edges.len()];
    for (i, edge) in edges.iter().enumerate() {
        splits[i].push((0.0, edge.from));
        splits[i].push((1.0, edge.to));
    }
    for i in 0..edges.len() {
        for j in (i + 1)..edges.len() {
            for hit in intersect_segments(edges[i], edges[j], &scale) {
                splits[i].push((hit.t, hit.point));
                splits[j].push((hit.u, hit.point));
            }
        }
    }

    // Materialize sub-edges (sorted, deduplicated within the snap grid).
    let mut pieces: Vec<Edge> = Vec::new();
    for (i, _) in edges.iter().enumerate() {
        let mut points = splits[i].clone();
        points.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut cleaned: Vec<Vec2> = Vec::with_capacity(points.len());
        for (_, p) in points {
            if cleaned
                .last()
                .is_none_or(|last| last.distance(p) > scale.snap)
            {
                cleaned.push(p);
            }
        }
        for pair in cleaned.windows(2) {
            if pair[0].distance(pair[1]) > scale.snap {
                pieces.push(Edge {
                    from: pair[0],
                    to: pair[1],
                });
            }
        }
    }

    // Keep boundary sub-edges: membership differs across the edge. The kept
    // direction always has the result interior on its left.
    let mut kept: Vec<Edge> = Vec::new();
    for edge in pieces {
        let dir = edge.to - edge.from;
        let Some(normal) = Vec2::new(-dir.y, dir.x).normalize() else {
            continue;
        };
        let mid = edge.from.lerp(edge.to, 0.5);
        let probe = normal * scale.probe;
        let left = member(
            op,
            winding_nonzero(&edges_a, mid + probe),
            winding_nonzero(&edges_b, mid + probe),
        );
        let right = member(
            op,
            winding_nonzero(&edges_a, mid - probe),
            winding_nonzero(&edges_b, mid - probe),
        );
        match (left, right) {
            (true, false) => kept.push(edge),
            (false, true) => kept.push(Edge {
                from: edge.to,
                to: edge.from,
            }),
            _ => {}
        }
    }

    let kept = resolve_duplicates(kept, &scale);
    chain_loops(&kept, &scale)
}

// ---------------------------------------------------------------------------
// Wire-level helpers
// ---------------------------------------------------------------------------

/// A directed boundary segment.
#[derive(Clone, Copy)]
struct Edge {
    from: Vec2,
    to: Vec2,
}

/// A crossing between two segments, with its parameter on each.
struct Hit {
    t: f64,
    u: f64,
    point: Vec2,
}

/// Scale-aware tolerances shared by splitting, probing and cleaning.
struct Scale {
    /// Point-merge / collinearity tolerance.
    snap: f64,
    /// Offset used when probing membership on either side of an edge.
    probe: f64,
}

/// Snapped lattice key for vertex identity.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key(i64, i64);

fn snap_key(p: Vec2, scale: &Scale) -> Key {
    Key(
        (p.x / scale.snap).round() as i64,
        (p.y / scale.snap).round() as i64,
    )
}

/// Turns flattened polylines into directed edges, implicitly closing each
/// polyline and dropping non-finite or exactly repeated points.
fn collect_edges(subpaths: &[Vec<Vec2>]) -> Vec<Edge> {
    let mut edges = Vec::new();
    for line in subpaths {
        let mut points: Vec<Vec2> = Vec::with_capacity(line.len() + 1);
        for &p in line {
            if !p.is_finite() {
                continue;
            }
            if points.last() != Some(&p) {
                points.push(p);
            }
        }
        if points.len() < 2 {
            continue;
        }
        for pair in points.windows(2) {
            edges.push(Edge {
                from: pair[0],
                to: pair[1],
            });
        }
        let first = points[0];
        let last = *points.last().unwrap();
        if first != last {
            edges.push(Edge {
                from: last,
                to: first,
            });
        }
    }
    edges
}

fn compute_scale(a: &[Edge], b: &[Edge]) -> Scale {
    let mut magnitude: f64 = 1.0;
    for edge in a.iter().chain(b) {
        for p in [edge.from, edge.to] {
            magnitude = magnitude.max(p.x.abs()).max(p.y.abs());
        }
    }
    let snap = (magnitude * 1e-12).clamp(1e-12, 1e-3);
    Scale {
        snap,
        probe: snap * 4.0,
    }
}

/// Result membership for a probe point.
fn member(op: PathOp, in_a: bool, in_b: bool) -> bool {
    match op {
        PathOp::Union => in_a || in_b,
        PathOp::Subtract => in_a && !in_b,
        PathOp::Intersect => in_a && in_b,
        PathOp::Exclude => in_a != in_b,
    }
}

/// Non-zero winding test of `p` against directed edges (ray to +x).
fn winding_nonzero(edges: &[Edge], p: Vec2) -> bool {
    let mut winding = 0i32;
    for edge in edges {
        let (u, v) = (edge.from, edge.to);
        if (u.y <= p.y) != (v.y <= p.y) {
            let x = u.x + (p.y - u.y) * (v.x - u.x) / (v.y - u.y);
            if x > p.x {
                winding += if v.y > u.y { 1 } else { -1 };
            }
        }
    }
    winding != 0
}

/// Intersections of two segments: zero points (disjoint / out of range),
/// one point (proper crossing or endpoint touch) or two points (the ends of
/// a collinear overlap).
fn intersect_segments(a: Edge, b: Edge, scale: &Scale) -> Vec<Hit> {
    let d1 = a.to - a.from;
    let d2 = b.to - b.from;
    let len1 = d1.length();
    let len2 = d2.length();
    if len1 <= scale.snap || len2 <= scale.snap {
        return Vec::new();
    }
    let denom = d1.cross(d2);
    if denom.abs() > 1e-12 * len1 * len2 {
        // Proper crossing (or touching) of two non-parallel lines.
        let t = (b.from - a.from).cross(d2) / denom;
        let u = (b.from - a.from).cross(d1) / denom;
        let t_eps = scale.snap / len1;
        let u_eps = scale.snap / len2;
        if t >= -t_eps && t <= 1.0 + t_eps && u >= -u_eps && u <= 1.0 + u_eps {
            let t = t.clamp(0.0, 1.0);
            let u = u.clamp(0.0, 1.0);
            return vec![Hit {
                t,
                u,
                point: a.from + d1 * t,
            }];
        }
        return Vec::new();
    }
    // Parallel: split only when collinear within tolerance.
    let distance = (b.from - a.from).cross(d1).abs() / len1;
    if distance > scale.snap * 2.0 {
        return Vec::new();
    }
    let t3 = (b.from - a.from).dot(d1) / (len1 * len1);
    let t4 = (b.to - a.from).dot(d1) / (len1 * len1);
    let lo = t3.min(t4).max(0.0);
    let hi = t3.max(t4).min(1.0);
    let t_eps = scale.snap / len1;
    if hi < lo - t_eps {
        return Vec::new();
    }
    let p_lo = a.from + d1 * lo;
    let p_hi = a.from + d1 * hi;
    let u_of = |p: Vec2| ((p - b.from).dot(d2) / (len2 * len2)).clamp(0.0, 1.0);
    let mut hits = vec![Hit {
        t: lo,
        u: u_of(p_lo),
        point: p_lo,
    }];
    if (hi - lo) * len1 > scale.snap {
        hits.push(Hit {
            t: hi,
            u: u_of(p_hi),
            point: p_hi,
        });
    }
    hits
}

/// Collapses coincident kept edges: same-direction duplicates keep a single
/// copy, opposite-direction pairs cancel (they bound no net region).
fn resolve_duplicates(edges: Vec<Edge>, scale: &Scale) -> Vec<Edge> {
    let mut index: HashMap<(Key, Key), usize> = HashMap::new();
    let mut groups: Vec<(Edge, i32)> = Vec::new();
    for edge in edges {
        let ka = snap_key(edge.from, scale);
        let kb = snap_key(edge.to, scale);
        if ka == kb {
            continue;
        }
        let sign = if ka < kb { 1 } else { -1 };
        let canon = if ka < kb { (ka, kb) } else { (kb, ka) };
        match index.get(&canon) {
            Some(&i) => groups[i].1 += sign,
            None => {
                index.insert(canon, groups.len());
                groups.push((edge, sign));
            }
        }
    }
    let mut out = Vec::with_capacity(groups.len());
    for (representative, net) in groups {
        if net == 0 {
            continue;
        }
        let rep_sign = if snap_key(representative.from, scale) < snap_key(representative.to, scale)
        {
            1
        } else {
            -1
        };
        out.push(if (net > 0) == (rep_sign > 0) {
            representative
        } else {
            Edge {
                from: representative.to,
                to: representative.from,
            }
        });
    }
    out
}

/// Chains directed boundary edges into closed loops (interior on the left).
///
/// When several edges leave a vertex, the walk takes the first one rotating
/// clockwise from the reversed incoming direction — the standard face rule
/// that keeps the traced face on the left.
fn chain_loops(edges: &[Edge], scale: &Scale) -> Vec<Vec<Vec2>> {
    let mut outgoing: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, edge) in edges.iter().enumerate() {
        outgoing
            .entry(snap_key(edge.from, scale))
            .or_default()
            .push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    for start in 0..edges.len() {
        if used[start] {
            continue;
        }
        let start_key = snap_key(edges[start].from, scale);
        let mut points = vec![edges[start].from];
        let mut current = start;
        used[start] = true;
        let mut closed = false;
        for _ in 0..=edges.len() {
            let edge = edges[current];
            let end_key = snap_key(edge.to, scale);
            if end_key == start_key {
                closed = true;
                break;
            }
            points.push(edge.to);
            let Some(candidates) = outgoing.get(&end_key) else {
                break;
            };
            let dir_in = edge.to - edge.from;
            let mut best: Option<(usize, f64)> = None;
            for &candidate in candidates {
                if used[candidate] {
                    continue;
                }
                let dir_out = edges[candidate].to - edges[candidate].from;
                let turn = clockwise_turn(dir_in, dir_out);
                if best.is_none_or(|(bi, bt)| turn < bt || (turn == bt && candidate < bi)) {
                    best = Some((candidate, turn));
                }
            }
            match best {
                Some((next, _)) => {
                    used[next] = true;
                    current = next;
                }
                None => break,
            }
        }
        if !closed || points.len() < 3 {
            continue;
        }
        let area = signed_area(&points);
        if area.abs() <= scale.snap * scale.snap {
            continue;
        }
        loops.push(points);
    }
    loops
}

/// Clockwise angular distance from `-dir_in` to `dir_out`, in `[0, 2π)`.
fn clockwise_turn(dir_in: Vec2, dir_out: Vec2) -> f64 {
    let back = -dir_in;
    let beta = back.cross(dir_out).atan2(back.dot(dir_out));
    if beta <= 0.0 {
        -beta
    } else {
        std::f64::consts::TAU - beta
    }
}

/// Shoelace signed area (positive when counterclockwise).
fn signed_area(points: &[Vec2]) -> f64 {
    let mut sum = 0.0;
    for pair in points.windows(2) {
        sum += pair[0].cross(pair[1]);
    }
    sum += points[points.len() - 1].cross(points[0]);
    sum * 0.5
}

/// Fast paths for empty or entirely non-finite inputs.
fn passthrough(
    op: PathOp,
    a: &[Vec<Vec2>],
    b: &[Vec<Vec2>],
    a_empty: bool,
    b_empty: bool,
) -> Vec<Vec<Vec2>> {
    if a_empty && b_empty {
        return Vec::new();
    }
    match (a_empty, b_empty) {
        (false, true) => {
            if matches!(op, PathOp::Union | PathOp::Subtract | PathOp::Exclude) {
                normalize_loops(a)
            } else {
                Vec::new()
            }
        }
        (true, false) => {
            if matches!(op, PathOp::Union | PathOp::Exclude) {
                normalize_loops(b)
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

fn normalize_loops(subpaths: &[Vec<Vec2>]) -> Vec<Vec<Vec2>> {
    let mut out = Vec::new();
    for line in subpaths {
        let mut points: Vec<Vec2> = Vec::with_capacity(line.len() + 1);
        for &p in line {
            if p.is_finite() && points.last() != Some(&p) {
                points.push(p);
            }
        }
        if points.len() >= 3 {
            out.push(points);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{PathOp, boolean_loops, boolean_paths};
    use crate::path::Path;
    use crate::random::XorShift64;
    use crate::vec2::Vec2;

    // ---- helpers -----------------------------------------------------

    fn poly(points: &[(f64, f64)]) -> Vec<Vec2> {
        points.iter().map(|&(x, y)| Vec2::new(x, y)).collect()
    }

    /// A counterclockwise rectangle at `(x, y)` (positive signed area).
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<Vec2> {
        poly(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
    }

    /// Translation-invariant shoelace: stays precise at extreme offsets
    /// where the naive one cancels catastrophically.
    fn area(loop_pts: &[Vec2]) -> f64 {
        let o = loop_pts[0];
        let mut sum = 0.0;
        for pair in loop_pts.windows(2) {
            sum += (pair[0] - o).cross(pair[1] - o);
        }
        sum += (loop_pts[loop_pts.len() - 1] - o).cross(loop_pts[0] - o);
        sum * 0.5
    }

    fn signed_total(loops: &[Vec<Vec2>]) -> f64 {
        loops.iter().map(|l| area(l)).sum()
    }

    fn assert_close(got: f64, want: f64) {
        assert!(
            (got - want).abs() <= 1e-6 * want.abs().max(1.0),
            "expected {want}, got {got}"
        );
    }

    /// A random counterclockwise parallelogram around `(cx, cy)`.
    fn random_quad(rng: &mut XorShift64, cx: f64, cy: f64) -> Vec<Vec2> {
        let e1 = Vec2::new(rng.range(20.0, 80.0), rng.range(-20.0, 20.0));
        let e2 = Vec2::new(rng.range(-20.0, 20.0), rng.range(20.0, 80.0));
        let (e1, e2) = if e1.cross(e2) < 0.0 {
            (e2, e1)
        } else {
            (e1, e2)
        };
        poly(&[
            (cx, cy),
            (cx + e1.x, cy + e1.y),
            (cx + e1.x + e2.x, cy + e1.y + e2.y),
            (cx + e2.x, cy + e2.y),
        ])
    }

    // ---- fixtures ----------------------------------------------------

    #[test]
    fn overlapping_squares_have_exact_areas_and_vertex_counts() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let b = vec![rect(5.0, 5.0, 10.0, 10.0)];

        let union = boolean_loops(PathOp::Union, &a, &b);
        assert_eq!(union.len(), 1);
        assert_eq!(union[0].len(), 8, "union is an octagon");
        assert_close(signed_total(&union), 175.0);

        let intersect = boolean_loops(PathOp::Intersect, &a, &b);
        assert_eq!(intersect.len(), 1);
        assert_eq!(intersect[0].len(), 4);
        assert_close(signed_total(&intersect), 25.0);

        let subtract = boolean_loops(PathOp::Subtract, &a, &b);
        assert_eq!(subtract.len(), 1);
        assert_eq!(subtract[0].len(), 6, "a minus b is an L-shape");
        assert_close(signed_total(&subtract), 75.0);

        let exclude = boolean_loops(PathOp::Exclude, &a, &b);
        assert_eq!(exclude.len(), 2, "two disjoint L-shapes");
        assert_close(signed_total(&exclude), 150.0);
    }

    #[test]
    fn identical_squares_collapse_and_cancel() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];

        for op in [PathOp::Union, PathOp::Intersect] {
            let result = boolean_loops(op, &a, &a);
            assert_eq!(result.len(), 1, "{op:?}");
            assert_eq!(result[0].len(), 4, "duplicate edges collapse, {op:?}");
            assert_close(signed_total(&result), 100.0);
        }
        assert!(boolean_loops(PathOp::Subtract, &a, &a).is_empty());
        assert!(boolean_loops(PathOp::Exclude, &a, &a).is_empty());
    }

    #[test]
    fn disjoint_squares_stay_separate() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let b = vec![rect(100.0, 0.0, 10.0, 10.0)];

        let union = boolean_loops(PathOp::Union, &a, &b);
        assert_eq!(union.len(), 2);
        assert_close(signed_total(&union), 200.0);

        assert!(boolean_loops(PathOp::Intersect, &a, &b).is_empty());

        let subtract = boolean_loops(PathOp::Subtract, &a, &b);
        assert_eq!(subtract.len(), 1);
        assert_close(signed_total(&subtract), 100.0);

        let exclude = boolean_loops(PathOp::Exclude, &a, &b);
        assert_eq!(exclude.len(), 2);
        assert_close(signed_total(&exclude), 200.0);
    }

    #[test]
    fn containment_subtract_makes_a_hole_wound_against_the_outline() {
        let outer = vec![rect(0.0, 0.0, 20.0, 20.0)];
        let inner = vec![rect(5.0, 5.0, 10.0, 10.0)];

        let subtract = boolean_loops(PathOp::Subtract, &outer, &inner);
        assert_eq!(subtract.len(), 2, "outline plus hole");
        let mut areas: Vec<f64> = subtract.iter().map(|l| area(l)).collect();
        areas.sort_by(|x, y| y.partial_cmp(x).unwrap());
        assert_close(areas[0], 400.0);
        assert_close(areas[1], -100.0);
        assert_close(signed_total(&subtract), 300.0);

        // Union and intersect of a contained pair are the outer/inner shape.
        let union = boolean_loops(PathOp::Union, &outer, &inner);
        assert_eq!(union.len(), 1);
        assert_close(signed_total(&union), 400.0);
        let intersect = boolean_loops(PathOp::Intersect, &outer, &inner);
        assert_eq!(intersect.len(), 1);
        assert_close(signed_total(&intersect), 100.0);
    }

    #[test]
    fn shared_edge_union_merges_and_drops_the_seam() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let b = vec![rect(10.0, 0.0, 10.0, 10.0)];

        let union = boolean_loops(PathOp::Union, &a, &b);
        assert_eq!(union.len(), 1, "one merged rectangle");
        assert_eq!(union[0].len(), 6, "the shared edge is interior");
        assert_close(signed_total(&union), 200.0);

        assert!(boolean_loops(PathOp::Intersect, &a, &b).is_empty());
        // Exclude: both sides of the seam belong to the XOR region (left is
        // A-only, right is B-only), so the seam cancels and the shared
        // boundary chains into one merged rectangle — same shape as union.
        let exclude = boolean_loops(PathOp::Exclude, &a, &b);
        assert_eq!(exclude.len(), 1);
        assert_eq!(exclude[0].len(), 6);
        assert_close(signed_total(&exclude), 200.0);
    }

    #[test]
    fn open_polylines_are_closed_implicitly() {
        let open = vec![poly(&[(0.0, 0.0), (10.0, 0.0), (5.0, 10.0)])];
        let closed = vec![poly(&[(0.0, 0.0), (10.0, 0.0), (5.0, 10.0), (0.0, 0.0)])];
        let b = vec![rect(2.0, 2.0, 10.0, 10.0)];
        for op in [
            PathOp::Union,
            PathOp::Subtract,
            PathOp::Intersect,
            PathOp::Exclude,
        ] {
            let from_open = boolean_loops(op, &open, &b);
            let from_closed = boolean_loops(op, &closed, &b);
            assert_eq!(from_open, from_closed, "{op:?}");
        }
    }

    #[test]
    fn self_overlapping_contours_merge_under_nonzero_winding() {
        // Two same-orientation squares overlapping inside ONE path.
        let multi = vec![rect(0.0, 0.0, 10.0, 10.0), rect(5.0, 5.0, 10.0, 10.0)];
        let far = vec![rect(1000.0, 1000.0, 1.0, 1.0)];

        let result = boolean_loops(PathOp::Subtract, &multi, &far);
        assert_eq!(result.len(), 1, "the overlapping contour merges");
        assert_close(signed_total(&result), 175.0);
    }

    #[test]
    fn billion_offset_squares_behave_like_origin_squares() {
        let base = 1.0e9;
        let a = vec![rect(base, base, 100.0, 100.0)];
        let b = vec![rect(base + 50.0, base + 50.0, 100.0, 100.0)];

        assert_close(
            signed_total(&boolean_loops(PathOp::Union, &a, &b)),
            17_500.0,
        );
        assert_close(
            signed_total(&boolean_loops(PathOp::Subtract, &a, &b)),
            7_500.0,
        );
        assert_close(
            signed_total(&boolean_loops(PathOp::Intersect, &a, &b)),
            2_500.0,
        );
        assert_close(
            signed_total(&boolean_loops(PathOp::Exclude, &a, &b)),
            15_000.0,
        );
    }

    #[test]
    fn boolean_paths_flattens_curves_and_emits_polylines() {
        let mut ellipse = Path::new();
        ellipse.push_ellipse(Vec2::new(0.0, 0.0), 10.0, 10.0);
        let mut square = Path::new();
        square.move_to(Vec2::new(5.0, -20.0));
        square.line_to(Vec2::new(25.0, -20.0));
        square.line_to(Vec2::new(25.0, 20.0));
        square.line_to(Vec2::new(5.0, 20.0));
        square.close();

        let tolerance = 0.05;
        let poly_a = ellipse.flatten(tolerance);
        let poly_b = square.flatten(tolerance);
        let area_a = signed_total(&poly_a);
        let area_b = signed_total(&poly_b);

        let union = boolean_paths(PathOp::Union, &ellipse, &square, tolerance);
        let intersect = boolean_paths(PathOp::Intersect, &ellipse, &square, tolerance);
        let subtract = boolean_paths(PathOp::Subtract, &ellipse, &square, tolerance);

        // Area identity on the flattened ground truth (flattening error
        // cancels between the two sides).
        let union_area = signed_total(&union.flatten(tolerance));
        let intersect_area = signed_total(&intersect.flatten(tolerance));
        let subtract_area = signed_total(&subtract.flatten(tolerance));
        assert_close(union_area + intersect_area, area_a + area_b);
        assert_close(subtract_area + intersect_area, area_a);

        // Curves are gone: the result is MoveTo / LineTo / Close only.
        use crate::path::PathSegment;
        for path in [&union, &intersect, &subtract] {
            for segment in path.segments() {
                assert!(
                    matches!(
                        segment,
                        PathSegment::MoveTo { .. }
                            | PathSegment::Line { .. }
                            | PathSegment::Close { .. }
                    ),
                    "unexpected curve verb in boolean output"
                );
            }
        }
    }

    #[test]
    fn fuzz_area_identities_hold_on_random_parallelograms() {
        for seed in 1..=40u64 {
            let mut rng = XorShift64::new(seed);
            let offset = if seed % 3 == 0 { 1.0e6 } else { 0.0 };

            let a = vec![random_quad(&mut rng, offset, offset)];
            let bx = offset + rng.range(-30.0, 30.0);
            let by = offset + rng.range(-30.0, 30.0);
            let b = vec![random_quad(&mut rng, bx, by)];

            let area_a = signed_total(&a);
            let area_b = signed_total(&b);
            assert!(area_a > 0.0 && area_b > 0.0, "seed {seed}");

            let union = boolean_loops(PathOp::Union, &a, &b);
            let intersect = boolean_loops(PathOp::Intersect, &a, &b);
            let subtract = boolean_loops(PathOp::Subtract, &a, &b);
            let exclude = boolean_loops(PathOp::Exclude, &a, &b);

            let union_area = signed_total(&union);
            let intersect_area = signed_total(&intersect);
            assert_close(union_area + intersect_area, area_a + area_b);
            assert_close(signed_total(&subtract) + intersect_area, area_a);
            assert_close(signed_total(&exclude), union_area - intersect_area);

            for loop_pts in union
                .iter()
                .chain(&intersect)
                .chain(&subtract)
                .chain(&exclude)
            {
                assert!(loop_pts.iter().all(|p| p.is_finite()), "seed {seed}");
            }

            // Deterministic: identical inputs give identical outputs.
            assert_eq!(union, boolean_loops(PathOp::Union, &a, &b), "seed {seed}");
        }
    }
}
