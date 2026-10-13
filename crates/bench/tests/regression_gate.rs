//! Regression-gate tests for the benchmark harness (E2-T7).
//!
//! A tiny workload verifies the measurement plumbing end to end without
//! being slow in debug builds; handcrafted reports pin the comparison
//! semantics (tolerance band, missing-metric errors, regression exit).

use ink_bench::{
    BenchError, BenchRun, WorkloadConfig, compare_reports, load_report, percentile_ms, write_report,
};
use ink_rendering::SurfaceSize;
use serde_json::json;
use std::time::Duration;

fn tiny_config() -> WorkloadConfig {
    WorkloadConfig {
        seed: 3,
        object_count: 60,
        extent: 100.0,
        extreme: false,
        pan_frames: 4,
        zoom_frames: 4,
        draw_events: 3,
        warmup_frames: 2,
        surface: SurfaceSize::new(640.0, 480.0),
        label: Some("test".into()),
    }
}

#[test]
fn tiny_workload_reports_sane_metrics() {
    let run = BenchRun::run(&tiny_config()).expect("workload runs");
    let metrics = &run.metrics;
    assert_eq!(metrics.pan_times.len(), 4);
    assert_eq!(metrics.zoom_times.len(), 4);
    assert_eq!(metrics.draw_times.len(), 3);
    assert_eq!(metrics.tessellation_times.len(), 11);
    assert_eq!(metrics.input_latencies.len(), 3);

    let report = run.to_json();
    assert_eq!(report["schema"], 1);
    assert_eq!(report["scope"], "cpu-frame-planning");
    assert_eq!(report["workload"]["objects"], 60);
    assert_eq!(report["results"]["frame_time_ms"]["samples"], 11);
    assert_eq!(report["results"]["input_latency_ms"]["samples"], 3);
    for path in [
        ["results", "frame_time_ms", "median"],
        ["results", "frame_time_ms", "p95"],
        ["results", "input_latency_ms", "p95"],
        ["results", "phase_median_ms", "pan"],
    ] {
        let value = report[path[0]][path[1]][path[2]]
            .as_f64()
            .expect("numeric metric");
        assert!(value.is_finite() && value >= 0.0, "{path:?} = {value}");
    }
    assert!(report["results"]["goals"]["frame_time_60fps_met"].is_boolean());
    assert!(report["results"]["goals"]["input_latency_20ms_met"].is_boolean());
}

fn sample_report(median: f64, p95: f64, latency_p95: f64) -> serde_json::Value {
    json!({
        "schema": 1,
        "results": {
            "frame_time_ms": { "median": median, "p95": p95 },
            "input_latency_ms": { "p95": latency_p95 },
        },
    })
}

#[test]
fn comparison_passes_inside_tolerance_and_flags_regressions() {
    let baseline = sample_report(10.0, 12.0, 15.0);

    // 10% worse on every metric, 20% band: passes.
    let close = sample_report(11.0, 13.2, 16.5);
    let comparison = compare_reports(&close, &baseline, 0.2).expect("comparable");
    assert!(comparison.ok, "10% worse must pass a 20% gate");
    assert_eq!(comparison.checks.len(), 3);

    // 50% worse median: fails.
    let regressed = sample_report(15.0, 12.0, 15.0);
    let comparison = compare_reports(&regressed, &baseline, 0.2).expect("comparable");
    assert!(!comparison.ok);
    let failed: Vec<&str> = comparison
        .checks
        .iter()
        .filter(|c| !c.passed)
        .map(|c| c.metric.as_str())
        .collect();
    assert_eq!(failed, vec!["results.frame_time_ms.median"]);

    // Latency p95 regression alone also fails the gate.
    let slow_input = sample_report(10.0, 12.0, 19.0);
    let comparison = compare_reports(&slow_input, &baseline, 0.2).expect("comparable");
    assert!(!comparison.ok);
    assert!(
        comparison
            .checks
            .iter()
            .any(|c| c.metric == "results.input_latency_ms.p95" && !c.passed)
    );
}

