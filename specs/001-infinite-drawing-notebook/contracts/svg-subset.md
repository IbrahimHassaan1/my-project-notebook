# Contract: Supported SVG Subset (v1.0)

- **Status:** Normative for the SVG exporter/importer work (gates E4-T6/E4-T7)
  and referenced by E5 import/export tasks.
- **Task:** E2-T6 (supported primitives, attributes, transforms and style
  features; behavior for unsupported features; diagnostics policy).
- **Related:** spec FR-003 / SC-003 (lossless round-trip when possible),
  edge case "malformed SVGs must not crash", research decision "geometry
  tolerance 0.1%", `docs/architecture/geometry-format.md` (ink model).

This document defines exactly which SVG constructs ink documents can
represent, how out-of-subset content behaves on import, and what the
exporter is allowed to emit. It is the single source of truth for the
round-trip acceptance tests.

## 0. Guarantee tiers

Every construct below belongs to exactly one tier:

| Tier | Meaning | Round-trip outcome |
| --- | --- | --- |
| **L** — Lossless | Exact model representation | Bit-exact after import→export→import (f64 parse of the exporter's shortest decimal) |
| **T** — Within tolerance | Represented by a documented approximation | Geometry delta < 0.1% (SC-003 / research decision) |
| **D** — Degraded + warning | Imported approximately, warning recorded | Stable after first import (exporter emits the canonical form) |
| **X** — Dropped + warning | Element/subtree skipped, warning recorded | Content absent; user is warned |
| **R** — Rejected | Whole file refused with user-facing error | Nothing imported; no panic |

The importer **never panics** on any input; malformed content is an error
message, not a crash (spec edge case).

## 1. Document structure

| SVG construct | Tier | Mapping / behavior |
| --- | --- | --- |
| `<svg>` root with `width`, `height`, `viewBox` | L | Parsed; `viewBox` min-x/min-y becomes a world-space translation applied to children (no rescale); importer consumes width/height only for diagnostics |
| `preserveAspectRatio` (non-default) | D | `IMP_PRESERVE_ASPECT_RATIO_IGNORED`: treated as default (`xMidYMid meet`) |
| `x`/`y` on nested `<svg>` | X | Nested `<svg>` unsupported |
| `<defs>` | L | Supported only as a container for `<linearGradient>`/`<radialGradient>`; other defs content follows its own row |
| `<title>` / `<desc>` | L / X | `<title>` → `VectorObject.name`; `<desc>`, `<metadata>` ignored |
| `id`, `class`, `data-*` | L (ignored) | Not mapped to the model; no warnings |
| `<a>` | X (unwrap) | Children imported, `<a>` itself dropped, `IMP_UNSUPPORTED_DROPPED` |
| `xml:space`, comments, PIs | L (ignored) | Skipped silently |

**Document-order rule:** element order in the SVG becomes ink paint order
(`z_index` increasing). The exporter writes objects in paint order.

## 2. Geometry primitives

All geometry maps onto `ink_geometry::Path` (verbs: MoveTo, LineTo, QuadTo,
CubicTo, Close; f64 points) plus an `Affine` object transform.

| SVG | Tier | Mapping |
| --- | --- | --- |
| `<path>` M/L/H/V/C/S/Q/T/Z (both cases) | L | Direct mapping; `H/V/S/T` are normalized to their equivalent `L/C/Q` forms on import (the exporter always emits the long forms) |
| `<path>` A/a (arcs) | T | Endpoint→center conversion, split into ≤90° cubic segments; max deviation < 0.03% of radius ≪ 0.1% budget (`IMP_ARC_TO_CUBIC` info warning) |
| `<rect>` (no rx/ry) | L | Closed 4-verb rectangle |
| `<rect>` with rx/ry | T | Rounded corners as quarter-ellipse cubics; deviation < 0.03% of corner radius (`IMP_ROUNDED_RECT_TO_CUBIC`) |
| `<circle>` / `<ellipse>` | T | Four cubic segments (same bound as above, `IMP_ELLIPSE_TO_CUBIC`) |
| `<line>` | L | Open 2-verb path |
| `<polyline>` | L | Open path |
| `<polygon>` | L | Closed path |
| `<g>` | L | Organizational group (`ObjectKind::Group`); transforms are composed onto children at import (documented flattening — no visual change since transforms compose exactly) |
| `<g opacity>` | D | Child opacities multiplied by the group value (`IMP_GROUP_OPACITY_APPROXIMATED`); exporter never emits group opacity |

## 3. Transforms

| SVG | Tier | Mapping |
| --- | --- | --- |
| `transform` with `matrix(a b c d e f)`, `translate`, `scale`, `rotate`, `skewX`, `skewY` (list, any order) | L | Composed into one `Affine`; exporter emits a single `matrix(...)` |
| `transform-origin`, CSS `transform` property | X | `IMP_UNSUPPORTED_DROPPED` (importer ignores the attribute, geometry unchanged) |

## 4. Style and paint

| SVG | Tier | Mapping |
| --- | --- | --- |
| Presentation attributes AND inline `style=""` (subset of declarations) | L | Both forms parsed; inline style wins over presentation attribute (SVG cascade order) |
| `<style>` stylesheets, CSS selectors, external CSS | X | `IMP_CSS_STYLESHEET_IGNORED`; styles from attribute/style-subset still apply |
| `fill`/`stroke`: `none` | L | No fill layer / no stroke layer |
| Solid colors: `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, full SVG named color table | L | `Rgba8` (8-bit quantization applies — channel error ≤ 1/255, within style tolerance) |
| `currentColor` | D | Resolves to opaque black (`IMP_CURRENT_COLOR_BLACK`); `color` inheritance unsupported |
| `fill-rule` nonzero / evenodd | L | `FillRule` |
| `fill-opacity` | L | `Fill.opacity` |
| `stroke-opacity` | L | Multiplied into the stroke paint's alpha (same ≤ 1/255 quantization) |
| `opacity` (shape-level) | L | `Style.opacity` (f32) |
| `stroke-width` (user units, > 0) | L | `Stroke.width`; `stroke-width="0"` or negative → no stroke layer (`IMP_ZERO_WIDTH_IGNORED`) |
| `stroke-linecap` butt/round/square | L | `LineCap` |
| `stroke-linejoin` miter/round/bevel | L | `LineJoin` |
| `stroke-miterlimit` | L | `Stroke.miter_limit` |
| `stroke-dasharray` (absolute lengths) | L (model) | `Stroke.dash`; the renderer draws the pattern (E4-T5.1), and storage/round-trip are exact |
| `stroke-dashoffset` | D | `IMP_DASH_OFFSET_IGNORED` (no model field) |
| `vector-effect="non-scaling-stroke"` | D | `IMP_NON_SCALING_STROKE_IGNORED` |
| `mix-blend-mode` / `style="mix-blend-mode"` (non-normal) | D | `IMP_BLEND_MODE_IGNORED` (model has the slot; import keeps Normal) |
| `paint-order`, `stroke-alignment`, `marker-*` | D / X | `IMP_UNSUPPORTED_DROPPED` per attribute |

### 4.1 Gradients

| SVG | Tier | Mapping |
| --- | --- | --- |
| `<linearGradient>` x1/y1/x2/y2, `userSpaceOnUse` | L | `Paint::LinearGradient` (stops → `GradientStop`) |
| `<linearGradient>` `objectBoundingBox` units | T | Converted to user space using the object's bounding box at import (exact for the object; stable because the exporter always writes `userSpaceOnUse`) |
| `gradientTransform` (linear) | T | Composed into the gradient's start/end points (affine-exact for translation/rotation/uniform scale; skew/non-uniform reported via `IMP_GRADIENT_TRANSFORM_APPROXIMATED`) |
| `<radialGradient>` circular (cx, cy, r; no fx/fy/fr) | L | `Paint::RadialGradient` (center → start, edge point → end) |
| `<radialGradient>` with `fx`/`fy` focal or `fr` | T | Focal dropped, circle best-fit (`IMP_FOCAL_GRADIENT_APPROXIMATED`) |
| `spreadMethod="pad"` | L | Default behavior |
| `spreadMethod="reflect"` / `"repeat"` | D | `IMP_SPREAD_METHOD_IGNORED` (padded) |
| `<stop offset>` | L | Clamped into 0..=1 (out-of-range clamp is `IMP_STOP_OFFSET_CLAMPED`) |
| `stop-color` / `stop-opacity` | L | `GradientStop` color; stop-opacity multiplies alpha |

### 4.2 Meshes (non-SVG model feature)

`Paint::Mesh` has no SVG equivalent. Export **approximates**: each mesh
paint flattens into one `<path>` per triangle — two per grid cell, in
row-major cell order, split on the cell's corner-`00`-to-corner-`11`
diagonal — with a solid fill equal to the rounded per-vertex average of
the triangle's three corner colors (`EXP_MESH_PAINT_FLATTENED`). The
executable reference for this approximation is
`ink_rendering::flatten_mesh` (`crates/rendering/src/paint.rs`); the
exporter maps the returned object-space points through the object
transform. Import yields individual filled paths — mesh structure is not
reconstructible (Tier D, documented).

### 4.3 Text (E4-T7)

Editable text exports as `<text>` (canonical form): `font-family` carries
the stored chain **verbatim**, `font-size` the em size, `text-anchor` the
alignment, `letter-spacing` is written only when nonzero, and every line is
a `<tspan>` with explicit absolute `x`/`y`. Outline geometry from
convert-to-outlines exports exactly like any other `<path>` — nothing about
it is text-specific.

| SVG | Tier | Mapping |
| --- | --- | --- |
| `<text>` with plain content / `<tspan>` lines | L | `TextSpec.text`; a tspan-per-line import joins lines with `\n`; `x`/`y` + `transform` place the anchor |
| `font-family` (any value) | L (stored) / D (render) | Stored verbatim as the chain; rendering resolves through `ink_tools::resolve_family` (`crates/tools/src/text.rs`): the first family with a shipped face wins, otherwise the built-in `Ink Matrix` face renders the text (`IMP_FONT_UNKNOWN`, info). No font is ever embedded or fetched — rendering is deterministic on every platform |
| `font-size` (> 0, user units) | L | `TextSpec.font_size`; missing → 16 (`IMP_TEXT_SIZE_DEFAULTED`) |
| `letter-spacing` (absolute lengths) | L | `TextSpec.letter_spacing`; `normal`/missing → 0 |
| `text-anchor` start/middle/end | L | `TextAlign::{Left, Center, Right}` |
| `font-weight`, `font-style`, `font-stretch` | D | Ignored, single face (`IMP_FONT_VARIANT_IGNORED`) |
| per-line `y`/`dy` on tspans | D | `line_height` = Δy / font-size; inconsistent or absent advance → the model default 1.2 (`IMP_TEXT_LINE_HEIGHT_APPROXIMATED`, stable after first import) |
| `<textPath>`, `rotate`, `textLength`, `lengthAdjust`, `dx`/`dy` lists, `writing-mode`, `dominant-baseline` | X | `IMP_UNSUPPORTED_DROPPED` per element/attribute |
| text object with custom outline geometry (e.g. on-path text laid out by `ink_tools::layout_on_path`) | D | Exported as outlined `<path>`s (`EXP_TEXT_OUTLINED`); geometry is exact, but the editable payload does not survive import (path objects) |

Fallback rules (T7.4): unknown families render with the built-in face and
characters outside its table render the `?` glyph — both deterministic and
covered by `crates/tools/src/text.rs` tests. The exporter keeps the chain
verbatim so that other SVG consumers can substitute their own fonts; the
app's own round trip always reproduces the stored `TextSpec` exactly.

## 5. Out-of-subset elements (all Tier X unless noted)

Dropped with `IMP_UNSUPPORTED_DROPPED` + element name, subtree skipped:

`<use>`, `<symbol>`, `<switch>`, `<image>`, `<foreignObject>`, `<pattern>`,
`<clipPath>` and `clip-path` attribute, `<mask>` and `mask` attribute,
`<filter>` and `filter` attribute, `<marker>` and `marker-*` attributes,
`<animate>`, `<animateTransform>`, `<set>`, `<script>`, `<style>`
(see §4), `<metadata>`.

## 6. Numeric fidelity

- The model stores `f64`; the exporter writes the shortest decimal that
  round-trips (`f64` `Display`), which the importer parses back exactly.
- Accepted import syntax: decimal and scientific notation. Percentage
  lengths and CSS units (`em`, `%`, `pt` on geometry) are unsupported →
  `IMP_UNSUPPORTED_UNIT` (element defaulted or dropped: `IMP_UNSUPPORTED_DROPPED`
  for geometry-critical attributes).

## 7. Diagnostics policy (E2-T6.2)

Import produces an `ImportReport`:

```text
ImportReport {
    objects: Vec<VectorObject>,      // everything that survived
    warnings: Vec<ImportWarning>,    // non-fatal, per construct
    view_box: Option<(f64, f64, f64, f64)>,
}

ImportWarning { code: &'static str, message: String, element: Option<String>, count: u64 }
```

- **D warnings** degrade a construct the user can see; **X warnings** mean
  content was dropped. Both are surfaced in the UI as a single
  "imported with N warnings" affordance with per-code detail (E4).
- Repeated occurrences of one code collapse into one entry with `count`.
- **R (reject)** cases are, exhaustively: malformed XML; a `DOCTYPE` with
  entity declarations (external entities are never resolved or fetched);
  input larger than 128 MiB; more than 2,000,000 elements; more than
  50,000,000 total path commands. Rejections return a user-facing message;
  the app keeps running with no partial import.
- The exporter emits warnings only for `EXP_*` codes (§4.2 and hairline
  `stroke-width` below 1e-4 → clamped, `EXP_HAIRLINE_MIN_WIDTH`).

## 8. Exporter obligations (canonical form)

- Only Tier-L constructs plus the canonical form of Tier-T/D content are
  emitted; the exporter is round-trip-stable by construction: import
  (export x) is idempotent.
- All geometry is written as `<path>` with explicit long-form commands and
  absolute coordinates; shapes are never emitted as `<circle>`/`<rect>` etc.
- Every object writes its full style stack as presentation attributes;
  gradients live in `<defs>` with `userSpaceOnUse`; transforms are single
  `matrix(...)`.
- `stroke-dasharray` is emitted from `Stroke.dash` when non-empty.
- Text objects export as the canonical `<text>` form (§4.3) when their
  outlines are empty or exactly the built-in layout; text with custom
  outlines (e.g. on-path) exports as `<path>` with `EXP_TEXT_OUTLINED`.

## 9. Test obligations (binding for E4-T6/E4-T7)

1. A feature corpus covering every Tier-L row must round-trip with node
   equality of the ink model (ids/timestamps excluded).
2. Tier-T rows: geometry diff < 0.1%; exact for everything else.
3. Tier-D rows: import produces the documented approximation **and** the
   warning code; re-export is stable.
4. Tier-X rows: element absent + warning code present.
5. R rows: malformed/unsafe/oversized inputs return errors, never panic
   (fuzz-style corpus, mirrors the storage corruption suite).
6. Verification entry point: `specs/001-infinite-drawing-notebook/quickstart.md`
   SVGO round-trip step once E4-T6 exists.
