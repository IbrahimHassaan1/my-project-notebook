# The `INKF` geometry and document format (v1)

Status: **frozen at v1** while `CURRENT_VERSION = 1` in `crates/storage`.
Normative implementation: `crates/storage/src/format/`. Any change to the
byte layout requires a version bump plus a migration arm in
`format::migrate` and regenerated golden fingerprints (see below).

## Goals

- **Lossless**: a decoded document is bit-for-bit equal to the encoded one;
  encoding validates first and never silently normalizes a value.
- **Compact**: varint counts, `f64` only where coordinates need it, `f32`
  for opacity/offsets, fixed UUIDs.
- **Precision-safe for the infinite canvas**: all coordinates are `f64`
  little-endian; extreme coordinates (~1e9 and beyond) survive exactly.
- **Total decoding**: every malformed input fails with a structured
  `FormatError`; the decoder never panics and never leaves partial state.

## File container

```text
offset  size  field
0       4     magic "INKF"
4       2     format version (u16 LE)
6       1     file kind (1 = notebook index, 2 = page)
7       1     flags (must be 0 in v1)
8       8     payload length in bytes (u64 LE)
16      4     payload CRC-32 (u32 LE, IEEE, over the payload bytes)
20      N     payload
```

Strictness rules enforced by `split()` / `sniff()`:

- unknown magic, kind or non-zero flags are rejected;
- `version > CURRENT_VERSION` is rejected (`FromFuture`);
- the declared length must equal the actual remaining byte count;
- the stored CRC must equal the computed CRC of the payload;
- decoders consume the payload exactly; leftover bytes are an error.

`FileKind::NotebookIndex` is stored as `notebook.ink`, `FileKind::Page` as
`pages/<page-uuid>.inkp` (see `crates/storage/src/store.rs`).

## Primitives

| Name    | Encoding                                  |
|---------|-------------------------------------------|
| varint  | unsigned LEB128, max 10 bytes (u64)       |
| string  | varint byte length + UTF-8 bytes          |
| vec2    | `f64` x, `f64` y                          |
| affine  | 6 × `f64` (a, b, c, d, e, f)              |
| rgba8   | 4 bytes (r, g, b, a)                      |
| bool    | 1 byte (0/1)                              |
| uuid    | 16 raw bytes (network order)              |

Corruptions that decoding rejects: NaN/±Inf floats (`NonFiniteValue`),
varints longer than 10 bytes (`MalformedVarint`), over-long strings and
counts past the per-record limits in `format::codec` (e.g. `MAX_OBJECTS`,
`MAX_POINTS`, `MAX_MESH_VERTICES`, `MAX_GROUP_CHILDREN`), invalid UTF-8,
and unknown enum tags.

## Page payload (kind 2)

```text
page id           uuid (16 bytes)
notebook id       uuid (16 bytes)
title             string
created_at        i64 (ms since epoch)
viewport          vec2 center, f64 zoom        (zoom > 0)
scene             varint object count, then objects in paint order
```

Validation before encoding and after decoding: viewport zoom is finite and
positive, every object validates, ids are unique (`Scene::validate`).

## Object records

```text
object id         uuid
kind              0 = path | 1 = group | 2 = text
                    group: varint child count, then child uuids
                    text: text record (below)
path              varint verb count, verb tags, varint point count, points
transform         affine
style             see below
z_index           i64
name              0 = none | 1 + string
```

Verb tags: `0 move_to, 1 line_to, 2 quad_to, 3 cubic_to, 4 close`.
Points are `vec2`s; the verb stream is not re-validated structurally beyond
bounds — model validation runs after decoding.

Text record (kind 2; E4-T7):

```text
text              string (content, multi-line via \n)
font_family       string (family chain, stored verbatim for export fallback)
font_size         f64 (em size)
line_height       f64 (multiple of the font size)
letter_spacing    f64 (extra advance per character)
align             u8 (0 left, 1 center, 2 right)
```

A text object stores both the editable spec and its outline `path`
(possibly empty until layout or convert-to-outlines runs); both round-trip
exactly.

## Style stack

```text
fills             varint count; each:
                    paint, f32 opacity (0..=1), u8 fill rule (0 nonzero, 1 even-odd)
strokes           varint count; each:
                    paint, f64 width, u8 cap (0 butt, 1 round, 2 square),
                    u8 join (0 miter, 1 round, 2 bevel), f64 miter limit,
                    varint dash count (even, 0 = solid), f64 lengths
opacity           f32 (0..=1)
blend mode        u8 (0 normal ... 5 lighten)
```

Paint tags and payloads:

| tag | paint           | payload                                            |
|-----|-----------------|----------------------------------------------------|
| 0   | none            | —                                                  |
| 1   | solid           | rgba8                                              |
| 2   | linear gradient | gradient record                                    |
| 3   | radial gradient | gradient record                                    |
| 4   | mesh gradient   | u32 cols, u32 rows, varint vertex count, vertices |

Gradient record: `varint stops; each {f32 offset (0..=1), rgba8}; vec2 start;
vec2 end`. Radial gradients interpret `start` as the center and the distance
`start→end` as the radius (same record, different semantics).

Mesh vertices: `vec2 pos, rgba8 color`; `(cols + 1) * (rows + 1)` must equal
the vertex count.

## Notebook index payload (kind 1)

```text
notebook id       uuid
title             string
created_at        i64
metadata          varint count; each: string key, string value
                  (BTreeMap order: sorted by key)
page ids          varint count; each uuid (unique, no duplicates)
```

## Versioning and migration

- `CURRENT_VERSION = 1`; v1 is the baseline, so `migrate` has no arms yet.
- Additive kind tags stay inside v1: documents that never use them encode
  byte-identically (pinned by the golden fingerprints), and older readers
  reject only the documents that do, with `UnknownTag` instead of
  misreading them (text = kind tag 2, E4-T7).
- When the layout changes: bump `CURRENT_VERSION`, add a
  `n => migrate_n_to_n_plus_1` arm that is a pure byte-to-byte transform,
  and regenerate the golden fingerprints in
  `crates/storage/tests/round_trip.rs` (constants are pinned by design:
  an accidental layout change must fail CI instead of silently shipping).

## Testing obligations (E2-T1)

- lossless round trip: seed matrix + `proptest` property
  (`tests/round_trip.rs`);
- corrupted-input suite: single-bit flips over a whole file must all be
  rejected (`format::tests::single_bit_flips_are_always_rejected`),
  truncation at every prefix length, malformed varints, non-finite values;
- 10k-object read/write timing: `tests/perf_smoke.rs` (debug budget) and
  the `ink-bench` harness (release budgets, E2-T7);
- format stability: golden `(length, CRC-32)` pins for one handcrafted
  page and notebook fixture;
- kind coverage (E4-T1/E4-T7): mixed kinds with groups, z-index ties and
  paint order (`mixed_kinds_groups_and_z_order_round_trip`) and text
  metrics/alignment (`text_objects_round_trip_with_metrics_and_alignment`)
  in `tests/round_trip.rs`.
