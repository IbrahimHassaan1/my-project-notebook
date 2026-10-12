## What & why

<!-- One paragraph: the problem this PR solves and the chosen approach. -->

## Spec traceability

<!-- e.g. E1-T1 / specs task T001 / ADR 0001; write "n/a" for pure chores. -->

## Checklist

- [ ] Pre-commit hook ran (fmt + clippy + secret scan) or the same commands were run manually: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [ ] `cargo test --workspace` passes; new behavior is covered by tests
- [ ] Docs updated (README / spec / ADR) where behavior or interfaces changed
- [ ] No new `[NEEDS CLARIFICATION]` markers introduced under `specs/`
- [ ] Performance-sensitive change? Ran `ink-bench compare` against a matched device-class baseline and attached the numbers below (otherwise "n/a")

## Benchmark evidence

<!-- Required for changes touching crates/storage, crates/state or crates/rendering.
     Include: device/OS, baseline path, median + p95 before/after, gate exit code. -->

n/a
