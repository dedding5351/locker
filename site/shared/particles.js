// Locker Shared Ambient Sunlit-Library Aurora & Dust Atmosphere (vanilla ES module, zero dependencies).
// Calm, autonomous watercolor aurora washes + fine sunlit dust motes + delicate paper-shimmer slivers.

const THEME_PALETTES = {
  light: {
    cobalt: {
      aurora: [
        [43, 74, 203, 0.24],
        [14, 165, 233, 0.22],
        [124, 58, 237, 0.18],
        [245, 158, 11, 0.12],
      ],
      motes: [
        [37, 99, 235, 0.54],
        [14, 165, 233, 0.56],
        [124, 58, 237, 0.46],
        [217, 119, 6, 0.42],
      ],
      slivers: [
        [43, 74, 203, 0.25],
        [14, 165, 233, 0.24],
        [217, 119, 6, 0.22],
      ],
    },
    indigo: {
      aurora: [
        [79, 70, 229, 0.24],
        [147, 51, 234, 0.2],
        [37, 99, 235, 0.2],
        [245, 158, 11, 0.11],
      ],
      motes: [
        [79, 70, 229, 0.54],
        [147, 51, 234, 0.5],
        [59, 130, 246, 0.52],
        [217, 119, 6, 0.4],
      ],
      slivers: [
        [79, 70, 229, 0.25],
        [147, 51, 234, 0.23],
        [217, 119, 6, 0.2],
      ],
    },
    forest: {
      aurora: [
        [15, 118, 92, 0.23],
        [16, 185, 129, 0.21],
        [14, 165, 233, 0.19],
        [245, 158, 11, 0.12],
      ],
      motes: [
        [15, 118, 92, 0.54],
        [16, 185, 129, 0.54],
        [14, 165, 233, 0.48],
        [217, 119, 6, 0.42],
      ],
      slivers: [
        [15, 118, 92, 0.24],
        [16, 185, 129, 0.24],
        [217, 119, 6, 0.22],
      ],
    },
    slate: {
      aurora: [
        [51, 65, 85, 0.19],
        [71, 95, 138, 0.2],
        [59, 91, 219, 0.16],
        [217, 119, 6, 0.09],
      ],
      motes: [
        [51, 65, 85, 0.46],
        [71, 95, 138, 0.48],
        [59, 91, 219, 0.42],
        [180, 120, 42, 0.36],
      ],
      slivers: [
        [51, 65, 85, 0.22],
        [71, 95, 138, 0.23],
        [180, 120, 42, 0.19],
      ],
    },
  },
  dark: {
    cobalt: {
      aurora: [
        [99, 135, 255, 0.16],
        [56, 189, 248, 0.12],
        [192, 132, 252, 0.11],
        [253, 224, 71, 0.05],
      ],
      motes: [
        [165, 194, 255, 0.5],
        [125, 211, 252, 0.46],
        [216, 180, 254, 0.42],
        [253, 224, 71, 0.34],
      ],
      slivers: [
        [147, 179, 255, 0.28],
        [125, 211, 252, 0.26],
        [253, 224, 71, 0.22],
      ],
    },
    indigo: {
      aurora: [
        [129, 120, 255, 0.16],
        [167, 139, 250, 0.12],
        [96, 165, 250, 0.11],
        [253, 224, 71, 0.045],
      ],
      motes: [
        [180, 174, 255, 0.5],
        [216, 180, 254, 0.44],
        [147, 197, 253, 0.44],
        [253, 224, 71, 0.32],
      ],
      slivers: [
        [165, 159, 255, 0.28],
        [216, 180, 254, 0.24],
        [253, 224, 71, 0.2],
      ],
    },
    forest: {
      aurora: [
        [52, 211, 153, 0.14],
        [16, 185, 129, 0.11],
        [56, 189, 248, 0.11],
        [253, 224, 71, 0.045],
      ],
      motes: [
        [134, 239, 199, 0.5],
        [86, 212, 173, 0.46],
        [125, 211, 252, 0.42],
        [253, 224, 71, 0.32],
      ],
      slivers: [
        [110, 231, 183, 0.28],
        [125, 211, 252, 0.24],
        [253, 224, 71, 0.22],
      ],
    },
    slate: {
      aurora: [
        [148, 163, 184, 0.13],
        [123, 156, 255, 0.1],
        [203, 213, 225, 0.09],
        [253, 224, 71, 0.035],
      ],
      motes: [
        [203, 213, 225, 0.44],
        [148, 163, 184, 0.4],
        [165, 194, 255, 0.4],
        [253, 224, 71, 0.28],
      ],
      slivers: [
        [203, 213, 225, 0.24],
        [165, 190, 255, 0.22],
        [253, 224, 71, 0.18],
      ],
    },
  },
};

