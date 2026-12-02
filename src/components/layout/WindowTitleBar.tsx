import type { ReactNode } from "react";
import { PanelLeft } from "lucide-react";
import { cn } from "@/lib/utils";
import { formatShortcut, isMacOs } from "../../lib/platform";
import { Button, Tooltip, TooltipContent, TooltipTrigger } from "../ui";

/**
 * Window title bar strip.
 *
 * On macOS, `tauri.conf.json` uses `titleBarStyle: "Overlay"`, which places
 * native Close / Minimize / Zoom controls at roughly x 12-74px, y 0-38px.
 * When `safeInset` is true on macOS, a 76px left inset clears the traffic
 * lights; on Windows/Linux (which use native window frames), no traffic-light
 * inset is added. When the navigation rail is hidden, `onShowRail` renders
 * the `Show navigation rail` toggle so the user is never stranded.
 */
export interface WindowTitleBarProps {
  safeInset?: boolean;
  onShowRail?: () => void;
  className?: string;
  children?: ReactNode;
}

export function WindowTitleBar({
  safeInset = false,
  onShowRail,
  className,
  children,
}: WindowTitleBarProps) {
  const mac = isMacOs();
  return (
    <div
      data-tauri-drag-region
      data-testid="window-title-bar"
      className={cn(
        "h-10 shrink-0 flex items-center gap-2 px-3 select-none",
        safeInset && mac && "pl-[76px]",
        className,
      )}
    >
      {onShowRail && <ShowRailButton onClick={onShowRail} />}
      {children}
    </div>
  );
}

export function ShowRailButton({ onClick }: { onClick: () => void }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={onClick}
          aria-label="Show navigation rail"
          className="shrink-0 text-muted-foreground hover:text-foreground"
        >
          <PanelLeft className="size-4" />
        </Button>
      </TooltipTrigger>
      <TooltipContent side="bottom">
        Show sidebar ({formatShortcut("\\")})
      </TooltipContent>
    </Tooltip>
  );
}
