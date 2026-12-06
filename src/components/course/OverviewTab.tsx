import { useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  BookMarked,
  BookOpen,
  ChevronDown,
  Code2,
  ExternalLink,
  FileCheck2,
  FileText,
  Film,
  FolderOpen,
  Globe,
  HardDrive,
  Link2,
  Megaphone,
  MessageSquareText,
  Plug,
  Plus,
  RefreshCw,
  Search,
  Settings2,
} from "lucide-react";
import type {
  CourseExternalTool,
  CourseNotebookSummary,
  CourseOverview,
  ExternalAccount,
  ExternalCourseLink,
} from "../../lib/types";
import { formatDate, formatBytes } from "../../lib/aurora";
import { formatLibraryCategory } from "../../lib/format";
import {
  getPlatformInfo,
  partitionCourseExternalTools,
  type NormalizedExternalTool,
} from "../../lib/external-platforms";
import { toast } from "sonner";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import {
  useExternalAccounts,
  useExternalLinksForAccounts,
  useExternalSyncActions,
} from "../../lib/use-external-sync";
import { cn } from "@/lib/utils";
import { useNotebookStore } from "../../stores/notebook-store";
import { useUiStore } from "../../stores/ui-store";
import { AnchoredMenu } from "../ui";
import { PageArticleReader } from "../readers";
import { renderLibraryItemIcon } from "./AllReadingsView";

export interface OverviewTabProps {
  overview: CourseOverview;
}

function renderExternalToolIcon(
  kind: CourseExternalTool["platformKind"],
  className = "size-3.5",
) {
  switch (kind) {
    case "gradescope":
      return (
        <FileCheck2
          className={cn(className, "text-[var(--status-info)] shrink-0")}
        />
      );
    case "github":
      return <Code2 className={cn(className, "text-foreground/80 shrink-0")} />;
    case "ed_discussion":
    case "piazza":
      return (
        <MessageSquareText
          className={cn(className, "text-[var(--status-info)] shrink-0")}
        />
      );
    case "google_drive":
    case "onedrive":
      return (
        <HardDrive
          className={cn(className, "text-[var(--status-info)] shrink-0")}
        />
      );
    case "hbsp":
    case "courseware":
      return (
        <BookOpen
          className={cn(className, "text-[var(--status-warning)] shrink-0")}
        />
      );
    case "video_stream":
      return (
        <Film
          className={cn(className, "text-[var(--status-purple)] shrink-0")}
        />
      );
    default:
      return (
        <Globe className={cn(className, "text-muted-foreground shrink-0")} />
      );
  }
}

function getPortalSubtleKind(tool: NormalizedExternalTool): string | null {
  const info = getPlatformInfo(tool.platformKind);
  if (info.kind === "other") return null;
  const lowerLabel = tool.displayLabel.toLowerCase();
  const lowerShort = info.shortLabel.toLowerCase();
  if (lowerLabel.includes(lowerShort)) return null;
  return info.shortLabel;
}

