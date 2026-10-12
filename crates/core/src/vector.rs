use ink_geometry::{Affine, Path, Rect};

use crate::error::CoreError;
use crate::ids::ObjectId;
use crate::style::Style;
use crate::text::TextSpec;

/// The structural kind of a vector object.
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectKind {
    /// A path (open or closed) with fills/strokes.
    Path,
    /// A group of child objects (referenced by id, stored flat in the scene).
    Group {
        /// Child object ids in paint order.
        children: Vec<ObjectId>,
    },
    /// A text object (E4-T7). `path` stays empty until layout or
    /// convert-to-outlines fills it with outline geometry.
    Text {
        /// Editable text payload.
        text: Box<TextSpec>,
    },
}

impl ObjectKind {
    /// A stable type tag used by the binary format.
    #[must_use]
    pub fn type_tag(&self) -> u8 {
        match self {
            Self::Path => 0,
            Self::Group { .. } => 1,
            Self::Text { .. } => 2,
        }
    }
}

/// A single vector object inside a page scene.
///
/// Geometry is expressed in the object's own coordinate space; `transform`
/// maps object space to page (world) space. Children of groups inherit the
/// group transform multiplicatively.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorObject {
    /// Stable identifier.
    pub id: ObjectId,
    /// Structural kind.
    pub kind: ObjectKind,
    /// Path geometry (empty for groups).
    pub path: Path,
    /// Object-space to world-space transform.
    pub transform: Affine,
    /// Appearance.
    pub style: Style,
    /// Paint order key; higher paints later (on top).
    pub z_index: i64,
    /// Optional user-facing name (shown in layers/search).
    pub name: Option<String>,
}

impl VectorObject {
    /// Creates a path object with default styling.
    #[must_use]
    pub fn new_path(path: Path) -> Self {
        Self {
            id: ObjectId::new(),
            kind: ObjectKind::Path,
            path,
            transform: Affine::IDENTITY,
            style: Style::default(),
            z_index: 0,
            name: None,
        }
    }

    /// Creates an empty group object.
    #[must_use]
    pub fn new_group(children: Vec<ObjectId>) -> Self {
        Self {
            id: ObjectId::new(),
            kind: ObjectKind::Group { children },
            path: Path::new(),
            transform: Affine::IDENTITY,
            style: Style::empty(),
            z_index: 0,
            name: None,
        }
    }

    /// Creates a text object with default styling.
    #[must_use]
    pub fn new_text(text: TextSpec) -> Self {
        Self {
            id: ObjectId::new(),
            kind: ObjectKind::Text {
                text: Box::new(text),
            },
            path: Path::new(),
            transform: Affine::IDENTITY,
            style: Style::default(),
            z_index: 0,
            name: None,
        }
    }

    /// Builder-style: attach a name.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Builder-style: replace the transform.
    #[must_use]
    pub fn with_transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    /// Builder-style: replace the style.
    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// World-space bounds of the geometry (control-point bounds, transformed).
    /// Groups return `None`; the scene computes group bounds from children.
    /// Text without outline geometry reports its estimated layout bounds.
    #[must_use]
    pub fn world_bounds(&self) -> Option<Rect> {
        let local = match &self.kind {
            ObjectKind::Text { text } if self.path.is_empty() => text.estimated_bounds(),
            _ => self.path.bounds()?,
        };
        if !local.is_finite() {
            return None;
        }
        Some(transform_rect(&self.transform, &local))
    }

