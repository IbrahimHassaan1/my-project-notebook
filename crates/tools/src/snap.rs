//! Snapping, constraint modifiers and numeric input (E4-T2.3).
//!
//! The engine is stateless with respect to the scene: the caller collects
//! nearby snap candidates (object anchors, grid intersections) and the
//! engine resolves each dragged point. Constraints implement the standard
//! modifier keys (Shift for angle/square).

use ink_geometry::Vec2;

/// Snapping configuration; distances are in world units unless noted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapConfig {
    /// When set, free points round to multiples of this grid step.
    pub grid_step: Option<f64>,
    /// Radius within which candidate anchors win over the grid.
    pub point_radius: f64,
    /// Angular constraint step in degrees for [`SnapEngine::constrain_angle`].
    pub angle_step_deg: f64,
}

impl Default for SnapConfig {
    fn default() -> Self {
        Self {
            grid_step: None,
            point_radius: 8.0,
            angle_step_deg: 15.0,
        }
    }
}

/// Resolves drag points against snap candidates, a grid and constraints.
#[derive(Clone, Debug, Default)]
pub struct SnapEngine {
    config: SnapConfig,
    candidates: Vec<Vec2>,
}

impl SnapEngine {
    /// Creates an engine with the given configuration and no candidates.
    #[must_use]
    pub fn new(config: SnapConfig) -> Self {
        Self {
            config,
            candidates: Vec::new(),
        }
    }

    /// The active configuration.
    #[must_use]
    pub fn config(&self) -> SnapConfig {
        self.config
    }

    /// Replaces the configuration.
    pub fn set_config(&mut self, config: SnapConfig) {
        self.config = config;
    }

    /// Replaces the snap candidates (typically visible object anchors).
    pub fn set_candidates(&mut self, candidates: Vec<Vec2>) {
        self.candidates = candidates;
    }

    /// Snaps `p`: the nearest candidate inside the radius wins, otherwise
    /// grid rounding applies, otherwise `p` is returned unchanged.
    #[must_use]
    pub fn snap(&self, p: Vec2) -> Vec2 {
        if !p.is_finite() {
            return p;
        }
        let mut best: Option<(f64, Vec2)> = None;
        for c in &self.candidates {
            let d = c.distance(p);
            if d <= self.config.point_radius && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, *c));
            }
        }
        if let Some((_, c)) = best {
            return c;
        }
        if let Some(step) = self.config.grid_step {
            if step.is_finite() && step > 0.0 {
                return Vec2::new((p.x / step).round() * step, (p.y / step).round() * step);
            }
        }
        p
    }

    /// Constrains `to` onto the nearest multiple of the angle step around
    /// `from` while keeping the distance (Shift-drag for lines/handles).
    #[must_use]
    pub fn constrain_angle(&self, from: Vec2, to: Vec2) -> Vec2 {
        let delta = to - from;
        let len = delta.length();
        if len <= 0.0 || !len.is_finite() {
            return to;
        }
        let step = self.config.angle_step_deg.to_radians();
        if !step.is_finite() || step <= 0.0 {
            return to;
        }
        let angle = delta.y.atan2(delta.x);
        let snapped = (angle / step).round() * step;
        from + Vec2::new(snapped.cos(), snapped.sin()) * len
    }

    /// Constrains `to` so `|dx| == |dy|` around `from` (square modifier for
    /// shapes and drags).
    #[must_use]
    pub fn constrain_square(&self, from: Vec2, to: Vec2) -> Vec2 {
        let delta = to - from;
        let size = delta.x.abs().max(delta.y.abs());
        let sx = if delta.x < 0.0 { -1.0 } else { 1.0 };
        let sy = if delta.y < 0.0 { -1.0 } else { 1.0 };
        from + Vec2::new(size * sx, size * sy)
    }
}

