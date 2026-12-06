import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { BookOpen, Search } from "lucide-react";
import { ipc } from "../../lib/ipc";
import type {
  LibraryItem,
  LibraryItemCategory,
  LibrarySortBy,
} from "../../lib/types";
import { formatBytes, formatRelativeTime } from "../../lib/aurora";
import { useUiStore } from "../../stores/ui-store";
import {
  Badge,
  Card,
  EmptyState,
  FilterPills,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Skeleton,
} from "../ui";
import {
  LIBRARY_CATEGORIES,
  LibraryViewToggle,
  formatLibraryItemStatus,
  isExceptionalLibraryStatus,
  libraryStatusVariant,
  renderLibraryItemIcon,
} from "./AllReadingsView";

export interface LibraryTabProps {
  courseId: number;
}

export function LibraryTab({ courseId }: LibraryTabProps) {
  const openInspector = useUiStore((s) => s.openInspector);
  const [category, setCategory] = useState<LibraryItemCategory>("all");
  const [query, setQuery] = useState("");
  const [sortBy, setSortBy] = useState<LibrarySortBy>("name");
  const [viewMode, setViewMode] = useState<"list" | "grid">("list");

  const sortDesc = sortBy === "size" || sortBy === "date";

  const { data: items = [], isLoading } = useQuery({
    queryKey: ["course-library", courseId, category, query, sortBy, sortDesc],
    queryFn: () =>
      ipc.libraryGetCourseLibrary(courseId, {
        category,
        query: query.trim() || undefined,
        sortBy,
        sortDesc,
      }),
  });

  function handleOpen(item: LibraryItem) {
    if (
      item.source === "web_article" ||
      item.source === "bookmark" ||
      item.source === "external_file"
    ) {
      openInspector({
        kind: "linked_resource",
        resourceId: item.id,
        courseId,
        title: item.title,
      });
    } else {
      openInspector({ kind: "library_item", item, title: item.title });
    }
  }

  return (
    <div className="space-y-4" data-testid="course-library-tab">
      {/* Toolbar */}
      <div className="space-y-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative flex-1 min-w-[200px]">
            <Search className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              aria-label="Filter course readings"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter files, PDFs, or archived articles…"
              className="pl-8"
            />
          </div>

          <Select
            value={sortBy}
            onValueChange={(v) => setSortBy(v as LibrarySortBy)}
          >
            <SelectTrigger
              aria-label="Sort course readings"
              className="w-[136px]"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="name">Sort: Name</SelectItem>
              <SelectItem value="date">Sort: Updated</SelectItem>
              <SelectItem value="size">Sort: Size</SelectItem>
            </SelectContent>
          </Select>

          <LibraryViewToggle
            value={viewMode}
            onChange={setViewMode}
            listLabel="List layout"
            gridLabel="Grid layout"
          />
        </div>

        <FilterPills
          aria-label="Library category filters"
          options={LIBRARY_CATEGORIES}
          value={category}
          onChange={setCategory}
        />
      </div>

      {/* Results */}
      {isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-14" />
          <Skeleton className="h-14" />
        </div>
      ) : items.length === 0 ? (
        <EmptyState
          icon={<BookOpen className="size-5" />}
          title="No items in this category"
          description="Try another category or clear your search."
        />
      ) : viewMode === "grid" ? (
        <div className="grid grid-cols-1 @lg:grid-cols-2 @3xl:grid-cols-3 gap-3">
          {items.map((item) => {
            const exceptional = isExceptionalLibraryStatus(item.status);
            const statusText = formatLibraryItemStatus(item.status, item);
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => handleOpen(item)}
                className="min-w-0 text-left rounded-xl border border-border bg-card p-3.5 cursor-pointer space-y-1.5 outline-none transition-[background-color,border-color] duration-150 ease-[var(--ease-out-quart)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-hover)] focus-visible:ring-2 focus-visible:ring-ring/40"
              >
                <div className="flex items-center justify-between gap-2">
                  {renderLibraryItemIcon(item)}
                  {exceptional ? (
                    <Badge variant={libraryStatusVariant(item.status, item)}>
                      {statusText}
                    </Badge>
                  ) : (
                    <span className="text-xs text-muted-foreground">
                      {statusText}
                    </span>
                  )}
                </div>
                <p className="text-[13.5px] font-medium text-foreground line-clamp-2 leading-snug">
                  {item.title}
                </p>
                <p className="text-xs text-muted-foreground truncate tabular-nums">
                  {item.domain ?? item.filename ?? "Saved locally"}
                  {item.sizeBytes ? ` · ${formatBytes(item.sizeBytes)}` : ""}
                </p>
              </button>
            );
          })}
        </div>
      ) : (
        <Card className="divide-y divide-border overflow-hidden">
          {items.map((item) => {
            const exceptional = isExceptionalLibraryStatus(item.status);
            const statusText = formatLibraryItemStatus(item.status, item);
            const relTime = item.updatedAt
              ? formatRelativeTime(item.updatedAt)
              : null;
            return (
              <div
                key={item.id}
                onClick={() => handleOpen(item)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    handleOpen(item);
                  }
                }}
                className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 cursor-pointer outline-none transition-colors duration-150 hover:bg-[var(--surface-hover)] focus-visible:bg-[var(--surface-hover)]"
              >
                <div className="flex items-start gap-2.5 min-w-0 flex-1">
                  <span className="mt-0.5 shrink-0">
                    {renderLibraryItemIcon(item)}
                  </span>
                  <div className="min-w-0">
                    <p className="text-[13.5px] font-medium text-foreground truncate">
                      {item.title}
                    </p>
                    <p className="text-xs text-muted-foreground truncate mt-0.5 tabular-nums">
                      {item.domain ??
                        item.filename ??
                        item.localPath ??
                        "External"}
                      {item.sizeBytes
                        ? ` · ${formatBytes(item.sizeBytes)}`
                        : ""}
                      {item.readingTimeMin
                        ? ` · ${item.readingTimeMin} min read`
                        : ""}
                      {item.discoveredVia === "html_link"
                        ? " · Recovered from page"
                        : ""}
                    </p>
                  </div>
                </div>
                <div className="flex items-center gap-2 shrink-0 text-xs tabular-nums text-muted-foreground">
                  {exceptional ? (
                    <Badge variant={libraryStatusVariant(item.status, item)}>
                      {statusText}
                    </Badge>
                  ) : (
                    <span>{statusText}</span>
                  )}
                  {relTime && (
                    <span className="hidden @lg:inline">
                      {!exceptional ? `· ${relTime}` : relTime}
                    </span>
                  )}
                </div>
              </div>
            );
          })}
        </Card>
      )}
    </div>
  );
}
