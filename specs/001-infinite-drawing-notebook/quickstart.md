# Quickstart: Validate Infinite Drawing Notebook

## Purpose
Run a minimal validation scenario to verify core flows: create notebook, draw objects, export SVG, and verify export/import round-trip.

## Prerequisites
- Checkout repository at project root
- Built development binary or start dev server (platform-specific)

## Steps
1. Create a new notebook named "QS Test"
2. Create a new page/view and draw 500 simple vector objects (shapes/paths)
3. Perform boolean union on a subset of shapes
4. Export the selected page region to `out.svg`
5. Import `out.svg` into a new page and run a geometry equivalence script to compare main paths

## Expected Outcome
- Import succeeds without crashes
- Geometry diffs within export tolerance (0.1%)
- Basic UI flows are functional
