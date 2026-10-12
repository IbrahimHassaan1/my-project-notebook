//! Boolean operations between scene objects (E4-T4).
//!
//! The geometry kernel lives in [`ink_geometry::boolean_paths`]; this module
//! maps two [`VectorObject`]s into a shared coordinate space, runs the
//! operation and hands back the resulting editable object.
//!
//! Source geometry is never mutated here, which supports both integration
//! idioms required by E4-T4.4:
//!
//! - **Consume** (Pathfinder-style): [`boolean_objects`] returns A's object
//!   with the result geometry. Apply it as a transaction — `SetPath` on the
//!   returned object plus removing B — and undo restores both sources
//!   exactly.
//! - **Non-destructive**: [`boolean_objects_as_new`] returns a fresh
//!   identity holding the result, so the sources stay in the scene and the
//!   insertion alone is the undoable step.

use ink_core::{ObjectKind, VectorObject};
use ink_geometry::{Path, PathOp, boolean_paths};

/// Boolean of `a` with `b`, expressed in A's object space (E4-T4.1).
///
/// The returned object carries A's identity, transform, style, z-index and
/// name with the operation result as its geometry — the "after" state for A
/// when the operation consumes B.
///
/// Returns `None` when:
///
/// - either input is not a plain path object (groups and text objects carry
///   no boolean-capable geometry here);
/// - B's transform is not finite, or A's transform is not invertible (B
///   could not be mapped into A's space);
/// - the result is empty (e.g. subtracting a shape from itself).
#[must_use]
pub fn boolean_objects(
    op: PathOp,
    a: &VectorObject,
    b: &VectorObject,
    flatten_tolerance: f64,
) -> Option<VectorObject> {
    let path = boolean_path(op, a, b, flatten_tolerance)?;
    Some(VectorObject {
        id: a.id,
        kind: ObjectKind::Path,
        path,
        transform: a.transform,
        style: a.style.clone(),
        z_index: a.z_index,
        name: a.name.clone(),
    })
}

/// The same operation, non-destructive: returns a new object (fresh
/// identity, A's transform/style/z-index) holding the result geometry while
/// both sources remain untouched.
#[must_use]
pub fn boolean_objects_as_new(
    op: PathOp,
    a: &VectorObject,
    b: &VectorObject,
    flatten_tolerance: f64,
) -> Option<VectorObject> {
    let path = boolean_path(op, a, b, flatten_tolerance)?;
    let mut object = VectorObject::new_path(path)
        .with_transform(a.transform)
        .with_style(a.style.clone());
    object.z_index = a.z_index;
    Some(object)
}

/// Shared plumbing: map B into A's object space, then run the kernel.
fn boolean_path(
    op: PathOp,
    a: &VectorObject,
    b: &VectorObject,
    flatten_tolerance: f64,
) -> Option<Path> {
    if !matches!(a.kind, ObjectKind::Path) || !matches!(b.kind, ObjectKind::Path) {
        return None;
    }
    if !b.transform.is_finite() {
        return None;
    }
    let inverse = a.transform.inverse()?;
    // B local -> world -> A local.
    let mapping = b.transform.compose(&inverse);
    let path = boolean_paths(
        op,
        &a.path,
        &b.path.transformed(&mapping),
        flatten_tolerance,
    );
    if path.is_empty() { None } else { Some(path) }
}

#[cfg(test)]
mod tests {
    use super::{boolean_objects, boolean_objects_as_new};
    use ink_core::{ObjectKind, Style, VectorObject};
    use ink_geometry::{Affine, Path, PathOp, Vec2};

    /// A closed square path in local space.
    fn square(x: f64, y: f64, size: f64) -> Path {
        let mut path = Path::new();
        path.move_to(Vec2::new(x, y));
        path.line_to(Vec2::new(x + size, y));
        path.line_to(Vec2::new(x + size, y + size));
        path.line_to(Vec2::new(x, y + size));
        path.close();
        path
    }

    /// Translation-invariant area of a (polygon) path.
    fn area(path: &Path) -> f64 {
        path.flatten(0.25)
            .iter()
            .map(|line| {
                let o = line[0];
                let mut sum = 0.0;
                for pair in line.windows(2) {
                    sum += (pair[0] - o).cross(pair[1] - o);
                }
                sum += (line[line.len() - 1] - o).cross(line[0] - o);
                sum * 0.5
            })
            .sum()
    }

    fn assert_area(path: &Path, want: f64) {
        let got = area(path);
        assert!((got - want).abs() < 1e-6, "expected area {want}, got {got}");
    }

