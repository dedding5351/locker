import { useState } from "react";
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Clock,
  ExternalLink,
  FolderDown,
  Loader2,
  Settings2,
  Square,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import type { NotebookContentRecipe } from "../../lib/types";
import { cn } from "@/lib/utils";
import { useNotebookStore } from "../../stores/notebook-store";
import { useUiStore } from "../../stores/ui-store";
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Progress,
} from "../ui";

const FALLBACK_RECIPE: NotebookContentRecipe = {
  includeCourseMaterials: true,
  includeAssignments: true,
  classQaMode: "high_signal",
  includeMyWork: false,
  includeCode: false,
};

function mapExportFailureCopy(
  errorCode: string | null,
  errorMessage: string | null,
): {
  text: string;
  showOpenWeb?: boolean;
  showSettings?: boolean;
} {
  const upper = `${errorCode ?? ""} ${errorMessage ?? ""}`.toUpperCase();
  if (
    upper.includes("WORKSPACE_ACCOUNT_NOT_SUPPORTED") ||
    upper.includes("403")
  ) {
    return {
      text: "Google's Gemini Notebook API currently supports personal @gmail.com accounts only. Sign in with a personal Gmail account, or save a local pack instead.",
      showSettings: true,
    };
  }
  if (
    upper.includes("NOTEBOOK_ACCOUNT_UNINITIALIZED") ||
    upper.includes("404")
  ) {
    return {
      text: "Open notebook.google.com once with your personal Gmail account to initialize your account, then try again.",
      showOpenWeb: true,
    };
  }
  if (
    upper.includes("401") ||
    upper.includes("UNAUTHENTICATED") ||
    upper.includes("EXPIRED")
  ) {
    return {
      text: "Your Google sign-in expired. Reconnect your account in Settings to continue.",
      showSettings: true,
    };
  }
  return {
    text: errorMessage || "Notebook export could not complete.",
  };
}