    /// Validates structure, finiteness and internal consistency.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidObject`] with details when invalid.
    pub fn validate(&self) -> Result<(), CoreError> {
        if !self.transform.is_finite() {
            return Err(CoreError::InvalidObject {
                id: self.id,
                detail: "transform contains non-finite values".into(),
            });
        }
        if !self.transform.is_invertible() {
            return Err(CoreError::InvalidObject {
                id: self.id,
                detail: "transform is not invertible".into(),
            });
        }
        if !(0.0..=1.0).contains(&self.style.opacity) {
            return Err(CoreError::InvalidObject {
                id: self.id,
                detail: format!("opacity {} out of range 0..=1", self.style.opacity),
            });
        }
        match &self.kind {
            ObjectKind::Path => {
                self.path.validate().map_err(|e| CoreError::InvalidObject {
                    id: self.id,
                    detail: e.to_string(),
                })?;
            }
            ObjectKind::Group { children } => {
                if !self.path.is_empty() {
                    return Err(CoreError::InvalidObject {
                        id: self.id,
                        detail: "groups must not carry path geometry".into(),
                    });
                }
                if children.contains(&self.id) {
                    return Err(CoreError::InvalidObject {
                        id: self.id,
                        detail: "group cannot contain itself".into(),
                    });
                }
            }
            ObjectKind::Text { text } => {
                text.validate().map_err(|detail| CoreError::InvalidObject {
                    id: self.id,
                    detail,
                })?;
                // The path is empty until outlines are generated; once
                // present it must be valid geometry.
                if !self.path.is_empty() {
                    self.path.validate().map_err(|e| CoreError::InvalidObject {
                        id: self.id,
                        detail: e.to_string(),
                    })?;
                }
            }
        }
        Ok(())
    }
}

/// Transforms an axis-aligned rect by an affine and returns the new
/// axis-aligned bounding box (the 4 transformed corners, re-bounded).
#[must_use]
pub fn transform_rect(m: &Affine, rect: &Rect) -> Rect {
    let corners = [
        m.transform_point(ink_geometry::Vec2::new(rect.left(), rect.top())),
        m.transform_point(ink_geometry::Vec2::new(rect.right(), rect.top())),
        m.transform_point(ink_geometry::Vec2::new(rect.right(), rect.bottom())),
        m.transform_point(ink_geometry::Vec2::new(rect.left(), rect.bottom())),
    ];
    Rect::from_points(&corners).unwrap_or(*rect)
}

#[cfg(test)]
mod tests {
    use super::{VectorObject, transform_rect};
    use crate::style::Style;
    use ink_geometry::{Affine, Path, Rect, Vec2};

    #[test]
    fn world_bounds_with_rotation() {
        let mut path = Path::new();
        path.push_rect(&Rect::new(0.0, 0.0, 10.0, 20.0));
        let obj = VectorObject::new_path(path)
            .with_transform(Affine::rotation(std::f64::consts::FRAC_PI_2));
        let bounds = obj.world_bounds().unwrap();
        // 90° rotation: 10x20 becomes 20x10 (within fp tolerance).
        assert!((bounds.w - 20.0).abs() < 1e-9);
        assert!((bounds.h - 10.0).abs() < 1e-9);
    }

    #[test]
    fn validate_rejects_bad_opacity() {
        let mut obj = VectorObject::new_path(Path::new());
        obj.style = Style {
            opacity: 1.5,
            ..Style::empty()
        };
        assert!(obj.validate().is_err());
    }

    #[test]
    fn group_cannot_contain_self() {
        let id = crate::ids::ObjectId::new();
        let mut group = VectorObject::new_group(vec![id]);
        group.id = id;
        assert!(group.validate().is_err());
    }

    #[test]
    fn group_rejects_geometry() {
        let mut path = Path::new();
        path.move_to(Vec2::ZERO);
        path.line_to(Vec2::new(1.0, 0.0));
        let mut group = VectorObject::new_group(vec![]);
        group.path = path;
        assert!(group.validate().is_err());
        assert_eq!(group.kind.type_tag(), 1);
    }

    #[test]
    fn rect_transform_is_conservative() {
        let r = Rect::new(-1.0, -2.0, 4.0, 6.0);
        let m = Affine::rotation(0.6).compose(&Affine::scale(2.0, 3.0));
        let tr = transform_rect(&m, &r);
        // Every corner maps inside the transformed bounds.
        for c in [
            Vec2::new(r.left(), r.top()),
            Vec2::new(r.right(), r.bottom()),
        ] {
            let p = m.transform_point(c);
            assert!(p.x >= tr.x - 1e-9 && p.x <= tr.right() + 1e-9);
            assert!(p.y >= tr.y - 1e-9 && p.y <= tr.bottom() + 1e-9);
        }
    }
}
