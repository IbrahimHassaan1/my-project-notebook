//! Model serialization: [`ink_core`] types to/from payload bytes.
//!
//! Encoding entry points validate the model first and normalize nothing:
//! a value that would not survive a round trip is a `FormatError` at encode
//! time, never a silent mutation. Decoding enforces hard limits against
//! hostile inputs (counts, string lengths, mesh sizes) on top of the
//! structural checks performed by [`crate::error::FormatError`].

use ink_core::{
    BlendMode, Fill, FillRule, Gradient, GradientStop, LineCap, LineJoin, MeshGradient, MeshVertex,
    Notebook, NotebookId, ObjectId, ObjectKind, Page, PageId, Paint, Scene, Stroke, Style,
    TextAlign, TextSpec, TimestampMs, VectorObject, Viewport,
};
use ink_geometry::{Affine, Path, Rgba8, Vec2, Verb};

use super::io::{Decoder, Encoder};
use crate::error::FormatError;

/// Maximum objects in one scene.
pub const MAX_OBJECTS: usize = 5_000_000;
/// Maximum verbs in one path.
pub const MAX_VERBS: usize = 20_000_000;
/// Maximum points in one path.
pub const MAX_POINTS: usize = 60_000_000;
/// Maximum gradient stops.
pub const MAX_STOPS: usize = 4_096;
/// Maximum fills or strokes per style.
pub const MAX_PAINT_LAYERS: usize = 1_024;
/// Maximum dash pattern entries.
pub const MAX_DASH_ENTRIES: usize = 1_024;
/// Maximum mesh vertices.
pub const MAX_MESH_VERTICES: usize = 4_000_000;
/// Maximum UTF-8 length for any string field.
pub const MAX_STRING_LEN: usize = 64 * 1024;
/// Maximum pages in one notebook index.
pub const MAX_PAGES: usize = 1_000_000;
/// Maximum metadata entries.
pub const MAX_METADATA_ENTRIES: usize = 4_096;
/// Maximum group children.
pub const MAX_GROUP_CHILDREN: usize = 1_000_000;

// ---------------------------------------------------------------------------
// Encoding (validated, then infallible)
// ---------------------------------------------------------------------------

fn enc_rgba(enc: &mut Encoder, c: Rgba8) {
    enc.bytes(&[c.r, c.g, c.b, c.a]);
}

fn enc_vec2(enc: &mut Encoder, v: Vec2) {
    enc.f64(v.x);
    enc.f64(v.y);
}

fn enc_affine(enc: &mut Encoder, m: &Affine) {
    enc.f64(m.a);
    enc.f64(m.b);
    enc.f64(m.c);
    enc.f64(m.d);
    enc.f64(m.e);
    enc.f64(m.f);
}

fn enc_path(enc: &mut Encoder, path: &Path) {
    enc.varint(path.verb_count() as u64);
    for verb in path.verbs() {
        enc.u8(match verb {
            Verb::MoveTo => 0,
            Verb::LineTo => 1,
            Verb::QuadTo => 2,
            Verb::CubicTo => 3,
            Verb::Close => 4,
        });
    }
    enc.varint(path.point_count() as u64);
    for p in path.points() {
        enc_vec2(enc, *p);
    }
}

fn enc_gradient(enc: &mut Encoder, g: &Gradient) {
    enc.varint(g.stops.len() as u64);
    for stop in &g.stops {
        enc.f32(stop.offset);
        enc_rgba(enc, stop.color);
    }
    enc_vec2(enc, g.start);
    enc_vec2(enc, g.end);
}

fn enc_mesh(enc: &mut Encoder, mesh: &MeshGradient) {
    enc.u32(mesh.cols);
    enc.u32(mesh.rows);
    enc.varint(mesh.vertices.len() as u64);
    for v in &mesh.vertices {
        enc_vec2(enc, v.pos);
        enc_rgba(enc, v.color);
    }
}

fn enc_paint(enc: &mut Encoder, paint: &Paint) {
    match paint {
        Paint::None => enc.u8(0),
        Paint::Solid(c) => {
            enc.u8(1);
            enc_rgba(enc, *c);
        }
        Paint::LinearGradient(g) => {
            enc.u8(2);
            enc_gradient(enc, g);
        }
        Paint::RadialGradient(g) => {
            enc.u8(3);
            enc_gradient(enc, g);
        }
        Paint::Mesh(m) => {
            enc.u8(4);
            enc_mesh(enc, m);
        }
    }
}

