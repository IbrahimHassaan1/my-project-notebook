"use strict";

// Inkfinity notebook shell (apps/web). Loads the Rust engine compiled for
// wasm32 (`demo.wasm`, built from `crates/wasm`; see README.md) and drives it
// through the `ink_demo_*` C-ABI. One session owns a stack of pages, each
// page with its own undo history:
//   - library / canvas / pages are the three views of the notebook mock,
//   - one finger / stylus draws through the real stroke input pipeline,
//   - two fingers (or the pan tool) move the floating-origin camera,
//   - the cream ruled paper is a CSS layer synced to the real camera through
//     `ink_demo_camera_*`, so panning and zooming feel like moving paper,
//   - the pen bottom sheet feeds `ink_demo_set_pen`,
//   - page thumbnails are planned by the engine (`ink_demo_thumb`) and
//     painted here as 2D-canvas triangles,
//   - export writes the active page as a real `.inkp` file.
// The main frame arrives as a flat triangle soup in surface pixels with
// straight RGBA vertex colors; this file only uploads it to WebGL.

(async function main() {
  // ---- Elements.
  const $ = (id) => document.getElementById(id);
  const glCanvas = $("gl");
  const overlay = $("overlay");
  const paper = $("paper");
  const marginLine = $("margin-line");
  const toastEl = $("toast");
  const views = {
    library: $("view-library"),
    canvas: $("view-canvas"),
    pages: $("view-pages"),
  };
  const notebookGrid = $("notebook-grid");
  const searchInput = $("search");
  const nbTitle = $("nb-title");
  const pageSubtitle = $("page-subtitle");
  const pagesCount = $("pages-count");
  const pageGrid = $("page-grid");
  const undoBtn = $("act-undo");
  const redoBtn = $("act-redo");
  const colorDot = $("color-dot");
  const penSheet = $("pen-sheet");
  const sheetScrim = $("sheet-scrim");
  const menuPop = $("menu-pop");
  const toolPen = $("tool-pen");
  const toolHand = $("tool-hand");
  const sizeInput = $("pen-size");
  const sizeOut = $("pen-size-out");
  const chipPen = $("chip-pen");
  const chipHighlight = $("chip-highlight");
  const pressureInput = $("pressure");
  const wheelCanvas = $("color-wheel");
  const wheelCtx = wheelCanvas.getContext("2d");
  const colorPreview = $("color-preview");
  const hexReadout = $("hex-readout");
  const compSwatch = $("comp-swatch");
  const historyWrap = $("history-wrap");
  const historyRow = $("color-history");

  // ---- State.
  let wasm = null;
  let ready = false;      // wasm instantiated
  let inited = false;     // a wasm session exists
  let session = null;     // name of the open notebook
  let vertexCount = 0;    // triangles currently uploaded to WebGL
  let tool = "pen";       // "pen" | "hand"
  let mode = "idle";      // "draw" | "pan" | "gesture" | "idle"
  const pointers = new Map();
  let samples = [];
  let lastMidpoint = null;
  let lastDistance = 0;
  let wheelSealTimer = 0;
  let toastTimer = 0;
  let hintShown = false;

  // Paper decoration: world-space pitch of the ruled lines and the world x
  // of the red margin, so the paper moves with the camera.
  const RULING = 32;
  const MARGIN_X = -260;

  // Pen state; `applyPen` pushes it into the engine.
  const pen = { swatch: "#1A62B4", width: 2.5, mode: "pen", pressure: true };
  const HIGHLIGHT = { color: "#F6C445", alpha: 96 };

  const activeColor = () => (pen.mode === "highlight" ? HIGHLIGHT.color : pen.swatch);
  const appliedWidth = () => (pen.mode === "highlight" ? Math.max(8, pen.width * 2) : pen.width);
  const dpr = () => window.devicePixelRatio || 1;
  const mod = (value, period) => ((value % period) + period) % period;

  function hexToRgb(hex) {
    const value = parseInt(hex.slice(1), 16);
    return { r: (value >> 16) & 255, g: (value >> 8) & 255, b: value & 255 };
  }

  function toast(message) {
    toastEl.textContent = message;
    toastEl.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toastEl.classList.remove("show"), 2400);
  }

  // ---- The wasm module (the core expects two host imports: entropy for
  // UUIDs and a wall clock, because wasm32 has neither in std).
  const imports = {
    env: {
      ink_host_entropy_fill(dest, len) {
        const view = new Uint8Array(wasm.memory.buffer, dest, len);
        view.set(crypto.getRandomValues(new Uint8Array(len)));
        return 0;
      },
      ink_host_now_ms: () => Date.now(),
    },
  };
  try {
    const fetched = await fetch("demo.wasm", { cache: "no-store" });
    if (!fetched.ok) throw new Error(`demo.wasm: HTTP ${fetched.status}`);
    const result = await WebAssembly.instantiate(await fetched.arrayBuffer(), imports);
    wasm = result.instance.exports;
    ready = true;
  } catch (error) {
    console.error(error);
    toast("Could not load the engine (demo.wasm)");
  }

  // ---- WebGL: one shader, surface-pixel positions -> clip space. The
  // canvas is transparent so the CSS paper shows through.
  let gl = null;
  let program = null;
  let positionLoc = 0;
  let colorLoc = 0;
  let surfaceLoc = null;
  let vbo = null;
  try {
    gl = glCanvas.getContext("webgl", { antialias: true, alpha: true });
    if (!gl) throw new Error("WebGL unavailable");
    const compile = (type, source) => {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        throw new Error(gl.getShaderInfoLog(shader));
      }
      return shader;
    };
    program = gl.createProgram();
    gl.attachShader(program, compile(gl.VERTEX_SHADER, `
      attribute vec2 a_position;
      attribute vec4 a_color;
      uniform vec2 u_surface;
      varying vec4 v_color;
      void main() {
        v_color = a_color;
        gl_Position = vec4(
          a_position.x / u_surface.x * 2.0 - 1.0,
          1.0 - a_position.y / u_surface.y * 2.0,
          0.0, 1.0);
      }`));
    gl.attachShader(program, compile(gl.FRAGMENT_SHADER, `
      precision mediump float;
      varying vec4 v_color;
      void main() { gl_FragColor = v_color; }`));
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      throw new Error(gl.getProgramInfoLog(program));
    }
    gl.useProgram(program);
    positionLoc = gl.getAttribLocation(program, "a_position");
    colorLoc = gl.getAttribLocation(program, "a_color");
    surfaceLoc = gl.getUniformLocation(program, "u_surface");
    vbo = gl.createBuffer();
    gl.enable(gl.BLEND);
    gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.clearColor(0, 0, 0, 0);
  } catch (error) {
    console.error(error);
    toast("WebGL unavailable — drawing is disabled");
  }

  const overlayCtx = overlay.getContext("2d");

  // ---- Surface bookkeeping.
  function surfaceSize() {
    const scale = dpr();
    return {
      w: Math.max(1, Math.round(window.innerWidth * scale)),
      h: Math.max(1, Math.round(window.innerHeight * scale)),
    };
  }

  function sizeCanvases() {
    const { w, h } = surfaceSize();
    if (glCanvas.width !== w || glCanvas.height !== h) {
      glCanvas.width = w;
      glCanvas.height = h;
      overlay.width = w;
      overlay.height = h;
    }
  }

  // ---- Views.
  function showView(name) {
    for (const [key, element] of Object.entries(views)) element.hidden = key !== name;
    if (name !== "canvas") {
      closeSheet();
      menuPop.hidden = true;
    }
    if (name === "pages") renderPages();
    if (name === "canvas") syncPaper();
  }

  // ---- Library.
  const NOTEBOOKS = [
    { name: "Inkfinity Tour", note: "Toolset showcase", kind: "tour", cover: "tour" },
    { name: "Field Notes", note: "1 page", kind: "blank", cover: "brown" },
    { name: "Sketchbook", note: "1 page", kind: "blank", cover: "teal" },
    { name: "Ideas", note: "1 page", kind: "blank", cover: "green" },
    { name: "Journal", note: "1 page", kind: "blank", cover: "red" },
    { name: "Archive", note: "1 page", kind: "blank", cover: "slate" },
  ];

  function renderLibrary(filter) {
    const query = (filter || "").trim().toLowerCase();
    notebookGrid.replaceChildren();
    for (const book of NOTEBOOKS) {
      if (query && !book.name.toLowerCase().includes(query)) continue;
      const card = document.createElement("button");
      card.className = "notebook-card";
      card.dataset.cover = book.cover;
      const cover = document.createElement("span");
      cover.className = "cover";
      const plate = document.createElement("span");
      plate.className = "plate";
      const title = document.createElement("strong");
      title.textContent = book.name;
      const note = document.createElement("em");
      note.textContent = book.note;
      plate.append(title, note);
      card.append(cover, plate);
      card.addEventListener("click", () => openNotebook(book.name, book.kind));
      notebookGrid.appendChild(card);
    }
  }

  searchInput.addEventListener("input", () => renderLibrary(searchInput.value));
  $("new-notebook").addEventListener("click", () => openNotebook("Untitled notebook", "blank"));

  // ---- Session lifecycle.
  function openNotebook(name, kind) {
    if (!ready) {
      toast("The engine is still loading…");
      return;
    }
    if (session !== name) {
      sizeCanvases();
      const { w, h } = surfaceSize();
      if (kind === "tour") wasm.ink_demo_init(w, h);
      else wasm.ink_demo_init_blank(w, h);
      inited = true;
      session = name;
      samples = [];
      clearOverlay();
      applyPen();
      uploadFrame();
      draw();
      if (!hintShown) {
        hintShown = true;
        toast("One finger draws · two fingers pan & zoom");
      }
    }
    showView("canvas");
    refreshChrome();
    syncPaper();
    uploadFrame();
    draw();
  }

  // ---- Frame upload: header ([vertex_count][triangle_count]) + soup.
  function uploadFrame() {
    if (!ready || !inited || !gl) return;
    const pointer = wasm.ink_demo_frame();
    if (!pointer) {
      vertexCount = 0;
      return;
    }
    const header = new Uint32Array(wasm.memory.buffer, pointer, 2);
    vertexCount = header[0];
    const data = new Float32Array(wasm.memory.buffer, pointer + 8, vertexCount * 6);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.DYNAMIC_DRAW);
  }

  function draw() {
    if (!gl) return;
    const width = glCanvas.width;
    const height = glCanvas.height;
    gl.viewport(0, 0, width, height);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (!vertexCount) return;
    gl.useProgram(program);
    gl.uniform2f(surfaceLoc, width, height);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.enableVertexAttribArray(positionLoc);
    gl.vertexAttribPointer(positionLoc, 2, gl.FLOAT, false, 24, 0);
    gl.enableVertexAttribArray(colorLoc);
    gl.vertexAttribPointer(colorLoc, 4, gl.FLOAT, false, 24, 8);
    gl.drawArrays(gl.TRIANGLES, 0, vertexCount);
  }

  // ---- Paper: ruled lines + margin line follow the real camera
  // (`world = (screen - surface / 2) / zoom + center`).
  function syncPaper() {
    if (!ready || !inited) return;
    const zoom = wasm.ink_demo_camera_zoom();
    const cx = wasm.ink_demo_camera_x();
    const cy = wasm.ink_demo_camera_y();
    const scale = dpr();
    const w = glCanvas.clientWidth || window.innerWidth;
    const h = glCanvas.clientHeight || window.innerHeight;

    const pitch = (RULING * zoom) / scale;
    if (pitch >= 6) {
      const y0 = h / 2 - (cy * zoom) / scale;
      paper.style.backgroundImage =
        "linear-gradient(to bottom, #E4E1D8 0 1px, transparent 1px)";
      paper.style.backgroundSize = `100% ${pitch.toFixed(2)}px`;
      paper.style.backgroundPosition = `0 ${mod(y0, pitch).toFixed(2)}px`;
    } else {
      paper.style.backgroundImage = "none";
    }

    const margin = w / 2 + ((MARGIN_X - cx) * zoom) / scale;
    if (margin > -4 && margin < w + 4) {
      marginLine.hidden = false;
      marginLine.style.left = `${margin.toFixed(1)}px`;
    } else {
      marginLine.hidden = true;
    }
  }

  // ---- Chrome (title, subtitle, toolbar, color dot).
  function refreshChrome() {
    colorDot.style.setProperty("--dot", activeColor());
    updateColorMeta();
    if (!ready || !inited) return;
    const count = wasm.ink_demo_page_count();
    const active = wasm.ink_demo_active_page();
    nbTitle.textContent = session || "Notebook";
    pageSubtitle.textContent = `Page ${active + 1} of ${count}`;
    undoBtn.disabled = !wasm.ink_demo_can_undo();
    redoBtn.disabled = !wasm.ink_demo_can_redo();
  }

  function afterCameraChange() {
    uploadFrame();
    draw();
    syncPaper();
    refreshChrome();
  }

  // ---- Pen settings.
  function applyPen() {
    if (!ready || !inited) return;
    const { r, g, b } = hexToRgb(activeColor());
    const alpha = pen.mode === "highlight" ? HIGHLIGHT.alpha : 255;
    wasm.ink_demo_set_pen(r, g, b, alpha, appliedWidth());
    refreshChrome();
  }

  function markSwatches(selected) {
    for (const element of document.querySelectorAll(".swatch[data-color]")) {
      element.classList.toggle("active", element.dataset.color.toUpperCase() === selected.toUpperCase());
    }
  }

  for (const element of document.querySelectorAll(".swatch[data-color]")) {
    element.addEventListener("click", () => pickColor(element.dataset.color));
  }

  // ---- Color wheel: hue ring around an exact saturation/value square,
  // drawn on a small 2D canvas and driven by pointer events (mouse + touch).
  const WHEEL_SIZE = 168;     // CSS box, square
  const WHEEL_RING_OUT = 80;  // hue ring outer radius
  const WHEEL_RING_IN = 56;   // hue ring inner radius (thick ring)
  const WHEEL_DIAMOND_R = 52; // SV diamond corner radius
  let wheelHue = 210;         // default blue (#1A62B4 ≈ 212°)
  let wheelSat = 0.86;
  let wheelVal = 0.71;
  let wheelUsed = false;

  function clamp01(value) {
    return Math.min(1, Math.max(0, value));
  }

  function rgbToHsv({ r, g, b }) {
    r /= 255;
    g /= 255;
    b /= 255;
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    const d = max - min;
    let h = 0;
    if (d > 0) {
      if (max === r) h = ((g - b) / d) % 6;
      else if (max === g) h = (b - r) / d + 2;
      else h = (r - g) / d + 4;
      h *= 60;
      if (h < 0) h += 360;
    }
    return { h, s: max === 0 ? 0 : d / max, v: max };
  }

  function hsvToRgb(h, s, v) {
    const c = v * s;
    const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
    const m = v - c;
    let r = 0;
    let g = 0;
    let b = 0;
    if (h < 60) [r, g, b] = [c, x, 0];
    else if (h < 120) [r, g, b] = [x, c, 0];
    else if (h < 180) [r, g, b] = [0, c, x];
    else if (h < 240) [r, g, b] = [0, x, c];
    else if (h < 300) [r, g, b] = [x, 0, c];
    else [r, g, b] = [c, 0, x];
    return {
      r: Math.round((r + m) * 255),
      g: Math.round((g + m) * 255),
      b: Math.round((b + m) * 255),
    };
  }

  function hsvToHex(h, s, v) {
    const { r, g, b } = hsvToRgb(h, s, v);
    const hex = (n) => n.toString(16).padStart(2, "0");
    return `#${hex(r)}${hex(g)}${hex(b)}`.toUpperCase();
  }

  function drawWheel() {
    const scale = Math.min(2, window.devicePixelRatio || 1);
    const backing = WHEEL_SIZE * scale;
    if (wheelCanvas.width !== backing) {
      wheelCanvas.width = backing;
      wheelCanvas.height = backing;
    }
    const ctx = wheelCtx;
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    ctx.clearRect(0, 0, WHEEL_SIZE, WHEEL_SIZE);
    const c = WHEEL_SIZE / 2;

    // Dark disc behind the diamond, like the reference picker.
    ctx.beginPath();
    ctx.arc(c, c, WHEEL_RING_IN - 2, 0, Math.PI * 2);
    ctx.fillStyle = "#101114";
    ctx.fill();

    // Hue ring: one short arc per degree — smooth wheel without gradients.
    ctx.lineWidth = WHEEL_RING_OUT - WHEEL_RING_IN;
    for (let hue = 0; hue < 360; hue += 1) {
      ctx.beginPath();
      ctx.strokeStyle = `hsl(${hue}, 100%, 50%)`;
      ctx.arc(c, c, (WHEEL_RING_IN + WHEEL_RING_OUT) / 2, (hue - 0.75) * Math.PI / 180, (hue + 1.5) * Math.PI / 180);
      ctx.stroke();
    }

    // SV diamond: the exact HSV square rotated 45° — right corner is the
    // vivid hue, top white, bottom black. Pixels outside stay transparent
    // so the dark disc shows through.
    const box = WHEEL_DIAMOND_R * 2;
    const image = ctx.createImageData(box, box);
    for (let py = 0; py < box; py += 1) {
      const dy = py - WHEEL_DIAMOND_R + 0.5;
      for (let px = 0; px < box; px += 1) {
        const dx = px - WHEEL_DIAMOND_R + 0.5;
        const offset = (py * box + px) * 4;
        if (Math.abs(dx) + Math.abs(dy) > WHEEL_DIAMOND_R) continue;
        const u = (dx / WHEEL_DIAMOND_R + 1) / 2;
        const w = (dy / WHEEL_DIAMOND_R + 1) / 2;
        const { r, g, b } = hsvToRgb(wheelHue, clamp01(u + w - 0.5), clamp01(u - w + 0.5));
        image.data[offset] = r;
        image.data[offset + 1] = g;
        image.data[offset + 2] = b;
        image.data[offset + 3] = 255;
      }
    }
    const stage = document.createElement("canvas");
    stage.width = box;
    stage.height = box;
    stage.getContext("2d").putImageData(image, 0, 0);
    ctx.drawImage(stage, c - WHEEL_DIAMOND_R, c - WHEEL_DIAMOND_R, box, box);

    // Markers: hue marker on the ring, filled with the pure hue; SV marker
    // on the diamond, filled with the current color. Both white-ringed.
    const ringR = (WHEEL_RING_IN + WHEEL_RING_OUT) / 2;
    const hueRad = (wheelHue * Math.PI) / 180;
    ctx.beginPath();
    ctx.arc(c + ringR * Math.cos(hueRad), c + ringR * Math.sin(hueRad), 7, 0, Math.PI * 2);
    ctx.fillStyle = `hsl(${wheelHue}, 100%, 50%)`;
    ctx.fill();
    ctx.lineWidth = 2.5;
    ctx.strokeStyle = "#FFFFFF";
    ctx.stroke();
    ctx.lineWidth = 1;
    ctx.strokeStyle = "rgba(23, 24, 28, .35)";
    ctx.stroke();

    const u = (wheelSat + wheelVal) / 2;
    const w = (1 - wheelVal + wheelSat) / 2;
    ctx.beginPath();
    ctx.arc(c + (2 * u - 1) * WHEEL_DIAMOND_R, c + (2 * w - 1) * WHEEL_DIAMOND_R, 6, 0, Math.PI * 2);
    ctx.fillStyle = pen.swatch;
    ctx.fill();
    ctx.lineWidth = 2.5;
    ctx.strokeStyle = "#FFFFFF";
    ctx.stroke();
    ctx.lineWidth = 1;
    ctx.strokeStyle = "rgba(23, 24, 28, .35)";
    ctx.stroke();
  }

  function wheelApply() {
    pen.mode = "pen";
    chipPen.classList.add("active");
    chipHighlight.classList.remove("active");
    pen.swatch = hsvToHex(wheelHue, wheelSat, wheelVal);
    markSwatches(pen.swatch);
    applyPen();
    drawWheel();
  }

  function syncWheelToColor() {
    const hsv = rgbToHsv(hexToRgb(pen.swatch));
    wheelHue = hsv.h;
    wheelSat = hsv.s;
    wheelVal = hsv.v;
    drawWheel();
  }

  function wheelPick(event) {
    const rect = wheelCanvas.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const c = WHEEL_SIZE / 2;
    const dx = x - c;
    const dy = y - c;
    const dist = Math.hypot(dx, dy);
    if (dist >= WHEEL_RING_IN && dist <= WHEEL_RING_OUT + 6) {
      wheelHue = (Math.atan2(dy, dx) * 180) / Math.PI;
      if (wheelHue < 0) wheelHue += 360;
      wheelUsed = true;
      return true;
    }
    if (Math.abs(dx) + Math.abs(dy) <= WHEEL_DIAMOND_R + 3) {
      const u = clamp01((dx / WHEEL_DIAMOND_R + 1) / 2);
      const w = clamp01((dy / WHEEL_DIAMOND_R + 1) / 2);
      wheelSat = clamp01(u + w - 0.5);
      wheelVal = clamp01(u - w + 0.5);
      wheelUsed = true;
      return true;
    }
    return false;
  }

  let wheelDragging = false;
  wheelCanvas.addEventListener("pointerdown", (event) => {
    wheelDragging = true;
    wheelCanvas.setPointerCapture(event.pointerId);
    if (wheelPick(event)) wheelApply();
  });
  wheelCanvas.addEventListener("pointermove", (event) => {
    if (wheelDragging && wheelPick(event)) wheelApply();
  });
  const endWheelDrag = () => {
    if (!wheelDragging) return;
    wheelDragging = false;
    if (wheelUsed) {
      wheelUsed = false;
      pushHistory(pen.swatch);
    }
  };
  wheelCanvas.addEventListener("pointerup", endWheelDrag);
  wheelCanvas.addEventListener("pointercancel", endWheelDrag);

  // ---- Color readouts and history: current-color preview, copyable hex,
  // complementary swatch, and a localStorage-backed color history strip.
  const HISTORY_KEY = "inkfinity.colorHistory";
  const HISTORY_MAX = 8;

  function updateColorMeta() {
    const upper = pen.swatch.toUpperCase();
    colorPreview.style.background = upper;
    hexReadout.textContent = upper;
    const hsv = rgbToHsv(hexToRgb(pen.swatch));
    const comp = hsvToHex((hsv.h + 180) % 360, hsv.s, hsv.v);
    compSwatch.style.background = comp;
    compSwatch.dataset.color = comp;
  }

  function pickColor(color) {
    pen.mode = "pen";
    pen.swatch = color;
    chipPen.classList.add("active");
    chipHighlight.classList.remove("active");
    markSwatches(pen.swatch);
    syncWheelToColor();
    applyPen();
    pushHistory(pen.swatch);
  }

  function loadHistory() {
    try {
      const parsed = JSON.parse(localStorage.getItem(HISTORY_KEY));
      return Array.isArray(parsed) ? parsed.filter((c) => typeof c === "string") : [];
    } catch {
      return [];
    }
  }

  function saveHistory(colors) {
    try {
      localStorage.setItem(HISTORY_KEY, JSON.stringify(colors));
    } catch {
      // Storage can be unavailable (private mode); history is optional.
    }
  }

  function pushHistory(color) {
    const upper = color.toUpperCase();
    const colors = loadHistory().filter((c) => c.toUpperCase() !== upper);
    colors.unshift(upper);
    saveHistory(colors.slice(0, HISTORY_MAX));
    renderHistory();
  }

  function renderHistory() {
    const colors = loadHistory();
    historyWrap.hidden = colors.length === 0;
    historyRow.replaceChildren();
    for (const color of colors) {
      const button = document.createElement("button");
      button.className = "history-swatch";
      button.style.background = color;
      button.dataset.color = color;
      button.setAttribute("aria-label", `Use color ${color}`);
      button.addEventListener("click", () => pickColor(color));
      historyRow.appendChild(button);
    }
  }

  hexReadout.addEventListener("click", async () => {
    const upper = pen.swatch.toUpperCase();
    try {
      await navigator.clipboard.writeText(upper);
      toast("Hex copied");
    } catch {
      toast(upper);
    }
  });

  compSwatch.addEventListener("click", () => {
    if (compSwatch.dataset.color) pickColor(compSwatch.dataset.color);
  });

  chipPen.addEventListener("click", () => {
    pen.mode = "pen";
    chipPen.classList.add("active");
    chipHighlight.classList.remove("active");
    applyPen();
  });
  chipHighlight.addEventListener("click", () => {
    pen.mode = "highlight";
    chipHighlight.classList.add("active");
    chipPen.classList.remove("active");
    applyPen();
    toast("Highlight: wide and translucent");
  });

  sizeInput.addEventListener("input", () => {
    pen.width = parseFloat(sizeInput.value);
    sizeOut.textContent = `${pen.width.toFixed(1)} mm`;
    applyPen();
  });

  pressureInput.addEventListener("change", () => {
    pen.pressure = pressureInput.checked;
    toast(pen.pressure ? "Pressure sensitivity on" : "Fixed pressure (0.5)");
  });

  // ---- Pen sheet.
  function openSheet() {
    penSheet.classList.add("open");
    penSheet.setAttribute("aria-hidden", "false");
    sheetScrim.hidden = false;
  }
  function closeSheet() {
    penSheet.classList.remove("open");
    penSheet.setAttribute("aria-hidden", "true");
    sheetScrim.hidden = true;
  }
  toolPen.addEventListener("click", () => {
    tool = "pen";
    toolPen.classList.add("active");
    toolHand.classList.remove("active");
    openSheet();
  });
  toolHand.addEventListener("click", () => {
    tool = "hand";
    toolHand.classList.add("active");
    toolPen.classList.remove("active");
    closeSheet();
    toast("Drag the paper to move the view");
  });
  $("tool-color").addEventListener("click", openSheet);
  sheetScrim.addEventListener("click", closeSheet);

  // ---- Toolbar actions.
  undoBtn.addEventListener("click", () => {
    if (!ready || !inited) return;
    if (wasm.ink_demo_undo()) afterCameraChange();
    refreshChrome();
  });
  redoBtn.addEventListener("click", () => {
    if (!ready || !inited) return;
    if (wasm.ink_demo_redo()) afterCameraChange();
    refreshChrome();
  });

  // ---- Menu popup.
  $("menu").addEventListener("click", (event) => {
    event.stopPropagation();
    menuPop.hidden = !menuPop.hidden;
  });
  document.addEventListener("click", (event) => {
    if (!menuPop.hidden && !menuPop.contains(event.target)) menuPop.hidden = true;
  });
  $("menu-reset").addEventListener("click", () => {
    menuPop.hidden = true;
    if (!ready || !inited) return;
    wasm.ink_demo_reset_view();
    afterCameraChange();
    toast("View reset");
  });
  $("menu-export").addEventListener("click", () => {
    menuPop.hidden = true;
    exportInkp();
  });
  $("share").addEventListener("click", exportInkp);
  $("pages-export").addEventListener("click", exportInkp);

  // ---- Export the active page as `.inkp`.
  function exportInkp() {
    if (!ready || !inited) {
      toast("Nothing to export yet");
      return;
    }
    const pointer = wasm.ink_demo_export_ptr();
    if (!pointer) {
      toast("Export failed");
      return;
    }
    const length = new DataView(wasm.memory.buffer).getUint32(pointer, true);
    const bytes = new Uint8Array(wasm.memory.buffer, pointer + 4, length).slice();
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
    link.download = `inkfinity-${new Date().toISOString().replaceAll(":", "-")}.inkp`;
    link.click();
    URL.revokeObjectURL(link.href);
    toast(`Exported ${length.toLocaleString()} bytes`);
  }

  // ---- Pages view.
  const SVG_NS = "http://www.w3.org/2000/svg";

  function closeXIcon() {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS(SVG_NS, "path");
    path.setAttribute("d", "M6 6l12 12M18 6 6 18");
    path.setAttribute("fill", "none");
    path.setAttribute("stroke", "currentColor");
    path.setAttribute("stroke-width", "2.4");
    path.setAttribute("stroke-linecap", "round");
    svg.appendChild(path);
    return svg;
  }

  function renderPages() {
    pageGrid.replaceChildren();
    if (!ready || !inited) return;
    const count = wasm.ink_demo_page_count();
    const active = wasm.ink_demo_active_page();
    pagesCount.textContent = count === 1 ? "1 page" : `${count} pages`;
    for (let index = 0; index < count; index += 1) {
      const card = document.createElement("div");
      card.className = index === active ? "page-card active" : "page-card";

      const thumb = document.createElement("canvas");
      thumb.className = "thumb";
      const scale = Math.min(2, dpr());
      thumb.width = Math.round(140 * scale);
      thumb.height = Math.round(186 * scale);
      card.appendChild(thumb);

      const label = document.createElement("span");
      label.className = "page-label";
      label.textContent = `Page ${index + 1}`;
      card.appendChild(label);

      if (count > 1) {
        const del = document.createElement("button");
        del.className = "page-delete";
        del.setAttribute("aria-label", `Delete page ${index + 1}`);
        del.appendChild(closeXIcon());
        del.addEventListener("click", (event) => {
          event.stopPropagation();
          removePage(index);
        });
        card.appendChild(del);
      }

      card.addEventListener("click", () => selectPage(index));
      pageGrid.appendChild(card);
      paintThumb(thumb, index);
    }
  }

  // Paints an engine-planned thumbnail into a 2D canvas: straight RGBA
  // vertex colors map 1:1 onto canvas2d. Outlining each triangle hides the
  // anti-aliasing seams between adjacent triangles.
  function paintThumb(canvasEl, index) {
    const pointer = wasm.ink_demo_thumb(index, canvasEl.width, canvasEl.height);
    if (!pointer) return;
    const ctx = canvasEl.getContext("2d");
    ctx.clearRect(0, 0, canvasEl.width, canvasEl.height);
    const header = new Uint32Array(wasm.memory.buffer, pointer, 2);
    const count = header[0];
    const data = new Float32Array(wasm.memory.buffer, pointer + 8, count * 6);
    for (let base = 0; base + 17 < data.length; base += 18) {
      const r = Math.round(data[base + 2] * 255);
      const g = Math.round(data[base + 3] * 255);
      const b = Math.round(data[base + 4] * 255);
      const a = Math.round(data[base + 5] * 255);
      if (a === 0) continue;
      const style = `rgba(${r}, ${g}, ${b}, ${a / 255})`;
      ctx.fillStyle = style;
      ctx.strokeStyle = style;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(data[base], data[base + 1]);
      ctx.lineTo(data[base + 6], data[base + 7]);
      ctx.lineTo(data[base + 12], data[base + 13]);
      ctx.closePath();
      ctx.fill();
      ctx.stroke();
    }
  }

  function addPage() {
    if (!ready || !inited) return;
    const count = wasm.ink_demo_page_add();
    refreshChrome();
    renderPages();
    toast(`Page ${count} added`);
  }

  function selectPage(index) {
    if (!ready || !inited) return;
    wasm.ink_demo_page_select(index);
    showView("canvas");
    refreshChrome();
    syncPaper();
    uploadFrame();
    draw();
  }

  function removePage(index) {
    if (!ready || !inited) return;
    const count = wasm.ink_demo_page_remove(index);
    if (!count) {
      toast("The last page can't be deleted");
      return;
    }
    refreshChrome();
    renderPages();
    toast("Page deleted");
  }

  $("pages-add").addEventListener("click", addPage);
  $("pages-add-icon").addEventListener("click", addPage);
  $("pages-back").addEventListener("click", () => {
    showView("canvas");
    refreshChrome();
    syncPaper();
    uploadFrame();
    draw();
  });
  $("open-pages").addEventListener("click", () => showView("pages"));
  $("back-library").addEventListener("click", () => showView("library"));

  // ---- Pointer input: one pointer draws (pen tool) or pans (hand tool);
  // two pointers always pan + pinch-zoom as one gesture.
  function canvasPoint(event) {
    const rect = glCanvas.getBoundingClientRect();
    const pressure =
      pen.pressure && event.pointerType === "pen" && event.pressure > 0
        ? event.pressure
        : 0.5;
    return {
      x: (event.clientX - rect.left) * (glCanvas.width / rect.width),
      y: (event.clientY - rect.top) * (glCanvas.height / rect.height),
      pressure,
    };
  }

  function gestureMetrics() {
    // Lowest two pointer ids stay the anchor pair across finger changes.
    const pair = [...pointers.entries()].sort((a, b) => a[0] - b[0]).slice(0, 2);
    const [a, b] = pair.map((entry) => entry[1]);
    return {
      midpoint: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 },
      distance: Math.hypot(a.x - b.x, a.y - b.y),
    };
  }

  function clearOverlay() {
    overlayCtx.clearRect(0, 0, overlay.width, overlay.height);
  }

  function drawPreview() {
    clearOverlay();
    if (samples.length === 0) return;
    const { r, g, b } = hexToRgb(activeColor());
    const zoom = ready && inited ? wasm.ink_demo_camera_zoom() : 1;
    overlayCtx.lineWidth = Math.max(1, appliedWidth() * zoom);
    overlayCtx.strokeStyle = `rgba(${r}, ${g}, ${b}, ${pen.mode === "highlight" ? 0.4 : 0.75})`;
    overlayCtx.lineCap = "round";
    overlayCtx.lineJoin = "round";
    if (samples.length === 1) {
      overlayCtx.fillStyle = overlayCtx.strokeStyle;
      overlayCtx.beginPath();
      overlayCtx.arc(samples[0].x, samples[0].y, overlayCtx.lineWidth / 2, 0, Math.PI * 2);
      overlayCtx.fill();
      return;
    }
    overlayCtx.beginPath();
    samples.forEach((sample, index) => {
      if (index === 0) overlayCtx.moveTo(sample.x, sample.y);
      else overlayCtx.lineTo(sample.x, sample.y);
    });
    overlayCtx.stroke();
  }

  function submitStroke() {
    const captured = samples;
    samples = [];
    clearOverlay();
    if (!ready || !inited || !captured.length) return;
    const count = Math.min(captured.length, wasm.ink_demo_samples_capacity());
    const pointer = wasm.ink_demo_samples_ptr();
    const staging = new Float64Array(wasm.memory.buffer, pointer, count * 3);
    for (let index = 0; index < count; index += 1) {
      staging[index * 3] = captured[index].x;
      staging[index * 3 + 1] = captured[index].y;
      staging[index * 3 + 2] = captured[index].pressure;
    }
    wasm.ink_demo_stroke_submit(count);
    afterCameraChange();
  }

  function startGesture() {
    mode = "gesture";
    samples = [];
    clearOverlay();
    const metrics = gestureMetrics();
    lastMidpoint = metrics.midpoint;
    lastDistance = metrics.distance;
  }

  glCanvas.addEventListener("pointerdown", (event) => {
    if (!ready || !inited) return;
    if (event.pointerType === "mouse" && event.button !== 0) return;
    glCanvas.setPointerCapture(event.pointerId);
    const point = canvasPoint(event);
    pointers.set(event.pointerId, point);
    if (pointers.size === 1) {
      if (tool === "hand") {
        mode = "pan";
      } else {
        mode = "draw";
        samples = [point];
        drawPreview();
      }
    } else if (pointers.size === 2) {
      startGesture();
    }
  });

  glCanvas.addEventListener("pointermove", (event) => {
    const previous = pointers.get(event.pointerId);
    if (!previous) return;
    const point = canvasPoint(event);
    pointers.set(event.pointerId, point);
    if (mode === "draw" && pointers.size === 1) {
      samples.push(point);
      drawPreview();
    } else if (mode === "pan" && pointers.size === 1) {
      wasm.ink_demo_pan(point.x - previous.x, point.y - previous.y);
      afterCameraChange();
    } else if (mode === "gesture" && pointers.size >= 2) {
      const metrics = gestureMetrics();
      wasm.ink_demo_pan(
        metrics.midpoint.x - lastMidpoint.x,
        metrics.midpoint.y - lastMidpoint.y,
      );
      if (lastDistance > 0 && metrics.distance > 0) {
        wasm.ink_demo_zoom(
          metrics.distance / lastDistance,
          metrics.midpoint.x,
          metrics.midpoint.y,
        );
      }
      lastMidpoint = metrics.midpoint;
      lastDistance = metrics.distance;
      afterCameraChange();
    }
  });

  function release(event) {
    if (!pointers.delete(event.pointerId)) return;
    if (mode === "draw" && pointers.size === 0) {
      mode = "idle";
      submitStroke();
    } else if ((mode === "pan" || mode === "gesture") && pointers.size < 2) {
      wasm.ink_demo_gesture_end();
      mode = "idle";
    }
  }
  glCanvas.addEventListener("pointerup", release);
  glCanvas.addEventListener("pointercancel", release);
  glCanvas.addEventListener("contextmenu", (event) => event.preventDefault());

  // ---- Desktop conveniences: wheel zoom.
  window.addEventListener("wheel", (event) => {
    if (views.canvas.hidden || !ready || !inited) return;
    event.preventDefault();
    const rect = glCanvas.getBoundingClientRect();
    const anchorX = (event.clientX - rect.left) * (glCanvas.width / rect.width);
    const anchorY = (event.clientY - rect.top) * (glCanvas.height / rect.height);
    wasm.ink_demo_zoom(Math.exp(-event.deltaY * 0.0015), anchorX, anchorY);
    afterCameraChange();
    clearTimeout(wheelSealTimer);
    wheelSealTimer = setTimeout(() => wasm.ink_demo_gesture_end(), 250);
  }, { passive: false });

  // ---- Resize.
  function onResize() {
    sizeCanvases();
    if (!ready || !inited) return;
    const { w, h } = surfaceSize();
    wasm.ink_demo_resize(w, h);
    afterCameraChange();
  }
  window.addEventListener("resize", onResize);
  window.addEventListener("orientationchange", () => setTimeout(onResize, 60));

  // ---- Boot.
  sizeCanvases();
  renderLibrary("");
  refreshChrome();
  syncWheelToColor();
  renderHistory();
  showView("library");
})();
