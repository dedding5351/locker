import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  BookOpen,
  Code2,
  FileCheck2,
  FileCode2,
  FileText,
  Film,
  Globe,
  Grid2X2,
  Image,
  List,
  Lock,
  MessageSquareText,
  Presentation,
  Search,
} from "lucide-react";
import { ipc } from "../../lib/ipc";
import type {
  LibraryItem,
  LibraryItemCategory,
  LibrarySortBy,
} from "../../lib/types";
import { formatBytes, formatRelativeTime } from "../../lib/aurora";
import { formatLibraryCategory, formatResourceStatus } from "../../lib/format";
import { getExternalPlatformBookmarkBadge } from "../../lib/external-platforms";
import { cn } from "@/lib/utils";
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
  type BadgeVariant,
} from "../ui";

const LIBRARY_CATEGORY_IDS: LibraryItemCategory[] = [
  "all",
  "pdfs",
  "slides",
  "documents",
  "archived_articles",
  "code_data",
  "images_media",
  "bookmarks",
];

export function sortLibraryItems(
  items: ReadonlyArray<LibraryItem>,
  sortBy: LibrarySortBy,
  sortDesc: boolean,
): LibraryItem[] {
  const copy = [...items];
  const dir = sortDesc ? -1 : 1;
  copy.sort((a, b) => {
    if (sortBy === "size") {
      const sa = a.sizeBytes ?? -1;
      const sb = b.sizeBytes ?? -1;
      if (sa !== sb) return (sa - sb) * dir;
      return a.title.localeCompare(b.title, undefined, { sensitivity: "base" });
    }
    if (sortBy === "date") {
      const da = a.updatedAt ? Date.parse(a.updatedAt) : Number.NaN;
      const db = b.updatedAt ? Date.parse(b.updatedAt) : Number.NaN;
      const hasA = Number.isFinite(da);
      const hasB = Number.isFinite(db);
      if (hasA && hasB && da !== db) return (da - db) * dir;
      if (hasA !== hasB) return hasA ? -1 : 1;
      const strCmp = (a.updatedAt ?? "").localeCompare(b.updatedAt ?? "");
      if (strCmp !== 0) return strCmp * dir;
      return a.title.localeCompare(b.title, undefined, { sensitivity: "base" });
    }
    const titleCmp = a.title.localeCompare(b.title, undefined, {
      sensitivity: "base",
    });
    if (titleCmp !== 0) return titleCmp * dir;
    return a.id.localeCompare(b.id);
  });
  return copy;
}

export const LIBRARY_CATEGORIES: Array<{
  id: LibraryItemCategory;
  label: string;
}> = LIBRARY_CATEGORY_IDS.map((id) => ({
  id,
  label: formatLibraryCategory(id),
}));

/** Human label for a library item's local archive status. */
export function formatLibraryItemStatus(
  status: LibraryItem["status"],
  item?: Pick<LibraryItem, "originalUrl" | "domain" | "title">,
): string {
  switch (status) {
    case "downloaded":
      return "Saved";
    case "manual_attached":
      return "Attached locally";
    case "archived":
      return "Archived";
    case "external_platform":
      if (item) {
        return getExternalPlatformBookmarkBadge({
          originalUrl: item.originalUrl ?? "",
          finalUrl: null,
          domain: item.domain,
          title: item.title,
          anchorText: null,
        }).label;
      }
      return "External Platform";
    default:
      return formatResourceStatus(status);
  }
}

export function libraryStatusVariant(
  status: LibraryItem["status"],
  item?: Pick<LibraryItem, "originalUrl" | "domain" | "title">,
): BadgeVariant {
  if (status === "downloaded" || status === "manual_attached") return "success";
  if (status === "archived") return "info";
  if (status === "streaming_embed") return "purple";
  if (status === "external_platform") {
    if (item) {
      return getExternalPlatformBookmarkBadge({
        originalUrl: item.originalUrl ?? "",
        finalUrl: null,
        domain: item.domain,
        title: item.title,
        anchorText: null,
      }).variant;
    }
    return "info";
  }
  return "warning";
}

