import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  BookMarked,
  Check,
  ExternalLink,
  FolderOpen,
  Loader2,
  Pencil,
  Plus,
  RefreshCw,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import { formatRelativeTime } from "../../lib/aurora";
import type { CourseNotebookSummary } from "../../lib/types";
import { useNotebookStore } from "../../stores/notebook-store";
import { Button, Input } from "../ui";

export function getDisplayNotebookTitle(
  notebook: CourseNotebookSummary,
): string {
  return notebook.title;
}

export interface CourseNotebooksMenuProps {
  courseId: number;
  notebooks: CourseNotebookSummary[];
  onClose: () => void;
}

export function CourseNotebooksMenu({
  courseId,
  notebooks,
  onClose,
}: CourseNotebooksMenuProps) {
  const openCreateModal = useNotebookStore((s) => s.openCreateModal);
  const openAppendModal = useNotebookStore((s) => s.openAppendModal);
  const queryClient = useQueryClient();
  const panelRef = useRef<HTMLDivElement | null>(null);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingDraft, setEditingDraft] = useState("");
  const [savingRenameId, setSavingRenameId] = useState<string | null>(null);
  const [confirmRemoveId, setConfirmRemoveId] = useState<string | null>(null);
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [fixedStyle, setFixedStyle] = useState<CSSProperties | null>(null);

  const { data: geminiAuth } = useQuery({
    queryKey: ["gemini-auth-status"],
    queryFn: () => ipc.notebookGetAuthStatus(),
  });

  useLayoutEffect(() => {
    function updatePosition() {
      const parent = panelRef.current?.parentElement;
      if (!parent || typeof window === "undefined") return;
      const vw = window.innerWidth;
      const rect = parent.getBoundingClientRect();
      const mainRect = parent.closest("main")?.getBoundingClientRect();
      const boundsLeft = Math.max(16, (mainRect?.left ?? 0) + 16);
      const boundsRight = Math.min(vw - 16, (mainRect?.right ?? vw) - 16);
      const availableWidth = Math.max(240, boundsRight - boundsLeft);
      const desiredWidth = Math.min(372, availableWidth);
      // Use clamped fixed positioning when viewport is narrow or right-aligned popover would clip into LeftRail / viewport edges
      if (
        vw < 640 ||
        rect.right - desiredWidth < boundsLeft ||
        rect.right > boundsRight
      ) {
        const left = Math.max(
          boundsLeft,
          Math.min(rect.left, boundsRight - desiredWidth),
        );
        setFixedStyle({
          position: "fixed",
          top: Math.round(rect.bottom + 8),
          left: Math.round(left),
          width: Math.round(desiredWidth),
          right: "auto",
          marginTop: 0,
        });
      } else {
        setFixedStyle(null);
      }
    }

    updatePosition();
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, []);

  useEffect(() => {
    function handlePointerDown(e: MouseEvent) {
      if (panelRef.current && !panelRef.current.contains(e.target as Node)) {
        onClose();
      }
    }
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        if (editingId && !savingRenameId) {
          setEditingId(null);
          setEditingDraft("");
          return;
        }
        onClose();
      }
    }
    document.addEventListener("mousedown", handlePointerDown);
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [onClose, editingId, savingRenameId]);

  async function handleOpenNotebook(nb: CourseNotebookSummary) {
    if (nb.deliveryMode === "gemini_api" && nb.webUrl) {
      await openExternalUrl(nb.webUrl);
      onClose();
      return;
    }
    if (nb.localPackPath) {
      try {
        await ipc.notebookRevealPackDir(nb.localPackPath);
        toast.info("Opened Notebook Pack folder.");
        onClose();
      } catch (err) {
        toast.error(normalizeIpcError(err).message);
      }
      return;
    }
    await openExternalUrl("https://notebook.google.com");
    onClose();
  }

  function startRename(nb: CourseNotebookSummary) {
    setConfirmRemoveId(null);
    setEditingId(nb.id);
    setEditingDraft(nb.title);
  }

  async function saveRename(nb: CourseNotebookSummary) {
    const trimmed = editingDraft.trim();
    if (!trimmed) return;
    if (trimmed === nb.title) {
      setEditingId(null);
      setEditingDraft("");
      return;
    }

    setSavingRenameId(nb.id);
    try {
      const result = await ipc.notebookRenameCourseNotebook(nb.id, trimmed);
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["course-notebooks", courseId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["course-notebooks"],
        }),
      ]);
      setEditingId(null);
      setEditingDraft("");
      if (result.remoteUpdated) {
        toast.success("Renamed in Locker & Gemini Notebook");
      } else if (nb.deliveryMode === "local_pack") {
        toast.success("Renamed notebook label");
      } else if (geminiAuth && !geminiAuth.connected) {
        toast.info(
          "Renamed in Locker (connect Google in Settings to sync title remotely)",
        );
      } else {
        toast.info("Renamed in Locker (remote rename was not applied)");
      }
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setSavingRenameId(null);
    }
  }

  async function handleRemoveLink(nb: CourseNotebookSummary) {
    setRemovingId(nb.id);
    try {
      await ipc.notebookRemoveCourseNotebook(nb.id);
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["course-notebooks", courseId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["course-notebooks"],
        }),
      ]);
      setConfirmRemoveId(null);
      toast.info("Removed notebook link from Locker.");
      if (notebooks.length <= 1) {
        onClose();
      }
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setRemovingId(null);
    }
  }

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label="Linked study notebooks"
      data-testid="course-notebooks-menu"
      style={fixedStyle ?? undefined}
      className="absolute right-0 top-full mt-2 z-40 w-[372px] max-w-[calc(100vw-2rem)] rounded-xl border border-border bg-popover text-popover-foreground shadow-[0_16px_40px_-12px_rgba(17,22,35,0.22)] dark:shadow-[0_16px_40px_-12px_rgba(0,0,0,0.65)] overflow-hidden"
    >
      <div className="flex items-center justify-between gap-2 px-4 py-3 border-b border-border bg-[var(--surface-sunken)]/50">
        <div className="flex items-center gap-2 min-w-0">
          <BookMarked className="size-4 text-primary shrink-0" />
          <h3 className="text-[13.5px] font-semibold text-foreground truncate">
            Study Notebooks ({notebooks.length})
          </h3>
        </div>
        <button
          type="button"
          aria-label="Close notebooks menu"
          onClick={onClose}
          className="inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer"
        >
          <X className="size-3.5" />
        </button>
      </div>

      <div className="max-h-80 overflow-y-auto divide-y divide-border">
        {notebooks.map((nb) => {
          const displayTitle = nb.title;
          const pendingTotal = nb.pendingNewCount + nb.pendingModifiedCount;
          const isEditing = editingId === nb.id;
          const isSavingRename = savingRenameId === nb.id;
          const isConfirmingRemove = confirmRemoveId === nb.id;
          const canSyncDelta =
            nb.deliveryMode === "gemini_api" && pendingTotal > 0;

          return (
            <div key={nb.id} className="px-4 py-3 space-y-2.5">
              {isEditing ? (
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void saveRename(nb);
                  }}
                  className="flex items-center gap-1.5"
                >
                  <Input
                    value={editingDraft}
                    onChange={(e) => setEditingDraft(e.target.value)}
                    aria-label="Rename notebook"
                    disabled={isSavingRename}
                    className="h-8 text-[13px] flex-1"
                    autoFocus
                  />
                  <Button
                    type="submit"
                    size="xs"
                    variant="default"
                    aria-label="Save notebook name"
                    disabled={isSavingRename || !editingDraft.trim()}
                  >
                    {isSavingRename ? (
                      <Loader2 className="size-3 animate-spin" />
                    ) : (
                      <Check className="size-3" />
                    )}
                  </Button>
                  <Button
                    type="button"
                    size="xs"
                    variant="ghost"
                    aria-label="Cancel rename"
                    disabled={isSavingRename}
                    onClick={() => {
                      setEditingId(null);
                      setEditingDraft("");
                    }}
                  >
                    <X className="size-3" />
                  </Button>
                </form>
              ) : (
                <div className="space-y-1">
                  <div className="flex items-start justify-between gap-2">
                    <p
                      className="text-[13.5px] font-medium text-foreground leading-snug truncate"
                      title={displayTitle}
                    >
                      {displayTitle}
                    </p>
                    <div className="flex items-center gap-0.5 shrink-0">
                      <button
                        type="button"
                        aria-label={`Rename ${displayTitle}`}
                        title="Rename notebook"
                        onClick={() => startRename(nb)}
                        className="inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer"
                      >
                        <Pencil className="size-3" />
                      </button>
                      <button
                        type="button"
                        aria-label={`Remove link for ${displayTitle}`}
                        title="Remove link from Locker"
                        onClick={() => {
                          setEditingId(null);
                          setConfirmRemoveId(isConfirmingRemove ? null : nb.id);
                        }}
                        className="inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:text-[var(--status-error)] hover:bg-[var(--status-error-bg)] transition-colors duration-[var(--duration-fast)] cursor-pointer"
                      >
                        <Trash2 className="size-3" />
                      </button>
                    </div>
                  </div>

                  <p className="text-[13px] text-muted-foreground tabular-nums leading-snug">
                    <span>
                      {nb.deliveryMode === "gemini_api"
                        ? "Gemini Notebook"
                        : "Local pack"}
                    </span>
                    <span aria-hidden="true"> · </span>
                    <span>{nb.scopeLabel}</span>
                    <span aria-hidden="true"> · </span>
                    <span>
                      {nb.sourceCount}/{nb.sourceCap} sources
                    </span>
                    {nb.lastExportedAt && (
                      <>
                        <span aria-hidden="true"> · </span>
                        <span>
                          Synced {formatRelativeTime(nb.lastExportedAt)}
                        </span>
                      </>
                    )}
                  </p>
                </div>
              )}

              {isConfirmingRemove ? (
                <div className="rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] px-3 py-2.5 space-y-2">
                  <p className="text-xs text-foreground leading-relaxed">
                    {nb.deliveryMode === "local_pack"
                      ? "Removes link from Locker; does not delete the exported folder on disk."
                      : "Removes link from Locker; does not delete the notebook in Google."}
                  </p>
                  <div className="flex items-center justify-end gap-1.5">
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() => setConfirmRemoveId(null)}
                    >
                      Cancel
                    </Button>
                    <Button
                      size="xs"
                      variant="destructive"
                      disabled={removingId === nb.id}
                      onClick={() => void handleRemoveLink(nb)}
                    >
                      {removingId === nb.id ? "Removing…" : "Remove link"}
                    </Button>
                  </div>
                </div>
              ) : (
                <div className="flex flex-wrap items-center gap-1.5">
                  <Button
                    size="xs"
                    variant="outline"
                    onClick={() => void handleOpenNotebook(nb)}
                  >
                    {nb.deliveryMode === "gemini_api" ? (
                      <ExternalLink className="size-3" />
                    ) : (
                      <FolderOpen className="size-3" />
                    )}
                    Open
                  </Button>

                  {canSyncDelta && (
                    <Button
                      size="xs"
                      variant="default"
                      data-testid={`notebook-sync-delta-btn-${nb.id}`}
                      onClick={() => {
                        onClose();
                        openAppendModal(courseId, nb.id, false);
                      }}
                    >
                      <RefreshCw className="size-3" />
                      Sync +{pendingTotal} new
                    </Button>
                  )}

                  <Button
                    size="xs"
                    variant={canSyncDelta ? "ghost" : "outline"}
                    data-testid={`notebook-add-sources-btn-${nb.id}`}
                    onClick={() => {
                      onClose();
                      openAppendModal(courseId, nb.id, true);
                    }}
                  >
                    <Plus className="size-3" />
                    Add sources
                  </Button>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <div className="px-4 py-2.5 border-t border-border bg-[var(--surface-sunken)]/40">
        <Button
          size="sm"
          variant="outline"
          data-testid="course-notebooks-new-btn"
          className="w-full justify-center"
          onClick={() => {
            onClose();
            openCreateModal(courseId);
          }}
        >
          <Plus className="size-3.5" />
          New Notebook…
        </Button>
      </div>
    </div>
  );
}
