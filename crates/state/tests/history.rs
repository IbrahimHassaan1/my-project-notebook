//! Undo/redo integration tests (E2-T5.4, E3-T5): application ordering,
//! branching after undo, history limits and large histories, plus
//! gesture-coalesced camera and stroke edits.

use ink_core::{NotebookId, ObjectId, Page, Style, VectorObject, Viewport};
use ink_geometry::{Affine, Path, Vec2, XorShift64};
use ink_state::{Change, History, HistoryLimits, StateError, Transaction};

fn page_with_objects(count: usize) -> (Page, Vec<ObjectId>) {
    let mut page = Page::new(NotebookId::from_bytes([5; 16]), "Test page");
    let mut ids = Vec::new();
    for i in 0..count {
        let mut object = VectorObject::new_path(Path::new());
        object.id = ObjectId::from_bytes([i as u8 + 1; 16]);
        object.z_index = i as i64;
        ids.push(object.id);
        page.scene.insert(object);
    }
    (page, ids)
}

fn big_limits() -> HistoryLimits {
    HistoryLimits {
        max_transactions: 100_000,
        max_bytes: 1 << 30,
    }
}

#[test]
fn multi_change_transactions_apply_in_order_and_revert_together() {
    let (mut page, _) = page_with_objects(0);
    let mut history = History::new(HistoryLimits::default());

    let mut front = VectorObject::new_path(Path::new());
    front.id = ObjectId::from_bytes([0xAA; 16]);
    front.z_index = 5;
    let mut back = VectorObject::new_path(Path::new());
    back.id = ObjectId::from_bytes([0xBB; 16]);
    back.z_index = 1;

    let transaction = Transaction::of(
        "Insert pair",
        vec![
            Change::InsertObject { object: front },
            Change::InsertObject { object: back },
        ],
    );
    history.record(&mut page, transaction).unwrap();

    // Both changes applied; paint order follows z_index, not insertion order.
    assert_eq!(page.scene.len(), 2);
    assert_eq!(page.scene.objects()[0].id, ObjectId::from_bytes([0xBB; 16]));
    assert_eq!(history.undo_len(), 1);

    // One undo removes the whole group (in reverse application order).
    assert_eq!(
        history.undo(&mut page).unwrap().as_deref(),
        Some("Insert pair")
    );
    assert!(page.scene.is_empty());

    // Redo restores the exact same state.
    assert_eq!(
        history.redo(&mut page).unwrap().as_deref(),
        Some("Insert pair")
    );
    assert_eq!(page.scene.len(), 2);
    assert_eq!(page.scene.objects()[0].id, ObjectId::from_bytes([0xBB; 16]));
}

#[test]
fn branching_after_undo_discards_the_redo_branch() {
    let (mut page, _) = page_with_objects(0);
    let mut history = History::new(HistoryLimits::default());

    fn insert(history: &mut History, page: &mut Page, byte: u8, name: &str) {
        let mut object = VectorObject::new_path(Path::new());
        object.id = ObjectId::from_bytes([byte; 16]);
        object.z_index = byte as i64;
        history
            .record(
                page,
                Transaction::of(name, vec![Change::InsertObject { object }]),
            )
            .unwrap();
    }

    insert(&mut history, &mut page, 1, "one");
    insert(&mut history, &mut page, 2, "two");
    insert(&mut history, &mut page, 3, "three");
    assert_eq!(page.scene.len(), 3);

    history.undo(&mut page).unwrap();
    history.undo(&mut page).unwrap();
    assert!(history.can_redo());
    assert_eq!(history.redo_len(), 2);
    assert_eq!(page.scene.len(), 1);

    // A new edit after undo discards the redo branch entirely.
    insert(&mut history, &mut page, 4, "four");
    assert!(!history.can_redo());
    assert_eq!(history.redo(&mut page).unwrap(), None);
    assert_eq!(history.redo_len(), 0);
    assert_eq!(page.scene.len(), 2);
    assert!(page.scene.get(ObjectId::from_bytes([2; 16])).is_none());
    assert!(page.scene.get(ObjectId::from_bytes([4; 16])).is_some());

    // Undo still walks back through the surviving branch only.
    assert_eq!(history.undo(&mut page).unwrap().as_deref(), Some("four"));
    assert_eq!(history.undo(&mut page).unwrap().as_deref(), Some("one"));
    assert_eq!(history.undo(&mut page).unwrap(), None);
    assert!(page.scene.is_empty());
}