/** Returns true only for exceptional states that warrant a semantic status badge. */
export function isExceptionalLibraryStatus(
  status: LibraryItem["status"],
): boolean {
  return (
    status === "auth_required" ||
    status === "paywalled" ||
    status === "unreachable" ||
    status === "failed" ||
    status === "too_large"
  );
}

const viewToggleClass = (active: boolean) =>
  cn(
    "size-7 rounded-md inline-flex items-center justify-center cursor-pointer transition-[background-color,color] duration-150 ease-[var(--ease-out-quart)] outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
    active
      ? "bg-card text-foreground shadow-2xs"
      : "text-muted-foreground hover:text-foreground",
  );

export function LibraryViewToggle({
  value,
  onChange,
  listLabel,
  gridLabel,
}: {
  value: "list" | "grid";
  onChange: (value: "list" | "grid") => void;
  listLabel: string;
  gridLabel: string;
}) {
  return (
    <div className="inline-flex rounded-lg bg-[var(--surface-sunken)] p-0.5">
      <button
        type="button"
        aria-label={listLabel}
        aria-pressed={value === "list"}
        onClick={() => onChange("list")}
        className={viewToggleClass(value === "list")}
      >
        <List className="size-3.5" />
      </button>
      <button
        type="button"
        aria-label={gridLabel}
        aria-pressed={value === "grid"}
        onClick={() => onChange("grid")}
        className={viewToggleClass(value === "grid")}
      >
        <Grid2X2 className="size-3.5" />
      </button>
    </div>
  );
}

