//! Performance smoke tests for the codec (E2-T1.5; constitution: budgets).
//!
//! These run in debug builds with deliberately generous budgets: their job
//! is to catch accidental superlinear behavior (e.g. O(n²) scene assembly)
//! and gross encoding bloat, not micro-regressions. Tight release-mode
//! budgets live in the `ink-bench` harness wired into CI (E2-T7).

use std::time::Instant;

use ink_core::NotebookId;
use ink_storage::{decode_page, encode_page};

const OBJECTS: usize = 10_000;
/// Debug-build wall-clock budget for a single pass over 10k objects.
const BUDGET_SECS: f64 = 30.0;

fn big_page() -> ink_core::Page {
    ink_core::testkit::random_page(
        NotebookId::from_bytes([0xEE; 16]),
        42,
        OBJECTS,
        2_000.0,
        true,
    )
}

#[test]
fn ten_thousand_objects_encode_decode_within_budget() {
    let page = big_page();
    assert_eq!(page.scene.len(), OBJECTS);

    let started = Instant::now();
    let bytes = encode_page(&page).expect("encode 10k objects");
    let encoded_in = started.elapsed();

    let started = Instant::now();
    let decoded = decode_page(&bytes).expect("decode 10k objects");
    let decoded_in = started.elapsed();

    assert_eq!(page, decoded, "10k-object round trip must be lossless");
    assert!(
        encoded_in.as_secs_f64() < BUDGET_SECS,
        "encode of {OBJECTS} objects took {encoded_in:?}"
    );
    assert!(
        decoded_in.as_secs_f64() < BUDGET_SECS,
        "decode of {OBJECTS} objects took {decoded_in:?}"
    );
    println!(
        "10k objects: {} bytes; encode {:?}, decode {:?}",
        bytes.len(),
        encoded_in,
        decoded_in
    );
}

#[test]
fn encoded_size_stays_within_a_sane_envelope() {
    let bytes = encode_page(&big_page()).unwrap();
    // v1 averages well under 500 bytes/object for these fixtures; this
    // catches accidental bloat such as floats serialized as strings.
    assert!(
        bytes.len() < OBJECTS * 500,
        "10k-object page encoded to {} bytes",
        bytes.len()
    );
}
