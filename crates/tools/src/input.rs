//! Stroke input pipeline (E3-T3): raw pointer/touch/pen samples in,
//! smoothed and simplified cubic geometry out.
//!
//! The pipeline is two-phase so drawing stays inside the 20 ms latency
//! budget (E3-T3.4):
//!
//! 1. **Capture** — [`StrokeBuilder::begin`] / [`StrokeBuilder::extend`]
//!    append decimated samples in O(1). [`StrokeBuilder::preview_path`]
//!    returns the raw captured polyline, which is cheap enough to call every
//!    frame while the stroke is in progress.
//! 2. **Finish** — [`StrokeBuilder::finish`] runs the expensive pass once on
//!    pointer-up: moving-average smoothing, screen-space simplification and
//!    Catmull-Rom fitting into cubic segments.

use ink_core::Viewport;
use ink_geometry::{Path, PathSegment, Vec2, catmull_rom_path, moving_average, simplify_polyline};

/// Pipeline tuning; all distances are in screen (logical) pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeConfig {
    /// Moving-average window applied at finish (capture noise filter).
    pub smooth_window: usize,
    /// Simplification tolerance in screen pixels; the world tolerance used
    /// at finish is this value divided by the current zoom.
    pub simplify_screen_px: f64,
    /// Minimum screen distance between captured samples (decimation).
    pub min_sample_distance: f64,
    /// Hard cap on captured samples per stroke. Past the cap only the final
    /// pointer position keeps updating, so the stroke endpoint is preserved
    /// even for pathologically long input.
    pub max_points: usize,
    /// Catmull-Rom tension in `0..=1` (`1` is standard Catmull-Rom).
    pub tension: f64,
    /// Strokes whose start and end anchors land within this many screen
    /// pixels close into a ring, so the shape can be filled or selected as
    /// one region. `0` disables auto-closure.
    pub close_screen_px: f64,
    /// Strokes whose screen extent stays below this many pixels are taps
    /// (dots).
    pub dot_screen_px: f64,
}

impl Default for StrokeConfig {
    fn default() -> Self {
        Self {
            smooth_window: 5,
            simplify_screen_px: 1.0,
            min_sample_distance: 1.5,
            max_points: 4096,
            tension: 1.0,
            close_screen_px: 14.0,
            dot_screen_px: 4.0,
        }
    }
}

/// One raw input sample in surface (screen) coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeSample {
    /// Surface position in logical pixels.
    pub screen: Vec2,
    /// Pen/touch pressure in `0..=1` (0.5 when the device reports none).
    pub pressure: f64,
    /// Pen tilt vector in device units (zero for mouse/touch).
    pub tilt: Vec2,
    /// Event timestamp in milliseconds.
    pub timestamp_ms: i64,
}

impl StrokeSample {
    /// A mouse/touch sample at `screen` with normalized `pressure`.
    #[must_use]
    pub fn new(screen: Vec2, pressure: f64) -> Self {
        Self {
            screen,
            pressure: normalize_pressure(pressure),
            tilt: Vec2::ZERO,
            timestamp_ms: 0,
        }
    }

    /// Attaches a tilt vector (pen input).
    #[must_use]
    pub fn with_tilt(mut self, tilt: Vec2) -> Self {
        self.tilt = tilt;
        self
    }

    /// Attaches an event timestamp.
    #[must_use]
    pub fn with_timestamp(mut self, timestamp_ms: i64) -> Self {
        self.timestamp_ms = timestamp_ms;
        self
    }
}

