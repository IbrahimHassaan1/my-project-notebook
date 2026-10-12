//! Viewport animation (E3-T2.3): eased transitions for programmatic pan and
//! zoom (keyboard shortcuts, zoom-to-fit, double-click zoom).
//!
//! Zoom interpolates in log space, so a 1×→100× transition spends equal
//! time per doubling instead of crawling near the start; the position uses
//! an ease-out cubic for a quick start and a gentle settle. The last step
//! returns the exact target state, so animation never leaves residual
//! rounding behind.

use ink_geometry::{Rect, Vec2};

use crate::viewport::{Viewport, clamp_zoom};

/// Default duration for a programmatic viewport transition.
pub const DEFAULT_DURATION_MS: f64 = 180.0;

/// Ease-out cubic on `0..=1`: fast start, soft landing.
#[must_use]
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// An in-flight viewport transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportAnimation {
    from_center: Vec2,
    from_zoom: f64,
    target: Viewport,
    duration_ms: f64,
    elapsed_ms: f64,
}

impl ViewportAnimation {
    /// Starts a transition between two viewports; a non-positive or invalid
    /// duration snaps to the target on the first [`Self::advance`].
    #[must_use]
    pub fn new(from: Viewport, target: Viewport, duration_ms: f64) -> Self {
        Self {
            from_center: from.center,
            from_zoom: from.zoom,
            target,
            duration_ms: if duration_ms.is_finite() {
                duration_ms.max(0.0)
            } else {
                0.0
            },
            elapsed_ms: 0.0,
        }
    }

    /// The destination.
    #[must_use]
    pub fn target(&self) -> Viewport {
        self.target
    }

    /// Whether the animation has reached its target.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.elapsed_ms >= self.duration_ms
    }

    /// Restarts toward a new target from `current`; retargeting mid-flight
    /// keeps the motion continuous when a new target arrives.
    pub fn retarget(&mut self, current: Viewport, target: Viewport, duration_ms: f64) {
        *self = Self::new(current, target, duration_ms);
    }

    /// Advances by `dt_ms` and returns the interpolated viewport.
    #[must_use]
    pub fn advance(&mut self, dt_ms: f64) -> Viewport {
        if dt_ms.is_finite() && dt_ms > 0.0 {
            self.elapsed_ms += dt_ms;
        }
        if self.elapsed_ms >= self.duration_ms {
            self.elapsed_ms = self.duration_ms;
            return self.target;
        }
        let t = ease_out_cubic(self.elapsed_ms / self.duration_ms);
        let zoom = self.from_zoom * (self.target.zoom / self.from_zoom).powf(t);
        let center = self.from_center.lerp(self.target.center, t);
        Viewport::new(center, zoom)
    }
}

