//! # ink-export
//!
//! Document exporters that turn the [`ink_core`] model into portable,
//! editable files. The headline format is a **true-vector PDF**: geometry is
//! emitted as real PDF path operators, so it stays crisp at any zoom and
//! remains selectable/editable in vector tools.
//!
//! Coverage and fidelity (mirrors the render pipeline's own approximations):
//! - Solid fills and strokes: exact vector (`m/l/c/h`, `f`/`f*`, `S`).
//! - Line width, caps, joins, miter limit, dashes and per-object/fill alpha:
//!   mapped to the matching PDF graphics-state operators.
//! - Linear / radial gradients: PDF axial (type 2) and radial (type 3)
//!   shadings with a stitching function over the real stops — still vector.
//! - Gradient meshes: flattened to per-cell solid triangles, the same
//!   "approximate for export" contract the SVG subset uses.
//! - Text: converted to outline geometry via [`ink_tools::to_outlines`] and
//!   filled as vector paths (no font embedding required).
//! - Groups: contribute nothing directly; their children are ordinary scene
//!   objects painted by the scene order.
//!
//! One world unit maps to one PDF point; each page's `MediaBox` is sized to
//! its content bounds (world `+y` is down, PDF `+y` is up, so a page-level CTM
//! flips the axis). The output is a self-contained, uncompressed PDF — no
//! external crates, so it compiles for `wasm32-unknown-unknown` too.

use ink_core::{
    Fill, FillRule, Gradient, LineCap, LineJoin, MeshGradient, ObjectKind, Page, Paint, Stroke,
    Style, VectorObject,
};
use ink_geometry::{Affine, Path, PathSegment, Rgba8, Vec2};
use ink_tools::to_outlines;

/// Blank page size (US Letter, points) used when a page carries no geometry.
const EMPTY_PAGE_W: f64 = 612.0;
const EMPTY_PAGE_H: f64 = 792.0;

/// Margin in points added around a page's content bounds.
const PAGE_MARGIN_PT: f64 = 24.0;

/// Serializes `pages` into one multi-page PDF document.
///
/// Every page becomes a PDF page sized to its own content. An empty slice
/// yields a single blank page so the result is always a valid document.
#[must_use]
pub fn page_to_pdf(pages: &[&Page]) -> Vec<u8> {
    let mut doc = PdfBuilder::new();
    let mut page_ids = Vec::new();
    if pages.is_empty() {
        page_ids.push(doc.add_page(EMPTY_PAGE_W, EMPTY_PAGE_H, String::new()));
    }
    for page in pages {
        page_ids.push(doc.emit_page(page));
    }
    doc.finish(&page_ids)
}

/// Mutable assembly state: indirect objects plus the shared `ExtGState`
/// (alpha) and `Shading` (gradient) resource tables that pages reference.
struct PdfBuilder {
    /// Object bodies; the id of an object is its index plus one.
    objects: Vec<Vec<u8>>,
    /// `(alpha, object id)` for the transparency groups allocated so far; the
    /// name index (`/GS{n}`) is the position in this list.
    graphics: Vec<(f64, usize)>,
    /// Shading object ids; the name index (`/Sh{n}`) is the position.
    shading_ids: Vec<usize>,
}

impl PdfBuilder {
    fn new() -> Self {
        let mut doc = Self {
            objects: Vec::new(),
            graphics: Vec::new(),
            shading_ids: Vec::new(),
        };
        // Reserve ids 1 (Catalog), 2 (Pages), 3 (Resources) so page objects
        // can reference them before their bodies are known.
        doc.add(b"<< >>".to_vec());
        doc.add(b"<< >>".to_vec());
        doc.add(b"<< >>".to_vec());
        doc
    }

    /// Appends an object body and returns its id (1-based).
    fn add(&mut self, body: Vec<u8>) -> usize {
        self.objects.push(body);
        self.objects.len()
    }

    fn set_body(&mut self, id: usize, value: Vec<u8>) {
        self.objects[id - 1] = value;
    }

    /// Returns the `/GS{n}` name index for an alpha, allocating a transparency
    /// group on first use (values within `0.001` are shared).
    fn gs_index(&mut self, alpha: f64) -> usize {
        let alpha = alpha.clamp(0.0, 1.0);
        if let Some(pos) = self
            .graphics
            .iter()
            .position(|(existing, _)| (*existing - alpha).abs() < 0.001)
        {
            return pos;
        }
        let id = self.add(
            format!(
                "<< /Type /ExtGState /ca {} /CA {} >>",
                num(alpha),
                num(alpha)
            )
            .into_bytes(),
        );
        self.graphics.push((alpha, id));
        self.graphics.len() - 1
    }

