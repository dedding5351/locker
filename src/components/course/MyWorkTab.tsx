import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowLeft,
  Briefcase,
  FileCheck2,
  MessageSquare,
  Paperclip,
  RefreshCw,
  Search,
  X,
} from "lucide-react";
import { ipc } from "../../lib/ipc";
import type {
  AssignmentWithSubmissionSummary,
  ExternalSubmissionFileDto,
} from "../../lib/types";
import { formatDate } from "../../lib/aurora";
import { inferLibraryItemCategory } from "../../lib/format";
import { getAssignmentSourceBadges } from "../../lib/external-platforms";
import {
  isExternalAccountActive,
  useExternalAccounts,
  useExternalSyncActions,
} from "../../lib/use-external-sync";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import { Button, Card, EmptyState, Input, NativeSelect, Skeleton } from "../ui";
import { AssignmentSubmissionSplit } from "../my-work/AssignmentSubmissionSplit";
import { ExternalSubmissionCard } from "../my-work/ExternalSubmissionCard";

export interface MyWorkTabProps {
  courseId: number;
}

type CourseMyWorkStatusFilter =
  "" | "graded" | "submitted" | "pending_review" | "missing" | "unsubmitted";

type CourseMyWorkSortBy = "due" | "score" | "name";

function renderCalmGrade(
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

function computeNormalizedScore(
  a: Pick<AssignmentWithSubmissionSummary, "score" | "pointsPossible">,
): number | null {
  if (a.score == null || !Number.isFinite(a.score)) return null;
  if (
    a.pointsPossible != null &&
    Number.isFinite(a.pointsPossible) &&
    a.pointsPossible > 0
  ) {
    return a.score / a.pointsPossible;
  }
  return a.score;
}

export function MyWorkTab({ courseId }: MyWorkTabProps) {
  const appShellMounted = useUiStore((s) => s.appShellMounted);
  const openInspector = useUiStore((s) => s.openInspector);
  const activeInspectorTarget = useUiStore((s) =>
    s.inspectorStack.length > 0
      ? s.inspectorStack[s.inspectorStack.length - 1]
      : null,
  );
  // Inline fallback only when <CourseHub /> is rendered outside <AppShell />.
  const [selectedAssignmentId, setSelectedAssignmentId] = useState<
    number | null
  >(null);
  const [dismissedGradescopePrompt, setDismissedGradescopePrompt] =
    useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [statusFilter, setStatusFilter] =
    useState<CourseMyWorkStatusFilter>("");
  const [sortBy, setSortBy] = useState<CourseMyWorkSortBy>("due");

  useEffect(() => {
    setSelectedAssignmentId(null);
    setDismissedGradescopePrompt(false);
    setSearchQuery("");
    setStatusFilter("");
    setSortBy("due");
  }, [courseId]);

  const { data: assignments = [], isLoading } = useQuery({
    queryKey: ["course-assignments", courseId],
    queryFn: () => ipc.libraryGetCourseAssignments(courseId),
  });

  const { data: courseExternalSubmissions = [] } = useQuery({
    queryKey: ["course-external-submissions", courseId],
    queryFn: () => ipc.connectorListExternalSubmissions(courseId),
  });

  const unassignedExternalSubmissions = useMemo(
    () => courseExternalSubmissions.filter((sub) => sub.assignmentId == null),
    [courseExternalSubmissions],
  );

  const filteredAssignments = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const filtered = assignments.filter((a) => {
      if (q) {
        const matchesName = a.name.toLowerCase().includes(q);
        const matchesAtt = a.attachmentNames.some((n) =>
          n.toLowerCase().includes(q),
        );
        if (!matchesName && !matchesAtt) return false;
      }
      if (statusFilter) {
        if (statusFilter === "graded") {
          return a.workflowState === "graded" && !a.missing;
        }
        if (statusFilter === "submitted") {
          return a.workflowState === "submitted";
        }
        if (statusFilter === "pending_review") {
          return a.workflowState === "pending_review";
        }
        if (statusFilter === "missing") {
          return a.missing;
        }
        if (statusFilter === "unsubmitted") {
          return (
            !a.missing &&
            a.workflowState !== "graded" &&
            a.workflowState !== "submitted" &&
            a.workflowState !== "pending_review"
          );
        }
      }
      return true;
    });

    const sorted = [...filtered];
    sorted.sort((a, b) => {
      if (sortBy === "name") {
        return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
      }
      if (sortBy === "score") {
        const sa = computeNormalizedScore(a);
        const sb = computeNormalizedScore(b);
        if (sa != null && sb != null && sa !== sb) return sb - sa;
        if (sa != null && sb == null) return -1;
        if (sa == null && sb != null) return 1;
        return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
      }
      const ta = a.dueAt
        ? Date.parse(a.dueAt)
        : a.submittedAt
          ? Date.parse(a.submittedAt)
          : Number.NaN;
      const tb = b.dueAt
        ? Date.parse(b.dueAt)
        : b.submittedAt
          ? Date.parse(b.submittedAt)
          : Number.NaN;
      const hasA = Number.isFinite(ta);
      const hasB = Number.isFinite(tb);
      if (hasA && hasB && ta !== tb) return tb - ta;
      if (hasA !== hasB) return hasA ? -1 : 1;
      return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
    });
    return sorted;
  }, [assignments, searchQuery, statusFilter, sortBy]);

  const hasActiveFilters = Boolean(searchQuery.trim() || statusFilter);

  const { data: externalAccounts = [] } = useExternalAccounts();
  const {
    externalSnapshot,
    isExternalRunning,
    starting: startingExternalSync,
    startExternalSync,
  } = useExternalSyncActions();

  const gradescopeAccount = externalAccounts.find(
    (acct) => acct.platform === "gradescope" && isExternalAccountActive(acct),
  );
  const hasGradeOnlyGradescope =
    Boolean(gradescopeAccount) &&
    assignments.some(
      (a) =>
        a.externalPlatform === "gradescope" &&
        (a.externalSubmissionCount ?? 0) === 0 &&
        a.attachmentNames.length === 0,
    );
  const isGradescopeSyncing =
    startingExternalSync ||
    (isExternalRunning &&
      (!externalSnapshot.platform ||
        externalSnapshot.platform === "gradescope"));

  if (isLoading) {
    return (
      <div className="space-y-2">
        <Skeleton className="h-16" />
        <Skeleton className="h-16" />
      </div>
    );
  }

  const activeAssignmentId =
    appShellMounted &&
    activeInspectorTarget?.kind === "assignment" &&
    activeInspectorTarget.courseId === courseId
      ? activeInspectorTarget.assignmentId
      : null;

  function handleSelect(assignmentId: number, name: string) {
    if (appShellMounted) {
      openInspector(
        { kind: "assignment", assignmentId, courseId, title: name },
        { expanded: true },
      );
      return;
    }
    setSelectedAssignmentId(assignmentId);
  }

  function handlePreviewExternalFile(file: ExternalSubmissionFileDto) {
    openInspector({
      kind: "library_item",
      title: file.displayName,
      item: {
        id: `extfile:${file.id}`,
        courseId,
        source: "external_file",
        title: file.displayName,
        filename: file.filename,
        contentType: file.contentType,
        category: inferLibraryItemCategory(file.contentType, file.filename),
        sizeBytes: file.sizeBytes,
        status: file.downloadStatus,
        domain: null,
        originalUrl: null,
        localPath: file.localPath ?? null,
        assetUrl: file.assetUrl ?? null,
        snapshotAssetUrl: null,
        readingTimeMin: null,
        discoveredVia: "external_connector",
        updatedAt: null,
      },
    });
  }

  if (!appShellMounted && selectedAssignmentId != null) {
    return (
      <div className="space-y-3">
        <div>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => setSelectedAssignmentId(null)}
          >
            <ArrowLeft className="size-3.5" />
            Back to Assignments
          </Button>
        </div>
        <div className="overflow-hidden rounded-xl border border-border/70 bg-card">
          <AssignmentSubmissionSplit assignmentId={selectedAssignmentId} />
        </div>
      </div>
    );
  }

  if (assignments.length === 0 && unassignedExternalSubmissions.length === 0) {
    return (
      <EmptyState
        icon={<Briefcase className="size-5" />}
        title="No assignments found"
        description="No Canvas assignments were archived for this course."
      />
    );
  }

  return (
    <div className="space-y-3">
      {hasGradeOnlyGradescope &&
        !dismissedGradescopePrompt &&
        gradescopeAccount && (
          <div
            data-testid="gradescope-sync-prompt-bar"
            className="rounded-xl border border-[var(--status-info-border)] bg-[var(--status-info-bg)]/65 px-4 py-2.5 flex flex-wrap items-center justify-between gap-3"
          >
            <div className="flex items-center gap-2.5 min-w-0 flex-1">
              <FileCheck2
                className="size-4 shrink-0 text-[var(--status-info)]"
                aria-hidden="true"
              />
              <p className="text-[13px] text-foreground leading-snug">
                Gradescope submissions detected — pull graded PDFs &amp; rubrics
                into My Work
              </p>
            </div>
            <div className="flex items-center gap-1.5 shrink-0">
              <Button
                size="xs"
                variant="default"
                disabled={isExternalRunning || startingExternalSync}
                onClick={() =>
                  void startExternalSync(
                    { accountId: gradescopeAccount.id, courseId },
                    "Gradescope",
                  )
                }
              >
                <RefreshCw
                  className={cn(
                    "size-3",
                    isGradescopeSyncing && "motion-safe:animate-spin",
                  )}
                />
                {isGradescopeSyncing ? "Syncing…" : "Sync Gradescope"}
              </Button>
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label="Dismiss Gradescope sync prompt"
                className="size-6.5 text-muted-foreground hover:text-foreground"
                onClick={() => setDismissedGradescopePrompt(true)}
              >
                <X className="size-3.5" />
              </Button>
            </div>
          </div>
        )}

      {/* Compact search + status filter + sort bar */}
      {assignments.length > 0 && (
        <div
          data-testid="course-my-work-toolbar"
          className="flex flex-wrap items-center gap-2"
        >
          <div className="relative flex-1 min-w-[200px]">
            <Search className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              aria-label="Filter course assignments"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Filter assignments or submitted files…"
              className="pl-8"
            />
          </div>

          <NativeSelect
            aria-label="Filter course assignments by status"
            value={statusFilter}
            onChange={(e) =>
              setStatusFilter(e.target.value as CourseMyWorkStatusFilter)
            }
          >
            <option value="">All Statuses</option>
            <option value="graded">Graded</option>
            <option value="submitted">Submitted</option>
            <option value="pending_review">Pending review</option>
            <option value="missing">Missing</option>
            <option value="unsubmitted">Unsubmitted</option>
          </NativeSelect>

          <NativeSelect
            aria-label="Sort course assignments"
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as CourseMyWorkSortBy)}
          >
            <option value="due">Sort: Due / Recent</option>
            <option value="score">Sort: Score</option>
            <option value="name">Sort: Name</option>
          </NativeSelect>
        </div>
      )}

      {assignments.length > 0 && filteredAssignments.length === 0 ? (
        <EmptyState
          icon={<Briefcase className="size-5" />}
          title="No matching assignments"
          description="Try clearing your search or status filter."
          action={
            hasActiveFilters ? (
              <Button
                size="sm"
                variant="outline"
                onClick={() => {
                  setSearchQuery("");
                  setStatusFilter("");
                }}
              >
                Clear filters
              </Button>
            ) : undefined
          }
        />
      ) : (
        filteredAssignments.length > 0 && (
          <Card
            className="divide-y divide-border overflow-hidden"
            data-testid="course-my-work-list"
          >
            {filteredAssignments.map((a) => {
              const isGraded = a.workflowState === "graded";
              const isSubmitted = a.workflowState === "submitted";
              const isPendingReview = a.workflowState === "pending_review";
              const isMissingZero =
                a.missing && (a.score == null || a.score <= 0);
              const isActive = activeAssignmentId === a.id;
              const sourceBadges = getAssignmentSourceBadges({
                externalPlatform: a.externalPlatform,
                submissionType: a.submissionType,
                submissionTypes: a.submissionTypes,
                isQuizLti: a.isQuizLti,
                externalSubmissionCount: a.externalSubmissionCount,
                hasManualLocalSubmission: a.hasManualLocalSubmission,
              });
              const gradeNode = renderCalmGrade(
                a.score,
                a.pointsPossible,
                a.grade,
                isMissingZero,
              );
              const showCopiesCount =
                (a.externalSubmissionCount ?? 0) > 0 &&
                !sourceBadges.some(
                  (b) =>
                    b.key === "attached_locally" ||
                    b.key === "platform:manual_local",
                );

              return (
                <div
                  key={a.id}
                  onClick={() => handleSelect(a.id, a.name)}
                  role="button"
                  tabIndex={0}
                  aria-current={isActive ? "true" : undefined}
                  data-active={isActive ? "true" : undefined}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      handleSelect(a.id, a.name);
                    }
                  }}
                  className={cn(
                    "flex flex-wrap items-center justify-between gap-4 px-4 py-3 border-l-2 cursor-pointer outline-none transition-[background-color,border-color] duration-150 ease-[var(--ease-out-quart)] focus-visible:bg-[var(--surface-hover)]",
                    isActive
                      ? "bg-accent/60 border-l-primary"
                      : "border-l-transparent hover:bg-[var(--surface-hover)]",
                  )}
                >
                  <div className="min-w-0 flex-1 space-y-1">
                    <p className="text-[13.5px] font-semibold text-foreground truncate">
                      {a.name}
                    </p>

                    <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground tabular-nums">
                      {sourceBadges.map((sb, idx) => (
                        <span
                          key={sb.key}
                          className="inline-flex items-center gap-1.5"
                        >
                          {idx > 0 && (
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/50"
                            >
                              ·
                            </span>
                          )}
                          <span className="text-secondary-foreground">
                            {sb.label}
                          </span>
                        </span>
                      ))}
                      {a.dueAt && (
                        <>
                          {sourceBadges.length > 0 && (
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/50"
                            >
                              ·
                            </span>
                          )}
                          <span>Due {formatDate(a.dueAt)}</span>
                        </>
                      )}
                      {a.pointsPossible != null && a.score == null && (
                        <>
                          {(sourceBadges.length > 0 || Boolean(a.dueAt)) && (
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/50"
                            >
                              ·
                            </span>
                          )}
                          <span>{a.pointsPossible} pts</span>
                        </>
                      )}
                      {showCopiesCount && (
                        <>
                          {(sourceBadges.length > 0 ||
                            Boolean(a.dueAt) ||
                            (a.pointsPossible != null && a.score == null)) && (
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/50"
                            >
                              ·
                            </span>
                          )}
                          <span>
                            {a.externalSubmissionCount}{" "}
                            {a.externalSubmissionCount === 1
                              ? "copy"
                              : "copies"}{" "}
                            saved
                          </span>
                        </>
                      )}
                      {a.attachmentNames.length > 0 && (
                        <>
                          {(sourceBadges.length > 0 ||
                            Boolean(a.dueAt) ||
                            (a.pointsPossible != null && a.score == null) ||
                            showCopiesCount) && (
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/50"
                            >
                              ·
                            </span>
                          )}
                          <span className="inline-flex flex-wrap items-center gap-1">
                            <Paperclip className="size-3 text-muted-foreground shrink-0" />
                            {a.attachmentNames.map((name, idx) => (
                              <span key={name}>
                                {idx > 0 ? ", " : ""}
                                {name}
                              </span>
                            ))}
                          </span>
                        </>
                      )}
                    </div>
                  </div>

                  <div className="flex items-center gap-2.5 shrink-0">
                    {a.commentsCount > 0 && (
                      <span className="inline-flex items-center gap-1 text-xs text-muted-foreground tabular-nums">
                        <MessageSquare className="size-3.5" />
                        {a.commentsCount}
                      </span>
                    )}
                    {a.late && (
                      <span className="text-xs font-medium text-[var(--status-warning)]">
                        Late
                      </span>
                    )}
                    {a.missing && (
                      <span className="rounded-sm bg-[var(--status-error-bg)] px-1.5 py-0.5 text-xs font-medium text-[var(--status-error)]">
                        Missing
                      </span>
                    )}
                    {gradeNode ? (
                      gradeNode
                    ) : !a.missing ? (
                      <span
                        className={cn(
                          "text-xs",
                          isPendingReview
                            ? "font-medium text-[var(--status-warning)]"
                            : "text-muted-foreground",
                        )}
                      >
                        {isGraded
                          ? "Graded"
                          : isSubmitted
                            ? "Submitted"
                            : isPendingReview
                              ? "Pending review"
                              : "Unsubmitted"}
                      </span>
                    ) : null}
                  </div>
                </div>
              );
            })}
          </Card>
        )
      )}

      {unassignedExternalSubmissions.length > 0 && (
        <section
          data-testid="course-unassigned-external-submissions"
          className="space-y-2.5 pt-2"
        >
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <h3 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
              External Submissions{" "}
              <span className="font-normal tabular-nums text-muted-foreground">
                ({unassignedExternalSubmissions.length})
              </span>
            </h3>
            <span className="text-xs text-muted-foreground">
              Linked to this course · Link to an assignment anytime
            </span>
          </div>
          <div className="space-y-3">
            {unassignedExternalSubmissions.map((extSub) => (
              <ExternalSubmissionCard
                key={extSub.id}
                submission={extSub}
                courseId={courseId}
                courseAssignments={assignments}
                onPreviewFile={handlePreviewExternalFile}
              />
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