/// A viewport that fits `bounds` into a `surface_w` × `surface_h` surface,
/// leaving `margin` logical pixels of padding on each side (zoom-to-fit).
/// Degenerate bounds center the camera at 100%; non-finite input falls back
/// to [`Viewport::DEFAULT`].
#[must_use]
pub fn fit_bounds(bounds: &Rect, surface_w: f64, surface_h: f64, margin: f64) -> Viewport {
    let center = bounds.center();
    if !bounds.is_finite()
        || !center.is_finite()
        || !surface_w.is_finite()
        || !surface_h.is_finite()
        || surface_w <= 0.0
        || surface_h <= 0.0
    {
        return Viewport::DEFAULT;
    }
    let margin = if margin.is_finite() {
        margin.max(0.0)
    } else {
        0.0
    };
    let avail_w = (surface_w - 2.0 * margin).max(1.0);
    let avail_h = (surface_h - 2.0 * margin).max(1.0);
    let mut scale = f64::INFINITY;
    if bounds.w > 0.0 {
        scale = scale.min(avail_w / bounds.w);
    }
    if bounds.h > 0.0 {
        scale = scale.min(avail_h / bounds.h);
    }
    let zoom = if scale.is_finite() && scale > 0.0 {
        clamp_zoom(scale)
    } else {
        1.0
    };
    Viewport::new(center, zoom)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_DURATION_MS, ViewportAnimation, ease_out_cubic, fit_bounds};
    use crate::viewport::{MAX_ZOOM, Viewport};
    use ink_geometry::{Rect, Vec2};

    #[test]
    fn ease_out_is_monotone_with_exact_endpoints() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        let mut prev = 0.0;
        for i in 0..=100 {
            let v = ease_out_cubic(f64::from(i) / 100.0);
            assert!(v >= prev, "not monotone at {i}");
            prev = v;
        }
    }

    #[test]
    fn animation_lands_exactly_on_target() {
        let from = Viewport::new(Vec2::ZERO, 1.0);
        let target = Viewport::new(Vec2::new(1e9, -1e9), 4.0);
        let mut anim = ViewportAnimation::new(from, target, DEFAULT_DURATION_MS);
        assert!(!anim.is_done());
        let mid = anim.advance(DEFAULT_DURATION_MS * 0.5);
        assert!(mid.zoom > 1.0 && mid.zoom < 4.0);
        let end = anim.advance(DEFAULT_DURATION_MS);
        assert_eq!(end, target);
        assert!(anim.is_done());
        assert_eq!(anim.target(), target);
        // Further advances are stable.
        assert_eq!(anim.advance(10.0), target);
    }

    #[test]
    fn zoom_interpolates_in_log_space() {
        let from = Viewport::new(Vec2::ZERO, 1.0);
        let target = Viewport::new(Vec2::ZERO, 100.0);
        let mut anim = ViewportAnimation::new(from, target, 100.0);
        let mid = anim.advance(50.0);
        let eased = ease_out_cubic(0.5);
        let expected = 100.0_f64.powf(eased); // log midpoint semantics
        assert!(
            (mid.zoom - expected).abs() < 1e-9,
            "{:?} vs {expected}",
            mid.zoom
        );
    }

    #[test]
    fn retarget_continues_from_the_current_state() {
        let a = Viewport::new(Vec2::ZERO, 1.0);
        let b = Viewport::new(Vec2::new(100.0, 0.0), 2.0);
        let c = Viewport::new(Vec2::new(-50.0, 20.0), 0.5);
        let mut anim = ViewportAnimation::new(a, b, 100.0);
        let current = anim.advance(30.0);
        anim.retarget(current, c, 100.0);
        assert_eq!(anim.advance(200.0), c);
    }

    #[test]
    fn zero_duration_snaps_on_first_advance() {
        let from = Viewport::new(Vec2::ZERO, 1.0);
        let target = Viewport::new(Vec2::new(5.0, 5.0), 3.0);
        let mut anim = ViewportAnimation::new(from, target, 0.0);
        assert!(anim.is_done());
        assert_eq!(anim.advance(0.0), target);
    }

    #[test]
    fn fit_bounds_respects_margins_on_both_axes() {
        let bounds = Rect::new(0.0, 0.0, 100.0, 50.0);
        let vp = fit_bounds(&bounds, 800.0, 600.0, 20.0);
        // Available 760x560: the width dominates -> 7.6 px per unit.
        assert!((vp.zoom - 7.6).abs() < 1e-12);
        let tl = vp.canvas_to_screen(Vec2::new(bounds.left(), bounds.top()), 800.0, 600.0);
        let br = vp.canvas_to_screen(Vec2::new(bounds.right(), bounds.bottom()), 800.0, 600.0);
        assert!((tl.x - 20.0).abs() < 1e-9, "left pad {}", tl.x);
        assert!((br.x - 780.0).abs() < 1e-9, "right pad {}", 800.0 - br.x);
        // Vertically centered with slack on both sides.
        let pad_top = tl.y;
        let pad_bottom = 600.0 - br.y;
        assert!(pad_top > 20.0 && (pad_top - pad_bottom).abs() < 1e-9);
    }

    #[test]
    fn fit_bounds_height_dominates_for_tall_bounds() {
        let bounds = Rect::new(0.0, 0.0, 10.0, 100.0);
        let vp = fit_bounds(&bounds, 800.0, 600.0, 0.0);
        assert!((vp.zoom - 6.0).abs() < 1e-12); // 600 / 100
    }

    #[test]
    fn fit_bounds_degenerate_and_invalid_inputs_fall_back() {
        let point = Rect::new(5.0, 5.0, 0.0, 0.0);
        let vp = fit_bounds(&point, 800.0, 600.0, 20.0);
        assert_eq!(vp.zoom, 1.0);
        assert_eq!(vp.center, Vec2::new(5.0, 5.0));

        let bad = Rect::new(f64::NAN, 0.0, 1.0, 1.0);
        assert_eq!(fit_bounds(&bad, 800.0, 600.0, 20.0), Viewport::DEFAULT);

        // Clamped to the supported zoom range at the extremes.
        let huge = Rect::new(0.0, 0.0, 1e-9, 1e-9);
        assert_eq!(fit_bounds(&huge, 800.0, 600.0, 0.0).zoom, MAX_ZOOM);
    }
}
