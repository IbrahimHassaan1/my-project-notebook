//! Viewport gestures (E3-T2): pointer, wheel and magnify events drive
//! pan/zoom through a [`ViewportController`].
//!
//! The controller owns the gesture state machine. Every continuous gesture
//! is *anchored*: the world point under the gesture is captured once and the
//! viewport is recomputed from that anchor on every update instead of
//! accumulating incremental deltas. Anchoring is the drift guard — repeated
//! `center += delta` updates at extreme coordinates lose low bits each time,
//! while `center = anchor - offset / zoom` cannot accumulate error
//! (E3-T2.4). Gesture end additionally runs [`Viewport::renormalize`].
//!
//! Routing is the host application's job: it sends events here when they
//! mean "navigate" (hand tool, space-drag, touch navigation) and to the
//! stroke pipeline when they mean "draw" (pen, drawing tool).

use ink_geometry::Vec2;

use crate::viewport::{Viewport, clamp_zoom};

/// Wheel-to-zoom sensitivity: zoom exponent per surface pixel of scroll.
const WHEEL_ZOOM_SENSITIVITY: f64 = 0.01;

/// The device that produced a pointer sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    /// Mouse pointer.
    Mouse,
    /// Trackpad pointer (indirect touch).
    Trackpad,
    /// Direct touch.
    Touch,
    /// Stylus / Apple Pencil.
    Pen,
}

/// A raw pointer sample in surface (logical pixel) space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerSample {
    /// Pointer/touch identifier (stable across move/up).
    pub pointer_id: u64,
    /// Which device produced the sample.
    pub kind: PointerKind,
    /// Position in surface pixels (origin top-left).
    pub screen: Vec2,
    /// Pressure in `0..=1` (`1.0` when the device reports none).
    pub pressure: f64,
    /// Tilt vector in screen space (`ZERO` when unavailable).
    pub tilt: Vec2,
    /// Event timestamp in milliseconds.
    pub timestamp_ms: i64,
}

impl PointerSample {
    /// A sample at full pressure with no tilt.
    #[must_use]
    pub fn new(pointer_id: u64, kind: PointerKind, screen: Vec2, timestamp_ms: i64) -> Self {
        Self {
            pointer_id,
            kind,
            screen,
            pressure: 1.0,
            tilt: Vec2::ZERO,
            timestamp_ms,
        }
    }

    /// Builder-style: set pressure, clamped into `0..=1`.
    #[must_use]
    pub fn with_pressure(mut self, pressure: f64) -> Self {
        self.pressure = if pressure.is_finite() {
            pressure.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self
    }

    /// Builder-style: set the tilt vector (non-finite input falls back to
    /// zero tilt).
    #[must_use]
    pub fn with_tilt(mut self, tilt: Vec2) -> Self {
        self.tilt = if tilt.is_finite() { tilt } else { Vec2::ZERO };
        self
    }
}

/// An input event addressed to the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GestureEvent {
    /// A pointer went down.
    PointerDown(PointerSample),
    /// A pointer moved.
    PointerMove(PointerSample),
    /// A pointer lifted or was cancelled.
    PointerUp(PointerSample),
    /// Wheel or trackpad scroll in surface pixels; positive deltas mean the
    /// content should move down/right. `ctrl` requests zoom-at-cursor
    /// instead of panning (the platform pinch convention); `shift` maps
    /// vertical scrolling to horizontal panning.
    Scroll {
        /// Content movement in surface pixels.
        delta: Vec2,
        /// Cursor position in surface pixels.
        screen: Vec2,
        /// Whether the zoom modifier (Ctrl/Cmd) was held.
        ctrl: bool,
        /// Whether Shift was held.
        shift: bool,
    },
    /// A magnify (pinch) update; `factor > 1.0` zooms in.
    Magnify {
        /// Multiplicative zoom factor for this update.
        factor: f64,
        /// Anchor position in surface pixels.
        screen: Vec2,
    },
}

