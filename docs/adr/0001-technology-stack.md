# ADR 0001: Technology stack — shared Rust core with per-platform shells and a WebAssembly target

- **Status:** Accepted (E1-T4 deliverable; supersedes the Python-flavored
  paths in the original spec-kit task templates)
- **Date:** 2026-10-12
- **Deciders:** Inkfinity project (E1 engineering foundations)
- **Related:** [ADR 0002](0002-rendering-backend.md) (rendering backend: wgpu),
  spec FR-004/SC-001/SC-002, `docs/architecture/reference-devices.md`

## Context

Inkfinity must deliver an interactive vector editor on Windows desktop, macOS
(Apple Silicon), iPadOS and — later — the browser, from one product codebase
team. The governing constraint is FR-004: **60 FPS and <20 ms input latency
with up to 10,000 visible vector objects**, on reference devices ranging from
high-tier desktops down to mid-tier tablets (see the device matrix). The
original task templates assumed Python (`src/storage/geometry_serializer.py`
etc.), which cannot meet that budget on iPadOS-class hardware and does not
package for iPadOS at all.

The stack must also satisfy the constitution: safety-first data integrity
(atomic, recoverable storage), deterministic performance (benchmarks as
acceptance criteria), test-first verification, and secure defaults with no
interpreter-level surprises.

## Options considered

| Option | Pros | Cons | Verdict |
| --- | --- | --- | --- |
| Python + Qt (task-file default) | Fastest prototyping; rich ecosystem | GIL + interpreter overhead cannot hold the 10k-object / 60 FPS realtime budget on mid-tier devices; PySide is not a practical iPadOS distribution path; native performance ceiling | Rejected |
| TypeScript + Electron (desktop-first) | One UI codebase; web reach | No iPadOS target for Electron; 10k-object canvas budgets at the mercy of the JS/GPU bridge; battery and memory cost | Rejected for the core |
| C++ core + per-platform shells | Native performance; mature vector libraries (Skia) | Memory-safety burden on a data-integrity-critical app; three build toolchains; slow iteration | Rejected |
| Flutter/Dart (single UI codebase) | One codebase including iPadOS; Impeller GPU path | Professional vector-editor needs (custom tessellation, stroke dashing, mesh gradients, typography fidelity) fight framework abstractions; thin ecosystem for this domain | Rejected |
| **Rust core workspace + thin per-platform shells + WASM target** | Memory safety with native performance; one shared, testable core; wgpu covers DX12/Metal/Vulkan **and WebGPU** (ADR 0002); zero-cost FFI to Swift/C/TS | FFI boundaries to design and maintain; three shells to build; team must work in Rust | **Chosen** |

## Decision

1. **Language: Rust** (edition 2024, MSRV 1.85), one Cargo workspace with
   `unsafe_code = deny` (audited shell-FFI islands: the wasm host-import and
   the native `ink-flutter` C-ABI) and clippy
   enforced in CI.
2. **Project structure:**

   ```text
   crates/     geometry, core, storage, state, rendering, bench, wasm, flutter, acceptance
   apps/       per-platform shells (Windows, macOS/iPadOS, web, Flutter) — later epics
   tools/      developer tooling (hooks, scripts)
   benchmarks/ device-class baselines (tracked) + results (ignored)
   docs/       ADRs and architecture docs; specs/ — spec-driven artifacts
   ```

3. **Shells:** Windows desktop native app embedding the core; macOS/iPadOS
   SwiftUI app embedding the core (Metal via wgpu); web TypeScript shell over
   the `ink-wasm` C-ABI entry crate (no wasm-bindgen). Per-shell UI framework
   details are decided in the shell epics; this ADR fixes the language, the
   shared-core model and the repository structure.
4. **Rendering:** wgpu with CPU (lyon) surface-space tessellation — see
   [ADR 0002](0002-rendering-backend.md).
5. **Quality gates:** every commit passes `cargo fmt`/`clippy` (local hook +
   CI `lint`), workspace tests run on Windows/macOS/Linux in CI, the shared
   core cross-compiles for `aarch64-apple-ios` and `wasm32-unknown-unknown`,
   and `ink-bench` guards performance against committed baselines.

## Spike evidence (E1-T4.2)

The spike is the actual `crates/` core rather than throwaway prototypes; it
was measured with the E2-T7 harness (release builds, Windows dev laptop with
an NVIDIA MX130 — a **low-tier** reference device):

- **10,000 curved objects:** frame planning (cull → tessellate → batch) median
  **243 ms**, p95 295 ms; tessellation is ≈98% of frame time. This validates
  the architecture (correct output, stable at ±1e9 coordinates) while being
  honest that **60 FPS is not yet met** on low-tier hardware — closing that
  gap is the optimization epic (E6), with baselines in place to prove it.
  As a side effect the harness caught and we fixed an O(n²) id-lookup hot
  path (538 ms → 243 ms median).
- **Storage:** 10,000-object page encode/decode at 278 ms / 322 ms (debug)
  bounds the load side of the same workload.
- **GPU path:** the offscreen wgpu backend renders through the real DX12
  adapter on the dev machine (automated smoke test, ~3 s including setup).
- **Cross-compilation:** CI jobs continuously check the core for
  `aarch64-apple-ios` and `wasm32-unknown-unknown` (added in E1-T1), giving
  early warning on the non-Windows targets before the shells exist.

Candidate options above were evaluated analytically (framework coverage,
packaging paths, realtime budget on mid-tier hardware); the measured spike
ran on the chosen stack because the rejected candidates fail the platform or
budget requirements before rendering quality is even a question.

## Consequences

- **Positive:** one verified core for all platforms; memory safety without
  giving up native performance; deterministic, headless-testable pipeline
  (GPU-free CI stays green); WebGPU reach for the browser shell comes from
  the same renderer stack; FR-004 performance work has a single place to
  happen, measured by one harness.
- **Negative / risks:**
  - FFI surface must stay small and stable; each shell owns its binding layer.
  - Three shells means three small UI codebases; accepted as the price of
    native feel per platform.
  - Rust learning curve for contributors; mitigated by strict tooling
    (`fmt`, `clippy`, tests) and documented conventions (CONTRIBUTING.md).
  - The measured budget is not yet met on low-tier devices (see evidence);
    mitigated by the benchmark-first constitution and tracked in the E6 epic.

## Compliance check (E1-T4 acceptance)

- E1-T4.1 evaluate languages/frameworks — done above (options table, decided
  against the FR-004 budget and packaging constraints).
- E1-T4.2 prototype a 10,000-path spike — done; evidence section records
  measured numbers and their limits.
- E1-T4.3 record the decision and fill the implementation plan — this ADR plus
  `specs/001-infinite-drawing-notebook/plan.md`, completed with no
  `[NEEDS CLARIFICATION]` entries; resolutions recorded in `research.md`.