#[test]
fn failed_transactions_are_atomic_and_leave_history_untouched() {
    let (mut page, ids) = page_with_objects(1);
    let before = page.clone();
    let mut history = History::new(HistoryLimits::default());

    let ghost = ObjectId::from_bytes([0xEE; 16]);
    let transaction = Transaction::of(
        "Half-broken",
        vec![
            Change::SetTransform {
                id: ids[0],
                to: Affine::translation(9.0, 9.0),
            },
            Change::SetTransform {
                id: ghost,
                to: Affine::IDENTITY,
            },
        ],
    );
    let error = history.record(&mut page, transaction).unwrap_err();
    assert_eq!(error, StateError::ObjectNotFound(ghost));

    // Prefix change was rolled back; nothing was recorded.
    assert_eq!(page, before);
    assert!(!history.can_undo());
    assert!(!history.can_redo());
    assert_eq!(history.undo_bytes(), 0);
}

#[test]
fn limits_evict_oldest_transactions_and_bound_memory() {
    let (mut page, _) = page_with_objects(0);
    let limits = HistoryLimits {
        max_transactions: 8,
        max_bytes: 1 << 20,
    };
    let mut history = History::new(limits);

    for i in 0..100u32 {
        history
            .record(
                &mut page,
                Transaction::of(
                    "Rename",
                    vec![Change::SetPageTitle {
                        to: format!("t{i}"),
                    }],
                ),
            )
            .unwrap();
    }

    assert_eq!(history.undo_len(), 8, "oldest entries are evicted first");
    assert!(history.undo_bytes() <= limits.max_bytes);
    assert_eq!(page.title, "t99");

    // The 8 most recent steps (t92..t99) are undoable...
    for i in (92..100u32).rev() {
        assert_eq!(history.undo(&mut page).unwrap().as_deref(), Some("Rename"));
        assert_eq!(page.title, format!("t{}", i - 1));
    }
    // ...and nothing older survived: further undos are impossible and the
    // document stays at the state after t91.
    assert_eq!(history.undo(&mut page).unwrap(), None);
    assert_eq!(page.title, "t91");
}

#[test]
fn large_history_undoes_and_redoes_completely() {
    let (mut page, ids) = page_with_objects(10);
    let mut history = History::new(big_limits());
    let before = page.clone();

    let steps = 2_000usize;
    for i in 0..steps {
        let id = ids[i % ids.len()];
        history
            .record(
                &mut page,
                Transaction::of(
                    "Move",
                    vec![Change::SetTransform {
                        id,
                        to: Affine::translation(i as f64, -(i as f64)),
                    }],
                ),
            )
            .unwrap();
    }
    let after = page.clone();
    assert_eq!(history.undo_len(), steps);

    for _ in 0..steps {
        history.undo(&mut page).unwrap();
    }
    assert_eq!(
        page, before,
        "undoing the full history restores the original"
    );

    for _ in 0..steps {
        history.redo(&mut page).unwrap();
    }
    assert_eq!(
        page, after,
        "redoing the full history restores the final state"
    );
}

#[test]
fn continuous_drag_frames_merge_into_one_undo_step() {
    let (mut page, ids) = page_with_objects(1);
    let id = ids[0];
    let original = page.scene.get(id).unwrap().transform;
    let mut history = History::new(HistoryLimits::default());

    let merged = history
        .record_continuous_transform(&mut page, id, Affine::translation(1.0, 0.0))
        .unwrap();
    assert!(!merged, "first frame starts a new entry");
    for x in 2..=200 {
        let merged = history
            .record_continuous_transform(&mut page, id, Affine::translation(x as f64, 0.0))
            .unwrap();
        assert!(merged, "subsequent frames merge");
    }
    assert_eq!(history.undo_len(), 1, "a 200-frame drag is one undo step");
    assert_eq!(
        page.scene.get(id).unwrap().transform,
        Affine::translation(200.0, 0.0)
    );

    // One undo returns to the transform from before the drag started.
    history.undo(&mut page).unwrap();
    assert_eq!(page.scene.get(id).unwrap().transform, original);

    // After undo, a new drag starts a fresh entry (branch discarded).
    let merged = history
        .record_continuous_transform(&mut page, id, Affine::translation(0.0, 7.0))
        .unwrap();
    assert!(!merged);
    assert_eq!(history.undo_len(), 1);
    history.undo(&mut page).unwrap();
    assert_eq!(page.scene.get(id).unwrap().transform, original);
}