fn enc_style(enc: &mut Encoder, style: &Style) {
    enc.varint(style.fills.len() as u64);
    for fill in &style.fills {
        enc_paint(enc, &fill.paint);
        enc.f32(fill.opacity);
        enc.u8(match fill.fill_rule {
            FillRule::NonZero => 0,
            FillRule::EvenOdd => 1,
        });
    }
    enc.varint(style.strokes.len() as u64);
    for stroke in &style.strokes {
        enc_paint(enc, &stroke.paint);
        enc.f64(stroke.width);
        enc.u8(match stroke.cap {
            LineCap::Butt => 0,
            LineCap::Round => 1,
            LineCap::Square => 2,
        });
        enc.u8(match stroke.join {
            LineJoin::Miter => 0,
            LineJoin::Round => 1,
            LineJoin::Bevel => 2,
        });
        enc.f64(stroke.miter_limit);
        enc.varint(stroke.dash.len() as u64);
        for d in &stroke.dash {
            enc.f64(*d);
        }
    }
    enc.f32(style.opacity);
    enc.u8(match style.blend_mode {
        BlendMode::Normal => 0,
        BlendMode::Multiply => 1,
        BlendMode::Screen => 2,
        BlendMode::Overlay => 3,
        BlendMode::Darken => 4,
        BlendMode::Lighten => 5,
    });
}

fn enc_text(enc: &mut Encoder, text: &TextSpec) {
    enc.string(&text.text);
    enc.string(&text.font_family);
    enc.f64(text.font_size);
    enc.f64(text.line_height);
    enc.f64(text.letter_spacing);
    enc.u8(match text.align {
        TextAlign::Left => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
    });
}

fn enc_object(enc: &mut Encoder, obj: &VectorObject) {
    enc.bytes(&obj.id.to_bytes());
    match &obj.kind {
        ObjectKind::Path => enc.u8(0),
        ObjectKind::Group { children } => {
            enc.u8(1);
            enc.varint(children.len() as u64);
            for child in children {
                enc.bytes(&child.to_bytes());
            }
        }
        ObjectKind::Text { text } => {
            enc.u8(2);
            enc_text(enc, text);
        }
    }
    enc_path(enc, &obj.path);
    enc_affine(enc, &obj.transform);
    enc_style(enc, &obj.style);
    enc.i64(obj.z_index);
    match &obj.name {
        Some(name) => {
            enc.bool(true);
            enc.string(name);
        }
        None => enc.bool(false),
    }
}

fn enc_scene(enc: &mut Encoder, scene: &Scene) {
    enc.varint(scene.len() as u64);
    for obj in scene.objects() {
        enc_object(enc, obj);
    }
}

// ---------------------------------------------------------------------------
// Decoding (total; every failure is a FormatError)
// ---------------------------------------------------------------------------

fn dec_rgba(dec: &mut Decoder<'_>) -> Result<Rgba8, FormatError> {
    let b = dec.bytes(4)?;
    Ok(Rgba8::new(b[0], b[1], b[2], b[3]))
}

fn dec_vec2(dec: &mut Decoder<'_>) -> Result<Vec2, FormatError> {
    Ok(Vec2::new(dec.f64()?, dec.f64()?))
}

fn dec_affine(dec: &mut Decoder<'_>) -> Result<Affine, FormatError> {
    Ok(Affine::new(
        dec.f64()?,
        dec.f64()?,
        dec.f64()?,
        dec.f64()?,
        dec.f64()?,
        dec.f64()?,
    ))
}

fn dec_path(dec: &mut Decoder<'_>) -> Result<Path, FormatError> {
    let verb_count = dec.varint_usize()?;
    if verb_count > MAX_VERBS {
        return Err(FormatError::LengthMismatch(format!(
            "path verb count {verb_count} exceeds limit {MAX_VERBS}"
        )));
    }
    let mut verbs = Vec::with_capacity(verb_count);
    let mut needed_points = 0usize;
    for _ in 0..verb_count {
        let verb = match dec.u8()? {
            0 => Verb::MoveTo,
            1 => Verb::LineTo,
            2 => Verb::QuadTo,
            3 => Verb::CubicTo,
            4 => Verb::Close,
            other => {
                return Err(FormatError::UnknownTag {
                    what: "path verb",
                    value: other,
                });
            }
        };
        needed_points = needed_points.saturating_add(verb.point_count());
        verbs.push(verb);
    }
    let point_count = dec.varint_usize()?;
    if point_count > MAX_POINTS || point_count != needed_points {
        return Err(FormatError::LengthMismatch(format!(
            "path declares {point_count} points but verbs require {needed_points}"
        )));
    }
    let mut points = Vec::with_capacity(point_count);
    for _ in 0..point_count {
        points.push(dec_vec2(dec)?);
    }
    path_from_parts(verbs, points)
}

