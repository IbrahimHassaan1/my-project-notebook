//! Tablet/web demo session over the real engine (driven by `apps/web`).
//!
//! One [`Demo`] owns a [`Page`], a [`History`], the frame planner and the
//! flat buffers the shell reads: a triangle soup in surface pixels with
//! straight RGBA vertex colors (ready for WebGL) and a screen-space stroke
//! sample staging buffer. Everything the shell does with the canvas — draw,
//! pan, zoom, undo, export — goes through the engine crates untouched.
//!
//! The C-ABI entry points (`ink_demo_*`) are intentionally dumb: scalars in,
//! flat buffers out, no pointers passed in from JavaScript. Hosts embed the
//! module, provide `ink_host_entropy_fill` (see the crate docs) and call
//! [`ink_demo_init`] once before anything else.

use std::cell::RefCell;

use ink_core::{
    Fill, FillRule, Gradient, GradientStop, LineCap, LineJoin, NotebookId, Page, Paint,
    Stroke as StyleStroke, Style, TextAlign, TextSpec, VectorObject, Viewport,
};
use ink_geometry::{Affine, PathOp, Rect, Rgba8, Vec2};
use ink_rendering::{FrameRenderer, SurfaceSize};
use ink_state::{Change, History, HistoryLimits, Transaction};
use ink_storage::encode_page;
use ink_tools::{
    StrokeBuilder, StrokeConfig, StrokeSample, boolean_objects, ellipse_path,
    mesh_from_rect_colored, rect_path, text_object,
};

/// Maximum stroke samples accepted by one [`Demo::submit_stroke`] call.
pub const MAX_STROKE_SAMPLES: usize = 4096;

/// Floats per staged sample: `x`, `y` (surface pixels), `pressure`.
const FLOATS_PER_SAMPLE: usize = 3;

/// Ink color for pointer-drawn strokes and dots.
fn stroke_ink() -> Rgba8 {
    Rgba8::new(30, 32, 48, 255)
}

/// One demo session: document, history, camera and the shell-facing buffers.
pub struct Demo {
    page: Page,
    history: History,
    renderer: FrameRenderer,
    surface: SurfaceSize,
    /// Packed frame: `[vertex_count][triangle_count]`, then six `f32` per
    /// vertex (`x, y, r, g, b, a`). A `Vec<u32>` so the buffer is 4-aligned
    /// for `Float32Array` views on the JavaScript side.
    frame: Vec<u32>,
    /// Stroke sample staging: `x, y, pressure` (`f64`) per sample.
    samples: Vec<f64>,
    /// Packed export: `[byte_len u32][encoded page]`, refreshed per call.
    export: Vec<u8>,
}

impl Demo {
    /// Creates a session with the showcase document on a `width`×`height`
    /// surface (pixels).
    #[must_use]
    pub fn new(width: f64, height: f64) -> Self {
        let mut demo = Self {
            page: showcase_page(),
            history: History::new(HistoryLimits::default()),
            renderer: FrameRenderer::default(),
            surface: SurfaceSize::new(width.max(1.0), height.max(1.0)),
            frame: Vec::new(),
            samples: vec![0.0; MAX_STROKE_SAMPLES * FLOATS_PER_SAMPLE],
            export: Vec::new(),
        };
        demo.rebuild_frame();
        demo
    }

    /// Resizes the render surface (orientation changes, window resizes).
    pub fn resize(&mut self, width: f64, height: f64) {
        self.surface = SurfaceSize::new(width.max(1.0), height.max(1.0));
        self.rebuild_frame();
    }

    /// Pointer to the packed frame buffer. Stays valid until the next call
    /// that rebuilds the frame.
    #[must_use]
    pub fn frame_ptr(&self) -> usize {
        self.frame.as_ptr() as usize
    }

    /// Pointer to the stroke sample staging buffer; write `x, y, pressure`
    /// `f64` triplets, then call [`Demo::submit_stroke`].
    #[must_use]
    pub fn samples_ptr(&self) -> usize {
        self.samples.as_ptr() as usize
    }

