//! GPU-ready mesh primitives produced by tessellation.

use ink_geometry::Rgba8;

/// One tessellated vertex in surface (pixel) space.
///
/// Layout is fixed and directly uploadable: the wgpu backend derives its
/// vertex buffer layout from this struct.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "wgpu", derive(bytemuck::Pod, bytemuck::Zeroable))]
#[repr(C)]
pub struct Vertex {
    /// Position in surface pixels (origin at top-left).
    pub pos: [f32; 2],
    /// Straight (non-premultiplied) RGBA color.
    pub color: [f32; 4],
}

/// An indexed triangle mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Vertices.
    pub vertices: Vec<Vertex>,
    /// Triangle indices into [`Mesh::vertices`].
    pub indices: Vec<u32>,
}

impl Mesh {
    /// Whether the mesh contains any triangles.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Number of triangles.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Appends `other` (vertex indices offset accordingly) into `self`.
    pub fn append(&mut self, other: Mesh) {
        if other.is_empty() {
            return;
        }
        let base = u32::try_from(self.vertices.len()).expect("mesh exceeds u32 vertex space");
        self.vertices.extend(other.vertices);
        self.indices
            .extend(other.indices.into_iter().map(|i| i + base));
    }
}

/// Converts an 8-bit color and a `0..=1` opacity into a vertex color.
#[must_use]
pub fn vertex_color(color: Rgba8, opacity: f32) -> [f32; 4] {
    let alpha = f32::from(color.a) / 255.0 * opacity.clamp(0.0, 1.0);
    [
        f32::from(color.r) / 255.0,
        f32::from(color.g) / 255.0,
        f32::from(color.b) / 255.0,
        alpha,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_offsets_indices() {
        let mut a = Mesh {
            vertices: vec![vertex(), vertex()],
            indices: vec![0, 1, 0],
        };
        let b = Mesh {
            vertices: vec![vertex(), vertex(), vertex()],
            indices: vec![0, 1, 2],
        };
        a.append(b);
        assert_eq!(a.vertices.len(), 5);
        assert_eq!(a.indices, vec![0, 1, 0, 2, 3, 4]);
        assert_eq!(a.triangle_count(), 2);
    }

    #[test]
    fn append_ignores_empty_meshes() {
        let mut a = Mesh {
            vertices: vec![vertex()],
            indices: vec![0, 0, 0],
        };
        a.append(Mesh::default());
        assert_eq!(a.vertices.len(), 1);
    }

    fn vertex() -> Vertex {
        Vertex {
            pos: [0.0, 0.0],
            color: [0.0, 0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn vertex_color_applies_opacity() {
        let c = vertex_color(Rgba8::rgb(255, 128, 0), 0.5);
        assert_eq!(c, [1.0, 128.0 / 255.0, 0.0, 0.5]);
    }
}