#[test]
fn labels_are_reported_for_menus() {
    let (mut page, _) = page_with_objects(0);
    let mut history = History::new(HistoryLimits::default());
    assert_eq!(history.undo_label(), None);

    history
        .record(
            &mut page,
            Transaction::of(
                "Sketch stroke",
                vec![Change::SetPageTitle { to: "x".into() }],
            ),
        )
        .unwrap();
    assert_eq!(history.undo_label(), Some("Sketch stroke"));
    assert_eq!(
        history.undo(&mut page).unwrap().as_deref(),
        Some("Sketch stroke")
    );
    assert_eq!(history.undo_label(), None);
    assert_eq!(history.redo_label(), Some("Sketch stroke"));
    assert_eq!(
        history.redo(&mut page).unwrap().as_deref(),
        Some("Sketch stroke")
    );
}

/// Seeded editing sessions: random sequences of inserts, deletes,
/// transforms, restyles, camera moves and renames must round-trip through
/// undo and redo with exact document equality at *every* step.
#[test]
fn seeded_sessions_undo_and_redo_step_by_step() {
    for seed in 1..=6u64 {
        run_seeded_session(seed, 80);
    }
}

fn run_seeded_session(seed: u64, steps: u32) {
    let mut rng = XorShift64::new(seed);
    let mut page =
        ink_core::testkit::random_page(NotebookId::from_bytes([7; 16]), seed, 40, 400.0, true);
    let mut history = History::new(big_limits());
    let before = page.clone();
    let mut snapshots: Vec<Page> = Vec::new();

    for step in 0..steps {
        let len = page.scene.len();
        let choice = if len == 0 { rng.below(3) } else { rng.below(6) };
        let transaction = match choice {
            0 => {
                let z_index = rng.below(64) as i64;
                let object = ink_core::testkit::random_object(&mut rng, z_index, 400.0, true);
                Transaction::of("Insert", vec![Change::InsertObject { object }])
            }
            1 => Transaction::of(
                "Rename",
                vec![Change::SetPageTitle {
                    to: format!("page-{seed}-{step}"),
                }],
            ),
            2 => Transaction::of(
                "Camera",
                vec![Change::SetViewport {
                    to: Viewport::new(
                        Vec2::new(rng.range(-1e6, 1e6), rng.range(-1e6, 1e6)),
                        rng.range(0.5, 4.0),
                    ),
                }],
            ),
            3 => {
                let index = rng.below(len as u32) as usize;
                let object = page.scene.objects()[index].clone();
                Transaction::of("Delete", vec![Change::RemoveObject { object, index }])
            }
            4 => {
                let id = page.scene.objects()[rng.below(len as u32) as usize].id;
                Transaction::of(
                    "Transform",
                    vec![Change::SetTransform {
                        id,
                        to: Affine::translation(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0)),
                    }],
                )
            }
            _ => {
                let id = page.scene.objects()[rng.below(len as u32) as usize].id;
                Transaction::of(
                    "Restyle",
                    vec![Change::SetStyle {
                        id,
                        to: Style::filled(ink_core::testkit::random_color(&mut rng)),
                    }],
                )
            }
        };
        history.record(&mut page, transaction).expect("record");
        snapshots.push(page.clone());
    }

    // Undo everything, comparing against the recorded snapshot trail.
    for step in (0..snapshots.len()).rev() {
        history.undo(&mut page).expect("undo");
        let expected = if step == 0 {
            &before
        } else {
            &snapshots[step - 1]
        };
        assert_eq!(
            &page, expected,
            "seed {seed}: state after undoing step {step} differs"
        );
    }
    assert!(!history.can_undo());

    // Redo everything, comparing forward.
    for (step, snapshot) in snapshots.iter().enumerate() {
        history.redo(&mut page).expect("redo");
        assert_eq!(
            &page, snapshot,
            "seed {seed}: state after redoing step {step} differs"
        );
    }
    assert!(!history.can_redo());
}

