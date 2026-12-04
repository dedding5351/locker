import { create } from "zustand";
import type {
  LibraryItem,
  SubmissionAttachmentDto,
  TermDisplayStyle,
  ThemePreference,
} from "../lib/types";

export type ActiveView =
  "home" | "course" | "my_work" | "all_readings" | "sync" | "settings";

export type CourseTab =
  "overview" | "modules" | "readings" | "my_work" | "posts";

export type SettingsTab =
  "accounts" | "integrations" | "vault" | "sync" | "appearance" | "updates";

export type AccentPreset = "cobalt" | "indigo" | "forest" | "slate";

export type SearchKindPreset =
  "all" | "files" | "pages" | "articles" | "my_work" | "posts";

export type ArchiveViewMode = "ledger" | "cards";

const ACCENT_STORAGE_KEY = "locker:accent-preset";
const RECENT_OPENED_STORAGE_KEY = "locker:recent-opened";
const ARCHIVE_VIEW_MODE_STORAGE_KEY = "locker:archive-view-mode";
const LAUNCH_ANIMATION_STORAGE_KEY = "locker:launch-animation-enabled";
const RESOLVED_THEME_STORAGE_KEY = "locker:resolved-theme";
const MAX_RECENT_OPENED = 4;

const VALID_ACCENT_PRESETS = new Set<AccentPreset>([
  "cobalt",
  "indigo",
  "forest",
  "slate",
]);

const VALID_ARCHIVE_VIEW_MODES = new Set<ArchiveViewMode>(["ledger", "cards"]);

const VALID_INSPECTOR_KINDS = new Set<InspectorTarget["kind"]>([
  "page",
  "linked_resource",
  "library_item",
  "assignment",
  "post",
  "submission_attachment",
]);

function readStoredAccentPreset(): AccentPreset {
  if (typeof window === "undefined") return "cobalt";
  try {
    const raw = window.localStorage?.getItem(ACCENT_STORAGE_KEY);
    if (raw && VALID_ACCENT_PRESETS.has(raw as AccentPreset)) {
      return raw as AccentPreset;
    }
  } catch {
    // Ignore storage access errors in restricted/jsdom contexts
  }
  return "cobalt";
}

export function applyAccentToDocument(preset: AccentPreset): AccentPreset {
  const safePreset: AccentPreset = VALID_ACCENT_PRESETS.has(preset)
    ? preset
    : "cobalt";
  if (typeof document !== "undefined") {
    document.documentElement.dataset.accent = safePreset;
  }
  if (typeof window !== "undefined") {
    try {
      window.localStorage?.setItem(ACCENT_STORAGE_KEY, safePreset);
    } catch {
      // Ignore storage access errors in restricted/jsdom contexts
    }
  }
  return safePreset;
}

export type InspectorTarget =
  | { kind: "page"; pageId: string; courseId: number; title?: string }
  | {
      kind: "linked_resource";
      resourceId: string;
      courseId: number;
      title?: string;
    }
  | { kind: "library_item"; item: LibraryItem; title?: string }
  | {
      kind: "assignment";
      assignmentId: number;
      courseId: number;
      title?: string;
    }
  | { kind: "post"; postId: number; courseId: number; title?: string }
  | {
      kind: "submission_attachment";
      attachment: SubmissionAttachmentDto;
      courseId: number;
      title?: string;
    };

export interface RecentOpenedMeta {
  courseId?: number;
  institutionId?: string;
  courseCode?: string;
  title?: string;
  /** Human sentence-case label: "Page" | "PDF" | "Reading" | "Assignment" | "Discussion" | "Submission" */
  kindLabel?: string;
}

export interface RecentOpenedEntry {
  /** Deterministic deduplication key, e.g. "page::101::101:week-4" or "assignment::101::1001" */
  key: string;
  target: InspectorTarget;
  courseId: number;
  institutionId: string | null;
  courseCode: string | null;
  title: string;
  kindLabel: string;
  openedAt: string; // ISO 8601 timestamp
}

