//! Gradient-mesh authoring (E4-T6.2): creation as a regular grid over a
//! rectangle plus control-point editing (move a vertex, recolor it).
//!
//! The data structure itself lives in `ink_core` ([`MeshGradient`]:
//! row-major `(cols + 1) * (rows + 1)` vertices, object-space positions);
//! this module is the editing layer the UI drives, in line with the other
//! tools. Vertex positions are in object space — the same space as the
//! path points of the object carrying the paint.

use ink_core::{MeshGradient, MeshVertex};
use ink_geometry::{Rect, Rgba8, Vec2};

/// Largest grid the authoring tools create per axis. A UI guard (a
/// 257x257 mesh is already ~66k control points), not a format limit: the
/// codec accepts up to 4096 per axis.
pub const MAX_GRID_AXIS: u32 = 256;

/// Creates a `cols` x `rows` mesh whose grid exactly covers `bounds`,
/// every vertex in `color`.
///
/// Column/row counts clamp into `1..=MAX_GRID_AXIS`; non-finite bounds
/// fall back to the unit square at the origin, and negative extents are
/// normalized — the result is always finite and encodable.
#[must_use]
pub fn mesh_from_rect(bounds: &Rect, cols: u32, rows: u32, color: Rgba8) -> MeshGradient {
    let cols = cols.clamp(1, MAX_GRID_AXIS);
    let rows = rows.clamp(1, MAX_GRID_AXIS);
    let rect = if bounds.is_finite() {
        Rect::new(bounds.x, bounds.y, bounds.w, bounds.h)
    } else {
        Rect::new(0.0, 0.0, 1.0, 1.0)
    };
    let mut vertices = Vec::with_capacity(((cols + 1) as usize) * ((rows + 1) as usize));
    for row in 0..=rows {
        let v = f64::from(row) / f64::from(rows);
        for col in 0..=cols {
            let u = f64::from(col) / f64::from(cols);
            vertices.push(MeshVertex {
                pos: Vec2::new(rect.x + rect.w * u, rect.y + rect.h * v),
                color,
            });
        }
    }
    MeshGradient {
        cols,
        rows,
        vertices,
    }
}

/// Creates a mesh over `bounds` whose vertex colors come from `color_at`
/// (grid fractions in `0..=1`, left-to-right then top-to-bottom), e.g. to
/// build a corner-to-corner gradient mesh in one call.
#[must_use]
pub fn mesh_from_rect_colored(
    bounds: &Rect,
    cols: u32,
    rows: u32,
    mut color_at: impl FnMut(f64, f64) -> Rgba8,
) -> MeshGradient {
    let mut mesh = mesh_from_rect(bounds, cols, rows, Rgba8::BLACK);
    let cols_f = f64::from(mesh.cols);
    let rows_f = f64::from(mesh.rows);
    for row in 0..=mesh.rows {
        for col in 0..=mesh.cols {
            let color = color_at(f64::from(col) / cols_f, f64::from(row) / rows_f);
            if let Some(vertex) = mesh.vertex_mut(col, row) {
                vertex.color = color;
            }
        }
    }
    mesh
}

/// Moves the control point at `(col, row)` to `to` (object space).
///
/// Returns `false` and leaves the mesh untouched when the position is
/// outside the grid or `to` is not finite — a non-finite control point
/// would make the mesh unencodable, so the editor refuses it here.
pub fn move_vertex(mesh: &mut MeshGradient, col: u32, row: u32, to: Vec2) -> bool {
    if !to.is_finite() {
        return false;
    }
    match mesh.vertex_mut(col, row) {
        Some(vertex) => {
            vertex.pos = to;
            true
        }
        None => false,
    }
}

/// Moves the control point at `(col, row)` by `delta` — the drag form of
/// [`move_vertex`], applied to the point's current position. Returns
/// `false` under the same conditions as [`move_vertex`].
pub fn translate_vertex(mesh: &mut MeshGradient, col: u32, row: u32, delta: Vec2) -> bool {
    let Some(current) = mesh.vertex(col, row).map(|vertex| vertex.pos) else {
        return false;
    };
    move_vertex(mesh, col, row, current + delta)
}