export function OverviewTab({ overview }: OverviewTabProps) {
  const openInspector = useUiStore((s) => s.openInspector);
  const setActiveCourseTab = useUiStore((s) => s.setActiveCourseTab);
  const openSettings = useUiStore((s) => s.openSettings);
  const openExternalMappingModal = useUiStore(
    (s) => s.openExternalMappingModal,
  );
  const openCreateNotebookModal = useNotebookStore((s) => s.openCreateModal);
  const openAppendNotebookModal = useNotebookStore((s) => s.openAppendModal);
  const queryClient = useQueryClient();
  const { course } = overview;

  const [portalsMenuOpen, setPortalsMenuOpen] = useState(false);
  const [portalQuery, setPortalQuery] = useState("");
  const portalsAnchorRef = useRef<HTMLButtonElement | null>(null);

  const [moreNotebooksOpen, setMoreNotebooksOpen] = useState(false);
  const moreNotebooksAnchorRef = useRef<HTMLButtonElement | null>(null);

  const { data: courseNotebooks = [] } = useQuery({
    queryKey: ["course-notebooks", course.id],
    queryFn: () => ipc.notebookListCourseNotebooks(course.id),
  });

  async function handleOpenNotebook(nb: CourseNotebookSummary) {
    if (nb.deliveryMode === "gemini_api" && nb.webUrl) {
      await openExternalUrl(nb.webUrl);
      return;
    }
    if (nb.localPackPath) {
      try {
        await ipc.notebookRevealPackDir(nb.localPackPath);
      } catch (err) {
        toast.error(normalizeIpcError(err).message);
      }
      return;
    }
    await openExternalUrl("https://notebook.google.com");
  }

  const { data: externalAccounts = [] } = useExternalAccounts();
  const { activeAccounts, linksByAccount } =
    useExternalLinksForAccounts(externalAccounts);
  const {
    externalSnapshot,
    isExternalRunning,
    starting: startingExternalSync,
    startExternalSync,
  } = useExternalSyncActions();

  const { integrations, portals } = useMemo(
    () => partitionCourseExternalTools(overview.externalTools ?? []),
    [overview.externalTools],
  );

  const hasExternalTools = integrations.length > 0 || portals.length > 0;
  const hasNotebooks = courseNotebooks.length > 0;

  // When 0 syncable integrations exist, surface up to 2 top academic portals inline;
  // when syncable integrations exist, keep the inline bar focused on integrations + 1 menu trigger.
  const inlinePortals =
    integrations.length === 0
      ? portals.length <= 2
        ? portals
        : portals.slice(0, 2)
      : [];
  const collapsedPortalsCount =
    integrations.length > 0
      ? portals.length
      : Math.max(0, portals.length - inlinePortals.length);

  const filteredPortals = useMemo(() => {
    const q = portalQuery.trim().toLowerCase();
    if (!q) return portals;
    return portals.filter(
      (p) =>
        p.displayLabel.toLowerCase().includes(q) ||
        p.rawLabel.toLowerCase().includes(q) ||
        (p.externalDomain ?? "").includes(q),
    );
  }, [portals, portalQuery]);

  const primaryNotebook = courseNotebooks[0];
  const extraNotebooks = courseNotebooks.slice(1);

  return (
    <div className="space-y-4">
      {/* Two-Zone Course Companion Split Card: explicit labels, hairline split, zero nested borders */}
      {(hasExternalTools || hasNotebooks) && (
        <div
          data-testid="overview-companion-ribbon"
          className={cn(
            "rounded-xl border border-border/70 bg-card overflow-hidden grid grid-cols-1",
            hasExternalTools &&
              hasNotebooks &&
              "@[680px]:grid-cols-[minmax(0,1fr)_minmax(240px,auto)] @4xl:grid-cols-12 divide-y @[680px]:divide-y-0 @[680px]:divide-x divide-border",
          )}
        >
          {/* Left Zone: External Platforms (Syncable Integrations + Deduplicated Course Tools) */}
          {hasExternalTools && (
            <section
              aria-label="External Platforms Detected"
              data-testid="external-platforms-detected-strip"
              className={cn(
                "px-4 py-3 space-y-2 min-w-0",
                hasNotebooks && "@4xl:col-span-8",
              )}
            >
              <div className="flex items-center justify-between gap-3">
                <h2 className="inline-flex items-center gap-1.5 text-[13px] font-semibold tracking-[-0.01em] text-foreground">
                  <Plug className="size-3.5 text-muted-foreground shrink-0" />
                  <span>External platforms</span>
                </h2>
                <button
                  type="button"
                  aria-label="Connect Platforms"
                  onClick={() => openSettings("integrations")}
                  className="inline-flex items-center gap-1 text-[13px] font-medium text-muted-foreground hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0"
                >
                  <Settings2 className="size-3 shrink-0" />
                  <span>Manage</span>
                </button>
              </div>

              <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                {integrations.map((tool) => {
                  const info = getPlatformInfo(tool.platformKind);
                  const matchingPlatformAccounts = activeAccounts.filter(
                    (a) => a.platform === tool.platformKind,
                  );
                  let matchedAccount: ExternalAccount | undefined;
                  let matchedLink: ExternalCourseLink | undefined;
                  for (const acct of matchingPlatformAccounts) {
                    const found = (linksByAccount.get(acct.id) ?? []).find(
                      (l) => l.courseId === course.id && l.syncEnabled,
                    );
                    if (found) {
                      matchedAccount = acct;
                      matchedLink = found;
                      break;
                    }
                  }
                  if (!matchedAccount) {
                    matchedAccount = matchingPlatformAccounts[0];
                  }
                  const isToolSyncing =
                    Boolean(matchedAccount) &&
                    isExternalRunning &&
                    (!externalSnapshot.accountId ||
                      externalSnapshot.accountId === matchedAccount?.id);

                  return (
                    <div
                      key={tool.id}
                      data-testid={`detected-tool-chip-${tool.platformKind}`}
                      className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--surface-sunken)] px-2.5 h-7.5 text-[13px] text-foreground min-w-0"
                    >
                      {renderExternalToolIcon(tool.platformKind)}
                      <span
                        className="font-medium truncate max-w-[160px]"
                        title={tool.rawLabel}
                      >
                        {tool.displayLabel}
                      </span>

                      <span
                        aria-hidden="true"
                        className="text-muted-foreground/45 select-none"
                      >
                        ·
                      </span>

                      {matchedAccount && matchedLink ? (
                        <button
                          type="button"
                          aria-label={`Sync ${info.label}`}
                          disabled={isExternalRunning || startingExternalSync}
                          onClick={() =>
                            void startExternalSync(
                              {
                                accountId: matchedAccount.id,
                                courseId: course.id,
                              },
                              info.label,
                            )
                          }
                          className="inline-flex items-center gap-1 font-medium text-primary hover:text-[var(--primary-hover)] disabled:opacity-50 cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0"
                        >
                          <RefreshCw
                            className={cn(
                              "size-3",
                              isToolSyncing && "motion-safe:animate-spin",
                            )}
                          />
                          <span>{isToolSyncing ? "Syncing…" : "Sync"}</span>
                        </button>
                      ) : matchedAccount ? (
                        <button
                          type="button"
                          aria-label={`Map Course for ${info.label}`}
                          onClick={() =>
                            openExternalMappingModal(matchedAccount.id)
                          }
                          className="inline-flex items-center gap-1 font-medium text-primary hover:text-[var(--primary-hover)] cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0"
                        >
                          <Link2 className="size-3" />
                          <span>Map course</span>
                        </button>
                      ) : (
                        <button
                          type="button"
                          aria-label={`Connect ${info.label}`}
                          onClick={() => openSettings("integrations")}
                          className="inline-flex items-center gap-1 font-medium text-primary hover:text-[var(--primary-hover)] cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0"
                        >
                          <span>Connect</span>
                        </button>
                      )}

                      {tool.launchUrl && (
                        <button
                          type="button"
                          aria-label={`Open ${tool.displayLabel}`}
                          title={`Open ${tool.displayLabel} in browser`}
                          onClick={() => void openExternalUrl(tool.launchUrl!)}
                          className="p-0.5 -mr-0.5 rounded-sm text-muted-foreground/75 hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0"
                        >
                          <ExternalLink className="size-3" />
                        </button>
                      )}
                    </div>
                  );
                })}

                {/* Inline quick-launch portals when 0 syncable integrations exist */}
                {inlinePortals.map((portal) => (
                  <div
                    key={portal.id}
                    data-testid={`detected-tool-chip-${portal.platformKind}`}
                    className="inline-flex items-center rounded-lg bg-[var(--surface-sunken)] px-2.5 h-7.5 text-[13px] min-w-0"
                  >
                    {portal.launchUrl ? (
                      <button
                        type="button"
                        aria-label={`Open ${portal.displayLabel}`}
                        title={portal.rawLabel}
                        onClick={() => void openExternalUrl(portal.launchUrl!)}
                        className="inline-flex items-center gap-1.5 font-medium text-foreground hover:text-primary cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] min-w-0"
                      >
                        {renderExternalToolIcon(portal.platformKind)}
                        <span className="truncate max-w-[168px]">
                          {portal.displayLabel}
                        </span>
                        <ExternalLink className="size-3 text-muted-foreground/75 shrink-0" />
                      </button>
                    ) : (
                      <span className="inline-flex items-center gap-1.5 font-medium text-foreground min-w-0">
                        {renderExternalToolIcon(portal.platformKind)}
                        <span className="truncate max-w-[168px]">
                          {portal.displayLabel}
                        </span>
                      </span>
                    )}
                  </div>
                ))}

                {/* Progressive disclosure menu for additional LTI tools & portals */}
                {collapsedPortalsCount > 0 && (
                  <>
                    <button
                      ref={portalsAnchorRef}
                      type="button"
                      data-testid="course-portals-menu-trigger"
                      aria-haspopup="menu"
                      aria-expanded={portalsMenuOpen}
                      onClick={() => {
                        setPortalsMenuOpen((v) => !v);
                        setPortalQuery("");
                      }}
                      className="inline-flex items-center gap-1.5 rounded-lg bg-[var(--surface-sunken)] hover:bg-[var(--surface-hover)] px-2.5 h-7.5 text-[13px] font-medium text-secondary-foreground hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] tabular-nums shrink-0"
                    >
                      <Globe className="size-3.5 text-muted-foreground shrink-0" />
                      <span>
                        {integrations.length > 0 || inlinePortals.length > 0
                          ? `+${collapsedPortalsCount} more ${collapsedPortalsCount === 1 ? "tool" : "tools"}`
                          : `${portals.length} course ${portals.length === 1 ? "tool" : "tools"}`}
                      </span>
                      <ChevronDown className="size-3 text-muted-foreground shrink-0" />
                    </button>

                    <AnchoredMenu
                      open={portalsMenuOpen}
                      onClose={() => setPortalsMenuOpen(false)}
                      anchorRef={portalsAnchorRef}
                      align="start"
                      ariaLabel="External course tools"
                      width={320}
                      className="p-0 overflow-hidden"
                    >
                      <div
                        data-testid="course-portals-menu"
                        className="flex flex-col"
                      >
                        <div className="px-3 py-2 border-b border-border bg-[var(--surface-sunken)]/45 flex items-center justify-between gap-2">
                          <span className="text-[12px] font-semibold text-muted-foreground">
                            External course tools ({portals.length})
                          </span>
                          <span className="text-[12px] text-muted-foreground">
                            Opens in browser
                          </span>
                        </div>

                        {portals.length >= 6 && (
                          <div className="px-2.5 py-2 border-b border-border flex items-center gap-2">
                            <Search className="size-3.5 text-muted-foreground shrink-0" />
                            <input
                              type="text"
                              value={portalQuery}
                              onChange={(e) => setPortalQuery(e.target.value)}
                              placeholder="Filter course tools…"
                              aria-label="Filter course links"
                              className="w-full bg-transparent text-[13px] text-foreground placeholder:text-muted-foreground outline-none"
                            />
                          </div>
                        )}

                        <div className="max-h-64 overflow-y-auto py-1">
                          {filteredPortals.length === 0 ? (
                            <p className="px-3 py-3 text-[13px] text-muted-foreground">
                              No matching course tools.
                            </p>
                          ) : (
                            filteredPortals.map((portal) => {
                              const subtleKind = getPortalSubtleKind(portal);
                              return (
                                <button
                                  key={portal.id}
                                  type="button"
                                  role="menuitem"
                                  disabled={!portal.launchUrl}
                                  title={portal.rawLabel}
                                  onClick={() => {
                                    if (portal.launchUrl) {
                                      void openExternalUrl(portal.launchUrl);
                                    }
                                    setPortalsMenuOpen(false);
                                  }}
                                  className="w-full px-3 py-1.5 text-left text-[13px] flex items-center justify-between gap-2.5 hover:bg-[var(--surface-hover)] disabled:opacity-55 cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
                                >
                                  <span className="inline-flex items-center gap-2 min-w-0">
                                    {renderExternalToolIcon(
                                      portal.platformKind,
                                    )}
                                    <span className="font-medium text-foreground truncate">
                                      {portal.displayLabel}
                                    </span>
                                  </span>
                                  <span className="inline-flex items-center gap-1.5 text-muted-foreground shrink-0">
                                    {subtleKind && (
                                      <span className="text-[12px]">
                                        {subtleKind}
                                      </span>
                                    )}
                                    {portal.launchUrl && (
                                      <ExternalLink className="size-3 shrink-0" />
                                    )}
                                  </span>
                                </button>
                              );
                            })
                          )}
                        </div>

                        <div className="border-t border-border px-3 py-1.5 bg-[var(--surface-sunken)]/45">
                          <button
                            type="button"
                            role="menuitem"
                            onClick={() => {
                              setPortalsMenuOpen(false);
                              openSettings("integrations");
                            }}
                            className="w-full py-1 text-left text-[13px] font-medium text-secondary-foreground hover:text-primary flex items-center gap-2 cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]"
                          >
                            <Settings2 className="size-3.5 text-muted-foreground shrink-0" />
                            <span>Manage platform integrations…</span>
                          </button>
                        </div>
                      </div>
                    </AnchoredMenu>
                  </>
                )}
              </div>
            </section>
          )}

          {/* Right Zone: Study Notebooks (rendered conditionally when >=1 notebook exists) */}
          {hasNotebooks && primaryNotebook && (
            <section
              aria-label="Study Notebooks"
              data-testid="overview-study-notebooks-strip"
              className={cn(
                "px-4 py-3 space-y-2 min-w-0",
                hasExternalTools && "@4xl:col-span-4",
              )}
            >
              <div className="flex items-center justify-between gap-4">
                <h2 className="inline-flex items-center gap-1.5 text-[13px] font-semibold tracking-[-0.01em] text-foreground">
                  <BookMarked className="size-3.5 text-primary shrink-0" />
                  <span>Study notebooks</span>
                </h2>
                <button
                  type="button"
                  aria-label="New Notebook"
                  onClick={() => openCreateNotebookModal(course.id)}
                  className="inline-flex items-center gap-1 text-[13px] font-medium text-muted-foreground hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0"
                >
                  <Plus className="size-3.5 shrink-0" />
                  <span>New</span>
                </button>
              </div>

              <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                {(() => {
                  const displayTitle = primaryNotebook.title;
                  const pendingTotal =
                    primaryNotebook.pendingNewCount +
                    primaryNotebook.pendingModifiedCount;
                  const hasPendingSync =
                    primaryNotebook.deliveryMode === "gemini_api" &&
                    pendingTotal > 0;
                  return (
                    <div
                      data-testid={`overview-notebook-chip-${primaryNotebook.id}`}
                      className="inline-flex flex-wrap items-center gap-x-2.5 gap-y-1 rounded-lg bg-[var(--surface-sunken)] px-2.5 py-1 min-h-7.5 text-[13px] min-w-0"
                    >
                      <button
                        type="button"
                        aria-label={`Open ${displayTitle}`}
                        title={`Open ${displayTitle}`}
                        onClick={() => void handleOpenNotebook(primaryNotebook)}
                        className="inline-flex items-center gap-1.5 font-medium text-foreground hover:text-primary cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] min-w-0"
                      >
                        <span className="truncate max-w-[180px]">
                          {displayTitle}
                        </span>
                        {primaryNotebook.deliveryMode === "gemini_api" ? (
                          <ExternalLink className="size-3 text-muted-foreground/75 shrink-0" />
                        ) : (
                          <FolderOpen className="size-3 text-muted-foreground/75 shrink-0" />
                        )}
                      </button>

                      <div className="inline-flex flex-wrap items-center gap-x-2.5 gap-y-1">
                        {hasPendingSync && (
                          <button
                            type="button"
                            aria-label={`Sync ${pendingTotal} new sources to ${displayTitle}`}
                            onClick={() =>
                              openAppendNotebookModal(
                                course.id,
                                primaryNotebook.id,
                                false,
                              )
                            }
                            className="inline-flex items-center gap-1 font-medium text-primary hover:text-[var(--primary-hover)] cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] tabular-nums shrink-0"
                          >
                            <RefreshCw className="size-3" />
                            <span>Sync +{pendingTotal}</span>
                          </button>
                        )}

                        <button
                          type="button"
                          aria-label={`Add sources to ${displayTitle}`}
                          data-testid={`overview-notebook-add-sources-btn-${primaryNotebook.id}`}
                          onClick={() =>
                            openAppendNotebookModal(
                              course.id,
                              primaryNotebook.id,
                              true,
                            )
                          }
                          className={cn(
                            "inline-flex items-center gap-1 font-medium cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] shrink-0",
                            hasPendingSync
                              ? "text-muted-foreground hover:text-foreground"
                              : "text-primary hover:text-[var(--primary-hover)]",
                          )}
                        >
                          <Plus className="size-3" />
                          <span>Add sources</span>
                        </button>
                      </div>
                    </div>
                  );
                })()}

                {extraNotebooks.length > 0 && (
                  <>
                    <button
                      ref={moreNotebooksAnchorRef}
                      type="button"
                      aria-haspopup="menu"
                      aria-expanded={moreNotebooksOpen}
                      onClick={() => setMoreNotebooksOpen((v) => !v)}
                      className="inline-flex items-center gap-1 rounded-lg bg-[var(--surface-sunken)] hover:bg-[var(--surface-hover)] px-2 h-7.5 text-[13px] font-medium text-muted-foreground hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] tabular-nums shrink-0"
                    >
                      <span>+{extraNotebooks.length} more</span>
                      <ChevronDown className="size-3" />
                    </button>

                    <AnchoredMenu
                      open={moreNotebooksOpen}
                      onClose={() => setMoreNotebooksOpen(false)}
                      anchorRef={moreNotebooksAnchorRef}
                      ariaLabel="Additional study notebooks"
                      width={280}
                    >
                      {extraNotebooks.map((nb) => {
                        const title = nb.title;
                        const pending =
                          nb.pendingNewCount + nb.pendingModifiedCount;
                        return (
                          <div
                            key={nb.id}
                            data-testid={`overview-notebook-chip-${nb.id}`}
                            className="px-3 py-1.5 flex items-center justify-between gap-2 text-[13px]"
                          >
                            <button
                              type="button"
                              role="menuitem"
                              aria-label={`Open ${title}`}
                              onClick={() => {
                                setMoreNotebooksOpen(false);
                                void handleOpenNotebook(nb);
                              }}
                              className="inline-flex items-center gap-2 font-medium text-foreground hover:text-primary truncate cursor-pointer transition-colors duration-[var(--duration-fast)]"
                            >
                              <BookMarked className="size-3.5 text-primary shrink-0" />
                              <span className="truncate">{title}</span>
                            </button>
                            <div className="inline-flex items-center gap-2 shrink-0">
                              {nb.deliveryMode === "gemini_api" &&
                                pending > 0 && (
                                  <button
                                    type="button"
                                    aria-label={`Sync ${pending} new sources to ${title}`}
                                    onClick={() => {
                                      setMoreNotebooksOpen(false);
                                      openAppendNotebookModal(
                                        course.id,
                                        nb.id,
                                        false,
                                      );
                                    }}
                                    className="text-[13px] font-medium text-primary hover:text-[var(--primary-hover)] tabular-nums shrink-0 cursor-pointer"
                                  >
                                    +{pending}
                                  </button>
                                )}
                              <button
                                type="button"
                                aria-label={`Add sources to ${title}`}
                                data-testid={`overview-notebook-add-sources-btn-${nb.id}`}
                                onClick={() => {
                                  setMoreNotebooksOpen(false);
                                  openAppendNotebookModal(
                                    course.id,
                                    nb.id,
                                    true,
                                  );
                                }}
                                className="inline-flex items-center gap-0.5 text-xs font-medium text-muted-foreground hover:text-foreground shrink-0 cursor-pointer"
                              >
                                <Plus className="size-3" />
                                <span>Add</span>
                              </button>
                            </div>
                          </div>
                        );
                      })}
                    </AnchoredMenu>
                  </>
                )}
              </div>
            </section>
          )}
        </div>
      )}

      {/* Main overview grid: Syllabus + Sidebar widgets */}
      <div className="grid grid-cols-1 @4xl:grid-cols-12 gap-5 items-start">
        {/* Syllabus: a single reading surface, no nested card borders */}
        <section
          aria-label="Course syllabus"
          className="@4xl:col-span-8 min-w-0 overflow-hidden rounded-xl border border-border/70 bg-card"
        >
          {overview.syllabusMarkdown ? (
            <PageArticleReader
              title="Course Syllabus"
              headingLevel="h2"
              subtitle={
                course.instructorNames.length > 0
                  ? `Instructors: ${course.instructorNames.join(", ")}`
                  : null
              }
              bodyMarkdown={overview.syllabusMarkdown}
              snapshotAssetUrl={overview.syllabusSnapshotAssetUrl}
              localMdPath={overview.syllabusMdPath}
              courseId={course.id}
              referencedResources={overview.syllabusReferencedResources}
              onOpenFile={(file) =>
                openInspector({
                  kind: "library_item",
                  item: file,
                  title: file.title,
                })
              }
              onOpenResource={(res) =>
                openInspector({
                  kind: "linked_resource",
                  resourceId: res.id,
                  courseId: course.id,
                  title: res.title ?? res.originalUrl,
                })
              }
              onResourceUpdated={() => {
                void queryClient.invalidateQueries({
                  queryKey: ["course-overview", course.id],
                });
              }}
            />
          ) : (
            <div className="p-5">
              <h2 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
                Course syllabus
              </h2>
              <p className="mt-1 text-[13.5px] text-muted-foreground">
                No syllabus text was published on Canvas for this course.
              </p>
            </div>
          )}
        </section>

        {/* Latest announcements + recent readings */}
        <div className="@4xl:col-span-4 min-w-0 space-y-6">
          <section aria-labelledby="overview-announcements-heading">
            <div className="flex items-center justify-between gap-2 pb-2">
              <h2
                id="overview-announcements-heading"
                className="flex items-center gap-1.5 text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground"
              >
                <Megaphone className="size-3.5 text-muted-foreground" />
                Latest announcements
              </h2>
              <button
                type="button"
                onClick={() => setActiveCourseTab("posts")}
                className="text-[13px] font-medium text-muted-foreground hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)]"
              >
                View all
              </button>
            </div>
            {overview.latestAnnouncements.length === 0 ? (
              <p className="rounded-xl bg-[var(--surface-sunken)] px-4 py-3 text-[13.5px] text-muted-foreground">
                No announcements archived.
              </p>
            ) : (
              <div className="divide-y divide-border overflow-hidden rounded-xl border border-border/70 bg-card">
                {overview.latestAnnouncements.slice(0, 3).map((post) => (
                  <button
                    key={post.id}
                    type="button"
                    onClick={() =>
                      openInspector({
                        kind: "post",
                        postId: post.id,
                        courseId: course.id,
                        title: post.title,
                      })
                    }
                    className="w-full text-left px-4 py-2.5 hover:bg-[var(--surface-hover)] transition-colors duration-150 cursor-pointer"
                  >
                    <p className="text-[13.5px] font-medium text-foreground line-clamp-1">
                      {post.title}
                    </p>
                    {post.postedAt && (
                      <p className="text-[13px] text-muted-foreground mt-0.5 tabular-nums">
                        {formatDate(post.postedAt)}
                      </p>
                    )}
                  </button>
                ))}
              </div>
            )}
          </section>

          <section aria-labelledby="overview-readings-heading">
            <div className="flex items-center justify-between gap-2 pb-2">
              <h2
                id="overview-readings-heading"
                className="flex items-center gap-1.5 text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground"
              >
                <FileText className="size-3.5 text-muted-foreground" />
                Recent readings
              </h2>
              <button
                type="button"
                onClick={() => setActiveCourseTab("readings")}
                className="text-[13px] font-medium text-muted-foreground hover:text-foreground cursor-pointer transition-colors duration-[var(--duration-fast)]"
              >
                Library
              </button>
            </div>
            {overview.recentFiles.length === 0 ? (
              <p className="rounded-xl bg-[var(--surface-sunken)] px-4 py-3 text-[13.5px] text-muted-foreground">
                No files archived yet.
              </p>
            ) : (
              <div className="divide-y divide-border overflow-hidden rounded-xl border border-border/70 bg-card">
                {overview.recentFiles.slice(0, 4).map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => {
                      if (
                        item.source === "web_article" ||
                        item.source === "bookmark" ||
                        item.source === "external_file"
                      ) {
                        openInspector({
                          kind: "linked_resource",
                          resourceId: item.id,
                          courseId: course.id,
                          title: item.title,
                        });
                      } else {
                        openInspector({
                          kind: "library_item",
                          item,
                          title: item.title,
                        });
                      }
                    }}
                    className="w-full flex items-start gap-2.5 text-left px-4 py-2.5 hover:bg-[var(--surface-hover)] transition-colors duration-150 cursor-pointer"
                  >
                    <span className="mt-0.5 shrink-0">
                      {renderLibraryItemIcon(item)}
                    </span>
                    <div className="min-w-0 flex-1">
                      <p className="text-[13.5px] font-medium text-foreground truncate">
                        {item.title}
                      </p>
                      <p className="text-[13px] text-muted-foreground tabular-nums truncate">
                        {item.sizeBytes
                          ? formatBytes(item.sizeBytes)
                          : `${item.domain ?? "Saved"} · ${formatLibraryCategory(item.category)}`}
                        {item.sizeBytes
                          ? ` · ${formatLibraryCategory(item.category)}`
                          : ""}
                      </p>
                    </div>
                  </button>
                ))}
              </div>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}
