use ink_geometry::{Rgba8, Vec2};

/// How a path gap is capped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineCap {
    /// Ends exactly at the endpoint.
    #[default]
    Butt,
    /// Semicircular cap.
    Round,
    /// Square cap extending half the width past the endpoint.
    Square,
}

/// How path joins are rendered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineJoin {
    /// Sharp corner with miter limit.
    #[default]
    Miter,
    /// Rounded corner.
    Round,
    /// Flat corner.
    Bevel,
}

/// Fill rule for self-intersecting paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    /// Non-zero winding (the PostScript/SVG default).
    #[default]
    NonZero,
    /// Even-odd winding.
    EvenOdd,
}

/// Compositing mode for an object, group or layer.
///
/// The v1 renderer implements [`BlendMode::Normal`]; additional modes are in
/// the model so that files round-trip without losing authoring intent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    /// Standard source-over compositing.
    #[default]
    Normal,
    /// Multiply.
    Multiply,
    /// Screen.
    Screen,
    /// Overlay.
    Overlay,
    /// Darken.
    Darken,
    /// Lighten.
    Lighten,
}

/// A single gradient stop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient in `0..=1`.
    pub offset: f32,
    /// Stop color.
    pub color: Rgba8,
}

impl GradientStop {
    /// Creates a stop, clamping the offset into `0..=1`.
    #[must_use]
    pub fn new(offset: f32, color: Rgba8) -> Self {
        Self {
            offset: offset.clamp(0.0, 1.0),
            color,
        }
    }
}

/// A linear or radial gradient.
///
/// For linear gradients `start` and `end` are the endpoints of the gradient
/// axis. For radial gradients `start` is the center and the distance from
/// `start` to `end` is the radius.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// Ordered stops (at least two for a valid gradient).
    pub stops: Vec<GradientStop>,
    /// Gradient axis start / radial center.
    pub start: Vec2,
    /// Gradient axis end / radial edge point.
    pub end: Vec2,
}

/// One vertex of a gradient mesh grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    /// Position in object space.
    pub pos: Vec2,
    /// Vertex color.
    pub color: Rgba8,
}

/// A regular grid gradient mesh (`(cols + 1) * (rows + 1)` vertices).
#[derive(Clone, Debug, PartialEq)]
pub struct MeshGradient {
    /// Grid columns (>= 1).
    pub cols: u32,
    /// Grid rows (>= 1).
    pub rows: u32,
    /// Row-major vertices.
    pub vertices: Vec<MeshVertex>,
}

impl MeshGradient {
    /// Validates grid dimensions against the vertex count.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let expected = u64::from(self.cols + 1) * u64::from(self.rows + 1);
        u64::try_from(self.vertices.len()).is_ok_and(|n| n == expected)
    }

    /// Row-major index of the vertex at grid position `(col, row)`, or
    /// `None` when the position falls outside the grid. Works without
    /// [`Self::is_valid`]; the caller indexes [`Self::vertices`] itself.
    #[must_use]
    pub fn vertex_index(&self, col: u32, row: u32) -> Option<usize> {
        let stride = u64::from(self.cols) + 1;
        if u64::from(col) >= stride || u64::from(row) > u64::from(self.rows) {
            return None;
        }
        usize::try_from(u64::from(row) * stride + u64::from(col)).ok()
    }

    /// The vertex at grid position `(col, row)`, or `None` when the
    /// position is outside the grid or the vertex list is too short.
    #[must_use]
    pub fn vertex(&self, col: u32, row: u32) -> Option<&MeshVertex> {
        self.vertex_index(col, row)
            .and_then(|index| self.vertices.get(index))
    }

    /// Mutable access to the vertex at grid position `(col, row)`; see
    /// [`Self::vertex`].
    pub fn vertex_mut(&mut self, col: u32, row: u32) -> Option<&mut MeshVertex> {
        match self.vertex_index(col, row) {
            Some(index) => self.vertices.get_mut(index),
            None => None,
        }
    }
}

/// A paint source.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// No paint (used to disable a fill or stroke).
    None,
    /// Solid color.
    Solid(Rgba8),
    /// Linear gradient between [`Gradient::start`] and [`Gradient::end`].
    LinearGradient(Gradient),
    /// Radial gradient centered at [`Gradient::start`].
    RadialGradient(Gradient),
    /// Gradient mesh (v1: stored and rendered by the mesh stage).
    Mesh(MeshGradient),
}

impl Paint {
    /// Whether the paint produces no visible output.
    #[must_use]
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// One fill layer in a style stack.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Paint source.
    pub paint: Paint,
    /// Fill opacity multiplier in `0..=1`.
    pub opacity: f32,
    /// Winding rule.
    pub fill_rule: FillRule,
}

impl Fill {
    /// A solid fill at full opacity.
    #[must_use]
    pub fn solid(color: Rgba8) -> Self {
        Self {
            paint: Paint::Solid(color),
            opacity: 1.0,
            fill_rule: FillRule::NonZero,
        }
    }
}

/// One stroke layer in a style stack.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    /// Paint source.
    pub paint: Paint,
    /// Stroke width in world units.
    pub width: f64,
    /// Line cap.
    pub cap: LineCap,
    /// Line join.
    pub join: LineJoin,
    /// Miter limit (ratio).
    pub miter_limit: f64,
    /// Dash pattern (empty = solid). Alternate on/off lengths.
    pub dash: Vec<f64>,
}

