import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  FileCheck2,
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
  Square,
  X,
} from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type {
  AutoSyncCadence,
  CanvasAccount,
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
  FilterPills,
  Progress,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "../ui";
import { DiscoveredCoursesStrip } from "./DiscoveredCoursesStrip";

const PLACEHOLDER_CODE_RE = /^COURSE-(\d+)$/i;
const PLACEHOLDER_NAME_RE = /^Course\s+#?(\d+)$/i;
const HTTP_STATUS_RE = /(?:\bHTTP\s+|\()([45]\d{2})\b/i;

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

const COMPACT_STAGE_TOKENS: Record<string, string> = {
  syllabus: "syllabus",
  modules: "modules",
  pages: "pages",
  files: "files",
  embedded_files: "files",
  assignments: "assignments",
  posts: "discussions",
  quizzes: "quizzes",
  downloads: "downloads",
  harvester: "readings",
  index: "index",
  done: "done",
};

export function formatWarningStageLabel(
  stage: string | null | undefined,
  message?: string,
): string {
  const normalized = stage?.trim().toLowerCase() ?? "";
  const token =
    COMPACT_STAGE_TOKENS[normalized] ??
    (normalized ? normalized.replace(/_/g, " ") : "sync");
  const statusMatch = message ? HTTP_STATUS_RE.exec(message) : null;
  if (statusMatch) {
    return `${token} · ${statusMatch[1]}`;
  }
  return token;
}

function getWarningRecoveryHint(message: string): string | null {
  if (/\b(?:401|session\s+expired|disconnected|reconnect)\b/i.test(message)) {
    return "Reconnect your Canvas account in Settings to resume.";
  }
  if (/\b(?:403|forbidden|inaccessible|restricted)\b/i.test(message)) {
    return "Restricted on Canvas; attach a local copy if needed.";
  }
  if (/\b(?:404|not\s+found)\b/i.test(message)) {
    return "Item removed or unpublished on Canvas.";
  }
  if (
    /\b(?:5\d{2}|timeout|timed\s+out|network|dns|connection)\b/i.test(message)
  ) {
    return "Temporary server or network error; retry sync.";
  }
  if (/too\s+many\s+open\s+files|filesystem|disk/i.test(message)) {
    return "Local storage or file handle limit hit; retry sync.";
  }
  return null;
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

export interface SyncCenterContentProps {
  variant?: "page" | "drawer";
}

export function SyncCenterContent({
  variant = "page",
}: SyncCenterContentProps = {}) {
  const isDrawer = variant === "drawer";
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
  const [drawerExternalOpen, setDrawerExternalOpen] = useState(false);
  const [institutionFilter, setInstitutionFilter] = useState<string>("all");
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

  const accountById = useMemo(() => {
    const map = new Map<string, CanvasAccount>();
    for (const a of accounts) {
      map.set(a.id, a);
    }
    return map;
  }, [accounts]);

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

  // Build unified course ledger rows from active/finished snapshot or resting vault courses
  const allLedgerRows = useMemo<SyncCourseProgress[]>(() => {
    if (snapshot.courses.length > 0) {
      return snapshot.courses;
    }
    return courses.map((c) => ({
      courseId: c.id,
      institutionId: c.institutionId,
      institutionName: c.institutionName ?? null,
      courseCode: c.courseCode,
      courseName: c.name,
      syncStatus: c.syncStatus,
      stage: c.syncStatus === "synced" ? "done" : null,
      message: null,
      filesDownloaded: c.filesCount,
      articlesArchived: 0,
      bookmarksSaved: c.linkedResourcesCount,
      warnings: [],
    }));
  }, [snapshot.courses, courses]);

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

  const resolveRowInstitutionId = (row: SyncCourseProgress): string | null => {
    if (row.institutionId) return row.institutionId;
    return (
      courseMetadataLookups.localLookup.get(row.courseId)?.institutionId ?? null
    );
  };

  const effectiveInstitutionFilter =
    institutionFilter !== "all" &&
    institutionLookup.byAccountId.has(institutionFilter)
      ? institutionFilter
      : "all";

  const institutionFilterOptions = useMemo(() => {
    if (!institutionLookup.hasMultiple) return [];
    const counts = new Map<string, number>();
    for (const row of allLedgerRows) {
      const instId = resolveRowInstitutionId(row);
      if (instId) {
        counts.set(instId, (counts.get(instId) ?? 0) + 1);
      }
    }
    return [
      { id: "all", label: "All", count: allLedgerRows.length },
      ...Array.from(institutionLookup.byAccountId.entries()).map(
        ([id, name]) => ({
          id,
          label: name,
          count: counts.get(id) ?? 0,
        }),
      ),
    ];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    institutionLookup.hasMultiple,
    institutionLookup.byAccountId,
    allLedgerRows,
    courseMetadataLookups.localLookup,
  ]);

  const filteredLedgerRows = useMemo(() => {
    if (effectiveInstitutionFilter === "all") return allLedgerRows;
    return allLedgerRows.filter(
      (row) => resolveRowInstitutionId(row) === effectiveInstitutionFilter,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    allLedgerRows,
    effectiveInstitutionFilter,
    courseMetadataLookups.localLookup,
  ]);

  const queueSummary = useMemo(() => {
    let synced = 0;
    let active = 0;
    let pending = 0;
    let partial = 0;
    let failed = 0;
    for (const c of filteredLedgerRows) {
      if (c.syncStatus === "synced") synced += 1;
      else if (c.syncStatus === "syncing") active += 1;
      else if (c.syncStatus === "pending") pending += 1;
      else if (c.syncStatus === "partial") {
        const onlyInfoNotes =
          c.warnings.length > 0 && c.warnings.every(isInformationalSyncNote);
        if (onlyInfoNotes) synced += 1;
        else partial += 1;
      } else failed += 1;
    }
    const parts: string[] = [];
    if (synced > 0) parts.push(`${synced} synced`);
    if (active > 0) parts.push(`${active} syncing`);
    if (pending > 0) parts.push(`${pending} queued`);
    if (partial > 0) parts.push(`${partial} partial`);
    if (failed > 0) parts.push(`${failed} failed`);
    return parts.join(" · ");
  }, [filteredLedgerRows]);

  const retryCourseIds = useMemo(() => {
    const ids = new Set<number>();
    for (const c of snapshot.courses) {
      if (c.syncStatus === "error") {
        ids.add(c.courseId);
      } else if (
        c.syncStatus === "partial" &&
        c.warnings.some((w) => !isInformationalSyncNote(w))
      ) {
        ids.add(c.courseId);
      }
    }
    for (const w of actionableWarnings) {
      if (w.courseId != null) {
        ids.add(w.courseId);
      }
    }
    if (snapshot.courses.length === 0) {
      for (const c of courses) {
        if (c.syncStatus === "error") {
          ids.add(c.id);
        }
      }
    }
    return Array.from(ids);
  }, [snapshot.courses, actionableWarnings, courses]);

  const isRunning = snapshot.status === "running";
  const isPaused =
    snapshot.status === "paused" || snapshot.status === "paused_auth";
  const canRetryFailed =
    !isRunning &&
    !isPaused &&
    (snapshot.status === "failed" ||
      retryCourseIds.length > 0 ||
      hasActionableWarnings);

  const showProgress =
    isRunning ||
    isPaused ||
    (snapshot.coursesTotal > 0 && snapshot.status === "completed");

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

  async function handleRetryFailed() {
    setStarting(true);
    try {
      if (retryCourseIds.length > 0) {
        await ipc.syncStart(retryCourseIds);
        await Promise.all([
          refreshStatus(),
          refreshAutoStatus(),
          queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
          queryClient.invalidateQueries({ queryKey: ["courses"] }),
        ]);
        showToast(
          `Retrying ${plural(retryCourseIds.length, "course")}.`,
          "info",
        );
      } else {
        await ipc.syncStartSmart(defaultSyncScope, false);
        await Promise.all([
          refreshStatus(),
          refreshAutoStatus(),
          queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
          queryClient.invalidateQueries({ queryKey: ["courses"] }),
        ]);
        showToast("Retrying sync.", "info");
      }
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

  const updatedItemsTotal =
    snapshot.filesDownloaded +
    snapshot.articlesArchived +
    snapshot.bookmarksSaved;

  const failedMetricCount = useMemo(() => {
    const failedRows = snapshot.courses.filter(
      (c) => c.syncStatus === "error",
    ).length;
    if (failedRows > 0) return failedRows;
    if (actionableWarnings.length > 0) return actionableWarnings.length;
    if (snapshot.status === "failed") return 1;
    return 0;
  }, [snapshot.courses, actionableWarnings.length, snapshot.status]);

  const nextRunMetricLabel = useMemo(() => {
    if (!autoStatus || !autoStatus.enabled || autoStatus.cadence === "off") {
      return "Manual";
    }
    if (autoStatus.cadence === "on_launch") {
      return "On launch";
    }
    if (autoStatus.nextAutoSyncAt) {
      return (
        formatUpcomingRelativeTime(autoStatus.nextAutoSyncAt) ??
        formatAutoSyncCadence(autoStatus.cadence, true)
      );
    }
    return formatAutoSyncCadence(autoStatus.cadence, true);
  }, [autoStatus]);

  const metrics = [
    {
      label: "Synced",
      value: `${snapshot.coursesDone} / ${snapshot.coursesTotal}`,
      detail: null as string | null,
      isAlert: false,
    },
    {
      label: "Updated",
      value: String(updatedItemsTotal),
      detail:
        updatedItemsTotal > 0
          ? `${snapshot.filesDownloaded}f · ${snapshot.articlesArchived}a · ${snapshot.bookmarksSaved}b`
          : null,
      isAlert: false,
    },
    {
      label: "Failed",
      value: String(failedMetricCount),
      detail: null as string | null,
      isAlert: failedMetricCount > 0,
    },
    {
      label: "Next run",
      value: nextRunMetricLabel,
      detail: null as string | null,
      isAlert: false,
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

  const showRetryInHeader =
    canRetryFailed && (!hasActionableWarnings || visibleWarnings.length === 0);

  return (
    <div className={cn("@container", isDrawer ? "space-y-4" : "space-y-5")}>
      {/* Unified Sync Status & Compact Hairline Summary Strip */}
      <Card className="overflow-hidden">
        <div className={cn(isDrawer ? "p-3.5 space-y-3" : "p-4 space-y-3.5")}>
          {/* Header & Primary Controls */}
          <div className="flex flex-col @[520px]:flex-row @[520px]:items-start @[520px]:justify-between gap-3">
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex items-center gap-2 min-w-0">
                {isRunning ? (
                  <RefreshCw
                    className="size-4 shrink-0 text-primary motion-safe:animate-spin"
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
                  <span
                    aria-hidden="true"
                    className={cn(
                      "size-2 rounded-full shrink-0",
                      snapshot.status === "partial" && hasActionableWarnings
                        ? "bg-[var(--status-warning)]"
                        : courses.length > 0
                          ? "bg-[var(--status-success)]"
                          : "bg-muted-foreground/45",
                    )}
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
                <p className="text-[13.5px] text-muted-foreground leading-snug">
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
                  {showRetryInHeader && (
                    <Button
                      size="sm"
                      variant="outline"
                      data-testid="sync-retry-failed-button"
                      disabled={starting}
                      onClick={() => void handleRetryFailed()}
                    >
                      <RotateCcw className="size-3.5" />
                      Retry failed
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => {
                      setSyncDrawerOpen(false);
                      openAddCoursesModal(
                        effectiveInstitutionFilter !== "all"
                          ? effectiveInstitutionFilter
                          : undefined,
                      );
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
                          (starting || checkingDiscovery) &&
                            "motion-safe:animate-spin",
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
                      <div className="px-2.5 py-1 text-xs font-medium text-muted-foreground">
                        Incremental sync
                      </div>
                      <button
                        type="button"
                        role="menuitem"
                        disabled={activeEligibleCourses.length === 0}
                        onClick={() =>
                          void handleStartSmartSync("active", false)
                        }
                        className="w-full px-2.5 py-1.5 text-left text-[13.5px] flex items-center justify-between gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)]"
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
                        className="w-full px-2.5 py-1.5 text-left text-[13.5px] flex items-center justify-between gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)]"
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
                      <div className="px-2.5 py-1 text-xs font-medium text-muted-foreground">
                        Fresh sync (hard reload)
                      </div>
                      <button
                        type="button"
                        role="menuitem"
                        disabled={activeEligibleCourses.length === 0}
                        onClick={() =>
                          void handleStartSmartSync("active", true)
                        }
                        className="w-full px-2.5 py-1.5 text-left text-[13.5px] flex items-start gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)]"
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
                        className="w-full px-2.5 py-1.5 text-left text-[13.5px] flex items-start gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)]"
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
                        className="w-full px-2.5 py-1.5 text-left text-[13.5px] flex items-center gap-2 hover:bg-muted/70 disabled:opacity-45 cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)]"
                      >
                        <Plus
                          className="size-3.5 shrink-0 text-muted-foreground"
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

          {/* Active Course Activity Line (flush hairline, zero nested card box) */}
          {(isRunning || isPaused) &&
            (snapshot.activeCourseName || snapshot.message) && (
              <div className="pt-2.5 border-t border-border/70 space-y-0.5">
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

        {/* Hairline-Divided Tabular Summary Strip (Synced · Updated · Failed · Next run) */}
        {hasRunTelemetry && (
          <div
            data-testid="sync-metrics-grid"
            className="border-t border-border bg-[var(--surface-sunken)]/40 grid grid-cols-2 @[360px]:grid-cols-4 divide-y @[360px]:divide-y-0 divide-x divide-border"
          >
            {metrics.map((metric) => (
              <div
                key={metric.label}
                className="px-3.5 py-2.5 flex flex-col gap-0.5 min-w-0"
              >
                <span className="text-xs text-muted-foreground truncate">
                  {metric.label}
                </span>
                <div className="flex items-baseline justify-between gap-1.5 min-w-0">
                  <span
                    className={cn(
                      "text-[13.5px] font-semibold leading-snug tracking-[-0.01em] tabular-nums truncate",
                      metric.isAlert
                        ? "text-[var(--status-error)]"
                        : "text-foreground",
                    )}
                  >
                    {metric.value}
                  </span>
                  {!isDrawer && metric.detail && (
                    <span className="text-xs text-muted-foreground tabular-nums truncate">
                      {metric.detail}
                    </span>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}

        {/* Compact Hairline Auto-Sync Schedule Row */}
        <div
          data-testid="sync-auto-schedule-row"
          className="border-t border-border/70 bg-[var(--surface-sunken)]/30 px-4 py-2 flex flex-wrap items-center justify-between gap-2"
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
            {autoStatus?.enabled &&
              autoStatus.cadence !== "off" &&
              autoStatus.nextAutoSyncAt && (
                <>
                  <span aria-hidden="true">·</span>
                  <span>
                    Next{" "}
                    {formatUpcomingRelativeTime(autoStatus.nextAutoSyncAt) ??
                      "scheduled"}
                  </span>
                </>
              )}
            {autoStatus?.enabled && autoStatus.cadence === "on_launch" && (
              <>
                <span aria-hidden="true">·</span>
                <span>On launch</span>
              </>
            )}
            {!isRunning && !isPaused && (
              <>
                <span aria-hidden="true">·</span>
                <button
                  type="button"
                  data-testid="sync-now-button"
                  disabled={starting || courses.length === 0}
                  onClick={() =>
                    void handleStartSmartSync(defaultSyncScope, false)
                  }
                  className="font-medium text-primary hover:underline disabled:opacity-45 disabled:no-underline cursor-pointer transition-[color,opacity] duration-[var(--duration-fast)]"
                >
                  Sync now
                </button>
              </>
            )}
          </div>

          <div className="shrink-0">
            <Select
              value={autoStatus?.enabled ? autoStatus.cadence : "off"}
              disabled={updatingCadence}
              onValueChange={(v) =>
                void handleQuickCadenceChange(v as AutoSyncCadence)
              }
            >
              <SelectTrigger
                aria-label="Auto-sync schedule"
                className="h-7 min-w-[118px] text-xs bg-card"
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
      </Card>

      {/* Newly Discovered Active Courses */}
      {autoStatus && autoStatus.discoveredCourses.length > 0 && (
        <DiscoveredCoursesStrip
          discoveredCourses={autoStatus.discoveredCourses}
          compact={isDrawer}
          onBeforeOpenModal={() => setSyncDrawerOpen(false)}
        />
      )}

      {/* Calm Two-Section Sync Ledger: "Needs attention" vs Collapsible "Skipped & notes" */}
      {visibleWarnings.length > 0 && (
        <Card
          data-testid="sync-warnings-card"
          className={cn(
            "overflow-hidden",
            hasActionableWarnings && "border-[var(--status-warning-border)]",
          )}
        >
          {hasActionableWarnings ? (
            <Collapsible open={warningsOpen} onOpenChange={setWarningsOpen}>
              <div className="flex items-center justify-between gap-2 pr-2.5 bg-[var(--surface-sunken)]/45">
                <CollapsibleTrigger asChild>
                  <button
                    type="button"
                    className="flex-1 min-w-0 flex items-center justify-between gap-2 px-3.5 py-2.5 text-left text-xs font-semibold text-foreground hover:bg-[var(--surface-hover)] cursor-pointer transition-[background-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
                  >
                    <span className="inline-flex items-center gap-2 min-w-0">
                      <AlertTriangle
                        className="size-3.5 shrink-0 text-[var(--status-warning)]"
                        aria-hidden="true"
                      />
                      <span className="truncate tabular-nums">
                        Needs attention ({actionableWarnings.length})
                        {hasInformationalNotes && (
                          <span className="font-normal text-muted-foreground">
                            {" "}
                            · {plural(informationalNotes.length, "note")}
                          </span>
                        )}
                      </span>
                    </span>
                    {warningsOpen ? (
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
                  </button>
                </CollapsibleTrigger>

                <div className="flex items-center gap-1 shrink-0">
                  {canRetryFailed && (
                    <Button
                      size="xs"
                      variant="outline"
                      data-testid="sync-retry-failed-button"
                      disabled={starting}
                      onClick={() => void handleRetryFailed()}
                    >
                      <RotateCcw className="size-3" />
                      Retry failed
                    </Button>
                  )}
                  <button
                    type="button"
                    onClick={dismissWarnings}
                    aria-label="Dismiss sync warnings"
                    className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] cursor-pointer shrink-0 transition-[background-color,color] duration-[var(--duration-fast)]"
                  >
                    <X className="size-3.5" aria-hidden="true" />
                    <span>Dismiss</span>
                  </button>
                </div>
              </div>

              <CollapsibleContent>
                <ul
                  data-testid="sync-actionable-warnings"
                  className="divide-y divide-border border-t border-border list-none m-0 p-0"
                >
                  {actionableWarnings.map((w, idx) => {
                    const stageLabel = formatWarningStageLabel(
                      w.stage,
                      w.message,
                    );
                    const recoveryHint = getWarningRecoveryHint(w.message);
                    return (
                      <li
                        key={`${w.runId}-issue-${idx}`}
                        className="px-3.5 py-2.5 flex items-start justify-between gap-3"
                      >
                        <div className="min-w-0 flex-1 space-y-0.5">
                          <p className="text-[13.5px] text-foreground leading-snug">
                            {w.message}
                          </p>
                          {recoveryHint && (
                            <p className="text-xs text-muted-foreground leading-snug">
                              {recoveryHint}
                            </p>
                          )}
                        </div>
                        <span className="text-xs text-muted-foreground tabular-nums shrink-0 pt-0.5">
                          {stageLabel}
                        </span>
                      </li>
                    );
                  })}
                </ul>

                {hasInformationalNotes && (
                  <div
                    data-testid="sync-informational-notes"
                    className="border-t border-border bg-[var(--surface-sunken)]/35"
                  >
                    <Collapsible
                      open={infoNotesOpen}
                      onOpenChange={setInfoNotesOpen}
                    >
                      <CollapsibleTrigger asChild>
                        <button
                          type="button"
                          className="w-full px-3.5 py-2 flex items-center justify-between gap-2 text-xs text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)]"
                        >
                          <span className="inline-flex items-center gap-1.5 min-w-0">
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
                            <span className="truncate font-medium tabular-nums">
                              Skipped &amp; notes ({informationalNotes.length})
                            </span>
                          </span>
                          <span className="text-xs text-muted-foreground/80 shrink-0">
                            {infoNotesOpen ? "Hide" : "Show"}
                          </span>
                        </button>
                      </CollapsibleTrigger>
                      <CollapsibleContent>
                        <ul className="divide-y divide-border/70 border-t border-border/70 list-none m-0 p-0 max-h-56 overflow-y-auto">
                          {informationalNotes.map((w, idx) => (
                            <li
                              key={`${w.runId}-note-${idx}`}
                              className="px-3.5 py-2 text-xs text-muted-foreground flex items-start justify-between gap-3"
                            >
                              <span className="min-w-0 flex-1 leading-relaxed">
                                {w.message}
                              </span>
                              <span className="tabular-nums text-muted-foreground/80 shrink-0">
                                {formatWarningStageLabel(w.stage, w.message)}
                              </span>
                            </li>
                          ))}
                        </ul>
                      </CollapsibleContent>
                    </Collapsible>
                  </div>
                )}
              </CollapsibleContent>
            </Collapsible>
          ) : (
            <div data-testid="sync-informational-notes">
              <Collapsible open={infoNotesOpen} onOpenChange={setInfoNotesOpen}>
                <div className="flex items-center justify-between gap-2 pr-2.5 bg-[var(--surface-sunken)]/35">
                  <CollapsibleTrigger asChild>
                    <button
                      type="button"
                      className="flex-1 min-w-0 flex items-center justify-between gap-2 px-3.5 py-2.5 text-left text-xs text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] cursor-pointer transition-[background-color,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
                    >
                      <span className="inline-flex items-center gap-2 min-w-0">
                        <Info
                          className="size-3.5 shrink-0 text-muted-foreground"
                          aria-hidden="true"
                        />
                        <span className="truncate font-medium text-foreground tabular-nums">
                          Skipped &amp; notes ({informationalNotes.length})
                        </span>
                        {!isDrawer && (
                          <span className="truncate text-muted-foreground">
                            · Automatic Canvas fallbacks
                          </span>
                        )}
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
                  <button
                    type="button"
                    onClick={dismissWarnings}
                    aria-label="Dismiss sync warnings"
                    className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] cursor-pointer shrink-0 transition-[background-color,color] duration-[var(--duration-fast)]"
                  >
                    <X className="size-3.5" aria-hidden="true" />
                    <span>Dismiss</span>
                  </button>
                </div>
                <CollapsibleContent>
                  <ul className="divide-y divide-border/70 border-t border-border/70 list-none m-0 p-0 max-h-56 overflow-y-auto">
                    {informationalNotes.map((w, idx) => (
                      <li
                        key={`${w.runId}-note-${idx}`}
                        className="px-3.5 py-2.5 text-xs text-muted-foreground flex items-start justify-between gap-3"
                      >
                        <span className="min-w-0 flex-1 leading-relaxed">
                          {w.message}
                        </span>
                        <span className="tabular-nums text-muted-foreground/80 shrink-0">
                          {formatWarningStageLabel(w.stage, w.message)}
                        </span>
                      </li>
                    ))}
                  </ul>
                </CollapsibleContent>
              </Collapsible>
            </div>
          )}
        </Card>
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
            <div className="p-3.5 space-y-3">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex items-start gap-2 min-w-0 flex-1">
                  <span aria-hidden="true" className="mt-0.5 shrink-0">
                    {isExternalRunning ? (
                      <RefreshCw className="size-4 text-primary motion-safe:animate-spin" />
                    ) : externalSnapshot.status === "completed" ? (
                      <CheckCircle2 className="size-4 text-[var(--status-success)]" />
                    ) : externalSnapshot.status === "failed" ? (
                      <AlertTriangle className="size-4 text-[var(--status-error)]" />
                    ) : externalSnapshot.status === "partial" ||
                      externalSnapshot.status === "paused_auth" ? (
                      <AlertTriangle className="size-4 text-[var(--status-warning)]" />
                    ) : (
                      <ExternalPlatformIcon
                        platform={externalSnapshot.platform}
                        className="size-4 text-muted-foreground"
                      />
                    )}
                  </span>

                  <div className="min-w-0 flex-1 space-y-0.5">
                    <h3 className="text-[13.5px] font-semibold leading-snug tracking-[-0.01em] text-foreground truncate">
                      {externalRunHeading(externalSnapshot)}
                    </h3>
                    {isExternalRunning && externalSnapshot.activeCourseName && (
                      <p
                        className="text-xs text-muted-foreground truncate"
                        title={externalSnapshot.activeCourseName}
                      >
                        {externalSnapshot.activeCourseName}
                      </p>
                    )}
                    {(externalSnapshot.message ||
                      externalSnapshot.activeItemLabel) && (
                      <p className="text-xs text-muted-foreground leading-snug line-clamp-2">
                        {externalSnapshot.message ??
                          externalSnapshot.activeItemLabel}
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
                <ul className="space-y-1 pt-2 border-t border-border/70 list-none m-0 p-0">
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

      {/* Per-Course Ledger (with multi-account Institution Filter) */}
      {(allLedgerRows.length > 0 || institutionLookup.hasMultiple) && (
        <section
          className="space-y-2"
          aria-labelledby="sync-course-status-heading"
        >
          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5 px-0.5">
            <div className="flex items-baseline gap-2 min-w-0">
              <h3
                id="sync-course-status-heading"
                className="text-[13.5px] font-semibold tracking-[-0.01em] text-foreground"
              >
                Courses
              </h3>
              {queueSummary && (
                <span className="text-xs text-muted-foreground tabular-nums truncate">
                  {queueSummary}
                </span>
              )}
            </div>

            {institutionLookup.hasMultiple && (
              <FilterPills
                options={institutionFilterOptions}
                value={effectiveInstitutionFilter}
                onChange={setInstitutionFilter}
                ariaLabel="Filter by institution"
                size="sm"
              />
            )}
          </div>

          {filteredLedgerRows.length === 0 ? (
            <Card
              data-testid="sync-institution-empty"
              className="px-4 py-5 flex flex-wrap items-center justify-between gap-3"
            >
              <div className="min-w-0 space-y-0.5">
                <p className="text-[13.5px] font-medium text-foreground">
                  No courses synced for{" "}
                  {institutionLookup.byAccountId.get(
                    effectiveInstitutionFilter,
                  ) ?? "this institution"}{" "}
                  yet
                </p>
                <p className="text-xs text-muted-foreground">
                  Select courses from Canvas or switch back to all institutions.
                </p>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => setInstitutionFilter("all")}
                >
                  Show all
                </Button>
                <Button
                  size="xs"
                  variant="outline"
                  onClick={() => {
                    setSyncDrawerOpen(false);
                    openAddCoursesModal(effectiveInstitutionFilter);
                  }}
                >
                  <Plus className="size-3" />
                  Add courses
                </Button>
              </div>
            </Card>
          ) : (
            <Card className="divide-y divide-border overflow-hidden">
              {filteredLedgerRows.map((c) => {
                const open = expandedCourses.has(c.courseId);
                const isActiveRow = c.syncStatus === "syncing";
                const isPendingRow = c.syncStatus === "pending";
                const isErrorRow = c.syncStatus === "error";
                const hasActionableCourseIssue =
                  isErrorRow ||
                  (c.syncStatus === "partial" &&
                    c.warnings.some((w) => !isInformationalSyncNote(w)));

                const localCourse = courseMetadataLookups.localLookup.get(
                  c.courseId,
                );
                const instId = resolveRowInstitutionId(c);
                const rowAccount = instId ? accountById.get(instId) : undefined;
                const isRowAuthExpired =
                  rowAccount?.sessionState === "expired" ||
                  (snapshot.status === "paused_auth" &&
                    snapshot.activeCourseId === c.courseId);

                const display = resolveCourseDisplay(
                  c,
                  courseMetadataLookups.localLookup,
                  courseMetadataLookups.remoteLookup,
                );
                const instName =
                  c.institutionName ??
                  (instId
                    ? institutionLookup.byAccountId.get(instId)
                    : undefined) ??
                  institutionLookup.byCourseId.get(c.courseId);
                const countsText = formatCourseCounts(c);
                const stageLabel = isActiveRow
                  ? formatSyncStage(c.stage)
                  : null;
                const showInst =
                  institutionLookup.hasMultiple && Boolean(instName);
                const hasMetaLine = Boolean(
                  display.code || stageLabel || countsText || showInst,
                );

                const dotClass = isActiveRow
                  ? "bg-primary motion-safe:animate-pulse"
                  : isErrorRow
                    ? "bg-[var(--status-error)]"
                    : isRowAuthExpired || hasActionableCourseIssue
                      ? "bg-[var(--status-warning)]"
                      : isPendingRow
                        ? "bg-muted-foreground/35"
                        : "bg-[var(--status-success)]";

                const rightTimeText = localCourse?.lastSyncedAt
                  ? formatRelativeTime(localCourse.lastSyncedAt)
                  : isPendingRow
                    ? "Queued"
                    : countsText
                      ? `${c.filesDownloaded + c.articlesArchived + c.bookmarksSaved} saved`
                      : "Synced";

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
                        <div className="flex items-start gap-2.5 min-w-0 flex-1">
                          <span
                            aria-hidden="true"
                            className={cn(
                              "size-2 rounded-full mt-[6px] shrink-0",
                              dotClass,
                            )}
                          />
                          <div className="min-w-0 flex-1 space-y-0.5">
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
                              <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground min-w-0">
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
                                  <>
                                    {(display.code ||
                                      stageLabel ||
                                      countsText) && (
                                      <span aria-hidden="true">·</span>
                                    )}
                                    <span
                                      data-testid="sync-institution-badge"
                                      title={instName}
                                      className="truncate max-w-full text-muted-foreground"
                                    >
                                      {instName}
                                    </span>
                                  </>
                                )}
                              </div>
                            )}
                          </div>
                        </div>

                        <div className="shrink-0 flex items-center gap-1.5 pt-0.5">
                          {isActiveRow ? (
                            <Badge variant="info">Syncing</Badge>
                          ) : isErrorRow ? (
                            <Badge variant="destructive">Failed</Badge>
                          ) : isRowAuthExpired ? (
                            <Badge variant="warning">Sign-in needed</Badge>
                          ) : (
                            <span className="text-xs text-muted-foreground tabular-nums">
                              {rightTimeText}
                            </span>
                          )}
                          {open ? (
                            <ChevronDown
                              className="size-3.5 text-muted-foreground/70 shrink-0"
                              aria-hidden="true"
                            />
                          ) : (
                            <ChevronRight
                              className="size-3.5 text-muted-foreground/70 shrink-0"
                              aria-hidden="true"
                            />
                          )}
                        </div>
                      </button>
                    </CollapsibleTrigger>

                    <CollapsibleContent>
                      <div className="pl-8 pr-4 py-2.5 border-t border-border/70 bg-[var(--surface-sunken)]/45 text-xs text-muted-foreground space-y-1.5">
                        {c.message && (
                          <p className="text-[13.5px] text-foreground leading-snug">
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
                                    className="size-3.5 shrink-0 mt-0.5 text-muted-foreground"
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
          )}
        </section>
      )}

      {/* Collapsible Course Sync Scope (Full Sync Center page only; omitted in narrow 460px drawer) */}
      {!isDrawer && courses.length > 0 && (
        <Card data-testid="sync-course-scope-card" className="overflow-hidden">
          <Collapsible
            open={scopeSectionOpen}
            onOpenChange={setScopeSectionOpen}
          >
            <CollapsibleTrigger asChild>
              <button
                type="button"
                className="w-full px-4 py-3 flex items-center justify-between gap-3 text-left hover:bg-[var(--surface-hover)] cursor-pointer transition-[background-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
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
                          <span className="text-[13.5px] font-semibold text-foreground shrink-0">
                            {display.shortCode}
                          </span>
                          <span className="text-[13.5px] text-foreground/90 truncate">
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

      {/* External Platforms Row / Deck (quiet & compact when empty or inside narrow 460px drawer) */}
      <Card
        data-testid="sync-external-platforms-card"
        className="overflow-hidden"
      >
        {externalAccounts.length === 0 ? (
          <div className="px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5 bg-[var(--surface-sunken)]/25">
            <div className="min-w-0 flex items-center gap-2 text-xs text-muted-foreground">
              <FileCheck2
                className="size-3.5 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
              <span className="truncate">
                <strong className="font-medium text-foreground">
                  External platforms
                </strong>
                {isDrawer
                  ? " · Gradescope not connected"
                  : " · Connect Gradescope for graded PDFs and rubrics"}
              </span>
            </div>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => {
                setSyncDrawerOpen(false);
                openSettings("integrations");
              }}
            >
              <Settings2 className="size-3" />
              {isDrawer ? "Connect" : "Connect Platforms"}
            </Button>
          </div>
        ) : isDrawer ? (
          <Collapsible
            open={drawerExternalOpen}
            onOpenChange={setDrawerExternalOpen}
          >
            <div className="px-3.5 py-2.5 flex items-center justify-between gap-2">
              <CollapsibleTrigger asChild>
                <button
                  type="button"
                  className="min-w-0 flex-1 flex items-center gap-2 text-left cursor-pointer"
                >
                  {drawerExternalOpen ? (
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
                  <span className="text-[13.5px] font-semibold text-foreground truncate">
                    External platforms
                  </span>
                  <span className="text-xs text-muted-foreground tabular-nums shrink-0">
                    · {activeExternalAccounts.length} active
                  </span>
                </button>
              </CollapsibleTrigger>
              {activeExternalAccounts.length > 0 && (
                <Button
                  size="xs"
                  variant="secondary"
                  disabled={isExternalRunning || startingExternalSync}
                  onClick={() =>
                    void startExternalSync(
                      activeExternalAccounts.length === 1
                        ? { accountId: activeExternalAccounts[0].id }
                        : undefined,
                      activeExternalAccounts.length === 1
                        ? activeExternalAccounts[0].displayName
                        : "external platforms",
                    )
                  }
                >
                  <RefreshCw
                    className={cn(
                      "size-3",
                      (isExternalRunning || startingExternalSync) &&
                        "motion-safe:animate-spin",
                    )}
                  />
                  {isExternalRunning ? "Syncing…" : "Sync"}
                </Button>
              )}
            </div>
            <CollapsibleContent>
              <div className="border-t border-border/70 divide-y divide-border/70">
                {externalAccounts.map((account) => {
                  const active = isExternalAccountActive(account);
                  const accountLinks = linksByAccount.get(account.id);
                  const linkedCount = accountLinks
                    ? accountLinks.filter((l) => l.syncEnabled).length
                    : account.linkedCoursesCount;
                  return (
                    <div
                      key={account.id}
                      data-testid={`sync-external-account-${account.id}`}
                      className="px-3.5 py-2 flex items-center justify-between gap-2 text-xs"
                    >
                      <div className="min-w-0 flex items-center gap-2">
                        <span
                          aria-hidden="true"
                          className={cn(
                            "size-2 rounded-full shrink-0",
                            externalAccountDotClass(account),
                          )}
                        />
                        <span className="font-medium text-foreground truncate">
                          {account.displayName}
                        </span>
                        <span className="text-muted-foreground tabular-nums shrink-0">
                          · {plural(linkedCount, "course")}
                        </span>
                      </div>
                      <Button
                        size="xs"
                        variant="ghost"
                        disabled={!active}
                        onClick={() => {
                          setSyncDrawerOpen(false);
                          openExternalMappingModal(account.id);
                        }}
                      >
                        Map Courses
                      </Button>
                    </div>
                  );
                })}
              </div>
            </CollapsibleContent>
          </Collapsible>
        ) : (
          <>
            <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-3 border-b border-border/70">
              <div className="min-w-0 flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
                <h3 className="text-[13.5px] font-semibold leading-snug tracking-[-0.01em] text-foreground">
                  External platforms
                </h3>
                <span className="text-xs text-muted-foreground">
                  Gradescope graded PDFs, rubrics, and autograder output
                </span>
              </div>
              {activeExternalAccounts.length > 1 && (
                <Button
                  size="xs"
                  variant="outline"
                  disabled={isExternalRunning || startingExternalSync}
                  onClick={() =>
                    void startExternalSync(undefined, "external platforms")
                  }
                >
                  <RefreshCw
                    className={cn(
                      "size-3",
                      (isExternalRunning || startingExternalSync) &&
                        "motion-safe:animate-spin",
                    )}
                  />
                  Sync All External
                </Button>
              )}
            </div>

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

                return (
                  <div
                    key={account.id}
                    data-testid={`sync-external-account-${account.id}`}
                    className="px-4 py-2.5 flex flex-col @[460px]:flex-row @[460px]:items-center justify-between gap-2.5 bg-card min-w-0"
                  >
                    <div className="flex items-center gap-2.5 min-w-0 flex-1">
                      <span
                        aria-hidden="true"
                        className={cn(
                          "size-2 rounded-full shrink-0",
                          externalAccountDotClass(account),
                        )}
                      />

                      <div className="min-w-0 flex-1 space-y-0.5">
                        <p className="text-[13.5px] font-medium text-foreground truncate">
                          {account.displayName}
                        </p>
                        <p className="text-xs text-muted-foreground truncate tabular-nums">
                          {!active
                            ? account.sessionExpired
                              ? "Session expired · Reconnect in Settings"
                              : "Disconnected"
                            : `${plural(linkedCount, "course")} enabled${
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
          </>
        )}
      </Card>
    </div>
  );
}

export function SyncView() {
  return (
    <div className="px-5 @xl:px-6 @4xl:px-8 pb-10 pt-2 max-w-4xl mx-auto space-y-5">
      <header className="space-y-1">
        <h1 className="text-[24px] font-semibold leading-tight tracking-[-0.025em] text-foreground">
          Sync Center
        </h1>
        <p className="text-[13.5px] text-muted-foreground">
          Read-only incremental sync across Canvas and connected platforms,
          running quietly in the background.
        </p>
      </header>
      <SyncCenterContent variant="page" />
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
      <div className="w-full max-w-[460px] h-full bg-background border-l border-border shadow-[0_16px_48px_-12px_rgba(17,22,35,0.28)] dark:shadow-[0_16px_48px_-12px_rgba(0,0,0,0.65)] flex flex-col motion-safe:animate-in motion-safe:slide-in-from-right duration-200 ease-[var(--ease-out-quart)]">
        <div className="px-4 py-3 border-b border-border flex items-center justify-between gap-3 shrink-0">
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
        <div className="flex-1 overflow-y-auto p-3.5">
          <SyncCenterContent variant="drawer" />
        </div>
      </div>
    </div>
  );
}