/// What an event did to the viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewportResponse {
    /// The viewport changed and the surface needs a redraw.
    pub changed: bool,
    /// A continuous pointer gesture is in flight; while `active`, hosts
    /// should coalesce viewport history updates into one entry (E3-T5.2).
    pub active: bool,
    /// This event ended a gesture; a pending coalesced history entry should
    /// be committed now.
    pub settled: bool,
}

/// One step of a continuous gesture.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GestureMode {
    /// One pointer drags the anchored world point.
    Pan { pointer_id: u64 },
    /// Two touches pinch and pan around their centroid.
    Pinch,
}

#[derive(Clone, Debug)]
struct GestureState {
    mode: GestureMode,
    /// World point pinned under the gesture anchor.
    anchor_world: Vec2,
    /// Zoom when the pinch reference was last established.
    start_zoom: f64,
    /// Initial spread between the two touches (pinch reference; 0 when not
    /// yet established).
    start_distance: f64,
    /// Positions of the tracked touches.
    touches: Vec<(u64, Vec2)>,
}

/// Drives a [`Viewport`] from pointer/wheel/magnify events (E3-T2.2).
#[derive(Clone, Debug)]
pub struct ViewportController {
    viewport: Viewport,
    surface_w: f64,
    surface_h: f64,
    state: Option<GestureState>,
}

impl ViewportController {
    /// Creates a controller for a surface size, starting from `viewport`.
    #[must_use]
    pub fn new(viewport: Viewport, surface_w: f64, surface_h: f64) -> Self {
        Self {
            viewport,
            surface_w,
            surface_h,
            state: None,
        }
    }

    /// The current viewport.
    #[must_use]
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Whether a continuous gesture is in flight.
    #[must_use]
    pub fn is_gesture_active(&self) -> bool {
        self.state.is_some()
    }

    /// Updates the surface size (e.g. window resize). The camera is
    /// unaffected: the world center stays centered.
    pub fn set_surface(&mut self, surface_w: f64, surface_h: f64) {
        self.surface_w = surface_w;
        self.surface_h = surface_h;
    }

