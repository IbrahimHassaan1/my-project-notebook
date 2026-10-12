//! Persistence integration tests for [`NotebookStore`] (E2-T2).
//!
//! These tests exercise real filesystem round trips in temporary
//! directories, atomic-save behavior and crash recovery via fault
//! injection at write boundaries.

use std::fs;
use std::path::{Path, PathBuf};

use ink_core::{NotebookId, PageId, VectorObject, Viewport};
use ink_geometry::{Path as GPath, Vec2};
use ink_storage::store::{INDEX_FILE, PAGES_DIR, TMP_SUFFIX, TOMBSTONE_SUFFIX};
use ink_storage::{Fault, NotebookStore, StoreError};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn open_store() -> (tempfile::TempDir, NotebookStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    (dir, store)
}

fn notebook_dir(root: &Path, id: NotebookId) -> PathBuf {
    root.join(id.to_string())
}

fn index_file(root: &Path, id: NotebookId) -> PathBuf {
    notebook_dir(root, id).join(INDEX_FILE)
}

fn page_file(root: &Path, notebook: NotebookId, page: PageId) -> PathBuf {
    notebook_dir(root, notebook)
        .join(PAGES_DIR)
        .join(format!("{page}.inkp"))
}

fn tmp_sibling(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(TMP_SUFFIX);
    PathBuf::from(name)
}

fn sample_object(name: &str) -> VectorObject {
    let mut path = GPath::new();
    path.move_to(Vec2::new(1.0, 2.0));
    path.line_to(Vec2::new(1e9, -2.5e9));
    path.line_to(Vec2::new(0.0, 0.0));
    path.close();
    VectorObject::new_path(path).with_name(name)
}

// ---------------------------------------------------------------------------
// Basic lifecycle
// ---------------------------------------------------------------------------

#[test]
fn notebook_and_page_survive_reopen() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Journal").expect("create notebook");
    let mut page = store
        .create_page(&mut notebook, "Page 1")
        .expect("create page");
    page.viewport.zoom = 3.5;
    page.scene.insert(sample_object("extreme"));
    store.save_page(&page).expect("save page");

    // Reopen from a fresh handle, as an app restart would.
    let reopened = NotebookStore::open(store.root()).expect("reopen");
    assert_eq!(reopened.load_notebook(notebook.id).unwrap(), notebook);
    assert_eq!(reopened.load_page(notebook.id, page.id).unwrap(), page);

    let listed = reopened.list_notebooks().unwrap();
    assert_eq!(listed, vec![notebook]);
}

#[test]
fn viewport_survives_reopen_at_extreme_coordinates() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Far away").unwrap();
    let mut page = store
        .create_page(&mut notebook, "Distant")
        .expect("create page");

    // A camera parked a billion units from the origin at a sub-milli zoom
    // (E3-T2 range) must round-trip bit-for-bit through the store.
    page.viewport = Viewport::new(Vec2::new(1.0e9, -2.5e9), 0.0001);
    page.scene.insert(sample_object("anchor"));
    store.save_page(&page).expect("save page");

    let reopened = NotebookStore::open(store.root()).expect("reopen");
    let loaded = reopened.load_page(notebook.id, page.id).unwrap();
    assert_eq!(loaded.viewport, page.viewport);
    assert_eq!(loaded, page);

    // The canvas point under the screen origin stays stable across the
    // round trip: persistence must not nudge the camera.
    let (w, h) = (1024.0, 768.0);
    assert_eq!(
        loaded.viewport.screen_to_canvas(Vec2::ZERO, w, h),
        page.viewport.screen_to_canvas(Vec2::ZERO, w, h)
    );
}

#[test]
fn list_notebooks_reflects_deletions_and_sorting() {
    let (_tmp, store) = open_store();
    let a = store.create_notebook("A").unwrap();
    let b = store.create_notebook("B").unwrap();
    let c = store.create_notebook("C").unwrap();

    let listed = store.list_notebooks().unwrap();
    let mut expected = vec![a.clone(), b.clone(), c.clone()];
    expected.sort_by_key(|n| (n.created_at, n.id));
    assert_eq!(listed, expected);

    store.delete_notebook(b.id).unwrap();
    let listed = store.list_notebooks().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|n| n.id != b.id));
    assert!(matches!(
        store.load_notebook(b.id),
        Err(StoreError::NotebookNotFound(_))
    ));
}

