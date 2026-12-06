import { useEffect, useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookOpen,
  Briefcase,
  Building2,
  FileText,
  Globe,
  MessageSquare,
  Plus,
  RefreshCw,
  Search,
} from "lucide-react";
import { ipc } from "../../lib/ipc";
import type { CanvasAccount, CourseSummary } from "../../lib/types";
import { formatRelativeTime } from "../../lib/aurora";
import { formatShortcut } from "../../lib/platform";
import {
  formatAutoSyncCadence,
  formatUpcomingRelativeTime,
} from "../../lib/format";
import {
  formatCourseDisplay,
  partitionCoursesForHome,
} from "../../lib/course-display";
import { formatTermTooltip, groupCoursesByTerm } from "../../lib/term";
import { useSyncStore } from "../../stores/sync-store";
import { type InspectorTarget, useUiStore } from "../../stores/ui-store";
import { Button, EmptyState, FilterPills, Skeleton } from "../ui";
import { DiscoveredCoursesStrip } from "../sync/DiscoveredCoursesStrip";
import { ArchiveCourseLedger } from "./ArchiveCourseLedger";
import { CourseCard } from "./CourseCard";

function plural(
  count: number,
  singular: string,
  pluralLabel = `${singular}s`,
): string {
  return count === 1 ? singular : pluralLabel;
}

function latestTimestamp(
  values: ReadonlyArray<string | null | undefined>,
): string | null {
  let best: string | null = null;
  let bestMs = -Infinity;
  for (const raw of values) {
    if (!raw) continue;
    const ms = Date.parse(raw);
    if (Number.isFinite(ms)) {
      if (ms > bestMs) {
        bestMs = ms;
        best = raw;
      }
    } else if (best === null || raw > best) {
      best = raw;
    }
  }
  return best;
}

function renderRecentIcon(target: InspectorTarget) {
  if (target.kind === "linked_resource") {
    return (
      <Globe
        className="size-4 shrink-0 text-muted-foreground"
        aria-hidden="true"
      />
    );
  }
  if (target.kind === "assignment" || target.kind === "submission_attachment") {
    return (
      <Briefcase
        className="size-4 shrink-0 text-muted-foreground"
        aria-hidden="true"
      />
    );
  }
  if (target.kind === "post") {
    return (
      <MessageSquare
        className="size-4 shrink-0 text-muted-foreground"
        aria-hidden="true"
      />
    );
  }
  return (
    <FileText
      className="size-4 shrink-0 text-muted-foreground"
      aria-hidden="true"
    />
  );
}

const QUICK_SCOPE_LINK_CLASS =
  "text-[13.5px] font-medium text-secondary-foreground hover:text-primary cursor-pointer rounded-xs outline-none focus-visible:ring-2 focus-visible:ring-ring/40 transition-colors duration-150 ease-[var(--ease-out-quart)]";

