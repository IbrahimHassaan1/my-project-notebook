//! Tablet/web demo session over the real engine (driven by `apps/web`).
//!
//! One [`Demo`] owns a stack of [`Page`]s (each with its own [`History`]),
//! the frame planner and the flat buffers the shell reads: a triangle soup
//! in surface pixels with straight RGBA vertex colors (ready for WebGL), a
//! screen-space stroke sample staging buffer, and a thumbnail buffer for
//! the page manager. Everything the shell does with the canvas — draw, pan,
//! zoom, undo, export, page management — goes through the engine crates
//! untouched.
//!
//! The C-ABI entry points (`ink_demo_*`) are intentionally dumb: scalars in,
//! flat buffers out, no pointers passed in from JavaScript. Hosts embed the
//! module, provide `ink_host_entropy_fill` (see the crate docs) and call
//! [`ink_demo_init`] (showcase) or [`ink_demo_init_blank`] once before
//! anything else.

use std::cell::RefCell;

use ink_core::{
    Fill, FillRule, Gradient, GradientStop, LineCap, LineJoin, NotebookId, Page, Paint, Scene,
    Stroke as StyleStroke, Style, TextAlign, TextSpec, VectorObject, Viewport, fit_bounds,
};
use ink_export::page_to_pdf;
use ink_geometry::{Affine, PathOp, Rect, Rgba8, Vec2};
use ink_rendering::{FrameRenderer, RenderPlan, SurfaceSize};
use ink_state::{Change, History, HistoryLimits, Transaction};
use ink_storage::{FormatError, decode_page, encode_page};
use ink_tools::{
    EraseEdit, StrokeBuilder, StrokeConfig, StrokeSample, boolean_objects, ellipse_path,
    erase_object, fill_target, mesh_from_rect_colored, rect_path, text_object,
};

/// Maximum stroke samples accepted by one [`Demo::submit_stroke`] call.
pub const MAX_STROKE_SAMPLES: usize = 4096;

/// Floats per staged sample: `x`, `y` (surface pixels), `pressure`.
const FLOATS_PER_SAMPLE: usize = 3;

/// Pen width (world units) used until the shell calls [`Demo::set_pen`].
const DEFAULT_PEN_WIDTH: f64 = 2.5;

/// Eraser radius in surface pixels used until the shell calls
/// [`Demo::set_eraser`]. The world radius is this divided by the zoom, so the
/// eraser keeps a constant on-screen size at every zoom level.
const DEFAULT_ERASER_PX: f64 = 18.0;

/// Stroke smoothing window the shell gets until it calls
/// [`Demo::set_pen_style`] (matches [`StrokeConfig::default`]).
const DEFAULT_PEN_SMOOTH: usize = 5;

/// Catmull-Rom tension the shell gets until it calls
/// [`Demo::set_pen_style`].
const DEFAULT_PEN_TENSION: f64 = 1.0;

/// z-index span owned by one drawing layer. Layer `i` stamps new ink at
/// `i * LAYER_BAND + n`, so pen routing, fill targets, erase sweeps,
/// visibility and the exports all derive an object's layer from its plain
/// z order — no format change, and a `.inkp` written by the layer-aware
/// shell still reads as correct paint order anywhere else.
const LAYER_BAND: i64 = 1_000_000;

/// The layer owning an object z. Clamped: the couple of negative units a
/// below-outline fill can reach (z `0` shapes) still count as layer 0.
fn layer_of_z(z: i64) -> usize {
    usize::try_from(z.div_euclid(LAYER_BAND).max(0)).unwrap_or(usize::MAX)
}

/// Ink color used until the shell calls [`Demo::set_pen`].
fn stroke_ink() -> Rgba8 {
    Rgba8::new(30, 32, 48, 255)
}

/// Clamps a shell-provided channel value into `0..=255`.
fn clamp_u8(value: u32) -> u8 {
    u8::try_from(value.min(255)).unwrap_or(255)
}

