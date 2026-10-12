//! End-to-end frame planning tests over the renderer interface (E2-T4).
//!
//! These exercise the headless pipeline — cull → tessellate → batch — on
//! deterministic testkit scenes and pin the invariants the shells and the
//! benchmark harness (E2-T7) rely on: statistics add up, culling never
//! reorders or leaks painter order, identical input yields identical
//! plans, and thousands of objects plan within a generous budget.

use std::time::Duration;

use ink_core::testkit::random_page;
use ink_core::{NotebookId, ObjectId, Page, Style, VectorObject, Viewport};
use ink_geometry::{Affine, Path, Rect, Rgba8, Vec2};
use ink_rendering::{FrameObserver, FrameRenderer, FrameStats, RenderPlan, SurfaceSize};

fn surface() -> SurfaceSize {
    SurfaceSize::new(800.0, 600.0)
}

fn rect_object(x: f64, y: f64, z_index: i64, color: Rgba8) -> VectorObject {
    let mut path = Path::new();
    path.push_rect(&Rect::new(0.0, 0.0, 40.0, 40.0));
    let mut object = VectorObject::new_path(path);
    object.transform = Affine::translation(x, y);
    object.style = Style::filled(color);
    object.z_index = z_index;
    object
}

/// Object ids in plan order across batches (the order they will be drawn).
fn batched_ids(plan: &RenderPlan) -> Vec<ObjectId> {
    plan.batches
        .iter()
        .flat_map(|b| b.object_ids.iter().copied())
        .collect()
}

/// Statistics must be internally consistent for any plan.
fn assert_stats_consistent(plan: &RenderPlan, total: usize) {
    assert_eq!(plan.stats.total_objects, total);
    assert_eq!(
        plan.stats.submitted_objects + plan.stats.culled_objects,
        total,
        "every object is either submitted or culled"
    );
    assert_eq!(plan.stats.batches, plan.batches.len());
    assert_eq!(
        plan.stats.triangles,
        plan.batches.iter().map(|b| b.mesh.triangle_count()).sum()
    );
    assert_eq!(
        plan.stats.vertices,
        plan.batches.iter().map(|b| b.mesh.vertices.len()).sum()
    );
    assert!(plan.stats.total_time >= plan.stats.tessellation_time);
}

/// Batched ids must appear in scene paint order (a subsequence, in order).
fn assert_painter_order(page: &Page, plan: &RenderPlan) {
    let paint_order: Vec<ObjectId> = page.scene.objects().iter().map(|o| o.id).collect();
    let mut cursor = 0usize;
    for id in batched_ids(plan) {
        let found = paint_order[cursor..]
            .iter()
            .position(|p| *p == id)
            .unwrap_or_else(|| panic!("batched id {id:?} is out of paint order"));
        cursor += found + 1;
    }
}

#[derive(Default)]
struct Collector {
    frames: Vec<FrameStats>,
}

impl FrameObserver for Collector {
    fn on_frame(&mut self, stats: &FrameStats) {
        self.frames.push(*stats);
    }
}

#[test]
fn full_scene_plans_with_consistent_metrics_and_notifies_observers() {
    let mut page = random_page(NotebookId::from_bytes([7; 16]), 42, 200, 1000.0, false);
    page.viewport = Viewport::new(Vec2::ZERO, 0.5); // ~1600×1200 world units visible
    let renderer = FrameRenderer::default();

    let mut collector = Collector::default();
    let plan = renderer.plan_observed(&page, surface(), &mut collector);

    assert_stats_consistent(&plan, 200);
    assert!(
        plan.stats.submitted_objects > 0,
        "scene must render something"
    );
    assert!(plan.stats.triangles > 0 && plan.stats.batches >= 1);
    assert!(plan.stats.fill_meshes + plan.stats.stroke_meshes > 0);
    assert_painter_order(&page, &plan);
    assert_eq!(collector.frames.len(), 1, "observer sees exactly one frame");
    assert_eq!(collector.frames[0], plan.stats);
}

#[test]
fn culling_drops_only_offscreen_ids_and_preserves_painter_order() {
    let mut page = Page::new(NotebookId::from_bytes([3; 16]), "Culling");
    let visible_a = rect_object(-20.0, -20.0, 0, Rgba8::rgb(200, 0, 0));
    let culled_a = rect_object(50_000.0, 0.0, 1, Rgba8::rgb(0, 200, 0));
    let visible_b = rect_object(60.0, 40.0, 2, Rgba8::rgb(200, 0, 0));
    let culled_b = rect_object(-80_000.0, 12_000.0, 3, Rgba8::rgb(0, 0, 200));
    for object in [&visible_a, &culled_a, &visible_b, &culled_b] {
        page.scene.insert(object.clone());
    }

    let plan = FrameRenderer::default().plan(&page, surface());
    assert_stats_consistent(&plan, 4);
    assert_eq!(plan.stats.culled_objects, 2);
    assert_eq!(plan.stats.submitted_objects, 2);

    let ids = batched_ids(&plan);
    assert!(ids.contains(&visible_a.id) && ids.contains(&visible_b.id));
    assert!(!ids.contains(&culled_a.id) && !ids.contains(&culled_b.id));
    assert_painter_order(&page, &plan);
}

#[test]
fn unpaintable_objects_count_as_culled_not_submitted() {
    let mut page = Page::new(NotebookId::from_bytes([4; 16]), "Empty style");
    let invisible = {
        let mut object = rect_object(0.0, 0.0, 0, Rgba8::BLACK);
        object.style = Style::empty();
        object
    };
    let painted = rect_object(10.0, 10.0, 1, Rgba8::BLACK);
    page.scene.insert(invisible.clone());
    page.scene.insert(painted.clone());

    let plan = FrameRenderer::default().plan(&page, surface());
    assert_stats_consistent(&plan, 2);
    assert_eq!(plan.stats.submitted_objects, 1);
    assert_eq!(
        plan.stats.culled_objects, 1,
        "nothing to paint counts as culled"
    );
    assert_eq!(batched_ids(&plan), vec![painted.id]);
}

#[test]
fn identical_inputs_produce_identical_plans() {
    let mut page = random_page(NotebookId::from_bytes([9; 16]), 7, 120, 2_000.0, true);
    page.viewport = Viewport::new(Vec2::new(10.0, -5.0), 0.25);
    let renderer = FrameRenderer::default();

    let first = renderer.plan(&page, SurfaceSize::new(1024.0, 768.0));
    let second = renderer.plan(&page, SurfaceSize::new(1024.0, 768.0));
    assert_eq!(
        first.batches, second.batches,
        "identical input must produce byte-identical draw data"
    );
}

#[test]
fn thousands_of_objects_plan_within_a_generous_budget() {
    let mut page = random_page(NotebookId::from_bytes([5; 16]), 99, 1_500, 4_000.0, false);
    page.viewport = Viewport::new(Vec2::ZERO, 0.1); // nearly the whole scene visible

    let plan = FrameRenderer::default().plan(&page, surface());
    assert_stats_consistent(&plan, 1_500);
    assert!(
        plan.stats.submitted_objects > 500,
        "expected most objects visible, got {}",
        plan.stats.submitted_objects
    );
    assert!(
        plan.stats.total_time < Duration::from_secs(15),
        "planning took {:?}",
        plan.stats.total_time
    );
}
