# Infinite Drawing Notebook (Inkfinity)

## Overview

An infinite, vector-based notebook combining sketching and professional vector tools in one continuous canvas. Users can create notebooks, organize work into sections and pages-as-viewports, and export finished art to standard formats.

## User Stories

- As a creator, I can draw freely on an unbounded canvas so I can explore ideas without page limits.
- As a designer, I can use pen, shape, and boolean operations so I can produce precise vector artwork.
- As a user, I can export selected regions to SVG/PDF/PNG so I can publish or print my work.

## Functional Requirements

FR-001: Infinite Canvas - The system MUST provide an unbounded vector canvas supporting pan and zoom to arbitrary coordinates.

FR-002: Vector Toolset - The system MUST provide pen, shape primitives, boolean path operations, gradients, meshes, and typography tools comparable to professional vector editors.

FR-003: Export Pipeline - The system MUST export selected regions or artboards to SVG, PDF, and PNG with lossless SVG round-trip when possible.

FR-004: Performance Budget - Rendering and interaction pipeline MUST target 60 FPS with up to 10,000 visible vector objects and maintain input latency under 20 ms.

## Success Criteria

SC-001: 60 FPS on target devices during pan/zoom/draw with 10,000+ objects.

SC-002: Input latency below 20 ms measured end-to-end.

SC-003: SVG round-trip preserves geometry and styles for supported primitives.

**Benchmark Reference Devices:** A tiered, broad-spectrum matrix — high, mid and low tiers across Windows laptops, Apple Silicon Macs and iPads — with specific devices, OS versions and per-tier pass criteria, defined in [docs/architecture/reference-devices.md](../../docs/architecture/reference-devices.md). SC-001/SC-002 (60 FPS, <20 ms p95 input latency at 10,000 objects) apply in full to the **high tier**; the mid and low tiers have agreed degraded targets defined in the matrix.

## Scope

- In scope: core infinite canvas editing, vector toolset (pen, shapes, boolean ops, gradients, meshes, typography), export/import pipelines for SVG/PDF/PNG, notebooks/sections/viewports organization, performance and render pipeline optimizations required to meet BRD metrics.
- Out of scope for v1.0: full Adobe Illustrator parity for every advanced effect, proprietary AI-assisted auto-trace features, and licensed AI/EPS importers that require paid licenses beyond open interchange formats.


## Edge Cases

- Importing malformed SVGs should not crash the app; imports should fail gracefully with user-facing errors.
- Extremely large artworks should prompt the user to create a new notebook section or optimize layers.

## Assumptions

- Target platforms include Windows, macOS, iPadOS.
- Users have access to GPU-accelerated rendering on target devices.

## Acceptance Criteria

- Demonstration: create a 10,000-object scene and maintain 60 FPS on a reference device.
- Export test: round-trip an SVG and verify geometry and style preservation.

- Performance test: run an automated benchmark reproducing pan/zoom/draw workload with 10,000 objects and confirm median frame time corresponds to >=60 FPS and p95 input latency <20 ms.
- Export fidelity test: export/import round-trip an SVG containing strokes, fills, gradients, and boolean-combined shapes; verify geometry and style equivalence within defined tolerance (e.g., transform and path coordinate deltas under 0.1% where applicable).

## Per-Requirement Acceptance Tests

- FR-001 (Infinite Canvas): Pan and zoom to extreme coordinates and perform draw operations; verify no data loss, coordinates remain stable, and viewport transforms are reversible through export/import.
- FR-002 (Vector Toolset): For each core tool (pen, shape, boolean ops, gradients, meshes, typography) run an acceptance flow that creates representative art, performs boolean operations, edits nodes, and verifies shapes persist across undo/redo cycles and export round-trip.
- FR-003 (Export Pipeline): Execute export of selected artboard and region to SVG/PDF/PNG; import the SVG back and run an automated diff against original geometry within tolerance thresholds defined in Export fidelity test.
- FR-004 (Performance Budget): Run the automated benchmark described in Performance test; verify system meets the per-tier target frame rates and input latency for the device under test, per the reference device matrix.

## Notes

Derived from BRD: Business Objectives BO-1 through BO-5.

## Clarifications

### Session 2026-10-07

- Q: Which reference device set should we use for benchmarking the 60 FPS / <20 ms input-latency performance targets? (FR-004) → A: Option D (Broad spectrum: include low-end laptops and mid-tier mobile devices for wide coverage)

### Session 2026-10-12

- Q: How should the broad-spectrum clarification reconcile with the earlier three-device list in the spec body? (E1-T5) → A: Adopted the tiered matrix in `docs/architecture/reference-devices.md`: high/mid/low tiers (Windows laptops, Apple Silicon Macs, iPads) with specific devices, OS versions and pass criteria; full SC-001/SC-002 on high tier, agreed degraded targets on mid/low tiers.
- Q: Which export fidelity tolerance applies to round-trip tests? (SC-003) → A: Coordinate deltas < 0.1% remain the agreed tolerance (recorded in research.md; reflected in the export fidelity test).
