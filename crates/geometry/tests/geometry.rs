//! Integration and property tests for the geometry kernel.

use ink_geometry::{Affine, Path, Rect, TileIndex, Vec2, XorShift64};
use proptest::prelude::*;

proptest! {
    /// Transforming a point through a transform and its inverse returns the
    /// original point within tolerance, even at large magnitudes.
    #[test]
    fn inverse_round_trip(
        x in -1e9f64..1e9f64,
        y in -1e9f64..1e9f64,
        tx in -1e6f64..1e6f64,
        ty in -1e6f64..1e6f64,
        angle in -std::f64::consts::PI..std::f64::consts::PI,
        scale in 0.01f64..100.0f64,
    ) {
        let m = Affine::translation(tx, ty)
            .compose(&Affine::rotation(angle))
            .compose(&Affine::scale(scale, scale));
        let inv = m.inverse().expect("invertible");
        let p = Vec2::new(x, y);
        let round = inv.transform_point(m.transform_point(p));
        let tol = 1e-6 * (1.0 + p.length());
        prop_assert!((round.x - p.x).abs() <= tol, "x {} vs {}", round.x, p.x);
        prop_assert!((round.y - p.y).abs() <= tol, "y {} vs {}", round.y, p.y);
    }

    /// Path bounds always contain every transformed point.
    #[test]
    fn transformed_points_stay_in_transformed_bounds(
        pts in prop::collection::vec((-1e4f64..1e4f64, -1e4f64..1e4f64), 1..64),
        angle in -std::f64::consts::PI..std::f64::consts::PI,
    ) {
        let mut path = Path::new();
        path.move_to(Vec2::new(pts[0].0, pts[0].1));
        for (x, y) in &pts[1..] {
            path.line_to(Vec2::new(*x, *y));
        }
        let m = Affine::rotation(angle);
        let transformed = path.transformed(&m);
        let bounds = transformed.bounds().unwrap().expand(1e-6);
        for p in &pts[1..] {
            let tp = m.transform_point(Vec2::new(p.0, p.1));
            prop_assert!(bounds.contains(tp), "point {:?} outside {:?}", tp, bounds);
        }
    }
}

#[test]
fn tile_index_finds_items_anywhere_on_the_infinite_canvas() {
    let mut index: TileIndex<u32> = TileIndex::new(512.0);
    // Deliberately extreme, far-from-origin placements.
    let placements = [
        (Rect::new(0.0, 0.0, 10.0, 10.0), 1u32),
        (Rect::new(1e9, -1e9, 5.0, 5.0), 2),
        (Rect::new(-1e12, 1e12, 100.0, 100.0), 3),
        (Rect::new(-0.5, -0.5, 2.0, 2.0), 4),
    ];
    for (rect, id) in placements {
        index.insert(rect, id);
    }
    assert_eq!(index.len(), 4);

    let near_origin = index.query(Rect::new(-1.0, -1.0, 3.0, 3.0));
    let ids: Vec<u32> = near_origin.iter().map(|(_, v)| **v).collect();
    assert!(ids.contains(&1));
    assert!(ids.contains(&4));

    let far = index.query(Rect::new(1e9 - 1.0, -1e9 - 1.0, 10.0, 10.0));
    assert!(far.iter().any(|(_, v)| **v == 2));

    let far2 = index.query(Rect::new(-1e12 + 1.0, 1e12 + 1.0, 10.0, 10.0));
    assert!(far2.iter().any(|(_, v)| **v == 3));

    assert!(!index.any_overlaps(Rect::new(123.0, 456.0, 1.0, 1.0)));
}

#[test]
fn tile_index_ignores_non_finite_bounds() {
    let mut index: TileIndex<u8> = TileIndex::new(64.0);
    index.insert(Rect::new(f64::NAN, 0.0, 1.0, 1.0), 1);
    index.insert(Rect::new(0.0, 0.0, f64::INFINITY, 1.0), 2);
    assert!(index.is_empty());
}

#[test]
fn determinism_of_scene_rng_across_builds() {
    // Two generators with the same seed must produce identical geometry;
    // guards reproducibility of the benchmark scene generator.
    let mut a = XorShift64::new(2026);
    let mut b = XorShift64::new(2026);
    for _ in 0..50 {
        let pa = Vec2::new(a.range(-1000.0, 1000.0), a.range(-1000.0, 1000.0));
        let pb = Vec2::new(b.range(-1000.0, 1000.0), b.range(-1000.0, 1000.0));
        assert_eq!(pa, pb);
    }
}
