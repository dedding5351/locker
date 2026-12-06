import { useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Briefcase,
  ExternalLink,
  FolderOpen,
  Link2,
  MessageSquare,
  Paperclip,
  Search,
} from "lucide-react";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import type { GlobalSubmissionEntry, MyWorkFilter } from "../../lib/types";
import { formatDate, getFileExtension } from "../../lib/aurora";
import { fileManagerName } from "../../lib/platform";
import { formatSyncStatus } from "../../lib/format";
import {
  getAssignmentSourceBadges,
  getPlatformInfo,
} from "../../lib/external-platforms";
import {
  isExternalAccountActive,
  useExternalAccounts,
} from "../../lib/use-external-sync";
import {
  buildTermDateLookup,
  formatParsedTerm,
  formatTermName,
  formatTermTooltip,
  groupCoursesByTerm,
  parseTerm,
  type TermLikeCourse,
} from "../../lib/term";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import {
  Button,
  Card,
  EmptyState,
  FilterPills,
  Input,
  NativeSelect,
  Skeleton,
} from "../ui";
import { ExternalCourseMappingDialog } from "../accounts/ExternalCourseMappingDialog";

const ANY_EXTENSION = "__any__";

type GlobalMyWorkSortBy = "recent" | "score" | "course" | "name";

const COMPOSITE_SUBMISSION_FILTERS = new Set([
  "external_tool",
  "quizzes",
  "on_paper",
  "has_local_files",
]);

function matchesCompositeSubmissionFilter(
  entry: GlobalSubmissionEntry,
  submissionTypeFilter: string,
): boolean {
  const types = new Set(entry.submissionTypes ?? []);
  if (entry.submissionType) types.add(entry.submissionType);
  switch (submissionTypeFilter) {
    case "external_tool":
      return (
        types.has("external_tool") ||
        Boolean(
          entry.externalPlatform && entry.externalPlatform !== "new_quizzes",
        )
      );
    case "quizzes":
      return (
        types.has("online_quiz") || entry.externalPlatform === "new_quizzes"
      );
    case "on_paper":
      return types.has("on_paper") || types.has("none");
    case "has_local_files":
      return (
        entry.attachments.length > 0 || (entry.externalSubmissionCount ?? 0) > 0
      );
    default:
      return true;
  }
}

function renderCalmGlobalGrade(
  score: number | null | undefined,
  pointsPossible: number | null | undefined,
  grade: string | null | undefined,
  isMissingZero: boolean,
) {
  const trimmedGrade = grade?.trim() || null;
  if (score != null && pointsPossible != null) {
    const showLetter = trimmedGrade && trimmedGrade !== String(score);
    return (
      <span className="inline-flex items-baseline gap-1.5 tabular-nums">
        <span
          className={cn(
            "text-[13.5px] font-semibold",
            isMissingZero ? "text-[var(--status-error)]" : "text-foreground",
          )}
        >
          {`${score}/${pointsPossible}`}
        </span>
        {showLetter && (
          <>
            <span
              aria-hidden="true"
              className="text-xs text-muted-foreground/50"
            >
              ·
            </span>
            <span className="text-[13.5px] font-medium text-secondary-foreground">
              {trimmedGrade}
            </span>
          </>
        )}
      </span>
    );
  }
  if (score != null) {
    const showLetter = trimmedGrade && trimmedGrade !== String(score);
    return (
      <span className="inline-flex items-baseline gap-1.5 tabular-nums">
        <span
          className={cn(
            "text-[13.5px] font-semibold",
            isMissingZero ? "text-[var(--status-error)]" : "text-foreground",
          )}
        >
          {`${score} pts`}
        </span>
        {showLetter && (
          <>
            <span
              aria-hidden="true"
              className="text-xs text-muted-foreground/50"
            >
              ·
            </span>
            <span className="text-[13.5px] font-medium text-secondary-foreground">
              {trimmedGrade}
            </span>
          </>
        )}
      </span>
    );
  }
  if (trimmedGrade) {
    return (
      <span className="text-[13.5px] font-semibold tabular-nums text-foreground">
        {trimmedGrade}
      </span>
    );
  }
  return null;
}

