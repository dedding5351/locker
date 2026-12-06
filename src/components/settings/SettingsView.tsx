import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type CSSProperties,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowRight,
  Building2,
  Check,
  CheckCircle2,
  FolderOpen,
  FolderTree,
  Info,
  Monitor,
  Moon,
  Palette,
  Play,
  Plug,
  RefreshCw,
  Sun,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError, pickDirectory } from "../../lib/ipc";
import { PRESET_TEMPLATES } from "../../lib/vault-presets";
import { validateCustomVaultTemplate } from "../../lib/validation";
import { formatRelativeTime } from "../../lib/aurora";
import { fileManagerName, revealInFileManagerLabel } from "../../lib/platform";
import { formatUpcomingRelativeTime } from "../../lib/format";
import type {
  AutoDiscoverMode,
  AutoSyncCadence,
  LayoutPreset,
  LayoutPreviewNode,
  ReorganizePlan,
  TermDisplayStyle,
  ThemePreference,
  VaultSettingsPatch,
} from "../../lib/types";
import {
  buildTermDateLookup,
  formatCourseTerm,
  formatTermName,
  TERM_DISPLAY_STYLE_OPTIONS,
} from "../../lib/term";
import { cn } from "@/lib/utils";
import { useSyncStore } from "../../stores/sync-store";
import { isActionableUpdate, useUpdateStore } from "../../stores/update-store";
import {
  resolveEffectiveTheme,
  useUiStore,
  type AccentPreset,
  type SettingsTab,
} from "../../stores/ui-store";
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Label,
  Skeleton,
  Slider,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "../ui";
import { VaultLayoutTree } from "./VaultLayoutTree";
import { CanvasAccountsSection } from "../accounts/CanvasAccountsSection";
import { ExternalPlatformsSection } from "../accounts/ExternalPlatformsSection";
import { GeminiNotebookSection } from "../accounts/GeminiNotebookSection";
import { UpdatesSettingsSection } from "../updates";

const PRESETS: Array<{ id: LayoutPreset; title: string; desc: string }> = [
  {
    id: "term_course_category",
    title: "Term → Course → Category",
    desc: "Default semester + content type hierarchy",
  },
  {
    id: "course_module",
    title: "Course → Module",
    desc: "Organized around weekly instructional modules",
  },
  {
    id: "term_course_flat",
    title: "Term → Course (Flat)",
    desc: "Shallow flat folder inside each class",
  },
  {
    id: "custom",
    title: "Custom Template",
    desc: "Define your own path tokens",
  },
];

const TRANSITION_SURFACE =
  "transition-[background-color,border-color,box-shadow,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]";

const ACCENT_OPTIONS: Array<{
  id: AccentPreset;
  label: string;
  /** Swatch colors mirror the light/dark `--primary` of each preset in tokens.css. */
  light: string;
  dark: string;
}> = [
  { id: "cobalt", label: "Cobalt Ink", light: "#2b4acb", dark: "#7b9cff" },
  { id: "indigo", label: "Iris Violet", light: "#4f46e5", dark: "#9b95ff" },
  { id: "forest", label: "Botanical Pine", light: "#16654e", dark: "#56d4ad" },
  { id: "slate", label: "Graphite Ink", light: "#202636", dark: "#d5ddf0" },
];

type AutoSaveStatus = "idle" | "saving" | "saved" | "error";

const AUTO_SYNC_CADENCE_OPTIONS: Array<{
  id: Exclude<AutoSyncCadence, "off">;
  label: string;
}> = [
  { id: "on_launch", label: "On launch" },
  { id: "every_6_hours", label: "Every 6 hours" },
  { id: "every_12_hours", label: "Every 12 hours" },
  { id: "daily", label: "Daily" },
];

const AUTO_DISCOVER_OPTIONS: Array<{
  id: AutoDiscoverMode;
  label: string;
  desc: string;
}> = [
  { id: "off", label: "Off", desc: "Add courses manually" },
  { id: "notify", label: "Notify me", desc: "Prompt when new courses appear" },
  {
    id: "auto_add_active",
    label: "Auto-add active",
    desc: "Archive new active courses automatically",
  },
];

const TOKENS = [
  "{institution}",
  "{term}",
  "{term_year}",
  "{course_code}",
  "{course_name}",
  "{category}",
  "{module}",
];

const SETTINGS_TABS: Array<{
  id: SettingsTab;
  label: string;
  icon: ComponentType<{ className?: string }>;
}> = [
  { id: "accounts", label: "Accounts", icon: Building2 },
  { id: "integrations", label: "Integrations", icon: Plug },
  { id: "vault", label: "Vault & Layout", icon: FolderTree },
  { id: "sync", label: "Sync & Readings", icon: RefreshCw },
  { id: "appearance", label: "Appearance", icon: Palette },
  { id: "updates", label: "About & Updates", icon: Info },
];

