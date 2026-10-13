"use strict";

// Inkfinity tablet demo shell. Loads the Rust core compiled for wasm32
// (`demo.wasm`, built from `crates/wasm`; see README.md) and drives it
// through the `ink_demo_*` C-ABI:
//   - one finger / stylus / mouse draws through the real stroke input
//     pipeline (capture -> smooth -> simplify -> fit -> history),
//   - two fingers pan and pinch-zoom through the floating-origin viewport
//     (each gesture coalesces into one undo step, exactly like the app),
//   - Undo / Redo run the real document history; Export downloads the page
//     as a real `.inkp` file encoded by the INKF codec.
// The frame arrives as a flat triangle soup in surface pixels with straight
// RGBA vertex colors; this file just uploads it to WebGL.

(async function main() {
  const glCanvas = document.getElementById("gl");
  const overlay = document.getElementById("overlay");
  const status = document.getElementById("status");
  const hint = document.getElementById("hint");
  const undoButton = document.getElementById("undo");
  const redoButton = document.getElementById("redo");

  try {
    // ---- The wasm module (the core expects a host entropy import).
    let wasm = null;
    const imports = {
      env: {
        ink_host_entropy_fill(dest, len) {
          crypto.getRandomValues(new Uint8Array(wasm.memory.buffer, dest, len));
          return 0;
        },
      },
    };
    const fetched = await fetch("demo.wasm");
    if (!fetched.ok) throw new Error(`demo.wasm: HTTP ${fetched.status}`);
    const { instance } = await WebAssembly.instantiate(
      await fetched.arrayBuffer(),
      imports,
    );
    wasm = instance.exports;

    // ---- WebGL: one shader, surface-pixel positions -> clip space.
    const gl = glCanvas.getContext("webgl", { antialias: true, alpha: false });
    if (!gl) throw new Error("WebGL unavailable");
    function compile(type, source) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        throw new Error(gl.getShaderInfoLog(shader));
      }
      return shader;
    }
    const program = gl.createProgram();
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
    const positionLoc = gl.getAttribLocation(program, "a_position");
    const colorLoc = gl.getAttribLocation(program, "a_color");
    const surfaceLoc = gl.getUniformLocation(program, "u_surface");
    const vbo = gl.createBuffer();
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.clearColor(0.973, 0.976, 0.99, 1.0);

    const overlayCtx = overlay.getContext("2d");
    const dpr = () => window.devicePixelRatio || 1;

    // ---- Frame upload: header ([vertex_count][triangle_count]) + soup.
    let vertexCount = 0;
    let inited = false;

    function uploadFrame() {
      const pointer = wasm.ink_demo_frame();
      if (!pointer) { vertexCount = 0; return; }
      const header = new Uint32Array(wasm.memory.buffer, pointer, 2);
      vertexCount = header[0];
      const triangles = header[1];
      const data = new Float32Array(wasm.memory.buffer, pointer + 8, vertexCount * 6);
      gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.DYNAMIC_DRAW);
      status.textContent =
        `${wasm.ink_demo_object_count()} objects · ` +
        `${triangles.toLocaleString()} tris · ` +
        `${Math.round(wasm.ink_demo_zoom_level() * 100)}%`;
      undoButton.disabled = !wasm.ink_demo_can_undo();
      redoButton.disabled = !wasm.ink_demo_can_redo();
    }

    function draw() {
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

    function resize() {
      const scale = dpr();
      const width = Math.max(1, Math.round(window.innerWidth * scale));
      const height = Math.max(1, Math.round(window.innerHeight * scale));
      if (glCanvas.width === width && glCanvas.height === height) return;
      glCanvas.width = width;
      glCanvas.height = height;
      overlay.width = width;
      overlay.height = height;
      if (inited) {
        wasm.ink_demo_resize(width, height);
      } else {
        wasm.ink_demo_init(width, height);
        inited = true;
        setTimeout(() => hint.classList.add("hidden"), 6000);
      }
      uploadFrame();
      draw();
    }
    window.addEventListener("resize", resize);
    window.addEventListener("orientationchange", () => setTimeout(resize, 60));

    // ---- Pointer input: one pointer draws, two pointers pan + pinch-zoom.
    const pointers = new Map();
    let mode = "idle"; // "draw" | "gesture" | "idle"
    let samples = [];
    let lastMidpoint = null;
    let lastDistance = 0;

    function canvasPoint(event) {
      const rect = glCanvas.getBoundingClientRect();
      const point = {
        x: (event.clientX - rect.left) * (glCanvas.width / rect.width),
        y: (event.clientY - rect.top) * (glCanvas.height / rect.height),
        pressure: event.pointerType === "pen" && event.pressure > 0 ? event.pressure : 0.5,
      };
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
      const scale = dpr();
      overlayCtx.lineWidth = 2.5 * scale;
      overlayCtx.strokeStyle = "rgba(30, 32, 48, 0.55)";
      overlayCtx.lineCap = "round";
      overlayCtx.lineJoin = "round";
      overlayCtx.beginPath();
      for (let index = 0; index < samples.length; index += 1) {
        const sample = samples[index];
        if (index === 0) overlayCtx.moveTo(sample.x, sample.y);
        else overlayCtx.lineTo(sample.x, sample.y);
      }
      overlayCtx.stroke();
    }

    function submitStroke() {
      const count = Math.min(samples.length, wasm.ink_demo_samples_capacity());
      const captured = samples;
      samples = [];
      clearOverlay();
      if (!count) return;
      const pointer = wasm.ink_demo_samples_ptr();
      const staging = new Float64Array(wasm.memory.buffer, pointer, count * 3);
      for (let index = 0; index < count; index += 1) {
        staging[index * 3] = captured[index].x;
        staging[index * 3 + 1] = captured[index].y;
        staging[index * 3 + 2] = captured[index].pressure;
      }
      wasm.ink_demo_stroke_submit(count);
      uploadFrame();
      draw();
    }

    glCanvas.addEventListener("pointerdown", (event) => {
      hint.classList.add("hidden");
      glCanvas.setPointerCapture(event.pointerId);
      pointers.set(event.pointerId, canvasPoint(event));
      if (pointers.size === 1) {
        mode = "draw";
        samples = [canvasPoint(event)];
      } else if (pointers.size === 2) {
        samples = [];
        clearOverlay();
        mode = "gesture";
        const metrics = gestureMetrics();
        lastMidpoint = metrics.midpoint;
        lastDistance = metrics.distance;
      }
    });

    glCanvas.addEventListener("pointermove", (event) => {
      if (!pointers.has(event.pointerId)) return;
      const point = canvasPoint(event);
      pointers.set(event.pointerId, point);
      if (mode === "draw" && pointers.size === 1) {
        samples.push(point);
        drawPreview();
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
        uploadFrame();
        draw();
      }
    });

    function release(event) {
      if (!pointers.delete(event.pointerId)) return;
      if (mode === "draw" && pointers.size === 0) {
        mode = "idle";
        submitStroke();
      } else if (mode === "gesture" && pointers.size < 2) {
        wasm.ink_demo_gesture_end();
        mode = "idle";
      }
    }
    glCanvas.addEventListener("pointerup", release);
    glCanvas.addEventListener("pointercancel", release);

    // ---- Desktop conveniences: wheel zoom.
    let wheelSealTimer = 0;
    window.addEventListener("wheel", (event) => {
      event.preventDefault();
      const rect = glCanvas.getBoundingClientRect();
      const anchorX = (event.clientX - rect.left) * (glCanvas.width / rect.width);
      const anchorY = (event.clientY - rect.top) * (glCanvas.height / rect.height);
      wasm.ink_demo_zoom(Math.exp(-event.deltaY * 0.0015), anchorX, anchorY);
      uploadFrame();
      draw();
      clearTimeout(wheelSealTimer);
      wheelSealTimer = setTimeout(() => wasm.ink_demo_gesture_end(), 250);
    }, { passive: false });

    // ---- Header actions.
    undoButton.addEventListener("click", () => {
      wasm.ink_demo_undo();
      uploadFrame();
      draw();
    });
    redoButton.addEventListener("click", () => {
      wasm.ink_demo_redo();
      uploadFrame();
      draw();
    });
    document.getElementById("reset").addEventListener("click", () => {
      wasm.ink_demo_reset_view();
      uploadFrame();
      draw();
    });
    document.getElementById("export").addEventListener("click", () => {
      const pointer = wasm.ink_demo_export_ptr();
      if (!pointer) {
        status.textContent = "export failed";
        return;
      }
      const length = new DataView(wasm.memory.buffer).getUint32(pointer, true);
      const bytes = new Uint8Array(wasm.memory.buffer, pointer + 4, length).slice();
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
      link.download = `inkfinity-${new Date().toISOString().replaceAll(":", "-")}.inkp`;
      link.click();
      URL.revokeObjectURL(link.href);
      status.textContent = `exported ${length.toLocaleString()} bytes`;
    });

    resize();
  } catch (error) {
    status.textContent = `failed: ${error.message}`;
    console.error(error);
  }
})();