    /// Replaces the viewport (undo/redo, file load) and cancels any gesture.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.viewport = viewport;
        self.state = None;
    }

    /// Routes one event and returns what it did.
    pub fn handle(&mut self, event: GestureEvent) -> ViewportResponse {
        match event {
            GestureEvent::PointerDown(sample) => self.pointer_down(sample),
            GestureEvent::PointerMove(sample) => self.pointer_move(sample),
            GestureEvent::PointerUp(sample) => self.pointer_up(sample),
            GestureEvent::Scroll {
                delta,
                screen,
                ctrl,
                shift,
            } => self.scroll(delta, screen, ctrl, shift),
            GestureEvent::Magnify { factor, screen } => self.magnify(factor, screen),
        }
    }

    fn half(&self) -> Vec2 {
        Vec2::new(self.surface_w * 0.5, self.surface_h * 0.5)
    }

    fn canvas_point(&self, screen: Vec2) -> Vec2 {
        self.viewport
            .screen_to_canvas(screen, self.surface_w, self.surface_h)
    }

    fn pointer_down(&mut self, sample: PointerSample) -> ViewportResponse {
        if !sample.screen.is_finite() {
            return ViewportResponse::default();
        }
        let world = self.canvas_point(sample.screen);
        let zoom = self.viewport.zoom;
        match &mut self.state {
            None => {
                // First contact: anchor the world point under the pointer.
                self.state = Some(GestureState {
                    mode: GestureMode::Pan {
                        pointer_id: sample.pointer_id,
                    },
                    anchor_world: world,
                    start_zoom: zoom,
                    start_distance: 0.0,
                    touches: vec![(sample.pointer_id, sample.screen)],
                });
                ViewportResponse {
                    changed: false,
                    active: true,
                    settled: false,
                }
            }
            Some(state) => {
                // A second touch promotes the pan into a pinch around the
                // touches' centroid; additional fingers are ignored.
                let already_tracked = state.touches.iter().any(|(id, _)| *id == sample.pointer_id);
                if !already_tracked && state.touches.len() < 2 {
                    state.touches.push((sample.pointer_id, sample.screen));
                    if state.touches.len() == 2 {
                        state.mode = GestureMode::Pinch;
                        state.start_zoom = zoom;
                        state.start_distance = spread(&state.touches);
                        // Direct field access: `self.state` is mutably
                        // borrowed here.
                        let c = centroid(&state.touches);
                        state.anchor_world =
                            self.viewport
                                .screen_to_canvas(c, self.surface_w, self.surface_h);
                    }
                }
                ViewportResponse {
                    changed: false,
                    active: true,
                    settled: false,
                }
            }
        }
    }

    fn pointer_move(&mut self, sample: PointerSample) -> ViewportResponse {
        if !sample.screen.is_finite() {
            return ViewportResponse::default();
        }
        let half = self.half();
        let Some(state) = self.state.as_mut() else {
            return ViewportResponse::default();
        };
        let mode = state.mode;
        match mode {
            GestureMode::Pan { pointer_id } if pointer_id == sample.pointer_id => {
                // Drift guard: recompute from the anchor, never add deltas.
                let center = state.anchor_world - (sample.screen - half) / self.viewport.zoom;
                if center.is_finite() {
                    self.viewport.center = center;
                    return ViewportResponse {
                        changed: true,
                        active: true,
                        settled: false,
                    };
                }
                ViewportResponse::default()
            }
            GestureMode::Pinch => {
                let Some(touch) = state
                    .touches
                    .iter_mut()
                    .find(|(id, _)| *id == sample.pointer_id)
                else {
                    return ViewportResponse::default();
                };
                let moved = touch.1 != sample.screen;
                touch.1 = sample.screen;
                if !moved || state.touches.len() < 2 {
                    return ViewportResponse::default();
                }
                let spread_now = spread(&state.touches);
                let scale = if state.start_distance > 0.0 {
                    spread_now / state.start_distance
                } else {
                    1.0
                };
                let zoom = clamp_zoom(state.start_zoom * scale);
                let anchor_now = centroid(&state.touches);
                let center = state.anchor_world - (anchor_now - half) / zoom;
                if !center.is_finite() {
                    return ViewportResponse::default();
                }
                self.viewport.zoom = zoom;
                self.viewport.center = center;
                ViewportResponse {
                    changed: true,
                    active: true,
                    settled: false,
                }
            }
            GestureMode::Pan { .. } => ViewportResponse::default(),
        }
    }

    fn pointer_up(&mut self, sample: PointerSample) -> ViewportResponse {
        let zoom = self.viewport.zoom;
        let half = self.half();
        let center = self.viewport.center;
        let Some(state) = self.state.as_mut() else {
            return ViewportResponse::default();
        };
        state.touches.retain(|(id, _)| *id != sample.pointer_id);
        let ended = match state.mode {
            GestureMode::Pinch => {
                if state.touches.len() == 1 {
                    // One tracked finger remains: fall back to panning
                    // under it. A lift of an untracked extra finger keeps
                    // both touches, so the pinch never ends here directly:
                    // the downgraded pan ends when its finger lifts.
                    let (id, pos) = state.touches[0];
                    state.mode = GestureMode::Pan { pointer_id: id };
                    state.anchor_world = center + (pos - half) / zoom;
                }
                false
            }
            GestureMode::Pan { pointer_id } => pointer_id == sample.pointer_id,
        };
        if ended {
            self.state = None;
            // Drift guard: absorb accumulated float dust when the gesture
            // settles (sub-pixel snap; see `Viewport::renormalize`).
            self.viewport.renormalize();
            ViewportResponse {
                changed: true,
                active: false,
                settled: true,
            }
        } else {
            ViewportResponse {
                changed: false,
                active: true,
                settled: false,
            }
        }
    }

    fn scroll(&mut self, delta: Vec2, screen: Vec2, ctrl: bool, shift: bool) -> ViewportResponse {
        if !delta.is_finite() || !screen.is_finite() {
            return ViewportResponse::default();
        }
        if ctrl {
            let factor = (-delta.y * WHEEL_ZOOM_SENSITIVITY).exp();
            let before = self.viewport;
            self.viewport
                .zoom_by_at(factor, screen, self.surface_w, self.surface_h);
            ViewportResponse {
                changed: self.viewport != before,
                active: false,
                settled: false,
            }
        } else {
            let d = if shift && delta.x == 0.0 {
                Vec2::new(delta.y, 0.0)
            } else {
                delta
            };
            self.viewport.pan_by_screen_delta(d.x, d.y);
            ViewportResponse {
                changed: d != Vec2::ZERO,
                active: false,
                settled: false,
            }
        }
    }

    fn magnify(&mut self, factor: f64, screen: Vec2) -> ViewportResponse {
        if !factor.is_finite() || factor <= 0.0 || !screen.is_finite() {
            return ViewportResponse::default();
        }
        let before = self.viewport;
        self.viewport
            .zoom_by_at(factor, screen, self.surface_w, self.surface_h);
        ViewportResponse {
            changed: self.viewport != before,
            active: true,
            settled: false,
        }
    }
}

