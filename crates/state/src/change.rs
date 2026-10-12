//! The change model: small, self-inverting deltas over a [`Page`].
//!
//! Every change is *invertible*: applying it mutates the page and returns
//! the change that exactly reverses that mutation, and applying the
//! reverse restores the document exactly. All changes are strict
//! two-cycles (`apply(apply(c)).1 == c`) except [`Change::InsertObject`]:
//! its reverse is the position-exact [`Change::RestoreObject`], so the
//! insertion itself arises one application later — the document-level
//! involution is identical. The history stack (see [`crate::history`]) is
//! built entirely from this property — it never stores before/after
//! snapshots of the document, so memory use is proportional to the edits,
//! not to the document size.
//!
//! Paint-order exactness: [`Change::InsertObject`] inserts by `z_index`, as
//! normal edits do; its inverse ([`Change::RemoveObject`]) remembers the
//! exact position in the object list, and [`Change::RestoreObject`] puts
//! the object back at that exact position. Undo of an insertion or deletion
//! therefore restores the scene's object order bit-for-bit, including ties
//! in `z_index`. [`Change::SetZIndex`] restores the `z_index` value
//! exactly; relative order among objects sharing the same `z_index` is
//! re-established deterministically by a stable sort.

use ink_core::{ObjectId, ObjectKind, Page, Paint, Style, TextSpec, VectorObject, Viewport};
use ink_geometry::{Affine, Path};

use crate::error::StateError;

/// An invertible document mutation.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Inserts a new object, placed by its `z_index` (normal paint order).
    InsertObject {
        /// The object to insert.
        object: VectorObject,
    },
    /// Removes an object, remembering its exact paint-order position.
    RemoveObject {
        /// The object as it exists in the scene (verified before removal).
        object: VectorObject,
        /// Position it occupied; used to reverse the removal exactly.
        index: usize,
    },
    /// Re-inserts an object at an exact paint-order position (the inverse
    /// of [`Change::RemoveObject`]).
    RestoreObject {
        /// The object to restore.
        object: VectorObject,
        /// The position it occupied before removal.
        index: usize,
    },
    /// Replaces an object's transform.
    SetTransform {
        /// Target object.
        id: ObjectId,
        /// New transform.
        to: Affine,
    },
    /// Replaces an object's style.
    SetStyle {
        /// Target object.
        id: ObjectId,
        /// New style.
        to: Style,
    },
    /// Replaces an object's path geometry (stroke edits, node editing,
    /// optimization passes).
    SetPath {
        /// Target object.
        id: ObjectId,
        /// New geometry.
        to: Path,
    },
    /// Replaces a text object's editable content (E4-T7 editing). Callers
    /// pair it with [`Change::SetPath`] when the outline geometry is
    /// refreshed, so undo restores both the payload and the outlines.
    SetText {
        /// Target object.
        id: ObjectId,
        /// New text spec.
        to: TextSpec,
    },
    /// Replaces an object's z-index (the paint-order key).
    SetZIndex {
        /// Target object.
        id: ObjectId,
        /// New z-index.
        to: i64,
    },
    /// Replaces the page camera.
    SetViewport {
        /// New viewport.
        to: Viewport,
    },
    /// Renames the page.
    SetPageTitle {
        /// New title.
        to: String,
    },
}

