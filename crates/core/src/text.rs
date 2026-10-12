//! Text objects (E4-T7): content, font selection, spacing and alignment.
//!
//! A text object keeps its editable payload in [`TextSpec`]; the object's
//! `path` stays empty until layout or `convert to outlines` fills it with
//! outline geometry. Metrics here are a dependency-free deterministic
//! estimate (the tools crate refines them with a real font provider); they
//! are always finite so storage, culling and persistence have exact bounds
//! to work with.

use ink_geometry::Rect;

/// Horizontal alignment of text relative to its anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    /// Lines start at the anchor.
    #[default]
    Left,
    /// Lines are centered on the anchor.
    Center,
    /// Lines end at the anchor.
    Right,
}

/// Average glyph advance as a fraction of the font size: a rough constant
/// for a proportional sans-serif face, good enough for estimates and layout
/// placeholders until real font metrics are available.
const AVG_ADVANCE: f64 = 0.6;

/// Default line advance as a multiple of the font size.
const DEFAULT_LINE_HEIGHT: f64 = 1.2;

/// The editable content of a text object.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    /// The text content (may span multiple lines via `\n`).
    pub text: String,
    /// Font family chain, e.g. `"Inter, Helvetica, sans-serif"` (empty picks
    /// the application default).
    pub font_family: String,
    /// Em size in world units.
    pub font_size: f64,
    /// Line advance as a multiple of the font size.
    pub line_height: f64,
    /// Extra advance between characters, in world units.
    pub letter_spacing: f64,
    /// Horizontal alignment.
    pub align: TextAlign,
}

impl TextSpec {
    /// A text spec with default metrics.
    #[must_use]
    pub fn new(text: impl Into<String>, font_size: f64) -> Self {
        Self {
            text: text.into(),
            font_family: String::new(),
            font_size,
            line_height: DEFAULT_LINE_HEIGHT,
            letter_spacing: 0.0,
            align: TextAlign::Left,
        }
    }

    /// Builder-style: set the font family chain.
    #[must_use]
    pub fn with_font(mut self, family: impl Into<String>) -> Self {
        self.font_family = family.into();
        self
    }

    /// Builder-style: set horizontal alignment.
    #[must_use]
    pub fn with_align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    /// The lines of the content (at least one entry; empty content is one
    /// empty line).
    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.text.split('\n')
    }

    /// Number of characters across all lines.
    #[must_use]
    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    /// Validates the metrics.
    ///
    /// # Errors
    /// Returns a human-readable detail string when the spec is unusable.
    pub fn validate(&self) -> Result<(), String> {
        if !self.font_size.is_finite() || self.font_size <= 0.0 {
            return Err(format!(
                "font size {} must be positive and finite",
                self.font_size
            ));
        }
        if !self.line_height.is_finite() || self.line_height <= 0.0 {
            return Err(format!(
                "line height {} must be positive and finite",
                self.line_height
            ));
        }
        if !self.letter_spacing.is_finite() {
            return Err("letter spacing must be finite".into());
        }
        Ok(())
    }

    /// Estimated local-space bounds of the laid-out text.
    ///
    /// The first line box starts at the origin; `y` grows downward like the
    /// canvas. Alignment shifts the block horizontally around the anchor:
    /// the bounding box spans `0..w` for left, `-w/2..w/2` for center and
    /// `-w..0` for right alignment.
    #[must_use]
    pub fn estimated_bounds(&self) -> Rect {
        let size = if self.font_size.is_finite() && self.font_size > 0.0 {
            self.font_size
        } else {
            1.0
        };
        let line_h = if self.line_height.is_finite() && self.line_height > 0.0 {
            self.line_height
        } else {
            DEFAULT_LINE_HEIGHT
        };
        let spacing = if self.letter_spacing.is_finite() {
            self.letter_spacing
        } else {
            0.0
        };
        let mut width: f64 = 0.0;
        let mut lines = 0usize;
        for line in self.lines() {
            lines += 1;
            let chars = line.chars().count();
            let advance =
                chars as f64 * size * AVG_ADVANCE + chars.saturating_sub(1) as f64 * spacing;
            width = width.max(advance);
        }
        let height = lines as f64 * size * line_h;
        let x = match self.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => -width * 0.5,
            TextAlign::Right => -width,
        };
        Rect::new(x, 0.0, width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::{TextAlign, TextSpec};
    use ink_geometry::Rect;

    #[test]
    fn single_line_bounds_use_average_advance() {
        let spec = TextSpec::new("Hello", 10.0);
        let b = spec.estimated_bounds();
        // 5 chars * 10 * 0.6 = 30 wide; 1 line * 10 * 1.2 = 12 tall.
        assert!((b.w - 30.0).abs() < 1e-12);
        assert!((b.h - 12.0).abs() < 1e-12);
        assert_eq!(b.x, 0.0);
    }

    #[test]
    fn multiline_bounds_take_the_widest_line() {
        let spec = TextSpec::new("A\nBB\nCCC", 10.0);
        let b = spec.estimated_bounds();
        assert!((b.w - 18.0).abs() < 1e-12); // "CCC" = 3 * 6
        assert!((b.h - 36.0).abs() < 1e-12); // 3 lines * 12
    }

    #[test]
    fn letter_spacing_adds_between_characters() {
        let mut spec = TextSpec::new("AB", 10.0);
        spec.letter_spacing = 5.0;
        let b = spec.estimated_bounds();
        assert!((b.w - 17.0).abs() < 1e-12); // 2 * 6 + 1 * 5
    }

    #[test]
    fn alignment_shifts_the_block() {
        let left = TextSpec::new("AB", 10.0).estimated_bounds();
        let centered = TextSpec::new("AB", 10.0)
            .with_align(TextAlign::Center)
            .estimated_bounds();
        let right = TextSpec::new("AB", 10.0)
            .with_align(TextAlign::Right)
            .estimated_bounds();
        assert!((centered.x + left.w * 0.5).abs() < 1e-12);
        assert!((right.x + left.w).abs() < 1e-12);
        assert!((centered.w - left.w).abs() < 1e-12);
    }

    #[test]
    fn empty_content_is_one_line_with_zero_width() {
        let spec = TextSpec::new("", 10.0);
        let b = spec.estimated_bounds();
        assert_eq!(spec.lines().count(), 1);
        assert_eq!(b.w, 0.0);
        assert!((b.h - 12.0).abs() < 1e-12);
    }

    #[test]
    fn bounds_stay_finite_with_bad_metrics() {
        let mut spec = TextSpec::new("x", f64::NAN);
        spec.line_height = -3.0;
        spec.letter_spacing = f64::INFINITY;
        let b = spec.estimated_bounds();
        assert!(b.is_finite());
        assert!(matches!(b, Rect { .. }));
    }

    #[test]
    fn validate_rejects_bad_metrics() {
        assert!(TextSpec::new("x", 12.0).validate().is_ok());
        assert!(TextSpec::new("x", 0.0).validate().is_err());
        assert!(TextSpec::new("x", f64::NAN).validate().is_err());
        let mut spec = TextSpec::new("x", 12.0);
        spec.line_height = 0.0;
        assert!(spec.validate().is_err());
        spec.line_height = 1.2;
        spec.letter_spacing = f64::NAN;
        assert!(spec.validate().is_err());
    }
}