function rgba(tuple, alphaScale = 1) {
  const [r, g, b, a] = tuple;
  return `rgba(${r}, ${g}, ${b}, ${(a * alphaScale).toFixed(4)})`;
}

function createRng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

function defaultGetAccent() {
  return (
    (typeof document !== "undefined" &&
      document.documentElement.getAttribute("data-accent")) ||
    "cobalt"
  );
}

function defaultGetTheme() {
  if (typeof document === "undefined") return "light";
  const attr = document.documentElement.getAttribute("data-theme");
  return attr === "dark" || document.documentElement.classList.contains("dark")
    ? "dark"
    : "light";
}

function resolvePalette(getTheme, getAccent) {
  const theme = getTheme() === "dark" ? "dark" : "light";
  const accentRaw = getAccent();
  const group = THEME_PALETTES[theme];
  return { theme, colors: group[accentRaw] || group.cobalt };
}

export function initParticleField(
  canvasEl,
  {
    variant = "hero",
    getAccent = defaultGetAccent,
    getTheme = defaultGetTheme,
  } = {},
) {
  if (!canvasEl || typeof window === "undefined") {
    return { refreshPalette: () => {}, destroy: () => {} };
  }

  const ctx = canvasEl.getContext("2d");
  if (!ctx) {
    return { refreshPalette: () => {}, destroy: () => {} };
  }

  const reducedMotionMq = window.matchMedia("(prefers-reduced-motion: reduce)");
  let reducedMotion = reducedMotionMq.matches;
  let { theme: activeTheme, colors: palette } = resolvePalette(getTheme, getAccent);
  let width = 0;
  let height = 0;
  let dpr = 1;
  let auroraClouds = [];
  let dustMotes = [];
  let paperSlivers = [];
  let isVisible = true;
  let rafId = 0;
  let lastTs = 0;
  let elapsed = variant === "closing" ? 6.2 : 1.8;
  let destroyed = false;

  const seedAtmosphere = (w, h) => {
    const isNarrow = w < 640;
    const isClosing = variant === "closing";
    const rand = createRng(isClosing ? 91831 : 42719);

    // Layer 1: Rich slow-drifting watercolor aurora washes around top & flanks
    const flankAnchors = isClosing
      ? [
          [0.12, 0.22],
          [0.88, 0.24],
          [0.18, 0.78],
          [0.84, 0.76],
          [0.5, 0.14],
          [0.52, 0.86],
        ]
      : [
          [0.12, 0.14],
          [0.88, 0.16],
          [0.24, 0.56],
          [0.78, 0.54],
          [0.5, 0.06],
          [0.08, 0.44],
          [0.92, 0.42],
        ];

    auroraClouds = flankAnchors.map(([ax, ay], idx) => ({
      baseX: (ax + (rand() - 0.5) * 0.08) * w,
      baseY: (ay + (rand() - 0.5) * 0.08) * h,
      radius: (isNarrow ? 165 : 275) + rand() * (isNarrow ? 105 : 175),
      ampX: 28 + rand() * 42,
      ampY: 20 + rand() * 32,
      speedX: 0.11 + rand() * 0.13,
      speedY: 0.09 + rand() * 0.11,
      phase: rand() * Math.PI * 2,
      colorIdx: idx % 4,
    }));

    // Layer 2: Fine sunlit-library dust motes (1.2px-3.4px core, smooth radial glow, zero outlines)
    const moteCount = isNarrow ? 22 : isClosing ? 36 : 42;
    dustMotes = Array.from({ length: moteCount }, (_, idx) => {
      const depth = 0.4 + rand() * 0.6;
      const coreRadius = 1.2 + rand() * 2.2;
      return {
        x: rand() * w,
        y: rand() * h,
        vx: (2.2 + rand() * 5.2) * (idx % 3 === 0 ? -0.45 : 0.65) * depth,
        vy: -(5.0 + rand() * 8.0) * depth,
        coreRadius,
        glowRadius: coreRadius * 2.9,
        phase: rand() * Math.PI * 2,
        twinkleSpeed: 0.75 + rand() * 1.15,
        depth,
        colorIdx: idx % 4,
      };
    });

    // Layer 3: Whisper-delicate tilted paper-shimmer / bookmark slivers (8x2px - 14x3px)
    const sliverCount = isNarrow ? 5 : isClosing ? 8 : 10;
    paperSlivers = Array.from({ length: sliverCount }, (_, idx) => {
      const depth = 0.5 + rand() * 0.5;
      const sideBias =
        idx % 2 === 0 ? 0.06 + rand() * 0.28 : 0.66 + rand() * 0.28;
      return {
        x: sideBias * w,
        y: rand() * h,
        vx: (2.5 + rand() * 4.5) * depth,
        vy: -(4.0 + rand() * 6.5) * depth,
        len: 8 + rand() * 6,
        thickness: 2 + rand() * 1,
        baseAngle: -0.55 + (rand() - 0.5) * 0.5,
        swayAmp: 0.12 + rand() * 0.12,
        phase: rand() * Math.PI * 2,
        depth,
        colorIdx: idx % 3,
      };
    });
  };

  const resize = () => {
    const rect = canvasEl.getBoundingClientRect();
    const nextW = Math.max(1, Math.round(rect.width || canvasEl.clientWidth || 320));
    const nextH = Math.max(1, Math.round(rect.height || canvasEl.clientHeight || 320));
    const nextDpr = Math.min(2, window.devicePixelRatio || 1);

    if (nextW === width && nextH === height && nextDpr === dpr) return;

    const prevW = width;
    const prevH = height;
    width = nextW;
    height = nextH;
    dpr = nextDpr;

    canvasEl.width = Math.round(width * dpr);
    canvasEl.height = Math.round(height * dpr);

    if (prevW === 0 || prevH === 0 || Math.abs(prevW - width) > 150) {
      seedAtmosphere(width, height);
    } else {
      const sx = width / prevW;
      const sy = height / prevH;
      for (const c of auroraClouds) {
        c.baseX *= sx;
        c.baseY *= sy;
      }
      for (const m of dustMotes) {
        m.x *= sx;
        m.y *= sy;
      }
      for (const sl of paperSlivers) {
        sl.x *= sx;
        sl.y *= sy;
      }
    }
    draw(0);
  };

  const edgeEnvelope = (x, y) => {
    if (variant === "closing") {
      const vFade = Math.min(
        y / Math.max(1, height * 0.14),
        (height - y) / Math.max(1, height * 0.14),
        1,
      );
      const hFade = Math.min(
        x / Math.max(1, width * 0.06),
        (width - x) / Math.max(1, width * 0.06),
        1,
      );
      return Math.max(0, Math.min(1, vFade * hFade));
    }
    return Math.max(0, Math.min(1, (height - y) / Math.max(1, height * 0.2)));
  };

  // Soft center clearing over central headline & CTA so text stays effortlessly crisp
  const centerClarityFactor = (x, y, minFactor) => {
    const cx = width * 0.5;
    const cy = variant === "hero" ? height * 0.3 : height * 0.48;
    const rx = Math.max(160, width * 0.28);
    const ry = Math.max(110, height * 0.25);
    const nx = (x - cx) / rx;
    const ny = (y - cy) / ry;
    const d = Math.hypot(nx, ny);
    const t = Math.max(0, Math.min(1, (d - 0.35) / 0.95));
    const smooth = t * t * (3 - 2 * t);
    return minFactor + (1 - minFactor) * smooth;
  };

  const drawAuroraCloud = (x, y, radius, colorTuple, alphaScale) => {
    if (alphaScale <= 0.01) return;
    const grad = ctx.createRadialGradient(x, y, 0, x, y, radius);
    grad.addColorStop(0, rgba(colorTuple, alphaScale));
    grad.addColorStop(0.42, rgba(colorTuple, alphaScale * 0.55));
    grad.addColorStop(0.76, rgba(colorTuple, alphaScale * 0.16));
    grad.addColorStop(1, "rgba(0, 0, 0, 0)");
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.arc(x, y, radius, 0, Math.PI * 2);
    ctx.fill();
  };

  const drawDustMote = (x, y, glowRadius, colorTuple, alphaScale) => {
    if (alphaScale <= 0.02) return;
    const grad = ctx.createRadialGradient(x, y, 0, x, y, glowRadius);
    grad.addColorStop(0, rgba(colorTuple, alphaScale));
    grad.addColorStop(0.34, rgba(colorTuple, alphaScale * 0.58));
    grad.addColorStop(0.72, rgba(colorTuple, alphaScale * 0.14));
    grad.addColorStop(1, "rgba(0, 0, 0, 0)");
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.arc(x, y, glowRadius, 0, Math.PI * 2);
    ctx.fill();
  };

  const drawPaperSliver = (x, y, len, thickness, angle, colorTuple, alphaScale) => {
    if (alphaScale <= 0.02) return;
    const half = len * 0.5;
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(angle);
    const grad = ctx.createLinearGradient(-half, 0, half, 0);
    grad.addColorStop(0, "rgba(0, 0, 0, 0)");
    grad.addColorStop(0.28, rgba(colorTuple, alphaScale * 0.85));
    grad.addColorStop(0.5, rgba(colorTuple, alphaScale));
    grad.addColorStop(0.72, rgba(colorTuple, alphaScale * 0.85));
    grad.addColorStop(1, "rgba(0, 0, 0, 0)");
    ctx.strokeStyle = grad;
    ctx.lineWidth = thickness;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(-half, 0);
    ctx.lineTo(half, 0);
    ctx.stroke();
    ctx.restore();
  };

  const draw = (dt) => {
    if (width <= 0 || height <= 0) return;
    elapsed += dt;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);

    const isLight = activeTheme === "light";

    // Layer 1: Slow-drifting watercolor aurora washes
    for (const c of auroraClouds) {
      const cx = c.baseX + Math.sin(elapsed * c.speedX + c.phase) * c.ampX;
      const cy = c.baseY + Math.cos(elapsed * c.speedY + c.phase) * c.ampY;
      const pulse = 0.86 + 0.14 * Math.sin(elapsed * 0.4 + c.phase);
      const clarity = centerClarityFactor(cx, cy, isLight ? 0.48 : 0.78);
      drawAuroraCloud(cx, cy, c.radius, palette.aurora[c.colorIdx], pulse * clarity);
    }

    // Layer 2: Fine sunlit-library dust motes
    for (const m of dustMotes) {
      if (dt > 0) {
        const swayX = Math.sin(elapsed * 0.44 + m.y * 0.007 + m.phase) * 7 * m.depth;
        const swayY = Math.cos(elapsed * 0.34 + m.x * 0.005 + m.phase) * 3 * m.depth;
        m.x += (m.vx + swayX) * dt;
        m.y += (m.vy + swayY) * dt;

        if (m.y < -18) {
          m.y = height + 14;
          m.x = (m.x + width * 0.19) % width;
        }
        if (m.x < -18) m.x = width + 14;
        else if (m.x > width + 18) m.x = -14;
      }

      const env = edgeEnvelope(m.x, m.y);
      const clarity = centerClarityFactor(m.x, m.y, isLight ? 0.42 : 0.72);
      const twinkle = 0.52 + 0.48 * Math.sin(elapsed * m.twinkleSpeed + m.phase);
      drawDustMote(m.x, m.y, m.glowRadius, palette.motes[m.colorIdx], env * clarity * twinkle);
    }

    // Layer 3: Whisper-delicate tilted paper-shimmer slivers
    for (const sl of paperSlivers) {
      if (dt > 0) {
        const driftX = Math.sin(elapsed * 0.36 + sl.phase + sl.y * 0.005) * 6 * sl.depth;
        sl.x += (sl.vx + driftX) * dt;
        sl.y += sl.vy * dt;

        if (sl.y < -20) {
          sl.y = height + 16;
          sl.x = (sl.x + width * 0.27) % width;
        }
        if (sl.x < -20) sl.x = width + 16;
        else if (sl.x > width + 20) sl.x = -16;
      }

      const env = edgeEnvelope(sl.x, sl.y);
      const clarity = centerClarityFactor(sl.x, sl.y, isLight ? 0.32 : 0.6);
      const breath = 0.58 + 0.42 * Math.sin(elapsed * 0.62 + sl.phase);
      const angle = sl.baseAngle + Math.sin(elapsed * 0.45 + sl.phase) * sl.swayAmp;
      drawPaperSliver(
        sl.x,
        sl.y,
        sl.len,
        sl.thickness,
        angle,
        palette.slivers[sl.colorIdx],
        env * clarity * breath,
      );
    }
  };

  const stop = () => {
    if (rafId) {
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    }
    lastTs = 0;
  };

  const tick = (ts) => {
    if (destroyed || !isVisible || reducedMotion) {
      stop();
      return;
    }
    const dt = lastTs > 0 ? Math.min(0.05, Math.max(0, (ts - lastTs) / 1000)) : 0.016;
    lastTs = ts;
    draw(dt);
    rafId = window.requestAnimationFrame(tick);
  };

  const ensureRunning = () => {
    if (!destroyed && isVisible && !reducedMotion && !rafId) {
      lastTs = 0;
      rafId = window.requestAnimationFrame(tick);
    }
  };

  const onVisibilityChange = () => {
    if (document.hidden) stop();
    else ensureRunning();
  };

  const onMotionChange = (event) => {
    reducedMotion = event.matches;
    if (reducedMotion) {
      stop();
      draw(0);
    } else {
      ensureRunning();
    }
  };

  let ro = null;
  if (typeof ResizeObserver !== "undefined") {
    ro = new ResizeObserver(() => resize());
    ro.observe(canvasEl);
  }
  window.addEventListener("resize", resize, { passive: true });
  document.addEventListener("visibilitychange", onVisibilityChange);
  reducedMotionMq.addEventListener("change", onMotionChange);

  let io = null;
  if (typeof IntersectionObserver !== "undefined") {
    io = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        isVisible = Boolean(entry && entry.isIntersecting);
        if (isVisible) {
          if (reducedMotion) draw(0);
          else ensureRunning();
        } else {
          stop();
        }
      },
      { threshold: 0.01 },
    );
    io.observe(canvasEl);
  }

  resize();
  if (reducedMotion) {
    draw(0);
  } else {
    ensureRunning();
  }

  return {
    refreshPalette() {
      const resolved = resolvePalette(getTheme, getAccent);
      activeTheme = resolved.theme;
      palette = resolved.colors;
      draw(0);
    },
    destroy() {
      destroyed = true;
      stop();
      if (ro) ro.disconnect();
      if (io) io.disconnect();
      window.removeEventListener("resize", resize);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      reducedMotionMq.removeEventListener("change", onMotionChange);
    },
  };
}