    /// Runs `count` staged samples through the input pipeline
    /// (`begin`/`extend`/`finish`), inserts the result as one undoable
    /// transaction and rebuilds the frame. Returns `false` when nothing was
    /// captured or the stroke resolved to no geometry.
    pub fn submit_stroke(&mut self, count: usize) -> bool {
        let count = count.min(MAX_STROKE_SAMPLES);
        if count == 0 {
            return false;
        }
        let mut builder = StrokeBuilder::new(StrokeConfig::default());
        let (x, y, pressure) = self.sample(0);
        builder.begin(0, StrokeSample::new(Vec2::new(x, y), pressure));
        for index in 1..count {
            let (x, y, pressure) = self.sample(index);
            builder.extend(0, StrokeSample::new(Vec2::new(x, y), pressure));
        }
        let surface = self.surface;
        let Some(stroke) = builder.finish(&self.page.viewport, surface.width, surface.height)
        else {
            return false;
        };
        let z = self.next_z();
        let (label, object) = if stroke.is_dot() {
            let (x, y, _) = self.sample(0);
            let world =
                self.page
                    .viewport
                    .screen_to_canvas(Vec2::new(x, y), surface.width, surface.height);
            let mut dot =
                VectorObject::new_path(ellipse_path(world, 2.5, 2.5)).with_name("Tap dot");
            dot.style = Style::filled(stroke_ink());
            dot.z_index = z;
            ("Tap dot", dot)
        } else {
            let style = Style {
                strokes: vec![StyleStroke {
                    paint: Paint::Solid(stroke_ink()),
                    width: 3.0,
                    cap: LineCap::Round,
                    join: LineJoin::Round,
                    miter_limit: 4.0,
                    dash: Vec::new(),
                }],
                ..Style::empty()
            };
            let mut path = VectorObject::new_path(stroke.path().clone())
                .with_name("Ink stroke")
                .with_style(style);
            path.z_index = z;
            ("Draw stroke", path)
        };
        let transaction = Transaction::of(label, vec![Change::InsertObject { object }]);
        if self.history.record(&mut self.page, transaction).is_err() {
            return false;
        }
        self.rebuild_frame();
        true
    }

    /// Pans the camera by a screen-space delta (one frame of a gesture).
    /// Coalesces into the gesture's single undo step.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let mut to = self.page.viewport;
        to.pan_by_screen_delta(dx, dy);
        to.renormalize();
        self.apply_viewport(to);
    }

    /// Zooms by `factor` keeping the world point under the screen anchor
    /// fixed. Coalesces into the gesture's single undo step.
    pub fn zoom_at(&mut self, factor: f64, anchor_x: f64, anchor_y: f64) {
        let mut to = self.page.viewport;
        to.zoom_by_at(
            factor,
            Vec2::new(anchor_x, anchor_y),
            self.surface.width,
            self.surface.height,
        );
        to.renormalize();
        self.apply_viewport(to);
    }

    /// Resets the camera to the default view as its own undo step.
    pub fn reset_view(&mut self) {
        self.history.seal_continuous();
        self.apply_viewport(Viewport::DEFAULT);
        self.history.seal_continuous();
    }

    /// Ends the current continuous run (finger lifted off the pinch); the
    /// next gesture starts a fresh undo step.
    pub fn gesture_end(&mut self) {
        self.history.seal_continuous();
    }

    /// Undoes the most recent transaction; `true` when something changed.
    pub fn undo(&mut self) -> bool {
        match self.history.undo(&mut self.page) {
            Ok(Some(_)) => {
                self.rebuild_frame();
                true
            }
            _ => false,
        }
    }

    /// Redoes the most recently undone transaction.
    pub fn redo(&mut self) -> bool {
        match self.history.redo(&mut self.page) {
            Ok(Some(_)) => {
                self.rebuild_frame();
                true
            }
            _ => false,
        }
    }

    /// Whether anything is undoable.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether anything is redoable.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Number of objects in the document.
    #[must_use]
    pub fn object_count(&self) -> u32 {
        u32::try_from(self.page.scene.objects().len()).unwrap_or(u32::MAX)
    }

    /// Current zoom (pixels per world unit).
    #[must_use]
    pub fn zoom_level(&self) -> f64 {
        self.page.viewport.zoom
    }

    /// Encodes the page as one `.inkp` file into the export buffer and
    /// returns its pointer: `[byte_len u32][bytes…]`. `0` on failure.
    #[must_use]
    pub fn export(&mut self) -> usize {
        let Ok(bytes) = encode_page(&self.page) else {
            return 0;
        };
        let Ok(len) = u32::try_from(bytes.len()) else {
            return 0;
        };
        self.export.clear();
        self.export.extend_from_slice(&len.to_le_bytes());
        self.export.extend_from_slice(&bytes);
        self.export.as_ptr() as usize
    }

    fn apply_viewport(&mut self, to: Viewport) {
        if self.page.viewport == to {
            return;
        }
        if self
            .history
            .record_continuous_viewport(&mut self.page, to)
            .is_ok()
        {
            self.rebuild_frame();
        }
    }

    fn next_z(&self) -> i64 {
        self.page
            .scene
            .objects()
            .iter()
            .map(|object| object.z_index)
            .max()
            .unwrap_or(-1)
            .saturating_add(1)
    }

    fn sample(&self, index: usize) -> (f64, f64, f64) {
        let base = index * FLOATS_PER_SAMPLE;
        (
            self.samples[base],
            self.samples[base + 1],
            self.samples[base + 2],
        )
    }

    /// Flattens the render plan into the packed frame buffer: header plus a
    /// triangle soup (`drawArrays(TRIANGLES)`, no index buffer needed).
    fn rebuild_frame(&mut self) {
        let plan = self.renderer.plan(&self.page, self.surface);
        self.frame.clear();
        self.frame.extend_from_slice(&[0, 0]);
        let mut triangles: u32 = 0;
        for batch in &plan.batches {
            let mesh = &batch.mesh;
            for tri in mesh.indices.chunks_exact(3) {
                if tri
                    .iter()
                    .any(|&index| mesh.vertices.get(index as usize).is_none())
                {
                    continue;
                }
                for &index in tri {
                    let vertex = &mesh.vertices[index as usize];
                    for value in vertex.pos.iter().chain(vertex.color.iter()) {
                        self.frame.push(value.to_bits());
                    }
                }
                triangles += 1;
            }
        }
        let vertices = u32::try_from((self.frame.len() - 2) / 6).unwrap_or(u32::MAX);
        self.frame[0] = vertices;
        self.frame[1] = triangles;
    }
}

