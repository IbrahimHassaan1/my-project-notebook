use ink_geometry::{Affine, Rect, Vec2};

/// The zoom range in scale factor terms (BRD FR-CAN-01: 0.01% to 64,000%).
pub const MIN_ZOOM: f64 = 0.0001;
/// Upper zoom bound (64,000%).
pub const MAX_ZOOM: f64 = 640.0;

/// Fraction of a screen pixel used as the renormalization grid step: fine
/// enough to be invisible, coarse enough to absorb floating-point dust.
const RENORMALIZE_GRID_FRACTION: f64 = 1.0 / 4096.0;

/// A page camera: what world point sits at the surface center and how many
/// screen pixels represent one world unit.
///
/// This is deliberately tiny; the *rendering* transform is always derived
/// through [`Viewport::world_to_screen`], which composes the (center, zoom)
/// pair with the surface size at the last possible moment. Keeping an
/// explicit world-space center instead of an absolute translation is the
/// floating-origin mechanism that keeps extreme coordinates stable: the
/// subtraction `world - center` happens in world space at full `f64`
/// precision before any zoom scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// World point displayed at the surface center.
    pub center: Vec2,
    /// Pixels per world unit (clamped into [`MIN_ZOOM`]..=[`MAX_ZOOM`]).
    pub zoom: f64,
}

impl Viewport {
    /// A viewport centered on the origin at 100% zoom.
    pub const DEFAULT: Self = Self {
        center: Vec2::ZERO,
        zoom: 1.0,
    };

    /// Creates a viewport with zoom clamped into the supported range.
    #[must_use]
    pub fn new(center: Vec2, zoom: f64) -> Self {
        Self {
            center,
            zoom: clamp_zoom(zoom),
        }
    }

