//! E4-T4.4: boolean operations are undoable and preserve source geometry.
//!
//! The tool layer plans booleans without mutating anything; the state layer
//! applies them as single transactions, so undo restores the exact source
//! objects and redo reproduces the exact boolean state. The consumed state
//! must also survive the storage round trip.

use ink_core::{NotebookId, Page, Style, VectorObject};
use ink_geometry::{Affine, Path, PathOp, Rgba8, Vec2};
use ink_state::{Change, History, HistoryLimits, Transaction};
use ink_storage::NotebookStore;
use ink_tools::{boolean_objects, boolean_objects_as_new};

/// A closed square path in local space.
fn square(x: f64, y: f64, size: f64) -> Path {
    let mut path = Path::new();
    path.move_to(Vec2::new(x, y));
    path.line_to(Vec2::new(x + size, y));
    path.line_to(Vec2::new(x + size, y + size));
    path.line_to(Vec2::new(x, y + size));
    path.close();
    path
}

/// Translation-invariant area of a (polygon) path.
fn area(path: &Path) -> f64 {
    path.flatten(0.25)
        .iter()
        .map(|line| {
            let o = line[0];
            let mut sum = 0.0;
            for pair in line.windows(2) {
                sum += (pair[0] - o).cross(pair[1] - o);
            }
            sum += (line[line.len() - 1] - o).cross(line[0] - o);
            sum * 0.5
        })
        .sum()
}

fn assert_area(path: &Path, want: f64) {
    let got = area(path);
    assert!((got - want).abs() < 1e-6, "expected area {want}, got {got}");
}

#[test]
fn consuming_subtract_is_undoable_redoable_and_persists() {
    let mut page = Page::new(NotebookId::new(), "Boolean");
    let a = VectorObject::new_path(square(0.0, 0.0, 10.0)).with_style(Style::filled(Rgba8::BLACK));
    let mut b = VectorObject::new_path(square(0.0, 0.0, 10.0))
        .with_transform(Affine::translation(5.5, 5.5));
    b.z_index = 1;
    let (a_id, b_id) = (a.id, b.id);
    page.scene.insert(a.clone());
    page.scene.insert(b.clone());

    let dir = tempfile::tempdir().expect("tempdir");
    let store = NotebookStore::open(dir.path()).expect("open store");
    let notebook = store.create_notebook("Booleans").expect("create notebook");
    page.notebook_id = notebook.id;
    let original = page.clone();

    // Plan (non-destructive) then apply as one transaction (E4-T4.4).
    let result = boolean_objects(PathOp::Subtract, &a, &b, 0.25).expect("boolean result");
    assert_eq!(result.id, a_id, "consume idiom keeps A's identity");
    let b_index = page
        .scene
        .objects()
        .iter()
        .position(|o| o.id == b_id)
        .expect("B is in the scene");
    let mut history = History::new(HistoryLimits::default());
    history
        .record(
            &mut page,
            Transaction::of(
                "Boolean subtract",
                vec![
                    Change::SetPath {
                        id: a_id,
                        to: result.path.clone(),
                    },
                    Change::RemoveObject {
                        object: b.clone(),
                        index: b_index,
                    },
                ],
            ),
        )
        .expect("record transaction");

    assert_eq!(page.scene.len(), 1, "B is consumed");
    assert_area(&page.scene.get(a_id).unwrap().path, 79.75);
    let after = page.clone();

    // The consumed state survives the storage round trip.
    store.save_page(&page).expect("save page");
    let reopened = NotebookStore::open(dir.path()).expect("reopen store");
    assert_eq!(
        reopened.load_page(notebook.id, page.id).expect("load page"),
        page,
        "boolean output must round-trip byte-faithfully"
    );

    // Undo restores both sources bit-for-bit; redo re-consumes exactly.
    assert!(history.undo(&mut page).expect("undo").is_some());
    assert_eq!(page, original, "undo restores the exact source geometry");
    assert!(page.scene.get(b_id).is_some(), "source B is back");
    history.redo(&mut page).expect("redo");
    assert_eq!(page, after, "redo reproduces the exact boolean state");
}

#[test]
fn non_destructive_union_inserts_a_new_object_undoably() {
    let mut page = Page::new(NotebookId::new(), "Union");
    let a = VectorObject::new_path(square(0.0, 0.0, 10.0));
    let b = VectorObject::new_path(square(0.0, 0.0, 10.0))
        .with_transform(Affine::translation(5.5, 5.5));
    page.scene.insert(a.clone());
    page.scene.insert(b.clone());
    let original = page.clone();

    let result = boolean_objects_as_new(PathOp::Union, &a, &b, 0.25).expect("boolean result");
    assert_ne!(result.id, a.id, "non-destructive flavor keeps a fresh id");
    let mut history = History::new(HistoryLimits::default());
    history
        .record(
            &mut page,
            Transaction::of(
                "Boolean union",
                vec![Change::InsertObject {
                    object: result.clone(),
                }],
            ),
        )
        .expect("record transaction");

    assert_eq!(page.scene.len(), 3, "sources stay in the scene");
    assert_eq!(page.scene.get(a.id).unwrap(), &a, "A untouched");
    assert_eq!(page.scene.get(b.id).unwrap(), &b, "B untouched");
    assert_area(&page.scene.get(result.id).unwrap().path, 179.75);
    let after = page.clone();

    history.undo(&mut page).expect("undo");
    assert_eq!(page, original, "undo removes only the new object");
    history.redo(&mut page).expect("redo");
    assert_eq!(page, after, "redo re-inserts the exact object");
}
