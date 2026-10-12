use ink_geometry::{Rect, TileIndex};

use crate::error::CoreError;
use crate::ids::ObjectId;
use crate::vector::VectorObject;

/// A page's collection of vector objects, kept sorted by paint order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// Objects sorted by `z_index` (ties keep insertion order; the sort is
    /// stable). Uniqueness of `z_index` is not required.
    objects: Vec<VectorObject>,
}

impl Scene {
    /// Creates an empty scene.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a scene from a raw object list, restoring paint order with a
    /// single stable sort (O(n log n); used by deserialization). Duplicate
    /// ids are not checked here — call [`Scene::validate`].
    #[must_use]
    pub fn from_objects(objects: Vec<VectorObject>) -> Self {
        let mut scene = Self { objects };
        scene.restore_order();
        scene
    }

    /// Number of objects.
    #[must_use]
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// Whether the scene has no objects.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// Objects in paint order (bottom-most first).
    #[must_use]
    pub fn objects(&self) -> &[VectorObject] {
        &self.objects
    }

    /// Mutable access to all objects (breaks z-order invariants; call
    /// [`Scene::restore_order`] afterwards if z indices changed).
    pub fn objects_mut(&mut self) -> &mut Vec<VectorObject> {
        &mut self.objects
    }

    /// Re-sorts objects by `z_index` (stable).
    pub fn restore_order(&mut self) {
        self.objects.sort_by_key(|o| o.z_index);
    }

    /// Inserts an object, keeping paint order. Objects with an id already in
    /// the scene replace the previous instance (same z_index kept).
    pub fn insert(&mut self, object: VectorObject) {
        if let Some(existing) = self.objects.iter_mut().find(|o| o.id == object.id) {
            *existing = object;
            // Stable re-sort keeps relative order for equal z.
            self.restore_order();
            return;
        }
        let z = object.z_index;
        // First object with a strictly greater z_index marks the position.
        let pos = self.objects.partition_point(|o| o.z_index <= z);
        self.objects.insert(pos, object);
    }

    /// Looks up an object by id.
    #[must_use]
    pub fn get(&self, id: ObjectId) -> Option<&VectorObject> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Mutable lookup by id.
    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut VectorObject> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    /// Removes an object, returning it when present.
    pub fn remove(&mut self, id: ObjectId) -> Option<VectorObject> {
        let pos = self.objects.iter().position(|o| o.id == id)?;
        Some(self.objects.remove(pos))
    }

    /// The highest z_index in the scene (`None` when empty). Used by
    /// bring-to-front style operations.
    #[must_use]
    pub fn max_z(&self) -> Option<i64> {
        self.objects.last().map(|o| o.z_index)
    }

    /// World-space bounds of the whole scene (union of object bounds).
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        let mut acc: Option<Rect> = None;
        for obj in &self.objects {
            if let Some(b) = obj.world_bounds() {
                acc = Some(match acc {
                    Some(r) => r.union(&b),
                    None => b,
                });
            }
        }
        acc
    }

    /// Builds a spatial index over this scene's object bounds (path objects
    /// only) for culling and hit testing.
    #[must_use]
    pub fn build_index(&self, tile_size: f64) -> TileIndex<ObjectId> {
        let mut index = TileIndex::new(tile_size);
        for obj in &self.objects {
            if let Some(bounds) = obj.world_bounds() {
                index.insert(bounds, obj.id);
            }
        }
        index
    }

    /// Validates every object and scene invariants.
    ///
    /// # Errors
    /// Returns the first [`CoreError`] found.
    pub fn validate(&self) -> Result<(), CoreError> {
        let mut seen = std::collections::HashSet::with_capacity(self.objects.len());
        for obj in &self.objects {
            if !seen.insert(obj.id) {
                return Err(CoreError::MalformedScene(format!(
                    "duplicate object id {}",
                    obj.id
                )));
            }
            obj.validate()?;
            if let crate::vector::ObjectKind::Group { children } = &obj.kind {
                for child in children {
                    if !seen.contains(child) && !self.objects.iter().any(|o| o.id == *child) {
                        return Err(CoreError::ObjectNotFound(*child));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Scene;
    use crate::vector::VectorObject;
    use ink_geometry::{Path, Rect, Vec2};

    fn rect_object(x: f64, y: f64, z: i64) -> VectorObject {
        let mut path = Path::new();
        path.push_rect(&Rect::new(x, y, 10.0, 10.0));
        let mut obj = VectorObject::new_path(path);
        obj.z_index = z;
        obj
    }

    #[test]
    fn insert_keeps_paint_order() {
        let mut scene = Scene::new();
        let a = rect_object(0.0, 0.0, 5);
        let b = rect_object(10.0, 0.0, 1);
        let c = rect_object(20.0, 0.0, 9);
        scene.insert(a);
        scene.insert(b);
        scene.insert(c);
        let zs: Vec<i64> = scene.objects().iter().map(|o| o.z_index).collect();
        assert_eq!(zs, vec![1, 5, 9]);
    }

    #[test]
    fn insert_replaces_same_id() {
        let mut scene = Scene::new();
        let mut obj = rect_object(0.0, 0.0, 3);
        let id = obj.id;
        scene.insert(obj.clone());
        obj.name = Some("renamed".into());
        scene.insert(obj);
        assert_eq!(scene.len(), 1);
        assert_eq!(scene.get(id).unwrap().name.as_deref(), Some("renamed"));
    }

    #[test]
    fn remove_and_bounds() {
        let mut scene = Scene::new();
        let a = rect_object(0.0, 0.0, 0);
        let b = rect_object(100.0, 50.0, 1);
        let (ida, idb) = (a.id, b.id);
        scene.insert(a);
        scene.insert(b);
        let bounds = scene.bounds().unwrap();
        assert_eq!(
            (bounds.x, bounds.y, bounds.w, bounds.h),
            (0.0, 0.0, 110.0, 60.0)
        );
        assert!(scene.remove(ida).is_some());
        assert!(scene.remove(ida).is_none());
        assert_eq!(scene.len(), 1);
        assert!(scene.get(idb).is_some());
    }

    #[test]
    fn index_covers_objects() {
        let mut scene = Scene::new();
        scene.insert(rect_object(0.0, 0.0, 0));
        scene.insert(rect_object(5000.0, 0.0, 1));
        let index = scene.build_index(256.0);
        assert_eq!(index.len(), 2);
        assert!(index.any_overlaps(Rect::new(5001.0, 1.0, 1.0, 1.0)));
        assert!(!index.any_overlaps(Rect::new(2500.0, 2500.0, 1.0, 1.0)));
    }

    #[test]
    fn validate_catches_duplicates() {
        let mut scene = Scene::new();
        let obj = rect_object(0.0, 0.0, 0);
        scene.objects.push(obj.clone());
        scene.objects.push(obj);
        assert!(scene.validate().is_err());
        let mut ok = Scene::new();
        ok.insert(rect_object(0.0, 0.0, 0));
        assert!(ok.validate().is_ok());
        let _ = Vec2::ZERO;
    }
}