#[test]
fn a_camera_gesture_records_one_undo_step() {
    let (mut page, _) = page_with_objects(0);
    let original = page.viewport;
    let mut history = History::new(HistoryLimits::default());

    let merged = history
        .record_continuous_viewport(&mut page, Viewport::new(Vec2::new(1.0, 0.0), 1.0))
        .unwrap();
    assert!(!merged, "first frame starts a new entry");
    for i in 2..=120 {
        let merged = history
            .record_continuous_viewport(
                &mut page,
                Viewport::new(Vec2::new(i as f64, i as f64 * 0.5), 1.0),
            )
            .unwrap();
        assert!(merged, "subsequent frames merge");
    }
    assert_eq!(history.undo_len(), 1, "a 120-frame pan is one undo step");
    assert_eq!(history.undo_label(), Some("Move camera"));
    assert_eq!(page.viewport, Viewport::new(Vec2::new(120.0, 60.0), 1.0));

    history.undo(&mut page).unwrap();
    assert_eq!(
        page.viewport, original,
        "undo restores the pre-gesture camera"
    );
    history.redo(&mut page).unwrap();
    assert_eq!(page.viewport, Viewport::new(Vec2::new(120.0, 60.0), 1.0));
}

#[test]
fn sealing_between_gestures_keeps_them_separate() {
    let (mut page, _) = page_with_objects(0);
    let start = page.viewport;
    let mut history = History::new(HistoryLimits::default());

    for frame in 0..10 {
        history
            .record_continuous_viewport(&mut page, Viewport::new(Vec2::new(frame as f64, 0.0), 1.0))
            .unwrap();
    }
    let first_end = page.viewport;
    history.seal_continuous();
    for frame in 10..20 {
        history
            .record_continuous_viewport(&mut page, Viewport::new(Vec2::new(frame as f64, 0.0), 1.0))
            .unwrap();
    }
    assert_eq!(history.undo_len(), 2, "each gesture is one step");

    history.undo(&mut page).unwrap();
    assert_eq!(
        page.viewport, first_end,
        "undo stops at the first gesture's end"
    );
    history.undo(&mut page).unwrap();
    assert_eq!(page.viewport, start);
}

#[test]
fn discrete_camera_moves_do_not_absorb_gestures() {
    let (mut page, _) = page_with_objects(0);
    let mut history = History::new(HistoryLimits::default());

    history
        .record(
            &mut page,
            Transaction::of(
                "Camera",
                vec![Change::SetViewport {
                    to: Viewport::new(Vec2::new(100.0, 0.0), 2.0),
                }],
            ),
        )
        .unwrap();
    let merged = history
        .record_continuous_viewport(&mut page, Viewport::new(Vec2::new(110.0, 0.0), 2.0))
        .unwrap();
    assert!(!merged, "a pan after a discrete move is its own step");
    assert_eq!(history.undo_len(), 2);
}

#[test]
fn a_committed_stroke_and_its_path_edit_undo_independently() {
    let (mut page, _) = page_with_objects(0);
    let mut history = History::new(HistoryLimits::default());

    let mut path = Path::new();
    path.move_to(Vec2::new(0.0, 0.0));
    path.cubic_to(
        Vec2::new(1.0, 1.0),
        Vec2::new(2.0, -1.0),
        Vec2::new(3.0, 0.0),
    );
    let mut stroke = VectorObject::new_path(path.clone());
    stroke.id = ObjectId::from_bytes([0x51; 16]);
    stroke.z_index = 3;
    history
        .record(
            &mut page,
            Transaction::of("Draw stroke", vec![Change::InsertObject { object: stroke }]),
        )
        .unwrap();
    assert_eq!(page.scene.len(), 1);

    // A node edit replaces the geometry as its own undoable step.
    let mut edited = path.clone();
    edited.line_to(Vec2::new(4.0, 0.0));
    history
        .record(
            &mut page,
            Transaction::of(
                "Edit path",
                vec![Change::SetPath {
                    id: ObjectId::from_bytes([0x51; 16]),
                    to: edited.clone(),
                }],
            ),
        )
        .unwrap();
    let id = ObjectId::from_bytes([0x51; 16]);
    assert_eq!(page.scene.get(id).unwrap().path, edited);

    assert_eq!(
        history.undo(&mut page).unwrap().as_deref(),
        Some("Edit path")
    );
    assert_eq!(page.scene.get(id).unwrap().path, path);
    assert_eq!(
        history.undo(&mut page).unwrap().as_deref(),
        Some("Draw stroke")
    );
    assert!(page.scene.is_empty());
    history.redo(&mut page).unwrap();
    assert_eq!(
        history.redo(&mut page).unwrap().as_deref(),
        Some("Edit path")
    );
    assert_eq!(page.scene.get(id).unwrap().path, edited);
}
