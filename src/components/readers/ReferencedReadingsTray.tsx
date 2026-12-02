import { useState } from "react";
import {
  BookOpen,
  ChevronDown,
  ChevronRight,
  Code2,
  ExternalLink,
  FileCheck2,
  FileText,
  Film,
  Globe,
  Lock,
  MessageSquareText,
  Paperclip,
  Upload,
} from "lucide-react";
import type {
  LibraryItem,
  LinkedResourceStatus,
  LinkedResourceSummary,
} from "../../lib/types";
import { extractDomain, formatBytes } from "../../lib/aurora";
import { getExternalPlatformBookmarkBadge } from "../../lib/external-platforms";
import { getSavedFileBadgeLabel, isPdfDescriptor } from "../../lib/format";
import {
  ipc,
  normalizeIpcError,
  openExternalUrl,
  pickLocalFile,
} from "../../lib/ipc";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import {
  Badge,
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  type BadgeVariant,
} from "../ui";

export interface ReferencedReadingsTrayProps {
  referencedFiles?: LibraryItem[];
  referencedResources?: LinkedResourceSummary[];
  onOpenFile?: (file: LibraryItem) => void;
  onOpenResource?: (resource: LinkedResourceSummary) => void;
  onResourceUpdated?: (updated: LinkedResourceSummary) => void;
  defaultOpen?: boolean;
}

export function getResourceStatusBadge(
  status: LinkedResourceStatus,
  resource?: Pick<
    LinkedResourceSummary,
    "originalUrl" | "finalUrl" | "domain" | "title" | "anchorText"
  > &
    Partial<Pick<LinkedResourceSummary, "contentType" | "localPath">>,
): {
  label: string;
  variant: BadgeVariant;
} {
  switch (status) {
    case "downloaded":
      return {
        label: resource ? getSavedFileBadgeLabel(resource) : "File Saved",
        variant: "success",
      };
    case "manual_attached":
      return { label: "Attached Locally", variant: "success" };
    case "archived":
      return { label: "Article Archived", variant: "info" };
    case "auth_required":
      return { label: "Auth Required", variant: "warning" };
    case "paywalled":
      return { label: "Paywalled", variant: "warning" };
    case "streaming_embed":
      return { label: "Video / Stream", variant: "purple" };
    case "external_platform": {
      if (resource) {
        const ext = getExternalPlatformBookmarkBadge(resource);
        return { label: ext.label, variant: ext.variant };
      }
      return { label: "External Platform", variant: "info" };
    }
    case "too_large":
      return { label: "Too Large", variant: "warning" };
    case "unreachable":
      return { label: "Unreachable", variant: "destructive" };
    default:
      return { label: "Pending", variant: "secondary" };
  }
}

export function isBookmarkStatus(status: LinkedResourceStatus): boolean {
  return (
    status === "auth_required" ||
    status === "paywalled" ||
    status === "streaming_embed" ||
    status === "external_platform" ||
    status === "too_large" ||
    status === "unreachable"
  );
}

