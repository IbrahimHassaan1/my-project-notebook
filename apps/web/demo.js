"use strict";

// Inkfinity notebook shell (apps/web). Loads the Rust engine compiled for
// wasm32 (`demo.wasm`, built from `crates/wasm`; see README.md) and drives it
// through the `ink_demo_*` C-ABI. One session owns a stack of pages, each
// page with its own undo history:
//   - library / canvas / pages are the three views of the notebook mock,
//   - one finger / stylus draws through the real stroke input pipeline,
//   - two fingers (or the pan tool) move the floating-origin camera,
//   - the paper — ruled / grid / music / blank ruling over a notepad-colored
//     sheet — is a CSS layer synced to the real camera through
//     `ink_demo_camera_*`, so panning and zooming feel like moving paper,
//   - the pen bottom sheet feeds `ink_demo_set_pen`,
//   - the rotate tool freely spins the whole view (a transient shell-side
//     illusion: the stage is CSS-rotated and input is inverse-rotated, the
//     document itself never turns),
//   - the import button places PNG / JPEG attachments as world-space images
//     that ride the camera and join the raster exports (never the .inkp),
//   - page thumbnails are planned by the engine (`ink_demo_thumb`) and
//     painted here as 2D-canvas triangles,
//   - export writes the active page as a real `.inkp` file, plus PNG / JPG
//     snapshots, a true-vector PDF of every page and a Word (.docx) document.
// The main frame arrives as a flat triangle soup in surface pixels with
// straight RGBA vertex colors; this file only uploads it to WebGL.

