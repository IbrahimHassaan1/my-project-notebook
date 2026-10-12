use std::collections::BTreeMap;

use crate::error::CoreError;
use crate::ids::{NotebookId, PageId};
use crate::scene::Scene;
use crate::time::{TimestampMs, now_ms};
use crate::viewport::Viewport;

/// A notebook: the top-level organizing unit (BRD FR-NBK-01) and the
/// persistence root of the document model.
#[derive(Clone, Debug, PartialEq)]
pub struct Notebook {
    /// Stable identifier.
    pub id: NotebookId,
    /// User-facing title.
    pub title: String,
    /// Creation time (ms since epoch).
    pub created_at: TimestampMs,
    /// Free-form metadata (schema version notes, author, ...). Ordered for
    /// deterministic persistence.
    pub metadata: BTreeMap<String, String>,
    /// Ordered page references. A page may only appear once.
    pub page_ids: Vec<PageId>,
}

impl Notebook {
    /// Creates an empty notebook titled `title`.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: NotebookId::new(),
            title: title.into(),
            created_at: now_ms(),
            metadata: BTreeMap::new(),
            page_ids: Vec::new(),
        }
    }

    /// Registers a page with this notebook, enforcing the ownership
    /// relationship (page must have been created for this notebook).
    ///
    /// # Errors
    /// Returns [`CoreError::ForeignPage`] when `page.notebook_id` differs.
    pub fn add_page(&mut self, page: &Page) -> Result<(), CoreError> {
        if page.notebook_id != self.id {
            return Err(CoreError::ForeignPage {
                notebook: self.id.as_uuid(),
                page: page.id.as_uuid(),
            });
        }
        if self.page_ids.contains(&page.id) {
            return Ok(());
        }
        self.page_ids.push(page.id);
        Ok(())
    }

    /// Removes a page from the notebook index (cascade rule: storage deletes
    /// the page payload after this succeeds).
    pub fn remove_page(&mut self, page_id: PageId) -> bool {
        let before = self.page_ids.len();
        self.page_ids.retain(|p| *p != page_id);
        self.page_ids.len() != before
    }

    /// Moves a page within the ordering; returns false when unknown.
    pub fn reorder_page(&mut self, page_id: PageId, new_index: usize) -> bool {
        let Some(pos) = self.page_ids.iter().position(|p| *p == page_id) else {
            return false;
        };
        let id = self.page_ids.remove(pos);
        let idx = new_index.min(self.page_ids.len());
        self.page_ids.insert(idx, id);
        true
    }

    /// Whether the notebook holds no pages.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.page_ids.is_empty()
    }
}

/// A page: one scene plus its saved camera state.
///
/// The viewport is part of the page model so that reopening a page restores
/// the exact view (BRD FR-CAN-03; E3-T4 persists this).
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Stable identifier.
    pub id: PageId,
    /// Owning notebook.
    pub notebook_id: NotebookId,
    /// User-facing title (defaults to "Page N" style names at the UI layer).
    pub title: String,
    /// Creation time (ms since epoch).
    pub created_at: TimestampMs,
    /// Saved camera state.
    pub viewport: Viewport,
    /// The page's objects.
    pub scene: Scene,
}

impl Page {
    /// Creates a page inside `notebook_id` with a default viewport.
    #[must_use]
    pub fn new(notebook_id: NotebookId, title: impl Into<String>) -> Self {
        Self {
            id: PageId::new(),
            notebook_id,
            title: title.into(),
            created_at: now_ms(),
            viewport: Viewport::DEFAULT,
            scene: Scene::new(),
        }
    }