function formatWorkflowState(state: string | null | undefined): string {
  if (!state) return "Submitted";
  switch (state) {
    case "pending_review":
      return "Pending review";
    case "unsubmitted":
      return "Unsubmitted";
    default:
      return formatSyncStatus(state);
  }
}

function computeNormalizedScore(
  entry: Pick<GlobalSubmissionEntry, "score" | "pointsPossible">,
): number | null {
  if (entry.score == null || !Number.isFinite(entry.score)) return null;
  if (
    entry.pointsPossible != null &&
    Number.isFinite(entry.pointsPossible) &&
    entry.pointsPossible > 0
  ) {
    return entry.score / entry.pointsPossible;
  }
  return entry.score;
}

function getEntryTimestamp(entry: GlobalSubmissionEntry): number | null {
  const iso = entry.submittedAt ?? entry.dueAt;
  if (!iso) return null;
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : null;
}

export function expandCanonicalTermRawNames(
  rawNames: ReadonlyArray<string>,
  displayLabel?: string,
): string[] {
  const seen = new Map<string, string>();
  const add = (val: string) => {
    const trimmed = val.trim();
    if (!trimmed) return;
    const key = trimmed.toLowerCase();
    if (!seen.has(key)) seen.set(key, trimmed);
  };

  for (const name of rawNames) {
    add(name);
    const parsed = parseTerm(name);
    if (parsed) {
      add(formatParsedTerm(parsed, "season_year"));
      add(formatParsedTerm(parsed, "year_season"));
      add(formatParsedTerm(parsed, "short_code"));
    }
  }
  if (displayLabel) {
    const parsed = parseTerm(displayLabel);
    if (parsed) {
      add(formatParsedTerm(parsed, "season_year"));
      add(formatParsedTerm(parsed, "year_season"));
      add(formatParsedTerm(parsed, "short_code"));
    }
  }
  return Array.from(seen.values());
}

