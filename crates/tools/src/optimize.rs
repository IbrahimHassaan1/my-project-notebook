//! Large-artwork optimization (E3-T7.3): merge visually identical layers
//! and simplify path geometry — the actions behind the guidance prompt
//! (E3-T7.2) offered once artwork crosses its size thresholds.
//!
//! Both passes are pure functions over a [`Scene`]: they return a rebuilt
//! scene plus a report, leaving z-order invariants to
//! [`Scene::from_objects`].

use ink_core::{ObjectKind, Scene, VectorObject};
use ink_geometry::{Path, PathSegment, simplify_path};

/// What one optimization pass changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OptimizeReport {
    /// Runs of objects merged into a single object.
    pub merged_groups: usize,
    /// Objects eliminated by merging (a run of `n` removes `n - 1`).
    pub merged_objects: usize,
    /// Path objects whose geometry was simplified.
    pub paths_simplified: usize,
    /// Points removed by simplification.
    pub points_removed: usize,
}

impl OptimizeReport {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        self.merged_groups == 0 && self.paths_simplified == 0
    }
}

/// Merges adjacent-in-paint-order path objects that share `z_index`,
/// `style` and `transform` into one object per run. Because only runs of
/// neighbours merge, relative paint order is preserved exactly. A merged
/// object keeps the first object's id, transform and metadata; its path
/// concatenates the run's geometry (all in the shared object space).
#[must_use]
pub fn merge_same_style(scene: &Scene) -> (Scene, OptimizeReport) {
    let objects = scene.objects();
    let mut out: Vec<VectorObject> = Vec::with_capacity(objects.len());
    let mut report = OptimizeReport::default();
    let mut i = 0;
    while i < objects.len() {
        let first = &objects[i];
        let mut j = i + 1;
        if first.kind == ObjectKind::Path {
            while j < objects.len()
                && objects[j].kind == ObjectKind::Path
                && objects[j].z_index == first.z_index
                && objects[j].style == first.style
                && objects[j].transform == first.transform
            {
                j += 1;
            }
        }
        if j - i >= 2 {
            let mut merged = first.clone();
            let mut path = std::mem::take(&mut merged.path);
            for other in &objects[i + 1..j] {
                append_path(&mut path, &other.path);
            }
            merged.path = path;
            out.push(merged);
            report.merged_groups += 1;
            report.merged_objects += j - i - 1;
        } else {
            out.push(first.clone());
        }
        i = j;
    }
    (Scene::from_objects(out), report)
}

/// Simplifies every path object's geometry with
/// [`simplify_path`](ink_geometry::simplify_path). `epsilon` and
/// `flatten_tolerance` are object-space units; callers convert from screen
/// pixels with the current zoom. Objects whose subpaths did not change keep
/// their original geometry untouched.
#[must_use]
pub fn simplify_scene(
    scene: &Scene,
    epsilon: f64,
    flatten_tolerance: f64,
) -> (Scene, OptimizeReport) {
    let mut report = OptimizeReport::default();
    let mut out: Vec<VectorObject> = Vec::with_capacity(scene.len());
    for object in scene.objects() {
        let mut object = object.clone();
        if object.kind == ObjectKind::Path && !object.path.is_empty() {
            let (simplified, path_report) = simplify_path(&object.path, epsilon, flatten_tolerance);
            if !path_report.is_noop() {
                object.path = simplified;
                report.paths_simplified += 1;
                report.points_removed += path_report.removed();
            }
        }
        out.push(object);
    }
    (Scene::from_objects(out), report)
}

