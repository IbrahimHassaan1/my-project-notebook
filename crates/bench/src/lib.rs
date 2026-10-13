//! Scripted performance workload runner and regression gate (E2-T7).
//!
//! The harness replays a deterministic, scripted interaction — **pan**,
//! **zoom** and **draw** — over a testkit-generated scene and measures the
//! CPU-side critical path the core owns:
//!
//! - **frame time** — wall time to plan one frame (cull → tessellate →
//!   batch), per phase, reported as median and p95;
//! - **input latency** — wall time from a draw input event (change applied
//!   through the undo/redo system) until the resulting frame plan is ready,
//!   reported as median and p95 (SC-002 proxy);
//! - **tessellation time** — the [`ink_rendering::FrameStats`] breakdown.
//!
//! Scope note: measurements cover CPU frame planning, which is what makes
//! them reproducible on GPU-less CI runners. GPU submit/present time is
//! owned by the shells (see `docs/adr/0002-rendering-backend.md`); results
//! JSON declares `"scope": "cpu-frame-planning"`.
//!
//! Results serialize to a stable JSON schema (version 1) and can be
//! compared against a committed baseline with [`compare_reports`] — the
//! regression gate used locally and by CI.
//!
//! # Reproducibility envelope
//!
//! Consecutive runs on a warmed machine vary ≈1–5% (observed on the dev
//! reference machine over medians and p95 alike), so the default gate band
//! of 20% is comfortably above noise while still catching real regressions.
//! The first workload run after an idle period can read up to ~40% off the
//! steady state (CPU boost/thermal ramp); regenerate baselines and judge
//! gates on a warmed machine — the built-in warm-up frames cover page
//! faults and allocator growth, not minutes-scale clock drift.

use std::path::Path;
use std::time::{Duration, Instant};

use ink_core::testkit::{random_object, random_page};
use ink_core::{NotebookId, Page, Viewport};
use ink_geometry::{Affine, Vec2, XorShift64};
use ink_rendering::{FrameRenderer, SurfaceSize};
use ink_state::{Change, History, HistoryLimits, Transaction};
use serde_json::{Value, json};

/// Errors from workload execution, IO and report handling.
#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    /// A scripted change could not be applied.
    #[error("scripted input failed: {0}")]
    State(#[from] ink_state::StateError),
    /// Reading or writing report files failed.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// A report file is not valid JSON.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    /// A baseline is missing a metric the gate requires.
    #[error("baseline format error: {0}")]
    Baseline(String),
}

/// Workload parameters. [`WorkloadConfig::default`] reproduces the SC-001
/// scale: 10,000 objects, ~3 s of interaction at 60 FPS.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkloadConfig {
    /// Scene seed (deterministic geometry).
    pub seed: u64,
    /// Objects in the scene.
    pub object_count: usize,
    /// World half-extent the objects are generated in.
    pub extent: f64,
    /// Place ~10% of objects at extreme (1e9) coordinates.
    pub extreme: bool,
    /// Pan frames (camera oscillates to keep the scene in view).
    pub pan_frames: usize,
    /// Zoom frames (focal oscillation between 100% and ~200%).
    pub zoom_frames: usize,
    /// Draw events (each adds a stroke-like object and replans).
    pub draw_events: usize,
    /// Untimed warm-up frames.
    pub warmup_frames: usize,
    /// Surface size in pixels.
    pub surface: SurfaceSize,
    /// Optional device label recorded in the report (e.g. `ipad-m2`).
    pub label: Option<String>,
}

impl Default for WorkloadConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            object_count: 10_000,
            extent: 300.0,
            extreme: false,
            pan_frames: 120,
            zoom_frames: 120,
            draw_events: 60,
            warmup_frames: 30,
            surface: SurfaceSize::new(1280.0, 800.0),
            label: None,
        }
    }
}

/// Raw samples from one workload execution.
#[derive(Clone, Debug, Default)]
pub struct BenchMetrics {
    /// Frame-plan wall times per phase.
    pub pan_times: Vec<Duration>,
    /// See [`Self::pan_times`].
    pub zoom_times: Vec<Duration>,
    /// See [`Self::pan_times`].
    pub draw_times: Vec<Duration>,
    /// `FrameStats::tessellation_time` for every measured frame.
    pub tessellation_times: Vec<Duration>,
    /// Input-to-frame-ready wall times for draw events.
    pub input_latencies: Vec<Duration>,
}

/// A finished run: configuration plus samples.
#[derive(Clone, Debug)]
pub struct BenchRun {
    /// The workload that produced the samples.
    pub config: WorkloadConfig,
    /// Measured samples.
    pub metrics: BenchMetrics,
}