impl Change {
    /// Applies this change to `page` and returns the exact inverse change.
    ///
    /// On error nothing is mutated: every check happens before the first
    /// write.
    ///
    /// # Errors
    /// [`StateError::ObjectNotFound`] or [`StateError::DuplicateObject`]
    /// when the page does not match what the change expects, and
    /// [`StateError::HistoryInconsistent`] when the recorded object differs
    /// from the one currently in the scene.
    pub fn apply(self, page: &mut Page) -> Result<Self, StateError> {
        match self {
            Change::InsertObject { object } => {
                if page.scene.get(object.id).is_some() {
                    return Err(StateError::DuplicateObject(object.id));
                }
                page.scene.insert(object.clone());
                let index = position_of(page, object.id);
                Ok(Change::RemoveObject { object, index })
            }
            Change::RemoveObject { object, index } => {
                let actual = page
                    .scene
                    .get(object.id)
                    .ok_or(StateError::ObjectNotFound(object.id))?;
                if *actual != object {
                    return Err(StateError::HistoryInconsistent(object.id));
                }
                page.scene.remove(object.id).expect("checked present above");
                Ok(Change::RestoreObject { object, index })
            }
            Change::RestoreObject { object, index } => {
                if page.scene.get(object.id).is_some() {
                    return Err(StateError::DuplicateObject(object.id));
                }
                let at = index.min(page.scene.objects().len());
                page.scene.objects_mut().insert(at, object.clone());
                Ok(Change::RemoveObject { object, index: at })
            }
            Change::SetTransform { id, to } => {
                let object = page
                    .scene
                    .get_mut(id)
                    .ok_or(StateError::ObjectNotFound(id))?;
                let from = object.transform;
                object.transform = to;
                Ok(Change::SetTransform { id, to: from })
            }
            Change::SetStyle { id, to } => {
                let object = page
                    .scene
                    .get_mut(id)
                    .ok_or(StateError::ObjectNotFound(id))?;
                let from = std::mem::replace(&mut object.style, to);
                Ok(Change::SetStyle { id, to: from })
            }
            Change::SetPath { id, to } => {
                let object = page
                    .scene
                    .get_mut(id)
                    .ok_or(StateError::ObjectNotFound(id))?;
                let from = std::mem::replace(&mut object.path, to);
                Ok(Change::SetPath { id, to: from })
            }
            Change::SetText { id, to } => {
                let object = page
                    .scene
                    .get_mut(id)
                    .ok_or(StateError::ObjectNotFound(id))?;
                let ObjectKind::Text { text } = &mut object.kind else {
                    return Err(StateError::NotTextObject(id));
                };
                let from = std::mem::replace(&mut **text, to);
                Ok(Change::SetText { id, to: from })
            }
            Change::SetZIndex { id, to } => {
                let from = {
                    let object = page
                        .scene
                        .get_mut(id)
                        .ok_or(StateError::ObjectNotFound(id))?;
                    let from = object.z_index;
                    object.z_index = to;
                    from
                };
                page.scene.restore_order();
                Ok(Change::SetZIndex { id, to: from })
            }
            Change::SetViewport { to } => {
                let from = std::mem::replace(&mut page.viewport, to);
                Ok(Change::SetViewport { to: from })
            }
            Change::SetPageTitle { to } => {
                let from = std::mem::replace(&mut page.title, to);
                Ok(Change::SetPageTitle { to: from })
            }
        }
    }

    /// Short human-readable description, suitable for menu labels.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            Change::InsertObject { .. } => "Insert object",
            Change::RemoveObject { .. } => "Delete object",
            Change::RestoreObject { .. } => "Restore object",
            Change::SetTransform { .. } => "Transform object",
            Change::SetStyle { .. } => "Restyle object",
            Change::SetPath { .. } => "Edit path",
            Change::SetText { .. } => "Set text",
            Change::SetZIndex { .. } => "Reorder object",
            Change::SetViewport { .. } => "Move camera",
            Change::SetPageTitle { .. } => "Rename page",
        }
    }

    /// Approximate retained bytes (stack + owned heap), used by the history
    /// memory bound. Deliberately an estimate: exact accounting would
    /// require walking shared allocations.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        let base = std::mem::size_of::<Self>();
        match self {
            Change::InsertObject { object }
            | Change::RemoveObject { object, .. }
            | Change::RestoreObject { object, .. } => base + object_bytes(object),
            Change::SetStyle { to, .. } => base + style_bytes(to),
            Change::SetPath { to, .. } => base + path_bytes(to),
            Change::SetText { to, .. } => base + text_bytes(to),
            Change::SetPageTitle { to } => base + to.len(),
            _ => base,
        }
    }
}

