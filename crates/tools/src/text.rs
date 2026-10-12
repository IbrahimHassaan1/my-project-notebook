//! # Typography (E4-T7)
//!
//! Text objects ([`ink_core::TextSpec`]) carry editable content; outline
//! geometry is generated here. The engine ships one deterministic built-in
//! face — **Ink Matrix**, a 5x7 bitmap-matrix font — so layout, editing,
//! outlines and on-path text work without external font files and stay
//! bit-reproducible across platforms.
//!
//! Metrics (one *cell* = `size / 10`; the table is 5 cells wide, 7 tall):
//! - glyph box: 5 x 7 cells = 0.5 x 0.7 em, cap top 0.15 em below line top
//! - baseline: 0.85 em below the line top
//! - advance: 6 cells = 0.6 em, the same average advance that
//!   [`ink_core::TextSpec::estimated_bounds`] assumes — laid-out ink stays
//!   inside the estimate, so culling before layout is conservative
//!
//! Set bit-runs become filled rectangles, merged greedily into maximal
//! rectangles, so the outline geometry is true fillable paths. Lowercase
//! maps to uppercase; characters missing from the table draw the `?` glyph
//! (the deterministic fallback, see [`resolve_family`]).
//!
//! Editing is [`TextSession`] (caret as a character index with line-aware
//! movement). [`to_outlines`] converts a text object for exact export;
//! the export/import contract lives in `contracts/svg-subset.md` §4.3.

use ink_core::{ObjectKind, TextAlign, TextSpec, VectorObject};
use ink_geometry::{Path, Rect, Vec2, polyline_length, walk_polyline};

/// Name of the built-in deterministic face.
pub const DEFAULT_FAMILY: &str = "Ink Matrix";

/// The families the engine can render without embedded font files.
const BUILTIN_FAMILIES: &[&str] = &["Ink Matrix"];

/// Rows in a glyph table entry (top to bottom).
const GLYPH_ROWS: usize = 7;
/// Columns in a glyph table entry (left to right).
const GLYPH_COLS: usize = 5;
/// Cell subdivisions of the em size: one cell = `size / 10`.
const CELLS_PER_EM: f64 = 10.0;
/// Character advance in ems, kept equal to the model's average-advance
/// estimate so laid-out ink fits inside [`ink_core::TextSpec::estimated_bounds`].
const ADVANCE_EM: f64 = 0.6;
/// Character advance in cells.
const ADVANCE_CELLS: f64 = ADVANCE_EM * CELLS_PER_EM;
/// Distance from the line top to the baseline, in ems.
const BASELINE_EM: f64 = 0.85;
/// Half of the 5-cell-wide glyph box, in cells.
const CENTER_CELLS: f64 = 2.5;