fn path_from_parts(verbs: Vec<Verb>, points: Vec<Vec2>) -> Result<Path, FormatError> {
    let mut path = Path::new();
    path.extend_from_parts(verbs, points)
        .map_err(|e| FormatError::Validation(e.to_string()))?;
    Ok(path)
}

fn dec_gradient(dec: &mut Decoder<'_>) -> Result<Gradient, FormatError> {
    let stop_count = dec.varint_usize()?;
    if stop_count > MAX_STOPS {
        return Err(FormatError::LengthMismatch(format!(
            "gradient stop count {stop_count} exceeds limit {MAX_STOPS}"
        )));
    }
    let mut stops = Vec::with_capacity(stop_count);
    for _ in 0..stop_count {
        let offset = dec.f32()?;
        if !(0.0..=1.0).contains(&offset) {
            return Err(FormatError::Validation(format!(
                "gradient stop offset {offset} out of range"
            )));
        }
        stops.push(GradientStop {
            offset,
            color: dec_rgba(dec)?,
        });
    }
    let start = dec_vec2(dec)?;
    let end = dec_vec2(dec)?;
    Ok(Gradient { stops, start, end })
}

fn dec_mesh(dec: &mut Decoder<'_>) -> Result<MeshGradient, FormatError> {
    let cols = dec.u32()?;
    let rows = dec.u32()?;
    if cols == 0 || rows == 0 || cols > 4096 || rows > 4096 {
        return Err(FormatError::Validation(format!(
            "mesh grid {cols}x{rows} out of range"
        )));
    }
    let expected = u64::from(cols + 1) * u64::from(rows + 1);
    if expected > MAX_MESH_VERTICES as u64 {
        return Err(FormatError::LengthMismatch(format!(
            "mesh would need {expected} vertices, limit {MAX_MESH_VERTICES}"
        )));
    }
    let count = dec.varint_usize()?;
    if count as u64 != expected {
        return Err(FormatError::LengthMismatch(format!(
            "mesh declares {count} vertices but grid needs {expected}"
        )));
    }
    let mut vertices = Vec::with_capacity(count);
    for _ in 0..count {
        vertices.push(MeshVertex {
            pos: dec_vec2(dec)?,
            color: dec_rgba(dec)?,
        });
    }
    Ok(MeshGradient {
        cols,
        rows,
        vertices,
    })
}

fn dec_paint(dec: &mut Decoder<'_>) -> Result<Paint, FormatError> {
    match dec.u8()? {
        0 => Ok(Paint::None),
        1 => Ok(Paint::Solid(dec_rgba(dec)?)),
        2 => Ok(Paint::LinearGradient(dec_gradient(dec)?)),
        3 => Ok(Paint::RadialGradient(dec_gradient(dec)?)),
        4 => Ok(Paint::Mesh(dec_mesh(dec)?)),
        other => Err(FormatError::UnknownTag {
            what: "paint",
            value: other,
        }),
    }
}

fn dec_fill(dec: &mut Decoder<'_>) -> Result<Fill, FormatError> {
    let paint = dec_paint(dec)?;
    let opacity = dec.f32()?;
    if !(0.0..=1.0).contains(&opacity) {
        return Err(FormatError::Validation(format!(
            "fill opacity {opacity} out of range"
        )));
    }
    let fill_rule = match dec.u8()? {
        0 => FillRule::NonZero,
        1 => FillRule::EvenOdd,
        other => {
            return Err(FormatError::UnknownTag {
                what: "fill rule",
                value: other,
            });
        }
    };
    Ok(Fill {
        paint,
        opacity,
        fill_rule,
    })
}