/// Index of `id` in the scene's paint order; panics only if the id is
/// absent, which callers guarantee by having just inserted it.
fn position_of(page: &Page, id: ObjectId) -> usize {
    page.scene
        .objects()
        .iter()
        .position(|o| o.id == id)
        .expect("object was just inserted")
}

fn path_bytes(path: &Path) -> usize {
    path.verb_count() + path.point_count() * 16
}

fn object_bytes(object: &VectorObject) -> usize {
    let mut bytes = 64 + path_bytes(&object.path);
    bytes += style_bytes(&object.style);
    if let Some(name) = &object.name {
        bytes += name.len();
    }
    if let ObjectKind::Group { children } = &object.kind {
        bytes += children.len() * 16;
    }
    if let ObjectKind::Text { text } = &object.kind {
        bytes += text_bytes(text);
    }
    bytes
}

fn text_bytes(text: &TextSpec) -> usize {
    text.text.len() + text.font_family.len() + 64
}

fn style_bytes(style: &Style) -> usize {
    let mut bytes = 32;
    for fill in &style.fills {
        bytes += paint_bytes(&fill.paint) + 8;
    }
    for stroke in &style.strokes {
        bytes += paint_bytes(&stroke.paint) + 32 + stroke.dash.len() * 8;
    }
    bytes
}

