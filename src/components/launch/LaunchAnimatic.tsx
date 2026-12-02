import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { AccentPreset } from "../../stores/ui-store";
import { BRAND_PALETTES, LockerBrandMark } from "./LockerBrandMark";
import "./launch-animatic.css";

export interface LaunchAnimaticProps {
  bootReady: boolean;
  destinationTheme: "light" | "dark";
  accentPreset: AccentPreset;
  destinationKind: "app" | "onboarding";
  onComplete: () => void;
  onFlightLanded?: () => void;
}

/* ============================================================================
 * Polished 7-Beat Launch Animatic Timeline (6.96s)
 *  - Beat 1 (0..340ms):      Gentle 240ms cold-open settle on gallery white
 *  - Beat 2 (340..920ms):    Smooth zoom-in + hinged locker door opens left
 *  - Beat 3 (920..2140ms):   Course props fly in with recoil & headphones swing
 *  - Beat 4 (2140..2740ms):  Quiet stillness pause + S-curve sticky note
 *  - Beat 5 (2740..3540ms):  Door shuts -> clean dial appear -> 3-stop spin
 *  - Beat 6 (3540..6380ms):  Aurora squircle bloom + solid Light->Dark canvas
 *                            shift -> unhurried cursive signature (3860..4500)
 *                            -> 820ms calm hold (4500..5320) -> organic wet-ink
 *                            dissolve into Plus Jakarta Sans 600 (5320..5920)
 *                            -> 460ms confident resolved lockup hold (5920..6380)
 *  - Beat 7 (6380..6960ms):  Graceful curved flight to sidebar + seamless handoff
 * ============================================================================ */
const BEAT1_END = 340;
const BEAT2_END = 920;
const BEAT3_END = 2140;
const BEAT4_END = 2740;
const BEAT5_END = 3540;
const BEAT6_END = 6380;
const TOTAL_MS = 6960;

const REDUCED_SNAPSHOT_MS = 6150;
const SKIP_FADE_MS = 180;
const REDUCED_HOLD_MS = 120;
const REDUCED_FADE_MS = 180;

const WORDMARK_LETTERS = ["L", "o", "c", "k", "e", "r"] as const;

interface PackImpact {
  u: number;
  squash: number;
  tilt: number;
  bx: number;
  by: number;
}

const PACK_IMPACTS: readonly PackImpact[] = [
  { u: 0.25, squash: 0.036, tilt: 1.5, bx: 412, by: 560 },
  { u: 0.31, squash: 0.032, tilt: 1.2, bx: 412, by: 520 },
  { u: 0.37, squash: 0.028, tilt: 1.0, bx: 412, by: 488 },
  { u: 0.48, squash: 0.048, tilt: -0.6, bx: 380, by: 405 },
  { u: 0.58, squash: 0.035, tilt: -1.6, bx: 572, by: 460 },
  { u: 0.65, squash: 0.03, tilt: -1.2, bx: 646, by: 454 },
  { u: 0.72, squash: 0.03, tilt: -0.9, bx: 604, by: 316 },
  { u: 0.83, squash: 0.046, tilt: -1.4, bx: 590, by: 634 },
  { u: 0.93, squash: 0.022, tilt: 1.1, bx: 74, by: 408 },
];

function clamp(v: number, lo: number, hi: number): number {
  return v < lo ? lo : v > hi ? hi : v;
}

function lerp(a: number, b: number, t: number): number {
  return a + (b - a) * t;
}

function seg(t: number, start: number, end: number): number {
  if (end <= start) return t >= end ? 1 : 0;
  return clamp((t - start) / (end - start), 0, 1);
}

function smoothstep(t: number): number {
  const x = clamp(t, 0, 1);
  return x * x * (3 - 2 * x);
}

function easeOutCubic(t: number): number {
  const inv = 1 - clamp(t, 0, 1);
  return 1 - inv * inv * inv;
}

function easeOutQuart(t: number): number {
  const inv = 1 - clamp(t, 0, 1);
  return 1 - inv * inv * inv * inv;
}

function easeInOutCubic(t: number): number {
  const x = clamp(t, 0, 1);
  return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
}

function easeOutBack(t: number, overshoot = 1.45): number {
  const x = clamp(t, 0, 1);
  const c3 = overshoot + 1;
  return 1 + c3 * Math.pow(x - 1, 3) + overshoot * Math.pow(x - 1, 2);
}

