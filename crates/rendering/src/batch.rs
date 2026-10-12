//! Draw-call batching: consecutive same-state meshes merge into one batch.
//!
//! Painter's order is inviolable, so batching only merges *runs* of
//! consecutive meshes that share a [`BatchKey`] (blend mode + color);
//! meshes are never reordered to form larger batches. A scene that
//! alternates colors A/B/A therefore yields three batches, which is the
//! correct trade-off for a non-destructive editor.

use ink_core::{BlendMode, ObjectId};

use crate::mesh::Mesh;

/// Pipeline state that two consecutive meshes must share to be batched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchKey {
    /// Blend mode (v1 renderer implements [`BlendMode::Normal`]; other
    /// modes still batch separately so the eventual pipeline can honor
    /// them).
    pub blend: BlendMode,
    /// Straight RGBA color written into the vertices.
    pub color: [u8; 4],
}

/// One draw call: an indexed triangle mesh plus its pipeline state.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawBatch {
    /// Pipeline state.
    pub key: BatchKey,
    /// Accumulated geometry.
    pub mesh: Mesh,
    /// Objects whose geometry contributed to this batch, in paint order.
    pub object_ids: Vec<ObjectId>,
}

/// Accumulates meshes into batches while preserving paint order.
#[derive(Debug, Default)]
pub struct Batcher {
    batches: Vec<DrawBatch>,
}

impl Batcher {
    /// Creates an empty batcher.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a mesh produced for `object`.
    ///
    /// The mesh merges into the most recent batch when the key matches;
    /// empty meshes are ignored entirely (they must not split a run of
    /// batchable geometry).
    pub fn add(&mut self, key: BatchKey, object: ObjectId, mesh: Mesh) {
        if mesh.is_empty() {
            return;
        }
        match self.batches.last_mut() {
            Some(last) if last.key == key => {
                last.mesh.append(mesh);
                last.object_ids.push(object);
            }
            _ => self.batches.push(DrawBatch {
                key,
                mesh,
                object_ids: vec![object],
            }),
        }
    }

    /// Finishes accumulation.
    #[must_use]
    pub fn into_batches(self) -> Vec<DrawBatch> {
        self.batches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;

    fn mesh() -> Mesh {
        Mesh {
            vertices: vec![
                Vertex {
                    pos: [0.0, 0.0],
                    color: [1.0; 4],
                },
                Vertex {
                    pos: [1.0, 0.0],
                    color: [1.0; 4],
                },
                Vertex {
                    pos: [0.0, 1.0],
                    color: [1.0; 4],
                },
            ],
            indices: vec![0, 1, 2],
        }
    }

    fn key(r: u8) -> BatchKey {
        BatchKey {
            blend: BlendMode::Normal,
            color: [r, 0, 0, 255],
        }
    }

    fn id(byte: u8) -> ObjectId {
        ObjectId::from_bytes([byte; 16])
    }

    #[test]
    fn consecutive_same_key_meshes_merge() {
        let mut batcher = Batcher::new();
        batcher.add(key(1), id(1), mesh());
        batcher.add(key(1), id(2), mesh());
        let batches = batcher.into_batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].mesh.triangle_count(), 2);
        assert_eq!(batches[0].object_ids, vec![id(1), id(2)]);
    }

    #[test]
    fn alternating_keys_are_never_reordered() {
        let mut batcher = Batcher::new();
        batcher.add(key(1), id(1), mesh());
        batcher.add(key(2), id(2), mesh());
        batcher.add(key(1), id(3), mesh());
        let batches = batcher.into_batches();
        assert_eq!(batches.len(), 3, "paint order forbids reordering");
        assert_eq!(batches[0].object_ids, vec![id(1)]);
        assert_eq!(batches[2].object_ids, vec![id(3)]);
    }

    #[test]
    fn empty_meshes_do_not_split_runs() {
        let mut batcher = Batcher::new();
        batcher.add(key(1), id(1), mesh());
        batcher.add(key(1), id(2), Mesh::default());
        batcher.add(key(1), id(3), mesh());
        let batches = batcher.into_batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].object_ids, vec![id(1), id(3)]);
    }
}