/// Builds the demo document: a small showcase of the E4 toolset (gradient
/// fill, boolean union, dashed stroke, gradient mesh, typography) so the
/// tablet shows real engine output before the first stroke.
fn showcase_page() -> Page {
    let mut page = Page::new(NotebookId::new(), "Inkfinity tablet demo");

    // Gradient rectangle + ellipse merged with a boolean union (E4-T4);
    // the union keeps the rectangle's id, style and paint order.
    let blob_style = Style {
        fills: vec![Fill {
            paint: Paint::LinearGradient(Gradient {
                stops: vec![
                    GradientStop::new(0.0, Rgba8::new(52, 168, 220, 255)),
                    GradientStop::new(1.0, Rgba8::new(104, 78, 230, 255)),
                ],
                start: Vec2::new(-165.0, -230.0),
                end: Vec2::new(-15.0, -125.0),
            }),
            opacity: 1.0,
            fill_rule: FillRule::NonZero,
        }],
        ..Style::empty()
    };
    let rectangle = VectorObject::new_path(rect_path(&Rect::new(-165.0, -230.0, 150.0, 105.0)))
        .with_style(blob_style)
        .with_name("Union blob");
    let circle = VectorObject::new_path(ellipse_path(Vec2::new(-60.0, -175.0), 62.0, 48.0));
    if let Some(mut merged) = boolean_objects(PathOp::Union, &rectangle, &circle, 0.1) {
        merged.z_index = 0;
        page.scene.insert(merged);
    } else {
        page.scene.insert(rectangle);
        page.scene.insert(circle);
    }

    // Warm solid ellipse.
    let mut warm = VectorObject::new_path(ellipse_path(Vec2::new(80.0, -150.0), 55.0, 42.0))
        .with_style(Style::filled(Rgba8::new(245, 166, 66, 255)))
        .with_name("Warm ellipse");
    warm.z_index = 1;
    page.scene.insert(warm);

    // Dashed stroke (E4-T5 dash pipeline).
    let mut dashed = VectorObject::new_path(ellipse_path(Vec2::new(-60.0, 60.0), 80.0, 66.0))
        .with_style(Style {
            strokes: vec![StyleStroke {
                paint: Paint::Solid(stroke_ink()),
                width: 3.0,
                cap: LineCap::Round,
                join: LineJoin::Round,
                miter_limit: 4.0,
                dash: vec![10.0, 6.0],
            }],
            ..Style::empty()
        })
        .with_name("Dashed pen path");
    dashed.z_index = 2;
    page.scene.insert(dashed);

    // Gradient mesh (E4-T6): a three-color 2×2 grid inside a rectangle.
    let mesh_rect = Rect::new(30.0, 10.0, 120.0, 96.0);
    let mesh = mesh_from_rect_colored(&mesh_rect, 2, 2, |u, v| {
        let weight = u + v;
        if weight < 0.6 {
            Rgba8::new(64, 190, 170, 255)
        } else if weight < 1.1 {
            Rgba8::new(120, 92, 224, 255)
        } else {
            Rgba8::new(238, 108, 150, 255)
        }
    });
    let mut mesh_object = VectorObject::new_path(rect_path(&mesh_rect))
        .with_style(Style {
            fills: vec![Fill {
                paint: Paint::Mesh(mesh),
                opacity: 1.0,
                fill_rule: FillRule::NonZero,
            }],
            ..Style::empty()
        })
        .with_name("Gradient mesh");
    mesh_object.z_index = 3;
    page.scene.insert(mesh_object);

    // Typography (E4-T7): a laid-out text object.
    let mut title = text_object(TextSpec::new("Inkfinity", 30.0).with_align(TextAlign::Center))
        .with_transform(Affine::translation(0.0, 250.0))
        .with_name("Title");
    title.style = Style::filled(Rgba8::new(30, 32, 48, 255));
    title.z_index = 4;
    page.scene.insert(title);

    page
}

