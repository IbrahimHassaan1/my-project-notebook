//! `ink-bench` — scripted performance workload runner and regression gate
//! (E2-T7). See `--help` for usage; see the crate docs in `lib.rs` for the
//! measurement scope and JSON schema.
//!
//! Exit codes: `0` success, `1` runtime error (IO/JSON/workload), `2` CLI
//! usage error (clap), `3` benchmark regression detected.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use ink_bench::{BenchRun, WorkloadConfig, compare_reports, load_report, write_report};
use ink_rendering::SurfaceSize;

#[derive(Parser)]
#[command(
    name = "ink-bench",
    about = "Scripted pan/zoom/draw workload runner with baseline regression gate (E2-T7).",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs the scripted workload and reports median/p95 metrics.
    Run(RunArgs),
    /// Compares a results report against a baseline (regression gate).
    Compare(CompareArgs),
}

#[derive(Args)]
struct RunArgs {
    /// Objects in the generated scene.
    #[arg(long, default_value_t = 10_000)]
    objects: usize,
    /// World half-extent of the scene.
    #[arg(long, default_value_t = 300.0)]
    extent: f64,
    /// Place ~10% of objects at extreme (1e9) coordinates.
    #[arg(long)]
    extreme: bool,
    /// Pan frames.
    #[arg(long, default_value_t = 120)]
    pan_frames: usize,
    /// Zoom frames.
    #[arg(long, default_value_t = 120)]
    zoom_frames: usize,
    /// Draw events (input latency samples).
    #[arg(long, default_value_t = 60)]
    draw_events: usize,
    /// Untimed warm-up frames.
    #[arg(long, default_value_t = 30)]
    warmup: usize,
    /// Deterministic scene seed.
    #[arg(long, default_value_t = 7)]
    seed: u64,
    /// Surface size as WIDTHxHEIGHT pixels.
    #[arg(long, default_value = "1280x800", value_parser = parse_surface)]
    surface: SurfaceSize,
    /// Device label recorded in the report (e.g. `ipad-m2`, `ci-ubuntu`).
    #[arg(long)]
    label: Option<String>,
    /// Writes the results JSON to this path.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Baseline JSON to compare against after the run (exit code 3 on
    /// regression).
    #[arg(long)]
    baseline: Option<PathBuf>,
    /// Allowed regression band for the gate (0.2 = 20%).
    #[arg(long, default_value_t = 0.2)]
    tolerance: f64,
}

#[derive(Args)]
struct CompareArgs {
    /// Baseline report (reference numbers).
    #[arg(long)]
    baseline: PathBuf,
    /// Results report to check.
    #[arg(long)]
    results: PathBuf,
    /// Allowed regression band (0.2 = 20%).
    #[arg(long, default_value_t = 0.2)]
    tolerance: f64,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Run(args) => execute_run(args),
        Command::Compare(args) => execute_compare(&args),
    }
}

fn execute_run(args: RunArgs) -> ExitCode {
    let config = WorkloadConfig {
        seed: args.seed,
        object_count: args.objects,
        extent: args.extent,
        extreme: args.extreme,
        pan_frames: args.pan_frames,
        zoom_frames: args.zoom_frames,
        draw_events: args.draw_events,
        warmup_frames: args.warmup,
        surface: args.surface,
        label: args.label.clone(),
    };
    let run = match BenchRun::run(&config) {
        Ok(run) => run,
        Err(error) => {
            eprintln!("ink-bench: {error}");
            return ExitCode::FAILURE;
        }
    };
    let report = run.to_json();
    print_summary(&report);

    if let Some(path) = &args.out {
        if let Err(error) = write_report(path, &report) {
            eprintln!("ink-bench: writing {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
        println!("\nResults written to {}", path.display());
    }

    if let Some(path) = &args.baseline {
        let baseline = match load_report(path) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("ink-bench: reading {}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        match compare_reports(&report, &baseline, args.tolerance) {
            Ok(comparison) => return report_comparison(&comparison),
            Err(error) => {
                eprintln!("ink-bench: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

fn execute_compare(args: &CompareArgs) -> ExitCode {
    let results = match load_report(&args.results) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("ink-bench: reading {}: {error}", args.results.display());
            return ExitCode::FAILURE;
        }
    };
    let baseline = match load_report(&args.baseline) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("ink-bench: reading {}: {error}", args.baseline.display());
            return ExitCode::FAILURE;
        }
    };
    match compare_reports(&results, &baseline, args.tolerance) {
        Ok(comparison) => report_comparison(&comparison),
        Err(error) => {
            eprintln!("ink-bench: {error}");
            ExitCode::FAILURE
        }
    }
}

fn report_comparison(comparison: &ink_bench::Comparison) -> ExitCode {
    println!("\nRegression gate (baseline vs measured):");
    for check in &comparison.checks {
        let status = if check.passed { "PASS" } else { "FAIL" };
        println!(
            "  [{status}] {:<34} baseline {:>8.2} ms  measured {:>8.2} ms  allowed {:>8.2} ms",
            check.metric, check.baseline_ms, check.actual_ms, check.allowed_ms
        );
    }
    if comparison.ok {
        println!("Regression gate: PASS");
        ExitCode::SUCCESS
    } else {
        println!("Regression gate: FAIL — performance regression detected");
        ExitCode::from(3)
    }
}

fn print_summary(report: &serde_json::Value) {
    let r = &report["results"];
    let w = &report["workload"];
    println!(
        "ink-bench: {} objects, seed {}, surface {:.0}x{:.0}, scope {}",
        w["objects"], w["seed"], w["surface"][0], w["surface"][1], report["scope"]
    );
    println!(
        "  frame time      median {:>8.2} ms   p95 {:>8.2} ms   ({} samples)",
        r["frame_time_ms"]["median"], r["frame_time_ms"]["p95"], r["frame_time_ms"]["samples"]
    );
    println!(
        "  tessellation    median {:>8.2} ms   p95 {:>8.2} ms",
        r["tessellation_time_ms"]["median"], r["tessellation_time_ms"]["p95"]
    );
    println!(
        "  input latency   median {:>8.2} ms   p95 {:>8.2} ms   ({} samples)",
        r["input_latency_ms"]["median"],
        r["input_latency_ms"]["p95"],
        r["input_latency_ms"]["samples"]
    );
    println!(
        "  phase medians   pan {:>8.2} ms   zoom {:>8.2} ms   draw {:>8.2} ms",
        r["phase_median_ms"]["pan"], r["phase_median_ms"]["zoom"], r["phase_median_ms"]["draw"]
    );
    println!(
        "  goals           60 FPS: {}   20 ms input latency: {}",
        pass_fail(r["goals"]["frame_time_60fps_met"].as_bool()),
        pass_fail(r["goals"]["input_latency_20ms_met"].as_bool())
    );
}

fn pass_fail(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "met",
        Some(false) => "not met",
        None => "unknown",
    }
}

fn parse_surface(text: &str) -> Result<SurfaceSize, String> {
    let (w, h) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WIDTHxHEIGHT, got `{text}`"))?;
    let width: f64 = w.trim().parse().map_err(|_| format!("bad width `{w}`"))?;
    let height: f64 = h.trim().parse().map_err(|_| format!("bad height `{h}`"))?;
    if width <= 0.0 || height <= 0.0 {
        return Err("surface dimensions must be positive".into());
    }
    Ok(SurfaceSize::new(width, height))
}