impl Stroke {
    /// A solid round-ish stroke (butt caps, miter joins, no dashes).
    #[must_use]
    pub fn solid(color: Rgba8, width: f64) -> Self {
        Self {
            paint: Paint::Solid(color),
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: Vec::new(),
        }
    }
}

/// The complete appearance of a vector object.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// Fill layers, bottom-most first (multiple fills per BRD FR-CLR-08).
    pub fills: Vec<Fill>,
    /// Stroke layers, painted above fills.
    pub strokes: Vec<Stroke>,
    /// Object-level opacity in `0..=1`.
    pub opacity: f32,
    /// Blend mode.
    pub blend_mode: BlendMode,
}

impl Style {
    /// An empty style (invisible).
    #[must_use]
    pub fn empty() -> Self {
        Self {
            fills: Vec::new(),
            strokes: Vec::new(),
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
        }
    }

    /// A solid fill in `color`.
    #[must_use]
    pub fn filled(color: Rgba8) -> Self {
        Self {
            fills: vec![Fill::solid(color)],
            ..Self::empty()
        }
    }

    /// A bare stroke in `color`.
    #[must_use]
    pub fn stroked(color: Rgba8, width: f64) -> Self {
        Self {
            strokes: vec![Stroke::solid(color, width)],
            ..Self::empty()
        }
    }

    /// A solid fill plus a stroke.
    #[must_use]
    pub fn filled_and_stroked(fill: Rgba8, stroke: Rgba8, width: f64) -> Self {
        Self {
            fills: vec![Fill::solid(fill)],
            strokes: vec![Stroke::solid(stroke, width)],
            ..Self::empty()
        }
    }

    /// Whether the style paints nothing visible.
    #[must_use]
    pub fn is_invisible(&self) -> bool {
        self.opacity <= 0.0
            || (self
                .fills
                .iter()
                .all(|f| f.paint.is_none() || f.opacity <= 0.0)
                && self
                    .strokes
                    .iter()
                    .all(|s| s.paint.is_none() || s.width <= 0.0))
    }
}

impl Default for Style {
    /// The default style for a new object: opaque black fill (mirrors many
    /// vector editors' default "current fill" behavior).
    fn default() -> Self {
        Self::filled(Rgba8::BLACK)
    }
}

#[cfg(test)]
mod tests {
    use super::{Gradient, GradientStop, LineCap, MeshGradient, MeshVertex, Paint, Style};
    use ink_geometry::{Rgba8, Vec2};

    #[test]
    fn gradient_stop_clamps_offsets() {
        let stop = GradientStop::new(1.7, Rgba8::WHITE);
        assert_eq!(stop.offset, 1.0);
        let stop = GradientStop::new(-0.2, Rgba8::WHITE);
        assert_eq!(stop.offset, 0.0);
    }

    #[test]
    fn mesh_validation() {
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
        assert!(mesh.is_valid());
        let broken = MeshGradient {
            vertices: mesh.vertices[..3].to_vec(),
            ..mesh.clone()
        };
        assert!(!broken.is_valid());

        // Grid addressing: row-major, in-range only.
        assert_eq!(mesh.vertex_index(0, 0), Some(0));
        assert_eq!(mesh.vertex_index(1, 0), Some(1));
        assert_eq!(mesh.vertex_index(0, 1), Some(2));
        assert_eq!(mesh.vertex_index(1, 1), Some(3));
        assert_eq!(mesh.vertex_index(2, 0), None, "col out of range");
        assert_eq!(mesh.vertex_index(0, 2), None, "row out of range");
        assert_eq!(mesh.vertex(1, 1).map(|v| v.pos), Some(Vec2::new(1.0, 1.0)));
        assert!(mesh.vertex(2, 2).is_none());
        // The accessors never panic on a truncated vertex list: the index
        // is in range for the grid but beyond the stored vertices.
        assert!(broken.vertex(1, 1).is_none());
        let mut editable = mesh.clone();
        if let Some(v) = editable.vertex_mut(0, 1) {
            v.color = Rgba8::new(9, 8, 7, 6);
        }
        assert_eq!(
            editable.vertex(0, 1).map(|v| v.color),
            Some(Rgba8::new(9, 8, 7, 6))
        );
    }

    #[test]
    fn default_style_is_visible_black() {
        let style = Style::default();
        assert!(!style.is_invisible());
        assert_eq!(style.fills.len(), 1);
        assert!(matches!(style.fills[0].paint, Paint::Solid(Rgba8::BLACK)));
        assert!(Style::empty().is_invisible());
    }

    #[test]
    fn gradient_paint_round_trip_shape() {
        let gradient = Gradient {
            stops: vec![
                GradientStop::new(0.0, Rgba8::BLACK),
                GradientStop::new(1.0, Rgba8::WHITE),
            ],
            start: Vec2::new(0.0, 0.0),
            end: Vec2::new(100.0, 0.0),
        };
        let paint = Paint::LinearGradient(gradient.clone());
        if let Paint::LinearGradient(g) = paint {
            assert_eq!(g.stops.len(), 2);
        } else {
            panic!("wrong variant");
        }
        let s = super::Stroke {
            cap: LineCap::Round,
            ..super::Stroke::solid(Rgba8::BLACK, 1.0)
        };
        assert_eq!(s.cap, LineCap::Round);
    }
}