    /// Whether the state is finite and finite after clamping.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.center.is_finite() && self.zoom.is_finite() && self.zoom > 0.0
    }

    /// World-to-screen transform for a surface of `surface` logical pixels.
    ///
    /// `screen = (world - center) * zoom + surface / 2`
    #[must_use]
    pub fn world_to_screen(&self, surface_w: f64, surface_h: f64) -> Affine {
        Affine::translation(-self.center.x, -self.center.y)
            .compose(&Affine::scale(self.zoom, self.zoom))
            .compose(&Affine::translation(surface_w * 0.5, surface_h * 0.5))
    }

    /// Screen-to-world transform (exact inverse of [`Self::world_to_screen`]).
    #[must_use]
    pub fn screen_to_world(&self, surface_w: f64, surface_h: f64) -> Affine {
        Affine::translation(-surface_w * 0.5, -surface_h * 0.5)
            .compose(&Affine::scale(1.0 / self.zoom, 1.0 / self.zoom))
            .compose(&Affine::translation(self.center.x, self.center.y))
    }

    /// The world-space rectangle currently visible on the surface.
    #[must_use]
    pub fn visible_world_rect(&self, surface_w: f64, surface_h: f64) -> Rect {
        let half_w = surface_w * 0.5 / self.zoom;
        let half_h = surface_h * 0.5 / self.zoom;
        Rect::new(
            self.center.x - half_w,
            self.center.y - half_h,
            half_w * 2.0,
            half_h * 2.0,
        )
    }

    /// Pans by a screen-space delta (drag gesture).
    pub fn pan_by_screen_delta(&mut self, dx: f64, dy: f64) {
        self.center.x -= dx / self.zoom;
        self.center.y -= dy / self.zoom;
    }

    /// Zooms by `factor` (e.g. 1.1 to zoom in) while keeping the world point
    /// under `screen_point` fixed on screen (focal-point zoom, FR-CAN-02).
    pub fn zoom_by_at(&mut self, factor: f64, screen_point: Vec2, surface_w: f64, surface_h: f64) {
        if !factor.is_finite() || factor <= 0.0 || !screen_point.is_finite() {
            return;
        }
        let world_before = self
            .screen_to_world(surface_w, surface_h)
            .transform_point(screen_point);
        self.zoom = clamp_zoom(self.zoom * factor);
        let world_after = self
            .screen_to_world(surface_w, surface_h)
            .transform_point(screen_point);
        // Move the center so the anchor's world position is preserved.
        self.center.x += world_before.x - world_after.x;
        self.center.y += world_before.y - world_after.y;
    }

    /// Sets an absolute zoom keeping `screen_point` anchored.
    pub fn set_zoom_at(&mut self, zoom: f64, screen_point: Vec2, surface_w: f64, surface_h: f64) {
        if !zoom.is_finite() || zoom <= 0.0 {
            return;
        }
        let factor = zoom / self.zoom;
        self.zoom_by_at(factor, screen_point, surface_w, surface_h);
    }

    /// Converts a surface point (logical pixels) to world/canvas
    /// coordinates (E3-T3.2).
    #[must_use]
    pub fn screen_to_canvas(&self, screen: Vec2, surface_w: f64, surface_h: f64) -> Vec2 {
        self.screen_to_world(surface_w, surface_h)
            .transform_point(screen)
    }

    /// Converts a world point to surface (logical pixel) coordinates.
    #[must_use]
    pub fn canvas_to_screen(&self, world: Vec2, surface_w: f64, surface_h: f64) -> Vec2 {
        self.world_to_screen(surface_w, surface_h)
            .transform_point(world)
    }

    /// Snaps the center onto a world-space grid finer than a screen pixel,
    /// absorbing floating-point dust accumulated by incremental pans while
    /// moving the image by at most a quarter of a pixel (E3-T2.4).
    ///
    /// The grid step scales with zoom (`1 / (zoom * 4096)` world units), so
    /// the correction is imperceptible at every zoom level. Coordinates too
    /// large for a representable sub-pixel snap are left untouched.
    pub fn renormalize(&mut self) {
        let step = RENORMALIZE_GRID_FRACTION / self.zoom;
        let max_shift = 0.25 / self.zoom;
        if !step.is_finite() || step <= 0.0 || !max_shift.is_finite() {
            return;
        }
        for coord in [&mut self.center.x, &mut self.center.y] {
            let snapped = (*coord / step).round() * step;
            if snapped.is_finite() && (snapped - *coord).abs() <= max_shift {
                *coord = snapped;
            }
        }
    }

    /// The worst screen→world→screen round-trip error in logical pixels
    /// over a 5×5 probe grid of the surface: the reversibility check
    /// required by E3-T2.4.
    #[must_use]
    pub fn reversible_error(&self, surface_w: f64, surface_h: f64) -> f64 {
        let to_world = self.screen_to_world(surface_w, surface_h);
        let to_screen = self.world_to_screen(surface_w, surface_h);
        let mut worst = 0.0_f64;
        for iy in 0..=4 {
            for ix in 0..=4 {
                let p = Vec2::new(
                    surface_w * f64::from(ix) / 4.0,
                    surface_h * f64::from(iy) / 4.0,
                );
                let back = to_screen.transform_point(to_world.transform_point(p));
                worst = worst.max(back.distance(p));
            }
        }
        worst
    }
}

