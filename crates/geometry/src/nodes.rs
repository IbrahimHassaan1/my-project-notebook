//! Editable node model for path editing (E4-T3).
//!
//! Paths are stored compactly as verb/point arrays ([`Path`]); the editing
//! tools need a per-node view instead. [`path_to_nodes`] converts into
//! nodes with two absolute Bezier handles each (quadratic segments are
//! degree elevated, node kinds are classified from handle collinearity)
//! and [`nodes_to_path`] rebuilds the compact form, emitting straight
//! closing edges through `Close` so simple shapes round trip
//! verb-identically.
//!
//! Every operation is deterministic and shape-exact where the maths allows
//! it ([`split_segment`] uses de Casteljau subdivision) or least-squares
//! shape-preserving where it cannot be ([`remove_node`]), so edits behave
//! predictably through undo/redo and serialization.

use crate::fit::{eval_cubic, fit_cubic_with_params};
use crate::path::{Path, PathSegment};
use crate::vec2::Vec2;

/// Node continuity class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// Handles move independently.
    Corner,
    /// Handles stay collinear through the node when either is edited.
    Smooth,
}

/// Which handle of a node an edit addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Handle of the incoming segment.
    In,
    /// Handle of the outgoing segment.
    Out,
}

/// One editable node: an on-curve point plus two absolute control points.
///
/// A handle exactly equal to `point` means "no handle" and yields a
/// straight segment on that side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathNode {
    /// On-curve position.
    pub point: Vec2,
    /// Control point of the incoming segment (absolute).
    pub ctrl_in: Vec2,
    /// Control point of the outgoing segment (absolute).
    pub ctrl_out: Vec2,
    /// Continuity class.
    pub kind: NodeKind,
}

impl PathNode {
    /// A corner node without handles at `point`.
    #[must_use]
    pub fn corner(point: Vec2) -> Self {
        Self {
            point,
            ctrl_in: point,
            ctrl_out: point,
            kind: NodeKind::Corner,
        }
    }

    /// Whether the incoming handle is effective.
    #[must_use]
    pub fn has_ctrl_in(&self) -> bool {
        self.ctrl_in != self.point
    }

    /// Whether the outgoing handle is effective.
    #[must_use]
    pub fn has_ctrl_out(&self) -> bool {
        self.ctrl_out != self.point
    }
}

/// One editable subpath: ordered nodes plus an optional closing segment.
#[derive(Clone, Debug, PartialEq)]
pub struct Subpath {
    /// Nodes in order.
    pub nodes: Vec<PathNode>,
    /// Whether the last node connects back to the first.
    pub closed: bool,
}

impl Subpath {
    /// Number of segments (closed subpaths include the closing segment).
    #[must_use]
    pub fn segment_count(&self) -> usize {
        let n = self.nodes.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }

    /// The cubic span of segment `index`, or `None` when out of range.
    #[must_use]
    pub fn segment(&self, index: usize) -> Option<[Vec2; 4]> {
        if index >= self.segment_count() {
            return None;
        }
        let b = &self.nodes[(index + 1) % self.nodes.len()];
        Some(cubic_segment(&self.nodes[index], b))
    }
}

/// The cubic span `[a.point, a.ctrl_out, b.ctrl_in, b.point]`.
#[must_use]
pub fn cubic_segment(a: &PathNode, b: &PathNode) -> [Vec2; 4] {
    [a.point, a.ctrl_out, b.ctrl_in, b.point]
}