export function GlobalMyWorkView() {
  const appShellMounted = useUiStore((s) => s.appShellMounted);
  const openInspector = useUiStore((s) => s.openInspector);
  const openExternalMappingModal = useUiStore(
    (s) => s.openExternalMappingModal,
  );
  const showToast = useUiStore((s) => s.showToast);
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const queryClient = useQueryClient();
  const [termName, setTermName] = useState<string>("");
  const [courseId, setCourseId] = useState<string>("");
  const [submissionType, setSubmissionType] = useState<string>("");
  const [fileExtension, setFileExtension] = useState<string>("");
  const [gradeStatus, setGradeStatus] = useState<string>("");
  const [sortBy, setSortBy] = useState<GlobalMyWorkSortBy>("recent");
  const [query, setQuery] = useState("");
  const [expandedExternalKey, setExpandedExternalKey] = useState<string | null>(
    null,
  );
  const [linkingRowKey, setLinkingRowKey] = useState<string | null>(null);
  const [linkingCourseId, setLinkingCourseId] = useState<number | null>(null);
  const [submittingLinkId, setSubmittingLinkId] = useState<string | null>(null);

  const { data: courses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
  });

  const { data: allEntries = [] } = useQuery({
    queryKey: ["global-my-work-all"],
    queryFn: () => ipc.libraryGetGlobalMyWork(),
  });

  const {
    data: linkableAssignments = [],
    isLoading: loadingLinkableAssignments,
  } = useQuery({
    queryKey: ["course-assignments", linkingCourseId],
    enabled: linkingCourseId != null && linkingCourseId > 0,
    queryFn: () => ipc.libraryGetCourseAssignments(linkingCourseId!),
  });

  async function handleLinkToAssignment(
    entry: GlobalSubmissionEntry,
    nextRaw: string,
  ) {
    if (!entry.externalSubmissionId || !nextRaw) return;
    const targetAssignmentId = Number(nextRaw);
    if (!Number.isFinite(targetAssignmentId) || targetAssignmentId <= 0) return;
    setSubmittingLinkId(entry.externalSubmissionId);
    try {
      await ipc.connectorLinkSubmission(
        entry.externalSubmissionId,
        targetAssignmentId,
      );
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["global-my-work"] }),
        queryClient.invalidateQueries({ queryKey: ["global-my-work-all"] }),
        queryClient.invalidateQueries({
          queryKey: ["course-assignments", entry.courseId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["course-external-submissions", entry.courseId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["assignment-detail", targetAssignmentId],
        }),
      ]);
      showToast("Linked external submission to Canvas assignment.", "success");
      setLinkingRowKey(null);
      setExpandedExternalKey(null);
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setSubmittingLinkId(null);
    }
  }

  const { data: externalAccounts = [] } = useExternalAccounts();

  const courseById = useMemo(
    () => new Map(courses.map((c) => [c.id, c])),
    [courses],
  );

  const dateLookup = useMemo(() => buildTermDateLookup(courses), [courses]);

  // Include both Canvas courses AND standalone/all submission entry terms so
  // standalone Gradescope terms (e.g. "Fall 2026" vs Canvas "2026 Fall") merge
  // canonically and standalone-only terms remain selectable.
  const termSources = useMemo<TermLikeCourse[]>(() => {
    const combined: TermLikeCourse[] = [...courses];
    for (const entry of allEntries) {
      const raw = entry.termName?.trim();
      if (!raw) continue;
      const course =
        entry.courseId > 0 ? courseById.get(entry.courseId) : undefined;
      combined.push({
        termName: raw,
        termStartAt: course?.termStartAt ?? null,
        termEndAt: course?.termEndAt ?? null,
        startAt: course?.startAt ?? null,
        endAt: course?.endAt ?? null,
        institutionId: course?.institutionId ?? null,
        termId: course?.termId ?? null,
        name: entry.courseName,
        courseCode: entry.courseCode,
      });
    }
    return combined;
  }, [courses, allEntries, courseById]);

  const termGroups = useMemo(
    () => groupCoursesByTerm(termSources, termDisplayStyle),
    [termSources, termDisplayStyle],
  );

  const selectedTermGroup = useMemo(
    () => (termName ? termGroups.find((g) => g.label === termName) : undefined),
    [termGroups, termName],
  );

  const effectiveTermLabel = selectedTermGroup ? selectedTermGroup.label : "";

  const expandedTermNames = useMemo(() => {
    if (!selectedTermGroup) return undefined;
    const expanded = expandCanonicalTermRawNames(
      selectedTermGroup.rawNames,
      selectedTermGroup.label,
    );
    return expanded.length > 0 ? expanded : undefined;
  }, [selectedTermGroup]);

  const isCompositeTypeFilter =
    COMPOSITE_SUBMISSION_FILTERS.has(submissionType);

  const filter: MyWorkFilter = useMemo(
    () => ({
      termName:
        expandedTermNames && expandedTermNames.length === 1
          ? expandedTermNames[0]
          : undefined,
      termNames: expandedTermNames,
      courseId: courseId ? Number(courseId) : undefined,
      submissionType:
        submissionType && !isCompositeTypeFilter ? submissionType : undefined,
      fileExtension: fileExtension || undefined,
      gradeStatus: gradeStatus || undefined,
      query: query.trim() || undefined,
    }),
    [
      expandedTermNames,
      courseId,
      submissionType,
      isCompositeTypeFilter,
      fileExtension,
      gradeStatus,
      query,
    ],
  );

  const { data: rawEntries = [], isLoading } = useQuery({
    queryKey: ["global-my-work", filter],
    queryFn: () => ipc.libraryGetGlobalMyWork(filter),
  });

  const entries = useMemo(() => {
    let list = rawEntries;

    if (selectedTermGroup) {
      const selectedParsed = parseTerm(selectedTermGroup.label);
      const allowedRaw = new Set(
        (expandedTermNames ?? selectedTermGroup.rawNames).map((n) =>
          n.trim().toLowerCase(),
        ),
      );
      list = list.filter((entry) => {
        const raw = (entry.termName || "").trim();
        if (raw && allowedRaw.has(raw.toLowerCase())) return true;
        const course =
          entry.courseId > 0 ? courseById.get(entry.courseId) : undefined;
        const dates = course ? dateLookup(course) : undefined;
        const formatted = formatTermName(
          raw || "Standalone",
          termDisplayStyle,
          dates,
        );
        if (formatted === selectedTermGroup.label) return true;
        if (selectedParsed) {
          const entryParsed = parseTerm(raw, dates);
          if (
            entryParsed &&
            entryParsed.year === selectedParsed.year &&
            entryParsed.season === selectedParsed.season
          ) {
            return true;
          }
        }
        return false;
      });
    }

    if (isCompositeTypeFilter) {
      list = list.filter((entry) =>
        matchesCompositeSubmissionFilter(entry, submissionType),
      );
    }

    // Client-side guard for pending_review / unsubmitted so browser demo mode
    // and Tauri Rust match consistently.
    if (gradeStatus === "pending_review") {
      list = list.filter((e) => e.workflowState === "pending_review");
    } else if (gradeStatus === "unsubmitted") {
      list = list.filter(
        (e) =>
          e.workflowState === "unsubmitted" ||
          (!e.workflowState && !e.submittedAt && e.score == null && !e.missing),
      );
    }

    const sorted = [...list];
    sorted.sort((a, b) => {
      if (sortBy === "name") {
        return a.assignmentName.localeCompare(b.assignmentName, undefined, {
          sensitivity: "base",
        });
      }
      if (sortBy === "course") {
        const ca = a.courseCode || a.courseName || "";
        const cb = b.courseCode || b.courseName || "";
        const courseCmp = ca.localeCompare(cb, undefined, {
          sensitivity: "base",
        });
        if (courseCmp !== 0) return courseCmp;
        return a.assignmentName.localeCompare(b.assignmentName, undefined, {
          sensitivity: "base",
        });
      }
      if (sortBy === "score") {
        const sa = computeNormalizedScore(a);
        const sb = computeNormalizedScore(b);
        if (sa != null && sb != null && sa !== sb) return sb - sa;
        if (sa != null && sb == null) return -1;
        if (sa == null && sb != null) return 1;
        return a.assignmentName.localeCompare(b.assignmentName, undefined, {
          sensitivity: "base",
        });
      }
      const ta = getEntryTimestamp(a);
      const tb = getEntryTimestamp(b);
      if (ta != null && tb != null && ta !== tb) return tb - ta;
      if (ta != null && tb == null) return -1;
      if (ta == null && tb != null) return 1;
      return a.assignmentName.localeCompare(b.assignmentName, undefined, {
        sensitivity: "base",
      });
    });

    return sorted;
  }, [
    rawEntries,
    selectedTermGroup,
    expandedTermNames,
    courseById,
    dateLookup,
    termDisplayStyle,
    isCompositeTypeFilter,
    submissionType,
    gradeStatus,
    sortBy,
  ]);

  const uniqueTerms = useMemo(
    () => termGroups.map((g) => g.label),
    [termGroups],
  );

  const uniqueExtensions = useMemo(() => {
    const exts = new Set<string>();
    for (const e of allEntries) {
      for (const att of e.attachments) {
        const ext = getFileExtension(att.filename);
        if (ext) exts.add(ext);
      }
    }
    return Array.from(exts).sort();
  }, [allEntries]);

  const hasActiveFilters = Boolean(
    query.trim() ||
    termName ||
    courseId ||
    submissionType ||
    fileExtension ||
    gradeStatus,
  );

  function handleClearFilters() {
    setQuery("");
    setTermName("");
    setCourseId("");
    setSubmissionType("");
    setFileExtension("");
    setGradeStatus("");
  }

  return (
    <div className="px-5 @xl:px-6 @4xl:px-8 pb-8 pt-2 space-y-5 max-w-6xl mx-auto">
      <div className="space-y-1">
        <h1 className="text-[24px] font-semibold leading-tight tracking-[-0.025em] text-foreground">
          My Work
        </h1>
        <p className="text-[13.5px] text-muted-foreground">
          Every paper, code submission, rubric, and professor comment across all
          your courses and terms.
        </p>
      </div>

      {/* Filter toolbar */}
      <div className="space-y-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative flex-1 min-w-[240px]">
            <Search className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              aria-label="Filter submissions"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search assignments or files…"
              className="pl-8"
            />
          </div>

          <NativeSelect
            aria-label="Sort submissions"
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as GlobalMyWorkSortBy)}
          >
            <option value="recent">Sort: Due / Recent</option>
            <option value="score">Sort: Score</option>
            <option value="course">Sort: Course</option>
            <option value="name">Sort: Name</option>
          </NativeSelect>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <NativeSelect
            aria-label="Filter by term"
            value={effectiveTermLabel}
            onChange={(e) => setTermName(e.target.value)}
          >
            <option value="">All Terms</option>
            {uniqueTerms.map((t) => (
              <option key={t} value={t}>
                {t}
              </option>
            ))}
          </NativeSelect>

          <NativeSelect
            aria-label="Filter by course"
            value={courseId}
            onChange={(e) => setCourseId(e.target.value)}
            className="truncate"
            wrapperClassName="max-w-[220px]"
          >
            <option value="">All Courses</option>
            {courses.map((c) => (
              <option key={c.id} value={c.id}>
                {c.courseCode} · {c.name}
              </option>
            ))}
          </NativeSelect>

          <NativeSelect
            aria-label="Filter by submission type"
            value={submissionType}
            onChange={(e) => setSubmissionType(e.target.value)}
          >
            <option value="">All Types</option>
            <option value="online_upload">Uploaded Files</option>
            <option value="online_text_entry">Text Entry</option>
            <option value="online_url">URL</option>
            <option value="external_tool">External Tool</option>
            <option value="quizzes">Quizzes</option>
            <option value="on_paper">On Paper / Grade-Only</option>
            <option value="has_local_files">Has Local Files</option>
          </NativeSelect>

          <NativeSelect
            aria-label="Filter by grade status"
            value={gradeStatus}
            onChange={(e) => setGradeStatus(e.target.value)}
          >
            <option value="">All Statuses</option>
            <option value="graded">Graded</option>
            <option value="submitted">Submitted</option>
            <option value="pending_review">Pending review</option>
            <option value="missing">Missing</option>
            <option value="unsubmitted">Unsubmitted</option>
          </NativeSelect>
        </div>

        {uniqueExtensions.length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs font-medium text-muted-foreground">
              File type
            </span>
            <FilterPills
              aria-label="Filter by file extension"
              options={[
                { id: ANY_EXTENSION, label: "Any" },
                ...uniqueExtensions.map((ext) => ({
                  id: ext,
                  label: `.${ext}`,
                })),
              ]}
              value={fileExtension === "" ? ANY_EXTENSION : fileExtension}
              onChange={(next) =>
                setFileExtension((prev) =>
                  next === ANY_EXTENSION || prev === next ? "" : next,
                )
              }
            />
          </div>
        )}
      </div>

      {/* Submissions list */}
      {isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-16" />
          <Skeleton className="h-16" />
          <Skeleton className="h-16" />
        </div>
      ) : entries.length === 0 ? (
        <EmptyState
          icon={<Briefcase className="size-5" />}
          title="No matching submissions"
          description="Try clearing one of your filters or archive additional courses to populate your portfolio."
          action={
            hasActiveFilters ? (
              <Button size="sm" variant="outline" onClick={handleClearFilters}>
                Clear filters
              </Button>
            ) : undefined
          }
        />
      ) : (
        <Card className="divide-y divide-border overflow-hidden">
          {entries.map((entry) => {
            const isTrulyStandalone = Boolean(
              entry.isStandaloneExternal === true || entry.courseId <= 0,
            );
            const isCourseLinkedUnassigned =
              !isTrulyStandalone &&
              entry.courseId > 0 &&
              entry.assignmentId < 0 &&
              Boolean(entry.externalSubmissionId);
            const isExpandableExternal =
              isTrulyStandalone || isCourseLinkedUnassigned;
            const rowKey = entry.externalSubmissionId
              ? `ext-${entry.externalSubmissionId}`
              : String(entry.submissionId);
            const platformInfo = getPlatformInfo(entry.externalPlatform);
            const matchedExtAccount =
              externalAccounts.find(
                (a) =>
                  a.platform === entry.externalPlatform &&
                  isExternalAccountActive(a),
              ) ??
              externalAccounts.find(isExternalAccountActive) ??
              externalAccounts[0] ??
              null;
            const isExpanded =
              isExpandableExternal && expandedExternalKey === rowKey;
            const isLinkingThisRow =
              isCourseLinkedUnassigned && linkingRowKey === rowKey;

            const sourceBadges = getAssignmentSourceBadges({
              externalPlatform: entry.externalPlatform,
              submissionType: entry.submissionType,
              submissionTypes: entry.submissionTypes,
              submittedUrl: entry.submittedUrl,
              externalSubmissionCount: entry.externalSubmissionCount,
              hasManualLocalSubmission: entry.hasManualLocalSubmission,
            }).filter((sb) =>
              isTrulyStandalone
                ? sb.key !== `platform:${platformInfo.kind}`
                : true,
            );

            function handleActivateRow() {
              if (isExpandableExternal) {
                setExpandedExternalKey((prev) =>
                  prev === rowKey ? null : rowKey,
                );
                return;
              }
              if (entry.assignmentId <= 0) {
                return;
              }
              openInspector(
                {
                  kind: "assignment",
                  assignmentId: entry.assignmentId,
                  courseId: entry.courseId,
                  title: entry.assignmentName,
                },
                { expanded: true },
              );
            }

            return (
              <div key={rowKey} data-testid={`global-submission-row-${rowKey}`}>
                <div className="flex flex-wrap items-center justify-between gap-4 px-4 py-3 transition-colors duration-150 hover:bg-[var(--surface-hover)] focus-within:bg-[var(--surface-hover)]">
                  <div
                    onClick={handleActivateRow}
                    role="button"
                    tabIndex={0}
                    aria-expanded={
                      isExpandableExternal ? isExpanded : undefined
                    }
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        handleActivateRow();
                      }
                    }}
                    className="min-w-0 flex-1 space-y-1 cursor-pointer outline-none"
                  >
                    <p className="text-[13.5px] font-semibold text-foreground truncate">
                      {entry.assignmentName}
                    </p>

                    <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground tabular-nums">
                      <span className="font-medium text-secondary-foreground">
                        {entry.courseCode ||
                          entry.courseName ||
                          "External Course"}
                      </span>
                      <span
                        aria-hidden="true"
                        className="text-muted-foreground/50"
                      >
                        ·
                      </span>
                      {(() => {
                        const course =
                          entry.courseId > 0
                            ? courseById.get(entry.courseId)
                            : undefined;
                        const rawTerm = entry.termName || "Standalone";
                        const formatted = formatTermName(
                          rawTerm,
                          termDisplayStyle,
                          course ? dateLookup(course) : undefined,
                        );
                        return (
                          <span title={formatTermTooltip(formatted, [rawTerm])}>
                            {formatted}
                          </span>
                        );
                      })()}
                      {isTrulyStandalone && (
                        <>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/50"
                          >
                            ·
                          </span>
                          <span
                            data-testid="standalone-external-badge"
                            className="text-secondary-foreground"
                          >
                            Standalone · {platformInfo.label}
                          </span>
                        </>
                      )}
                      {sourceBadges.map((sb) => (
                        <span
                          key={sb.key}
                          className="inline-flex items-center gap-1.5"
                        >
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/50"
                          >
                            ·
                          </span>
                          <span className="text-secondary-foreground">
                            {sb.label}
                          </span>
                        </span>
                      ))}
                      {isCourseLinkedUnassigned && (
                        <>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/50"
                          >
                            ·
                          </span>
                          <span
                            data-testid="course-linked-unassigned-badge"
                            className="font-medium text-[var(--status-warning)]"
                          >
                            Unlinked Assignment
                          </span>
                        </>
                      )}
                      {(entry.externalSubmissionCount ?? 0) > 0 &&
                        !isCourseLinkedUnassigned &&
                        !sourceBadges.some(
                          (b) =>
                            b.key === "attached_locally" ||
                            b.key === "platform:manual_local",
                        ) && (
                          <>
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/50"
                            >
                              ·
                            </span>
                            <span>
                              {entry.externalSubmissionCount}{" "}
                              {entry.externalSubmissionCount === 1
                                ? "external copy"
                                : "external copies"}
                            </span>
                          </>
                        )}
                      {entry.submittedAt && (
                        <>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/50"
                          >
                            ·
                          </span>
                          <span>{formatDate(entry.submittedAt)}</span>
                        </>
                      )}
                      {entry.attachments.length > 0 && (
                        <>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/50"
                          >
                            ·
                          </span>
                          <span className="inline-flex flex-wrap items-center gap-1">
                            <Paperclip className="size-3 text-muted-foreground shrink-0" />
                            {entry.attachments.map((att, idx) => (
                              <span key={att.id}>
                                {idx > 0 ? ", " : ""}
                                {att.displayName}
                              </span>
                            ))}
                          </span>
                        </>
                      )}
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-2 shrink-0">
                    {isTrulyStandalone && (
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={(e) => {
                          e.stopPropagation();
                          openExternalMappingModal(
                            matchedExtAccount?.id ?? null,
                          );
                        }}
                      >
                        <Link2 className="size-3" />
                        Link Course
                      </Button>
                    )}
                    {isCourseLinkedUnassigned && (
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={(e) => {
                          e.stopPropagation();
                          setExpandedExternalKey(rowKey);
                          setLinkingRowKey((prev) =>
                            prev === rowKey ? null : rowKey,
                          );
                          setLinkingCourseId(entry.courseId);
                        }}
                      >
                        <Link2 className="size-3" />
                        Link Assignment
                      </Button>
                    )}
                    {entry.commentsCount > 0 && (
                      <span className="inline-flex items-center gap-1 text-xs text-muted-foreground tabular-nums">
                        <MessageSquare className="size-3.5" />
                        {entry.commentsCount}
                      </span>
                    )}
                    {(() => {
                      const isMissingZero =
                        entry.missing &&
                        (entry.score == null || entry.score <= 0);
                      const gradeNode = renderCalmGlobalGrade(
                        entry.score,
                        entry.pointsPossible,
                        entry.grade,
                        isMissingZero,
                      );
                      return (
                        <>
                          {entry.late && (
                            <span className="text-xs font-medium text-[var(--status-warning)]">
                              Late
                            </span>
                          )}
                          {entry.missing && (
                            <span className="rounded-sm bg-[var(--status-error-bg)] px-1.5 py-0.5 text-xs font-medium text-[var(--status-error)]">
                              Missing
                            </span>
                          )}
                          {gradeNode ? (
                            gradeNode
                          ) : !entry.missing ? (
                            <span
                              className={cn(
                                "text-xs",
                                entry.workflowState === "pending_review"
                                  ? "font-medium text-[var(--status-warning)]"
                                  : "text-muted-foreground",
                              )}
                            >
                              {formatWorkflowState(entry.workflowState)}
                            </span>
                          ) : null}
                        </>
                      );
                    })()}
                  </div>
                </div>

                {isExpanded && (
                  <div
                    data-testid={`standalone-detail-panel-${rowKey}`}
                    className="border-t border-border/70 bg-[var(--surface-sunken)] px-4 py-3 space-y-2.5"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <p className="text-xs text-muted-foreground leading-relaxed">
                        {isCourseLinkedUnassigned ? (
                          <>
                            Archived locally from{" "}
                            <span className="font-medium text-foreground">
                              {platformInfo.label}
                            </span>{" "}
                            under{" "}
                            <span className="font-medium text-foreground">
                              {entry.courseCode || entry.courseName}
                            </span>
                            . Link it to a Canvas assignment anytime to view it
                            side-by-side with the prompt and rubric.
                          </>
                        ) : (
                          <>
                            Archived locally from{" "}
                            <span className="font-medium text-foreground">
                              {platformInfo.label}
                            </span>{" "}
                            (
                            {entry.courseName ||
                              entry.courseCode ||
                              "Unlinked course"}
                            ). Link this course to Canvas anytime to organize
                            files into your course folder automatically.
                          </>
                        )}
                      </p>
                      {entry.submittedUrl && (
                        <div className="flex items-center gap-1.5 shrink-0">
                          <Button
                            size="xs"
                            variant="ghost"
                            onClick={() =>
                              void openExternalUrl(entry.submittedUrl!)
                            }
                          >
                            <ExternalLink className="size-3" />
                            Open on {platformInfo.shortLabel}
                          </Button>
                        </div>
                      )}
                    </div>

                    {isLinkingThisRow && (
                      <div
                        data-testid={`link-assignment-bar-${rowKey}`}
                        className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-border/70"
                      >
                        <span className="text-xs text-muted-foreground">
                          Select a Canvas assignment in{" "}
                          <span className="font-medium text-foreground">
                            {entry.courseCode || entry.courseName}
                          </span>
                          :
                        </span>
                        <NativeSelect
                          aria-label={`Link ${entry.assignmentName} to Canvas assignment`}
                          value=""
                          disabled={
                            loadingLinkableAssignments ||
                            submittingLinkId === entry.externalSubmissionId
                          }
                          onChange={(e) =>
                            void handleLinkToAssignment(entry, e.target.value)
                          }
                          className="text-xs max-w-[260px]"
                        >
                          <option value="">
                            {loadingLinkableAssignments
                              ? "Loading assignments…"
                              : linkableAssignments.length === 0
                                ? "No Canvas assignments found"
                                : "Choose assignment…"}
                          </option>
                          {linkableAssignments.map((a) => (
                            <option key={a.id} value={String(a.id)}>
                              {a.name}
                            </option>
                          ))}
                        </NativeSelect>
                      </div>
                    )}

                    {entry.attachments.length > 0 && (
                      <div className="flex flex-wrap items-center gap-3 pt-1">
                        {entry.attachments.map((att) => (
                          <div
                            key={att.id}
                            className="inline-flex items-center gap-1.5 text-xs"
                          >
                            <Paperclip className="size-3 text-muted-foreground shrink-0" />
                            <button
                              type="button"
                              onClick={() => {
                                if (appShellMounted) {
                                  openInspector({
                                    kind: "submission_attachment",
                                    attachment: att,
                                    courseId: entry.courseId,
                                    title: att.displayName,
                                  });
                                } else if (att.localPath) {
                                  void ipc
                                    .vaultOpenInDefaultApp(att.localPath)
                                    .then(() =>
                                      showToast(
                                        `Opened ${att.displayName}.`,
                                        "info",
                                      ),
                                    )
                                    .catch((err) =>
                                      showToast(
                                        normalizeIpcError(err).message,
                                        "error",
                                      ),
                                    );
                                }
                              }}
                              className="font-medium text-foreground hover:text-primary underline-offset-4 hover:underline cursor-pointer transition-colors duration-150"
                            >
                              {att.displayName}
                            </button>
                            {att.localPath && (
                              <button
                                type="button"
                                aria-label={`Reveal ${att.displayName} in ${fileManagerName()}`}
                                onClick={() => {
                                  void ipc
                                    .vaultRevealInOs(att.localPath!)
                                    .then(() =>
                                      showToast(
                                        `Revealed ${att.displayName} in ${fileManagerName()}.`,
                                        "info",
                                      ),
                                    )
                                    .catch((err) =>
                                      showToast(
                                        normalizeIpcError(err).message,
                                        "error",
                                      ),
                                    );
                                }}
                                className="text-muted-foreground hover:text-foreground cursor-pointer transition-colors duration-150"
                              >
                                <FolderOpen className="size-3" />
                              </button>
                            )}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </Card>
      )}
      {!appShellMounted && <ExternalCourseMappingDialog />}
    </div>
  );
}