export function SettingsView() {
  const queryClient = useQueryClient();
  const activeTab = useUiStore((s) => s.activeSettingsTab);
  const setActiveTab = useUiStore((s) => s.setActiveSettingsTab);
  const theme = useUiStore((s) => s.theme);
  const setTheme = useUiStore((s) => s.setTheme);
  const accentPreset = useUiStore((s) => s.accentPreset);
  const setAccentPreset = useUiStore((s) => s.setAccentPreset);
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const setTermDisplayStyle = useUiStore((s) => s.setTermDisplayStyle);
  const launchAnimationEnabled = useUiStore((s) => s.launchAnimationEnabled);
  const setLaunchAnimationEnabled = useUiStore(
    (s) => s.setLaunchAnimationEnabled,
  );
  const triggerLaunchReplay = useUiStore((s) => s.triggerLaunchReplay);
  const autoStatus = useSyncStore((s) => s.autoStatus);
  const refreshAutoStatus = useSyncStore((s) => s.refreshAutoStatus);
  const updateStatus = useUpdateStore((s) => s.status);
  const updateRelease = useUpdateStore((s) => s.release);
  const rootRef = useRef<HTMLDivElement | null>(null);

  const { data: settings, isLoading: settingsLoading } = useQuery({
    queryKey: ["vault-settings"],
    queryFn: () => ipc.vaultGetSettings(),
  });

  const { data: courses = [] } = useQuery({
    queryKey: ["courses"],
    queryFn: () => ipc.libraryListCourses(),
  });

  const [vaultRoot, setVaultRoot] = useState("");
  const [preset, setPreset] = useState<LayoutPreset>("term_course_category");
  const [customTemplate, setCustomTemplate] = useState(
    PRESET_TEMPLATES.term_course_category,
  );
  const [saveHtmlOnDisk, setSaveHtmlOnDisk] = useState(false);
  const [harvestPdfs, setHarvestPdfs] = useState(true);
  const [harvestArticles, setHarvestArticles] = useState(true);
  const [harvestCourseSitePdfs, setHarvestCourseSitePdfs] = useState(true);
  const [maxFileMb, setMaxFileMb] = useState(100);
  const [autoSyncEnabled, setAutoSyncEnabled] = useState(true);
  const [autoSyncCadence, setAutoSyncCadence] =
    useState<AutoSyncCadence>("daily");
  const [autoDiscoverCourses, setAutoDiscoverCourses] =
    useState<AutoDiscoverMode>("notify");
  const [autoSyncIncludeExternal, setAutoSyncIncludeExternal] = useState(true);
  const [autoSyncSaveStatus, setAutoSyncSaveStatus] =
    useState<AutoSaveStatus>("idle");
  const [checkingDiscovery, setCheckingDiscovery] = useState(false);

  const [previewNodes, setPreviewNodes] = useState<LayoutPreviewNode[]>([]);
  const [previewLoading, setPreviewLoading] = useState(false);

  const [reorgPlan, setReorgPlan] = useState<ReorganizePlan | null>(null);
  const [reorgBusy, setReorgBusy] = useState(false);
  const [harvesterStatus, setHarvesterStatus] =
    useState<AutoSaveStatus>("idle");
  const savedTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const autoSyncTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (savedTimerRef.current) clearTimeout(savedTimerRef.current);
      if (autoSyncTimerRef.current) clearTimeout(autoSyncTimerRef.current);
    },
    [],
  );

  useEffect(() => {
    const activeTrigger = rootRef.current?.querySelector<HTMLElement>(
      `[data-testid="settings-tab-${activeTab}"]`,
    );
    activeTrigger?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [activeTab]);

  useEffect(() => {
    if (!autoStatus) {
      void refreshAutoStatus();
    }
  }, [autoStatus, refreshAutoStatus]);

  useEffect(() => {
    if (settings?.vaultRoot != null) {
      setVaultRoot(settings.vaultRoot);
    }
  }, [settings?.vaultRoot]);

  useEffect(() => {
    if (settings?.layoutPreset != null) {
      setPreset(settings.layoutPreset);
    }
    if (settings?.layoutTemplate != null) {
      setCustomTemplate(settings.layoutTemplate);
    }
  }, [settings?.layoutPreset, settings?.layoutTemplate]);

  // Sync each harvester preference independently so an auto-save refetch for one
  // field never clobbers another field that is still mid-save.
  useEffect(() => {
    if (settings?.saveHtmlOnDisk != null) {
      setSaveHtmlOnDisk(settings.saveHtmlOnDisk);
    }
  }, [settings?.saveHtmlOnDisk]);

  useEffect(() => {
    if (settings?.harvestExternalPdfs != null) {
      setHarvestPdfs(settings.harvestExternalPdfs);
    }
  }, [settings?.harvestExternalPdfs]);

  useEffect(() => {
    if (settings?.harvestWebArticles != null) {
      setHarvestArticles(settings.harvestWebArticles);
    }
  }, [settings?.harvestWebArticles]);

  useEffect(() => {
    if (settings?.harvestCourseSitePdfs != null) {
      setHarvestCourseSitePdfs(settings.harvestCourseSitePdfs);
    }
  }, [settings?.harvestCourseSitePdfs]);

  useEffect(() => {
    if (settings?.maxExternalFileMb != null) {
      setMaxFileMb(settings.maxExternalFileMb);
    }
  }, [settings?.maxExternalFileMb]);

  useEffect(() => {
    if (settings?.autoSyncEnabled != null) {
      setAutoSyncEnabled(settings.autoSyncEnabled);
    }
  }, [settings?.autoSyncEnabled]);

  useEffect(() => {
    if (settings?.autoSyncCadence != null) {
      setAutoSyncCadence(settings.autoSyncCadence);
    }
  }, [settings?.autoSyncCadence]);

  useEffect(() => {
    if (settings?.autoDiscoverCourses != null) {
      setAutoDiscoverCourses(settings.autoDiscoverCourses);
    }
  }, [settings?.autoDiscoverCourses]);

  useEffect(() => {
    if (settings?.autoSyncIncludeExternal != null) {
      setAutoSyncIncludeExternal(settings.autoSyncIncludeExternal);
    }
  }, [settings?.autoSyncIncludeExternal]);

  const customTemplateError =
    preset === "custom" ? validateCustomVaultTemplate(customTemplate) : null;

  useEffect(() => {
    if (preset === "custom" && customTemplateError) {
      setPreviewNodes([]);
      setPreviewLoading(false);
      return;
    }
    let cancelled = false;
    setPreviewLoading(true);
    ipc
      .vaultPreviewLayout(
        preset,
        preset === "custom" ? customTemplate : undefined,
      )
      .then((nodes) => {
        if (!cancelled) setPreviewNodes(nodes);
      })
      .catch(() => {
        if (!cancelled) setPreviewNodes([]);
      })
      .finally(() => {
        if (!cancelled) setPreviewLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [preset, customTemplate, customTemplateError]);

  async function handleChooseVaultFolder() {
    const picked = await pickDirectory(vaultRoot);
    if (!picked) return;
    setVaultRoot(picked);
    await ipc.vaultUpdateSettings({ vaultRoot: picked });
    await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
    toast.success("Updated Vault folder location.");
  }

  async function handlePreviewReorganize() {
    if (preset === "custom" && customTemplateError) {
      toast.error(customTemplateError);
      return;
    }
    setReorgBusy(true);
    try {
      const plan = await ipc.vaultPlanReorganize(
        preset,
        preset === "custom" ? customTemplate.trim() : undefined,
      );
      setReorgPlan(plan);
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setReorgBusy(false);
    }
  }

  async function handleConfirmReorganize() {
    if (!reorgPlan) return;
    if (preset === "custom" && customTemplateError) {
      toast.error(customTemplateError);
      return;
    }
    setReorgBusy(true);
    try {
      const res = await ipc.vaultExecuteReorganize(
        preset,
        preset === "custom" ? customTemplate.trim() : undefined,
      );
      setReorgPlan(null);
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
      await queryClient.invalidateQueries({ queryKey: ["course-library"] });
      toast.success(
        `Reorganized ${res.movedFiles} files and updated ${res.rewrittenMarkdownFiles} Markdown links. Nothing was downloaded again.`,
      );
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setReorgBusy(false);
    }
  }

  /** Persist a single harvester preference immediately; `revert` restores local state on failure. */
  async function autoSaveHarvester(
    patch: VaultSettingsPatch,
    revert: () => void,
  ) {
    if (savedTimerRef.current) clearTimeout(savedTimerRef.current);
    setHarvesterStatus("saving");
    try {
      await ipc.vaultUpdateSettings(patch);
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
      setHarvesterStatus("saved");
      savedTimerRef.current = setTimeout(
        () => setHarvesterStatus("idle"),
        2000,
      );
    } catch (err) {
      revert();
      setHarvesterStatus("error");
      toast.error(normalizeIpcError(err).message);
    }
  }

  /** Persist an automatic sync or discovery preference immediately. */
  async function autoSaveSyncSchedule(
    patch: VaultSettingsPatch,
    revert: () => void,
  ) {
    if (autoSyncTimerRef.current) clearTimeout(autoSyncTimerRef.current);
    setAutoSyncSaveStatus("saving");
    try {
      await ipc.vaultUpdateSettings(patch);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["vault-settings"] }),
        refreshAutoStatus(),
      ]);
      setAutoSyncSaveStatus("saved");
      autoSyncTimerRef.current = setTimeout(
        () => setAutoSyncSaveStatus("idle"),
        2000,
      );
    } catch (err) {
      revert();
      setAutoSyncSaveStatus("error");
      toast.error(normalizeIpcError(err).message);
    }
  }

  async function handleCheckNewCoursesNow() {
    setCheckingDiscovery(true);
    try {
      const next = await ipc.syncCheckNewCourses();
      await refreshAutoStatus();
      if (next.discoveredCourses.length > 0) {
        toast.success(
          `Found ${next.discoveredCourses.length} new active ${next.discoveredCourses.length === 1 ? "course" : "courses"} on Canvas.`,
        );
      } else {
        toast.info("No new active courses found on Canvas.");
      }
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setCheckingDiscovery(false);
    }
  }

  async function handleThemeChange(next: ThemePreference) {
    const prev = theme;
    setTheme(next);
    try {
      window.localStorage?.setItem("locker:theme", next);
    } catch {
      // Ignore storage access errors in restricted contexts
    }
    try {
      await ipc.vaultUpdateSettings({ theme: next });
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
    } catch (err) {
      setTheme(prev);
      try {
        window.localStorage?.setItem("locker:theme", prev);
      } catch {
        // Ignore storage access errors in restricted contexts
      }
      toast.error(normalizeIpcError(err).message);
    }
  }

  async function handleTermDisplayStyleChange(next: TermDisplayStyle) {
    const prev = termDisplayStyle;
    setTermDisplayStyle(next);
    try {
      await ipc.vaultUpdateSettings({ termDisplayStyle: next });
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
    } catch (err) {
      setTermDisplayStyle(prev);
      toast.error(normalizeIpcError(err).message);
    }
  }

  const termPreviewExamples = useMemo(() => {
    const seen = new Set<string>();
    const examples: Array<{ raw: string; formatted: string }> = [];
    if (courses.length > 0) {
      const dateLookup = buildTermDateLookup(courses);
      for (const c of courses) {
        const raw = (c.termName || "Undated").trim() || "Undated";
        if (seen.has(raw)) continue;
        seen.add(raw);
        examples.push({
          raw,
          formatted: formatCourseTerm(c, termDisplayStyle, dateLookup(c)),
        });
        if (examples.length >= 4) break;
      }
      return examples;
    }
    for (const raw of ["2026.04", "2026 Fall", "SP26"]) {
      examples.push({
        raw,
        formatted: formatTermName(raw, termDisplayStyle),
      });
    }
    return examples;
  }, [courses, termDisplayStyle]);

  if (settingsLoading) {
    return (
      <div className="px-5 @xl:px-6 @4xl:px-8 py-4 max-w-5xl mx-auto space-y-5">
        <Skeleton className="h-8 w-56" />
        <Skeleton className="h-9 w-full" />
        <Skeleton className="h-64 w-full" />
      </div>
    );
  }

  const layoutChanged =
    settings != null &&
    (preset !== settings.layoutPreset ||
      (preset === "custom" && customTemplate !== settings.layoutTemplate));
  const hasActionableUpdate = isActionableUpdate(
    updateStatus,
    updateRelease,
    settings?.skippedUpdateVersion,
  );

  function handleTabChange(next: SettingsTab) {
    setActiveTab(next);
    const scroller = rootRef.current?.parentElement;
    if (scroller && scroller.scrollTop > 0) {
      scroller.scrollTop = 0;
    }
  }

  return (
    <div
      ref={rootRef}
      className="px-5 @xl:px-6 @4xl:px-8 pb-8 pt-2 max-w-5xl mx-auto space-y-5"
    >
      <div>
        <h1 className="text-[24px] font-semibold leading-tight tracking-[-0.025em] text-foreground">
          Vault &amp; Auth Settings
        </h1>
        <p className="mt-0.5 text-[13.5px] text-muted-foreground">
          Manage connected Canvas accounts, integrations, folder layout, sync
          preferences, and appearance.
        </p>
      </div>

      <Tabs
        value={activeTab}
        onValueChange={(v) => handleTabChange(v as SettingsTab)}
        className="space-y-5"
      >
        <div className="sticky top-0 z-10 -mx-5 @xl:-mx-6 @4xl:-mx-8 px-5 @xl:px-6 @4xl:px-8 bg-background/95 backdrop-blur-xs">
          <TabsList
            variant="underline"
            aria-label="Settings categories"
            data-testid="settings-tabs-list"
            className="flex-nowrap overflow-x-auto overflow-y-hidden no-scrollbar gap-x-1"
          >
            {SETTINGS_TABS.map((tab) => {
              const Icon = tab.icon;
              const showUnsavedDot = tab.id === "vault" && layoutChanged;
              const showUpdateDot = tab.id === "updates" && hasActionableUpdate;
              return (
                <TabsTrigger
                  key={tab.id}
                  value={tab.id}
                  data-testid={`settings-tab-${tab.id}`}
                  className="mb-0 px-2.5 @[640px]:px-3 text-[13.5px]"
                >
                  <Icon
                    className="hidden @[520px]:inline size-3.5"
                    aria-hidden="true"
                  />
                  <span>{tab.label}</span>
                  {showUnsavedDot && (
                    <>
                      <span
                        aria-hidden="true"
                        className="size-1.5 rounded-full bg-[var(--status-warning)] shrink-0"
                      />
                      <span className="sr-only"> (unsaved changes)</span>
                    </>
                  )}
                  {showUpdateDot && (
                    <>
                      <span
                        aria-hidden="true"
                        data-testid="settings-updates-tab-dot"
                        className="size-1.5 rounded-full bg-primary shrink-0"
                      />
                      <span className="sr-only"> (update available)</span>
                    </>
                  )}
                </TabsTrigger>
              );
            })}
          </TabsList>
        </div>

        {/* Tab 1: Connected Canvas Accounts */}
        <TabsContent value="accounts" className="space-y-6">
          <CanvasAccountsSection />
        </TabsContent>

        {/* Tab 2: Integrations (External Platforms & Gemini Notebook) */}
        <TabsContent value="integrations" className="space-y-8">
          <ExternalPlatformsSection />
          <GeminiNotebookSection />
        </TabsContent>

        {/* Tab 3: Vault Location & Live Folder Organizer */}
        <TabsContent value="vault" className="space-y-6">
          <section className="space-y-5">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="flex-1 min-w-0">
                <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                  Vault Location &amp; Folder Layout
                </h2>
                <p className="text-[13.5px] text-muted-foreground mt-0.5">
                  Change your folder layout anytime. Locker moves files locally
                  and updates Markdown links without downloading anything again.
                </p>
              </div>
              <Button
                size="xs"
                variant="outline"
                className="shrink-0"
                onClick={() => {
                  void ipc
                    .vaultRevealInOs("")
                    .then(() =>
                      toast.info(
                        `Opened Vault folder in ${fileManagerName()}.`,
                      ),
                    )
                    .catch((err) =>
                      toast.error(normalizeIpcError(err).message),
                    );
                }}
              >
                <FolderOpen className="size-3.5" />
                {revealInFileManagerLabel()}
              </Button>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="flex-1 min-w-[220px] flex items-center gap-2 px-3 h-9 rounded-lg bg-[var(--surface-sunken)] border border-border/80 text-[13.5px] text-foreground truncate">
                <FolderOpen className="size-3.5 text-muted-foreground shrink-0" />
                <span className="truncate" title={vaultRoot}>
                  {vaultRoot}
                </span>
              </div>
              <Button
                size="sm"
                variant="outline"
                onClick={() => void handleChooseVaultFolder()}
              >
                Change Folder…
              </Button>
            </div>

            <div className="grid grid-cols-1 @3xl:grid-cols-12 gap-6 pt-1">
              <div className="@3xl:col-span-7 space-y-4">
                <div
                  role="group"
                  aria-label="Folder layout preset"
                  className="divide-y divide-border rounded-lg border border-border overflow-hidden bg-card"
                >
                  {PRESETS.map((p) => {
                    const active = preset === p.id;
                    return (
                      <button
                        key={p.id}
                        type="button"
                        aria-pressed={active}
                        onClick={() => {
                          setPreset(p.id);
                          if (p.id !== "custom") {
                            setCustomTemplate(PRESET_TEMPLATES[p.id]);
                          }
                        }}
                        className={cn(
                          "w-full flex items-center justify-between gap-3 px-3.5 py-2.5 text-left cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/40",
                          TRANSITION_SURFACE,
                          active
                            ? "bg-accent/55"
                            : "bg-card hover:bg-[var(--surface-hover)]",
                        )}
                      >
                        <div className="min-w-0">
                          <span className="block text-[13.5px] font-semibold tracking-[-0.01em] text-foreground">
                            {p.title}
                          </span>
                          <span className="block text-xs text-muted-foreground mt-0.5">
                            {p.desc}
                          </span>
                        </div>
                        <span
                          aria-hidden="true"
                          className={cn(
                            "size-4 rounded-full inline-flex items-center justify-center shrink-0 border",
                            TRANSITION_SURFACE,
                            active
                              ? "border-primary bg-primary text-primary-foreground"
                              : "border-[var(--border-strong)] bg-transparent text-transparent",
                          )}
                        >
                          <Check className="size-2.5 stroke-[2.75]" />
                        </span>
                      </button>
                    );
                  })}
                </div>

                {preset === "custom" && (
                  <div className="space-y-2">
                    <Label htmlFor="settings-custom-template">
                      Custom Path Template
                    </Label>
                    <Input
                      id="settings-custom-template"
                      aria-invalid={Boolean(customTemplateError) || undefined}
                      aria-describedby={
                        customTemplateError
                          ? "settings-custom-template-error"
                          : undefined
                      }
                      value={customTemplate}
                      onChange={(e) => setCustomTemplate(e.target.value)}
                      className={cn(
                        "font-mono text-xs",
                        customTemplateError &&
                          "border-[var(--status-error)] focus-visible:ring-[var(--status-error)]/30",
                      )}
                    />
                    {customTemplateError && (
                      <p
                        id="settings-custom-template-error"
                        role="alert"
                        data-testid="settings-custom-template-error"
                        className="text-xs text-[var(--status-error)] font-medium leading-relaxed"
                      >
                        {customTemplateError}
                      </p>
                    )}
                    <div className="flex flex-wrap items-center gap-1.5">
                      {TOKENS.map((tok) => (
                        <button
                          key={tok}
                          type="button"
                          className="h-6 px-2 rounded-md bg-[var(--surface-sunken)] border border-border/70 font-mono text-xs text-secondary-foreground hover:text-foreground hover:border-[var(--border-strong)] transition-[background-color,border-color,color] duration-[var(--duration-fast)] cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40"
                          onClick={() =>
                            setCustomTemplate((prev) =>
                              prev.endsWith("/") || !prev
                                ? `${prev}${tok}`
                                : `${prev}/${tok}`,
                            )
                          }
                        >
                          {tok}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                <div className="pt-1 flex flex-wrap items-center gap-3">
                  <Button
                    variant={layoutChanged ? "default" : "secondary"}
                    size="sm"
                    disabled={reorgBusy || Boolean(customTemplateError)}
                    onClick={() => void handlePreviewReorganize()}
                  >
                    {reorgBusy
                      ? "Preparing Preview…"
                      : "Preview Reorganization…"}
                    <ArrowRight className="size-3.5" />
                  </Button>
                  {layoutChanged && (
                    <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                      <span
                        aria-hidden="true"
                        className="size-1.5 rounded-full bg-[var(--status-warning)] shrink-0"
                      />
                      <span>Unsaved layout change</span>
                    </span>
                  )}
                </div>
              </div>

              <div className="@3xl:col-span-5">
                <VaultLayoutTree
                  nodes={previewNodes}
                  vaultRoot={vaultRoot}
                  loading={previewLoading}
                />
              </div>
            </div>
          </section>
        </TabsContent>

        {/* Tab 4: Sync & Readings */}
        <TabsContent value="sync" className="space-y-8">
          {/* Automatic Sync & Course Discovery */}
          <section data-testid="settings-auto-sync-card" className="space-y-4">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="flex-1 min-w-0">
                <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                  Automatic Sync &amp; Discovery
                </h2>
                <p className="text-[13.5px] text-muted-foreground mt-0.5">
                  Keep current courses updated automatically in the background
                  without re-syncing concluded past terms.
                </p>
              </div>
              <span
                role="status"
                aria-live="polite"
                className={cn(
                  "inline-flex items-center gap-1.5 text-xs text-muted-foreground h-6 transition-opacity duration-[var(--duration-normal)] ease-[var(--ease-out-quart)]",
                  autoSyncSaveStatus === "idle" ? "opacity-0" : "opacity-100",
                )}
              >
                {autoSyncSaveStatus === "saving" && (
                  <>
                    <RefreshCw className="size-3 animate-spin" />
                    Saving
                  </>
                )}
                {autoSyncSaveStatus === "saved" && (
                  <>
                    <Check className="size-3 text-[var(--status-success)]" />
                    Saved
                  </>
                )}
                {autoSyncSaveStatus === "error" && "Not saved"}
              </span>
            </div>

            <div className="divide-y divide-border border-y border-border">
              <div className="flex items-start justify-between gap-4 py-3.5">
                <label
                  htmlFor="settings-auto-sync-enabled"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Background auto-sync
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Quietly checks active courses for new files, assignments,
                    grades, and discussions.
                  </span>
                </label>
                <Switch
                  id="settings-auto-sync-enabled"
                  checked={autoSyncEnabled}
                  onCheckedChange={(next) => {
                    const prevEnabled = autoSyncEnabled;
                    const prevCadence = autoSyncCadence;
                    const nextCadence: AutoSyncCadence =
                      next && autoSyncCadence === "off"
                        ? "daily"
                        : autoSyncCadence;
                    setAutoSyncEnabled(next);
                    if (nextCadence !== autoSyncCadence) {
                      setAutoSyncCadence(nextCadence);
                    }
                    void autoSaveSyncSchedule(
                      {
                        autoSyncEnabled: next,
                        ...(nextCadence !== prevCadence
                          ? { autoSyncCadence: nextCadence }
                          : {}),
                      },
                      () => {
                        setAutoSyncEnabled(prevEnabled);
                        setAutoSyncCadence(prevCadence);
                      },
                    );
                  }}
                />
              </div>

              <div
                className={cn(
                  "py-3.5 flex flex-wrap items-center justify-between gap-3",
                  !autoSyncEnabled && "opacity-55",
                )}
              >
                <div className="space-y-0.5">
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Sync cadence
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Choose how often Locker checks active courses while running.
                  </span>
                </div>
                <div
                  role="group"
                  aria-label="Sync cadence"
                  className="inline-flex flex-wrap items-center rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
                >
                  {AUTO_SYNC_CADENCE_OPTIONS.map((opt) => {
                    const active =
                      autoSyncEnabled && autoSyncCadence === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        disabled={!autoSyncEnabled}
                        aria-pressed={active}
                        onClick={() => {
                          const prev = autoSyncCadence;
                          setAutoSyncCadence(opt.id);
                          void autoSaveSyncSchedule(
                            { autoSyncEnabled: true, autoSyncCadence: opt.id },
                            () => setAutoSyncCadence(prev),
                          );
                        }}
                        className={cn(
                          "h-7.5 px-3 rounded-md text-[13px] whitespace-nowrap cursor-pointer disabled:cursor-not-allowed outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                          TRANSITION_SURFACE,
                          active
                            ? "bg-card text-foreground font-medium shadow-2xs"
                            : "text-muted-foreground hover:text-foreground",
                        )}
                      >
                        {opt.label}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="py-3.5 flex flex-wrap items-center justify-between gap-3">
                <div className="space-y-0.5">
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Automatic course discovery
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    {AUTO_DISCOVER_OPTIONS.find(
                      (o) => o.id === autoDiscoverCourses,
                    )?.desc ??
                      "Detects newly published active classes on connected Canvas accounts."}
                  </span>
                </div>
                <div
                  role="group"
                  aria-label="Automatic course discovery"
                  className="inline-flex flex-wrap items-center rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
                >
                  {AUTO_DISCOVER_OPTIONS.map((opt) => {
                    const active = autoDiscoverCourses === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        aria-pressed={active}
                        onClick={() => {
                          const prev = autoDiscoverCourses;
                          setAutoDiscoverCourses(opt.id);
                          void autoSaveSyncSchedule(
                            { autoDiscoverCourses: opt.id },
                            () => setAutoDiscoverCourses(prev),
                          );
                        }}
                        className={cn(
                          "h-7.5 px-3 rounded-md text-[13px] whitespace-nowrap cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                          TRANSITION_SURFACE,
                          active
                            ? "bg-card text-foreground font-medium shadow-2xs"
                            : "text-muted-foreground hover:text-foreground",
                        )}
                      >
                        {opt.label}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex items-start justify-between gap-4 py-3.5">
                <label
                  htmlFor="settings-auto-sync-external"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Include external platforms
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Also sync linked Gradescope courses during scheduled runs.
                  </span>
                </label>
                <Switch
                  id="settings-auto-sync-external"
                  checked={autoSyncIncludeExternal}
                  onCheckedChange={(next) => {
                    setAutoSyncIncludeExternal(next);
                    void autoSaveSyncSchedule(
                      { autoSyncIncludeExternal: next },
                      () => setAutoSyncIncludeExternal(!next),
                    );
                  }}
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3 text-xs text-muted-foreground tabular-nums">
              <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                {autoStatus ? (
                  <>
                    <span>
                      {autoStatus.activeCoursesCount} active
                      {autoStatus.archivedCoursesCount > 0
                        ? ` · ${autoStatus.archivedCoursesCount} archived`
                        : ""}
                    </span>
                    {autoStatus.lastAutoSyncAt && (
                      <>
                        <span aria-hidden="true">·</span>
                        <span>
                          Last auto-sync{" "}
                          {formatRelativeTime(autoStatus.lastAutoSyncAt)}
                        </span>
                      </>
                    )}
                    {autoStatus.enabled &&
                      autoStatus.cadence !== "off" &&
                      autoStatus.nextAutoSyncAt && (
                        <>
                          <span aria-hidden="true">·</span>
                          <span>
                            Next check{" "}
                            {formatUpcomingRelativeTime(
                              autoStatus.nextAutoSyncAt,
                            ) ?? "scheduled"}
                          </span>
                        </>
                      )}
                  </>
                ) : (
                  <span>
                    Per-course overrides are available in Sync Center and each
                    course header.
                  </span>
                )}
              </div>
              <Button
                size="xs"
                variant="outline"
                disabled={checkingDiscovery}
                onClick={() => void handleCheckNewCoursesNow()}
              >
                <RefreshCw
                  className={cn(
                    "size-3.5",
                    checkingDiscovery && "animate-spin",
                  )}
                />
                {checkingDiscovery ? "Checking…" : "Check for new courses"}
              </Button>
            </div>
          </section>

          {/* Linked reading harvester (auto-saves on change) */}
          <section className="space-y-4">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="flex-1 min-w-0">
                <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                  Linked Readings
                </h2>
                <p className="text-[13.5px] text-muted-foreground mt-0.5">
                  Choose what Locker saves from links inside Canvas pages,
                  syllabi, assignments, and modules. Locker never bypasses
                  school sign-ins or paywalls.
                </p>
              </div>
              <span
                role="status"
                aria-live="polite"
                className={cn(
                  "inline-flex items-center gap-1.5 text-xs text-muted-foreground h-6 transition-opacity duration-[var(--duration-normal)] ease-[var(--ease-out-quart)]",
                  harvesterStatus === "idle" ? "opacity-0" : "opacity-100",
                )}
              >
                {harvesterStatus === "saving" && (
                  <>
                    <RefreshCw className="size-3 animate-spin" />
                    Saving
                  </>
                )}
                {harvesterStatus === "saved" && (
                  <>
                    <Check className="size-3 text-[var(--status-success)]" />
                    Saved
                  </>
                )}
                {harvesterStatus === "error" && "Not saved"}
              </span>
            </div>

            <div className="divide-y divide-border border-y border-border">
              <div className="flex items-start justify-between gap-4 py-3.5">
                <label
                  htmlFor="settings-harvest-pdfs"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Download external PDFs &amp; documents
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Saves PDFs (including arXiv papers), slides, spreadsheets,
                    and notebooks linked from course pages.
                  </span>
                </label>
                <Switch
                  id="settings-harvest-pdfs"
                  checked={harvestPdfs}
                  onCheckedChange={(next) => {
                    setHarvestPdfs(next);
                    void autoSaveHarvester({ harvestExternalPdfs: next }, () =>
                      setHarvestPdfs(!next),
                    );
                  }}
                />
              </div>

              <div className="flex items-start justify-between gap-4 py-3.5">
                <label
                  htmlFor="settings-harvest-articles"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Archive public web articles
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Saves a clean offline copy of each article, including its
                    images.
                  </span>
                </label>
                <Switch
                  id="settings-harvest-articles"
                  checked={harvestArticles}
                  onCheckedChange={(next) => {
                    setHarvestArticles(next);
                    void autoSaveHarvester({ harvestWebArticles: next }, () =>
                      setHarvestArticles(!next),
                    );
                  }}
                />
              </div>

              <div className="flex items-start justify-between gap-4 py-3.5">
                <label
                  htmlFor="settings-harvest-course-site-pdfs"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Harvest linked course website PDFs (2-hop)
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Follows external course homepages linked from your syllabus
                    or front page to download lecture and homework PDFs under
                    the same host &amp; path prefix.
                  </span>
                </label>
                <Switch
                  id="settings-harvest-course-site-pdfs"
                  checked={harvestCourseSitePdfs}
                  onCheckedChange={(next) => {
                    setHarvestCourseSitePdfs(next);
                    void autoSaveHarvester(
                      { harvestCourseSitePdfs: next },
                      () => setHarvestCourseSitePdfs(!next),
                    );
                  }}
                />
              </div>

              <div className="flex items-start justify-between gap-4 py-3.5">
                <label
                  htmlFor="settings-save-html"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Keep standalone .html files on disk
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Writes visible <code className="font-mono">.html</code>{" "}
                    copies next to <code className="font-mono">.md</code> files
                    in your vault folders. Locker always keeps its own copy for
                    in-app reading.
                  </span>
                </label>
                <Switch
                  id="settings-save-html"
                  checked={saveHtmlOnDisk}
                  onCheckedChange={(next) => {
                    setSaveHtmlOnDisk(next);
                    void autoSaveHarvester({ saveHtmlOnDisk: next }, () =>
                      setSaveHtmlOnDisk(!next),
                    );
                  }}
                />
              </div>

              <div className="py-3.5 max-w-md space-y-2.5">
                <div className="flex items-center justify-between">
                  <Label htmlFor="max-external-file-mb">
                    Max external file size
                  </Label>
                  <span className="text-[13.5px] font-semibold tabular-nums text-foreground">
                    {maxFileMb} MB
                  </span>
                </div>
                <Slider
                  id="max-external-file-mb"
                  aria-label="Max external file size"
                  min={25}
                  max={500}
                  step={25}
                  value={[maxFileMb]}
                  onValueChange={(vals) => {
                    if (vals[0] != null) setMaxFileMb(vals[0]);
                  }}
                  onValueCommit={(vals) => {
                    const committed = vals[0];
                    if (committed == null) return;
                    const previous = settings?.maxExternalFileMb ?? maxFileMb;
                    if (committed === settings?.maxExternalFileMb) return;
                    void autoSaveHarvester(
                      { maxExternalFileMb: committed },
                      () => setMaxFileMb(previous),
                    );
                  }}
                />
                <div className="flex justify-between text-xs text-muted-foreground tabular-nums">
                  <span>25 MB</span>
                  <span>250 MB</span>
                  <span>500 MB</span>
                </div>
              </div>
            </div>
          </section>
        </TabsContent>

        {/* Tab 5: Appearance */}
        <TabsContent value="appearance" className="space-y-8">
          <section className="space-y-4">
            <div>
              <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                Appearance
              </h2>
              <p className="text-[13.5px] text-muted-foreground mt-0.5">
                Choose a theme, accent color, and how academic terms are labeled
                across your library.
              </p>
            </div>

            <div className="divide-y divide-border border-y border-border">
              {/* Theme segmented control */}
              <div className="py-4 flex flex-wrap items-center justify-between gap-4">
                <div className="space-y-0.5">
                  <h3 className="text-[13.5px] font-medium text-foreground">
                    Theme
                  </h3>
                  <p className="text-xs text-muted-foreground">
                    {resolveEffectiveTheme(theme) === "dark"
                      ? "Midnight Library dark palette active"
                      : "Gallery Paper light palette active"}
                  </p>
                </div>

                <div
                  role="group"
                  aria-label="Theme"
                  className="inline-flex items-center rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
                >
                  {(
                    [
                      { id: "light", label: "Light", icon: Sun },
                      { id: "dark", label: "Dark", icon: Moon },
                      { id: "system", label: "System", icon: Monitor },
                    ] as const
                  ).map((opt) => {
                    const Icon = opt.icon;
                    const selected = theme === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        aria-pressed={selected}
                        onClick={() => void handleThemeChange(opt.id)}
                        className={cn(
                          "h-8 px-3.5 rounded-md inline-flex items-center gap-1.5 text-[13px] cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                          TRANSITION_SURFACE,
                          selected
                            ? "bg-card text-foreground font-medium shadow-2xs"
                            : "text-muted-foreground hover:text-foreground",
                        )}
                      >
                        <Icon
                          className="size-3.5 shrink-0"
                          aria-hidden="true"
                        />
                        <span>{opt.label}</span>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Accent swatches + quiet live preview strip */}
              <div className="py-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-4">
                  <div className="space-y-0.5">
                    <h3
                      id="settings-accent-heading"
                      className="text-[13.5px] font-medium text-foreground"
                    >
                      Accent color
                    </h3>
                    <p className="text-xs text-muted-foreground">
                      Tints primary controls, active navigation, and focus rings
                      in both themes.
                    </p>
                  </div>

                  <div
                    role="group"
                    aria-labelledby="settings-accent-heading"
                    className="inline-flex flex-wrap items-center gap-1 rounded-lg bg-[var(--surface-sunken)] p-1 border border-border/60"
                  >
                    {ACCENT_OPTIONS.map((opt) => {
                      const selected = accentPreset === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          aria-pressed={selected}
                          onClick={() => setAccentPreset(opt.id)}
                          className={cn(
                            "h-8 px-3 rounded-md inline-flex items-center gap-2 text-[13px] cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                            TRANSITION_SURFACE,
                            selected
                              ? "bg-card text-foreground font-medium shadow-2xs"
                              : "text-muted-foreground hover:text-foreground",
                          )}
                        >
                          <span
                            aria-hidden="true"
                            style={
                              {
                                "--swatch-light": opt.light,
                                "--swatch-dark": opt.dark,
                              } as CSSProperties
                            }
                            className="relative size-4 shrink-0 rounded-full bg-[var(--swatch-light)] dark:bg-[var(--swatch-dark)] shadow-[inset_0_0_0_1px_rgba(0,0,0,0.14)] inline-flex items-center justify-center"
                          >
                            {selected && (
                              <Check className="size-2.5 text-white dark:text-[#091022] stroke-[3]" />
                            )}
                          </span>
                          <span className="whitespace-nowrap">{opt.label}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Quiet live preview strip */}
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-[var(--surface-sunken)]/70 px-3.5 py-2 text-xs text-muted-foreground">
                  <div className="flex items-center gap-2.5 min-w-0">
                    <span
                      aria-hidden="true"
                      className="size-2 rounded-full bg-primary shrink-0"
                    />
                    <span className="font-medium text-foreground">
                      {ACCENT_OPTIONS.find((o) => o.id === accentPreset)
                        ?.label ?? "Cobalt Ink"}
                    </span>
                    <span aria-hidden="true">·</span>
                    <span className="truncate">
                      Active selection &amp; links adapt automatically across
                      light and dark surfaces
                    </span>
                  </div>
                  <span className="font-medium text-accent-foreground bg-accent px-2 py-0.5 rounded text-xs shrink-0">
                    Active state
                  </span>
                </div>
              </div>

              {/* Term display style */}
              <div className="py-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-4">
                  <div className="space-y-0.5 max-w-md">
                    <h3
                      id="settings-term-style-heading"
                      className="text-[13.5px] font-medium text-foreground"
                    >
                      Term display style
                    </h3>
                    <p className="text-xs text-muted-foreground">
                      Standardize institution-specific Canvas term codes (like{" "}
                      <code className="font-mono text-foreground/80">
                        2026.04
                      </code>{" "}
                      or{" "}
                      <code className="font-mono text-foreground/80">FA26</code>
                      ) into one consistent format.
                    </p>
                  </div>

                  <div
                    role="group"
                    aria-labelledby="settings-term-style-heading"
                    className="inline-flex flex-wrap items-center rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
                  >
                    {TERM_DISPLAY_STYLE_OPTIONS.map((opt) => {
                      const selected = termDisplayStyle === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          aria-pressed={selected}
                          onClick={() =>
                            void handleTermDisplayStyleChange(opt.id)
                          }
                          className={cn(
                            "h-8 px-3 rounded-md text-[13px] whitespace-nowrap cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40",
                            TRANSITION_SURFACE,
                            selected
                              ? "bg-card text-foreground font-medium shadow-2xs"
                              : "text-muted-foreground hover:text-foreground",
                          )}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {termPreviewExamples.length > 0 && (
                  <div
                    data-testid="term-style-preview"
                    className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground"
                  >
                    <span className="font-medium text-foreground/80">
                      Preview:
                    </span>
                    {termPreviewExamples.map((ex) => (
                      <span
                        key={ex.raw}
                        className="inline-flex items-center gap-1 tabular-nums"
                      >
                        <code className="font-mono text-muted-foreground/90">
                          {ex.raw}
                        </code>
                        <ArrowRight className="size-3 text-muted-foreground/60" />
                        <span className="font-medium text-foreground">
                          {ex.formatted}
                        </span>
                      </span>
                    ))}
                  </div>
                )}
              </div>
            </div>
          </section>

          <section
            data-testid="settings-launch-animation-card"
            className="space-y-3"
          >
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="flex-1 min-w-0">
                <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                  Launch animation
                </h2>
                <p className="text-[13.5px] text-muted-foreground mt-0.5">
                  Play Locker’s animated opening sequence while your local vault
                  hydrates on startup.
                </p>
              </div>
              <Button
                size="sm"
                variant="secondary"
                className="shrink-0"
                onClick={triggerLaunchReplay}
              >
                <Play className="size-3.5" aria-hidden="true" />
                Replay launch animation
              </Button>
            </div>

            <div className="border-y border-border py-3.5">
              <div className="flex items-start justify-between gap-4">
                <label
                  htmlFor="settings-launch-animation-enabled"
                  className="cursor-pointer space-y-0.5"
                >
                  <span className="block text-[13.5px] font-medium text-foreground">
                    Play launch animation on startup
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    Loads your courses and dashboard in parallel behind the
                    intro. Click or press Esc anytime to skip.
                  </span>
                </label>
                <Switch
                  id="settings-launch-animation-enabled"
                  checked={launchAnimationEnabled}
                  onCheckedChange={setLaunchAnimationEnabled}
                />
              </div>
            </div>
          </section>
        </TabsContent>

        {/* Tab 6: About & Updates */}
        <TabsContent value="updates" className="space-y-6">
          <UpdatesSettingsSection />
        </TabsContent>
      </Tabs>

      {/* Dry-Run Vault Reorganization Confirmation Dialog */}
      <Dialog
        open={reorgPlan != null}
        onOpenChange={(open) => {
          if (!open) setReorgPlan(null);
        }}
      >
        <DialogContent className="max-w-2xl">
          <DialogHeader>
            <DialogTitle>Confirm Vault Reorganization</DialogTitle>
            {reorgPlan && (
              <DialogDescription>
                Move {reorgPlan.moves.length} files locally (
                {reorgPlan.unchangedFiles} unchanged). Nothing is downloaded
                again from Canvas.
              </DialogDescription>
            )}
          </DialogHeader>

          {reorgPlan && (
            <div className="space-y-3">
              <div className="rounded-lg bg-[var(--surface-sunken)] px-3 py-2 text-xs text-muted-foreground">
                New folder pattern:{" "}
                <code className="font-mono font-medium text-foreground">
                  {reorgPlan.toTemplate}
                </code>
              </div>

              {reorgPlan.moves.length === 0 ? (
                <p className="text-[13.5px] text-muted-foreground">
                  All files already match this folder layout. Saving will update
                  your default template for future syncs.
                </p>
              ) : (
                <div className="max-h-60 overflow-y-auto rounded-lg border border-border divide-y divide-border">
                  {reorgPlan.moves.map((mv) => (
                    <div
                      key={`${mv.entityKind}-${mv.entityId}`}
                      className="px-3 py-2 text-xs space-y-0.5"
                    >
                      <p
                        className="text-muted-foreground truncate"
                        title={mv.fromPath}
                      >
                        <span aria-hidden="true">− </span>
                        {mv.fromPath}
                      </p>
                      <p
                        className="text-[var(--status-success)] truncate"
                        title={mv.toPath}
                      >
                        <span aria-hidden="true">+ </span>
                        {mv.toPath}
                      </p>
                    </div>
                  ))}
                </div>
              )}

              <DialogFooter>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => setReorgPlan(null)}
                >
                  Cancel
                </Button>
                <Button
                  variant="default"
                  size="sm"
                  disabled={reorgBusy}
                  onClick={() => void handleConfirmReorganize()}
                >
                  {reorgBusy ? (
                    <RefreshCw className="size-3.5 animate-spin" />
                  ) : (
                    <CheckCircle2 className="size-3.5" />
                  )}
                  {reorgBusy
                    ? "Moving Files…"
                    : `Confirm & Move ${reorgPlan.moves.length} Files`}
                </Button>
              </DialogFooter>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
}