/// Converts a path into editable subpaths.
///
/// Quadratic segments are degree elevated to cubics; a closed subpath whose
/// final point coincides with its first folds the duplicate away; node
/// kinds are classified from handle collinearity.
#[must_use]
pub fn path_to_nodes(path: &Path) -> Vec<Subpath> {
    let mut out: Vec<Subpath> = Vec::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo { to } => {
                out.push(Subpath {
                    nodes: vec![PathNode::corner(to)],
                    closed: false,
                });
            }
            PathSegment::Line { from, to } => {
                open_target(&mut out, from).nodes.push(PathNode::corner(to));
            }
            PathSegment::Quad { from, ctrl, to } => {
                // Degree elevation: c1 = P0 + 2/3 (P1 - P0), c2 = P2 + 2/3 (P1 - P2).
                let c1 = from + (ctrl - from) * (2.0 / 3.0);
                let c2 = to + (ctrl - to) * (2.0 / 3.0);
                let subpath = open_target(&mut out, from);
                if let Some(last) = subpath.nodes.last_mut() {
                    last.ctrl_out = c1;
                }
                subpath.nodes.push(PathNode {
                    point: to,
                    ctrl_in: c2,
                    ctrl_out: to,
                    kind: NodeKind::Corner,
                });
            }
            PathSegment::Cubic {
                from,
                ctrl1,
                ctrl2,
                to,
            } => {
                let subpath = open_target(&mut out, from);
                if let Some(last) = subpath.nodes.last_mut() {
                    last.ctrl_out = ctrl1;
                }
                subpath.nodes.push(PathNode {
                    point: to,
                    ctrl_in: ctrl2,
                    ctrl_out: to,
                    kind: NodeKind::Corner,
                });
            }
            PathSegment::Close { .. } => {
                if let Some(subpath) = out.last_mut() {
                    subpath.closed = true;
                }
            }
        }
    }
    for subpath in &mut out {
        if subpath.closed && subpath.nodes.len() >= 2 {
            let last_point = subpath.nodes[subpath.nodes.len() - 1].point;
            if last_point == subpath.nodes[0].point {
                if let Some(folded) = subpath.nodes.pop() {
                    subpath.nodes[0].ctrl_in = folded.ctrl_in;
                }
            }
        }
        classify_kinds(subpath);
    }
    out
}

/// Returns the subpath a segment starting at `from` extends: the open last
/// subpath when it currently ends at `from`, otherwise a fresh subpath.
/// This mirrors how `Close` restarts geometry at the subpath start.
fn open_target(out: &mut Vec<Subpath>, from: Vec2) -> &mut Subpath {
    let extends = matches!(
        out.last(),
        Some(subpath)
            if !subpath.closed
                && subpath
                    .nodes
                    .last()
                    .is_some_and(|node| node.point == from)
    );
    if !extends {
        out.push(Subpath {
            nodes: vec![PathNode::corner(from)],
            closed: false,
        });
    }
    let index = out.len() - 1;
    &mut out[index]
}

/// Classifies node kinds from handle collinearity: a node is smooth when
/// both handles exist and point in the same direction through the node.
fn classify_kinds(subpath: &mut Subpath) {
    for node in &mut subpath.nodes {
        if !node.has_ctrl_in() || !node.has_ctrl_out() {
            node.kind = NodeKind::Corner;
            continue;
        }
        let incoming = node.point - node.ctrl_in;
        let outgoing = node.ctrl_out - node.point;
        node.kind = match (incoming.normalize(), outgoing.normalize()) {
            (Some(a), Some(b)) if a.cross(b).abs() < 1e-9 && a.dot(b) > 0.0 => NodeKind::Smooth,
            _ => NodeKind::Corner,
        };
    }
}