export function ReferencedReadingsTray({
  referencedFiles = [],
  referencedResources = [],
  onOpenFile,
  onOpenResource,
  onResourceUpdated,
  defaultOpen = true,
}: ReferencedReadingsTrayProps) {
  const [expanded, setExpanded] = useState(defaultOpen);
  const [attachingId, setAttachingId] = useState<string | null>(null);
  const showToast = useUiStore((s) => s.showToast);

  const totalCount = referencedFiles.length + referencedResources.length;
  if (totalCount === 0) return null;

  const pdfFileCount = referencedFiles.filter(isPdfDescriptor).length;
  const otherCanvasFileCount = referencedFiles.length - pdfFileCount;
  const savedResources = referencedResources.filter(
    (r) => r.status === "downloaded" || r.status === "manual_attached",
  );
  const pdfResourceCount = savedResources.filter(isPdfDescriptor).length;
  const otherResourceFileCount = savedResources.length - pdfResourceCount;

  const pdfCount = pdfFileCount + pdfResourceCount;
  const otherFileCount = otherCanvasFileCount + otherResourceFileCount;
  const articleCount = referencedResources.filter(
    (r) => r.status === "archived",
  ).length;
  const externalCount = referencedResources.filter((r) =>
    isBookmarkStatus(r.status),
  ).length;

  const summaryBits: string[] = [];
  if (pdfCount > 0)
    summaryBits.push(`${pdfCount} PDF${pdfCount === 1 ? "" : "s"} saved`);
  if (otherFileCount > 0)
    summaryBits.push(
      `${otherFileCount} file${otherFileCount === 1 ? "" : "s"} saved`,
    );
  if (articleCount > 0)
    summaryBits.push(
      `${articleCount} article${articleCount === 1 ? "" : "s"} archived`,
    );
  if (externalCount > 0) summaryBits.push(`${externalCount} external`);

  async function handleAttachLocal(resource: LinkedResourceSummary) {
    setAttachingId(resource.id);
    try {
      const filePath = await pickLocalFile({
        title: `Attach local file for "${resource.title ?? resource.originalUrl}"`,
        extensions: ["pdf", "md", "txt", "docx", "pptx", "html"],
      });
      if (!filePath) return;
      const updated = await ipc.libraryAttachLocalFileToResource(
        resource.id,
        filePath,
      );
      onResourceUpdated?.(updated.resource);
      showToast(
        `Attached local file to "${updated.resource.title ?? "reading"}" & indexed for search.`,
        "success",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setAttachingId(null);
    }
  }

  return (
    <section
      aria-label="Referenced Readings"
      data-testid="referenced-readings-tray"
      className="@container rounded-xl border border-border/80 bg-[var(--surface-sunken)] overflow-hidden"
    >
      <Collapsible open={expanded} onOpenChange={setExpanded}>
        <CollapsibleTrigger asChild>
          <button
            type="button"
            className="w-full flex items-center justify-between gap-2 px-3.5 py-2.5 text-left hover:bg-[var(--surface-hover)] transition-[background-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:ring-inset"
          >
            <div className="flex items-center gap-2 min-w-0">
              {expanded ? (
                <ChevronDown className="size-3.5 text-muted-foreground shrink-0" />
              ) : (
                <ChevronRight className="size-3.5 text-muted-foreground shrink-0" />
              )}
              <BookOpen className="size-3.5 text-foreground shrink-0" />
              <span className="text-[13.5px] font-semibold text-foreground shrink-0">
                {totalCount} Referenced{" "}
                {totalCount === 1 ? "Reading" : "Readings"}
              </span>
              {summaryBits.length > 0 && (
                <span className="text-xs text-muted-foreground truncate hidden @[460px]:inline">
                  {summaryBits.join(" · ")}
                </span>
              )}
            </div>
            <span className="text-xs font-medium text-muted-foreground shrink-0">
              {expanded ? "Hide" : "Show"}
            </span>
          </button>
        </CollapsibleTrigger>

        <CollapsibleContent>
          <div className="divide-y divide-border/70 border-t border-border/80 bg-card">
            {/* Canvas Files referenced on this page */}
            {referencedFiles.map((file) => (
              <div
                key={file.id}
                className="px-3.5 py-2.5 flex flex-wrap items-center gap-x-3 gap-y-2 hover:bg-accent/30 transition-colors"
              >
                <button
                  type="button"
                  onClick={() => onOpenFile?.(file)}
                  className="flex-1 min-w-[12rem] flex items-start gap-2.5 text-left cursor-pointer"
                >
                  <FileText className="size-3.5 text-[var(--status-error)]/80 mt-[3px] shrink-0" />
                  <div className="min-w-0 flex-1">
                    <p className="text-[13.5px] font-medium text-foreground leading-snug break-words">
                      {file.title}
                    </p>
                    <p className="text-xs text-muted-foreground mt-0.5 tabular-nums">
                      Canvas file
                      {file.sizeBytes
                        ? ` · ${formatBytes(file.sizeBytes)}`
                        : ""}
                    </p>
                  </div>
                </button>
                <div className="ml-auto flex items-center gap-2 pl-6">
                  <Badge variant="success">
                    {getSavedFileBadgeLabel(file)}
                  </Badge>
                  <Button
                    size="xs"
                    variant="secondary"
                    onClick={() => onOpenFile?.(file)}
                  >
                    Open
                  </Button>
                </div>
              </div>
            ))}

            {/* Harvested External Readings & Bookmarks */}
            {referencedResources.map((res) => {
              const badge = getResourceStatusBadge(res.status, res);
              const bookmark = isBookmarkStatus(res.status);
              const domain = res.domain ?? extractDomain(res.originalUrl);
              const displayTitle =
                res.title ?? res.anchorText ?? res.originalUrl;
              const externalMeta =
                res.status === "external_platform"
                  ? getExternalPlatformBookmarkBadge(res)
                  : null;

              const Icon =
                res.status === "streaming_embed"
                  ? Film
                  : res.status === "external_platform"
                    ? externalMeta?.label === "Course Q&A"
                      ? MessageSquareText
                      : externalMeta?.platformKind === "gradescope"
                        ? FileCheck2
                        : externalMeta?.platformKind === "github"
                          ? Code2
                          : externalMeta?.platformKind === "hbsp" ||
                              externalMeta?.platformKind === "courseware"
                            ? BookOpen
                            : Globe
                    : res.status === "auth_required" ||
                        res.status === "paywalled"
                      ? Lock
                      : res.status === "archived"
                        ? Globe
                        : res.status === "manual_attached"
                          ? Paperclip
                          : FileText;

              return (
                <div
                  key={res.id}
                  data-testid={`reading-card-${res.id}`}
                  className="px-3.5 py-2.5 flex flex-wrap items-center gap-x-3 gap-y-2 hover:bg-accent/30 transition-colors"
                >
                  <button
                    type="button"
                    onClick={() => onOpenResource?.(res)}
                    className="flex-1 min-w-[12rem] flex items-start gap-2.5 text-left cursor-pointer"
                  >
                    <Icon
                      className={cn(
                        "size-3.5 mt-[3px] shrink-0",
                        res.status === "streaming_embed"
                          ? "text-[var(--status-purple)]"
                          : res.status === "external_platform"
                            ? externalMeta?.variant === "warning"
                              ? "text-[var(--status-warning)]"
                              : "text-[var(--status-info)]"
                            : bookmark
                              ? "text-[var(--status-warning)]"
                              : res.status === "archived"
                                ? "text-[var(--status-info)]"
                                : "text-[var(--status-success)]",
                      )}
                    />
                    <div className="min-w-0 flex-1">
                      <p className="text-[13.5px] font-medium text-foreground leading-snug break-words">
                        {displayTitle}
                      </p>
                      <p className="text-xs text-muted-foreground mt-0.5 truncate tabular-nums">
                        {domain ?? "External"}
                        {res.sizeBytes
                          ? ` · ${formatBytes(res.sizeBytes)}`
                          : ""}
                        {res.readingTimeMin
                          ? ` · ${res.readingTimeMin} min read`
                          : ""}
                      </p>
                    </div>
                  </button>

                  <div className="ml-auto flex flex-wrap items-center justify-end gap-2 pl-6">
                    <Badge variant={badge.variant}>{badge.label}</Badge>
                    <div className="flex flex-wrap items-center gap-1.5">
                      {bookmark ? (
                        <>
                          <Button
                            size="xs"
                            variant="outline"
                            onClick={() =>
                              void openExternalUrl(res.originalUrl)
                            }
                          >
                            <ExternalLink className="size-3" />
                            Open in Browser
                          </Button>
                          <Button
                            size="xs"
                            variant="secondary"
                            disabled={attachingId === res.id}
                            onClick={() => void handleAttachLocal(res)}
                          >
                            <Upload className="size-3" />
                            {attachingId === res.id
                              ? "Attaching…"
                              : "Attach Local File…"}
                          </Button>
                        </>
                      ) : (
                        <Button
                          size="xs"
                          variant="secondary"
                          onClick={() => onOpenResource?.(res)}
                        >
                          Open
                        </Button>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </CollapsibleContent>
      </Collapsible>
    </section>
  );
}
