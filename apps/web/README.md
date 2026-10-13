# Inkfinity web demo (`apps/web`)

A minimal browser shell that runs the real Rust engine on a tablet:

- **Drawing** goes through `ink-tools`' stroke input pipeline (capture →
  smoothing → simplification → fit), exactly as the acceptance tests drive it;
- **pan / pinch-zoom** run the floating-origin `Viewport` from `ink-core`, and
  each gesture coalesces into a single undo step via the state history's
  continuous-recording API (E3-T5);
- **Undo / Redo** replay the real document history;
- **Export** writes the page as a real `.inkp` file encoded by the INKF codec —
  verify it on the desktop with
  `cargo run -p ink-storage --example inspect_inkp -- <file.inkp>`.

The page opens with showcase artwork produced by the E4 toolset (gradient
boolean-union blob, dashed stroke, gradient mesh, text).

No build tooling and no wasm-bindgen: `demo.js` talks to the `ink-wasm` C-ABI
surface through flat buffers (triangle soup in surface pixels, straight RGBA).

## Build the module

```powershell
cargo build -p ink-wasm --target wasm32-unknown-unknown --release
Copy-Item target/wasm32-unknown-unknown/release/ink_wasm.wasm apps/web/demo.wasm
```

## Serve to the tablet (same Wi-Fi)

```powershell
python -m http.server 8090 --bind 0.0.0.0 --directory apps/web
# list LAN candidates:
Get-NetIPAddress -AddressFamily IPv4 |
  Where-Object { $_.PrefixOrigin -ne 'WellKnown' } | Select-Object InterfaceAlias, IPAddress
```

Open `http://<PC-LAN-IP>:8090` on the tablet. If it cannot connect, allow
Python through the Windows Defender Firewall (private networks) or add an
inbound rule for the port.

Controls: one finger / stylus draws; two fingers pan + pinch-zoom; header
buttons Undo, Redo, Reset view, Export. Mouse drag and wheel zoom work for
desktop testing.
