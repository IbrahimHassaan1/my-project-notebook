//! Platform backends.
//!
//! One backend covers every target today: `wgpu` maps to DX12 on Windows,
//! Metal on macOS/iPadOS and Vulkan/WebGPU on Linux/web — the mapping and
//! the trade-offs are recorded in `docs/adr/0002-rendering-backend.md`.

#[cfg(feature = "wgpu")]
pub mod wgpu_backend;