export function NotebookExportProgressBar() {
  const snapshot = useNotebookStore((s) => s.exportSnapshot);
  const openSettings = useUiStore((s) => s.openSettings);

  const [cancelling, setCancelling] = useState(false);
  const [switchingLocal, setSwitchingLocal] = useState(false);
  const [dismissedKey, setDismissedKey] = useState<string | null>(null);
  const [failedOpen, setFailedOpen] = useState(false);

  const isActive =
    snapshot.status === "preparing" ||
    snapshot.status === "uploading" ||
    snapshot.status === "rate_limited";

  const isPartialWithFailures =
    snapshot.status === "partial" && snapshot.failedSources.length > 0;
  const isFailed = snapshot.status === "failed";

  const runKey = `${snapshot.runId ?? "none"}:${snapshot.status}:${snapshot.finishedAt ?? ""}`;

  if (!isActive && !isPartialWithFailures && !isFailed) {
    return null;
  }

  if (!isActive && dismissedKey === runKey) {
    return null;
  }

  const pct =
    snapshot.sourcesTotal > 0
      ? Math.min(
          100,
          Math.round((snapshot.sourcesDone / snapshot.sourcesTotal) * 100),
        )
      : snapshot.status === "preparing"
        ? 10
        : 0;

  const isRateLimited = snapshot.status === "rate_limited";
  const isLocalPack = snapshot.deliveryMode === "local_pack";
  const progressVerb = isLocalPack ? "Saving" : "Uploading";
  const completedVerb = isLocalPack ? "Saved" : "Uploaded";
  const failureInfo = isFailed
    ? mapExportFailureCopy(snapshot.errorCode, snapshot.errorMessage)
    : null;

  async function handleCancel() {
    setCancelling(true);
    try {
      await ipc.notebookCancelExport();
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setCancelling(false);
    }
  }

  async function handleFallbackToLocalPack() {
    setSwitchingLocal(true);
    try {
      if (isActive) {
        await ipc.notebookCancelExport();
      }
      if (snapshot.courseId !== null) {
        await ipc.notebookStartExport({
          courseId: snapshot.courseId,
          title: snapshot.notebookTitle || "Study Notebook",
          deliveryMode: "local_pack",
          scope: { kind: "full_course" },
          recipe: FALLBACK_RECIPE,
        });
      }
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setSwitchingLocal(false);
    }
  }

  return (
    <aside
      role="status"
      aria-live="polite"
      aria-label="Gemini Notebook export progress"
      data-testid="notebook-export-progress-bar"
      className={cn(
        "fixed bottom-4 right-4 z-30 w-[calc(100vw-2rem)] sm:w-[368px] max-w-[384px] rounded-xl border bg-card text-card-foreground shadow-[0_14px_36px_-10px_rgba(17,22,35,0.22)] dark:shadow-[0_14px_36px_-10px_rgba(0,0,0,0.68)] p-4 space-y-3",
        isRateLimited || isPartialWithFailures
          ? "border-[var(--status-warning-border)]"
          : isFailed
            ? "border-[var(--status-error-border)]"
            : "border-border",
      )}
    >
      {/* Top row: Icon, title, Cancel / Dismiss */}
      <div className="flex items-start justify-between gap-2.5">
        <div className="flex items-start gap-2.5 min-w-0 flex-1">
          <span
            aria-hidden="true"
            className={cn(
              "size-7 rounded-lg inline-flex items-center justify-center shrink-0 mt-0.5",
              isRateLimited || isPartialWithFailures
                ? "bg-[var(--status-warning-bg)] text-[var(--status-warning)]"
                : isFailed
                  ? "bg-[var(--status-error-bg)] text-[var(--status-error)]"
                  : "bg-accent text-primary",
            )}
          >
            {isRateLimited ? (
              <Clock className="size-3.5" />
            ) : isPartialWithFailures || isFailed ? (
              <AlertTriangle className="size-3.5" />
            ) : (
              <Loader2 className="size-3.5 animate-spin" />
            )}
          </span>

          <div className="min-w-0 flex-1 space-y-0.5">
            <p
              className="text-[13.5px] font-semibold text-foreground leading-snug truncate"
              title={snapshot.notebookTitle ?? "Study Notebook"}
            >
              {snapshot.notebookTitle || "Study Notebook"}
            </p>
            <p className="text-xs text-muted-foreground truncate tabular-nums">
              {snapshot.status === "preparing"
                ? "Preparing smart study bundle…"
                : snapshot.status === "uploading"
                  ? snapshot.activeSourceLabel
                    ? `${progressVerb} ${snapshot.sourcesDone} of ${snapshot.sourcesTotal} · ${snapshot.activeSourceLabel}`
                    : `${progressVerb} ${snapshot.sourcesDone} of ${snapshot.sourcesTotal} ${snapshot.sourcesTotal === 1 ? "source" : "sources"}`
                  : isRateLimited
                    ? snapshot.retryWaitSeconds != null
                      ? `Pacing for Google upload limit · retrying in ${snapshot.retryWaitSeconds}s`
                      : "Waiting for Google upload limit…"
                    : isPartialWithFailures
                      ? `${completedVerb} ${snapshot.sourcesDone} ${snapshot.sourcesDone === 1 ? "source" : "sources"} · ${snapshot.failedSources.length} failed`
                      : "Export could not finish"}
            </p>
          </div>
        </div>

        {isActive ? (
          <Button
            size="xs"
            variant="ghost"
            data-testid="notebook-export-cancel-btn"
            disabled={cancelling}
            className="text-muted-foreground hover:text-[var(--status-error)] hover:bg-[var(--status-error-bg)] shrink-0"
            onClick={() => void handleCancel()}
          >
            <Square className="size-2.5" />
            Cancel
          </Button>
        ) : (
          <button
            type="button"
            aria-label="Dismiss notebook export notice"
            onClick={() => setDismissedKey(runKey)}
            className="inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer shrink-0"
          >
            <X className="size-3.5" />
          </button>
        )}
      </div>

      {/* Progress bar during active runs */}
      {isActive && (
        <div className="space-y-1">
          <Progress
            value={Math.max(pct, 6)}
            indicatorClassName={cn(
              isRateLimited ? "bg-[var(--status-warning)]" : "bg-primary",
            )}
          />
          <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
            <span>
              {snapshot.sourcesDone} of {snapshot.sourcesTotal}{" "}
              {snapshot.sourcesTotal === 1 ? "source" : "sources"}
            </span>
            <span className="font-medium text-foreground">{pct}%</span>
          </div>
        </div>
      )}

      {/* 429 Rate Limit Calm Guidance + Local Pack Fallback */}
      {isRateLimited && (
        <div className="rounded-lg border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] px-3 py-2.5 space-y-2">
          <p className="text-xs text-foreground leading-relaxed">
            {snapshot.retryWaitSeconds != null
              ? `Google's preview API is busy. Retrying automatically in ${snapshot.retryWaitSeconds}s.`
              : "Google's preview API is busy. Retrying automatically."}
          </p>
          {snapshot.courseId !== null && (
            <Button
              size="xs"
              variant="outline"
              data-testid="notebook-rate-limit-local-fallback-btn"
              disabled={switchingLocal}
              onClick={() => void handleFallbackToLocalPack()}
            >
              <FolderDown className="size-3" />
              {switchingLocal
                ? "Saving local pack…"
                : "Save Pack Locally Instead"}
            </Button>
          )}
        </div>
      )}

      {/* Partial completion expandable failed-source list */}
      {isPartialWithFailures && (
        <div className="space-y-2.5">
          <Collapsible open={failedOpen} onOpenChange={setFailedOpen}>
            <CollapsibleTrigger asChild>
              <button
                type="button"
                className="inline-flex items-center gap-1.5 text-xs font-medium text-foreground hover:text-primary transition-colors duration-[var(--duration-fast)] cursor-pointer"
              >
                {failedOpen ? (
                  <ChevronDown className="size-3.5 text-muted-foreground" />
                ) : (
                  <ChevronRight className="size-3.5 text-muted-foreground" />
                )}
                <span>
                  Show {snapshot.failedSources.length} failed{" "}
                  {snapshot.failedSources.length === 1 ? "source" : "sources"}
                </span>
              </button>
            </CollapsibleTrigger>
            <CollapsibleContent className="pt-2">
              <div className="max-h-32 overflow-y-auto rounded-lg border border-border bg-[var(--surface-sunken)]/70 divide-y divide-border text-xs">
                {snapshot.failedSources.map((item, idx) => (
                  <div
                    key={`${item.displayName}-${idx}`}
                    className="px-2.5 py-1.5"
                  >
                    <p className="font-medium text-foreground truncate">
                      {item.displayName}
                    </p>
                    <p className="text-muted-foreground">{item.reason}</p>
                  </div>
                ))}
              </div>
            </CollapsibleContent>
          </Collapsible>

          {snapshot.webUrls[0] && (
            <Button
              size="xs"
              variant="default"
              onClick={() => void openExternalUrl(snapshot.webUrls[0])}
            >
              <ExternalLink className="size-3" />
              Open in Gemini Notebook
            </Button>
          )}
        </div>
      )}

      {/* Failed guidance */}
      {isFailed && failureInfo && (
        <div className="space-y-2.5">
          <p className="text-[13px] text-foreground leading-relaxed">
            {failureInfo.text}
          </p>
          <div className="flex flex-wrap items-center gap-1.5">
            {failureInfo.showOpenWeb && (
              <Button
                size="xs"
                variant="default"
                onClick={() =>
                  void openExternalUrl("https://notebook.google.com")
                }
              >
                <ExternalLink className="size-3" />
                Open notebook.google.com
              </Button>
            )}
            {failureInfo.showSettings && (
              <Button
                size="xs"
                variant="outline"
                onClick={() => {
                  setDismissedKey(runKey);
                  openSettings("integrations");
                }}
              >
                <Settings2 className="size-3" />
                Open Settings
              </Button>
            )}
            {snapshot.courseId !== null && (
              <Button
                size="xs"
                variant="outline"
                disabled={switchingLocal}
                onClick={() => void handleFallbackToLocalPack()}
              >
                <FolderDown className="size-3" />
                Save Pack Locally Instead
              </Button>
            )}
          </div>
        </div>
      )}
    </aside>
  );
}
