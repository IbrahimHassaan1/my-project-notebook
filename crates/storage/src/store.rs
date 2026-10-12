//! Notebook persistence: on-disk layout, atomic saves and crash recovery.
//!
//! ## Layout
//!
//! ```text
//! <root>/
//!   <notebook-uuid>/
//!     notebook.ink          # notebook index (metadata + ordered page ids)
//!     pages/
//!       <page-uuid>.inkp    # one file per page
//! ```
//!
//! ## Durability model
//!
//! Every file is written with the same primitive: write to `<name>.tmp`,
//! fsync, then atomically rename over the target. A reader therefore always
//! observes either the previous complete version or the new complete
//! version — never a partial file. The recovery rules are:
//!
//! - a stale `*.tmp` file is the remnant of an interrupted write and is
//!   deleted by [`NotebookStore::repair`]; the committed file is untouched;
//! - a page file that is not referenced by the index is an orphan from a
//!   crash between page-file commit and index commit; it is unreachable by
//!   design and is deleted by [`NotebookStore::repair`];
//! - notebook deletion uses a two-phase rename (`<id>` → `<id>.deleted`)
//!   followed by recursive removal; `open` cleans up any tombstone left by
//!   an interrupted deletion.
//!
//! Crash recovery is tested by injecting [`Fault`]s at write boundaries
//! instead of killing processes, because the only observable difference
//! between an interrupted process and an interrupted function call is the
//! leftover file state, which the faults reproduce exactly.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use ink_core::{Notebook, NotebookId, Page, PageId};

use crate::error::StoreError;
use crate::format;

/// File name of the notebook index inside a notebook directory.
pub const INDEX_FILE: &str = "notebook.ink";
/// Directory holding page files inside a notebook directory.
pub const PAGES_DIR: &str = "pages";
/// Suffix for in-progress atomic writes.
pub const TMP_SUFFIX: &str = ".tmp";
/// Suffix marking a notebook directory being deleted.
pub const TOMBSTONE_SUFFIX: &str = ".deleted";

/// Crash-injection points for recovery testing (see module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Fault {
    /// Normal, fault-free operation.
    #[default]
    None,
    /// Abort after the temp file was fully written and synced, before the
    /// rename. The committed file remains the old version; a stale `.tmp`
    /// file is left behind.
    KillAfterTempWrite,
    /// Abort after the rename succeeded, simulating a crash before the
    /// calling operation could perform its next step (e.g. index update).
    KillAfterCommit,
}

/// Summary of a recovery pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepairReport {
    /// Stale `*.tmp` files removed.
    pub removed_stale_temps: usize,
    /// Orphan page files (not referenced by the index) removed.
    pub removed_orphan_pages: usize,
}

/// A directory-backed store for notebooks and pages.
#[derive(Debug)]
pub struct NotebookStore {
    root: PathBuf,
}

