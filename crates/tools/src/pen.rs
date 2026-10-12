//! The Bezier pen tool (E4-T2.1): click places corner anchors, click-drag
//! pulls out smooth handles, and clicking the first anchor closes the path.
//!
//! The tool owns only the in-progress subpath; committed geometry flows out
//! as a plain [`Path`] through [`PenTool::finish`].

use ink_geometry::{NodeKind, Path, PathNode, Subpath, Vec2, nodes_to_path};

/// Default radius (world units) for the click-to-close hit test.
pub const DEFAULT_CLOSE_TOLERANCE: f64 = 8.0;

/// Anchor-by-anchor path construction with live preview.
#[derive(Clone, Debug)]
pub struct PenTool {
    nodes: Vec<PathNode>,
    closed: bool,
    close_tolerance: f64,
}

impl Default for PenTool {
    fn default() -> Self {
        Self::new()
    }
}

impl PenTool {
    /// Creates an idle pen tool.
    #[must_use]
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            closed: false,
            close_tolerance: DEFAULT_CLOSE_TOLERANCE,
        }
    }

    /// Distance within which a click hits the first anchor and closes the
    /// path. Callers working at non-unit zoom should set
    /// `screen_px / zoom` before drawing.
    pub fn set_close_tolerance(&mut self, tolerance: f64) {
        if tolerance.is_finite() && tolerance > 0.0 {
            self.close_tolerance = tolerance;
        }
    }

    /// The active close tolerance.
    #[must_use]
    pub fn close_tolerance(&self) -> f64 {
        self.close_tolerance
    }

    /// Whether the tool holds at least one anchor.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.nodes.is_empty()
    }

    /// Whether the path has been closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The anchors placed so far.
    #[must_use]
    pub fn nodes(&self) -> &[PathNode] {
        &self.nodes
    }

    /// Number of anchors placed.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Places an anchor at `p`. Clicking within the close tolerance of the
    /// first anchor with at least three anchors placed closes the path
    /// instead; returns whether a new anchor was added.
    pub fn pointer_down(&mut self, p: Vec2) -> bool {
        if self.closed || !p.is_finite() {
            return false;
        }
        if self.click_close(p) {
            return false;
        }
        self.nodes.push(PathNode::corner(p));
        true
    }

    /// Explicit close attempt (Enter, double-click on the first anchor, or
    /// a click during draw): closes only when at least three anchors exist
    /// and `p` is within the close tolerance of the first one.
    pub fn click_close(&mut self, p: Vec2) -> bool {
        if self.closed || self.nodes.len() < 3 || !p.is_finite() {
            return false;
        }
        if p.distance(self.nodes[0].point) <= self.close_tolerance {
            self.closed = true;
            true
        } else {
            false
        }
    }

    /// Drag after placing an anchor: pulls the outgoing handle to `to` and
    /// mirrors the incoming one, making the anchor smooth. A zero-length
    /// drag keeps the anchor a plain corner click.
    pub fn drag_handle(&mut self, to: Vec2) -> bool {
        if !to.is_finite() {
            return false;
        }
        let Some(node) = self.nodes.last_mut() else {
            return false;
        };
        if to == node.point {
            return true;
        }
        node.kind = NodeKind::Smooth;
        node.ctrl_out = to;
        node.ctrl_in = node.point - (to - node.point);
        true
    }

    /// Undoes the last edit: reopens a just-closed path, otherwise removes
    /// the last anchor. Returns whether anything changed.
    pub fn undo_last_node(&mut self) -> bool {
        if self.closed {
            self.closed = false;
            return true;
        }
        self.nodes.pop().is_some()
    }

    /// Whether the in-progress path may be committed: at least two anchors
    /// for an open path, at least three for a closed one.
    #[must_use]
    pub fn can_commit(&self) -> bool {
        if self.closed {
            self.nodes.len() >= 3
        } else {
            self.nodes.len() >= 2
        }
    }

    /// The current path without a rubber band; `None` until committable.
    #[must_use]
    pub fn build(&self) -> Option<Path> {
        if !self.can_commit() {
            return None;
        }
        Some(nodes_to_path(&[self.subpath()]))
    }

    /// Preview through the placed anchors, optionally extending a rubber
    /// band to `cursor` (ignored once the path is closed).
    #[must_use]
    pub fn preview(&self, cursor: Option<Vec2>) -> Path {
        let mut nodes = self.nodes.clone();
        let closed = self.closed;
        if !closed {
            if let Some(c) = cursor {
                if c.is_finite() {
                    nodes.push(PathNode::corner(c));
                }
            }
        }
        if nodes.is_empty() {
            return Path::new();
        }
        nodes_to_path(&[Subpath { nodes, closed }])
    }

    /// Ends the drawing, returning the committed path and resetting the
    /// tool. Returns `None` when the path was not committable.
    pub fn finish(&mut self) -> Option<Path> {
        let path = self.build();
        self.reset();
        path
    }

    /// Clears all state.
    pub fn reset(&mut self) {
        self.nodes.clear();
        self.closed = false;
    }

    fn subpath(&self) -> Subpath {
        Subpath {
            nodes: self.nodes.clone(),
            closed: self.closed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PenTool;
    use ink_geometry::{NodeKind, PathSegment, Vec2};

    #[test]
    fn clicks_place_corner_anchors() {
        let mut pen = PenTool::new();
        assert!(pen.pointer_down(Vec2::new(0.0, 0.0)));
        assert!(pen.pointer_down(Vec2::new(50.0, 0.0)));
        assert!(pen.pointer_down(Vec2::new(50.0, 40.0)));
        assert!(pen.nodes().iter().all(|n| n.kind == NodeKind::Corner));
        assert_eq!(pen.node_count(), 3);
        let path = pen.build().unwrap();
        assert_eq!(path.verb_count(), 3); // MoveTo + 2 lines
        assert!(path.validate().is_ok());
    }

    #[test]
    fn drag_pulls_smooth_mirrored_handles() {
        let mut pen = PenTool::new();
        assert!(pen.pointer_down(Vec2::new(0.0, 0.0)));
        assert!(pen.drag_handle(Vec2::new(10.0, 0.0)));
        assert!(pen.pointer_down(Vec2::new(50.0, 0.0)));
        let first = &pen.nodes()[0];
        assert_eq!(first.kind, NodeKind::Smooth);
        assert_eq!(first.ctrl_out, Vec2::new(10.0, 0.0));
        assert_eq!(first.ctrl_in, Vec2::new(-10.0, 0.0));
        let path = pen.build().unwrap();
        assert_eq!(path.verb_count(), 2); // MoveTo + one cubic
        let mut found = false;
        for segment in path.segments() {
            if let PathSegment::Cubic { ctrl1, .. } = segment {
                assert_eq!(ctrl1, Vec2::new(10.0, 0.0));
                found = true;
            }
        }
        assert!(found);
    }

    #[test]
    fn clicking_the_first_anchor_closes_the_path() {
        let mut pen = PenTool::new();
        pen.pointer_down(Vec2::new(0.0, 0.0));
        pen.pointer_down(Vec2::new(100.0, 0.0));
        pen.pointer_down(Vec2::new(100.0, 80.0));
        // Within tolerance of the first anchor: closes without adding one.
        assert!(!pen.pointer_down(Vec2::new(3.0, 3.0)));
        assert!(pen.is_closed());
        assert_eq!(pen.node_count(), 3);
        let path = pen.build().unwrap();
        assert_eq!(path.verb_count(), 4); // MoveTo + 2 lines + Close
        // Further clicks are ignored while closed.
        assert!(!pen.pointer_down(Vec2::new(300.0, 300.0)));
        assert_eq!(pen.node_count(), 3);
    }

    #[test]
    fn closing_requires_three_anchors() {
        let mut pen = PenTool::new();
        pen.pointer_down(Vec2::new(0.0, 0.0));
        // Only one anchor: a near-first click still places a new anchor.
        assert!(pen.pointer_down(Vec2::new(1.0, 1.0)));
        assert_eq!(pen.node_count(), 2);
        // Two anchors: still not closable.
        assert!(pen.pointer_down(Vec2::new(2.0, 2.0)));
        assert_eq!(pen.node_count(), 3);
        // Three anchors: now it closes.
        assert!(!pen.pointer_down(Vec2::new(3.0, 3.0)));
        assert!(pen.is_closed());
    }

    #[test]
    fn explicit_close_attempt_respects_the_radius() {
        let mut pen = PenTool::new();
        pen.set_close_tolerance(5.0);
        assert_eq!(pen.close_tolerance(), 5.0);
        pen.pointer_down(Vec2::new(0.0, 0.0));
        pen.pointer_down(Vec2::new(100.0, 0.0));
        pen.pointer_down(Vec2::new(100.0, 80.0));
        assert!(!pen.click_close(Vec2::new(20.0, 0.0)));
        assert!(!pen.is_closed());
        assert!(pen.click_close(Vec2::new(4.0, 0.0)));
        assert!(pen.is_closed());
    }

    #[test]
    fn commit_guards_require_enough_anchors() {
        let mut pen = PenTool::new();
        assert!(pen.build().is_none());
        pen.pointer_down(Vec2::new(0.0, 0.0));
        assert!(!pen.can_commit());
        assert!(pen.build().is_none());
        pen.pointer_down(Vec2::new(10.0, 0.0));
        assert!(pen.can_commit());
        assert_eq!(pen.build().unwrap().verb_count(), 2);
    }

    #[test]
    fn preview_draws_the_rubber_band() {
        let mut pen = PenTool::new();
        pen.pointer_down(Vec2::new(0.0, 0.0));
        pen.pointer_down(Vec2::new(10.0, 0.0));
        assert_eq!(pen.preview(None).verb_count(), 2);
        assert_eq!(pen.preview(Some(Vec2::new(10.0, 10.0))).verb_count(), 3);
        // A closed path ignores the cursor.
        pen.pointer_down(Vec2::new(10.0, 10.0));
        pen.pointer_down(Vec2::new(0.5, 0.5));
        assert!(pen.is_closed());
        assert_eq!(pen.preview(Some(Vec2::new(99.0, 99.0))).verb_count(), 4);
    }

    #[test]
    fn undo_reopens_then_pops() {
        let mut pen = PenTool::new();
        pen.pointer_down(Vec2::new(0.0, 0.0));
        pen.pointer_down(Vec2::new(50.0, 0.0));
        pen.pointer_down(Vec2::new(50.0, 40.0));
        pen.pointer_down(Vec2::new(0.0, 0.0));
        assert!(pen.is_closed());
        assert!(pen.undo_last_node());
        assert!(!pen.is_closed());
        assert_eq!(pen.node_count(), 3);
        assert!(pen.undo_last_node());
        assert_eq!(pen.node_count(), 2);
    }

    #[test]
    fn finish_resets_the_tool() {
        let mut pen = PenTool::new();
        pen.pointer_down(Vec2::new(0.0, 0.0));
        assert!(pen.finish().is_none());
        assert!(!pen.is_active());
        pen.pointer_down(Vec2::new(0.0, 0.0));
        pen.pointer_down(Vec2::new(30.0, 0.0));
        assert!(pen.finish().is_some());
        assert!(!pen.is_active());
        assert_eq!(pen.node_count(), 0);
    }

    #[test]
    fn invalid_points_are_rejected() {
        let mut pen = PenTool::new();
        assert!(!pen.pointer_down(Vec2::new(f64::NAN, 0.0)));
        assert!(!pen.drag_handle(Vec2::new(f64::INFINITY, 0.0)));
        pen.pointer_down(Vec2::new(0.0, 0.0));
        assert!(pen.drag_handle(Vec2::new(0.0, 0.0))); // zero-length drag: no-op
        assert_eq!(pen.nodes()[0].kind, NodeKind::Corner);
    }
}
