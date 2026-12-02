import { useCallback, useSyncExternalStore } from "react";
import { useUiStore } from "../../stores/ui-store";

/**
 * Responsive 3-zone breakpoints for the workspace shell.
 *
 * - wide:    >= 1180px  inline 248px rail, flexible stage, resizable inspector
 * - compact: 860-1179px inline 236px rail while browsing; rail auto-collapses
 *            while the inspector is open so the stage keeps >= 350px
 * - narrow:  < 860px    rail lives in a slide-over drawer, inspector is a
 *            full-viewport sheet
 */
export type ShellBreakpoint = "wide" | "compact" | "narrow";

export const SHELL_WIDE_MIN = 1180;
export const SHELL_COMPACT_MIN = 860;

export const RAIL_WIDTH: Record<Exclude<ShellBreakpoint, "narrow">, number> = {
  wide: 248,
  compact: 236,
};

export const STAGE_MIN_WIDTH: Record<
  Exclude<ShellBreakpoint, "narrow">,
  number
> = {
  wide: 380,
  compact: 350,
};

export const INSPECTOR_BOUNDS: Record<
  Exclude<ShellBreakpoint, "narrow">,
  { min: number; max: number; maxViewportRatio: number }
> = {
  wide: { min: 460, max: 580, maxViewportRatio: 0.52 },
  compact: { min: 440, max: 540, maxViewportRatio: 0.56 },
};

export function breakpointForWidth(width: number): ShellBreakpoint {
  if (width >= SHELL_WIDE_MIN) return "wide";
  if (width >= SHELL_COMPACT_MIN) return "compact";
  return "narrow";
}

function readViewportWidth(): number {
  if (typeof window === "undefined") return SHELL_WIDE_MIN;
  return window.innerWidth;
}

function subscribeToResize(onChange: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

export function useViewportWidth(): number {
  return useSyncExternalStore(
    subscribeToResize,
    readViewportWidth,
    () => SHELL_WIDE_MIN,
  );
}

export function useShellBreakpoint(): ShellBreakpoint {
  return breakpointForWidth(useViewportWidth());
}

/**
 * Clamp the stored inspector width to the bounds of the current breakpoint,
 * while guaranteeing the main stage keeps its minimum width next to the rail.
 */
export function resolveInspectorWidth(
  storedWidth: number,
  breakpoint: ShellBreakpoint,
  viewportWidth: number,
  railWidth: number,
): number {
  if (breakpoint === "narrow") return viewportWidth;
  const bounds = INSPECTOR_BOUNDS[breakpoint];
  const roomForInspector =
    viewportWidth - railWidth - STAGE_MIN_WIDTH[breakpoint];
  const max = Math.max(
    bounds.min,
    Math.min(
      bounds.max,
      Math.floor(viewportWidth * bounds.maxViewportRatio),
      roomForInspector,
    ),
  );
  return Math.round(Math.min(max, Math.max(bounds.min, storedWidth)));
}

export interface ShellLayout {
  breakpoint: ShellBreakpoint;
  viewportWidth: number;
  inspectorOpen: boolean;
  /** Rail is hidden because the inspector opened in the compact range. */
  railAutoCollapsed: boolean;
  /** Rail renders inline as Zone 1. */
  railInline: boolean;
  /** Width in px the inline rail occupies (0 when not inline). */
  railWidth: number;
  /** Inspector is expanded to full stage and <main> is unmounted. */
  hideMainStage: boolean;
  /** Reveal navigation: drawer when inline rail is unavailable, else un-collapse. */
  revealRail: () => void;
  /** Keyboard shortcut handler for Cmd/Ctrl+\. */
  toggleRail: () => void;
}

export function useShellLayout(): ShellLayout {
  const viewportWidth = useViewportWidth();
  const breakpoint = breakpointForWidth(viewportWidth);
  const leftRailCollapsed = useUiStore((s) => s.leftRailCollapsed);
  const inspectorOpen = useUiStore((s) => s.inspectorStack.length > 0);
  const inspectorExpanded = useUiStore((s) => s.inspectorExpanded);
  const setLeftRailCollapsed = useUiStore((s) => s.setLeftRailCollapsed);
  const setMobileNavOpen = useUiStore((s) => s.setMobileNavOpen);

  const railAutoCollapsed = breakpoint === "compact" && inspectorOpen;
  const railInline =
    breakpoint !== "narrow" && !leftRailCollapsed && !railAutoCollapsed;
  const railWidth =
    breakpoint !== "narrow" && railInline ? RAIL_WIDTH[breakpoint] : 0;
  const hideMainStage =
    breakpoint !== "narrow" && inspectorExpanded && inspectorOpen;
  const drawerOnly = breakpoint === "narrow" || railAutoCollapsed;

  const revealRail = useCallback(() => {
    if (drawerOnly) {
      setMobileNavOpen(true);
    } else {
      setLeftRailCollapsed(false);
    }
  }, [drawerOnly, setLeftRailCollapsed, setMobileNavOpen]);

  const toggleRail = useCallback(() => {
    if (drawerOnly) {
      setMobileNavOpen(!useUiStore.getState().mobileNavOpen);
    } else {
      setLeftRailCollapsed(!useUiStore.getState().leftRailCollapsed);
    }
  }, [drawerOnly, setLeftRailCollapsed, setMobileNavOpen]);

  return {
    breakpoint,
    viewportWidth,
    inspectorOpen,
    railAutoCollapsed,
    railInline,
    railWidth,
    hideMainStage,
    revealRail,
    toggleRail,
  };
}