    #[test]
    fn subtract_maps_the_operand_through_its_transform() {
        let mut a = VectorObject::new_path(square(0.0, 0.0, 10.0)).with_name("plate");
        a.z_index = 7;
        let b = VectorObject::new_path(square(0.0, 0.0, 10.0))
            .with_transform(Affine::translation(5.0, 5.0));

        let result = boolean_objects(PathOp::Subtract, &a, &b, 0.25).unwrap();
        assert_eq!(result.id, a.id, "consume idiom keeps A's identity");
        assert_eq!(result.kind, ObjectKind::Path);
        assert_eq!(result.transform, a.transform);
        assert_eq!(result.style, a.style);
        assert_eq!(result.z_index, 7);
        assert_eq!(result.name.as_deref(), Some("plate"));
        assert_area(&result.path, 75.0);
    }

    #[test]
    fn transforms_compose_correctly_at_extreme_coordinates() {
        let big = 1.0e9;
        let a = VectorObject::new_path(square(0.0, 0.0, 10.0))
            .with_transform(Affine::translation(big, -2.0 * big));
        let b = VectorObject::new_path(square(0.0, 0.0, 10.0))
            .with_transform(Affine::translation(big + 5.5, -2.0 * big + 5.5));

        // Overlap is (10 - 5.5)^2 = 20.25; the identity areas follow.
        let union = boolean_objects(PathOp::Union, &a, &b, 0.25).unwrap();
        assert_area(&union.path, 179.75);
        let subtract = boolean_objects(PathOp::Subtract, &a, &b, 0.25).unwrap();
        assert_area(&subtract.path, 79.75);
        let intersect = boolean_objects(PathOp::Intersect, &a, &b, 0.25).unwrap();
        assert_area(&intersect.path, 20.25);
    }

    #[test]
    fn scaled_operand_lands_exactly_on_the_target() {
        // B is a 5x5 square scaled by 2: exactly covers A's 10x10 square.
        let a = VectorObject::new_path(square(0.0, 0.0, 10.0));
        let b =
            VectorObject::new_path(square(0.0, 0.0, 5.0)).with_transform(Affine::scale(2.0, 2.0));

        let intersect = boolean_objects(PathOp::Intersect, &a, &b, 0.25).unwrap();
        assert_area(&intersect.path, 100.0);
        let union = boolean_objects(PathOp::Union, &a, &b, 0.25).unwrap();
        assert_area(&union.path, 100.0);
        assert!(boolean_objects(PathOp::Subtract, &a, &b, 0.25).is_none());
    }

    #[test]
    fn degenerate_inputs_and_empty_results_return_none() {
        let path = square(0.0, 0.0, 10.0);
        let a = VectorObject::new_path(path.clone());
        let b = VectorObject::new_path(path);
        let far = VectorObject::new_path(square(100.0, 100.0, 10.0));

        assert!(boolean_objects(PathOp::Subtract, &a, &b, 0.25).is_none());
        assert!(boolean_objects(PathOp::Exclude, &a, &b, 0.25).is_none());
        assert!(boolean_objects(PathOp::Intersect, &a, &far, 0.25).is_none());

        let group = VectorObject::new_group(Vec::new());
        assert!(boolean_objects(PathOp::Union, &group, &b, 0.25).is_none());
        assert!(boolean_objects(PathOp::Union, &a, &group, 0.25).is_none());

        let mut collapsed = a.clone();
        collapsed.transform = Affine::scale(0.0, 1.0);
        assert!(boolean_objects(PathOp::Union, &collapsed, &b, 0.25).is_none());

        let mut broken = b.clone();
        broken.transform = Affine::scale(f64::NAN, 1.0);
        assert!(boolean_objects(PathOp::Union, &a, &broken, 0.25).is_none());
    }

    #[test]
    fn union_with_an_empty_shape_is_a_noop_on_geometry() {
        let a = VectorObject::new_path(square(0.0, 0.0, 10.0));
        let empty = VectorObject::new_path(Path::new());

        let result = boolean_objects(PathOp::Union, &a, &empty, 0.25).unwrap();
        assert_area(&result.path, 100.0);
        assert!(boolean_objects(PathOp::Intersect, &a, &empty, 0.25).is_none());
    }

    #[test]
    fn as_new_returns_a_fresh_identity_and_copies_visual_cues() {
        let mut a = VectorObject::new_path(square(0.0, 0.0, 10.0))
            .with_style(Style {
                opacity: 0.5,
                ..Style::default()
            })
            .with_name("A");
        a.z_index = 9;
        let b = VectorObject::new_path(square(5.0, 5.0, 10.0));

        let result = boolean_objects_as_new(PathOp::Union, &a, &b, 0.25).unwrap();
        assert_ne!(result.id, a.id, "non-destructive flavor keeps a fresh id");
        assert_eq!(result.transform, a.transform);
        assert_eq!(result.style, a.style);
        assert_eq!(result.z_index, 9);
        assert_eq!(result.kind, ObjectKind::Path);
        assert!(result.name.is_none());
        assert_area(&result.path, 175.0);
    }
}
