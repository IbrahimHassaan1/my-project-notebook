# Tasks: Infinite Drawing Notebook (Inkfinity)

**Feature dir**: specs/001-infinite-drawing-notebook

## Summary

- Spec-kit task skeleton: 25 tasks (T001–T025) across setup, foundations,
  user stories and polish. Delivery is organized by the Inkfinity epics
  (E1–E9); this file maps the skeleton onto delivered work.
- **E1 (engineering foundations), E2 (core platform), E3 (US1, infinite
  canvas — MVP/M1) and E4 (US2, vector toolset — M2) are complete** —
  delivered 2026-10-12 in the Rust workspace (ADR 0001).
- US3 tasks (T020–T024) map to epic E5 and are pending; T025 is ongoing.
- Next increment: E5 (SVG/PDF/PNG export and safe SVG import); the
  performance closure tracked in E6 is release-gating per the device
  matrix.

## Delivered traceability — E1/E2 (2026-10-12)

| Spec-kit task | Epic task | Delivered artifact | Done |
| --- | --- | --- | --- |
| T001 project structure + CI | E1-T1 | Cargo workspace `crates/`; `.github/workflows/ci.yml` (lint, 3-OS test matrix, ios-check, wasm-check, bench-smoke); branch-protection + required-checks docs in `CONTRIBUTING.md`; `apps/`/`tools/`/`benchmarks/` layout | [x] |
| T002 lint/format/hooks | E1-T2 | `rustfmt.toml`; workspace lints in root `Cargo.toml`; `tools/hooks/pre-commit` (fixed + clippy + secret scan, verified to block) with `install.sh`/`install.ps1`; tooling table in `CONTRIBUTING.md` | [x] |
| T003 README + contribution guide | E1-T3 | `README.md` (purpose/platforms/build/bench), `CONTRIBUTING.md` (branching, commits, review, protections), `CODE_OF_CONDUCT.md`, `.github/pull_request_template.md`, `.github/ISSUE_TEMPLATE/{bug_report,feature_request,config}.yml` | [x] |
| — (new task) stack decision record | E1-T4 | `docs/adr/0001-technology-stack.md` (Rust core + shells + WASM; spike evidence); `plan.md` filled with no NEEDS CLARIFICATION; `research.md` unknowns resolved | [x] |
| — (new task) reference device matrix | E1-T5 | `docs/architecture/reference-devices.md` (high/mid/low tiers, devices, OS versions, per-tier pass criteria); `spec.md` body + clarifications updated | [x] |
| T004 geometry format + serializer | E2-T1 | `crates/geometry` (f64 Path/Affine/Rect/Rgba8, FloatPath) + `crates/storage/src/format` (INKF v1 codec, CRC-32, golden length/CRC fixtures, proptest round-trips); `docs/architecture/geometry-format.md` | [x] |
| T005 persistence layer | E2-T2 | `crates/storage` `NotebookStore`: atomic temp+rename saves, crash recovery (tombsone/orphan cleanup), per-page isolation tests (`crates/storage/tests/`) | [x] |
| T006 rendering scaffold + interface | E2-T3, E2-T4, E2-T6 | `crates/rendering`: `FrameRenderer` (cull → tessellate → batch → RenderPlan), viewport culling, `FrameStats`; feature-gated wgpu backend with real-adapter smoke test; `docs/adr/0002-rendering-backend.md`; `contracts/svg-subset.md` | [x] |
| T007 undo/redo + change model | E2-T5 | `crates/state`: history/transactions/change model with property tests and redo-branch invariants | [x] |
| T008 benchmark harness | E2-T7 | `crates/bench`: `ink-bench` CLI (pan/zoom/draw workload, JSON schema, median/p95), baselines under `benchmarks/baselines/` (device-class scoped), regression gate (exit 3), CI `bench-smoke` job | [x] |

## Delivered traceability — E3/E4 (2026-10-12)