fn dec_stroke(dec: &mut Decoder<'_>) -> Result<Stroke, FormatError> {
    let paint = dec_paint(dec)?;
    let width = dec.f64()?;
    if width < 0.0 {
        return Err(FormatError::Validation(format!(
            "stroke width {width} is negative"
        )));
    }
    let cap = match dec.u8()? {
        0 => LineCap::Butt,
        1 => LineCap::Round,
        2 => LineCap::Square,
        other => {
            return Err(FormatError::UnknownTag {
                what: "line cap",
                value: other,
            });
        }
    };
    let join = match dec.u8()? {
        0 => LineJoin::Miter,
        1 => LineJoin::Round,
        2 => LineJoin::Bevel,
        other => {
            return Err(FormatError::UnknownTag {
                what: "line join",
                value: other,
            });
        }
    };
    let miter_limit = dec.f64()?;
    if miter_limit < 1.0 {
        return Err(FormatError::Validation(format!(
            "miter limit {miter_limit} must be at least 1"
        )));
    }
    let dash_count = dec.varint_usize()?;
    if dash_count > MAX_DASH_ENTRIES {
        return Err(FormatError::LengthMismatch(format!(
            "dash pattern has {dash_count} entries, limit {MAX_DASH_ENTRIES}"
        )));
    }
    if dash_count % 2 != 0 {
        return Err(FormatError::Validation(
            "dash pattern must have an even entry count".into(),
        ));
    }
    let mut dash = Vec::with_capacity(dash_count);
    for _ in 0..dash_count {
        let d = dec.f64()?;
        if d < 0.0 {
            return Err(FormatError::Validation(format!("negative dash length {d}")));
        }
        dash.push(d);
    }
    Ok(Stroke {
        paint,
        width,
        cap,
        join,
        miter_limit,
        dash,
    })
}

fn dec_style(dec: &mut Decoder<'_>) -> Result<Style, FormatError> {
    let fill_count = dec.varint_usize()?;
    if fill_count > MAX_PAINT_LAYERS {
        return Err(FormatError::LengthMismatch(format!(
            "fill count {fill_count} exceeds limit {MAX_PAINT_LAYERS}"
        )));
    }
    let mut fills = Vec::with_capacity(fill_count);
    for _ in 0..fill_count {
        fills.push(dec_fill(dec)?);
    }
    let stroke_count = dec.varint_usize()?;
    if stroke_count > MAX_PAINT_LAYERS {
        return Err(FormatError::LengthMismatch(format!(
            "stroke count {stroke_count} exceeds limit {MAX_PAINT_LAYERS}"
        )));
    }
    let mut strokes = Vec::with_capacity(stroke_count);
    for _ in 0..stroke_count {
        strokes.push(dec_stroke(dec)?);
    }
    let opacity = dec.f32()?;
    if !(0.0..=1.0).contains(&opacity) {
        return Err(FormatError::Validation(format!(
            "style opacity {opacity} out of range"
        )));
    }
    let blend_mode = match dec.u8()? {
        0 => BlendMode::Normal,
        1 => BlendMode::Multiply,
        2 => BlendMode::Screen,
        3 => BlendMode::Overlay,
        4 => BlendMode::Darken,
        5 => BlendMode::Lighten,
        other => {
            return Err(FormatError::UnknownTag {
                what: "blend mode",
                value: other,
            });
        }
    };
    Ok(Style {
        fills,
        strokes,
        opacity,
        blend_mode,
    })
}

fn dec_object(dec: &mut Decoder<'_>) -> Result<VectorObject, FormatError> {
    let id = ObjectId::from_bytes(dec.array16()?);
    let kind = match dec.u8()? {
        0 => ObjectKind::Path,
        1 => {
            let count = dec.varint_usize()?;
            if count > MAX_GROUP_CHILDREN {
                return Err(FormatError::LengthMismatch(format!(
                    "group child count {count} exceeds limit {MAX_GROUP_CHILDREN}"
                )));
            }
            let mut children = Vec::with_capacity(count);
            for _ in 0..count {
                children.push(ObjectId::from_bytes(dec.array16()?));
            }
            ObjectKind::Group { children }
        }
        2 => ObjectKind::Text {
            text: Box::new(dec_text(dec)?),
        },
        other => {
            return Err(FormatError::UnknownTag {
                what: "object kind",
                value: other,
            });
        }
    };
    let path = dec_path(dec)?;
    let transform = dec_affine(dec)?;
    let style = dec_style(dec)?;
    let z_index = dec.i64()?;
    let name = if dec.bool()? {
        Some(dec.string(MAX_STRING_LEN)?)
    } else {
        None
    };
    Ok(VectorObject {
        id,
        kind,
        path,
        transform,
        style,
        z_index,
        name,
    })
}

