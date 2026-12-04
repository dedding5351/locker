import { useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import {
  Award,
  Calendar,
  CheckCircle2,
  ExternalLink,
  FileCode2,
  FileText,
  FolderOpen,
  Globe,
  Link2,
  MessageSquare,
  Paperclip,
  Settings2,
  Upload,
} from "lucide-react";
import {
  ipc,
  normalizeIpcError,
  openExternalUrl,
  pickLocalFile,
} from "../../lib/ipc";
import type {
  ExternalSubmissionFileDto,
  SubmissionAttachmentDto,
  SubmissionCommentAttachmentDto,
} from "../../lib/types";
import {
  classifyFileKind,
  formatBytes,
  formatDate,
  formatDateTime,
} from "../../lib/aurora";
import { inferLibraryItemCategory } from "../../lib/format";
import {
  detectPlatformFromResource,
  formatScoreOrGrade,
  getAssignmentSourceBadges,
  getPlatformInfo,
} from "../../lib/external-platforms";
import { fileManagerName } from "../../lib/platform";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import { Badge, Button, Skeleton } from "../ui";
import { MarkdownLink, ReferencedReadingsTray } from "../readers";
import { ExternalSubmissionCard } from "./ExternalSubmissionCard";

export interface AssignmentSubmissionSplitProps {
  assignmentId: number;
}

export function AssignmentSubmissionSplit({
  assignmentId,
}: AssignmentSubmissionSplitProps) {
  const pushInspector = useUiStore((s) => s.pushInspector);
  const openSettings = useUiStore((s) => s.openSettings);
  const showToast = useUiStore((s) => s.showToast);
  const queryClient = useQueryClient();
  const [attachingLocal, setAttachingLocal] = useState(false);

  const { data: detail, isLoading } = useQuery({
    queryKey: ["assignment-detail", assignmentId],
    queryFn: () => ipc.libraryGetAssignmentDetail(assignmentId),
  });

  const { data: courseAssignments = [] } = useQuery({
    queryKey: ["course-assignments", detail?.courseId],
    enabled: Boolean(
      detail?.courseId && (detail.externalSubmissions?.length ?? 0) > 0,
    ),
    queryFn: () => ipc.libraryGetCourseAssignments(detail!.courseId),
  });

  // Group comment attachments by commentId, merging both comment.attachments and top-level detail.commentAttachments
  const commentAttachmentsMap = useMemo(() => {
    const map = new Map<number, SubmissionCommentAttachmentDto[]>();
    const addAtt = (att: SubmissionCommentAttachmentDto) => {
      const existing = map.get(att.commentId) ?? [];
      if (!existing.some((e) => e.id === att.id)) {
        existing.push(att);
        map.set(att.commentId, existing);
      }
    };
    for (const c of detail?.submission?.comments ?? []) {
      for (const att of c.attachments ?? []) {
        addAtt(att);
      }
    }
    for (const att of detail?.commentAttachments ?? []) {
      addAtt(att);
    }
    return map;
  }, [detail?.submission?.comments, detail?.commentAttachments]);

  if (isLoading || !detail) {
    return (
      <div className="p-5 space-y-4">
        <Skeleton className="h-7 w-72" />
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <Skeleton className="h-80" />
          <Skeleton className="h-80" />
        </div>
      </div>
    );
  }

  const sub = detail.submission;
  const externalSubmissions = detail.externalSubmissions ?? [];
  const hasManualLocalSubmission = externalSubmissions.some(
    (s) => s.platform === "manual_local",
  );
  const sourceBadges = getAssignmentSourceBadges({
    externalPlatform: detail.externalPlatform,
    submissionType: sub?.submissionType,
    submissionTypes: detail.submissionTypes,
    submittedUrl: sub?.submittedUrl,
    isQuizLti: detail.isQuizLti,
    externalSubmissionCount: externalSubmissions.length,
    hasManualLocalSubmission,
  });
  const headerScoreLabel = formatScoreOrGrade(
    sub?.score,
    detail.pointsPossible,
    sub?.grade,
  );

  // Detect best platform hint & launch URL for external/empty state card
  const detectedPlatformKind =
    detail.externalPlatform ??
    (detail.isQuizLti
      ? "new_quizzes"
      : sub?.submittedUrl
        ? detectPlatformFromResource({
            originalUrl: sub.submittedUrl,
            finalUrl: null,
            domain: null,
            title: null,
            anchorText: null,
          })
        : null);
  const platformInfo = detectedPlatformKind
    ? getPlatformInfo(detectedPlatformKind)
    : null;
  const externalLaunchUrl =
    detail.externalToolUrl ?? sub?.submittedUrl ?? detail.htmlUrl;

  const hasCanvasUploadedFiles = (sub?.attachments.length ?? 0) > 0;
  const hasCanvasTextOrUrl = Boolean(sub?.bodyMd || sub?.submittedUrl);
  const hasExternalSubmissions = externalSubmissions.length > 0;
  const showEmptyOrExternalCard =
    !hasCanvasUploadedFiles && !hasExternalSubmissions && !sub?.bodyMd;

  function handlePreviewAttachment(att: SubmissionAttachmentDto) {
    pushInspector({
      kind: "submission_attachment",
      attachment: att,
      courseId: detail!.courseId,
      title: att.displayName,
    });
  }

  function handlePreviewCommentAttachment(att: SubmissionCommentAttachmentDto) {
    pushInspector({
      kind: "submission_attachment",
      attachment: {
        id: att.id,
        submissionId: sub?.id ?? 0,
        assignmentId: detail!.id,
        courseId: detail!.courseId,
        displayName: att.displayName,
        filename: att.filename,
        contentType: att.contentType,
        sizeBytes: att.sizeBytes,
        sourceUrl: null,
        localPath: att.localPath ?? null,
        assetUrl: att.assetUrl ?? null,
        downloadStatus: att.downloadStatus,
        errorMessage: att.errorMessage ?? null,
      },
      courseId: detail!.courseId,
      title: att.displayName,
    });
  }

  function handlePreviewExternalFile(file: ExternalSubmissionFileDto) {
    pushInspector({
      kind: "library_item",
      title: file.displayName,
      item: {
        id: `extfile:${file.id}`,
        courseId: detail!.courseId,
        source: "external_file",
        title: file.displayName,
        filename: file.filename,
        contentType: file.contentType,
        category: inferLibraryItemCategory(file.contentType, file.filename),
        sizeBytes: file.sizeBytes,
        status: file.downloadStatus,
        errorMessage: file.errorMessage ?? null,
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

  async function handleAttachLocalSubmission() {
    setAttachingLocal(true);
    try {
      const picked = await pickLocalFile({
        title: `Attach local submission for ${detail!.name}`,
        extensions: [
          "pdf",
          "zip",
          "docx",
          "pptx",
          "md",
          "txt",
          "ipynb",
          "py",
          "c",
          "cpp",
          "java",
        ],
      });
      if (!picked) return;
      await ipc.libraryAttachLocalSubmission(detail!.id, [picked]);
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["assignment-detail", assignmentId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["course-assignments", detail!.courseId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["course-external-submissions", detail!.courseId],
        }),
        queryClient.invalidateQueries({ queryKey: ["global-my-work"] }),
        queryClient.invalidateQueries({ queryKey: ["global-my-work-all"] }),
      ]);
      showToast(
        "Attached local submission copy to your vault & indexed for search.",
        "success",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setAttachingLocal(false);
    }
  }

  function renderExternalCardCopy(): { title: string; body: string } {
    if (platformInfo && platformInfo.kind !== "other") {
      if (platformInfo.kind === "gradescope") {
        return {
          title: "Submitted via Gradescope",
          body: "No Canvas upload was stored because work is hosted on Gradescope. Connect Gradescope in Settings to archive graded PDFs & rubrics automatically, or attach a local copy right here.",
        };
      }
      if (platformInfo.kind === "google_drive") {
        return {
          title: "Hosted on Google Drive",
          body: "This assignment links to Google Drive rather than a Canvas file upload. Open it in your browser or attach a downloaded PDF/ZIP copy directly to your local vault.",
        };
      }
      if (platformInfo.kind === "new_quizzes") {
        return {
          title: "Canvas New Quiz (LTI)",
          body: "Canvas New Quizzes run inside an external LTI engine whose response items aren't exposed via standard read-only Canvas APIs. You can open it on Canvas or attach a printed PDF copy locally.",
        };
      }
      return {
        title: `Submitted via ${platformInfo.label}`,
        body: `No native Canvas files were uploaded for this assignment. Open it on ${platformInfo.label} or attach a local PDF/ZIP copy to preserve your work offline.`,
      };
    }

    const types = new Set(detail!.submissionTypes);
    if (sub?.submissionType) types.add(sub.submissionType);
    if (types.has("on_paper")) {
      return {
        title: "Submitted on paper",
        body: "This assignment was graded offline or submitted on paper. Attach a scanned PDF or local copy so it lives alongside your course prompt and grade.",
      };
    }
    if (types.has("none")) {
      return {
        title: "Grade-only assignment",
        body: "No online file submission was required on Canvas. You can still attach local notes or supporting files to keep everything together.",
      };
    }
    if (types.has("external_tool")) {
      return {
        title: "External tool submission",
        body: "Work for this assignment lives in an external tool outside Canvas. Open the external tool or attach a local PDF/ZIP copy to archive your submission offline.",
      };
    }
    return {
      title: sub ? "No files attached on Canvas" : "No submission recorded yet",
      body: sub
        ? "Canvas recorded this submission without uploaded files. Attach a local PDF, code archive, or document to store it in your vault."
        : "The prompt is saved offline. Sync again after submitting on Canvas, or attach a local copy now.",
    };
  }

  return (
    <div
      data-testid="assignment-submission-split"
      className="h-full flex flex-col bg-background"
    >
      {/* Assignment summary bar */}
      <div className="px-5 py-3.5 border-b border-border/70 bg-[var(--surface-sunken)] flex flex-wrap items-center justify-between gap-3 shrink-0">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[13px] font-semibold text-foreground/85 mr-0.5">
              {detail.courseCode}
            </span>
            {sub?.missing ? (
              <Badge variant="destructive">Missing</Badge>
            ) : sub?.workflowState === "graded" ? (
              <Badge variant="success">Graded</Badge>
            ) : sub?.workflowState === "submitted" ? (
              <Badge variant="info">Submitted</Badge>
            ) : sub?.workflowState === "pending_review" ? (
              <Badge variant="warning">Pending review</Badge>
            ) : (
              <Badge variant="secondary">Unsubmitted</Badge>
            )}
            {sub?.late && <Badge variant="warning">Late</Badge>}
            {sourceBadges.map((sb) => (
              <Badge key={sb.key} variant={sb.variant}>
                {sb.label}
              </Badge>
            ))}
            {detail.dueAt && (
              <span className="inline-flex items-center gap-1 text-xs text-muted-foreground tabular-nums ml-1">
                <Calendar className="size-3" />
                Due {formatDate(detail.dueAt)}
              </span>
            )}
          </div>
          <h2 className="mt-1.5 text-[18px] font-semibold leading-snug tracking-[-0.02em] text-foreground">
            {detail.name}
          </h2>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          {headerScoreLabel && (
            <Badge
              variant={
                sub?.missing && (sub.score == null || sub.score <= 0)
                  ? "destructive"
                  : "success"
              }
              className="px-2.5 py-1 text-xs font-semibold tabular-nums"
            >
              <Award className="size-3.5" />
              {headerScoreLabel}
            </Badge>
          )}
          {detail.localMdPath && (
            <Button
              size="xs"
              variant="outline"
              onClick={() => {
                void ipc
                  .vaultRevealInOs(detail.localMdPath!)
                  .then(() =>
                    showToast(
                      `Revealed assignment folder in ${fileManagerName()}.`,
                      "info",
                    ),
                  )
                  .catch((err) =>
                    showToast(normalizeIpcError(err).message, "error"),
                  );
              }}
            >
              <FolderOpen className="size-3" />
              {fileManagerName()}
            </Button>
          )}
          {detail.htmlUrl && (
            <Button
              size="xs"
              variant="ghost"
              onClick={() => void openExternalUrl(detail.htmlUrl!)}
            >
              <ExternalLink className="size-3" />
              Canvas
            </Button>
          )}
        </div>
      </div>

      {/* Container-responsive side-by-side split view with independent column scrolling on wide viewports */}
      <div className="@container flex-1 min-h-0 overflow-y-auto @3xl:overflow-hidden">
        <div className="min-h-full @3xl:h-full grid grid-cols-1 @3xl:grid-cols-12 divide-y @3xl:divide-y-0 @3xl:divide-x divide-border">
          {/* Left pane: prompt, referenced readings, rubric */}
          <div
            data-testid="assignment-prompt-pane"
            className="@3xl:col-span-6 min-w-0 @3xl:h-full @3xl:overflow-y-auto p-5 space-y-5"
          >
            <section className="space-y-2.5">
              <h3 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
                Assignment prompt
              </h3>
              <article className="locker-prose">
                <ReactMarkdown
                  remarkPlugins={[remarkGfm]}
                  rehypePlugins={[rehypeHighlight]}
                  components={{ a: MarkdownLink }}
                >
                  {detail.descriptionMd ||
                    "*No assignment description provided.*"}
                </ReactMarkdown>
              </article>
            </section>

            <ReferencedReadingsTray
              referencedFiles={detail.referencedFiles}
              referencedResources={detail.referencedResources}
              onOpenFile={(file) =>
                pushInspector({
                  kind: "library_item",
                  item: file,
                  title: file.title,
                })
              }
              onOpenResource={(res) =>
                pushInspector({
                  kind: "linked_resource",
                  resourceId: res.id,
                  courseId: detail.courseId,
                  title: res.title ?? res.originalUrl,
                })
              }
              onResourceUpdated={() => {
                void queryClient.invalidateQueries({
                  queryKey: ["assignment-detail", assignmentId],
                });
              }}
            />

            {/* Rubric: flat divided criteria rows, earned ratings highlighted */}
            {detail.rubric.length > 0 && (
              <section className="space-y-2.5" aria-label="Rubric">
                <h3 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
                  Rubric
                </h3>
                <div className="divide-y divide-border border-y border-border">
                  {detail.rubric.map((crit) => (
                    <div key={crit.id} className="py-3.5 space-y-2.5">
                      <div className="flex items-start justify-between gap-3">
                        <div className="min-w-0">
                          <p className="text-[13.5px] font-semibold text-foreground">
                            {crit.description}
                          </p>
                          {crit.longDescription && (
                            <p className="text-xs text-muted-foreground mt-0.5">
                              {crit.longDescription}
                            </p>
                          )}
                        </div>
                        <span
                          className={cn(
                            "shrink-0 text-[13px] font-semibold tabular-nums",
                            crit.earnedPoints != null
                              ? "text-[var(--status-success)]"
                              : "text-muted-foreground",
                          )}
                        >
                          {crit.earnedPoints != null
                            ? crit.earnedPoints
                            : "Not scored"}
                          <span className="font-normal text-muted-foreground">
                            {" "}
                            / {crit.points} pts
                          </span>
                        </span>
                      </div>

                      {crit.ratings.length > 0 && (
                        <div className="flex flex-wrap gap-1.5">
                          {crit.ratings.map((r) => {
                            const earned = crit.earnedRatingId === r.id;
                            return (
                              <div
                                key={r.id}
                                data-earned={earned ? "true" : "false"}
                                title={r.longDescription ?? undefined}
                                className={cn(
                                  "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs",
                                  earned
                                    ? "bg-[var(--status-success-bg)] border-[var(--status-success-border)] text-[var(--status-success)] font-semibold"
                                    : "border-transparent bg-[var(--surface-sunken)] text-muted-foreground",
                                )}
                              >
                                {earned && (
                                  <CheckCircle2 className="size-3.5 shrink-0" />
                                )}
                                <span>{r.description}</span>
                                <span className="tabular-nums opacity-80">
                                  {r.points} pts
                                </span>
                              </div>
                            );
                          })}
                        </div>
                      )}

                      {(() => {
                        const earnedRating = crit.ratings.find(
                          (r) => r.id === crit.earnedRatingId,
                        );
                        return earnedRating?.longDescription ? (
                          <p className="text-xs text-muted-foreground">
                            {earnedRating.longDescription}
                          </p>
                        ) : null;
                      })()}

                      {crit.comments && (
                        <p className="text-[13px] text-muted-foreground italic border-l-2 border-border pl-2.5">
                          “{crit.comments}”
                        </p>
                      )}
                    </div>
                  ))}
                </div>
              </section>
            )}
          </div>

          {/* Right pane: submitted work, external submissions, and instructor feedback */}
          <div
            data-testid="assignment-submission-pane"
            className="@3xl:col-span-6 min-w-0 @3xl:h-full @3xl:overflow-y-auto p-5 space-y-5 bg-[var(--surface-sunken)]/60"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <h3 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
                  Submitted work
                </h3>
                {sub?.submittedAt && (
                  <span className="text-xs text-muted-foreground tabular-nums">
                    Submitted {formatDateTime(sub.submittedAt)}
                    {sub.attempt ? ` · Attempt ${sub.attempt}` : ""}
                  </span>
                )}
              </div>

              {(hasCanvasUploadedFiles ||
                hasExternalSubmissions ||
                hasCanvasTextOrUrl) && (
                <Button
                  size="xs"
                  variant="outline"
                  disabled={attachingLocal}
                  onClick={() => void handleAttachLocalSubmission()}
                >
                  <Upload className="size-3" />
                  {attachingLocal ? "Attaching…" : "Attach Local…"}
                </Button>
              )}
            </div>

            <div className="space-y-5">
              {/* External Submissions (Gradescope, Manual Local) */}
              {externalSubmissions.length > 0 && (
                <div
                  className="space-y-3"
                  data-testid="external-submissions-list"
                >
                  {externalSubmissions.map((extSub) => (
                    <ExternalSubmissionCard
                      key={extSub.id}
                      submission={extSub}
                      courseId={detail.courseId}
                      currentAssignmentId={detail.id}
                      courseAssignments={courseAssignments}
                      onPreviewFile={handlePreviewExternalFile}
                      onRelinked={() => {
                        void queryClient.invalidateQueries({
                          queryKey: ["assignment-detail", assignmentId],
                        });
                        void queryClient.invalidateQueries({
                          queryKey: ["course-assignments", detail.courseId],
                        });
                      }}
                    />
                  ))}
                </div>
              )}

              {/* Helpful External / Empty State Card when Canvas has zero files */}
              {showEmptyOrExternalCard &&
                (() => {
                  const copy = renderExternalCardCopy();
                  const openLabel =
                    platformInfo && platformInfo.kind !== "other"
                      ? `Open on ${platformInfo.label}`
                      : "Open Assignment";
                  return (
                    <div
                      data-testid="external-empty-submission-card"
                      className="rounded-xl border border-border/80 bg-card p-4 space-y-3"
                    >
                      <div className="flex items-start gap-3">
                        <div className="size-9 rounded-lg border border-border bg-[var(--surface-sunken)] flex items-center justify-center text-foreground shrink-0">
                          <Globe className="size-4" />
                        </div>
                        <div className="min-w-0 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <p className="text-[13.5px] font-semibold text-foreground">
                              {copy.title}
                            </p>
                            {platformInfo && platformInfo.kind !== "other" && (
                              <Badge variant={platformInfo.badgeVariant}>
                                {platformInfo.shortLabel}
                              </Badge>
                            )}
                          </div>
                          <p className="text-[13px] text-muted-foreground leading-relaxed">
                            {copy.body}
                          </p>
                        </div>
                      </div>

                      <div className="flex flex-wrap items-center gap-2 pt-0.5">
                        <Button
                          size="sm"
                          variant="default"
                          disabled={attachingLocal}
                          onClick={() => void handleAttachLocalSubmission()}
                        >
                          <Upload className="size-3.5" />
                          {attachingLocal
                            ? "Attaching Local Submission…"
                            : "Attach Local Submission…"}
                        </Button>
                        {externalLaunchUrl && (
                          <Button
                            size="sm"
                            variant="outline"
                            onClick={() =>
                              void openExternalUrl(externalLaunchUrl)
                            }
                          >
                            <ExternalLink className="size-3.5" />
                            {openLabel}
                          </Button>
                        )}
                        {platformInfo?.connectable && (
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => openSettings("integrations")}
                          >
                            <Settings2 className="size-3.5" />
                            Connect in Settings
                          </Button>
                        )}
                      </div>
                    </div>
                  );
                })()}

              {/* Native Canvas Submission Content */}
              {sub && (
                <>
                  {/* Uploaded Submission Attachments */}
                  {sub.attachments.length > 0 && (
                    <div className="space-y-2">
                      <p className="text-[13px] font-medium text-muted-foreground flex items-center gap-1.5">
                        <Paperclip className="size-3.5" />
                        Submitted Files ({sub.attachments.length})
                      </p>
                      <div className="divide-y divide-border overflow-hidden rounded-xl border border-border/70 bg-card">
                        {sub.attachments.map((att) => {
                          const fileKind = classifyFileKind(
                            att.contentType,
                            att.filename,
                          );
                          const attFailed =
                            !att.localPath &&
                            (att.downloadStatus === "failed" ||
                              Boolean(att.errorMessage?.trim()));
                          const attPending =
                            !att.localPath &&
                            !attFailed &&
                            (att.downloadStatus === "pending" ||
                              att.downloadStatus === "skipped");
                          return (
                            <div
                              key={att.id}
                              className="flex flex-wrap items-center justify-between gap-2.5 px-3.5 py-2.5 transition-colors duration-[var(--duration-fast)] hover:bg-[var(--surface-hover)]"
                            >
                              <button
                                type="button"
                                onClick={() => handlePreviewAttachment(att)}
                                className="flex items-center gap-2.5 min-w-[160px] flex-1 text-left cursor-pointer"
                              >
                                <div className="size-8 rounded-lg bg-[var(--surface-sunken)] text-foreground flex items-center justify-center shrink-0">
                                  {fileKind === "code_text" ? (
                                    <FileCode2 className="size-3.5" />
                                  ) : (
                                    <FileText className="size-3.5" />
                                  )}
                                </div>
                                <div className="min-w-0">
                                  <div className="flex flex-wrap items-center gap-1.5">
                                    <p className="text-[13.5px] font-medium text-foreground truncate">
                                      {att.displayName}
                                    </p>
                                    {attFailed && (
                                      <Badge
                                        variant="destructive"
                                        title={att.errorMessage ?? undefined}
                                      >
                                        Download failed
                                      </Badge>
                                    )}
                                    {attPending && (
                                      <Badge variant="secondary">
                                        {att.downloadStatus === "skipped"
                                          ? "Skipped"
                                          : "Pending"}
                                      </Badge>
                                    )}
                                  </div>
                                  <p className="text-xs text-muted-foreground tabular-nums">
                                    {formatBytes(att.sizeBytes)}
                                  </p>
                                  {attFailed && att.errorMessage && (
                                    <p
                                      className="mt-0.5 text-[11px] text-[var(--status-warning)] truncate"
                                      title={att.errorMessage}
                                    >
                                      {att.errorMessage}
                                    </p>
                                  )}
                                </div>
                              </button>
                              <div className="flex items-center gap-1 shrink-0">
                                <Button
                                  size="xs"
                                  variant="secondary"
                                  onClick={() => handlePreviewAttachment(att)}
                                >
                                  {attFailed ? "Details" : "Preview"}
                                </Button>
                                {att.localPath && (
                                  <Button
                                    size="icon-sm"
                                    variant="ghost"
                                    className="size-6"
                                    aria-label={`Reveal ${att.displayName} in ${fileManagerName()}`}
                                    onClick={() => {
                                      void ipc
                                        .vaultRevealInOs(att.localPath!)
                                        .then(() =>
                                          showToast(
                                            `Revealed submitted file in ${fileManagerName()}.`,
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

                  {/* Text entry submission */}
                  {sub.bodyMd && (
                    <div className="rounded-xl border border-border/70 bg-card p-4 space-y-2">
                      <p className="text-[13px] font-medium text-muted-foreground">
                        Text entry
                      </p>
                      <article className="locker-prose">
                        <ReactMarkdown
                          remarkPlugins={[remarkGfm]}
                          components={{ a: MarkdownLink }}
                        >
                          {sub.bodyMd}
                        </ReactMarkdown>
                      </article>
                    </div>
                  )}

                  {/* URL submission */}
                  {sub.submittedUrl && (
                    <div className="rounded-xl border border-border/70 bg-card p-3 flex items-center justify-between gap-3">
                      <div className="flex items-center gap-2 min-w-0">
                        <Link2 className="size-3.5 text-muted-foreground shrink-0" />
                        <span className="text-[13px] text-foreground truncate">
                          {sub.submittedUrl}
                        </span>
                      </div>
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => void openExternalUrl(sub.submittedUrl!)}
                      >
                        <ExternalLink className="size-3" />
                        Open URL
                      </Button>
                    </div>
                  )}

                  {/* Instructor and TA comments + Comment Attachments */}
                  <section
                    className="space-y-2.5"
                    aria-label="Instructor and TA Feedback"
                  >
                    <h4 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground flex items-center gap-1.5">
                      <MessageSquare className="size-3.5 text-muted-foreground" />
                      Instructor comments{" "}
                      <span className="font-normal tabular-nums text-muted-foreground">
                        ({sub.comments.length})
                      </span>
                    </h4>
                    {sub.comments.length === 0 ? (
                      <p className="text-[13px] text-muted-foreground">
                        No instructor comments on this submission.
                      </p>
                    ) : (
                      <div className="divide-y divide-border overflow-hidden rounded-xl border border-border/70 bg-card">
                        {sub.comments.map((c) => {
                          const commentAtts =
                            commentAttachmentsMap.get(c.id) ?? [];
                          return (
                            <div key={c.id} className="p-3.5 space-y-2">
                              <div className="flex items-center justify-between gap-2">
                                <span className="text-[13px] font-semibold text-foreground">
                                  {c.authorName}
                                </span>
                                {c.createdAt && (
                                  <span className="text-xs text-muted-foreground tabular-nums">
                                    {formatDateTime(c.createdAt)}
                                  </span>
                                )}
                              </div>
                              <p className="text-[13.5px] text-foreground/85 leading-relaxed">
                                {c.commentText}
                              </p>
                              {commentAtts.length > 0 && (
                                <div
                                  data-testid={`comment-attachments-${c.id}`}
                                  className="pt-1 space-y-1.5"
                                >
                                  {commentAtts.map((att) => {
                                    const cAttFailed =
                                      !att.localPath &&
                                      (att.downloadStatus === "failed" ||
                                        Boolean(att.errorMessage?.trim()));
                                    const cAttPending =
                                      !att.localPath &&
                                      !cAttFailed &&
                                      (att.downloadStatus === "pending" ||
                                        att.downloadStatus === "skipped");
                                    return (
                                      <div
                                        key={att.id}
                                        className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/70 bg-[var(--surface-sunken)]/60 px-2.5 py-1.5"
                                      >
                                        <button
                                          type="button"
                                          onClick={() =>
                                            handlePreviewCommentAttachment(att)
                                          }
                                          className="flex items-center gap-2 min-w-0 flex-1 text-left cursor-pointer"
                                        >
                                          <Paperclip className="size-3.5 text-muted-foreground shrink-0" />
                                          <span className="text-xs font-medium text-foreground truncate">
                                            {att.displayName}
                                          </span>
                                          {cAttFailed && (
                                            <Badge
                                              variant="destructive"
                                              title={
                                                att.errorMessage ?? undefined
                                              }
                                            >
                                              Download failed
                                            </Badge>
                                          )}
                                          {cAttPending && (
                                            <Badge variant="secondary">
                                              {att.downloadStatus === "skipped"
                                                ? "Skipped"
                                                : "Pending"}
                                            </Badge>
                                          )}
                                          <span className="text-[11px] text-muted-foreground tabular-nums shrink-0">
                                            {formatBytes(att.sizeBytes)}
                                          </span>
                                        </button>
                                        <div className="flex items-center gap-1 shrink-0">
                                          <Button
                                            size="xs"
                                            variant="secondary"
                                            onClick={() =>
                                              handlePreviewCommentAttachment(
                                                att,
                                              )
                                            }
                                          >
                                            {cAttFailed ? "Details" : "Preview"}
                                          </Button>
                                          {att.localPath && (
                                            <Button
                                              size="icon-sm"
                                              variant="ghost"
                                              className="size-6"
                                              aria-label={`Reveal ${att.displayName} in ${fileManagerName()}`}
                                              onClick={() => {
                                                void ipc
                                                  .vaultRevealInOs(
                                                    att.localPath!,
                                                  )
                                                  .then(() =>
                                                    showToast(
                                                      `Revealed attachment in ${fileManagerName()}.`,
                                                      "info",
                                                    ),
                                                  )
                                                  .catch((err) =>
                                                    showToast(
                                                      normalizeIpcError(err)
                                                        .message,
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
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </section>

                  {/* Standalone comment attachments whose commentId isn't listed in comments */}
                  {(() => {
                    const commentIds = new Set(sub.comments.map((c) => c.id));
                    const orphanAtts = (detail.commentAttachments ?? []).filter(
                      (att) => !commentIds.has(att.commentId),
                    );
                    if (orphanAtts.length === 0) return null;
                    return (
                      <section
                        className="space-y-2"
                        aria-label="Feedback attachments"
                      >
                        <p className="text-[13px] font-medium text-muted-foreground flex items-center gap-1.5">
                          <Paperclip className="size-3.5" />
                          Feedback Attachments ({orphanAtts.length})
                        </p>
                        <div className="divide-y divide-border overflow-hidden rounded-xl border border-border/70 bg-card">
                          {orphanAtts.map((att) => {
                            const oAttFailed =
                              !att.localPath &&
                              (att.downloadStatus === "failed" ||
                                Boolean(att.errorMessage?.trim()));
                            const oAttPending =
                              !att.localPath &&
                              !oAttFailed &&
                              (att.downloadStatus === "pending" ||
                                att.downloadStatus === "skipped");
                            return (
                              <div
                                key={att.id}
                                className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5"
                              >
                                <button
                                  type="button"
                                  onClick={() =>
                                    handlePreviewCommentAttachment(att)
                                  }
                                  className="flex items-center gap-2 min-w-0 flex-1 text-left cursor-pointer"
                                >
                                  <Paperclip className="size-3.5 text-muted-foreground shrink-0" />
                                  <span className="text-[13px] font-medium text-foreground truncate">
                                    {att.displayName}
                                  </span>
                                  {oAttFailed && (
                                    <Badge
                                      variant="destructive"
                                      title={att.errorMessage ?? undefined}
                                    >
                                      Download failed
                                    </Badge>
                                  )}
                                  {oAttPending && (
                                    <Badge variant="secondary">
                                      {att.downloadStatus === "skipped"
                                        ? "Skipped"
                                        : "Pending"}
                                    </Badge>
                                  )}
                                  <span className="text-xs text-muted-foreground tabular-nums shrink-0">
                                    {formatBytes(att.sizeBytes)}
                                  </span>
                                </button>
                                <Button
                                  size="xs"
                                  variant="secondary"
                                  onClick={() =>
                                    handlePreviewCommentAttachment(att)
                                  }
                                >
                                  {oAttFailed ? "Details" : "Preview"}
                                </Button>
                              </div>
                            );
                          })}
                        </div>
                      </section>
                    );
                  })()}
                </>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