    /// The `/GS{n} gs` operator for `alpha`, or an empty string when opaque.
    fn gs_op(&mut self, alpha: f64) -> String {
        if alpha >= 0.999 {
            String::new()
        } else {
            format!("/GS{} gs ", self.gs_index(alpha))
        }
    }

    /// Renders one [`Page`] and returns its page object id.
    fn emit_page(&mut self, page: &Page) -> usize {
        let bounds = page.scene.bounds();
        let (w, h, tx, ty) = match bounds {
            Some(b) if b.is_finite() && (b.w > 0.0 || b.h > 0.0) => {
                let pad = PAGE_MARGIN_PT;
                (
                    (b.w + 2.0 * pad).max(1.0),
                    (b.h + 2.0 * pad).max(1.0),
                    num(pad - b.x),
                    num(b.bottom() + pad),
                )
            }
            _ => (EMPTY_PAGE_W, EMPTY_PAGE_H, num(0.0), num(EMPTY_PAGE_H)),
        };

        let mut content = format!("q 1 0 0 -1 {tx} {ty} cm\n");
        for object in page.scene.objects() {
            content.push_str(&self.paint_object(object));
        }
        content.push_str("Q\n");
        self.add_page(w, h, content)
    }

    /// Adds a page and its content stream; returns the page object id.
    fn add_page(&mut self, w: f64, h: f64, content: String) -> usize {
        let data = content.into_bytes();
        let length = data.len();
        let mut stream = format!("<< /Length {length} >>\nstream\n").into_bytes();
        stream.extend_from_slice(&data);
        stream.extend_from_slice(b"\nendstream");
        let content_id = self.add(stream);
        self.add(
            format!(
                "<< /Type /Page /Parent 2 0 R /Resources 3 0 R \
                 /MediaBox [0 0 {} {}] /Contents {content_id} 0 R >>",
                num(w),
                num(h)
            )
            .into_bytes(),
        )
    }

    /// Paints one object (world space); returns its content-stream fragment.
    fn paint_object(&mut self, object: &VectorObject) -> String {
        if object.style.opacity <= 0.0 {
            return String::new();
        }
        let world = match &object.kind {
            ObjectKind::Group { .. } => return String::new(),
            ObjectKind::Text { .. } => match to_outlines(object) {
                Some(outlined) => outlined.path.transformed(&outlined.transform),
                None => return String::new(),
            },
            ObjectKind::Path => {
                if object.path.is_empty() {
                    return String::new();
                }
                object.path.transformed(&object.transform)
            }
        };
        self.paint_geometry(&world, &object.style, object)
    }

    /// Emits fills (bottom-to-top), strokes and any mesh fills for one path.
    fn paint_geometry(&mut self, world: &Path, style: &Style, object: &VectorObject) -> String {
        let mut out = String::from("q\n");
        for fill in &style.fills {
            out.push_str(&self.paint_fill(world, fill, style, &object.transform));
        }
        for stroke in &style.strokes {
            out.push_str(&self.paint_stroke(world, stroke, style));
        }
        for fill in &style.fills {
            if let Paint::Mesh(mesh) = &fill.paint {
                out.push_str(&self.paint_mesh(
                    mesh,
                    &object.transform,
                    f64::from(style.opacity) * f64::from(fill.opacity),
                ));
            }
        }
        out.push_str("Q\n");
        out
    }

    fn paint_fill(
        &mut self,
        world: &Path,
        fill: &Fill,
        style: &Style,
        transform: &Affine,
    ) -> String {
        if fill.paint.is_none() || fill.opacity <= 0.0 || world.is_empty() {
            return String::new();
        }
        let base = f64::from(style.opacity) * f64::from(fill.opacity);
        match &fill.paint {
            Paint::Solid(color) => {
                let rule = match fill.fill_rule {
                    FillRule::NonZero => "f",
                    FillRule::EvenOdd => "f*",
                };
                let alpha = base * f64::from(color.a) / 255.0;
                format!(
                    "{}{}{} {rule}\n",
                    self.gs_op(alpha),
                    rgb(color),
                    path_ops(world)
                )
            }
            Paint::LinearGradient(gradient) | Paint::RadialGradient(gradient) => {
                let radial = matches!(fill.paint, Paint::RadialGradient(_));
                let sh = self.add_shading(gradient, transform, radial);
                let clip = match fill.fill_rule {
                    FillRule::NonZero => "W n",
                    FillRule::EvenOdd => "W* n",
                };
                format!(
                    "{}{} {} /Sh{sh} sh\n",
                    self.gs_op(base),
                    path_ops(world),
                    clip
                )
            }
            Paint::Mesh(_) | Paint::None => String::new(),
        }
    }