// The session driven by the `ink_demo_*` C-ABI (one per thread; the web
// shell instantiates one module instance).
thread_local! {
    static SESSION: RefCell<Option<Demo>> = const { RefCell::new(None) };
}

/// Runs `f` against the session, or returns `fallback` when
/// [`ink_demo_init`] has not run yet.
fn with_demo<R>(fallback: R, f: impl FnOnce(&mut Demo) -> R) -> R {
    SESSION.with(|cell| match cell.borrow_mut().as_mut() {
        Some(demo) => f(demo),
        None => fallback,
    })
}

/// C-ABI entry points for the web shell.
///
/// `#[unsafe(no_mangle)]` is an unsafe attribute in Rust 2024 even though
/// none of these functions performs an unsafe operation, so the module
/// carries its own allow next to the crate's audited entropy exception.
#[allow(unsafe_code)]
pub mod ffi {
    use super::{Demo, MAX_STROKE_SAMPLES, SESSION, with_demo};

    /// Creates (or resets) the demo session for a `surface_w`×`surface_h`
    /// pixel surface. Call once before anything else. Returns `1`.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_init(surface_w: f64, surface_h: f64) -> u32 {
        SESSION.with(|cell| {
            *cell.borrow_mut() = Some(Demo::new(surface_w, surface_h));
        });
        1
    }

    /// Resizes the render surface in pixels.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_resize(surface_w: f64, surface_h: f64) {
        with_demo((), |demo| demo.resize(surface_w, surface_h));
    }

    /// Pointer to the packed frame buffer (header + triangle soup; see the
    /// module docs). `0` when the session is missing.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_frame() -> usize {
        with_demo(0, |demo| demo.frame_ptr())
    }

    /// Pointer to the stroke sample staging buffer (`x, y, pressure` `f64`
    /// triplets; capacity [`ink_demo_samples_capacity`]).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_samples_ptr() -> usize {
        with_demo(0, |demo| demo.samples_ptr())
    }

    /// Sample capacity of the staging buffer.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_samples_capacity() -> u32 {
        u32::try_from(MAX_STROKE_SAMPLES).unwrap_or(u32::MAX)
    }

    /// Submits `count` staged samples as one stroke. Returns `1` when a new
    /// object was created.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_stroke_submit(count: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.submit_stroke(count as usize)))
    }

    /// Pans the camera by a screen-space delta.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_pan(dx: f64, dy: f64) {
        with_demo((), |demo| demo.pan(dx, dy));
    }

    /// Zooms keeping the world point under the screen anchor fixed.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_zoom(factor: f64, anchor_x: f64, anchor_y: f64) {
        with_demo((), |demo| demo.zoom_at(factor, anchor_x, anchor_y));
    }

    /// Ends the current continuous run (gesture end).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_gesture_end() {
        with_demo((), |demo| demo.gesture_end());
    }

    /// Resets the camera to the default view as its own undo step.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_reset_view() {
        with_demo((), |demo| demo.reset_view());
    }

    /// Undoes the most recent transaction. Returns `1` when something changed.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_undo() -> u32 {
        with_demo(0, |demo| u32::from(demo.undo()))
    }

    /// Redoes the most recently undone transaction. Returns `1` on change.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_redo() -> u32 {
        with_demo(0, |demo| u32::from(demo.redo()))
    }

    /// `1` when anything is undoable.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_can_undo() -> u32 {
        with_demo(0, |demo| u32::from(demo.can_undo()))
    }

    /// `1` when anything is redoable.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_can_redo() -> u32 {
        with_demo(0, |demo| u32::from(demo.can_redo()))
    }

    /// Number of objects in the document.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_object_count() -> u32 {
        with_demo(0, |demo| demo.object_count())
    }

    /// Current zoom (pixels per world unit).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_zoom_level() -> f64 {
        with_demo(1.0, |demo| demo.zoom_level())
    }

    /// Encodes the page as an `.inkp` file into the export buffer and returns
    /// its pointer: `[byte_len u32][bytes…]`. `0` on failure.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_export_ptr() -> usize {
        with_demo(0, |demo| demo.export())
    }
}

