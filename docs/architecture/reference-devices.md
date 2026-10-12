# Reference device matrix (E1-T5)

Performance targets for FR-004 / SC-001 / SC-002 are defined **per device
tier**. This reconciles the original three-device list in the spec with the
2026-10-07 clarification (Option D: broad spectrum covering low-end laptops
and mid-tier mobile devices). Adopted 2026-10-12.

## Tiers, devices and OS versions

| Tier | Devices (specific reference) | OS versions | Notes |
| --- | --- | --- | --- |
| **High** | Desktop PC with discrete GPU (NVIDIA RTX 3060 / AMD RX 6600 class or better) | Windows 11 (23H2+) | Full performance targets |
| | MacBook Pro 14"/16" (M1 Pro / M2 Pro or later) | macOS 14+ | |
| | iPad Pro 11"/12.9" (M1 / M2 or later) | iPadOS 17+ | |
| **Mid** | Ultrabook with integrated GPU (Intel Iris Xe / AMD Radeon 660M class or better) | Windows 11 (23H2+) | Degraded targets (below) |
| | MacBook Air (M1 / M2) | macOS 14+ | |
| | iPad Air (M1) or iPad Pro (2018, A12X) | iPadOS 17+ | |
| **Low** | Older laptop with entry GPU (e.g. NVIDIA MX130 class) — current development machine | Windows 10/11 | Baseline-usability targets (below) |
| | iPad (9th gen, A13) | iPadOS 17+ | |

Any additional device used for benchmarks is recorded in the baseline's
`environment.label` (`benchmarks/baselines/`, device-class scoped).

## Pass criteria per tier

Measured with `ink-bench run` at 10,000 objects on a device-native surface
(pan/zoom/draw workload; warmed runs; see the reproducibility envelope in
`crates/bench/src/lib.rs`):

| Tier | Median frame time (SC-001) | p95 input latency (SC-002) | Hard requirements |
| --- | --- | --- | --- |
| **High** | ≤ 16.7 ms (60 FPS) | < 20 ms | No crashes/data loss; gates the v1 performance milestone |
| **Mid** | ≤ 33 ms (30 FPS); 60 FPS target at ≤ 5,000 objects | ≤ 33 ms | Same |
| **Low** | ≤ 66 ms (15 FPS) | ≤ 66 ms | Same; drawing and navigation must remain usable |

Interpretation rules:

- SC-001/SC-002 as written in the spec apply **in full to the high tier**.
- Mid and low tiers use the agreed degraded targets above; they are
  release-blocking per tier once the optimization epic (E6) is complete, and
  are the acceptance bar for device-farm runs (a device passes or fails as a
  member of its tier).
- Regression gating always compares within a tier's device class, never
  across tiers (tolerance band per CONTRIBUTING.md).

## Current status (2026-10-12)

- The measured dev baseline (low tier, MX130, 10,000 curved objects) is
  **243 ms median frame planning** — architecture-validated but ~3.7× above
  the 15 FPS low-tier bar. Closing the gap is scoped to the optimization epic
  (E6) with committed baselines to prove movement (ADR 0002, ADR 0001).
- High- and mid-tier devices have no committed baselines yet; capture them
  with `ink-bench run --label <device>` when the hardware is available
  (device-farm integration is part of E2-T7.4 follow-up work).
