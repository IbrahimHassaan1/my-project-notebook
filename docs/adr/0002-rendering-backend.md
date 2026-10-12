# ADR 0002: Rendering backend — wgpu with CPU (lyon) tessellation and a thin backend seam

- **Status:** Accepted (E2-T3 deliverable; gates E2-T4 — implemented by the
  `ink-rendering` scaffold)
- **Date:** 2026-10-12
- **Deciders:** Inkfinity core platform (E2)
- **Related:** E1-T4 stack decision (Rust core + WASM + shells),
  `docs/architecture/geometry-format.md`, spec FR-003/FR-004, SC-001/SC-002

## Context

Inkfinity targets three product platforms — Windows desktop, macOS
(Apple Silicon) and iPadOS — plus a browser/WASM shell, all sharing one Rust
core per the E1-T4 stack decision. The renderer must:

- draw up to **10,000 visible vector objects at 60 FPS** with pan/zoom/draw
  interaction (SC-001), which rules out a pure CPU rasterizer for the screen
  path;
- stay stable at **extreme coordinates** (floating-origin mechanism in
  `ink_core::Viewport`: f64 world math, translate-then-scale);
- be **verifiable on GPU-less CI runners** and benchmarked by the E2-T7
  harness before any optimization (constitution: benchmark-first);
- grow non-destructively: gradients, dashes, blend modes and boolean results
  land on top of a stable seam without re-platforming.

## Options considered

| Option | Pros | Cons | Verdict |
| --- | --- | --- | --- |
| Native APIs per platform (DX12, Metal, Vulkan) | Maximum control, per-platform tuning | 3+ renderer codebases, 3× maintenance, GPU-in-CI only, slow iteration | Rejected |
| **wgpu 30** | One Rust API covering DX12/Metal/Vulkan **and WebGPU** for the WASM shell; safes; active ecosystem | Heavy dependency tree; API churn across majors; young WebGPU on some browsers | **Chosen** (GPU API) |
| OpenGL / WebGL2 | Broadest legacy reach | Deprecated on macOS; weak compute; long-term dead end | Rejected |
| Skia (skia-safe) | Battle-tested rasterizer | Massive C++ build in a Rust workspace; heavy for our multi-crate CI | Rejected |
| tiny-skia / cairo (CPU) | Simple, deterministic, great for thumbnails | Cannot meet SC-001 for the live 10k-object canvas | Kept only as thumbnail/export candidate, not the screen path |
| vello (GPU compute) | Modern compute-based path rendering | Compute shaders unavailable in Safari WebGPU at decision time; ecosystem maturity risk | Rejected for v1; revisit later |

## Decision

1. **GPU API: wgpu 30** (features `wgsl`, `dx12`, `metal`, `vulkan`,
   `webgpu`). One backend maps to every target:

   | Platform | Native API via wgpu | Browser path |
   | --- | --- | --- |
   | Windows desktop | DX12 | WebGPU |
   | macOS / iPadOS | Metal | WebGPU (Safari 26+) |
   | Linux (dev/CI, later) | Vulkan | WebGPU (Chromium/Firefox evergreen) |

2. **Tessellation stays on the CPU (lyon 1.0)**, in **surface (screen)
   space**: the combined object ∘ viewport transform is baked into points
   per frame and curve tolerance is expressed in pixels (default 0.25 px),
   so quality is independent of zoom. The f64→f32 handoff happens after all
   world-space subtraction, preserving the floating-origin guarantees at
   1e9-unit coordinates (covered by geometry and culling tests).

3. **A thin `RendererBackend` seam**: the platform-independent
   `FrameRenderer` performs cull → tessellate → batch and emits a
   `RenderPlan` (draw batches + `FrameStats`); backends only submit and
   present finished plans. The wgpu backend is **offscreen-first** (renders
   into a texture the shells compose onto their own surfaces), which is also
   what makes the GPU smoke test possible without a window system.

4. **Scaffold limits are explicit, not hidden** (tracked for the rendering
   refinements epic): dash patterns and gradient paints degrade to a
   representative solid color; non-`Normal` blend modes batch separately but
   composite as Normal in the v1 pipeline; batching merges only consecutive
   same-key runs (painter order is inviolable).

## Evidence (E2-T3.2 prototype measurement)

The scaffold itself is the prototype pipeline (interface → tessellation →
batching → offscreen wgpu target). Debug-build measurements on the
development machine (Windows, NVIDIA MX130):

- 1,500-object curved testkit scene (fills + strokes + gradients, viewport
  covering the whole scene): frame **planning** (cull + tessellate + batch)
  completes well inside its 15 s debug budget — the five-test integration
  suite including it runs in ≈0.2 s wall total.
- **End-to-end GPU verification:** `cargo test -p ink-rendering --features
  wgpu --lib -- --ignored` renders a tessellated triangle offscreen through
  the real DX12 adapter and verifies the read-back pixels (passes on the
  dev machine's NVIDIA MX130 in ~3 s including device setup).
- **E2-T7 harness baseline (release, dev machine, 10,000 fully-visible
  curved objects, 1280×800, `benchmarks/baselines/dev-windows-mx130.json`):**
  frame planning median **243 ms**, p95 295 ms; tessellation is ≈98% of it.
  The 60 FPS / 20 ms goals are *not met* by the scaffold — correctly so;
  closing the gap is the optimization epic's job (E6), measured against
  this baseline.
- The harness already paid for itself: its first 10k run exposed an
  O(n²) hot path (frame planning re-looked-up object ids through the
  linear-scan `Scene::get`); returning object references from the culler
  instead cut median frame time from **538 ms to 243 ms**.
- 10,000-object storage benchmark from E2-T1 (encode 278 ms / decode 322 ms
  debug) bounds the load side of the same workload.
- The `FrameStats` fields (`tessellation_time`, `total_time`, counts) are
  the instrumented inputs the E2-T7 harness consumes for every sample.

## Consequences

- **Positive:** one renderer codebase for 3 OSes + web; renderer logic
  unit/acceptance-testable without any GPU (CI stays green on headless
  runners); the seam localizes future backends (e.g. a thumbnail rasterizer
  or a vello experiment) behind `RendererBackend`; WebGPU browser support
  comes "free" with the same WGSL shader.
- **Negative / risks:**
  - wgpu major-version churn → pin the major (`30`), keep the wgpu-specific
    surface area confined to `crates/rendering/src/backend/`.
  - CPU tessellation is the bottleneck at 10k objects (measured ≈98% of
    frame planning) → E2-T7 baselines + per-object tessellation caching,
    tolerance/LOD tuning and tessellator reuse are the planned counters
    (benchmark-first; no optimization before measurement).
  - WebGPU availability (older Safari) → browser shell targets evergreen
    engines; a WebGL2 fallback is out of scope for v1 and would be a new ADR.
  - GPU smoke tests are `#[ignore]`d by default (GPU-less CI); device-farm
    runs (E9-T3) execute them with `-- --ignored`.

## Compliance check (E2-T3 acceptance)

- E2-T3.1 compare backends — done above (options table + per-platform map).
- E2-T3.2 prototype + measure — `FrameRenderer` + `WgpuBackend`, measured as
  documented in Evidence.
- E2-T3.3 choose + document trade-offs — this ADR; implemented by E2-T4.
