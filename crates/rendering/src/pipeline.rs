//! The renderer interface: frame planning and backend submission (E2-T4.1).
//!
//! [`FrameRenderer`] is the headless front-end: given a [`Page`] and a
//! surface size it produces a [`RenderPlan`] — culled, tessellated, batched
//! draw data plus [`FrameStats`]. Backends ([`RendererBackend`], e.g. the
//! wgpu backend covering DX12/Metal/Vulkan/WebGPU, E2-T3) only consume
//! plans; all geometry work happens here, which keeps the backend thin and
//! the frame logic testable on any machine, GPU or not.
//!
//! Geometry pipeline per frame:
//!
//! 1. **cull** — linear scan against the visible world rect (E2-T4.4);
//! 2. **tessellate** — each fill and stroke layer of each visible object,
//!    transformed to surface pixels, with a screen-space tolerance;
//! 3. **batch** — merge consecutive meshes sharing blend mode + color.
//!
//! Scaffold limitations (tracked in the rendering refinements epic):
//! dash patterns and gradient paints render as their representative solid
//! color, and non-`Normal` blend modes batch but composite as Normal in
//! the v1 wgpu pipeline.

use std::time::Instant;

use ink_core::{BlendMode, Page, Paint, VectorObject};
use ink_geometry::Rgba8;

use crate::batch::{BatchKey, Batcher, DrawBatch};
use crate::cull;
use crate::mesh::{Mesh, vertex_color};
use crate::metrics::{FrameObserver, FrameStats};
use crate::tessellate::{self, TessellationOptions};

/// Physical size of the rendering surface, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceSize {
    /// Width in pixels.
    pub width: f64,
    /// Height in pixels.
    pub height: f64,
}

impl SurfaceSize {
    /// Creates a surface size.
    #[must_use]
    pub fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// Frame planner configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameConfig {
    /// Tessellation quality.
    pub tessellation: TessellationOptions,
    /// Whether viewport culling is enabled (tests and debugging may turn
    /// it off to render everything).
    pub cull: bool,
}

impl Default for FrameConfig {
    fn default() -> Self {
        Self {
            tessellation: TessellationOptions::default(),
            cull: true,
        }
    }
}

/// The finished draw data and statistics for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderPlan {
    /// Batches in paint order.
    pub batches: Vec<DrawBatch>,
    /// Instrumentation for this frame.
    pub stats: FrameStats,
}

/// Headless frame planner.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRenderer {
    config: FrameConfig,
}

impl FrameRenderer {
    /// Creates a planner with `config`.
    #[must_use]
    pub fn new(config: FrameConfig) -> Self {
        Self { config }
    }

    /// Active configuration.
    #[must_use]
    pub fn config(&self) -> &FrameConfig {
        &self.config
    }

    /// Mutable configuration access (quality settings, live toggles).
    pub fn config_mut(&mut self) -> &mut FrameConfig {
        &mut self.config
    }

    /// Plans one frame for `page` at `surface` size.
    ///
    /// # Panics
    /// Never: invalid geometry produces empty meshes and is skipped.
    #[must_use]
    pub fn plan(&self, page: &Page, surface: SurfaceSize) -> RenderPlan {
        self.plan_observed(page, surface, &mut NoopObserver)
    }

    /// [`FrameRenderer::plan`] with a [`FrameObserver`] notified of the
    /// finished statistics.
    pub fn plan_observed(
        &self,
        page: &Page,
        surface: SurfaceSize,
        observer: &mut dyn FrameObserver,
    ) -> RenderPlan {
        let frame_started = Instant::now();
        let mut stats = FrameStats {
            total_objects: page.scene.len(),
            ..FrameStats::default()
        };

        let visible = page
            .viewport
            .visible_world_rect(surface.width, surface.height);
        let world_to_screen = page.viewport.world_to_screen(surface.width, surface.height);

        // Stage 1: culling. The culler returns object references directly:
        // re-looking up ids through `Scene::get` (a linear scan on the
        // paint-ordered vector) would make planning quadratic at 10k objects.
        let submitted: Vec<&VectorObject> = if self.config.cull {
            let (objects, cull_stats) = cull::select_visible(&page.scene, visible);
            stats.culled_objects = cull_stats.culled;
            objects
        } else {
            page.scene.objects().iter().collect()
        };

        // Stage 2: tessellation.
        let tess_started = Instant::now();
        let mut batcher = Batcher::new();
        for object in &submitted {
            let Some((key, mesh, produced)) = self.tessellate_object(object, &world_to_screen)
            else {
                stats.culled_objects += 1;
                continue;
            };
            if produced.fill {
                stats.fill_meshes += 1;
            }
            if produced.stroke {
                stats.stroke_meshes += 1;
            }
            stats.submitted_objects += 1;
            batcher.add(key, object.id, mesh);
        }
        stats.tessellation_time = tess_started.elapsed();

        // Stage 3: batching (already accumulated; finalize).
        let batches = batcher.into_batches();
        stats.batches = batches.len();
        for batch in &batches {
            stats.vertices += batch.mesh.vertices.len();
            stats.triangles += batch.mesh.triangle_count();
        }
        stats.total_time = frame_started.elapsed();

        observer.on_frame(&stats);
        RenderPlan { batches, stats }
    }