fn paint_bytes(paint: &Paint) -> usize {
    match paint {
        Paint::None | Paint::Solid(_) => 8,
        Paint::LinearGradient(g) | Paint::RadialGradient(g) => 32 + g.stops.len() * 8,
        Paint::Mesh(m) => 16 + m.vertices.len() * 24,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{NotebookId, Page, TextAlign};
    use ink_geometry::{Path, Vec2};

    fn sample_page() -> Page {
        let mut page = Page::new(NotebookId::from_bytes([1; 16]), "P");
        let mut path = Path::new();
        path.move_to(Vec2::new(0.0, 0.0));
        path.line_to(Vec2::new(10.0, 10.0));
        let mut object = VectorObject::new_path(path);
        object.id = ObjectId::from_bytes([9; 16]);
        object.z_index = 4;
        page.scene.insert(object);

        let mut text = VectorObject::new_text(TextSpec::new("hello", 12.0));
        text.id = ObjectId::from_bytes([11; 16]);
        text.z_index = 6;
        page.scene.insert(text);
        page
    }

    #[test]
    fn applying_a_change_and_its_inverse_restores_the_page() {
        let original = sample_page();
        let id = ObjectId::from_bytes([9; 16]);

        let changes = vec![
            Change::SetTransform {
                id,
                to: Affine::translation(5.0, -5.0),
            },
            Change::SetZIndex { id, to: 100 },
            Change::SetPath {
                id,
                to: {
                    let mut path = Path::new();
                    path.move_to(Vec2::new(1.0, 2.0));
                    path.cubic_to(
                        Vec2::new(3.0, 4.0),
                        Vec2::new(5.0, 6.0),
                        Vec2::new(7.0, 8.0),
                    );
                    path
                },
            },
            Change::SetText {
                id: ObjectId::from_bytes([11; 16]),
                to: TextSpec::new("hello world", 18.0).with_align(TextAlign::Center),
            },
            Change::SetViewport {
                to: Viewport::new(Vec2::new(9.0, 9.0), 4.0),
            },
            Change::SetPageTitle {
                to: "Renamed".into(),
            },
            Change::InsertObject {
                object: {
                    let mut object = VectorObject::new_path(Path::new());
                    object.id = ObjectId::from_bytes([10; 16]);
                    object.z_index = 2;
                    object
                },
            },
            Change::RemoveObject {
                object: original.scene.get(id).unwrap().clone(),
                index: 0,
            },
        ];

        for change in changes {
            let mut page = original.clone();
            let inverse = change.clone().apply(&mut page).unwrap();
            let after_change = page.clone();
            assert_ne!(after_change, original, "change must mutate the page");

            let returned = inverse.apply(&mut page).unwrap();
            assert_eq!(page, original, "inverse must restore the page exactly");

            match &change {
                // InsertObject's inverse is position-exact (RestoreObject),
                // so the original insertion arises one application later.
                Change::InsertObject { .. } => {
                    returned.apply(&mut page).unwrap();
                    assert_eq!(page, after_change, "insertion round trip must be exact");
                }
                _ => assert_eq!(returned, change, "apply must be a two-cycle"),
            }
        }
    }

    #[test]
    fn insert_inverse_remembers_exact_position_among_equal_z() {
        let mut page = Page::new(NotebookId::from_bytes([2; 16]), "P");
        let make = |byte: u8| {
            let mut object = VectorObject::new_path(Path::new());
            object.id = ObjectId::from_bytes([byte; 16]);
            object.z_index = 5;
            object
        };
        // Two objects with identical z_index: [A, B].
        let a = make(1);
        let b = make(2);
        page.scene.insert(a.clone());
        page.scene.insert(b);
        let before = page.clone();

        // Insert C (equal z, lands after B), undo it: order must be [A, B].
        let inverse = Change::InsertObject { object: make(3) }
            .apply(&mut page)
            .unwrap();
        inverse.apply(&mut page).unwrap();
        assert_eq!(page, before);

        // Remove A (position 0), undo: A must return to the front, not the back.
        let a_now = page.scene.get(a.id).unwrap().clone();
        let inverse = Change::RemoveObject {
            object: a_now,
            index: 0,
        }
        .apply(&mut page)
        .unwrap();
        assert_eq!(page.scene.objects()[0].id, ObjectId::from_bytes([2; 16]));
        inverse.apply(&mut page).unwrap();
        assert_eq!(page, before);
    }

    #[test]
    fn failed_changes_leave_the_page_untouched() {
        let original = sample_page();
        let mut page = original.clone();
        let missing = ObjectId::from_bytes([0xEE; 16]);

        let err = Change::SetTransform {
            id: missing,
            to: Affine::IDENTITY,
        }
        .apply(&mut page)
        .unwrap_err();
        assert_eq!(err, StateError::ObjectNotFound(missing));
        assert_eq!(page, original);

        let ghost = {
            let mut object = VectorObject::new_path(Path::new());
            object.id = missing;
            object
        };
        let err = Change::RemoveObject {
            object: ghost,
            index: 0,
        }
        .apply(&mut page)
        .unwrap_err();
        assert_eq!(err, StateError::ObjectNotFound(missing));
        assert_eq!(page, original);

        let err = Change::SetText {
            id: missing,
            to: TextSpec::new("x", 12.0),
        }
        .apply(&mut page)
        .unwrap_err();
        assert_eq!(err, StateError::ObjectNotFound(missing));
        assert_eq!(page, original);

        let path_id = ObjectId::from_bytes([9; 16]);
        let err = Change::SetText {
            id: path_id,
            to: TextSpec::new("x", 12.0),
        }
        .apply(&mut page)
        .unwrap_err();
        assert_eq!(err, StateError::NotTextObject(path_id));
        assert_eq!(page, original);
    }

    #[test]
    fn byte_size_is_monotone_in_content() {
        let small = Change::SetPageTitle { to: "a".into() };
        let large = Change::SetPageTitle {
            to: "a".repeat(1000),
        };
        assert!(large.byte_size() > small.byte_size());

        let mut long_path = Path::new();
        long_path.move_to(Vec2::new(0.0, 0.0));
        for i in 1..100 {
            long_path.line_to(Vec2::new(i as f64, 0.0));
        }
        let small_path = Change::SetPath {
            id: ObjectId::from_bytes([9; 16]),
            to: Path::new(),
        };
        let large_path = Change::SetPath {
            id: ObjectId::from_bytes([9; 16]),
            to: long_path,
        };
        assert!(large_path.byte_size() > small_path.byte_size());

        let small_text = Change::SetText {
            id: ObjectId::from_bytes([11; 16]),
            to: TextSpec::new("a", 12.0),
        };
        let large_text = Change::SetText {
            id: ObjectId::from_bytes([11; 16]),
            to: TextSpec::new("a".repeat(1000), 12.0),
        };
        assert!(large_text.byte_size() > small_text.byte_size());
    }
}