/// Linear blend of two colors, alpha included (`t = 0` → `from`,
/// `t = 1` → `to`).
fn mix_color(from: Rgba8, to: Rgba8, t: f64) -> Rgba8 {
    let lane = |a: u8, b: u8| {
        (f64::from(a) + (f64::from(b) - f64::from(a)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Rgba8::new(
        lane(from.r, to.r),
        lane(from.g, to.g),
        lane(from.b, to.b),
        lane(from.a, to.a),
    )
}

/// Pen-character paint for a bucket fill over `bounds` (object space):
/// variant 1 is a diagonal ramp from the ink toward white (brush / pencil
/// sheen), variant 2 a soft radial wash, light at the center and fading to
/// the ink (charcoal feel). Anything else — or degenerate geometry — is a
/// plain solid fill in the pen ink.
fn fill_paint(variant: u32, bounds: Option<Rect>, ink: Rgba8) -> Paint {
    let Some(b) = bounds.filter(|r| r.is_finite() && r.w > 0.0 && r.h > 0.0) else {
        return Paint::Solid(ink);
    };
    match variant {
        1 => Paint::LinearGradient(Gradient {
            stops: vec![
                GradientStop::new(0.0, ink),
                GradientStop::new(1.0, mix_color(ink, Rgba8::WHITE, 0.55)),
            ],
            start: Vec2::new(b.x, b.y),
            end: Vec2::new(b.x + b.w, b.y + b.h),
        }),
        2 => Paint::RadialGradient(Gradient {
            stops: vec![
                GradientStop::new(0.0, mix_color(ink, Rgba8::WHITE, 0.5)),
                GradientStop::new(1.0, ink),
            ],
            start: Vec2::new(b.x + b.w / 2.0, b.y + b.h / 2.0),
            end: Vec2::new(b.x + b.w, b.y + b.h / 2.0),
        }),
        _ => Paint::Solid(ink),
    }
}

/// A blank page titled `Page {number}` owned by `notebook`.
fn blank_page_in(notebook: NotebookId, number: usize) -> Page {
    Page::new(notebook, format!("Page {number}"))
}

/// One page of the session: the page document plus its private undo
/// history, so switching pages never mixes undo stacks. Drawing layers are
/// a per-page stack of visibility flags over z bands of the same scene —
/// `layers[i]` covers every object with `layer_of_z(z) == i`.
struct PageSlot {
    page: Page,
    history: History,
    /// One visibility flag per layer; index == z band. At least one layer
    /// stays visible, and the active layer (the one receiving new ink) is
    /// never hidden: selecting a hidden layer shows it, hiding the active
    /// one moves the spotlight to the nearest surviving layer.
    layers: Vec<bool>,
    active_layer: usize,
}

impl PageSlot {
    fn new(page: Page) -> Self {
        Self {
            page,
            history: History::new(HistoryLimits::default()),
            layers: vec![true],
            active_layer: 0,
        }
    }

    /// Whether layer `index` shows its ink (unknown layers count as shown).
    fn layer_visible(&self, index: usize) -> bool {
        self.layers.get(index).copied().unwrap_or(true)
    }

    /// Whether the object at `z` belongs to a visible layer.
    fn z_visible(&self, z: i64) -> bool {
        self.layer_visible(layer_of_z(z))
    }
}

/// One demo session: pages, pen settings, camera and the shell-facing
/// buffers.
pub struct Demo {
    /// Pages in order; `active` always indexes a valid slot.
    pages: Vec<PageSlot>,
    active: usize,
    renderer: FrameRenderer,
    surface: SurfaceSize,
    /// Current pointer-drawn stroke color and width (world units).
    pen_color: Rgba8,
    pen_width: f64,
    /// Eraser radius in surface pixels (converted to world units per erase).
    eraser_radius_px: f64,
    /// Stroke end-cap of the current pen ([`Demo::set_pen_style`]).
    pen_cap: LineCap,
    /// Dash pattern of the current pen; empty when solid.
    pen_dash: Vec<f64>,
    /// Input smoothing window of the current pen.
    pen_smooth: usize,
    /// Catmull-Rom tension of the current pen.
    pen_tension: f64,
    /// Paint character of bucket fills: 0 solid ink, 1 diagonal gradient,
    /// 2 soft radial wash (set per pen by the shell).
    fill_variant: u32,
    /// Packed frame: `[vertex_count][triangle_count]`, then six `f32` per
    /// vertex (`x, y, r, g, b, a`). A `Vec<u32>` so the buffer is 4-aligned
    /// for `Float32Array` views on the JavaScript side.
    frame: Vec<u32>,
    /// Thumbnail frame, same packing as `frame`, refreshed by
    /// [`Demo::thumb`] for whichever page the page manager asks about.
    thumb: Vec<u32>,
    /// Stroke sample staging: `x, y, pressure` (`f64`) per sample.
    samples: Vec<f64>,
    /// Packed export: `[byte_len u32][encoded page]`, refreshed per call.
    export: Vec<u8>,
    /// Packed content bounds: `[x, y, w, h]` (`f64`), refreshed per
    /// [`Demo::content_bounds`] call.
    bounds: Vec<f64>,
}

impl Demo {
    /// Creates a session with the showcase page on a `width`×`height`
    /// surface (pixels).
    #[must_use]
    pub fn new(width: f64, height: f64) -> Self {
        ensure_host_clock();
        Self::with_pages(vec![showcase_page()], width, height)
    }

    /// Creates a session with one blank page (the "New Notebook" flow).
    #[must_use]
    pub fn new_blank(width: f64, height: f64) -> Self {
        ensure_host_clock();
        Self::with_pages(vec![blank_page_in(NotebookId::new(), 1)], width, height)
    }

    fn with_pages(pages: Vec<Page>, width: f64, height: f64) -> Self {
        let mut demo = Self {
            pages: pages.into_iter().map(PageSlot::new).collect(),
            active: 0,
            renderer: FrameRenderer::default(),
            surface: SurfaceSize::new(width.max(1.0), height.max(1.0)),
            pen_color: stroke_ink(),
            pen_width: DEFAULT_PEN_WIDTH,
            eraser_radius_px: DEFAULT_ERASER_PX,
            pen_cap: LineCap::Round,
            pen_dash: Vec::new(),
            pen_smooth: DEFAULT_PEN_SMOOTH,
            pen_tension: DEFAULT_PEN_TENSION,
            fill_variant: 0,
            frame: Vec::new(),
            thumb: Vec::new(),
            samples: vec![0.0; MAX_STROKE_SAMPLES * FLOATS_PER_SAMPLE],
            export: Vec::new(),
            bounds: Vec::new(),
        };
        demo.rebuild_frame();
        demo
    }

    fn slot(&self) -> &PageSlot {
        &self.pages[self.active]
    }

    fn slot_mut(&mut self) -> &mut PageSlot {
        &mut self.pages[self.active]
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

    /// Sets the pointer-drawn stroke color (`0..=255` per channel, clamped)
    /// and width in world units (clamped to `0.25..=64`; a non-finite width
    /// keeps the default).
    pub fn set_pen(&mut self, r: u32, g: u32, b: u32, a: u32, width: f64) {
        self.pen_color = Rgba8::new(clamp_u8(r), clamp_u8(g), clamp_u8(b), clamp_u8(a));
        self.pen_width = if width.is_finite() {
            width.clamp(0.25, 64.0)
        } else {
            DEFAULT_PEN_WIDTH
        };
    }

    /// Sets the eraser radius in surface pixels (clamped to `1..=512`; a
    /// non-finite radius keeps the default). The world radius used for
    /// hit-testing is this value divided by the active page's zoom.
    pub fn set_eraser(&mut self, radius_px: f64) {
        self.eraser_radius_px = if radius_px.is_finite() {
            radius_px.clamp(1.0, 512.0)
        } else {
            DEFAULT_ERASER_PX
        };
    }

    /// Sets the paint character of bucket fills (see [`fill_paint`]):
    /// 0 solid ink (default), 1 diagonal gradient, 2 soft radial wash.
    /// Values above 2 clamp back to the radial wash.
    pub fn set_fill_variant(&mut self, variant: u32) {
        self.fill_variant = variant.min(2);
    }

    /// Sets the current pen's character: `cap` (0 butt, 1 round, 2 square,
    /// anything else round), a dash pattern (`on`/`off` world units; either
    /// non-positive or non-finite means solid), the input smoothing window
    /// (`0` restores the default, otherwise clamped to `1..=21`) and the
    /// Catmull-Rom tension (outside `0..=1` or non-finite restores `1.0`).
    pub fn set_pen_style(
        &mut self,
        cap: u32,
        dash_on: f64,
        dash_off: f64,
        smooth: u32,
        tension: f64,
    ) {
        self.pen_cap = match cap {
            0 => LineCap::Butt,
            2 => LineCap::Square,
            _ => LineCap::Round,
        };
        self.pen_dash =
            if dash_on.is_finite() && dash_off.is_finite() && dash_on > 0.0 && dash_off > 0.0 {
                vec![dash_on, dash_off]
            } else {
                Vec::new()
            };
        self.pen_smooth = if smooth == 0 {
            DEFAULT_PEN_SMOOTH
        } else {
            usize::try_from(smooth)
                .unwrap_or(DEFAULT_PEN_SMOOTH)
                .clamp(1, 21)
        };
        self.pen_tension = if tension.is_finite() && (0.0..=1.0).contains(&tension) {
            tension
        } else {
            DEFAULT_PEN_TENSION
        };
    }

    /// Camera state of the active page: `(zoom, center_x, center_y)`. The
    /// screen→world mapping is
    /// `world = (screen - surface / 2) / zoom + center`.
    #[must_use]
    pub fn camera(&self) -> (f64, f64, f64) {
        let viewport = self.slot().page.viewport;
        (viewport.zoom, viewport.center.x, viewport.center.y)
    }

    /// Runs `count` staged samples through the input pipeline
    /// (`begin`/`extend`/`finish`), inserts the result as one undoable
    /// transaction on the active page and rebuilds the frame. Returns
    /// `false` when nothing was captured or the stroke resolved to no
    /// geometry.
    pub fn submit_stroke(&mut self, count: usize) -> bool {
        let count = count.min(MAX_STROKE_SAMPLES);
        if count == 0 {
            return false;
        }
        let mut builder = StrokeBuilder::new(StrokeConfig {
            smooth_window: self.pen_smooth,
            tension: self.pen_tension,
            ..StrokeConfig::default()
        });
        let (x, y, pressure) = self.sample(0);
        builder.begin(0, StrokeSample::new(Vec2::new(x, y), pressure));
        for index in 1..count {
            let (x, y, pressure) = self.sample(index);
            builder.extend(0, StrokeSample::new(Vec2::new(x, y), pressure));
        }
        let surface = self.surface;
        let viewport = self.slot().page.viewport;
        let Some(stroke) = builder.finish(&viewport, surface.width, surface.height) else {
            return false;
        };
        let color = self.pen_color;
        let width = self.pen_width;
        let z = self.next_z();
        let (label, object) = if stroke.is_dot() {
            let (x, y, _) = self.sample(0);
            let world = viewport.screen_to_canvas(Vec2::new(x, y), surface.width, surface.height);
            let radius = (width * 0.9).max(0.75);
            let mut dot =
                VectorObject::new_path(ellipse_path(world, radius, radius)).with_name("Tap dot");
            dot.style = Style::filled(color);
            dot.z_index = z;
            ("Tap dot", dot)
        } else {
            let style = Style {
                strokes: vec![StyleStroke {
                    paint: Paint::Solid(color),
                    width,
                    cap: self.pen_cap,
                    join: LineJoin::Round,
                    miter_limit: 4.0,
                    dash: self.pen_dash.clone(),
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
        let recorded = {
            let slot = self.slot_mut();
            slot.history.record(&mut slot.page, transaction).is_ok()
        };
        if !recorded {
            return false;
        }
        self.rebuild_frame();
        true
    }

    /// Runs `count` staged samples as an eraser sweep. The screen-space
    /// points are converted to world coordinates and every object they
    /// touch is edited by *cutting*, never wholesale where a cut expresses
    /// the bite: an open stroke loses only the covered length (the
    /// surviving ends are inserted as new fragments), a closed outline ring
    /// is sliced into arcs, and a filled region has the swept capsule
    /// boolean-subtracted from it (the carved world path replaces the
    /// object's geometry, keeping its style and z-order). Text, groups and
    /// fully covered shapes are removed whole. The entire batch — removals
    /// and insertions — is recorded as one undoable transaction.
    /// Returns `false` when nothing was touched.
    pub fn erase(&mut self, count: usize) -> bool {
        let count = count.min(MAX_STROKE_SAMPLES);
        if count == 0 {
            return false;
        }
        let surface = self.surface;
        let viewport = self.slot().page.viewport;
        // World-space swept path from the staged screen samples (non-finite
        // points are dropped).
        let mut path = Vec::with_capacity(count);
        for index in 0..count {
            let (x, y, _) = self.sample(index);
            if x.is_finite() && y.is_finite() {
                path.push(viewport.screen_to_canvas(
                    Vec2::new(x, y),
                    surface.width,
                    surface.height,
                ));
            }
        }
        if path.is_empty() {
            return false;
        }
        let radius_world = self.eraser_radius_px / viewport.zoom;

        // Plan against the current paint order: objects to remove and the
        // stroke fragments to insert in their place.
        let mut removals: Vec<(usize, VectorObject)> = Vec::new();
        let mut insertions: Vec<VectorObject> = Vec::new();
        for (index, object) in self.slot().page.scene.objects().iter().enumerate() {
            // Hidden layers ignore the eraser: it cannot touch what the
            // artist cannot see.
            if !self.slot().z_visible(object.z_index) {
                continue;
            }
            match erase_object(object, &path, radius_world) {
                EraseEdit::Miss => {}
                EraseEdit::Remove => removals.push((index, object.clone())),
                EraseEdit::Split { fragments } => {
                    removals.push((index, object.clone()));
                    for fragment in fragments {
                        let mut piece =
                            VectorObject::new_path(fragment).with_style(object.style.clone());
                        piece.z_index = object.z_index;
                        piece.name = object.name.clone();
                        insertions.push(piece);
                    }
                }
                EraseEdit::Carve { path } => {
                    // Same object, less fill: the carved world path replaces
                    // its geometry, style and z-order untouched.
                    removals.push((index, object.clone()));
                    let mut piece = VectorObject::new_path(path).with_style(object.style.clone());
                    piece.z_index = object.z_index;
                    piece.name = object.name.clone();
                    insertions.push(piece);
                }
            }
        }
        if removals.is_empty() {
            return false;
        }

        // Remove from the top of the stack down so the indices remembered
        // for the undo restore stay exact across the batch; the surviving
        // fragments are inserted after, landing by the original `z_index`.
        removals.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
        let mut changes: Vec<Change> = removals
            .into_iter()
            .map(|(index, object)| Change::RemoveObject { object, index })
            .collect();
        changes.extend(
            insertions
                .into_iter()
                .map(|object| Change::InsertObject { object }),
        );

        let transaction = Transaction::of("Erase objects", changes);
        let recorded = {
            let slot = self.slot_mut();
            slot.history.record(&mut slot.page, transaction).is_ok()
        };
        if !recorded {
            return false;
        }
        self.rebuild_frame();
        true
    }

    /// Paint-bucket tap at a surface (screen) point: finds the topmost
    /// closed shape containing the point and inserts a filled copy of
    /// it directly *below* the tapped outline, as one undoable transaction.
    /// The fill carries the current pen color (alpha included) painted in
    /// the active fill variant ([`Demo::set_fill_variant`]). Returns
    /// `false` when the tap hit open strokes or empty paper.
    pub fn fill_at(&mut self, screen: Vec2) -> bool {
        if !screen.x.is_finite() || !screen.y.is_finite() {
            return false;
        }
        let surface = self.surface;
        let viewport = self.slot().page.viewport;
        let world = viewport.screen_to_canvas(screen, surface.width, surface.height);
        // Hidden layers are not fillable: when any layer is hidden, plan
        // against the visible subset only.
        let hidden = !self.slot().layers.iter().all(|v| *v);
        let visible_objects: Vec<VectorObject> = if hidden {
            self.slot()
                .page
                .scene
                .objects()
                .iter()
                .filter(|object| self.slot().z_visible(object.z_index))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let candidates: &[VectorObject] = if hidden {
            &visible_objects
        } else {
            self.slot().page.scene.objects()
        };
        let Some(index) = fill_target(candidates, world) else {
            return false;
        };
        let hit = &candidates[index];
        let (path, transform, z) = (hit.path.clone(), hit.transform, hit.z_index);
        let paint = fill_paint(self.fill_variant, path.bounds(), self.pen_color);
        let mut fill = VectorObject::new_path(path)
            .with_transform(transform)
            .with_name("Shape fill");
        fill.style = Style {
            fills: vec![Fill {
                paint,
                opacity: 1.0,
                fill_rule: FillRule::NonZero,
            }],
            ..Style::empty()
        };
        // One below the tapped outline: the ink border stays visible.
        fill.z_index = z.saturating_sub(1);
        let transaction =
            Transaction::of("Fill shape", vec![Change::InsertObject { object: fill }]);
        let recorded = {
            let slot = self.slot_mut();
            slot.history.record(&mut slot.page, transaction).is_ok()
        };
        if !recorded {
            return false;
        }
        self.rebuild_frame();
        true
    }

    /// Pans the active page's camera by a screen-space delta (one frame of a
    /// gesture). Navigation never enters the undo history.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let mut to = self.slot().page.viewport;
        to.pan_by_screen_delta(dx, dy);
        to.renormalize();
        self.apply_viewport(to);
    }

    /// Zooms the active page by `factor` keeping the world point under the
    /// screen anchor fixed. Navigation never enters the undo history.
    pub fn zoom_at(&mut self, factor: f64, anchor_x: f64, anchor_y: f64) {
        let mut to = self.slot().page.viewport;
        to.zoom_by_at(
            factor,
            Vec2::new(anchor_x, anchor_y),
            self.surface.width,
            self.surface.height,
        );
        to.renormalize();
        self.apply_viewport(to);
    }

    /// Resets the active page's camera to the default view. Navigation is
    /// not undoable, so this never touches the history.
    pub fn reset_view(&mut self) {
        self.apply_viewport(Viewport::DEFAULT);
    }

    /// Ends the current continuous run (finger lifted off the pinch). With
    /// camera moves outside the history there is nothing to seal; the call
    /// remains the shell's gesture boundary.
    pub fn gesture_end(&mut self) {
        self.slot_mut().history.seal_continuous();
    }

    /// Undoes the most recent transaction of the active page; `true` when
    /// something changed.
    pub fn undo(&mut self) -> bool {
        let changed = {
            let slot = self.slot_mut();
            matches!(slot.history.undo(&mut slot.page), Ok(Some(_)))
        };
        if changed {
            self.rebuild_frame();
        }
        changed
    }

    /// Redoes the most recently undone transaction of the active page.
    pub fn redo(&mut self) -> bool {
        let changed = {
            let slot = self.slot_mut();
            matches!(slot.history.redo(&mut slot.page), Ok(Some(_)))
        };
        if changed {
            self.rebuild_frame();
        }
        changed
    }

    /// Whether anything is undoable on the active page.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.slot().history.can_undo()
    }

    /// Whether anything is redoable on the active page.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.slot().history.can_redo()
    }

    /// Number of objects on the active page.
    #[must_use]
    pub fn object_count(&self) -> u32 {
        u32::try_from(self.slot().page.scene.objects().len()).unwrap_or(u32::MAX)
    }

    /// Current zoom of the active page (pixels per world unit).
    #[must_use]
    pub fn zoom_level(&self) -> f64 {
        self.slot().page.viewport.zoom
    }

    /// Number of pages in the session (always at least one).
    #[must_use]
    pub fn page_count(&self) -> u32 {
        u32::try_from(self.pages.len()).unwrap_or(u32::MAX)
    }

    /// Index of the page shown on the canvas.
    #[must_use]
    pub fn active_page(&self) -> u32 {
        u32::try_from(self.active).unwrap_or(0)
    }

    /// Appends a blank page to the open notebook and shows it. Returns the
    /// new page count.
    pub fn add_page(&mut self) -> u32 {
        ensure_host_clock();
        let notebook = self.slot().page.notebook_id;
        let page = blank_page_in(notebook, self.pages.len() + 1);
        self.pages.push(PageSlot::new(page));
        self.active = self.pages.len() - 1;
        self.rebuild_frame();
        self.page_count()
    }

    /// Shows the page at `index`; `true` when the active page changed.
    pub fn select_page(&mut self, index: usize) -> bool {
        if index >= self.pages.len() || index == self.active {
            return false;
        }
        self.active = index;
        self.rebuild_frame();
        true
    }

    /// Removes the page at `index`. The last remaining page is never
    /// removed. Returns the new page count, or `0` when nothing changed.
    pub fn remove_page(&mut self, index: usize) -> u32 {
        if self.pages.len() <= 1 || index >= self.pages.len() {
            return 0;
        }
        self.pages.remove(index);
        if self.active > index {
            self.active -= 1;
        }
        if self.active >= self.pages.len() {
            self.active = self.pages.len() - 1;
        }
        self.rebuild_frame();
        self.page_count()
    }

    /// Decodes `bytes` (a complete `.inkp` INKF page file) and appends it as
    /// a new active page slot. Native shells (the Flutter app) open saved
    /// notebooks by driving this after [`Demo::new_blank`]; the web showcase
    /// and blank flows never call it. A rejected load leaves the session
    /// untouched.
    ///
    /// # Errors
    /// Propagates [`FormatError`] for corrupt, non-page or invalid-model
    /// payloads; the caller keeps its current pages in that case.
    pub fn load_page_bytes(&mut self, bytes: &[u8]) -> Result<u32, FormatError> {
        let page = decode_page(bytes)?;
        self.pages.push(PageSlot::new(page));
        self.active = self.pages.len() - 1;
        self.rebuild_frame();
        Ok(self.page_count())
    }

    /// Title of page `index` (`None` when the index is out of range). Native
    /// shells read this to label the page manager.
    #[must_use]
    pub fn page_title(&self, index: usize) -> Option<&str> {
        self.pages.get(index).map(|slot| slot.page.title.as_str())
    }

    /// Number of drawing layers on the shown page (always at least one).
    #[must_use]
    pub fn layer_count(&self) -> u32 {
        u32::try_from(self.slot().layers.len()).unwrap_or(u32::MAX)
    }

    /// Index of the layer that receives new ink on the shown page.
    #[must_use]
    pub fn active_layer(&self) -> u32 {
        u32::try_from(self.slot().active_layer).unwrap_or(0)
    }

    /// Whether layer `index` shows its ink (unknown layers report shown).
    #[must_use]
    pub fn layer_visible(&self, index: usize) -> bool {
        self.slot().layer_visible(index)
    }

    /// Pushes a new visible layer on top and makes it active. Returns the
    /// new layer count.
    pub fn add_layer(&mut self) -> u32 {
        {
            let slot = self.slot_mut();
            slot.layers.push(true);
            slot.active_layer = slot.layers.len() - 1;
        }
        self.rebuild_frame();
        self.layer_count()
    }

    /// Makes layer `index` the active one and shows it (the spotlight never
    /// sits on a hidden layer). `false` when the index is unknown.
    pub fn select_layer(&mut self, index: usize) -> bool {
        if index >= self.slot().layers.len() {
            return false;
        }
        let changed = {
            let slot = self.slot_mut();
            let changed = slot.active_layer != index || !slot.layers[index];
            slot.active_layer = index;
            slot.layers[index] = true;
            changed
        };
        if changed {
            self.rebuild_frame();
        }
        true
    }

    /// Shows or hides layer `index`. The last visible layer refuses to hide
    /// (`false`), and hiding the active layer moves the spotlight to the
    /// nearest surviving one.
    pub fn set_layer_visible(&mut self, index: usize, visible: bool) -> bool {
        if index >= self.slot().layers.len() {
            return false;
        }
        if !visible
            && !self
                .slot()
                .layers
                .iter()
                .enumerate()
                .any(|(i, v)| *v && i != index)
        {
            return false;
        }
        let changed = {
            let slot = self.slot_mut();
            if slot.layers[index] == visible {
                false
            } else {
                slot.layers[index] = visible;
                if !visible && slot.active_layer == index {
                    slot.active_layer = (0..slot.layers.len())
                        .filter(|i| slot.layers[*i])
                        .min_by_key(|i| i.abs_diff(index))
                        .unwrap_or(index);
                }
                true
            }
        };
        if changed {
            self.rebuild_frame();
        }
        true
    }

    /// Shifts layer `index` by `delta` positions, swapping ink bands and
    /// visibility flags together. `false` when the target leaves the stack.
    pub fn move_layer(&mut self, index: usize, delta: i32) -> bool {
        let count = self.slot().layers.len();
        if index >= count {
            return false;
        }
        let Some(position) = i64::try_from(index)
            .ok()
            .and_then(|i| i.checked_add(i64::from(delta)))
        else {
            return false;
        };
        let Ok(target) = usize::try_from(position) else {
            return false;
        };
        if target >= count {
            return false;
        }
        let mut at = index;
        while at != target {
            if at < target {
                self.swap_layers(at, at + 1);
                at += 1;
            } else {
                self.swap_layers(at - 1, at);
                at -= 1;
            }
        }
        self.rebuild_frame();
        true
    }

    /// Deletes layer `index` and its ink, re-banding the layers above it
    /// down. The last remaining layer is never removed. Returns the new
    /// layer count, or `0` when nothing changed.
    pub fn remove_layer(&mut self, index: usize) -> u32 {
        let count = self.slot().layers.len();
        if count <= 1 || index >= count {
            return 0;
        }
        {
            let slot = self.slot_mut();
            let objects = slot.page.scene.objects_mut();
            objects.retain(|object| layer_of_z(object.z_index) != index);
            for object in objects.iter_mut() {
                if layer_of_z(object.z_index) > index {
                    object.z_index = object.z_index.saturating_sub(LAYER_BAND);
                }
            }
            slot.page.scene.restore_order();
            slot.layers.remove(index);
            if !slot.layers.iter().any(|v| *v) {
                slot.layers[0] = true; // never leave the stack all-hidden
            }
            if slot.active_layer > index {
                slot.active_layer -= 1;
            }
            slot.active_layer = slot.active_layer.min(slot.layers.len() - 1);
            if !slot.layers[slot.active_layer] {
                slot.active_layer = slot.layers.iter().position(|v| *v).unwrap_or(0);
            }
        }
        self.rebuild_frame();
        self.layer_count()
    }

    /// Swaps two layers: visibility flags, the spotlight and every object's
    /// z band move together (the offset inside the band is preserved), so
    /// paint order stays consistent afterwards.
    fn swap_layers(&mut self, a: usize, b: usize) {
        let slot = self.slot_mut();
        slot.layers.swap(a, b);
        slot.active_layer = match slot.active_layer {
            x if x == a => b,
            x if x == b => a,
            x => x,
        };
        for object in slot.page.scene.objects_mut() {
            let band = layer_of_z(object.z_index);
            let dest = if band == a {
                b
            } else if band == b {
                a
            } else {
                continue;
            };
            let Ok(dest) = i64::try_from(dest) else {
                continue;
            };
            object.z_index = dest
                .saturating_mul(LAYER_BAND)
                .saturating_add(object.z_index.rem_euclid(LAYER_BAND));
        }
        slot.page.scene.restore_order();
    }

    /// Plans page `index` into the thumbnail buffer at `width`×`height`
    /// pixels (same packing as [`Demo::frame_ptr`]) and returns its pointer.
    /// `0` when the index is out of range or the size is invalid; the main
    /// frame buffer is never touched.
    #[must_use]
    pub fn thumb(&mut self, index: usize, width: f64, height: f64) -> usize {
        if index >= self.pages.len() || !width.is_finite() || !height.is_finite() {
            return 0;
        }
        let surface = SurfaceSize::new(width.max(1.0), height.max(1.0));
        let plan = {
            let page = self.visible_page(index);
            self.renderer.plan(&page, surface)
        };
        pack_frame(&mut self.thumb, &plan);
        self.thumb.as_ptr() as usize
    }

    /// Plans page `index` fitted to its content bounds into the thumbnail
    /// buffer at `width`×`height` pixels and returns its pointer (same packing
    /// as [`Demo::thumb`]). Unlike [`Demo::thumb`] the camera is temporarily
    /// zoomed so the whole artwork fits regardless of the page's viewport —
    /// the shell uses this to render export images of any page. `0` when the
    /// index is out of range or the size is invalid.
    #[must_use]
    pub fn thumb_fit(&mut self, index: usize, width: f64, height: f64) -> usize {
        self.thumb_fit_rect(index, width, height, None)
    }

    /// Like [`Demo::thumb_fit`] but framed to an explicit world rect when
    /// given (the shell unions shell-level placed images into it). `None`,
    /// or a non-finite/degenerate rect, falls back to the page's own
    /// content bounds.
    #[must_use]
    pub fn thumb_fit_rect(
        &mut self,
        index: usize,
        width: f64,
        height: f64,
        rect: Option<Rect>,
    ) -> usize {
        if index >= self.pages.len() || !width.is_finite() || !height.is_finite() {
            return 0;
        }
        let surface = SurfaceSize::new(width.max(1.0), height.max(1.0));
        let original = self.pages[index].page.viewport;
        let frame = rect
            .filter(|r| r.is_finite() && r.w > 0.0 && r.h > 0.0)
            .or_else(|| self.visible_page(index).scene.bounds());
        if let Some(bounds) = frame {
            self.pages[index].page.viewport =
                fit_bounds(&bounds, surface.width, surface.height, 16.0);
        }
        let plan = {
            let page = self.visible_page(index);
            self.renderer.plan(&page, surface)
        };
        self.pages[index].page.viewport = original;
        pack_frame(&mut self.thumb, &plan);
        self.thumb.as_ptr() as usize
    }

    /// Writes the world-space content bounds of page `index` as `[x, y, w, h]`
    /// (`f64`) into the bounds buffer and returns its pointer. A page with no
    /// geometry yields four zeros. The shell reads this to size raster exports
    /// to the artwork's aspect ratio.
    #[must_use]
    pub fn content_bounds(&mut self, index: usize) -> usize {
        let rect = if index < self.pages.len() {
            self.visible_page(index).scene.bounds()
        } else {
            None
        };
        self.bounds.clear();
        match rect {
            Some(b) => self.bounds.extend_from_slice(&[b.x, b.y, b.w, b.h]),
            None => self.bounds.extend_from_slice(&[0.0; 4]),
        }
        self.bounds.as_ptr() as usize
    }

    /// Encodes the active page as one `.inkp` file into the export buffer
    /// and returns its pointer: `[byte_len u32][bytes…]`. `0` on failure.
    #[must_use]
    pub fn export(&mut self) -> usize {
        let Ok(bytes) = encode_page(&self.slot().page) else {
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

    /// Encodes every page in the session as one vector PDF into the export
    /// buffer and returns its pointer: `[byte_len u32][bytes…]`. `0` only if
    /// the length overflows `u32`; an empty session still yields a valid
    /// single-page PDF.
    #[must_use]
    pub fn export_pdf(&mut self) -> usize {
        let bytes = {
            let pages: Vec<std::borrow::Cow<'_, Page>> = (0..self.pages.len())
                .map(|index| self.visible_page(index))
                .collect();
            let refs: Vec<&Page> = pages.iter().map(|page| &**page).collect();
            page_to_pdf(&refs)
        };
        let Ok(len) = u32::try_from(bytes.len()) else {
            return 0;
        };
        self.export.clear();
        self.export.extend_from_slice(&len.to_le_bytes());
        self.export.extend_from_slice(&bytes);
        self.export.as_ptr() as usize
    }

    /// Moves the camera directly. Navigation (pan / pinch-zoom / reset) is
    /// deliberately outside the undo history, so undo and redo only ever
    /// replay content changes and never jump the view.
    fn apply_viewport(&mut self, to: Viewport) {
        let applied = {
            let slot = self.slot_mut();
            if slot.page.viewport == to {
                false
            } else {
                slot.page.viewport = to;
                true
            }
        };
        if applied {
            self.rebuild_frame();
        }
    }

    /// Next z inside the active layer's band. Ink starts one above the band
    /// floor so a bucket fill under the bottom-most shape still lands in the
    /// same band, and stops two below the ceiling for the same reason.
    fn next_z(&self) -> i64 {
        let base = i64::try_from(self.slot().active_layer).unwrap_or(0) * LAYER_BAND;
        self.slot()
            .page
            .scene
            .objects()
            .iter()
            .map(|object| object.z_index)
            .filter(|z| (base..base + LAYER_BAND).contains(z))
            .max()
            .unwrap_or(base)
            .saturating_add(1)
            .min(base + LAYER_BAND - 2)
    }

    fn sample(&self, index: usize) -> (f64, f64, f64) {
        let base = index * FLOATS_PER_SAMPLE;
        (
            self.samples[base],
            self.samples[base + 1],
            self.samples[base + 2],
        )
    }

    /// Page view carrying only the visible layers' ink: borrowed as-is when
    /// everything shows, a filtered copy when any layer hides. The `.inkp`
    /// export skips this and always saves the full scene, hidden ink
    /// included.
    fn visible_page(&self, index: usize) -> std::borrow::Cow<'_, Page> {
        let slot = &self.pages[index];
        if slot.layers.iter().all(|v| *v) {
            return std::borrow::Cow::Borrowed(&slot.page);
        }
        let kept: Vec<VectorObject> = slot
            .page
            .scene
            .objects()
            .iter()
            .filter(|object| slot.z_visible(object.z_index))
            .cloned()
            .collect();
        std::borrow::Cow::Owned(Page {
            id: slot.page.id,
            notebook_id: slot.page.notebook_id,
            title: slot.page.title.clone(),
            created_at: slot.page.created_at,
            viewport: slot.page.viewport,
            scene: Scene::from_objects(kept),
        })
    }

    /// Flattens the visible ink of the active page's render plan into the
    /// packed frame buffer.
    fn rebuild_frame(&mut self) {
        let plan = {
            let page = self.visible_page(self.active);
            self.renderer.plan(&page, self.surface)
        };
        pack_frame(&mut self.frame, &plan);
    }
}

/// Packs a render plan into `frame`: header `[vertex_count][triangle_count]`
/// plus a triangle soup (six `f32` per vertex: `x, y, r, g, b, a`), ready
/// for `drawArrays(TRIANGLES)` on the shell side.
fn pack_frame(frame: &mut Vec<u32>, plan: &RenderPlan) {
    frame.clear();
    frame.extend_from_slice(&[0, 0]);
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
                    frame.push(value.to_bits());
                }
            }
            triangles += 1;
        }
    }
    let vertices = u32::try_from((frame.len() - 2) / 6).unwrap_or(u32::MAX);
    frame[0] = vertices;
    frame[1] = triangles;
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

/// Installs the host clock into the core before the first page is created
/// (idempotent), because `wasm32-unknown-unknown` has no clock in `std`.
#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
fn ensure_host_clock() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| ink_core::set_host_clock(crate::clock::host_now_ms));
}

/// Native builds read `SystemTime`; no host clock needed.
#[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
fn ensure_host_clock() {}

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
    use ink_geometry::{Rect, Vec2};

    /// Creates (or resets) the demo session for a `surface_w`×`surface_h`
    /// pixel surface. Call once before anything else. Returns `1`.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_init(surface_w: f64, surface_h: f64) -> u32 {
        SESSION.with(|cell| {
            *cell.borrow_mut() = Some(Demo::new(surface_w, surface_h));
        });
        1
    }

    /// Creates (or resets) the session with one blank page (the "New
    /// Notebook" flow). Returns `1`.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_init_blank(surface_w: f64, surface_h: f64) -> u32 {
        SESSION.with(|cell| {
            *cell.borrow_mut() = Some(Demo::new_blank(surface_w, surface_h));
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

    /// Submits `count` staged samples as one eraser sweep, removing every
    /// object the swept path touches as a single undoable step. Returns `1`
    /// when at least one object was erased.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_erase_submit(count: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.erase(count as usize)))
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

    /// Encodes the active page as an `.inkp` file into the export buffer and
    /// returns its pointer: `[byte_len u32][bytes…]`. `0` on failure.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_export_ptr() -> usize {
        with_demo(0, |demo| demo.export())
    }

    /// Sets the pointer-drawn stroke color (`0..=255` per channel, clamped)
    /// and width in world units (clamped to `0.25..=64`).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_set_pen(r: u32, g: u32, b: u32, a: u32, width: f64) {
        with_demo((), |demo| demo.set_pen(r, g, b, a, width));
    }

    /// Sets the eraser radius in surface pixels (clamped to `1..=512`).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_set_eraser(radius_px: f64) {
        with_demo((), |demo| demo.set_eraser(radius_px));
    }

    /// Sets the current pen's character (see [`Demo::set_pen_style`]):
    /// `cap` 0 butt / 1 round / 2 square, dash `on`/`off` world units (0
    /// disables), input smoothing window (`0` = default) and Catmull-Rom
    /// tension.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_set_pen_style(
        cap: u32,
        dash_on: f64,
        dash_off: f64,
        smooth: u32,
        tension: f64,
    ) {
        with_demo((), |demo| {
            demo.set_pen_style(cap, dash_on, dash_off, smooth, tension);
        });
    }

    /// Fills the closed shape under the surface point (`x`, `y`) with the
    /// current pen color. Returns `1` when a fill was inserted.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_fill(x: f64, y: f64) -> u32 {
        with_demo(0, |demo| u32::from(demo.fill_at(Vec2::new(x, y))))
    }

    /// Camera zoom of the active page (pixels per world unit).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_camera_zoom() -> f64 {
        with_demo(1.0, |demo| demo.camera().0)
    }

    /// Camera center x of the active page (world units).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_camera_x() -> f64 {
        with_demo(0.0, |demo| demo.camera().1)
    }

    /// Camera center y of the active page (world units).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_camera_y() -> f64 {
        with_demo(0.0, |demo| demo.camera().2)
    }

    /// Number of pages (always at least one).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_page_count() -> u32 {
        with_demo(0, |demo| demo.page_count())
    }

    /// Index of the page shown on the canvas.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_active_page() -> u32 {
        with_demo(0, |demo| demo.active_page())
    }

    /// Appends a blank page and shows it. Returns the new page count.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_page_add() -> u32 {
        with_demo(0, |demo| demo.add_page())
    }

    /// Shows the page at `index`. Returns `1` when the active page changed.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_page_select(index: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.select_page(index as usize)))
    }

    /// Removes the page at `index`. Returns the new page count, or `0` when
    /// nothing changed (the last page is never removed).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_page_remove(index: u32) -> u32 {
        with_demo(0, |demo| demo.remove_page(index as usize))
    }

    /// Plans page `index` as a `width`×`height` thumbnail and returns the
    /// pointer to its packed frame (same layout as `ink_demo_frame`).
    /// `0` on invalid index or size.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_thumb(index: u32, width: f64, height: f64) -> usize {
        with_demo(0, |demo| demo.thumb(index as usize, width, height))
    }

    /// Plans page `index` fitted to its content into a `width`×`height` buffer
    /// and returns its packed-frame pointer (same layout as `ink_demo_thumb`,
    /// but zoomed to show the whole artwork). `0` on invalid index or size.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_thumb_fit(index: u32, width: f64, height: f64) -> usize {
        with_demo(0, |demo| demo.thumb_fit(index as usize, width, height))
    }

    /// Plans page `index` fitted to an explicit world frame (`x, y, w, h`)
    /// into a `width`×`height` buffer; invalid or degenerate frames fall
    /// back to the page's content bounds. `0` on invalid index or size.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub extern "C" fn ink_demo_thumb_fit_rect(
        index: u32,
        width: f64,
        height: f64,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    ) -> usize {
        with_demo(0, |demo| {
            let rect = (x.is_finite()
                && y.is_finite()
                && w.is_finite()
                && h.is_finite()
                && w > 0.0
                && h > 0.0)
                .then_some(Rect::new(x, y, w, h));
            demo.thumb_fit_rect(index as usize, width, height, rect)
        })
    }

    /// Sets the paint character of bucket fills: 0 solid ink (default),
    /// 1 diagonal pen-tinted gradient, 2 soft radial wash.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_set_fill_variant(variant: u32) {
        with_demo((), |demo| demo.set_fill_variant(variant));
    }

    /// Encodes every page as one vector PDF into the export buffer and returns
    /// its pointer: `[byte_len u32][bytes…]`. `0` on failure.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_export_pdf() -> usize {
        with_demo(0, |demo| demo.export_pdf())
    }

    /// Returns a pointer to four `f64` values (`x, y, w, h`): the world-space
    /// content bounds of page `index`, or four zeros for an empty page.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_page_bounds(index: u32) -> usize {
        with_demo(0, |demo| demo.content_bounds(index as usize))
    }

    /// Number of drawing layers on the shown page (always at least one).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_count() -> u32 {
        with_demo(0, |demo| demo.layer_count())
    }

    /// Index of the layer receiving new ink (0-based, top-most when a fresh
    /// layer was just added).
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_active() -> u32 {
        with_demo(0, |demo| demo.active_layer())
    }

    /// Whether layer `index` shows its ink: `1` shown, `0` hidden.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_visible(index: u32) -> u32 {
        with_demo(1, |demo| u32::from(demo.layer_visible(index as usize)))
    }

    /// Pushes a new visible layer on top and makes it active. Returns the
    /// new layer count.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_add() -> u32 {
        with_demo(0, |demo| demo.add_layer())
    }

    /// Makes layer `index` active (and shows it). `1` when the index is
    /// known, `0` otherwise.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_select(index: u32) -> u32 {
        with_demo(0, |demo| u32::from(demo.select_layer(index as usize)))
    }

    /// Shows or hides layer `index` (`visible` non-zero = shown). `0` when
    /// the index is unknown or the last visible layer would hide.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_set_visible(index: u32, visible: u32) -> u32 {
        with_demo(0, |demo| {
            u32::from(demo.set_layer_visible(index as usize, visible != 0))
        })
    }

    /// Shifts layer `index` by `delta` positions (`+1` up, `-1` down).
    /// `0` when the move would leave the stack.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_move(index: u32, delta: i32) -> u32 {
        with_demo(0, |demo| u32::from(demo.move_layer(index as usize, delta)))
    }

    /// Deletes layer `index` and its ink. Returns the new layer count, or
    /// `0` when the last layer would be removed or the index is unknown.
    #[unsafe(no_mangle)]
    pub extern "C" fn ink_demo_layer_remove(index: u32) -> u32 {
        with_demo(0, |demo| demo.remove_layer(index as usize))
    }
}