function recentKey(target: InspectorTarget): string {
  switch (target.kind) {
    case "page":
      return `page::${target.courseId}::${target.pageId}`;
    case "linked_resource":
      return `linked_resource::${target.courseId}::${target.resourceId}`;
    case "library_item":
      return `library_item::${target.item.courseId}::${target.item.id}`;
    case "assignment":
      return `assignment::${target.courseId}::${target.assignmentId}`;
    case "post":
      return `post::${target.courseId}::${target.postId}`;
    case "submission_attachment":
      return `submission_attachment::${target.courseId}::${target.attachment.id}`;
  }
}

function inferRecentEntryDefaults(target: InspectorTarget): {
  courseId: number;
  explicitTitle: string | null;
  fallbackTitle: string;
  kindLabel: string;
} {
  switch (target.kind) {
    case "page":
      return {
        courseId: target.courseId,
        explicitTitle: target.title?.trim() || null,
        fallbackTitle: "Course page",
        kindLabel: "Page",
      };
    case "linked_resource":
      return {
        courseId: target.courseId,
        explicitTitle: target.title?.trim() || null,
        fallbackTitle: "Archived reading",
        kindLabel: "Reading",
      };
    case "library_item":
      return {
        courseId: target.item.courseId,
        explicitTitle:
          target.title?.trim() || target.item.title?.trim() || null,
        fallbackTitle: "Course file",
        kindLabel:
          target.item.category === "pdfs"
            ? "PDF"
            : target.item.category === "slides"
              ? "Slides"
              : target.item.category === "images_media"
                ? "Media"
                : "File",
      };
    case "assignment":
      return {
        courseId: target.courseId,
        explicitTitle: target.title?.trim() || null,
        fallbackTitle: "Assignment",
        kindLabel: "My work",
      };
    case "post":
      return {
        courseId: target.courseId,
        explicitTitle: target.title?.trim() || null,
        fallbackTitle: "Discussion",
        kindLabel: "Post",
      };
    case "submission_attachment":
      return {
        courseId: target.courseId,
        explicitTitle:
          target.title?.trim() || target.attachment.displayName?.trim() || null,
        fallbackTitle: "Submission",
        kindLabel: "Submission",
      };
  }
}

function isValidRecentOpenedEntry(value: unknown): value is RecentOpenedEntry {
  if (!value || typeof value !== "object") return false;
  const candidate = value as Record<string, unknown>;
  if (typeof candidate.key !== "string" || candidate.key.length === 0)
    return false;
  if (
    typeof candidate.courseId !== "number" ||
    !Number.isFinite(candidate.courseId)
  ) {
    return false;
  }
  if (typeof candidate.title !== "string" || candidate.title.length === 0)
    return false;
  if (
    typeof candidate.kindLabel !== "string" ||
    candidate.kindLabel.length === 0
  ) {
    return false;
  }
  if (
    typeof candidate.openedAt !== "string" ||
    candidate.openedAt.length === 0
  ) {
    return false;
  }
  const target = candidate.target as Record<string, unknown> | null | undefined;
  if (!target || typeof target !== "object") return false;
  if (
    typeof target.kind !== "string" ||
    !VALID_INSPECTOR_KINDS.has(target.kind as InspectorTarget["kind"])
  ) {
    return false;
  }
  return true;
}

