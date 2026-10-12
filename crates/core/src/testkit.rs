//! Deterministic generators for tests and benchmarks (feature `testkit`).
//!
//! Everything here is seeded and reproducible: the same seed yields the
//! same geometry and styles on every platform and build, which is what
//! makes the benchmark baselines and golden file tests meaningful. Object
//! ids are real UUIDs (unique per run, like production) and are therefore
//! the one field that differs between two generations of the same seed.

use ink_geometry::{Affine, Path, Rgba8, Vec2, XorShift64};

use crate::ids::NotebookId;
use crate::notebook::Page;
use crate::scene::Scene;
use crate::style::{Fill, Gradient, GradientStop, Paint, Stroke, Style};
use crate::vector::VectorObject;

/// A random opaque color.
pub fn random_color(rng: &mut XorShift64) -> Rgba8 {
    Rgba8::rgb(
        rng.below(256) as u8,
        rng.below(256) as u8,
        rng.below(256) as u8,
    )
}

fn random_linear_gradient(rng: &mut XorShift64, extent: f64) -> Gradient {
    Gradient {
        stops: vec![
            GradientStop::new(0.0, random_color(rng)),
            GradientStop::new(0.5, random_color(rng)),
            GradientStop::new(1.0, random_color(rng)),
        ],
        start: Vec2::new(rng.range(-extent, extent), rng.range(-extent, extent)),
        end: Vec2::new(rng.range(-extent, extent), rng.range(-extent, extent)),
    }
}

fn random_style(rng: &mut XorShift64, extent: f64) -> Style {
    match rng.below(4) {
        0 => Style::filled(random_color(rng)),
        1 => Style::stroked(random_color(rng), rng.range(0.5, 8.0)),
        2 => Style::filled_and_stroked(random_color(rng), random_color(rng), rng.range(0.5, 4.0)),
        _ => {
            let mut style = Style::empty();
            style.fills.push(Fill::solid(random_color(rng)));
            style.fills.push(Fill {
                paint: Paint::LinearGradient(random_linear_gradient(rng, extent)),
                opacity: 0.5,
                fill_rule: crate::style::FillRule::EvenOdd,
            });
            style
                .strokes
                .push(Stroke::solid(random_color(rng), rng.range(0.5, 3.0)));
            style
        }
    }
}

fn random_path(rng: &mut XorShift64, cx: f64, cy: f64, size: f64) -> Path {
    let mut path = Path::new();
    match rng.below(4) {
        0 => {
            // Rectangle-ish.
            let w = size * rng.range(0.5, 2.0);
            let h = size * rng.range(0.5, 2.0);
            path.move_to(Vec2::new(cx, cy));
            path.line_to(Vec2::new(cx + w, cy));
            path.line_to(Vec2::new(cx + w, cy + h));
            path.line_to(Vec2::new(cx, cy + h));
            path.close();
        }
        1 => {
            // Ellipse.
            path.push_ellipse(
                Vec2::new(cx, cy),
                size * rng.range(0.5, 2.0),
                size * rng.range(0.5, 2.0),
            );
        }
        2 => {
            // Open polyline.
            let n = 3 + rng.below(10) as usize;
            path.move_to(Vec2::new(cx, cy));
            for _ in 0..n {
                path.line_to(Vec2::new(
                    cx + rng.range(-size * 3.0, size * 3.0),
                    cy + rng.range(-size * 3.0, size * 3.0),
                ));
            }
        }
        _ => {
            // Cubic blob.
            path.move_to(Vec2::new(cx, cy));
            for _ in 0..3 {
                path.cubic_to(
                    Vec2::new(
                        cx + rng.range(-size * 2.0, size * 2.0),
                        cy + rng.range(-size * 2.0, size * 2.0),
                    ),
                    Vec2::new(
                        cx + rng.range(-size * 2.0, size * 2.0),
                        cy + rng.range(-size * 2.0, size * 2.0),
                    ),
                    Vec2::new(cx + rng.range(-size, size), cy + rng.range(-size, size)),
                );
            }
            path.close();
        }
    }
    path
}