fn normalize_pressure(pressure: f64) -> f64 {
    if pressure.is_finite() {
        pressure.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Width of a `base`-width stroke at `pressure`: never thinner than 35% of
/// the base width, full width at full pressure. Non-finite pressures behave
/// like 0.5; a non-finite base yields 0.
#[must_use]
pub fn width_for_pressure(base: f64, pressure: f64) -> f64 {
    let base = if base.is_finite() { base.max(0.0) } else { 0.0 };
    base * (0.35 + 0.65 * normalize_pressure(pressure))
}

/// A finished stroke: fitted cubic geometry plus per-anchor input data.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    path: Path,
    pressures: Vec<f64>,
    tilt: Vec2,
    dot: bool,
}

impl Stroke {
    /// The fitted world-space geometry.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// One pressure per anchor (same length as [`Self::anchors`]).
    #[must_use]
    pub fn pressures(&self) -> &[f64] {
        &self.pressures
    }

    /// Mean tilt over the captured samples (device units).
    #[must_use]
    pub fn tilt(&self) -> Vec2 {
        self.tilt
    }

    /// Whether the stroke is a tap with no meaningful travel.
    #[must_use]
    pub fn is_dot(&self) -> bool {
        self.dot
    }

    /// On-curve anchor positions in world space.
    #[must_use]
    pub fn anchors(&self) -> Vec<Vec2> {
        let mut out = Vec::new();
        for segment in self.path.segments() {
            match segment {
                PathSegment::MoveTo { to }
                | PathSegment::Line { to, .. }
                | PathSegment::Quad { to, .. }
                | PathSegment::Cubic { to, .. } => out.push(to),
                PathSegment::Close { .. } => {}
            }
        }
        out
    }

    /// World-space width of anchor `index` for a `base`-width brush.
    #[must_use]
    pub fn anchor_width(&self, index: usize, base: f64) -> f64 {
        let pressure = self.pressures.get(index).copied().unwrap_or(0.5);
        width_for_pressure(base, pressure)
    }
}

/// Streaming capture for one stroke at a time.
#[derive(Clone, Debug)]
pub struct StrokeBuilder {
    config: StrokeConfig,
    pointer_id: u64,
    samples: Vec<StrokeSample>,
    pending: Option<StrokeSample>,
    active: bool,
}

impl StrokeBuilder {
    /// Creates an inactive builder with the given tuning.
    #[must_use]
    pub fn new(config: StrokeConfig) -> Self {
        Self {
            config,
            pointer_id: 0,
            samples: Vec::new(),
            pending: None,
            active: false,
        }
    }

    /// The active tuning.
    #[must_use]
    pub fn config(&self) -> StrokeConfig {
        self.config
    }

    /// Whether a stroke is being captured.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Number of stored samples (excluding the pending endpoint).
    #[must_use]
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Starts a new stroke; `sample` becomes the first captured point.
    /// Non-finite positions are dropped but capture still starts.
    pub fn begin(&mut self, pointer_id: u64, sample: StrokeSample) {
        self.pointer_id = pointer_id;
        self.samples.clear();
        self.pending = None;
        self.active = true;
        if sample.screen.is_finite() && self.config.max_points > 0 {
            self.samples.push(sample);
        }
    }

    /// Appends one sample from `pointer_id`. Samples closer than
    /// [`StrokeConfig::min_sample_distance`] to the last stored point (or
    /// beyond the [`StrokeConfig::max_points`] cap) only update the pending
    /// endpoint. Returns whether the stroke is still being captured for this
    /// pointer.
    pub fn extend(&mut self, pointer_id: u64, sample: StrokeSample) -> bool {
        if !self.active || pointer_id != self.pointer_id {
            return false;
        }
        if !sample.screen.is_finite() {
            return true;
        }
        let far_enough = match self.samples.last() {
            Some(last) => sample.screen.distance(last.screen) >= self.config.min_sample_distance,
            None => true,
        };
        if far_enough && self.samples.len() < self.config.max_points {
            self.samples.push(sample);
            self.pending = None;
        } else {
            self.pending = Some(sample);
        }
        true
    }

    /// Captured samples followed by the pending endpoint, in input order.
    fn captured(&self) -> impl Iterator<Item = &StrokeSample> {
        self.samples.iter().chain(self.pending.iter())
    }

    /// Cheap in-progress geometry: the raw captured polyline in world space.
    /// No smoothing or fitting is applied, so this stays fast enough to call
    /// every frame (E3-T3.4).
    #[must_use]
    pub fn preview_path(&self, viewport: &Viewport, surface_w: f64, surface_h: f64) -> Path {
        let mut path = Path::new();
        for (i, sample) in self.captured().enumerate() {
            let p = viewport.screen_to_canvas(sample.screen, surface_w, surface_h);
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        path
    }

    /// Runs the heavy pass and ends the stroke: moving-average smoothing in
    /// screen space, simplification at `simplify_screen_px / zoom`, then a
    /// Catmull-Rom fit through the surviving anchors. Returns `None` when
    /// the builder is inactive or nothing usable was captured.
    ///
    /// The viewport must not have changed during capture (the drawing
    /// gesture anchors it), so one conversion applies to the whole stroke.
    pub fn finish(
        &mut self,
        viewport: &Viewport,
        surface_w: f64,
        surface_h: f64,
    ) -> Option<Stroke> {
        if !self.active {
            return None;
        }
        self.active = false;
        let samples: Vec<StrokeSample> = self.captured().copied().collect();
        self.pending = None;
        self.samples.clear();
        if samples.is_empty() {
            return None;
        }
        let extent = screen_extent(&samples);
        if samples.len() < 2 || extent < self.config.dot_screen_px {
            return Some(dot_stroke(&samples, viewport, surface_w, surface_h));
        }
        let screens: Vec<Vec2> = samples.iter().map(|s| s.screen).collect();
        let smoothed = moving_average(&screens, self.config.smooth_window);
        let world: Vec<Vec2> = smoothed
            .iter()
            .map(|p| viewport.screen_to_canvas(*p, surface_w, surface_h))
            .collect();
        let zoom = viewport.zoom;
        let zoom = if zoom.is_finite() && zoom > 0.0 {
            zoom
        } else {
            1.0
        };
        let anchors = simplify_polyline(&world, self.config.simplify_screen_px / zoom);
        if anchors.len() < 2 {
            return Some(dot_stroke(&samples, viewport, surface_w, surface_h));
        }
        // Near-closure snapping: a freehand loop that ends within
        // `close_screen_px` of where it started becomes one closed ring
        // instead of an open stroke with two near-coincident ends.
        let closed = self.config.close_screen_px > 0.0
            && anchors.len() >= 3
            && anchors
                .first()
                .copied()
                .unwrap_or(Vec2::ZERO)
                .distance(anchors.last().copied().unwrap_or(Vec2::ZERO))
                * zoom
                <= self.config.close_screen_px;
        Some(Stroke {
            pressures: anchor_pressures(&anchors, &world, &samples),
            path: catmull_rom_path(&anchors, closed, self.config.tension),
            tilt: mean_tilt(&samples),
            dot: false,
        })
    }
}

/// Bounding-box diagonal of the raw screen positions.
fn screen_extent(samples: &[StrokeSample]) -> f64 {
    let first = samples[0].screen;
    let mut min = first;
    let mut max = first;
    for sample in &samples[1..] {
        min = Vec2::new(min.x.min(sample.screen.x), min.y.min(sample.screen.y));
        max = Vec2::new(max.x.max(sample.screen.x), max.y.max(sample.screen.y));
    }
    min.distance(max)
}

/// Pressures of the surviving anchors, matched to their source sample by
/// identity: RDP keeps original points, so anchors are an ordered subset of
/// `world` and one linear scan suffices.
fn anchor_pressures(anchors: &[Vec2], world: &[Vec2], samples: &[StrokeSample]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(anchors.len());
    let mut cursor = 0usize;
    for (i, point) in world.iter().enumerate() {
        if cursor < anchors.len() && *point == anchors[cursor] {
            out.push(samples.get(i).map_or(0.5, |s| s.pressure));
            cursor += 1;
        }
    }
    // Defensive: never leave an anchor without a pressure (cannot happen
    // for RDP output, which is an ordered subset of the input).
    let fallback = samples.last().map_or(0.5, |s| s.pressure);
    while out.len() < anchors.len() {
        out.push(fallback);
    }
    out
}

/// Mean tilt over the finite tilt vectors.
fn mean_tilt(samples: &[StrokeSample]) -> Vec2 {
    let mut sum = Vec2::ZERO;
    let mut count = 0.0;
    for sample in samples {
        if sample.tilt.is_finite() {
            sum = sum + sample.tilt;
            count += 1.0;
        }
    }
    if count > 0.0 { sum / count } else { Vec2::ZERO }
}

/// A tap: one anchor at the captured position.
fn dot_stroke(
    samples: &[StrokeSample],
    viewport: &Viewport,
    surface_w: f64,
    surface_h: f64,
) -> Stroke {
    let first = samples[0];
    let world = viewport.screen_to_canvas(first.screen, surface_w, surface_h);
    let mut path = Path::new();
    path.move_to(world);
    Stroke {
        path,
        pressures: vec![first.pressure],
        tilt: mean_tilt(samples),
        dot: true,
    }
}

#[cfg(test)]
mod tests {
    use super::{StrokeBuilder, StrokeConfig, StrokeSample, width_for_pressure};
    use ink_core::Viewport;
    use ink_geometry::Vec2;

    const SURFACE: (f64, f64) = (800.0, 600.0);

    fn builder(simplify_screen_px: f64) -> StrokeBuilder {
        StrokeBuilder::new(StrokeConfig {
            simplify_screen_px,
            ..StrokeConfig::default()
        })
    }

    fn sample(x: f64, y: f64) -> StrokeSample {
        StrokeSample::new(Vec2::new(x, y), 0.5)
    }

    #[test]
    fn capture_decimates_and_preserves_the_endpoint() {
        let mut builder = builder(1.0);
        builder.begin(1, sample(0.0, 0.0));
        // Steps below 1.5 px are held as the pending endpoint only.
        for i in 1..=9 {
            assert!(builder.extend(1, sample(i as f64 * 0.5, 0.0)));
        }
        // Stored: (0,0), (1.5,0), (3.0,0), (4.5,0).
        assert_eq!(builder.sample_count(), 4);
        // A final sub-threshold move lands in the pending endpoint.
        assert!(builder.extend(1, sample(5.0, 0.0)));
        assert_eq!(builder.sample_count(), 4);
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        let last = stroke.anchors().last().copied().unwrap();
        assert!((last.x - (5.0 - w * 0.5)).abs() < 1e-9);
        assert!((last.y - (-h * 0.5)).abs() < 1e-9);
    }

    #[test]
    fn events_from_other_pointers_are_ignored() {
        let mut builder = builder(1.0);
        builder.begin(7, sample(0.0, 0.0));
        assert!(!builder.extend(8, sample(50.0, 0.0)));
        assert_eq!(builder.sample_count(), 1);
        assert!(!builder.extend(8, sample(60.0, 0.0)));
        assert!(builder.extend(7, sample(50.0, 0.0)));
        assert_eq!(builder.sample_count(), 2);
        let (w, h) = SURFACE;
        assert!(builder.finish(&Viewport::default(), w, h).is_some());
        assert!(!builder.extend(7, sample(60.0, 0.0)));
        assert!(builder.finish(&Viewport::default(), w, h).is_none());
    }

    #[test]
    fn preview_is_the_raw_world_polyline() {
        let mut builder = builder(1.0);
        builder.begin(1, StrokeSample::new(Vec2::new(10.0, 20.0), 0.3));
        assert!(builder.extend(1, sample(110.0, 20.0)));
        assert!(builder.extend(1, sample(110.0, 120.0)));
        let (w, h) = SURFACE;
        let preview = builder.preview_path(&Viewport::default(), w, h);
        assert_eq!(preview.verb_count(), 3);
        let bounds = preview.bounds().unwrap();
        assert_eq!((bounds.x, bounds.y), (10.0 - w * 0.5, 20.0 - h * 0.5));
        // The pending endpoint shows up immediately.
        assert!(builder.extend(1, sample(111.0, 121.0)));
        let preview = builder.preview_path(&Viewport::default(), w, h);
        assert_eq!(preview.verb_count(), 4);
    }

    #[test]
    fn straight_drags_simplify_to_a_single_segment() {
        let mut builder = builder(1.0);
        builder.begin(1, sample(0.0, 0.0));
        for i in 1..100 {
            assert!(builder.extend(1, sample(i as f64 * 2.0, 0.0)));
        }
        assert_eq!(builder.sample_count(), 100);
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        assert!(!stroke.is_dot());
        assert_eq!(stroke.anchors().len(), 2);
        assert_eq!(stroke.pressures().len(), 2);
        assert_eq!(stroke.path().verb_count(), 2); // MoveTo + one cubic
        assert!(stroke.path().validate().is_ok());
    }

    #[test]
    fn smoothing_pulls_an_isolated_spike_down() {
        const SPIKE: f64 = 40.0;
        let mut builder = builder(6.0);
        for i in 0..21 {
            let y = if i == 10 { SPIKE } else { 0.0 };
            let s = sample(i as f64 * 8.0, y);
            if i == 0 {
                builder.begin(1, s);
            } else {
                assert!(builder.extend(1, s));
            }
        }
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        // The raw spike is 40 px; the 5-wide moving average flattens it to
        // 8 px, and RDP with a 6 px tolerance keeps only indices 0, 7, 8
        // and 20 — the peak stays at the smoothed height, not the raw one.
        let anchors = stroke.anchors();
        assert_eq!(anchors.len(), 4);
        let baseline = -h * 0.5;
        let max_deviation = anchors
            .iter()
            .map(|p| p.y - baseline)
            .fold(0.0_f64, f64::max);
        assert!(
            (max_deviation - SPIKE / 5.0).abs() < 1e-9,
            "{max_deviation}"
        );
    }

    #[test]
    fn taps_become_single_anchor_dots() {
        let mut builder = builder(1.0);
        builder.begin(1, StrokeSample::new(Vec2::new(400.0, 300.0), 0.7));
        assert!(builder.extend(1, sample(400.5, 300.0)));
        assert!(builder.extend(1, sample(401.0, 300.0)));
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        assert!(stroke.is_dot());
        assert_eq!(stroke.anchors().len(), 1);
        assert_eq!(stroke.pressures(), &[0.7]);
    }

    #[test]
    fn a_begin_without_motion_finishes_as_a_dot() {
        let mut builder = builder(1.0);
        builder.begin(1, sample(100.0, 100.0));
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        assert!(stroke.is_dot());
        assert_eq!(stroke.anchors().len(), 1);
    }

    #[test]
    fn invalid_samples_never_enter_the_pipeline() {
        let mut builder = builder(1.0);
        builder.begin(7, sample(f64::NAN, 0.0));
        assert_eq!(builder.sample_count(), 0);
        assert!(builder.extend(7, sample(f64::INFINITY, 0.0)));
        assert_eq!(builder.sample_count(), 0);
        assert!(builder.extend(7, sample(0.0, 0.0)));
        assert_eq!(builder.sample_count(), 1);
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        assert!(stroke.is_dot());
    }

    #[test]
    fn pressure_width_curve_is_linear_with_a_floor() {
        assert!((width_for_pressure(10.0, 0.0) - 3.5).abs() < 1e-12);
        assert!((width_for_pressure(10.0, 1.0) - 10.0).abs() < 1e-12);
        assert!((width_for_pressure(10.0, 0.5) - 6.75).abs() < 1e-12);
        assert!((width_for_pressure(10.0, 2.0) - 10.0).abs() < 1e-12);
        assert!((width_for_pressure(10.0, -1.0) - 3.5).abs() < 1e-12);
        assert!((width_for_pressure(10.0, f64::NAN) - 6.75).abs() < 1e-12);
        assert_eq!(width_for_pressure(f64::NAN, 1.0), 0.0);
    }

    #[test]
    fn anchor_pressures_track_the_input() {
        let mut builder = builder(1.0);
        for i in 0..50 {
            let pressure = i as f64 / 49.0;
            let s = StrokeSample::new(Vec2::new(i as f64 * 4.0, 0.0), pressure);
            if i == 0 {
                builder.begin(1, s);
            } else {
                assert!(builder.extend(1, s));
            }
        }
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        let pressures = stroke.pressures();
        assert_eq!(pressures.len(), stroke.anchors().len());
        assert!((pressures[0] - 0.0).abs() < 1e-12);
        assert!((pressures[pressures.len() - 1] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn the_point_cap_degrades_to_the_endpoint() {
        let mut builder = StrokeBuilder::new(StrokeConfig {
            max_points: 8,
            ..StrokeConfig::default()
        });
        builder.begin(1, sample(0.0, 0.0));
        for i in 1..=100 {
            assert!(builder.extend(1, sample(i as f64 * 5.0, 0.0)));
        }
        assert_eq!(builder.sample_count(), 8);
        let (w, h) = SURFACE;
        let stroke = builder.finish(&Viewport::default(), w, h).unwrap();
        let last = stroke.anchors().last().copied().unwrap();
        assert!((last.x - (500.0 - w * 0.5)).abs() < 1e-9);
    }

    #[test]
    fn idle_builders_produce_nothing() {
        let mut builder = builder(1.0);
        let (w, h) = SURFACE;
        assert!(builder.preview_path(&Viewport::default(), w, h).is_empty());
        assert_eq!(builder.finish(&Viewport::default(), w, h), None);
        assert!(!builder.is_active());
        assert_eq!(builder.config().max_points, 4096);
    }

    /// A circle sample generator (screen space, closed by construction).
    fn circle(builder: &mut StrokeBuilder, cx: f64, cy: f64, r: f64, gap_px: f64) {
        // Sweep from angle `gap_px / r` back to just under a full turn, so
        // the end sits `gap_px` of ARC short of the start along the ring.
        let end = std::f64::consts::TAU * (1.0 - gap_px / (std::f64::consts::TAU * r));
        let steps = 256;
        for i in 0..=steps {
            let t = end * f64::from(i) / f64::from(steps);
            let s = sample(cx + r * t.cos(), cy + r * t.sin());
            if i == 0 {
                builder.begin(1, s);
            } else {
                assert!(builder.extend(1, s));
            }
        }
    }

    #[test]
    fn near_closed_loops_finish_as_one_closed_subpath() {
        let (w, h) = SURFACE;
        let mut b = builder(1.0);
        circle(&mut b, 400.0, 300.0, 80.0, 6.0); // 6 px gap < 14 px tolerance
        let stroke = b.finish(&Viewport::default(), w, h).unwrap();
        assert!(!stroke.is_dot());
        let subs = stroke.path().flatten_subpaths(0.5);
        assert_eq!(subs.len(), 1);
        assert!(subs[0].closed);
    }

    #[test]
    fn open_loops_and_lines_stay_open() {
        let (w, h) = SURFACE;
        // Gap wider than the tolerance: the loop stays an open stroke.
        let mut b = builder(1.0);
        circle(&mut b, 400.0, 300.0, 80.0, 40.0);
        let stroke = b.finish(&Viewport::default(), w, h).unwrap();
        assert!(!stroke.path().flatten_subpaths(0.5)[0].closed);
        // A straight line whose ends are far apart must never close.
        let mut b = builder(1.0);
        b.begin(1, sample(100.0, 300.0));
        for i in 1..50 {
            assert!(b.extend(1, sample(100.0 + i as f64 * 4.0, 300.0)));
        }
        let stroke = b.finish(&Viewport::default(), w, h).unwrap();
        assert!(!stroke.path().flatten_subpaths(0.5)[0].closed);
    }

    #[test]
    fn closure_tolerance_is_screen_space() {
        let (w, h) = SURFACE;
        // A huge ring on paper (320 screen px radius at 4x zoom = 1280 world
        // units): the 10 px *screen* start/end gap is only 2.5 world units,
        // and closure is judged in screen px, so it closes.
        let mut b = builder(1.0);
        circle(&mut b, 400.0, 300.0, 320.0, 10.0);
        let stroke = b
            .finish(
                &Viewport {
                    zoom: 4.0,
                    ..Viewport::default()
                },
                w,
                h,
            )
            .unwrap();
        assert!(stroke.path().flatten_subpaths(0.5)[0].closed);
    }

    #[test]
    fn auto_closure_can_be_disabled() {
        let (w, h) = SURFACE;
        let mut b = StrokeBuilder::new(StrokeConfig {
            close_screen_px: 0.0,
            ..StrokeConfig::default()
        });
        circle(&mut b, 400.0, 300.0, 80.0, 0.0);
        let stroke = b.finish(&Viewport::default(), w, h).unwrap();
        assert!(!stroke.path().flatten_subpaths(0.5)[0].closed);
    }
}