(async function main() {
  // ---- Elements.
  const $ = (id) => document.getElementById(id);
  const glCanvas = $("gl");
  const overlay = $("overlay");
  const paper = $("paper");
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
  const toolHighlight = $("tool-highlight");
  const toolEraser = $("tool-eraser");
  const toolFill = $("tool-fill");
  const toolRotate = $("tool-rotate");
  const toolImport = $("tool-import");
  const importFile = $("import-file");
  const stage = $("stage");
  const imagesLayer = $("images");
  const attHandle = $("att-handle");
  const toolLayers = $("tool-layers");
  const layerPanel = $("layer-panel");
  const layerList = $("layer-list");
  const layerAdd = $("layer-add");
  const layerUp = $("layer-up");
  const layerDown = $("layer-down");
  const layerRemove = $("layer-remove");
  const layerClose = $("layer-close");
  const sizeReadout = $("size-readout");
  const sizeInput = $("pen-size");
  const sizeOut = $("pen-size-out");
  const opacityInput = $("pen-opacity");
  const opacityOut = $("pen-opacity-out");
  const penRail = $("pen-rail");
  const chipPen = $("chip-pen");
  const chipEraser = $("chip-eraser");
  const chipHighlight = $("chip-highlight");
  const pressureInput = $("pressure");
  const sheetRow = $("sheet-swatches");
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
  let tool = "pen";       // "pen" | "hand" | "fill" | "rotate"
  let mode = "idle";      // "draw" | "erase" | "pan" | "rotate" | "gesture" | "idle"
  const pointers = new Map();
  let samples = [];
  let lastMidpoint = null;
  let lastDistance = 0;
  let wheelSealTimer = 0;
  let toastTimer = 0;
  let hintShown = false;

  // Free view rotation (radians, clockwise on screen). A shell-side viewing
  // aid only: the stage is spun with CSS, pointer input is inverse-rotated
  // before it reaches the engine, and nothing is persisted in the document.
  let viewRotation = 0;
  let lastRotateAngle = 0;

  // Imported attachments (PNG / JPEG). Shell-level placed images: tracked in
  // world coordinates per page so they pan, zoom and rotate with the camera,
  // and composited into the PNG / JPG / Word exports — but they never enter
  // the engine document, so `.inkp` and the vector PDF stay ink-only.
  const attachments = new Map(); // page index -> [{id, el, url, x, y, w, h, rot}]
  let attachSeq = 0;
  // Spin each placed image about its own centre (radians, clockwise on
  // screen). Independent of the notebook view rotation: the image turns a
  // further `rot` on top of the whole-stage spin, and the PNG / JPG / Word
  // exports composite it at the same angle. The little handle under the
  // selected image (pan tool only) sets it; the angle is a shell viewing
  // aid and, like the images themselves, never enters `.inkp`.
  let selectedAttachment = null; // attachment id, or null

  // Paper decoration: world-space pitch of the ruled/grid lines and the
  // music-staff geometry (five lines 8 world px apart, one staff every 96),
  // so the paper moves with the camera.
  const RULING = 32;
  const STAFF_LINE = 8;
  const STAFF_PERIOD = 96;

  // Pen state; `applyPen` pushes it into the engine. `preset` names the
  // PENS entry whose character is loaded; the Thickness and Opacity
  // sliders fine-tune it until another pen is tapped.
  const pen = {
    swatch: "#1A62B4",
    width: 2.5,
    opacity: 1,
    mode: "pen", // "pen" | "eraser"
    pressure: true,
    preset: "fountain",
    cap: 1, // 0 butt, 1 round, 2 square
    dash: [0, 0], // [on, off] world units; 0 keeps the stroke solid
    smooth: 5, // engine input-smoothing window
    tension: 1.0, // Catmull-Rom tension of the fitted curve
    fillVariant: 0, // bucket-fill paint character: 0 solid, 1 gradient, 2 radial
  };
  // The pen rail: each entry is an instrument with its own character. `fill`
  // is that pen's bucket-fill variant: 0 solid ink, 1 a diagonal sheen
  // ramping toward white, 2 a soft radial wash (light center fading to ink).
  const PENS = [
    { id: "fineliner", label: "Fine liner", width: 1.4, opacity: 1, cap: 1, dash: [0, 0], smooth: 3, tension: 1.0, fill: 0 },
    { id: "fountain", label: "Fountain pen", width: 2.5, opacity: 1, cap: 1, dash: [0, 0], smooth: 5, tension: 1.0, fill: 0 },
    { id: "brush", label: "Brush", width: 6, opacity: 0.95, cap: 1, dash: [0, 0], smooth: 9, tension: 0.85, fill: 1 },
    { id: "pencil", label: "Pencil", width: 1.2, opacity: 0.8, cap: 1, dash: [0, 0], smooth: 3, tension: 1.0, fill: 1 },
    { id: "marker", label: "Marker", width: 12, opacity: 0.65, cap: 0, dash: [0, 0], smooth: 5, tension: 1.0, fill: 0 },
    { id: "highlight", label: "Highlighter", width: 16, opacity: 0.3, cap: 0, dash: [0, 0], smooth: 5, tension: 1.0, color: "#F6C445", fill: 0 },
    { id: "dashed", label: "Dashed guide", width: 2, opacity: 1, cap: 1, dash: [6, 4], smooth: 3, tension: 1.0, fill: 0 },
    { id: "charcoal", label: "Charcoal", width: 16, opacity: 0.4, cap: 2, dash: [0, 0], smooth: 7, tension: 0.9, fill: 2 },
  ];
  // Eraser radius in CSS pixels; the engine keeps it a constant on-screen
  // size by dividing by the zoom, and the shell draws the ring in device px.
  const ERASER_CSS_PX = 18;

  // Paper state: ruling style + notepad-style sheet color, persisted in
  // localStorage like the color history. `applyPaper` mirrors the sheet into
  // the --paper/--ruling tokens so the whole UI follows.
  const SHEETS = [
    { id: "cream", bg: "#FAF7F0", line: "#E4E1D8" },
    { id: "white", bg: "#FFFFFF", line: "#E3E6EC" },
    { id: "yellow", bg: "#FBF1BE", line: "#DECF96" },
    { id: "mint", bg: "#E8F3E9", line: "#C6DFCB" },
    { id: "rose", bg: "#FAE9EE", line: "#E9CEDA" },
  ];
  const PAPER_KEY = "inkfinity.paper";
  let paperStyle = "ruled"; // "ruled" | "grid" | "music" | "blank"
  let sheetId = "cream";

  const activeColor = () => pen.swatch;
  const appliedWidth = () => pen.width;
  const dpr = () => window.devicePixelRatio || 1;
  const eraserDeviceRadius = () => ERASER_CSS_PX * dpr();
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
      clearAttachments();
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
    renderLayers();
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

  // ---- Paper: ruling layers follow the real camera
  // (`world = (screen - surface / 2) / zoom + center`).

  // One music staff: five hairlines `linePitch` apart inside a `period`
  // window, drawn as a single hard-stop gradient.
  function staffGradient(linePitch, period, line) {
    const stops = [];
    for (let index = 0; index < 5; index += 1) {
      const at = index * linePitch;
      const until = index < 4 ? (index + 1) * linePitch : period;
      stops.push(`${line} ${at.toFixed(2)}px ${(at + 1).toFixed(2)}px`);
      stops.push(`transparent ${(at + 1).toFixed(2)}px ${until.toFixed(2)}px`);
    }
    return `linear-gradient(to bottom, ${stops.join(", ")})`;
  }

  function syncPaper() {
    if (!ready || !inited) return;
    const zoom = wasm.ink_demo_camera_zoom();
    const cx = wasm.ink_demo_camera_x();
    const cy = wasm.ink_demo_camera_y();
    const scale = dpr();
    const w = glCanvas.clientWidth || window.innerWidth;
    const h = glCanvas.clientHeight || window.innerHeight;
    const y0 = h / 2 - (cy * zoom) / scale;
    const x0 = w / 2 - (cx * zoom) / scale;
    const line = activeSheet().line;

    // Ruling styles stack as CSS background layers, each aligned to the
    // world origin so panning and zooming slide the pattern like real paper.
    const images = [];
    const sizes = [];
    const positions = [];
    const addLayer = (image, size, position) => {
      images.push(image);
      sizes.push(size);
      positions.push(position);
    };

    if (paperStyle === "ruled" || paperStyle === "grid") {
      const pitch = (RULING * zoom) / scale;
      if (pitch >= 6) {
        addLayer(
          `linear-gradient(to bottom, ${line} 0 1px, transparent 1px)`,
          `100% ${pitch.toFixed(2)}px`,
          `0 ${mod(y0, pitch).toFixed(2)}px`,
        );
        if (paperStyle === "grid") {
          addLayer(
            `linear-gradient(to right, ${line} 0 1px, transparent 1px)`,
            `${pitch.toFixed(2)}px 100%`,
            `${mod(x0, pitch).toFixed(2)}px 0`,
          );
        }
      }
    } else if (paperStyle === "music") {
      const linePitch = (STAFF_LINE * zoom) / scale;
      const period = (STAFF_PERIOD * zoom) / scale;
      if (linePitch >= 1.5) {
        addLayer(
          staffGradient(linePitch, period, line),
          `100% ${period.toFixed(2)}px`,
          `0 ${mod(y0, period).toFixed(2)}px`,
        );
      }
    } // "blank" adds no layers.

    paper.style.backgroundImage = images.join(", ") || "none";
    paper.style.backgroundSize = sizes.join(", ") || "auto";
    paper.style.backgroundPosition = positions.join(", ") || "0 0";
    syncAttachments();
  }

  // ---- Imported attachments: placed PNG / JPEG images. They live in world
  // coordinates (like the paper ruling), ride the camera and the view
  // rotation, can be spun individually about their centre, and join the
  // raster exports — but never the engine document.
  function unionRect(a, b) {
    const x1 = Math.min(a.x, b.x);
    const y1 = Math.min(a.y, b.y);
    const x2 = Math.max(a.x + a.w, b.x + b.w);
    const y2 = Math.max(a.y + a.h, b.y + b.h);
    return { x: x1, y: y1, w: x2 - x1, h: y2 - y1 };
  }

  // Axis-aligned world box that encloses an image after spinning its own
  // `rot` about its centre — used to frame exports so a tilted photo is
  // never cropped.
  function rotatedWorldRect(att) {
    const ccx = att.x + att.w / 2;
    const ccy = att.y + att.h / 2;
    const cos = Math.cos(att.rot);
    const sin = Math.sin(att.rot);
    let x1 = Infinity;
    let y1 = Infinity;
    let x2 = -Infinity;
    let y2 = -Infinity;
    for (const [sx, sy] of [[-1, -1], [1, -1], [1, 1], [-1, 1]]) {
      const hx = (sx * att.w) / 2;
      const hy = (sy * att.h) / 2;
      const wx = ccx + hx * cos - hy * sin;
      const wy = ccy + hx * sin + hy * cos;
      x1 = Math.min(x1, wx);
      y1 = Math.min(y1, wy);
      x2 = Math.max(x2, wx);
      y2 = Math.max(y2, wy);
    }
    return { x: x1, y: y1, w: x2 - x1, h: y2 - y1 };
  }

  function attachmentsFor(index) {
    let list = attachments.get(index);
    if (!list) {
      list = [];
      attachments.set(index, list);
    }
    return list;
  }

  function findAttachment(id) {
    for (const list of attachments.values()) {
      const hit = list.find((att) => att.id === id);
      if (hit) return hit;
    }
    return null;
  }

  // The page index an attachment lives on, so the rotate handle only shows
  // for a selection on the currently visible page.
  function attachmentPage(id) {
    for (const [page, list] of attachments) {
      if (list.some((att) => att.id === id)) return page;
    }
    return -1;
  }

  function importAttachment() {
    const file = importFile.files && importFile.files[0];
    importFile.value = "";
    if (!file) return;
    if (!file.type || !["image/png", "image/jpeg"].includes(file.type)) {
      toast("Only PNG and JPEG images can be attached");
      return;
    }
    if (!ready || !inited) {
      toast("Open a notebook first");
      return;
    }
    const page = wasm.ink_demo_active_page();
    const url = URL.createObjectURL(file);
    const el = new Image();
    el.alt = file.name;
    el.className = "attachment";
    el.onload = () => {
      // Placed centered on the view, filling ~55% of the smaller visible
      // dimension (world units = image px scaled to that span).
      const zoom = wasm.ink_demo_camera_zoom();
      const natural = Math.max(el.naturalWidth || 1, el.naturalHeight || 1);
      const k = (Math.min(glCanvas.width, glCanvas.height) * 0.55) / zoom / natural;
      attachSeq += 1;
      const att = {
        id: `att-${attachSeq}`,
        el,
        url,
        w: (el.naturalWidth || 1) * k,
        h: (el.naturalHeight || 1) * k,
        x: wasm.ink_demo_camera_x() - ((el.naturalWidth || 1) * k) / 2,
        y: wasm.ink_demo_camera_y() - ((el.naturalHeight || 1) * k) / 2,
        rot: 0,
      };
      el.dataset.att = att.id;
      wireAttachment(el);
      attachmentsFor(page).push(att);
      imagesLayer.appendChild(el);
      selectedAttachment = att.id;
      syncAttachments();
      toast("Attachment placed \u2014 drag it to move, its handle to spin, double-click removes it");
    };
    el.onerror = () => {
      URL.revokeObjectURL(url);
      toast("Could not read that image");
    };
    el.src = url;
  }

  function wireAttachment(el) {
    el.addEventListener("pointerdown", (event) => {
      // Only the pan tool grabs attachments; every other tool passes
      // through (the layer is pointer-events: none unless .movable).
      if (!imagesLayer.classList.contains("movable")) return;
      const att = findAttachment(el.dataset.att);
      if (!att) return;
      event.preventDefault();
      event.stopPropagation();
      selectedAttachment = att.id;
      el.setPointerCapture(event.pointerId);
      const zoom = wasm.ink_demo_camera_zoom();
      const scale = dpr();
      const start = { x: event.clientX, y: event.clientY };
      const origin = { x: att.x, y: att.y };
      const move = (moveEvent) => {
        const dx = (moveEvent.clientX - start.x) * scale;
        const dy = (moveEvent.clientY - start.y) * scale;
        // Screen-space drag → world delta, undoing the view rotation.
        const cos = Math.cos(viewRotation);
        const sin = Math.sin(viewRotation);
        att.x = origin.x + (dx * cos + dy * sin) / zoom;
        att.y = origin.y + (-dx * sin + dy * cos) / zoom;
        syncAttachments();
      };
      const stop = () => {
        el.removeEventListener("pointermove", move);
        el.removeEventListener("pointerup", stop);
        el.removeEventListener("pointercancel", stop);
      };
      el.addEventListener("pointermove", move);
      el.addEventListener("pointerup", stop);
      el.addEventListener("pointercancel", stop);
    });
    el.addEventListener("dblclick", () => removeAttachment(el.dataset.att));
  }

  function removeAttachment(id) {
    for (const [page, list] of attachments) {
      const index = list.findIndex((att) => att.id === id);
      if (index < 0) continue;
      const [att] = list.splice(index, 1);
      URL.revokeObjectURL(att.url);
      att.el.remove();
      if (!list.length) attachments.delete(page);
      if (selectedAttachment === id) selectedAttachment = null;
      toast("Attachment removed");
      syncAttachments();
      return;
    }
  }

  function clearAttachments() {
    for (const list of attachments.values()) {
      for (const att of list) {
        URL.revokeObjectURL(att.url);
        att.el.remove();
      }
    }
    attachments.clear();
    selectedAttachment = null;
  }

  // Places the active page's attachments like the paper ruling: world →
  // CSS pixels through the live camera, each spun by its own `rot`. Other
  // pages' attachments hide. Then parks the rotate handle just below the
  // selected image (only while the pan tool is active), following its angle.
  function syncAttachments() {
    if (!ready || !inited) return;
    const active = wasm.ink_demo_active_page();
    const zoom = wasm.ink_demo_camera_zoom();
    const cx = wasm.ink_demo_camera_x();
    const cy = wasm.ink_demo_camera_y();
    const scale = dpr();
    const w = glCanvas.clientWidth || window.innerWidth;
    const h = glCanvas.clientHeight || window.innerHeight;
    let handle = null;
    for (const [page, list] of attachments) {
      for (const att of list) {
        if (page !== active) {
          att.el.style.display = "none";
          continue;
        }
        att.el.style.display = "";
        const dispW = (att.w * zoom) / scale;
        const dispH = (att.h * zoom) / scale;
        const left = w / 2 + ((att.x - cx) * zoom) / scale;
        const top = h / 2 + ((att.y - cy) * zoom) / scale;
        att.el.style.left = `${left.toFixed(2)}px`;
        att.el.style.top = `${top.toFixed(2)}px`;
        att.el.style.width = `${dispW.toFixed(2)}px`;
        att.el.style.height = `${dispH.toFixed(2)}px`;
        att.el.style.transform = att.rot
          ? `rotate(${((att.rot * 180) / Math.PI).toFixed(3)}deg)`
          : "";
        att.el.classList.toggle("selected", att.id === selectedAttachment);
        if (att.id === selectedAttachment) {
          // Centre of the image in layer CSS px, then a stub straight down
          // its own frame by `rot` (the stage's view spin applies on top).
          const ccx = left + dispW / 2;
          const ccy = top + dispH / 2;
          const reach = dispH / 2 + 26;
          handle = {
            x: ccx - reach * Math.sin(att.rot),
            y: ccy + reach * Math.cos(att.rot),
          };
        }
      }
    }
    const showHandle =
      handle && imagesLayer.classList.contains("movable") && selectedAttachment;
    if (showHandle) {
      attHandle.hidden = false;
      attHandle.style.left = `${handle.x.toFixed(2)}px`;
      attHandle.style.top = `${handle.y.toFixed(2)}px`;
    } else {
      attHandle.hidden = true;
    }
  }

  // Dragging the handle spins the selected image about its centre. The angle
  // is read straight from the pointer around the (rotation-invariant) image
  // centre, so it works identically tilted or flat.
  function wireRotateHandle() {
    attHandle.addEventListener("pointerdown", (event) => {
      const att = findAttachment(selectedAttachment);
      if (!att) return;
      event.preventDefault();
      event.stopPropagation();
      attHandle.setPointerCapture(event.pointerId);
      const box = att.el.getBoundingClientRect();
      const ccx = box.left + box.width / 2;
      const ccy = box.top + box.height / 2;
      const startRot = att.rot;
      const startAngle = Math.atan2(event.clientY - ccy, event.clientX - ccx);
      const move = (moveEvent) => {
        const angle = Math.atan2(moveEvent.clientY - ccy, moveEvent.clientX - ccx);
        att.rot = startRot + (angle - startAngle);
        syncAttachments();
      };
      const stop = () => {
        attHandle.removeEventListener("pointermove", move);
        attHandle.removeEventListener("pointerup", stop);
        attHandle.removeEventListener("pointercancel", stop);
      };
      attHandle.addEventListener("pointermove", move);
      attHandle.addEventListener("pointerup", stop);
      attHandle.addEventListener("pointercancel", stop);
    });
  }

  // ---- Layer panel.
  // Rows mirror the shown page's engine layer stack, top-most first (the
  // list reads like the canvas: the highlighted row receives new ink).
  // Every action goes straight through the C-ABI, then repaints canvas and
  // list together; per-page layer state also refreshes on page changes.
  const EYE_ON =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z"/><circle cx="12" cy="12" r="3"/></svg>';
  const EYE_OFF =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m4 5 16 14"/><path d="M12 5.5c6 0 9.5 6.5 9.5 6.5s-1.6 2.7-4.1 4.3M7.4 17.1C5.1 15.8 2.5 12 2.5 12S6 5.5 12 5.5"/><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"/></svg>';

  function renderLayers() {
    if (layerPanel.hidden || !ready || !inited) return;
    layerList.replaceChildren();
    const count = wasm.ink_demo_layer_count();
    const active = wasm.ink_demo_layer_active();
    for (let index = count - 1; index >= 0; index--) {
      const visible = wasm.ink_demo_layer_visible(index) !== 0;
      const row = document.createElement("div");
      row.className =
        "layer-row" + (index === active ? " active" : "") + (visible ? "" : " off");
      const eye = document.createElement("button");
      eye.className = "layer-eye";
      eye.setAttribute("aria-label", (visible ? "Hide " : "Show ") + "layer " + (index + 1));
      eye.innerHTML = visible ? EYE_ON : EYE_OFF;
      eye.addEventListener("click", (event) => {
        event.stopPropagation();
        if (!wasm.ink_demo_layer_set_visible(index, visible ? 0 : 1)) {
          toast("At least one layer must stay visible");
          return;
        }
        afterCameraChange();
        renderLayers();
      });
      const name = document.createElement("span");
      name.className = "layer-name";
      name.textContent = `Layer ${index + 1}`;
      row.appendChild(eye);
      row.appendChild(name);
      row.addEventListener("click", () => {
        wasm.ink_demo_layer_select(index);
        afterCameraChange();
        renderLayers();
      });
      layerList.appendChild(row);
    }
  }

  function moveActiveLayer(delta) {
    if (!ready || !inited) return;
    if (!wasm.ink_demo_layer_move(wasm.ink_demo_layer_active(), delta)) {
      toast(delta > 0 ? "Already the top layer" : "Already the bottom layer");
      return;
    }
    afterCameraChange();
    renderLayers();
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
  // Reflect the current tool and ink on the top strip and the rail: pan,
  // fill, the active pen (or highlighter preset) and the eraser are
  // mutually exclusive; the size readout shows the applied width.
  function updateToolChrome() {
    toolHand.classList.toggle("active", tool === "hand");
    toolFill.classList.toggle("active", tool === "fill");
    toolRotate.classList.toggle("active", tool === "rotate");
    toolRotate.setAttribute("aria-pressed", String(tool === "rotate"));
    // Attachments only respond to the pointer while the pan tool is active,
    // so drawing, filling and rotating always pass straight through them.
    imagesLayer.classList.toggle("movable", tool === "hand");
    syncAttachments();
    const drawing = tool === "pen" && pen.mode === "pen";
    toolPen.classList.toggle("active", drawing && pen.preset !== "highlight");
    toolHighlight.classList.toggle("active", drawing && pen.preset === "highlight");
    toolEraser.classList.toggle("active", tool === "pen" && pen.mode === "eraser");
    sizeReadout.textContent = appliedWidth().toFixed(1);
    renderPenRail();
  }

  function applyPen() {
    updateToolChrome();
    syncPenChips();
    if (!ready || !inited) return;
    const { r, g, b } = hexToRgb(activeColor());
    wasm.ink_demo_set_pen(r, g, b, Math.round(pen.opacity * 255), appliedWidth());
    wasm.ink_demo_set_pen_style(pen.cap, pen.dash[0], pen.dash[1], pen.smooth, pen.tension);
    wasm.ink_demo_set_fill_variant(pen.fillVariant);
    wasm.ink_demo_set_eraser(eraserDeviceRadius());
    refreshChrome();
  }

  // Switch between drawing and erasing; "highlight" resolves to the
  // highlighter preset. Keeps chips, strip, rail and engine in sync.
  function setPenMode(next) {
    if (next === "highlight") {
      selectPen("highlight");
      return;
    }
    tool = "pen";
    pen.mode = next;
    syncPenChips();
    applyPen();
    if (next === "eraser") toast("Eraser: swipe to cut the ink you touch");
  }

  function syncPenChips() {
    chipPen.classList.toggle("active", pen.mode === "pen" && pen.preset !== "highlight");
    chipHighlight.classList.toggle("active", pen.mode === "pen" && pen.preset === "highlight");
    chipEraser.classList.toggle("active", pen.mode === "eraser");
  }

  // Load a rail preset (its width, fade, cap, dash and feel); the
  // Thickness and Opacity sliders then fine-tune it as custom values.
  function selectPen(id) {
    const preset = PENS.find((entry) => entry.id === id);
    if (!preset) return;
    pen.preset = id;
    pen.mode = "pen";
    tool = "pen";
    pen.width = preset.width;
    pen.opacity = preset.opacity;
    pen.cap = preset.cap;
    pen.dash = preset.dash;
    pen.smooth = preset.smooth;
    pen.tension = preset.tension;
    pen.fillVariant = preset.fill;
    if (preset.color) pen.swatch = preset.color;
    sizeInput.value = String(preset.width);
    sizeOut.textContent = `${preset.width.toFixed(1)} mm`;
    opacityInput.value = String(Math.round(preset.opacity * 100));
    opacityOut.textContent = `${Math.round(preset.opacity * 100)}%`;
    markSwatches(pen.swatch);
    syncWheelToColor();
    updateColorMeta();
    syncPenChips();
    applyPen();
    toast(preset.label);
  }

  // The left rail: one button per preset, each drawn as a sample stroke
  // carrying that pen's own width, cap, dash and fade.
  function penIcon(preset) {
    const dash = preset.dash[0] > 0 ? ` stroke-dasharray="${preset.dash[0]} ${preset.dash[1]}"` : "";
    const cap = preset.cap === 0 ? "butt" : preset.cap === 2 ? "square" : "round";
    const stroke = Math.min(6, Math.max(1.6, preset.width / 2.5));
    const faded = Math.max(0.35, preset.opacity);
    return `<svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="${stroke}" stroke-linecap="${cap}" opacity="${faded}"><path d="M4 18C7 7.5 17 7.5 20 18"${dash}/></svg>`;
  }

  // Mix two hex colors (`t = 0` → a, `t = 1` → b); mirrors the engine's
  // gradient stops so the rail swatch matches what a bucket fill paints.
  function mixHex(a, b, t) {
    const pa = parseInt(a.slice(1), 16);
    const pb = parseInt(b.slice(1), 16);
    const lane = (shift) => {
      const ca = (pa >> shift) & 255;
      const cb = (pb >> shift) & 255;
      return Math.round(ca + (cb - ca) * t).toString(16).padStart(2, "0");
    };
    return `#${lane(16)}${lane(8)}${lane(0)}`.toUpperCase();
  }

  // Each pen's fill swatch: the interior its bucket fill paints — solid
  // ink, a diagonal sheen ramping toward white, or a soft radial wash —
  // previewed in that pen's ink (its own color, or the current one).
  function fillSwatch(preset) {
    const ink = preset.color || activeColor();
    let background = ink;
    if (preset.fill === 1) {
      background = `linear-gradient(135deg, ${ink}, ${mixHex(ink, "#FFFFFF", 0.55)})`;
    } else if (preset.fill === 2) {
      background = `radial-gradient(circle, ${mixHex(ink, "#FFFFFF", 0.5)}, ${ink})`;
    }
    return `<span class="rail-fill" style="background:${background}" aria-hidden="true"></span>`;
  }

  function renderPenRail() {
    penRail.replaceChildren();
    for (const preset of PENS) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "rail-pen";
      if (tool === "pen" && pen.mode === "pen" && pen.preset === preset.id) {
        button.classList.add("active");
      }
      const fillName = preset.fill === 1 ? "gradient" : preset.fill === 2 ? "radial wash" : "solid";
      button.title = `${preset.label} — fills: ${fillName}`;
      button.setAttribute("aria-label", `${preset.label} (fill: ${fillName})`);
      button.innerHTML = penIcon(preset) + fillSwatch(preset);
      button.addEventListener("click", () => selectPen(preset.id));
      penRail.appendChild(button);
    }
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

  chipPen.addEventListener("click", () => setPenMode("pen"));
  chipEraser.addEventListener("click", () => setPenMode("eraser"));
  chipHighlight.addEventListener("click", () => setPenMode("highlight"));

  sizeInput.addEventListener("input", () => {
    pen.width = parseFloat(sizeInput.value);
    sizeOut.textContent = `${pen.width.toFixed(1)} mm`;
    applyPen();
  });

  // Opacity (fade) of the current pen: pushed to the engine as the ink's
  // alpha channel, so strokes, fills and exports all follow it.
  opacityInput.addEventListener("input", () => {
    pen.opacity = parseInt(opacityInput.value, 10) / 100;
    opacityOut.textContent = `${opacityInput.value}%`;
    applyPen();
  });

  pressureInput.addEventListener("change", () => {
    pen.pressure = pressureInput.checked;
    toast(pen.pressure ? "Pressure sensitivity on" : "Fixed pressure (0.5)");
  });

  // ---- Paper & sheet settings.
  const activeSheet = () => SHEETS.find((sheet) => sheet.id === sheetId) ?? SHEETS[0];

  function loadPaper() {
    try {
      const parsed = JSON.parse(localStorage.getItem(PAPER_KEY));
      return parsed && typeof parsed === "object" ? parsed : {};
    } catch {
      return {};
    }
  }

  function savePaper() {
    try {
      localStorage.setItem(PAPER_KEY, JSON.stringify({ style: paperStyle, sheet: sheetId }));
    } catch {
      // Storage can be unavailable (private mode); paper settings are optional.
    }
  }

  function applyPaper() {
    const sheet = activeSheet();
    document.documentElement.style.setProperty("--paper", sheet.bg);
    document.documentElement.style.setProperty("--ruling", sheet.line);
    savePaper();
    syncPaper();
  }

  const paperChips = [...document.querySelectorAll("#paper-chips .chip")];

  function markPaperChips() {
    for (const chip of paperChips) {
      chip.classList.toggle("active", chip.dataset.paper === paperStyle);
    }
  }

  for (const chip of paperChips) {
    chip.addEventListener("click", () => {
      paperStyle = chip.dataset.paper;
      markPaperChips();
      applyPaper();
      toast(`${chip.textContent} paper`);
    });
  }

  function renderSheetSwatches() {
    sheetRow.replaceChildren();
    for (const sheet of SHEETS) {
      const button = document.createElement("button");
      button.className = sheet.id === sheetId ? "swatch active" : "swatch";
      button.style.setProperty("--c", sheet.bg);
      button.setAttribute("aria-label", `Sheet color ${sheet.id}`);
      button.addEventListener("click", () => {
        sheetId = sheet.id;
        renderSheetSwatches();
        applyPaper();
      });
      sheetRow.appendChild(button);
    }
  }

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
    if (pen.mode !== "pen") setPenMode("pen");
    else updateToolChrome();
    openSheet();
  });
  toolHighlight.addEventListener("click", () => selectPen("highlight"));
  toolEraser.addEventListener("click", () => setPenMode("eraser"));
  toolHand.addEventListener("click", () => {
    tool = "hand";
    updateToolChrome();
    closeSheet();
    toast("Drag the paper to move the view");
  });
  toolFill.addEventListener("click", () => {
    tool = "fill";
    updateToolChrome();
    closeSheet();
    const preset = PENS.find((entry) => entry.id === pen.preset);
    const fillName = pen.fillVariant === 1 ? "gradient" : pen.fillVariant === 2 ? "radial wash" : "solid";
    toast(`Tap inside a closed shape — fills with the ${preset ? preset.label : "pen's"} ink (${fillName})`);
  });
  toolRotate.addEventListener("click", () => {
    if (tool === "rotate") {
      tool = "pen";
      updateToolChrome();
      toast("Rotate off");
      return;
    }
    tool = "rotate";
    updateToolChrome();
    closeSheet();
    toast("Rotate: drag anywhere to spin the notebook");
  });
  toolImport.addEventListener("click", () => {
    if (!ready || !inited) {
      toast("Open a notebook first");
      return;
    }
    importFile.click();
  });
  importFile.addEventListener("change", importAttachment);
  wireRotateHandle();

  // Layers: the panel is a toggle, not a drawing tool — it floats over the
  // canvas while whatever tool stays engaged keeps drawing into the active
  // layer's z band.
  toolLayers.addEventListener("click", () => {
    if (!ready || !inited) {
      toast("Open a notebook first");
      return;
    }
    layerPanel.hidden = !layerPanel.hidden;
    toolLayers.classList.toggle("active", !layerPanel.hidden);
    toolLayers.setAttribute("aria-pressed", String(!layerPanel.hidden));
    renderLayers();
  });
  layerClose.addEventListener("click", () => {
    layerPanel.hidden = true;
    toolLayers.classList.remove("active");
    toolLayers.setAttribute("aria-pressed", "false");
  });
  layerAdd.addEventListener("click", () => {
    if (!ready || !inited) return;
    wasm.ink_demo_layer_add();
    afterCameraChange();
    renderLayers();
  });
  layerRemove.addEventListener("click", () => {
    if (!ready || !inited) return;
    if (!wasm.ink_demo_layer_remove(wasm.ink_demo_layer_active())) {
      toast("The last layer can't be deleted");
      return;
    }
    afterCameraChange();
    renderLayers();
  });
  layerUp.addEventListener("click", () => moveActiveLayer(1));
  layerDown.addEventListener("click", () => moveActiveLayer(-1));
  $("tool-size").addEventListener("click", openSheet);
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
    viewRotation = 0;
    applyViewRotation();
    if (!ready || !inited) return;
    wasm.ink_demo_reset_view();
    afterCameraChange();
    toast("View reset");
  });
  $("menu-export").addEventListener("click", () => {
    menuPop.hidden = true;
    exportInkp();
  });
  $("export-png").addEventListener("click", () => {
    menuPop.hidden = true;
    exportImage("image/png", "png");
  });
  $("export-jpg").addEventListener("click", () => {
    menuPop.hidden = true;
    exportImage("image/jpeg", "jpg");
  });
  $("export-pdf").addEventListener("click", () => {
    menuPop.hidden = true;
    exportPdf();
  });
  $("export-docx").addEventListener("click", () => {
    menuPop.hidden = true;
    exportDocx();
  });
  $("menu-eraser").addEventListener("click", () => {
    menuPop.hidden = true;
    tool = "pen";
    setPenMode("eraser");
    openSheet();
  });
  $("share").addEventListener("click", exportInkp);
  $("pages-pdf").addEventListener("click", exportPdf);
  $("pages-docx").addEventListener("click", exportDocx);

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

  // ---- Multi-format export.
  // PNG / JPG rasterize a page from the engine's own triangle soup, framed to
  // the artwork's bounds over the current paper color. PDF is generated as
  // true vector by the engine (`ink_demo_export_pdf`) for every page; Word
  // wraps per-page PNG snapshots in a dependency-free OOXML (.docx) package.

  const stamp = () => new Date().toISOString().replaceAll(":", "-");

  function downloadBlob(blob, name) {
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = name;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  function readPageBounds(index) {
    const pointer = wasm.ink_demo_page_bounds(index);
    if (!pointer) return null;
    const view = new Float64Array(wasm.memory.buffer, pointer, 4);
    const rect = { x: view[0], y: view[1], w: view[2], h: view[3] };
    return rect.w > 0 && rect.h > 0 ? rect : null;
  }

  // Renders page `index` into a fresh canvas: paper background, the
  // engine's content-fitted triangle soup and any placed attachment images
  // (composited through the same fit, so ink and images stay aligned).
  // `maxPx` bounds the long edge.
  function renderPageToCanvas(index, maxPx) {
    const sheet = activeSheet();
    let bounds = readPageBounds(index);
    const imgs = attachments.get(index) || [];
    for (const att of imgs) {
      // A spun image claims more of the page than its flat box: union the
      // rotated corners so the export frame always contains it whole.
      const r = rotatedWorldRect(att);
      bounds = bounds ? unionRect(bounds, r) : r;
    }
    let width = maxPx;
    let height = maxPx;
    if (bounds) {
      if (bounds.w >= bounds.h) {
        height = Math.max(1, Math.round((maxPx * bounds.h) / bounds.w));
      } else {
        width = Math.max(1, Math.round((maxPx * bounds.w) / bounds.h));
      }
    }
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = sheet.bg;
    ctx.fillRect(0, 0, width, height);
    // Frame the engine to the union box; a degenerate frame (empty page)
    // makes it fall back to the page's own content bounds, as before.
    const frame = bounds || { x: 0, y: 0, w: 0, h: 0 };
    const pointer = wasm.ink_demo_thumb_fit_rect(
      index,
      width,
      height,
      frame.x,
      frame.y,
      frame.w,
      frame.h,
    );
    if (pointer) drawTriangles(ctx, pointer);
    if (bounds && imgs.length) {
      // Mirror of the engine's fit_bounds(bound, w, h, 16): the same zoom
      // and center map world units onto this canvas' pixels.
      const fit = Math.min((width - 32) / bounds.w, (height - 32) / bounds.h);
      if (Number.isFinite(fit) && fit > 0) {
        const cx = bounds.x + bounds.w / 2;
        const cy = bounds.y + bounds.h / 2;
        for (const att of imgs) {
          try {
            // Same per-image spin as the live layer: translate to the
            // image's world centre, rotate, then draw it centred.
            const px = width / 2 + (att.x + att.w / 2 - cx) * fit;
            const py = height / 2 + (att.y + att.h / 2 - cy) * fit;
            ctx.save();
            ctx.translate(px, py);
            if (att.rot) ctx.rotate(att.rot);
            ctx.drawImage(
              att.el,
              (-att.w * fit) / 2,
              (-att.h * fit) / 2,
              att.w * fit,
              att.h * fit,
            );
            ctx.restore();
          } catch {
            // Not decoded yet: this snapshot simply misses this attachment.
          }
        }
      }
    }
    return canvas;
  }

  const canvasToBlob = (canvas, mime, quality) =>
    new Promise((resolve) => canvas.toBlob(resolve, mime, quality));

  async function exportImage(mime, ext) {
    if (!ready || !inited) {
      toast("Nothing to export yet");
      return;
    }
    const active = wasm.ink_demo_active_page();
    const canvas = renderPageToCanvas(active, 2048);
    const blob = await canvasToBlob(canvas, mime, mime === "image/jpeg" ? 0.92 : undefined);
    if (!blob) {
      toast("Image export failed");
      return;
    }
    downloadBlob(blob, `inkfinity-${stamp()}.${ext}`);
    toast(`Exported ${ext.toUpperCase()}`);
  }

  function exportPdf() {
    if (!ready || !inited) {
      toast("Nothing to export yet");
      return;
    }
    const pointer = wasm.ink_demo_export_pdf();
    if (!pointer) {
      toast("PDF export failed");
      return;
    }
    const length = new DataView(wasm.memory.buffer).getUint32(pointer, true);
    const bytes = new Uint8Array(wasm.memory.buffer, pointer + 4, length).slice();
    downloadBlob(new Blob([bytes], { type: "application/pdf" }), `inkfinity-${stamp()}.pdf`);
    toast(`Exported PDF (${length.toLocaleString()} bytes)`);
  }

  // A minimal STORE-method ZIP writer (no compression, no libraries).
  let crcTable = null;
  function crc32(bytes) {
    if (!crcTable) {
      crcTable = new Uint32Array(256);
      for (let n = 0; n < 256; n += 1) {
        let c = n;
        for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        crcTable[n] = c >>> 0;
      }
    }
    let crc = 0xffffffff;
    for (let i = 0; i < bytes.length; i += 1) {
      crc = (crc >>> 8) ^ crcTable[(crc ^ bytes[i]) & 0xff];
    }
    return (crc ^ 0xffffffff) >>> 0;
  }

  function buildZip(entries) {
    const encoder = new TextEncoder();
    const now = new Date();
    const dosTime =
      ((now.getHours() << 11) | (now.getMinutes() << 5) | (now.getSeconds() >> 1)) & 0xffff;
    const dosDate =
      (((now.getFullYear() - 1980) << 9) | ((now.getMonth() + 1) << 5) | now.getDate()) & 0xffff;
    const locals = [];
    const centrals = [];
    let offset = 0;
    for (const entry of entries) {
      const nameBytes = encoder.encode(entry.name);
      const { data } = entry;
      const crc = crc32(data);
      const local = new Uint8Array(30 + nameBytes.length + data.length);
      const lv = new DataView(local.buffer);
      lv.setUint32(0, 0x04034b50, true);
      lv.setUint16(4, 20, true);
      lv.setUint16(10, dosTime, true);
      lv.setUint16(12, dosDate, true);
      lv.setUint32(14, crc, true);
      lv.setUint32(18, data.length, true);
      lv.setUint32(22, data.length, true);
      lv.setUint16(26, nameBytes.length, true);
      local.set(nameBytes, 30);
      local.set(data, 30 + nameBytes.length);
      locals.push(local);

      const central = new Uint8Array(46 + nameBytes.length);
      const cv = new DataView(central.buffer);
      cv.setUint32(0, 0x02014b50, true);
      cv.setUint16(4, 20, true);
      cv.setUint16(6, 20, true);
      cv.setUint16(12, dosTime, true);
      cv.setUint16(14, dosDate, true);
      cv.setUint32(16, crc, true);
      cv.setUint32(20, data.length, true);
      cv.setUint32(24, data.length, true);
      cv.setUint16(28, nameBytes.length, true);
      cv.setUint32(42, offset, true);
      central.set(nameBytes, 46);
      centrals.push(central);
      offset += local.length;
    }
    const centralSize = centrals.reduce((sum, chunk) => sum + chunk.length, 0);
    const end = new Uint8Array(22);
    const ev = new DataView(end.buffer);
    ev.setUint32(0, 0x06054b50, true);
    ev.setUint16(8, entries.length, true);
    ev.setUint16(10, entries.length, true);
    ev.setUint32(12, centralSize, true);
    ev.setUint32(16, offset, true);
    const out = new Uint8Array(offset + centralSize + 22);
    let p = 0;
    for (const chunk of locals) {
      out.set(chunk, p);
      p += chunk.length;
    }
    for (const chunk of centrals) {
      out.set(chunk, p);
      p += chunk.length;
    }
    out.set(end, p);
    return out;
  }

  // Word (.docx): one full-page image per page, assembled in-browser.
  async function exportDocx() {
    if (!ready || !inited) {
      toast("Nothing to export yet");
      return;
    }
    const count = wasm.ink_demo_page_count();
    const encoder = new TextEncoder();
    const xml = (text) => encoder.encode(text);
    const PAGE_W = 5943600; // 6.5in usable width, in EMU
    const PAGE_H = 7772400; // 8.5in usable height, in EMU

    const pages = [];
    for (let index = 0; index < count; index += 1) {
      const canvas = renderPageToCanvas(index, 1600);
      const blob = await canvasToBlob(canvas, "image/png");
      if (!blob) {
        toast("Word export failed");
        return;
      }
      pages.push({ canvas, bytes: new Uint8Array(await blob.arrayBuffer()) });
    }

    const body = [];
    const rels = [];
    const media = [];
    pages.forEach((page, i) => {
      const n = i + 1;
      const rid = `rId${100 + n}`;
      let cx = PAGE_W;
      let cy = Math.round((cx * page.canvas.height) / page.canvas.width);
      if (cy > PAGE_H) {
        cy = PAGE_H;
        cx = Math.round((cy * page.canvas.width) / page.canvas.height);
      }
      if (i > 0) body.push('<w:p><w:r><w:br w:type="page"/></w:r></w:p>');
      body.push(
        `<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0">` +
          `<wp:extent cx="${cx}" cy="${cy}"/><wp:docPr id="${n}" name="Page ${n}"/>` +
          `<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">` +
          `<pic:pic><pic:nvPicPr><pic:cNvPr id="${n}" name="Page ${n}"/><pic:cNvPicPr/></pic:nvPicPr>` +
          `<pic:blipFill><a:blip r:embed="${rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>` +
          `<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="${cx}" cy="${cy}"/></a:xfrm>` +
          `<a:prstGeom prst="rect"><a:noFill/></a:prstGeom></pic:spPr>` +
          `</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>`,
      );
      rels.push(
        `<Relationship Id="${rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/page${n}.png"/>`,
      );
      media.push({ name: `word/media/page${n}.png`, data: page.bytes });
    });

    const contentTypes =
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
      `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">` +
      `<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>` +
      `<Default Extension="xml" ContentType="application/xml"/>` +
      `<Default Extension="png" ContentType="image/png"/>` +
      `<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>` +
      `</Types>`;
    const rootRels =
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
      `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
      `<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>` +
      `</Relationships>`;
    const docRels =
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
      `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
      rels.join("") +
      `</Relationships>`;
    const document =
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
      `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" ` +
      `xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" ` +
      `xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" ` +
      `xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" ` +
      `xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">` +
      `<w:body>${body.join("")}<w:sectPr/></w:body></w:document>`;

    const entries = [
      { name: "[Content_Types].xml", data: xml(contentTypes) },
      { name: "_rels/.rels", data: xml(rootRels) },
      { name: "word/document.xml", data: xml(document) },
      { name: "word/_rels/document.xml.rels", data: xml(docRels) },
      ...media,
    ];

    const zip = buildZip(entries);
    downloadBlob(
      new Blob([zip], {
        type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
      }),
      `inkfinity-${stamp()}.docx`,
    );
    toast(`Exported Word (${count} page${count === 1 ? "" : "s"})`);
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

  // Static screen-space rendition of the paper settings for page-manager
  // thumbnails (the engine plans the strokes, not the paper).
  function applyPaperThumb(el) {
    const sheet = activeSheet();
    const hairline = `linear-gradient(to bottom, ${sheet.line} 0 1px, transparent 1px)`;
    if (paperStyle === "ruled" || paperStyle === "grid") {
      el.style.backgroundImage =
        paperStyle === "grid"
          ? `${hairline}, linear-gradient(to right, ${sheet.line} 0 1px, transparent 1px)`
          : hairline;
      el.style.backgroundSize = paperStyle === "grid" ? "13px 13px" : "100% 13px";
    } else if (paperStyle === "music") {
      el.style.backgroundImage = staffGradient(3, 42, sheet.line);
      el.style.backgroundSize = "100% 42px";
    } else {
      el.style.backgroundImage = "none";
    }
    el.style.backgroundPosition = "0 0";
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
      applyPaperThumb(thumb);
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

  // Paints one engine-planned frame (a flat triangle soup) into a 2D canvas:
  // straight RGBA vertex colors map 1:1 onto canvas2d. Stroking each triangle
  // hides the anti-aliasing seams between adjacent triangles.
  function drawTriangles(ctx, pointer) {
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

  // Paints an engine-planned thumbnail into a 2D canvas.
  function paintThumb(canvasEl, index) {
    const pointer = wasm.ink_demo_thumb(index, canvasEl.width, canvasEl.height);
    if (!pointer) return;
    const ctx = canvasEl.getContext("2d");
    ctx.clearRect(0, 0, canvasEl.width, canvasEl.height);
    drawTriangles(ctx, pointer);
  }

  function addPage() {
    if (!ready || !inited) return;
    const count = wasm.ink_demo_page_add();
    refreshChrome();
    renderPages();
    renderLayers();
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
    renderLayers();
  }

  function removePage(index) {
    if (!ready || !inited) return;
    const count = wasm.ink_demo_page_remove(index);
    if (!count) {
      toast("The last page can't be deleted");
      return;
    }
    // Pages above the removed one shift down; their attachments follow. The
    // deleted page's attachments go with it.
    const moved = new Map();
    for (const [page, list] of attachments) {
      if (page === index) {
        for (const att of list) {
          URL.revokeObjectURL(att.url);
          att.el.remove();
        }
        continue;
      }
      moved.set(page > index ? page - 1 : page, list);
    }
    attachments.clear();
    for (const [page, list] of moved) attachments.set(page, list);
    if (!findAttachment(selectedAttachment)) selectedAttachment = null;
    refreshChrome();
    renderPages();
    renderLayers();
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
  // two pointers always pan + pinch-zoom as one gesture; while the rotate
  // tool is engaged one pointer spins the view instead.
  function rawSurfacePoint(event) {
    // Client → surface device pixels. The canvas covers the viewport, and
    // getBoundingClientRect lies while rotated, so anchor on the window.
    const scale = dpr();
    return { x: event.clientX * scale, y: event.clientY * scale };
  }

  // The view rotation is a shell-side illusion: undo it around the surface
  // center to recover the engine's un-rotated screen coordinates.
  function toEnginePoint(p) {
    if (!viewRotation) return { x: p.x, y: p.y };
    const mx = glCanvas.width / 2;
    const my = glCanvas.height / 2;
    const cos = Math.cos(viewRotation);
    const sin = Math.sin(viewRotation);
    const dx = p.x - mx;
    const dy = p.y - my;
    return { x: mx + dx * cos + dy * sin, y: my - dx * sin + dy * cos };
  }

  function applyViewRotation() {
    // Keep the angle inside (-π, π] so long drags never grow the number.
    viewRotation = ((((viewRotation + Math.PI) % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI)) - Math.PI;
    stage.style.transform = viewRotation
      ? `rotate(${((viewRotation * 180) / Math.PI).toFixed(3)}deg)`
      : "";
  }

  function canvasPoint(event) {
    const point = toEnginePoint(rawSurfacePoint(event));
    point.pressure =
      pen.pressure && event.pointerType === "pen" && event.pressure > 0
        ? event.pressure
        : 0.5;
    return point;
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
    overlayCtx.strokeStyle = `rgba(${r}, ${g}, ${b}, ${pen.opacity * 0.75})`;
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

  // Eraser cursor: a translucent ring on the overlay showing the swept
  // radius (device px), matching the engine's on-screen eraser size.
  function drawEraserCursor(point) {
    clearOverlay();
    if (!point) return;
    overlayCtx.lineWidth = Math.max(1, 2 * dpr());
    overlayCtx.strokeStyle = "rgba(214, 68, 88, 0.9)";
    overlayCtx.fillStyle = "rgba(214, 68, 88, 0.12)";
    overlayCtx.beginPath();
    overlayCtx.arc(point.x, point.y, eraserDeviceRadius(), 0, Math.PI * 2);
    overlayCtx.fill();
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

  // Mirror of submitStroke for the eraser: the staged screen-space sweep is
  // handed to the engine, which cuts the touched length out of each stroke
  // (removing filled/closed shapes whole) as one undoable transaction.
  function submitErase() {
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
    const erased = wasm.ink_demo_erase_submit(count);
    afterCameraChange();
    if (erased) toast("Erased");
  }

  // Paint bucket: a single tap handed to the engine, which fills the
  // topmost closed shape under the point with the current ink (or misses).
  function applyFill(point) {
    if (!ready || !inited) return;
    if (wasm.ink_demo_fill(point.x, point.y)) {
      afterCameraChange();
      toast("Filled");
    } else {
      toast("Tap inside a closed shape");
    }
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
        // Tapping the paper (not an image) drops the attachment selection;
        // images stop propagation, so they never reach this branch.
        if (selectedAttachment) {
          selectedAttachment = null;
          syncAttachments();
        }
        mode = "pan";
      } else if (tool === "rotate") {
        mode = "rotate";
        const raw = rawSurfacePoint(event);
        lastRotateAngle = Math.atan2(
          raw.y - glCanvas.height / 2,
          raw.x - glCanvas.width / 2,
        );
      } else if (tool === "fill") {
        applyFill(point);
      } else if (pen.mode === "eraser") {
        mode = "erase";
        samples = [point];
        drawEraserCursor(point);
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
    } else if (mode === "rotate" && pointers.size === 1) {
      const raw = rawSurfacePoint(event);
      const angle = Math.atan2(raw.y - glCanvas.height / 2, raw.x - glCanvas.width / 2);
      viewRotation += angle - lastRotateAngle;
      lastRotateAngle = angle;
      applyViewRotation();
    } else if (mode === "erase" && pointers.size === 1) {
      samples.push(point);
      drawEraserCursor(point);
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
      // The lift position is the true end of the stroke: stage it too, so
      // the engine's near-closure snap sees where the pen actually
      // stopped, not just the last sampled move.
      if (samples.length) samples.push(canvasPoint(event));
      submitStroke();
    } else if (mode === "rotate" && pointers.size === 0) {
      mode = "idle";
      // A near-upright view snaps flat.
      const snap = (Math.round((viewRotation * 180) / Math.PI) / 180) * Math.PI;
      if (Math.abs(viewRotation - snap) < 0.035) viewRotation = snap;
      applyViewRotation();
    } else if (mode === "erase" && pointers.size === 0) {
      mode = "idle";
      submitErase();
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
    const anchor = toEnginePoint({ x: event.clientX * dpr(), y: event.clientY * dpr() });
    wasm.ink_demo_zoom(Math.exp(-event.deltaY * 0.0015), anchor.x, anchor.y);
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
  const savedPaper = loadPaper();
  if (["ruled", "grid", "music", "blank"].includes(savedPaper.style)) paperStyle = savedPaper.style;
  if (SHEETS.some((sheet) => sheet.id === savedPaper.sheet)) sheetId = savedPaper.sheet;
  sizeCanvases();
  renderLibrary("");
  refreshChrome();
  updateToolChrome();
  syncWheelToColor();
  renderHistory();
  renderSheetSwatches();
  markPaperChips();
  applyPaper();
  showView("library");
})();