impl NotebookStore {
    /// Opens (creating if needed) a store rooted at `root`, cleaning up any
    /// deletion tombstones left by interrupted notebook deletions.
    ///
    /// # Errors
    /// Propagates filesystem errors.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let store = Self { root: root.into() };
        fs::create_dir_all(&store.root)?;
        store.clean_tombstones()?;
        Ok(store)
    }

    /// The store root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn notebook_dir(&self, id: NotebookId) -> PathBuf {
        self.root.join(id.to_string())
    }

    fn index_path(&self, id: NotebookId) -> PathBuf {
        self.notebook_dir(id).join(INDEX_FILE)
    }

    fn pages_dir(&self, id: NotebookId) -> PathBuf {
        self.notebook_dir(id).join(PAGES_DIR)
    }

    fn page_path(&self, notebook: NotebookId, page: PageId) -> PathBuf {
        self.pages_dir(notebook).join(format!("{page}.inkp"))
    }

    fn clean_tombstones(&self) -> Result<(), StoreError> {
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(TOMBSTONE_SUFFIX) && entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(())
    }

    /// Creates a new notebook (index file) and returns it.
    ///
    /// # Errors
    /// Propagates filesystem errors.
    pub fn create_notebook(&self, title: impl Into<String>) -> Result<Notebook, StoreError> {
        let notebook = Notebook::new(title);
        self.save_notebook(&notebook)?;
        Ok(notebook)
    }

    /// Saves a notebook index atomically.
    ///
    /// # Errors
    /// [`StoreError::InvalidData`] when the notebook cannot be encoded,
    /// otherwise filesystem errors.
    pub fn save_notebook(&self, notebook: &Notebook) -> Result<(), StoreError> {
        let dir = self.notebook_dir(notebook.id);
        fs::create_dir_all(&dir)?;
        fs::create_dir_all(self.pages_dir(notebook.id))?;
        let bytes = format::encode_notebook(notebook).map_err(StoreError::InvalidData)?;
        atomic_write(&self.index_path(notebook.id), &bytes, Fault::None)
    }

    /// Saves a notebook index with an injected fault (recovery tests).
    pub fn save_notebook_with_fault(
        &self,
        notebook: &Notebook,
        fault: Fault,
    ) -> Result<(), StoreError> {
        let dir = self.notebook_dir(notebook.id);
        fs::create_dir_all(&dir)?;
        fs::create_dir_all(self.pages_dir(notebook.id))?;
        let bytes = format::encode_notebook(notebook).map_err(StoreError::InvalidData)?;
        atomic_write(&self.index_path(notebook.id), &bytes, fault)
    }

    /// Loads a notebook index.
    ///
    /// # Errors
    /// [`StoreError::NotebookNotFound`], [`StoreError::Corrupt`] or
    /// filesystem errors.
    pub fn load_notebook(&self, id: NotebookId) -> Result<Notebook, StoreError> {
        let path = self.index_path(id);
        let bytes = read_file(&path)?.ok_or(StoreError::NotebookNotFound(id.as_uuid()))?;
        format::decode_notebook(&bytes).map_err(|e| StoreError::Corrupt { path, source: e })
    }

    /// Lists every notebook in the store (directories containing an index).
    ///
    /// # Errors
    /// [`StoreError::Corrupt`] when an index fails to decode, otherwise
    /// filesystem errors.
    pub fn list_notebooks(&self) -> Result<Vec<Notebook>, StoreError> {
        let mut notebooks = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(TOMBSTONE_SUFFIX) {
                continue;
            }
            if Uuid::parse_str(&name).is_err() {
                continue;
            }
            let path = entry.path().join(INDEX_FILE);
            if !path.exists() {
                continue;
            }
            let bytes = fs::read(&path)?;
            let notebook = format::decode_notebook(&bytes)
                .map_err(|e| StoreError::Corrupt { path, source: e })?;
            notebooks.push(notebook);
        }
        notebooks.sort_by_key(|n| (n.created_at, n.id));
        Ok(notebooks)
    }

    /// Deletes a notebook and all its pages.
    ///
    /// Two-phase: rename to a tombstone, then remove recursively; an
    /// interrupted deletion is cleaned by the next [`NotebookStore::open`].
    ///
    /// # Errors
    /// [`StoreError::NotebookNotFound`] or filesystem errors.
    pub fn delete_notebook(&self, id: NotebookId) -> Result<(), StoreError> {
        let dir = self.notebook_dir(id);
        if !dir.exists() {
            return Err(StoreError::NotebookNotFound(id.as_uuid()));
        }
        let tombstone = self.root.join(format!("{id}{TOMBSTONE_SUFFIX}"));
        if tombstone.exists() {
            fs::remove_dir_all(&tombstone)?;
        }
        fs::rename(&dir, &tombstone)?;
        fs::remove_dir_all(&tombstone)?;
        Ok(())
    }

    /// Creates a page: commits the page file first, then the updated index.
    ///
    /// A crash between the two commits leaves an orphan page file which is
    /// unreachable (the index defines visibility) and removed by
    /// [`NotebookStore::repair`].
    ///
    /// # Errors
    /// [`StoreError::NotebookNotFound`] when the notebook has no directory,
    /// otherwise filesystem errors.
    pub fn create_page(
        &self,
        notebook: &mut Notebook,
        title: impl Into<String>,
    ) -> Result<Page, StoreError> {
        self.create_page_with_fault(notebook, title, Fault::None)
    }

    /// [`NotebookStore::create_page`] with an injected fault.
    pub fn create_page_with_fault(
        &self,
        notebook: &mut Notebook,
        title: impl Into<String>,
        fault: Fault,
    ) -> Result<Page, StoreError> {
        if !self.index_path(notebook.id).exists() {
            return Err(StoreError::NotebookNotFound(notebook.id.as_uuid()));
        }
        let page = Page::new(notebook.id, title);
        let bytes = format::encode_page(&page).map_err(StoreError::InvalidData)?;
        atomic_write(&self.page_path(notebook.id, page.id), &bytes, fault)?;
        if fault == Fault::KillAfterCommit {
            // "Crash" after the page file committed, before the index update.
            return Err(StoreError::InvalidOperation(
                "fault injected after page commit".into(),
            ));
        }
        notebook
            .add_page(&page)
            .map_err(|e| StoreError::InvalidOperation(e.to_string()))?;
        self.save_notebook(notebook)?;
        Ok(page)
    }

    /// Saves a page atomically (must belong to a notebook in the store).
    ///
    /// # Errors
    /// [`StoreError::NotebookNotFound`] when the notebook directory is
    /// missing, otherwise filesystem or encode errors.
    pub fn save_page(&self, page: &Page) -> Result<(), StoreError> {
        self.save_page_with_fault(page, Fault::None)
    }

    /// [`NotebookStore::save_page`] with an injected fault.
    pub fn save_page_with_fault(&self, page: &Page, fault: Fault) -> Result<(), StoreError> {
        if !self.index_path(page.notebook_id).exists() {
            return Err(StoreError::NotebookNotFound(page.notebook_id.as_uuid()));
        }
        let bytes = format::encode_page(page).map_err(StoreError::InvalidData)?;
        atomic_write(&self.page_path(page.notebook_id, page.id), &bytes, fault)
    }

    /// Loads a page by id.
    ///
    /// # Errors
    /// [`StoreError::PageNotFound`], [`StoreError::Corrupt`] or filesystem
    /// errors.
    pub fn load_page(&self, notebook: NotebookId, page: PageId) -> Result<Page, StoreError> {
        let path = self.page_path(notebook, page);
        let bytes = read_file(&path)?.ok_or(StoreError::PageNotFound(page.as_uuid()))?;
        format::decode_page(&bytes).map_err(|e| StoreError::Corrupt { path, source: e })
    }

    /// Deletes a page: updates the index first, then removes the file.
    ///
    /// A crash between the two steps leaves an orphan file (invisible,
    /// cleaned by [`NotebookStore::repair`]).
    ///
    /// # Errors
    /// [`StoreError::PageNotFound`] when the page is not in the index.
    pub fn delete_page(&self, notebook: &mut Notebook, page: PageId) -> Result<(), StoreError> {
        if !notebook.remove_page(page) {
            return Err(StoreError::PageNotFound(page.as_uuid()));
        }
        self.save_notebook(notebook)?;
        let path = self.page_path(notebook.id, page);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    /// Runs crash recovery on one notebook:
    /// 1. deletes stale `*.tmp` files (interrupted writes), and
    /// 2. deletes page files not referenced by the index (orphans).
    ///
    /// # Errors
    /// [`StoreError::NotebookNotFound`] or filesystem errors.
    pub fn repair(&self, id: NotebookId) -> Result<RepairReport, StoreError> {
        let notebook = self.load_notebook(id)?;
        let mut report = RepairReport::default();

        // Phase 1: stale temp files.
        for dir in [self.notebook_dir(id), self.pages_dir(id)] {
            if !dir.exists() {
                continue;
            }
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let name = entry.file_name();
                if name.to_string_lossy().ends_with(TMP_SUFFIX) && entry.file_type()?.is_file() {
                    fs::remove_file(entry.path())?;
                    report.removed_stale_temps += 1;
                }
            }
        }

        // Phase 2: orphan page files.
        let pages_dir = self.pages_dir(id);
        if pages_dir.exists() {
            let known: std::collections::HashSet<String> = notebook
                .page_ids
                .iter()
                .map(|p| format!("{p}.inkp"))
                .collect();
            for entry in fs::read_dir(&pages_dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy().to_string();
                if entry.file_type()?.is_file() && name.ends_with(".inkp") && !known.contains(&name)
                {
                    fs::remove_file(entry.path())?;
                    report.removed_orphan_pages += 1;
                }
            }
        }
        Ok(report)
    }
}

/// The temp path used for atomic writes of `path`.
fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(TMP_SUFFIX);
    PathBuf::from(name)
}

/// Writes `bytes` to `path` atomically, honoring an injected fault.
fn atomic_write(path: &Path, bytes: &[u8], fault: Fault) -> Result<(), StoreError> {
    let tmp = tmp_path(path);
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if fault == Fault::KillAfterTempWrite {
        return Err(StoreError::InvalidOperation(
            "fault injected after temp write".into(),
        ));
    }
    fs::rename(&tmp, path)?;
    if fault == Fault::KillAfterCommit {
        return Err(StoreError::InvalidOperation(
            "fault injected after commit".into(),
        ));
    }
    Ok(())
}

/// Reads a file, mapping `NotFound` to `None`.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Io(e)),
    }
}