/// Rebuilds a path from editable subpaths.
///
/// Segments without effective handles are emitted as lines and a straight
/// closing segment is expressed through `Close` alone, so simple shapes
/// (for example `push_rect` output) round trip verb-identically.
#[must_use]
pub fn nodes_to_path(subpaths: &[Subpath]) -> Path {
    let mut path = Path::new();
    for subpath in subpaths {
        let n = subpath.nodes.len();
        if n == 0 {
            continue;
        }
        path.move_to(subpath.nodes[0].point);
        if n < 2 {
            // A single closed node with handles describes a self-loop.
            let node = &subpath.nodes[0];
            if subpath.closed {
                if node.has_ctrl_in() || node.has_ctrl_out() {
                    path.cubic_to(node.ctrl_out, node.ctrl_in, node.point);
                }
                path.close();
            }
            continue;
        }
        let segments = subpath.segment_count();
        for index in 0..segments {
            let a = &subpath.nodes[index];
            let b = &subpath.nodes[(index + 1) % n];
            let straight = !a.has_ctrl_out() && !b.has_ctrl_in();
            if subpath.closed && index == segments - 1 && straight {
                // `Close` draws the straight closing edge itself.
                break;
            }
            if straight {
                path.line_to(b.point);
            } else {
                path.cubic_to(a.ctrl_out, b.ctrl_in, b.point);
            }
        }
        if subpath.closed {
            path.close();
        }
    }
    path
}

/// Splits segment `index` at parameter `t` (clamped to `0..=1`) with de
/// Casteljau subdivision so the geometry is unchanged. Returns the index of
/// the inserted node, or `None` for an out-of-range segment or non-finite
/// `t`.
pub fn split_segment(subpath: &mut Subpath, index: usize, t: f64) -> Option<usize> {
    if index >= subpath.segment_count() || !t.is_finite() {
        return None;
    }
    let n = subpath.nodes.len();
    let next = (index + 1) % n;
    let t = t.clamp(0.0, 1.0);
    let [p0, p1, p2, p3] = cubic_segment(&subpath.nodes[index], &subpath.nodes[next]);
    let a1 = p0.lerp(p1, t);
    let a2 = p1.lerp(p2, t);
    let a3 = p2.lerp(p3, t);
    let b1 = a1.lerp(a2, t);
    let b2 = a2.lerp(a3, t);
    let mid = b1.lerp(b2, t);
    subpath.nodes[index].ctrl_out = a1;
    subpath.nodes[next].ctrl_in = a3;
    // The split point and its two neighbouring control points are collinear
    // by construction, so the new node is smooth.
    subpath.nodes.insert(
        index + 1,
        PathNode {
            point: mid,
            ctrl_in: b1,
            ctrl_out: b2,
            kind: NodeKind::Smooth,
        },
    );
    Some(index + 1)
}

/// Removes a node and rejoins its neighbours with one least-squares cubic
/// that follows the two removed spans, keeping the edit close to the
/// original shape. Returns whether a node was removed.
///
/// Endpoints of an open subpath are dropped directly; the minimum that
/// keeps a subpath usable is one node (open) or two nodes (closed).
pub fn remove_node(subpath: &mut Subpath, index: usize) -> bool {
    let n = subpath.nodes.len();
    if index >= n {
        return false;
    }
    if subpath.closed {
        if n <= 2 {
            return false;
        }
    } else if n <= 1 {
        return false;
    }
    if !subpath.closed && (index == 0 || index == n - 1) {
        subpath.nodes.remove(index);
        return true;
    }
    let last = n - 1;
    let prev_index = if index == 0 { last } else { index - 1 };
    let next_index = if index == last { 0 } else { index + 1 };
    let span_out = cubic_segment(&subpath.nodes[prev_index], &subpath.nodes[index]);
    let span_in = cubic_segment(&subpath.nodes[index], &subpath.nodes[next_index]);
    const JOIN_SAMPLES: usize = 8;
    let total = 2 * JOIN_SAMPLES;
    let mut samples = Vec::with_capacity(total + 1);
    let mut params = Vec::with_capacity(total + 1);
    for k in 0..=JOIN_SAMPLES {
        samples.push(eval_cubic(&span_out, k as f64 / JOIN_SAMPLES as f64));
        params.push(k as f64 / total as f64);
    }
    for k in 1..=JOIN_SAMPLES {
        samples.push(eval_cubic(&span_in, k as f64 / JOIN_SAMPLES as f64));
        params.push((JOIN_SAMPLES + k) as f64 / total as f64);
    }
    // The samples are uniform in each span's own de Casteljau parameter, so
    // a uniform join parameterization recovers the source curve exactly
    // when the removed node came from splitting one cubic.
    let fitted = fit_cubic_with_params(&samples, &params);
    subpath.nodes.remove(index);
    let new_n = subpath.nodes.len();
    let prev_after = if index == 0 { new_n - 1 } else { index - 1 };
    let next_after = if index == last { 0 } else { index };
    subpath.nodes[prev_after].ctrl_out = fitted[1];
    subpath.nodes[next_after].ctrl_in = fitted[2];
    true
}

