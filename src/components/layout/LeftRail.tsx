import { useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowDownCircle,
  BookOpen,
  Briefcase,
  ChevronDown,
  ChevronRight,
  Home,
  Moon,
  PanelLeftClose,
  Plus,
  RefreshCw,
  Search,
  Settings,
  Sun,
  X,
} from "lucide-react";
import { ipc } from "../../lib/ipc";
import type { SessionState } from "../../lib/types";
import { getCourseAccent } from "../../lib/aurora";
import {
  compactInstitutionDomain,
  formatCourseDisplay,
} from "../../lib/course-display";
import { formatTermTooltip, groupCoursesByTerm } from "../../lib/term";
import {
  getExternalPlatformLabel,
  getExternalSyncProgressPercent,
} from "../../lib/use-external-sync";
import { formatShortcut, isMacOs } from "../../lib/platform";
import { cn } from "@/lib/utils";
import {
  resolveEffectiveTheme,
  useUiStore,
  type ActiveView,
} from "../../stores/ui-store";
import { getSidebarSyncBadge, useSyncStore } from "../../stores/sync-store";
import {
  isActionableUpdate,
  normalizeVersionString,
  useUpdateStore,
} from "../../stores/update-store";
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "../ui";
import { LockerBrandMark } from "../launch";

const ALL_INSTITUTIONS = "all";

const ROW_TRANSITION =
  "transition-[background-color,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]";

function sessionDotClass(state: SessionState | undefined): string {
  switch (state) {
    case "connected":
    case "demo":
      return "bg-[var(--status-success)]";
    case "expired":
      return "bg-[var(--status-warning)]";
    case "disconnected":
      return "bg-[var(--status-error)]";
    default:
      return "bg-muted-foreground/50";
  }
}

export interface LeftRailProps {
  /** `inline` renders as Zone 1; `drawer` renders inside the slide-over sheet. */
  variant?: "inline" | "drawer";
  className?: string;
  /** Override the hide action (the drawer closes itself instead of collapsing). */
  onHide?: () => void;
  /** Called after any navigation, used by the drawer to dismiss itself. */
  onNavigate?: () => void;
}

