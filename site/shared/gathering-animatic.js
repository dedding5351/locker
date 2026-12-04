// Locker Shared Gathering Animatic & Scroll Settle (vanilla ES module, zero dependencies).
// Drives the "Magnetic Chaos-to-Calm Shelf" scroll choreography and subtle 3D window settle.

const DESKTOP_BP = 900;

// Art-directed desk-chaos poses (cards 0 and 4 pull gently inward so zero horizontal overflow occurs)
const DESKTOP_POSES = [
  { x: 26, y: 24, rot: -7.5, scale: 0.96, z: 2, arcY: -18, stagger: 0.0 },
  { x: 10, y: -12, rot: 4.8, scale: 0.98, z: 4, arcY: -24, stagger: 0.05 },
  { x: -2, y: 18, rot: -3.4, scale: 1.01, z: 5, arcY: -22, stagger: 0.09 },
  { x: -14, y: -14, rot: 6.2, scale: 0.97, z: 3, arcY: -26, stagger: 0.13 },
  { x: -28, y: 20, rot: -6.4, scale: 0.96, z: 1, arcY: -18, stagger: 0.17 },
];

// Overflow-safe mobile poses (strictly within ±8px X and ±3.5deg tilt for 390px viewports)
const MOBILE_POSES = [
  { x: -7, y: 6, rot: -3.2, scale: 0.985, z: 2, arcY: -6, stagger: 0.0 },
  { x: 8, y: -4, rot: 2.8, scale: 0.99, z: 4, arcY: -6, stagger: 0.05 },
  { x: -6, y: 5, rot: -2.4, scale: 0.99, z: 5, arcY: -6, stagger: 0.09 },
  { x: 7, y: -5, rot: 3.1, scale: 0.985, z: 3, arcY: -6, stagger: 0.13 },
  { x: -5, y: 6, rot: -2.6, scale: 0.985, z: 1, arcY: -6, stagger: 0.17 },
];

function clamp(v, lo, hi) {
  return v < lo ? lo : v > hi ? hi : v;
}

function lerp(a, b, t) {
  return a + (b - a) * t;
}

function easeOutCubic(t) {
  const m = 1 - t;
  return 1 - m * m * m;
}

function smoothstep(edge0, edge1, x) {
  const t = clamp((x - edge0) / Math.max(0.0001, edge1 - edge0), 0, 1);
  return t * t * (3 - 2 * t);
}

function defaultGetReducedMotion() {
  return (
    typeof window !== "undefined" &&
    Boolean(window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches)
  );
}