export function HomeDashboard() {
  const openCourse = useUiStore((s) => s.openCourse);
  const openInspector = useUiStore((s) => s.openInspector);
  const openCommandPalette = useUiStore((s) => s.openCommandPalette);
  const setSyncDrawerOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const openAddAccountModal = useUiStore((s) => s.openAddAccountModal);
  const openSettings = useUiStore((s) => s.openSettings);
  const selectedInstitutionId = useUiStore((s) => s.selectedInstitutionId);
  const setSelectedInstitutionId = useUiStore(
    (s) => s.setSelectedInstitutionId,
  );
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const recentOpened = useUiStore((s) => s.recentOpened);
  const clearRecentOpened = useUiStore((s) => s.clearRecentOpened);
  const pruneRecentOpened = useUiStore((s) => s.pruneRecentOpened);
  const archiveViewMode = useUiStore((s) => s.archiveViewMode);
  const setArchiveViewMode = useUiStore((s) => s.setArchiveViewMode);

  const isSyncRunning = useSyncStore((s) => s.snapshot.status === "running");
  const autoStatus = useSyncStore((s) => s.autoStatus);

  const { data: dashboard, isLoading } = useQuery({
    queryKey: ["dashboard"],
    queryFn: () => ipc.libraryGetDashboard(),
  });

  const { data: accounts = [] } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
  });

  const allCourses = useMemo(
    () => dashboard?.courses ?? [],
    [dashboard?.courses],
  );

  useEffect(() => {
    if (!dashboard) return;
    const validCourseIds = new Set(dashboard.courses.map((c) => c.id));
    pruneRecentOpened(validCourseIds);
  }, [dashboard, pruneRecentOpened]);

  const courseById = useMemo(() => {
    const map = new Map<number, CourseSummary>();
    for (const c of allCourses) {
      map.set(c.id, c);
    }
    return map;
  }, [allCourses]);

  const expiredAccounts = useMemo(
    () => accounts.filter((a) => a.sessionState === "expired"),
    [accounts],
  );

  const institutionMeta = useMemo(() => {
    const names = new Map<string, string>();
    for (const a of accounts) {
      names.set(a.id, a.displayName);
    }
    for (const c of allCourses) {
      if (!names.has(c.institutionId)) {
        names.set(c.institutionId, c.institutionName ?? c.institutionId);
      }
    }
    const list = Array.from(names.entries()).map(([id, name]) => ({
      id,
      name,
      count: allCourses.filter((c) => c.institutionId === id).length,
    }));
    return { names, list, hasMultiple: list.length > 1 };
  }, [accounts, allCourses]);

  const effectiveInstitutionFilter =
    selectedInstitutionId &&
    selectedInstitutionId !== "all" &&
    institutionMeta.names.has(selectedInstitutionId)
      ? selectedInstitutionId
      : "all";

  const scopedCourses = useMemo(
    () =>
      effectiveInstitutionFilter === "all"
        ? allCourses
        : allCourses.filter(
            (c) => c.institutionId === effectiveInstitutionFilter,
          ),
    [allCourses, effectiveInstitutionFilter],
  );

  const { activeCourses, pastCourses } = useMemo(
    () => partitionCoursesForHome(scopedCourses, allCourses),
    [scopedCourses, allCourses],
  );

  const activeTermGroups = useMemo(
    () => groupCoursesByTerm(activeCourses, termDisplayStyle),
    [activeCourses, termDisplayStyle],
  );

  const pastTermGroups = useMemo(
    () => groupCoursesByTerm(pastCourses, termDisplayStyle),
    [pastCourses, termDisplayStyle],
  );

  const visibleRecentOpened = useMemo(() => {
    return recentOpened
      .map((entry) => {
        const course = courseById.get(entry.courseId);
        if (!course) return null;
        if (
          effectiveInstitutionFilter !== "all" &&
          course.institutionId !== effectiveInstitutionFilter
        ) {
          return null;
        }
        const display = formatCourseDisplay(course);
        return {
          entry,
          shortCode: entry.courseCode
            ? formatCourseDisplay({
                courseCode: entry.courseCode,
                name: course.name,
              }).shortCode
            : display.shortCode,
          courseTooltip: display.fullTooltip,
        };
      })
      .filter((item): item is NonNullable<typeof item> => item !== null)
      .slice(0, 4);
  }, [recentOpened, courseById, effectiveInstitutionFilter]);

  const viewingDemoVault = useMemo(() => {
    if (accounts.length === 0) return false;
    if (effectiveInstitutionFilter !== "all") {
      const selected = accounts.find(
        (a) => a.id === effectiveInstitutionFilter,
      );
      return selected?.authMethod === "demo";
    }
    return accounts.every((a) => a.authMethod === "demo");
  }, [accounts, effectiveInstitutionFilter]);

  function handleReconnect(account: CanvasAccount) {
    openAddAccountModal({
      mode: "reconnect",
      accountId: account.id,
      defaultBaseUrl: account.baseUrl,
      defaultMethod: account.authMethod === "pat" ? "pat" : "sso",
      returnToAddCourses: false,
    });
  }

  if (isLoading) {
    return (
      <div className="px-5 @xl:px-6 @4xl:px-8 pb-8 pt-2 space-y-6 max-w-6xl mx-auto">
        <div className="flex items-end justify-between gap-4">
          <div className="space-y-2">
            <Skeleton className="h-8 w-40" />
            <Skeleton className="h-4 w-96 max-w-full" />
          </div>
          <Skeleton className="h-8.5 w-32 rounded-lg" />
        </div>
        <Skeleton className="h-11 w-full rounded-xl" />
        <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-3.5">
          <Skeleton className="h-36 rounded-xl" />
          <Skeleton className="h-36 rounded-xl" />
        </div>
      </div>
    );
  }

  const allCoursesCount = allCourses.length;
  const archivedCount = scopedCourses.filter(
    (c) => c.syncStatus === "synced" || c.syncStatus === "partial",
  ).length;
  const pendingCount = scopedCourses.length - archivedCount;
  const readingsCount = scopedCourses.reduce(
    (sum, c) => sum + c.filesCount + c.linkedResourcesCount,
    0,
  );
  const submissionsCount = scopedCourses.reduce(
    (sum, c) => sum + c.submissionsCount,
    0,
  );
  const scopedLastSyncedAt =
    effectiveInstitutionFilter === "all"
      ? (dashboard?.lastSyncedAt ?? null)
      : latestTimestamp(scopedCourses.map((c) => c.lastSyncedAt));

  const institutionOptions = [
    { id: "all", label: `All Accounts (${allCoursesCount})` },
    ...institutionMeta.list.map((inst) => ({
      id: inst.id,
      label: `${inst.name} (${inst.count})`,
      title: inst.name,
    })),
  ];

  const syncStatusAriaLabel = isSyncRunning
    ? "Open Sync Center: syncing archive"
    : scopedLastSyncedAt
      ? `Open Sync Center: synced ${formatRelativeTime(scopedLastSyncedAt)}`
      : "Open Sync Center";

  const autoSyncTooltip = autoStatus
    ? autoStatus.enabled && autoStatus.cadence !== "off"
      ? `Auto-sync: ${formatAutoSyncCadence(autoStatus.cadence, true)}${
          autoStatus.nextAutoSyncAt
            ? ` · Next check ${formatUpcomingRelativeTime(autoStatus.nextAutoSyncAt) ?? "scheduled"}`
            : ""
        }`
      : "Auto-sync: Off"
    : undefined;

  return (
    <div className="px-5 @xl:px-6 @4xl:px-8 pb-10 pt-2 space-y-7 max-w-6xl mx-auto">
      {/* Masthead + Vault Search & Scope Workbench */}
      <div className="space-y-5">
        <header className="flex flex-wrap items-end justify-between gap-x-6 gap-y-3">
          <div className="min-w-0 space-y-1.5">
            <div className="flex flex-wrap items-center gap-2.5">
              <h1 className="text-[26px] @xl:text-[28px] font-semibold leading-[1.15] tracking-[-0.03em] text-foreground">
                Your Vault
              </h1>
              {viewingDemoVault && (
                <div
                  data-testid="demo-vault-indicator"
                  className="inline-flex items-center gap-1.5 text-[13.5px] text-muted-foreground"
                >
                  <span
                    aria-hidden="true"
                    className="size-1.5 rounded-full bg-primary/80 shrink-0"
                  />
                  <span className="font-medium text-secondary-foreground">
                    Demo Vault
                  </span>
                  <span aria-hidden="true" className="text-muted-foreground/50">
                    ·
                  </span>
                  <button
                    type="button"
                    onClick={() => openSettings("accounts")}
                    className="font-medium text-primary hover:underline underline-offset-4 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-xs transition-colors duration-150"
                  >
                    Connect Canvas
                  </button>
                </div>
              )}
            </div>
            <p
              aria-label="Archive summary"
              className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[13.5px] tabular-nums text-muted-foreground"
            >
              <span>
                <span className="font-semibold text-foreground">
                  {archivedCount}
                </span>{" "}
                {plural(archivedCount, "course")} archived
              </span>
              {pendingCount > 0 && (
                <>
                  <span aria-hidden="true">·</span>
                  <span>{pendingCount} pending sync</span>
                </>
              )}
              <span aria-hidden="true">·</span>
              <span>
                <span className="font-semibold text-foreground">
                  {readingsCount}
                </span>{" "}
                {plural(readingsCount, "reading")}
              </span>
              <span aria-hidden="true">·</span>
              <span>
                <span className="font-semibold text-foreground">
                  {submissionsCount}
                </span>{" "}
                {plural(submissionsCount, "submission")}
              </span>
              <span aria-hidden="true" className="hidden @[460px]:inline">
                ·
              </span>
              <span className="basis-full @[460px]:basis-auto">
                <button
                  type="button"
                  onClick={() => setSyncDrawerOpen(true)}
                  aria-label={syncStatusAriaLabel}
                  title={autoSyncTooltip}
                  className="inline-flex items-center gap-1.5 text-[13.5px] text-muted-foreground hover:text-foreground underline-offset-4 hover:underline cursor-pointer rounded-xs outline-none focus-visible:ring-2 focus-visible:ring-ring/40 transition-colors duration-150 ease-[var(--ease-out-quart)]"
                >
                  {isSyncRunning ? (
                    <>
                      <RefreshCw
                        className="size-3.5 animate-spin text-primary"
                        aria-hidden="true"
                      />
                      <span>Syncing archive…</span>
                    </>
                  ) : scopedLastSyncedAt ? (
                    <span>Synced {formatRelativeTime(scopedLastSyncedAt)}</span>
                  ) : (
                    <span>Open sync center</span>
                  )}
                </button>
              </span>
            </p>
          </div>

          <div className="flex shrink-0 items-center">
            <Button
              variant="default"
              onClick={() =>
                openAddCoursesModal(
                  effectiveInstitutionFilter !== "all"
                    ? effectiveInstitutionFilter
                    : null,
                )
              }
            >
              <Plus className="size-3.5" aria-hidden="true" />
              Add Courses
            </Button>
          </div>
        </header>

        {/* Vault Search & Scope Workbench */}
        <section aria-label="Vault search and scope" className="space-y-3">
          <button
            type="button"
            data-testid="home-search-trigger"
            aria-keyshortcuts="Meta+K Control+K"
            onClick={() => openCommandPalette("all")}
            className="w-full h-10.5 px-3.5 rounded-xl border border-border bg-card flex items-center justify-between gap-3 text-left cursor-pointer transition-[background-color,border-color] duration-150 ease-[var(--ease-out-quart)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-hover)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/40"
          >
            <span className="flex min-w-0 items-center gap-2.5">
              <Search
                className="size-4 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
              <span className="truncate text-[13.5px] text-muted-foreground">
                {readingsCount > 0 || submissionsCount > 0
                  ? `Search across ${readingsCount} ${plural(readingsCount, "reading")}, syllabi, slides, and ${submissionsCount} ${plural(submissionsCount, "submission")}…`
                  : "Search courses, readings, pages, and submissions…"}
              </span>
            </span>
            <kbd
              aria-hidden="true"
              className="shrink-0 rounded-md border border-border bg-[var(--surface-sunken)] px-2 py-0.5 text-[13px] font-sans font-medium text-muted-foreground"
            >
              {formatShortcut("K")}
            </kbd>
          </button>

          {allCoursesCount > 0 && (
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 text-[13.5px]">
              <div
                role="group"
                aria-label="Quick search scopes"
                className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[13.5px]"
              >
                <span className="basis-full @[440px]:basis-auto text-muted-foreground">
                  Search in:
                </span>
                <span className="inline-flex flex-wrap items-center gap-x-1.5 gap-y-1">
                  <button
                    type="button"
                    onClick={() => openCommandPalette("files")}
                    className={QUICK_SCOPE_LINK_CLASS}
                  >
                    Readings &amp; files
                  </button>
                  <span aria-hidden="true" className="text-muted-foreground/60">
                    ·
                  </span>
                  <button
                    type="button"
                    onClick={() => openCommandPalette("my_work")}
                    className={QUICK_SCOPE_LINK_CLASS}
                  >
                    My submissions
                  </button>
                  <span aria-hidden="true" className="text-muted-foreground/60">
                    ·
                  </span>
                  <button
                    type="button"
                    onClick={() => openCommandPalette("pages")}
                    className={QUICK_SCOPE_LINK_CLASS}
                  >
                    Pages &amp; syllabi
                  </button>
                </span>
              </div>

              {institutionMeta.hasMultiple && (
                <FilterPills
                  aria-label="Filter courses by Canvas account"
                  options={institutionOptions}
                  value={effectiveInstitutionFilter}
                  onChange={setSelectedInstitutionId}
                  size="default"
                />
              )}
            </div>
          )}
        </section>
      </div>

      {/* Newly discovered active Canvas courses (completely hidden when none) */}
      {autoStatus && autoStatus.discoveredCourses.length > 0 && (
        <DiscoveredCoursesStrip
          discoveredCourses={autoStatus.discoveredCourses}
        />
      )}

      {/* Proactive expired-session banner */}
      {expiredAccounts.length > 0 && (
        <section
          role="status"
          aria-label="Expired Canvas sessions"
          data-testid="expired-account-banner"
          className="rounded-xl border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] divide-y divide-[var(--status-warning-border)]"
        >
          {expiredAccounts.map((account) => (
            <div
              key={account.id}
              className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
            >
              <div className="flex min-w-0 items-start gap-2.5">
                <AlertTriangle
                  className="mt-0.5 size-4 shrink-0 text-[var(--status-warning)]"
                  aria-hidden="true"
                />
                <div className="min-w-0">
                  <p className="text-[13.5px] font-medium text-foreground">
                    Your {account.displayName} session expired
                  </p>
                  <p className="text-[13.5px] text-muted-foreground">
                    Your archive is safe offline. Reconnect to keep syncing new
                    course material.
                  </p>
                </div>
              </div>
              <Button
                variant="outline"
                aria-label={
                  expiredAccounts.length > 1
                    ? `Reconnect ${account.displayName}`
                    : undefined
                }
                onClick={() => handleReconnect(account)}
              >
                <RefreshCw className="size-3.5" aria-hidden="true" />
                Reconnect
              </Button>
            </div>
          ))}
        </section>
      )}

      {/* Main course tiers & earned recents */}
      {allCoursesCount === 0 ? (
        <EmptyState
          icon={<BookOpen className="size-5" aria-hidden="true" />}
          title="No courses archived yet"
          description="Connect a school Canvas account and choose active or concluded courses to build your local archive."
          action={
            <div className="flex flex-wrap items-center justify-center gap-4">
              <Button variant="default" onClick={() => openAddCoursesModal()}>
                <Plus className="size-3.5" aria-hidden="true" />
                Add Courses
              </Button>
              <button
                type="button"
                onClick={() =>
                  openAddAccountModal({ mode: "add", returnToAddCourses: true })
                }
                className="text-[13.5px] font-medium text-secondary-foreground hover:text-foreground underline-offset-4 hover:underline cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-xs transition-colors duration-150"
              >
                Add Canvas Account
              </button>
            </div>
          }
        />
      ) : scopedCourses.length === 0 ? (
        <EmptyState
          icon={<Building2 className="size-5" aria-hidden="true" />}
          title="No archived courses for this account yet"
          description="Add courses from this Canvas account or switch back to all accounts."
          action={
            <div className="flex flex-wrap items-center justify-center gap-4">
              <Button
                variant="default"
                onClick={() => openAddCoursesModal(effectiveInstitutionFilter)}
              >
                <Plus className="size-3.5" aria-hidden="true" />
                Add Courses
              </Button>
              <button
                type="button"
                onClick={() => setSelectedInstitutionId("all")}
                className="text-[13.5px] font-medium text-secondary-foreground hover:text-foreground underline-offset-4 hover:underline cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-xs transition-colors duration-150"
              >
                Show every account
              </button>
            </div>
          }
        />
      ) : (
        <div className="space-y-8">
          {/* Active courses folios */}
          {activeCourses.length > 0 && (
            <section
              aria-labelledby="active-courses-heading"
              className="space-y-3.5"
            >
              <div className="flex flex-wrap items-baseline gap-2">
                <h2
                  id="active-courses-heading"
                  className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground"
                >
                  Active courses
                </h2>
                {activeTermGroups.length === 1 ? (
                  <span
                    title={formatTermTooltip(
                      activeTermGroups[0].label,
                      activeTermGroups[0].rawNames,
                    )}
                    className="text-[13.5px] text-muted-foreground"
                  >
                    · {activeTermGroups[0].label}
                  </span>
                ) : (
                  <span className="text-[13.5px] tabular-nums text-muted-foreground">
                    · {activeCourses.length}{" "}
                    {plural(activeCourses.length, "course")}
                  </span>
                )}
              </div>

              {activeTermGroups.length === 1 ? (
                <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-3.5">
                  {activeTermGroups[0].courses.map((course) => (
                    <CourseCard
                      key={course.id}
                      course={course}
                      institutionName={
                        institutionMeta.hasMultiple
                          ? (course.institutionName ??
                            institutionMeta.names.get(course.institutionId))
                          : undefined
                      }
                      onOpen={openCourse}
                    />
                  ))}
                </div>
              ) : (
                <div className="space-y-5">
                  {activeTermGroups.map((group) => (
                    <div key={group.label} className="space-y-2.5">
                      <h3
                        title={formatTermTooltip(group.label, group.rawNames)}
                        className="text-[13.5px] font-semibold text-secondary-foreground"
                      >
                        {group.label}
                      </h3>
                      <div className="grid grid-cols-1 @2xl:grid-cols-2 gap-3.5">
                        {group.courses.map((course) => (
                          <CourseCard
                            key={course.id}
                            course={course}
                            institutionName={
                              institutionMeta.hasMultiple
                                ? (course.institutionName ??
                                  institutionMeta.names.get(
                                    course.institutionId,
                                  ))
                                : undefined
                            }
                            onOpen={openCourse}
                          />
                        ))}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </section>
          )}

          {/* Earned Recently opened strip (hidden when empty) */}
          {visibleRecentOpened.length > 0 && (
            <section
              aria-labelledby="recently-opened-heading"
              data-testid="recently-opened-section"
              className="space-y-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <h2
                  id="recently-opened-heading"
                  className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground"
                >
                  Recently opened
                </h2>
                <button
                  type="button"
                  onClick={clearRecentOpened}
                  className="text-[13.5px] text-muted-foreground hover:text-foreground cursor-pointer rounded-xs outline-none focus-visible:ring-2 focus-visible:ring-ring/40 transition-colors duration-150 ease-[var(--ease-out-quart)]"
                >
                  Clear
                </button>
              </div>
              <div className="rounded-xl border border-border bg-card divide-y divide-border overflow-hidden">
                {visibleRecentOpened.map(
                  ({ entry, shortCode, courseTooltip }) => (
                    <button
                      key={entry.key}
                      type="button"
                      onClick={() => openInspector(entry.target)}
                      className="w-full flex items-center justify-between gap-3 px-4 py-2.5 text-left hover:bg-[var(--surface-hover)] cursor-pointer transition-colors duration-150 ease-[var(--ease-out-quart)] outline-none focus-visible:bg-[var(--surface-hover)] focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/40"
                    >
                      <span className="flex min-w-0 flex-1 items-center gap-2.5">
                        {renderRecentIcon(entry.target)}
                        <span
                          title={courseTooltip}
                          className="text-[13.5px] font-semibold text-foreground/85 shrink-0"
                        >
                          {shortCode}
                        </span>
                        <span className="text-[13.5px] font-medium text-foreground truncate">
                          {entry.title}
                        </span>
                      </span>
                      <span className="shrink-0 text-[13.5px] tabular-nums text-muted-foreground">
                        {entry.kindLabel} · {formatRelativeTime(entry.openedAt)}
                      </span>
                    </button>
                  ),
                )}
              </div>
            </section>
          )}

          {/* Past courses chronological archive ledger */}
          {pastTermGroups.length > 0 && (
            <ArchiveCourseLedger
              groups={pastTermGroups}
              totalPastCourses={pastCourses.length}
              viewMode={archiveViewMode}
              onViewModeChange={setArchiveViewMode}
              institutionNames={
                institutionMeta.hasMultiple ? institutionMeta.names : undefined
              }
              onOpenCourse={openCourse}
            />
          )}
        </div>
      )}
    </div>
  );
}