export function readStoredRecentOpened(): RecentOpenedEntry[] {
  if (typeof window === "undefined") return [];
  try {
    const raw = window.localStorage?.getItem(RECENT_OPENED_STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(isValidRecentOpenedEntry)
      .slice(0, MAX_RECENT_OPENED)
      .map((entry) => ({
        ...entry,
        institutionId: entry.institutionId ?? null,
        courseCode: entry.courseCode ?? null,
      }));
  } catch {
    return [];
  }
}

function writeStoredRecentOpened(entries: RecentOpenedEntry[]): void {
  if (typeof window === "undefined") return;
  try {
    if (entries.length === 0) {
      window.localStorage?.removeItem(RECENT_OPENED_STORAGE_KEY);
    } else {
      window.localStorage?.setItem(
        RECENT_OPENED_STORAGE_KEY,
        JSON.stringify(entries),
      );
    }
  } catch {
    // Ignore storage access errors in restricted/jsdom contexts
  }
}

export function readStoredArchiveViewMode(): ArchiveViewMode {
  if (typeof window === "undefined") return "ledger";
  try {
    const raw = window.localStorage?.getItem(ARCHIVE_VIEW_MODE_STORAGE_KEY);
    if (raw && VALID_ARCHIVE_VIEW_MODES.has(raw as ArchiveViewMode)) {
      return raw as ArchiveViewMode;
    }
  } catch {
    // Ignore storage access errors in restricted/jsdom contexts
  }
  return "ledger";
}

function writeStoredArchiveViewMode(mode: ArchiveViewMode): ArchiveViewMode {
  const safeMode: ArchiveViewMode = VALID_ARCHIVE_VIEW_MODES.has(mode)
    ? mode
    : "ledger";
  if (typeof window !== "undefined") {
    try {
      window.localStorage?.setItem(ARCHIVE_VIEW_MODE_STORAGE_KEY, safeMode);
    } catch {
      // Ignore storage access errors in restricted/jsdom contexts
    }
  }
  return safeMode;
}

export function readStoredLaunchAnimationEnabled(): boolean {
  if (typeof window === "undefined") return true;
  try {
    const raw = window.localStorage?.getItem(LAUNCH_ANIMATION_STORAGE_KEY);
    if (raw === "false") return false;
    if (raw === "true") return true;
  } catch {
    // Ignore storage access errors in restricted/jsdom contexts
  }
  return true;
}

function writeStoredLaunchAnimationEnabled(enabled: boolean): boolean {
  if (typeof window !== "undefined") {
    try {
      window.localStorage?.setItem(
        LAUNCH_ANIMATION_STORAGE_KEY,
        enabled ? "true" : "false",
      );
    } catch {
      // Ignore storage access errors in restricted/jsdom contexts
    }
  }
  return enabled;
}

export function readStoredResolvedTheme(): "light" | "dark" | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage?.getItem(RESOLVED_THEME_STORAGE_KEY);
    if (raw === "light" || raw === "dark") {
      return raw;
    }
  } catch {
    // Ignore storage access errors in restricted/jsdom contexts
  }
  return null;
}

function clearStoredHomePreferences(): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage?.removeItem(RECENT_OPENED_STORAGE_KEY);
    window.localStorage?.removeItem(ARCHIVE_VIEW_MODE_STORAGE_KEY);
    window.localStorage?.removeItem(LAUNCH_ANIMATION_STORAGE_KEY);
    window.localStorage?.removeItem(RESOLVED_THEME_STORAGE_KEY);
  } catch {
    // Ignore storage access errors in restricted/jsdom contexts
  }
}

function upsertRecentOpened(
  current: RecentOpenedEntry[],
  target: InspectorTarget,
  meta?: RecentOpenedMeta,
): RecentOpenedEntry[] {
  const key = recentKey(target);
  const existing = current.find((entry) => entry.key === key);
  const inferred = inferRecentEntryDefaults(target);

  const entry: RecentOpenedEntry = {
    key,
    target,
    courseId: meta?.courseId ?? inferred.courseId,
    institutionId: meta?.institutionId ?? existing?.institutionId ?? null,
    courseCode: meta?.courseCode ?? existing?.courseCode ?? null,
    title:
      meta?.title?.trim() ||
      inferred.explicitTitle ||
      existing?.title ||
      inferred.fallbackTitle,
    kindLabel:
      meta?.kindLabel?.trim() || existing?.kindLabel || inferred.kindLabel,
    openedAt: new Date().toISOString(),
  };

  const next = [entry, ...current.filter((item) => item.key !== key)].slice(
    0,
    MAX_RECENT_OPENED,
  );
  writeStoredRecentOpened(next);
  return next;
}