pub use ffi::*;

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(decoded, demo.pages[0].page);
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
        assert_eq!(demo.pages[0].history.undo_len(), 1);
        assert!(demo.undo());
        assert_eq!(demo.object_count(), baseline);
        assert!(demo.redo());
        assert_eq!(demo.object_count(), baseline + 1);
    }

    #[test]
    fn erasing_a_touched_stroke_is_one_undoable_transaction() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // A straight horizontal stroke along the surface mid-line.
        for index in 0..24 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 300.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        assert_eq!(demo.object_count(), 1);

        // Sweep the eraser straight along the same line.
        for index in 0..12 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 18.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 300.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.erase(12));
        assert_eq!(demo.object_count(), 0);
        assert_eq!(demo.pages[0].history.undo_label(), Some("Erase objects"));

        assert!(demo.undo());
        assert_eq!(demo.object_count(), 1, "undo brings the ink back");
        assert!(demo.redo());
        assert_eq!(demo.object_count(), 0, "redo erases again");
    }

    #[test]
    fn an_erase_over_blank_space_changes_nothing() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        for index in 0..12 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 250.0 + 20.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 200.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(12));
        // Erase far below the ink; nothing is touched.
        for index in 0..8 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 250.0 + 20.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 560.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(!demo.erase(8));
        assert_eq!(demo.object_count(), 1);
        assert_eq!(
            demo.pages[0].history.undo_len(),
            1,
            "a no-op erase adds no undo step (only the stroke is recorded)"
        );
    }

    #[test]
    fn erasing_part_of_a_stroke_splits_it_and_undo_restores_the_whole() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        demo.set_eraser(12.0);
        // One long horizontal stroke.
        for index in 0..24 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 300.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        assert_eq!(demo.object_count(), 1);
        let original_id = demo.pages[0].page.scene.objects()[0].id;

        // A short vertical sweep cuts only the middle of the line, leaving
        // the two ends standing.
        for index in 0..6 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 400.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 280.0 + 8.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.erase(6));
        assert_eq!(
            demo.object_count(),
            2,
            "the untouched ends survive as fragments"
        );

        assert!(demo.undo());
        assert_eq!(demo.object_count(), 1, "undo brings back one whole stroke");
        assert_eq!(
            demo.pages[0].page.scene.objects()[0].id,
            original_id,
            "the original object is restored, not a fragment"
        );
    }

    #[test]
    fn one_gesture_erases_multiple_objects_in_a_single_undo_step() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        for y in [280.0, 320.0] {
            for index in 0..12 {
                demo.samples[index * FLOATS_PER_SAMPLE] = 250.0 + 20.0 * index as f64;
                demo.samples[index * FLOATS_PER_SAMPLE + 1] = y;
                demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
            }
            assert!(demo.submit_stroke(12));
        }
        assert_eq!(demo.object_count(), 2);
        let order_before: Vec<_> = demo.pages[0]
            .page
            .scene
            .objects()
            .iter()
            .map(|object| object.id)
            .collect();

        // A vertical sweep crossing both strokes in one drag.
        for index in 0..10 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 360.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 250.0 + 10.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.erase(10));
        assert_eq!(
            demo.object_count(),
            4,
            "each crossed stroke splits into two fragments"
        );
        assert_eq!(
            demo.pages[0].history.undo_len(),
            3,
            "two strokes plus one erase batch"
        );

        assert!(demo.undo());
        assert_eq!(demo.object_count(), 2, "one undo restores the whole erase");
        let order_after: Vec<_> = demo.pages[0]
            .page
            .scene
            .objects()
            .iter()
            .map(|object| object.id)
            .collect();
        assert_eq!(order_before, order_after, "paint order restored exactly");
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
        assert_eq!(demo.pages[0].history.undo_label(), Some("Tap dot"));
        assert!(!demo.submit_stroke(0), "empty submissions are rejected");
    }

    #[test]
    fn camera_navigation_never_enters_the_undo_history() {
        let mut demo = Demo::new(800.0, 600.0);
        demo.pan(18.0, -12.0);
        demo.pan(18.0, -12.0);
        demo.zoom_at(1.25, 400.0, 300.0);
        demo.gesture_end();
        demo.reset_view();
        assert_eq!(demo.pages[0].page.viewport, Viewport::DEFAULT);
        assert_eq!(
            demo.pages[0].history.undo_len(),
            0,
            "navigation and reset are not undoable"
        );
        assert!(!demo.can_undo());

        // Ink stays undoable, and undoing it never moves the camera.
        let baseline = demo.object_count();
        for index in 0..24 {
            let t = index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * t;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 420.0 + (t * 0.5).sin() * 40.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        assert_eq!(demo.object_count(), baseline + 1);
        assert_eq!(demo.pages[0].history.undo_len(), 1, "only the stroke");
        demo.pan(50.0, 0.0);
        let camera = demo.camera();
        assert!(demo.undo());
        assert_eq!(demo.object_count(), baseline, "undo removes the stroke");
        assert_eq!(demo.camera(), camera, "undo never moves the camera");
    }

    #[test]
    fn pen_settings_shape_new_strokes() {
        let mut demo = Demo::new(800.0, 600.0);
        demo.set_pen(10, 120, 220, 255, 6.0);
        for index in 0..24 {
            let t = index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * t;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 420.0 + (t * 0.5).sin() * 40.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        let stroke = demo.pages[0]
            .page
            .scene
            .objects()
            .iter()
            .find(|object| object.name.as_deref() == Some("Ink stroke"))
            .expect("stroke object");
        assert_eq!(stroke.style.strokes[0].width, 6.0);
        assert_eq!(
            stroke.style.strokes[0].paint,
            Paint::Solid(Rgba8::new(10, 120, 220, 255))
        );

        // Out-of-range channels clamp; a non-finite width falls back.
        demo.set_pen(300, 10, 10, 300, f64::NAN);
        demo.samples[0] = 400.0;
        demo.samples[1] = 300.0;
        demo.samples[2] = 0.7;
        assert!(demo.submit_stroke(1));
        let dot = demo.pages[0]
            .page
            .scene
            .objects()
            .iter()
            .find(|object| object.name.as_deref() == Some("Tap dot"))
            .expect("dot object");
        assert_eq!(
            dot.style.fills[0].paint,
            Paint::Solid(Rgba8::new(255, 10, 10, 255))
        );
    }

    #[test]
    fn bucket_fill_lands_under_the_tapped_outline_and_undoes() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // A closed square outline in world space; the default camera maps
        // world (0, 0) to surface (400, 300).
        let mut outline = ink_geometry::Path::new();
        outline.push_rect(&Rect::new(-50.0, -50.0, 100.0, 100.0));
        demo.pages[0]
            .page
            .scene
            .insert(VectorObject::new_path(outline).with_name("Outline"));
        demo.set_pen(20, 90, 200, 120, 3.0);

        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        let objects = demo.pages[0].page.scene.objects();
        assert_eq!(objects.len(), 2, "outline plus its fill");
        let fill = objects
            .iter()
            .find(|object| object.name.as_deref() == Some("Shape fill"))
            .expect("fill object");
        assert_eq!(fill.z_index, -1, "directly below the outline");
        assert_eq!(
            fill.style.fills[0].paint,
            Paint::Solid(Rgba8::new(20, 90, 200, 120)),
            "the fill carries the pen color and its alpha"
        );
        assert!(fill.style.strokes.is_empty(), "a fill is borderless");
        assert_eq!(demo.pages[0].history.undo_label(), Some("Fill shape"));
        assert!(demo.undo());
        assert_eq!(demo.object_count(), 1, "undo removes the fill");

        // A tap on empty paper changes nothing and records nothing.
        assert!(!demo.fill_at(Vec2::new(50.0, 50.0)));
        assert!(!demo.fill_at(Vec2::new(f64::NAN, 300.0)));
        assert_eq!(demo.object_count(), 1);
        assert_eq!(demo.pages[0].history.undo_len(), 0);
    }

    #[test]
    fn fill_variants_paint_pen_character_gradients() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        let mut outline = ink_geometry::Path::new();
        outline.push_rect(&Rect::new(-50.0, -50.0, 100.0, 100.0));
        demo.pages[0]
            .page
            .scene
            .insert(VectorObject::new_path(outline).with_name("Outline"));
        demo.set_pen(20, 90, 200, 255, 3.0);
        let ink = Rgba8::new(20, 90, 200, 255);
        let fill_object = |demo: &Demo| {
            demo.pages[0]
                .page
                .scene
                .objects()
                .iter()
                .find(|object| object.name.as_deref() == Some("Shape fill"))
                .cloned()
                .expect("fill object")
        };

        // Variant 1: diagonal ramp from the ink toward white across the
        // shape's object-space bounds (brush / pencil sheen).
        demo.set_fill_variant(1);
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        let fill = fill_object(&demo);
        let Paint::LinearGradient(gradient) = &fill.style.fills[0].paint else {
            panic!("variant 1 must paint a linear gradient");
        };
        assert_eq!(gradient.stops[0].color, ink);
        assert!(
            gradient.stops[1].color.r > ink.r,
            "second stop fades to white"
        );
        assert_eq!((gradient.start.x, gradient.start.y), (-50.0, -50.0));
        assert_eq!((gradient.end.x, gradient.end.y), (50.0, 50.0));
        assert!(demo.undo());

        // Variant 2: radial wash, light center fading to the ink at the
        // half-width (charcoal feel).
        demo.set_fill_variant(2);
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        let fill = fill_object(&demo);
        let Paint::RadialGradient(gradient) = &fill.style.fills[0].paint else {
            panic!("variant 2 must paint a radial gradient");
        };
        assert_eq!(gradient.start, Vec2::ZERO, "centered on the square");
        assert_eq!(
            gradient.end.x - gradient.start.x,
            50.0,
            "radius = half width"
        );
        assert_eq!(gradient.stops[1].color, ink);
        assert!(demo.undo());

        // Out-of-range variants clamp to the radial wash; 0 is solid again.
        demo.set_fill_variant(9);
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        assert!(matches!(
            fill_object(&demo).style.fills[0].paint,
            Paint::RadialGradient(_)
        ));
        demo.set_fill_variant(0);
        assert!(demo.undo());
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        assert_eq!(fill_object(&demo).style.fills[0].paint, Paint::Solid(ink));
    }

    #[test]
    fn erasing_a_filled_shape_carves_only_the_swept_band_and_undoes() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // Same outline + bucket fill as the fill test: a 100×100 world
        // square centered on the default camera's screen point (400, 300).
        let mut outline = ink_geometry::Path::new();
        outline.push_rect(&Rect::new(-50.0, -50.0, 100.0, 100.0));
        demo.pages[0]
            .page
            .scene
            .insert(VectorObject::new_path(outline).with_name("Outline"));
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        let objects = demo.pages[0].page.scene.objects();
        assert_eq!(objects.len(), 2);
        let fill_index = objects
            .iter()
            .position(|object| object.name.as_deref() == Some("Shape fill"))
            .expect("fill object");
        let full_bounds = objects[fill_index].path.bounds().expect("fill has bounds");
        let full_area = full_bounds.w * full_bounds.h;

        // A vertical sweep through the fill's left third (world x = -40).
        for index in 0..8 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 360.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 240.0 + 20.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.erase(8));
        let objects = demo.pages[0].page.scene.objects();
        assert_eq!(objects.len(), 2, "a carve edits the fill, it adds none");
        assert_eq!(objects[fill_index].name.as_deref(), Some("Shape fill"));
        let carved_bounds = objects[fill_index]
            .path
            .bounds()
            .expect("carved fill has bounds");
        assert!(
            carved_bounds.w * carved_bounds.h < full_area,
            "the swept band was removed from the fill"
        );
        assert_eq!(objects[fill_index].z_index, -1, "the carve keeps z-order");
        assert_eq!(demo.pages[0].history.undo_label(), Some("Erase objects"));

        assert!(demo.undo());
        let objects = demo.pages[0].page.scene.objects();
        assert_eq!(objects.len(), 2, "undo restores the fill object");
        assert_eq!(
            objects[fill_index]
                .path
                .bounds()
                .map(|b| (b.x, b.y, b.w, b.h)),
            Some((full_bounds.x, full_bounds.y, full_bounds.w, full_bounds.h)),
            "the untouched full rectangle is back exactly"
        );
        assert!(demo.redo());
        let objects = demo.pages[0].page.scene.objects();
        assert!(
            objects[fill_index].path.bounds().map(|b| b.w * b.h) < Some(full_area),
            "redo carves the band again"
        );
    }

    #[test]
    fn bucket_fill_follows_the_camera_across_zoom_and_pan() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // Square outline spanning world (-50..50, -50..50) around the origin.
        let mut outline = ink_geometry::Path::new();
        outline.push_rect(&Rect::new(-50.0, -50.0, 100.0, 100.0));
        demo.pages[0]
            .page
            .scene
            .insert(VectorObject::new_path(outline).with_name("Outline"));

        // Zoomed far in (8x on the surface center: the world origin stays
        // under the anchor at surface (400, 300)).
        demo.zoom_at(8.0, 400.0, 300.0);
        assert!(demo.camera().0 > 7.0, "zoomed in");
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        assert_eq!(demo.object_count(), 2);
        assert!(demo.undo());

        // Panning moves the shape on screen; the tap must track it. After
        // panning by (60, -25) screen px, world (0, 0) sits at (460, 275).
        demo.pan(60.0, -25.0);
        assert!(demo.fill_at(Vec2::new(460.0, 275.0)));
        assert_eq!(demo.object_count(), 2);
        assert!(demo.undo());

        // Zoomed far out: the square is only ~12 screen px wide per side.
        // The center still hits; a tap 30 px off-center is world >50 and
        // must miss cleanly.
        demo.reset_view();
        demo.zoom_at(0.12, 400.0, 300.0);
        assert!(demo.camera().0 < 0.2, "zoomed out");
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        assert!(demo.undo());
        assert!(
            !demo.fill_at(Vec2::new(430.0, 300.0)),
            "off the shrunken shape"
        );
        assert_eq!(demo.pages[0].history.undo_len(), 0, "miss records nothing");
    }

    #[test]
    fn loops_drawn_at_deep_zoom_stay_fillable_when_zoomed_out() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // Simulate a small freehand loop committed while zoomed in: world
        // radius ~0.2 units (1.6 screen px when later viewed at 8x-out).
        let dot = VectorObject::new_path(ellipse_path(Vec2::new(0.0, 0.0), 0.2, 0.2))
            .with_name("Tiny loop");
        demo.pages[0].page.scene.insert(dot);

        // At the default camera the shape is sub-pixel, but a bucket tap
        // mapped onto its world center must still find it.
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        let objects = demo.pages[0].page.scene.objects();
        let fill = objects
            .iter()
            .find(|object| object.name.as_deref() == Some("Shape fill"))
            .expect("tiny loop filled");
        assert_eq!(fill.z_index, 0 - 1, "under the outline");

        // And a point a few world units away (well outside 0.2 radius)
        // misses rather than matching the coarse-curve approximation.
        assert!(!demo.fill_at(Vec2::new(410.0, 300.0)));
    }

    #[test]
    fn pen_style_shapes_the_committed_stroke() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // Butt caps, a 6/4 dash and a wide smoothing window.
        demo.set_pen_style(0, 6.0, 4.0, 9, 0.7);
        for index in 0..24 {
            let t = index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * t;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 420.0 + (t * 0.5).sin() * 40.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        let stroke = &demo.pages[0].page.scene.objects()[0];
        assert_eq!(stroke.style.strokes[0].cap, LineCap::Butt);
        assert_eq!(stroke.style.strokes[0].dash, vec![6.0, 4.0]);

        // Unknown cap, non-finite dash and out-of-range numbers restore
        // the defaults.
        demo.set_pen_style(9, f64::NAN, 4.0, 0, 2.0);
        for index in 0..24 {
            let t = index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE] = 300.0 + 9.0 * t;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = 200.0 + (t * 0.5).sin() * 40.0;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
        assert!(demo.submit_stroke(24));
        let stroke = &demo.pages[0].page.scene.objects()[1];
        assert_eq!(stroke.style.strokes[0].cap, LineCap::Round);
        assert!(stroke.style.strokes[0].dash.is_empty(), "dash disabled");
    }

    #[test]
    fn pages_add_select_and_remove_keep_one_active_page() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        assert_eq!(demo.page_count(), 1);
        assert_eq!(demo.active_page(), 0);
        assert_eq!(demo.object_count(), 0);

        assert_eq!(demo.add_page(), 2);
        assert_eq!(demo.add_page(), 3);
        assert_eq!(demo.active_page(), 2, "a new page becomes active");
        assert_eq!(demo.object_count(), 0, "new pages start blank");

        assert!(
            !demo.select_page(2),
            "re-selecting the active page is a no-op"
        );
        assert!(!demo.select_page(9), "out-of-range selections are rejected");
        assert!(demo.select_page(0));
        assert_eq!(demo.active_page(), 0);
        assert!(demo.select_page(2));
        assert_eq!(demo.active_page(), 2);

        assert_eq!(
            demo.remove_page(0),
            2,
            "removing a page before the active one"
        );
        assert_eq!(demo.active_page(), 1, "active index follows the removal");
        assert_eq!(demo.remove_page(1), 1, "the active last page is removed");
        assert_eq!(
            demo.active_page(),
            0,
            "active index clamps to the new last page"
        );
        assert_eq!(demo.remove_page(0), 0, "the last page is never removed");
        assert_eq!(demo.page_count(), 1);
    }

    #[test]
    fn thumbnails_render_any_page_without_touching_the_main_frame() {
        let mut demo = Demo::new(800.0, 600.0);
        let main_len = demo.frame.len();
        let main_triangles = demo.frame[1];
        assert_ne!(demo.thumb(0, 96.0, 128.0), 0);
        assert!(demo.thumb[1] > 0, "showcase page renders in the thumbnail");
        assert_eq!(demo.frame.len(), main_len, "the main frame is untouched");
        assert_eq!(demo.frame[1], main_triangles);

        demo.add_page();
        assert_ne!(demo.thumb(1, 96.0, 128.0), 0);
        assert_eq!(demo.thumb[0], 0, "a blank page has no geometry");
        assert_eq!(demo.thumb[1], 0);

        assert_eq!(demo.thumb(9, 96.0, 128.0), 0, "out-of-range index");
        assert_eq!(demo.thumb(0, f64::NAN, 128.0), 0, "invalid size");
    }

    #[test]
    fn camera_reports_the_active_viewport() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        assert_eq!(demo.camera(), (1.0, 0.0, 0.0));
        demo.pan(10.0, 5.0);
        assert_eq!(demo.camera(), (1.0, -10.0, -5.0), "pan inverts the delta");
        demo.zoom_at(2.0, 400.0, 300.0);
        assert!((demo.camera().0 - 2.0).abs() < 1e-12);
        demo.reset_view();
        assert_eq!(demo.camera(), (1.0, 0.0, 0.0));
    }

    #[test]
    fn blank_session_starts_empty() {
        let demo = Demo::new_blank(640.0, 480.0);
        assert_eq!(demo.page_count(), 1);
        assert_eq!(demo.object_count(), 0);
        assert_eq!(demo.frame.len(), 2, "empty header only");
        assert_eq!(demo.frame[0], 0);
        assert_eq!(demo.frame[1], 0);
    }

    #[test]
    fn export_pdf_wraps_a_valid_vector_document() {
        let mut demo = Demo::new_blank(640.0, 480.0);
        assert_ne!(demo.export_pdf(), 0);
        let len = u32::from_le_bytes(demo.export[..4].try_into().unwrap()) as usize;
        let pdf = &demo.export[4..4 + len];
        assert!(pdf.starts_with(b"%PDF-1.7"), "a PDF header is written");
        assert!(
            pdf.windows(6).any(|w| w == b"%%EOF\n"),
            "the PDF is terminated"
        );
    }

    #[test]
    fn thumb_fit_frames_any_page_and_rejects_bad_index() {
        let mut demo = Demo::new(800.0, 600.0); // showcase page has content
        assert_ne!(demo.thumb_fit(0, 256.0, 256.0), 0);
        assert_eq!(demo.thumb_fit(9, 256.0, 256.0), 0, "out of range");
        assert_ne!(demo.content_bounds(0), 0);
        assert_eq!(demo.bounds.len(), 4);
        assert!(demo.bounds.iter().all(|&value| value.is_finite()));
        assert!(demo.bounds[2] > 0.0, "the showcase page has width");
    }

    #[test]
    fn thumb_fit_rect_frames_explicit_world_bounds() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // A blank page has no scene bounds, yet an explicit frame (placed
        // images unioned in by the shell) still plans a full frame.
        assert_ne!(
            demo.thumb_fit_rect(0, 128.0, 128.0, Some(Rect::new(-40.0, -30.0, 80.0, 60.0))),
            0
        );
        assert_eq!(
            demo.thumb_fit_rect(9, 128.0, 128.0, Some(Rect::new(0.0, 0.0, 10.0, 10.0))),
            0,
            "out of range"
        );
        // Degenerate frames fall back to the page's own content bounds.
        assert_ne!(
            demo.thumb_fit_rect(0, 128.0, 128.0, Some(Rect::new(0.0, 0.0, 0.0, 5.0))),
            0
        );
        assert_ne!(demo.thumb_fit_rect(0, 128.0, 128.0, None), 0);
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
        ink_demo_gesture_end();
        assert_eq!(ink_demo_can_undo(), 0, "navigation is not undoable");
        assert_eq!(ink_demo_undo(), 0);
        assert_eq!(ink_demo_can_redo(), 0);
        assert!(ink_demo_object_count() >= 4);
        assert_ne!(ink_demo_export_ptr(), 0);
        assert!((ink_demo_zoom_level() - 1.0).abs() < 1e-12);

        assert_eq!(ink_demo_init_blank(320.0, 240.0), 1);
        assert_eq!(ink_demo_page_count(), 1);
        assert_eq!(ink_demo_object_count(), 0);
        ink_demo_set_pen(255, 0, 0, 255, 3.0);
        ink_demo_set_pen_style(1, 0.0, 0.0, 5, 1.0);
        ink_demo_set_eraser(24.0);
        assert_eq!(
            ink_demo_fill(10.0, 10.0),
            0,
            "blank paper holds no closed shape"
        );
        assert_eq!(ink_demo_erase_submit(0), 0, "an empty erase is a no-op");
        assert_eq!(ink_demo_page_add(), 2);
        assert_eq!(ink_demo_active_page(), 1);
        assert_eq!(ink_demo_page_select(0), 1);
        assert_eq!(ink_demo_page_select(9), 0);
        assert_eq!(ink_demo_page_remove(1), 1);
        assert_eq!(ink_demo_page_remove(0), 0, "the last page is protected");
        assert_ne!(ink_demo_thumb(0, 64.0, 96.0), 0);
        assert_eq!(ink_demo_thumb(9, 64.0, 96.0), 0);
        assert_ne!(ink_demo_thumb_fit(0, 128.0, 128.0), 0);
        assert_eq!(ink_demo_thumb_fit(9, 128.0, 128.0), 0);
        assert_ne!(
            ink_demo_thumb_fit_rect(0, 64.0, 64.0, -10.0, -10.0, 20.0, 20.0),
            0
        );
        assert_eq!(
            ink_demo_thumb_fit_rect(9, 64.0, 64.0, 0.0, 0.0, 1.0, 1.0),
            0
        );
        ink_demo_set_fill_variant(1);
        ink_demo_set_fill_variant(0);
        assert_ne!(ink_demo_export_pdf(), 0);
        assert_ne!(ink_demo_page_bounds(0), 0);
        assert_eq!(ink_demo_layer_count(), 1, "a fresh page has one layer");
        assert_eq!(ink_demo_layer_add(), 2);
        assert_eq!(ink_demo_layer_active(), 1, "the new layer is active");
        assert_eq!(ink_demo_layer_visible(0), 1);
        assert_eq!(ink_demo_layer_select(0), 1);
        assert_eq!(ink_demo_layer_select(9), 0, "unknown layer");
        assert_eq!(ink_demo_layer_set_visible(0, 0), 1);
        assert_eq!(ink_demo_layer_active(), 1, "spotlight left the hidden row");
        assert_eq!(ink_demo_layer_set_visible(1, 0), 0, "one layer must stay");
        assert_eq!(ink_demo_layer_move(0, 1), 1);
        assert_eq!(ink_demo_layer_remove(0), 1);
        assert_eq!(ink_demo_layer_remove(0), 0, "the last layer is protected");
        assert!((ink_demo_camera_zoom() - 1.0).abs() < 1e-12);
        assert_eq!(ink_demo_camera_x(), 0.0);
        assert_eq!(ink_demo_camera_y(), 0.0);
    }

    /// One straight 12-sample horizontal stroke at surface `y`, staged but
    /// not submitted (layer tests).
    fn stage(demo: &mut Demo, y: f64) {
        for index in 0..12 {
            demo.samples[index * FLOATS_PER_SAMPLE] = 250.0 + 20.0 * index as f64;
            demo.samples[index * FLOATS_PER_SAMPLE + 1] = y;
            demo.samples[index * FLOATS_PER_SAMPLE + 2] = 0.5;
        }
    }

    #[test]
    fn strokes_land_in_the_active_layer_band() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        stage(&mut demo, 200.0);
        assert!(demo.submit_stroke(12));
        assert!(demo.pages[0].page.scene.objects()[0].z_index < LAYER_BAND);

        assert_eq!(demo.add_layer(), 2);
        assert_eq!(demo.active_layer(), 1, "the new layer receives ink");
        stage(&mut demo, 300.0);
        assert!(demo.submit_stroke(12));
        assert!(
            demo.pages[0]
                .page
                .scene
                .objects()
                .iter()
                .any(|object| object.z_index >= LAYER_BAND),
            "new ink stamps the active band"
        );
    }

    #[test]
    fn hidden_layers_vanish_from_frame_fill_and_erase() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        // A closed square outline with a bucket fill, both in layer 0.
        let mut outline = ink_geometry::Path::new();
        outline.push_rect(&Rect::new(-50.0, -50.0, 100.0, 100.0));
        demo.pages[0]
            .page
            .scene
            .insert(VectorObject::new_path(outline).with_name("Outline"));
        assert!(demo.fill_at(Vec2::new(400.0, 300.0)));
        demo.rebuild_frame();
        assert!(demo.frame[1] > 0, "layer 0 ink renders");

        assert_eq!(demo.add_layer(), 2);
        assert!(demo.set_layer_visible(0, false));
        assert_eq!(demo.frame[1], 0, "hidden ink leaves the frame");
        assert_eq!(demo.active_layer(), 1, "the spotlight survived the hide");
        assert!(
            !demo.fill_at(Vec2::new(400.0, 300.0)),
            "hidden ink is not fillable"
        );
        stage(&mut demo, 300.0);
        assert!(!demo.erase(12), "hidden ink is not erasable");
        assert_eq!(demo.object_count(), 2, "nothing was touched");
        assert!(
            !demo.set_layer_visible(1, false),
            "the last visible layer refuses to hide"
        );

        assert!(demo.set_layer_visible(0, true));
        assert!(demo.frame[1] > 0, "showing the layer brings the ink back");
    }

    #[test]
    fn layer_reorder_and_removal_reband_the_scene() {
        let mut demo = Demo::new_blank(800.0, 600.0);
        stage(&mut demo, 200.0);
        assert!(demo.submit_stroke(12));
        assert_eq!(demo.add_layer(), 2);
        stage(&mut demo, 300.0);
        assert!(demo.submit_stroke(12));
        stage(&mut demo, 340.0);
        assert!(demo.submit_stroke(12));
        let zs = |demo: &Demo| -> Vec<i64> {
            demo.pages[0]
                .page
                .scene
                .objects()
                .iter()
                .map(|object| object.z_index)
                .collect()
        };
        assert_eq!(zs(&demo), vec![1, LAYER_BAND + 1, LAYER_BAND + 2]);

        assert!(demo.move_layer(0, 1));
        assert_eq!(demo.active_layer(), 0, "the spotlight followed its layer");
        assert_eq!(zs(&demo), vec![1, 2, LAYER_BAND + 1], "the bands swapped");

        assert_eq!(demo.remove_layer(1), 1, "the top band's ink goes with it");
        assert!(
            zs(&demo).iter().all(|z| *z < LAYER_BAND),
            "remaining ink re-bands down"
        );
        assert_eq!(demo.remove_layer(0), 0, "the last layer is never removed");
        assert!(!demo.move_layer(0, -1), "moving off the stack is rejected");
        assert!(!demo.select_layer(9), "unknown layers are rejected");
    }
}