fn dec_text(dec: &mut Decoder<'_>) -> Result<TextSpec, FormatError> {
    let text = dec.string(MAX_STRING_LEN)?;
    let font_family = dec.string(MAX_STRING_LEN)?;
    let font_size = dec.f64()?;
    let line_height = dec.f64()?;
    let letter_spacing = dec.f64()?;
    let align = match dec.u8()? {
        0 => TextAlign::Left,
        1 => TextAlign::Center,
        2 => TextAlign::Right,
        other => {
            return Err(FormatError::UnknownTag {
                what: "text alignment",
                value: other,
            });
        }
    };
    Ok(TextSpec {
        text,
        font_family,
        font_size,
        line_height,
        letter_spacing,
        align,
    })
}

fn dec_scene(dec: &mut Decoder<'_>) -> Result<Scene, FormatError> {
    let count = dec.varint_usize()?;
    if count > MAX_OBJECTS {
        return Err(FormatError::LengthMismatch(format!(
            "object count {count} exceeds limit {MAX_OBJECTS}"
        )));
    }
    // Bulk build: one stable sort beats n sorted inserts (O(n log n) vs O(n²)).
    let mut objects = Vec::with_capacity(count.min(4_000_000));
    for _ in 0..count {
        objects.push(dec_object(dec)?);
    }
    let scene = Scene::from_objects(objects);
    scene
        .validate()
        .map_err(|e| FormatError::Validation(e.to_string()))?;
    Ok(scene)
}

fn dec_viewport(dec: &mut Decoder<'_>) -> Result<Viewport, FormatError> {
    let center = dec_vec2(dec)?;
    let zoom = dec.f64()?;
    if zoom <= 0.0 {
        return Err(FormatError::Validation(format!(
            "viewport zoom {zoom} is not positive"
        )));
    }
    Ok(Viewport { center, zoom })
}

fn enc_viewport(enc: &mut Encoder, vp: &Viewport) {
    enc_vec2(enc, vp.center);
    enc.f64(vp.zoom);
}

// ---------------------------------------------------------------------------
// Validation before encoding
// ---------------------------------------------------------------------------

fn validate_paint(paint: &Paint) -> Result<(), FormatError> {
    match paint {
        Paint::None | Paint::Solid(_) => Ok(()),
        Paint::LinearGradient(g) | Paint::RadialGradient(g) => {
            if g.stops.len() > MAX_STOPS {
                return Err(FormatError::Validation("too many gradient stops".into()));
            }
            for stop in &g.stops {
                if !stop.offset.is_finite() || !(0.0..=1.0).contains(&stop.offset) {
                    return Err(FormatError::Validation(format!(
                        "gradient stop offset {} out of range",
                        stop.offset
                    )));
                }
            }
            if !g.start.is_finite() || !g.end.is_finite() {
                return Err(FormatError::NonFiniteValue);
            }
            Ok(())
        }
        Paint::Mesh(mesh) => {
            if !mesh.is_valid() {
                return Err(FormatError::Validation(
                    "mesh vertex count does not match grid".into(),
                ));
            }
            if mesh.vertices.len() > MAX_MESH_VERTICES {
                return Err(FormatError::Validation("mesh exceeds vertex limit".into()));
            }
            for v in &mesh.vertices {
                if !v.pos.is_finite() {
                    return Err(FormatError::NonFiniteValue);
                }
            }
            Ok(())
        }
    }
}

fn validate_style(style: &Style) -> Result<(), FormatError> {
    if style.fills.len() > MAX_PAINT_LAYERS || style.strokes.len() > MAX_PAINT_LAYERS {
        return Err(FormatError::Validation("too many paint layers".into()));
    }
    if !style.opacity.is_finite() || !(0.0..=1.0).contains(&style.opacity) {
        return Err(FormatError::Validation(format!(
            "style opacity {} out of range",
            style.opacity
        )));
    }
    for fill in &style.fills {
        validate_paint(&fill.paint)?;
        if !fill.opacity.is_finite() || !(0.0..=1.0).contains(&fill.opacity) {
            return Err(FormatError::Validation(format!(
                "fill opacity {} out of range",
                fill.opacity
            )));
        }
    }
    for stroke in &style.strokes {
        validate_paint(&stroke.paint)?;
        if !stroke.width.is_finite() || stroke.width < 0.0 {
            return Err(FormatError::Validation(format!(
                "stroke width {} invalid",
                stroke.width
            )));
        }
        if !stroke.miter_limit.is_finite() || stroke.miter_limit < 1.0 {
            return Err(FormatError::Validation(format!(
                "miter limit {} invalid",
                stroke.miter_limit
            )));
        }
        if stroke.dash.len() > MAX_DASH_ENTRIES || stroke.dash.len() % 2 != 0 {
            return Err(FormatError::Validation("dash pattern invalid".into()));
        }
        for d in &stroke.dash {
            if !d.is_finite() || *d < 0.0 {
                return Err(FormatError::Validation(format!("dash length {d} invalid")));
            }
        }
    }
    Ok(())
}