export interface ToastMessage {
  id: number;
  text: string;
  tone?: "info" | "success" | "warning" | "error";
}

export interface AddCoursesModalState {
  open: boolean;
  accountId: string | null;
}

export interface ExternalMappingModalState {
  open: boolean;
  accountId: string | null;
}

export interface AddAccountModalState {
  open: boolean;
  mode: "add" | "reconnect";
  accountId: string | null;
  defaultBaseUrl: string | null;
  defaultMethod: "sso" | "pat";
  returnToAddCourses: boolean;
  openedFromAddCourses: boolean;
  previousCoursesAccountId: string | null;
}

export interface OpenAddAccountOptions {
  mode?: "add" | "reconnect";
  accountId?: string | null;
  defaultBaseUrl?: string | null;
  defaultMethod?: "sso" | "pat";
  returnToAddCourses?: boolean;
  previousCoursesAccountId?: string | null;
}

export function resolveEffectiveTheme(
  theme: ThemePreference,
): "light" | "dark" {
  if (theme === "light" || theme === "dark") return theme;
  if (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
  ) {
    return "dark";
  }
  return "light";
}

export function applyThemeToDocument(theme: ThemePreference): "light" | "dark" {
  const effective = resolveEffectiveTheme(theme);
  if (typeof document !== "undefined") {
    const root = document.documentElement;
    root.dataset.theme = effective;
    if (effective === "dark") {
      root.classList.add("dark");
    } else {
      root.classList.remove("dark");
    }
  }
  if (typeof window !== "undefined") {
    try {
      window.localStorage?.setItem(RESOLVED_THEME_STORAGE_KEY, effective);
    } catch {
      // Ignore storage access errors in restricted/jsdom contexts
    }
  }
  return effective;
}

/**
 * Synchronously applies the cached resolved theme and accent preset to `<html>`
 * prior to React mount so returning sessions render with zero light/dark flash
 * even when the launch animation is disabled.
 */
export function applyCachedAppearanceToDocument(): void {
  const cachedTheme = readStoredResolvedTheme();
  applyThemeToDocument(cachedTheme ?? "system");
  applyAccentToDocument(readStoredAccentPreset());
}

export interface UiStoreState {
  activeView: ActiveView;
  activeCourseId: number | null;
  activeCourseTab: CourseTab;
  activeSettingsTab: SettingsTab;
  inspectorStack: InspectorTarget[];
  inspectorWidth: number;
  inspectorExpanded: boolean;
  leftRailCollapsed: boolean;
  mobileNavOpen: boolean;
  appShellMounted: boolean;
  selectedInstitutionId: string;
  commandPaletteOpen: boolean;
  commandPalettePreset: SearchKindPreset;
  recentOpened: RecentOpenedEntry[];
  archiveViewMode: ArchiveViewMode;
  syncDrawerOpen: boolean;
  addCoursesModal: AddCoursesModalState;
  addAccountModal: AddAccountModalState;
  externalMappingModal: ExternalMappingModalState;
  theme: ThemePreference;
  accentPreset: AccentPreset;
  termDisplayStyle: TermDisplayStyle;
  launchAnimationEnabled: boolean;
  launchReplayCounter: number;
  launchFlightPending: boolean;
  toast: ToastMessage | null;

  setActiveView: (view: ActiveView) => void;
  openCourse: (courseId: number, tab?: CourseTab) => void;
  setActiveCourseTab: (tab: CourseTab) => void;
  openSettings: (tab?: SettingsTab) => void;
  setActiveSettingsTab: (tab: SettingsTab) => void;

