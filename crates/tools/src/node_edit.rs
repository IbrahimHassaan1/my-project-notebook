//! Direct node editing (E4-T3): select and move nodes, drag handles,
//! insert, delete and convert nodes of one editable subpath.
//!
//! The session wraps a single [`Subpath`] in path-node form (the format the
//! geometry kernel edits losslessly) and guards every operation on the
//! current selection.

use ink_geometry::{
    Handle, NodeKind, Path, PathNode, Subpath, Vec2, closest_on_subpath, nodes_to_path,
    path_to_nodes, remove_node, set_handle, set_node_kind, split_segment, translate_node,
};

/// Selection-based editing session over a single subpath.
#[derive(Clone, Debug)]
pub struct NodeEditSession {
    subpath: Subpath,
    selection: Option<usize>,
    samples_per_segment: usize,
}

impl NodeEditSession {
    /// Starts a session over the first subpath of `path`, or `None` when
    /// the path has no subpaths.
    #[must_use]
    pub fn new(path: &Path) -> Option<Self> {
        let subpath = path_to_nodes(path).into_iter().next()?;
        Some(Self::from_subpath(subpath))
    }

    /// Starts a session over an existing subpath.
    #[must_use]
    pub fn from_subpath(subpath: Subpath) -> Self {
        Self {
            subpath,
            selection: None,
            samples_per_segment: 16,
        }
    }

    /// The edited subpath.
    #[must_use]
    pub fn subpath(&self) -> &Subpath {
        &self.subpath
    }

    /// The selected node index.
    #[must_use]
    pub fn selection(&self) -> Option<usize> {
        self.selection
    }

    /// The selected node.
    #[must_use]
    pub fn selected_node(&self) -> Option<&PathNode> {
        self.subpath.nodes.get(self.selection?)
    }

    /// Number of nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.subpath.nodes.len()
    }

    /// Sampling density used by `closest_on_subpath` for insertion and hit
    /// testing (at least 2).
    #[must_use]
    pub fn samples_per_segment(&self) -> usize {
        self.samples_per_segment
    }

    /// Sets the sampling density for insertion and hit testing (clamped to
    /// at least 2).
    pub fn set_samples_per_segment(&mut self, samples: usize) {
        self.samples_per_segment = samples.max(2);
    }

    /// Selects node `index`.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.subpath.nodes.len() {
            self.selection = Some(index);
            true
        } else {
            false
        }
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Translates the selected node (and its handles) by `delta`.
    pub fn move_selected(&mut self, delta: Vec2) -> bool {
        let Some(index) = self.selection else {
            return false;
        };
        translate_node(&mut self.subpath, index, delta)
    }

    /// Moves one handle of the selected node to `to` (smooth nodes mirror
    /// the opposite handle).
    pub fn set_handle(&mut self, handle: Handle, to: Vec2) -> bool {
        let Some(index) = self.selection else {
            return false;
        };
        set_handle(&mut self.subpath, index, handle, to)
    }

    /// Converts the selected node to `kind`.
    pub fn convert_selected(&mut self, kind: NodeKind) -> bool {
        let Some(index) = self.selection else {
            return false;
        };
        set_node_kind(&mut self.subpath, index, kind)
    }

    /// Deletes the selected node, rejoining its neighbours, and clears the
    /// selection. Fails when the subpath has reached its minimum size (one
    /// node open, two nodes closed).
    pub fn delete_selected(&mut self) -> bool {
        let Some(index) = self.selection else {
            return false;
        };
        if remove_node(&mut self.subpath, index) {
            self.selection = None;
            true
        } else {
            false
        }
    }

    /// Inserts a node on the nearest segment to `target` without changing
    /// the geometry, selecting it. Returns the new node index.
    pub fn add_node_at(&mut self, target: Vec2) -> Option<usize> {
        let hit = closest_on_subpath(&self.subpath, target, self.samples_per_segment)?;
        let index = split_segment(&mut self.subpath, hit.index, hit.t)?;
        self.selection = Some(index);
        Some(index)
    }

    /// Nearest node within `radius` of `target`.
    #[must_use]
    pub fn hit_test(&self, target: Vec2, radius: f64) -> Option<usize> {
        if !target.is_finite() || !radius.is_finite() || radius < 0.0 {
            return None;
        }
        let mut best: Option<(usize, f64)> = None;
        for (index, node) in self.subpath.nodes.iter().enumerate() {
            let d = node.point.distance(target);
            if d <= radius && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((index, d));
            }
        }
        best.map(|(index, _)| index)
    }

    /// Nearest effective handle within `radius`, as `(node index, handle)`.
    #[must_use]
    pub fn hit_test_handle(&self, target: Vec2, radius: f64) -> Option<(usize, Handle)> {
        if !target.is_finite() || !radius.is_finite() || radius < 0.0 {
            return None;
        }
        let mut best: Option<((usize, Handle), f64)> = None;
        for (index, node) in self.subpath.nodes.iter().enumerate() {
            let handles = [
                (Handle::In, node.has_ctrl_in(), node.ctrl_in),
                (Handle::Out, node.has_ctrl_out(), node.ctrl_out),
            ];
            for (handle, effective, point) in handles {
                if !effective {
                    continue;
                }
                let d = point.distance(target);
                if d <= radius && best.is_none_or(|(_, bd)| d < bd) {
                    best = Some(((index, handle), d));
                }
            }
        }
        best.map(|(handle, _)| handle)
    }

    /// The current geometry.
    #[must_use]
    pub fn path(&self) -> Path {
        nodes_to_path(std::slice::from_ref(&self.subpath))
    }
}

#[cfg(test)]
mod tests {
    use super::NodeEditSession;
    use ink_geometry::{Handle, NodeKind, Path, Rect, Vec2};