    /// Tessellates one object: fills bottom-up, then strokes (the style
    /// stack's defined paint order). Returns `None` when nothing is
    /// paintable.
    fn tessellate_object(
        &self,
        object: &VectorObject,
        world_to_screen: &ink_geometry::Affine,
    ) -> Option<(BatchKey, Mesh, Produced)> {
        if matches!(object.kind, ink_core::ObjectKind::Group { .. }) {
            // Groups are organizational: their children are separate
            // entries in the scene and render on their own.
            return None;
        }
        if matches!(object.kind, ink_core::ObjectKind::Text { .. }) && object.path.is_empty() {
            // Text objects without generated outlines have nothing to
            // tessellate yet; outline geometry is filled by the typography
            // pipeline before rendering.
            return None;
        }
        let transform = object.transform.compose(world_to_screen);
        if !transform.is_finite() {
            return None;
        }
        let style = &object.style;
        if style.is_invisible() {
            return None;
        }
        let surface_scale = transform.scale_factor();
        let mut key: Option<BatchKey> = None;
        let mut mesh = Mesh::default();
        let mut produced = Produced::default();

        for fill in &style.fills {
            if fill.paint.is_none() || fill.opacity <= 0.0 {
                continue;
            }
            let color = representative_color(&fill.paint);
            let layer = tessellate::fill_mesh(
                &object.path,
                &transform,
                vertex_color(color, fill.opacity * style.opacity),
                fill.fill_rule,
                &self.config.tessellation,
            );
            if !layer.is_empty() {
                produced.fill = true;
                mesh.append(layer);
                key.get_or_insert(mesh_key(style.blend_mode, color));
            }
        }

        for stroke in &style.strokes {
            if stroke.paint.is_none() {
                continue;
            }
            let color = representative_color(&stroke.paint);
            let layer = tessellate::stroke_mesh(
                &object.path,
                &transform,
                stroke,
                surface_scale,
                vertex_color(color, style.opacity),
                &self.config.tessellation,
            );
            if !layer.is_empty() {
                produced.stroke = true;
                mesh.append(layer);
                key.get_or_insert(mesh_key(style.blend_mode, color));
            }
        }

        // A single object's geometry shares one batch key only when fills
        // and strokes agree on color; otherwise the batcher receives the
        // combined mesh under the first layer's key, which is acceptable
        // because each object still batches against its neighbors by the
        // key of its first layer.
        key.map(|key| (key, mesh, produced))
    }
}

/// Which layer kinds contributed geometry.
#[derive(Clone, Copy, Debug, Default)]
struct Produced {
    fill: bool,
    stroke: bool,
}

fn mesh_key(blend: BlendMode, color: Rgba8) -> BatchKey {
    BatchKey {
        blend,
        color: [color.r, color.g, color.b, color.a],
    }
}

/// The color a paint contributes to the scaffold geometry: the paint's
/// own solid color, or a representative color for gradients (first stop /
/// first mesh vertex) until the gradient pipelines land.
#[must_use]
pub fn representative_color(paint: &Paint) -> Rgba8 {
    match paint {
        Paint::None => Rgba8::BLACK,
        Paint::Solid(color) => *color,
        Paint::LinearGradient(g) | Paint::RadialGradient(g) => {
            g.stops.first().map_or(Rgba8::BLACK, |stop| stop.color)
        }
        Paint::Mesh(mesh) => mesh
            .vertices
            .first()
            .map_or(Rgba8::BLACK, |vertex| vertex.color),
    }
}