function quadBezier(p0: number, p1: number, p2: number, t: number): number {
  const u = 1 - t;
  return u * u * p0 + 2 * u * t * p1 + t * t * p2;
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  const n = parseInt(clean, 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function mixColor(hexA: string, hexB: string, t: number): string {
  const [ar, ag, ab] = hexToRgb(hexA);
  const [br, bg, bb] = hexToRgb(hexB);
  const x = clamp(t, 0, 1);
  return `rgb(${Math.round(lerp(ar, br, x))},${Math.round(lerp(ag, bg, x))},${Math.round(lerp(ab, bb, x))})`;
}

function prefersReducedMotion(): boolean {
  if (
    typeof window === "undefined" ||
    typeof window.matchMedia !== "function"
  ) {
    return false;
  }
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

function readDevFrozenTimeMs(): number | null {
  if (!import.meta.env.DEV || typeof window === "undefined") return null;
  try {
    const raw = new URLSearchParams(window.location.search).get("launchAt");
    if (!raw) return null;
    const parsed = Number(raw);
    return Number.isFinite(parsed) && parsed >= 0
      ? clamp(parsed, 0, TOTAL_MS)
      : null;
  } catch {
    return null;
  }
}

function measurePathLength(
  el: SVGPathElement | null,
  fallback: number,
): number {
  if (el && typeof el.getTotalLength === "function") {
    try {
      const len = el.getTotalLength();
      if (Number.isFinite(len) && len > 0) return len;
    } catch {
      // Fallback default length in jsdom
    }
  }
  return fallback;
}

interface FlightSnapshot {
  hasTarget: boolean;
  startCx: number;
  startCy: number;
  startW: number;
  startH: number;
  endCx: number;
  endCy: number;
  endW: number;
  endH: number;
}

export function LaunchAnimatic({
  bootReady,
  destinationTheme,
  accentPreset,
  destinationKind,
  onComplete,
  onFlightLanded,
}: LaunchAnimaticProps) {
  const palette =
    accentPreset && accentPreset in BRAND_PALETTES
      ? BRAND_PALETTES[accentPreset]
      : BRAND_PALETTES.cobalt;

  const uid = useId().replace(/:/g, "");
  const bgGradId = `launch-squircle-bg-${uid}`;
  const aurora1Id = `launch-aurora-cyan-${uid}`;
  const aurora2Id = `launch-aurora-orchid-${uid}`;
  const sigBlurFilterId = `launch-sig-blur-${uid}`;

  const [reducedMotion] = useState<boolean>(() => prefersReducedMotion());
  const [waitingForBoot, setWaitingForBoot] = useState(false);
  const [showSkipHint, setShowSkipHint] = useState(false);
  const [darkHintTone, setDarkHintTone] = useState(false);

  // Live prop refs so the single RAF timeline never resets when bootReady/theme updates
  const bootReadyRef = useRef(bootReady);
  const destThemeRef = useRef(destinationTheme);
  const destKindRef = useRef(destinationKind);
  const paletteRef = useRef(palette);
  const onCompleteRef = useRef(onComplete);
  const onFlightLandedRef = useRef(onFlightLanded);

  bootReadyRef.current = bootReady;
  destThemeRef.current = destinationTheme;
  destKindRef.current = destinationKind;
  paletteRef.current = palette;
  onCompleteRef.current = onComplete;
  onFlightLandedRef.current = onFlightLanded;

  // Imperative DOM refs for 60fps deterministic rendering
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const backdropShellRef = useRef<HTMLDivElement | null>(null);
  const backdropLightRef = useRef<HTMLDivElement | null>(null);
  const backdropDarkRef = useRef<HTMLDivElement | null>(null);
  const stageFrameRef = useRef<HTMLDivElement | null>(null);
  const flightProxyRef = useRef<HTMLDivElement | null>(null);

  const floorLineGroupRef = useRef<SVGGElement | null>(null);
  const floorLineRef = useRef<SVGLineElement | null>(null);
  const floorShadowRef = useRef<SVGRectElement | null>(null);
  const cameraRigRef = useRef<SVGGElement | null>(null);
  const squircleGroupRef = useRef<SVGGElement | null>(null);
  const squircleRectRef = useRef<SVGRectElement | null>(null);
  const lockerRecoilRef = useRef<SVGGElement | null>(null);
  const lockerFeetRef = useRef<SVGGElement | null>(null);
  const lockerShellRef = useRef<SVGRectElement | null>(null);
  const lockerInteriorRef = useRef<SVGGElement | null>(null);
  const propsLayerRef = useRef<SVGGElement | null>(null);

  const propBook1Ref = useRef<SVGGElement | null>(null);
  const propBook2Ref = useRef<SVGGElement | null>(null);
  const propBook3Ref = useRef<SVGGElement | null>(null);
  const propThermosRef = useRef<SVGGElement | null>(null);
  const propNotebook1Ref = useRef<SVGGElement | null>(null);
  const propNotebook2Ref = useRef<SVGGElement | null>(null);
  const propFolderRef = useRef<SVGGElement | null>(null);
  const propPageARef = useRef<SVGGElement | null>(null);
  const propPageBRef = useRef<SVGGElement | null>(null);
  const propLaptopRef = useRef<SVGGElement | null>(null);
  const impactBurstsRef = useRef<SVGGElement | null>(null);

  const insideDoorHingeRef = useRef<SVGGElement | null>(null);
  const propHeadphonesRef = useRef<SVGGElement | null>(null);
  const headphonesSwingPivotRef = useRef<SVGGElement | null>(null);
  const propStickyNoteRef = useRef<SVGGElement | null>(null);

  const frontDoorHingeRef = useRef<SVGGElement | null>(null);
  const doorEdgeStripRef = useRef<SVGRectElement | null>(null);
  const doorBodyRef = useRef<SVGRectElement | null>(null);
  const vent1Ref = useRef<SVGRectElement | null>(null);
  const vent2Ref = useRef<SVGRectElement | null>(null);
  const vent3Ref = useRef<SVGRectElement | null>(null);
  const archiveBoxRef = useRef<SVGRectElement | null>(null);
  const archiveLine1Ref = useRef<SVGRectElement | null>(null);
  const archiveLine2Ref = useRef<SVGRectElement | null>(null);
  const archiveLine3Ref = useRef<SVGRectElement | null>(null);

  const dialLockPulseRef = useRef<SVGCircleElement | null>(null);
  const dialTickSparksRef = useRef<SVGGElement | null>(null);
  const morphLatchBodyRef = useRef<SVGRectElement | null>(null);
  const dialWheelGroupRef = useRef<SVGGElement | null>(null);
  const dialRotorRef = useRef<SVGGElement | null>(null);
  const morphLatchPinRef = useRef<SVGCircleElement | null>(null);

  // Beat 6 Signature (SVG) -> Organic Plus Jakarta Sans Variable 600 (HTML overlay) refs
  const svgWordmarkRootRef = useRef<SVGGElement | null>(null);
  const sigGroupRef = useRef<SVGGElement | null>(null);
  const sigBlurNodeRef = useRef<SVGFEGaussianBlurElement | null>(null);
  const sigStrokeLRef = useRef<SVGPathElement | null>(null);
  const sigStrokeORef = useRef<SVGPathElement | null>(null);
  const sigStrokeCkerRef = useRef<SVGPathElement | null>(null);
  const sigFlourishRef = useRef<SVGPathElement | null>(null);

  const typesetLayerRef = useRef<HTMLDivElement | null>(null);
  const typesetTextRef = useRef<HTMLSpanElement | null>(null);
  const typesetLetterRefs = useRef<Array<HTMLSpanElement | null>>([]);

  // Lifecycle guards & cached measurements
  const finishedRef = useRef(false);
  const landedRef = useRef(false);
  const skippingRef = useRef(false);
  const skipStartTsRef = useRef<number | null>(null);
  const flightSnapRef = useRef<FlightSnapshot | null>(null);
  const renderAtMsRef = useRef<((t: number) => void) | null>(null);

  const sigLengthsRef = useRef({ l: 64, o: 68, cker: 330, total: 462 });
  const flourishLenRef = useRef(138);
  const waitingBootUiRef = useRef(false);
  const skipHintUiRef = useRef(false);
  const darkHintUiRef = useRef(false);

  const fireFlightLandedOnce = useCallback(() => {
    if (landedRef.current) return;
    landedRef.current = true;
    onFlightLandedRef.current?.();
  }, []);

  const finishOnce = useCallback(() => {
    if (finishedRef.current) return;
    finishedRef.current = true;
    fireFlightLandedOnce();
    onCompleteRef.current();
  }, [fireFlightLandedOnce]);

  const requestSkip = useCallback(() => {
    if (finishedRef.current || skippingRef.current) return;
    // Never dismiss prematurely before startup hydration is ready
    if (!bootReadyRef.current) return;
    if (reducedMotion) {
      finishOnce();
      return;
    }
    skippingRef.current = true;
    skipStartTsRef.current = null;
  }, [reducedMotion, finishOnce]);

  useEffect(() => {
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape" || e.key === " " || e.key === "Enter") {
        if (!bootReadyRef.current) return;
        e.preventDefault();
        requestSkip();
      }
    }
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [requestSkip]);

  // Measure SVG calligraphic signature stroke lengths safely (guarded for jsdom)
  useEffect(() => {
    const lEl = sigStrokeLRef.current;
    const oEl = sigStrokeORef.current;
    const ckerEl = sigStrokeCkerRef.current;
    const flEl = sigFlourishRef.current;

    const lLen = measurePathLength(lEl, 64);
    const oLen = measurePathLength(oEl, 68);
    const ckerLen = measurePathLength(ckerEl, 330);
    sigLengthsRef.current = {
      l: lLen,
      o: oLen,
      cker: ckerLen,
      total: lLen + oLen + ckerLen,
    };

    const initStroke = (el: SVGPathElement | null, len: number) => {
      if (!el) return;
      el.setAttribute("stroke-dasharray", len.toFixed(2));
      el.setAttribute("stroke-dashoffset", len.toFixed(2));
      el.setAttribute("opacity", "0");
    };
    initStroke(lEl, lLen);
    initStroke(oEl, oLen);
    initStroke(ckerEl, ckerLen);

    const flLen = measurePathLength(flEl, 138);
    flourishLenRef.current = flLen;
    initStroke(flEl, flLen);
  }, []);

  // Main 60fps deterministic timeline + reduced-motion calm resolver
  useEffect(() => {
    let rafId: number | null = null;
    let reducedTimerId: ReturnType<typeof setTimeout> | null = null;
    let reducedFinishTimerId: ReturnType<typeof setTimeout> | null = null;

    function animatePropFlight(
      el: SVGGElement | null,
      u: number,
      uStart: number,
      uEnd: number,
      startX: number,
      startY: number,
      ctrlX: number,
      ctrlY: number,
      startRot: number,
      endRot: number,
      pivotX: number,
      pivotY: number,
    ): number {
      if (!el) return 0;
      if (u < uStart) {
        el.setAttribute("opacity", "0");
        el.setAttribute("transform", `translate(${startX},${startY})`);
        return 0;
      }
      const t = clamp((u - uStart) / (uEnd - uStart), 0, 1);
      const e = easeOutQuart(t);
      const x = quadBezier(startX, ctrlX, 0, e);
      const y = quadBezier(startY, ctrlY, 0, e);
      const rot = lerp(startRot, endRot, easeOutCubic(t));
      const op = clamp(t / 0.14, 0, 1);

      let settle = 0;
      if (t > 0.86) {
        const st = (t - 0.86) / 0.14;
        settle = Math.sin(st * Math.PI) * 0.04;
      }
      const sx = 1 + settle;
      const sy = 1 - settle;

      el.setAttribute("opacity", op.toFixed(3));
      el.setAttribute(
        "transform",
        `translate(${x.toFixed(1)},${y.toFixed(1)}) translate(${pivotX},${pivotY}) rotate(${rot.toFixed(2)}) scale(${sx.toFixed(3)},${sy.toFixed(3)}) translate(${-pivotX},${-pivotY})`,
      );
      return t;
    }

    function applyResolvedIconGeometry(
      invertT: number,
      bloomScale: number,
      bloomOpacity: number,
      lx: number,
      ly: number,
      lw: number,
      lh: number,
      lrx: number,
      lStrokeW: number,
      pinR: number,
    ) {
      const pal = paletteRef.current;

      squircleGroupRef.current?.setAttribute(
        "opacity",
        bloomOpacity.toFixed(3),
      );
      squircleGroupRef.current?.setAttribute(
        "transform",
        `translate(512,512) scale(${bloomScale.toFixed(4)}) translate(-512,-512)`,
      );

      const bodyFill = mixColor("#111623", "#FFFFFF", invertT);
      lockerShellRef.current?.setAttribute("fill", bodyFill);
      doorBodyRef.current?.setAttribute("fill", bodyFill);
      doorBodyRef.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.96, invertT).toFixed(3),
      );

      vent1Ref.current?.setAttribute(
        "fill",
        mixColor("#2c3750", pal.detail, invertT),
      );
      vent1Ref.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.88, invertT).toFixed(3),
      );
      vent2Ref.current?.setAttribute(
        "fill",
        mixColor("#242e44", pal.detail, invertT),
      );
      vent2Ref.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.62, invertT).toFixed(3),
      );
      vent3Ref.current?.setAttribute(
        "fill",
        mixColor("#1e273a", pal.detail, invertT),
      );
      vent3Ref.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.38, invertT).toFixed(3),
      );

      archiveBoxRef.current?.setAttribute(
        "fill",
        mixColor("#1b2234", pal.well, invertT),
      );
      archiveLine1Ref.current?.setAttribute(
        "fill",
        mixColor("#2d3852", pal.detail, invertT),
      );
      archiveLine1Ref.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.45, invertT).toFixed(3),
      );
      archiveLine2Ref.current?.setAttribute(
        "fill",
        mixColor("#263047", pal.detail, invertT),
      );
      archiveLine2Ref.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.3, invertT).toFixed(3),
      );
      archiveLine3Ref.current?.setAttribute(
        "fill",
        mixColor("#212a3f", pal.detail, invertT),
      );
      archiveLine3Ref.current?.setAttribute(
        "fill-opacity",
        lerp(1, 0.22, invertT).toFixed(3),
      );

      if (morphLatchBodyRef.current) {
        morphLatchBodyRef.current.setAttribute("x", lx.toFixed(2));
        morphLatchBodyRef.current.setAttribute("y", ly.toFixed(2));
        morphLatchBodyRef.current.setAttribute("width", lw.toFixed(2));
        morphLatchBodyRef.current.setAttribute("height", lh.toFixed(2));
        morphLatchBodyRef.current.setAttribute("rx", lrx.toFixed(2));
        morphLatchBodyRef.current.setAttribute(
          "stroke-width",
          lStrokeW.toFixed(2),
        );
        morphLatchBodyRef.current.setAttribute(
          "fill",
          mixColor("#2b354d", pal.detail, invertT),
        );
      }
      if (morphLatchPinRef.current) {
        morphLatchPinRef.current.setAttribute("r", pinR.toFixed(2));
        morphLatchPinRef.current.setAttribute(
          "fill",
          mixColor("#f7f8fb", "#FFFFFF", invertT),
        );
      }
    }

    function snapshotFlightTargets(): FlightSnapshot {
      const targetAttr =
        destKindRef.current === "onboarding" ? "onboarding" : "sidebar";
      const targetEl = document.querySelector<HTMLElement>(
        `[data-launch-brand-target="${targetAttr}"]`,
      );
      const startEl = squircleRectRef.current;

      const startRect = startEl ? startEl.getBoundingClientRect() : null;
      const endRect = targetEl ? targetEl.getBoundingClientRect() : null;

      const hasTarget = Boolean(
        startRect &&
        startRect.width > 4 &&
        startRect.height > 4 &&
        endRect &&
        endRect.width > 4 &&
        endRect.height > 4,
      );

      if (!hasTarget || !startRect || !endRect) {
        return {
          hasTarget: false,
          startCx: 0,
          startCy: 0,
          startW: 0,
          startH: 0,
          endCx: 0,
          endCy: 0,
          endW: 0,
          endH: 0,
        };
      }

      return {
        hasTarget: true,
        startCx: startRect.left + startRect.width * 0.5,
        startCy: startRect.top + startRect.height * 0.5,
        startW: startRect.width,
        startH: startRect.height,
        endCx: endRect.left + endRect.width * 0.5,
        endCy: endRect.top + endRect.height * 0.5,
        endW: endRect.width,
        endH: endRect.height,
      };
    }

    function applySignatureStroke(
      el: SVGPathElement | null,
      len: number,
      progress: number,
      color: string,
      groupAlpha: number,
    ) {
      if (!el) return;
      el.setAttribute("stroke", color);
      if (progress <= 0.001 || groupAlpha <= 0.002) {
        el.setAttribute("stroke-dashoffset", len.toFixed(2));
        el.setAttribute("opacity", "0");
        return;
      }
      el.setAttribute("stroke-dashoffset", (len * (1 - progress)).toFixed(2));
      const entryFade = clamp(progress / 0.06, 0, 1);
      el.setAttribute("opacity", (entryFade * groupAlpha).toFixed(3));
    }

    function renderAtMs(t: number) {
      const clampedT = clamp(t, 0, TOTAL_MS);

      // Update active beat attribute on root for inspection & accessibility
      const beatNum =
        clampedT < BEAT1_END
          ? "1"
          : clampedT < BEAT2_END
            ? "2"
            : clampedT < BEAT3_END
              ? "3"
              : clampedT < BEAT4_END
                ? "4"
                : clampedT < BEAT5_END
                  ? "5"
                  : clampedT < BEAT6_END
                    ? "6"
                    : "7";
      overlayRef.current?.setAttribute("data-beat", beatNum);

      // Show whisper-quiet skip hint only after 1.0s once bootReady is true and before Beat 7
      const wantHint =
        clampedT >= 1000 &&
        clampedT < BEAT6_END &&
        bootReadyRef.current &&
        !skippingRef.current;
      if (wantHint !== skipHintUiRef.current) {
        skipHintUiRef.current = wantHint;
        setShowSkipHint(wantHint);
      }

      /* ------------------------------------------------------------------
       * Local beat progress scalars
       * ------------------------------------------------------------------ */
      const u2 = seg(clampedT, BEAT1_END, BEAT2_END);
      const u3 = seg(clampedT, BEAT2_END, BEAT3_END);
      const u4 = seg(clampedT, BEAT3_END, BEAT4_END);
      const u5 = seg(clampedT, BEAT4_END, BEAT5_END);
      const u7 = seg(clampedT, BEAT6_END, TOTAL_MS);

      /* ------------------------------------------------------------------
       * Unified 100% Opaque Backdrop Shell:
       *  - backdropLight (#f7f8fb) stays ALWAYS opacity: 1 inside the shell
       *  - backdropDark (#10141d) layers on top and fades 0 -> darkBloom
       *    over 3520..3900ms (synchronized with Aurora bloom, settling
       *    cleanly BEFORE the signature starts writing!)
       *  - ONLY the unified backdropShell fades 1 -> 0 in Beat 7 (u7=0.14..0.82)
       *  => Mathematically 100.0% opaque over the live app on every ms of Beats 1..6!
       * ------------------------------------------------------------------ */
      const darkBloom =
        destThemeRef.current === "dark"
          ? easeInOutCubic(seg(clampedT, 3520, 3900))
          : 0;

      const wantDarkTone = darkBloom > 0.5;
      if (wantDarkTone !== darkHintUiRef.current) {
        darkHintUiRef.current = wantDarkTone;
        setDarkHintTone(wantDarkTone);
      }

      const backdropFadeOut =
        u7 > 0 ? 1 - easeInOutCubic(seg(u7, 0.14, 0.82)) : 1;
      if (backdropShellRef.current) {
        backdropShellRef.current.style.opacity = backdropFadeOut.toFixed(3);
      }
      if (backdropLightRef.current) {
        backdropLightRef.current.style.opacity = "1";
      }
      if (backdropDarkRef.current) {
        backdropDarkRef.current.style.opacity = darkBloom.toFixed(3);
      }

      /* ------------------------------------------------------------------
       * Camera Framing (Beats 1..6) — C1 continuous velocity into Beat 6
       * ------------------------------------------------------------------ */
      const zoomInE = easeInOutCubic(u2);
      const zoomOutE = easeInOutCubic(seg(u5, 0.04, 0.56));
      const iconSettleE = easeInOutCubic(seg(clampedT, 3540, 3980));

      let camScale = 0.295;
      let camX = 480;
      let camY = 290;

      if (clampedT < BEAT4_END) {
        camScale = lerp(0.295, 0.535, zoomInE);
        camX = lerp(480, 584, zoomInE);
        camY = lerp(290, 280, zoomInE);
      } else if (clampedT < BEAT5_END) {
        camScale = lerp(0.535, 0.345, zoomOutE);
        camX = lerp(584, 480, zoomOutE);
        camY = lerp(280, 276, zoomOutE);
      } else {
        camScale = lerp(0.345, 0.215, iconSettleE);
        camX = 480;
        camY = lerp(276, 224, iconSettleE);
      }

      /* ------------------------------------------------------------------
       * Door Swing (Beat 2 open left, Beat 5 swing shut cleanly by u5=0.34)
       * ------------------------------------------------------------------ */
      const doorOpen =
        clampedT < BEAT4_END
          ? easeInOutCubic(seg(u2, 0.14, 0.96))
          : 1 - easeInOutCubic(seg(u5, 0, 0.34));

      const showInterior = doorOpen > 0.01 && clampedT < BEAT5_END;
      lockerInteriorRef.current?.setAttribute(
        "opacity",
        showInterior ? "1" : "0",
      );

      if (doorOpen <= 0.42) {
        const fRatio = doorOpen / 0.42;
        const frontScaleX = Math.max(0.001, Math.cos(fRatio * Math.PI * 0.5));
        frontDoorHingeRef.current?.setAttribute("opacity", "1");
        frontDoorHingeRef.current?.setAttribute(
          "transform",
          `translate(272,0) scale(${frontScaleX.toFixed(4)},1) translate(-272,0)`,
        );
        doorEdgeStripRef.current?.setAttribute(
          "opacity",
          (Math.sin(fRatio * Math.PI) * 0.9).toFixed(3),
        );
        insideDoorHingeRef.current?.setAttribute("opacity", "0");
      } else {
        const iRatio = (doorOpen - 0.42) / 0.58;
        const insideScaleX = Math.max(0.001, Math.sin(iRatio * Math.PI * 0.5));
        frontDoorHingeRef.current?.setAttribute("opacity", "0");
        doorEdgeStripRef.current?.setAttribute("opacity", "0");
        insideDoorHingeRef.current?.setAttribute("opacity", "1");
        insideDoorHingeRef.current?.setAttribute(
          "transform",
          `translate(272,0) scale(${insideScaleX.toFixed(4)},1) translate(-272,0)`,
        );
      }

      /* ------------------------------------------------------------------
       * Beat 3 Packing Props + Impact Recoil Physics
       * ------------------------------------------------------------------ */
      const showProps = clampedT >= BEAT2_END && doorOpen > 0.05;
      propsLayerRef.current?.setAttribute("opacity", showProps ? "1" : "0");

      if (showProps) {
        animatePropFlight(
          propBook1Ref.current,
          u3,
          0.0,
          0.25,
          -520,
          -40,
          -220,
          -140,
          -24,
          0,
          413,
          602,
        );
        animatePropFlight(
          propBook2Ref.current,
          u3,
          0.07,
          0.31,
          -500,
          -110,
          -200,
          -180,
          -18,
          0,
          414,
          558,
        );
        animatePropFlight(
          propBook3Ref.current,
          u3,
          0.14,
          0.37,
          -460,
          -160,
          -180,
          -220,
          -26,
          0,
          414,
          520,
        );
        animatePropFlight(
          propThermosRef.current,
          u3,
          0.18,
          0.48,
          -36,
          -420,
          -18,
          -210,
          14,
          0,
          380,
          410,
        );
        animatePropFlight(
          propNotebook1Ref.current,
          u3,
          0.28,
          0.58,
          490,
          -60,
          210,
          -160,
          24,
          0,
          572,
          602,
        );
        animatePropFlight(
          propNotebook2Ref.current,
          u3,
          0.36,
          0.65,
          470,
          -130,
          190,
          -200,
          30,
          0,
          648,
          602,
        );

        const folderT = animatePropFlight(
          propFolderRef.current,
          u3,
          0.42,
          0.72,
          420,
          -340,
          240,
          -240,
          22,
          0,
          608,
          410,
        );
        const flutter = Math.sin(folderT * Math.PI) * (1 - folderT * 0.65);
        propPageARef.current?.setAttribute(
          "transform",
          `rotate(${(-16 * flutter).toFixed(2)} 600 380) translate(0,${(-18 * flutter).toFixed(1)})`,
        );
        propPageBRef.current?.setAttribute(
          "transform",
          `rotate(${(13 * flutter).toFixed(2)} 615 380) translate(0,${(-12 * flutter).toFixed(1)})`,
        );

        animatePropFlight(
          propLaptopRef.current,
          u3,
          0.52,
          0.83,
          470,
          150,
          220,
          -60,
          -14,
          0,
          512,
          774,
        );
      }

      // Over-ear headphones looping onto inside door hook + damped pendulum swing
      if (clampedT >= BEAT2_END && doorOpen > 0.42) {
        const hpStart = 0.62;
        const hpEnd = 0.93;
        if (u3 < hpStart) {
          propHeadphonesRef.current?.setAttribute("opacity", "0");
        } else {
          const hpt = clamp((u3 - hpStart) / (hpEnd - hpStart), 0, 1);
          const hpe = easeOutQuart(hpt);
          const hpx = quadBezier(-320, -150, 0, hpe);
          const hpy = quadBezier(-320, -220, 0, hpe);
          propHeadphonesRef.current?.setAttribute(
            "opacity",
            clamp(hpt / 0.15, 0, 1).toFixed(3),
          );
          propHeadphonesRef.current?.setAttribute(
            "transform",
            `translate(${hpx.toFixed(1)},${hpy.toFixed(1)})`,
          );

          let swingDeg = 0;
          if (hpt < 1) {
            swingDeg = lerp(-24, 17, hpe);
          } else {
            const hpLandMs = BEAT2_END + hpEnd * (BEAT3_END - BEAT2_END);
            const postSec = (clampedT - hpLandMs) / 1000;
            if (postSec > 0) {
              swingDeg =
                17 * Math.exp(-postSec * 3.8) * Math.cos(postSec * 14.5);
            }
          }
          headphonesSwingPivotRef.current?.setAttribute(
            "transform",
            `rotate(${swingDeg.toFixed(2)} 74 408)`,
          );
        }
      } else {
        propHeadphonesRef.current?.setAttribute("opacity", "0");
      }

      /* ------------------------------------------------------------------
       * Beat 4: Quiet 260ms Stillness Pause + S-Curve Warm Yellow Sticky Note
       * ------------------------------------------------------------------ */
      if (clampedT >= BEAT3_END && doorOpen > 0.42) {
        const noteT = seg(u4, 0.43, 0.96);
        if (noteT <= 0.001) {
          propStickyNoteRef.current?.setAttribute("opacity", "0");
        } else {
          const ne = easeOutCubic(noteT);
          const baseX = lerp(-210, 0, ne);
          const baseY = lerp(-310, 0, ne);
          const sWave = Math.sin(noteT * Math.PI * 2.1) * 34 * (1 - noteT);
          const flutterRot =
            Math.cos(noteT * Math.PI * 2.1) * 19 * (1 - noteT) - 3.5 * ne;
          const pressScale =
            noteT > 0.9
              ? 1 + Math.sin(((noteT - 0.9) / 0.1) * Math.PI) * 0.05
              : 1;
          propStickyNoteRef.current?.setAttribute(
            "opacity",
            clamp(noteT / 0.14, 0, 1).toFixed(3),
          );
          propStickyNoteRef.current?.setAttribute(
            "transform",
            `translate(${(baseX + sWave).toFixed(1)},${baseY.toFixed(1)}) translate(74,622) rotate(${flutterRot.toFixed(2)}) scale(${pressScale.toFixed(3)}) translate(-74,-622)`,
          );
        }
      } else {
        propStickyNoteRef.current?.setAttribute("opacity", "0");
      }

      /* ------------------------------------------------------------------
       * Expressive Locker Squash-and-Stretch Recoil Superposition
       * ------------------------------------------------------------------ */
      let recoilSquash = 0;
      let recoilTilt = 0;
      let activeBurst: { x: number; y: number; t: number } | null = null;

      if (clampedT >= BEAT2_END && clampedT < BEAT5_END) {
        for (let k = 0; k < PACK_IMPACTS.length; k++) {
          const imp = PACK_IMPACTS[k];
          const impMs = BEAT2_END + imp.u * (BEAT3_END - BEAT2_END);
          const dt = (clampedT - impMs) / 145;
          if (dt >= 0 && dt < 5.5) {
            const env = Math.exp(-dt * 1.15) * Math.sin(dt * 3.8);
            recoilSquash += imp.squash * env;
            recoilTilt += imp.tilt * Math.exp(-dt * 1.25) * Math.sin(dt * 3.1);
          }
          if (dt >= 0 && dt < 0.72) {
            activeBurst = { x: imp.bx, y: imp.by, t: dt / 0.72 };
          }
        }
      }

      // Crisp controlled door-shut micro-thud recoil in Beat 5
      const closeDt = (u5 - 0.34) * 28;
      if (closeDt >= 0 && closeDt < 4.5 && clampedT < BEAT5_END) {
        const closeEnv = Math.exp(-closeDt * 1.5) * Math.sin(closeDt * 4.0);
        recoilSquash += 0.032 * closeEnv;
        recoilTilt += -1.05 * closeEnv;
      }

      const rScaleX = 1 + recoilSquash;
      const rScaleY = 1 - recoilSquash * 1.12;
      const rTy = recoilSquash * 90;

      lockerRecoilRef.current?.setAttribute(
        "transform",
        `translate(512,820) translate(0,${rTy.toFixed(2)}) rotate(${recoilTilt.toFixed(2)}) scale(${rScaleX.toFixed(4)},${rScaleY.toFixed(4)}) translate(-512,-820)`,
      );

      if (activeBurst && showProps) {
        const bt = activeBurst.t;
        const bScale = lerp(0.55, 1.35, easeOutCubic(bt));
        impactBurstsRef.current?.setAttribute(
          "opacity",
          Math.sin(bt * Math.PI).toFixed(3),
        );
        impactBurstsRef.current?.setAttribute(
          "transform",
          `translate(${activeBurst.x},${activeBurst.y}) scale(${bScale.toFixed(3)})`,
        );
      } else {
        impactBurstsRef.current?.setAttribute("opacity", "0");
      }

      /* ------------------------------------------------------------------
       * Floor Baseline & Architectural Feet Retraction
       * ------------------------------------------------------------------ */
      const floorY = camY + (854 - 512) * camScale;
      const floorOp = 1 - easeInOutCubic(seg(clampedT, 3520, 3700));
      floorLineGroupRef.current?.setAttribute("opacity", floorOp.toFixed(3));
      floorLineRef.current?.setAttribute("y1", floorY.toFixed(1));
      floorLineRef.current?.setAttribute("y2", floorY.toFixed(1));
      const shW = 490 * camScale * rScaleX;
      floorShadowRef.current?.setAttribute("x", (camX - shW * 0.5).toFixed(1));
      floorShadowRef.current?.setAttribute("y", (floorY - 2).toFixed(1));
      floorShadowRef.current?.setAttribute("width", shW.toFixed(1));

      const feetRetract = easeInOutCubic(seg(clampedT, 3540, 3820));
      lockerFeetRef.current?.setAttribute(
        "opacity",
        (1 - feetRetract).toFixed(3),
      );
      lockerFeetRef.current?.setAttribute(
        "transform",
        `translate(0,${(-48 * feetRetract).toFixed(1)})`,
      );

      /* ------------------------------------------------------------------
       * Beat 5 3-Stop Combo Dial + Beat 6 Parametric Dial -> Pill Latch Morph
       * dialAppear begins strictly AFTER door finishes shutting (u5 >= 0.35)
       * with a smooth controlled easeInOutCubic curve (zero premature morph).
       * ------------------------------------------------------------------ */
      const dialAppear = easeInOutCubic(seg(u5, 0.35, 0.48));
      const dialMorph = easeInOutCubic(seg(clampedT, 3550, 3920));

      let dialAngle = 0;
      let tickSparkOp = 0;

      if (u5 > 0.48 && clampedT < BEAT5_END) {
        const s1 = seg(u5, 0.48, 0.63);
        const s2 = seg(u5, 0.65, 0.8);
        const s3 = seg(u5, 0.82, 0.95);

        if (u5 < 0.65) {
          dialAngle = lerp(0, 135, easeInOutCubic(s1));
        } else if (u5 < 0.82) {
          dialAngle = lerp(135, -85, easeInOutCubic(s2));
        } else {
          dialAngle = lerp(-85, 0, easeInOutCubic(s3));
        }

        const stopPeaks = [0.63, 0.8, 0.95];
        for (let si = 0; si < stopPeaks.length; si++) {
          const dStop = Math.abs(u5 - stopPeaks[si]);
          if (dStop < 0.032) {
            tickSparkOp = Math.max(tickSparkOp, 1 - dStop / 0.032);
          }
        }
      }

      dialTickSparksRef.current?.setAttribute(
        "opacity",
        (tickSparkOp * (1 - dialMorph)).toFixed(3),
      );

      const lockPulseStart = BEAT4_END + 0.92 * (BEAT5_END - BEAT4_END);
      const lockPulseT = seg(clampedT, lockPulseStart, BEAT5_END + 90);
      if (lockPulseT > 0.005 && lockPulseT < 0.995) {
        dialLockPulseRef.current?.setAttribute(
          "r",
          lerp(66, 110, easeOutCubic(lockPulseT)).toFixed(1),
        );
        dialLockPulseRef.current?.setAttribute(
          "opacity",
          ((1 - easeOutCubic(lockPulseT)) * 0.72).toFixed(3),
        );
      } else {
        dialLockPulseRef.current?.setAttribute("opacity", "0");
      }

      let lx: number;
      let ly: number;
      let lw: number;
      let lh: number;
      let lrx: number;
      let lStrokeW: number;
      let pinR: number;

      if (clampedT < BEAT4_END) {
        lx = 616;
        ly = 536;
        lw = 56;
        lh = 156;
        lrx = 28;
        lStrokeW = 0;
        pinR = 12;
      } else if (clampedT < BEAT5_END) {
        lx = lerp(616, 578, dialAppear);
        ly = lerp(536, 510, dialAppear);
        lw = lerp(56, 132, dialAppear);
        lh = lerp(156, 132, dialAppear);
        lrx = lerp(28, 66, dialAppear);
        lStrokeW = lerp(0, 6, dialAppear);
        pinR = lerp(12, 22, dialAppear);
      } else {
        lx = lerp(578, 616, dialMorph);
        ly = lerp(510, 536, dialMorph);
        lw = lerp(132, 56, dialMorph);
        lh = lerp(132, 156, dialMorph);
        lrx = lerp(66, 28, dialMorph);
        lStrokeW = lerp(6, 0, clamp(dialMorph * 2.2, 0, 1));
        pinR = lerp(22, 12, dialMorph);
      }

      const wheelOp =
        dialAppear * (1 - easeInOutCubic(seg(dialMorph, 0, 0.45)));
      const wheelScale = lerp(1, 0.35, clamp(dialMorph * 1.5, 0, 1));
      dialWheelGroupRef.current?.setAttribute(
        "opacity",
        (clampedT >= BEAT4_END ? wheelOp : 0).toFixed(3),
      );
      dialWheelGroupRef.current?.setAttribute(
        "transform",
        `translate(644,576) scale(${wheelScale.toFixed(3)}) translate(-644,-576)`,
      );
      dialRotorRef.current?.setAttribute(
        "transform",
        `rotate(${dialAngle.toFixed(2)} 644 576)`,
      );

      /* ------------------------------------------------------------------
       * Beat 6: Black->White Inversion + Refined Aurora Squircle Bloom
       * ------------------------------------------------------------------ */
      const invertT = easeInOutCubic(seg(clampedT, 3550, 3920));
      const bloomRaw = seg(clampedT, 3560, 3960);
      const bloomScale =
        bloomRaw > 0 ? lerp(0.36, 1.0, easeOutBack(bloomRaw, 0.65)) : 0.36;
      const bloomOp = easeInOutCubic(seg(clampedT, 3560, 3760));

      applyResolvedIconGeometry(
        invertT,
        bloomScale,
        bloomOp,
        lx,
        ly,
        lw,
        lh,
        lrx,
        lStrokeW,
        pinR,
      );

      /* ------------------------------------------------------------------
       * Beat 6 Signature -> Organic Wet-Ink Dissolve -> Plus Jakarta Sans 600
       *  - 3860..4460ms: Unhurried cursive calligraphy write-on (easeOutCubic)
       *  - 4300..4500ms: Delicate subtle underline sweep
       *  - 4500..5320ms: Generous 820ms calm breathing hold
       *  - 5320..5600ms: Underline contracts gently toward center & fades out
       *  - 5320..5700ms: Signature softens away (opacity 1->0, scale 1->0.985,
       *                  lift 0->-1.5px, subtle optical blur 0->1.8px)
       *  - 5440..5920ms: Plus Jakarta Sans Variable 600 wordmark blooms in
       *                  with velvety left-to-right per-letter optical focus
       *  - 5920..6380ms: Confident 460ms resolved lockup hold
       *  - Beat 7 (u7=0..0.36): Wordmark gently fades out with 4px drop
       * ------------------------------------------------------------------ */
      const wmColor = mixColor("#111623", "#ecf0f8", darkBloom);
      const sigDraw = easeOutCubic(seg(clampedT, 3860, 4460));
      const flourishDraw = easeOutCubic(seg(clampedT, 4300, 4500));

      const sigOutE = easeInOutCubic(seg(clampedT, 5320, 5660));
      const sigAlpha = clampedT < 3860 ? 0 : 1 - sigOutE;
      const flourishRetractE = easeInOutCubic(seg(clampedT, 5320, 5580));

      const wmFadeOut = u7 > 0 ? 1 - easeInOutCubic(seg(u7, 0, 0.36)) : 1;
      const wmExitTy =
        u7 > 0 ? lerp(0, 4, easeInOutCubic(seg(u7, 0, 0.36))) : 0;

      // 1) SVG Handwritten Signature + Delicate Underline
      if (
        clampedT < 3860 ||
        (sigAlpha <= 0.002 && flourishRetractE >= 0.998) ||
        wmFadeOut <= 0.002
      ) {
        svgWordmarkRootRef.current?.setAttribute("opacity", "0");
        sigGroupRef.current?.setAttribute("opacity", "0");
        sigGroupRef.current?.removeAttribute("filter");
        applySignatureStroke(
          sigStrokeLRef.current,
          sigLengthsRef.current.l,
          0,
          wmColor,
          0,
        );
        applySignatureStroke(
          sigStrokeORef.current,
          sigLengthsRef.current.o,
          0,
          wmColor,
          0,
        );
        applySignatureStroke(
          sigStrokeCkerRef.current,
          sigLengthsRef.current.cker,
          0,
          wmColor,
          0,
        );
        if (sigFlourishRef.current) {
          sigFlourishRef.current.setAttribute("opacity", "0");
        }
      } else {
        svgWordmarkRootRef.current?.setAttribute(
          "opacity",
          wmFadeOut.toFixed(3),
        );
        svgWordmarkRootRef.current?.setAttribute(
          "transform",
          wmExitTy > 0.01 ? `translate(0,${wmExitTy.toFixed(2)})` : "",
        );

        const sigLens = sigLengthsRef.current;
        const drawnLen = sigDraw * sigLens.total;
        const pL = clamp(drawnLen / sigLens.l, 0, 1);
        const pO = clamp((drawnLen - sigLens.l) / sigLens.o, 0, 1);
        const pCker = clamp(
          (drawnLen - sigLens.l - sigLens.o) / sigLens.cker,
          0,
          1,
        );

        const sigGroup = sigGroupRef.current;
        if (sigGroup) {
          sigGroup.setAttribute("opacity", sigAlpha.toFixed(3));
          const sigScale = lerp(1, 0.985, sigOutE);
          const sigLiftY = lerp(0, -1.5, sigOutE);
          if (sigOutE > 0.002) {
            sigGroup.setAttribute(
              "transform",
              `translate(480,378) translate(0,${sigLiftY.toFixed(2)}) scale(${sigScale.toFixed(4)}) translate(-480,-378)`,
            );
          } else {
            sigGroup.removeAttribute("transform");
          }

          const blurPx = sigOutE * 1.8;
          if (blurPx > 0.03 && sigAlpha > 0.005) {
            sigBlurNodeRef.current?.setAttribute(
              "stdDeviation",
              blurPx.toFixed(2),
            );
            sigGroup.setAttribute("filter", `url(#${sigBlurFilterId})`);
          } else {
            sigBlurNodeRef.current?.setAttribute("stdDeviation", "0");
            sigGroup.removeAttribute("filter");
          }
        }

        // Individual calligraphic paths (opacity kept clean so group dissolve is uniform)
        applySignatureStroke(
          sigStrokeLRef.current,
          sigLens.l,
          pL,
          wmColor,
          sigAlpha > 0.002 ? 1 : 0,
        );
        applySignatureStroke(
          sigStrokeORef.current,
          sigLens.o,
          pO,
          wmColor,
          sigAlpha > 0.002 ? 1 : 0,
        );
        applySignatureStroke(
          sigStrokeCkerRef.current,
          sigLens.cker,
          pCker,
          wmColor,
          sigAlpha > 0.002 ? 1 : 0,
        );

        // Delicate underline sweeps in (4300..4500), then contracts gently toward center (5320..5600)
        const flEl = sigFlourishRef.current;
        if (flEl) {
          flEl.setAttribute("stroke", wmColor);
          const flLen = flourishLenRef.current;
          if (flourishDraw <= 0.001 || flourishRetractE >= 0.998) {
            flEl.setAttribute("opacity", "0");
            flEl.setAttribute("stroke-dashoffset", flLen.toFixed(2));
            flEl.removeAttribute("transform");
          } else {
            flEl.setAttribute(
              "stroke-dashoffset",
              (flLen * (1 - flourishDraw)).toFixed(2),
            );
            const flOp =
              0.36 * clamp(flourishDraw / 0.2, 0, 1) * (1 - flourishRetractE);
            flEl.setAttribute("opacity", flOp.toFixed(3));
            if (flourishRetractE > 0.002) {
              const sx = lerp(1, 0.42, flourishRetractE);
              flEl.setAttribute(
                "transform",
                `translate(480,404) scale(${sx.toFixed(4)},1) translate(-480,-404)`,
              );
            } else {
              flEl.removeAttribute("transform");
            }
          }
        }
      }

      // 2) Organic Per-Letter Plus Jakarta Sans Variable (font-weight: 600) Wordmark Overlay
      const typesetLayer = typesetLayerRef.current;
      const typesetText = typesetTextRef.current;
      if (typesetLayer && typesetText) {
        typesetText.style.color = wmColor;
        const anyLetterVisible = clampedT >= 5460 && wmFadeOut > 0.002;

        if (!anyLetterVisible) {
          typesetLayer.style.opacity = "0";
          typesetLayer.style.transform = "";
          typesetLayer.setAttribute("data-resolved", "false");
          for (let i = 0; i < WORDMARK_LETTERS.length; i++) {
            const span = typesetLetterRefs.current[i];
            if (span) {
              span.style.opacity = "0";
              span.style.transform = "translate3d(0,4px,0)";
              span.style.filter = "none";
            }
          }
        } else {
          typesetLayer.style.opacity = wmFadeOut.toFixed(3);
          typesetLayer.style.transform =
            wmExitTy > 0.01 ? `translate3d(0,${wmExitTy.toFixed(2)}px,0)` : "";

          let allResolved = true;
          for (let i = 0; i < WORDMARK_LETTERS.length; i++) {
            const span = typesetLetterRefs.current[i];
            if (!span) continue;
            const startMs = 5460 + i * 36;
            const lt = seg(clampedT, startMs, startMs + 280);
            if (lt < 0.998) allResolved = false;

            const letterOp = smoothstep(lt);
            const motionE = easeOutCubic(lt);
            const ty = lerp(4, 0, motionE);
            const blurPx = lerp(2.2, 0, motionE);

            span.style.opacity = letterOp.toFixed(3);
            span.style.transform =
              ty > 0.02
                ? `translate3d(0,${ty.toFixed(2)}px,0)`
                : "translate3d(0,0,0)";
            span.style.filter =
              blurPx > 0.04 && letterOp > 0.005
                ? `blur(${blurPx.toFixed(2)}px)`
                : "none";
          }
          typesetLayer.setAttribute(
            "data-resolved",
            allResolved ? "true" : "false",
          );
        }
      }

      /* ------------------------------------------------------------------
       * Beat 1 Cold-Open Settle (0..240ms) + Beat 7 Real DOM Flight-to-Sidebar
       * ------------------------------------------------------------------ */
      const proxyEl = flightProxyRef.current;
      if (u7 <= 0.001) {
        cameraRigRef.current?.setAttribute("opacity", "1");
        cameraRigRef.current?.setAttribute(
          "transform",
          `translate(${camX.toFixed(2)},${camY.toFixed(2)}) scale(${camScale.toFixed(4)}) translate(-512,-512)`,
        );
        if (proxyEl) {
          proxyEl.style.opacity = "0";
          proxyEl.style.visibility = "hidden";
        }
        if (stageFrameRef.current) {
          const coldOpenE = easeOutQuart(seg(clampedT, 0, 240));
          const coldScale = lerp(0.965, 1, coldOpenE);
          stageFrameRef.current.style.opacity = coldOpenE.toFixed(3);
          stageFrameRef.current.style.transform =
            coldOpenE < 0.999 ? `scale(${coldScale.toFixed(4)})` : "";
        }
      } else {
        // Ensure stageFrame is completely unscaled during Beat 7 measurement & handoff
        if (
          stageFrameRef.current &&
          (!flightSnapRef.current || flightSnapRef.current.hasTarget)
        ) {
          stageFrameRef.current.style.opacity = "1";
          stageFrameRef.current.style.transform = "";
        }

        // Measure viewport start & destination DOM rects once at Beat 7 entry
        if (!flightSnapRef.current) {
          cameraRigRef.current?.setAttribute(
            "transform",
            "translate(480,224) scale(0.2150) translate(-512,-512)",
          );
          flightSnapRef.current = snapshotFlightTargets();
        }
        const snap = flightSnapRef.current;

        if (snap.hasTarget && proxyEl) {
          // Hand off seamlessly from SVG icon to viewport-wide GPU Flight Proxy
          cameraRigRef.current?.setAttribute("opacity", "0");

          // Silky curved flight completing smoothly at u7 = 0.82 (ZERO overshoot halo!)
          const flightT = easeInOutCubic(seg(u7, 0, 0.82));
          const arcCtrlX = lerp(snap.startCx, snap.endCx, 0.38);
          const arcCtrlY = Math.min(snap.startCy, snap.endCy) - 32;

          const cx = quadBezier(snap.startCx, arcCtrlX, snap.endCx, flightT);
          const cy = quadBezier(snap.startCy, arcCtrlY, snap.endCy, flightT);

          const curW = lerp(snap.startW, snap.endW, flightT);
          const curH = lerp(snap.startH, snap.endH, flightT);

          const scaleX = curW / snap.startW;
          const scaleY = curH / snap.startH;
          const left = cx - curW * 0.5;
          const top = cy - curH * 0.5;

          // Reveal real LeftRail badge at u7 = 0.82 while holding exact 1:1 proxy
          // overlay for 2 frames (0.82..0.88), then dissolve cleanly (0.88..1.0)
          if (u7 >= 0.82) {
            fireFlightLandedOnce();
          }
          const swapFade =
            u7 >= 0.88 ? 1 - easeOutCubic(seg(u7, 0.88, 1.0)) : 1;

          proxyEl.style.visibility = "visible";
          proxyEl.style.width = `${snap.startW.toFixed(2)}px`;
          proxyEl.style.height = `${snap.startH.toFixed(2)}px`;
          proxyEl.style.transform = `translate3d(${left.toFixed(2)}px,${top.toFixed(2)}px,0) scale(${scaleX.toFixed(4)},${scaleY.toFixed(4)})`;
          proxyEl.style.opacity = swapFade.toFixed(3);
        } else {
          // Graceful Dissolve fallback when sidebar/target isn't mounted
          if (proxyEl) {
            proxyEl.style.opacity = "0";
            proxyEl.style.visibility = "hidden";
          }
          const disT = easeInOutCubic(u7);
          const disScale = lerp(1, 0.965, disT);
          if (stageFrameRef.current) {
            stageFrameRef.current.style.opacity = (1 - disT).toFixed(3);
            stageFrameRef.current.style.transform = `scale(${disScale.toFixed(4)})`;
          }
          if (u7 >= 0.82) {
            fireFlightLandedOnce();
          }
        }
      }
    }

    renderAtMsRef.current = renderAtMs;

    // Reduced Motion branch: display calm resolved brand lockup and fade briskly once bootReady
    if (reducedMotion) {
      renderAtMs(REDUCED_SNAPSHOT_MS);
      if (overlayRef.current) {
        overlayRef.current.setAttribute("data-beat", "6");
      }

      let fadeStartTs: number | null = null;
      const pollReduced = () => {
        if (finishedRef.current) return;
        renderAtMs(REDUCED_SNAPSHOT_MS);
        if (!bootReadyRef.current) {
          if (!waitingBootUiRef.current) {
            waitingBootUiRef.current = true;
            setWaitingForBoot(true);
          }
          reducedTimerId = setTimeout(pollReduced, 40);
          return;
        }
        if (waitingBootUiRef.current) {
          waitingBootUiRef.current = false;
          setWaitingForBoot(false);
        }
        reducedTimerId = setTimeout(() => {
          if (finishedRef.current) return;
          const runFade = (ts: number) => {
            if (finishedRef.current) return;
            if (fadeStartTs === null) fadeStartTs = ts;
            const ft = clamp((ts - fadeStartTs) / REDUCED_FADE_MS, 0, 1);
            if (overlayRef.current) {
              overlayRef.current.style.opacity = (1 - easeOutCubic(ft)).toFixed(
                3,
              );
            }
            if (ft >= 1) {
              finishOnce();
              return;
            }
            rafId = window.requestAnimationFrame(runFade);
          };
          if (typeof window.requestAnimationFrame === "function") {
            rafId = window.requestAnimationFrame(runFade);
          } else {
            reducedFinishTimerId = setTimeout(finishOnce, REDUCED_FADE_MS);
          }
        }, REDUCED_HOLD_MS);
      };
      pollReduced();

      return () => {
        if (rafId !== null) window.cancelAnimationFrame(rafId);
        if (reducedTimerId !== null) clearTimeout(reducedTimerId);
        if (reducedFinishTimerId !== null) clearTimeout(reducedFinishTimerId);
      };
    }

    // Optional DEV-only URL freeze param (?launchAt=<ms>) for live visual verification
    const frozenMs = readDevFrozenTimeMs();
    if (frozenMs !== null) {
      renderAtMs(frozenMs);
      const handleResize = () => {
        flightSnapRef.current = null;
        renderAtMs(frozenMs);
      };
      window.addEventListener("resize", handleResize);
      if (typeof window.requestAnimationFrame === "function") {
        rafId = window.requestAnimationFrame(() => {
          if (!flightSnapRef.current?.hasTarget) {
            flightSnapRef.current = null;
          }
          renderAtMs(frozenMs);
        });
      }
      return () => {
        window.removeEventListener("resize", handleResize);
        if (
          rafId !== null &&
          typeof window.cancelAnimationFrame === "function"
        ) {
          window.cancelAnimationFrame(rafId);
        }
      };
    }

    // Standard full 60fps 7-beat RAF timeline
    let elapsedMs = 0;
    let lastTs: number | null = null;
    renderAtMs(0);

    const step = (ts: number) => {
      if (finishedRef.current) return;

      // Brisk 180ms skip fade-out when user clicks or presses Esc/Space/Enter
      if (skippingRef.current) {
        if (skipStartTsRef.current === null) skipStartTsRef.current = ts;
        const st = clamp((ts - skipStartTsRef.current) / SKIP_FADE_MS, 0, 1);
        const op = (1 - easeOutCubic(st)).toFixed(3);
        if (overlayRef.current) overlayRef.current.style.opacity = op;
        if (flightProxyRef.current) flightProxyRef.current.style.opacity = "0";
        if (st >= 1) {
          finishOnce();
          return;
        }
        rafId = window.requestAnimationFrame(step);
        return;
      }

      let rawDt = lastTs === null ? 0 : ts - lastTs;
      // Skip huge first-frame React mount layout hitch so Beat 1 never jumps
      if (elapsedMs === 0 && rawDt > 80) {
        rawDt = 0;
      }
      const dt = clamp(rawDt, 0, 34);
      lastTs = ts;

      let nextMs = elapsedMs + dt;

      // Real boot-readiness gate: pause gently at finished Beat 6 lockup until bootReady
      if (nextMs >= BEAT6_END && !bootReadyRef.current) {
        nextMs = BEAT6_END;
        if (!waitingBootUiRef.current) {
          waitingBootUiRef.current = true;
          setWaitingForBoot(true);
        }
      } else if (waitingBootUiRef.current && bootReadyRef.current) {
        waitingBootUiRef.current = false;
        setWaitingForBoot(false);
      }

      elapsedMs = nextMs;
      renderAtMs(elapsedMs);

      if (elapsedMs >= TOTAL_MS) {
        finishOnce();
        return;
      }
      rafId = window.requestAnimationFrame(step);
    };

    if (typeof window.requestAnimationFrame === "function") {
      rafId = window.requestAnimationFrame(step);
    }

    return () => {
      if (rafId !== null && typeof window.cancelAnimationFrame === "function") {
        window.cancelAnimationFrame(rafId);
      }
    };
  }, [reducedMotion, fireFlightLandedOnce, finishOnce, sigBlurFilterId]);

  // Keep DEV ?launchAt=<ms> snapshot fresh when async app theme/boot hydration finishes
  useEffect(() => {
    const frozenMs = readDevFrozenTimeMs();
    if (frozenMs === null || !renderAtMsRef.current) return;
    if (bootReady && !flightSnapRef.current?.hasTarget) {
      flightSnapRef.current = null;
    }
    renderAtMsRef.current(frozenMs);
  }, [bootReady, destinationTheme, accentPreset, destinationKind]);

  return (
    <div
      ref={overlayRef}
      role="status"
      aria-live="polite"
      aria-label="Opening Locker"
      data-testid="launch-animatic"
      data-destination-theme={destinationTheme}
      data-accent-preset={accentPreset}
      data-reduced-motion={reducedMotion ? "true" : "false"}
      data-beat="1"
      onClick={requestSkip}
      className="launch-animatic-overlay"
    >
      {/* Unified backdrop shell: mathematically 100% opaque throughout Beats 1-6
          in BOTH Light and Dark Mode; fades out ONLY during Beat 7 */}
      <div
        ref={backdropShellRef}
        data-testid="launch-backdrop-shell"
        className="launch-animatic-backdrop-shell"
        style={{ opacity: 1 }}
      >
        {/* Solid gallery-white (#f7f8fb) base — ALWAYS opacity: 1 inside the shell */}
        <div
          ref={backdropLightRef}
          data-testid="launch-backdrop-light"
          className="launch-animatic-backdrop-light"
          style={{ opacity: 1 }}
        />
        {/* Midnight Library (#10141d) surface fades cleanly on top during Beat 6 in Dark Mode */}
        <div
          ref={backdropDarkRef}
          data-testid="launch-backdrop-dark"
          className="launch-animatic-backdrop-dark"
          style={{ opacity: 0 }}
        />
      </div>

      {/* Centered 960x560 Crisp Geometric Vector Stage + Proportional Wordmark Overlay */}
      <div ref={stageFrameRef} className="launch-animatic-stage-frame">
        <svg
          data-testid="launch-animatic-svg"
          viewBox="0 0 960 560"
          className="launch-animatic-svg"
          xmlns="http://www.w3.org/2000/svg"
          aria-hidden="true"
          focusable="false"
        >
          <defs>
            {/* Aurora squircle gradients (revealed ONLY in Beat 6 bloom) */}
            <linearGradient id={bgGradId} x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stopColor={palette.stop0} />
              <stop offset="52%" stopColor={palette.stop1} />
              <stop offset="100%" stopColor={palette.stop2} />
            </linearGradient>
            <radialGradient id={aurora1Id} cx="22%" cy="18%" r="55%">
              <stop
                offset="0%"
                stopColor={palette.aurora1}
                stopOpacity="0.55"
              />
              <stop offset="100%" stopColor={palette.aurora1} stopOpacity="0" />
            </radialGradient>
            <radialGradient id={aurora2Id} cx="82%" cy="82%" r="55%">
              <stop
                offset="0%"
                stopColor={palette.aurora2}
                stopOpacity="0.45"
              />
              <stop offset="100%" stopColor={palette.aurora2} stopOpacity="0" />
            </radialGradient>

            {/* Generous filter region so optical ink-softening never clips on any browser */}
            <filter
              id={sigBlurFilterId}
              x="-15%"
              y="-40%"
              width="130%"
              height="180%"
            >
              <feGaussianBlur
                ref={sigBlurNodeRef}
                in="SourceGraphic"
                stdDeviation="0"
              />
            </filter>
          </defs>

          {/* Architectural gallery floor baseline (Beats 1 to 5 only) */}
          <g ref={floorLineGroupRef}>
            <line
              ref={floorLineRef}
              x1="160"
              y1="391"
              x2="800"
              y2="391"
              stroke="#111623"
              strokeOpacity="0.16"
              strokeWidth="2"
              strokeLinecap="round"
            />
            <rect
              ref={floorShadowRef}
              x="408"
              y="389"
              width="144"
              height="4"
              rx="2"
              fill="#111623"
              fillOpacity="0.14"
            />
          </g>

          {/* Camera Rig (1024x1024 locker space centered at 512,512) */}
          <g
            ref={cameraRigRef}
            transform="translate(480,290) scale(0.295) translate(-512,-512)"
          >
            {/* Aurora Squircle App Tile (exact app-icon.svg geometry, blooms in Beat 6) */}
            <g ref={squircleGroupRef} opacity="0">
              <rect
                ref={squircleRectRef}
                x="64"
                y="64"
                width="896"
                height="896"
                rx="208"
                ry="208"
                fill={`url(#${bgGradId})`}
              />
              <rect
                x="64"
                y="64"
                width="896"
                height="896"
                rx="208"
                ry="208"
                fill={`url(#${aurora1Id})`}
              />
              <rect
                x="64"
                y="64"
                width="896"
                height="896"
                rx="208"
                ry="208"
                fill={`url(#${aurora2Id})`}
              />
              <rect
                x="84"
                y="84"
                width="856"
                height="856"
                rx="190"
                ry="190"
                fill="none"
                stroke="#FFFFFF"
                strokeOpacity="0.18"
                strokeWidth="6"
              />
            </g>

            {/* Locker Squash-and-Stretch Recoil Group */}
            <g ref={lockerRecoilRef}>
              {/* Architectural Locker Feet (retract cleanly in Beat 6) */}
              <g ref={lockerFeetRef}>
                <rect
                  x="316"
                  y="796"
                  width="44"
                  height="58"
                  rx="12"
                  fill="#111623"
                />
                <rect
                  x="664"
                  y="796"
                  width="44"
                  height="58"
                  rx="12"
                  fill="#111623"
                />
              </g>

              {/* Locker Outer Chassis Shell */}
              <rect
                ref={lockerShellRef}
                x="272"
                y="208"
                width="480"
                height="608"
                rx="64"
                ry="64"
                fill="#111623"
              />

              {/* 3-Tier Structured Interior Cavity */}
              <g ref={lockerInteriorRef} opacity="0">
                <rect
                  x="298"
                  y="234"
                  width="428"
                  height="556"
                  rx="40"
                  fill="#1b2234"
                />
                <rect
                  x="306"
                  y="242"
                  width="412"
                  height="540"
                  rx="34"
                  fill="#232c42"
                />
                <rect
                  x="314"
                  y="250"
                  width="396"
                  height="524"
                  rx="28"
                  fill="#eceff6"
                />
                <path
                  d="M 314 278 Q 314 250 342 250 L 342 774 Q 314 774 314 746 Z"
                  fill="#dfe5f0"
                />
                <path
                  d="M 710 278 Q 710 250 682 250 L 682 774 Q 710 774 710 746 Z"
                  fill="#dfe5f0"
                />
                <rect
                  x="312"
                  y="410"
                  width="400"
                  height="16"
                  rx="4"
                  fill="#111623"
                />
                <rect
                  x="314"
                  y="410"
                  width="396"
                  height="4"
                  rx="2"
                  fill="#323d59"
                />
                <rect
                  x="312"
                  y="602"
                  width="400"
                  height="16"
                  rx="4"
                  fill="#111623"
                />
                <rect
                  x="314"
                  y="602"
                  width="396"
                  height="4"
                  rx="2"
                  fill="#323d59"
                />
                <rect
                  x="488"
                  y="666"
                  width="12"
                  height="108"
                  rx="4"
                  fill="#cbd3e3"
                />
              </g>

              {/* Beat 3 OKLCH Course Jewel Vector Props */}
              <g ref={propsLayerRef} opacity="0">
                {/* 1A. Bottom Textbook: Cobalt */}
                <g ref={propBook1Ref}>
                  <rect
                    x="330"
                    y="558"
                    width="166"
                    height="44"
                    rx="7"
                    fill="oklch(0.49 0.18 262)"
                  />
                  <rect
                    x="330"
                    y="558"
                    width="166"
                    height="10"
                    rx="4"
                    fill="oklch(0.60 0.16 262)"
                  />
                  <rect
                    x="348"
                    y="564"
                    width="10"
                    height="32"
                    rx="2"
                    fill="#FFFFFF"
                    fillOpacity="0.88"
                  />
                  <rect
                    x="364"
                    y="564"
                    width="5"
                    height="32"
                    rx="2"
                    fill="#FFFFFF"
                    fillOpacity="0.55"
                  />
                  <rect
                    x="466"
                    y="564"
                    width="22"
                    height="32"
                    rx="3"
                    fill="#f7f8fb"
                  />
                  <line
                    x1="471"
                    y1="572"
                    x2="484"
                    y2="572"
                    stroke="#111623"
                    strokeOpacity="0.22"
                    strokeWidth="2.5"
                    strokeLinecap="round"
                  />
                  <line
                    x1="471"
                    y1="580"
                    x2="484"
                    y2="580"
                    stroke="#111623"
                    strokeOpacity="0.22"
                    strokeWidth="2.5"
                    strokeLinecap="round"
                  />
                  <line
                    x1="471"
                    y1="588"
                    x2="484"
                    y2="588"
                    stroke="#111623"
                    strokeOpacity="0.22"
                    strokeWidth="2.5"
                    strokeLinecap="round"
                  />
                </g>

                {/* 1B. Middle Textbook: Orchid */}
                <g ref={propBook2Ref}>
                  <rect
                    x="338"
                    y="520"
                    width="152"
                    height="38"
                    rx="6"
                    fill="oklch(0.50 0.19 298)"
                  />
                  <rect
                    x="338"
                    y="520"
                    width="152"
                    height="8"
                    rx="3"
                    fill="oklch(0.64 0.16 298)"
                  />
                  <polygon
                    points="414,529 424,539 414,549 404,539"
                    fill="#FFFFFF"
                    fillOpacity="0.9"
                  />
                  <rect
                    x="354"
                    y="526"
                    width="6"
                    height="26"
                    rx="2"
                    fill="#FFFFFF"
                    fillOpacity="0.5"
                  />
                  <rect
                    x="462"
                    y="525"
                    width="20"
                    height="28"
                    rx="3"
                    fill="#f7f8fb"
                  />
                </g>

                {/* 1C. Top Textbook: Solar Amber + Bookmark Ribbon */}
                <g ref={propBook3Ref}>
                  <rect
                    x="346"
                    y="488"
                    width="136"
                    height="32"
                    rx="6"
                    fill="oklch(0.62 0.16 68)"
                  />
                  <rect
                    x="346"
                    y="488"
                    width="136"
                    height="7"
                    rx="3"
                    fill="oklch(0.75 0.15 72)"
                  />
                  <rect
                    x="364"
                    y="500"
                    width="58"
                    height="8"
                    rx="4"
                    fill="#111623"
                    fillOpacity="0.72"
                  />
                  <rect
                    x="458"
                    y="493"
                    width="18"
                    height="22"
                    rx="2.5"
                    fill="#f7f8fb"
                  />
                  <path
                    d="M 465 512 L 465 538 L 471 531 L 477 538 L 477 512 Z"
                    fill="#e11d48"
                  />
                </g>

                {/* 2. Insulated Thermos: Lagoon */}
                <g ref={propThermosRef}>
                  <path
                    d="M 366 266 C 366 252 394 252 394 266"
                    fill="none"
                    stroke="#111623"
                    strokeWidth="6"
                    strokeLinecap="round"
                  />
                  <rect
                    x="356"
                    y="268"
                    width="48"
                    height="24"
                    rx="7"
                    fill="#111623"
                  />
                  <rect x="360" y="290" width="40" height="8" fill="#323d59" />
                  <rect
                    x="346"
                    y="296"
                    width="68"
                    height="114"
                    rx="14"
                    fill="oklch(0.50 0.12 186)"
                  />
                  <rect
                    x="355"
                    y="304"
                    width="12"
                    height="98"
                    rx="6"
                    fill="oklch(0.66 0.11 186)"
                  />
                  <rect x="346" y="336" width="68" height="22" fill="#FFFFFF" />
                  <rect x="346" y="358" width="68" height="8" fill="#111623" />
                </g>

                {/* 3A. Spiral Notebook 1: Lagoon */}
                <g ref={propNotebook1Ref}>
                  <rect
                    x="540"
                    y="458"
                    width="64"
                    height="144"
                    rx="8"
                    fill="oklch(0.52 0.13 186)"
                  />
                  <rect
                    x="556"
                    y="476"
                    width="34"
                    height="26"
                    rx="4"
                    fill="#FFFFFF"
                  />
                  <line
                    x1="563"
                    y1="485"
                    x2="583"
                    y2="485"
                    stroke="#111623"
                    strokeWidth="3"
                    strokeLinecap="round"
                  />
                  <line
                    x1="563"
                    y1="494"
                    x2="577"
                    y2="494"
                    stroke="#111623"
                    strokeOpacity="0.4"
                    strokeWidth="3"
                    strokeLinecap="round"
                  />
                  <rect
                    x="532"
                    y="474"
                    width="16"
                    height="7"
                    rx="3.5"
                    fill="#111623"
                  />
                  <rect
                    x="532"
                    y="502"
                    width="16"
                    height="7"
                    rx="3.5"
                    fill="#111623"
                  />
                  <rect
                    x="532"
                    y="530"
                    width="16"
                    height="7"
                    rx="3.5"
                    fill="#111623"
                  />
                  <rect
                    x="532"
                    y="558"
                    width="16"
                    height="7"
                    rx="3.5"
                    fill="#111623"
                  />
                  <rect
                    x="532"
                    y="582"
                    width="16"
                    height="7"
                    rx="3.5"
                    fill="#111623"
                  />
                </g>

                {/* 3B. Spiral Notebook 2: Twilight */}
                <g ref={propNotebook2Ref}>
                  <g transform="rotate(-7 654 602)">
                    <rect
                      x="616"
                      y="452"
                      width="62"
                      height="150"
                      rx="8"
                      fill="oklch(0.48 0.18 275)"
                    />
                    <rect
                      x="628"
                      y="452"
                      width="10"
                      height="150"
                      fill="oklch(0.60 0.16 275)"
                    />
                    <rect
                      x="642"
                      y="476"
                      width="24"
                      height="44"
                      rx="4"
                      fill="#FFFFFF"
                      fillOpacity="0.92"
                    />
                    <circle
                      cx="654"
                      cy="498"
                      r="5"
                      fill="oklch(0.48 0.18 275)"
                    />
                    <rect
                      x="609"
                      y="472"
                      width="15"
                      height="6.5"
                      rx="3.2"
                      fill="#111623"
                    />
                    <rect
                      x="609"
                      y="504"
                      width="15"
                      height="6.5"
                      rx="3.2"
                      fill="#111623"
                    />
                    <rect
                      x="609"
                      y="536"
                      width="15"
                      height="6.5"
                      rx="3.2"
                      fill="#111623"
                    />
                    <rect
                      x="609"
                      y="568"
                      width="15"
                      height="6.5"
                      rx="3.2"
                      fill="#111623"
                    />
                  </g>
                </g>

                {/* 4. Lecture Folder + Fluttering Pages: Alpine */}
                <g ref={propFolderRef}>
                  <path
                    d="M 520 302 C 520 292 526 286 536 286 L 594 286 C 602 286 608 292 612 302 L 682 302 C 690 302 696 308 696 316 L 696 410 L 520 410 Z"
                    fill="oklch(0.41 0.13 156)"
                  />
                  <g ref={propPageARef}>
                    <rect
                      x="536"
                      y="276"
                      width="132"
                      height="118"
                      rx="6"
                      fill="#FFFFFF"
                      stroke="#d5dce8"
                      strokeWidth="2"
                    />
                    <line
                      x1="554"
                      y1="298"
                      x2="642"
                      y2="298"
                      stroke="#111623"
                      strokeOpacity="0.25"
                      strokeWidth="4"
                      strokeLinecap="round"
                    />
                    <line
                      x1="554"
                      y1="314"
                      x2="622"
                      y2="314"
                      stroke="#111623"
                      strokeOpacity="0.18"
                      strokeWidth="4"
                      strokeLinecap="round"
                    />
                  </g>
                  <g ref={propPageBRef}>
                    <rect
                      x="550"
                      y="286"
                      width="130"
                      height="110"
                      rx="6"
                      fill="#f9fafc"
                      stroke="#d5dce8"
                      strokeWidth="2"
                    />
                    <rect
                      x="566"
                      y="302"
                      width="38"
                      height="12"
                      rx="3"
                      fill="oklch(0.62 0.16 68)"
                    />
                    <line
                      x1="566"
                      y1="326"
                      x2="652"
                      y2="326"
                      stroke="#111623"
                      strokeOpacity="0.22"
                      strokeWidth="4"
                      strokeLinecap="round"
                    />
                  </g>
                  <rect
                    x="516"
                    y="318"
                    width="182"
                    height="92"
                    rx="10"
                    fill="oklch(0.49 0.14 156)"
                  />
                  <rect
                    x="534"
                    y="338"
                    width="76"
                    height="12"
                    rx="6"
                    fill="#FFFFFF"
                    fillOpacity="0.88"
                  />
                  <rect
                    x="534"
                    y="358"
                    width="48"
                    height="8"
                    rx="4"
                    fill="#FFFFFF"
                    fillOpacity="0.45"
                  />
                </g>

                {/* 5. Sleek Upright Laptop + Cobalt Archive Binder */}
                <g ref={propLaptopRef}>
                  <rect
                    x="336"
                    y="640"
                    width="136"
                    height="134"
                    rx="10"
                    fill="#2b4acb"
                  />
                  <rect
                    x="352"
                    y="658"
                    width="104"
                    height="36"
                    rx="6"
                    fill="#EEF2FF"
                  />
                  <rect
                    x="366"
                    y="670"
                    width="76"
                    height="7"
                    rx="3.5"
                    fill="#2b4acb"
                    fillOpacity="0.55"
                  />
                  <rect
                    x="366"
                    y="681"
                    width="52"
                    height="6"
                    rx="3"
                    fill="#2b4acb"
                    fillOpacity="0.3"
                  />
                  <circle cx="404" cy="738" r="14" fill="#1E3A8A" />
                  <circle cx="404" cy="738" r="6" fill="#FFFFFF" />

                  <g>
                    <rect
                      x="524"
                      y="632"
                      width="156"
                      height="142"
                      rx="12"
                      fill="#d8e0ee"
                      stroke="#111623"
                      strokeWidth="5"
                    />
                    <rect
                      x="658"
                      y="634"
                      width="20"
                      height="138"
                      rx="6"
                      fill="#111623"
                    />
                    <rect
                      x="664"
                      y="658"
                      width="6"
                      height="90"
                      rx="3"
                      fill="#475569"
                    />
                    <rect
                      x="536"
                      y="644"
                      width="110"
                      height="118"
                      rx="6"
                      fill="#e8edf6"
                    />
                    <rect
                      x="580"
                      y="690"
                      width="22"
                      height="26"
                      rx="5"
                      fill="#111623"
                    />
                    <circle cx="591" cy="703" r="3.5" fill="#38BDF8" />
                  </g>
                </g>

                {/* Impact Micro-Ticks */}
                <g
                  ref={impactBurstsRef}
                  stroke="#111623"
                  strokeWidth="4"
                  strokeLinecap="round"
                  opacity="0"
                >
                  <line x1="0" y1="-22" x2="0" y2="-36" />
                  <line x1="18" y1="-16" x2="29" y2="-27" />
                  <line x1="-18" y1="-16" x2="-29" y2="-27" />
                </g>
              </g>

              {/* Inside Open Door Panel (hinged at x=272) */}
              <g ref={insideDoorHingeRef} opacity="0">
                <rect
                  x="-128"
                  y="208"
                  width="400"
                  height="608"
                  rx="52"
                  fill="#1a2234"
                />
                <rect
                  x="-104"
                  y="232"
                  width="352"
                  height="560"
                  rx="36"
                  fill="#252f47"
                />
                <rect
                  x="-80"
                  y="264"
                  width="304"
                  height="16"
                  rx="8"
                  fill="#1a2234"
                />
                <rect
                  x="-80"
                  y="744"
                  width="304"
                  height="16"
                  rx="8"
                  fill="#1a2234"
                />

                {/* Geometric Metal Hook */}
                <g>
                  <rect
                    x="56"
                    y="330"
                    width="36"
                    height="72"
                    rx="10"
                    fill="#d8e0ee"
                  />
                  <circle cx="74" cy="346" r="5" fill="#111623" />
                  <path
                    d="M 74 374 L 74 402 C 74 416 94 416 94 400"
                    fill="none"
                    stroke="#FFFFFF"
                    strokeWidth="10"
                    strokeLinecap="round"
                  />
                </g>

                {/* 6. Over-Ear Headphones resting snugly on hook */}
                <g ref={propHeadphonesRef} opacity="0">
                  <g ref={headphonesSwingPivotRef}>
                    <path
                      d="M 18 470 C 18 394 130 394 130 470"
                      fill="none"
                      stroke="oklch(0.49 0.18 262)"
                      strokeWidth="18"
                      strokeLinecap="round"
                    />
                    <path
                      d="M 32 448 C 46 410 102 410 116 448"
                      fill="none"
                      stroke="oklch(0.66 0.15 262)"
                      strokeWidth="5"
                      strokeLinecap="round"
                    />
                    <rect
                      x="-2"
                      y="460"
                      width="34"
                      height="58"
                      rx="15"
                      fill="#111623"
                    />
                    <rect
                      x="18"
                      y="468"
                      width="16"
                      height="42"
                      rx="8"
                      fill="oklch(0.55 0.13 186)"
                    />
                    <rect
                      x="116"
                      y="460"
                      width="34"
                      height="58"
                      rx="15"
                      fill="#111623"
                    />
                    <rect
                      x="114"
                      y="468"
                      width="16"
                      height="42"
                      rx="8"
                      fill="oklch(0.55 0.13 186)"
                    />
                  </g>
                </g>

                {/* Beat 4: Warm Yellow Sticky Note with folded corner & star/check doodle */}
                <g ref={propStickyNoteRef} opacity="0">
                  <rect
                    x="26"
                    y="574"
                    width="108"
                    height="108"
                    rx="4"
                    fill="#111623"
                    fillOpacity="0.28"
                  />
                  <path
                    d="M 20 568 L 128 568 L 128 650 L 102 676 L 20 676 Z"
                    fill="#fde047"
                  />
                  <rect x="20" y="568" width="108" height="16" fill="#facc15" />
                  <path d="M 102 676 L 102 650 L 128 650 Z" fill="#eab308" />
                  <path
                    d="M 42 612 L 54 624 L 78 598"
                    fill="none"
                    stroke="#111623"
                    strokeWidth="6"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                  <polygon
                    points="98,600 101,608 110,608 103,613 106,622 98,617 90,622 93,613 86,608 95,608"
                    fill="#111623"
                  />
                  <line
                    x1="40"
                    y1="644"
                    x2="88"
                    y2="644"
                    stroke="#111623"
                    strokeOpacity="0.4"
                    strokeWidth="4.5"
                    strokeLinecap="round"
                  />
                  <line
                    x1="40"
                    y1="658"
                    x2="72"
                    y2="658"
                    stroke="#111623"
                    strokeOpacity="0.3"
                    strokeWidth="4.5"
                    strokeLinecap="round"
                  />
                </g>

                <rect
                  x="262"
                  y="294"
                  width="18"
                  height="44"
                  rx="6"
                  fill="#323d59"
                />
                <rect
                  x="262"
                  y="686"
                  width="18"
                  height="44"
                  rx="6"
                  fill="#323d59"
                />
              </g>

              {/* Front Locker Door Panel (matte-black -> crisp white in Beat 6) */}
              <g ref={frontDoorHingeRef}>
                <rect
                  ref={doorEdgeStripRef}
                  x="742"
                  y="220"
                  width="14"
                  height="584"
                  rx="6"
                  fill="#323d59"
                  opacity="0"
                />
                <rect
                  ref={doorBodyRef}
                  x="272"
                  y="208"
                  width="480"
                  height="608"
                  rx="64"
                  ry="64"
                  fill="#111623"
                />

                <rect
                  ref={vent1Ref}
                  x="352"
                  y="292"
                  width="320"
                  height="32"
                  rx="16"
                  fill="#2c3750"
                />
                <rect
                  ref={vent2Ref}
                  x="352"
                  y="352"
                  width="320"
                  height="32"
                  rx="16"
                  fill="#242e44"
                />
                <rect
                  ref={vent3Ref}
                  x="352"
                  y="412"
                  width="220"
                  height="32"
                  rx="16"
                  fill="#1e273a"
                />

                <rect
                  ref={archiveBoxRef}
                  x="352"
                  y="544"
                  width="212"
                  height="176"
                  rx="28"
                  fill="#1b2234"
                />
                <rect
                  ref={archiveLine1Ref}
                  x="384"
                  y="584"
                  width="148"
                  height="22"
                  rx="11"
                  fill="#2d3852"
                />
                <rect
                  ref={archiveLine2Ref}
                  x="384"
                  y="628"
                  width="112"
                  height="22"
                  rx="11"
                  fill="#263047"
                />
                <rect
                  ref={archiveLine3Ref}
                  x="384"
                  y="672"
                  width="132"
                  height="22"
                  rx="11"
                  fill="#212a3f"
                />

                {/* Beat 5 Combo Dial -> Beat 6 Vertical Pill Latch + Circular Pin */}
                <g>
                  <circle
                    ref={dialLockPulseRef}
                    cx="644"
                    cy="576"
                    r="72"
                    fill="none"
                    stroke="#38BDF8"
                    strokeWidth="6"
                    opacity="0"
                  />
                  <g
                    ref={dialTickSparksRef}
                    stroke="#38BDF8"
                    strokeWidth="5"
                    strokeLinecap="round"
                    opacity="0"
                  >
                    <line x1="644" y1="484" x2="644" y2="498" />
                    <line x1="690" y1="496" x2="682" y2="508" />
                    <line x1="598" y1="496" x2="606" y2="508" />
                  </g>
                  <rect
                    ref={morphLatchBodyRef}
                    x="616"
                    y="536"
                    width="56"
                    height="156"
                    rx="28"
                    fill="#2b354d"
                    stroke="#f7f8fb"
                    strokeWidth="0"
                  />
                  <g ref={dialWheelGroupRef} opacity="0">
                    <polygon points="644,515 636,527 652,527" fill="#38BDF8" />
                    <g ref={dialRotorRef}>
                      <line
                        x1="644"
                        y1="528"
                        x2="644"
                        y2="544"
                        stroke="#FFFFFF"
                        strokeWidth="5"
                        strokeLinecap="round"
                      />
                      <line
                        x1="668"
                        y1="534"
                        x2="661"
                        y2="545"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="686"
                        y1="552"
                        x2="675"
                        y2="559"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="692"
                        y1="576"
                        x2="678"
                        y2="576"
                        stroke="#FFFFFF"
                        strokeWidth="5"
                        strokeLinecap="round"
                      />
                      <line
                        x1="686"
                        y1="600"
                        x2="675"
                        y2="593"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="668"
                        y1="618"
                        x2="661"
                        y2="607"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="644"
                        y1="624"
                        x2="644"
                        y2="610"
                        stroke="#FFFFFF"
                        strokeWidth="5"
                        strokeLinecap="round"
                      />
                      <line
                        x1="620"
                        y1="618"
                        x2="627"
                        y2="607"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="602"
                        y1="600"
                        x2="613"
                        y2="593"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="596"
                        y1="576"
                        x2="610"
                        y2="576"
                        stroke="#FFFFFF"
                        strokeWidth="5"
                        strokeLinecap="round"
                      />
                      <line
                        x1="602"
                        y1="552"
                        x2="613"
                        y2="559"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                      <line
                        x1="620"
                        y1="534"
                        x2="627"
                        y2="545"
                        stroke="#FFFFFF"
                        strokeOpacity="0.65"
                        strokeWidth="4"
                        strokeLinecap="round"
                      />
                    </g>
                  </g>
                  <circle
                    ref={morphLatchPinRef}
                    cx="644"
                    cy="576"
                    r="12"
                    fill="#f7f8fb"
                  />
                </g>
              </g>
            </g>
          </g>

          {/* Beat 6: Refined Calligraphic Cursive 'Locker' Signature
              Centered optically at x=480 on baseline y=392, sequenced smoothly
              across natural pen strokes (L -> o -> c-k-e-r) with unmistakable
              editorial script 'r' shoulder and delicate notebook underline. */}
          <g ref={svgWordmarkRootRef} opacity="0">
            <g
              ref={sigGroupRef}
              data-testid="launch-wordmark-signature"
              opacity="0"
            >
              {/* Stroke 1: Poised calligraphic capital 'L' */}
              <path
                ref={sigStrokeLRef}
                d="M 417 356 C 414 369 410 381 408 389 C 407 392 410 393 416 392.5 C 423 392 428.5 390.5 433 388"
                fill="none"
                stroke="#111623"
                strokeWidth="3.35"
                strokeLinecap="round"
                strokeLinejoin="round"
                opacity="0"
              />
              {/* Stroke 2: Smooth C1-closed counter-clockwise cursive 'o' */}
              <path
                ref={sigStrokeORef}
                d="M 454 375.2 C 451.2 371.2 442 370.6 438.2 376.6 C 434.4 382.6 436.8 391.8 444.8 392.5 C 452.6 393.2 458.4 385.6 456.4 378.8 C 455.9 377.3 455.4 377.2 454 375.2"
                fill="none"
                stroke="#111623"
                strokeWidth="3.35"
                strokeLinecap="round"
                strokeLinejoin="round"
                opacity="0"
              />
              {/* Stroke 3: Flowing cursive 'c' -> 'k' -> 'e' -> crisp modern 'r' */}
              <path
                ref={sigStrokeCkerRef}
                d="M 477.5 373.5 C 474 370 465.8 371 463.2 377 C 460.2 383.5 463.2 392 470.8 392.5 C 476.8 393 482 387.5 485.5 380 C 490.2 370 495.2 357.5 494.2 354 C 493 351 488.8 352.5 487.2 358.8 C 484.6 369 483.2 381 482.2 392 C 483.6 385 485.4 379 488.4 375.5 C 492.4 371 499.2 371.5 499.2 376.5 C 499.2 380.5 494 382.5 488.4 382.5 C 493 384 496.5 391.5 501.6 392 C 505.2 392.2 508.2 389.5 511.2 385.5 C 515.4 382.5 524 379.5 524 374.5 C 524 370.5 516.5 370 512.4 375 C 508.4 380.5 509.8 391.5 518 392.5 C 524 393 529.2 388.5 532.8 381.5 C 534.3 378.5 535.3 374.5 535.8 372 C 534.8 378.5 533.8 385.5 532.8 392 C 534.3 385 536.3 379.5 538.8 375.5 C 542 371.5 546.8 370.5 551 372.5"
                fill="none"
                stroke="#111623"
                strokeWidth="3.35"
                strokeLinecap="round"
                strokeLinejoin="round"
                opacity="0"
              />
            </g>

            {/* Delicate subtle calligraphic underline */}
            <path
              ref={sigFlourishRef}
              d="M 410 404.5 Q 480 401.2 550 404.2"
              fill="none"
              stroke="#111623"
              strokeWidth="1.9"
              strokeLinecap="round"
              opacity="0"
            />
          </g>
        </svg>

        {/* Organic Plus Jakarta Sans Variable (font-weight: 600) wordmark overlay */}
        <div
          ref={typesetLayerRef}
          data-testid="launch-wordmark-typeset"
          data-resolved="false"
          className="launch-animatic-wordmark-html"
          style={{ opacity: 0 }}
          aria-hidden="true"
        >
          <span ref={typesetTextRef} className="launch-animatic-wordmark-text">
            {WORDMARK_LETTERS.map((ch, idx) => (
              <span
                key={idx}
                ref={(el) => {
                  typesetLetterRefs.current[idx] = el;
                }}
                className="launch-animatic-wordmark-letter"
                style={{ opacity: 0 }}
              >
                {ch}
              </span>
            ))}
          </span>
        </div>
      </div>

      {/* Viewport-wide GPU Flight Proxy for Beat 7 Flight-to-Sidebar / Onboarding touchdown */}
      <div
        ref={flightProxyRef}
        data-testid="launch-flight-proxy"
        className="launch-animatic-flight-proxy"
        style={{ opacity: 0, visibility: "hidden" }}
      >
        <LockerBrandMark accentPreset={accentPreset} className="size-full" />
      </div>

      {/* Quiet monospace status line if vault startup is still hydrating past Beat 6 */}
      <div
        data-testid="launch-boot-status"
        className="launch-animatic-boot-status"
        style={{
          opacity: waitingForBoot ? 0.72 : 0,
          color: darkHintTone ? "#8a96ac" : "#5d677e",
        }}
      >
        Opening local vault...
      </div>

      {/* Whisper-quiet skip cue shown only after ~1.0s once boot is ready */}
      <div
        data-testid="launch-skip-hint"
        className="launch-animatic-skip-hint"
        style={{
          opacity: showSkipHint ? 0.48 : 0,
          color: darkHintTone ? "#8a96ac" : "#5d677e",
        }}
      >
        Click or press Esc to skip
      </div>
    </div>
  );
}
