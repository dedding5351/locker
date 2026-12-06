import { useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  BookMarked,
  BookOpen,
  Briefcase,
  Building2,
  Check,
  ChevronDown,
  FolderKanban,
  FolderOpen,
  LayoutDashboard,
  MessageSquare,
  RefreshCw,
  RotateCcw,
} from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type { CourseSyncPolicy } from "../../lib/types";
import { formatRelativeTime, getCourseAccent } from "../../lib/aurora";
import { fileManagerName, revealInFileManagerLabel } from "../../lib/platform";
import { formatCourseDisplay, isCourseCurrent } from "../../lib/course-display";
import {
  buildTermDateLookup,
  formatCourseTerm,
  formatTermTooltip,
} from "../../lib/term";
import { getPlatformInfo } from "../../lib/external-platforms";
import {
  useExternalAccounts,
  useExternalLinksForAccounts,
  useExternalSyncActions,
} from "../../lib/use-external-sync";
import { cn } from "@/lib/utils";
import { useSyncStore } from "../../stores/sync-store";
import { useNotebookStore } from "../../stores/notebook-store";
import { useUiStore, type CourseTab } from "../../stores/ui-store";
import {
  AnchoredMenu,
  Button,
  Skeleton,
  Tabs,
  TabsList,
  TabsTrigger,
} from "../ui";
import { CourseNotebooksMenu } from "../notebook/CourseNotebooksMenu";
import { OverviewTab } from "./OverviewTab";
import { ModulesTab } from "./ModulesTab";
import { LibraryTab } from "./LibraryTab";
import { MyWorkTab } from "./MyWorkTab";
import { PostsTab } from "./PostsTab";

export interface CourseHubProps {
  courseId: number;
}