impl BenchRun {
    /// Executes the full scripted workload and collects samples.
    fn execute(config: &WorkloadConfig) -> Result<Self, BenchError> {
        let mut page: Page = random_page(
            NotebookId::from_bytes([0xB; 16]),
            config.seed,
            config.object_count,
            config.extent,
            config.extreme,
        );
        page.viewport = Viewport::new(Vec2::ZERO, 1.0);
        let renderer = FrameRenderer::default();
        let surface = config.surface;
        let mut metrics = BenchMetrics::default();
        let expected = config.pan_frames + config.zoom_frames + config.draw_events;
        metrics.pan_times.reserve(config.pan_frames);
        metrics.zoom_times.reserve(config.zoom_frames);
        metrics.draw_times.reserve(config.draw_events);
        metrics.tessellation_times.reserve(expected);
        metrics.input_latencies.reserve(config.draw_events);

        // Warm-up: page faults, allocator growth and CPU frequency ramp.
        for _ in 0..config.warmup_frames {
            let _ = renderer.plan(&page, surface);
        }

        // Phase 1: pan — the camera oscillates every 40 frames so the
        // scene stays overwhelmingly visible (the SC-001 condition).
        for frame in 0..config.pan_frames {
            let direction = if (frame / 40) % 2 == 0 { 1.0 } else { -1.0 };
            page.viewport
                .pan_by_screen_delta(8.0 * direction, 2.0 * direction);
            let (elapsed, tess) = plan_frame(&renderer, &page, surface);
            metrics.pan_times.push(elapsed);
            metrics.tessellation_times.push(tess);
        }

        // Phase 2: zoom — focal zoom about the surface center, 15-frame
        // legs alternating between ~100% and ~200%.
        let anchor = Vec2::new(surface.width * 0.5, surface.height * 0.5);
        for frame in 0..config.zoom_frames {
            let factor = if (frame / 15) % 2 == 0 {
                1.05
            } else {
                1.0 / 1.05
            };
            page.viewport
                .zoom_by_at(factor, anchor, surface.width, surface.height);
            let (elapsed, tess) = plan_frame(&renderer, &page, surface);
            metrics.zoom_times.push(elapsed);
            metrics.tessellation_times.push(tess);
        }

        // Phase 3: draw — each event applies an InsertObject change through
        // the undo/redo system and measures until the frame plan is ready.
        let mut history = History::new(HistoryLimits::default());
        let mut rng = XorShift64::new(config.seed ^ 0xBEEF);
        for event in 0..config.draw_events {
            let input_started = Instant::now();
            let mut object = random_object(
                &mut rng,
                10_000 + event as i64,
                config.extent.min(32.0),
                false,
            );
            let center = page.viewport.center;
            object.transform = Affine::translation(center.x, center.y).compose(&object.transform);
            history.record(
                &mut page,
                Transaction::of("bench.draw", vec![Change::InsertObject { object }]),
            )?;
            let (plan_elapsed, tess) = plan_frame(&renderer, &page, surface);
            metrics.draw_times.push(plan_elapsed);
            metrics.tessellation_times.push(tess);
            metrics.input_latencies.push(input_started.elapsed());
        }

        Ok(Self {
            config: config.clone(),
            metrics,
        })
    }

    /// Runs the scripted workload.
    ///
    /// # Errors
    /// [`BenchError`] when a scripted change cannot be applied.
    pub fn run(config: &WorkloadConfig) -> Result<Self, BenchError> {
        Self::execute(config)
    }

    /// Renders the run as the versioned results JSON.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let m = &self.metrics;
        let mut all_frames: Vec<Duration> = m.pan_times.clone();
        all_frames.extend(&m.zoom_times);
        all_frames.extend(&m.draw_times);
        json!({
            "schema": 1,
            "generated_by": "ink-bench",
            "scope": "cpu-frame-planning",
            "workload": {
                "seed": self.config.seed,
                "objects": self.config.object_count,
                "extent": self.config.extent,
                "extreme": self.config.extreme,
                "pan_frames": self.config.pan_frames,
                "zoom_frames": self.config.zoom_frames,
                "draw_events": self.config.draw_events,
                "surface": [self.config.surface.width, self.config.surface.height],
            },
            "environment": {
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "label": self.config.label,
            },
            "results": {
                "frame_time_ms": {
                    "median": percentile_ms(&all_frames, 0.5),
                    "p95": percentile_ms(&all_frames, 0.95),
                    "samples": all_frames.len(),
                },
                "tessellation_time_ms": {
                    "median": percentile_ms(&m.tessellation_times, 0.5),
                    "p95": percentile_ms(&m.tessellation_times, 0.95),
                },
                "input_latency_ms": {
                    "median": percentile_ms(&m.input_latencies, 0.5),
                    "p95": percentile_ms(&m.input_latencies, 0.95),
                    "samples": m.input_latencies.len(),
                },
                "phase_median_ms": {
                    "pan": percentile_ms(&m.pan_times, 0.5),
                    "zoom": percentile_ms(&m.zoom_times, 0.5),
                    "draw": percentile_ms(&m.draw_times, 0.5),
                },
                "goals": {
                    "frame_time_60fps_met": percentile_ms(&all_frames, 0.5) <= 1_000.0 / 60.0,
                    "input_latency_20ms_met": percentile_ms(&m.input_latencies, 0.95) <= 20.0,
                },
            },
        })
    }
}