| Spec-kit task | Epic task | Delivered artifact | Done |
| --- | --- | --- | --- |
| T009 [US1] models | E3-T1 | `crates/core`: Notebook/Page/Viewport plus cascading rules and validation tests | [x] |
| T010 [US1] viewport | E3-T2 | `Viewport` floating-origin math (focal zoom, limits, renormalization) + `crates/rendering/src/cull.rs` wired into the pipeline | [x] |
| T011 [US1] stroke input | E3-T3 | `crates/tools`: `input.rs` (capture → smooth → fit, cheap preview), `pen.rs`, `node_edit.rs`, `optimize.rs` | [x] |
| T012 [US1] viewport persistence | E3-T4 | Viewport in the INKF page payload (`docs/architecture/geometry-format.md`); store restore + bit-identical replan tests | [x] |
| T013 [US1] undo/redo wiring | E3-T5 | `crates/state`: `Change::SetViewport`/`SetPath`, continuous gesture coalescing + `seal_continuous` | [x] |
| T014 [US1] 10k acceptance | E3-T6, E3-T7 | `crates/acceptance/tests/infinite_canvas_10k.rs`, `large_artwork.rs` (extreme coordinates, save/reopen/export integrity, layer optimization) | [x] |
| T015 [US2] model + styles | E4-T1 | `crates/core` model/styles/z-order plus serializer kind coverage — groups, z-index ties, paint order, text (`crates/storage/tests/round_trip.rs`) | [x] |
| T016 [US2] pen + shapes | E4-T2 | `crates/tools`: `pen.rs` (Bezier handles), `shape.rs`, `snap.rs` (grid, anchors, constraints); results recorded through `crates/state` | [x] |
| — (new task) node editing | E4-T3 | `crates/tools/src/node_edit.rs` (select/move/add/delete/convert, handle edits) with undo coverage | [x] |
| T017 [US2] boolean ops | E4-T4 | Kernel in `crates/geometry/src/boolean.rs` (union/subtract/intersect/exclude, degenerates, fuzz) + wrapper `crates/tools/src/boolean.rs` + `crates/acceptance/tests/boolean_ops.rs` | [x] |
| T018 [US2] styling | E4-T5 | Style schema (`crates/core`) + per-vertex sampling, dash and opacity (`crates/rendering/src/paint.rs`) + `styling_render.rs` round trip | [x] |
| — (new task) gradient mesh | E4-T6 | `MeshGradient` (core) + `crates/tools/src/mesh.rs` + bilinear grid sampling + `mesh_render.rs` + `contracts/svg-subset.md` export contract | [x] |
| — (new task) typography | E4-T7 | `crates/tools/src/text.rs` (built-in Ink Matrix font, layout, TextSession editing, text-on-path, outlines, fallback) + `Change::SetText` + `svg-subset.md` §4.3 + `typography.rs` acceptance | [x] |
| T019 [US2] toolset acceptance | E4-T8 | `crates/acceptance/tests/toolset.rs`: 8-tool artwork, boolean persistence, save/reopen, two full undo/redo cycles (M2) | [x] |

## Phase 3 — User Story 1: Infinite Canvas (complete, epic E3)

Goal: unbounded canvas with pan/zoom and stable viewport transforms
(epic E3; independent test: draw at extreme coordinates, pan/zoom, export
viewport, verify reversible transforms). Delivered — artifacts in the
E3/E4 traceability table above.

- [x] T009 [US1] Notebook and Page/View models (E3-T1)
- [x] T010 [US1] Canvas viewport pan/zoom handling (E3-T2)
- [x] T011 [US1] Input handling for drawing strokes (E3-T3)
- [x] T012 [US1] Persist viewport transforms with page state (E3-T4)
- [x] T013 [US1] Undo/redo for viewport and draw operations (E3-T5)
- [x] T014 [US1] Automated acceptance: 10,000 objects, no data loss, stable
  viewport transforms (E3-T6/E3-T7; M1)

## Phase 4 — User Story 2: Vector Toolset (complete, epic E4)

Delivered — artifacts in the E3/E4 traceability table above; the epic's
NEW tasks (node editing E4-T3, gradient mesh E4-T6, typography E4-T7) are
covered there as well.

- [x] T015 `VectorObject` schema + styles (E4-T1)
- [x] T016 Pen and shape primitives (E4-T2)
- [x] T017 Boolean path operations (E4-T4)
- [x] T018 Styling engine (fills/strokes/gradients) (E4-T5)
- [x] T019 Acceptance: representative art + boolean ops + persistence +
  undo/redo (E4-T8; M2)

## Phase 5 — User Story 3: Export Pipeline (pending, epic E5)

- [ ] T020 ExportJob model + runner scaffold (E5)
- [ ] T021 SVG export generator (subset/exporter form defined in
  `contracts/svg-subset.md`)
- [ ] T022 Safe SVG import with validation and graceful failure (reject limits
  defined in the contract)
- [ ] T023 PDF/PNG export pipeline (E5)
- [ ] T024 Export fidelity + malformed-SVG resilience tests (0.1% tolerance
  per research.md)

## Phase N — Polish & Cross-Cutting

- [ ] T025 [P] Documentation: keep `quickstart.md` and developer docs current
  — partially delivered (`README.md`, `CONTRIBUTING.md`, quickstart present);
  refreshed with each epic.

**Note**: template-era file paths (`src/...py`) are superseded by the Rust
layout — see `plan.md` (Structure Decision) and ADR 0001.

## Dependencies & Execution Order

- E1 → E2 → E3 (US1/MVP) → E4/E5 → E6 (performance closure, gated by E2-T7
  baselines) → device bring-up per the reference device matrix.
- E2-T7 (benchmarks) gates E3-T6 and all performance work in E6.

## Implementation Notes

- Definition of Done per epic: code merged, unit tests passing, acceptance
  criteria met, docs updated, no new lint findings, no benchmark regression —
  enforced by the pre-commit hook plus the CI jobs listed in CONTRIBUTING.md.
- `wasm32-unknown-unknown` UUID entropy uses getrandom's custom backend:
  `.cargo/config.toml` selects it and `crates/wasm` implements
  `__getrandom_v03_custom` against the host-provided `ink_host_entropy_fill`
  import — the workspace's single audited `unsafe` exception (`unsafe_code =
  deny`; see ADR 0001).
- The committed dev baseline currently records targets **not met** on the
  low-tier dev device; closure is scoped to E6 with the harness as proof.

## Next

- Next increment: **E5 — Export and Import Pipeline (US3)** per the epics
  backlog (SVG/PDF/PNG export, safe SVG import), building on the frozen
  SVG subset contract (`contracts/svg-subset.md`) and the toolset
  acceptance coverage delivered in E4.