/// Moves one handle of a node to `to`. On smooth nodes the opposite handle
/// is mirrored to stay collinear, preserving its own length when it has
/// one. Returns whether the handle was moved.
pub fn set_handle(subpath: &mut Subpath, index: usize, handle: Handle, to: Vec2) -> bool {
    if index >= subpath.nodes.len() || !to.is_finite() {
        return false;
    }
    let node = &mut subpath.nodes[index];
    if node.kind == NodeKind::Smooth {
        let (dir, other_len) = match handle {
            Handle::In => (node.point - to, node.ctrl_out.distance(node.point)),
            Handle::Out => (to - node.point, node.point.distance(node.ctrl_in)),
        };
        let mirror = match dir.normalize() {
            Some(unit) => {
                let len = if other_len > 0.0 {
                    other_len
                } else {
                    dir.length()
                };
                match handle {
                    Handle::In => node.point + unit * len,
                    Handle::Out => node.point - unit * len,
                }
            }
            // Collapsing the edited handle collapses the opposite one too:
            // a zero-length handle carries no direction to mirror.
            None => node.point,
        };
        match handle {
            Handle::In => node.ctrl_out = mirror,
            Handle::Out => node.ctrl_in = mirror,
        }
    }
    match handle {
        Handle::In => node.ctrl_in = to,
        Handle::Out => node.ctrl_out = to,
    }
    true
}

/// Changes the continuity class. Converting to [`NodeKind::Smooth`] makes
/// the handles collinear through the node; zero-length handles follow the
/// other side and two zero-length handles stay zero (there is no tangent
/// to share). Returns whether the kind was applied.
pub fn set_node_kind(subpath: &mut Subpath, index: usize, kind: NodeKind) -> bool {
    if index >= subpath.nodes.len() {
        return false;
    }
    let node = &mut subpath.nodes[index];
    if kind == NodeKind::Smooth {
        let in_dir = (node.point - node.ctrl_in).normalize();
        let out_dir = (node.ctrl_out - node.point).normalize();
        let seed = match (in_dir, out_dir) {
            (Some(a), Some(b)) => a + b,
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => Vec2::ZERO,
        };
        if let Some(tangent) = seed.normalize().or(in_dir) {
            let in_len = node.point.distance(node.ctrl_in);
            let out_len = node.ctrl_out.distance(node.point);
            let in_len = if in_len > 0.0 { in_len } else { out_len };
            let out_len = if out_len > 0.0 { out_len } else { in_len };
            node.ctrl_in = node.point - tangent * in_len;
            node.ctrl_out = node.point + tangent * out_len;
        }
    }
    node.kind = kind;
    true
}

/// Translates a node and both of its handles by `delta`. Returns whether
/// the node moved.
pub fn translate_node(subpath: &mut Subpath, index: usize, delta: Vec2) -> bool {
    if index >= subpath.nodes.len() || !delta.is_finite() {
        return false;
    }
    let node = &mut subpath.nodes[index];
    node.point = node.point + delta;
    node.ctrl_in = node.ctrl_in + delta;
    node.ctrl_out = node.ctrl_out + delta;
    true
}