/// The built-in 5x7 bitmap face.
///
/// Each entry is `(ascii, rows)`; rows run top to bottom and each row's
/// bits read left to right (bit 4 is the leftmost column). Lowercase is
/// mapped to uppercase before lookup.
const GLYPHS: &[(u8, [u8; GLYPH_ROWS])] = &[
    (b' ', [0, 0, 0, 0, 0, 0, 0]),
    (
        b'!',
        [
            0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100,
        ],
    ),
    (
        b'"',
        [
            0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
    ),
    (
        b'#',
        [
            0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010,
        ],
    ),
    (
        b'$',
        [
            0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100,
        ],
    ),
    (
        b'%',
        [
            0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011,
        ],
    ),
    (
        b'&',
        [
            0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101,
        ],
    ),
    (
        b'\'',
        [
            0b00100, 0b00100, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
    ),
    (
        b'(',
        [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
    ),
    (
        b')',
        [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
    ),
    (
        b'*',
        [
            0b00000, 0b00100, 0b10101, 0b01110, 0b10101, 0b00100, 0b00000,
        ],
    ),
    (
        b'+',
        [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
    ),
    (
        b',',
        [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01000,
        ],
    ),
    (
        b'-',
        [
            0b00000, 0b00000, 0b00000, 0b01110, 0b00000, 0b00000, 0b00000,
        ],
    ),
    (
        b'.',
        [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
        ],
    ),
    (
        b'/',
        [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
    ),
    (
        b'0',
        [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
    ),
    (
        b'1',
        [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
    ),
    (
        b'2',
        [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
    ),
    (
        b'3',
        [
            0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
        ],
    ),
    (
        b'4',
        [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
    ),
    (
        b'5',
        [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
    ),
    (
        b'6',
        [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'7',
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
    ),
    (
        b'8',
        [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'9',
        [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
    ),
    (
        b':',
        [
            0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000,
        ],
    ),
    (
        b';',
        [
            0b00000, 0b01100, 0b01100, 0b00000, 0b00000, 0b01100, 0b01000,
        ],
    ),
    (
        b'<',
        [
            0b00001, 0b00010, 0b00100, 0b01000, 0b00100, 0b00010, 0b00001,
        ],
    ),
    (
        b'=',
        [
            0b00000, 0b00000, 0b01110, 0b00000, 0b01110, 0b00000, 0b00000,
        ],
    ),
    (
        b'>',
        [
            0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000,
        ],
    ),
    (
        b'?',
        [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100,
        ],
    ),
    (
        b'@',
        [
            0b01110, 0b10001, 0b10111, 0b10101, 0b10111, 0b10000, 0b01110,
        ],
    ),
    (
        b'A',
        [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'B',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
    ),
    (
        b'C',
        [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
    ),
    (
        b'D',
        [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
    ),
    (
        b'E',
        [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
    ),
    (
        b'F',
        [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
    ),
    (
        b'G',
        [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
    ),
    (
        b'H',
        [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'I',
        [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111,
        ],
    ),
    (
        b'J',
        [
            0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
    ),
    (
        b'K',
        [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
    ),
    (
        b'L',
        [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
    ),
    (
        b'M',
        [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'N',
        [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        b'O',
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'P',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
    ),
    (
        b'Q',
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
    ),
    (
        b'R',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
    ),
    (
        b'S',
        [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
    ),
    (
        b'T',
        [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
    ),
    (
        b'U',
        [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        b'V',
        [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
    ),
    (
        b'W',
        [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
    ),
    (
        b'X',
        [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
    ),
    (
        b'Y',
        [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
    ),
    (
        b'Z',
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
    ),
    (
        b'[',
        [
            0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110,
        ],
    ),
    (
        b'\\',
        [
            0b10000, 0b01000, 0b01000, 0b00100, 0b00010, 0b00010, 0b00001,
        ],
    ),
    (
        b']',
        [
            0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110,
        ],
    ),
    (
        b'^',
        [
            0b00100, 0b01010, 0b10001, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
    ),
    (
        b'_',
        [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111,
        ],
    ),
    (
        b'`',
        [
            0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
    ),
    (
        b'{',
        [
            0b00110, 0b00100, 0b00100, 0b01000, 0b00100, 0b00100, 0b00110,
        ],
    ),
    (
        b'|',
        [
            0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
    ),
    (
        b'}',
        [
            0b01100, 0b00100, 0b00100, 0b00010, 0b00100, 0b00100, 0b01100,
        ],
    ),
    (
        b'~',
        [
            0b00000, 0b00000, 0b01101, 0b10110, 0b00000, 0b00000, 0b00000,
        ],
    ),
];

/// The bitmap rows for one character (lowercase maps to uppercase,
/// unknown characters draw `?`).
fn glyph_rows(ch: char) -> [u8; GLYPH_ROWS] {
    let byte = if ch.is_ascii() {
        ch.to_ascii_uppercase() as u8
    } else {
        b'?'
    };
    let entry = GLYPHS
        .iter()
        .find(|(candidate, _)| *candidate == byte)
        .or_else(|| GLYPHS.iter().find(|(candidate, _)| *candidate == b'?'));
    entry.map_or([0; GLYPH_ROWS], |(_, rows)| *rows)
}

/// One maximal rectangle of glyph ink, in grid cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GlyphRect {
    /// Leftmost column.
    col: usize,
    /// Topmost row.
    row: usize,
    /// Width in columns.
    cols: usize,
    /// Height in rows.
    rows: usize,
}

/// Whether the bit at `(col, row)` is set (bit 4 is the leftmost column).
fn bit(glyph: &[u8; GLYPH_ROWS], col: usize, row: usize) -> bool {
    glyph[row] & (1u8 << (GLYPH_COLS - 1 - col)) != 0
}

/// Merges the glyph's set bits into maximal rectangles (greedy, row-major,
/// deterministic); every ink cell is covered exactly once.
fn glyph_rects(ch: char) -> Vec<GlyphRect> {
    let glyph = glyph_rows(ch);
    let mut used = [[false; GLYPH_COLS]; GLYPH_ROWS];
    let mut rects = Vec::new();
    for row in 0..GLYPH_ROWS {
        for col in 0..GLYPH_COLS {
            if !bit(&glyph, col, row) || used[row][col] {
                continue;
            }
            let mut cols = 1;
            while col + cols < GLYPH_COLS && bit(&glyph, col + cols, row) && !used[row][col + cols]
            {
                cols += 1;
            }
            let mut rows = 1;
            'grow: while row + rows < GLYPH_ROWS {
                let span_free = (col..col + cols)
                    .all(|cc| bit(&glyph, cc, row + rows) && !used[row + rows][cc]);
                if !span_free {
                    break 'grow;
                }
                rows += 1;
            }
            for row_slice in &mut used[row..row + rows] {
                for cell in &mut row_slice[col..col + cols] {
                    *cell = true;
                }
            }
            rects.push(GlyphRect {
                col,
                row,
                cols,
                rows,
            });
        }
    }
    rects
}

/// The advance width of a run, using the same average-advance formula as
/// [`ink_core::TextSpec::estimated_bounds`]: `chars * 0.6 em` plus
/// `chars - 1` letter-spacing gaps.
fn run_advance(chars: usize, size: f64, spacing: f64) -> f64 {
    chars as f64 * ADVANCE_EM * size + chars.saturating_sub(1) as f64 * spacing
}

/// The horizontal origin of a run for the given alignment.
fn align_origin(advance: f64, align: TextAlign) -> f64 {
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => -advance * 0.5,
        TextAlign::Right => -advance,
    }
}

/// Appends one glyph's filled rectangles at `(x, top)`, `cell` per grid
/// unit.
fn push_glyph(path: &mut Path, ch: char, x: f64, top: f64, cell: f64) {
    for rect in glyph_rects(ch) {
        path.push_rect(&Rect::new(
            x + rect.col as f64 * cell,
            top + rect.row as f64 * cell,
            rect.cols as f64 * cell,
            rect.rows as f64 * cell,
        ));
    }
}

/// Lays out a text spec into outline geometry in object space (y grows
/// downward; the first line box starts at the origin).
///
/// Alignment shifts each line: left-aligned lines start at the anchor,
/// center-aligned runs are centered on it and right-aligned runs end on
/// it, using the same advance widths as the model's estimated bounds.
/// Invalid metrics (per [`TextSpec::validate`]) yield an empty path.
#[must_use]
pub fn layout_path(spec: &TextSpec) -> Path {
    let mut path = Path::new();
    if spec.validate().is_err() {
        return path;
    }
    let cell = spec.font_size / CELLS_PER_EM;
    let step = ADVANCE_CELLS * cell + spec.letter_spacing;
    let line_advance = spec.font_size * spec.line_height;
    let glyph_offset = BASELINE_EM * spec.font_size - GLYPH_ROWS as f64 * cell;
    let mut line_top = 0.0;
    for line in spec.lines() {
        let chars: Vec<char> = line.chars().collect();
        let advance = run_advance(chars.len(), spec.font_size, spec.letter_spacing);
        let mut x = align_origin(advance, spec.align);
        for ch in chars {
            push_glyph(&mut path, ch, x, line_top + glyph_offset, cell);
            x += step;
        }
        line_top += line_advance;
    }
    path
}

/// Creates a text object with its outline geometry already laid out.
#[must_use]
pub fn text_object(spec: TextSpec) -> VectorObject {
    let path = layout_path(&spec);
    let mut object = VectorObject::new_text(spec);
    object.path = path;
    object
}

/// Recomputes a text object's outline geometry from its [`TextSpec`]
/// (call after any edit of the spec). Returns `false` for non-text objects.
pub fn relayout(object: &mut VectorObject) -> bool {
    let path = match &object.kind {
        ObjectKind::Text { text } => layout_path(text),
        _ => return false,
    };
    object.path = path;
    true
}

/// Converts a text object into an equivalent path object (T7.3).
///
/// The outline geometry is the object's current path, or a fresh layout
/// when the path is still empty. The result keeps the id, transform, style,
/// z-index and name but is a plain [`ObjectKind::Path`] with no editable
/// text payload; callers replace the original with a remove/insert pair so
/// the conversion is a single undoable step. Returns `None` for non-text
/// objects and for text that lays out to nothing.
#[must_use]
pub fn to_outlines(object: &VectorObject) -> Option<VectorObject> {
    let ObjectKind::Text { text } = &object.kind else {
        return None;
    };
    let path = if object.path.is_empty() {
        layout_path(text)
    } else {
        object.path.clone()
    };
    if path.is_empty() {
        return None;
    }
    let mut outlined = object.clone();
    outlined.kind = ObjectKind::Path;
    outlined.path = path;
    Some(outlined)
}

/// Baseline-aligned placement of one glyph on a path direction.
fn push_glyph_on_path(path: &mut Path, ch: char, pos: Vec2, dir: Vec2, cell: f64) {
    let to_world = |x: f64, y: f64| {
        let local_x = x - CENTER_CELLS * cell;
        let local_y = y - GLYPH_ROWS as f64 * cell;
        Vec2::new(
            pos.x + local_x * dir.x - local_y * dir.y,
            pos.y + local_x * dir.y + local_y * dir.x,
        )
    };
    for rect in glyph_rects(ch) {
        let x0 = rect.col as f64 * cell;
        let y0 = rect.row as f64 * cell;
        let x1 = x0 + rect.cols as f64 * cell;
        let y1 = y0 + rect.rows as f64 * cell;
        path.move_to(to_world(x0, y0));
        path.line_to(to_world(x1, y0));
        path.line_to(to_world(x1, y1));
        path.line_to(to_world(x0, y1));
        path.close();
    }
}

/// Lays text along a baseline path (T7.2, basic single-run text-on-path).
///
/// The first flattened subpath with at least two points provides the
/// baseline; `start_offset` positions the run's start along its arc length.
/// Each glyph's baseline sits *on* the path, rotated to the local tangent;
/// glyphs whose center falls outside `0..=length` are dropped. Newlines
/// become spaces (a single run), and alignment shifts the run along the
/// path like [`layout_path`] shifts it around the anchor. `\n` handling and
/// the drop rule are the documented basic behavior — there is no
/// per-glyph curvature correction.
#[must_use]
pub fn layout_on_path(
    spec: &TextSpec,
    baseline: &Path,
    start_offset: f64,
    flatten_tolerance: f64,
) -> Path {
    let mut path = Path::new();
    if spec.validate().is_err() {
        return path;
    }
    let Some(points) = baseline
        .flatten_subpaths(flatten_tolerance)
        .into_iter()
        .find(|subpath| subpath.points.len() >= 2)
        .map(|subpath| subpath.points)
    else {
        return path;
    };
    let total = polyline_length(&points);
    if !total.is_finite() || total <= 0.0 {
        return path;
    }
    let start = if start_offset.is_finite() {
        start_offset
    } else {
        0.0
    };
    let cell = spec.font_size / CELLS_PER_EM;
    let step = ADVANCE_CELLS * cell + spec.letter_spacing;
    let chars: Vec<char> = spec
        .text
        .chars()
        .map(|ch| if ch == '\n' { ' ' } else { ch })
        .collect();
    let advance = run_advance(chars.len(), spec.font_size, spec.letter_spacing);
    let mut center = start + align_origin(advance, spec.align) + CENTER_CELLS * cell;
    for ch in chars {
        if (0.0..=total).contains(&center) {
            if let Some((pos, dir)) = walk_polyline(&points, center) {
                push_glyph_on_path(&mut path, ch, pos, dir, cell);
            }
        }
        center += step;
    }
    path
}

/// Interactive editing session for a text object's content (T7.2).
///
/// The caret is a character index (`0..=char_count`); all edits mutate the
/// [`TextSpec`] in place. Vertical movement preserves the column and clamps
/// to shorter lines; every `move_*`, `home`, `end`, `backspace` and `delete`
/// returns whether the session changed, so callers can decide when to emit
/// an undo entry (pair edits with [`relayout`] and `ink_state`'s
/// `Change::SetText`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextSession {
    spec: TextSpec,
    caret: usize,
}

impl TextSession {
    /// Starts a session with the caret at the end of the content.
    #[must_use]
    pub fn new(spec: TextSpec) -> Self {
        let caret = spec.text.chars().count();
        Self { spec, caret }
    }

    /// The editable spec.
    #[must_use]
    pub fn spec(&self) -> &TextSpec {
        &self.spec
    }

    /// The content.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.spec.text
    }

    /// The caret's character index.
    #[must_use]
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Consumes the session and returns the edited spec.
    #[must_use]
    pub fn into_spec(self) -> TextSpec {
        self.spec
    }

    /// Moves the caret to a character index (clamped to the content).
    /// Returns whether it moved.
    pub fn set_caret(&mut self, caret: usize) -> bool {
        let clamped = caret.min(self.spec.text.chars().count());
        let moved = clamped != self.caret;
        self.caret = clamped;
        moved
    }

    /// Inserts one character at the caret.
    pub fn insert(&mut self, ch: char) {
        let mut buf = [0u8; 4];
        self.insert_str(ch.encode_utf8(&mut buf));
    }

    /// Inserts a string at the caret.
    pub fn insert_str(&mut self, text: &str) {
        let at = self.byte_index(self.caret);
        self.spec.text.insert_str(at, text);
        self.caret += text.chars().count();
    }

    /// Deletes the character before the caret. Returns whether it deleted.
    pub fn backspace(&mut self) -> bool {
        if self.caret == 0 {
            return false;
        }
        let start = self.byte_index(self.caret - 1);
        let end = self.byte_index(self.caret);
        self.spec.text.replace_range(start..end, "");
        self.caret -= 1;
        true
    }

    /// Deletes the character at the caret. Returns whether it deleted.
    pub fn delete(&mut self) -> bool {
        if self.caret >= self.spec.text.chars().count() {
            return false;
        }
        let start = self.byte_index(self.caret);
        let end = self.byte_index(self.caret + 1);
        self.spec.text.replace_range(start..end, "");
        true
    }

    /// Moves the caret one character left. Returns whether it moved.
    pub fn move_left(&mut self) -> bool {
        if self.caret == 0 {
            false
        } else {
            self.caret -= 1;
            true
        }
    }

    /// Moves the caret one character right. Returns whether it moved.
    pub fn move_right(&mut self) -> bool {
        if self.caret >= self.spec.text.chars().count() {
            false
        } else {
            self.caret += 1;
            true
        }
    }

    /// Moves the caret to the start of its line. Returns whether it moved.
    pub fn home(&mut self) -> bool {
        let (line, _) = self.line_col();
        let Some((start, _)) = line_span(&self.spec.text, line) else {
            return false;
        };
        self.set_caret(start)
    }

    /// Moves the caret to the end of its line. Returns whether it moved.
    pub fn end(&mut self) -> bool {
        let (line, _) = self.line_col();
        let Some((_, end)) = line_span(&self.spec.text, line) else {
            return false;
        };
        self.set_caret(end)
    }

    /// Moves the caret up one line, preserving the column (clamped to the
    /// shorter line's end). Returns whether it moved.
    pub fn move_up(&mut self) -> bool {
        let (line, col) = self.line_col();
        if line == 0 {
            return false;
        }
        let Some((start, end)) = line_span(&self.spec.text, line - 1) else {
            return false;
        };
        let target = start + col.min(end - start);
        self.set_caret(target)
    }

    /// Moves the caret down one line, preserving the column (clamped to the
    /// shorter line's end). Returns whether it moved.
    pub fn move_down(&mut self) -> bool {
        let (line, col) = self.line_col();
        let Some((start, end)) = line_span(&self.spec.text, line + 1) else {
            return false;
        };
        let target = start + col.min(end - start);
        self.set_caret(target)
    }

    /// The caret's `(line, column)` (both zero-based, in characters).
    #[must_use]
    pub fn line_col(&self) -> (usize, usize) {
        let mut line = 0;
        let mut col = 0;
        for (i, ch) in self.spec.text.chars().enumerate() {
            if i >= self.caret {
                break;
            }
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    fn byte_index(&self, char_index: usize) -> usize {
        self.spec
            .text
            .char_indices()
            .nth(char_index)
            .map_or(self.spec.text.len(), |(i, _)| i)
    }
}

/// The character span `(start, end_exclusive)` of one line; the newline
/// itself is excluded from the span.
fn line_span(text: &str, line: usize) -> Option<(usize, usize)> {
    let mut start = 0;
    let mut current = 0;
    for (i, ch) in text.chars().enumerate() {
        if ch == '\n' {
            if current == line {
                return Some((start, i));
            }
            current += 1;
            start = i + 1;
        }
    }
    if current == line {
        Some((start, text.chars().count()))
    } else {
        None
    }
}

/// Whether the engine can render `name` without a font file (the built-in
/// deterministic face or a spelling variant of it).
#[must_use]
pub fn is_font_available(name: &str) -> bool {
    let normalized = normalize_family(name);
    BUILTIN_FAMILIES
        .iter()
        .any(|builtin| normalize_family(builtin) == normalized)
}

/// Resolves a font-family chain (T7.4) to a renderable family.
///
/// The chain is walked left to right, skipping empty entries; the first
/// family the engine can render wins. With a single shipped face this
/// resolves to [`DEFAULT_FAMILY`] for any input — the fallback for unknown
/// fonts — and the walk keeps the documented first-available semantics for
/// when more faces ship. Export/import rules live in `svg-subset.md` §4.3.
#[must_use]
pub fn resolve_family(chain: &str) -> &'static str {
    for name in chain.split(',') {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = normalize_family(trimmed);
        if let Some(builtin) = BUILTIN_FAMILIES
            .iter()
            .find(|builtin| normalize_family(builtin) == normalized)
        {
            return builtin;
        }
    }
    DEFAULT_FAMILY
}

/// Case- and punctuation-insensitive family-name comparison key.
fn normalize_family(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn horizontal_baseline(length: f64) -> Path {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(length, 0.0));
        path
    }

    fn vertical_baseline(length: f64) -> Path {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(0.0, length));
        path
    }

    fn assert_within_estimate(spec: &TextSpec) {
        let estimate = spec.estimated_bounds();
        let bounds = layout_path(spec).bounds().expect("layout draws ink");
        assert!(
            bounds.x >= estimate.x - 1e-9
                && bounds.x + bounds.w <= estimate.x + estimate.w + 1e-9
                && bounds.y >= estimate.y - 1e-9
                && bounds.y + bounds.h <= estimate.y + estimate.h + 1e-9,
            "layout {bounds:?} escapes estimate {estimate:?}"
        );
    }

    #[test]
    fn every_printable_ascii_character_has_ink() {
        for code in 33u8..=126 {
            let ch = char::from(code);
            let path = layout_path(&TextSpec::new(ch.to_string(), 10.0));
            assert!(!path.is_empty(), "glyph for {ch:?} draws nothing");
        }
        let mut all: String = (33u8..=126).map(char::from).collect();
        all.push_str(" inkfinity");
        let drawn = layout_path(&TextSpec::new(all.clone(), 12.0));
        assert!(!drawn.is_empty());
        assert_eq!(drawn, layout_path(&TextSpec::new(all.clone(), 12.0)));
        assert_eq!(drawn, layout_path(&TextSpec::new(all.to_uppercase(), 12.0)));
    }

    #[test]
    fn lowercase_and_unknown_characters_use_fallback_glyphs() {
        assert_eq!(
            layout_path(&TextSpec::new("abc", 10.0)),
            layout_path(&TextSpec::new("ABC", 10.0))
        );
        assert_eq!(
            layout_path(&TextSpec::new("é", 10.0)),
            layout_path(&TextSpec::new("?", 10.0))
        );
    }

    #[test]
    fn single_glyph_layout_uses_cell_metrics() {
        let path = layout_path(&TextSpec::new("A", 10.0));
        // "A" merges into 4 rectangles; each is move + 3 lines + close.
        assert_eq!(path.verb_count(), 20);
        assert_eq!(path.bounds(), Some(Rect::new(0.0, 1.5, 5.0, 7.0)));
    }

    #[test]
    fn layout_stays_inside_the_model_estimate() {
        assert_within_estimate(&TextSpec::new("Hello World", 12.0));
        assert_within_estimate(&TextSpec::new("Hello World", 12.0).with_align(TextAlign::Center));
        assert_within_estimate(&TextSpec::new("Hello World", 12.0).with_align(TextAlign::Right));
        assert_within_estimate(&TextSpec::new("AB\nWXYZ\nM", 10.0));
        let mut spaced = TextSpec::new("Inkfinity", 9.0);
        spaced.letter_spacing = 2.0;
        assert_within_estimate(&spaced);
        let mut tight = TextSpec::new("Inkfinity", 9.0).with_align(TextAlign::Center);
        tight.letter_spacing = -0.5;
        assert_within_estimate(&tight);
        let mut tall = TextSpec::new("AB\nCD", 14.0);
        tall.line_height = 1.0;
        assert_within_estimate(&tall);
    }

    #[test]
    fn alignment_shifts_lines_around_the_anchor() {
        let left = layout_path(&TextSpec::new("AB", 10.0)).bounds().unwrap();
        let center = layout_path(&TextSpec::new("AB", 10.0).with_align(TextAlign::Center))
            .bounds()
            .unwrap();
        let right = layout_path(&TextSpec::new("AB", 10.0).with_align(TextAlign::Right))
            .bounds()
            .unwrap();
        assert_eq!(left.x, 0.0);
        assert_eq!(center.x, -6.0);
        assert_eq!(right.x, -12.0);
        // "A\nAB" centered: each line centers on the anchor by its own width.
        let mixed = layout_path(&TextSpec::new("A\nAB", 10.0).with_align(TextAlign::Center))
            .bounds()
            .unwrap();
        assert_eq!(mixed.x, -6.0);
        assert_eq!(mixed.x + mixed.w, 5.0);
    }

    #[test]
    fn multiline_lines_advance_by_line_height() {
        let bounds = layout_path(&TextSpec::new("A\nA", 10.0)).bounds().unwrap();
        assert_eq!(bounds.y, 1.5);
        assert_eq!(bounds.y + bounds.h, 20.5);
    }

    #[test]
    fn letter_spacing_offsets_and_spaces_advance_without_ink() {
        let mut spaced = TextSpec::new("AB", 10.0);
        spaced.letter_spacing = 2.0;
        assert_eq!(layout_path(&spaced).bounds().unwrap().w, 13.0);
        assert_eq!(
            layout_path(&TextSpec::new("A ", 10.0)),
            layout_path(&TextSpec::new("A", 10.0))
        );
        assert!(layout_path(&TextSpec::new(" ", 10.0)).is_empty());
        let leading = layout_path(&TextSpec::new("  A", 10.0)).bounds().unwrap();
        assert_eq!(leading.x, 12.0);
    }

    #[test]
    fn invalid_metrics_lay_out_to_nothing() {
        assert!(layout_path(&TextSpec::new("A", f64::NAN)).is_empty());
        assert!(layout_path(&TextSpec::new("A", 0.0)).is_empty());
        let mut bad = TextSpec::new("A", 10.0);
        bad.letter_spacing = f64::INFINITY;
        assert!(layout_path(&bad).is_empty());
    }

    #[test]
    fn text_objects_lay_out_and_relayout() {
        let mut object = text_object(TextSpec::new("Hi", 12.0));
        assert!(matches!(object.kind, ObjectKind::Text { .. }));
        let first = object.path.clone();
        assert!(!first.is_empty());
        assert_eq!(object.world_bounds(), first.bounds());
        let ObjectKind::Text { text } = &mut object.kind else {
            unreachable!("kind checked above")
        };
        text.text = "Higher".into();
        assert!(relayout(&mut object));
        assert_ne!(object.path, first);
        assert!(!relayout(&mut VectorObject::new_path(Path::new())));
    }

    #[test]
    fn on_path_places_glyph_baseline_on_a_horizontal_path() {
        let path = layout_on_path(
            &TextSpec::new("A", 10.0),
            &horizontal_baseline(100.0),
            0.0,
            0.1,
        );
        assert_eq!(path.verb_count(), 20);
        // The same ink as plain layout, shifted down so the baseline sits on the path.
        assert_eq!(path.bounds(), Some(Rect::new(0.0, -7.0, 5.0, 7.0)));
    }

    #[test]
    fn on_path_rotates_glyphs_with_the_tangent() {
        let path = layout_on_path(
            &TextSpec::new("A", 10.0),
            &vertical_baseline(80.0),
            0.0,
            0.1,
        );
        assert_eq!(path.bounds(), Some(Rect::new(0.0, 0.0, 7.0, 5.0)));
    }

    #[test]
    fn on_path_drops_glyphs_past_the_end_and_shifts_with_the_offset() {
        let short = horizontal_baseline(15.0);
        let long = horizontal_baseline(100.0);
        assert_eq!(
            layout_on_path(&TextSpec::new("ABCD", 10.0), &short, 0.0, 0.1),
            layout_on_path(&TextSpec::new("ABC", 10.0), &short, 0.0, 0.1)
        );
        assert_eq!(
            layout_on_path(&TextSpec::new("ABC", 10.0), &long, 0.0, 0.1).verb_count(),
            75
        );
        assert_eq!(
            layout_on_path(&TextSpec::new("ABCD", 10.0), &long, 0.0, 0.1).verb_count(),
            95
        );
        let at_zero = layout_on_path(&TextSpec::new("A", 10.0), &long, 0.0, 0.1);
        let shifted = layout_on_path(&TextSpec::new("A", 10.0), &long, 6.0, 0.1);
        let (a, b) = (at_zero.bounds().unwrap(), shifted.bounds().unwrap());
        assert!((b.x - a.x - 6.0).abs() < 1e-12);
    }

    #[test]
    fn on_path_needs_a_usable_baseline() {
        let spec = TextSpec::new("A", 10.0);
        assert!(layout_on_path(&spec, &Path::new(), 0.0, 0.1).is_empty());
        let mut dot = Path::new();
        dot.move_to(Vec2::ZERO);
        assert!(layout_on_path(&spec, &dot, 0.0, 0.1).is_empty());
        // Newlines in a single run become spaces.
        let path = layout_on_path(
            &TextSpec::new("A\nB", 10.0),
            &horizontal_baseline(100.0),
            0.0,
            0.1,
        );
        assert_eq!(
            path.verb_count(),
            layout_on_path(
                &TextSpec::new("A B", 10.0),
                &horizontal_baseline(100.0),
                0.0,
                0.1
            )
            .verb_count()
        );
    }

    #[test]
    fn session_edit_sequence_is_line_aware() {
        let mut session = TextSession::new(TextSpec::new("ac", 12.0));
        assert_eq!(session.caret(), 2);
        assert!(session.move_left());
        session.insert('b');
        assert_eq!(session.text(), "abc");
        assert_eq!(session.caret(), 2);
        assert!(session.backspace());
        assert_eq!(session.text(), "ac");
        assert!(session.delete());
        assert_eq!(session.text(), "a");
        session.insert_str("\nxy");
        assert_eq!(session.text(), "a\nxy");
        assert_eq!(session.caret(), 4);
        assert_eq!(session.line_col(), (1, 2));
        assert!(session.move_up());
        assert_eq!(session.line_col(), (0, 1));
        assert!(session.move_down());
        assert_eq!(session.line_col(), (1, 1));
        assert!(session.home());
        assert_eq!(session.caret(), 2);
        assert!(!session.home());
        assert!(session.end());
        assert_eq!(session.caret(), 4);
        assert!(!session.end());
        assert!(!session.move_right());
        assert!(session.move_left());
        session.set_caret(0);
        assert!(!session.backspace());
        assert!(session.delete());
        assert_eq!(session.text(), "\nxy");
        assert_eq!(session.into_spec().text, "\nxy");
    }

    #[test]
    fn empty_session_is_inert() {
        let mut session = TextSession::new(TextSpec::new("", 12.0));
        assert!(!session.move_left());
        assert!(!session.move_right());
        assert!(!session.backspace());
        assert!(!session.delete());
        assert!(!session.home());
        assert!(!session.end());
        assert!(!session.move_up());
        assert!(!session.move_down());
        session.insert('x');
        assert_eq!(session.text(), "x");
    }

    #[test]
    fn to_outlines_preserves_identity_and_reuses_existing_geometry() {
        let object = text_object(TextSpec::new("Hi", 12.0));
        let outlined = to_outlines(&object).expect("text converts");
        assert_eq!(outlined.kind, ObjectKind::Path);
        assert_eq!(outlined.id, object.id);
        assert_eq!(outlined.transform, object.transform);
        assert_eq!(outlined.style, object.style);
        assert_eq!(outlined.z_index, object.z_index);
        assert_eq!(outlined.path, object.path);

        let mut custom = object.clone();
        let mut manual = Path::new();
        manual.push_rect(&Rect::new(1.0, 2.0, 3.0, 4.0));
        custom.path = manual.clone();
        assert_eq!(to_outlines(&custom).unwrap().path, manual);

        assert!(to_outlines(&VectorObject::new_path(Path::new())).is_none());
        assert!(to_outlines(&text_object(TextSpec::new("", 12.0))).is_none());
    }

    #[test]
    fn family_chains_resolve_with_fallback() {
        assert_eq!(resolve_family(""), DEFAULT_FAMILY);
        assert_eq!(resolve_family("Helvetica, Arial"), DEFAULT_FAMILY);
        assert_eq!(resolve_family("Inter, Ink Matrix"), "Ink Matrix");
        assert_eq!(resolve_family("ink matrix"), DEFAULT_FAMILY);
        assert!(is_font_available("INK MATRIX"));
        assert!(is_font_available("InkMatrix"));
        assert!(!is_font_available("Helvetica"));
        assert!(!is_font_available(""));
    }
}