export function initGatheringAnimatic({
  stageEl,
  cards = null,
  captionChaosEl = null,
  captionCalmEl = null,
  sheenEl = null,
  settleEls = null,
  getReducedMotion = defaultGetReducedMotion,
} = {}) {
  if (typeof window === "undefined") {
    return { refresh: () => {}, onScroll: () => {}, destroy: () => {} };
  }

  const cardNodes = cards
    ? Array.from(cards).filter(Boolean)
    : stageEl
      ? Array.from(stageEl.querySelectorAll("[data-folio-index]"))
      : [];

  const resolvedCaptionChaos =
    captionChaosEl || (stageEl ? stageEl.querySelector("[data-caption-chaos]") : null);
  const resolvedCaptionCalm =
    captionCalmEl || (stageEl ? stageEl.querySelector("[data-caption-calm]") : null);
  const resolvedSheen =
    sheenEl || (stageEl ? stageEl.querySelector("[data-shelf-sheen]") : null);

  const settleNodes = settleEls
    ? Array.from(settleEls).filter(Boolean)
    : Array.from(document.querySelectorAll("[data-scroll-settle]"));

  const cardEntries = cardNodes.map((node, idx) => {
    const parsedIdx = Number(node.getAttribute("data-folio-index"));
    const index = Number.isFinite(parsedIdx) ? parsedIdx : idx;
    return {
      node,
      index,
      chaosEl: node.querySelector("[data-folio-chaos]"),
      calmEl: node.querySelector("[data-folio-calm]"),
    };
  });

  const settleStates = settleNodes.map((node) => ({
    node,
    target: 0,
    smooth: 0,
  }));

  let stageDocTop = 520;
  let settleScrollY = 300;
  let targetP = 0;
  let smoothP = 0;
  let rafId = 0;
  let refreshRafId = 0;
  let destroyed = false;

  const isDesktop = () => window.innerWidth >= DESKTOP_BP;

  const measureGeometry = () => {
    if (!stageEl) return;
    const sy = window.scrollY || 0;
    const vh = window.innerHeight || 900;
    const rect = stageEl.getBoundingClientRect();
    stageDocTop = rect.top + sy;

    // Dock smoothly into prime view without sticky scroll-jacking
    const desktop = isDesktop();
    const anchorRatio = desktop ? 0.25 : 0.22;
    const rawSettle = stageDocTop - vh * anchorRatio;
    settleScrollY = clamp(rawSettle, desktop ? 220 : 190, desktop ? 520 : 440);
  };

  const computeTargets = () => {
    const reduced = getReducedMotion();
    if (reduced) {
      targetP = 1;
      for (const s of settleStates) s.target = 1;
      return;
    }

    const sy = Math.max(0, window.scrollY || 0);
    const vh = window.innerHeight || 900;

    if (stageEl) {
      targetP = clamp(sy / Math.max(120, settleScrollY), 0, 1);
    }

    for (const s of settleStates) {
      const rect = s.node.getBoundingClientRect();
      const startY = vh * 0.94;
      const endY = vh * 0.54;
      s.target = clamp((startY - rect.top) / Math.max(120, startY - endY), 0, 1);
    }
  };

  const applyFrame = () => {
    const reduced = getReducedMotion();
    const desktop = isDesktop();
    const p = reduced ? 1 : clamp(smoothP, 0, 1);

    if (stageEl) {
      stageEl.style.setProperty("--gather-p", p.toFixed(4));
      stageEl.dataset.gatheringState =
        p >= 0.96 ? "settled" : p <= 0.04 ? "chaos" : "gathering";

      const poses = desktop ? DESKTOP_POSES : MOBILE_POSES;
      const maxStagger = poses[poses.length - 1].stagger;
      const denom = Math.max(0.1, 1 - maxStagger);

      for (const entry of cardEntries) {
        const pose = poses[entry.index % poses.length];
        const rawCardT = reduced ? 1 : clamp((p - pose.stagger) / denom, 0, 1);
        const cardT = easeOutCubic(rawCardT);

        if (cardT >= 0.999) {
          // Clear inline transform & z-index once settled so CSS :hover lift works seamlessly
          entry.node.style.transform = "";
          entry.node.style.zIndex = "";
        } else {
          const x = lerp(pose.x, 0, cardT);
          const y = lerp(pose.y, 0, cardT) + Math.sin(cardT * Math.PI) * pose.arcY;
          const rot = lerp(pose.rot, 0, cardT);
          const scale = lerp(pose.scale, 1, cardT);
          entry.node.style.transform = `translate3d(${x.toFixed(2)}px, ${y.toFixed(2)}px, 0) rotate(${rot.toFixed(2)}deg) scale(${scale.toFixed(4)})`;
          entry.node.style.zIndex = String(pose.z);
        }

        if (entry.chaosEl) {
          const chaosOp = 1 - smoothstep(0.15, 0.52, cardT);
          entry.chaosEl.style.opacity = chaosOp.toFixed(3);
        }
        if (entry.calmEl) {
          const calmOp = smoothstep(0.45, 0.85, cardT);
          entry.calmEl.style.opacity = calmOp.toFixed(3);
        }
      }

      // Strictly non-overlapping caption crossfade (0.25..0.45 out, 0.55..0.80 in)
      if (resolvedCaptionChaos) {
        const chaosFade = smoothstep(0.25, 0.45, p);
        resolvedCaptionChaos.style.opacity = (1 - chaosFade).toFixed(3);
        resolvedCaptionChaos.style.transform = `translate3d(0, ${lerp(0, -5, chaosFade).toFixed(1)}px, 0)`;
      }
      if (resolvedCaptionCalm) {
        const calmIn = smoothstep(0.55, 0.8, p);
        resolvedCaptionCalm.style.opacity = calmIn.toFixed(3);
        resolvedCaptionCalm.style.transform = `translate3d(0, ${lerp(5, 0, calmIn).toFixed(1)}px, 0)`;
      }

      // Specular diagonal light sheen sweeping once across the newly docked shelf (0.78..1.0)
      if (resolvedSheen) {
        if (reduced || p <= 0.78 || p >= 0.999) {
          resolvedSheen.style.opacity = "0";
        } else {
          const sheenT = smoothstep(0.78, 1.0, p);
          const sheenX = lerp(-120, 125, sheenT);
          const sheenOp = Math.sin(sheenT * Math.PI) * 0.82;
          resolvedSheen.style.transform = `translate3d(${sheenX.toFixed(1)}%, 0, 0) skewX(-20deg)`;
          resolvedSheen.style.opacity = sheenOp.toFixed(3);
        }
      }
    }

    // Subtle 3D architectural window settle for real app frames
    for (const s of settleStates) {
      const t = reduced ? 1 : easeOutCubic(clamp(s.smooth, 0, 1));
      if (t >= 0.998) {
        s.node.style.transform = "";
        s.node.style.opacity = "";
      } else if (desktop) {
        const rx = lerp(4.5, 0, t);
        const ty = lerp(20, 0, t);
        const sc = lerp(0.986, 1, t);
        s.node.style.transform = `perspective(1200px) translate3d(0, ${ty.toFixed(2)}px, 0) rotateX(${rx.toFixed(2)}deg) scale(${sc.toFixed(4)})`;
        s.node.style.opacity = lerp(0.84, 1, t).toFixed(3);
      } else {
        const ty = lerp(14, 0, t);
        s.node.style.transform = `translate3d(0, ${ty.toFixed(2)}px, 0)`;
        s.node.style.opacity = lerp(0.88, 1, t).toFixed(3);
      }
    }
  };

  const stopLoop = () => {
    if (rafId) {
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    }
  };

  const stepSpring = () => {
    if (destroyed) {
      stopLoop();
      return;
    }

    let moving = false;
    const dp = targetP - smoothP;
    if (Math.abs(dp) > 0.0006) {
      smoothP += dp * 0.2;
      moving = true;
    } else {
      smoothP = targetP;
    }

    for (const s of settleStates) {
      const ds = s.target - s.smooth;
      if (Math.abs(ds) > 0.0008) {
        s.smooth += ds * 0.2;
        moving = true;
      } else {
        s.smooth = s.target;
      }
    }

    applyFrame();

    if (moving) {
      rafId = window.requestAnimationFrame(stepSpring);
    } else {
      rafId = 0;
    }
  };

  const ensureSpringRunning = () => {
    if (!destroyed && !rafId) {
      rafId = window.requestAnimationFrame(stepSpring);
    }
  };

  const handleScroll = () => {
    if (destroyed) return;
    computeTargets();
    if (getReducedMotion()) {
      smoothP = targetP;
      for (const s of settleStates) s.smooth = s.target;
      applyFrame();
      stopLoop();
      return;
    }
    ensureSpringRunning();
  };

  const refreshNow = (snap = false) => {
    refreshRafId = 0;
    if (destroyed) return;
    measureGeometry();
    computeTargets();
    if (snap || getReducedMotion()) {
      smoothP = targetP;
      for (const s of settleStates) s.smooth = s.target;
      applyFrame();
      stopLoop();
      return;
    }
    applyFrame();
    ensureSpringRunning();
  };

  const scheduleRefresh = () => {
    if (destroyed || refreshRafId) return;
    refreshRafId = window.requestAnimationFrame(() => refreshNow(false));
  };

  const reducedMotionMq = window.matchMedia("(prefers-reduced-motion: reduce)");
  const onMotionChange = () => refreshNow(true);

  let ro = null;
  if (typeof ResizeObserver !== "undefined" && stageEl) {
    ro = new ResizeObserver(() => scheduleRefresh());
    ro.observe(stageEl);
  }
  window.addEventListener("resize", scheduleRefresh, { passive: true });
  reducedMotionMq.addEventListener("change", onMotionChange);

  if (document.fonts && document.fonts.ready) {
    document.fonts.ready.then(() => scheduleRefresh()).catch(() => {});
  }

  refreshNow(true);

  return {
    refresh: scheduleRefresh,
    onScroll: handleScroll,
    destroy() {
      destroyed = true;
      stopLoop();
      if (refreshRafId) {
        window.cancelAnimationFrame(refreshRafId);
        refreshRafId = 0;
      }
      if (ro) ro.disconnect();
      window.removeEventListener("resize", scheduleRefresh);
      reducedMotionMq.removeEventListener("change", onMotionChange);
    },
  };
}
