import { useEffect, useRef, type KeyboardEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Maximize2, Minimize2, X } from "lucide-react";
import { ipc } from "../../lib/ipc";
import { classifyFileKind } from "../../lib/aurora";
import { isMacOs } from "../../lib/platform";
import { cn } from "@/lib/utils";
import { useUiStore, type InspectorTarget } from "../../stores/ui-store";
import { ShowRailButton } from "./WindowTitleBar";
import { resolveInspectorWidth, useShellLayout } from "./shell-layout";
import {
  Button,
  Skeleton,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "../ui";
import {
  CodeMarkdownReader,
  ExternalBookmarkCard,
  isBookmarkStatus,
  MediaViewer,
  PageArticleReader,
  PdfReader,
} from "../readers";
import { AssignmentSubmissionSplit } from "../my-work/AssignmentSubmissionSplit";
import { PostThreadViewer } from "../course/PostThreadViewer";

function PageInspectorContent({
  pageId,
  courseId,
}: {
  pageId: string;
  courseId: number;
}) {
  const pushInspector = useUiStore((s) => s.pushInspector);
  const queryClient = useQueryClient();

  const { data: page, isLoading } = useQuery({
    queryKey: ["page-detail", pageId],
    queryFn: () => ipc.libraryGetPageDetail(pageId),
  });

  if (isLoading || !page) {
    return (
      <div className="p-6 space-y-4">
        <Skeleton className="h-7 w-56" />
        <Skeleton className="h-24 w-full" />
        <Skeleton className="h-48 w-full" />
      </div>
    );
  }

  return (
    <PageArticleReader
      title={page.title}
      subtitle={page.localMdPath}
      bodyMarkdown={page.bodyMarkdown}
      snapshotAssetUrl={page.snapshotAssetUrl}
      localMdPath={page.localMdPath}
      originalUrl={page.htmlUrl}
      courseId={courseId}
      referencedFiles={page.referencedFiles}
      referencedResources={page.referencedResources}
      onOpenFile={(file) =>
        pushInspector({ kind: "library_item", item: file, title: file.title })
      }
      onOpenResource={(res) =>
        pushInspector({
          kind: "linked_resource",
          resourceId: res.id,
          courseId,
          title: res.title ?? res.anchorText ?? res.originalUrl,
        })
      }
      onOpenPage={(nextPageId) =>
        pushInspector({ kind: "page", pageId: nextPageId, courseId })
      }
      onResourceUpdated={() => {
        void queryClient.invalidateQueries({
          queryKey: ["page-detail", pageId],
        });
        void queryClient.invalidateQueries({
          queryKey: ["course-library", courseId],
        });
      }}
    />
  );
}

function LinkedResourceInspectorContent({
  resourceId,
  courseId,
}: {
  resourceId: string;
  courseId: number;
}) {
  const queryClient = useQueryClient();
  const { data: detail, isLoading } = useQuery({
    queryKey: ["linked-resource-detail", resourceId],
    queryFn: () => ipc.libraryGetLinkedResourceDetail(resourceId),
  });

  if (isLoading || !detail) {
    return (
      <div className="p-6 space-y-4">
        <Skeleton className="h-7 w-56" />
        <Skeleton className="h-48 w-full" />
      </div>
    );
  }

  const res = detail.resource;

  if (isBookmarkStatus(res.status)) {
    return (
      <ExternalBookmarkCard
        resource={res}
        onResourceUpdated={() => {
          void queryClient.invalidateQueries({
            queryKey: ["linked-resource-detail", resourceId],
          });
          void queryClient.invalidateQueries({
            queryKey: ["course-library", courseId],
          });
          void queryClient.invalidateQueries({ queryKey: ["page-detail"] });
        }}
      />
    );
  }

  if (res.status === "archived" && detail.bodyMarkdown) {
    return (
      <PageArticleReader
        title={res.title ?? res.anchorText ?? res.originalUrl}
        subtitle={`${res.domain ?? "Web Article"}${res.readingTimeMin ? ` · ${res.readingTimeMin} min read` : ""}`}
        bodyMarkdown={detail.bodyMarkdown}
        snapshotAssetUrl={res.snapshotAssetUrl}
        localMdPath={res.localPath}
        originalUrl={res.originalUrl}
        courseId={courseId}
      />
    );
  }

  const kind = classifyFileKind(
    res.contentType,
    res.localPath ?? res.originalUrl,
  );
  if (kind === "pdf") {
    return (
      <PdfReader
        title={res.title ?? res.anchorText ?? "Downloaded PDF"}
        assetUrl={res.assetUrl}
        localPath={res.localPath}
        sizeBytes={res.sizeBytes}
        extractedTextPreview={detail.bodyMarkdown}
        downloadStatus={res.status}
        errorMessage={res.errorMessage}
        courseId={courseId}
      />
    );
  }

  if (kind === "code_text" && res.localPath) {
    return (
      <CodeMarkdownReader
        title={res.title ?? res.localPath}
        localPath={res.localPath}
        contentType={res.contentType}
      />
    );
  }

  return (
    <MediaViewer
      title={res.title ?? res.originalUrl}
      filename={res.localPath?.split("/").pop() ?? null}
      contentType={res.contentType}
      sizeBytes={res.sizeBytes}
      localPath={res.localPath}
      assetUrl={res.assetUrl}
    />
  );
}

function renderInspectorBody(target: InspectorTarget) {
  switch (target.kind) {
    case "page":
      return (
        <PageInspectorContent
          key={`page:${target.courseId}:${target.pageId}`}
          pageId={target.pageId}
          courseId={target.courseId}
        />
      );
    case "linked_resource":
      return (
        <LinkedResourceInspectorContent
          key={`resource:${target.courseId}:${target.resourceId}`}
          resourceId={target.resourceId}
          courseId={target.courseId}
        />
      );
    case "assignment":
      return (
        <AssignmentSubmissionSplit
          key={`assignment:${target.courseId}:${target.assignmentId}`}
          assignmentId={target.assignmentId}
        />
      );
    case "post":
      return (
        <PostThreadViewer
          key={`post:${target.courseId}:${target.postId}`}
          postId={target.postId}
        />
      );
    case "submission_attachment": {
      const att = target.attachment;
      const attachmentKey = `attachment:${target.courseId}:${att.id}`;
      const kind = classifyFileKind(att.contentType, att.filename);
      if (kind === "pdf") {
        return (
          <PdfReader
            key={attachmentKey}
            title={att.displayName}
            assetUrl={att.assetUrl}
            localPath={att.localPath}
            sizeBytes={att.sizeBytes}
            downloadStatus={att.downloadStatus}
            errorMessage={att.errorMessage}
            courseId={target.courseId}
          />
        );
      }
      if (kind === "code_text" && att.localPath) {
        return (
          <CodeMarkdownReader
            key={attachmentKey}
            title={att.displayName}
            localPath={att.localPath}
            contentType={att.contentType}
          />
        );
      }
      return (
        <MediaViewer
          key={attachmentKey}
          title={att.displayName}
          filename={att.filename}
          contentType={att.contentType}
          sizeBytes={att.sizeBytes}
          localPath={att.localPath}
          assetUrl={att.assetUrl}
        />
      );
    }
    case "library_item": {
      const item = target.item;
      const itemKey = `library:${item.courseId}:${item.id}`;
      const kind = classifyFileKind(
        item.contentType,
        item.filename ?? item.localPath,
      );
      if (kind === "pdf") {
        return (
          <PdfReader
            key={itemKey}
            title={item.title}
            assetUrl={item.assetUrl}
            localPath={item.localPath}
            sizeBytes={item.sizeBytes}
            downloadStatus={item.status}
            errorMessage={item.errorMessage}
            courseId={item.courseId}
          />
        );
      }
      if (kind === "code_text" && item.localPath) {
        return (
          <CodeMarkdownReader
            key={itemKey}
            title={item.title}
            localPath={item.localPath}
            contentType={item.contentType}
          />
        );
      }
      return (
        <MediaViewer
          key={itemKey}
          title={item.title}
          filename={item.filename}
          contentType={item.contentType}
          sizeBytes={item.sizeBytes}
          localPath={item.localPath}
          assetUrl={item.assetUrl}
        />
      );
    }
  }
}

const RESIZE_KEYBOARD_STEP = 16;

export function SplitInspector() {
  const stack = useUiStore((s) => s.inspectorStack);
  const width = useUiStore((s) => s.inspectorWidth);
  const expanded = useUiStore((s) => s.inspectorExpanded);
  const popInspector = useUiStore((s) => s.popInspector);
  const closeInspector = useUiStore((s) => s.closeInspector);
  const setInspectorWidth = useUiStore((s) => s.setInspectorWidth);
  const toggleInspectorExpanded = useUiStore((s) => s.toggleInspectorExpanded);

  const {
    breakpoint,
    viewportWidth,
    railInline,
    railWidth,
    hideMainStage,
    revealRail,
  } = useShellLayout();

  const isNarrow = breakpoint === "narrow";
  const resolvedWidth = resolveInspectorWidth(
    width,
    breakpoint,
    viewportWidth,
    railWidth,
  );

  // Latest layout values for the window-level drag listener
  const layoutRef = useRef({ breakpoint, railWidth });
  layoutRef.current = { breakpoint, railWidth };
  const draggingRef = useRef(false);

  useEffect(() => {
    function onMouseMove(e: MouseEvent) {
      if (!draggingRef.current) return;
      const { breakpoint: bp, railWidth: rail } = layoutRef.current;
      setInspectorWidth(
        resolveInspectorWidth(
          window.innerWidth - e.clientX,
          bp,
          window.innerWidth,
          rail,
        ),
      );
    }
    function onMouseUp() {
      if (!draggingRef.current) return;
      draggingRef.current = false;
      document.body.style.removeProperty("cursor");
      document.body.style.removeProperty("user-select");
    }
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, [setInspectorWidth]);

  if (stack.length === 0) return null;

  const current = stack[stack.length - 1];
  const previous = stack.length > 1 ? stack[stack.length - 2] : null;

  // The inspector's top-left corner touches the window edge (under the macOS
  // traffic lights) when it is a full-viewport sheet, or when it is expanded
  // full-stage with no inline rail. In both cases <main> is not visible, so the
  // inspector chrome must host the safe inset and the rail toggle.
  const ownsWindowCorner = isNarrow || (hideMainStage && !railInline);

  function handleResizeKey(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const delta =
      e.key === "ArrowLeft" ? RESIZE_KEYBOARD_STEP : -RESIZE_KEYBOARD_STEP;
    setInspectorWidth(
      resolveInspectorWidth(
        resolvedWidth + delta,
        breakpoint,
        viewportWidth,
        railWidth,
      ),
    );
  }

  return (
    <section
      aria-label="Document Inspector"
      data-testid="split-inspector"
      data-layout={isNarrow ? "sheet" : expanded ? "expanded" : "split"}
      className={cn(
        "bg-background flex flex-col",
        isNarrow
          ? "fixed inset-0 z-30 w-screen h-full"
          : "h-full relative shrink-0 border-l border-border",
        !isNarrow && expanded && "flex-1 min-w-0 shrink border-l-0",
      )}
      style={
        isNarrow || expanded
          ? undefined
          : {
              width: `${resolvedWidth}px`,
              maxWidth: breakpoint === "wide" ? "52vw" : "56vw",
            }
      }
    >
      {/* Subtle draggable resize handle */}
      {!isNarrow && !expanded && (
        <div
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize inspector panel"
          aria-valuenow={resolvedWidth}
          tabIndex={0}
          onKeyDown={handleResizeKey}
          onMouseDown={(e) => {
            e.preventDefault();
            draggingRef.current = true;
            document.body.style.cursor = "col-resize";
            document.body.style.userSelect = "none";
          }}
          className="absolute left-0 top-0 bottom-0 w-1.5 -ml-[3px] cursor-col-resize bg-transparent hover:bg-primary/25 active:bg-primary/40 focus-visible:outline-none focus-visible:bg-primary/40 z-20 transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
        />
      )}

      {/* Inspector chrome bar */}
      <div
        data-tauri-drag-region
        className={cn(
          "h-12 px-3.5 border-b border-border bg-background flex items-center justify-between gap-2 shrink-0 select-none",
          ownsWindowCorner && isMacOs() && "pl-[76px]",
        )}
      >
        <div className="flex items-center gap-1.5 min-w-0">
          {ownsWindowCorner && <ShowRailButton onClick={revealRail} />}
          {previous ? (
            <Button
              size="xs"
              variant="ghost"
              onClick={popInspector}
              className="text-muted-foreground hover:text-foreground shrink-0"
            >
              <ArrowLeft className="size-3.5" />
              <span className="truncate max-w-[160px]">
                {previous.title ? `Back to ${previous.title}` : "Back"}
              </span>
            </Button>
          ) : (
            isNarrow && (
              <Button
                size="xs"
                variant="ghost"
                onClick={closeInspector}
                className="text-muted-foreground hover:text-foreground shrink-0"
              >
                <ArrowLeft className="size-3.5" />
                <span>Back</span>
              </Button>
            )
          )}
          {(previous || isNarrow) && (
            <span className="text-border select-none" aria-hidden="true">
              /
            </span>
          )}
          <span className="text-[13.5px] font-semibold text-foreground truncate tracking-[-0.015em]">
            {current.title ?? "Inspector"}
          </span>
        </div>

        <div className="flex items-center gap-1 shrink-0">
          {!isNarrow && (
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  aria-label={
                    expanded ? "Restore split view" : "Expand full width"
                  }
                  onClick={toggleInspectorExpanded}
                  className="text-muted-foreground hover:text-foreground"
                >
                  {expanded ? (
                    <Minimize2 className="size-4" />
                  ) : (
                    <Maximize2 className="size-4" />
                  )}
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom">
                {expanded ? "Restore split view" : "Expand full width"}
              </TooltipContent>
            </Tooltip>
          )}

          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label="Close inspector"
                onClick={closeInspector}
                className="text-muted-foreground hover:text-foreground"
              >
                <X className="size-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">Close inspector (Esc)</TooltipContent>
          </Tooltip>
        </div>
      </div>

      {/* Viewer content */}
      <div className="flex-1 min-h-0 overflow-hidden">
        {renderInspectorBody(current)}
      </div>
    </section>
  );
}
