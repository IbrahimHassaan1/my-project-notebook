# Research: Infinite Drawing Notebook

## Resolved unknowns

- **Reference devices and OS versions** (resolved 2026-10-12, E1-T5): tiered
  matrix — high / mid / low laptops plus mobile tiers, with specific devices
  and OS versions and per-tier pass criteria. Full SC-001/SC-002 targets apply
  to the high tier; agreed degraded targets apply to lower tiers. See
  `docs/architecture/reference-devices.md` (reconciles the spec's
  2026-10-07 clarification: Option D, broad spectrum).
- **Export fidelity tolerance** (resolved 2026-10-12): coordinate deltas
  < 0.1% confirmed as the agreed tolerance (spec acceptance criteria; encoded
  as the T-tier intent in `contracts/svg-subset.md`).

## Findings Summary

- Vector rendering performance relies on GPU-accelerated presentation with
  CPU path tessellation and batching. Measured on the dev (low-tier) laptop
  through `ink-bench`: 10,000 curved objects plan at a 243 ms median frame —
  architecture validated, 60 FPS not yet met on low-tier hardware; closing
  the gap is the optimization epic (E6), measured against committed baselines.
- GPU backend selection resolved in ADR 0002 (wgpu 30 covering DX12, Metal,
  Vulkan and WebGPU behind one `RendererBackend` seam).
- SVG round-tripping requires a defined subset: `contracts/svg-subset.md`
  defines supported primitives/attributes/styles with L/T/D/X/R handling
  tiers, import warnings and reject limits.
- Storage: a custom binary format (`INKF`, v1) with CRC-32 and length-prefixed
  sections beats JSON/SQLite for determinism, size and golden-fixture testing
  (`docs/architecture/geometry-format.md`).

## Decisions

- **Stack**: Rust core + per-platform shells + WASM target — ADR 0001
  (supersedes the Python-flavored task-template paths).
- **Rendering**: wgpu 30 + CPU (lyon) surface-space tessellation — ADR 0002.
- **Storage**: versioned custom binary format, atomic writes, crash recovery —
  `docs/architecture/geometry-format.md`.
- **Performance verification**: benchmark-first harness with device-class
  baselines and a regression gate — E2-T7, `crates/bench`.
- **Device coverage**: broad-spectrum tiered matrix per the 2026-10-07
  clarification — `docs/architecture/reference-devices.md`.

## Research Tasks (status)

- Research GPU rendering backend options per platform — **done** (ADR 0002).
- Define supported SVG subset for lossless round-trip — **done**
  (`contracts/svg-subset.md`).
- Prototype a 10,000-path spike — **done** (E1-T4; evidence in ADR 0001).
- Reconcile device tiers and pass criteria — **done** (E1-T5).