#[test]
fn delete_notebook_removes_pages_and_cleans_tombstones_on_open() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Doomed").unwrap();
    let page = store.create_page(&mut notebook, "P").unwrap();
    store.delete_notebook(notebook.id).unwrap();

    assert!(!notebook_dir(store.root(), notebook.id).exists());
    assert!(matches!(
        store.load_page(notebook.id, page.id),
        Err(StoreError::PageNotFound(_)) | Err(StoreError::NotebookNotFound(_))
    ));

    // Simulate an interrupted deletion: a leftover tombstone directory
    // must be cleaned up by the next open.
    let tombstone = store
        .root()
        .join(format!("{}{TOMBSTONE_SUFFIX}", notebook.id));
    fs::create_dir_all(tombstone.join("pages")).unwrap();
    fs::write(tombstone.join("junk"), b"x").unwrap();
    let _reopened = NotebookStore::open(store.root()).expect("open cleans tombstones");
    assert!(!tombstone.exists());
}

#[test]
fn delete_page_updates_index_and_removes_file() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("NB").unwrap();
    let page = store.create_page(&mut notebook, "P").unwrap();
    store.delete_page(&mut notebook, page.id).unwrap();

    assert!(notebook.is_empty());
    assert!(!page_file(store.root(), notebook.id, page.id).exists());
    assert_eq!(store.load_notebook(notebook.id).unwrap(), notebook);
    assert!(matches!(
        store.load_page(notebook.id, page.id),
        Err(StoreError::PageNotFound(_))
    ));
    assert!(matches!(
        store.delete_page(&mut notebook, page.id),
        Err(StoreError::PageNotFound(_))
    ));
}

// ---------------------------------------------------------------------------
// Crash recovery (fault injection at write boundaries)
// ---------------------------------------------------------------------------

#[test]
fn crash_before_rename_keeps_old_version_and_repair_cleans_temps() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Crashy").unwrap();
    let page = store.create_page(&mut notebook, "P").unwrap();
    store.save_page(&page).unwrap();

    let file = page_file(store.root(), notebook.id, page.id);
    let committed_v1 = fs::read(&file).unwrap();

    let mut updated = page.clone();
    updated.scene.insert(sample_object("new"));
    let err = store
        .save_page_with_fault(&updated, Fault::KillAfterTempWrite)
        .expect_err("fault must surface as an error");
    assert!(matches!(err, StoreError::InvalidOperation(_)));

    // The committed file is untouched and the reader sees the old version.
    assert_eq!(fs::read(&file).unwrap(), committed_v1);
    assert_eq!(store.load_page(notebook.id, page.id).unwrap(), page);

    // The interrupted write left a stale temp file which repair removes.
    let tmp = tmp_sibling(&file);
    assert!(tmp.exists(), "stale temp file must remain after the fault");
    let report = store.repair(notebook.id).unwrap();
    assert_eq!(report.removed_stale_temps, 1);
    assert_eq!(report.removed_orphan_pages, 0);
    assert!(!tmp.exists());

    // Old version still readable after repair.
    assert_eq!(store.load_page(notebook.id, page.id).unwrap(), page);
}

#[test]
fn crash_after_rename_exposes_new_complete_version() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Crashy").unwrap();
    let page = store.create_page(&mut notebook, "P").unwrap();
    store.save_page(&page).unwrap();

    let mut updated = page.clone();
    updated.scene.insert(sample_object("committed"));
    let err = store
        .save_page_with_fault(&updated, Fault::KillAfterCommit)
        .expect_err("fault must surface as an error");
    assert!(matches!(err, StoreError::InvalidOperation(_)));

    // The rename already happened: the new complete version is durable.
    assert_eq!(store.load_page(notebook.id, page.id).unwrap(), updated);
    let file = page_file(store.root(), notebook.id, page.id);
    assert!(!tmp_sibling(&file).exists(), "no temp file after a commit");
    let report = store.repair(notebook.id).unwrap();
    assert_eq!(report.removed_stale_temps, 0);
    assert_eq!(report.removed_orphan_pages, 0);
}

#[test]
fn crash_between_page_and_index_commit_leaves_recoverable_orphan() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Orphans").unwrap();

    let err = store
        .create_page_with_fault(&mut notebook, "Ghost", Fault::KillAfterCommit)
        .expect_err("fault must surface as an error");
    assert!(matches!(err, StoreError::InvalidOperation(_)));

    // The page file committed but the in-memory index was not updated,
    // matching a real crash between the two commits.
    assert!(notebook.is_empty());
    let pages = notebook_dir(store.root(), notebook.id).join(PAGES_DIR);
    assert_eq!(fs::read_dir(&pages).unwrap().count(), 1);

    // The orphan is invisible to readers...
    let reopened = NotebookStore::open(store.root()).unwrap();
    let loaded = reopened.load_notebook(notebook.id).unwrap();
    assert!(loaded.is_empty());

    // ...and repair removes it.
    let report = reopened.repair(notebook.id).unwrap();
    assert_eq!(report.removed_orphan_pages, 1);
    assert_eq!(report.removed_stale_temps, 0);
    assert_eq!(fs::read_dir(&pages).unwrap().count(), 0);
}

