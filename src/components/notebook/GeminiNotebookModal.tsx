import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookMarked,
  Check,
  ChevronDown,
  ExternalLink,
  FileCode2,
  FileText,
  FolderDown,
  Globe,
  Layers,
  Loader2,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  ShieldCheck,
  Youtube,
} from "lucide-react";
import { toast } from "sonner";
import {
  ipc,
  isTauriRuntime,
  normalizeIpcError,
  openExternalUrl,
  pickDirectory,
} from "../../lib/ipc";
import { formatBytes } from "../../lib/aurora";
import { formatCourseDisplay } from "../../lib/course-display";
import {
  GEMINI_TIER_SOURCE_CAPS,
  type GeminiPlanTier,
  type ModuleWithItems,
  type NotebookAppendPlan,
  type NotebookAppendStartRequest,
  type NotebookClassQaMode,
  type NotebookContentRecipe,
  type NotebookExportPlan,
  type NotebookOverflowStrategy,
  type NotebookScopeKind,
  type NotebookScopeSelection,
  type PlannedSourceItem,
  type PlannedSourceKind,
  type SkippedCourseItem,
} from "../../lib/types";
import { cn } from "@/lib/utils";
import { useNotebookStore } from "../../stores/notebook-store";
import { useUiStore } from "../../stores/ui-store";
import {
  Button,
  Checkbox,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  FilterPills,
  Input,
  Label,
  NativeSelect,
  Progress,
  Skeleton,
  type FilterPillOption,
} from "../ui";

const DEFAULT_RECIPE: NotebookContentRecipe = {
  includeCourseMaterials: true,
  includeAssignments: true,
  classQaMode: "high_signal",
  includeMyWork: false,
  includeCode: false,
};

const SCOPE_OPTIONS: ReadonlyArray<FilterPillOption<NotebookScopeKind>> = [
  { id: "full_course", label: "Full course" },
  { id: "modules", label: "By module" },
  { id: "custom", label: "Custom" },
];

const QA_ACTIVE_OPTIONS: ReadonlyArray<
  FilterPillOption<Exclude<NotebookClassQaMode, "off">>
> = [
  { id: "high_signal", label: "High signal" },
  { id: "all", label: "All" },
];

const TIER_SELECT_OPTIONS: ReadonlyArray<{
  value: GeminiPlanTier;
  label: string;
}> = [
  { value: "free", label: `Free ${GEMINI_TIER_SOURCE_CAPS.free}` },
  { value: "plus", label: `Plus ${GEMINI_TIER_SOURCE_CAPS.plus}` },
  { value: "pro", label: `Pro ${GEMINI_TIER_SOURCE_CAPS.pro}` },
  { value: "ultra", label: `Ultra ${GEMINI_TIER_SOURCE_CAPS.ultra}` },
];

const TRANSITION_SURFACE =
  "transition-[background-color,border-color,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]";

const PLAN_SLOW_THRESHOLD_MS = 6000;
const PLAN_DEBOUNCE_MS = 110;

function formatWordEstimate(words: number): string {
  if (words <= 0) return "0 words";
  if (words >= 1000) {
    const k = words / 1000;
    return `${k >= 100 ? Math.round(k) : k.toFixed(1)}k words`;
  }
  return `${words} words`;
}

function formatDurationEstimate(seconds: number): string {
  if (seconds <= 0) return "Instant";
  if (seconds < 60) return `~${seconds}s`;
  const mins = Math.floor(seconds / 60);
  const rem = seconds % 60;
  return rem > 0 ? `~${mins}m ${rem}s` : `~${mins}m`;
}

function formatSourceKindLabel(
  kind: PlannedSourceKind,
  mimeType: string,
): string {
  switch (kind) {
    case "standalone_file":
      if (mimeType.includes("pdf")) return "PDF";
      if (mimeType.includes("presentation") || mimeType.includes("powerpoint"))
        return "Slides";
      if (mimeType.includes("word")) return "Doc";
      return "File";
    case "converted_markdown":
      return "Markdown";
    case "module_digest":
      return "Module digest";
    case "course_digest":
      return "Digest";
    case "merged_pdf":
      return "Merged PDF";
    case "youtube_url":
      return "YouTube";
    case "web_url":
      return "Web link";
  }
}

function formatSkippedReasonLabel(reason: SkippedCourseItem["reason"]): string {
  switch (reason) {
    case "archive_zip":
      return "Archive";
    case "local_video":
      return "Local video";
    case "too_large":
      return "Over 200 MB";
    case "encrypted_pdf":
      return "Encrypted PDF";
    case "unsupported_binary":
      return "Unsupported";
    case "tiny_image":
      return "Small image";
    case "empty_content":
      return "Empty";
    case "not_downloaded":
      return "Not synced";
  }
}

function SourceKindIcon({ kind }: { kind: PlannedSourceKind }) {
  switch (kind) {
    case "youtube_url":
      return (
        <Youtube className="size-3.5 text-[var(--status-error)] shrink-0" />
      );
    case "web_url":
      return <Globe className="size-3.5 text-[var(--status-info)] shrink-0" />;
    case "merged_pdf":
      return (
        <Layers className="size-3.5 text-[var(--status-warning)] shrink-0" />
      );
    case "converted_markdown":
      return <FileCode2 className="size-3.5 text-muted-foreground shrink-0" />;
    default:
      return <FileText className="size-3.5 text-muted-foreground shrink-0" />;
  }
}

function isItemKeyExported(key: string, exportedSet: Set<string>): boolean {
  if (exportedSet.has(key)) return true;
  if (key.startsWith("file:file:")) {
    return exportedSet.has(key.slice(5));
  }
  return false;
}

function countExportedModuleItems(
  mod: ModuleWithItems,
  exportedSet: Set<string>,
): number {
  let count = 0;
  for (const item of mod.items) {
    if (item.itemType === "Page" && item.pageId) {
      if (isItemKeyExported(`page:${item.pageId}`, exportedSet)) count++;
    } else if (item.itemType === "File" && item.contentId != null) {
      if (
        exportedSet.has(`file:${item.contentId}`) ||
        exportedSet.has(`file:file:${item.contentId}`)
      ) {
        count++;
      }
    } else if (item.itemType === "Assignment" && item.contentId != null) {
      if (exportedSet.has(`assignment:${item.contentId}`)) count++;
    } else if (item.itemType === "Discussion" && item.contentId != null) {
      if (exportedSet.has(`post:${item.contentId}`)) count++;
    } else if (item.itemType === "ExternalUrl" && item.linkedResourceId) {
      if (exportedSet.has(`linked_resource:${item.linkedResourceId}`)) count++;
    }
  }
  return count;
}

function formatAppendScopeSummary(
  scope: NotebookScopeSelection,
  modules: ModuleWithItems[],
): string {
  if (scope.kind === "full_course") return "Full course";
  if (scope.kind === "modules") {
    const ids = scope.moduleIds ?? [];
    if (ids.length === 1) {
      const matched = modules.find((m) => m.id === ids[0]);
      return matched ? matched.name : "1 module";
    }
    if (ids.length > 1) return `${ids.length} modules`;
    return "By module";
  }
  const count = scope.includedItemKeys?.length ?? 0;
  if (count === 1) return "1 custom item";
  if (count > 1) return `${count} custom items`;
  return "Custom selection";
}

function formatAppendRecipeSummary(recipe: NotebookContentRecipe): string {
  const parts: string[] = [];
  if (recipe.includeCourseMaterials) parts.push("Course materials");
  if (recipe.includeAssignments) parts.push("Assignments");
  if (recipe.classQaMode === "all") parts.push("All class Q&A");
  else if (recipe.classQaMode === "high_signal") parts.push("Class Q&A");
  if (recipe.includeMyWork) parts.push("My work");
  if (recipe.includeCode) parts.push("Code");
  return parts.length > 0 ? parts.join(", ") : "No buckets";
}

interface ContentToggleTileProps {
  label: string;
  hint: string;
  checked: boolean;
  locked?: boolean;
  onToggle: () => void;
  title?: string;
}

function ContentToggleTile({
  label,
  hint,
  checked,
  locked = false,
  onToggle,
  title,
}: ContentToggleTileProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={locked}
      title={title}
      onClick={() => {
        if (!locked) onToggle();
      }}
      className={cn(
        "group flex items-center gap-2.5 rounded-lg border px-3 py-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
        TRANSITION_SURFACE,
        locked
          ? "border-border/70 bg-[var(--surface-sunken)]/55 text-foreground cursor-default opacity-85"
          : checked
            ? "border-primary/25 bg-accent/55 text-foreground cursor-pointer"
            : "border-transparent bg-[var(--surface-sunken)]/60 text-foreground hover:border-border hover:bg-[var(--surface-sunken)] cursor-pointer",
      )}
    >
      <span
        aria-hidden="true"
        className={cn(
          "size-4 rounded-full inline-flex items-center justify-center shrink-0 border",
          TRANSITION_SURFACE,
          locked
            ? "border-primary/55 bg-primary/70 text-primary-foreground"
            : checked
              ? "border-primary bg-primary text-primary-foreground"
              : "border-[var(--border-strong)] bg-card/80 text-transparent group-hover:border-muted-foreground/60",
        )}
      >
        <Check className="size-2.5 stroke-[2.75]" />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-[13.5px] font-medium leading-snug text-foreground truncate">
          {label}
        </span>
        <span className="block text-[13px] leading-snug text-muted-foreground truncate tabular-nums">
          {hint}
        </span>
      </span>
    </button>
  );
}

interface AuthInlineError {
  code: string | null;
  message: string;
  showOpenWebAction?: boolean;
}

function mapAuthError(err: unknown): AuthInlineError {
  const normalized = normalizeIpcError(err);
  const code = normalized.code ?? null;
  const msg = normalized.message || "Could not connect your Google account.";
  const upper = `${code ?? ""} ${msg}`.toUpperCase();

  if (
    upper.includes("WORKSPACE_ACCOUNT_NOT_SUPPORTED") ||
    upper.includes("403")
  ) {
    return {
      code: "WORKSPACE_ACCOUNT_NOT_SUPPORTED",
      message:
        "Google's Gemini Notebook API currently supports personal @gmail.com accounts only. Sign in with a personal Gmail account, or use Save Pack to Folder to drag files in manually.",
    };
  }
  if (
    upper.includes("NOTEBOOK_ACCOUNT_UNINITIALIZED") ||
    upper.includes("404")
  ) {
    return {
      code: "NOTEBOOK_ACCOUNT_UNINITIALIZED",
      message:
        "Open notebook.google.com once with your personal Gmail account to initialize your account, then try again.",
      showOpenWebAction: true,
    };
  }
  return { code, message: msg };
}

interface CustomPickerItem {
  key: string;
  title: string;
  group: string;
  meta?: string;
}