fn validate_scene_for_encoding(scene: &Scene) -> Result<(), FormatError> {
    if scene.len() > MAX_OBJECTS {
        return Err(FormatError::Validation(format!(
            "scene holds {} objects, limit {MAX_OBJECTS}",
            scene.len()
        )));
    }
    scene
        .validate()
        .map_err(|e| FormatError::Validation(e.to_string()))?;
    for obj in scene.objects() {
        if obj.path.verb_count() > MAX_VERBS || obj.path.point_count() > MAX_POINTS {
            return Err(FormatError::Validation(format!(
                "object {} path too large",
                obj.id
            )));
        }
        if let Some(name) = &obj.name {
            if name.len() > MAX_STRING_LEN {
                return Err(FormatError::Validation(format!(
                    "object {} name too long",
                    obj.id
                )));
            }
        }
        validate_style(&obj.style)?;
    }
    Ok(())
}

/// Validates and encodes a page payload (without file header).
///
/// # Errors
/// Returns a [`FormatError`] when the page is invalid.
pub fn encode_page_payload(page: &Page) -> Result<Vec<u8>, FormatError> {
    page.validate()
        .map_err(|e| FormatError::Validation(e.to_string()))?;
    validate_scene_for_encoding(&page.scene)?;
    let mut enc = Encoder::new();
    enc.bytes(&page.id.to_bytes());
    enc.bytes(&page.notebook_id.to_bytes());
    enc.string(&page.title);
    enc.i64(page.created_at);
    enc_viewport(&mut enc, &page.viewport);
    enc_scene(&mut enc, &page.scene);
    Ok(enc.into_bytes())
}

/// Decodes a page payload (without file header).
///
/// # Errors
/// Returns a [`FormatError`] for any malformed input.
pub fn decode_page_payload(payload: &[u8]) -> Result<Page, FormatError> {
    let mut dec = Decoder::new(payload);
    let id = PageId::from_bytes(dec.array16()?);
    let notebook_id = NotebookId::from_bytes(dec.array16()?);
    let title = dec.string(MAX_STRING_LEN)?;
    let created_at: TimestampMs = dec.i64()?;
    let viewport = dec_viewport(&mut dec)?;
    let scene = dec_scene(&mut dec)?;
    dec.expect_end()?;
    let page = Page {
        id,
        notebook_id,
        title,
        created_at,
        viewport,
        scene,
    };
    page.validate()
        .map_err(|e| FormatError::Validation(e.to_string()))?;
    Ok(page)
}

/// Validates and encodes a notebook index payload (without file header).
///
/// # Errors
/// Returns a [`FormatError`] when the notebook is invalid.
pub fn encode_notebook_payload(notebook: &Notebook) -> Result<Vec<u8>, FormatError> {
    if notebook.title.len() > MAX_STRING_LEN {
        return Err(FormatError::Validation("notebook title too long".into()));
    }
    if notebook.page_ids.len() > MAX_PAGES {
        return Err(FormatError::Validation("too many pages referenced".into()));
    }
    if notebook.metadata.len() > MAX_METADATA_ENTRIES {
        return Err(FormatError::Validation("too many metadata entries".into()));
    }
    let mut seen = std::collections::HashSet::new();
    for page in &notebook.page_ids {
        if !seen.insert(page.to_bytes()) {
            return Err(FormatError::Validation(format!("duplicate page id {page}")));
        }
    }
    let mut enc = Encoder::new();
    enc.bytes(&notebook.id.to_bytes());
    enc.string(&notebook.title);
    enc.i64(notebook.created_at);
    enc.varint(notebook.metadata.len() as u64);
    for (k, v) in &notebook.metadata {
        if k.len() > MAX_STRING_LEN || v.len() > MAX_STRING_LEN {
            return Err(FormatError::Validation("metadata entry too long".into()));
        }
        enc.string(k);
        enc.string(v);
    }
    enc.varint(notebook.page_ids.len() as u64);
    for page in &notebook.page_ids {
        enc.bytes(&page.to_bytes());
    }
    Ok(enc.into_bytes())
}

