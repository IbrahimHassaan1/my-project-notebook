# `apps/` — platform shells

This directory will hold the thin per-platform application shells that embed
the Rust core (`crates/`), per [ADR 0001](../docs/adr/0001-technology-stack.md):

| Planned app | Framework | Epic |
| --- | --- | --- |
| Windows desktop shell | native Windows app embedding the core | shell epic (after E9 device bring-up) |
| macOS / iPadOS shell | SwiftUI app embedding the core (Metal via wgpu) | shell epic |
| Web shell | TypeScript app over the `ink-wasm` C-ABI entry crate | shell epic |

Until the shells land, CI cross-compiles the shared core for the target
platforms (`.github/workflows/ci.yml`: `ios-check`, `wasm-check`).

Do not add platform code here yet; the core platform epics (E1/E2) must stay
shell-agnostic.
