import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  BookOpen,
  Briefcase,
  ChevronDown,
  ChevronRight,
  Code2,
  ExternalLink,
  FileCheck2,
  FileText,
  Film,
  FolderKanban,
  Globe,
  HelpCircle,
  MessageSquare,
  MessageSquareText,
} from "lucide-react";
import { ipc, openExternalUrl } from "../../lib/ipc";
import type { ModuleItemDto } from "../../lib/types";
import {
  formatResourceStatus,
  inferLibraryItemCategory,
} from "../../lib/format";
import { getExternalPlatformBookmarkBadge } from "../../lib/external-platforms";
import { useUiStore } from "../../stores/ui-store";
import {
  Badge,
  Card,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  EmptyState,
  Skeleton,
  type BadgeVariant,
} from "../ui";

export interface ModulesTabProps {
  courseId: number;
}

function moduleItemIcon(item: ModuleItemDto) {
  if (item.localStatus === "streaming_embed") {
    return <Film className="size-4 text-[var(--status-purple)]" />;
  }
  if (item.localStatus === "external_platform") {
    const ext = getExternalPlatformBookmarkBadge({
      originalUrl: item.externalUrl ?? "",
      finalUrl: null,
      domain: null,
      title: item.title,
      anchorText: null,
    });
    if (ext.label === "Course Q&A") {
      return <MessageSquareText className="size-4 text-[var(--status-info)]" />;
    }
    if (ext.platformKind === "gradescope") {
      return <FileCheck2 className="size-4 text-[var(--status-info)]" />;
    }
    if (ext.platformKind === "github") {
      return <Code2 className="size-4 text-foreground/80" />;
    }
    if (ext.platformKind === "hbsp" || ext.platformKind === "courseware") {
      return <BookOpen className="size-4 text-[var(--status-warning)]" />;
    }
    return <Globe className="size-4 text-[var(--status-info)]" />;
  }

  switch (item.itemType) {
    case "Page":
      return <BookOpen className="size-4 text-muted-foreground" />;
    case "File":
      return <FileText className="size-4 text-muted-foreground" />;
    case "Assignment":
      return <Briefcase className="size-4 text-muted-foreground" />;
    case "Discussion":
      return <MessageSquare className="size-4 text-muted-foreground" />;
    case "Quiz":
      return <HelpCircle className="size-4 text-muted-foreground" />;
    case "ExternalUrl":
    case "ExternalTool":
      return <Globe className="size-4 text-[var(--status-info)]" />;
    default:
      return <FileText className="size-4 text-muted-foreground" />;
  }
}

function resolveModuleItemStatus(
  status: string | null,
  item?: Pick<ModuleItemDto, "title" | "externalUrl">,
): {
  label: string;
  exceptionalVariant?: BadgeVariant;
} | null {
  if (!status) return null;
  switch (status) {
    case "downloaded":
    case "saved":
      return { label: "Saved" };
    case "graded":
      return { label: "Graded" };
    case "archived":
      return { label: "Archived" };
    case "auth_required":
    case "paywalled":
      return { label: "Auth Required", exceptionalVariant: "warning" };
    case "unreachable":
    case "failed":
      return {
        label: formatResourceStatus(status),
        exceptionalVariant: "destructive",
      };
    case "too_large":
      return { label: "Too Large", exceptionalVariant: "warning" };
    case "streaming_embed":
      return { label: "Video / Stream" };
    case "external_platform": {
      if (item) {
        const ext = getExternalPlatformBookmarkBadge({
          originalUrl: item.externalUrl ?? "",
          finalUrl: null,
          domain: null,
          title: item.title,
          anchorText: null,
        });
        return { label: ext.label };
      }
      return { label: "External Platform" };
    }
    default:
      return { label: formatResourceStatus(status) };
  }
}

const MODULE_ITEM_TYPE_LABELS: Record<string, string> = {
  Page: "Page",
  File: "File",
  Assignment: "Assignment",
  Discussion: "Discussion",
  Quiz: "Quiz",
  ExternalUrl: "External link",
  ExternalTool: "External tool",
};

function formatModuleItemType(itemType: string): string {
  return MODULE_ITEM_TYPE_LABELS[itemType] ?? itemType;
}

