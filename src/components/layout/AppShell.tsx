import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import { CheckCircle2, ExternalLink, FolderOpen, X } from "lucide-react";
import { toast as sonnerToast } from "sonner";
import { cn } from "@/lib/utils";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import { isMacOs } from "../../lib/platform";
import { useNotebookStore } from "../../stores/notebook-store";
import { useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
import { useUpdateStore } from "../../stores/update-store";
import { LeftRail } from "./LeftRail";
import { SplitInspector } from "./SplitInspector";
import { WindowTitleBar } from "./WindowTitleBar";
import { useShellLayout } from "./shell-layout";
import { HomeDashboard } from "../dashboard/HomeDashboard";
import { CourseHub } from "../course/CourseHub";
import { AllReadingsView } from "../course/AllReadingsView";
import { GlobalMyWorkView } from "../my-work/GlobalMyWorkView";
import { SyncDrawer, SyncView } from "../sync/SyncDrawer";
import { SessionExpiredModal } from "../sync/SessionExpiredModal";
import { SettingsView } from "../settings/SettingsView";
import { CommandPalette } from "../search/CommandPalette";
import { AddCoursesDialog } from "../accounts/AddCoursesDialog";
import { AddAccountDialog } from "../accounts/AddAccountDialog";
import { ExternalCourseMappingDialog } from "../accounts/ExternalCourseMappingDialog";
import { GeminiNotebookModal, NotebookExportProgressBar } from "../notebook";
import { UpdateModal } from "../updates";
import { Button, Dialog, DialogOverlay, DialogPortal } from "../ui";

export function AppShell() {
  const activeView = useUiStore((s) => s.activeView);
  const activeCourseId = useUiStore((s) => s.activeCourseId);
  const closeInspector = useUiStore((s) => s.closeInspector);
  const commandPaletteOpen = useUiStore((s) => s.commandPaletteOpen);
  const setCommandPaletteOpen = useUiStore((s) => s.setCommandPaletteOpen);
  const syncDrawerOpen = useUiStore((s) => s.syncDrawerOpen);
  const setSyncDrawerOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const mobileNavOpen = useUiStore((s) => s.mobileNavOpen);
  const setMobileNavOpen = useUiStore((s) => s.setMobileNavOpen);
  const setAppShellMounted = useUiStore((s) => s.setAppShellMounted);
  const toastMessage = useUiStore((s) => s.toast);
  const clearToast = useUiStore((s) => s.clearToast);
  const subscribeNotebookEvents = useNotebookStore((s) => s.subscribeToEvents);
  const refreshNotebookExportStatus = useNotebookStore(
    (s) => s.refreshExportStatus,
  );
  const lastNotebookFinished = useNotebookStore((s) => s.lastFinishedEvent);
  const clearLastNotebookFinished = useNotebookStore(
    (s) => s.clearLastFinishedEvent,
  );
  const externalFinishedKey = useSyncStore((s) =>
    s.externalSnapshot.status !== "idle" &&
    s.externalSnapshot.status !== "running" &&
    s.externalSnapshot.finishedAt
      ? `${s.externalSnapshot.runId ?? ""}:${s.externalSnapshot.finishedAt}`
      : null,
  );
  const queryClient = useQueryClient();
  const prevExternalFinishedKeyRef = useRef<string | null>(externalFinishedKey);
  const mainScrollRef = useRef<HTMLDivElement | null>(null);

  const {
    breakpoint,
    inspectorOpen,
    railInline,
    hideMainStage,
    revealRail,
    toggleRail,
  } = useShellLayout();

  const isNarrow = breakpoint === "narrow";
  // In narrow mode the inspector is a full-viewport sheet covering the stage.
  const stageCovered = isNarrow && inspectorOpen;

  // Let child views know they are hosted inside the shell (SplitInspector routing)
  useEffect(() => {
    setAppShellMounted(true);
    return () => setAppShellMounted(false);
  }, [setAppShellMounted]);

  // The slide-over drawer only exists while the inline rail is unavailable
  useEffect(() => {
    if (railInline && useUiStore.getState().mobileNavOpen) {
      setMobileNavOpen(false);
    }
  }, [railInline, setMobileNavOpen]);

  // Reset main stage scroll offset on top-level navigation changes
  useEffect(() => {
    if (mainScrollRef.current) {
      mainScrollRef.current.scrollTop = 0;
    }
  }, [activeView, activeCourseId]);

  // Global keyboard shortcuts: Cmd/Ctrl+K, Cmd/Ctrl+\, Esc
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setCommandPaletteOpen(!useUiStore.getState().commandPaletteOpen);
        return;
      }
      if (mod && e.key === "\\") {
        e.preventDefault();
        toggleRail();
        return;
      }
      if (e.key === "Escape") {
        if (e.defaultPrevented) {
          return;
        }
        const ui = useUiStore.getState();
        if (
          ui.addAccountModal.open ||
          ui.addCoursesModal.open ||
          ui.externalMappingModal.open ||
          ui.mobileNavOpen ||
          useNotebookStore.getState().modalState.open ||
          useUpdateStore.getState().modalOpen
        ) {
          return;
        }
        if (ui.commandPaletteOpen) {
          setCommandPaletteOpen(false);
        } else if (ui.syncDrawerOpen) {
          setSyncDrawerOpen(false);
        } else if (ui.inspectorStack.length > 0) {
          closeInspector();
        }
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [setCommandPaletteOpen, toggleRail, setSyncDrawerOpen, closeInspector]);

  // Invalidate affected workspace views whenever an external platform sync finishes
  useEffect(() => {
    if (
      externalFinishedKey &&
      externalFinishedKey !== prevExternalFinishedKeyRef.current
    ) {
      void queryClient.invalidateQueries({ queryKey: ["external-accounts"] });
      void queryClient.invalidateQueries({ queryKey: ["course-assignments"] });
      void queryClient.invalidateQueries({ queryKey: ["assignment-detail"] });
      void queryClient.invalidateQueries({
        queryKey: ["course-external-submissions"],
      });
      void queryClient.invalidateQueries({ queryKey: ["course-posts"] });
      void queryClient.invalidateQueries({ queryKey: ["post-detail"] });
      void queryClient.invalidateQueries({ queryKey: ["global-my-work"] });
      void queryClient.invalidateQueries({ queryKey: ["global-my-work-all"] });
      void queryClient.invalidateQueries({ queryKey: ["courses"] });
    }
    prevExternalFinishedKeyRef.current = externalFinishedKey;
  }, [externalFinishedKey, queryClient]);

  // Subscribe to global Gemini Notebook export progress & completion events
  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let mounted = true;
    void refreshNotebookExportStatus();
    void subscribeNotebookEvents().then((unlisten) => {
      if (mounted) {
        cleanup = unlisten;
      } else {
        unlisten();
      }
    });
    return () => {
      mounted = false;
      cleanup?.();
    };
  }, [subscribeNotebookEvents, refreshNotebookExportStatus]);

  // Surface completion toast & refresh course notebooks when an export finishes
  useEffect(() => {
    if (!lastNotebookFinished) return;
    const ev = lastNotebookFinished;
    void queryClient.invalidateQueries({ queryKey: ["course-notebooks"] });
    void queryClient.invalidateQueries({
      queryKey: ["course-notebooks", ev.courseId],
    });

    const primaryUrl = ev.webUrls[0];
    const primaryPackPath = ev.localPackPaths[0];

    if (ev.status === "completed") {
      if (ev.deliveryMode === "local_pack") {
        const folderName =
          primaryPackPath?.split(/[\\/]/).filter(Boolean).pop() ??
          "Notebook Pack";
        const fileWord = ev.sourcesUploaded === 1 ? "file" : "files";
        sonnerToast.custom(
          (toastId) => (
            <div
              role="status"
              data-testid="local-pack-completion-toast"
              className="w-[356px] max-w-[calc(100vw-2rem)] rounded-lg border border-border bg-popover text-popover-foreground shadow-md p-3.5 text-xs font-sans space-y-2.5"
            >
              <div className="flex items-start gap-2.5">
                <CheckCircle2
                  className="size-4 shrink-0 text-[var(--status-success)] mt-0.5"
                  aria-hidden="true"
                />
                <div className="min-w-0 flex-1 space-y-0.5">
                  <p className="font-medium text-popover-foreground leading-snug break-words">
                    Saved {ev.sourcesUploaded} study {fileWord} to {folderName}
                  </p>
                  <p className="text-muted-foreground leading-relaxed">
                    Select all and drag them into Gemini Notebook to import.
                  </p>
                </div>
                <button
                  type="button"
                  aria-label="Close notification"
                  onClick={() => sonnerToast.dismiss(toastId)}
                  className="inline-flex size-5 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer"
                >
                  <X className="size-3.5" aria-hidden="true" />
                </button>
              </div>
              <div className="flex flex-wrap items-center gap-2 pl-6">
                <Button
                  type="button"
                  size="xs"
                  variant="default"
                  onClick={() =>
                    void openExternalUrl("https://notebook.google.com")
                  }
                >
                  <ExternalLink className="size-3" aria-hidden="true" />
                  Open notebook.google.com
                </Button>
                {primaryPackPath && (
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    onClick={() => {
                      void ipc
                        .notebookRevealPackDir(primaryPackPath)
                        .catch((err) =>
                          sonnerToast.error(normalizeIpcError(err).message),
                        );
                    }}
                  >
                    <FolderOpen className="size-3" aria-hidden="true" />
                    Reveal Folder
                  </Button>
                )}
              </div>
            </div>
          ),
          { duration: 10000 },
        );
      } else {
        sonnerToast.success(
          ev.webUrls.length > 1
            ? `Created ${ev.webUrls.length} notebooks in Gemini Notebook`
            : "Notebook ready in Gemini Notebook",
          {
            description: `Uploaded ${ev.sourcesUploaded} ${ev.sourcesUploaded === 1 ? "source" : "sources"}.`,
            action: primaryUrl
              ? {
                  label: "Open in Gemini Notebook",
                  onClick: () => void openExternalUrl(primaryUrl),
                }
              : undefined,
          },
        );
      }
    } else if (ev.status === "partial") {
      const verb = ev.deliveryMode === "local_pack" ? "Saved" : "Uploaded";
      sonnerToast.warning(
        `${verb} ${ev.sourcesUploaded} ${ev.sourcesUploaded === 1 ? "source" : "sources"} (${ev.sourcesFailed} failed)`,
        {
          action: primaryUrl
            ? {
                label: "Open in Gemini Notebook",
                onClick: () => void openExternalUrl(primaryUrl),
              }
            : undefined,
        },
      );
    } else if (ev.status === "cancelled") {
      sonnerToast("Notebook export cancelled.");
    } else if (ev.status === "failed") {
      const upper =
        `${ev.errorCode ?? ""} ${ev.errorMessage ?? ""}`.toUpperCase();
      if (upper.includes("WORKSPACE_ACCOUNT_NOT_SUPPORTED")) {
        sonnerToast.error(
          "Google's Gemini Notebook API currently supports personal @gmail.com accounts only.",
        );
      } else if (upper.includes("NOTEBOOK_ACCOUNT_UNINITIALIZED")) {
        sonnerToast.error(
          "Open notebook.google.com once with your personal Gmail account, then try again.",
        );
      } else {
        sonnerToast.error(ev.errorMessage || "Notebook export failed.");
      }
    }

    clearLastNotebookFinished();
  }, [lastNotebookFinished, clearLastNotebookFinished, queryClient]);

  // Forward Zustand showToast calls to Sonner
  useEffect(() => {
    if (!toastMessage) return;
    if (toastMessage.tone === "success") {
      sonnerToast.success(toastMessage.text);
    } else if (toastMessage.tone === "warning") {
      sonnerToast.warning(toastMessage.text);
    } else if (toastMessage.tone === "error") {
      sonnerToast.error(toastMessage.text);
    } else {
      sonnerToast(toastMessage.text);
    }
    clearToast();
  }, [toastMessage, clearToast]);

  return (
    <div className="h-screen w-screen flex overflow-hidden bg-background text-foreground">
      {/* Zone 1: Left Navigation Rail (inline) */}
      {railInline && (
        <LeftRail
          className={breakpoint === "wide" ? "w-[248px]" : "w-[236px]"}
        />
      )}

      {/* Zone 1 (drawer): slide-over rail when the inline rail is unavailable */}
      {!railInline && (
        <Dialog open={mobileNavOpen} onOpenChange={setMobileNavOpen}>
          <DialogPortal>
            <DialogOverlay className="z-40" />
            <DialogPrimitive.Content
              aria-describedby={undefined}
              tabIndex={-1}
              onOpenAutoFocus={(e) => {
                // Focus the sheet itself so the first control's tooltip stays closed
                e.preventDefault();
                (e.currentTarget as HTMLElement | null)?.focus();
              }}
              className="fixed inset-y-0 left-0 z-50 flex w-[280px] max-w-[85vw] shadow-[0_16px_48px_-12px_rgba(17,22,35,0.28)] outline-none data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=open]:slide-in-from-left data-[state=closed]:slide-out-to-left duration-200 ease-[var(--ease-out-quart)]"
            >
              <DialogPrimitive.Title className="sr-only">
                Navigation
              </DialogPrimitive.Title>
              <LeftRail
                variant="drawer"
                className="w-full"
                onHide={() => setMobileNavOpen(false)}
                onNavigate={() => setMobileNavOpen(false)}
              />
            </DialogPrimitive.Content>
          </DialogPortal>
        </Dialog>
      )}

      {/* Zone 2: Main Workspace Stage */}
      {!hideMainStage && (
        <main
          aria-hidden={stageCovered || undefined}
          inert={stageCovered || undefined}
          className={cn(
            "flex-1 h-full flex flex-col overflow-hidden bg-background",
            breakpoint === "wide" && "min-w-[380px]",
            breakpoint === "compact" && "min-w-[350px]",
            isNarrow && "min-w-0 w-full",
          )}
        >
          {/* Top overlay drag strip on macOS, or rail-toggle strip when rail is hidden */}
          {(isMacOs() || !railInline) && (
            <WindowTitleBar
              safeInset={!railInline}
              onShowRail={!railInline ? revealRail : undefined}
            />
          )}

          <div
            ref={mainScrollRef}
            className="@container flex-1 overflow-y-auto"
          >
            {activeView === "home" && <HomeDashboard />}
            {activeView === "course" && activeCourseId != null && (
              <CourseHub courseId={activeCourseId} />
            )}
            {activeView === "course" && activeCourseId == null && (
              <HomeDashboard />
            )}
            {activeView === "my_work" && <GlobalMyWorkView />}
            {activeView === "all_readings" && <AllReadingsView />}
            {activeView === "sync" && <SyncView />}
            {activeView === "settings" && <SettingsView />}
          </div>
        </main>
      )}

      {/* Zone 3: Resizable Split-Pane Inspector / Reader */}
      <SplitInspector />

      {/* Overlays & Modals */}
      {commandPaletteOpen && <CommandPalette />}
      {syncDrawerOpen && <SyncDrawer />}
      <AddCoursesDialog />
      <AddAccountDialog />
      <ExternalCourseMappingDialog />
      <GeminiNotebookModal />
      <NotebookExportProgressBar />
      <SessionExpiredModal />
      <UpdateModal />
    </div>
  );
}
