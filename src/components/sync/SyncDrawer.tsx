import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Bookmark,
  Building2,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  FileCheck2,
  FileDown,
  Globe,
  Info,
  Link2,
  Maximize2,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Settings2,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type {
  AutoSyncCadence,
  ConnectorPlatform,
  CourseSummary,
  CourseSyncPolicy,
  ExternalAccount,
  ExternalCourseLink,
  ExternalSyncRunSnapshot,
  RemoteCourseSummary,
  SyncCourseProgress,
  SyncScope,
  SyncWarningEvent,
} from "../../lib/types";
import { cn } from "@/lib/utils";
import { formatRelativeTime } from "../../lib/aurora";
import { formatCourseDisplay } from "../../lib/course-display";
import {
  formatAutoSyncCadence,
  formatSyncStage,
  formatSyncStatus,
  formatUpcomingRelativeTime,
} from "../../lib/format";
import {
  getExternalPlatformLabel,
  getExternalSyncProgressPercent,
  isExternalAccountActive,
  useExternalAccounts,
  useExternalLinksForAccounts,
  useExternalSyncActions,
} from "../../lib/use-external-sync";
import { getVisibleSyncWarnings, useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
import {
  AnchoredMenu,
  Badge,
  Button,
  Card,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Progress,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  type BadgeVariant,
} from "../ui";
import { DiscoveredCoursesStrip } from "./DiscoveredCoursesStrip";

const PLACEHOLDER_CODE_RE = /^COURSE-(\d+)$/i;
const PLACEHOLDER_NAME_RE = /^Course\s+#?(\d+)$/i;

const INFORMATIONAL_SYNC_NOTE_PATTERNS: readonly RegExp[] = [
  // Canvas Pages tab disabled/restricted fallback (still fetches front page & Module-linked pages)
  /\bPages\s+(?:disabled(?:\s+or\s+not\s+enabled)?|index\s+restricted)\b/i,
  // Canvas Files tab disabled/restricted/unavailable fallback (harvests from Modules/Pages/Assignments)
  /\bFiles\s+tab\s+(?:restricted|unavailable|disabled)\b/i,
  // Other Canvas course navigation tabs disabled or restricted by instructor
  /\b(?:Modules|Assignments)\s+(?:tab\s+restricted|not\s+enabled\s+for\s+this\s+course)\b/i,
  /\b(?:Announcements|Discussions)\s+(?:tab\s+)?(?:unavailable|restricted)\s+for\s+this\s+course\b/i,
  // Offline Demo Vault course skip during mixed real+demo sync
  /\bDemo\s+Vault\s+course\s+is\s+offline\b/i,
];

/**
 * Classifies whether a sync warning message is an expected informational
 * fallback or skip note (e.g. disabled/restricted Canvas course tabs where
 * Locker automatically harvests from Modules/Pages, or an offline Demo Vault
 * skip) rather than an actionable download, auth, or sync failure.
 */
export function isInformationalSyncNote(message: string): boolean {
  const trimmed = message.trim();
  if (!trimmed) return false;
  return INFORMATIONAL_SYNC_NOTE_PATTERNS.some((pattern) =>
    pattern.test(trimmed),
  );
}

export interface PartitionedSyncWarnings {
  issues: SyncWarningEvent[];
  notes: SyncWarningEvent[];
}

export function partitionSyncWarnings(
  warnings: readonly SyncWarningEvent[],
): PartitionedSyncWarnings {
  const issues: SyncWarningEvent[] = [];
  const notes: SyncWarningEvent[] = [];
  for (const warning of warnings) {
    if (isInformationalSyncNote(warning.message)) {
      notes.push(warning);
    } else {
      issues.push(warning);
    }
  }
  return { issues, notes };
}

function isPlaceholderCode(code: string | null | undefined): boolean {
  const trimmed = code?.trim() ?? "";
  return (
    !trimmed ||
    PLACEHOLDER_CODE_RE.test(trimmed) ||
    PLACEHOLDER_NAME_RE.test(trimmed)
  );
}

function isPlaceholderName(name: string | null | undefined): boolean {
  const trimmed = name?.trim() ?? "";
  return (
    !trimmed ||
    PLACEHOLDER_NAME_RE.test(trimmed) ||
    PLACEHOLDER_CODE_RE.test(trimmed)
  );
}

function syncBadgeVariant(status: string): BadgeVariant {
  switch (status) {
    case "running":
    case "syncing":
      return "info";
    case "completed":
    case "synced":
      return "success";
    case "paused_auth":
    case "partial":
    case "paused":
      return "warning";
    case "failed":
    case "error":
      return "destructive";
    default:
      return "secondary";
  }
}

function syncRunHeading(status: string): string {
  switch (status) {
    case "running":
      return "Syncing archive";
    case "paused":
      return "Sync paused";
    case "paused_auth":
      return "Sign-in needed";
    case "completed":
      return "Archive up to date";
    case "partial":
      return "Synced with notes";
    case "cancelled":
      return "Sync cancelled";
    case "failed":
    case "error":
      return "Sync interrupted";
    default:
      return "Ready to sync";
  }
}

function plural(count: number, singular: string, pluralLabel = `${singular}s`) {
  return `${count} ${count === 1 ? singular : pluralLabel}`;
}

interface ResolvedCourseDisplay {
  title: string;
  code: string | null;
  fullTitle: string;
}

function resolveCourseDisplay(
  row: SyncCourseProgress,
  localLookup: Map<number, CourseSummary>,
  remoteLookup: Map<number, RemoteCourseSummary>,
): ResolvedCourseDisplay {
  const codeMatch = PLACEHOLDER_CODE_RE.exec(row.courseCode.trim());
  const extractedCanvasId = codeMatch ? Number(codeMatch[1]) : null;

  const local =
    localLookup.get(row.courseId) ??
    (extractedCanvasId != null
      ? localLookup.get(extractedCanvasId)
      : undefined);
  const remote =
    remoteLookup.get(row.courseId) ??
    (extractedCanvasId != null
      ? remoteLookup.get(extractedCanvasId)
      : undefined);

  const resolvedName = !isPlaceholderName(row.courseName)
    ? row.courseName.trim()
    : local?.name?.trim() || remote?.name?.trim() || null;

  const resolvedCode = !isPlaceholderCode(row.courseCode)
    ? row.courseCode.trim()
    : local?.courseCode?.trim() || remote?.courseCode?.trim() || null;

  if (resolvedName) {
    const codeAlreadyInName =
      resolvedCode != null &&
      resolvedName.toLowerCase().includes(resolvedCode.toLowerCase());
    const secondaryCode = codeAlreadyInName ? null : resolvedCode;
    return {
      title: resolvedName,
      code: secondaryCode,
      fullTitle: secondaryCode
        ? `${secondaryCode} · ${resolvedName}`
        : resolvedName,
    };
  }

  if (resolvedCode) {
    return {
      title: resolvedCode,
      code: null,
      fullTitle: resolvedCode,
    };
  }

  const fallbackId = extractedCanvasId ?? row.courseId;
  const fallback = `Course #${fallbackId}`;
  return {
    title: fallback,
    code: null,
    fullTitle: fallback,
  };
}

function formatCourseCounts(c: SyncCourseProgress): string | null {
  const parts: string[] = [];
  if (c.filesDownloaded > 0) parts.push(plural(c.filesDownloaded, "file"));
  if (c.articlesArchived > 0) parts.push(plural(c.articlesArchived, "article"));
  if (c.bookmarksSaved > 0) parts.push(plural(c.bookmarksSaved, "bookmark"));
  return parts.length > 0 ? parts.join(" · ") : null;
}

function ExternalPlatformIcon({
  platform,
  className = "size-4",
}: {
  platform: ConnectorPlatform | string | null | undefined;
  className?: string;
}) {
  switch (platform) {
    case "gradescope":
      return <FileCheck2 className={className} aria-hidden="true" />;
    default:
      return <Globe className={className} aria-hidden="true" />;
  }
}

function externalAccountDotClass(account: ExternalAccount): string {
  if (account.sessionExpired) return "bg-[var(--status-warning)]";
  if (account.isDisconnected) return "bg-muted-foreground/50";
  return "bg-[var(--status-success)]";
}

function latestLinkSyncTimestamp(
  links: ExternalCourseLink[] | undefined,
): string | null {
  if (!links || links.length === 0) return null;
  let latest: string | null = null;
  for (const link of links) {
    if (!link.lastSyncedAt) continue;
    if (!latest || link.lastSyncedAt > latest) {
      latest = link.lastSyncedAt;
    }
  }
  return latest;
}

function externalRunHeading(snapshot: ExternalSyncRunSnapshot): string {
  const label = getExternalPlatformLabel(
    snapshot.platform,
    snapshot.accountName,
  );
  switch (snapshot.status) {
    case "running":
      return `Syncing ${label}`;
    case "completed":
      return `${label} up to date`;
    case "partial":
      return `${label} synced with notes`;
    case "paused_auth":
      return `${label} sign-in needed`;
    case "cancelled":
      return "External sync cancelled";
    case "failed":
      return "External sync interrupted";
    default:
      return "External platforms ready";
  }
}

export function SyncCenterContent() {
  const snapshot = useSyncStore((s) => s.snapshot);
  const autoStatus = useSyncStore((s) => s.autoStatus);
  const dismissedWarnings = useSyncStore((s) => s.dismissedWarnings);
  const externalBannerDismissedRunId = useSyncStore(
    (s) => s.externalBannerDismissedRunId,
  );
  const refreshStatus = useSyncStore((s) => s.refreshStatus);
  const refreshAutoStatus = useSyncStore((s) => s.refreshAutoStatus);
  const dismissWarnings = useSyncStore((s) => s.dismissWarnings);
  const markWarningsSeen = useSyncStore((s) => s.markWarningsSeen);
  const markExternalWarningsSeen = useSyncStore(
    (s) => s.markExternalWarningsSeen,
  );
  const dismissExternalBanner = useSyncStore((s) => s.dismissExternalBanner);
  const showToast = useUiStore((s) => s.showToast);
  const openSettings = useUiStore((s) => s.openSettings);
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const openExternalMappingModal = useUiStore(
    (s) => s.openExternalMappingModal,
  );
  const setSyncDrawerOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const queryClient = useQueryClient();

  const {
    externalSnapshot,
    isExternalRunning,
    starting: startingExternalSync,
    cancelling: cancellingExternalSync,
    startExternalSync,
    cancelExternalSync,
  } = useExternalSyncActions();

  const { data: externalAccounts = [] } = useExternalAccounts();
  const { activeAccounts: activeExternalAccounts, linksByAccount } =
    useExternalLinksForAccounts(externalAccounts);

  const [expandedCourses, setExpandedCourses] = useState<Set<number>>(
    new Set(),
  );
  const [warningsOpen, setWarningsOpen] = useState(true);
  const [infoNotesOpen, setInfoNotesOpen] = useState(false);
  const [starting, setStarting] = useState(false);
  const [syncMenuOpen, setSyncMenuOpen] = useState(false);
  const [checkingDiscovery, setCheckingDiscovery] = useState(false);
  const [scopeSectionOpen, setScopeSectionOpen] = useState(false);
  const [updatingCadence, setUpdatingCadence] = useState(false);
  const [updatingPolicyId, setUpdatingPolicyId] = useState<number | null>(null);
  const syncMenuAnchorRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!autoStatus) {
      void refreshAutoStatus();
    }
  }, [autoStatus, refreshAutoStatus]);

  const visibleWarnings = useMemo(
    () => getVisibleSyncWarnings({ snapshot, dismissedWarnings }),
    [snapshot, dismissedWarnings],
  );

  const { issues: actionableWarnings, notes: informationalNotes } = useMemo(
    () => partitionSyncWarnings(visibleWarnings),
    [visibleWarnings],
  );

  const hasActionableWarnings = actionableWarnings.length > 0;
  const hasInformationalNotes = informationalNotes.length > 0;
  const warningsCardHeading = hasActionableWarnings
    ? hasInformationalNotes
      ? `Sync warnings (${actionableWarnings.length}) · ${plural(informationalNotes.length, "note")}`
      : `Sync notes and warnings (${actionableWarnings.length})`
    : `Course tab fallbacks & notes (${informationalNotes.length})`;

  useEffect(() => {
    setInfoNotesOpen(false);
  }, [snapshot.runId]);

  // Viewing Sync Center or Sync Drawer after a partial/failed run acknowledges
  // its warnings so the left-rail notification badge clears immediately.
  useEffect(() => {
    if (
      (snapshot.status === "partial" || snapshot.status === "failed") &&
      snapshot.warnings.length > 0
    ) {
      markWarningsSeen();
    }
  }, [
    snapshot.runId,
    snapshot.status,
    snapshot.warnings.length,
    markWarningsSeen,
  ]);

  useEffect(() => {
    if (
      externalSnapshot.status === "partial" ||
      externalSnapshot.status === "failed"
    ) {
      markExternalWarningsSeen();
    }
  }, [
    externalSnapshot.runId,
    externalSnapshot.status,
    markExternalWarningsSeen,
  ]);

  const { data: courses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
  });

  const { data: accounts = [] } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
  });

  const courseMetadataLookups = useMemo(() => {
    const localLookup = new Map<number, CourseSummary>();
    for (const c of courses) {
      localLookup.set(c.id, c);
      if (c.canvasCourseId != null && !localLookup.has(c.canvasCourseId)) {
        localLookup.set(c.canvasCourseId, c);
      }
    }

    const remoteLookup = new Map<number, RemoteCourseSummary>();
    const cachedRemoteQueries = queryClient.getQueriesData<
      RemoteCourseSummary[]
    >({
      queryKey: ["remote-courses"],
    });
    for (const [, remoteList] of cachedRemoteQueries) {
      if (!Array.isArray(remoteList)) continue;
      for (const rc of remoteList) {
        if (rc.localCourseId != null && !remoteLookup.has(rc.localCourseId)) {
          remoteLookup.set(rc.localCourseId, rc);
        }
        if (!remoteLookup.has(rc.id)) {
          remoteLookup.set(rc.id, rc);
        }
      }
    }
    return { localLookup, remoteLookup };
  }, [courses, queryClient]);

  const institutionLookup = useMemo(() => {
    const byAccountId = new Map<string, string>();
    const byCourseId = new Map<number, string>();
    for (const a of accounts) {
      byAccountId.set(a.id, a.displayName);
    }
    for (const c of courses) {
      const name = c.institutionName ?? byAccountId.get(c.institutionId);
      if (name) {
        if (!byAccountId.has(c.institutionId)) {
          byAccountId.set(c.institutionId, name);
        }
        byCourseId.set(c.id, name);
      } else if (!byAccountId.has(c.institutionId)) {
        byAccountId.set(c.institutionId, c.institutionId);
      }
    }
    for (const sc of snapshot.courses) {
      if (sc.institutionId && !byAccountId.has(sc.institutionId)) {
        byAccountId.set(
          sc.institutionId,
          sc.institutionName ?? sc.institutionId,
        );
      }
    }
    return {
      byAccountId,
      byCourseId,
      hasMultiple: byAccountId.size > 1,
    };
  }, [accounts, courses, snapshot.courses]);

  const queueSummary = useMemo(() => {
    let synced = 0;
    let active = 0;
    let pending = 0;
    let partial = 0;
    let failed = 0;
    for (const c of snapshot.courses) {
      if (c.syncStatus === "synced") synced += 1;
      else if (c.syncStatus === "syncing") active += 1;
      else if (c.syncStatus === "pending") pending += 1;
      else if (c.syncStatus === "partial") partial += 1;
      else failed += 1;
    }
    const parts: string[] = [];
    if (synced > 0) parts.push(`${synced} synced`);
    if (active > 0) parts.push(`${active} syncing`);
    if (pending > 0) parts.push(`${pending} pending`);
    if (partial > 0) parts.push(`${partial} partial`);
    if (failed > 0) parts.push(`${failed} failed`);
    return parts.join(" · ");
  }, [snapshot.courses]);

  const isRunning = snapshot.status === "running";
  const isPaused =
    snapshot.status === "paused" || snapshot.status === "paused_auth";
  const showProgress =
    snapshot.coursesTotal > 0 ||
    isRunning ||
    isPaused ||
    snapshot.status === "completed";

  const pct =
    snapshot.coursesTotal > 0
      ? Math.min(
          100,
          Math.round((snapshot.coursesDone / snapshot.coursesTotal) * 100),
        )
      : isRunning
        ? 12
        : snapshot.status === "completed"
          ? 100
          : 0;

  const activeStageLabel = formatSyncStage(snapshot.stage);

  function toggleRow(courseId: number) {
    setExpandedCourses((prev) => {
      const next = new Set(prev);
      if (next.has(courseId)) next.delete(courseId);
      else next.add(courseId);
      return next;
    });
  }

  const activeEligibleCourses = useMemo(
    () => courses.filter((c) => c.autoSyncEligible !== false),
    [courses],
  );
  const archivedCoursesCount = Math.max(
    0,
    courses.length - activeEligibleCourses.length,
  );
  const hasScopedSplit =
    activeEligibleCourses.length > 0 && archivedCoursesCount > 0;
  const defaultSyncScope: SyncScope = hasScopedSplit ? "active" : "all";

  async function handleStartSmartSync(scope: SyncScope, forceFull = false) {
    setSyncMenuOpen(false);
    setStarting(true);
    try {
      await ipc.syncStartSmart(scope, forceFull);
      await Promise.all([
        refreshStatus(),
        refreshAutoStatus(),
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
        queryClient.invalidateQueries({ queryKey: ["courses"] }),
      ]);
      const scopeLabel =
        scope === "active"
          ? `${plural(activeEligibleCourses.length, "active course")}`
          : `${plural(courses.length, "course")}`;
      showToast(
        forceFull
          ? `Fresh sync started for ${scopeLabel}.`
          : `Sync started for ${scopeLabel}.`,
        "info",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setStarting(false);
    }
  }

  async function handleCheckNewCourses() {
    setSyncMenuOpen(false);
    setCheckingDiscovery(true);
    try {
      const next = await ipc.syncCheckNewCourses();
      await refreshAutoStatus();
      if (next.discoveredCourses.length > 0) {
        showToast(
          `Found ${plural(next.discoveredCourses.length, "new active course")}.`,
          "info",
        );
      } else {
        showToast("No new active courses found on Canvas.", "info");
      }
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setCheckingDiscovery(false);
    }
  }

  async function handleQuickCadenceChange(nextCadence: AutoSyncCadence) {
    setUpdatingCadence(true);
    try {
      const enabled = nextCadence !== "off";
      await ipc.vaultUpdateSettings({
        autoSyncEnabled: enabled,
        autoSyncCadence: nextCadence,
      });
      await Promise.all([
        refreshAutoStatus(),
        queryClient.invalidateQueries({ queryKey: ["vault-settings"] }),
      ]);
      showToast(
        enabled
          ? `Auto-sync set to ${formatAutoSyncCadence(nextCadence, true).toLowerCase()}.`
          : "Background auto-sync turned off.",
        "info",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setUpdatingCadence(false);
    }
  }

  async function handleCoursePolicyChange(
    courseId: number,
    policy: CourseSyncPolicy,
  ) {
    setUpdatingPolicyId(courseId);
    try {
      await ipc.courseSetSyncPolicy(courseId, policy);
      await Promise.all([
        refreshAutoStatus(),
        queryClient.invalidateQueries({ queryKey: ["courses"] }),
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
        queryClient.invalidateQueries({
          queryKey: ["course-overview", courseId],
        }),
      ]);
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setUpdatingPolicyId(null);
    }
  }

  const metrics = [
    {
      label: "Courses",
      value: `${snapshot.coursesDone} / ${snapshot.coursesTotal}`,
      icon: CheckCircle2,
      iconClass: "text-[var(--status-success)]",
    },
    {
      label: "Files & PDFs",
      value: String(snapshot.filesDownloaded),
      icon: FileDown,
      iconClass: "text-foreground/75",
    },
    {
      label: "Articles",
      value: String(snapshot.articlesArchived),
      icon: Globe,
      iconClass: "text-[var(--status-info)]",
    },
    {
      label: "Bookmarks",
      value: String(snapshot.bookmarksSaved),
      icon: Bookmark,
      iconClass: "text-[var(--status-warning)]",
    },
  ];

  const hasRunTelemetry =
    snapshot.status !== "idle" ||
    snapshot.coursesTotal > 0 ||
    snapshot.filesDownloaded > 0 ||
    snapshot.articlesArchived > 0 ||
    snapshot.bookmarksSaved > 0;

  const progressIndicatorClass = cn(
    (snapshot.status === "completed" ||
      (snapshot.status === "idle" && pct === 100)) &&
      "bg-[var(--status-success)]",
    (isPaused || snapshot.status === "partial") && "bg-[var(--status-warning)]",
    (snapshot.status === "failed" || snapshot.status === "cancelled") &&
      "bg-muted-foreground",
    isRunning && "motion-safe:animate-pulse",
  );

  return (
    <div className="@container space-y-5">
      {/* Unified Sync Status & Telemetry Card */}
      <Card className="overflow-hidden">
        <div className="p-4 space-y-4">
          {/* Header & Controls */}
          <div className="flex flex-col @[540px]:flex-row @[540px]:items-start @[540px]:justify-between gap-3">
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex items-center gap-2 min-w-0">
                {isRunning ? (
                  <RefreshCw
                    className="size-4 shrink-0 text-primary animate-spin"
                    aria-hidden="true"
                  />
                ) : isPaused ? (
                  <AlertTriangle
                    className="size-4 shrink-0 text-[var(--status-warning)]"
                    aria-hidden="true"
                  />
                ) : snapshot.status === "completed" ? (
                  <CheckCircle2
                    className="size-4 shrink-0 text-[var(--status-success)]"
                    aria-hidden="true"
                  />
                ) : snapshot.status === "failed" ? (
                  <AlertTriangle
                    className="size-4 shrink-0 text-[var(--status-error)]"
                    aria-hidden="true"
                  />
                ) : (
                  <RefreshCw
                    className="size-4 shrink-0 text-muted-foreground"
                    aria-hidden="true"
                  />
                )}
                <h3 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground truncate">
                  {syncRunHeading(snapshot.status)}
                </h3>
                {activeStageLabel && (isRunning || isPaused) && (
                  <span className="text-xs text-muted-foreground shrink-0">
                    · {activeStageLabel}
                  </span>
                )}
              </div>

              {!isRunning && !isPaused && (
                <p className="text-[13px] text-muted-foreground leading-snug">
                  {snapshot.message ||
                    (courses.length > 0
                      ? `${plural(courses.length, "course")} ready for incremental read-only sync.`
                      : "Connect a Canvas account or add courses to start archiving.")}
                </p>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-1.5 shrink-0">
              {isRunning && (
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => void ipc.syncPause().then(refreshStatus)}
                >
                  <Pause className="size-3.5" />
                  Pause
                </Button>
              )}
              {isPaused && (
                <Button
                  size="sm"
                  variant="default"
                  onClick={() => void ipc.syncResume().then(refreshStatus)}
                >
                  <Play className="size-3.5" />
                  Resume
                </Button>
              )}
              {(isRunning || isPaused) && (
                <Button
                  size="sm"
                  variant="ghost"
                  className="text-muted-foreground hover:text-[var(--status-error)] hover:bg-[var(--status-error-bg)]"
                  onClick={() => void ipc.syncCancel().then(refreshStatus)}
                >
                  <Square className="size-3" />
                  Cancel
                </Button>
              )}
              {!isRunning && !isPaused && (
                <>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => {
                      setSyncDrawerOpen(false);
                      openAddCoursesModal();
                    }}
                  >
                    <Plus className="size-3.5" />
                    Add Courses
                  </Button>
                  <div
                    ref={syncMenuAnchorRef}
                    className="inline-flex items-stretch"
                  >
                    <Button
                      size="sm"
                      variant="default"
                      data-testid="sync-primary-btn"
                      disabled={starting || courses.length === 0}
                      className="rounded-r-none"
                      onClick={() =>
                        void handleStartSmartSync(defaultSyncScope, false)
                      }
                    >
                      <RefreshCw
                        className={cn(
                          "size-3.5",
                          (starting || checkingDiscovery) && "animate-spin",
                        )}
                      />
                      {hasScopedSplit
                        ? `Sync Active (${activeEligibleCourses.length})`
                        : "Sync All Courses"}
                    </Button>
                    <Button
                      size="sm"
                      variant="default"
                      data-testid="sync-options-trigger"
                      aria-label="More sync options"
                      aria-haspopup="menu"
                      aria-expanded={syncMenuOpen}
                      disabled={starting || checkingDiscovery}
                      className="rounded-l-none border-l border-primary-foreground/20 px-2"
                      onClick={() => setSyncMenuOpen((v) => !v)}
                    >
                      <ChevronDown className="size-3.5" aria-hidden="true" />
                    </Button>

                    <AnchoredMenu
                      open={syncMenuOpen}
                      onClose={() => setSyncMenuOpen(false)}
                      anchorRef={syncMenuAnchorRef}
                      ariaLabel="Sync options"
                      width={264}
                    >
                      <div className="px-2.5 py-1 text-[11px] font-medium text-muted-foreground">
                        Incremental sync
                      </div>
                      <button
                        type="button"
                        role="menuitem"
                        disabled={activeEligibleCourses.length === 0}
                        onClick={() =>
                          void handleStartSmartSync("active", false)
                        }
                        className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-center justify-between gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-colors duration-[var(--duration-fast)]"
                      >
                        <span className="inline-flex items-center gap-2 min-w-0">
                          <RefreshCw
                            className="size-3.5 shrink-0 text-muted-foreground"
                            aria-hidden="true"
                          />
                          <span className="truncate">Sync active courses</span>
                        </span>
                        <span className="text-xs tabular-nums text-muted-foreground shrink-0">
                          {activeEligibleCourses.length}
                        </span>
                      </button>
                      <button
                        type="button"
                        role="menuitem"
                        disabled={courses.length === 0}
                        onClick={() => void handleStartSmartSync("all", false)}
                        className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-center justify-between gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-colors duration-[var(--duration-fast)]"
                      >
                        <span className="inline-flex items-center gap-2 min-w-0">
                          <RefreshCw
                            className="size-3.5 shrink-0 text-muted-foreground"
                            aria-hidden="true"
                          />
                          <span className="truncate">Sync all courses</span>
                        </span>
                        <span className="text-xs tabular-nums text-muted-foreground shrink-0">
                          {courses.length}
                        </span>
                      </button>

                      <div className="my-1.5 border-t border-border/70" />
                      <div className="px-2.5 py-1 text-[11px] font-medium text-muted-foreground">
                        Fresh sync (hard reload)
                      </div>
                      <button
                        type="button"
                        role="menuitem"
                        disabled={activeEligibleCourses.length === 0}
                        onClick={() =>
                          void handleStartSmartSync("active", true)
                        }
                        className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-start gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-colors duration-[var(--duration-fast)]"
                      >
                        <RotateCcw
                          className="size-3.5 shrink-0 mt-0.5 text-muted-foreground"
                          aria-hidden="true"
                        />
                        <span className="min-w-0">
                          <span className="block leading-snug">
                            Fresh sync active
                          </span>
                          <span className="block text-xs text-muted-foreground leading-snug">
                            Clears cache and re-fetches active courses
                          </span>
                        </span>
                      </button>
                      <button
                        type="button"
                        role="menuitem"
                        disabled={courses.length === 0}
                        onClick={() => void handleStartSmartSync("all", true)}
                        className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-start gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-colors duration-[var(--duration-fast)]"
                      >
                        <RotateCcw
                          className="size-3.5 shrink-0 mt-0.5 text-muted-foreground"
                          aria-hidden="true"
                        />
                        <span className="min-w-0">
                          <span className="block leading-snug">
                            Fresh sync all
                          </span>
                          <span className="block text-xs text-muted-foreground leading-snug">
                            Re-downloads and re-indexes every course
                          </span>
                        </span>
                      </button>

                      <div className="my-1.5 border-t border-border/70" />
                      <button
                        type="button"
                        role="menuitem"
                        disabled={checkingDiscovery}
                        onClick={() => void handleCheckNewCourses()}
                        className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-center gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-colors duration-[var(--duration-fast)]"
                      >
                        <Sparkles
                          className="size-3.5 shrink-0 text-primary"
                          aria-hidden="true"
                        />
                        <span>
                          {checkingDiscovery
                            ? "Checking Canvas…"
                            : "Check for new courses"}
                        </span>
                      </button>
                    </AnchoredMenu>
                  </div>
                </>
              )}
            </div>
          </div>

          {/* Active Course Activity Strip */}
          {(isRunning || isPaused) &&
            (snapshot.activeCourseName || snapshot.message) && (
              <div className="rounded-lg bg-[var(--surface-sunken)] px-3 py-2.5 space-y-0.5 border border-border/60">
                {snapshot.activeCourseName && (
                  <p
                    className="text-[13.5px] font-medium text-foreground leading-snug truncate"
                    title={snapshot.activeCourseName}
                  >
                    {snapshot.activeCourseName}
                  </p>
                )}
                <p className="text-xs text-muted-foreground leading-relaxed line-clamp-2">
                  {snapshot.message ?? "Syncing course materials…"}
                </p>
              </div>
            )}

          {/* Determinate Progress Bar */}
          {showProgress && (
            <div className="space-y-1.5">
              <Progress
                value={Math.max(pct, isRunning ? 6 : 0)}
                indicatorClassName={progressIndicatorClass}
              />
              <div className="flex items-center justify-between gap-2 text-xs tabular-nums">
                <span className="text-muted-foreground">
                  {snapshot.coursesDone} of {snapshot.coursesTotal}{" "}
                  {snapshot.coursesTotal === 1 ? "course" : "courses"}
                </span>
                <span className="font-medium text-foreground">{pct}%</span>
              </div>
            </div>
          )}
        </div>

        {/* Hairline-Divided Metric Strip (2x2 in drawer, 4-col in full view) */}
        {hasRunTelemetry && (
          <div
            data-testid="sync-metrics-grid"
            className="border-t border-border bg-border grid grid-cols-2 @[500px]:grid-cols-4 gap-px"
          >
            {metrics.map((metric) => {
              const Icon = metric.icon;
              return (
                <div
                  key={metric.label}
                  className="bg-[var(--surface-sunken)] px-3.5 py-2.5 flex flex-col gap-1 min-w-0"
                >
                  <span className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground min-w-0">
                    <Icon
                      className={cn("size-3.5 shrink-0", metric.iconClass)}
                      aria-hidden="true"
                    />
                    <span className="truncate">{metric.label}</span>
                  </span>
                  <span className="text-[15px] font-semibold leading-snug tracking-[-0.015em] tabular-nums text-foreground">
                    {metric.value}
                  </span>
                </div>
              );
            })}
          </div>
        )}
        {/* Compact Hairline Auto-Sync Schedule Row */}
        {autoStatus && (
          <div
            data-testid="sync-auto-schedule-row"
            className="border-t border-border/70 bg-[var(--surface-sunken)]/60 px-4 py-2.5 flex flex-wrap items-center justify-between gap-2.5"
          >
            <div className="min-w-0 flex-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-muted-foreground tabular-nums">
              <span className="inline-flex items-center gap-1.5 font-medium text-foreground">
                <Clock
                  className="size-3.5 text-muted-foreground"
                  aria-hidden="true"
                />
                Auto-sync
              </span>
              <span aria-hidden="true">·</span>
              <span>
                {activeEligibleCourses.length} active
                {archivedCoursesCount > 0
                  ? ` · ${archivedCoursesCount} archived`
                  : ""}
              </span>
              {autoStatus.enabled &&
                autoStatus.cadence !== "off" &&
                autoStatus.nextAutoSyncAt && (
                  <>
                    <span aria-hidden="true">·</span>
                    <span>
                      Next check{" "}
                      {formatUpcomingRelativeTime(autoStatus.nextAutoSyncAt) ??
                        "scheduled"}
                    </span>
                  </>
                )}
              {autoStatus.enabled && autoStatus.cadence === "on_launch" && (
                <>
                  <span aria-hidden="true">·</span>
                  <span>On app launch</span>
                </>
              )}
            </div>

            <div className="shrink-0">
              <Select
                value={autoStatus.enabled ? autoStatus.cadence : "off"}
                disabled={updatingCadence}
                onValueChange={(v) =>
                  void handleQuickCadenceChange(v as AutoSyncCadence)
                }
              >
                <SelectTrigger
                  aria-label="Auto-sync schedule"
                  className="h-7 min-w-[122px] text-xs bg-card"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="off">Off</SelectItem>
                  <SelectItem value="on_launch">On launch</SelectItem>
                  <SelectItem value="every_6_hours">Every 6 hours</SelectItem>
                  <SelectItem value="every_12_hours">Every 12 hours</SelectItem>
                  <SelectItem value="daily">Daily</SelectItem>
                </SelectContent>
              </Select>
            </div>
          </div>
        )}
      </Card>

      {/* Newly Discovered Active Courses */}
      {autoStatus && autoStatus.discoveredCourses.length > 0 && (
        <DiscoveredCoursesStrip
          discoveredCourses={autoStatus.discoveredCourses}
          compact
          onBeforeOpenModal={() => setSyncDrawerOpen(false)}
        />
      )}

      {/* Live External Sync Status Banner */}
      {(() => {
        const extRunKey = externalSnapshot.runId ?? "__ext_idle__";
        const showExternalBanner =
          externalSnapshot.status === "running" ||
          (externalSnapshot.status !== "idle" &&
            externalBannerDismissedRunId !== extRunKey);
        if (!showExternalBanner) return null;

        const extPct = getExternalSyncProgressPercent(externalSnapshot);
        const extProgressLabel =
          externalSnapshot.itemsTotal > 0
            ? `${externalSnapshot.itemsDone} of ${externalSnapshot.itemsTotal} ${externalSnapshot.itemsTotal === 1 ? "item" : "items"}`
            : externalSnapshot.coursesTotal > 0
              ? `${externalSnapshot.coursesDone} of ${externalSnapshot.coursesTotal} ${externalSnapshot.coursesTotal === 1 ? "course" : "courses"}`
              : isExternalRunning
                ? "Syncing external items"
                : null;

        const extProgressIndicatorClass = cn(
          externalSnapshot.status === "completed" &&
            "bg-[var(--status-success)]",
          (externalSnapshot.status === "partial" ||
            externalSnapshot.status === "paused_auth") &&
            "bg-[var(--status-warning)]",
          (externalSnapshot.status === "failed" ||
            externalSnapshot.status === "cancelled") &&
            "bg-muted-foreground",
          isExternalRunning && "motion-safe:animate-pulse",
        );

        const extCardBorderClass = cn(
          "overflow-hidden",
          isExternalRunning && "border-primary/35",
          (externalSnapshot.status === "partial" ||
            externalSnapshot.status === "paused_auth") &&
            "border-[var(--status-warning-border)]",
          externalSnapshot.status === "failed" &&
            "border-[var(--status-error-border)]",
        );

        return (
          <Card
            data-testid="external-sync-status-banner"
            className={extCardBorderClass}
          >
            <div className="p-4 space-y-3.5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex items-start gap-2.5 min-w-0 flex-1">
                  <span
                    aria-hidden="true"
                    className={cn(
                      "size-8 shrink-0 rounded-lg inline-flex items-center justify-center",
                      isExternalRunning
                        ? "bg-accent text-primary"
                        : externalSnapshot.status === "completed"
                          ? "bg-[var(--status-success-bg)] text-[var(--status-success)]"
                          : externalSnapshot.status === "failed"
                            ? "bg-[var(--status-error-bg)] text-[var(--status-error)]"
                            : externalSnapshot.status === "partial" ||
                                externalSnapshot.status === "paused_auth"
                              ? "bg-[var(--status-warning-bg)] text-[var(--status-warning)]"
                              : "bg-[var(--surface-sunken)] text-muted-foreground",
                    )}
                  >
                    {isExternalRunning ? (
                      <RefreshCw className="size-4 motion-safe:animate-spin" />
                    ) : externalSnapshot.status === "completed" ? (
                      <CheckCircle2 className="size-4" />
                    ) : externalSnapshot.status === "failed" ||
                      externalSnapshot.status === "partial" ||
                      externalSnapshot.status === "paused_auth" ? (
                      <AlertTriangle className="size-4" />
                    ) : (
                      <ExternalPlatformIcon
                        platform={externalSnapshot.platform}
                      />
                    )}
                  </span>

                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex items-center gap-2 min-w-0">
                      <h3 className="text-[14px] font-semibold leading-snug tracking-[-0.015em] text-foreground truncate">
                        {externalRunHeading(externalSnapshot)}
                      </h3>
                    </div>
                    {isExternalRunning && externalSnapshot.activeCourseName && (
                      <p
                        className="text-xs font-medium text-muted-foreground truncate"
                        title={externalSnapshot.activeCourseName}
                      >
                        {externalSnapshot.activeCourseName}
                      </p>
                    )}
                  </div>
                </div>

                <div className="flex items-center gap-1.5 shrink-0">
                  {isExternalRunning && (
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={cancellingExternalSync}
                      className="text-muted-foreground hover:text-[var(--status-error)] hover:bg-[var(--status-error-bg)]"
                      onClick={() => void cancelExternalSync()}
                    >
                      <Square className="size-3" />
                      {cancellingExternalSync ? "Cancelling…" : "Cancel"}
                    </Button>
                  )}
                  {externalSnapshot.status === "paused_auth" && (
                    <Button
                      size="xs"
                      variant="outline"
                      onClick={() => {
                        setSyncDrawerOpen(false);
                        openSettings("integrations");
                      }}
                    >
                      Reconnect
                    </Button>
                  )}
                  {!isExternalRunning && (
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      aria-label="Dismiss external sync status"
                      className="size-7 text-muted-foreground hover:text-foreground"
                      onClick={dismissExternalBanner}
                    >
                      <X className="size-3.5" />
                    </Button>
                  )}
                </div>
              </div>

              {(externalSnapshot.message ||
                externalSnapshot.activeItemLabel) && (
                <div className="rounded-lg bg-[var(--surface-sunken)] px-3 py-2 border border-border/60 space-y-0.5">
                  {externalSnapshot.activeItemLabel &&
                    externalSnapshot.activeItemLabel !==
                      externalSnapshot.message && (
                      <p className="text-xs font-medium text-foreground truncate">
                        {externalSnapshot.activeItemLabel}
                      </p>
                    )}
                  <p className="text-xs text-muted-foreground leading-relaxed line-clamp-2">
                    {externalSnapshot.message ??
                      externalSnapshot.activeItemLabel}
                  </p>
                </div>
              )}

              {(isExternalRunning ||
                externalSnapshot.status === "completed") && (
                <div className="space-y-1.5">
                  <Progress
                    value={Math.max(extPct, isExternalRunning ? 8 : 0)}
                    indicatorClassName={extProgressIndicatorClass}
                  />
                  {extProgressLabel && (
                    <div className="flex items-center justify-between gap-2 text-xs tabular-nums">
                      <span className="text-muted-foreground">
                        {extProgressLabel}
                      </span>
                      <span className="font-medium text-foreground">
                        {extPct}%
                      </span>
                    </div>
                  )}
                </div>
              )}

              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground tabular-nums">
                <span>
                  <strong className="font-semibold text-foreground">
                    {externalSnapshot.filesDownloaded}
                  </strong>{" "}
                  {externalSnapshot.filesDownloaded === 1 ? "file" : "files"}
                </span>
                <span>
                  <strong className="font-semibold text-foreground">
                    {externalSnapshot.submissionsSynced}
                  </strong>{" "}
                  {externalSnapshot.submissionsSynced === 1
                    ? "submission"
                    : "submissions"}
                </span>
              </div>

              {externalSnapshot.errorMessage && (
                <p className="text-xs text-[var(--status-error)] flex items-start gap-1.5">
                  <AlertTriangle className="size-3.5 shrink-0 mt-0.5" />
                  <span>{externalSnapshot.errorMessage}</span>
                </p>
              )}

              {externalSnapshot.warnings.length > 0 && (
                <ul className="space-y-1 pt-1 border-t border-border/70 list-none m-0 p-0">
                  {externalSnapshot.warnings.map((w, idx) => (
                    <li
                      key={idx}
                      className="text-xs text-[var(--status-warning)] flex items-start gap-1.5"
                    >
                      <AlertTriangle className="size-3.5 shrink-0 mt-0.5" />
                      <span>{w}</span>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </Card>
        );
      })()}

      {/* External Platforms Sync Deck */}
      <Card
        data-testid="sync-external-platforms-card"
        className="overflow-hidden"
      >
        <div className="px-4 py-3.5 flex flex-wrap items-center justify-between gap-3 border-b border-border/70">
          <div className="min-w-0 space-y-0.5">
            <h3 className="text-[14px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
              External Platforms
            </h3>
            <p className="text-xs text-muted-foreground leading-snug">
              Gradescope graded PDFs, rubrics, and autograder results.
            </p>
          </div>
          {activeExternalAccounts.length > 1 && (
            <Button
              size="sm"
              variant="outline"
              disabled={isExternalRunning || startingExternalSync}
              onClick={() =>
                void startExternalSync(undefined, "external platforms")
              }
            >
              <RefreshCw
                className={cn(
                  "size-3.5",
                  (isExternalRunning || startingExternalSync) &&
                    "motion-safe:animate-spin",
                )}
              />
              Sync All External
            </Button>
          )}
        </div>

        {externalAccounts.length === 0 ? (
          <div className="px-4 py-4 flex flex-wrap items-center justify-between gap-3 bg-[var(--surface-sunken)]/45">
            <p className="text-[13px] text-muted-foreground leading-snug min-w-0 flex-1">
              Connect Gradescope to archive graded submissions, rubrics, and
              feedback alongside Canvas.
            </p>
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                setSyncDrawerOpen(false);
                openSettings("integrations");
              }}
            >
              <Settings2 className="size-3.5" />
              Connect Platforms
            </Button>
          </div>
        ) : (
          <div className="divide-y divide-border">
            {externalAccounts.map((account) => {
              const active = isExternalAccountActive(account);
              const accountLinks = linksByAccount.get(account.id);
              const lastSynced = latestLinkSyncTimestamp(accountLinks);
              const linkedCount = accountLinks
                ? accountLinks.filter((l) => l.syncEnabled).length
                : account.linkedCoursesCount;
              const isThisRunning =
                isExternalRunning &&
                (!externalSnapshot.accountId ||
                  externalSnapshot.accountId === account.id);
              const unitSingular = "course";
              const unitPlural = "courses";

              return (
                <div
                  key={account.id}
                  data-testid={`sync-external-account-${account.id}`}
                  className="px-4 py-3 flex flex-col @[460px]:flex-row @[460px]:items-center justify-between gap-3 bg-card min-w-0"
                >
                  <div className="flex items-center gap-3 min-w-0 flex-1">
                    <span
                      aria-hidden="true"
                      className="relative size-8 shrink-0 rounded-lg bg-[var(--surface-sunken)] text-foreground/80 inline-flex items-center justify-center"
                    >
                      <ExternalPlatformIcon
                        platform={account.platform}
                        className="size-4"
                      />
                      <span
                        className={cn(
                          "absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2 ring-card",
                          externalAccountDotClass(account),
                        )}
                      />
                    </span>

                    <div className="min-w-0 flex-1 space-y-0.5">
                      <p className="text-[13.5px] font-medium text-foreground truncate">
                        {account.displayName}
                      </p>
                      <p className="text-xs text-muted-foreground truncate tabular-nums">
                        {!active
                          ? account.sessionExpired
                            ? "Session expired — reconnect in Settings"
                            : "Disconnected"
                          : `${plural(linkedCount, unitSingular, unitPlural)} enabled${
                              lastSynced
                                ? ` · Synced ${formatRelativeTime(lastSynced)}`
                                : account.lastVerifiedAt
                                  ? ` · Connected ${formatRelativeTime(account.lastVerifiedAt)}`
                                  : ""
                            }`}
                      </p>
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                    <Button
                      size="xs"
                      variant="outline"
                      disabled={!active}
                      onClick={() => {
                        setSyncDrawerOpen(false);
                        openExternalMappingModal(account.id);
                      }}
                    >
                      <Link2 className="size-3" />
                      Map Courses
                    </Button>
                    <Button
                      size="xs"
                      variant="secondary"
                      disabled={
                        !active || isExternalRunning || startingExternalSync
                      }
                      onClick={() =>
                        void startExternalSync(
                          { accountId: account.id },
                          account.displayName,
                        )
                      }
                    >
                      <RefreshCw
                        className={cn(
                          "size-3",
                          isThisRunning && "motion-safe:animate-spin",
                        )}
                      />
                      {isThisRunning ? "Syncing…" : "Sync"}
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </Card>

      {/* Per-Course Expandable Progress Queue */}
      {snapshot.courses.length > 0 && (
        <section
          className="space-y-2.5"
          aria-labelledby="sync-course-status-heading"
        >
          <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 px-0.5">
            <h3
              id="sync-course-status-heading"
              className="text-[13.5px] font-semibold tracking-[-0.01em] text-foreground"
            >
              Course status
            </h3>
            {queueSummary && (
              <span className="text-xs text-muted-foreground tabular-nums">
                {queueSummary}
              </span>
            )}
          </div>

          <Card className="divide-y divide-border overflow-hidden">
            {snapshot.courses.map((c) => {
              const open = expandedCourses.has(c.courseId);
              const isActiveRow = c.syncStatus === "syncing";
              const isPendingRow = c.syncStatus === "pending";
              const display = resolveCourseDisplay(
                c,
                courseMetadataLookups.localLookup,
                courseMetadataLookups.remoteLookup,
              );
              const instName =
                c.institutionName ??
                (c.institutionId
                  ? institutionLookup.byAccountId.get(c.institutionId)
                  : undefined) ??
                institutionLookup.byCourseId.get(c.courseId);
              const countsText = formatCourseCounts(c);
              const stageLabel = isActiveRow ? formatSyncStage(c.stage) : null;
              const showInst =
                institutionLookup.hasMultiple && Boolean(instName);
              const hasMetaLine = Boolean(
                display.code || stageLabel || countsText || showInst,
              );

              return (
                <Collapsible
                  key={c.courseId}
                  open={open}
                  onOpenChange={() => toggleRow(c.courseId)}
                >
                  <CollapsibleTrigger asChild>
                    <button
                      type="button"
                      className={cn(
                        "w-full flex items-start justify-between gap-3 px-3.5 py-2.5 text-left cursor-pointer outline-none border-l-2",
                        "transition-[background-color,border-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
                        "focus-visible:bg-[var(--surface-hover)]",
                        isActiveRow
                          ? "bg-accent/35 border-l-primary hover:bg-accent/50"
                          : "border-l-transparent hover:bg-[var(--surface-hover)]",
                      )}
                    >
                      <div className="flex items-start gap-2 min-w-0 flex-1">
                        {open ? (
                          <ChevronDown className="size-3.5 mt-[3px] text-muted-foreground shrink-0" />
                        ) : (
                          <ChevronRight className="size-3.5 mt-[3px] text-muted-foreground shrink-0" />
                        )}
                        <div className="min-w-0 flex-1 space-y-1">
                          <p
                            className={cn(
                              "text-[13.5px] font-medium leading-snug truncate",
                              isPendingRow
                                ? "text-foreground/75"
                                : "text-foreground",
                            )}
                            title={display.fullTitle}
                          >
                            {display.title}
                          </p>

                          {hasMetaLine && (
                            <div className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground min-w-0">
                              {display.code && (
                                <span className="font-medium text-secondary-foreground/85 truncate max-w-full">
                                  {display.code}
                                </span>
                              )}
                              {stageLabel && (
                                <>
                                  {display.code && (
                                    <span aria-hidden="true">·</span>
                                  )}
                                  <span className="text-[var(--status-info)] font-medium">
                                    {stageLabel}
                                  </span>
                                </>
                              )}
                              {!stageLabel && countsText && (
                                <>
                                  {display.code && (
                                    <span aria-hidden="true">·</span>
                                  )}
                                  <span className="tabular-nums">
                                    {countsText}
                                  </span>
                                </>
                              )}
                              {showInst && instName && (
                                <span
                                  data-testid="sync-institution-badge"
                                  title={instName}
                                  className="inline-flex items-center gap-1 max-w-full rounded-md bg-[var(--surface-sunken)] px-1.5 py-px text-xs text-muted-foreground"
                                >
                                  <Building2
                                    className="size-2.5 shrink-0"
                                    aria-hidden="true"
                                  />
                                  <span className="truncate">{instName}</span>
                                </span>
                              )}
                            </div>
                          )}
                        </div>
                      </div>

                      <div className="shrink-0 pt-0.5">
                        <Badge variant={syncBadgeVariant(c.syncStatus)}>
                          {formatSyncStatus(c.syncStatus)}
                        </Badge>
                      </div>
                    </button>
                  </CollapsibleTrigger>

                  <CollapsibleContent>
                    <div className="pl-9 pr-4 py-2.5 border-t border-border/70 bg-[var(--surface-sunken)] text-xs text-muted-foreground space-y-1.5">
                      {c.message && (
                        <p className="text-[13px] text-foreground leading-snug">
                          {c.message}
                        </p>
                      )}
                      <p className="text-xs tabular-nums">
                        {plural(c.filesDownloaded, "file")} ·{" "}
                        {plural(c.articlesArchived, "article")} ·{" "}
                        {plural(c.bookmarksSaved, "bookmark")}
                      </p>
                      {[...c.warnings]
                        .sort(
                          (a, b) =>
                            Number(isInformationalSyncNote(a)) -
                            Number(isInformationalSyncNote(b)),
                        )
                        .map((w, idx) => {
                          const isNote = isInformationalSyncNote(w);
                          return (
                            <p
                              key={idx}
                              className={cn(
                                "text-xs flex items-start gap-1.5",
                                isNote
                                  ? "text-muted-foreground"
                                  : "text-[var(--status-warning)]",
                              )}
                            >
                              {isNote ? (
                                <Info
                                  className="size-3.5 shrink-0 mt-0.5 text-[var(--status-info)]"
                                  aria-hidden="true"
                                />
                              ) : (
                                <AlertTriangle
                                  className="size-3.5 shrink-0 mt-0.5"
                                  aria-hidden="true"
                                />
                              )}
                              <span>{w}</span>
                            </p>
                          );
                        })}
                    </div>
                  </CollapsibleContent>
                </Collapsible>
              );
            })}
          </Card>
        </section>
      )}

      {/* Collapsible Course Sync Scope (per-course Auto / Always / Manual overrides) */}
      {courses.length > 0 && (
        <Card data-testid="sync-course-scope-card" className="overflow-hidden">
          <Collapsible
            open={scopeSectionOpen}
            onOpenChange={setScopeSectionOpen}
          >
            <CollapsibleTrigger asChild>
              <button
                type="button"
                className="w-full px-4 py-3 flex items-center justify-between gap-3 text-left hover:bg-[var(--surface-hover)] cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
              >
                <div className="min-w-0 flex items-center gap-2">
                  {scopeSectionOpen ? (
                    <ChevronDown
                      className="size-3.5 shrink-0 text-muted-foreground"
                      aria-hidden="true"
                    />
                  ) : (
                    <ChevronRight
                      className="size-3.5 shrink-0 text-muted-foreground"
                      aria-hidden="true"
                    />
                  )}
                  <span className="text-[13.5px] font-semibold text-foreground">
                    Course sync scope
                  </span>
                </div>
                <span className="text-xs text-muted-foreground tabular-nums shrink-0">
                  {activeEligibleCourses.length} included
                  {archivedCoursesCount > 0
                    ? ` · ${archivedCoursesCount} archived`
                    : ""}
                </span>
              </button>
            </CollapsibleTrigger>
            <CollapsibleContent>
              <div className="border-t border-border/70 divide-y divide-border/70">
                {courses.map((course) => {
                  const display = formatCourseDisplay(course);
                  const policy: CourseSyncPolicy =
                    course.autoSyncPolicy ?? "auto";
                  const eligible = course.autoSyncEligible !== false;
                  const reasonText =
                    course.activityReason ??
                    (eligible ? "Current term" : "Archived term");
                  return (
                    <div
                      key={course.id}
                      data-testid={`sync-scope-row-${course.id}`}
                      className="px-4 py-2.5 flex items-center justify-between gap-3"
                    >
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex items-baseline gap-2 min-w-0">
                          <span className="text-[13px] font-semibold text-foreground shrink-0">
                            {display.shortCode}
                          </span>
                          <span className="text-[13px] text-foreground/90 truncate">
                            {display.cleanTitle}
                          </span>
                        </div>
                        <p className="text-xs text-muted-foreground truncate">
                          {eligible ? "Included in auto-sync" : "Manual only"} ·{" "}
                          {reasonText}
                        </p>
                      </div>
                      <div className="shrink-0">
                        <Select
                          value={policy}
                          disabled={updatingPolicyId === course.id}
                          onValueChange={(v) =>
                            void handleCoursePolicyChange(
                              course.id,
                              v as CourseSyncPolicy,
                            )
                          }
                        >
                          <SelectTrigger
                            aria-label={`Sync policy for ${display.shortCode}`}
                            className="h-7 min-w-[98px] text-xs"
                          >
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value="auto">Auto</SelectItem>
                            <SelectItem value="always">Always</SelectItem>
                            <SelectItem value="manual">Manual</SelectItem>
                          </SelectContent>
                        </Select>
                      </div>
                    </div>
                  );
                })}
              </div>
            </CollapsibleContent>
          </Collapsible>
        </Card>
      )}

      {/* Collapsible Sync Notes & Warnings */}
      {visibleWarnings.length > 0 && (
        <Card
          data-testid="sync-warnings-card"
          className={cn(
            "overflow-hidden",
            hasActionableWarnings
              ? "border-[var(--status-warning-border)]"
              : "border-[var(--status-info-border)]",
          )}
        >
          <Collapsible open={warningsOpen} onOpenChange={setWarningsOpen}>
            <div
              className={cn(
                "flex items-center justify-between gap-2 pr-2",
                hasActionableWarnings
                  ? "bg-[var(--status-warning-bg)] text-[var(--status-warning)]"
                  : "bg-[var(--status-info-bg)]/70 text-[var(--status-info)]",
              )}
            >
              <CollapsibleTrigger asChild>
                <button
                  type="button"
                  className="flex-1 min-w-0 flex items-center justify-between gap-2 px-4 py-2.5 text-xs font-medium cursor-pointer transition-[background-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
                >
                  <span className="inline-flex items-center gap-2 min-w-0">
                    {hasActionableWarnings ? (
                      <AlertTriangle
                        className="size-3.5 shrink-0"
                        aria-hidden="true"
                      />
                    ) : (
                      <Info className="size-3.5 shrink-0" aria-hidden="true" />
                    )}
                    <span className="truncate">{warningsCardHeading}</span>
                  </span>
                  {warningsOpen ? (
                    <ChevronDown
                      className="size-3.5 shrink-0"
                      aria-hidden="true"
                    />
                  ) : (
                    <ChevronRight
                      className="size-3.5 shrink-0"
                      aria-hidden="true"
                    />
                  )}
                </button>
              </CollapsibleTrigger>
              <button
                type="button"
                onClick={dismissWarnings}
                aria-label="Dismiss sync warnings"
                className={cn(
                  "inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs font-medium cursor-pointer shrink-0 transition-colors",
                  hasActionableWarnings
                    ? "text-[var(--status-warning)]/85 hover:text-[var(--status-warning)] hover:bg-[var(--status-warning)]/10"
                    : "text-[var(--status-info)]/85 hover:text-[var(--status-info)] hover:bg-[var(--status-info)]/10",
                )}
              >
                <X className="size-3.5" aria-hidden="true" />
                <span>Dismiss</span>
              </button>
            </div>
            <CollapsibleContent>
              {hasActionableWarnings && (
                <ul
                  data-testid="sync-actionable-warnings"
                  className="divide-y divide-border border-t border-[var(--status-warning-border)] list-none m-0 p-0"
                >
                  {actionableWarnings.map((w, idx) => (
                    <li
                      key={`${w.runId}-issue-${idx}`}
                      className="px-4 py-2.5 text-xs text-foreground flex items-start justify-between gap-3"
                    >
                      <span className="min-w-0 flex-1 flex items-start gap-2 leading-relaxed">
                        <AlertTriangle
                          className="size-3.5 shrink-0 mt-0.5 text-[var(--status-warning)]"
                          aria-hidden="true"
                        />
                        <span className="min-w-0 flex-1">{w.message}</span>
                      </span>
                      <Badge variant="outline" className="shrink-0">
                        {formatSyncStage(w.stage) ?? w.stage}
                      </Badge>
                    </li>
                  ))}
                </ul>
              )}

              {hasActionableWarnings && hasInformationalNotes && (
                <Collapsible
                  open={infoNotesOpen}
                  onOpenChange={setInfoNotesOpen}
                >
                  <div
                    data-testid="sync-informational-notes"
                    className="border-t border-border bg-[var(--surface-sunken)]/60"
                  >
                    <CollapsibleTrigger asChild>
                      <button
                        type="button"
                        className="w-full px-4 py-2 flex items-center justify-between gap-2 text-xs font-medium text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] cursor-pointer transition-colors"
                      >
                        <span className="inline-flex items-center gap-2 min-w-0">
                          <Info
                            className="size-3.5 shrink-0 text-[var(--status-info)]"
                            aria-hidden="true"
                          />
                          <span className="truncate">
                            Course tab fallbacks &amp; notes (
                            {informationalNotes.length})
                          </span>
                        </span>
                        {infoNotesOpen ? (
                          <ChevronDown
                            className="size-3.5 shrink-0"
                            aria-hidden="true"
                          />
                        ) : (
                          <ChevronRight
                            className="size-3.5 shrink-0"
                            aria-hidden="true"
                          />
                        )}
                      </button>
                    </CollapsibleTrigger>
                    <CollapsibleContent>
                      <ul className="divide-y divide-border/70 border-t border-border/70 list-none m-0 p-0 max-h-60 overflow-y-auto">
                        {informationalNotes.map((w, idx) => (
                          <li
                            key={`${w.runId}-note-${idx}`}
                            className="px-4 py-2 text-xs text-muted-foreground flex items-start justify-between gap-3"
                          >
                            <span className="min-w-0 flex-1 leading-relaxed">
                              {w.message}
                            </span>
                            <Badge variant="outline" className="shrink-0">
                              {formatSyncStage(w.stage) ?? w.stage}
                            </Badge>
                          </li>
                        ))}
                      </ul>
                    </CollapsibleContent>
                  </div>
                </Collapsible>
              )}

              {!hasActionableWarnings && hasInformationalNotes && (
                <ul
                  data-testid="sync-informational-notes"
                  className="divide-y divide-border border-t border-[var(--status-info-border)] list-none m-0 p-0 max-h-60 overflow-y-auto"
                >
                  {informationalNotes.map((w, idx) => (
                    <li
                      key={`${w.runId}-note-${idx}`}
                      className="px-4 py-2.5 text-xs text-muted-foreground flex items-start justify-between gap-3"
                    >
                      <span className="min-w-0 flex-1 leading-relaxed">
                        {w.message}
                      </span>
                      <Badge variant="outline" className="shrink-0">
                        {formatSyncStage(w.stage) ?? w.stage}
                      </Badge>
                    </li>
                  ))}
                </ul>
              )}
            </CollapsibleContent>
          </Collapsible>
        </Card>
      )}
    </div>
  );
}

export function SyncView() {
  return (
    <div className="px-5 @xl:px-6 @4xl:px-8 pb-10 pt-2 max-w-4xl mx-auto space-y-6">
      <header className="space-y-1">
        <h1 className="text-[24px] font-semibold leading-tight tracking-[-0.025em] text-foreground">
          Sync Center
        </h1>
        <p className="text-[13.5px] text-muted-foreground">
          Read-only incremental sync across Canvas and connected external
          platforms — runs quietly in the background.
        </p>
      </header>
      <SyncCenterContent />
    </div>
  );
}

export function SyncDrawer() {
  const open = useUiStore((s) => s.syncDrawerOpen);
  const setOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const activeView = useUiStore((s) => s.activeView);
  const setActiveView = useUiStore((s) => s.setActiveView);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="false"
      aria-label="Sync Center Drawer"
      className="fixed inset-0 z-40 flex justify-end bg-black/40 backdrop-blur-[1px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) setOpen(false);
      }}
    >
      <div className="w-full max-w-[460px] h-full bg-background border-l border-border shadow-[0_16px_48px_-12px_rgba(17,22,35,0.28)] dark:shadow-[0_16px_48px_-12px_rgba(0,0,0,0.65)] flex flex-col animate-in slide-in-from-right duration-200 ease-[var(--ease-out-quart)]">
        <div className="px-4 py-3.5 border-b border-border flex items-center justify-between gap-3 shrink-0">
          <div className="min-w-0">
            <h2 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
              Sync Center
            </h2>
            <p className="text-xs text-muted-foreground mt-0.5 truncate">
              Browse freely while courses finish archiving.
            </p>
          </div>
          <div className="flex items-center gap-1 shrink-0">
            {activeView !== "sync" && (
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label="Open full Sync Center"
                    className="text-muted-foreground hover:text-foreground"
                    onClick={() => {
                      setOpen(false);
                      setActiveView("sync");
                    }}
                  >
                    <Maximize2 className="size-3.5" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent side="bottom">
                  Open full Sync Center
                </TooltipContent>
              </Tooltip>
            )}
            <Button
              size="icon-sm"
              variant="ghost"
              aria-label="Close Sync Drawer"
              className="text-muted-foreground hover:text-foreground"
              onClick={() => setOpen(false)}
            >
              <X className="size-4" />
            </Button>
          </div>
        </div>
        <div className="flex-1 overflow-y-auto p-4">
          <SyncCenterContent />
        </div>
      </div>
    </div>
  );
}