pub use ffi::*;

#[cfg(test)]
mod tests {
    use super::*;
    use ink_storage::decode_page;

    #[test]
    fn showcase_renders_and_export_round_trips() {
        let mut demo = Demo::new(800.0, 600.0);
        assert!(demo.object_count() >= 4, "showcase objects");
        assert!(demo.frame.len() > 2, "frame carries vertices");
        assert!(demo.frame[1] > 0, "frame carries triangles");
        let pointer = demo.export();
        assert_ne!(pointer, 0);
        let len = u32::from_le_bytes(demo.export[0..4].try_into().expect("header")) as usize;
        let bytes = demo.export[4..4 + len].to_vec();
        let decoded = decode_page(&bytes).expect("decode exported page");
        assert_eq!(decoded, demo.page);
        assert_eq!(encode_page(&decoded).expect("re-encode"), bytes);
    }

    #[test]
    fn submitted_stroke_is_one_undoable_transaction() {
        let mut demo = Demo::new(800.0, 600.0);
        let baseline = demo.object_count();
        for index in 0..24 {
            let t = index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * t;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 420.0 + (t * 0.5).sin() * 40.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        assert_eq!(demo.object_count(), baseline + 1);
        assert_eq!(demo.history.undo_len(), 1);
        assert!(demo.undo());
        assert_eq!(demo.object_count(), baseline);
        assert!(demo.redo());
        assert_eq!(demo.object_count(), baseline + 1);
    }

    #[test]
    fn a_tap_becomes_a_dot_and_empty_submissions_are_rejected() {
        let mut demo = Demo::new(800.0, 600.0);
        let baseline = demo.object_count();
        demo.samples[0] = 400.0;
        demo.samples[1] = 300.0;
        demo.samples[2] = 0.7;
        assert!(demo.submit_stroke(1));
        assert_eq!(demo.object_count(), baseline + 1);
        assert_eq!(demo.history.undo_label(), Some("Tap dot"));
        assert!(!demo.submit_stroke(0), "empty submissions are rejected");
    }

    #[test]
    fn a_gesture_coalesces_into_a_single_undo_step() {
        let mut demo = Demo::new(800.0, 600.0);
        demo.pan(18.0, -12.0);
        demo.pan(18.0, -12.0);
        demo.zoom_at(1.25, 400.0, 300.0);
        assert_eq!(demo.history.undo_len(), 1, "one gesture, one step");
        demo.gesture_end();
        demo.pan(4.0, 4.0);
        assert_eq!(demo.history.undo_len(), 2);
        assert!((demo.zoom_level() - 1.25).abs() < 1e-12);
        demo.reset_view();
        assert_eq!(demo.page.viewport, Viewport::DEFAULT);
    }

    #[test]
    fn c_abi_surface_is_usable() {
        assert_eq!(ink_demo_init(800.0, 600.0), 1);
        let frame = ink_demo_frame();
        assert_ne!(frame, 0);
        assert_eq!(frame % 4, 0, "4-aligned for Float32Array views");
        let samples = ink_demo_samples_ptr();
        assert_ne!(samples, 0);
        assert_eq!(samples % 8, 0, "8-aligned for Float64Array views");
        assert!(ink_demo_samples_capacity() >= 64);
        assert_eq!(ink_demo_can_undo(), 0);
        ink_demo_pan(10.0, 5.0);
        assert_eq!(ink_demo_can_undo(), 1);
        ink_demo_gesture_end();
        assert_eq!(ink_demo_undo(), 1);
        assert_eq!(ink_demo_can_redo(), 1);
        assert_eq!(ink_demo_redo(), 1);
        assert!(ink_demo_object_count() >= 4);
        assert_ne!(ink_demo_export_ptr(), 0);
        assert!((ink_demo_zoom_level() - 1.0).abs() < 1e-12);
    }
}