    /// Validates the page and its scene.
    ///
    /// # Errors
    /// Propagates scene validation errors; rejects invalid viewports.
    pub fn validate(&self) -> Result<(), CoreError> {
        if !self.viewport.is_valid() {
            return Err(CoreError::MalformedScene(format!(
                "page {} has an invalid viewport (zoom {}, center {:?})",
                self.id, self.viewport.zoom, self.viewport.center
            )));
        }
        self.scene.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::{Notebook, Page};
    use crate::error::CoreError;
    use crate::ids::{NotebookId, ObjectId, PageId};
    use crate::vector::{ObjectKind, VectorObject};
    use ink_geometry::{Affine, Path, Vec2};

    #[test]
    fn page_ownership_is_enforced() {
        let mut notebook = Notebook::new("Journal");
        let page = Page::new(notebook.id, "Page 1");
        assert!(notebook.add_page(&page).is_ok());
        assert!(notebook.add_page(&page).is_ok(), "idempotent");
        assert_eq!(notebook.page_ids.len(), 1);

        let alien = Page::new(NotebookId::new(), "Alien");
        assert!(notebook.add_page(&alien).is_err());
    }

    #[test]
    fn foreign_page_error_identifies_both_entities() {
        let mut notebook = Notebook::new("Journal");
        let alien = Page::new(NotebookId::new(), "Alien");
        let err = notebook.add_page(&alien).unwrap_err();
        assert_eq!(
            err,
            CoreError::ForeignPage {
                notebook: notebook.id.as_uuid(),
                page: alien.id.as_uuid(),
            }
        );
        assert!(
            notebook.is_empty(),
            "a rejected page must not enter the index"
        );
    }

    #[test]
    fn page_removal_and_reorder() {
        let mut notebook = Notebook::new("NB");
        let pages: Vec<Page> = (0..3)
            .map(|i| Page::new(notebook.id, format!("P{i}")))
            .collect();
        for p in &pages {
            notebook.add_page(p).unwrap();
        }
        let ids: Vec<_> = notebook.page_ids.clone();
        assert!(notebook.reorder_page(ids[2], 0));
        assert_eq!(notebook.page_ids, vec![ids[2], ids[0], ids[1]]);
        assert!(notebook.remove_page(ids[0]));
        assert!(!notebook.remove_page(ids[0]));
        assert_eq!(notebook.page_ids, vec![ids[2], ids[1]]);
    }

    #[test]
    fn page_index_operations_are_total_on_unknown_pages() {
        let mut notebook = Notebook::new("NB");
        let ghost = PageId::new();
        assert!(!notebook.remove_page(ghost));
        assert!(!notebook.reorder_page(ghost, 0));
        assert!(notebook.is_empty());
    }

    #[test]
    fn reorder_clamps_beyond_end_to_last_position() {
        let mut notebook = Notebook::new("NB");
        let pages: Vec<Page> = (0..3)
            .map(|i| Page::new(notebook.id, format!("P{i}")))
            .collect();
        for p in &pages {
            notebook.add_page(p).unwrap();
        }
        let ids: Vec<_> = notebook.page_ids.clone();
        assert!(notebook.reorder_page(ids[0], usize::MAX));
        assert_eq!(notebook.page_ids, vec![ids[1], ids[2], ids[0]]);
    }

    #[test]
    fn validation_rejects_bad_viewport() {
        let notebook = Notebook::new("NB");
        let mut page = Page::new(notebook.id, "P");
        page.viewport.center = Vec2::new(f64::NAN, 0.0);
        assert!(page.validate().is_err());
        let ok = Page::new(notebook.id, "P2");
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn validation_rejects_degenerate_viewports() {
        let notebook = Notebook::new("NB");
        for (center, zoom) in [
            (Vec2::ZERO, 0.0),
            (Vec2::ZERO, -1.0),
            (Vec2::ZERO, f64::NAN),
            (Vec2::new(f64::INFINITY, 0.0), 1.0),
            (Vec2::new(0.0, f64::NEG_INFINITY), 1.0),
        ] {
            let mut page = Page::new(notebook.id, "P");
            page.viewport.center = center;
            page.viewport.zoom = zoom;
            let err = page.validate().unwrap_err();
            assert!(
                matches!(&err, CoreError::MalformedScene(msg) if msg.contains("invalid viewport")),
                "center {center:?} zoom {zoom} must be rejected, got {err:?}"
            );
        }
    }

    #[test]
    fn validation_propagates_object_invariants() {
        let notebook = Notebook::new("NB");

        // A non-finite transform is caught at the object level.
        let mut page = Page::new(notebook.id, "P");
        let mut bad = VectorObject::new_path(Path::new());
        bad.transform = Affine::translation(f64::NAN, 0.0);
        page.scene.insert(bad.clone());
        assert_eq!(
            page.validate(),
            Err(CoreError::InvalidObject {
                id: bad.id,
                detail: "transform contains non-finite values".into(),
            })
        );

        // A group referencing a missing child is caught at the scene level.
        let mut page = Page::new(notebook.id, "P2");
        let ghost = ObjectId::new();
        let mut group = VectorObject::new_path(Path::new());
        group.kind = ObjectKind::Group {
            children: vec![ghost],
        };
        page.scene.insert(group);
        assert_eq!(page.validate(), Err(CoreError::ObjectNotFound(ghost)));
    }
}