export function GeminiNotebookModal() {
  const modalState = useNotebookStore((s) => s.modalState);
  const closeModal = useNotebookStore((s) => s.closeModal);
  const openCreateModal = useNotebookStore((s) => s.openCreateModal);
  const openSettings = useUiStore((s) => s.openSettings);
  const queryClient = useQueryClient();

  const { open, courseId, initialMode, appendNotebookId, expandScope } =
    modalState;

  const { data: overview } = useQuery({
    queryKey: ["course-overview", courseId],
    queryFn: () => ipc.libraryGetCourseOverview(courseId!),
    enabled: open && courseId !== null,
  });

  const { data: modules = [], isPending: modulesPending } = useQuery({
    queryKey: ["course-modules", courseId],
    queryFn: () => ipc.libraryGetCourseModules(courseId!),
    enabled: open && courseId !== null,
  });

  const { data: authStatus, isPending: authPending } = useQuery({
    queryKey: ["gemini-auth-status"],
    queryFn: () => ipc.notebookGetAuthStatus(),
    enabled: open,
  });

  // Create-mode state
  const [title, setTitle] = useState("");
  const [titleEditedManually, setTitleEditedManually] = useState(false);
  const [scopeKind, setScopeKind] = useState<NotebookScopeKind>("full_course");
  const [selectedModuleIds, setSelectedModuleIds] = useState<number[]>([]);
  const [customSearch, setCustomSearch] = useState("");
  const [includedItemKeys, setIncludedItemKeys] = useState<string[]>([]);
  const [excludedItemKeys, setExcludedItemKeys] = useState<string[]>([]);
  const [recipe, setRecipe] = useState<NotebookContentRecipe>(DEFAULT_RECIPE);
  const [lastActiveQaMode, setLastActiveQaMode] =
    useState<Exclude<NotebookClassQaMode, "off">>("high_signal");
  const [planTierOverride, setPlanTierOverride] =
    useState<GeminiPlanTier | null>(null);
  const [overflowStrategy, setOverflowStrategy] =
    useState<NotebookOverflowStrategy>("auto");
  const [previewOpen, setPreviewOpen] = useState(false);

  const [plan, setPlan] = useState<NotebookExportPlan | null>(null);
  const [lastMergedSourceCount, setLastMergedSourceCount] = useState<
    number | null
  >(null);
  const [planning, setPlanning] = useState(false);
  const [planSlow, setPlanSlow] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);
  const [planRetryNonce, setPlanRetryNonce] = useState(0);
  const planReqIdRef = useRef(0);
  const hasPlanRef = useRef(false);
  const modulesInitializedRef = useRef(false);

  // Append-mode state
  const [appendPlan, setAppendPlan] = useState<NotebookAppendPlan | null>(null);
  const [appendLoading, setAppendLoading] = useState(false);
  const [appendRefreshing, setAppendRefreshing] = useState(false);
  const [appendError, setAppendError] = useState<string | null>(null);
  const [appendRetryNonce, setAppendRetryNonce] = useState(0);
  const [selectedModifiedKeys, setSelectedModifiedKeys] = useState<string[]>(
    [],
  );
  const [appendExpandOpen, setAppendExpandOpen] = useState(false);
  const [appendInspectOpen, setAppendInspectOpen] = useState(true);
  const [appendScopeKind, setAppendScopeKind] =
    useState<NotebookScopeKind>("full_course");
  const [appendSelectedModuleIds, setAppendSelectedModuleIds] = useState<
    number[]
  >([]);
  const [appendCustomSearch, setAppendCustomSearch] = useState("");
  const [appendIncludedItemKeys, setAppendIncludedItemKeys] = useState<
    string[]
  >([]);
  const [appendRecipe, setAppendRecipe] =
    useState<NotebookContentRecipe>(DEFAULT_RECIPE);
  const [appendLastActiveQaMode, setAppendLastActiveQaMode] =
    useState<Exclude<NotebookClassQaMode, "off">>("high_signal");
  const [appendOverridesActive, setAppendOverridesActive] = useState(false);
  const appendPlanReqIdRef = useRef(0);
  const appendInitializedRef = useRef(false);
  const hasAppendPlanRef = useRef(false);

  // Shared action state
  const [connectingGoogle, setConnectingGoogle] = useState(false);
  const [authError, setAuthError] = useState<AuthInlineError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  // Fetch custom-picker inventory only when in custom scope
  const customEnabled =
    open &&
    courseId !== null &&
    ((initialMode === "create" && scopeKind === "custom") ||
      (initialMode === "append" && appendScopeKind === "custom"));

  const { data: libraryItems = [] } = useQuery({
    queryKey: ["course-library", courseId],
    queryFn: () => ipc.libraryGetCourseLibrary(courseId!),
    enabled: customEnabled,
  });

  const { data: assignments = [] } = useQuery({
    queryKey: ["course-assignments", courseId],
    queryFn: () => ipc.libraryGetCourseAssignments(courseId!),
    enabled: customEnabled,
  });

  const { data: posts = [] } = useQuery({
    queryKey: ["course-posts", courseId],
    queryFn: () => ipc.libraryGetCoursePosts(courseId!),
    enabled: customEnabled,
  });

  const activePlanTier: GeminiPlanTier =
    planTierOverride ?? authStatus?.planTier ?? "free";

  const courseDisplay = useMemo(
    () => (overview ? formatCourseDisplay(overview.course) : null),
    [overview],
  );

  // Reset modal state cleanly whenever opened or switched between modes/courses
  useEffect(() => {
    if (!open) return;
    setTitleEditedManually(false);
    setScopeKind("full_course");
    setSelectedModuleIds([]);
    modulesInitializedRef.current = false;
    setCustomSearch("");
    setIncludedItemKeys([]);
    setExcludedItemKeys([]);
    setRecipe(DEFAULT_RECIPE);
    setLastActiveQaMode("high_signal");
    setPlanTierOverride(null);
    setOverflowStrategy("auto");
    setPreviewOpen(false);
    setPlan(null);
    hasPlanRef.current = false;
    setLastMergedSourceCount(null);
    setPlanSlow(false);
    setPlanError(null);
    setPlanRetryNonce(0);
    setAppendPlan(null);
    setAppendLoading(false);
    setAppendRefreshing(false);
    setAppendError(null);
    setAppendRetryNonce(0);
    setSelectedModifiedKeys([]);
    setAppendExpandOpen(Boolean(expandScope));
    setAppendInspectOpen(!expandScope);
    setAppendScopeKind("full_course");
    setAppendSelectedModuleIds([]);
    setAppendCustomSearch("");
    setAppendIncludedItemKeys([]);
    setAppendRecipe(DEFAULT_RECIPE);
    setAppendLastActiveQaMode("high_signal");
    setAppendOverridesActive(false);
    appendInitializedRef.current = false;
    hasAppendPlanRef.current = false;
    setAuthError(null);
    setSubmitting(false);
  }, [open, courseId, initialMode, appendNotebookId, expandScope]);

  // Pre-select all modules ONCE when entering "By module" (never overrides explicit Clear/None)
  useEffect(() => {
    if (
      open &&
      initialMode === "create" &&
      scopeKind === "modules" &&
      modules.length > 0 &&
      !modulesInitializedRef.current
    ) {
      modulesInitializedRef.current = true;
      setSelectedModuleIds(modules.map((m) => m.id));
    }
  }, [open, initialMode, scopeKind, modules]);

  // Compute smart default title whenever scope/modules change (unless manually edited)
  const autoTitle = useMemo(() => {
    if (!courseDisplay) return "";
    if (scopeKind === "modules") {
      const picked = modules.filter((m) => selectedModuleIds.includes(m.id));
      if (picked.length === 1) {
        return `${courseDisplay.shortCode} · ${picked[0].name}`;
      }
      if (picked.length > 1 && picked.length < modules.length) {
        return `${courseDisplay.shortCode} · ${picked.length} Modules`;
      }
      if (picked.length > 1) {
        return `${courseDisplay.shortCode} · Modules 1-${picked.length}`;
      }
    }
    if (scopeKind === "custom") {
      return `${courseDisplay.shortCode} · Study Selection`;
    }
    return `${courseDisplay.shortCode} · ${courseDisplay.cleanTitle}`;
  }, [courseDisplay, scopeKind, modules, selectedModuleIds]);

  const titleEditedManuallyRef = useRef(titleEditedManually);
  titleEditedManuallyRef.current = titleEditedManually;
  const autoTitleRef = useRef(autoTitle);
  autoTitleRef.current = autoTitle;

  useEffect(() => {
    if (!open || initialMode !== "create") return;
    if (!titleEditedManually && autoTitle) {
      setTitle(autoTitle);
    }
  }, [open, initialMode, titleEditedManually, autoTitle]);

  // Build custom item picker catalog
  const customCatalog = useMemo<CustomPickerItem[]>(() => {
    if (!courseId) return [];
    const items: CustomPickerItem[] = [];
    if (overview?.syllabusMarkdown) {
      items.push({
        key: `syllabus:${courseId}`,
        title: "Course Overview & Syllabus",
        group: "Course materials",
      });
    }
    for (const mod of modules) {
      for (const mItem of mod.items) {
        if (mItem.itemType === "Page" && mItem.pageId) {
          const key = `page:${mItem.pageId}`;
          if (!items.some((x) => x.key === key)) {
            items.push({
              key,
              title: mItem.title,
              group: "Pages & notes",
              meta: mod.name,
            });
          }
        }
      }
    }
    for (const file of libraryItems) {
      items.push({
        key: `file:${file.id}`,
        title: file.filename ?? file.title,
        group: "Files & readings",
        meta: file.sizeBytes ? formatBytes(file.sizeBytes) : undefined,
      });
    }
    for (const a of assignments) {
      items.push({
        key: `assignment:${a.id}`,
        title: a.name,
        group: "Assignments & rubrics",
        meta: a.pointsPossible != null ? `${a.pointsPossible} pts` : undefined,
      });
    }
    for (const p of posts) {
      items.push({
        key: `post:${p.id}`,
        title: p.title,
        group: "Class Q&A & announcements",
        meta: p.postType === "announcement" ? "Announcement" : "Discussion",
      });
    }
    return items;
  }, [
    courseId,
    overview?.syllabusMarkdown,
    modules,
    libraryItems,
    assignments,
    posts,
  ]);

  const filteredCustomCatalog = useMemo(() => {
    const q = customSearch.trim().toLowerCase();
    if (!q) return customCatalog;
    return customCatalog.filter(
      (item) =>
        item.title.toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q) ||
        (item.meta?.toLowerCase().includes(q) ?? false),
    );
  }, [customCatalog, customSearch]);

  const filteredAppendCustomCatalog = useMemo(() => {
    const q = appendCustomSearch.trim().toLowerCase();
    if (!q) return customCatalog;
    return customCatalog.filter(
      (item) =>
        item.title.toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q) ||
        (item.meta?.toLowerCase().includes(q) ?? false),
    );
  }, [customCatalog, appendCustomSearch]);

  const appendExportedSet = useMemo(
    () => new Set(appendPlan?.exportedItemKeys ?? []),
    [appendPlan?.exportedItemKeys],
  );

  const appendOverridePayload = useMemo<{
    scopeOverride: NotebookScopeSelection;
    recipeOverride: NotebookContentRecipe;
  } | null>(() => {
    if (!appendOverridesActive) return null;
    const scopeOverride: NotebookScopeSelection =
      appendScopeKind === "modules"
        ? {
            kind: "modules",
            moduleIds: appendSelectedModuleIds,
          }
        : appendScopeKind === "custom"
          ? {
              kind: "custom",
              includedItemKeys: appendIncludedItemKeys,
            }
          : {
              kind: "full_course",
            };
    return {
      scopeOverride,
      recipeOverride: appendRecipe,
    };
  }, [
    appendOverridesActive,
    appendScopeKind,
    appendSelectedModuleIds,
    appendIncludedItemKeys,
    appendRecipe,
  ]);

  const appendOverridePayloadRef = useRef(appendOverridePayload);
  appendOverridePayloadRef.current = appendOverridePayload;

  const appendOverrideKey = useMemo(
    () =>
      appendOverridePayload ? JSON.stringify(appendOverridePayload) : null,
    [appendOverridePayload],
  );

  // Live Create-mode planning (debounced on updates, waits for authStatus tier, immune to title edits)
  useEffect(() => {
    if (!open || courseId === null || initialMode !== "create") return;
    if (authPending) return;
    if (
      scopeKind === "modules" &&
      (modulesPending || (!modulesInitializedRef.current && modules.length > 0))
    ) {
      return;
    }

    const reqId = ++planReqIdRef.current;
    let cancelled = false;
    let slowTimer: number | undefined;
    const debounceMs = hasPlanRef.current ? PLAN_DEBOUNCE_MS : 0;

    setPlanning(true);
    setPlanSlow(false);
    setPlanError(null);

    const runPlan = () => {
      if (cancelled || reqId !== planReqIdRef.current) return;

      slowTimer = window.setTimeout(() => {
        if (!cancelled && reqId === planReqIdRef.current) {
          setPlanSlow(true);
        }
      }, PLAN_SLOW_THRESHOLD_MS);

      const scopePayload =
        scopeKind === "modules"
          ? {
              kind: "modules" as const,
              moduleIds: selectedModuleIds,
              excludedItemKeys,
            }
          : scopeKind === "custom"
            ? {
                kind: "custom" as const,
                includedItemKeys,
                excludedItemKeys,
              }
            : {
                kind: "full_course" as const,
                excludedItemKeys,
              };

      ipc
        .notebookPlanExport({
          courseId,
          scope: scopePayload,
          recipe,
          planTier: activePlanTier,
          overflowStrategy,
        })
        .then((nextPlan) => {
          if (cancelled || reqId !== planReqIdRef.current) return;
          hasPlanRef.current = true;
          setPlan(nextPlan);
          setPlanError(null);
          if (
            nextPlan.overflowChoiceRequired &&
            nextPlan.activeOverflowStrategy !== "split_two_notebooks"
          ) {
            setLastMergedSourceCount(nextPlan.plannedSourceCount);
          }
          if (
            !titleEditedManuallyRef.current &&
            !autoTitleRef.current &&
            nextPlan.suggestedTitle
          ) {
            setTitle(nextPlan.suggestedTitle);
          }
        })
        .catch((err) => {
          if (cancelled || reqId !== planReqIdRef.current) return;
          setPlanError(normalizeIpcError(err).message);
        })
        .finally(() => {
          if (slowTimer !== undefined) {
            window.clearTimeout(slowTimer);
          }
          if (!cancelled && reqId === planReqIdRef.current) {
            setPlanning(false);
            setPlanSlow(false);
          }
        });
    };

    const debounceTimer =
      debounceMs > 0 ? window.setTimeout(runPlan, debounceMs) : undefined;
    if (debounceMs === 0) {
      runPlan();
    }

    return () => {
      cancelled = true;
      if (debounceTimer !== undefined) {
        window.clearTimeout(debounceTimer);
      }
      if (slowTimer !== undefined) {
        window.clearTimeout(slowTimer);
      }
    };
  }, [
    open,
    courseId,
    initialMode,
    authPending,
    modulesPending,
    modules.length,
    scopeKind,
    selectedModuleIds,
    includedItemKeys,
    excludedItemKeys,
    recipe,
    activePlanTier,
    overflowStrategy,
    planRetryNonce,
  ]);

  // Append-mode planning (initial load immediate, scope/recipe expansion debounced 110ms)
  useEffect(() => {
    if (!open || initialMode !== "append" || !appendNotebookId) {
      return;
    }

    const reqId = ++appendPlanReqIdRef.current;
    let cancelled = false;
    const isInitial = !hasAppendPlanRef.current;
    const debounceMs =
      appendOverrideKey !== null && !isInitial ? PLAN_DEBOUNCE_MS : 0;

    if (isInitial) {
      setAppendLoading(true);
    } else {
      setAppendRefreshing(true);
    }
    setAppendError(null);

    const runAppendPlan = () => {
      if (cancelled || reqId !== appendPlanReqIdRef.current) return;

      const overrides = appendOverridePayloadRef.current;
      ipc
        .notebookPlanAppend(
          appendNotebookId,
          overrides?.scopeOverride,
          overrides?.recipeOverride,
        )
        .then((res) => {
          if (cancelled || reqId !== appendPlanReqIdRef.current) return;
          hasAppendPlanRef.current = true;
          setAppendPlan(res);
          setAppendError(null);

          if (!appendInitializedRef.current) {
            appendInitializedRef.current = true;
            setAppendScopeKind(res.currentScope.kind);
            setAppendSelectedModuleIds(res.currentScope.moduleIds ?? []);
            setAppendIncludedItemKeys(res.currentScope.includedItemKeys ?? []);
            setAppendRecipe({ ...res.currentRecipe });
            if (res.currentRecipe.classQaMode !== "off") {
              setAppendLastActiveQaMode(res.currentRecipe.classQaMode);
            }
            setSelectedModifiedKeys([]);
          } else {
            const validModKeys = new Set(
              res.modifiedItems.map((m) => m.itemKey),
            );
            setSelectedModifiedKeys((prev) =>
              prev.filter((k) => validModKeys.has(k)),
            );
          }
        })
        .catch((err) => {
          if (cancelled || reqId !== appendPlanReqIdRef.current) return;
          setAppendError(normalizeIpcError(err).message);
        })
        .finally(() => {
          if (!cancelled && reqId === appendPlanReqIdRef.current) {
            setAppendLoading(false);
            setAppendRefreshing(false);
          }
        });
    };

    const debounceTimer =
      debounceMs > 0 ? window.setTimeout(runAppendPlan, debounceMs) : undefined;
    if (debounceMs === 0) {
      runAppendPlan();
    }

    return () => {
      cancelled = true;
      if (debounceTimer !== undefined) {
        window.clearTimeout(debounceTimer);
      }
    };
  }, [
    open,
    initialMode,
    appendNotebookId,
    appendOverrideKey,
    appendRetryNonce,
  ]);

  async function handleInlineConnectGoogle() {
    setConnectingGoogle(true);
    setAuthError(null);
    try {
      const next = await ipc.notebookConnectGoogle();
      queryClient.setQueryData(["gemini-auth-status"], next);
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
      toast.success(
        next.account?.email
          ? `Connected ${next.account.email}. Ready to create your notebook.`
          : "Connected Google account.",
      );
    } catch (err) {
      setAuthError(mapAuthError(err));
    } finally {
      setConnectingGoogle(false);
    }
  }

  async function handleInlineTierChange(nextTier: GeminiPlanTier) {
    setPlanTierOverride(nextTier);
    try {
      const updated = await ipc.notebookSetPlanTier(nextTier);
      queryClient.setQueryData(["gemini-auth-status"], updated);
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
    } catch {
      // Keep local override even if persistence fails transiently
    }
  }

  function handleScopeChange(nextScope: NotebookScopeKind) {
    setScopeKind(nextScope);
    setExcludedItemKeys([]);
    if (
      nextScope === "modules" &&
      !modulesInitializedRef.current &&
      modules.length > 0
    ) {
      modulesInitializedRef.current = true;
      setSelectedModuleIds(modules.map((m) => m.id));
    }
  }

  function toggleModuleSelection(moduleId: number) {
    setSelectedModuleIds((prev) =>
      prev.includes(moduleId)
        ? prev.filter((id) => id !== moduleId)
        : [...prev, moduleId],
    );
  }

  function toggleCustomItem(itemKey: string) {
    setIncludedItemKeys((prev) =>
      prev.includes(itemKey)
        ? prev.filter((k) => k !== itemKey)
        : [...prev, itemKey],
    );
  }

  function toggleExcludeSource(source: PlannedSourceItem) {
    const keys = source.constituentItemKeys;
    if (keys.length === 0) return;
    setExcludedItemKeys((prev) => {
      const next = new Set(prev);
      for (const k of keys) next.add(k);
      return Array.from(next);
    });
  }

  function handleToggleClassQa() {
    setRecipe((prev) => {
      if (prev.classQaMode === "off") {
        return { ...prev, classQaMode: lastActiveQaMode };
      }
      setLastActiveQaMode(prev.classQaMode);
      return { ...prev, classQaMode: "off" };
    });
  }

  function handleQaSubModeChange(mode: Exclude<NotebookClassQaMode, "off">) {
    setLastActiveQaMode(mode);
    setRecipe((prev) => ({ ...prev, classQaMode: mode }));
  }

  async function handleStartCreateExport(
    deliveryMode: "gemini_api" | "local_pack",
  ) {
    if (courseId === null || !plan || plan.plannedSourceCount === 0) return;

    let localTargetDir: string | null = null;
    if (deliveryMode === "local_pack" && isTauriRuntime()) {
      const picked = await pickDirectory();
      if (picked === null) return;
      localTargetDir = picked;
    }

    setSubmitting(true);
    setAuthError(null);
    try {
      const scopePayload =
        scopeKind === "modules"
          ? {
              kind: "modules" as const,
              moduleIds: selectedModuleIds,
              excludedItemKeys,
            }
          : scopeKind === "custom"
            ? {
                kind: "custom" as const,
                includedItemKeys,
                excludedItemKeys,
              }
            : {
                kind: "full_course" as const,
                excludedItemKeys,
              };

      await ipc.notebookStartExport({
        courseId,
        title: title.trim() || plan.suggestedTitle,
        deliveryMode,
        scope: scopePayload,
        recipe,
        planTier: activePlanTier,
        overflowStrategy: plan.overflowChoiceRequired
          ? plan.activeOverflowStrategy
          : overflowStrategy,
        localTargetDir,
      });

      closeModal();
      void queryClient.invalidateQueries({
        queryKey: ["course-notebooks", courseId],
      });
    } catch (err) {
      const mapped = mapAuthError(err);
      setAuthError(mapped);
      toast.error(mapped.message);
    } finally {
      setSubmitting(false);
    }
  }

  function handleAppendScopeChange(nextScope: NotebookScopeKind) {
    setAppendOverridesActive(true);
    setAppendScopeKind(nextScope);
    if (
      nextScope === "modules" &&
      appendPlan?.currentScope.kind === "modules" &&
      appendSelectedModuleIds.length === 0
    ) {
      setAppendSelectedModuleIds(appendPlan.currentScope.moduleIds ?? []);
    }
  }

  function toggleAppendModuleSelection(moduleId: number) {
    if (
      appendPlan?.currentScope.kind === "modules" &&
      (appendPlan.currentScope.moduleIds ?? []).includes(moduleId)
    ) {
      return;
    }
    setAppendOverridesActive(true);
    setAppendSelectedModuleIds((prev) =>
      prev.includes(moduleId)
        ? prev.filter((id) => id !== moduleId)
        : [...prev, moduleId],
    );
  }

  function toggleAppendCustomItem(itemKey: string) {
    if (isItemKeyExported(itemKey, appendExportedSet)) {
      return;
    }
    setAppendOverridesActive(true);
    setAppendIncludedItemKeys((prev) =>
      prev.includes(itemKey)
        ? prev.filter((k) => k !== itemKey)
        : [...prev, itemKey],
    );
  }

  function toggleAppendRecipeBucket(
    field:
      | "includeCourseMaterials"
      | "includeAssignments"
      | "includeMyWork"
      | "includeCode",
  ) {
    if (appendPlan?.currentRecipe[field]) return;
    setAppendOverridesActive(true);
    setAppendRecipe((prev) => ({
      ...prev,
      [field]: !prev[field],
    }));
  }

  function handleAppendToggleClassQa() {
    if (appendPlan && appendPlan.currentRecipe.classQaMode !== "off") {
      return;
    }
    setAppendOverridesActive(true);
    setAppendRecipe((prev) => {
      if (prev.classQaMode === "off") {
        return { ...prev, classQaMode: appendLastActiveQaMode };
      }
      setAppendLastActiveQaMode(prev.classQaMode);
      return { ...prev, classQaMode: "off" };
    });
  }

  function handleAppendQaSubModeChange(
    mode: Exclude<NotebookClassQaMode, "off">,
  ) {
    if (appendPlan?.currentRecipe.classQaMode === "all") return;
    setAppendOverridesActive(true);
    setAppendLastActiveQaMode(mode);
    setAppendRecipe((prev) => ({ ...prev, classQaMode: mode }));
  }

  async function handleStartAppend() {
    if (!appendNotebookId || !appendPlan) return;
    setSubmitting(true);
    setAuthError(null);
    try {
      const request: NotebookAppendStartRequest = {
        notebookRecordId: appendNotebookId,
        includeModifiedItemKeys: selectedModifiedKeys,
        ...(appendPlan.scopeChanged
          ? {
              scopeOverride: appendPlan.effectiveScope,
              recipeOverride: appendPlan.effectiveRecipe,
            }
          : {}),
      };
      await ipc.notebookStartAppend(request);
      closeModal();
      if (courseId !== null) {
        void queryClient.invalidateQueries({
          queryKey: ["course-notebooks", courseId],
        });
      }
      void queryClient.invalidateQueries({
        queryKey: ["course-notebooks"],
      });
    } catch (err) {
      const mapped = mapAuthError(err);
      setAuthError(mapped);
      toast.error(mapped.message);
    } finally {
      setSubmitting(false);
    }
  }

  if (!open || courseId === null) {
    return null;
  }

  const isAppendMode = initialMode === "append" && Boolean(appendNotebookId);

  // Derived Create-mode metrics
  const sourceCap = plan?.sourceCap ?? GEMINI_TIER_SOURCE_CAPS[activePlanTier];
  const plannedCount = plan?.plannedSourceCount ?? 0;
  const budgetRatio = sourceCap > 0 ? (plannedCount / sourceCap) * 100 : 0;
  const isNearCap = budgetRatio > 85 || plan?.escalationTier === 2;
  const isSplitSelected =
    Boolean(plan?.overflowChoiceRequired) &&
    (overflowStrategy === "split_two_notebooks" ||
      plan?.activeOverflowStrategy === "split_two_notebooks");

  const oauthConfigured = authStatus?.oauthConfigured ?? false;
  const googleConnected =
    Boolean(authStatus?.connected) &&
    authStatus?.account !== null &&
    !authStatus?.account?.sessionExpired;

  const canCreateApi =
    oauthConfigured &&
    googleConnected &&
    !planning &&
    !submitting &&
    !planError &&
    plannedCount > 0;
  const canSaveLocal =
    !planning && !submitting && !planError && plannedCount > 0;

  const extraWarningsCount =
    (plan?.skippedItems.length ?? 0) +
    (plan?.warnings.filter(
      (w) =>
        w.code === "scanned_pdf" ||
        w.code === "encrypted_pdf" ||
        w.code === "oversized_file",
    ).length ?? 0);

  const qaEnabled = recipe.classQaMode !== "off";

  // Concise 1-line hints for each study content tile
  const materialsHint = plan
    ? `${plan.bucketCounts.courseMaterialsFiles} ${plan.bucketCounts.courseMaterialsFiles === 1 ? "file" : "files"}, ${plan.bucketCounts.courseMaterialsPages} ${plan.bucketCounts.courseMaterialsPages === 1 ? "page" : "pages"}`
    : "Syllabus, slides, readings";

  const assignmentsHint = plan
    ? `${plan.bucketCounts.assignmentsCount} ${plan.bucketCounts.assignmentsCount === 1 ? "assignment" : "assignments"} & rubrics`
    : "Prompts, rubrics, guides";

  const myWorkHint = plan
    ? `${plan.bucketCounts.myWorkCount} ${plan.bucketCounts.myWorkCount === 1 ? "submission" : "submissions"} & feedback`
    : "Submissions & TA feedback";

  const codeHint = plan
    ? `${plan.bucketCounts.codeFilesCount} code ${plan.bucketCounts.codeFilesCount === 1 ? "file" : "files"}`
    : "Scripts, source files, notebooks";

  const qaHint = !qaEnabled
    ? "Excluded from this notebook"
    : recipe.classQaMode === "high_signal"
      ? plan
        ? `${plan.bucketCounts.classQaHighSignalCount} announcements & answered threads`
        : "Announcements & instructor-answered"
      : plan
        ? `All ${plan.bucketCounts.classQaTotalCount} announcements & threads`
        : "All announcements & threads";

  // Derived Append-mode metrics
  const appendTotalSelected =
    (appendPlan?.newSources.length ?? 0) + selectedModifiedKeys.length;
  const appendProjectedTotal =
    (appendPlan?.currentSourceCount ?? 0) + appendTotalSelected;
  const appendExceedsCap =
    Boolean(appendPlan?.wouldExceedCap) ||
    (appendPlan !== null && appendProjectedTotal > appendPlan.sourceCap);

  const appendLockedModuleIds = new Set(
    appendPlan?.currentScope.kind === "modules"
      ? (appendPlan.currentScope.moduleIds ?? [])
      : [],
  );
  const appendEffectiveModuleCount = modules.filter(
    (m) =>
      appendLockedModuleIds.has(m.id) || appendSelectedModuleIds.includes(m.id),
  ).length;
  const appendNewlySelectedCustomCount = appendIncludedItemKeys.filter(
    (k) => !isItemKeyExported(k, appendExportedSet),
  ).length;
  const appendQaEnabled = appendRecipe.classQaMode !== "off";
  const appendQaLockedOn =
    appendPlan !== null && appendPlan.currentRecipe.classQaMode !== "off";
  const appendQaLockedAll = appendPlan?.currentRecipe.classQaMode === "all";
  const appendQaHint = appendQaLockedAll
    ? "All announcements & threads in notebook"
    : appendQaLockedOn
      ? appendRecipe.classQaMode === "all"
        ? "Upgrading from high signal to all threads"
        : "High signal already in notebook"
      : !appendQaEnabled
        ? "Not yet included"
        : appendRecipe.classQaMode === "high_signal"
          ? "Adding announcements & answered threads"
          : "Adding all announcements & threads";

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) closeModal();
      }}
    >
      <DialogContent
        data-testid="gemini-notebook-modal"
        className="max-w-[580px] max-h-[88vh] flex flex-col gap-0 p-0 overflow-hidden"
      >
        {/* Header */}
        <DialogHeader className="px-6 pt-5 pb-3.5 border-b border-border/60 shrink-0">
          <DialogTitle className="flex items-center gap-2">
            <BookMarked className="size-4 text-primary shrink-0" />
            <span>
              {isAppendMode
                ? expandScope
                  ? "Add Sources to Notebook"
                  : "Update Study Notebook"
                : "Create Study Notebook"}
            </span>
          </DialogTitle>
          <DialogDescription className="truncate text-[13px]">
            {isAppendMode && appendPlan
              ? appendPlan.notebookTitle
              : courseDisplay
                ? `${courseDisplay.shortCode} · ${courseDisplay.cleanTitle}`
                : "Curate synced course files into a study notebook."}
          </DialogDescription>
        </DialogHeader>

        {/* Body */}
        {isAppendMode ? (
          <div className="flex-1 overflow-y-auto px-6 py-4 space-y-4 min-h-0">
            {appendLoading && !appendPlan ? (
              <div className="space-y-3">
                <Skeleton className="h-5 w-2/3" />
                <Skeleton className="h-14 w-full" />
                <Skeleton className="h-24 w-full" />
              </div>
            ) : appendError && !appendPlan ? (
              <div
                role="alert"
                className="rounded-xl border border-[var(--status-error-border)] bg-[var(--status-error-bg)] px-4 py-3 flex flex-wrap items-center justify-between gap-3"
              >
                <p className="text-[13px] text-[var(--status-error)] flex-1 min-w-0">
                  {appendError}
                </p>
                <Button
                  size="xs"
                  variant="outline"
                  data-testid="notebook-append-retry-btn"
                  onClick={() => setAppendRetryNonce((n) => n + 1)}
                >
                  <RefreshCw className="size-3" />
                  Retry
                </Button>
              </div>
            ) : appendPlan ? (
              <>
                {/* Quiet Current Scope Summary */}
                <div
                  data-testid="notebook-append-scope-summary"
                  className="flex flex-wrap sm:flex-nowrap items-center justify-between gap-x-3 gap-y-1 text-[13px] text-muted-foreground"
                >
                  <span
                    className="min-w-0 flex-1 truncate"
                    title={`${formatAppendScopeSummary(appendPlan.currentScope, modules)} · ${formatAppendRecipeSummary(appendPlan.currentRecipe)}`}
                  >
                    Current scope:{" "}
                    <span className="font-medium text-foreground">
                      {formatAppendScopeSummary(
                        appendPlan.currentScope,
                        modules,
                      )}
                    </span>
                    <span
                      aria-hidden="true"
                      className="mx-1.5 text-muted-foreground/50"
                    >
                      ·
                    </span>
                    <span>
                      {formatAppendRecipeSummary(appendPlan.currentRecipe)}
                    </span>
                  </span>
                  <span className="tabular-nums shrink-0 text-xs sm:text-[13px]">
                    {appendPlan.exportedItemKeys.length}{" "}
                    {appendPlan.exportedItemKeys.length === 1
                      ? "item"
                      : "items"}{" "}
                    in notebook
                  </span>
                </div>

                {/* Expandable "Add more from course" section */}
                <Collapsible
                  open={appendExpandOpen}
                  onOpenChange={setAppendExpandOpen}
                >
                  <div
                    data-testid="notebook-append-expand-section"
                    className="space-y-3"
                  >
                    <CollapsibleTrigger asChild>
                      <button
                        type="button"
                        data-testid="notebook-append-expand-toggle"
                        className={cn(
                          "w-full flex items-center justify-between gap-2 rounded-lg px-3 py-2 text-left text-[13px] font-medium cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                          TRANSITION_SURFACE,
                          appendExpandOpen
                            ? "bg-transparent px-0 py-0 text-foreground"
                            : "border border-border/70 bg-[var(--surface-sunken)]/55 text-foreground hover:bg-[var(--surface-sunken)]",
                        )}
                      >
                        <span className="flex items-center gap-2 min-w-0">
                          {!appendExpandOpen && (
                            <Plus className="size-3.5 text-primary shrink-0" />
                          )}
                          <span className="truncate">
                            {appendExpandOpen
                              ? "Add more from course"
                              : "Expand scope to add more modules or files"}
                          </span>
                        </span>
                        <ChevronDown
                          className={cn(
                            "size-3.5 text-muted-foreground shrink-0 transition-transform duration-[var(--duration-fast)]",
                            appendExpandOpen && "rotate-180",
                          )}
                        />
                      </button>
                    </CollapsibleTrigger>

                    <CollapsibleContent className="space-y-3.5">
                      {/* Scope switcher */}
                      <div className="space-y-2.5">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-[13px] font-medium text-muted-foreground">
                            Scope
                          </span>
                          <div data-testid="notebook-append-scope-pills">
                            <FilterPills
                              ariaLabel="Expanded notebook scope"
                              options={SCOPE_OPTIONS}
                              value={appendScopeKind}
                              onChange={handleAppendScopeChange}
                              variant="tonal"
                              size="sm"
                              className="rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
                            />
                          </div>
                        </div>

                        {/* Progressive Disclosure: By Module Picker (Append) */}
                        {appendScopeKind === "modules" && (
                          <div
                            data-testid="notebook-append-module-picker"
                            className="rounded-lg bg-[var(--surface-sunken)]/60 border border-border/60 px-3 py-2.5 space-y-1.5"
                          >
                            <div className="flex items-center justify-between gap-2 text-[13px]">
                              <span className="text-muted-foreground tabular-nums">
                                {appendEffectiveModuleCount} of {modules.length}{" "}
                                modules
                              </span>
                              <div className="flex items-center gap-3">
                                <button
                                  type="button"
                                  aria-label="Select all modules to append"
                                  onClick={() => {
                                    setAppendOverridesActive(true);
                                    setAppendSelectedModuleIds(
                                      modules.map((m) => m.id),
                                    );
                                  }}
                                  className="font-medium text-primary hover:underline cursor-pointer"
                                >
                                  All
                                </button>
                                <button
                                  type="button"
                                  aria-label="Reset module selection"
                                  onClick={() => {
                                    setAppendOverridesActive(true);
                                    setAppendSelectedModuleIds(
                                      Array.from(appendLockedModuleIds),
                                    );
                                  }}
                                  className="font-medium text-muted-foreground hover:text-foreground cursor-pointer"
                                >
                                  Reset
                                </button>
                              </div>
                            </div>

                            {modules.length === 0 ? (
                              <p className="text-[13px] text-muted-foreground py-1">
                                No Canvas modules found for this course.
                              </p>
                            ) : (
                              <div className="max-h-36 overflow-y-auto space-y-0.5 pr-1">
                                {modules.map((mod) => {
                                  const isInCurrentScope =
                                    appendLockedModuleIds.has(mod.id);
                                  const checked =
                                    isInCurrentScope ||
                                    appendSelectedModuleIds.includes(mod.id);
                                  const exportedInMod =
                                    countExportedModuleItems(
                                      mod,
                                      appendExportedSet,
                                    );
                                  return (
                                    <label
                                      key={mod.id}
                                      className={cn(
                                        "flex items-center justify-between gap-2.5 rounded-md px-2 py-1 transition-colors duration-[var(--duration-fast)]",
                                        isInCurrentScope
                                          ? "opacity-80 cursor-default"
                                          : "hover:bg-[var(--surface-hover)] cursor-pointer",
                                      )}
                                    >
                                      <span className="flex items-center gap-2 min-w-0">
                                        <Checkbox
                                          checked={checked}
                                          disabled={isInCurrentScope}
                                          onCheckedChange={() =>
                                            toggleAppendModuleSelection(mod.id)
                                          }
                                        />
                                        <span
                                          className="text-[13.5px] text-foreground truncate"
                                          title={mod.name}
                                        >
                                          {mod.name}
                                        </span>
                                      </span>
                                      <span className="text-xs text-muted-foreground tabular-nums shrink-0">
                                        {isInCurrentScope
                                          ? "In notebook"
                                          : exportedInMod > 0
                                            ? `${exportedInMod}/${mod.items.length} in notebook`
                                            : `${mod.items.length} ${mod.items.length === 1 ? "item" : "items"}`}
                                      </span>
                                    </label>
                                  );
                                })}
                              </div>
                            )}
                          </div>
                        )}

                        {/* Progressive Disclosure: Custom Item Picker (Append) */}
                        {appendScopeKind === "custom" && (
                          <div
                            data-testid="notebook-append-custom-picker"
                            className="rounded-lg bg-[var(--surface-sunken)]/55 border border-border/60 overflow-hidden"
                          >
                            <div className="flex flex-wrap items-center gap-2 p-2.5">
                              <div className="relative flex-1 min-w-[160px]">
                                <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 size-3.5 text-muted-foreground" />
                                <Input
                                  value={appendCustomSearch}
                                  onChange={(e) =>
                                    setAppendCustomSearch(e.target.value)
                                  }
                                  placeholder="Filter files, pages, assignments, posts..."
                                  className="pl-8 h-8 text-[13px] bg-card"
                                />
                              </div>
                              <div className="flex items-center gap-2.5 text-[13px] shrink-0">
                                <span className="text-muted-foreground tabular-nums">
                                  {appendNewlySelectedCustomCount} adding
                                </span>
                                <button
                                  type="button"
                                  onClick={() => {
                                    setAppendOverridesActive(true);
                                    setAppendIncludedItemKeys(
                                      filteredAppendCustomCatalog
                                        .filter(
                                          (i) =>
                                            !isItemKeyExported(
                                              i.key,
                                              appendExportedSet,
                                            ),
                                        )
                                        .map((i) => i.key),
                                    );
                                  }}
                                  className="font-medium text-primary hover:underline cursor-pointer"
                                >
                                  All
                                </button>
                                <button
                                  type="button"
                                  onClick={() => {
                                    setAppendOverridesActive(true);
                                    setAppendIncludedItemKeys(
                                      appendPlan.currentScope
                                        .includedItemKeys ?? [],
                                    );
                                  }}
                                  className="font-medium text-muted-foreground hover:text-foreground cursor-pointer"
                                >
                                  Reset
                                </button>
                              </div>
                            </div>

                            <div className="max-h-40 overflow-y-auto border-t border-border/60 bg-card divide-y divide-border/60">
                              {filteredAppendCustomCatalog.length === 0 ? (
                                <p className="px-3 py-3 text-[13px] text-muted-foreground text-center">
                                  No matching items in this course.
                                </p>
                              ) : (
                                filteredAppendCustomCatalog.map((item) => {
                                  const alreadyInNotebook = isItemKeyExported(
                                    item.key,
                                    appendExportedSet,
                                  );
                                  const checked =
                                    alreadyInNotebook ||
                                    appendIncludedItemKeys.includes(item.key);
                                  return (
                                    <label
                                      key={item.key}
                                      className={cn(
                                        "flex items-center justify-between gap-2.5 px-2.5 py-1.5 transition-colors duration-[var(--duration-fast)]",
                                        alreadyInNotebook
                                          ? "opacity-75 cursor-default"
                                          : "hover:bg-[var(--surface-hover)] cursor-pointer",
                                      )}
                                    >
                                      <span className="flex items-center gap-2 min-w-0">
                                        <Checkbox
                                          checked={checked}
                                          disabled={alreadyInNotebook}
                                          onCheckedChange={() =>
                                            toggleAppendCustomItem(item.key)
                                          }
                                        />
                                        <span
                                          className="text-[13px] text-foreground truncate"
                                          title={item.title}
                                        >
                                          {item.title}
                                        </span>
                                      </span>
                                      {alreadyInNotebook ? (
                                        <span className="inline-flex items-center gap-1 text-xs font-medium text-muted-foreground shrink-0">
                                          <Check className="size-3 text-primary" />
                                          In notebook
                                        </span>
                                      ) : (
                                        <span className="text-xs text-muted-foreground shrink-0">
                                          {item.meta
                                            ? `${item.group} · ${item.meta}`
                                            : item.group}
                                        </span>
                                      )}
                                    </label>
                                  );
                                })
                              )}
                            </div>
                          </div>
                        )}
                      </div>

                      {/* 2-Column Content Checklist (Append) */}
                      <div className="space-y-2">
                        <div className="flex flex-wrap items-baseline justify-between gap-2">
                          <h3 className="text-[13px] font-medium text-muted-foreground">
                            Include
                          </h3>
                          {appendRecipe.includeMyWork &&
                            !appendPlan.currentRecipe.includeMyWork && (
                              <span
                                data-testid="notebook-append-my-work-note"
                                className="text-[13px] text-muted-foreground"
                              >
                                Labeled as student work
                              </span>
                            )}
                        </div>

                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                          <ContentToggleTile
                            label="Course materials"
                            hint={
                              appendPlan.currentRecipe.includeCourseMaterials
                                ? "Already in notebook"
                                : "Syllabus, slides, readings"
                            }
                            checked={appendRecipe.includeCourseMaterials}
                            locked={
                              appendPlan.currentRecipe.includeCourseMaterials
                            }
                            title="Syllabus, module pages, lecture slides, readings, and YouTube links"
                            onToggle={() =>
                              toggleAppendRecipeBucket("includeCourseMaterials")
                            }
                          />

                          <ContentToggleTile
                            label="Assignments & rubrics"
                            hint={
                              appendPlan.currentRecipe.includeAssignments
                                ? "Already in notebook"
                                : "Prompts, rubrics, guides"
                            }
                            checked={appendRecipe.includeAssignments}
                            locked={appendPlan.currentRecipe.includeAssignments}
                            title="Assignment prompts, grading rubrics, and study guides"
                            onToggle={() =>
                              toggleAppendRecipeBucket("includeAssignments")
                            }
                          />

                          <ContentToggleTile
                            label="My work & graded feedback"
                            hint={
                              appendPlan.currentRecipe.includeMyWork
                                ? "Already in notebook"
                                : "Submissions & TA feedback"
                            }
                            checked={appendRecipe.includeMyWork}
                            locked={appendPlan.currentRecipe.includeMyWork}
                            title="Your submissions, Gradescope graded PDFs, and TA comments (labeled as student work)"
                            onToggle={() =>
                              toggleAppendRecipeBucket("includeMyWork")
                            }
                          />

                          <ContentToggleTile
                            label="Code & notebooks"
                            hint={
                              appendPlan.currentRecipe.includeCode
                                ? "Already in notebook"
                                : "Scripts, source files, notebooks"
                            }
                            checked={appendRecipe.includeCode}
                            locked={appendPlan.currentRecipe.includeCode}
                            title="Python, C, Rust, Jupyter notebooks, and other course code files (skips build artifacts)"
                            onToggle={() =>
                              toggleAppendRecipeBucket("includeCode")
                            }
                          />
                        </div>

                        {/* Class Q&A row (Append) */}
                        <div
                          className={cn(
                            "flex flex-wrap items-center justify-between gap-2.5 rounded-lg border px-3 py-2",
                            TRANSITION_SURFACE,
                            appendQaLockedAll
                              ? "border-border/70 bg-[var(--surface-sunken)]/55 opacity-85"
                              : appendQaEnabled
                                ? "border-primary/25 bg-accent/55"
                                : "border-transparent bg-[var(--surface-sunken)]/60 hover:border-border hover:bg-[var(--surface-sunken)]",
                          )}
                        >
                          <button
                            type="button"
                            role="switch"
                            aria-checked={appendQaEnabled}
                            aria-label="Class Q&A & announcements"
                            disabled={appendQaLockedOn}
                            onClick={handleAppendToggleClassQa}
                            className={cn(
                              "flex items-center gap-2.5 min-w-0 flex-1 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-sm",
                              appendQaLockedOn
                                ? "cursor-default"
                                : "cursor-pointer",
                            )}
                          >
                            <span
                              aria-hidden="true"
                              className={cn(
                                "size-4 rounded-full inline-flex items-center justify-center shrink-0 border",
                                TRANSITION_SURFACE,
                                appendQaLockedOn
                                  ? "border-primary/55 bg-primary/70 text-primary-foreground"
                                  : appendQaEnabled
                                    ? "border-primary bg-primary text-primary-foreground"
                                    : "border-[var(--border-strong)] bg-card/80 text-transparent",
                              )}
                            >
                              <Check className="size-2.5 stroke-[2.75]" />
                            </span>
                            <span className="min-w-0 flex-1">
                              <span className="block text-[13.5px] font-medium leading-snug text-foreground truncate">
                                Class Q&amp;A &amp; announcements
                              </span>
                              <span className="block text-[13px] leading-snug text-muted-foreground truncate tabular-nums">
                                {appendQaHint}
                              </span>
                            </span>
                          </button>

                          {appendQaEnabled && !appendQaLockedAll && (
                            <div
                              data-testid="notebook-append-qa-mode-pills"
                              className="shrink-0"
                            >
                              <FilterPills
                                ariaLabel="Class Q&A filter"
                                options={QA_ACTIVE_OPTIONS}
                                value={
                                  appendRecipe.classQaMode === "all"
                                    ? "all"
                                    : "high_signal"
                                }
                                onChange={handleAppendQaSubModeChange}
                                variant="tonal"
                                size="sm"
                                className="rounded-md bg-card/80 p-0.5 border border-border/60"
                              />
                            </div>
                          )}
                        </div>
                      </div>

                      {/* Quiet 1-line append-only helper */}
                      <p className="text-xs text-muted-foreground leading-relaxed">
                        Append-only: adding modules or content appends new
                        sources without duplicating existing ones.
                      </p>
                    </CollapsibleContent>
                  </div>
                </Collapsible>

                {/* Unified Status Bar + Inspect (+N) Drawer */}
                <Collapsible
                  open={appendInspectOpen}
                  onOpenChange={setAppendInspectOpen}
                >
                  <div
                    data-testid="notebook-append-status-bar"
                    className="rounded-xl border border-border/70 bg-[var(--surface-sunken)]/75 overflow-hidden"
                  >
                    <div className="px-3.5 py-2.5 space-y-2">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-x-2 min-w-0">
                          <span className="text-[13.5px] font-semibold text-foreground tabular-nums whitespace-nowrap">
                            {appendPlan.currentSourceCount} +{" "}
                            {appendTotalSelected} / {appendPlan.sourceCap}{" "}
                            sources
                          </span>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/40 hidden sm:inline"
                          >
                            ·
                          </span>
                          <span className="text-[13px] text-muted-foreground tabular-nums whitespace-nowrap hidden sm:inline">
                            {Math.max(
                              0,
                              appendPlan.sourceCap - appendProjectedTotal,
                            )}{" "}
                            remaining
                          </span>
                          {appendRefreshing && (
                            <Loader2
                              aria-label="Updating append plan"
                              className="size-3 animate-spin text-muted-foreground shrink-0"
                            />
                          )}
                        </div>

                        <CollapsibleTrigger asChild>
                          <button
                            type="button"
                            data-testid="notebook-append-inspect-toggle"
                            className={cn(
                              "inline-flex items-center gap-1 rounded-md px-2 py-1 text-[13px] font-medium text-foreground hover:bg-[var(--surface-hover)] cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 shrink-0",
                              TRANSITION_SURFACE,
                            )}
                          >
                            <span className="tabular-nums">
                              Inspect (+{appendPlan.newSources.length})
                            </span>
                            <ChevronDown
                              className={cn(
                                "size-3.5 text-muted-foreground transition-transform duration-[var(--duration-fast)]",
                                appendInspectOpen && "rotate-180",
                              )}
                            />
                          </button>
                        </CollapsibleTrigger>
                      </div>

                      <Progress
                        value={Math.min(
                          100,
                          (appendProjectedTotal /
                            Math.max(1, appendPlan.sourceCap)) *
                            100,
                        )}
                        className="h-1"
                        indicatorClassName={
                          appendExceedsCap
                            ? "bg-[var(--status-warning)]"
                            : "bg-primary"
                        }
                      />

                      {appendError && (
                        <div
                          role="alert"
                          className="flex flex-wrap items-center justify-between gap-2 text-[13px] text-[var(--status-error)]"
                        >
                          <span className="min-w-0 flex-1">{appendError}</span>
                          <button
                            type="button"
                            data-testid="notebook-append-retry-btn"
                            onClick={() => setAppendRetryNonce((n) => n + 1)}
                            className="inline-flex items-center gap-1 font-medium text-primary hover:underline cursor-pointer shrink-0"
                          >
                            <RefreshCw className="size-3" />
                            Retry
                          </button>
                        </div>
                      )}
                    </div>

                    <CollapsibleContent className="border-t border-border/70 bg-card/70">
                      {appendPlan.newSources.length === 0 ? (
                        <p className="px-3.5 py-3 text-[13px] text-muted-foreground">
                          {appendExpandOpen
                            ? "Select additional modules, files, or content buckets above to append new sources."
                            : "This notebook is already up to date with all synced course items in its scope."}
                        </p>
                      ) : (
                        <div className="max-h-52 overflow-y-auto divide-y divide-border/60">
                          {appendPlan.newSources.map((src) => (
                            <div
                              key={src.id}
                              className="flex items-center justify-between gap-3 px-3.5 py-2"
                            >
                              <div className="flex items-center gap-2 min-w-0">
                                <SourceKindIcon kind={src.kind} />
                                <span
                                  className="text-[13.5px] text-foreground truncate"
                                  title={src.displayName}
                                >
                                  {src.displayName}
                                </span>
                              </div>
                              <div className="flex items-center gap-2 shrink-0 text-xs text-muted-foreground tabular-nums">
                                <span>
                                  {formatWordEstimate(src.estimatedWords)}
                                </span>
                                <span aria-hidden="true">·</span>
                                <span>
                                  {formatSourceKindLabel(
                                    src.kind,
                                    src.mimeType,
                                  )}
                                </span>
                              </div>
                            </div>
                          ))}
                        </div>
                      )}
                    </CollapsibleContent>
                  </div>
                </Collapsible>

                {/* Cap exceeded warning */}
                {appendExceedsCap && (
                  <div
                    role="alert"
                    data-testid="notebook-append-cap-warning"
                    className="rounded-xl border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] p-3.5 space-y-2.5"
                  >
                    <div className="flex items-start gap-2.5">
                      <AlertTriangle className="size-4 shrink-0 text-[var(--status-warning)] mt-0.5" />
                      <div className="min-w-0 space-y-1">
                        <p className="text-[13.5px] font-medium text-foreground">
                          Adding {appendTotalSelected} sources would exceed your{" "}
                          {appendPlan.sourceCap}-source limit.
                        </p>
                        <p className="text-[13px] text-muted-foreground">
                          Start a fresh notebook with updated bundling to fit
                          the full course cleanly.
                        </p>
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => openCreateModal(courseId)}
                    >
                      <Plus className="size-3.5" />
                      Create Fresh Notebook Instead
                    </Button>
                  </div>
                )}

                {/* Modified files explicit prompt */}
                {appendPlan.modifiedItems.length > 0 && (
                  <div className="space-y-1.5">
                    <h3 className="text-[13px] font-medium text-muted-foreground">
                      Modified on Canvas ({appendPlan.modifiedItems.length})
                    </h3>
                    <div className="rounded-xl border border-border/70 bg-card divide-y divide-border/70">
                      {appendPlan.modifiedItems.map((item) => {
                        const checked = selectedModifiedKeys.includes(
                          item.itemKey,
                        );
                        return (
                          <label
                            key={item.itemKey}
                            className="flex items-start gap-3 px-3.5 py-2.5 cursor-pointer hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)]"
                          >
                            <Checkbox
                              checked={checked}
                              onCheckedChange={(val) => {
                                const nextChecked = Boolean(val);
                                setSelectedModifiedKeys((prev) =>
                                  nextChecked
                                    ? [...prev, item.itemKey]
                                    : prev.filter((k) => k !== item.itemKey),
                                );
                              }}
                              className="mt-0.5"
                            />
                            <div className="min-w-0 space-y-0.5">
                              <p className="text-[13.5px] font-medium text-foreground">
                                {item.previousExportedFilename} changed on
                                Canvas
                              </p>
                              <p className="text-[13px] text-muted-foreground leading-relaxed">
                                Gemini Notebook cannot replace existing sources
                                yet. Append as{" "}
                                <span className="font-medium text-foreground">
                                  {item.suggestedAppendName}
                                </span>
                                ?
                              </p>
                            </div>
                          </label>
                        );
                      })}
                    </div>
                  </div>
                )}

                {authError && (
                  <div
                    role="alert"
                    className="rounded-xl border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] px-3.5 py-2.5 flex flex-wrap items-start justify-between gap-3"
                  >
                    <p className="text-[13px] text-foreground flex-1 min-w-0">
                      {authError.message}
                    </p>
                    {authError.showOpenWebAction && (
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() =>
                          void openExternalUrl("https://notebook.google.com")
                        }
                      >
                        <ExternalLink className="size-3" />
                        Open notebook.google.com
                      </Button>
                    )}
                  </div>
                )}
              </>
            ) : null}
          </div>
        ) : (
          <div className="flex-1 overflow-y-auto px-6 py-4 space-y-4 min-h-0">
            {/* 1. Title & Scope (clean, borderless rhythm) */}
            <div className="space-y-3">
              <div className="space-y-1">
                <Label
                  htmlFor="notebook-title-input"
                  className="text-[13px] font-medium text-muted-foreground"
                >
                  Notebook title
                </Label>
                <Input
                  id="notebook-title-input"
                  value={title}
                  onChange={(e) => {
                    setTitle(e.target.value);
                    setTitleEditedManually(true);
                  }}
                  placeholder="Course study notebook title"
                  className="h-9 text-[13.5px]"
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-[13px] font-medium text-muted-foreground">
                  Scope
                </span>
                <div data-testid="notebook-scope-pills">
                  <FilterPills
                    ariaLabel="Notebook scope"
                    options={SCOPE_OPTIONS}
                    value={scopeKind}
                    onChange={handleScopeChange}
                    variant="tonal"
                    size="sm"
                    className="rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
                  />
                </div>
              </div>

              {/* Progressive Disclosure: By Module Picker */}
              {scopeKind === "modules" && (
                <div
                  data-testid="notebook-module-picker"
                  className="rounded-lg bg-[var(--surface-sunken)]/60 border border-border/60 px-3 py-2.5 space-y-1.5"
                >
                  <div className="flex items-center justify-between gap-2 text-[13px]">
                    <span className="text-muted-foreground tabular-nums">
                      {selectedModuleIds.length} of {modules.length} modules
                    </span>
                    <div className="flex items-center gap-3">
                      <button
                        type="button"
                        aria-label="Select all modules"
                        onClick={() =>
                          setSelectedModuleIds(modules.map((m) => m.id))
                        }
                        className="font-medium text-primary hover:underline cursor-pointer"
                      >
                        All
                      </button>
                      <button
                        type="button"
                        aria-label="Clear module selection"
                        onClick={() => setSelectedModuleIds([])}
                        className="font-medium text-muted-foreground hover:text-foreground cursor-pointer"
                      >
                        None
                      </button>
                    </div>
                  </div>

                  {modules.length === 0 ? (
                    <p className="text-[13px] text-muted-foreground py-1">
                      No Canvas modules found for this course.
                    </p>
                  ) : (
                    <div className="max-h-36 overflow-y-auto space-y-0.5 pr-1">
                      {modules.map((mod) => {
                        const checked = selectedModuleIds.includes(mod.id);
                        return (
                          <label
                            key={mod.id}
                            className="flex items-center justify-between gap-2.5 rounded-md px-2 py-1 hover:bg-[var(--surface-hover)] cursor-pointer transition-colors duration-[var(--duration-fast)]"
                          >
                            <span className="flex items-center gap-2 min-w-0">
                              <Checkbox
                                checked={checked}
                                onCheckedChange={() =>
                                  toggleModuleSelection(mod.id)
                                }
                              />
                              <span
                                className="text-[13.5px] text-foreground truncate"
                                title={mod.name}
                              >
                                {mod.name}
                              </span>
                            </span>
                            <span className="text-xs text-muted-foreground tabular-nums shrink-0">
                              {mod.items.length}{" "}
                              {mod.items.length === 1 ? "item" : "items"}
                            </span>
                          </label>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}

              {/* Progressive Disclosure: Custom Item Picker */}
              {scopeKind === "custom" && (
                <div
                  data-testid="notebook-custom-picker"
                  className="rounded-lg bg-[var(--surface-sunken)]/55 border border-border/60 overflow-hidden"
                >
                  <div className="flex flex-wrap items-center gap-2 p-2.5">
                    <div className="relative flex-1 min-w-[160px]">
                      <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 size-3.5 text-muted-foreground" />
                      <Input
                        value={customSearch}
                        onChange={(e) => setCustomSearch(e.target.value)}
                        placeholder="Filter files, pages, assignments, posts..."
                        className="pl-8 h-8 text-[13px] bg-card"
                      />
                    </div>
                    <div className="flex items-center gap-2.5 text-[13px] shrink-0">
                      <span className="text-muted-foreground tabular-nums">
                        {includedItemKeys.length} selected
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          setIncludedItemKeys(
                            filteredCustomCatalog.map((i) => i.key),
                          )
                        }
                        className="font-medium text-primary hover:underline cursor-pointer"
                      >
                        All
                      </button>
                      <button
                        type="button"
                        onClick={() => setIncludedItemKeys([])}
                        className="font-medium text-muted-foreground hover:text-foreground cursor-pointer"
                      >
                        None
                      </button>
                    </div>
                  </div>

                  <div className="max-h-40 overflow-y-auto border-t border-border/60 bg-card divide-y divide-border/60">
                    {filteredCustomCatalog.length === 0 ? (
                      <p className="px-3 py-3 text-[13px] text-muted-foreground text-center">
                        No matching items in this course.
                      </p>
                    ) : (
                      filteredCustomCatalog.map((item) => {
                        const checked = includedItemKeys.includes(item.key);
                        return (
                          <label
                            key={item.key}
                            className="flex items-center justify-between gap-2.5 px-2.5 py-1.5 hover:bg-[var(--surface-hover)] cursor-pointer transition-colors duration-[var(--duration-fast)]"
                          >
                            <span className="flex items-center gap-2 min-w-0">
                              <Checkbox
                                checked={checked}
                                onCheckedChange={() =>
                                  toggleCustomItem(item.key)
                                }
                              />
                              <span
                                className="text-[13px] text-foreground truncate"
                                title={item.title}
                              >
                                {item.title}
                              </span>
                            </span>
                            <span className="text-xs text-muted-foreground shrink-0">
                              {item.meta
                                ? `${item.group} · ${item.meta}`
                                : item.group}
                            </span>
                          </label>
                        );
                      })
                    )}
                  </div>
                </div>
              )}
            </div>

            {/* 2. Study Content (Calm 2-column selectable tiles + quiet inline Class Q&A row) */}
            <div className="space-y-2">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h3 className="text-[13px] font-medium text-muted-foreground">
                  Include
                </h3>
                {recipe.includeMyWork && (
                  <span
                    data-testid="notebook-my-work-note"
                    className="text-[13px] text-muted-foreground"
                  >
                    Labeled as student work
                  </span>
                )}
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                <ContentToggleTile
                  label="Course materials"
                  hint={materialsHint}
                  checked={recipe.includeCourseMaterials}
                  title="Syllabus, module pages, lecture slides, readings, and YouTube links"
                  onToggle={() =>
                    setRecipe((prev) => ({
                      ...prev,
                      includeCourseMaterials: !prev.includeCourseMaterials,
                    }))
                  }
                />

                <ContentToggleTile
                  label="Assignments & rubrics"
                  hint={assignmentsHint}
                  checked={recipe.includeAssignments}
                  title="Assignment prompts, grading rubrics, and study guides"
                  onToggle={() =>
                    setRecipe((prev) => ({
                      ...prev,
                      includeAssignments: !prev.includeAssignments,
                    }))
                  }
                />

                <ContentToggleTile
                  label="My work & graded feedback"
                  hint={myWorkHint}
                  checked={recipe.includeMyWork}
                  title="Your submissions, Gradescope graded PDFs, and TA comments (labeled as student work)"
                  onToggle={() =>
                    setRecipe((prev) => ({
                      ...prev,
                      includeMyWork: !prev.includeMyWork,
                    }))
                  }
                />

                <ContentToggleTile
                  label="Code & notebooks"
                  hint={codeHint}
                  checked={recipe.includeCode}
                  title="Python, C, Rust, Jupyter notebooks, and other course code files (skips build artifacts)"
                  onToggle={() =>
                    setRecipe((prev) => ({
                      ...prev,
                      includeCode: !prev.includeCode,
                    }))
                  }
                />
              </div>

              {/* Class Q&A row: matches tile language, reveals High signal / All neatly inline only when ON */}
              <div
                className={cn(
                  "flex flex-wrap items-center justify-between gap-2.5 rounded-lg border px-3 py-2",
                  TRANSITION_SURFACE,
                  qaEnabled
                    ? "border-primary/25 bg-accent/55"
                    : "border-transparent bg-[var(--surface-sunken)]/60 hover:border-border hover:bg-[var(--surface-sunken)]",
                )}
              >
                <button
                  type="button"
                  role="switch"
                  aria-checked={qaEnabled}
                  aria-label="Class Q&A & announcements"
                  onClick={handleToggleClassQa}
                  className="flex items-center gap-2.5 min-w-0 flex-1 text-left cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-sm"
                >
                  <span
                    aria-hidden="true"
                    className={cn(
                      "size-4 rounded-full inline-flex items-center justify-center shrink-0 border",
                      TRANSITION_SURFACE,
                      qaEnabled
                        ? "border-primary bg-primary text-primary-foreground"
                        : "border-[var(--border-strong)] bg-card/80 text-transparent",
                    )}
                  >
                    <Check className="size-2.5 stroke-[2.75]" />
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block text-[13.5px] font-medium leading-snug text-foreground truncate">
                      Class Q&amp;A &amp; announcements
                    </span>
                    <span className="block text-[13px] leading-snug text-muted-foreground truncate tabular-nums">
                      {qaHint}
                    </span>
                  </span>
                </button>

                {qaEnabled && (
                  <div
                    data-testid="notebook-qa-mode-pills"
                    className="shrink-0"
                  >
                    <FilterPills
                      ariaLabel="Class Q&A filter"
                      options={QA_ACTIVE_OPTIONS}
                      value={
                        recipe.classQaMode === "all" ? "all" : "high_signal"
                      }
                      onChange={handleQaSubModeChange}
                      variant="tonal"
                      size="sm"
                      className="rounded-md bg-card/80 p-0.5 border border-border/60"
                    />
                  </div>
                )}
              </div>
            </div>

            {/* 3. Unified Summary, Budget, Tier & Expandable Sources Bar */}
            <Collapsible open={previewOpen} onOpenChange={setPreviewOpen}>
              <div
                data-testid="notebook-budget-bar"
                className="rounded-xl border border-border/70 bg-[var(--surface-sunken)]/70 overflow-hidden"
              >
                <div className="px-3.5 py-2.5 space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    {/* Left: Live count, loading, or error + Retry */}
                    <div className="flex flex-wrap items-center gap-x-2 gap-y-1 min-w-0 flex-1">
                      {planError && !plan ? (
                        <div
                          role="alert"
                          className="flex flex-wrap items-center gap-2 min-w-0"
                        >
                          <AlertTriangle className="size-3.5 text-[var(--status-error)] shrink-0" />
                          <span className="text-[13px] text-[var(--status-error)] truncate">
                            {planError}
                          </span>
                          <button
                            type="button"
                            data-testid="notebook-plan-retry-btn"
                            onClick={() => setPlanRetryNonce((n) => n + 1)}
                            className="inline-flex items-center gap-1 text-[13px] font-medium text-primary hover:underline cursor-pointer shrink-0"
                          >
                            <RefreshCw className="size-3" />
                            Retry
                          </button>
                        </div>
                      ) : planning && !plan ? (
                        <div className="flex flex-wrap items-center gap-2 text-[13px] text-muted-foreground">
                          <Loader2 className="size-3.5 animate-spin shrink-0" />
                          <span>
                            {planSlow
                              ? "Still planning sources..."
                              : "Planning sources..."}
                          </span>
                          {planSlow && (
                            <button
                              type="button"
                              data-testid="notebook-plan-retry-btn"
                              onClick={() => setPlanRetryNonce((n) => n + 1)}
                              className="inline-flex items-center gap-1 font-medium text-primary hover:underline cursor-pointer"
                            >
                              <RefreshCw className="size-3" />
                              Retry
                            </button>
                          )}
                        </div>
                      ) : (
                        <div className="flex flex-col sm:flex-row sm:flex-wrap sm:items-center gap-x-2 gap-y-0.5 min-w-0">
                          <span className="text-[13.5px] font-semibold text-foreground tabular-nums whitespace-nowrap">
                            {plannedCount} / {sourceCap} sources
                          </span>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/40 hidden sm:inline"
                          >
                            ·
                          </span>
                          <span className="text-[13px] text-muted-foreground tabular-nums whitespace-nowrap">
                            {formatWordEstimate(plan?.totalEstimatedWords ?? 0)}
                          </span>
                          <span
                            aria-hidden="true"
                            className="text-muted-foreground/40 hidden sm:inline"
                          >
                            ·
                          </span>
                          <span className="text-[13px] text-muted-foreground tabular-nums hidden sm:inline whitespace-nowrap">
                            {formatDurationEstimate(
                              plan?.estimatedUploadSeconds ?? 0,
                            )}
                          </span>
                          {planning && (
                            <Loader2
                              aria-label="Updating plan"
                              className="size-3 animate-spin text-muted-foreground shrink-0"
                            />
                          )}
                        </div>
                      )}
                    </div>

                    {/* Right: Subtle tier dropdown + Inspect sources trigger */}
                    <div className="flex items-center gap-2 shrink-0">
                      <NativeSelect
                        aria-label="Notebook source tier"
                        data-testid="notebook-inline-tier-select"
                        value={activePlanTier}
                        onChange={(e) =>
                          void handleInlineTierChange(
                            e.target.value as GeminiPlanTier,
                          )
                        }
                        className="h-7 text-xs py-0 pl-2 pr-6 bg-card/80 border-border/70 shadow-none"
                      >
                        {TIER_SELECT_OPTIONS.map((opt) => (
                          <option key={opt.value} value={opt.value}>
                            {opt.label}
                          </option>
                        ))}
                      </NativeSelect>

                      <span
                        aria-hidden="true"
                        className="h-4 w-px bg-border/80"
                      />

                      <CollapsibleTrigger asChild>
                        <button
                          type="button"
                          data-testid="notebook-preview-sources-toggle"
                          disabled={planning && !plan}
                          className={cn(
                            "inline-flex items-center gap-1 rounded-md px-2 py-1 text-[13px] font-medium text-foreground hover:bg-[var(--surface-hover)] disabled:opacity-50 disabled:pointer-events-none cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                            TRANSITION_SURFACE,
                          )}
                        >
                          <span className="tabular-nums">
                            Inspect ({plan?.sources.length ?? 0})
                          </span>
                          {extraWarningsCount > 0 && (
                            <span
                              title={`${extraWarningsCount} ${extraWarningsCount === 1 ? "note" : "notes"}`}
                              className="size-1.5 rounded-full bg-[var(--status-warning)] shrink-0"
                            />
                          )}
                          <ChevronDown
                            className={cn(
                              "size-3.5 text-muted-foreground transition-transform duration-[var(--duration-fast)]",
                              previewOpen && "rotate-180",
                            )}
                          />
                        </button>
                      </CollapsibleTrigger>
                    </div>
                  </div>

                  {/* Slim budget bar */}
                  {!(planError && !plan) && (
                    <Progress
                      value={Math.min(100, budgetRatio)}
                      className="h-1"
                      indicatorClassName={cn(
                        isNearCap ? "bg-[var(--status-warning)]" : "bg-primary",
                      )}
                    />
                  )}

                  {/* Inline error when refresh fails after a prior plan existed */}
                  {planError && plan && (
                    <div
                      role="alert"
                      className="flex flex-wrap items-center justify-between gap-2 text-[13px] text-[var(--status-error)]"
                    >
                      <span className="min-w-0 flex-1">{planError}</span>
                      <button
                        type="button"
                        data-testid="notebook-plan-retry-btn"
                        onClick={() => setPlanRetryNonce((n) => n + 1)}
                        className="inline-flex items-center gap-1 font-medium text-primary hover:underline cursor-pointer shrink-0"
                      >
                        <RefreshCw className="size-3" />
                        Retry
                      </button>
                    </div>
                  )}

                  {plan?.escalationTier === 1 && !planError && (
                    <p className="text-[13px] text-muted-foreground">
                      Module pages were combined into a compact digest to keep
                      lecture PDFs separate.
                    </p>
                  )}
                </div>

                {/* Inline expandable Planned Sources Drawer */}
                <CollapsibleContent className="border-t border-border/70 bg-card/70">
                  {excludedItemKeys.length > 0 && (
                    <div className="flex items-center justify-between gap-2 px-3.5 py-2 bg-[var(--surface-sunken)]/60 border-b border-border/70 text-[13px]">
                      <span className="text-muted-foreground tabular-nums">
                        {excludedItemKeys.length}{" "}
                        {excludedItemKeys.length === 1 ? "item" : "items"}{" "}
                        excluded
                      </span>
                      <button
                        type="button"
                        onClick={() => setExcludedItemKeys([])}
                        className="inline-flex items-center gap-1 font-medium text-primary hover:underline cursor-pointer"
                      >
                        <RotateCcw className="size-3" />
                        Restore all
                      </button>
                    </div>
                  )}

                  {!plan || plan.sources.length === 0 ? (
                    <p className="px-3.5 py-3.5 text-[13px] text-muted-foreground">
                      No sources planned with the current selection.
                    </p>
                  ) : (
                    <div className="max-h-52 overflow-y-auto divide-y divide-border/60">
                      {plan.sources.map((src) => (
                        <div
                          key={src.id}
                          className="flex items-start justify-between gap-3 px-3.5 py-2 min-w-0"
                        >
                          <div className="flex items-start gap-2.5 min-w-0 flex-1">
                            {src.excludable && (
                              <Checkbox
                                checked
                                aria-label={`Include ${src.displayName}`}
                                onCheckedChange={() => toggleExcludeSource(src)}
                                className="mt-0.5 shrink-0"
                              />
                            )}
                            <span className="mt-0.5 shrink-0">
                              <SourceKindIcon kind={src.kind} />
                            </span>
                            <div className="min-w-0 flex-1">
                              <p
                                className="text-[13px] font-medium text-foreground truncate"
                                title={src.displayName}
                              >
                                {src.displayName}
                              </p>
                              <p className="text-xs text-muted-foreground tabular-nums">
                                {src.constituentCount > 1
                                  ? `${src.constituentCount} items · `
                                  : ""}
                                {formatWordEstimate(src.estimatedWords)} ·{" "}
                                {formatBytes(src.estimatedBytes)}
                              </p>
                              {src.warnings.length > 0 && (
                                <p className="text-xs text-[var(--status-warning)]">
                                  {src.warnings.join(" · ")}
                                </p>
                              )}
                            </div>
                          </div>
                          <span className="shrink-0 text-xs text-muted-foreground">
                            {formatSourceKindLabel(src.kind, src.mimeType)}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}

                  {/* Honest Notes & Skipped Items */}
                  {plan &&
                    (plan.skippedItems.length > 0 ||
                      plan.warnings.some(
                        (w) =>
                          w.code !== "overflow_escalation_needed" &&
                          w.code !== "empty_selection",
                      )) && (
                      <div className="border-t border-border/70 bg-[var(--surface-sunken)]/50 px-3.5 py-2.5 space-y-1.5">
                        <p className="text-xs font-semibold text-muted-foreground">
                          Notes &amp; skipped items
                        </p>
                        <div className="space-y-1.5">
                          {plan.skippedItems.map((skip) => (
                            <div
                              key={skip.itemKey}
                              className="flex items-start justify-between gap-2 text-xs min-w-0"
                            >
                              <div className="min-w-0 flex-1">
                                <span
                                  className="font-medium text-foreground block truncate"
                                  title={skip.title}
                                >
                                  {skip.title}
                                </span>
                                <span className="text-muted-foreground">
                                  {skip.message}
                                </span>
                              </div>
                              <span className="shrink-0 text-xs font-medium text-[var(--status-warning)]">
                                {formatSkippedReasonLabel(skip.reason)}
                              </span>
                            </div>
                          ))}
                          {plan.warnings
                            .filter(
                              (w) =>
                                w.code !== "overflow_escalation_needed" &&
                                w.code !== "empty_selection" &&
                                w.code !== "skipped_archives" &&
                                w.code !== "skipped_videos",
                            )
                            .map((w, idx) => (
                              <div
                                key={`${w.code}-${idx}`}
                                className="flex items-start gap-2 text-xs text-[var(--status-warning)]"
                              >
                                <AlertTriangle className="size-3.5 shrink-0 mt-0.5" />
                                <span>{w.message}</span>
                              </div>
                            ))}
                        </div>
                      </div>
                    )}
                </CollapsibleContent>
              </div>
            </Collapsible>

            {/* 4. Tier-2 Overflow Choice Banner (only when needed) */}
            {plan?.overflowChoiceRequired && (
              <div
                data-testid="notebook-overflow-banner"
                className="rounded-xl border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)]/60 p-3.5 space-y-2.5"
              >
                <div className="flex items-start gap-2">
                  <AlertTriangle className="size-4 shrink-0 text-[var(--status-warning)] mt-0.5" />
                  <p className="text-[13px] font-medium text-foreground leading-snug">
                    <span className="tabular-nums">
                      {plan.rawStandaloneCount}
                    </span>{" "}
                    standalone files exceed your{" "}
                    <span className="tabular-nums">{plan.sourceCap}</span>
                    -source limit. Choose how to fit them:
                  </p>
                </div>

                <div
                  role="radiogroup"
                  aria-label="Overflow handling strategy"
                  className="grid grid-cols-1 sm:grid-cols-2 gap-2"
                >
                  <button
                    type="button"
                    role="radio"
                    aria-checked={!isSplitSelected}
                    data-testid="overflow-choice-merge"
                    onClick={() => setOverflowStrategy("merge_pdfs_by_module")}
                    className={cn(
                      "text-left rounded-lg border p-2.5 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                      TRANSITION_SURFACE,
                      !isSplitSelected
                        ? "border-primary/50 bg-card shadow-2xs"
                        : "border-border bg-card/60 hover:bg-card",
                    )}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[13px] font-semibold text-foreground">
                        Merge PDFs by module (Recommended)
                      </span>
                      {!isSplitSelected && (
                        <span className="size-4 rounded-full bg-primary text-primary-foreground inline-flex items-center justify-center shrink-0">
                          <Check className="size-2.5" />
                        </span>
                      )}
                    </div>
                    <p className="mt-1 text-xs text-muted-foreground leading-relaxed">
                      Keeps everything in 1 notebook
                      {(!isSplitSelected || lastMergedSourceCount !== null) && (
                        <>
                          {" "}
                          (
                          <span className="tabular-nums">
                            {!isSplitSelected
                              ? plan.plannedSourceCount
                              : lastMergedSourceCount}{" "}
                            / {plan.sourceCap}
                          </span>{" "}
                          sources)
                        </>
                      )}
                      .
                    </p>
                  </button>

                  <button
                    type="button"
                    role="radio"
                    aria-checked={isSplitSelected}
                    data-testid="overflow-choice-split"
                    onClick={() => setOverflowStrategy("split_two_notebooks")}
                    className={cn(
                      "text-left rounded-lg border p-2.5 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                      TRANSITION_SURFACE,
                      isSplitSelected
                        ? "border-primary/50 bg-card shadow-2xs"
                        : "border-border bg-card/60 hover:bg-card",
                    )}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[13px] font-semibold text-foreground">
                        Split into 2 notebooks
                      </span>
                      {isSplitSelected && (
                        <span className="size-4 rounded-full bg-primary text-primary-foreground inline-flex items-center justify-center shrink-0">
                          <Check className="size-2.5" />
                        </span>
                      )}
                    </div>
                    <p className="mt-1 text-xs text-muted-foreground leading-relaxed">
                      {plan.splitPreview
                        ? `Part 1 (${plan.splitPreview.part1ModuleRange}) and Part 2 (${plan.splitPreview.part2ModuleRange}), separate PDFs.`
                        : "Splits evenly at the module midpoint keeping every PDF separate."}
                    </p>
                  </button>
                </div>
              </div>
            )}

            {/* 5. Quiet Delivery / Google Account Strip (no heavy warning box) */}
            {!oauthConfigured ? (
              <p
                data-testid="notebook-oauth-unconfigured-notice"
                className="text-[13px] text-muted-foreground px-0.5"
              >
                Want 1-click cloud upload? Configure Google OAuth in{" "}
                <button
                  type="button"
                  onClick={() => {
                    closeModal();
                    openSettings("integrations");
                  }}
                  className="font-medium text-primary hover:underline cursor-pointer"
                >
                  Settings
                </button>
                .
              </p>
            ) : !googleConnected ? (
              <div
                data-testid="notebook-inline-signin-bar"
                className="flex flex-wrap items-center justify-between gap-2.5 rounded-lg bg-[var(--surface-sunken)]/55 px-3 py-2"
              >
                <p className="text-[13px] text-muted-foreground min-w-0 flex-1">
                  {authStatus?.account?.sessionExpired
                    ? "Your Google sign-in expired. Reconnect to upload."
                    : "Connect your personal Gmail account for 1-click upload."}
                </p>
                <Button
                  size="xs"
                  variant="outline"
                  data-testid="modal-google-connect-btn"
                  disabled={connectingGoogle}
                  onClick={() => void handleInlineConnectGoogle()}
                >
                  {connectingGoogle ? (
                    <RefreshCw className="size-3 animate-spin" />
                  ) : (
                    <ShieldCheck className="size-3" />
                  )}
                  {connectingGoogle
                    ? "Signing in..."
                    : "Connect Google account"}
                </Button>
              </div>
            ) : (
              <div className="flex items-center gap-2 text-[13px] text-muted-foreground px-0.5">
                <span
                  aria-hidden="true"
                  className="size-2 rounded-full bg-[var(--status-success)] shrink-0"
                />
                <span className="truncate">
                  Uploading to{" "}
                  <span className="font-medium text-foreground">
                    {authStatus?.account?.email}
                  </span>
                </span>
              </div>
            )}

            {/* Inline Auth / Export Error Banner */}
            {authError && (
              <div
                role="alert"
                className="rounded-xl border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] px-3.5 py-2.5 flex flex-wrap items-start justify-between gap-3"
              >
                <div className="flex items-start gap-2 min-w-0 flex-1">
                  <AlertTriangle className="size-4 shrink-0 text-[var(--status-warning)] mt-0.5" />
                  <p className="text-[13px] text-foreground leading-relaxed">
                    {authError.message}
                  </p>
                </div>
                {authError.showOpenWebAction && (
                  <Button
                    size="xs"
                    variant="outline"
                    onClick={() =>
                      void openExternalUrl("https://notebook.google.com")
                    }
                  >
                    <ExternalLink className="size-3" />
                    Open notebook.google.com
                  </Button>
                )}
              </div>
            )}
          </div>
        )}

        {/* Footer */}
        <DialogFooter className="px-6 py-3.5 border-t border-border/60 bg-card shrink-0 flex flex-wrap items-center justify-between gap-2 sm:justify-between">
          {isAppendMode ? (
            <>
              <div className="text-xs text-muted-foreground">
                {appendPlan?.scopeChanged ? "Scope will update to match" : null}
              </div>
              <div className="flex items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={closeModal}
                >
                  Cancel
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="default"
                  data-testid="notebook-append-submit-btn"
                  disabled={
                    appendLoading ||
                    appendRefreshing ||
                    Boolean(appendError) ||
                    submitting ||
                    !appendPlan ||
                    appendTotalSelected === 0 ||
                    appendExceedsCap
                  }
                  onClick={() => void handleStartAppend()}
                >
                  {submitting ? (
                    <Loader2 className="size-3.5 animate-spin" />
                  ) : (
                    <Plus className="size-3.5" />
                  )}
                  {appendTotalSelected === 1
                    ? "Add 1 Source"
                    : `Add ${appendTotalSelected} Sources`}
                </Button>
              </div>
            </>
          ) : !oauthConfigured ? (
            <>
              <div />
              <div className="flex items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={closeModal}
                >
                  Cancel
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="default"
                  data-testid="notebook-export-local-btn"
                  disabled={!canSaveLocal}
                  onClick={() => void handleStartCreateExport("local_pack")}
                >
                  {submitting ? (
                    <Loader2 className="size-3.5 animate-spin" />
                  ) : (
                    <FolderDown className="size-3.5" />
                  )}
                  Save Pack to Folder...
                </Button>
              </div>
            </>
          ) : (
            <>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                data-testid="notebook-export-local-btn"
                disabled={!canSaveLocal}
                onClick={() => void handleStartCreateExport("local_pack")}
              >
                <FolderDown className="size-3.5" />
                Save Pack to Folder...
              </Button>

              <div className="flex items-center justify-end gap-2 w-full sm:w-auto">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={closeModal}
                >
                  Cancel
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="default"
                  data-testid="notebook-create-api-btn"
                  disabled={!canCreateApi}
                  onClick={() => void handleStartCreateExport("gemini_api")}
                >
                  {submitting ? (
                    <Loader2 className="size-3.5 animate-spin" />
                  ) : (
                    <BookMarked className="size-3.5" />
                  )}
                  {isSplitSelected
                    ? "Create 2 Notebooks"
                    : "Create in Gemini Notebook"}
                </Button>
              </div>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