  openInspector: (
    target: InspectorTarget,
    options?: { expanded?: boolean; meta?: RecentOpenedMeta },
  ) => void;
  pushInspector: (target: InspectorTarget, meta?: RecentOpenedMeta) => void;
  recordRecentOpened: (
    target: InspectorTarget,
    meta?: RecentOpenedMeta,
  ) => void;
  clearRecentOpened: () => void;
  pruneRecentOpened: (validCourseIds: ReadonlySet<number>) => void;
  setArchiveViewMode: (mode: ArchiveViewMode) => void;
  popInspector: () => void;
  closeInspector: () => void;
  setInspectorWidth: (width: number) => void;
  toggleInspectorExpanded: () => void;

  toggleLeftRail: () => void;
  setLeftRailCollapsed: (collapsed: boolean) => void;
  setMobileNavOpen: (open: boolean) => void;
  setAppShellMounted: (mounted: boolean) => void;
  setSelectedInstitutionId: (institutionId: string) => void;
  openCommandPalette: (preset?: SearchKindPreset) => void;
  setCommandPaletteOpen: (open: boolean) => void;
  setSyncDrawerOpen: (open: boolean) => void;

  openAddCoursesModal: (accountId?: string | null) => void;
  closeAddCoursesModal: () => void;
  openAddAccountModal: (options?: OpenAddAccountOptions) => void;
  closeAddAccountModal: () => void;
  cancelAddAccountModal: () => void;
  openExternalMappingModal: (accountId?: string | null) => void;
  closeExternalMappingModal: () => void;

  setTheme: (theme: ThemePreference) => void;
  cycleTheme: () => ThemePreference;
  setAccentPreset: (preset: AccentPreset) => void;
  setTermDisplayStyle: (style: TermDisplayStyle) => void;
  setLaunchAnimationEnabled: (enabled: boolean) => void;
  triggerLaunchReplay: () => void;
  setLaunchFlightPending: (pending: boolean) => void;

  showToast: (text: string, tone?: ToastMessage["tone"]) => void;
  clearToast: () => void;
  reset: () => void;
}

const INITIAL_ADD_COURSES_MODAL: AddCoursesModalState = {
  open: false,
  accountId: null,
};

const INITIAL_EXTERNAL_MAPPING_MODAL: ExternalMappingModalState = {
  open: false,
  accountId: null,
};

const INITIAL_ADD_ACCOUNT_MODAL: AddAccountModalState = {
  open: false,
  mode: "add",
  accountId: null,
  defaultBaseUrl: null,
  defaultMethod: "sso",
  returnToAddCourses: true,
  openedFromAddCourses: false,
  previousCoursesAccountId: null,
};

const INITIAL_UI_STATE = {
  activeView: "home" as ActiveView,
  activeCourseId: null as number | null,
  activeCourseTab: "overview" as CourseTab,
  activeSettingsTab: "accounts" as SettingsTab,
  inspectorStack: [] as InspectorTarget[],
  inspectorWidth: 560,
  inspectorExpanded: false,
  leftRailCollapsed: false,
  mobileNavOpen: false,
  appShellMounted: false,
  selectedInstitutionId: "all",
  commandPaletteOpen: false,
  commandPalettePreset: "all" as SearchKindPreset,
  recentOpened: [] as RecentOpenedEntry[],
  archiveViewMode: "ledger" as ArchiveViewMode,
  syncDrawerOpen: false,
  addCoursesModal: { ...INITIAL_ADD_COURSES_MODAL },
  addAccountModal: { ...INITIAL_ADD_ACCOUNT_MODAL },
  externalMappingModal: { ...INITIAL_EXTERNAL_MAPPING_MODAL },
  theme: "system" as ThemePreference,
  accentPreset: "cobalt" as AccentPreset,
  termDisplayStyle: "season_year" as TermDisplayStyle,
  launchAnimationEnabled: true,
  launchReplayCounter: 0,
  launchFlightPending: false,
  toast: null as ToastMessage | null,
};

let toastCounter = 0;