export function LeftRail({
  variant = "inline",
  className,
  onHide,
  onNavigate,
}: LeftRailProps) {
  const activeView = useUiStore((s) => s.activeView);
  const activeCourseId = useUiStore((s) => s.activeCourseId);
  const setActiveView = useUiStore((s) => s.setActiveView);
  const openCourse = useUiStore((s) => s.openCourse);
  const openCommandPalette = useUiStore((s) => s.openCommandPalette);
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const toggleLeftRail = useUiStore((s) => s.toggleLeftRail);
  const selectedInstitutionId = useUiStore((s) => s.selectedInstitutionId);
  const setSelectedInstitutionId = useUiStore(
    (s) => s.setSelectedInstitutionId,
  );
  const theme = useUiStore((s) => s.theme);
  const cycleTheme = useUiStore((s) => s.cycleTheme);
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const launchFlightPending = useUiStore((s) => s.launchFlightPending);

  const syncSnapshot = useSyncStore((s) => s.snapshot);
  const externalSnapshot = useSyncStore((s) => s.externalSnapshot);
  const dismissedWarnings = useSyncStore((s) => s.dismissedWarnings);
  const seenWarnings = useSyncStore((s) => s.seenWarnings);
  const externalWarningsSeenRunId = useSyncStore(
    (s) => s.externalWarningsSeenRunId,
  );
  const externalBannerDismissedRunId = useSyncStore(
    (s) => s.externalBannerDismissedRunId,
  );
  const updateStatus = useUpdateStore((s) => s.status);
  const updateRelease = useUpdateStore((s) => s.release);
  const updateBannerDismissed = useUpdateStore(
    (s) => s.bannerDismissedForSession,
  );
  const openUpdateModal = useUpdateStore((s) => s.openModal);
  const dismissUpdateBanner = useUpdateStore((s) => s.dismissBannerForSession);
  const queryClient = useQueryClient();
  const [collapsedTerms, setCollapsedTerms] = useState<Set<string>>(new Set());

  const { data: vaultSettings } = useQuery({
    queryKey: ["vault-settings"],
    queryFn: () => ipc.vaultGetSettings(),
  });

  const { data: courses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
  });

  const { data: accounts = [] } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
  });

  const institutionMeta = useMemo(() => {
    const names = new Map<string, string>();
    const states = new Map<string, SessionState>();
    for (const a of accounts) {
      names.set(a.id, a.displayName);
      states.set(a.id, a.sessionState);
    }
    for (const c of courses) {
      if (!names.has(c.institutionId)) {
        names.set(c.institutionId, c.institutionName ?? c.institutionId);
      }
    }
    return { names, states, hasMultiple: names.size > 1 };
  }, [accounts, courses]);

  // Fall back to "all" when the stored selection is gone (account removed)
  const effectiveInstitutionId =
    institutionMeta.hasMultiple &&
    selectedInstitutionId !== ALL_INSTITUTIONS &&
    institutionMeta.names.has(selectedInstitutionId)
      ? selectedInstitutionId
      : ALL_INSTITUTIONS;

  const visibleCourses = useMemo(
    () =>
      effectiveInstitutionId === ALL_INSTITUTIONS
        ? courses
        : courses.filter((c) => c.institutionId === effectiveInstitutionId),
    [courses, effectiveInstitutionId],
  );

  const terms = useMemo(
    () => groupCoursesByTerm(visibleCourses, termDisplayStyle),
    [visibleCourses, termDisplayStyle],
  );

  const effectiveTheme = resolveEffectiveTheme(theme);
  const nextThemeLabel = effectiveTheme === "dark" ? "Light" : "Dark";
  const isCanvasRunning = syncSnapshot.status === "running";
  const isExternalRunning = externalSnapshot.status === "running";
  const isSyncRunning = isCanvasRunning || isExternalRunning;
  const syncBadge = getSidebarSyncBadge({
    snapshot: syncSnapshot,
    externalSnapshot,
    dismissedWarnings,
    seenWarnings,
    externalWarningsSeenRunId,
    externalBannerDismissedRunId,
  });
  const syncBadgeCount = syncBadge?.count ?? null;

  const activityTitle = isExternalRunning
    ? isCanvasRunning
      ? `${getExternalPlatformLabel(externalSnapshot.platform, externalSnapshot.accountName)} + Canvas`
      : getExternalPlatformLabel(
          externalSnapshot.platform,
          externalSnapshot.accountName,
        )
    : "Canvas";

  const activityDetail = isExternalRunning
    ? externalSnapshot.activeItemLabel ||
      externalSnapshot.activeCourseName ||
      externalSnapshot.message ||
      "Syncing in background…"
    : syncSnapshot.activeCourseName ||
      syncSnapshot.message ||
      "Syncing courses…";

  const activityPct = isExternalRunning
    ? getExternalSyncProgressPercent(externalSnapshot)
    : syncSnapshot.coursesTotal > 0
      ? Math.min(
          100,
          Math.round(
            (syncSnapshot.coursesDone / syncSnapshot.coursesTotal) * 100,
          ),
        )
      : 12;

  const activityCounter = isExternalRunning
    ? externalSnapshot.itemsTotal > 0
      ? `${externalSnapshot.itemsDone}/${externalSnapshot.itemsTotal}`
      : externalSnapshot.coursesTotal > 0
        ? `${externalSnapshot.coursesDone}/${externalSnapshot.coursesTotal}`
        : `${activityPct}%`
    : syncSnapshot.coursesTotal > 0
      ? `${syncSnapshot.coursesDone}/${syncSnapshot.coursesTotal}`
      : `${activityPct}%`;

  function toggleTerm(term: string) {
    setCollapsedTerms((prev) => {
      const next = new Set(prev);
      if (next.has(term)) next.delete(term);
      else next.add(term);
      return next;
    });
  }

  function handleThemeToggle() {
    const next = cycleTheme();
    void ipc.vaultUpdateSettings({ theme: next }).then(() => {
      void queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
    });
  }

  function navigateTo(view: ActiveView) {
    setActiveView(view);
    onNavigate?.();
  }

  function handleOpenCourse(courseId: number) {
    openCourse(courseId, "overview");
    onNavigate?.();
  }

  const navItems: Array<{
    id: ActiveView;
    label: string;
    icon: typeof Home;
    badge?: number | null;
    spinning?: boolean;
  }> = [
    { id: "home", label: "Home", icon: Home },
    { id: "my_work", label: "My Work", icon: Briefcase },
    { id: "all_readings", label: "All Readings", icon: BookOpen },
    {
      id: "sync",
      label: "Sync Center",
      icon: RefreshCw,
      badge: syncBadgeCount,
      spinning: isSyncRunning,
    },
  ];

  const institutionOptions = Array.from(institutionMeta.names.entries());
  const hasActionableUpdate = isActionableUpdate(
    updateStatus,
    updateRelease,
    vaultSettings?.skippedUpdateVersion,
  );
  const updateVersionLabel = updateRelease
    ? (normalizeVersionString(updateRelease.version) ?? updateRelease.version)
    : null;
  const showUpdatePill =
    hasActionableUpdate && !updateBannerDismissed && updateVersionLabel != null;

  return (
    <aside
      aria-label="Primary navigation"
      data-variant={variant}
      className={cn(
        "shrink-0 h-full bg-sidebar text-sidebar-foreground flex flex-col select-none",
        variant === "inline" ? "border-r border-sidebar-border" : "w-full",
        className,
      )}
    >
      {/* Overlay safe zone: macOS traffic lights sit left, hide toggle sits right */}
      <div
        data-tauri-drag-region
        className={cn(
          "h-10 shrink-0 w-full flex items-center justify-end pr-2.5",
          isMacOs() ? "pl-[76px]" : "pl-2.5",
        )}
      >
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={onHide ?? toggleLeftRail}
              aria-label="Hide navigation rail"
              className="size-7 text-muted-foreground hover:text-foreground"
            >
              <PanelLeftClose className="size-4" />
            </Button>
          </TooltipTrigger>
          <TooltipContent side="right">
            Hide sidebar ({formatShortcut("\\")})
          </TooltipContent>
        </Tooltip>
      </div>

      {/* Brand + command bar trigger */}
      <div className="px-3 pb-3 space-y-3">
        <div className="flex items-center gap-2.5 px-1">
          <span
            data-launch-brand-target="sidebar"
            className={cn(
              "size-6.5 rounded-[6px] flex items-center justify-center shrink-0 shadow-2xs",
              launchFlightPending && "opacity-0",
            )}
          >
            <LockerBrandMark className="size-full" />
          </span>
          <span className="text-[14px] font-semibold tracking-tight text-foreground">
            Locker
          </span>
        </div>

        <button
          type="button"
          onClick={() => {
            openCommandPalette("all");
            onNavigate?.();
          }}
          className={cn(
            "w-full h-8.5 flex items-center justify-between gap-2 px-2.5 rounded-lg bg-[var(--surface-sunken)] border border-border/80 text-[13px] text-muted-foreground hover:text-foreground hover:border-[var(--border-strong)] cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/30",
            "transition-[background-color,border-color,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
          )}
        >
          <span className="inline-flex items-center gap-2 truncate">
            <Search className="size-3.5 shrink-0" aria-hidden="true" />
            <span>Search vault…</span>
          </span>
          <kbd className="inline-flex items-center rounded-md border border-border/80 bg-card px-1.5 py-px text-xs font-sans font-medium text-muted-foreground">
            {formatShortcut("K")}
          </kbd>
        </button>
      </div>

      {/* Primary workspace nav */}
      <nav className="px-2 space-y-0.5">
        {navItems.map((item) => {
          const Icon = item.icon;
          const active = activeView === item.id;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => navigateTo(item.id)}
              aria-current={active ? "page" : undefined}
              className={cn(
                "w-full h-8 flex items-center justify-between gap-2 px-2.5 rounded-md text-[13.5px] cursor-pointer",
                ROW_TRANSITION,
                active
                  ? "bg-sidebar-accent text-sidebar-accent-foreground font-medium"
                  : "text-muted-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-foreground font-normal",
              )}
            >
              <span className="inline-flex items-center gap-2.5 truncate">
                <Icon
                  className={cn(
                    "size-4 shrink-0",
                    active ? "text-primary" : "text-muted-foreground",
                    item.spinning && "animate-spin",
                  )}
                  aria-hidden="true"
                />
                <span className="truncate">{item.label}</span>
              </span>
              {item.badge != null && (
                <span
                  className={cn(
                    "min-w-5 px-1.5 py-0.5 rounded-full text-xs font-medium tabular-nums leading-none text-center",
                    syncBadge?.tone === "running"
                      ? "bg-primary text-primary-foreground motion-safe:animate-pulse"
                      : "bg-[var(--status-warning-bg)] text-[var(--status-warning)]",
                  )}
                >
                  {item.badge}
                </span>
              )}
            </button>
          );
        })}
      </nav>

      {/* Courses tree */}
      <div className="mt-4 flex-1 overflow-y-auto px-2 pb-3 border-t border-sidebar-border/60 pt-3">
        <div className="px-2.5 mb-1.5 flex items-center justify-between gap-2">
          <p className="text-xs font-semibold text-muted-foreground">Courses</p>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                onClick={() => {
                  openAddCoursesModal();
                  onNavigate?.();
                }}
                aria-label="Add Courses"
                className="size-6 text-muted-foreground hover:text-foreground"
              >
                <Plus className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">
              Add courses from Canvas
            </TooltipContent>
          </Tooltip>
        </div>

        {institutionMeta.hasMultiple && (
          <div className="px-1 mb-2">
            <Select
              value={effectiveInstitutionId}
              onValueChange={setSelectedInstitutionId}
            >
              <SelectTrigger
                aria-label="Filter sidebar by institution"
                className="w-full h-8 rounded-lg bg-[var(--surface-sunken)] border-border/80 shadow-none text-[13px]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ALL_INSTITUTIONS}>
                  All institutions
                </SelectItem>
                {institutionOptions.map(([id, name]) => (
                  <SelectItem key={id} value={id}>
                    <span className="inline-flex items-center gap-2 min-w-0">
                      <span
                        aria-hidden="true"
                        className={cn(
                          "size-1.5 rounded-full shrink-0",
                          sessionDotClass(institutionMeta.states.get(id)),
                        )}
                      />
                      <span className="truncate">{name}</span>
                    </span>
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        )}

        {terms.length === 0 && courses.length > 0 && (
          <p className="px-2.5 py-2 text-xs text-muted-foreground">
            No courses from this institution yet.
          </p>
        )}

        <div className="space-y-1.5">
          {terms.map((group) => {
            const termName = group.label;
            const list = group.courses;
            const rawTooltip = formatTermTooltip(group.label, group.rawNames);
            const open = !collapsedTerms.has(termName);
            return (
              <Collapsible
                key={termName}
                open={open}
                onOpenChange={() => toggleTerm(termName)}
              >
                <CollapsibleTrigger asChild>
                  <button
                    type="button"
                    title={rawTooltip}
                    className={cn(
                      "w-full h-7 flex items-center gap-1.5 px-2 rounded-md text-xs font-medium text-muted-foreground hover:text-foreground hover:bg-sidebar-accent/50 cursor-pointer",
                      ROW_TRANSITION,
                    )}
                  >
                    {open ? (
                      <ChevronDown className="size-3.5 shrink-0" />
                    ) : (
                      <ChevronRight className="size-3.5 shrink-0" />
                    )}
                    <span className="truncate">{termName}</span>
                    <span className="ml-auto text-xs tabular-nums text-muted-foreground/70">
                      {list.length}
                    </span>
                  </button>
                </CollapsibleTrigger>
                <CollapsibleContent>
                  <ul className="mt-0.5 space-y-0.5 list-none m-0 p-0">
                    {list.map((c) => {
                      const active =
                        activeView === "course" && activeCourseId === c.id;
                      const accent = getCourseAccent(c.accentHue);
                      const display = formatCourseDisplay(c);
                      const instLabel = institutionMeta.hasMultiple
                        ? (c.institutionName ??
                          institutionMeta.names.get(c.institutionId))
                        : undefined;
                      const compactInst = instLabel
                        ? compactInstitutionDomain(instLabel)
                        : undefined;
                      return (
                        <li key={c.id}>
                          <button
                            type="button"
                            onClick={() => handleOpenCourse(c.id)}
                            aria-current={active ? "page" : undefined}
                            title={
                              instLabel
                                ? `${display.fullTooltip} · ${instLabel}`
                                : display.fullTooltip
                            }
                            className={cn(
                              "w-full flex gap-2 pl-4 pr-2 rounded-md text-[13px] cursor-pointer text-left",
                              ROW_TRANSITION,
                              compactInst
                                ? "items-start py-1.5"
                                : "items-center h-7.5",
                              active
                                ? "bg-sidebar-accent text-sidebar-accent-foreground"
                                : "text-muted-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-foreground",
                            )}
                          >
                            <span
                              aria-hidden="true"
                              className={cn(
                                "size-2 rounded-full shrink-0",
                                compactInst && "mt-1.5",
                              )}
                              style={{ backgroundColor: accent.dotColor }}
                            />
                            <span className="min-w-0 flex-1 flex flex-col gap-0.5">
                              <span className="truncate">
                                <span
                                  className={cn(
                                    "font-medium",
                                    active
                                      ? "text-foreground"
                                      : "text-foreground/90",
                                  )}
                                >
                                  {display.shortCode}
                                </span>
                                <span className="text-muted-foreground ml-1.5">
                                  {display.cleanTitle}
                                </span>
                              </span>
                              {compactInst && (
                                <span
                                  data-testid="rail-institution-badge"
                                  className="self-start max-w-full truncate rounded-full bg-[var(--surface-sunken)] px-1.5 text-xs leading-5 font-sans text-muted-foreground"
                                >
                                  {compactInst}
                                </span>
                              )}
                            </span>
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                </CollapsibleContent>
              </Collapsible>
            );
          })}
        </div>
      </div>

      {/* Background Sync Activity Pill */}
      {isSyncRunning && (
        <div className="px-2 pb-2 pt-1">
          <button
            type="button"
            data-testid="rail-sync-activity-pill"
            onClick={() => navigateTo("sync")}
            aria-label={`Background sync activity: ${activityTitle}`}
            className="w-full rounded-lg border border-border/80 bg-card/90 px-2.5 py-2 text-left cursor-pointer transition-[background-color,border-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] hover:bg-card hover:border-[var(--border-strong)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/30 space-y-1.5"
          >
            <div className="flex items-center justify-between gap-2 min-w-0">
              <span className="inline-flex items-center gap-1.5 min-w-0 text-xs font-medium text-foreground">
                <RefreshCw
                  className="size-3 shrink-0 text-primary motion-safe:animate-spin"
                  aria-hidden="true"
                />
                <span className="truncate">{activityTitle}</span>
              </span>
              <span className="text-xs tabular-nums text-muted-foreground shrink-0">
                {activityCounter}
              </span>
            </div>
            <p className="text-xs text-muted-foreground truncate leading-snug">
              {activityDetail}
            </p>
            <div className="h-1 w-full rounded-full bg-[var(--surface-sunken)] overflow-hidden">
              <div
                className="h-full rounded-full bg-primary transition-[width] duration-[var(--duration-normal)] ease-[var(--ease-out-quart)] motion-safe:animate-pulse"
                style={{ width: `${Math.max(8, activityPct)}%` }}
              />
            </div>
          </button>
        </div>
      )}

      {/* Ambient Update Available Pill */}
      {showUpdatePill && (
        <div className="px-2 pb-2 pt-1">
          <div
            data-testid="rail-update-pill"
            className="w-full rounded-lg border border-border/80 bg-card/90 flex items-center gap-1 pr-1 transition-[background-color,border-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] hover:bg-card hover:border-[var(--border-strong)]"
          >
            <button
              type="button"
              onClick={() => {
                openUpdateModal();
                onNavigate?.();
              }}
              aria-label={`View available update v${updateVersionLabel}`}
              className="flex-1 min-w-0 flex items-center gap-2 px-2.5 py-2 text-left text-xs font-medium text-foreground cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/30 rounded-l-lg"
            >
              <ArrowDownCircle
                className="size-3.5 shrink-0 text-primary"
                aria-hidden="true"
              />
              <span className="truncate tabular-nums">
                Update · v{updateVersionLabel}
              </span>
            </button>
            <button
              type="button"
              onClick={dismissUpdateBanner}
              aria-label="Dismiss update indicator for this session"
              className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/30"
            >
              <X className="size-3" aria-hidden="true" />
            </button>
          </div>
        </div>
      )}

      {/* Settings + light/dark toggle */}
      <div className="p-2 border-t border-sidebar-border flex items-center gap-1">
        <button
          type="button"
          onClick={() => navigateTo("settings")}
          aria-current={activeView === "settings" ? "page" : undefined}
          className={cn(
            "flex-1 h-8 flex items-center gap-2.5 px-2.5 rounded-md text-[13.5px] cursor-pointer",
            ROW_TRANSITION,
            activeView === "settings"
              ? "bg-sidebar-accent text-sidebar-accent-foreground font-medium"
              : "text-muted-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-foreground",
          )}
        >
          <Settings className="size-4 shrink-0" aria-hidden="true" />
          <span className="truncate">Vault &amp; Auth</span>
          {hasActionableUpdate && (
            <>
              <span
                aria-hidden="true"
                data-testid="rail-settings-update-dot"
                className="ml-auto size-1.5 rounded-full bg-primary shrink-0"
              />
              <span className="sr-only"> (update available)</span>
            </>
          )}
        </button>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={handleThemeToggle}
              aria-label={`Switch to ${nextThemeLabel} mode`}
              className="size-8 shrink-0 text-muted-foreground hover:text-foreground"
            >
              {effectiveTheme === "dark" ? (
                <Sun className="size-4" />
              ) : (
                <Moon className="size-4" />
              )}
            </Button>
          </TooltipTrigger>
          <TooltipContent side="top">
            Switch to {nextThemeLabel} mode
          </TooltipContent>
        </Tooltip>
      </div>
    </aside>
  );
}
