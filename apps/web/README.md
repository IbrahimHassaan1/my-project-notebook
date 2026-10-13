# Inkfinity web demo (`apps/web`)

A browser shell that runs the real Rust engine — no reimplementation — with a
notebook UI: a **library**, a **handwriting canvas** with pen tools and a
**page manager**.

Walkthrough video: [docs/media/web-demo.mp4](../../docs/media/web-demo.mp4)
(library → sketching → pen sheet → page manager → export).

- **Drawing** goes through `ink-tools`' stroke input pipeline (capture →
  smoothing → simplification → fit), exactly as the acceptance tests drive it;
- **pan / pinch-zoom** run the floating-origin `Viewport` from `ink-core`, and
  each gesture coalesces into a single undo step via the state history's
  continuous-recording API (E3-T5);
- **Undo / Redo** replay the real per-page document history;
- **Pages** are real `ink-core` pages; **thumbnails** are planned by the
  engine itself (`ink_demo_thumb`) and painted straight from its triangle
  soup — the grid literally renders what the renderer plans;
- **Export** writes the page as a real `.inkp` file encoded by the INKF codec —
  verify it on the desktop with
  `cargo run -p ink-storage --example inspect_inkp -- <file.inkp>`.

The _Inkfinity Tour_ notebook opens with showcase artwork produced by the E4
toolset (gradient boolean-union blob, dashed stroke, gradient mesh, text);
every other library card opens a blank session.

No build tooling and no wasm-bindgen: `demo.js` talks to the `ink-wasm` C-ABI
surface through flat buffers (triangle soup in surface pixels, straight RGBA).
The host must provide two imports at instantiation:

```js
const imports = { env: {
  ink_host_entropy_fill: (ptr, len) => { /* fill bytes with entropy */ },
  ink_host_now_ms: () => Date.now(),   // epoch milliseconds as an f64
} };
```

## Build the module

```powershell
cargo build -p ink-wasm --target wasm32-unknown-unknown --release
Copy-Item target/wasm32-unknown-unknown/release/ink_wasm.wasm apps/web/demo.wasm
```

## Serve to the tablet (same Wi-Fi)

```powershell
python apps\web\serve.py 8090
# list LAN candidates:
Get-NetIPAddress -AddressFamily IPv4 |
  Where-Object { $_.PrefixOrigin -ne 'WellKnown' } | Select-Object InterfaceAlias, IPAddress
```

Open `http://<PC-LAN-IP>:8090` on the tablet. If it cannot connect, allow
Python through the Windows Defender Firewall (private networks) or add an
inbound rule for the port.

`serve.py` sends `Cache-Control: no-store`, so reloads always pick up a
rebuilt `demo.js` / `demo.wasm` instead of replaying a cached copy. (With a
plain static server, hard-refresh with Ctrl+Shift+R if the page looks stale.)

## Using the demo

- **Library** — pick a notebook card; the purple-spined card opens the
  showcase session, the others open blank pages. The `+` button starts a new
  blank notebook.
- **Canvas** — one finger / stylus draws; two fingers pan + pinch-zoom; mouse
  drag draws and the wheel zooms (desktop testing). The floating toolbar
  switches **Pen** / **Hand** (pan-only), Undo, Redo, and the color dot opens
  the pen sheet.
- **Pen sheet** — Fountain Pen and Highlight colors, a thickness slider
  (0.5–8 mm), and a color wheel (hue ring around a saturation/value
  diamond) with a current-color preview, copyable hex readout,
  complementary swatch, and a persistent color history strip. Four quick
  swatches stay as presets; the pressure-sensitivity toggle sits below.
  Eraser and Scribble-to-Text are visible but disabled (engine work
  tracked separately).
- **Page manager** — the grid icon in the top bar. Thumbnails come from the
  engine; tap to switch, `×` removes (the last page is protected), **Add
  page** appends a blank one.
- **Top bar** — back to the library, share icon = export the current page as
  `.inkp`, `⋮` menu = Reset view / Export.
