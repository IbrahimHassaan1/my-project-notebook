use std::ops::Mul;

use crate::vec2::Vec2;

/// A 2D affine transform stored as a 2x3 matrix:
///
/// ```text
/// | a  c  e |
/// | b  d  f |
/// | 0  0  1 |
/// ```
///
/// Maps `(x, y)` to `(a*x + c*y + e, b*x + d*y + f)`.
///
/// All math is `f64`. For extreme coordinates the caller is responsible for
/// rebasing the origin (see the floating-origin strategy in the architecture
/// notes); this type stays exact for any finite input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    /// Scale / rotation component (1, 1).
    pub a: f64,
    /// Rotation component (2, 1).
    pub b: f64,
    /// Rotation component (1, 2).
    pub c: f64,
    /// Scale / rotation component (2, 2).
    pub d: f64,
    /// Translation x.
    pub e: f64,
    /// Translation y.
    pub f: f64,
}

impl Affine {
    /// The identity transform.
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// Creates a transform from raw matrix components.
    #[must_use]
    pub const fn new(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Self {
        Self { a, b, c, d, e, f }
    }

    /// Translation by `(tx, ty)`.
    #[must_use]
    pub const fn translation(tx: f64, ty: f64) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    /// Non-uniform scale.
    #[must_use]
    pub const fn scale(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Rotation by `radians` around the origin.
    #[must_use]
    pub fn rotation(radians: f64) -> Self {
        let (sin, cos) = radians.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Rotation by `radians` around `pivot`.
    #[must_use]
    pub fn rotation_around(radians: f64, pivot: Vec2) -> Self {
        Self::translation(-pivot.x, -pivot.y)
            .compose(&Self::rotation(radians))
            .compose(&Self::translation(pivot.x, pivot.y))
    }

    /// Composes transforms: the result applies `self` **first**, then `after`.
    ///
    /// Mathematically this is `after * self` in matrix terms.
    #[must_use]
    pub fn compose(&self, after: &Self) -> Self {
        Self {
            a: after.a.mul_add(self.a, after.c * self.b),
            b: after.b.mul_add(self.a, after.d * self.b),
            c: after.a.mul_add(self.c, after.c * self.d),
            d: after.b.mul_add(self.c, after.d * self.d),
            e: after.a.mul_add(self.e, after.c.mul_add(self.f, after.e)),
            f: after.b.mul_add(self.e, after.d.mul_add(self.f, after.f)),
        }
    }

    /// Transforms a point (translation included).
    #[must_use]
    pub fn transform_point(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            self.a.mul_add(p.x, self.c.mul_add(p.y, self.e)),
            self.b.mul_add(p.x, self.d.mul_add(p.y, self.f)),
        )
    }

    /// Transforms a direction vector (translation excluded).
    #[must_use]
    pub fn transform_vector(&self, v: Vec2) -> Vec2 {
        Vec2::new(
            self.a.mul_add(v.x, self.c * v.y),
            self.b.mul_add(v.x, self.d * v.y),
        )
    }

    /// Determinant of the linear part.
    #[must_use]
    pub fn determinant(&self) -> f64 {
        self.a.mul_add(self.d, -(self.b * self.c))
    }

    /// Whether the transform is invertible (non-degenerate, finite).
    #[must_use]
    pub fn is_invertible(&self) -> bool {
        let det = self.determinant();
        det.is_finite() && det.abs() > f64::EPSILON
    }

    /// The inverse transform, if invertible.
    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        if !self.is_invertible() {
            return None;
        }
        let det = self.determinant();
        let a = self.d / det;
        let b = -self.b / det;
        let c = -self.c / det;
        let d = self.a / det;
        let e = (self.c * self.f - self.d * self.e) / det;
        let f = (self.b * self.e - self.a * self.f) / det;
        Some(Self { a, b, c, d, e, f })
    }

    /// Average absolute linear scale factor (used for level-of-detail decisions).
    #[must_use]
    pub fn scale_factor(&self) -> f64 {
        // sqrt(|det|) is the uniform scale a general affine is closest to.
        self.determinant().abs().sqrt()
    }

    /// Whether every component is finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.e.is_finite()
            && self.f.is_finite()
    }
}

impl Mul for Affine {
    type Output = Self;

    /// Matrix multiplication: `self * rhs` applies `rhs` first, then `self`.
    fn mul(self, rhs: Self) -> Self {
        rhs.compose(&self)
    }
}

impl Default for Affine {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::Affine;
    use crate::vec2::Vec2;

    fn approx(a: Vec2, b: Vec2, eps: f64) {
        assert!((a.x - b.x).abs() < eps, "x: {} vs {}", a.x, b.x);
        assert!((a.y - b.y).abs() < eps, "y: {} vs {}", a.y, b.y);
    }

    #[test]
    fn translation_and_scale() {
        let t = Affine::translation(5.0, -2.0).compose(&Affine::scale(2.0, 3.0));
        // Apply translation first, then scale.
        approx(
            t.transform_point(Vec2::new(1.0, 1.0)),
            Vec2::new(12.0, -3.0),
            1e-12,
        );
    }

    #[test]
    fn compose_order_vs_mul() {
        let a = Affine::translation(10.0, 0.0);
        let b = Affine::scale(2.0, 2.0);
        let composed = a.compose(&b); // a first, then b
        let product = b * a; // rhs (a) first, then b
        assert_eq!(composed, product);
        approx(
            composed.transform_point(Vec2::new(1.0, 0.0)),
            Vec2::new(22.0, 0.0),
            1e-12,
        );
    }

    #[test]
    fn inverse_round_trip() {
        let m = Affine::translation(123.4, -56.7)
            .compose(&Affine::rotation(0.7))
            .compose(&Affine::scale(2.5, 0.4));
        let inv = m.inverse().expect("invertible");
        let p = Vec2::new(1e6, -3e6);
        approx(inv.transform_point(m.transform_point(p)), p, 1e-6);
    }

    #[test]
    fn singular_is_not_invertible() {
        assert!(Affine::scale(0.0, 1.0).inverse().is_none());
        assert!(
            Affine::new(1.0, 2.0, 2.0, 4.0, 0.0, 0.0)
                .inverse()
                .is_none()
        );
    }

    #[test]
    fn rotation_around_pivot_keeps_pivot_fixed() {
        let pivot = Vec2::new(37.5, -19.25);
        let m = Affine::rotation_around(1.234, pivot);
        approx(m.transform_point(pivot), pivot, 1e-9);
    }

    #[test]
    fn extreme_coordinates_stay_finite() {
        // 1e9 coordinates must not lose representable precision through
        // a translate-then-translate inverse pair.
        let m = Affine::translation(1e9 + 0.25, -1e9 - 0.5);
        let inv = m.inverse().unwrap();
        let p = Vec2::new(1e9, -1e9);
        approx(inv.transform_point(m.transform_point(p)), p, 1e-6);
    }
}