/// Recolors the control point at `(col, row)`. Returns `false` when the
/// position is outside the grid.
pub fn set_vertex_color(mesh: &mut MeshGradient, col: u32, row: u32, color: Rgba8) -> bool {
    match mesh.vertex_mut(col, row) {
        Some(vertex) => {
            vertex.color = color;
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> Rect {
        Rect::new(10.0, 20.0, 30.0, 40.0)
    }

    #[test]
    fn mesh_from_rect_builds_a_uniform_grid_covering_the_bounds() {
        let mesh = mesh_from_rect(&bounds(), 2, 3, Rgba8::BLACK);
        assert_eq!((mesh.cols, mesh.rows), (2, 3));
        assert!(mesh.is_valid());
        // Grid corners sit exactly on the rect corners.
        assert_eq!(mesh.vertex(0, 0).unwrap().pos, Vec2::new(10.0, 20.0));
        assert_eq!(mesh.vertex(2, 0).unwrap().pos, Vec2::new(40.0, 20.0));
        assert_eq!(mesh.vertex(0, 3).unwrap().pos, Vec2::new(10.0, 60.0));
        assert_eq!(mesh.vertex(2, 3).unwrap().pos, Vec2::new(40.0, 60.0));
        // Interior point: col 1 of 2 -> x = 25; row 1 of 3 -> y = 20 + 40/3.
        let mid = mesh.vertex(1, 1).unwrap().pos;
        assert!((mid.x - 25.0).abs() < 1e-12);
        assert!((mid.y - (20.0 + 40.0 / 3.0)).abs() < 1e-12);
        assert!(mesh.vertices.iter().all(|v| v.color == Rgba8::BLACK));
    }

    #[test]
    fn degenerate_requests_clamp_and_stay_encodable() {
        // Column/row counts clamp to at least 1.
        let flat = mesh_from_rect(&bounds(), 0, 0, Rgba8::WHITE);
        assert_eq!((flat.cols, flat.rows), (1, 1));
        assert_eq!(flat.vertices.len(), 4);
        // Counts above the guard clamp to the guard.
        let big = mesh_from_rect(&Rect::new(0.0, 0.0, 1.0, 1.0), u32::MAX, 300, Rgba8::WHITE);
        assert_eq!((big.cols, big.rows), (MAX_GRID_AXIS, MAX_GRID_AXIS));
        assert!(big.is_valid());
        // Non-finite bounds fall back to the unit square.
        let nan = mesh_from_rect(
            &Rect {
                x: f64::NAN,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            1,
            1,
            Rgba8::WHITE,
        );
        assert!(nan.vertices.iter().all(|v| v.pos.is_finite()));
        assert_eq!(nan.vertex(0, 0).unwrap().pos, Vec2::ZERO);
        // Negative extents are normalized.
        let flipped = mesh_from_rect(
            &Rect {
                x: 10.0,
                y: 10.0,
                w: -5.0,
                h: -5.0,
            },
            1,
            1,
            Rgba8::WHITE,
        );
        assert_eq!(flipped.vertex(0, 0).unwrap().pos, Vec2::new(5.0, 5.0));
    }

    #[test]
    fn control_points_move_and_recolor() {
        let mut mesh = mesh_from_rect(&bounds(), 2, 2, Rgba8::BLACK);
        assert!(move_vertex(&mut mesh, 1, 1, Vec2::new(100.0, 200.0)));
        assert_eq!(mesh.vertex(1, 1).unwrap().pos, Vec2::new(100.0, 200.0));
        assert!(set_vertex_color(&mut mesh, 2, 0, Rgba8::WHITE));
        assert_eq!(mesh.vertex(2, 0).unwrap().color, Rgba8::WHITE);
        // Out-of-range pointers are rejected and change nothing.
        assert!(!move_vertex(&mut mesh, 3, 0, Vec2::ZERO));
        assert!(!set_vertex_color(&mut mesh, 0, 3, Rgba8::WHITE));
        assert_eq!(mesh.vertex(0, 0).unwrap().pos, Vec2::new(10.0, 20.0));
        // Non-finite targets are rejected: the mesh must stay encodable.
        assert!(!move_vertex(&mut mesh, 0, 0, Vec2::new(f64::NAN, 0.0)));
        assert!(!translate_vertex(
            &mut mesh,
            0,
            0,
            Vec2::new(f64::INFINITY, 0.0)
        ));
        assert_eq!(mesh.vertex(0, 0).unwrap().pos, Vec2::new(10.0, 20.0));
        // translate_vertex applies a drag delta to the current position.
        assert!(translate_vertex(&mut mesh, 0, 0, Vec2::new(-5.0, 5.0)));
        assert_eq!(mesh.vertex(0, 0).unwrap().pos, Vec2::new(5.0, 25.0));
    }

    #[test]
    fn colored_creation_samples_the_closure_over_the_grid() {
        let mesh = mesh_from_rect_colored(&Rect::new(0.0, 0.0, 1.0, 1.0), 4, 2, |u, _v| {
            Rgba8::new((u * 255.0) as u8, 0, 0, 255)
        });
        assert_eq!(mesh.cols, 4);
        assert_eq!(mesh.vertex(0, 0).unwrap().color.r, 0);
        assert_eq!(mesh.vertex(4, 2).unwrap().color.r, 255);
        // Quarter point: 255 * 0.25 = 63.75 truncates to 63.
        assert_eq!(mesh.vertex(1, 0).unwrap().color.r, 63);
    }
}