#[test]
fn crash_during_notebook_index_save_keeps_previous_index() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("IndexCrash").unwrap();
    let _page = store.create_page(&mut notebook, "P").unwrap();

    let index = index_file(store.root(), notebook.id);
    let committed = fs::read(&index).unwrap();

    notebook.metadata.insert("later".into(), "yes".into());
    let err = store
        .save_notebook_with_fault(&notebook, Fault::KillAfterTempWrite)
        .expect_err("fault must surface as an error");
    assert!(matches!(err, StoreError::InvalidOperation(_)));

    assert_eq!(fs::read(&index).unwrap(), committed);
    let loaded = store.load_notebook(notebook.id).unwrap();
    assert!(!loaded.metadata.contains_key("later"));
    let report = store.repair(notebook.id).unwrap();
    assert_eq!(report.removed_stale_temps, 1);
}

// ---------------------------------------------------------------------------
// Corruption and error surfaces
// ---------------------------------------------------------------------------

#[test]
fn corrupted_page_file_is_rejected_without_crash() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Corrupt").unwrap();
    let page = store.create_page(&mut notebook, "P").unwrap();
    store.save_page(&page).unwrap();

    let file = page_file(store.root(), notebook.id, page.id);
    let mut bytes = fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;
    fs::write(&file, &bytes).unwrap();

    let err = store.load_page(notebook.id, page.id).unwrap_err();
    assert!(matches!(err, StoreError::Corrupt { .. }), "got {err:?}");
}

#[test]
fn corrupted_index_file_is_rejected_without_crash() {
    let (_tmp, store) = open_store();
    let notebook = store.create_notebook("Corrupt index").unwrap();

    let index = index_file(store.root(), notebook.id);
    let mut bytes = fs::read(&index).unwrap();
    bytes[4] ^= 0x01; // flip a version bit
    fs::write(&index, &bytes).unwrap();

    assert!(matches!(
        store.load_notebook(notebook.id),
        Err(StoreError::Corrupt { .. })
    ));
    assert!(matches!(
        store.list_notebooks(),
        Err(StoreError::Corrupt { .. })
    ));
}

#[test]
fn missing_entities_report_structured_errors() {
    let (_tmp, store) = open_store();
    let ghost = NotebookId::new();

    assert!(matches!(
        store.load_notebook(ghost),
        Err(StoreError::NotebookNotFound(_))
    ));
    assert!(matches!(
        store.repair(ghost),
        Err(StoreError::NotebookNotFound(_))
    ));

    let mut text = ink_core::Notebook::new("Text");
    assert!(matches!(
        store.create_page(&mut text, "P"),
        Err(StoreError::NotebookNotFound(_))
    ));

    let foreign_page = ink_core::Page::new(ghost, "Foreign");
    assert!(matches!(
        store.save_page(&foreign_page),
        Err(StoreError::NotebookNotFound(_))
    ));
}

// ---------------------------------------------------------------------------
// Incremental save behavior
// ---------------------------------------------------------------------------

#[test]
fn saving_one_page_does_not_rewrite_others_or_the_index() {
    let (_tmp, store) = open_store();
    let mut notebook = store.create_notebook("Incremental").unwrap();
    let p1 = store.create_page(&mut notebook, "P1").unwrap();
    let p2 = store.create_page(&mut notebook, "P2").unwrap();
    let p3 = store.create_page(&mut notebook, "P3").unwrap();

    let f2 = page_file(store.root(), notebook.id, p2.id);
    let f3 = page_file(store.root(), notebook.id, p3.id);
    let fi = index_file(store.root(), notebook.id);
    let p2_before = fs::read(&f2).unwrap();
    let p3_before = fs::read(&f3).unwrap();
    let index_before = fs::read(&fi).unwrap();

    let mut edited = p1.clone();
    edited.scene.insert(sample_object("edit"));
    store.save_page(&edited).unwrap();

    assert_eq!(
        fs::read(&f2).unwrap(),
        p2_before,
        "unrelated page was rewritten"
    );
    assert_eq!(
        fs::read(&f3).unwrap(),
        p3_before,
        "unrelated page was rewritten"
    );
    assert_eq!(fs::read(&fi).unwrap(), index_before, "index was rewritten");

    assert_eq!(store.load_page(notebook.id, p1.id).unwrap(), edited);
    assert_eq!(store.load_page(notebook.id, p2.id).unwrap(), p2);
    assert_eq!(store.load_page(notebook.id, p3.id).unwrap(), p3);
}