    fn paint_stroke(&mut self, world: &Path, stroke: &Stroke, style: &Style) -> String {
        if stroke.paint.is_none() || stroke.width <= 0.0 || world.is_empty() {
            return String::new();
        }
        let (color, extra_alpha) = match &stroke.paint {
            Paint::Solid(c) => (*c, f64::from(c.a) / 255.0),
            Paint::LinearGradient(g) | Paint::RadialGradient(g) => (average_stop(g), 1.0),
            _ => return String::new(),
        };
        let alpha = f64::from(style.opacity) * extra_alpha;
        let cap = match stroke.cap {
            LineCap::Butt => 0,
            LineCap::Round => 1,
            LineCap::Square => 2,
        };
        let join = match stroke.join {
            LineJoin::Miter => 0,
            LineJoin::Round => 1,
            LineJoin::Bevel => 2,
        };
        let dash = if stroke.dash.is_empty() {
            "[] 0 d".to_string()
        } else {
            let list: Vec<String> = stroke.dash.iter().map(|v| num(*v)).collect();
            format!("[{}] 0 d", list.join(" "))
        };
        format!(
            "{}{} {} w {} J {} j {} M {} {} S\n",
            self.gs_op(alpha),
            path_ops(world),
            num(stroke.width),
            cap,
            join,
            num(stroke.miter_limit.max(1.0)),
            dash,
            rgb_stroke(&color),
        )
    }

    /// Fills a gradient mesh as flat solid triangles (export approximation).
    fn paint_mesh(&mut self, mesh: &MeshGradient, transform: &Affine, opacity: f64) -> String {
        let mut out = String::new();
        for tri in flatten_mesh(mesh) {
            let p0 = transform.transform_point(tri.points[0]);
            let p1 = transform.transform_point(tri.points[1]);
            let p2 = transform.transform_point(tri.points[2]);
            let alpha = opacity * f64::from(tri.color.a) / 255.0;
            out.push_str(&format!(
                "{}{} {} {} m {} {} l {} {} l h f\n",
                self.gs_op(alpha),
                rgb(&tri.color),
                num(p0.x),
                num(p0.y),
                num(p1.x),
                num(p1.y),
                num(p2.x),
                num(p2.y)
            ));
        }
        out
    }

    /// Registers a shading dictionary for a gradient; returns its `/Sh{n}`
    /// name index.
    fn add_shading(&mut self, gradient: &Gradient, transform: &Affine, radial: bool) -> usize {
        let start = transform.transform_point(gradient.start);
        let end = transform.transform_point(gradient.end);
        let coords = if radial {
            let radius = start.distance(end);
            format!(
                "{} {} 0 {} {} {}",
                num(start.x),
                num(start.y),
                num(end.x),
                num(end.y),
                num(radius)
            )
        } else {
            format!(
                "{} {} {} {}",
                num(start.x),
                num(start.y),
                num(end.x),
                num(end.y)
            )
        };
        let function = gradient_function(gradient);
        let kind = if radial { 3 } else { 2 };
        let body = format!(
            "<< /ShadingType {kind} /ColorSpace /DeviceRGB /Coords [{coords}] \
             /Function {function} /Extend [true true] >>"
        );
        let id = self.add(body.into_bytes());
        self.shading_ids.push(id);
        self.shading_ids.len() - 1
    }

    /// Assembles the catalog, pages tree and shared resources, then serializes.
    fn finish(mut self, page_ids: &[usize]) -> Vec<u8> {
        let mut res = String::from("<< /ProcSet [/PDF]");
        if !self.graphics.is_empty() {
            res.push_str(" /ExtGState <<");
            for (index, (_, id)) in self.graphics.iter().enumerate() {
                res.push_str(&format!(" /GS{index} {id} 0 R"));
            }
            res.push_str(" >>");
        }
        if !self.shading_ids.is_empty() {
            res.push_str(" /Shading <<");
            for (index, id) in self.shading_ids.iter().enumerate() {
                res.push_str(&format!(" /Sh{index} {id} 0 R"));
            }
            res.push_str(" >>");
        }
        res.push_str(" >>");
        self.set_body(3, res.into_bytes());

        let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
        self.set_body(
            2,
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids.join(" "),
                page_ids.len()
            )
            .into_bytes(),
        );
        self.set_body(1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());