export const useUiStore = create<UiStoreState>((set, get) => ({
  ...INITIAL_UI_STATE,
  accentPreset: readStoredAccentPreset(),
  recentOpened: readStoredRecentOpened(),
  archiveViewMode: readStoredArchiveViewMode(),
  launchAnimationEnabled: readStoredLaunchAnimationEnabled(),

  setActiveView: (view) =>
    set({
      activeView: view,
      ...(view !== "course" ? { inspectorExpanded: false } : {}),
    }),

  openCourse: (courseId, tab = "overview") =>
    set((s) => {
      const switchingCourse =
        s.activeCourseId !== null && s.activeCourseId !== courseId;
      const topTarget = s.inspectorStack[s.inspectorStack.length - 1];
      const topCourseId =
        topTarget?.kind === "library_item"
          ? topTarget.item.courseId
          : topTarget?.courseId;
      const inspectorBelongsToOtherCourse =
        topTarget != null && topCourseId !== courseId;
      return {
        activeView: "course",
        activeCourseId: courseId,
        activeCourseTab: tab,
        inspectorExpanded: false,
        ...(switchingCourse || inspectorBelongsToOtherCourse
          ? { inspectorStack: [] }
          : {}),
      };
    }),

  setActiveCourseTab: (tab) => set({ activeCourseTab: tab }),

  openSettings: (tab) =>
    set((s) => ({
      activeView: "settings",
      inspectorExpanded: false,
      activeSettingsTab: tab ?? s.activeSettingsTab,
    })),

  setActiveSettingsTab: (tab) => set({ activeSettingsTab: tab }),

  openInspector: (target, options) =>
    set((s) => ({
      inspectorStack: [target],
      inspectorExpanded: options?.expanded ?? target.kind === "assignment",
      recentOpened: upsertRecentOpened(s.recentOpened, target, options?.meta),
    })),

  pushInspector: (target, meta) =>
    set((s) => ({
      inspectorStack: [...s.inspectorStack, target],
      recentOpened: upsertRecentOpened(s.recentOpened, target, meta),
    })),

  recordRecentOpened: (target, meta) =>
    set((s) => ({
      recentOpened: upsertRecentOpened(s.recentOpened, target, meta),
    })),

  clearRecentOpened: () => {
    writeStoredRecentOpened([]);
    set({ recentOpened: [] });
  },

  pruneRecentOpened: (validCourseIds) =>
    set((s) => {
      const next = s.recentOpened.filter((entry) =>
        validCourseIds.has(entry.courseId),
      );
      if (next.length === s.recentOpened.length) {
        return s;
      }
      writeStoredRecentOpened(next);
      return { recentOpened: next };
    }),

  setArchiveViewMode: (mode) => {
    const applied = writeStoredArchiveViewMode(mode);
    set({ archiveViewMode: applied });
  },

  popInspector: () =>
    set((s) => {
      const next = s.inspectorStack.slice(0, -1);
      return {
        inspectorStack: next,
        inspectorExpanded: next.length === 0 ? false : s.inspectorExpanded,
      };
    }),

  closeInspector: () =>
    set({
      inspectorStack: [],
      inspectorExpanded: false,
    }),

  setInspectorWidth: (width) =>
    set({
      inspectorWidth: Math.min(960, Math.max(360, Math.round(width))),
    }),

  toggleInspectorExpanded: () =>
    set((s) => ({ inspectorExpanded: !s.inspectorExpanded })),

  toggleLeftRail: () =>
    set((s) => ({ leftRailCollapsed: !s.leftRailCollapsed })),

  setLeftRailCollapsed: (collapsed) => set({ leftRailCollapsed: collapsed }),

  setMobileNavOpen: (open) => set({ mobileNavOpen: open }),

  setAppShellMounted: (mounted) => set({ appShellMounted: mounted }),

  setSelectedInstitutionId: (institutionId) =>
    set({ selectedInstitutionId: institutionId }),

  openCommandPalette: (preset = "all") =>
    set({
      commandPaletteOpen: true,
      commandPalettePreset: preset ?? "all",
    }),

  setCommandPaletteOpen: (open) =>
    set({
      commandPaletteOpen: open,
      commandPalettePreset: "all",
    }),

  setSyncDrawerOpen: (open) => set({ syncDrawerOpen: open }),

  openAddCoursesModal: (accountId = null) =>
    set({
      commandPaletteOpen: false,
      commandPalettePreset: "all",
      addAccountModal: { ...INITIAL_ADD_ACCOUNT_MODAL },
      addCoursesModal: { open: true, accountId },
    }),

  closeAddCoursesModal: () =>
    set({ addCoursesModal: { ...INITIAL_ADD_COURSES_MODAL } }),

  openAddAccountModal: (options) => {
    const mode = options?.mode ?? "add";
    const currentCoursesModal = get().addCoursesModal;
    const openedFromAddCourses = currentCoursesModal.open === true;
    const previousCoursesAccountId = openedFromAddCourses
      ? (options?.previousCoursesAccountId ?? currentCoursesModal.accountId)
      : null;
    set({
      commandPaletteOpen: false,
      commandPalettePreset: "all",
      addCoursesModal: { ...INITIAL_ADD_COURSES_MODAL },
      addAccountModal: {
        open: true,
        mode,
        accountId: options?.accountId ?? null,
        defaultBaseUrl: options?.defaultBaseUrl ?? null,
        defaultMethod: options?.defaultMethod ?? "sso",
        returnToAddCourses: options?.returnToAddCourses ?? mode === "add",
        openedFromAddCourses,
        previousCoursesAccountId,
      },
    });
  },

  closeAddAccountModal: () =>
    set({ addAccountModal: { ...INITIAL_ADD_ACCOUNT_MODAL } }),

  cancelAddAccountModal: () => {
    const { addAccountModal } = get();
    if (
      addAccountModal.returnToAddCourses &&
      addAccountModal.openedFromAddCourses
    ) {
      set({
        addAccountModal: { ...INITIAL_ADD_ACCOUNT_MODAL },
        addCoursesModal: {
          open: true,
          accountId: addAccountModal.previousCoursesAccountId,
        },
      });
    } else {
      set({ addAccountModal: { ...INITIAL_ADD_ACCOUNT_MODAL } });
    }
  },

  openExternalMappingModal: (accountId = null) =>
    set({
      commandPaletteOpen: false,
      commandPalettePreset: "all",
      externalMappingModal: { open: true, accountId },
    }),

  closeExternalMappingModal: () =>
    set({ externalMappingModal: { ...INITIAL_EXTERNAL_MAPPING_MODAL } }),

  setTheme: (theme) => {
    applyThemeToDocument(theme);
    set({ theme });
  },

  cycleTheme: () => {
    const current = get().theme;
    const effective = resolveEffectiveTheme(current);
    const next: ThemePreference = effective === "dark" ? "light" : "dark";
    applyThemeToDocument(next);
    set({ theme: next });
    return next;
  },

  setAccentPreset: (preset) => {
    const applied = applyAccentToDocument(preset);
    set({ accentPreset: applied });
  },

  setTermDisplayStyle: (termDisplayStyle) => set({ termDisplayStyle }),

  setLaunchAnimationEnabled: (enabled) => {
    const persisted = writeStoredLaunchAnimationEnabled(enabled);
    set({ launchAnimationEnabled: persisted });
  },

  triggerLaunchReplay: () =>
    set((s) => ({ launchReplayCounter: s.launchReplayCounter + 1 })),

  setLaunchFlightPending: (launchFlightPending) => set({ launchFlightPending }),

  showToast: (text, tone = "info") => {
    toastCounter += 1;
    set({ toast: { id: toastCounter, text, tone } });
  },

  clearToast: () => set({ toast: null }),

  reset: () => {
    clearStoredHomePreferences();
    set({
      ...INITIAL_UI_STATE,
      addCoursesModal: { ...INITIAL_ADD_COURSES_MODAL },
      addAccountModal: { ...INITIAL_ADD_ACCOUNT_MODAL },
      externalMappingModal: { ...INITIAL_EXTERNAL_MAPPING_MODAL },
    });
  },
}));
