import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { cn } from "@/lib/utils";

export interface AnchoredMenuProps {
  open: boolean;
  onClose: () => void;
  anchorRef: React.RefObject<HTMLElement | null>;
  ariaLabel: string;
  align?: "start" | "end";
  width?: number;
  className?: string;
  children: ReactNode;
}

export function AnchoredMenu({
  open,
  onClose,
  anchorRef,
  ariaLabel,
  align = "end",
  width = 256,
  className,
  children,
}: AnchoredMenuProps) {
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [style, setStyle] = useState<CSSProperties>({ visibility: "hidden" });

  useLayoutEffect(() => {
    if (!open) return;

    function updatePosition() {
      const anchor = anchorRef.current;
      if (!anchor || typeof window === "undefined") return;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const rect = anchor.getBoundingClientRect();
      const mainRect = anchor.closest("main")?.getBoundingClientRect();
      const boundsLeft = Math.max(12, (mainRect?.left ?? 0) + 12);
      const boundsRight = Math.min(vw - 12, (mainRect?.right ?? vw) - 12);
      const desiredWidth = Math.min(
        width,
        Math.max(200, boundsRight - boundsLeft),
      );
      const measuredHeight = menuRef.current?.offsetHeight ?? 220;

      const preferredLeft =
        align === "start" ? rect.left : rect.right - desiredWidth;
      const left = Math.max(
        boundsLeft,
        Math.min(preferredLeft, boundsRight - desiredWidth),
      );
      const fitsBelow = rect.bottom + 6 + measuredHeight <= vh - 12;
      const top = fitsBelow
        ? rect.bottom + 6
        : Math.max(12, rect.top - measuredHeight - 6);

      setStyle({
        position: "fixed",
        top: Math.round(top),
        left: Math.round(left),
        width: Math.round(desiredWidth),
        visibility: "visible",
      });
    }

    updatePosition();
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, [open, anchorRef, align, width]);

  useEffect(() => {
    if (!open) return;
    function handlePointerDown(e: MouseEvent) {
      const target = e.target as Node;
      if (
        menuRef.current &&
        !menuRef.current.contains(target) &&
        !(anchorRef.current && anchorRef.current.contains(target))
      ) {
        onClose();
      }
    }
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    }
    document.addEventListener("mousedown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [open, onClose, anchorRef]);

  if (!open || typeof document === "undefined") return null;

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      aria-label={ariaLabel}
      style={style}
      className={cn(
        "z-50 rounded-xl border border-border bg-popover text-popover-foreground py-1.5 shadow-[0_12px_32px_-8px_rgba(17,22,35,0.22)] dark:shadow-[0_14px_36px_-8px_rgba(0,0,0,0.65)]",
        className,
      )}
    >
      {children}
    </div>,
    document.body,
  );
}