        serialize(&self.objects)
    }
}

/// Serializes object bodies into a complete PDF with a cross-reference table.
fn serialize(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.7\n");
    out.extend_from_slice(&[0x25, 0xE2, 0xE3, 0xCF, 0xD3, 0x0A]);
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// Formats a `f64` as a plain PDF number (no scientific notation).
fn num(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let rounded = (value * 100_000.0).round() / 100_000.0;
    if rounded == rounded.trunc() && rounded.abs() < 1.0e15 {
        format!("{}", rounded as i64)
    } else {
        let text = format!("{rounded:.5}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string();
        if text.is_empty() || text == "-0" {
            "0".to_string()
        } else {
            text
        }
    }
}

/// `r g b rg` fill colorspace operator (channels normalized to `0..=1`).
fn rgb(color: &Rgba8) -> String {
    format!("{} {} {} rg ", chan(color.r), chan(color.g), chan(color.b))
}

/// `r g b RG` stroke colorspace operator.
fn rgb_stroke(color: &Rgba8) -> String {
    format!("{} {} {} RG", chan(color.r), chan(color.g), chan(color.b))
}

fn chan(channel: u8) -> String {
    num(f64::from(channel) / 255.0)
}

/// Emits the world-space path as PDF path operators.
fn path_ops(path: &Path) -> String {
    let mut out = String::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo { to } => {
                out.push_str(&format!("{} {} m\n", num(to.x), num(to.y)));
            }
            PathSegment::Line { to, .. } => {
                out.push_str(&format!("{} {} l\n", num(to.x), num(to.y)));
            }
            PathSegment::Quad { from, ctrl, to } => {
                let c1 = from.lerp(ctrl, 2.0 / 3.0);
                let c2 = to.lerp(ctrl, 2.0 / 3.0);
                out.push_str(&format!(
                    "{} {} {} {} {} {} c\n",
                    num(c1.x),
                    num(c1.y),
                    num(c2.x),
                    num(c2.y),
                    num(to.x),
                    num(to.y)
                ));
            }
            PathSegment::Cubic {
                ctrl1, ctrl2, to, ..
            } => {
                out.push_str(&format!(
                    "{} {} {} {} {} {} c\n",
                    num(ctrl1.x),
                    num(ctrl1.y),
                    num(ctrl2.x),
                    num(ctrl2.y),
                    num(to.x),
                    num(to.y)
                ));
            }
            PathSegment::Close { .. } => out.push_str("h\n"),
        }
    }
    out
}

/// Builds a (possibly stitched) PDF function for a gradient's stops.
fn gradient_function(gradient: &Gradient) -> String {
    let stops = &gradient.stops;
    if stops.len() < 2 {
        let color = stops.first().map(|s| s.color).unwrap_or(Rgba8::BLACK);
        let c = [chan(color.r), chan(color.g), chan(color.b)].join(" ");
        return format!("<< /FunctionType 2 /Domain [0 1] /C0 [{c}] /C1 [{c}] /N 1 >>");
    }
    if stops.len() == 2 {
        return type2(&stops[0].color, &stops[1].color);
    }
    let functions: Vec<String> = stops
        .windows(2)
        .map(|pair| type2(&pair[0].color, &pair[1].color))
        .collect();
    let bounds: Vec<String> = stops[1..stops.len() - 1]
        .iter()
        .map(|s| num(f64::from(s.offset)))
        .collect();
    let encode = vec!["0 1".to_string(); functions.len()];
    format!(
        "<< /FunctionType 3 /Domain [0 1] /Functions [{}] /Bounds [{}] /Encode [{}] >>",
        functions.join(" "),
        bounds.join(" "),
        encode.join(" ")
    )
}

fn type2(from: &Rgba8, to: &Rgba8) -> String {
    format!(
        "<< /FunctionType 2 /Domain [0 1] /C0 [{} {} {}] /C1 [{} {} {}] /N 1 >>",
        chan(from.r),
        chan(from.g),
        chan(from.b),
        chan(to.r),
        chan(to.g),
        chan(to.b),
    )
}

fn average_stop(gradient: &Gradient) -> Rgba8 {
    if gradient.stops.is_empty() {
        return Rgba8::BLACK;
    }
    let sum = gradient.stops.iter().fold([0u32; 3], |acc, s| {
        [
            acc[0] + u32::from(s.color.r),
            acc[1] + u32::from(s.color.g),
            acc[2] + u32::from(s.color.b),
        ]
    });
    let n = u32::try_from(gradient.stops.len()).unwrap_or(1);
    Rgba8::new(
        (sum[0] / n) as u8,
        (sum[1] / n) as u8,
        (sum[2] / n) as u8,
        255,
    )
}

