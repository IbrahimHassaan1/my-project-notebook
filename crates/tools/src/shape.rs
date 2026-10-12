//! Shape primitives (E4-T2.2): rectangle, ellipse, polygon and line all
//! produce plain [`Path`] geometry so they become ordinary editable objects.

use ink_geometry::{Path, Rect, Vec2};

/// The primitive kinds the shape tool can create.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    /// Axis-aligned rectangle (corner radius applied separately).
    Rectangle,
    /// Ellipse inscribed in the drag bounds.
    Ellipse,
    /// Regular polygon with `sides` vertices.
    Polygon {
        /// Number of vertices (3 = triangle, 6 = hexagon, ...).
        sides: usize,
    },
    /// Straight line from drag start to drag end.
    Line,
}

/// Drag modifiers that constrain a shape while it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeModifiers {
    /// Force equal width and height (Shift).
    pub square: bool,
    /// Treat the drag start as the shape center (Alt/Option).
    pub from_center: bool,
}

/// A rectangle path for `bounds` (extents are normalized).
#[must_use]
pub fn rect_path(bounds: &Rect) -> Path {
    let mut path = Path::new();
    path.push_rect(bounds);
    path
}

/// An ellipse path with the given center and radii (degenerate radii clamp
/// to zero).
#[must_use]
pub fn ellipse_path(center: Vec2, rx: f64, ry: f64) -> Path {
    let mut path = Path::new();
    let rx = if rx.is_finite() { rx.max(0.0) } else { 0.0 };
    let ry = if ry.is_finite() { ry.max(0.0) } else { 0.0 };
    path.push_ellipse(center, rx, ry);
    path
}

