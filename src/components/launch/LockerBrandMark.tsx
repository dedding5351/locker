import { useId } from "react";
import { type AccentPreset, useUiStore } from "../../stores/ui-store";

export interface LockerBrandPalette {
  stop0: string;
  stop1: string;
  stop2: string;
  aurora1: string;
  aurora2: string;
  detail: string;
  well: string;
}

/**
 * Exact Cobalt-Aurora palette from src-tauri/icons/app-icon.svg for `cobalt`,
 * plus harmonious Scholarly Studio palettes for indigo, forest, and slate.
 */
export const BRAND_PALETTES: Record<AccentPreset, LockerBrandPalette> = {
  cobalt: {
    stop0: "#1E3A8A",
    stop1: "#3B5BDB",
    stop2: "#6366F1",
    aurora1: "#38BDF8",
    aurora2: "#C084FC",
    detail: "#3B5BDB",
    well: "#EEF2FF",
  },
  indigo: {
    stop0: "#2E2585",
    stop1: "#4F46E5",
    stop2: "#7C3AED",
    aurora1: "#60A5FA",
    aurora2: "#D8B4FE",
    detail: "#4F46E5",
    well: "#ECEBFF",
  },
  forest: {
    stop0: "#0D3B2E",
    stop1: "#16654E",
    stop2: "#10B981",
    aurora1: "#34D399",
    aurora2: "#38BDF8",
    detail: "#16654E",
    well: "#E5F4EF",
  },
  slate: {
    stop0: "#111623",
    stop1: "#252E42",
    stop2: "#475569",
    aurora1: "#94A3B8",
    aurora2: "#7B9CFF",
    detail: "#202636",
    well: "#E8ECF3",
  },
};

export interface LockerBrandMarkProps {
  className?: string;
  /** Optional explicit accent preset; defaults to active ui-store accentPreset. */
  accentPreset?: AccentPreset;
}

/**
 * Crisp miniature Locker squircle icon matching src-tauri/icons/app-icon.svg.
 * Uses viewBox="64 64 896 896" so the squircle fills its badge slot edge-to-edge
 * for pixel-identical Beat 7 Flight-to-Sidebar touchdown continuity.
 */
export function LockerBrandMark({
  className,
  accentPreset,
}: LockerBrandMarkProps) {
  const storeAccent = useUiStore((s) => s.accentPreset);
  const resolvedAccent: AccentPreset =
    accentPreset && accentPreset in BRAND_PALETTES
      ? accentPreset
      : storeAccent && storeAccent in BRAND_PALETTES
        ? storeAccent
        : "cobalt";
  const palette = BRAND_PALETTES[resolvedAccent];

  const uid = useId().replace(/:/g, "");
  const bgId = `locker-mark-bg-${uid}`;
  const a1Id = `locker-mark-a1-${uid}`;
  const a2Id = `locker-mark-a2-${uid}`;

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="64 64 896 896"
      className={className}
      aria-hidden="true"
      focusable="false"
    >
      <defs>
        <linearGradient id={bgId} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor={palette.stop0} />
          <stop offset="52%" stopColor={palette.stop1} />
          <stop offset="100%" stopColor={palette.stop2} />
        </linearGradient>
        <radialGradient id={a1Id} cx="22%" cy="18%" r="55%">
          <stop offset="0%" stopColor={palette.aurora1} stopOpacity="0.55" />
          <stop offset="100%" stopColor={palette.aurora1} stopOpacity="0" />
        </radialGradient>
        <radialGradient id={a2Id} cx="82%" cy="82%" r="55%">
          <stop offset="0%" stopColor={palette.aurora2} stopOpacity="0.45" />
          <stop offset="100%" stopColor={palette.aurora2} stopOpacity="0" />
        </radialGradient>
      </defs>

      {/* Rounded squircle app tile */}
      <rect
        x="64"
        y="64"
        width="896"
        height="896"
        rx="208"
        ry="208"
        fill={`url(#${bgId})`}
      />
      <rect
        x="64"
        y="64"
        width="896"
        height="896"
        rx="208"
        ry="208"
        fill={`url(#${a1Id})`}
      />
      <rect
        x="64"
        y="64"
        width="896"
        height="896"
        rx="208"
        ry="208"
        fill={`url(#${a2Id})`}
      />

      {/* Subtle inner rim */}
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

      {/* Locker Door Body */}
      <rect
        x="272"
        y="208"
        width="480"
        height="608"
        rx="64"
        ry="64"
        fill="#FFFFFF"
        fillOpacity="0.96"
      />

      {/* Top Locker Vent Slots */}
      <rect
        x="352"
        y="292"
        width="320"
        height="32"
        rx="16"
        fill={palette.detail}
        fillOpacity="0.88"
      />
      <rect
        x="352"
        y="352"
        width="320"
        height="32"
        rx="16"
        fill={palette.detail}
        fillOpacity="0.62"
      />
      <rect
        x="352"
        y="412"
        width="220"
        height="32"
        rx="16"
        fill={palette.detail}
        fillOpacity="0.38"
      />

      {/* Archive Shelf / Book Divider */}
      <rect
        x="352"
        y="544"
        width="212"
        height="176"
        rx="28"
        fill={palette.well}
      />
      <rect
        x="384"
        y="584"
        width="148"
        height="22"
        rx="11"
        fill={palette.detail}
        fillOpacity="0.45"
      />
      <rect
        x="384"
        y="628"
        width="112"
        height="22"
        rx="11"
        fill={palette.detail}
        fillOpacity="0.3"
      />
      <rect
        x="384"
        y="672"
        width="132"
        height="22"
        rx="11"
        fill={palette.detail}
        fillOpacity="0.22"
      />

      {/* Locker Handle / Latch */}
      <rect
        x="616"
        y="536"
        width="56"
        height="156"
        rx="28"
        fill={palette.detail}
      />
      <circle cx="644" cy="576" r="12" fill="#FFFFFF" />
    </svg>
  );
}