/// One triangle of a flattened mesh, in object space.
struct FlatTri {
    points: [Vec2; 3],
    color: Rgba8,
}

/// Flattens a mesh grid into two solid-color triangles per cell (mirrors the
/// render pipeline's export approximation).
fn flatten_mesh(mesh: &MeshGradient) -> Vec<FlatTri> {
    if !mesh.is_valid() {
        return Vec::new();
    }
    let cols = mesh.cols as usize;
    let rows = mesh.rows as usize;
    let stride = cols + 1;
    let mut triangles = Vec::with_capacity(cols * rows * 2);
    for row in 0..rows {
        for col in 0..cols {
            let corner = row * stride + col;
            let v00 = mesh.vertices[corner];
            let v10 = mesh.vertices[corner + 1];
            let v01 = mesh.vertices[corner + stride];
            let v11 = mesh.vertices[corner + stride + 1];
            triangles.push(FlatTri {
                points: [v00.pos, v10.pos, v11.pos],
                color: average_color([v00.color, v10.color, v11.color]),
            });
            triangles.push(FlatTri {
                points: [v00.pos, v11.pos, v01.pos],
                color: average_color([v00.color, v11.color, v01.color]),
            });
        }
    }
    triangles
}

fn average_color(colors: [Rgba8; 3]) -> Rgba8 {
    let channel = |values: [u8; 3]| {
        let sum: u32 = values.iter().copied().map(u32::from).sum();
        ((sum + 1) / 3) as u8
    };
    Rgba8::new(
        channel([colors[0].r, colors[1].r, colors[2].r]),
        channel([colors[0].g, colors[1].g, colors[2].g]),
        channel([colors[0].b, colors[1].b, colors[2].b]),
        channel([colors[0].a, colors[1].a, colors[2].a]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{NotebookId, Page, TextSpec};
    use ink_geometry::Rect;

    fn blank_page() -> Page {
        Page::new(NotebookId::from_bytes([1; 16]), "Test")
    }

    #[test]
    fn empty_page_pdf_has_header_and_eof() {
        let page = blank_page();
        let bytes = page_to_pdf(&[&page]);
        assert!(bytes.starts_with(b"%PDF-1.7"));
        assert!(bytes.windows(6).any(|w| w == b"%%EOF\n"));
        assert!(
            String::from_utf8_lossy(&bytes).contains("/Type /Page "),
            "one page object is emitted"
        );
    }

    #[test]
    fn filled_rectangle_emits_path_and_fill_operator() {
        let mut page = blank_page();
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 100.0, 50.0));
        page.scene
            .insert(VectorObject::new_path(path).with_style(Style::filled(Rgba8::rgb(10, 20, 30))));
        let bytes = page_to_pdf(&[&page]);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains(" rg "), "a fill color is set");
        assert!(text.contains(" f\n"), "a nonzero fill operator is emitted");
    }

    #[test]
    fn stroked_line_emits_stroke_operator() {
        let mut page = blank_page();
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(40.0, 25.0));
        page.scene
            .insert(VectorObject::new_path(path).with_style(Style::stroked(Rgba8::BLACK, 3.0)));
        let bytes = page_to_pdf(&[&page]);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains(" RG"), "a stroke color is set");
        assert!(text.contains(" S\n"), "a stroke operator is emitted");
    }

    #[test]
    fn text_is_outlined_and_filled() {
        let mut page = blank_page();
        let object = VectorObject::new_text(TextSpec::new("Hi", 24.0));
        page.scene.insert(object);
        let bytes = page_to_pdf(&[&page]);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains(" f\n"), "text outlines are filled as vector");
    }

    #[test]
    fn output_is_byte_deterministic() {
        let mut page = blank_page();
        let mut path = Path::new();
        path.push_rect(&Rect::new(5.0, 5.0, 20.0, 20.0));
        page.scene.insert(VectorObject::new_path(path));
        let a = page_to_pdf(&[&page]);
        let b = page_to_pdf(&[&page]);
        assert_eq!(a, b, "the same page serializes identically");
    }

    #[test]
    fn multiple_pages_become_multiple_pdf_pages() {
        let one = blank_page();
        let mut two = blank_page();
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(10.0, 10.0));
        two.scene
            .insert(VectorObject::new_path(path).with_style(Style::stroked(Rgba8::BLACK, 1.0)));
        let bytes = page_to_pdf(&[&one, &two]);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 2"), "the pages tree counts both");
    }
}
