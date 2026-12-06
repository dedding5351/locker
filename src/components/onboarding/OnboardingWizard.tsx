import { useEffect, useState, type CSSProperties } from "react";
import {
  Archive,
  ArrowLeft,
  ArrowRight,
  Check,
  FolderOpen,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError, pickDirectory } from "../../lib/ipc";
import { PRESET_TEMPLATES } from "../../lib/vault-presets";
import {
  validateCustomVaultTemplate,
  validateVaultRoot,
} from "../../lib/validation";
import { isMacOs } from "../../lib/platform";
import { isRemoteCourseCurrent } from "../../lib/course-display";
import type {
  AuthStatus,
  LayoutPreset,
  LayoutPreviewNode,
  RemoteCourseSummary,
  VaultSettings,
} from "../../lib/types";
import { cn } from "@/lib/utils";
import { useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
import { LockerBrandMark } from "../launch";
import { Button, Input, Label, Switch } from "../ui";
import { VaultLayoutTree } from "../settings/VaultLayoutTree";
import { CanvasAccountAuthForm } from "../accounts/CanvasAccountAuthForm";
import { RemoteCoursePicker } from "../accounts/RemoteCoursePicker";

/** Soft radial Aurora wash behind the wizard hero (kept at 10% so it never competes with text). */
const AURORA_WASH_STYLE: CSSProperties = {
  backgroundImage: [
    "radial-gradient(55% 70% at 12% 0%, var(--primary), transparent 70%)",
    "radial-gradient(45% 60% at 88% 8%, var(--course-orchid), transparent 70%)",
    "radial-gradient(40% 50% at 50% 0%, var(--course-lagoon), transparent 75%)",
  ].join(", "),
  opacity: 0.1,
};

const TRANSITION_SURFACE =
  "transition-[background-color,border-color,box-shadow,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]";

export interface OnboardingWizardProps {
  initialSettings?: VaultSettings | null;
  initialAuth?: AuthStatus | null;
  onComplete: () => void;
}

const LAYOUT_PRESETS: Array<{
  id: LayoutPreset;
  title: string;
  subtitle: string;
}> = [
  {
    id: "term_course_category",
    title: "Term → Course → Category",
    subtitle: "Structured by semester & content category",
  },
  {
    id: "course_module",
    title: "Course → Module",
    subtitle: "Mirrors your professor's weekly modules",
  },
  {
    id: "term_course_flat",
    title: "Term → Course (Flat)",
    subtitle: "Minimal nesting inside each semester",
  },
  {
    id: "custom",
    title: "Custom Template",
    subtitle: "Compose your own path pattern with tokens",
  },
];

const TEMPLATE_TOKENS = [
  "{institution}",
  "{term}",
  "{term_year}",
  "{course_code}",
  "{course_name}",
  "{category}",
  "{module}",
];

export function OnboardingWizard({
  initialSettings,
  initialAuth,
  onComplete,
}: OnboardingWizardProps) {
  const launchFlightPending = useUiStore((s) => s.launchFlightPending);
  const [step, setStep] = useState<1 | 2 | 3>(1);

  // Step 1: Vault config
  const [vaultRoot, setVaultRoot] = useState(
    initialSettings?.vaultRoot ?? "~/Documents/Locker",
  );
  const [preset, setPreset] = useState<LayoutPreset>(
    initialSettings?.layoutPreset ?? "term_course_category",
  );
  const [customTemplate, setCustomTemplate] = useState(
    initialSettings?.layoutTemplate ?? PRESET_TEMPLATES.term_course_category,
  );
  const [saveHtmlOnDisk, setSaveHtmlOnDisk] = useState(
    initialSettings?.saveHtmlOnDisk ?? false,
  );
  const [previewNodes, setPreviewNodes] = useState<LayoutPreviewNode[]>([]);
  const [previewLoading, setPreviewLoading] = useState(false);

  // Step 2: Auth
  const [authStatus, setAuthStatus] = useState<AuthStatus | null>(
    initialAuth ?? null,
  );
  const [step2AuthMethod, setStep2AuthMethod] = useState<"sso" | "pat">("sso");
  const [authError, setAuthError] = useState<string | null>(null);
  const [demoBusy, setDemoBusy] = useState(false);

  const vaultRootError = validateVaultRoot(vaultRoot);
  const customTemplateError =
    preset === "custom" ? validateCustomVaultTemplate(customTemplate) : null;
  const step1Invalid = Boolean(vaultRootError || customTemplateError);

  // Step 3: Courses & Harvesting
  const [remoteCourses, setRemoteCourses] = useState<RemoteCourseSummary[]>([]);
  const [coursesLoading, setCoursesLoading] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<number>>(new Set());
  const [harvestPdfs, setHarvestPdfs] = useState(
    initialSettings?.harvestExternalPdfs ?? true,
  );
  const [harvestArticles, setHarvestArticles] = useState(
    initialSettings?.harvestWebArticles ?? true,
  );
  const [maxExternalMb] = useState(initialSettings?.maxExternalFileMb ?? 100);
  const [startingSync, setStartingSync] = useState(false);

  // Live preview updates whenever preset or custom template changes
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

  // Fetch remote courses when entering Step 3
  useEffect(() => {
    if (step !== 3) return;
    let cancelled = false;
    setCoursesLoading(true);
    setAuthError(null);
    ipc
      .syncFetchRemoteCourses(authStatus?.institution?.id)
      .then((courses) => {
        if (cancelled) return;
        setRemoteCourses(courses);
        const activeIds = courses
          .filter(
            (c) => isRemoteCourseCurrent(c, courses) && !c.accessRestricted,
          )
          .map((c) => c.id);
        setSelectedIds(
          new Set(
            activeIds.length > 0
              ? activeIds
              : courses.filter((c) => !c.accessRestricted).map((c) => c.id),
          ),
        );
      })
      .catch((err) => {
        if (!cancelled) setAuthError(normalizeIpcError(err).message);
      })
      .finally(() => {
        if (!cancelled) setCoursesLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [step, authStatus?.institution?.id]);

  async function handleChooseFolder() {
    const picked = await pickDirectory(vaultRoot);
    if (picked) setVaultRoot(picked);
  }

  async function handleStep1Next() {
    if (vaultRootError || customTemplateError) return;
    const trimmedRoot = vaultRoot.trim();
    const trimmedTemplate =
      preset === "custom" ? customTemplate.trim() : PRESET_TEMPLATES[preset];
    await ipc.vaultUpdateSettings({
      vaultRoot: trimmedRoot,
      layoutPreset: preset,
      layoutTemplate: trimmedTemplate,
      saveHtmlOnDisk,
    });
    setStep(2);
  }

  function handleAccountConnected(status: AuthStatus) {
    setAuthError(null);
    setAuthStatus(status);
    setStep(3);
  }

  async function handleExploreDemo() {
    if (step === 1 && step1Invalid) return;
    setDemoBusy(true);
    setAuthError(null);
    try {
      const safeVaultRoot =
        vaultRoot.trim() || initialSettings?.vaultRoot || "~/Documents/Locker";
      const safePreset =
        preset === "custom" && customTemplateError
          ? "term_course_category"
          : preset;
      const safeTemplate =
        safePreset === "custom"
          ? customTemplate.trim()
          : PRESET_TEMPLATES[safePreset];
      await ipc.vaultUpdateSettings({
        vaultRoot: safeVaultRoot,
        layoutPreset: safePreset,
        layoutTemplate: safeTemplate,
        saveHtmlOnDisk,
        onboardingCompleted: true,
      });
      await ipc.vaultSeedDemo();
      toast.success(
        "Demo Vault loaded with sample courses and deep-linked readings.",
      );
      onComplete();
    } catch (err) {
      setAuthError(normalizeIpcError(err).message);
    } finally {
      setDemoBusy(false);
    }
  }

  async function handleStartArchiving() {
    setStartingSync(true);
    setAuthError(null);
    try {
      await ipc.vaultUpdateSettings({
        vaultRoot: vaultRoot.trim(),
        layoutPreset: preset,
        layoutTemplate:
          preset === "custom"
            ? customTemplate.trim()
            : PRESET_TEMPLATES[preset],
        saveHtmlOnDisk,
        harvestExternalPdfs: harvestPdfs,
        harvestWebArticles: harvestArticles,
        maxExternalFileMb: maxExternalMb,
        onboardingCompleted: true,
      });
      await ipc.syncStart(
        Array.from(selectedIds),
        {
          harvestExternalPdfs: harvestPdfs,
          harvestWebArticles: harvestArticles,
          maxExternalFileMb: maxExternalMb,
          saveHtmlOnDisk,
        },
        authStatus?.institution?.id,
      );
      await useSyncStore.getState().refreshStatus();
      toast.success("Vault archiving started.");
      onComplete();
    } catch (err) {
      setAuthError(normalizeIpcError(err).message);
    } finally {
      setStartingSync(false);
    }
  }

  const steps = [
    { num: 1 as const, label: "Vault" },
    { num: 2 as const, label: "Connect Canvas" },
    { num: 3 as const, label: "Select Courses" },
  ];

  return (
    <div className="relative h-screen w-screen overflow-y-auto bg-background text-foreground flex flex-col">
      {/* Soft Aurora wash + faint dot grid behind the hero */}
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-x-0 top-0 h-[460px] bg-dot-grid [mask-image:linear-gradient(to_bottom,black,transparent)]"
      />
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-x-0 top-0 h-[520px]"
        style={AURORA_WASH_STYLE}
      />

      {/* Safe macOS titlebar drag zone */}
      {isMacOs() && (
        <div
          data-tauri-drag-region
          className="relative h-8 shrink-0 w-full select-none"
        />
      )}

      <div
        className={cn(
          "relative flex-1 flex justify-center px-6 pb-8",
          !isMacOs() && "pt-6",
        )}
      >
        <div className="w-full max-w-4xl my-auto space-y-5">
          {/* Hero + step indicator */}
          <div className="flex flex-col md:flex-row md:items-end justify-between gap-5">
            <div className="space-y-2 min-w-0 md:flex-1">
              <div className="inline-flex items-center gap-2">
                <span
                  data-launch-brand-target="onboarding"
                  className={cn(
                    "size-7 rounded-[6.5px] flex items-center justify-center shrink-0 shadow-2xs",
                    launchFlightPending && "opacity-0",
                  )}
                >
                  <LockerBrandMark className="size-full" />
                </span>
                <span className="text-[15px] font-semibold tracking-[-0.02em] text-foreground">
                  Locker
                </span>
              </div>
              <h1 className="text-[28px] leading-tight font-semibold tracking-[-0.028em] text-foreground text-balance lg:whitespace-nowrap">
                Your academic archive, finally yours.
              </h1>
              <p className="text-[13.5px] text-secondary-foreground max-w-[30rem] leading-relaxed">
                Archive Canvas courses, linked readings, and your submitted work
                into a clean, permanent local vault.
              </p>
            </div>

            <ol
              aria-label="Setup progress"
              className="flex items-center gap-2.5 list-none m-0 p-0 shrink-0"
            >
              {steps.map((s, idx) => {
                const active = step === s.num;
                const complete = step > s.num;
                return (
                  <li
                    key={s.num}
                    aria-current={active ? "step" : undefined}
                    className="inline-flex items-center gap-2.5"
                  >
                    {idx > 0 && (
                      <span
                        aria-hidden="true"
                        className={cn(
                          "h-px w-4",
                          complete || active
                            ? "bg-primary/45"
                            : "bg-[var(--border-strong)]",
                        )}
                      />
                    )}
                    <span
                      className={cn(
                        "inline-flex items-center gap-1.5 text-[13.5px] transition-colors duration-[var(--duration-fast)]",
                        active
                          ? "text-foreground font-semibold"
                          : complete
                            ? "text-foreground font-medium"
                            : "text-muted-foreground",
                      )}
                    >
                      <span
                        className={cn(
                          "size-5 rounded-full inline-flex items-center justify-center text-xs font-semibold tabular-nums",
                          active
                            ? "bg-primary text-primary-foreground"
                            : complete
                              ? "bg-accent text-accent-foreground"
                              : "bg-[var(--surface-sunken)] text-muted-foreground",
                        )}
                      >
                        {complete ? <Check className="size-3" /> : s.num}
                      </span>
                      <span>{s.label}</span>
                    </span>
                  </li>
                );
              })}
            </ol>
          </div>

          {/* Wizard surface */}
          <div className="rounded-xl border border-border bg-card p-6 shadow-2xs">
            {step === 1 && (
              <div className="space-y-5">
                <div>
                  <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                    Choose your vault location &amp; folder layout
                  </h2>
                  <p className="text-[13.5px] text-muted-foreground mt-0.5">
                    Everything stays as plain Markdown, PDFs, and your original
                    submissions. No lock-in.
                  </p>
                </div>

                {/* Folder picker */}
                <div className="space-y-1.5">
                  <div className="flex flex-col sm:flex-row gap-2">
                    <div className="relative flex-1">
                      <FolderOpen className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                      <Input
                        aria-label="Vault folder path"
                        aria-invalid={Boolean(vaultRootError) || undefined}
                        aria-describedby={
                          vaultRootError
                            ? "onboarding-vault-root-error"
                            : undefined
                        }
                        value={vaultRoot}
                        onChange={(e) => setVaultRoot(e.target.value)}
                        className={cn(
                          "pl-8 text-[13.5px] h-9",
                          vaultRootError &&
                            "border-[var(--status-error)] focus-visible:ring-[var(--status-error)]/30",
                        )}
                      />
                    </div>
                    <Button
                      variant="outline"
                      className="h-9"
                      onClick={handleChooseFolder}
                    >
                      <FolderOpen className="size-3.5" />
                      Choose Folder
                    </Button>
                  </div>
                  {vaultRootError && (
                    <p
                      id="onboarding-vault-root-error"
                      role="alert"
                      data-testid="onboarding-vault-root-error"
                      className="text-xs text-[var(--status-error)] font-medium leading-relaxed"
                    >
                      {vaultRootError}
                    </p>
                  )}
                </div>

                {/* Presets + live tree */}
                <div className="grid grid-cols-1 lg:grid-cols-12 gap-6">
                  <div className="lg:col-span-7 space-y-3">
                    <h3 className="text-xs font-semibold text-muted-foreground">
                      Folder organization
                    </h3>
                    <div
                      role="group"
                      aria-label="Folder organization preset"
                      className="divide-y divide-border rounded-lg border border-border overflow-hidden"
                    >
                      {LAYOUT_PRESETS.map((opt) => {
                        const selected = preset === opt.id;
                        return (
                          <button
                            key={opt.id}
                            type="button"
                            onClick={() => {
                              setPreset(opt.id);
                              if (opt.id !== "custom") {
                                setCustomTemplate(PRESET_TEMPLATES[opt.id]);
                              }
                            }}
                            aria-pressed={selected}
                            className={cn(
                              "w-full flex items-center justify-between gap-3 px-3.5 py-2.5 text-left cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/40",
                              TRANSITION_SURFACE,
                              selected
                                ? "bg-accent/55"
                                : "bg-card hover:bg-[var(--surface-hover)]",
                            )}
                          >
                            <div className="min-w-0">
                              <span className="block text-[13.5px] font-semibold tracking-[-0.01em] text-foreground">
                                {opt.title}
                              </span>
                              <span className="block text-xs text-muted-foreground mt-0.5 leading-relaxed">
                                {opt.subtitle}
                              </span>
                            </div>
                            <span
                              aria-hidden="true"
                              className={cn(
                                "size-4 rounded-full inline-flex items-center justify-center shrink-0 border",
                                TRANSITION_SURFACE,
                                selected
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
                      <div className="pt-1 space-y-2">
                        <Label htmlFor="onboarding-custom-template">
                          Custom Path Template
                        </Label>
                        <Input
                          id="onboarding-custom-template"
                          aria-invalid={
                            Boolean(customTemplateError) || undefined
                          }
                          aria-describedby={
                            customTemplateError
                              ? "onboarding-custom-template-error"
                              : undefined
                          }
                          value={customTemplate}
                          onChange={(e) => setCustomTemplate(e.target.value)}
                          placeholder="{term}/{course_code} - {course_name}/{category}"
                          className={cn(
                            "font-mono text-xs h-9",
                            customTemplateError &&
                              "border-[var(--status-error)] focus-visible:ring-[var(--status-error)]/30",
                          )}
                        />
                        {customTemplateError && (
                          <p
                            id="onboarding-custom-template-error"
                            role="alert"
                            data-testid="onboarding-custom-template-error"
                            className="text-xs text-[var(--status-error)] font-medium leading-relaxed"
                          >
                            {customTemplateError}
                          </p>
                        )}
                        <div className="flex flex-wrap items-center gap-1.5">
                          {TEMPLATE_TOKENS.map((tok) => (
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

                    <div className="flex items-center justify-between gap-3 pt-3 border-t border-border">
                      <label
                        htmlFor="onboarding-save-html"
                        className="text-[13.5px] text-secondary-foreground cursor-pointer select-none"
                      >
                        Also keep standalone{" "}
                        <code className="font-mono text-xs px-1 py-0.5 rounded bg-[var(--surface-sunken)] text-foreground">
                          .html
                        </code>{" "}
                        copies next to your Markdown files
                      </label>
                      <Switch
                        id="onboarding-save-html"
                        checked={saveHtmlOnDisk}
                        onCheckedChange={setSaveHtmlOnDisk}
                      />
                    </div>
                  </div>

                  <div className="lg:col-span-5 space-y-3">
                    <h3 className="text-xs font-semibold text-muted-foreground">
                      Folder preview
                    </h3>
                    <VaultLayoutTree
                      nodes={previewNodes}
                      vaultRoot={vaultRoot}
                      loading={previewLoading}
                      className="max-h-[260px]"
                    />
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 pt-4 border-t border-border">
                  <Button
                    variant="secondary"
                    onClick={handleExploreDemo}
                    disabled={demoBusy || step1Invalid}
                  >
                    {demoBusy ? "Loading Demo Vault…" : "Explore Demo Vault"}
                  </Button>
                  <Button
                    variant="default"
                    onClick={handleStep1Next}
                    disabled={step1Invalid}
                  >
                    Continue to Canvas Login
                    <ArrowRight className="size-3.5" />
                  </Button>
                </div>
              </div>
            )}

            {step === 2 && (
              <CanvasAccountAuthForm
                defaultBaseUrl=""
                defaultMethod={step2AuthMethod}
                onMethodChange={setStep2AuthMethod}
                externalError={authError}
                onConnected={handleAccountConnected}
                headerSlot={
                  <div>
                    <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                      Connect your Canvas account
                    </h2>
                    <p
                      data-testid="onboarding-step2-subtitle"
                      className="text-[13.5px] text-muted-foreground mt-0.5"
                    >
                      {step2AuthMethod === "pat"
                        ? "Connect directly with a read-only Canvas Personal Access Token from your account settings."
                        : "Sign in through your school's usual login window. No API token needed."}
                    </p>
                  </div>
                }
                footerSlot={
                  <div className="flex flex-wrap items-center justify-between gap-3 pt-4 border-t border-border">
                    <div className="flex items-center gap-2">
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => setStep(1)}
                      >
                        <ArrowLeft className="size-3.5" />
                        Back
                      </Button>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={handleExploreDemo}
                        disabled={demoBusy}
                      >
                        {demoBusy
                          ? "Loading Demo Vault…"
                          : "Explore Demo Vault"}
                      </Button>
                    </div>
                    {authStatus?.authenticated && (
                      <Button variant="default" onClick={() => setStep(3)}>
                        Choose Courses
                        <ArrowRight className="size-3.5" />
                      </Button>
                    )}
                  </div>
                }
              />
            )}

            {step === 3 && (
              <div className="space-y-5">
                <div>
                  <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                    Select courses to archive
                  </h2>
                  <p className="text-[13.5px] text-muted-foreground mt-0.5">
                    {authStatus?.institution?.userName
                      ? `Connected as ${authStatus.institution.userName} · `
                      : ""}
                    Archive current semesters and concluded past courses.
                  </p>
                </div>

                <RemoteCoursePicker
                  mode="initial"
                  courses={remoteCourses}
                  selectedIds={selectedIds}
                  onSelectedIdsChange={setSelectedIds}
                  loading={coursesLoading}
                  searchLabel="Filter courses"
                  className="gap-4"
                  listClassName="max-h-72 pr-1"
                />

                {/* Linked reading options */}
                <div className="border-t border-border pt-4 space-y-2.5">
                  <h3 className="text-xs font-semibold text-muted-foreground">
                    Linked readings
                  </h3>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <div className="flex items-center justify-between gap-3">
                      <label
                        htmlFor="harvest-pdfs-switch"
                        className="text-[13.5px] text-foreground cursor-pointer"
                      >
                        Save linked PDFs &amp; documents (up to {maxExternalMb}{" "}
                        MB)
                      </label>
                      <Switch
                        id="harvest-pdfs-switch"
                        checked={harvestPdfs}
                        onCheckedChange={setHarvestPdfs}
                      />
                    </div>
                    <div className="flex items-center justify-between gap-3">
                      <label
                        htmlFor="harvest-articles-switch"
                        className="text-[13.5px] text-foreground cursor-pointer"
                      >
                        Save public web articles for offline reading
                      </label>
                      <Switch
                        id="harvest-articles-switch"
                        checked={harvestArticles}
                        onCheckedChange={setHarvestArticles}
                      />
                    </div>
                  </div>
                </div>

                {authError && (
                  <div
                    role="alert"
                    className="px-3.5 py-2.5 rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] text-[var(--status-error)] text-[13.5px] font-medium"
                  >
                    {authError}
                  </div>
                )}

                <div className="flex items-center justify-between pt-4 border-t border-border">
                  <Button variant="ghost" size="sm" onClick={() => setStep(2)}>
                    <ArrowLeft className="size-3.5" />
                    Back
                  </Button>
                  <Button
                    variant="default"
                    size="lg"
                    onClick={handleStartArchiving}
                    disabled={startingSync || selectedIds.size === 0}
                  >
                    <Archive className="size-4" />
                    {startingSync
                      ? "Starting Archive…"
                      : `Start Archiving (${selectedIds.size})`}
                  </Button>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
