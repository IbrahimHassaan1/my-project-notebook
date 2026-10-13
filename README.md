# Inkfinity — Infinite Drawing Notebook

An infinite, vector-based notebook that combines free sketching with
professional vector tools on one unbounded canvas: notebooks, sections and
pages-as-viewports, with export to SVG/PDF/PNG. Built around a shared **Rust
core** with thin per-platform shells and a browser (WebAssembly) target — see
[ADR 0001](docs/adr/0001-technology-stack.md).

**Status:** pre-alpha. The shared core platform is in place (geometry, storage,
undo/redo, rendering scaffold, benchmark harness); platform shells and editor
features land in later epics. Product spec:
[specs/001-infinite-drawing-notebook/spec.md](specs/001-infinite-drawing-notebook/spec.md).

## Demo

<video src="docs/media/web-demo.mp4" controls muted loop playsinline width="720"></video>

The [web demo](apps/web/README.md) running the real Rust engine in the browser:
notebook library, sketching through the stroke pipeline, the pen sheet,
engine-planned page thumbnails and `.inkp` export. If the embed does not play,
open [docs/media/web-demo.mp4](docs/media/web-demo.mp4) directly.

### Update — reference-style color wheel

<video src="docs/media/color-wheel-update.mp4" controls muted loop playsinline width="720"></video>

The pen sheet picker [grew a proper color wheel](apps/web/README.md): a hue ring
around a saturation/value diamond with a current-color preview, copyable hex,
a complementary swatch, and a persistent color history. If the embed does not
play, open [docs/media/color-wheel-update.mp4](docs/media/color-wheel-update.mp4)
directly.

## Platforms

| Platform | Rust target | Status |
| --- | --- | --- |
| Windows desktop | `x86_64-pc-windows-msvc` | core platform ready; shell app pending |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | core platform ready; shell app pending |
| iPadOS | `aarch64-apple-ios` | core cross-compiles in CI; app pending |
| Web (browser) | `wasm32-unknown-unknown` | WASM entry crate ready; shell pending |

Performance targets (60 FPS and <20 ms input latency at 10,000 objects) and the
tiered reference-device matrix are defined in
[docs/architecture/reference-devices.md](docs/architecture/reference-devices.md).

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/` | Rust workspace: `geometry`, `core`, `storage`, `state`, `rendering`, `bench`, `wasm`, `acceptance` |
| `apps/` | Per-platform shell applications (land with the shell epics) |
| `tools/` | Developer tooling, including the git hooks (`tools/hooks/`) |
| `benchmarks/baselines/` | Committed benchmark baselines per device class |
| `benchmarks/results/` | Local/CI benchmark outputs (git-ignored) |
| `docs/adr/` | Architecture decision records |
| `docs/architecture/` | Format and device-matrix documents |
| `specs/` | Spec-driven delivery artifacts (spec, plan, tasks, contracts) |

## Requirements

- Rust stable ≥ 1.85 via [rustup](https://rustup.rs). `rust-toolchain.toml`
  pins the components (`rustfmt`, `clippy`) and the `wasm32-unknown-unknown`
  target; rustup installs them automatically on first use.
- Git. On Windows, Git for Windows (hooks run through its bundled `sh`).
- Optional: a GPU for the `#[ignore]`d wgpu smoke test.

## Build and test

```console
# one-time per clone: enable the pre-commit hook (fmt + clippy + secret scan)
sh tools/hooks/install.sh          # Windows: pwsh tools/hooks/install.ps1

cargo build --workspace            # build everything
cargo test --workspace             # unit + integration tests (no GPU needed)
cargo test --workspace --all-features   # also compiles the wgpu backend
cargo check -p ink-wasm --target wasm32-unknown-unknown
cargo check -p ink-geometry -p ink-core -p ink-storage -p ink-state -p ink-rendering --target aarch64-apple-ios
```

The GPU smoke test (renders a triangle through the real graphics API) is
ignored by default: `cargo test -p ink-rendering --features wgpu --lib -- --ignored`.

## Benchmarks

```console
# run the scripted pan/zoom/draw workload and write a report
cargo run -p ink-bench --release -- run --objects 10000 --label my-device --out benchmarks/results/report.json

# compare against a committed baseline (exit code 3 = regression)
cargo run -p ink-bench --release -- compare --baseline benchmarks/baselines/dev-windows-mx130.json --results benchmarks/results/report.json
```

Measurement scope, JSON schema and the reproducibility envelope are documented
in `crates/bench/src/lib.rs`; CI integration rules in
[CONTRIBUTING.md](CONTRIBUTING.md#benchmarks--regression-gate).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) — environment setup, tooling, branching,
commit and review conventions, and the required CI checks. The
[code of conduct](CODE_OF_CONDUCT.md) applies to all project spaces.

## License

Proprietary; not yet licensed for distribution (`UNLICENSED` in the workspace
manifest). Licensing will be decided before any public release.