fn plan_frame(renderer: &FrameRenderer, page: &Page, surface: SurfaceSize) -> (Duration, Duration) {
    let started = Instant::now();
    let plan = renderer.plan(page, surface);
    (started.elapsed(), plan.stats.tessellation_time)
}

/// Nearest-rank percentile in milliseconds (`p` in `0.0..=1.0`).
#[must_use]
pub fn percentile_ms(samples: &[Duration], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f64> = samples.iter().map(|d| d.as_secs_f64() * 1_000.0).collect();
    sorted.sort_by(f64::total_cmp);
    let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[rank]
}

/// Metric paths compared by the regression gate.
const COMPARED_METRICS: &[&str] = &[
    "results.frame_time_ms.median",
    "results.frame_time_ms.p95",
    "results.input_latency_ms.p95",
];

/// One baseline check.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    /// Metric path that was compared.
    pub metric: String,
    /// Baseline value (ms).
    pub baseline_ms: f64,
    /// Measured value (ms).
    pub actual_ms: f64,
    /// Largest value that still passes (baseline × (1 + tolerance)), ms.
    pub allowed_ms: f64,
    /// Outcome.
    pub passed: bool,
}

/// Combined gate outcome.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// True when every check passed.
    pub ok: bool,
    /// Individual checks in [`COMPARED_METRICS`] order.
    pub checks: Vec<Check>,
}

/// Compares a results report against a baseline; the gate fails when a
/// measured metric exceeds `baseline × (1 + tolerance)`.
///
/// # Errors
/// [`BenchError::Baseline`] when either report is missing a metric or the
/// schemas disagree, [`BenchError::Json`]-level structure problems.
pub fn compare_reports(
    results: &Value,
    baseline: &Value,
    tolerance: f64,
) -> Result<Comparison, BenchError> {
    let result_schema = results["schema"].as_u64();
    let baseline_schema = baseline["schema"].as_u64();
    if result_schema != baseline_schema {
        return Err(BenchError::Baseline(format!(
            "schema mismatch: results {result_schema:?} vs baseline {baseline_schema:?}"
        )));
    }
    let mut checks = Vec::with_capacity(COMPARED_METRICS.len());
    for path in COMPARED_METRICS {
        let baseline_ms = lookup_number(baseline, path)?;
        let actual_ms = lookup_number(results, path)?;
        let allowed_ms = baseline_ms * (1.0 + tolerance);
        checks.push(Check {
            metric: (*path).to_owned(),
            baseline_ms,
            actual_ms,
            allowed_ms,
            passed: actual_ms <= allowed_ms,
        });
    }
    let ok = checks.iter().all(|c| c.passed);
    Ok(Comparison { ok, checks })
}

fn lookup_number(value: &Value, path: &str) -> Result<f64, BenchError> {
    let mut current = value;
    for segment in path.split('.') {
        current = current.get(segment).ok_or_else(|| {
            BenchError::Baseline(format!("missing metric path `{path}` in report"))
        })?;
    }
    current
        .as_f64()
        .ok_or_else(|| BenchError::Baseline(format!("metric `{path}` is not a number")))
}

/// Writes a report as pretty JSON, creating missing parent directories.
///
/// The `--out` path may point into a directory that does not exist yet
/// (e.g. the gitignored `benchmarks/results/` on a fresh checkout).
///
/// # Errors
/// IO or serialization failures.
pub fn write_report(path: &Path, report: &Value) -> Result<(), BenchError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file = std::fs::File::create(path)?;
    serde_json::to_writer_pretty(file, report)?;
    Ok(())
}

/// Loads a JSON report.
///
/// # Errors
/// IO or parse failures.
pub fn load_report(path: &Path) -> Result<Value, BenchError> {
    let file = std::fs::File::open(path)?;
    Ok(serde_json::from_reader(file)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_is_nearest_rank() {
        let samples: Vec<Duration> = [1u64, 2, 3, 4]
            .iter()
            .map(|ms| Duration::from_millis(*ms))
            .collect();
        assert_eq!(percentile_ms(&samples, 0.5), 2.0);
        assert_eq!(percentile_ms(&samples, 0.95), 4.0);
        assert_eq!(percentile_ms(&samples, 0.0), 1.0);
        assert_eq!(percentile_ms(&[], 0.95), 0.0);
    }
}