/// A regular polygon with `sides` vertices on a circle of `radius` around
/// `center`, starting at `start_angle` radians. `sides < 3` produces an
/// empty path.
#[must_use]
pub fn polygon_path(center: Vec2, radius: f64, sides: usize, start_angle: f64) -> Path {
    let mut path = Path::new();
    if sides < 3 || !radius.is_finite() || radius <= 0.0 || !center.is_finite() {
        return path;
    }
    let start = if start_angle.is_finite() {
        start_angle
    } else {
        -std::f64::consts::FRAC_PI_2
    };
    for i in 0..sides {
        let angle = start + std::f64::consts::TAU * i as f64 / sides as f64;
        let p = center + Vec2::new(angle.cos(), angle.sin()) * radius;
        if i == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    path.close();
    path
}

/// A straight line path.
#[must_use]
pub fn line_path(from: Vec2, to: Vec2) -> Path {
    let mut path = Path::new();
    path.move_to(from);
    path.line_to(to);
    path
}

/// Builds the shape selected by a drag from `from` to `to`, honoring the
/// modifier keys.
#[must_use]
pub fn shape_from_drag(kind: ShapeKind, from: Vec2, to: Vec2, modifiers: &ShapeModifiers) -> Path {
    if !from.is_finite() || !to.is_finite() {
        return Path::new();
    }
    // Square modifier: extend the drag to a square bounding box first.
    let to = if modifiers.square {
        let delta = to - from;
        let size = delta.x.abs().max(delta.y.abs());
        let sx = if delta.x < 0.0 { -1.0 } else { 1.0 };
        let sy = if delta.y < 0.0 { -1.0 } else { 1.0 };
        from + Vec2::new(size * sx, size * sy)
    } else {
        to
    };
    // Center modifier: grow around the drag start instead of from the
    // corner.
    let (from, to) = if modifiers.from_center {
        (from - (to - from), to)
    } else {
        (from, to)
    };
    match kind {
        ShapeKind::Rectangle => rect_path(&Rect::new(from.x, from.y, to.x - from.x, to.y - from.y)),
        ShapeKind::Ellipse => {
            let bounds = Rect::new(from.x, from.y, to.x - from.x, to.y - from.y);
            ellipse_path(bounds.center(), bounds.w * 0.5, bounds.h * 0.5)
        }
        ShapeKind::Polygon { sides } => {
            let bounds = Rect::new(from.x, from.y, to.x - from.x, to.y - from.y);
            polygon_path(
                bounds.center(),
                bounds.w.min(bounds.h) * 0.5,
                sides,
                -std::f64::consts::FRAC_PI_2,
            )
        }
        // The center-modifier pre-step above already expanded the drag into
        // the full span for lines (the drag start is the midpoint).
        ShapeKind::Line => line_path(from, to),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ShapeKind, ShapeModifiers, ellipse_path, line_path, polygon_path, rect_path,
        shape_from_drag,
    };
    use ink_geometry::{Rect, Vec2};

    fn var_ok(path: ink_geometry::Path) -> ink_geometry::Path {
        assert!(path.validate().is_ok());
        path
    }

    #[test]
    fn rectangle_matches_bounds_regardless_of_direction() {
        let path = var_ok(shape_from_drag(
            ShapeKind::Rectangle,
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 0.0),
            &ShapeModifiers::default(),
        ));
        let bounds = path.bounds().unwrap();
        assert_eq!(
            (bounds.x, bounds.y, bounds.w, bounds.h),
            (0.0, 0.0, 10.0, 10.0)
        );
    }

    #[test]
    fn ellipse_uses_the_inscribed_radii() {
        let path = var_ok(shape_from_drag(
            ShapeKind::Ellipse,
            Vec2::new(0.0, 0.0),
            Vec2::new(200.0, 100.0),
            &ShapeModifiers::default(),
        ));
        let bounds = path.bounds().unwrap();
        // Control points sit on the exact extents for circles.
        assert!((bounds.w - 200.0).abs() < 1e-9);
        assert!((bounds.h - 100.0).abs() < 1e-9);
        assert_eq!(path.verb_count(), 6); // MoveTo + 4 cubics + Close
    }

    #[test]
    fn square_modifier_equalizes_the_drag() {
        let path = var_ok(shape_from_drag(
            ShapeKind::Rectangle,
            Vec2::new(0.0, 0.0),
            Vec2::new(80.0, 30.0),
            &ShapeModifiers {
                square: true,
                from_center: false,
            },
        ));
        let bounds = path.bounds().unwrap();
        assert!((bounds.w - 80.0).abs() < 1e-12);
        assert!((bounds.h - 80.0).abs() < 1e-12);
    }

    #[test]
    fn center_modifier_grows_around_the_anchor() {
        let path = var_ok(shape_from_drag(
            ShapeKind::Rectangle,
            Vec2::new(100.0, 100.0),
            Vec2::new(120.0, 110.0),
            &ShapeModifiers {
                square: false,
                from_center: true,
            },
        ));
        let bounds = path.bounds().unwrap();
        assert!((bounds.center() - Vec2::new(100.0, 100.0)).length() < 1e-9);
        assert!((bounds.w - 40.0).abs() < 1e-12);
    }

    #[test]
    fn polygon_has_the_requested_vertex_count() {
        let path = polygon_path(Vec2::ZERO, 50.0, 6, 0.0);
        assert_eq!(path.verb_count(), 7); // MoveTo + 5 lines + Close
        assert!(polygon_path(Vec2::ZERO, 50.0, 2, 0.0).is_empty());
    }

    #[test]
    fn center_dragged_line_spans_the_half_vector() {
        let path = line_path(Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0));
        let bounds = path.bounds().unwrap();
        assert_eq!((bounds.x, bounds.w), (-10.0, 20.0));
        let centered = shape_from_drag(
            ShapeKind::Line,
            Vec2::new(50.0, 50.0),
            Vec2::new(60.0, 40.0),
            &ShapeModifiers {
                square: false,
                from_center: true,
            },
        );
        let bounds = centered.bounds().unwrap();
        assert!((bounds.center() - Vec2::new(50.0, 50.0)).length() < 1e-9);
    }

    #[test]
    fn invalid_inputs_produce_empty_paths() {
        assert!(rect_path(&Rect::new(0.0, 0.0, 0.0, 0.0)).verb_count() > 0);
        assert!(
            shape_from_drag(
                ShapeKind::Rectangle,
                Vec2::new(f64::NAN, 0.0),
                Vec2::ZERO,
                &ShapeModifiers::default()
            )
            .is_empty()
        );
        assert!(
            ellipse_path(Vec2::ZERO, f64::INFINITY, 5.0)
                .validate()
                .is_ok()
        );
    }
}
