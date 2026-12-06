import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Archive,
  BookOpen,
  Briefcase,
  FileText,
  Globe,
  MessageSquare,
  Plus,
  Settings,
  UserPlus,
  X,
} from "lucide-react";
import { ipc } from "../../lib/ipc";
import type {
  LibraryItem,
  LibraryItemCategory,
  LibraryItemSource,
  SearchEntityKind,
  SearchHit,
} from "../../lib/types";
import { parseSafeSnippet } from "../../lib/aurora";
import { inferLibraryItemCategory } from "../../lib/format";
import { formatCourseDisplay } from "../../lib/course-display";
import {
  buildTermDateLookup,
  formatCourseTerm,
  groupCoursesByTerm,
} from "../../lib/term";
import {
  useUiStore,
  type RecentOpenedMeta,
  type SearchKindPreset,
} from "../../stores/ui-store";
import {
  Button,
  CommandDialog,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  FilterPills,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui";

const KIND_FILTERS: Array<{
  id: SearchKindPreset;
  label: string;
  kinds?: SearchEntityKind[];
}> = [
  { id: "all", label: "All" },
  { id: "files", label: "PDFs & Files", kinds: ["file"] },
  { id: "pages", label: "Pages", kinds: ["page"] },
  { id: "articles", label: "Articles", kinds: ["article"] },
  { id: "my_work", label: "My Work", kinds: ["assignment", "submission"] },
  { id: "posts", label: "Posts", kinds: ["post"] },
];

const GROUP_LABELS: Record<SearchEntityKind, string> = {
  file: "PDFs & Files",
  page: "Canvas Pages",
  article: "Archived Articles",
  submission: "My Submissions",
  assignment: "Assignments",
  post: "Announcements & Discussions",
  course: "Courses",
};

function kindIcon(kind: SearchEntityKind) {
  switch (kind) {
    case "file":
      return <FileText className="size-3.5 text-[var(--status-error)]/80" />;
    case "page":
      return <BookOpen className="size-3.5 text-foreground/80" />;
    case "article":
      return <Globe className="size-3.5 text-[var(--status-info)]" />;
    case "assignment":
    case "submission":
      return <Briefcase className="size-3.5 text-[var(--status-success)]" />;
    case "post":
      return <MessageSquare className="size-3.5 text-[var(--status-purple)]" />;
    default:
      return <Archive className="size-3.5 text-muted-foreground" />;
  }
}

function hitKey(hit: SearchHit, index: number): string {
  return `${hit.entityKind}::${hit.entityId}::${index}`;
}

function kindLabelForHit(hit: SearchHit): string {
  switch (hit.entityKind) {
    case "page":
      return "Page";
    case "article":
      return "Reading";
    case "assignment":
      return "My work";
    case "submission":
      return "Submission";
    case "post":
      return "Post";
    case "file": {
      const path = (hit.localPath ?? hit.title).toLowerCase();
      if (path.endsWith(".pdf")) return "PDF";
      if (
        path.endsWith(".ppt") ||
        path.endsWith(".pptx") ||
        path.endsWith(".key")
      ) {
        return "Slides";
      }
      return hit.entityId.startsWith("res:") ? "Reading" : "File";
    }
    default:
      return "Reading";
  }
}

function inferContentType(filename: string | null): string | null {
  if (!filename) return null;
  const lower = filename.toLowerCase();
  if (lower.endsWith(".pdf")) return "application/pdf";
  if (lower.endsWith(".md") || lower.endsWith(".markdown"))
    return "text/markdown";
  if (lower.endsWith(".json")) return "application/json";
  if (lower.endsWith(".csv")) return "text/csv";
  if (lower.endsWith(".txt")) return "text/plain";
  return null;
}

function buildLibraryItemFromHit(
  hit: SearchHit,
  options?: {
    source?: LibraryItemSource;
    contentType?: string | null;
    discoveredVia?: string | null;
    defaultExtension?: string;
  },
): LibraryItem {
  const pathBasename = hit.localPath?.split(/[\\/]/).pop()?.trim() || null;
  const fallbackName =
    options?.defaultExtension &&
    !hit.title.toLowerCase().endsWith(`.${options.defaultExtension}`)
      ? `${hit.title}.${options.defaultExtension}`
      : hit.title;
  const filename = pathBasename ?? fallbackName;
  const contentType = options?.contentType ?? inferContentType(filename);
  const category: LibraryItemCategory = inferLibraryItemCategory(
    contentType,
    filename,
  );

  return {
    id: hit.entityId,
    courseId: hit.courseId,
    source: options?.source ?? "external_file",
    title: hit.title,
    filename,
    contentType,
    category,
    sizeBytes: null,
    status: "downloaded",
    domain: null,
    originalUrl: null,
    localPath: hit.localPath,
    assetUrl: hit.assetUrl,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: options?.discoveredVia ?? null,
    updatedAt: null,
  };
}

function resolveTargetAssignmentId(hit: SearchHit): number | null {
  if (
    hit.targetAssignmentId != null &&
    Number.isFinite(hit.targetAssignmentId) &&
    hit.targetAssignmentId > 0
  ) {
    return hit.targetAssignmentId;
  }
  if (/^(attachment:)?\d+$/.test(hit.entityId)) {
    const parsed = Number(hit.entityId.replace(/^attachment:/, ""));
    if (Number.isFinite(parsed) && parsed > 0) {
      return parsed;
    }
  }
  return null;
}

export function SafeHighlightSnippet({ snippet }: { snippet: string }) {
  const parts = parseSafeSnippet(snippet);
  return (
    <span className="text-xs text-muted-foreground line-clamp-2 leading-relaxed">
      {parts.map((part, idx) =>
        part.highlighted ? (
          <mark key={idx} className="locker-mark">
            {part.text}
          </mark>
        ) : (
          <span key={idx}>{part.text}</span>
        ),
      )}
    </span>
  );
}

export function CommandPalette() {
  const open = useUiStore((s) => s.commandPaletteOpen);
  const commandPalettePreset = useUiStore((s) => s.commandPalettePreset);
  const setOpen = useUiStore((s) => s.setCommandPaletteOpen);
  const setActiveView = useUiStore((s) => s.setActiveView);
  const openSettings = useUiStore((s) => s.openSettings);
  const openCourse = useUiStore((s) => s.openCourse);
  const openInspector = useUiStore((s) => s.openInspector);
  const closeInspector = useUiStore((s) => s.closeInspector);
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const openAddAccountModal = useUiStore((s) => s.openAddAccountModal);
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);

  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [kindPreset, setKindPreset] = useState<SearchKindPreset>(() =>
    open ? commandPalettePreset : "all",
  );
  const [courseId, setCourseId] = useState<string>("all");
  const [termName, setTermName] = useState<string>("all");
  const [selectedValue, setSelectedValue] = useState<string>("");

  useEffect(() => {
    if (open) {
      setKindPreset(commandPalettePreset);
    } else {
      setKindPreset("all");
    }
  }, [open, commandPalettePreset]);

  useEffect(() => {
    const timer = setTimeout(() => {
      setDebouncedQuery(query);
    }, 60);
    return () => clearTimeout(timer);
  }, [query]);

  const { data: courses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
    enabled: open,
  });

  const termGroups = useMemo(
    () => groupCoursesByTerm(courses, termDisplayStyle),
    [courses, termDisplayStyle],
  );

  const selectedTermGroup = useMemo(
    () =>
      termName !== "all"
        ? termGroups.find((g) => g.label === termName)
        : undefined,
    [termGroups, termName],
  );

  const effectiveTermFilter = selectedTermGroup
    ? selectedTermGroup.label
    : "all";

  const courseById = useMemo(
    () => new Map(courses.map((c) => [c.id, c])),
    [courses],
  );

  const dateLookup = useMemo(() => buildTermDateLookup(courses), [courses]);

  const selectedKinds = useMemo(
    () => KIND_FILTERS.find((f) => f.id === kindPreset)?.kinds,
    [kindPreset],
  );

  const { data: response, isFetching } = useQuery({
    queryKey: [
      "search",
      debouncedQuery,
      selectedKinds,
      courseId,
      effectiveTermFilter,
      selectedTermGroup?.rawNames,
    ],
    enabled: open && debouncedQuery.trim().length > 0,
    queryFn: () =>
      ipc.searchQuery(debouncedQuery, {
        entityKinds: selectedKinds,
        courseId: courseId !== "all" ? Number(courseId) : undefined,
        termName:
          selectedTermGroup && selectedTermGroup.rawNames.length === 1
            ? selectedTermGroup.rawNames[0]
            : undefined,
        termNames:
          selectedTermGroup && selectedTermGroup.rawNames.length > 0
            ? selectedTermGroup.rawNames
            : undefined,
        limit: 25,
      }),
  });

  const hits = useMemo(() => response?.hits ?? [], [response?.hits]);

  const grouped = useMemo(() => {
    const map = new Map<SearchEntityKind, SearchHit[]>();
    for (const h of hits) {
      const list = map.get(h.entityKind) ?? [];
      list.push(h);
      map.set(h.entityKind, list);
    }
    return Array.from(map.entries());
  }, [hits]);

  const quickActions = useMemo(
    () => [
      {
        value: "action::add-courses",
        title: "Add Courses from Canvas…",
        subtitle: "Discover and incrementally archive more classes",
        keywords: "add courses classes canvas sync import enroll",
        icon: <Plus className="size-3.5 text-foreground" />,
        onSelect: () => {
          setOpen(false);
          openAddCoursesModal();
        },
      },
      {
        value: "action::add-account",
        title: "Add Canvas Account…",
        subtitle: "Connect another university or school via SSO or PAT",
        keywords: "add canvas account school institution connect login sso pat",
        icon: <UserPlus className="size-3.5 text-foreground" />,
        onSelect: () => {
          setOpen(false);
          openAddAccountModal({ mode: "add", returnToAddCourses: true });
        },
      },
      {
        value: "action::manage-accounts",
        title: "Manage Canvas Accounts",
        subtitle: "View connected institutions, reconnect, or remove accounts",
        keywords: "manage canvas accounts settings auth disconnect reconnect",
        icon: <Settings className="size-3.5 text-muted-foreground" />,
        onSelect: () => {
          setOpen(false);
          openSettings("accounts");
        },
      },
    ],
    [setOpen, openAddCoursesModal, openAddAccountModal, openSettings],
  );

  const visibleQuickActions = useMemo(() => {
    const rawTrimmed = query.trim().toLowerCase();
    if (!rawTrimmed) return quickActions;
    const trimmed = debouncedQuery.trim().toLowerCase();
    if (!trimmed || rawTrimmed !== trimmed || kindPreset !== "all") return [];
    const tokens = trimmed.split(/\s+/).filter(Boolean);
    return quickActions.filter((a) => {
      const hay = `${a.title} ${a.keywords}`.toLowerCase();
      return tokens.every((t) => hay.includes(t));
    });
  }, [query, debouncedQuery, kindPreset, quickActions]);

  const orderedEntries = useMemo(() => {
    let idx = 0;
    return grouped.map(([kind, groupHits]) => ({
      kind,
      items: groupHits.map((hit) => ({
        hit,
        value: hitKey(hit, idx++),
      })),
    }));
  }, [grouped]);

  const flatValues = useMemo(
    () => [
      ...orderedEntries.flatMap((g) => g.items.map((item) => item.value)),
      ...visibleQuickActions.map((a) => a.value),
    ],
    [orderedEntries, visibleQuickActions],
  );

  const effectiveSelectedValue = flatValues.includes(selectedValue)
    ? selectedValue
    : (flatValues[0] ?? "");

  useEffect(() => {
    setSelectedValue(flatValues[0] ?? "");
  }, [debouncedQuery, kindPreset, courseId, termName, flatValues]);

  const terms = useMemo(() => termGroups.map((g) => g.label), [termGroups]);

  function handleSelectHit(hit: SearchHit) {
    setOpen(false);
    if (hit.entityKind === "course") {
      closeInspector();
      if (hit.courseId > 0) {
        openCourse(hit.courseId, "overview");
      } else {
        setActiveView("home");
      }
      return;
    }
    const course = hit.courseId > 0 ? courseById.get(hit.courseId) : undefined;
    const meta: RecentOpenedMeta = {
      courseId: hit.courseId,
      courseCode: course
        ? formatCourseDisplay(course).shortCode
        : hit.courseId <= 0
          ? hit.courseLabel
          : undefined,
      institutionId: course?.institutionId,
      title: hit.title,
      kindLabel: kindLabelForHit(hit),
    };
    if (hit.entityKind === "page") {
      if (hit.courseId > 0) {
        openCourse(hit.courseId, "modules");
      }
      openInspector(
        {
          kind: "page",
          pageId: hit.entityId,
          courseId: hit.courseId,
          title: hit.title,
        },
        { meta },
      );
      return;
    }
    if (hit.entityKind === "assignment" || hit.entityKind === "submission") {
      const assignmentId = resolveTargetAssignmentId(hit);
      if (assignmentId != null && hit.courseId > 0) {
        openCourse(hit.courseId, "my_work");
        openInspector(
          {
            kind: "assignment",
            assignmentId,
            courseId: hit.courseId,
            title: hit.title,
          },
          { expanded: true, meta },
        );
        return;
      }
      if (hit.courseId > 0) {
        openCourse(hit.courseId, "my_work");
      } else {
        setActiveView("my_work");
      }
      if (hit.localPath || hit.assetUrl) {
        openInspector(
          {
            kind: "library_item",
            title: hit.title,
            item: buildLibraryItemFromHit(hit, {
              source: "external_file",
              discoveredVia: "external_connector",
            }),
          },
          { meta },
        );
      }
      return;
    }
    if (hit.entityKind === "post") {
      if (/^\d+$/.test(hit.entityId) && hit.courseId > 0) {
        openCourse(hit.courseId, "posts");
        openInspector(
          {
            kind: "post",
            postId: Number(hit.entityId),
            courseId: hit.courseId,
            title: hit.title,
          },
          { meta },
        );
        return;
      }
      if (hit.courseId > 0) {
        openCourse(hit.courseId, "posts");
      }
      if (hit.localPath || hit.assetUrl) {
        openInspector(
          {
            kind: "library_item",
            title: hit.title,
            item: buildLibraryItemFromHit(hit, {
              source: "external_file",
              contentType: "text/markdown",
              discoveredVia: "external_post",
              defaultExtension: "md",
            }),
          },
          { meta },
        );
      }
      return;
    }
    if (hit.entityKind === "article" || hit.entityId.startsWith("res:")) {
      if (hit.courseId > 0) {
        openCourse(hit.courseId, "readings");
      }
      openInspector(
        {
          kind: "linked_resource",
          resourceId: hit.entityId,
          courseId: hit.courseId,
          title: hit.title,
        },
        { meta },
      );
      return;
    }
    if (hit.courseId > 0) {
      openCourse(hit.courseId, "readings");
    }
    openInspector(
      {
        kind: "library_item",
        title: hit.title,
        item: buildLibraryItemFromHit(hit, { source: "canvas_file" }),
      },
      { meta },
    );
  }

  return (
    <CommandDialog
      open={open}
      onOpenChange={setOpen}
      title="Search Locker vault"
      description="Search across all courses, PDFs, pages, and submissions."
      commandProps={{
        label: "Search vault query",
        shouldFilter: false,
        loop: true,
        value: effectiveSelectedValue,
        onValueChange: setSelectedValue,
      }}
    >
      <div data-testid="command-palette" className="flex flex-col">
        {/* Search Input Row */}
        <CommandInput
          aria-label="Search vault query"
          value={query}
          onValueChange={setQuery}
          placeholder="Search PDFs, readings, pages, submissions, and comments…"
          autoFocus
          rightSlot={
            <div className="flex items-center gap-1.5 shrink-0">
              {query && (
                <button
                  type="button"
                  aria-label="Clear search"
                  onClick={() => setQuery("")}
                  className="size-5 rounded inline-flex items-center justify-center text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer"
                >
                  <X className="size-3.5" />
                </button>
              )}
              <kbd className="rounded border border-border bg-[var(--surface-sunken)] px-1.5 py-0.5 text-xs text-muted-foreground">
                ESC
              </kbd>
            </div>
          }
        />

        {/* Compact Filter Bar */}
        <div className="px-3.5 py-2 border-b border-border bg-[var(--surface-sunken)]/70 space-y-2">
          <FilterPills
            ariaLabel="Search kind filter"
            options={KIND_FILTERS.map((f) => ({ id: f.id, label: f.label }))}
            value={kindPreset}
            onChange={setKindPreset}
            className="gap-0.5"
          />

          <div className="flex flex-wrap items-center gap-2">
            <Select value={effectiveTermFilter} onValueChange={setTermName}>
              <SelectTrigger
                aria-label="Search term filter"
                className="h-7 text-xs w-[132px] bg-card/80 shadow-none"
              >
                <SelectValue placeholder="All Terms" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All Terms</SelectItem>
                {terms.map((t) => (
                  <SelectItem key={t} value={t}>
                    {t}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>

            <Select value={courseId} onValueChange={setCourseId}>
              <SelectTrigger
                aria-label="Search course filter"
                className="h-7 text-xs w-[176px] bg-card/80 shadow-none"
              >
                <SelectValue placeholder="All Courses" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">All Courses</SelectItem>
                {courses.map((c) => {
                  const display = formatCourseDisplay(c);
                  return (
                    <SelectItem key={c.id} value={String(c.id)}>
                      {display.shortCode} · {display.cleanTitle}
                    </SelectItem>
                  );
                })}
              </SelectContent>
            </Select>

            {(courseId !== "all" ||
              termName !== "all" ||
              kindPreset !== "all") && (
              <Button
                type="button"
                variant="ghost"
                size="xs"
                onClick={() => {
                  setKindPreset("all");
                  setTermName("all");
                  setCourseId("all");
                }}
                className="h-6 px-2 text-xs text-muted-foreground hover:text-foreground"
              >
                Reset
              </Button>
            )}

            {response && debouncedQuery.trim() && (
              <span
                data-testid="command-palette-result-count"
                className="ml-auto text-xs text-muted-foreground tabular-nums"
              >
                {response.totalHits === 0 && visibleQuickActions.length > 0 ? (
                  <>
                    {visibleQuickActions.length} quick action
                    {visibleQuickActions.length === 1 ? "" : "s"} ·{" "}
                    {response.elapsedMs}ms
                  </>
                ) : (
                  <>
                    {response.totalHits + visibleQuickActions.length} result
                    {response.totalHits + visibleQuickActions.length === 1
                      ? ""
                      : "s"}{" "}
                    · {response.elapsedMs}ms
                  </>
                )}
              </span>
            )}
          </div>
        </div>

        {/* Grouped Results List (role="listbox") */}
        <CommandList label="Search results">
          {!query.trim() ? (
            <div>
              <CommandGroup heading="Quick Actions">
                {visibleQuickActions.map((action) => (
                  <CommandItem
                    key={action.value}
                    value={action.value}
                    onSelect={action.onSelect}
                  >
                    <span className="mt-0.5 shrink-0">{action.icon}</span>
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <span className="block text-[13px] font-medium text-foreground truncate">
                        {action.title}
                      </span>
                      <span className="block text-xs text-muted-foreground truncate">
                        {action.subtitle}
                      </span>
                    </div>
                  </CommandItem>
                ))}
              </CommandGroup>
              <div className="py-5 px-4 text-center space-y-1 border-t border-border/60">
                <p className="text-xs font-medium text-foreground">
                  Search across all courses, PDFs, pages, and submissions
                </p>
                <p className="text-xs text-muted-foreground">
                  Try &ldquo;scaled dot-product attention&rdquo;,
                  &ldquo;allocator.c&rdquo;, or &ldquo;virtual memory&rdquo;.
                </p>
              </div>
            </div>
          ) : !debouncedQuery.trim() ||
            (isFetching &&
              hits.length === 0 &&
              visibleQuickActions.length === 0) ? (
            <p className="py-8 text-center text-xs text-muted-foreground">
              Searching local index…
            </p>
          ) : orderedEntries.length === 0 &&
            visibleQuickActions.length === 0 ? (
            <div className="py-10 px-4 text-center space-y-1">
              <p className="text-xs font-medium text-foreground">
                No matches for &ldquo;{debouncedQuery}&rdquo;
              </p>
              <p className="text-xs text-muted-foreground">
                Try broader keywords or switch the filter back to All.
              </p>
            </div>
          ) : (
            <>
              {orderedEntries.map((group) => (
                <CommandGroup
                  key={group.kind}
                  heading={GROUP_LABELS[group.kind]}
                >
                  {group.items.map(({ hit, value }) => {
                    const course = courseById.get(hit.courseId);
                    const kindLabel = kindLabelForHit(hit);
                    const rightMeta = course
                      ? `${formatCourseDisplay(course).shortCode} · ${kindLabel}`
                      : hit.courseLabel
                        ? `${hit.courseLabel} · ${kindLabel}`
                        : kindLabel;
                    return (
                      <CommandItem
                        key={value}
                        value={value}
                        onSelect={() => handleSelectHit(hit)}
                      >
                        <span className="mt-0.5 shrink-0">
                          {kindIcon(hit.entityKind)}
                        </span>
                        <div className="min-w-0 flex-1 space-y-0.5">
                          <div className="flex items-baseline justify-between gap-3 min-w-0">
                            <span className="text-[13.5px] font-medium text-foreground truncate min-w-0">
                              {hit.title}
                            </span>
                            <span
                              title={
                                course
                                  ? `${formatCourseTerm(course, termDisplayStyle, dateLookup(course))} · ${formatCourseDisplay(course).shortCode} · ${kindLabel}`
                                  : rightMeta
                              }
                              className="shrink-0 max-w-[44%] truncate text-xs text-muted-foreground tabular-nums"
                            >
                              {rightMeta}
                            </span>
                          </div>
                          <SafeHighlightSnippet snippet={hit.snippet} />
                        </div>
                      </CommandItem>
                    );
                  })}
                </CommandGroup>
              ))}
              {visibleQuickActions.length > 0 && (
                <CommandGroup heading="Quick Actions">
                  {visibleQuickActions.map((action) => (
                    <CommandItem
                      key={action.value}
                      value={action.value}
                      onSelect={action.onSelect}
                    >
                      <span className="mt-0.5 shrink-0">{action.icon}</span>
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <span className="block text-[13px] font-medium text-foreground truncate">
                          {action.title}
                        </span>
                        <span className="block text-xs text-muted-foreground truncate">
                          {action.subtitle}
                        </span>
                      </div>
                    </CommandItem>
                  ))}
                </CommandGroup>
              )}
            </>
          )}
        </CommandList>

        {/* Subtle Footer Shortcut Legend */}
        <div className="px-3.5 py-2 border-t border-border bg-[var(--surface-sunken)] flex items-center justify-between text-xs text-muted-foreground">
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border bg-background px-1 py-0.5 text-xs">
                ↑↓
              </kbd>
              Navigate
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border bg-background px-1 py-0.5 text-xs">
                ↵
              </kbd>
              Open
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border bg-background px-1 py-0.5 text-xs">
                Esc
              </kbd>
              Close
            </span>
          </div>
          <span>Offline vault index</span>
        </div>
      </div>
    </CommandDialog>
  );
}