#[test]
fn comparison_rejects_mismatched_or_missing_metrics() {
    let baseline = sample_report(10.0, 12.0, 15.0);
    let missing = json!({ "schema": 1, "results": { "frame_time_ms": { "median": 1.0 } } });
    let error = compare_reports(&missing, &baseline, 0.2).unwrap_err();
    assert!(matches!(error, BenchError::Baseline(_)), "got {error:?}");

    let wrong_schema = json!({ "schema": 2, "results": {} });
    let error = compare_reports(&wrong_schema, &baseline, 0.2).unwrap_err();
    assert!(matches!(error, BenchError::Baseline(_)), "got {error:?}");
}

#[test]
fn reports_round_trip_through_disk() {
    let run = BenchRun::run(&tiny_config()).expect("workload runs");
    let report = run.to_json();
    let path = std::env::temp_dir().join(format!("ink-bench-test-{}.json", std::process::id()));
    write_report(&path, &report).expect("write");
    let loaded = load_report(&path).expect("load");
    std::fs::remove_file(&path).expect("cleanup");
    assert_eq!(loaded["schema"], report["schema"]);
    assert_eq!(
        loaded["results"]["frame_time_ms"]["median"],
        report["results"]["frame_time_ms"]["median"]
    );
}

/// Regression: measured medians like `14.091299999999999` used to parse
/// back 1 ULP off (`14.0913`) without serde_json's `float_roundtrip`
/// feature, making `reports_round_trip_through_disk` flake depending on
/// which decimal pattern the timing data happened to produce.
#[test]
fn report_floats_round_trip_bit_exact() {
    let sum = 0.1_f64 + 0.2_f64;
    let report = json!({
        "schema": 1,
        "results": { "frame_time_ms": {
            "median": 14.091_299_999_999_999_f64,
            "p95": sum,
        } },
    });
    let path = std::env::temp_dir().join(format!("ink-bench-float-{}.json", std::process::id()));
    write_report(&path, &report).expect("write");
    let loaded = load_report(&path).expect("load");
    std::fs::remove_file(&path).expect("cleanup");
    assert_eq!(
        loaded["results"]["frame_time_ms"]["median"],
        report["results"]["frame_time_ms"]["median"]
    );
    assert_eq!(
        loaded["results"]["frame_time_ms"]["p95"],
        report["results"]["frame_time_ms"]["p95"]
    );
}

/// Regression (bench-smoke): writing to an `--out` path under a missing
/// directory must work — the CI job writes into the gitignored
/// `benchmarks/results/`, which is absent on a fresh checkout.
#[test]
fn write_report_creates_missing_parent_directories() {
    let root = std::env::temp_dir().join(format!("ink-bench-nested-{}", std::process::id()));
    let path = root.join("results").join("nested").join("report.json");
    write_report(&path, &sample_report(1.0, 2.0, 3.0)).expect("write creates parents");
    let loaded = load_report(&path).expect("load");
    assert_eq!(loaded["schema"], 1);
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// E3-T6.4: the harness executes the extreme-coordinate workload shape in
/// CI. Tiny scale for debug-build speed; the 10k/extreme configuration is
/// pinned by `WorkloadConfig` defaults and the `--extreme` CLI flag.
#[test]
fn extreme_coordinate_workload_runs_through_the_harness() {
    let config = WorkloadConfig {
        extreme: true,
        ..tiny_config()
    };
    let run = BenchRun::run(&config).expect("extreme workload runs");
    let report = run.to_json();
    assert_eq!(report["workload"]["extreme"], true);
    assert_eq!(report["workload"]["objects"], 60);
    assert!(
        report["results"]["frame_time_ms"]["median"]
            .as_f64()
            .is_some_and(|v| v.is_finite()),
        "frame-time median must be recorded"
    );
}

#[test]
fn percentile_ordering_holds_for_phase_samples() {
    let samples: Vec<Duration> = (0..100u64).map(Duration::from_millis).collect();
    let median = percentile_ms(&samples, 0.5);
    let p95 = percentile_ms(&samples, 0.95);
    assert!(median <= p95);
    // Nearest-rank: p50 → rank 50 (index 49), p95 → rank 95 (index 94).
    assert_eq!(median, 49.0);
    assert_eq!(p95, 94.0);
}