export function ModulesTab({ courseId }: ModulesTabProps) {
  const openInspector = useUiStore((s) => s.openInspector);
  const [collapsed, setCollapsed] = useState<Set<number>>(new Set());

  const { data: modules = [], isLoading } = useQuery({
    queryKey: ["course-modules", courseId],
    queryFn: () => ipc.libraryGetCourseModules(courseId),
  });

  function toggleModule(id: number) {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function handleSelectItem(item: ModuleItemDto) {
    if (item.itemType === "SubHeader") return;
    if (item.itemType === "Page" && (item.pageId || item.pageUrl)) {
      openInspector({
        kind: "page",
        pageId: item.pageId ?? `${courseId}:${item.pageUrl}`,
        courseId,
        title: item.title,
      });
      return;
    }
    if (item.itemType === "Assignment" && item.contentId != null) {
      openInspector(
        {
          kind: "assignment",
          assignmentId: item.contentId,
          courseId,
          title: item.title,
        },
        { expanded: true },
      );
      return;
    }
    if (item.itemType === "Discussion" && item.contentId != null) {
      openInspector({
        kind: "post",
        postId: item.contentId,
        courseId,
        title: item.title,
      });
      return;
    }
    if (item.linkedResourceId) {
      openInspector({
        kind: "linked_resource",
        resourceId: item.linkedResourceId,
        courseId,
        title: item.title,
      });
      return;
    }
    if (item.itemType === "File") {
      const filename = item.localPath?.split(/[\\/]/).pop() ?? item.title;
      const category = inferLibraryItemCategory(item.contentType, filename);
      openInspector({
        kind: "library_item",
        title: item.title,
        item: {
          id: `file:${item.contentId ?? item.id}`,
          courseId,
          source: "canvas_file",
          title: item.title,
          filename,
          contentType: item.contentType,
          category,
          sizeBytes: null,
          status: item.localStatus ?? "downloaded",
          domain: null,
          originalUrl: null,
          localPath: item.localPath,
          assetUrl: item.assetUrl,
          snapshotAssetUrl: null,
          readingTimeMin: null,
          discoveredVia: "module",
          updatedAt: null,
        },
      });
      return;
    }
    if (item.externalUrl) {
      void openExternalUrl(item.externalUrl);
    }
  }

  if (isLoading) {
    return (
      <div className="space-y-3">
        <Skeleton className="h-28" />
        <Skeleton className="h-28" />
      </div>
    );
  }

  if (modules.length === 0) {
    return (
      <EmptyState
        icon={<FolderKanban className="size-5" />}
        title="No modules published"
        description="This course does not organize materials into Canvas modules. Check Readings & Files or My Work instead."
      />
    );
  }

  return (
    <div className="space-y-3.5" data-testid="modules-tree">
      {modules.map((mod) => {
        const open = !collapsed.has(mod.id);
        const itemCount = mod.items.filter(
          (i) => i.itemType !== "SubHeader",
        ).length;
        return (
          <Card key={mod.id} className="overflow-hidden">
            <Collapsible open={open} onOpenChange={() => toggleModule(mod.id)}>
              <CollapsibleTrigger asChild>
                <button
                  type="button"
                  className="w-full flex items-center justify-between gap-3 px-4 py-3 cursor-pointer text-left outline-none transition-colors duration-150 hover:bg-[var(--surface-hover)] focus-visible:bg-[var(--surface-hover)]"
                >
                  <div className="flex items-center gap-2 min-w-0">
                    {open ? (
                      <ChevronDown className="size-3.5 text-muted-foreground shrink-0" />
                    ) : (
                      <ChevronRight className="size-3.5 text-muted-foreground shrink-0" />
                    )}
                    <h3 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground truncate">
                      {mod.name}
                    </h3>
                  </div>
                  <span className="text-xs tabular-nums text-muted-foreground shrink-0">
                    {itemCount} {itemCount === 1 ? "item" : "items"}
                  </span>
                </button>
              </CollapsibleTrigger>

              <CollapsibleContent>
                <ul className="divide-y divide-border border-t border-border list-none m-0 p-0">
                  {mod.items.map((item) => {
                    if (item.itemType === "SubHeader") {
                      return (
                        <li
                          key={item.id}
                          className="px-4 pt-3 pb-1.5 text-xs font-semibold text-muted-foreground"
                          style={{ paddingLeft: `${16 + item.indent * 18}px` }}
                        >
                          {item.title}
                        </li>
                      );
                    }
                    const statusInfo = resolveModuleItemStatus(
                      item.localStatus,
                      item,
                    );
                    return (
                      <li key={item.id}>
                        <button
                          type="button"
                          onClick={() => handleSelectItem(item)}
                          style={{ paddingLeft: `${16 + item.indent * 18}px` }}
                          className="w-full flex items-center justify-between gap-3 pr-4 py-2.5 text-left cursor-pointer outline-none transition-colors duration-150 hover:bg-[var(--surface-hover)] focus-visible:bg-[var(--surface-hover)]"
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            <span className="shrink-0">
                              {moduleItemIcon(item)}
                            </span>
                            <div className="min-w-0">
                              <p className="text-[13.5px] font-medium text-foreground truncate">
                                {item.title}
                              </p>
                              <p className="text-xs text-muted-foreground">
                                {formatModuleItemType(item.itemType)}
                              </p>
                            </div>
                          </div>
                          <div className="flex items-center gap-2 shrink-0">
                            {statusInfo &&
                              (statusInfo.exceptionalVariant ? (
                                <Badge variant={statusInfo.exceptionalVariant}>
                                  {statusInfo.label}
                                </Badge>
                              ) : (
                                <span className="text-xs text-muted-foreground">
                                  {statusInfo.label}
                                </span>
                              ))}
                            {(item.itemType === "ExternalUrl" ||
                              item.itemType === "ExternalTool") &&
                              !item.linkedResourceId && (
                                <ExternalLink className="size-3.5 text-muted-foreground" />
                              )}
                          </div>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </CollapsibleContent>
            </Collapsible>
          </Card>
        );
      })}
    </div>
  );
}