/// Decodes a notebook index payload (without file header).
///
/// # Errors
/// Returns a [`FormatError`] for any malformed input.
pub fn decode_notebook_payload(payload: &[u8]) -> Result<Notebook, FormatError> {
    let mut dec = Decoder::new(payload);
    let id = NotebookId::from_bytes(dec.array16()?);
    let title = dec.string(MAX_STRING_LEN)?;
    let created_at = dec.i64()?;
    let meta_count = dec.varint_usize()?;
    if meta_count > MAX_METADATA_ENTRIES {
        return Err(FormatError::LengthMismatch(format!(
            "metadata count {meta_count} exceeds limit {MAX_METADATA_ENTRIES}"
        )));
    }
    let mut metadata = std::collections::BTreeMap::new();
    for _ in 0..meta_count {
        let key = dec.string(MAX_STRING_LEN)?;
        let value = dec.string(MAX_STRING_LEN)?;
        metadata.insert(key, value);
    }
    let page_count = dec.varint_usize()?;
    if page_count > MAX_PAGES {
        return Err(FormatError::LengthMismatch(format!(
            "page count {page_count} exceeds limit {MAX_PAGES}"
        )));
    }
    let mut page_ids = Vec::with_capacity(page_count);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..page_count {
        let page = PageId::from_bytes(dec.array16()?);
        if !seen.insert(page.to_bytes()) {
            return Err(FormatError::Validation(format!("duplicate page id {page}")));
        }
        page_ids.push(page);
    }
    dec.expect_end()?;
    Ok(Notebook {
        id,
        title,
        created_at,
        metadata,
        page_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_path() -> Path {
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(10.0, 0.0));
        path.quad_to(Vec2::new(15.0, 5.0), Vec2::new(10.0, 10.0));
        path.cubic_to(
            Vec2::new(5.0, 15.0),
            Vec2::new(0.0, 15.0),
            Vec2::new(0.0, 10.0),
        );
        path.close();
        path
    }

    #[test]
    fn page_payload_round_trip() {
        let notebook = Notebook::new("NB");
        let mut page = Page::new(notebook.id, "Page One");
        page.viewport = Viewport::new(Vec2::new(123.5, -7.25), 3.5);
        let obj = VectorObject::new_path(sample_path())
            .with_name("rect-ish")
            .with_style(Style::filled_and_stroked(
                Rgba8::rgb(10, 20, 30),
                Rgba8::WHITE,
                2.0,
            ));
        page.scene.insert(obj);
        let payload = encode_page_payload(&page).unwrap();
        let decoded = decode_page_payload(&payload).unwrap();
        assert_eq!(decoded, page);
    }

    #[test]
    fn notebook_payload_round_trip() {
        let mut notebook = Notebook::new("Journal");
        notebook.metadata.insert("author".into(), "Ibrahim".into());
        for i in 0..5 {
            let page = Page::new(notebook.id, format!("P{i}"));
            notebook.add_page(&page).unwrap();
        }
        let payload = encode_notebook_payload(&notebook).unwrap();
        let decoded = decode_notebook_payload(&payload).unwrap();
        assert_eq!(decoded, notebook);
    }

    #[test]
    fn gradient_and_mesh_round_trip() {
        let gradient = Gradient {
            stops: vec![
                GradientStop::new(0.0, Rgba8::BLACK),
                GradientStop::new(0.5, Rgba8::rgb(255, 0, 0)),
                GradientStop::new(1.0, Rgba8::WHITE),
            ],
            start: Vec2::new(-100.0, 0.0),
            end: Vec2::new(100.0, 0.0),
        };
        let mesh = MeshGradient {
            cols: 1,
            rows: 1,
            vertices: vec![
                MeshVertex {
                    pos: Vec2::ZERO,
                    color: Rgba8::BLACK,
                },
                MeshVertex {
                    pos: Vec2::new(1.0, 0.0),
                    color: Rgba8::WHITE,
                },
                MeshVertex {
                    pos: Vec2::new(0.0, 1.0),
                    color: Rgba8::WHITE,
                },
                MeshVertex {
                    pos: Vec2::new(1.0, 1.0),
                    color: Rgba8::BLACK,
                },
            ],
        };
        let notebook = Notebook::new("NB");
        let mut page = Page::new(notebook.id, "P");
        let mut style = Style::empty();
        style.fills.push(Fill {
            paint: Paint::LinearGradient(gradient),
            opacity: 0.75,
            fill_rule: FillRule::EvenOdd,
        });
        style.fills.push(Fill {
            paint: Paint::Mesh(mesh),
            opacity: 1.0,
            fill_rule: FillRule::NonZero,
        });
        style.strokes.push(Stroke {
            paint: Paint::RadialGradient(Gradient {
                stops: vec![
                    GradientStop::new(0.0, Rgba8::WHITE),
                    GradientStop::new(1.0, Rgba8::BLACK),
                ],
                start: Vec2::new(5.0, 5.0),
                end: Vec2::new(15.0, 5.0),
            }),
            width: 3.0,
            cap: LineCap::Round,
            join: LineJoin::Bevel,
            miter_limit: 2.5,
            dash: vec![4.0, 2.0],
        });
        let mut obj = VectorObject::new_path(sample_path());
        obj.style = style;
        page.scene.insert(obj);
        let payload = encode_page_payload(&page).unwrap();
        let decoded = decode_page_payload(&payload).unwrap();
        assert_eq!(decoded, page);
    }

    #[test]
    fn larger_mesh_grid_round_trips_with_distinct_vertex_data() {
        // 3x2 grid (4x3 = 12 vertices), every vertex distinct in position
        // and color, so the round trip cannot pass by coincidence.
        let vertices = (0..12u8)
            .map(|i| MeshVertex {
                pos: Vec2::new(f64::from(i) * 1.25, f64::from(i % 4) * -3.5),
                color: Rgba8::new(i * 20, 255 - i * 20, i * 7, 255 - i * 3),
            })
            .collect();
        let mesh = MeshGradient {
            cols: 3,
            rows: 2,
            vertices,
        };
        let notebook = Notebook::new("NB");
        let mut page = Page::new(notebook.id, "Mesh");
        let mut obj = VectorObject::new_path(sample_path());
        obj.style = Style {
            fills: vec![Fill {
                paint: Paint::Mesh(mesh),
                opacity: 0.5,
                fill_rule: FillRule::NonZero,
            }],
            ..Style::empty()
        };
        page.scene.insert(obj);
        let payload = encode_page_payload(&page).unwrap();
        let decoded = decode_page_payload(&payload).unwrap();
        assert_eq!(decoded, page);
    }

    #[test]
    fn mesh_serialization_rejects_invalid_grids_on_both_sides() {
        // Encode side: a grid whose vertex count does not match never
        // reaches the writer.
        let notebook = Notebook::new("NB");
        let mut page = Page::new(notebook.id, "Broken");
        let mut obj = VectorObject::new_path(sample_path());
        obj.style = Style {
            fills: vec![Fill {
                paint: Paint::Mesh(MeshGradient {
                    cols: 1,
                    rows: 1,
                    vertices: vec![MeshVertex {
                        pos: Vec2::ZERO,
                        color: Rgba8::BLACK,
                    }],
                }),
                opacity: 1.0,
                fill_rule: FillRule::NonZero,
            }],
            ..Style::empty()
        };
        page.scene.insert(obj);
        assert!(matches!(
            encode_page_payload(&page),
            Err(FormatError::Validation(_))
        ));

        // Decode side: hand-written payloads exercise the hostile-input
        // limits directly (a valid payload can never contain these).
        let mut enc = Encoder::new();
        enc.u32(1);
        enc.u32(1);
        enc.varint(3);
        for _ in 0..3 {
            enc.f64(0.0);
            enc.f64(0.0);
            enc.bytes(&[0, 0, 0, 255]);
        }
        let bytes = enc.into_bytes();
        let mut dec = Decoder::new(&bytes);
        assert!(matches!(
            dec_mesh(&mut dec),
            Err(FormatError::LengthMismatch(_))
        ));

        let mut enc = Encoder::new();
        enc.u32(0);
        enc.u32(1);
        enc.varint(2);
        let bytes = enc.into_bytes();
        let mut dec = Decoder::new(&bytes);
        assert!(matches!(
            dec_mesh(&mut dec),
            Err(FormatError::Validation(_))
        ));
    }

    #[test]
    fn encode_rejects_invalid_models() {
        let notebook = Notebook::new("NB");
        let mut page = Page::new(notebook.id, "P");
        let mut obj = VectorObject::new_path(sample_path());
        obj.style = Style {
            opacity: 2.0,
            ..Style::empty()
        };
        page.scene.insert(obj);
        assert!(matches!(
            encode_page_payload(&page),
            Err(FormatError::Validation(_))
        ));
    }

    #[test]
    fn decode_rejects_trailing_bytes() {
        let notebook = Notebook::new("NB");
        let page = Page::new(notebook.id, "P");
        let mut payload = encode_page_payload(&page).unwrap();
        payload.push(0xAB);
        assert!(matches!(
            decode_page_payload(&payload),
            Err(FormatError::TrailingBytes(1))
        ));
    }
}