/// Re-emits every verb of `other` into `target`, in object space (merging
/// requires identical transforms, so no matrix is applied).
fn append_path(target: &mut Path, other: &Path) {
    for segment in other.segments() {
        match segment {
            PathSegment::MoveTo { to } => target.move_to(to),
            PathSegment::Line { to, .. } => target.line_to(to),
            PathSegment::Quad { ctrl, to, .. } => target.quad_to(ctrl, to),
            PathSegment::Cubic {
                ctrl1, ctrl2, to, ..
            } => target.cubic_to(ctrl1, ctrl2, to),
            PathSegment::Close { .. } => target.close(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{merge_same_style, simplify_scene};
    use ink_core::{ObjectKind, Scene, Style, VectorObject};
    use ink_geometry::{Affine, Path, Rect, Vec2};

    fn rect_path(x: f64) -> Path {
        let mut path = Path::new();
        path.push_rect(&Rect::new(x, 0.0, 10.0, 10.0));
        path
    }

    fn object(path: Path, style: Style, z: i64) -> VectorObject {
        let mut object = VectorObject::new_path(path);
        object.style = style;
        object.z_index = z;
        object
    }

    fn scene_with(objects: Vec<VectorObject>) -> Scene {
        let mut scene = Scene::new();
        for object in objects {
            scene.insert(object);
        }
        scene
    }

    #[test]
    fn adjacent_same_style_layers_merge() {
        let style = Style::default();
        let a = object(rect_path(0.0), style.clone(), 0);
        let b = object(rect_path(20.0), style.clone(), 0);
        let c = object(rect_path(40.0), style.clone(), 0);
        let scene = scene_with(vec![a.clone(), b, c]);
        let (merged, report) = merge_same_style(&scene);
        assert_eq!(merged.len(), 1);
        assert_eq!(report.merged_groups, 1);
        assert_eq!(report.merged_objects, 2);
        assert!(!report.is_noop());
        let object = &merged.objects()[0];
        assert_eq!(object.id, a.id);
        assert_eq!(object.path.verb_count(), 15); // three rectangle subpaths
        assert!(object.path.validate().is_ok());
    }

    #[test]
    fn interleaved_other_styles_break_runs() {
        let style_a = Style::default();
        let style_b = Style::empty();
        let a = object(rect_path(0.0), style_a.clone(), 0);
        let mid = object(rect_path(10.0), style_b.clone(), 0);
        let c = object(rect_path(20.0), style_a.clone(), 0);
        let scene = scene_with(vec![a, mid, c]);
        let (merged, report) = merge_same_style(&scene);
        assert_eq!(merged.len(), 3);
        assert!(report.is_noop());
    }

    #[test]
    fn z_index_and_transform_breaks_runs() {
        let style = Style::default();
        let a = object(rect_path(0.0), style.clone(), 0);
        let b = object(rect_path(20.0), style.clone(), 1);
        let scene = scene_with(vec![a.clone(), b.clone()]);
        let (merged, report) = merge_same_style(&scene);
        assert_eq!(merged.len(), 2);
        assert!(report.is_noop());
        // Same z, different transform: still two objects.
        let mut b = b;
        b.z_index = 0;
        b.transform = Affine::translation(5.0, 0.0);
        let scene = scene_with(vec![a, b]);
        let (merged, report) = merge_same_style(&scene);
        assert_eq!(merged.len(), 2);
        assert!(report.is_noop());
    }

    #[test]
    fn non_path_objects_are_preserved() {
        let style = Style::default();
        let path = object(rect_path(0.0), style.clone(), 0);
        let group = VectorObject::new_group(Vec::new());
        let scene = scene_with(vec![path, group]);
        let (merged, report) = merge_same_style(&scene);
        assert_eq!(merged.len(), 2);
        assert!(report.is_noop());
        assert!(merged.objects().iter().any(|o| o.kind != ObjectKind::Path));
    }

    #[test]
    fn simplification_reduces_redundant_points() {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        for i in 1..=20 {
            path.line_to(Vec2::new(i as f64 * 5.0, 0.0));
        }
        path.line_to(Vec2::new(100.0, 100.0));
        let original_verbs = path.verb_count();
        let scene = scene_with(vec![object(path, Style::default(), 0)]);
        let (simplified, report) = simplify_scene(&scene, 2.0, 0.25);
        assert_eq!(report.paths_simplified, 1);
        assert!(report.points_removed > 0);
        assert!(!report.is_noop());
        let new_path = &simplified.objects()[0].path;
        assert!(new_path.verb_count() < original_verbs);
        assert!(new_path.validate().is_ok());
        let bounds = new_path.bounds().unwrap();
        assert!((bounds.x - 0.0).abs() < 1e-9 && (bounds.y - 0.0).abs() < 1e-9);
        assert!((bounds.w - 100.0).abs() < 1e-9 && (bounds.h - 100.0).abs() < 1e-9);
    }

    #[test]
    fn minimal_geometry_is_left_alone() {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(10.0, 0.0));
        let scene = scene_with(vec![object(path, Style::default(), 0)]);
        let (simplified, report) = simplify_scene(&scene, 2.0, 0.25);
        assert!(report.is_noop());
        assert_eq!(simplified.objects()[0].path.verb_count(), 2);
    }

    #[test]
    fn empty_scenes_are_a_noop() {
        let (scene, report) = merge_same_style(&Scene::new());
        assert!(report.is_noop());
        assert_eq!(scene.len(), 0);
        let (scene, report) = simplify_scene(&Scene::new(), 1.0, 0.25);
        assert!(report.is_noop());
        assert_eq!(scene.len(), 0);
    }
}