/// Parses a numeric point pair typed by the user: `"12, -3"`, `"12 -3"`,
/// `"12x-3"` (also `"12×-3"`). Returns `None` for malformed or non-finite
/// input.
#[must_use]
pub fn parse_numeric_point(text: &str) -> Option<Vec2> {
    let normalized = text.replace(['x', 'X', '×'], " ").replace(',', " ");
    let mut parts = normalized.split_whitespace();
    let x: f64 = parts.next()?.parse().ok()?;
    let y: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let p = Vec2::new(x, y);
    if p.is_finite() { Some(p) } else { None }
}

#[cfg(test)]
mod tests {
    use super::{SnapConfig, SnapEngine, parse_numeric_point};
    use ink_geometry::Vec2;

    fn engine() -> SnapEngine {
        let mut engine = SnapEngine::new(SnapConfig {
            grid_step: Some(10.0),
            point_radius: 5.0,
            angle_step_deg: 45.0,
        });
        engine.set_candidates(vec![Vec2::new(100.0, 100.0), Vec2::new(0.0, 50.0)]);
        engine
    }

    #[test]
    fn candidates_win_over_grid_inside_the_radius() {
        let e = engine();
        let snapped = e.snap(Vec2::new(103.0, 99.0));
        assert_eq!(snapped, Vec2::new(100.0, 100.0));
    }

    #[test]
    fn grid_rounds_when_no_candidate_is_close() {
        let e = engine();
        let snapped = e.snap(Vec2::new(44.0, -26.0));
        assert_eq!(snapped, Vec2::new(40.0, -30.0));
    }

    #[test]
    fn without_grid_the_point_passes_through() {
        let mut e = engine();
        let mut config = e.config();
        config.grid_step = None;
        e.set_config(config);
        let p = Vec2::new(44.0, -3.0);
        assert_eq!(e.snap(p), p);
        assert!(e.snap(Vec2::new(f64::NAN, 0.0)).x.is_nan());
    }

    #[test]
    fn angle_constraint_snaps_to_the_step() {
        let e = SnapEngine::new(SnapConfig {
            grid_step: None,
            point_radius: 0.0,
            angle_step_deg: 45.0,
        });
        let from = Vec2::ZERO;
        // 40 degrees rounds to 45; distance is preserved.
        let to = Vec2::new(10.0, 8.4);
        let snapped = e.constrain_angle(from, to);
        let expected = Vec2::new(
            45.0_f64.to_radians().cos() * to.length(),
            45.0_f64.to_radians().sin() * to.length(),
        );
        assert!((snapped - expected).length() < 1e-9);
    }

    #[test]
    fn square_constraint_equalizes_extents_and_keeps_signs() {
        let e = engine();
        let from = Vec2::new(10.0, 10.0);
        let snapped = e.constrain_square(from, Vec2::new(30.0, 18.0));
        assert_eq!(snapped, Vec2::new(30.0, 30.0));
        let snapped = e.constrain_square(from, Vec2::new(-15.0, 25.0));
        assert_eq!(snapped, Vec2::new(-15.0, 35.0));
    }

    #[test]
    fn numeric_point_parsing_accepts_common_separators() {
        assert_eq!(parse_numeric_point("12, -3"), Some(Vec2::new(12.0, -3.0)));
        assert_eq!(parse_numeric_point("12 -3"), Some(Vec2::new(12.0, -3.0)));
        assert_eq!(parse_numeric_point("12.5x-3"), Some(Vec2::new(12.5, -3.0)));
        assert_eq!(parse_numeric_point("  7 × 8 "), Some(Vec2::new(7.0, 8.0)));
    }

    #[test]
    fn numeric_point_parsing_rejects_malformed_input() {
        assert_eq!(parse_numeric_point(""), None);
        assert_eq!(parse_numeric_point("12"), None);
        assert_eq!(parse_numeric_point("1 2 3"), None);
        assert_eq!(parse_numeric_point("a b"), None);
        assert_eq!(parse_numeric_point("inf 0"), None);
        assert_eq!(parse_numeric_point("NaN 0"), None);
    }
}
