//! Viewport culling: only visible objects are ever tessellated (E2-T4.4).
//!
//! Culling is conservative: an object is submitted when its world bounds
//! (padded by its stroke margin) intersect the visible world rectangle.
//! Objects without computable bounds are always submitted — a renderer must
//! never drop a visible object because of missing metadata.
//!
//! The scan is linear in scene size and runs inside the frame budget. When
//! the benchmark harness shows culling dominating frame time, this is the
//! place to plug in `ink_geometry::TileIndex` (the benchmark-first rule of
//! the constitution: optimize with measured evidence, not in advance).

use ink_core::{Scene, VectorObject};
use ink_geometry::Rect;

use crate::metrics::CullStats;

/// World-space padding needed so a stroked object just outside the viewport
/// cannot have its stroke bleed into the view.
///
/// Conservative upper bound: width × max(miter_limit, 1) covers round
/// caps/joins (width/2) and miter spikes; anything larger is clamped by
/// the miter limit itself.
#[must_use]
pub fn stroke_margin(object: &VectorObject) -> f64 {
    let mut margin: f64 = 0.0;
    for stroke in &object.style.strokes {
        if stroke.width > 0.0 && stroke.width.is_finite() {
            let factor = stroke.miter_limit.clamp(1.0, 64.0);
            margin = margin.max(stroke.width * factor);
        }
    }
    margin
}

/// Selects the objects to submit for `visible` (world space).
///
/// Returns `(visible_objects, stats)`; the references preserve paint order
/// and borrow straight from the scene, so the frame planner never pays an
/// id → object re-lookup (which would be quadratic on a sorted scene).
#[must_use]
pub fn select_visible(scene: &Scene, visible: Rect) -> (Vec<&VectorObject>, CullStats) {
    let mut objects = Vec::new();
    let mut culled = 0usize;
    for object in scene.objects() {
        let Some(bounds) = object.world_bounds() else {
            // No bounds (e.g. a group placeholder): submit rather than risk
            // dropping visible content.
            objects.push(object);
            continue;
        };
        let margin = stroke_margin(object);
        let padded = expand(bounds, margin);
        if padded.intersects(&visible) {
            objects.push(object);
        } else {
            culled += 1;
        }
    }
    let stats = CullStats {
        total: scene.len(),
        submitted: objects.len(),
        culled,
    };
    (objects, stats)
}

fn expand(rect: Rect, margin: f64) -> Rect {
    if margin <= 0.0 || !rect.is_finite() {
        return rect;
    }
    Rect::new(
        rect.x - margin,
        rect.y - margin,
        rect.w + margin * 2.0,
        rect.h + margin * 2.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::VectorObject;

    fn object_at(x: f64, y: f64) -> VectorObject {
        let mut path = ink_geometry::Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 10.0, 10.0));
        let mut object = VectorObject::new_path(path);
        object.transform = ink_geometry::Affine::translation(x, y);
        object
    }

    #[test]
    fn objects_outside_the_view_are_culled_and_inside_are_kept() {
        let mut scene = Scene::new();
        let inside = object_at(50.0, 50.0);
        let far = object_at(1_000_000.0, 0.0);
        scene.insert(inside.clone());
        scene.insert(far);

        let (objects, stats) = select_visible(&scene, Rect::new(0.0, 0.0, 1000.0, 1000.0));
        assert_eq!(stats.total, 2);
        assert_eq!(stats.submitted, 1);
        assert_eq!(stats.culled, 1);
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].id, inside.id);
    }

    #[test]
    fn stroke_margin_keeps_bleeding_strokes_alive() {
        let mut scene = Scene::new();
        let mut object = object_at(0.0, 0.0);
        object.style = ink_core::Style::stroked(ink_geometry::Rgba8::BLACK, 20.0);
        scene.insert(object.clone());

        // Viewport sits just left of the object; without the stroke margin
        // the object would be culled, but its 20px stroke bleeds in.
        let (objects, stats) = select_visible(&scene, Rect::new(-15.0, 0.0, 10.0, 10.0));
        assert_eq!(stats.culled, 0, "stroke bleed must keep the object visible");
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].id, object.id);
    }

    #[test]
    fn empty_scene_yields_no_submissions() {
        let scene = Scene::new();
        let (objects, stats) = select_visible(&scene, Rect::new(0.0, 0.0, 10.0, 10.0));
        assert!(objects.is_empty());
        assert_eq!(stats.total, 0);
    }

    #[test]
    fn extreme_coordinates_cull_correctly() {
        let mut scene = Scene::new();
        let far = object_at(1e9, -1e9);
        scene.insert(far.clone());
        let (objects, stats) =
            select_visible(&scene, Rect::new(1e9 - 100.0, -1e9 - 100.0, 300.0, 300.0));
        assert_eq!(stats.submitted, 1);
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].id, far.id);
    }
}
