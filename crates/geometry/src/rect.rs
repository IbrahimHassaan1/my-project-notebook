use crate::vec2::Vec2;

/// An axis-aligned rectangle. `w`/`h` are expected to be non-negative for a
/// well-formed rect; constructors normalize negative extents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width (non-negative).
    pub w: f64,
    /// Height (non-negative).
    pub h: f64,
}

impl Rect {
    /// Creates a rect, normalizing negative sizes.
    #[must_use]
    pub fn new(mut x: f64, mut y: f64, mut w: f64, mut h: f64) -> Self {
        if w < 0.0 {
            x += w;
            w = -w;
        }
        if h < 0.0 {
            y += h;
            h = -h;
        }
        Self { x, y, w, h }
    }

    /// Creates a degenerate rect at a point.
    #[must_use]
    pub fn from_point(p: Vec2) -> Self {
        Self {
            x: p.x,
            y: p.y,
            w: 0.0,
            h: 0.0,
        }
    }

    /// The tightest rect containing all `points`, or `None` when empty or
    /// when any point is not finite.
    #[must_use]
    pub fn from_points(points: &[Vec2]) -> Option<Self> {
        let mut iter = points.iter().filter(|p| p.is_finite());
        let first = *iter.next()?;
        let mut rect = Self::from_point(first);
        for p in iter {
            rect = rect.union_point(*p);
        }
        Some(rect)
    }

    /// Left edge.
    #[must_use]
    pub fn left(&self) -> f64 {
        self.x
    }

    /// Top edge.
    #[must_use]
    pub fn top(&self) -> f64 {
        self.y
    }

    /// Right edge.
    #[must_use]
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    /// Bottom edge.
    #[must_use]
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    /// Whether the rect has zero or negative extent.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// Whether all components are finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.w.is_finite() && self.h.is_finite()
    }

    /// Center point.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        Vec2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    /// Area (0 for degenerate rects).
    #[must_use]
    pub fn area(&self) -> f64 {
        if self.is_empty() {
            0.0
        } else {
            self.w * self.h
        }
    }

    /// Whether `p` lies inside (inclusive edges).
    #[must_use]
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    /// Whether the two rects overlap (touching edges count).
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    /// The union bounding both rects.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }

    /// The union of this rect with a single point.
    #[must_use]
    pub fn union_point(&self, p: Vec2) -> Self {
        let x = self.x.min(p.x);
        let y = self.y.min(p.y);
        let right = self.right().max(p.x);
        let bottom = self.bottom().max(p.y);
        Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }

    /// Expands the rect by `margin` on every side.
    #[must_use]
    pub fn expand(&self, margin: f64) -> Self {
        Self {
            x: self.x - margin,
            y: self.y - margin,
            w: self.w + 2.0 * margin,
            h: self.h + 2.0 * margin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rect;
    use crate::vec2::Vec2;

    #[test]
    fn from_points_bounds() {
        let r = Rect::from_points(&[
            Vec2::new(1.0, 5.0),
            Vec2::new(-3.0, 2.0),
            Vec2::new(4.0, -1.0),
        ])
        .unwrap();
        assert_eq!((r.x, r.y, r.w, r.h), (-3.0, -1.0, 7.0, 6.0));
    }

    #[test]
    fn union_and_intersect() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert!(a.intersects(&b));
        let u = a.union(&b);
        assert_eq!((u.x, u.y, u.w, u.h), (0.0, 0.0, 15.0, 15.0));
        let c = Rect::new(20.0, 20.0, 1.0, 1.0);
        assert!(!a.intersects(&c));
    }

    #[test]
    fn negative_extents_normalize() {
        let r = Rect::new(10.0, 10.0, -4.0, -2.0);
        assert_eq!((r.x, r.y, r.w, r.h), (6.0, 8.0, 4.0, 2.0));
    }

    #[test]
    fn non_finite_points_are_ignored() {
        assert!(Rect::from_points(&[Vec2::new(f64::NAN, 0.0)]).is_none());
        let r = Rect::from_points(&[Vec2::new(f64::INFINITY, 0.0), Vec2::new(2.0, 2.0)]).unwrap();
        assert_eq!((r.x, r.y), (2.0, 2.0));
    }
}