fn centroid(touches: &[(u64, Vec2)]) -> Vec2 {
    let mut sum = Vec2::ZERO;
    for (_, p) in touches {
        sum = sum + *p;
    }
    sum / touches.len() as f64
}

fn spread(touches: &[(u64, Vec2)]) -> f64 {
    match touches {
        [a, b] => a.1.distance(b.1),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::{GestureEvent, PointerKind, PointerSample, ViewportController};
    use crate::viewport::Viewport;
    use ink_geometry::Vec2;

    const W: f64 = 800.0;
    const H: f64 = 600.0;

    fn sample(id: u64, kind: PointerKind, x: f64, y: f64) -> PointerSample {
        PointerSample::new(id, kind, Vec2::new(x, y), 0)
    }

    #[test]
    fn mouse_drag_pans_exactly_at_extreme_coordinates() {
        let vp = Viewport::new(Vec2::new(1e9, -1e9), 2.0);
        let mut c = ViewportController::new(vp, W, H);
        let down = c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Mouse,
            100.0,
            100.0,
        )));
        assert!(down.active && !down.changed);
        let moved = c.handle(GestureEvent::PointerMove(sample(
            1,
            PointerKind::Mouse,
            150.0,
            60.0,
        )));
        assert!(moved.changed && moved.active);
        // Screen delta (+50, -40) at zoom 2 -> center (-25, +20).
        assert_eq!(c.viewport().center, Vec2::new(1e9 - 25.0, -1e9 + 20.0));
        let up = c.handle(GestureEvent::PointerUp(sample(
            1,
            PointerKind::Mouse,
            150.0,
            60.0,
        )));
        assert!(up.settled && !up.active);
        assert!(!c.is_gesture_active());
    }

    #[test]
    fn pan_is_anchored_and_reversible_within_a_gesture() {
        let vp = Viewport::new(Vec2::new(500.0, -250.0), 1.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Touch,
            100.0,
            100.0,
        )));
        c.handle(GestureEvent::PointerMove(sample(
            1,
            PointerKind::Touch,
            300.0,
            400.0,
        )));
        // Moving back to the exact start point restores the exact center.
        c.handle(GestureEvent::PointerMove(sample(
            1,
            PointerKind::Touch,
            100.0,
            100.0,
        )));
        assert_eq!(c.viewport().center, Vec2::new(500.0, -250.0));
        c.handle(GestureEvent::PointerUp(sample(
            1,
            PointerKind::Touch,
            100.0,
            100.0,
        )));
    }

    #[test]
    fn second_touch_promotes_pan_to_pinch() {
        let vp = Viewport::new(Vec2::ZERO, 1.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Touch,
            300.0,
            300.0,
        )));
        // The second touch re-anchors on the centroid (400, 300) -> world
        // (0, 0), and starts a 200 px reference spread.
        c.handle(GestureEvent::PointerDown(sample(
            2,
            PointerKind::Touch,
            500.0,
            300.0,
        )));
        let r = c.handle(GestureEvent::PointerMove(sample(
            2,
            PointerKind::Touch,
            600.0,
            300.0,
        )));
        assert!(r.changed && r.active);
        // Spread 300 / 200 = 1.5x zoom; centroid (450, 300) pulls the
        // anchored world point (0, 0) left by 50 px / 1.5.
        assert!((c.viewport().zoom - 1.5).abs() < 1e-12);
        let expected = Vec2::new(-50.0 / 1.5, 0.0);
        assert!((c.viewport().center - expected).length() < 1e-9);
        // Lifting one finger falls back to panning with the survivor.
        let r = c.handle(GestureEvent::PointerUp(sample(
            2,
            PointerKind::Touch,
            600.0,
            300.0,
        )));
        assert!(r.active && !r.settled);
        let pinned_before = c.viewport().screen_to_canvas(Vec2::new(300.0, 300.0), W, H);
        let r = c.handle(GestureEvent::PointerMove(sample(
            1,
            PointerKind::Touch,
            320.0,
            300.0,
        )));
        assert!(r.changed);
        // The world point under the remaining finger must stay pinned.
        let pinned_after = c.viewport().screen_to_canvas(Vec2::new(320.0, 300.0), W, H);
        assert!(
            (pinned_after - pinned_before).length() < 1e-9,
            "{pinned_after:?} vs {pinned_before:?}"
        );
        let r = c.handle(GestureEvent::PointerUp(sample(
            1,
            PointerKind::Touch,
            320.0,
            300.0,
        )));
        assert!(r.settled);
    }

    #[test]
    fn pinch_respects_zoom_limits() {
        let vp = Viewport::new(Vec2::ZERO, 600.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Touch,
            300.0,
            300.0,
        )));
        c.handle(GestureEvent::PointerDown(sample(
            2,
            PointerKind::Touch,
            500.0,
            300.0,
        )));
        // 4x spread would be 2400; the upper bound clamps it to 640.
        c.handle(GestureEvent::PointerMove(sample(
            2,
            PointerKind::Touch,
            700.0,
            300.0,
        )));
        assert!((c.viewport().zoom - 640.0).abs() < 1e-12);
    }

    #[test]
    fn extra_fingers_are_ignored() {
        let vp = Viewport::new(Vec2::ZERO, 1.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Touch,
            300.0,
            300.0,
        )));
        c.handle(GestureEvent::PointerDown(sample(
            2,
            PointerKind::Touch,
            500.0,
            300.0,
        )));
        c.handle(GestureEvent::PointerDown(sample(
            3,
            PointerKind::Touch,
            100.0,
            100.0,
        )));
        let before = c.viewport();
        let r = c.handle(GestureEvent::PointerMove(sample(
            3,
            PointerKind::Touch,
            700.0,
            500.0,
        )));
        assert!(!r.changed);
        assert_eq!(c.viewport(), before);
        // Lifting the third finger does not end the pinch.
        let r = c.handle(GestureEvent::PointerUp(sample(
            3,
            PointerKind::Touch,
            700.0,
            500.0,
        )));
        assert!(r.active && !r.settled);
    }

    #[test]
    fn wheel_scroll_pans_and_shift_maps_to_horizontal() {
        let vp = Viewport::new(Vec2::ZERO, 2.0);
        let mut c = ViewportController::new(vp, W, H);
        let r = c.handle(GestureEvent::Scroll {
            delta: Vec2::new(30.0, -10.0),
            screen: Vec2::new(100.0, 100.0),
            ctrl: false,
            shift: false,
        });
        assert!(r.changed);
        assert_eq!(c.viewport().center, Vec2::new(-15.0, 5.0));
        let r = c.handle(GestureEvent::Scroll {
            delta: Vec2::new(0.0, 20.0),
            screen: Vec2::new(100.0, 100.0),
            ctrl: false,
            shift: true,
        });
        assert!(r.changed);
        assert_eq!(c.viewport().center, Vec2::new(-25.0, 5.0));
    }

    #[test]
    fn ctrl_wheel_zoom_keeps_the_cursor_anchored() {
        let vp = Viewport::new(Vec2::new(10.0, 20.0), 1.0);
        let mut c = ViewportController::new(vp, W, H);
        let cursor = Vec2::new(650.0, 120.0);
        let before = c.viewport().screen_to_canvas(cursor, W, H);
        let r = c.handle(GestureEvent::Scroll {
            delta: Vec2::new(0.0, -120.0), // scroll up = zoom in
            screen: cursor,
            ctrl: true,
            shift: false,
        });
        assert!(r.changed);
        assert!(c.viewport().zoom > 1.0);
        let after = c.viewport().screen_to_canvas(cursor, W, H);
        assert!((after - before).length() < 1e-9, "{after:?} vs {before:?}");
    }

    #[test]
    fn magnify_applies_incremental_factors() {
        let vp = Viewport::new(Vec2::ZERO, 1.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::Magnify {
            factor: 2.0,
            screen: Vec2::new(400.0, 300.0),
        });
        c.handle(GestureEvent::Magnify {
            factor: 1.5,
            screen: Vec2::new(400.0, 300.0),
        });
        assert!((c.viewport().zoom - 3.0).abs() < 1e-12);
        // Invalid factors are ignored.
        let r = c.handle(GestureEvent::Magnify {
            factor: -1.0,
            screen: Vec2::new(400.0, 300.0),
        });
        assert!(!r.changed);
        assert!((c.viewport().zoom - 3.0).abs() < 1e-12);
    }

    #[test]
    fn settled_gesture_leaves_the_viewport_renormalized() {
        let vp = Viewport::new(Vec2::new(1e9, -123.456), 1.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Mouse,
            100.0,
            100.0,
        )));
        for step in 1..=50 {
            c.handle(GestureEvent::PointerMove(sample(
                1,
                PointerKind::Mouse,
                100.0 + f64::from(step) * 1.7,
                100.0 - f64::from(step) * 0.9,
            )));
        }
        c.handle(GestureEvent::PointerUp(sample(
            1,
            PointerKind::Mouse,
            185.0,
            55.0,
        )));
        // After settling, a renormalize call must be a no-op (fixed point).
        let mut probe = c.viewport();
        probe.renormalize();
        assert_eq!(probe.center, c.viewport().center);
        // And the transform must round-trip to well under a pixel.
        assert!(c.viewport().reversible_error(W, H) < 1e-3);
    }

    #[test]
    fn set_viewport_cancels_gestures() {
        let vp = Viewport::new(Vec2::ZERO, 1.0);
        let mut c = ViewportController::new(vp, W, H);
        c.handle(GestureEvent::PointerDown(sample(
            1,
            PointerKind::Mouse,
            100.0,
            100.0,
        )));
        assert!(c.is_gesture_active());
        c.set_viewport(Viewport::new(Vec2::new(5.0, 5.0), 2.0));
        assert!(!c.is_gesture_active());
        let r = c.handle(GestureEvent::PointerMove(sample(
            1,
            PointerKind::Mouse,
            200.0,
            100.0,
        )));
        assert!(!r.changed);
    }
}
