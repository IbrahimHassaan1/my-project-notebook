# Tasks: Infinite Drawing Notebook (Inkfinity)

**Feature dir**: specs/001-infinite-drawing-notebook

## Summary

- Spec-kit task skeleton: 25 tasks (T001–T025) across setup, foundations,
  user stories and polish. Delivery is organized by the Inkfinity epics
  (E1–E9); this file maps the skeleton onto delivered work.
- **E1 (engineering foundations) and E2 (core platform) are complete** —
  T001–T008 delivered 2026-10-12 in the Rust workspace (ADR 0001).
- US1–US3 tasks (T009–T025) are pending and map to epics E3–E5.
- MVP suggestion: E3 (US1, infinite canvas) next; the performance closure
  tracked in E6 is release-gating per the device matrix.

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

## Phase 3 — User Story 1: Infinite Canvas (pending)

Goal: unbounded canvas with pan/zoom and stable viewport transforms
(epic E3; independent test: draw at extreme coordinates, pan/zoom, export
viewport, verify reversible transforms).

- [ ] T009 [US1] Notebook and Page/View models — partially delivered in
  `crates/core` (`Notebook`, `Page`, `Viewport` with floating origin)
- [ ] T010 [US1] Canvas viewport pan/zoom handling (shell-level; E3)
- [ ] T011 [US1] Input handling for drawing strokes (E3)
- [ ] T012 [US1] Persist viewport transforms with page state — storage side
  done (E2-T2); wiring lands with E3
- [ ] T013 [US1] Undo/redo for viewport and draw operations — framework done
  (E2-T5); wiring lands with E3
- [ ] T014 [US1] Automated acceptance: 10,000 objects, no data loss, stable
  viewport transforms (E3 acceptance; harness ready via E2-T7)

## Phase 4 — User Story 2: Vector Toolset (pending, epic E4)

- [ ] T015 `VectorObject` schema + styles — delivered early in `crates/core`
- [ ] T016 Pen and shape primitives (E4)
- [ ] T017 Boolean path operations (E4)
- [ ] T018 Styling engine (fills/strokes/gradients) — model delivered in
  `crates/core`; editing UI lands with E4
- [ ] T019 Acceptance: representative art + boolean ops + persistence +
  undo/redo (E4)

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

- Next increment: **E3 — Infinite Canvas (MVP)** per the epics backlog,
  starting from the delivered core platform.
