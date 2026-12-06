import { useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  FileCheck2,
  FileCode2,
  FileText,
  FolderOpen,
  Link2,
  MessageSquareWarning,
  Paperclip,
  Terminal,
  XCircle,
} from "lucide-react";
import type {
  AssignmentWithSubmissionSummary,
  ExternalSubmissionDto,
  ExternalSubmissionFileDto,
} from "../../lib/types";
import {
  classifyFileKind,
  formatBytes,
  formatDateTime,
} from "../../lib/aurora";
import {
  getPlatformInfo,
  parseGradescopeAutograderJson,
  parseGradescopeRegradesJson,
  parseGradescopeRubricJson,
} from "../../lib/external-platforms";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import { fileManagerName } from "../../lib/platform";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  NativeSelect,
} from "../ui";
import { PdfReader } from "../readers";

export interface ExternalSubmissionCardProps {
  submission: ExternalSubmissionDto;
  courseId: number;
  currentAssignmentId?: number | null;
  courseAssignments?: AssignmentWithSubmissionSummary[];
  onPreviewFile: (file: ExternalSubmissionFileDto) => void;
  onRelinked?: () => void;
}

function formatFileRole(role: string): string {
  switch (role) {
    case "graded_pdf":
      return "Graded Copy";
    case "original_pdf":
      return "Original PDF";
    case "code_file":
      return "Code";
    case "autograder_log":
      return "Autograder Log";
    case "repo_archive":
    case "code_archive":
    case "submission_archive":
      return "Submission Archive";
    case "manual_attachment":
      return "Local Attachment";
    default:
      return "File";
  }
}

function isPdfFile(file: ExternalSubmissionFileDto): boolean {
  return classifyFileKind(file.contentType, file.filename) === "pdf";
}