export function CourseHub({ courseId }: CourseHubProps) {
  const activeTab = useUiStore((s) => s.activeCourseTab);
  const setActiveTab = useUiStore((s) => s.setActiveCourseTab);
  const setSyncDrawerOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const showToast = useUiStore((s) => s.showToast);
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const refreshSyncStatus = useSyncStore((s) => s.refreshStatus);
  const refreshAutoStatus = useSyncStore((s) => s.refreshAutoStatus);
  const openCreateNotebookModal = useNotebookStore((s) => s.openCreateModal);
  const queryClient = useQueryClient();
  const [syncing, setSyncing] = useState(false);
  const [notebooksMenuOpen, setNotebooksMenuOpen] = useState(false);
  const [syncMenuOpen, setSyncMenuOpen] = useState(false);
  const [updatingPolicy, setUpdatingPolicy] = useState(false);
  const syncMenuAnchorRef = useRef<HTMLDivElement | null>(null);

  const { data: overview, isLoading } = useQuery({
    queryKey: ["course-overview", courseId],
    queryFn: () => ipc.libraryGetCourseOverview(courseId),
  });

  const { data: courseNotebooks = [] } = useQuery({
    queryKey: ["course-notebooks", courseId],
    queryFn: () => ipc.notebookListCourseNotebooks(courseId),
  });

  const { data: allCourses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
  });

  const { data: accounts = [] } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
  });

  const { data: externalAccounts = [] } = useExternalAccounts();
  const { allLinks: externalLinks } =
    useExternalLinksForAccounts(externalAccounts);
  const {
    externalSnapshot,
    isExternalRunning,
    starting: startingExternalSync,
    startExternalSync,
  } = useExternalSyncActions();

  const courseExternalLinks = useMemo(
    () =>
      externalLinks.filter(
        (link) => link.courseId === courseId && link.syncEnabled,
      ),
    [externalLinks, courseId],
  );

  const linkedExternalPlatforms = useMemo(
    () => Array.from(new Set(courseExternalLinks.map((l) => l.platform))),
    [courseExternalLinks],
  );

  const externalSyncButtonLabel = useMemo(() => {
    if (linkedExternalPlatforms.length === 0) return null;
    if (linkedExternalPlatforms.length === 1) {
      return `Sync ${getPlatformInfo(linkedExternalPlatforms[0]).label}`;
    }
    return "Sync Platforms";
  }, [linkedExternalPlatforms]);

  const isExternalSyncActiveForCourse =
    startingExternalSync ||
    (isExternalRunning &&
      (!externalSnapshot.platform ||
        linkedExternalPlatforms.includes(externalSnapshot.platform)));

  const hasMultipleInstitutions = useMemo(() => {
    const ids = new Set<string>();
    for (const a of accounts) ids.add(a.id);
    for (const c of allCourses) ids.add(c.institutionId);
    return ids.size > 1;
  }, [accounts, allCourses]);

  const dateLookup = useMemo(
    () => buildTermDateLookup(allCourses),
    [allCourses],
  );

  const pendingNotebookUpdates = useMemo(
    () =>
      courseNotebooks.reduce(
        (sum, nb) => sum + nb.pendingNewCount + nb.pendingModifiedCount,
        0,
      ),
    [courseNotebooks],
  );

  if (isLoading || !overview) {
    return (
      <div className="px-6 py-4 lg:px-8 space-y-5 max-w-6xl mx-auto">
        <Skeleton className="h-20 w-full" />
        <Skeleton className="h-9 w-80" />
        <Skeleton className="h-64 w-full" />
      </div>
    );
  }

  const { course } = overview;
  const display = formatCourseDisplay(course);
  const isCurrent = isCourseCurrent(course, allCourses);
  const displayTermName = formatCourseTerm(
    course,
    termDisplayStyle,
    dateLookup(course),
  );
  const termTooltip = formatTermTooltip(displayTermName, [course.termName]);
  const accent = getCourseAccent(course.accentHue);
  const institutionLabel =
    course.institutionName ||
    accounts.find((a) => a.id === course.institutionId)?.displayName;

  async function handleSyncCourse(forceFull = false) {
    setSyncMenuOpen(false);
    setSyncing(true);
    try {
      await ipc.syncStart(
        [course.id],
        forceFull ? { forceFullResync: true } : undefined,
      );
      await Promise.all([refreshSyncStatus(), refreshAutoStatus()]);
      setSyncDrawerOpen(true);
      await queryClient.invalidateQueries({
        queryKey: ["course-overview", course.id],
      });
      showToast(
        forceFull
          ? `Fresh sync started for ${display.shortCode}.`
          : `Sync started for ${display.shortCode}.`,
        "info",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setSyncing(false);
    }
  }

  async function handleSetSyncPolicy(policy: CourseSyncPolicy) {
    setSyncMenuOpen(false);
    setUpdatingPolicy(true);
    try {
      await ipc.courseSetSyncPolicy(course.id, policy);
      await Promise.all([
        refreshAutoStatus(),
        queryClient.invalidateQueries({
          queryKey: ["course-overview", course.id],
        }),
        queryClient.invalidateQueries({ queryKey: ["courses"] }),
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
      ]);
      const msg =
        policy === "always"
          ? `${display.shortCode} pinned to automatic sync.`
          : policy === "manual"
            ? `${display.shortCode} set to manual sync only.`
            : `${display.shortCode} returned to automatic schedule.`;
      showToast(msg, "info");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setUpdatingPolicy(false);
    }
  }

  async function handleRevealFolder() {
    const path = overview?.vaultCourseRelativePath;
    if (!path) return;
    try {
      await ipc.vaultRevealInOs(path);
      showToast(
        `Opened ${display.shortCode} folder in ${fileManagerName()}.`,
        "info",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    }
  }

  const tabs: Array<{
    id: CourseTab;
    label: string;
    icon: typeof LayoutDashboard;
    count?: number;
  }> = [
    { id: "overview", label: "Overview", icon: LayoutDashboard },
    {
      id: "modules",
      label: "Modules",
      icon: FolderKanban,
      count: course.modulesCount,
    },
    {
      id: "readings",
      label: "Readings & Files",
      icon: BookOpen,
      count: course.filesCount + course.linkedResourcesCount,
    },
    {
      id: "my_work",
      label: "My Work",
      icon: Briefcase,
      count: course.assignmentsCount,
    },
    {
      id: "posts",
      label: "Posts",
      icon: MessageSquare,
      count: course.postsCount,
    },
  ];

  return (
    <div className="@container px-4 @xl:px-6 @4xl:px-8 pb-8 pt-1 space-y-5 max-w-6xl mx-auto">
      {/* Aurora course masthead */}
      <header
        className="flex flex-wrap items-start justify-between gap-4 rounded-xl border border-border/70 bg-card px-5 py-4"
        style={{ backgroundImage: accent.washGradient }}
      >
        <div className="min-w-0 space-y-1.5">
          <h1
            title={display.fullTooltip}
            className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-foreground"
          >
            {display.cleanTitle}
          </h1>

          <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[13.5px] text-muted-foreground">
            <span
              title={course.courseCode}
              className="inline-flex items-center gap-1.5 font-semibold text-secondary-foreground"
            >
              <span
                aria-hidden="true"
                className="size-2 rounded-full shrink-0"
                style={{ backgroundColor: accent.dotColor }}
              />
              {display.shortCode}
            </span>
            <span aria-hidden="true" className="text-muted-foreground/50">
              ·
            </span>
            <span title={termTooltip}>{displayTermName}</span>
            {hasMultipleInstitutions && institutionLabel && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span
                  data-testid="course-hub-institution-badge"
                  className="inline-flex items-center gap-1 text-muted-foreground"
                >
                  <Building2 className="size-3.5 shrink-0" />
                  {institutionLabel}
                </span>
              </>
            )}
            <span aria-hidden="true" className="text-muted-foreground/50">
              ·
            </span>
            <span
              className={cn(
                "font-medium",
                isCurrent
                  ? "text-[var(--status-success)]"
                  : "text-muted-foreground",
              )}
            >
              {isCurrent ? "Active" : "Concluded"}
            </span>
            {course.syncStatus === "partial" && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span
                  title="Some hidden files were recovered from linked pages"
                  className="font-medium text-[var(--status-warning)]"
                >
                  Partial sync
                </span>
              </>
            )}
            {course.instructorNames.length > 0 && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span>{course.instructorNames.join(" · ")}</span>
              </>
            )}
            <span aria-hidden="true" className="text-muted-foreground/50">
              ·
            </span>
            <span className="tabular-nums">
              {course.lastSyncedAt
                ? `Synced ${formatRelativeTime(course.lastSyncedAt)}`
                : "Not synced yet"}
              {course.autoSyncPolicy === "always" && " · Auto-sync pinned"}
              {course.autoSyncPolicy === "manual" && " · Manual sync only"}
            </span>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2 shrink-0">
          {overview.vaultCourseRelativePath && (
            <Button
              size="sm"
              variant="outline"
              aria-label={revealInFileManagerLabel()}
              title={`Reveal course folder in ${fileManagerName()}`}
              onClick={() => void handleRevealFolder()}
            >
              <FolderOpen className="size-3.5" />
              <span className="hidden @[760px]:inline">
                {revealInFileManagerLabel()}
              </span>
            </Button>
          )}
          <div className="relative">
            {courseNotebooks.length === 0 ? (
              <Button
                size="sm"
                variant="outline"
                data-testid="course-hub-notebook-btn"
                onClick={() => openCreateNotebookModal(course.id)}
              >
                <BookMarked className="size-3.5" />
                Gemini Notebook
              </Button>
            ) : (
              <>
                <Button
                  size="sm"
                  variant="outline"
                  data-testid="course-hub-notebook-btn"
                  aria-expanded={notebooksMenuOpen}
                  onClick={() => setNotebooksMenuOpen((v) => !v)}
                >
                  <BookMarked className="size-3.5" />
                  <span className="tabular-nums">
                    Notebooks ({courseNotebooks.length})
                  </span>
                  {pendingNotebookUpdates > 0 && (
                    <span
                      data-testid="course-hub-notebook-pending-badge"
                      className="ml-0.5 inline-flex items-center rounded-full border border-[var(--status-info-border)] bg-[var(--status-info-bg)] px-1.5 py-0 text-xs font-medium tabular-nums text-[var(--status-info)]"
                    >
                      +{pendingNotebookUpdates}
                    </span>
                  )}
                </Button>
                {notebooksMenuOpen && (
                  <CourseNotebooksMenu
                    courseId={course.id}
                    notebooks={courseNotebooks}
                    onClose={() => setNotebooksMenuOpen(false)}
                  />
                )}
              </>
            )}
          </div>
          {externalSyncButtonLabel && (
            <Button
              size="sm"
              variant="outline"
              data-testid="course-hub-external-sync-btn"
              disabled={isExternalRunning || startingExternalSync}
              onClick={() => {
                const targetLabel =
                  linkedExternalPlatforms.length === 1
                    ? getPlatformInfo(linkedExternalPlatforms[0]).label
                    : "external platforms";
                void startExternalSync({ courseId: course.id }, targetLabel);
              }}
            >
              <RefreshCw
                className={cn(
                  "size-3.5",
                  isExternalSyncActiveForCourse && "motion-safe:animate-spin",
                )}
              />
              {isExternalSyncActiveForCourse
                ? "Syncing…"
                : externalSyncButtonLabel}
            </Button>
          )}
          <div ref={syncMenuAnchorRef} className="inline-flex items-stretch">
            <Button
              size="sm"
              variant="default"
              disabled={syncing}
              className="rounded-r-none"
              onClick={() => void handleSyncCourse(false)}
            >
              <RefreshCw
                className={cn("size-3.5", syncing && "animate-spin")}
              />
              {syncing ? "Syncing…" : "Sync Course"}
            </Button>
            <Button
              size="sm"
              variant="default"
              data-testid="course-hub-sync-options-trigger"
              aria-label="Course sync options"
              aria-haspopup="menu"
              aria-expanded={syncMenuOpen}
              disabled={syncing || updatingPolicy}
              className="rounded-l-none border-l border-primary-foreground/20 px-2"
              onClick={() => setSyncMenuOpen((v) => !v)}
            >
              <ChevronDown className="size-3.5" aria-hidden="true" />
            </Button>

            <AnchoredMenu
              open={syncMenuOpen}
              onClose={() => setSyncMenuOpen(false)}
              anchorRef={syncMenuAnchorRef}
              ariaLabel="Course sync options"
              width={252}
            >
              <button
                type="button"
                role="menuitem"
                onClick={() => void handleSyncCourse(true)}
                className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-start gap-2 hover:bg-muted/70 cursor-pointer transition-colors duration-[var(--duration-fast)]"
              >
                <RotateCcw
                  className="size-3.5 shrink-0 mt-0.5 text-muted-foreground"
                  aria-hidden="true"
                />
                <span className="min-w-0">
                  <span className="block leading-snug">
                    Fresh sync (hard reload)
                  </span>
                  <span className="block text-xs text-muted-foreground leading-snug">
                    Clears cache and re-fetches all course items
                  </span>
                </span>
              </button>

              <div className="my-1.5 border-t border-border/70" />
              <div className="px-2.5 py-1 text-[11px] font-medium text-muted-foreground">
                Auto-sync schedule
              </div>

              {(
                [
                  {
                    value: "auto" as const,
                    label: "Automatic",
                    sublabel:
                      course.activityStatus === "archived"
                        ? "Skipped (archived term)"
                        : "Included (active term)",
                  },
                  {
                    value: "always" as const,
                    label: "Always include",
                    sublabel: "Sync on every scheduled run",
                  },
                  {
                    value: "manual" as const,
                    label: "Manual only",
                    sublabel: "Exclude from scheduled syncs",
                  },
                ] as const
              ).map((option) => {
                const selected =
                  (course.autoSyncPolicy ?? "auto") === option.value;
                return (
                  <button
                    key={option.value}
                    type="button"
                    role="menuitemradio"
                    aria-checked={selected}
                    onClick={() => void handleSetSyncPolicy(option.value)}
                    className="w-full px-2.5 py-1.5 text-left text-[13px] flex items-start justify-between gap-2 hover:bg-muted/70 cursor-pointer transition-colors duration-[var(--duration-fast)]"
                  >
                    <span className="min-w-0">
                      <span className="block leading-snug text-foreground">
                        {option.label}
                      </span>
                      <span className="block text-xs text-muted-foreground leading-snug">
                        {option.sublabel}
                      </span>
                    </span>
                    {selected && (
                      <Check
                        className="size-3.5 shrink-0 mt-0.5 text-primary"
                        aria-hidden="true"
                      />
                    )}
                  </button>
                );
              })}
            </AnchoredMenu>
          </div>
        </div>
      </header>

      {/* Underline workspace tabs (container-adaptive, no clipping in split view) */}
      <Tabs
        value={activeTab}
        onValueChange={(v) => setActiveTab(v as CourseTab)}
        className="space-y-5"
      >
        <TabsList
          variant="underline"
          aria-label="Course sections"
          className="flex-nowrap overflow-x-auto overflow-y-hidden [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        >
          {tabs.map((tab) => {
            const Icon = tab.icon;
            return (
              <TabsTrigger
                key={tab.id}
                value={tab.id}
                className="mb-0 px-2 @[540px]:px-2.5 text-[13px]"
              >
                <Icon className="hidden @[660px]:inline size-3.5" />
                <span>{tab.label}</span>
                {tab.count != null && (
                  <span className="hidden @[540px]:inline ml-0.5 text-xs font-normal tabular-nums text-muted-foreground">
                    {tab.count}
                  </span>
                )}
              </TabsTrigger>
            );
          })}
        </TabsList>

        <div>
          {activeTab === "overview" && <OverviewTab overview={overview} />}
          {activeTab === "modules" && <ModulesTab courseId={courseId} />}
          {activeTab === "readings" && <LibraryTab courseId={courseId} />}
          {activeTab === "my_work" && <MyWorkTab courseId={courseId} />}
          {activeTab === "posts" && <PostsTab courseId={courseId} />}
        </div>
      </Tabs>
    </div>
  );
}
