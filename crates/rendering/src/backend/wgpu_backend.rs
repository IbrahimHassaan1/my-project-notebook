//! Offscreen `wgpu` backend (feature `wgpu`).
//!
//! Renders [`RenderPlan`]s into a texture — no windowing system required —
//! which is exactly what the desktop/iPadOS/web shells need to compose
//! onto their own surfaces. The pipeline is intentionally minimal for the
//! scaffold: one vertex-colored alpha-blended pass, one draw call per
//! batch.
//!
//! Compile and test with `cargo test -p ink-rendering --features wgpu`;
//! the GPU smoke test is `#[ignore]`d so GPU-less CI runners stay green
//! (run it with `-- --ignored` on a machine with an adapter).

use wgpu::util::DeviceExt as _;

use crate::mesh::Vertex;
use crate::pipeline::{RenderPlan, RendererBackend, SurfaceSize};

/// Errors from the wgpu backend.
#[derive(Debug, thiserror::Error)]
pub enum WgpuError {
    /// No adapter could be obtained (no GPU/driver or unsupported).
    #[error("no GPU adapter available: {0}")]
    NoAdapter(String),
    /// Device creation failed.
    #[error("device request failed: {0}")]
    Device(String),
    /// Pixel readback failed.
    #[error("readback failed: {0}")]
    Readback(String),
}

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Offscreen renderer state.
pub struct WgpuBackend {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    dims_buffer: wgpu::Buffer,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    size: SurfaceSize,
}

impl WgpuBackend {
    /// Creates an offscreen backend of `size` pixels.
    ///
    /// # Errors
    /// [`WgpuError::NoAdapter`] / [`WgpuError::Device`] when no usable GPU
    /// is available.
    pub fn new_offscreen(size: SurfaceSize) -> Result<Self, WgpuError> {
        pollster::block_on(Self::new_offscreen_async(size))
    }

    async fn new_offscreen_async(size: SurfaceSize) -> Result<Self, WgpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| WgpuError::NoAdapter(e.to_string()))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("ink-rendering device"),
                ..Default::default()
            })
            .await
            .map_err(|e| WgpuError::Device(e.to_string()))?;

        let (target, target_view) = create_target(&device, size);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ink vertex-color shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        const ATTRS: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRS,
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ink pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(vertex_layout)],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        // Surface dimensions for the pixel → NDC vertex transform.
        let dims_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ink surface dims"),
            contents: bytemuck::cast_slice(&[size.width as f32, size.height as f32]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ink dims bind group"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: dims_buffer.as_entire_binding(),
            }],
        });

        Ok(Self {
            device,
            queue,
            pipeline,
            bind_group,
            dims_buffer,
            target,
            target_view,
            size,
        })
    }

    /// Current offscreen size.
    #[must_use]
    pub fn size(&self) -> SurfaceSize {
        self.size
    }

    /// Resizes the offscreen target (recreates the texture).
    pub fn resize(&mut self, size: SurfaceSize) {
        let (target, target_view) = create_target(&self.device, size);
        self.target = target;
        self.target_view = target_view;
        self.size = size;
        self.queue.write_buffer(
            &self.dims_buffer,
            0,
            bytemuck::cast_slice(&[size.width as f32, size.height as f32]),
        );
    }

    /// Reads the offscreen target back as RGBA8 rows (for tests and
    /// screenshots). `bytes_per_row` is padded to the 256-byte copy
    /// alignment; the padding bytes are stripped.
    ///
    /// # Errors
    /// [`WgpuError::Readback`] when the mapping fails.
    pub fn read_pixels(&self) -> Result<Vec<u8>, WgpuError> {
        let width = self.size.width as u32;
        let height = self.size.height as u32;
        let unpadded = width * 4;
        let padded = unpadded.div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ink readback"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);

        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let mapped = slice
            .get_mapped_range()
            .map_err(|e| WgpuError::Readback(e.to_string()))?;

        let mut pixels = Vec::with_capacity((unpadded * height) as usize);
        for row in 0..height {
            let start = (row * padded) as usize;
            pixels.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(pixels)
    }
}

impl RendererBackend for WgpuBackend {
    type Error = WgpuError;

    fn submit(&mut self, plan: &RenderPlan) -> Result<(), Self::Error> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ink frame encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ink frame pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            for batch in &plan.batches {
                if batch.mesh.indices.is_empty() {
                    continue;
                }
                let vertex_buffer =
                    self.device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("ink batch vertices"),
                            contents: bytemuck::cast_slice(&batch.mesh.vertices),
                            usage: wgpu::BufferUsages::VERTEX,
                        });
                let index_buffer =
                    self.device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("ink batch indices"),
                            contents: bytemuck::cast_slice(&batch.mesh.indices),
                            usage: wgpu::BufferUsages::INDEX,
                        });
                pass.set_vertex_buffer(0, vertex_buffer.slice(..));
                pass.set_index_buffer(index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..batch.mesh.indices.len() as u32, 0, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
        Ok(())
    }
}

fn create_target(device: &wgpu::Device, size: SurfaceSize) -> (wgpu::Texture, wgpu::TextureView) {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ink offscreen target"),
        size: wgpu::Extent3d {
            width: size.width.max(1.0) as u32,
            height: size.height.max(1.0) as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    (target, view)
}

/// Minimal vertex-color pipeline: pixel coordinates in, straight-alpha
/// color out.
const SHADER: &str = r"
struct Dims {
    size: vec2<f32>,
};

@group(0) @binding(0) var<uniform> dims: Dims;

struct VertexIn {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    let x = (in.pos.x / dims.size.x) * 2.0 - 1.0;
    let y = 1.0 - (in.pos.y / dims.size.y) * 2.0;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return in.color;
}
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::{BatchKey, DrawBatch};
    use crate::mesh::Mesh;
    use crate::mesh::Vertex as InkVertex;
    use ink_core::BlendMode;

    /// GPU smoke test: needs a real adapter; run with `-- --ignored`.
    #[test]
    #[ignore = "requires a GPU adapter; run with --ignored on a GPU machine"]
    fn renders_a_red_triangle_offscreen() {
        let size = SurfaceSize::new(64.0, 64.0);
        let mut backend = WgpuBackend::new_offscreen(size).expect("GPU adapter");

        let mesh = Mesh {
            vertices: vec![
                InkVertex {
                    pos: [8.0, 8.0],
                    color: [1.0, 0.0, 0.0, 1.0],
                },
                InkVertex {
                    pos: [56.0, 8.0],
                    color: [1.0, 0.0, 0.0, 1.0],
                },
                InkVertex {
                    pos: [8.0, 56.0],
                    color: [1.0, 0.0, 0.0, 1.0],
                },
            ],
            indices: vec![0, 1, 2],
        };
        let plan = RenderPlan {
            batches: vec![DrawBatch {
                key: BatchKey {
                    blend: BlendMode::Normal,
                    color: [255, 0, 0, 255],
                },
                mesh,
                object_ids: Vec::new(),
            }],
            stats: crate::metrics::FrameStats::default(),
        };
        backend.submit(&plan).expect("submit");
        let pixels = backend.read_pixels().expect("readback");

        let center = (32 * 64 + 16) * 4;
        let (r, g, b) = (pixels[center], pixels[center + 1], pixels[center + 2]);
        assert!(
            r > 200 && g < 60 && b < 60,
            "expected red triangle, got {r},{g},{b}"
        );
    }
}