struct NoopObserver;

impl FrameObserver for NoopObserver {
    fn on_frame(&mut self, _stats: &FrameStats) {}
}

/// A platform rendering backend (E2-T4.2).
///
/// Backends receive finished [`RenderPlan`]s and are deliberately thin:
/// upload buffers, set state, draw, present. The wgpu backend implements
/// this for DX12 (Windows), Metal (macOS/iPadOS) and Vulkan/WebGPU
/// (Linux/web), which is the per-platform mapping recorded in
/// `docs/adr/0002-rendering-backend.md`.
pub trait RendererBackend {
    /// Backend-specific error type.
    type Error: std::error::Error;

    /// Uploads and draws one frame plan.
    ///
    /// # Errors
    /// Backend failures (device lost, out of memory, surface issues).
    fn submit(&mut self, plan: &RenderPlan) -> Result<(), Self::Error>;

    /// Presents the last submitted frame (no-op for offscreen backends).
    ///
    /// # Errors
    /// Backend-specific presentation failures.
    fn present(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{NotebookId, Style};
    use ink_geometry::{Path, Rect, Vec2};

    fn rect_object(x: f64, y: f64, color: Rgba8) -> VectorObject {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 40.0, 40.0));
        let mut object = VectorObject::new_path(path);
        object.transform = ink_geometry::Affine::translation(x, y);
        object.style = Style::filled(color);
        object
    }

    #[test]
    fn plan_contains_geometry_for_visible_objects() {
        let mut page = Page::new(NotebookId::from_bytes([1; 16]), "P");
        page.scene
            .insert(rect_object(-20.0, -20.0, Rgba8::rgb(255, 0, 0)));
        page.scene
            .insert(rect_object(20.0, 20.0, Rgba8::rgb(255, 0, 0)));

        let renderer = FrameRenderer::default();
        let plan = renderer.plan(&page, SurfaceSize::new(800.0, 600.0));
        assert_eq!(plan.stats.submitted_objects, 2);
        assert_eq!(plan.stats.culled_objects, 0);
        assert!(plan.stats.triangles >= 4);
        assert_eq!(plan.stats.batches, 1, "same color merges into one batch");
    }

    #[test]
    fn offscreen_objects_are_culled() {
        let mut page = Page::new(NotebookId::from_bytes([1; 16]), "P");
        page.scene.insert(rect_object(0.0, 0.0, Rgba8::BLACK));
        page.scene
            .insert(rect_object(1_000_000.0, 0.0, Rgba8::BLACK));

        let renderer = FrameRenderer::default();
        let plan = renderer.plan(&page, SurfaceSize::new(800.0, 600.0));
        assert_eq!(plan.stats.total_objects, 2);
        assert_eq!(plan.stats.submitted_objects, 1);
        assert_eq!(plan.stats.culled_objects, 1);
        assert!(plan.stats.total_time >= plan.stats.tessellation_time);
    }

    #[test]
    fn culling_can_be_disabled_for_debugging() {
        let mut page = Page::new(NotebookId::from_bytes([1; 16]), "P");
        page.scene.insert(rect_object(0.0, 0.0, Rgba8::BLACK));
        page.scene
            .insert(rect_object(1_000_000.0, 0.0, Rgba8::BLACK));
        let renderer = FrameRenderer::new(FrameConfig {
            cull: false,
            ..FrameConfig::default()
        });
        let plan = renderer.plan(&page, SurfaceSize::new(800.0, 600.0));
        assert_eq!(plan.stats.culled_objects, 0);
        assert_eq!(plan.stats.submitted_objects, 2);
    }

    #[test]
    fn representative_colors_come_from_the_paint() {
        assert_eq!(
            representative_color(&Paint::Solid(Rgba8::rgb(1, 2, 3))),
            Rgba8::rgb(1, 2, 3)
        );
        let gradient = ink_core::Gradient {
            stops: vec![
                ink_core::GradientStop::new(0.0, Rgba8::rgb(9, 9, 9)),
                ink_core::GradientStop::new(1.0, Rgba8::WHITE),
            ],
            start: Vec2::ZERO,
            end: Vec2::new(10.0, 0.0),
        };
        assert_eq!(
            representative_color(&Paint::LinearGradient(gradient)),
            Rgba8::rgb(9, 9, 9)
        );
    }
}
