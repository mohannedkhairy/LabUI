/* Nanobubble coalescence loop for the lab display: two bubbles drift together
   (Brownian-style jitter), merge into one volume-conserving bubble that rings
   with damped surface oscillation, then disperses and the pair returns.
   Canvas 2D, theme colours, no dependencies. Honors prefers-reduced-motion. */
(function () {
  "use strict";

  const canvas = document.getElementById("bubble-canvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const readout = document.getElementById("bubble-readout");
  const TAU = Math.PI * 2;
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

  /* Playful instrument scale: volume conservation gives R = cbrt(r1³+r2³). */
  const NM1 = 85, NM2 = 62;
  const NMR = Math.round(Math.cbrt(NM1 ** 3 + NM2 ** 3));

  const APPROACH = 5.0, MERGE = 1.4, RING = 4.0, RESET = 1.2;
  const LOOP = APPROACH + MERGE + RING + RESET;

  let W = 0, H = 0;
  function resize() {
    const dpr = window.devicePixelRatio || 1;
    const rect = canvas.getBoundingClientRect();
    W = rect.width; H = rect.height;
    canvas.width = Math.max(1, Math.round(W * dpr));
    canvas.height = Math.max(1, Math.round(H * dpr));
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (reduced) drawStatic();
  }
  new ResizeObserver(resize).observe(canvas);

  let C = readColors();
  function readColors() {
    const s = getComputedStyle(document.documentElement);
    const get = (k) => s.getPropertyValue(k).trim() || "#888888";
    return { a: get("--data"), b: get("--signal") };
  }
  setInterval(() => { C = readColors(); }, 5000);

  function rgba(hex, alpha) {
    const h = hex.replace("#", "");
    const n = parseInt(h.length === 3 ? h.split("").map((c) => c + c).join("") : h, 16);
    return "rgba(" + ((n >> 16) & 255) + "," + ((n >> 8) & 255) + "," + (n & 255) + "," + alpha + ")";
  }

  function bubble(x, y, r, color, alpha, squash) {
    if (r <= 0.5 || alpha <= 0.01) return;
    const q = squash || 0;
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.translate(x, y);
    ctx.scale(1 + q, 1 - q);
    const g = ctx.createRadialGradient(-r * 0.35, -r * 0.4, r * 0.1, 0, 0, r);
    g.addColorStop(0, rgba(color, 0.20));
    g.addColorStop(0.75, rgba(color, 0.05));
    g.addColorStop(1, rgba(color, 0.14));
    ctx.fillStyle = g;
    ctx.beginPath(); ctx.arc(0, 0, r, 0, TAU); ctx.fill();
    ctx.strokeStyle = rgba(color, 0.85);
    ctx.lineWidth = 1.6;
    ctx.stroke();
    ctx.beginPath(); ctx.arc(-r * 0.35, -r * 0.42, r * 0.16, 0, TAU);
    ctx.fillStyle = "rgba(255,255,255,0.30)";
    ctx.fill();
    ctx.restore();
  }

  /* Merged bubble carries both parents' colours across its body. */
  function merged(x, y, r, alpha, squash) {
    if (r <= 0.5 || alpha <= 0.01) return;
    const q = squash || 0;
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.translate(x, y);
    ctx.scale(1 + q, 1 - q);
    const g = ctx.createLinearGradient(-r, -r, r, r);
    g.addColorStop(0, rgba(C.a, 0.16));
    g.addColorStop(1, rgba(C.b, 0.16));
    ctx.fillStyle = g;
    ctx.beginPath(); ctx.arc(0, 0, r, 0, TAU); ctx.fill();
    const rim = ctx.createLinearGradient(-r, 0, r, 0);
    rim.addColorStop(0, rgba(C.a, 0.9));
    rim.addColorStop(1, rgba(C.b, 0.9));
    ctx.strokeStyle = rim;
    ctx.lineWidth = 1.8;
    ctx.stroke();
    ctx.beginPath(); ctx.arc(-r * 0.35, -r * 0.42, r * 0.14, 0, TAU);
    ctx.fillStyle = "rgba(255,255,255,0.30)";
    ctx.fill();
    ctx.restore();
  }

  const ease = (p) => p * p * (3 - 2 * p);
  const lerp = (a, b, p) => a + (b - a) * p;

  function geometry() {
    const r1 = Math.min(W, H) * 0.17;
    const r2 = r1 * (NM2 / NM1);
    const R = Math.cbrt(r1 ** 3 + r2 ** 3);
    return { r1, r2, R, cx: W / 2, cy: H / 2 };
  }

  function setReadout(text) {
    if (readout && readout.textContent !== text) readout.textContent = text;
  }

  function frame(t) {
    ctx.clearRect(0, 0, W, H);
    const { r1, r2, R, cx, cy } = geometry();
    const jitter = (f, ph) => Math.sin(t * f + ph) * H * 0.035;

    if (t < APPROACH) {
      const p = ease(t / APPROACH);
      const x1 = lerp(cx - W * 0.34, cx - r1 * 0.5, p);
      const x2 = lerp(cx + W * 0.34, cx + r2 * 0.5, p);
      const breathe = 1 + 0.03 * Math.sin(t * 2.1);
      bubble(x1, cy + jitter(1.3, 0), r1 * breathe, C.a, 1);
      bubble(x2, cy + jitter(1.7, 2.1), r2 * breathe, C.b, 1);
      setReadout("r₁ " + NM1 + " nm · r₂ " + NM2 + " nm · approaching");
    } else if (t < APPROACH + MERGE) {
      const p = ease((t - APPROACH) / MERGE);
      const x1 = lerp(cx - r1 * 0.5, cx - R * 0.18, p);
      const x2 = lerp(cx + r2 * 0.5, cx + R * 0.18, p);
      bubble(x1, cy, r1, C.a, 1 - p);
      bubble(x2, cy, r2, C.b, 1 - p);
      merged(cx, cy, R * (0.82 + 0.18 * p), p, 0.10 * Math.sin(p * Math.PI));
      setReadout("contact · neck growth · coalescing");
    } else if (t < APPROACH + MERGE + RING) {
      const s = t - APPROACH - MERGE;
      const w = 0.11 * Math.exp(-1.1 * s) * Math.sin(9 * s);
      const y = cy - H * 0.05 * ease(s / RING);
      merged(cx, y, R, 1, w);
      setReadout("R " + NMR + " nm · volume conserved · surface ringing");
    } else {
      const p = ease((t - APPROACH - MERGE - RING) / RESET);
      merged(cx, cy - H * 0.05, R * (1 - 0.15 * p), 1 - p);
      const x1 = cx - W * 0.34, x2 = cx + W * 0.34;
      bubble(x1, cy, r1, C.a, p);
      bubble(x2, cy, r2, C.b, p);
      setReadout("dispersing · next pair");
    }
  }

  function drawStatic() {
    ctx.clearRect(0, 0, W, H);
    const { R, cx, cy } = geometry();
    merged(cx, cy, R, 1, 0);
    setReadout("R " + NMR + " nm · volume conserved");
  }

  resize();
  if (reduced) { drawStatic(); return; }
  const start = performance.now();
  (function loop(now) {
    frame(((now - start) / 1000) % LOOP);
    requestAnimationFrame(loop);
  })(start);
})();