export function ExternalSubmissionCard({
  submission,
  courseId,
  currentAssignmentId = null,
  courseAssignments = [],
  onPreviewFile,
  onRelinked,
}: ExternalSubmissionCardProps) {
  const showToast = useUiStore((s) => s.showToast);
  const queryClient = useQueryClient();
  const platformInfo = getPlatformInfo(submission.platform);

  const gradedPdf = useMemo(
    () =>
      submission.files.find(
        (f) =>
          f.fileRole === "graded_pdf" ||
          (isPdfFile(f) && f.displayName.toLowerCase().includes("graded")),
      ) ?? null,
    [submission.files],
  );

  const originalPdf = useMemo(
    () =>
      submission.files.find(
        (f) =>
          f.fileRole === "original_pdf" ||
          (isPdfFile(f) &&
            f.id !== gradedPdf?.id &&
            f.displayName.toLowerCase().includes("original")),
      ) ?? null,
    [submission.files, gradedPdf?.id],
  );

  const firstPdf = useMemo(
    () => gradedPdf ?? originalPdf ?? submission.files.find(isPdfFile) ?? null,
    [gradedPdf, originalPdf, submission.files],
  );

  const [activePdfRole, setActivePdfRole] = useState<"graded" | "original">(
    gradedPdf ? "graded" : "original",
  );
  const [showInlinePdf, setShowInlinePdf] = useState<boolean>(
    (submission.platform === "gradescope" ||
      submission.platform === "manual_local") &&
      Boolean(firstPdf),
  );
  const [expandedTests, setExpandedTests] = useState<Set<string>>(new Set());
  const [relinking, setRelinking] = useState(false);
  const [showLinkControl, setShowLinkControl] = useState(false);

  const activePdfFile =
    gradedPdf || originalPdf
      ? activePdfRole === "graded"
        ? (gradedPdf ?? originalPdf)
        : (originalPdf ?? gradedPdf)
      : firstPdf;

  const rubric = useMemo(
    () => parseGradescopeRubricJson(submission.rubricJson),
    [submission.rubricJson],
  );
  const autograder = useMemo(
    () => parseGradescopeAutograderJson(submission.autograderJson),
    [submission.autograderJson],
  );
  const regrades = useMemo(
    () => parseGradescopeRegradesJson(submission.regradesJson),
    [submission.regradesJson],
  );

  function toggleTest(key: string) {
    setExpandedTests((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  async function handleChangeLinkedAssignment(nextRaw: string) {
    setRelinking(true);
    try {
      const nextAssignmentId = nextRaw ? Number(nextRaw) : null;
      await ipc.connectorLinkSubmission(submission.id, nextAssignmentId);
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["course-assignments", courseId],
        }),
        queryClient.invalidateQueries({ queryKey: ["course-assignments"] }),
        queryClient.invalidateQueries({ queryKey: ["assignment-detail"] }),
        queryClient.invalidateQueries({
          queryKey: ["course-external-submissions", courseId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["course-external-submissions"],
        }),
        queryClient.invalidateQueries({ queryKey: ["global-my-work"] }),
        queryClient.invalidateQueries({ queryKey: ["global-my-work-all"] }),
      ]);
      showToast(
        nextAssignmentId != null
          ? "Updated linked Canvas assignment."
          : "Unlinked external submission from this assignment.",
        "success",
      );
      setShowLinkControl(false);
      onRelinked?.();
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setRelinking(false);
    }
  }

  const passedTestsCount = useMemo(() => {
    if (!autograder) return 0;
    return autograder.tests.filter((t) => {
      if (t.status) return t.status.toLowerCase() === "passed";
      if (t.score != null && t.maxScore != null) return t.score >= t.maxScore;
      return false;
    }).length;
  }, [autograder]);

  const PlatformIcon =
    submission.platform === "gradescope" ? FileCheck2 : Paperclip;

  return (
    <div
      data-testid={`external-submission-${submission.id}`}
      className="rounded-xl border border-border/80 bg-card overflow-hidden divide-y divide-border"
    >
      {/* Card Header */}
      <div className="px-4 py-3 bg-[var(--surface-sunken)]/45 flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <p className="text-[14px] font-semibold text-foreground truncate">
            {submission.title}
          </p>
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground tabular-nums">
            <PlatformIcon className="size-3.5 text-muted-foreground shrink-0" />
            <span className="font-medium text-secondary-foreground">
              {platformInfo.label}
            </span>
            {submission.status && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span className="capitalize">{submission.status}</span>
              </>
            )}
            {submission.submittedAt && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span>Submitted {formatDateTime(submission.submittedAt)}</span>
              </>
            )}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2 shrink-0">
          {submission.score != null && (
            <span className="text-[14px] font-semibold tabular-nums text-foreground mr-0.5">
              {submission.score}
              {submission.maxScore != null
                ? ` / ${submission.maxScore}`
                : " pts"}
            </span>
          )}
          {submission.feedbackMdPath && (
            <Button
              size="xs"
              variant="outline"
              onClick={() => {
                void ipc
                  .vaultRevealInOs(submission.feedbackMdPath!)
                  .then(() =>
                    showToast(
                      `Revealed external feedback in ${fileManagerName()}.`,
                      "info",
                    ),
                  )
                  .catch((err) =>
                    showToast(normalizeIpcError(err).message, "error"),
                  );
              }}
            >
              <FolderOpen className="size-3" />
              Feedback
            </Button>
          )}
          {submission.sourceUrl && (
            <Button
              size="xs"
              variant="outline"
              onClick={() => void openExternalUrl(submission.sourceUrl!)}
            >
              <ExternalLink className="size-3" />
              Open on {platformInfo.shortLabel}
            </Button>
          )}
          {submission.platform !== "manual_local" &&
            courseAssignments.length > 0 && (
              <Button
                size="xs"
                variant={submission.assignmentId == null ? "outline" : "ghost"}
                onClick={() => setShowLinkControl((prev) => !prev)}
              >
                <Link2 className="size-3" />
                {submission.assignmentId == null ? "Link Assignment" : "Link"}
              </Button>
            )}
        </div>
      </div>

      {/* Optional manual assignment link/unlink bar */}
      {showLinkControl && courseAssignments.length > 0 && (
        <div className="px-4 py-2.5 bg-[var(--surface-sunken)]/30 flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs text-muted-foreground">
            Linked Canvas assignment:
          </span>
          <NativeSelect
            aria-label={`Linked Canvas assignment for ${submission.title}`}
            value={
              submission.assignmentId != null
                ? String(submission.assignmentId)
                : currentAssignmentId != null
                  ? String(currentAssignmentId)
                  : ""
            }
            disabled={relinking}
            onChange={(e) => void handleChangeLinkedAssignment(e.target.value)}
            className="text-xs max-w-[260px]"
          >
            <option value="">Unlinked (Course-level only)</option>
            {courseAssignments.map((a) => (
              <option key={a.id} value={String(a.id)}>
                {a.name}
              </option>
            ))}
          </NativeSelect>
        </div>
      )}

      {/* Inline PDF Preview (Gradescope Graded/Original copies + Manual Local PDFs) */}
      {firstPdf && (
        <div
          className="p-3.5 space-y-2.5"
          data-testid={
            gradedPdf || originalPdf
              ? "gradescope-pdf-preview-section"
              : "inline-pdf-preview-section"
          }
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            {gradedPdf || originalPdf ? (
              <div
                role="group"
                aria-label="Gradescope PDF copy selector"
                className="inline-flex rounded-lg bg-[var(--surface-sunken)] p-0.5"
              >
                {gradedPdf && (
                  <button
                    type="button"
                    aria-pressed={activePdfFile?.id === gradedPdf.id}
                    onClick={() => {
                      setActivePdfRole("graded");
                      setShowInlinePdf(true);
                    }}
                    className={cn(
                      "px-2.5 py-1 rounded-md text-xs font-medium cursor-pointer transition-[background-color,color] duration-150",
                      activePdfFile?.id === gradedPdf.id
                        ? "bg-card text-foreground shadow-2xs"
                        : "text-muted-foreground hover:text-foreground",
                    )}
                  >
                    Graded Copy PDF
                  </button>
                )}
                {originalPdf && (
                  <button
                    type="button"
                    aria-pressed={activePdfFile?.id === originalPdf.id}
                    onClick={() => {
                      setActivePdfRole("original");
                      setShowInlinePdf(true);
                    }}
                    className={cn(
                      "px-2.5 py-1 rounded-md text-xs font-medium cursor-pointer transition-[background-color,color] duration-150",
                      activePdfFile?.id === originalPdf.id
                        ? "bg-card text-foreground shadow-2xs"
                        : "text-muted-foreground hover:text-foreground",
                    )}
                  >
                    Original PDF
                  </button>
                )}
              </div>
            ) : (
              <div className="flex items-center gap-1.5 min-w-0 text-xs font-medium text-muted-foreground">
                <FileText className="size-3.5 shrink-0" />
                <span className="truncate">Inline PDF Preview</span>
              </div>
            )}

            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant="ghost"
                onClick={() => setShowInlinePdf((prev) => !prev)}
              >
                {showInlinePdf ? "Hide Preview" : "Show Inline Preview"}
              </Button>
              {activePdfFile && (
                <Button
                  size="xs"
                  variant="secondary"
                  onClick={() => onPreviewFile(activePdfFile)}
                >
                  Open Full Viewer
                </Button>
              )}
            </div>
          </div>

          {showInlinePdf && activePdfFile && (
            <div className="h-[360px] rounded-lg bg-[var(--surface-sunken)] overflow-hidden">
              <PdfReader
                key={activePdfFile.id}
                title={activePdfFile.displayName}
                assetUrl={activePdfFile.assetUrl}
                localPath={activePdfFile.localPath}
                sizeBytes={activePdfFile.sizeBytes}
                downloadStatus={activePdfFile.downloadStatus}
                errorMessage={activePdfFile.errorMessage}
                courseId={courseId}
              />
            </div>
          )}
        </div>
      )}

      {/* Gradescope Rubric Breakdown Table */}
      {rubric && (
        <div
          className="p-4 space-y-2.5"
          data-testid="gradescope-rubric-section"
        >
          <h4 className="text-[13.5px] font-semibold text-foreground">
            Rubric Breakdown
          </h4>
          {rubric.items.length > 0 && (
            <div className="overflow-x-auto border-y border-border">
              <table className="w-full text-left text-xs border-collapse">
                <thead>
                  <tr className="bg-[var(--surface-sunken)] text-muted-foreground border-b border-border">
                    <th className="px-3 py-2 font-medium">Question</th>
                    <th className="px-3 py-2 font-medium">Criterion</th>
                    <th className="px-3 py-2 font-medium text-right">Points</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-border">
                  {rubric.items.map((item) => (
                    <tr
                      key={item.id}
                      className={cn(
                        item.applied
                          ? "bg-card text-foreground"
                          : "bg-[var(--surface-sunken)]/35 text-muted-foreground",
                      )}
                    >
                      <td className="px-3 py-2 font-medium align-top break-words">
                        {item.questionTitle ?? "—"}
                      </td>
                      <td className="px-3 py-2 align-top">
                        <div className="flex items-start gap-1.5">
                          {item.applied && (
                            <CheckCircle2 className="size-3.5 text-[var(--status-success)] shrink-0 mt-0.5" />
                          )}
                          <div>
                            <p className="leading-snug">{item.description}</p>
                            {item.comment && (
                              <p className="text-muted-foreground italic mt-0.5">
                                “{item.comment}”
                              </p>
                            )}
                          </div>
                        </div>
                      </td>
                      <td className="px-3 py-2 text-right font-semibold tabular-nums align-top whitespace-nowrap">
                        {item.weight != null
                          ? item.weight > 0
                            ? `+${item.weight}`
                            : String(item.weight)
                          : "—"}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {rubric.comments.length > 0 && (
            <div className="space-y-1.5">
              {rubric.comments.map((comment, idx) => (
                <p
                  key={idx}
                  className="text-xs text-muted-foreground italic border-l-2 border-border pl-2.5"
                >
                  “{comment}”
                </p>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Gradescope Autograder Test Results Accordion */}
      {autograder && (
        <div
          className="p-4 space-y-2.5"
          data-testid="gradescope-autograder-section"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h4 className="text-[13.5px] font-semibold text-foreground flex items-center gap-1.5">
              <Terminal className="size-3.5 text-muted-foreground" />
              Autograder Tests
            </h4>
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground tabular-nums">
              {autograder.tests.length > 0 && (
                <span>
                  {passedTestsCount} / {autograder.tests.length} passed
                </span>
              )}
              {autograder.tests.length > 0 && autograder.score != null && (
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
              )}
              {autograder.score != null && (
                <span className="font-semibold text-foreground">
                  {autograder.score}
                  {autograder.maxScore != null
                    ? ` / ${autograder.maxScore}`
                    : ""}
                </span>
              )}
            </div>
          </div>

          {autograder.output && (
            <pre className="rounded-lg bg-[var(--surface-sunken)] p-2.5 text-xs font-mono text-foreground/85 overflow-x-auto whitespace-pre-wrap">
              {autograder.output}
            </pre>
          )}

          {autograder.tests.length > 0 && (
            <div className="divide-y divide-border border-y border-border">
              {autograder.tests.map((test, idx) => {
                const key = `${test.name}-${idx}`;
                const isOpen = expandedTests.has(key);
                const passed =
                  test.status?.toLowerCase() === "passed" ||
                  (test.status == null &&
                    test.score != null &&
                    test.maxScore != null &&
                    test.score >= test.maxScore);
                return (
                  <Collapsible
                    key={key}
                    open={isOpen}
                    onOpenChange={() => toggleTest(key)}
                  >
                    <CollapsibleTrigger asChild>
                      <button
                        type="button"
                        className="w-full px-2 py-2 flex items-center justify-between gap-2 text-left hover:bg-[var(--surface-hover)] cursor-pointer transition-colors duration-150"
                      >
                        <div className="flex items-center gap-2 min-w-0">
                          {isOpen ? (
                            <ChevronDown className="size-3.5 text-muted-foreground shrink-0" />
                          ) : (
                            <ChevronRight className="size-3.5 text-muted-foreground shrink-0" />
                          )}
                          {passed ? (
                            <CheckCircle2 className="size-3.5 text-[var(--status-success)] shrink-0" />
                          ) : (
                            <XCircle className="size-3.5 text-[var(--status-error)] shrink-0" />
                          )}
                          <span className="text-xs font-medium text-foreground truncate">
                            {test.name}
                          </span>
                        </div>
                        <div className="flex items-center gap-2 shrink-0 text-xs tabular-nums">
                          {test.score != null && test.maxScore != null && (
                            <span className="font-semibold text-secondary-foreground">
                              {test.score}/{test.maxScore}
                            </span>
                          )}
                          <span
                            className={cn(
                              "font-medium",
                              passed
                                ? "text-[var(--status-success)]"
                                : "text-[var(--status-error)]",
                            )}
                          >
                            {passed ? "Passed" : "Failed"}
                          </span>
                        </div>
                      </button>
                    </CollapsibleTrigger>
                    <CollapsibleContent>
                      <div className="px-3 pb-3 pt-2 bg-[var(--surface-sunken)]">
                        <pre className="text-xs font-mono text-foreground/85 whitespace-pre-wrap overflow-x-auto">
                          {test.output || "No output captured for this test."}
                        </pre>
                      </div>
                    </CollapsibleContent>
                  </Collapsible>
                );
              })}
            </div>
          )}
        </div>
      )}

      {/* Gradescope Regrade Requests */}
      {regrades.length > 0 && (
        <div
          className="p-4 space-y-2.5"
          data-testid="gradescope-regrades-section"
        >
          <h4 className="text-[13.5px] font-semibold text-foreground flex items-center gap-1.5">
            <MessageSquareWarning className="size-3.5 text-muted-foreground" />
            Regrade Requests{" "}
            <span className="font-normal tabular-nums text-muted-foreground">
              ({regrades.length})
            </span>
          </h4>
          <div className="divide-y divide-border border-t border-border">
            {regrades.map((rg) => (
              <div
                key={rg.id}
                className="py-2.5 first:pt-2.5 last:pb-0 space-y-1 text-xs"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-semibold text-foreground">
                    {rg.questionTitle ?? "Regrade Request"}
                  </span>
                  {rg.status && (
                    <span className="capitalize text-muted-foreground">
                      {rg.status}
                    </span>
                  )}
                </div>
                {rg.studentComment && (
                  <p className="text-foreground/85 leading-relaxed">
                    <span className="font-medium text-muted-foreground">
                      Request:{" "}
                    </span>
                    {rg.studentComment}
                  </p>
                )}
                {rg.staffResponse && (
                  <p className="text-foreground/85 leading-relaxed border-l-2 border-primary/40 pl-2">
                    <span className="font-medium text-muted-foreground">
                      Staff response:{" "}
                    </span>
                    {rg.staffResponse}
                  </p>
                )}
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Archived Files for this External Submission */}
      {submission.files.length > 0 && (
        <div className="p-4 space-y-2">
          <p className="text-xs font-medium text-muted-foreground">
            Archived Files ({submission.files.length})
          </p>
          <div className="divide-y divide-border border-t border-border">
            {submission.files.map((file) => {
              const kind = classifyFileKind(file.contentType, file.filename);
              return (
                <div
                  key={file.id}
                  className="flex flex-wrap items-center justify-between gap-2 py-2 px-1 hover:bg-[var(--surface-hover)] transition-colors duration-150"
                >
                  <button
                    type="button"
                    onClick={() => onPreviewFile(file)}
                    className="flex items-start gap-2.5 min-w-[150px] flex-1 text-left cursor-pointer"
                  >
                    <span className="mt-0.5 text-muted-foreground shrink-0">
                      {kind === "code_text" ? (
                        <FileCode2 className="size-4" />
                      ) : (
                        <FileText className="size-4" />
                      )}
                    </span>
                    <div className="min-w-0">
                      <p className="text-[13px] font-medium text-foreground truncate">
                        {file.displayName}
                      </p>
                      <p className="text-xs text-muted-foreground tabular-nums">
                        {formatFileRole(file.fileRole)} ·{" "}
                        {formatBytes(file.sizeBytes)}
                      </p>
                    </div>
                  </button>
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      size="xs"
                      variant="secondary"
                      onClick={() => onPreviewFile(file)}
                    >
                      Preview
                    </Button>
                    {file.localPath && (
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        className="size-6"
                        aria-label={`Reveal ${file.displayName} in ${fileManagerName()}`}
                        onClick={() => {
                          void ipc
                            .vaultRevealInOs(file.localPath!)
                            .then(() =>
                              showToast(
                                `Revealed file in ${fileManagerName()}.`,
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
                      >
                        <FolderOpen className="size-3.5" />
                      </Button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