    fn rect() -> Path {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 100.0, 50.0));
        path
    }

    fn ellipse() -> Path {
        let mut path = Path::new();
        path.push_ellipse(Vec2::new(100.0, 100.0), 50.0, 40.0);
        path
    }

    #[test]
    fn untouched_sessions_round_trip_verb_identically() {
        let path = rect();
        let session = NodeEditSession::new(&path).unwrap();
        assert_eq!(session.path(), path);
        assert_eq!(session.node_count(), 4);
        assert_eq!(session.selection(), None);
        assert!(NodeEditSession::new(&Path::new()).is_none());
    }

    #[test]
    fn edits_require_a_selection() {
        let mut session = NodeEditSession::new(&rect()).unwrap();
        assert!(!session.move_selected(Vec2::new(1.0, 0.0)));
        assert!(!session.set_handle(Handle::Out, Vec2::new(1.0, 1.0)));
        assert!(!session.convert_selected(NodeKind::Smooth));
        assert!(!session.delete_selected());
        assert!(session.select(1));
        assert!(!session.select(9));
        assert!(session.move_selected(Vec2::new(10.0, 0.0)));
        assert_eq!(
            session.selected_node().unwrap().point,
            Vec2::new(110.0, 0.0)
        );
        session.clear_selection();
        assert_eq!(session.selection(), None);
    }

    #[test]
    fn add_node_splits_the_nearest_segment() {
        let mut session = NodeEditSession::new(&rect()).unwrap();
        session.set_samples_per_segment(0);
        assert_eq!(session.samples_per_segment(), 2);
        session.set_samples_per_segment(16);
        let index = session.add_node_at(Vec2::new(50.0, 2.0)).unwrap();
        assert_eq!(index, 1);
        assert_eq!(session.selection(), Some(1));
        assert_eq!(session.node_count(), 5);
        let node = session.selected_node().unwrap();
        assert!((node.point - Vec2::new(50.0, 0.0)).length() < 1.0);
        // Splitting does not move the outline.
        let bounds = session.path().bounds().unwrap();
        assert_eq!(
            (bounds.x, bounds.y, bounds.w, bounds.h),
            (0.0, 0.0, 100.0, 50.0)
        );
    }

    #[test]
    fn delete_respects_the_minimum_size() {
        let mut session = NodeEditSession::new(&rect()).unwrap();
        assert!(session.select(0));
        assert!(session.delete_selected());
        assert_eq!(session.selection(), None);
        assert_eq!(session.node_count(), 3);
        assert!(session.select(0));
        assert!(session.delete_selected());
        assert_eq!(session.node_count(), 2);
        // A closed subpath may not drop below two nodes.
        assert!(session.select(0));
        assert!(!session.delete_selected());
        assert_eq!(session.node_count(), 2);
        assert_eq!(session.selection(), Some(0));
    }

    #[test]
    fn corner_smooth_conversion_shares_tangents() {
        let mut session = NodeEditSession::new(&ellipse()).unwrap();
        assert!(session.select(1));
        assert!(session.convert_selected(NodeKind::Corner));
        let point = session.selected_node().unwrap().point;
        assert!(session.set_handle(Handle::Out, point + Vec2::new(10.0, 20.0)));
        assert!(session.convert_selected(NodeKind::Smooth));
        let node = session.selected_node().unwrap();
        assert_eq!(node.kind, NodeKind::Smooth);
        let out_dir = (node.ctrl_out - node.point).normalize().unwrap();
        let in_dir = (node.ctrl_in - node.point).normalize().unwrap();
        assert!((out_dir.x * in_dir.y - out_dir.y * in_dir.x).abs() < 1e-9);
        assert!(out_dir.dot(in_dir) < 0.0);
    }

    #[test]
    fn smooth_handle_drags_mirror_the_opposite_handle() {
        let mut session = NodeEditSession::new(&ellipse()).unwrap();
        assert!(session.select(0));
        let point = session.selected_node().unwrap().point;
        let to = point + Vec2::new(0.0, 30.0);
        assert!(session.set_handle(Handle::Out, to));
        let node = session.selected_node().unwrap();
        assert_eq!(node.kind, NodeKind::Smooth);
        assert!((node.ctrl_out - to).length() < 1e-12);
        let in_dir = (node.ctrl_in - point).normalize().unwrap();
        let out_dir = (to - point).normalize().unwrap();
        assert!((in_dir.x * out_dir.y - in_dir.y * out_dir.x).abs() < 1e-9);
        assert!(in_dir.dot(out_dir) < 0.0);
    }

    #[test]
    fn hit_tests_find_nodes_and_handles() {
        let session = NodeEditSession::new(&ellipse()).unwrap();
        let node0 = session.subpath().nodes[0].point;
        assert_eq!(session.hit_test(node0 + Vec2::new(2.0, 1.0), 5.0), Some(0));
        assert_eq!(session.hit_test(node0 + Vec2::new(50.0, 50.0), 5.0), None);
        assert_eq!(session.hit_test(Vec2::new(f64::NAN, 0.0), 5.0), None);
        let ctrl_in = session.subpath().nodes[0].ctrl_in;
        assert_eq!(
            session.hit_test_handle(ctrl_in + Vec2::new(1.0, 0.0), 3.0),
            Some((0, Handle::In))
        );
        assert_eq!(
            session.hit_test_handle(Vec2::new(1000.0, 1000.0), 3.0),
            None
        );
        // Corner nodes without effective handles are never handle hits.
        let rect_session = NodeEditSession::new(&rect()).unwrap();
        assert_eq!(rect_session.hit_test_handle(Vec2::new(0.0, 0.0), 3.0), None);
    }
}