/// A located point on a subpath segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentHit {
    /// Segment index (`i` connects node `i` to node `i + 1`, wrapping on
    /// closed subpaths).
    pub index: usize,
    /// Curve parameter within the segment.
    pub t: f64,
    /// The located point.
    pub point: Vec2,
    /// Distance from the query point.
    pub distance: f64,
}

/// Finds the nearest point on the subpath with `samples` samples per
/// segment (at least two). Returns `None` for degenerate subpaths or
/// non-finite queries.
#[must_use]
pub fn closest_on_subpath(subpath: &Subpath, target: Vec2, samples: usize) -> Option<SegmentHit> {
    if subpath.segment_count() == 0 || !target.is_finite() {
        return None;
    }
    let samples = samples.max(2);
    let mut best: Option<SegmentHit> = None;
    for index in 0..subpath.segment_count() {
        let Some(span) = subpath.segment(index) else {
            continue;
        };
        for k in 0..=samples {
            let t = k as f64 / samples as f64;
            let point = eval_cubic(&span, t);
            let distance = point.distance(target);
            if best.is_none_or(|hit| distance < hit.distance) {
                best = Some(SegmentHit {
                    index,
                    t,
                    point,
                    distance,
                });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rect::Rect;
    use crate::simplify::point_segment_distance;

    fn rect_path() -> Path {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 20.0, 10.0));
        path
    }

    fn ellipse_path() -> Path {
        let mut path = Path::new();
        path.push_ellipse(Vec2::new(100.0, 200.0), 30.0, 20.0);
        path
    }

    fn distance_to(polylines: &[Vec<Vec2>], p: Vec2) -> f64 {
        let mut nearest = f64::INFINITY;
        for line in polylines {
            if line.len() == 1 {
                nearest = nearest.min(p.distance(line[0]));
            }
            for pair in line.windows(2) {
                nearest = nearest.min(point_segment_distance(p, pair[0], pair[1]));
            }
        }
        nearest
    }

    /// Worst distance from any flattened point of `b` to the flattened
    /// polylines of `a` (a segment-aware, sampling-independent measure).
    fn max_deviation(a: &Path, b: &Path) -> f64 {
        let pa = a.flatten(0.005);
        let pb = b.flatten(0.005);
        let mut worst: f64 = 0.0;
        for line in &pb {
            for p in line {
                worst = worst.max(distance_to(&pa, *p));
            }
        }
        worst
    }

    #[test]
    fn rect_round_trips_verb_identically() {
        let path = rect_path();
        let nodes = path_to_nodes(&path);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].nodes.len(), 4, "four corner nodes");
        assert!(nodes[0].closed);
        assert!(nodes[0].nodes.iter().all(|n| n.kind == NodeKind::Corner));
        let rebuilt = nodes_to_path(&nodes);
        assert_eq!(rebuilt, path, "rect rebuild is verb-identical");
    }

    #[test]
    fn ellipse_round_trips_exactly_with_smooth_nodes() {
        let path = ellipse_path();
        let nodes = path_to_nodes(&path);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].nodes.len(), 4, "duplicate seam node folds away");
        assert!(nodes[0].closed);
        assert!(nodes[0].nodes.iter().all(|n| n.kind == NodeKind::Smooth));
        let rebuilt = nodes_to_path(&nodes);
        assert_eq!(rebuilt, path, "ellipse rebuild is verb-identical");
    }

    #[test]
    fn quadratic_segments_are_degree_elevated() {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.quad_to(Vec2::new(5.0, 10.0), Vec2::new(10.0, 0.0));
        let nodes = path_to_nodes(&path);
        let first = &nodes[0].nodes[0];
        let second = &nodes[0].nodes[1];
        // Elevation: c1 = P0 + 2/3 (P1 - P0), c2 = P2 + 2/3 (P1 - P2).
        assert!(first.ctrl_out.distance(Vec2::new(10.0 / 3.0, 20.0 / 3.0)) < 1e-12);
        assert!(second.ctrl_in.distance(Vec2::new(20.0 / 3.0, 20.0 / 3.0)) < 1e-12);
        let rebuilt = nodes_to_path(&nodes);
        assert!(
            max_deviation(&path, &rebuilt) < 0.05,
            "elevation keeps the shape"
        );
    }

    #[test]
    fn multi_subpath_documents_convert_and_back() {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 10.0, 10.0));
        path.move_to(Vec2::new(20.0, 0.0));
        path.cubic_to(
            Vec2::new(25.0, 5.0),
            Vec2::new(35.0, 5.0),
            Vec2::new(40.0, 0.0),
        );
        let nodes = path_to_nodes(&path);
        assert_eq!(nodes.len(), 2);
        assert!(nodes[0].closed && !nodes[1].closed);
        let rebuilt = nodes_to_path(&nodes);
        assert_eq!(rebuilt, path);
    }

    #[test]
    fn split_segment_is_shape_exact() {
        let path = ellipse_path();
        let mut nodes = path_to_nodes(&path);
        let inserted = split_segment(&mut nodes[0], 0, 0.35).expect("segment exists");
        assert_eq!(inserted, 1);
        assert_eq!(nodes[0].nodes.len(), 5);
        assert_eq!(nodes[0].nodes[1].kind, NodeKind::Smooth);
        let rebuilt = nodes_to_path(&nodes);
        assert!(
            max_deviation(&path, &rebuilt) < 0.05,
            "split must not move the curve"
        );
    }

    #[test]
    fn remove_node_keeps_the_curve_close() {
        // Split a single cubic in half, then remove the seam node: the
        // least-squares refit must restore essentially the same curve.
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.cubic_to(
            Vec2::new(10.0, 20.0),
            Vec2::new(30.0, 20.0),
            Vec2::new(40.0, 0.0),
        );
        let mut nodes = path_to_nodes(&path);
        assert!(split_segment(&mut nodes[0], 0, 0.5).is_some());
        assert_eq!(nodes[0].nodes.len(), 3);
        assert!(remove_node(&mut nodes[0], 1));
        assert_eq!(nodes[0].nodes.len(), 2);
        let rebuilt = nodes_to_path(&nodes);
        let dev = max_deviation(&path, &rebuilt);
        assert!(dev < 0.01, "refit deviates: {dev}");
    }

    #[test]
    fn endpoint_removal_drops_the_node() {
        let mut path = Path::new();
        path.move_to(Vec2::ZERO);
        path.line_to(Vec2::new(10.0, 0.0));
        path.line_to(Vec2::new(20.0, 0.0));
        let mut nodes = path_to_nodes(&path);
        assert!(remove_node(&mut nodes[0], 0));
        assert_eq!(nodes[0].nodes.len(), 2);
        assert_eq!(nodes[0].nodes[0].point, Vec2::new(10.0, 0.0));
        assert!(remove_node(&mut nodes[0], 0));
        assert_eq!(nodes[0].nodes.len(), 1);
        assert!(
            !remove_node(&mut nodes[0], 0),
            "last node of an open subpath stays"
        );
    }

    #[test]
    fn closed_ring_never_drops_below_two_nodes() {
        let mut nodes = path_to_nodes(&rect_path());
        assert!(remove_node(&mut nodes[0], 1));
        assert!(remove_node(&mut nodes[0], 0));
        assert_eq!(nodes[0].nodes.len(), 2);
        assert!(!remove_node(&mut nodes[0], 0));
    }

    #[test]
    fn smooth_handle_edits_mirror_the_opposite_side() {
        let mut nodes = path_to_nodes(&ellipse_path());
        let subpath = &mut nodes[0];
        let point = subpath.nodes[1].point;
        assert_eq!(subpath.nodes[1].kind, NodeKind::Smooth);
        let in_len = subpath.nodes[1].ctrl_in.distance(point);
        assert!(set_handle(
            subpath,
            1,
            Handle::Out,
            point + Vec2::new(0.0, 30.0)
        ));
        let node = &subpath.nodes[1];
        assert!(node.ctrl_out.distance(point + Vec2::new(0.0, 30.0)) < 1e-12);
        assert!(
            node.ctrl_in.distance(point - Vec2::new(0.0, in_len)) < 1e-9,
            "in handle mirrors with its own length"
        );
    }

    #[test]
    fn corner_kind_edits_stay_independent() {
        let mut nodes = path_to_nodes(&rect_path());
        let subpath = &mut nodes[0];
        let point = subpath.nodes[0].point;
        assert!(set_handle(
            subpath,
            0,
            Handle::Out,
            point + Vec2::new(5.0, 0.0)
        ));
        assert!(set_handle(
            subpath,
            0,
            Handle::In,
            point - Vec2::new(0.0, 7.0)
        ));
        assert_eq!(subpath.nodes[0].kind, NodeKind::Corner);
        assert!(set_handle(
            subpath,
            0,
            Handle::Out,
            point + Vec2::new(1.0, 1.0)
        ));
        assert!(
            subpath.nodes[0]
                .ctrl_in
                .distance(point - Vec2::new(0.0, 7.0))
                < 1e-12,
            "corner handles are independent"
        );
    }

    #[test]
    fn set_node_kind_smooth_aligns_handles() {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.cubic_to(
            Vec2::new(10.0, 10.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(30.0, 0.0),
        );
        path.line_to(Vec2::new(30.0, 10.0));
        let mut nodes = path_to_nodes(&path);
        let subpath = &mut nodes[0];
        assert_eq!(subpath.nodes[1].kind, NodeKind::Corner);
        assert!(set_node_kind(subpath, 1, NodeKind::Smooth));
        let node = &subpath.nodes[1];
        let a = (node.point - node.ctrl_in).normalize().expect("in handle");
        let b = (node.ctrl_out - node.point)
            .normalize()
            .expect("out handle");
        assert!(
            a.cross(b).abs() < 1e-9 && a.dot(b) > 0.0,
            "handles are collinear"
        );
    }

    #[test]
    fn closest_hit_lands_on_the_nearest_segment() {
        let nodes = path_to_nodes(&rect_path());
        let hit = closest_on_subpath(&nodes[0], Vec2::new(10.0, 0.5), 32).expect("a hit");
        assert_eq!(hit.index, 0, "bottom edge");
        assert!((hit.t - 0.5).abs() < 1e-9);
        assert!((hit.distance - 0.5).abs() < 1e-9);
    }

    #[test]
    fn translate_moves_handles_with_the_node() {
        let mut nodes = path_to_nodes(&ellipse_path());
        let subpath = &mut nodes[0];
        let before = subpath.nodes[1];
        let delta = Vec2::new(3.0, -4.0);
        assert!(translate_node(subpath, 1, delta));
        let after = subpath.nodes[1];
        assert_eq!(after.point, before.point + delta);
        assert_eq!(after.ctrl_in, before.ctrl_in + delta);
        assert_eq!(after.ctrl_out, before.ctrl_out + delta);
    }

    #[test]
    fn non_finite_edits_are_rejected() {
        let mut nodes = path_to_nodes(&rect_path());
        let subpath = &mut nodes[0];
        assert!(!set_handle(
            subpath,
            0,
            Handle::Out,
            Vec2::new(f64::NAN, 0.0)
        ));
        assert!(!translate_node(subpath, 0, Vec2::new(0.0, f64::INFINITY)));
        assert!(!remove_node(subpath, 99));
        assert!(split_segment(subpath, 99, 0.5).is_none());
        assert!(split_segment(subpath, 0, f64::NAN).is_none());
        assert!(closest_on_subpath(subpath, Vec2::new(f64::NAN, 0.0), 8).is_none());
        assert!(closest_on_subpath(subpath, Vec2::ZERO, 8).is_some());
    }
}
