//! # ink-rendering
//!
//! Renderer interface, GPU path tessellation, draw-call batching, viewport
//! culling and frame instrumentation (E2-T3/E2-T4).
//!
//! The crate is split into a **headless, platform-independent core** and
//! **thin backends**:
//!
//! - [`FrameRenderer`] plans a frame from a [`ink_core::Page`]: culling →
//!   tessellation (lyon, screen-space tolerance) → batching, producing a
//!   [`RenderPlan`] plus [`FrameStats`] instrumentation (E2-T4.1, T4.3,
//!   T4.4, T4.5).
//! - [`RendererBackend`] implementations consume finished plans. The wgpu
//!   backend (feature `wgpu`, `backend::wgpu_backend`) covers DX12 on
//!   Windows, Metal on macOS/iPadOS and Vulkan/WebGPU on Linux/web — the
//!   per-platform mapping decided in `docs/adr/0002-rendering-backend.md`
//!   (E2-T3, E2-T4.2).
//!
//! Everything except the backend compiles and is tested without a GPU,
//! which keeps the renderer logic verifiable on any CI machine.
//!
//! Scaffold limitations (explicitly tracked, not hidden): dash patterns
//! and gradient paints render as a representative solid color, and the
//! v1 GPU pipeline composites every batch as Normal-blended.

pub mod batch;
pub mod cull;
pub mod mesh;
pub mod metrics;
pub mod pipeline;
pub mod tessellate;

#[cfg(feature = "wgpu")]
pub mod backend;

pub use batch::{BatchKey, Batcher, DrawBatch};
pub use mesh::{Mesh, Vertex, vertex_color};
pub use metrics::{CullStats, FrameObserver, FrameStats};
pub use pipeline::{
    FrameConfig, FrameRenderer, RenderPlan, RendererBackend, SurfaceSize, representative_color,
};
pub use tessellate::{TessellationOptions, fill_mesh, stroke_mesh};