export function renderLibraryItemIcon(item: LibraryItem) {
  if (item.status === "streaming_embed") {
    return <Film className="size-4 text-[var(--status-purple)]" />;
  }
  if (item.status === "external_platform") {
    const ext = getExternalPlatformBookmarkBadge({
      originalUrl: item.originalUrl ?? "",
      finalUrl: null,
      domain: item.domain,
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
  if (item.category === "slides")
    return <Presentation className="size-4 text-muted-foreground" />;
  if (item.category === "archived_articles")
    return <Globe className="size-4 text-muted-foreground" />;
  if (item.category === "code_data")
    return <FileCode2 className="size-4 text-muted-foreground" />;
  if (item.category === "images_media")
    return <Image className="size-4 text-muted-foreground" />;
  if (item.category === "bookmarks")
    return <Lock className="size-4 text-[var(--status-warning)]" />;
  return <FileText className="size-4 text-muted-foreground" />;
}

export function AllReadingsView() {
  const openInspector = useUiStore((s) => s.openInspector);
  const [selectedCourseId, setSelectedCourseId] = useState<string>("all");
  const [category, setCategory] = useState<LibraryItemCategory>("all");
  const [query, setQuery] = useState("");
  const [sortBy, setSortBy] = useState<LibrarySortBy>("name");
  const [viewMode, setViewMode] = useState<"list" | "grid">("list");

  const { data: courses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
  });

  const sortDesc = sortBy === "size" || sortBy === "date";

  const { data: items = [], isLoading } = useQuery({
    queryKey: [
      "all-readings",
      courses.map((c) => c.id),
      selectedCourseId,
      category,
      query,
      sortBy,
      sortDesc,
    ],
    enabled: courses.length > 0,
    queryFn: async () => {
      const targetCourses =
        selectedCourseId !== "all"
          ? courses.filter((c) => c.id === Number(selectedCourseId))
          : courses;
      const results = await Promise.all(
        targetCourses.map((c) =>
          ipc.libraryGetCourseLibrary(c.id, {
            category,
            query: query.trim() || undefined,
            sortBy,
            sortDesc,
          }),
        ),
      );
      return sortLibraryItems(results.flat(), sortBy, sortDesc);
    },
  });

  const courseCodeMap = useMemo(
    () => new Map(courses.map((c) => [c.id, c.courseCode])),
    [courses],
  );

  function handleOpen(item: LibraryItem) {
    if (
      item.source === "web_article" ||
      item.source === "bookmark" ||
      item.source === "external_file"
    ) {
      openInspector({
        kind: "linked_resource",
        resourceId: item.id,
        courseId: item.courseId,
        title: item.title,
      });
    } else {
      openInspector({ kind: "library_item", item, title: item.title });
    }
  }

  return (
    <div className="px-5 @xl:px-6 @4xl:px-8 pb-8 pt-2 space-y-5 max-w-6xl mx-auto">
      <div className="space-y-1">
        <h1 className="text-[24px] font-semibold leading-tight tracking-[-0.025em] text-foreground">
          All Readings &amp; Files
        </h1>
        <p className="text-[13.5px] text-muted-foreground">
          Canvas files, harvested external PDFs, archived web articles, and
          bookmarks across every course.
        </p>
      </div>

      {/* Filter controls */}
      <div className="space-y-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative flex-1 min-w-[200px]">
            <Search className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              aria-label="Filter all readings"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter by title, filename, or domain…"
              className="pl-8"
            />
          </div>

          <Select value={selectedCourseId} onValueChange={setSelectedCourseId}>
            <SelectTrigger
              aria-label="Filter readings by course"
              className="w-[180px]"
            >
              <SelectValue placeholder="All Courses" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All Courses</SelectItem>
              {courses.map((c) => (
                <SelectItem key={c.id} value={String(c.id)}>
                  {c.courseCode} · {c.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>

          <Select
            value={sortBy}
            onValueChange={(v) => setSortBy(v as LibrarySortBy)}
          >
            <SelectTrigger aria-label="Sort readings" className="w-[136px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="name">Sort: Name</SelectItem>
              <SelectItem value="date">Sort: Recent</SelectItem>
              <SelectItem value="size">Sort: Size</SelectItem>
            </SelectContent>
          </Select>

          <LibraryViewToggle
            value={viewMode}
            onChange={setViewMode}
            listLabel="List view"
            gridLabel="Grid view"
          />
        </div>

        <FilterPills
          aria-label="Reading category filters"
          options={LIBRARY_CATEGORIES}
          value={category}
          onChange={setCategory}
        />
      </div>

      {/* Items */}
      {isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-14" />
          <Skeleton className="h-14" />
        </div>
      ) : items.length === 0 ? (
        <EmptyState
          icon={<BookOpen className="size-5" />}
          title="No readings match this filter"
          description="Try switching back to All or clearing your search query."
        />
      ) : viewMode === "grid" ? (
        <div className="grid grid-cols-1 @lg:grid-cols-2 @3xl:grid-cols-3 gap-3">
          {items.map((item) => {
            const exceptional = isExceptionalLibraryStatus(item.status);
            const statusText = formatLibraryItemStatus(item.status, item);
            return (
              <button
                key={`${item.courseId}-${item.id}`}
                type="button"
                onClick={() => handleOpen(item)}
                className="min-w-0 text-left rounded-xl border border-border bg-card p-3.5 cursor-pointer space-y-1.5 outline-none transition-[background-color,border-color] duration-150 ease-[var(--ease-out-quart)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-hover)] focus-visible:ring-2 focus-visible:ring-ring/40"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 min-w-0">
                    <span className="shrink-0">
                      {renderLibraryItemIcon(item)}
                    </span>
                    <span className="text-xs font-semibold text-secondary-foreground truncate">
                      {courseCodeMap.get(item.courseId) ??
                        `Course ${item.courseId}`}
                    </span>
                  </div>
                  {exceptional ? (
                    <Badge variant={libraryStatusVariant(item.status, item)}>
                      {statusText}
                    </Badge>
                  ) : (
                    <span className="text-xs text-muted-foreground shrink-0">
                      {statusText}
                    </span>
                  )}
                </div>
                <p className="text-[13.5px] font-medium text-foreground line-clamp-2 leading-snug">
                  {item.title}
                </p>
                <p className="text-xs text-muted-foreground truncate tabular-nums">
                  {item.domain ?? item.filename ?? "Local archive"}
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
                key={`${item.courseId}-${item.id}`}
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
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2 min-w-0">
                      <span className="shrink-0 text-xs font-semibold text-secondary-foreground">
                        {courseCodeMap.get(item.courseId) ?? item.courseId}
                      </span>
                      <p className="text-[13.5px] font-medium text-foreground truncate min-w-0">
                        {item.title}
                      </p>
                    </div>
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
