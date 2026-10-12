# Implementation Plan: Infinite Drawing Notebook (Inkfinity)

**Branch**: `001-infinite-drawing-notebook` | **Date**: 2026-10-12 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/001-infinite-drawing-notebook/spec.md`

## Summary

Deliver an infinite, vector-based notebook (FR-001..FR-004): an unbounded
canvas with pan/zoom, a professional vector toolset, and SVG/PDF/PNG export —
at 60 FPS and <20 ms input latency with 10,000 objects on the high-tier
reference devices. Technical approach (ADR 0001): one shared **Rust core**
workspace consumed by thin per-platform shells (Windows, macOS/iPadOS) plus a
WASM target for the browser; rendering via **wgpu** with CPU (lyon)
surface-space tessellation (ADR 0002); a custom versioned binary storage
format; undo/redo as a first-class state framework; performance verified
benchmark-first by the `ink-bench` harness and its regression gate.

## Technical Context

**Language/Version**: Rust, edition 2024, MSRV 1.85 (`rust-toolchain.toml` pins
stable + `rustfmt`, `clippy`, `wasm32-unknown-unknown`)

**Primary Dependencies**: wgpu 30 (feature-gated GPU backend), lyon 1.0
(tessellation), serde/serde_json (benchmark reports), thiserror (errors),
clap (ink-bench CLI), proptest (property tests); deterministic generators in
`ink_core::testkit`

**Storage**: custom binary `INKF` container in `.ink` notebook directories
(page files + notebook index; length-prefixed sections, CRC-32, temp+rename
atomic writes, crash-recovery cleanup) — see `docs/architecture/geometry-format.md`

**Testing**: `cargo test --workspace` (unit + integration tests per crate,
cross-crate scenarios in `crates/acceptance`, property tests via proptest);
GPU tests are `#[ignore]`d and run on GPU machines; performance via the
`ink-bench` harness + regression gate; CI matrix on Windows/macOS/Linux plus
iOS/WASM cross-compile checks (E1-T1)

**Target Platform**: Windows desktop, macOS (Apple Silicon), iPadOS; browser
(WASM) shell later

**Project Type**: Cargo workspace of library crates + thin per-platform
application shells (`apps/`, landing in later epics)

**Performance Goals**: high tier — 60 FPS (median frame ≤ 16.7 ms) and p95
input latency < 20 ms at 10,000 visible objects; degraded targets per tier in
[the device matrix](../../docs/architecture/reference-devices.md)

**Constraints**: offline-capable; no GPU required for CI (headless renderer);
deterministic tests/benchmarks; `unsafe_code = deny` with a single audited
exception (wasm entropy glue); extreme coordinates
(±1e9) handled by the floating-origin viewport; storage format versioned with
golden fixtures

**Scale/Scope**: 10,000+ visible objects per page; notebooks → sections →
pages-as-viewports; 9 workspace crates; SVG import/export subset contract
(`contracts/svg-subset.md`)

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Status | How it is satisfied |
| --- | --- | --- |
| I. Safety-First Engineering | PASS | Atomic temp+rename page writes, crash recovery on open (E2-T2), versioned format with golden fixtures, graceful errors on malformed input |
| II. Deterministic Performance | PASS | Benchmark-first: `ink-bench` workload + per-device baselines + regression gate (E2-T7); `FrameStats` instrumentation is part of the rendering acceptance tests |
| III. Test-First and Verified | PASS | Unit + integration + acceptance tests per crate in CI; storage pins byte-exact golden fixtures; rendering validated headless plus a real-adapter GPU smoke test |
| IV. Least-Privilege & Secure Defaults | PASS | Core performs no network I/O; imported files validated with explicit reject limits (SVG contract); `unsafe_code = deny` with the single audited wasm entropy exception; secret scanning in the local hook |
| V. Observability & Auditability | PASS (v1 scope) | Structured `FrameStats` metrics and machine-readable benchmark reports; app-level telemetry lands with the shells |

## Project Structure

### Documentation (this feature)

```text
specs/001-infinite-drawing-notebook/
├── plan.md              # This file
├── research.md          # Phase 0 output
├── data-model.md        # Phase 1 output
├── quickstart.md        # Setup/benchmark walkthrough
├── contracts/           # SVG subset contract (E2-T6)
├── checklists/          # Requirements checklist
└── tasks.md             # Task breakdown + traceability
```

### Source Code (repository root)

```text
crates/
├── geometry/    # f64 primitives: Path, Affine, Rect, Rgba8, seeded RNG, FloatPath storage
├── core/        # VectorObject, Scene, Style, Notebook/Page, Viewport, TextSpec, testkit generators
├── storage/     # INKF codec + NotebookStore (atomic IO, crash recovery, golden tests)
├── state/       # Undo/redo framework + change model
├── rendering/   # FrameRenderer (cull → tessellate → batch → RenderPlan), FrameStats, wgpu backend (feature-gated)
├── tools/       # Interactive tool layer: stroke input, pen, shapes, snapping, node editing, booleans, mesh, typography
├── bench/       # ink-bench harness (pan/zoom/draw workload) + regression gate CLI
├── wasm/        # wasm32 C-ABI entry surface for the web shell
└── acceptance/  # Cross-crate acceptance scenarios

apps/            # Per-platform shells (later epics)
tools/hooks/     # Tracked git hooks: fmt, clippy, secret scan
benchmarks/      # baselines/ (tracked, per device class) + results/ (ignored)
docs/adr/        # ADR 0001 (stack), ADR 0002 (rendering backend)
docs/architecture/  # geometry-format.md, reference-devices.md
```

**Structure Decision**: Single Cargo workspace (ADR 0001). The spec-kit
template's single-project `src/` + `tests/` layout maps onto per-crate
`src/` + `tests/` directories, plus `crates/acceptance` for cross-cutting
scenarios; platform shells live in `apps/` so the core stays shell-agnostic.

## Complexity Tracking

> **Fill ONLY if Constitution Check has violations that must be justified**

No constitution violations identified. The multi-crate workspace is the
ADR 0001 structure decision, not a deviation.
