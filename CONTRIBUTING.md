# Contributing to Inkfinity

Thanks for helping build Inkfinity. This guide covers environment setup, the
tooling every commit must satisfy, and the branching/review conventions.

## Prerequisites

- Rust stable ≥ 1.85 installed with [rustup](https://rustup.rs).
  `rust-toolchain.toml` pins the required components and targets; rustup
  installs them automatically the first time cargo runs in the repo.
- Git. On Windows, install Git for Windows — hooks execute through its bundled
  `sh`, so no WSL is required.

## Getting started

```console
git clone <repo-url> && cd my-project-notebook
sh tools/hooks/install.sh        # Windows PowerShell: pwsh tools/hooks/install.ps1
cargo build --workspace
cargo test --workspace
```

The install script sets `core.hooksPath=tools/hooks` for this clone, which
activates the tracked pre-commit hook. It is per-clone and safe to re-run.

## Tooling

| Tool | Configuration | Enforced by |
| --- | --- | --- |
| `rustfmt` | `rustfmt.toml` (edition 2024, width 100) | pre-commit hook + CI `lint` (`cargo fmt --all -- --check`) |
| `clippy` | workspace lints in the root `Cargo.toml` | pre-commit hook + CI `lint` (`cargo clippy --workspace --all-targets --all-features -- -D warnings`) |
| Secret scan | `tools/hooks/pre-commit` pattern list (AWS/GitHub/OpenAI/Slack keys, private key blocks, `password = "..."` style assignments) | pre-commit hook |

The pre-commit hook runs all three; a violating commit is blocked locally.
`git commit --no-verify` bypasses the hook but not CI, so use it only in
emergencies. False positives from the secret scanner: add a shell pattern to
`EXEMPT` in `tools/hooks/pre-commit` in the same PR that adds the fixture.

## Branching

- `main` is protected; never push to it directly.
- Spec-driven work: name branches after the spec task, e.g. `001-canvas-viewport`.
- Everything else: `area/short-description` (e.g. `rendering/batch-merge`).
- Keep branches short-lived; rebase on `main` rather than merging it in.

## Commit conventions

Commits follow [Conventional Commits](https://www.conventionalcommits.org/):

```text
feat(rendering): add surface-space tessellation tolerance control
fix(storage): remove orphan page files on open
docs(adr): record rendering backend decision
perf(rendering): return object refs from culler to drop O(n^2) lookup
chore(tooling): extend secret-scan patterns
```

- Types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `chore`, `ci`, `build`.
- Reference the epic/task id in the body when one applies (e.g. `E2-T7`,
  `specs/001` task `T008`).
- Keep commits atomic: one logical change, tests included, each commit green.

## Pull requests

- Use the pull-request template; keep PRs small enough to review in one sitting.
- Every behavior change needs tests; every user-visible change needs docs
  updates (`README`, spec, or an ADR).
- Changes touching `crates/storage`, `crates/state` or the rendering pipeline
  (`crates/rendering`) require a benchmark comparison (see below) and an
  architecture note when the design changes — per `.specify/memory/constitution.md`.
- PRs are **squash-merged**; the PR title becomes the commit subject, so write
  it in Conventional Commits form.

### Branch protection & required checks

Configure the `main` branch in GitHub → Settings → Branches with:

- Require a pull request before merging (≥ 1 approval).
- Require status checks to pass and require branches to be up to date.
- Required checks (names as reported by `.github/workflows/ci.yml`):
  `lint`, `test (ubuntu-latest)`, `test (windows-latest)`, `test (macos-latest)`,
  `ios-check`, `wasm-check`, `bench-smoke`.
- Do not allow force pushes or deletions.

Keep this list in sync with the workflow when jobs are added or renamed.

## Benchmarks & regression gate

- The harness is `ink-bench` (crate `crates/bench`); measurement scope and
  reproducibility notes are in `crates/bench/src/lib.rs`.
- Baselines live in `benchmarks/baselines/` and are **device-class scoped**
  (e.g. `dev-windows-mx130.json`). Never compare across device classes.
- Regression = exit code 3 from `ink-bench compare` (default band 20%). The CI
  `bench-smoke` job runs a small workload and compares against
  `benchmarks/baselines/ci-ubuntu.json` once that baseline is committed.
- When your change intentionally moves performance, regenerate the baseline in
  the same PR and explain why in the PR description.

## Tests

- Unit tests live beside the code (`#[cfg(test)]`); integration tests in
  `crates/*/tests/`; cross-crate acceptance tests in `crates/acceptance`.
- Tests must be deterministic (`ink_core::testkit` generators are seeded) and
  must not require a GPU. GPU tests are `#[ignore]`d and run explicitly with
  `-- --ignored` on a GPU machine.

## Code of conduct

All participation is covered by [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