/// One random object with a deterministic z-index.
#[must_use]
pub fn random_object(
    rng: &mut XorShift64,
    z_index: i64,
    extent: f64,
    extreme: bool,
) -> VectorObject {
    // A small share of objects is placed at extreme far-from-origin
    // coordinates to exercise floating-origin handling end to end.
    let bias = if extreme && rng.chance(0.1) { 1e9 } else { 0.0 };
    let cx = bias + rng.range(-extent, extent);
    let cy = rng.range(-extent, extent);
    let size = rng.range(2.0, 40.0);
    let mut obj = VectorObject::new_path(random_path(rng, cx, cy, size));
    obj.transform = if rng.chance(0.3) {
        Affine::translation(-cx, -cy)
            .compose(&Affine::rotation(
                rng.range(-std::f64::consts::PI, std::f64::consts::PI),
            ))
            .compose(&Affine::translation(cx, cy))
    } else {
        Affine::IDENTITY
    };
    obj.style = random_style(rng, extent);
    obj.z_index = z_index;
    if rng.chance(0.1) {
        obj.name = Some(format!("object-{z_index}"));
    }
    obj
}

/// A deterministic scene with `object_count` objects within `extent` world
/// units. When `extreme` is true, roughly 10% of objects sit ~1e9 units from
/// the origin.
#[must_use]
pub fn random_scene(seed: u64, object_count: usize, extent: f64, extreme: bool) -> Scene {
    let mut rng = XorShift64::new(seed);
    let mut objects = Vec::with_capacity(object_count);
    for i in 0..object_count {
        objects.push(random_object(&mut rng, i as i64, extent, extreme));
    }
    Scene::from_objects(objects)
}

/// A deterministic page carrying a random scene.
#[must_use]
pub fn random_page(
    notebook_id: NotebookId,
    seed: u64,
    object_count: usize,
    extent: f64,
    extreme: bool,
) -> Page {
    let mut page = Page::new(notebook_id, format!("Generated page {seed}"));
    page.scene = random_scene(seed, object_count, extent, extreme);
    let mut rng = XorShift64::new(seed ^ 0xA5A5);
    page.viewport = crate::viewport::Viewport::new(
        Vec2::new(rng.range(-extent, extent), rng.range(-extent, extent)),
        rng.range(0.1, 8.0),
    );
    page
}

/// A deterministic notebook with `page_count` registered (but not persisted)
/// pages, useful as a structural fixture.
#[must_use]
pub fn random_notebook(title: &str, page_count: usize) -> crate::notebook::Notebook {
    let mut notebook = crate::notebook::Notebook::new(title);
    for i in 0..page_count {
        let page = Page::new(notebook.id, format!("Page {i}"));
        let _ = notebook.add_page(&page);
    }
    notebook
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_is_deterministic() {
        // Object ids are UUIDs (unique per run, as in production); geometry,
        // styles and ordering must be identical for the same seed.
        let normalize = |mut scene: Scene| {
            for (i, obj) in scene.objects_mut().iter_mut().enumerate() {
                obj.id = crate::ids::ObjectId::from_bytes([i as u8; 16]);
            }
            scene
        };
        let a = normalize(random_scene(77, 50, 1000.0, true));
        let b = normalize(random_scene(77, 50, 1000.0, true));
        assert_eq!(a, b);
        assert_eq!(a.len(), 50);
    }

    #[test]
    fn different_seeds_differ() {
        let a = random_scene(1, 10, 100.0, false);
        let b = random_scene(2, 10, 100.0, false);
        assert_ne!(a, b);
    }

    #[test]
    fn extreme_placement_actually_occurs() {
        let scene = random_scene(9, 200, 500.0, true);
        let far = scene
            .objects()
            .iter()
            .filter(|o| o.world_bounds().is_some_and(|b| b.x.abs() > 1e8))
            .count();
        assert!(far > 0, "expected some far-from-origin objects");
    }
}