/// Clamps a zoom factor into the supported range; invalid values fall back
/// to 1.0.
#[must_use]
pub fn clamp_zoom(zoom: f64) -> f64 {
    if !zoom.is_finite() || zoom <= 0.0 {
        1.0
    } else {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ZOOM, MIN_ZOOM, Viewport, clamp_zoom};
    use ink_geometry::Vec2;

    #[test]
    fn zoom_clamped() {
        assert_eq!(clamp_zoom(1e9), MAX_ZOOM);
        assert_eq!(clamp_zoom(1e-9), MIN_ZOOM);
        assert_eq!(clamp_zoom(f64::NAN), 1.0);
    }

    #[test]
    fn center_world_maps_to_surface_center() {
        let vp = Viewport::new(Vec2::new(123.5, -77.25), 2.0);
        let m = vp.world_to_screen(1920.0, 1080.0);
        let p = m.transform_point(vp.center);
        assert!((p.x - 960.0).abs() < 1e-9);
        assert!((p.y - 540.0).abs() < 1e-9);
    }

    #[test]
    fn screen_world_round_trip_at_extreme_coordinates() {
        let vp = Viewport::new(Vec2::new(1e9, -1e9), 0.75);
        let to_world = vp.screen_to_world(2560.0, 1440.0);
        let to_screen = vp.world_to_screen(2560.0, 1440.0);
        let s = Vec2::new(100.0, 200.0);
        let round = to_screen.transform_point(to_world.transform_point(s));
        assert!((round.x - s.x).abs() < 1e-6, "x {}", round.x - s.x);
        assert!((round.y - s.y).abs() < 1e-6, "y {}", round.y - s.y);
    }

    #[test]
    fn focal_zoom_keeps_anchor_fixed() {
        let mut vp = Viewport::new(Vec2::ZERO, 1.0);
        let anchor = Vec2::new(1300.0, 300.0); // off-center
        let world_before = vp.screen_to_world(1920.0, 1080.0).transform_point(anchor);
        vp.zoom_by_at(2.5, anchor, 1920.0, 1080.0);
        let screen_after = vp
            .world_to_screen(1920.0, 1080.0)
            .transform_point(world_before);
        assert!(
            (screen_after.x - anchor.x).abs() < 1e-6,
            "x drift {}",
            screen_after.x - anchor.x
        );
        assert!(
            (screen_after.y - anchor.y).abs() < 1e-6,
            "y drift {}",
            screen_after.y - anchor.y
        );
        assert!((vp.zoom - 2.5).abs() < 1e-12);
    }

    #[test]
    fn pan_moves_center_in_world_units() {
        let mut vp = Viewport::new(Vec2::ZERO, 2.0);
        vp.pan_by_screen_delta(100.0, -40.0);
        assert_eq!(vp.center, Vec2::new(-50.0, 20.0));
    }

    #[test]
    fn visible_rect_matches_screen_mapping() {
        let vp = Viewport::new(Vec2::new(10.0, 20.0), 0.5);
        let rect = vp.visible_world_rect(800.0, 600.0);
        let m = vp.world_to_screen(800.0, 600.0);
        let tl = m.transform_point(Vec2::new(rect.left(), rect.top()));
        let br = m.transform_point(Vec2::new(rect.right(), rect.bottom()));
        assert!((tl.x).abs() < 1e-9 && (tl.y).abs() < 1e-9);
        assert!((br.x - 800.0).abs() < 1e-9 && (br.y - 600.0).abs() < 1e-9);
    }

    #[test]
    fn screen_canvas_converters_round_trip_at_extreme_coordinates() {
        let vp = Viewport::new(Vec2::new(-4.2e9, 3.3e9), 8.0);
        let screen = Vec2::new(1273.0, 41.0);
        let world = vp.screen_to_canvas(screen, 2560.0, 1440.0);
        let back = vp.canvas_to_screen(world, 2560.0, 1440.0);
        assert!((back - screen).length() < 1e-6, "{back:?}");
        // The surface center maps to the viewport center exactly.
        let mid = vp.screen_to_canvas(Vec2::new(1280.0, 720.0), 2560.0, 1440.0);
        assert!(mid.distance(vp.center) < 1e-6);
    }

    #[test]
    fn renormalize_absorbs_subpixel_dust_and_is_idempotent() {
        let mut vp = Viewport::new(Vec2::new(500.0, -250.0), 1.0);
        // Simulate accumulated dust: a sub-grid nudge around a grid point.
        vp.center.x += 1e-12;
        vp.renormalize();
        assert_eq!(vp.center, Vec2::new(500.0, -250.0));
        // A second call changes nothing (fixed point).
        let before = vp.center;
        vp.renormalize();
        assert_eq!(vp.center, before);
    }

    #[test]
    fn pan_out_and_back_returns_to_the_exact_grid_point() {
        let mut vp = Viewport::new(Vec2::new(500.0, -250.0), 1.0);
        let start = vp.center;
        for _ in 0..10 {
            vp.pan_by_screen_delta(-3.7, 2.9);
            vp.renormalize();
            vp.pan_by_screen_delta(3.7, -2.9);
            vp.renormalize();
        }
        assert_eq!(vp.center, start);
    }

    #[test]
    fn reversible_error_is_tiny_everywhere_and_after_renormalize() {
        let mut vp = Viewport::new(Vec2::new(1e9, -1e9), 0.75);
        assert!(vp.reversible_error(2560.0, 1440.0) < 1e-6);
        vp.pan_by_screen_delta(13.3, -7.9);
        vp.renormalize();
        assert!(vp.reversible_error(2560.0, 1440.0) < 1e-6);
        let tiny = Viewport::new(Vec2::new(0.0, 0.0), MIN_ZOOM);
        assert!(tiny.reversible_error(2560.0, 1440.0) < 1e-6);
        let huge = Viewport::new(Vec2::new(1e12, -1e12), MAX_ZOOM);
        assert!(huge.reversible_error(2560.0, 1440.0) < 1e-3);
    }
}
