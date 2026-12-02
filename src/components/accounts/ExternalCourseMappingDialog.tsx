import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, Info, Link2, RefreshCw } from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type { ExternalAccount, ExternalCourseLink } from "../../lib/types";
import { formatRelativeTime } from "../../lib/aurora";
import {
  isExternalAccountActive,
  useExternalAccounts,
} from "../../lib/use-external-sync";
import { useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
import {
  Badge,
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Skeleton,
  type BadgeVariant,
} from "../ui";

const STANDALONE_VALUE = "__standalone__";

export interface ExternalCourseMappingDialogProps {
  /** Optional controlled override; omit when mounted globally in AppShell. */
  account?: ExternalAccount | null;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}

function confidenceBadge(link: ExternalCourseLink): {
  label: string;
  variant: BadgeVariant;
} {
  if (link.courseId == null) {
    return link.syncEnabled
      ? { label: "Standalone", variant: "outline" }
      : { label: "Unlinked", variant: "secondary" };
  }
  switch (link.matchConfidence) {
    case "exact":
      return { label: "Exact match", variant: "success" };
    case "fuzzy":
      return { label: "Auto-matched", variant: "info" };
    case "url_discovered":
      return { label: "URL match", variant: "info" };
    case "manual":
      return { label: "Manual", variant: "secondary" };
    default:
      return { label: "Linked", variant: "secondary" };
  }
}

export function ExternalCourseMappingDialog(
  props: ExternalCourseMappingDialogProps = {},
) {
  const modal = useUiStore((s) => s.externalMappingModal);
  const closeExternalMappingModal = useUiStore(
    (s) => s.closeExternalMappingModal,
  );
  const showToast = useUiStore((s) => s.showToast);
  const setExternalSnapshot = useSyncStore((s) => s.setExternalSnapshot);
  const externalRunning = useSyncStore(
    (s) => s.externalSnapshot.status === "running",
  );
  const queryClient = useQueryClient();

  const isControlled = props.open !== undefined;
  const open = isControlled ? Boolean(props.open) : modal.open;

  const [selectedAccountId, setSelectedAccountId] = useState<string>("");
  const [updatingLinkId, setUpdatingLinkId] = useState<string | null>(null);
  const [startingSync, setStartingSync] = useState(false);
  const pendingUpdatesRef = useRef<Set<Promise<unknown>>>(new Set());
  const appliedOpenKeyRef = useRef<string | null>(null);

  const { data: accounts = [] } = useExternalAccounts(open && !props.account);
  const activeAccounts = useMemo(
    () => accounts.filter(isExternalAccountActive),
    [accounts],
  );

  const openSessionKey = open
    ? (props.account?.id ?? modal.accountId ?? "__default__")
    : null;

  useEffect(() => {
    if (!open) {
      appliedOpenKeyRef.current = null;
      setSelectedAccountId("");
      return;
    }
    if (props.account) {
      setSelectedAccountId(props.account.id);
      return;
    }
    if (accounts.length === 0) return;

    if (appliedOpenKeyRef.current !== openSessionKey) {
      appliedOpenKeyRef.current = openSessionKey;
      if (modal.accountId && accounts.some((a) => a.id === modal.accountId)) {
        setSelectedAccountId(modal.accountId);
      } else {
        setSelectedAccountId(activeAccounts[0]?.id ?? accounts[0]?.id ?? "");
      }
      return;
    }

    setSelectedAccountId((prev) => {
      if (prev && accounts.some((a) => a.id === prev)) return prev;
      return activeAccounts[0]?.id ?? accounts[0]?.id ?? "";
    });
  }, [
    open,
    openSessionKey,
    props.account,
    modal.accountId,
    accounts,
    activeAccounts,
  ]);

  const activeAccount: ExternalAccount | null =
    props.account ??
    accounts.find((a) => a.id === selectedAccountId) ??
    activeAccounts[0] ??
    accounts[0] ??
    null;

  function handleOpenChange(nextOpen: boolean) {
    if (props.onOpenChange) {
      props.onOpenChange(nextOpen);
    } else if (!nextOpen) {
      closeExternalMappingModal();
    }
  }

  const {
    data: links = [],
    isLoading: linksLoading,
    isFetching: linksFetching,
    refetch: refetchLinks,
  } = useQuery({
    queryKey: ["external-course-links", activeAccount?.id],
    enabled: open && Boolean(activeAccount?.id),
    staleTime: 5 * 60 * 1000,
    queryFn: () => ipc.connectorFetchRemoteCourses(activeAccount!.id),
  });

  const { data: canvasCourses = [] } = useQuery({
    queryKey: ["courses"],
    enabled: open,
    queryFn: () => ipc.libraryListCourses(),
  });

  async function handleUpdateLink(
    link: ExternalCourseLink,
    nextCourseId: number | null,
    nextSyncEnabled: boolean,
  ) {
    if (!activeAccount) return;
    setUpdatingLinkId(link.id);
    const task = (async () => {
      try {
        const updated = await ipc.connectorLinkCourse(
          link.id,
          nextCourseId,
          nextSyncEnabled,
        );
        queryClient.setQueryData<ExternalCourseLink[]>(
          ["external-course-links", activeAccount.id],
          (prev) =>
            prev
              ? prev.map((item) => (item.id === updated.id ? updated : item))
              : [updated],
        );
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: ["external-accounts"] }),
          queryClient.invalidateQueries({ queryKey: ["course-assignments"] }),
          queryClient.invalidateQueries({ queryKey: ["assignment-detail"] }),
          queryClient.invalidateQueries({
            queryKey: ["course-external-submissions"],
          }),
          queryClient.invalidateQueries({ queryKey: ["course-posts"] }),
          queryClient.invalidateQueries({ queryKey: ["global-my-work"] }),
          queryClient.invalidateQueries({ queryKey: ["global-my-work-all"] }),
          queryClient.invalidateQueries({ queryKey: ["courses"] }),
        ]);
      } catch (err) {
        showToast(normalizeIpcError(err).message, "error");
      } finally {
        setUpdatingLinkId((curr) => (curr === link.id ? null : curr));
      }
    })();
    pendingUpdatesRef.current.add(task);
    try {
      await task;
    } finally {
      pendingUpdatesRef.current.delete(task);
    }
  }

  async function handleSyncNow() {
    if (!activeAccount) return;
    setStartingSync(true);
    try {
      if (pendingUpdatesRef.current.size > 0) {
        await Promise.allSettled(Array.from(pendingUpdatesRef.current));
      }
      const snapshot = await ipc.connectorSyncStart({
        accountId: activeAccount.id,
      });
      setExternalSnapshot(snapshot);
      handleOpenChange(false);
      showToast(
        `Syncing ${activeAccount.displayName} in the background — track progress in Sync Center`,
        "info",
      );
      void queryClient.invalidateQueries({ queryKey: ["external-accounts"] });
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setStartingSync(false);
    }
  }

  const enabledCount = links.filter((l) => l.syncEnabled).length;
  const showAccountSwitcher = !props.account && activeAccounts.length > 1;

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        className="max-w-2xl grid-cols-1 overflow-hidden"
        data-testid="external-course-mapping-dialog"
      >
        <DialogHeader className="min-w-0">
          <DialogTitle className="flex items-center gap-2 min-w-0">
            <Link2 className="size-4 text-primary shrink-0" />
            <span className="truncate">
              Map &amp; Sync {activeAccount?.displayName ?? "External"} Courses
            </span>
          </DialogTitle>
          <DialogDescription>
            Review how remote courses map to your archived Canvas courses,
            adjust any link manually, then sync in the background.
          </DialogDescription>
        </DialogHeader>

        {showAccountSwitcher && activeAccount && (
          <div className="flex items-center justify-between gap-3 rounded-lg bg-[var(--surface-sunken)] px-3 py-2 border border-border/70">
            <span className="text-xs font-medium text-muted-foreground shrink-0">
              Platform account
            </span>
            <Select
              value={activeAccount.id}
              onValueChange={setSelectedAccountId}
            >
              <SelectTrigger
                aria-label="Select external platform account"
                className="w-[220px] h-8 shrink-0 text-xs"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {activeAccounts.map((acct) => (
                  <SelectItem key={acct.id} value={acct.id}>
                    {acct.displayName}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        )}

        <div className="min-w-0 space-y-3">
          {linksLoading ? (
            <div className="space-y-2">
              <Skeleton className="h-14 w-full" />
              <Skeleton className="h-14 w-full" />
            </div>
          ) : links.length === 0 ? (
            <div className="rounded-lg border border-dashed border-[var(--border-strong)] bg-[var(--surface-sunken)]/50 p-6 text-center space-y-1.5">
              <p className="text-[13.5px] font-medium text-foreground">
                No remote courses discovered yet
              </p>
              <p className="text-xs text-muted-foreground">
                Click Refresh List to query{" "}
                {activeAccount?.displayName ?? "this platform"} read-only.
              </p>
            </div>
          ) : (
            <div
              data-testid="external-course-mapping-list"
              className="max-h-80 overflow-y-auto overflow-x-hidden rounded-lg border border-border divide-y divide-border bg-card"
            >
              {links.map((link) => {
                const conf = confidenceBadge(link);
                const busy = updatingLinkId === link.id;
                const isStandalone = link.courseId == null;
                return (
                  <div
                    key={link.id}
                    data-testid={`course-link-row-${link.id}`}
                    className="px-3.5 py-3 flex flex-col sm:flex-row sm:items-start justify-between gap-3 min-w-0"
                  >
                    <div className="flex items-start gap-2.5 min-w-0 flex-1 overflow-hidden">
                      <Checkbox
                        aria-label={`Enable sync for ${link.externalName}`}
                        checked={link.syncEnabled}
                        disabled={busy || startingSync}
                        onCheckedChange={(checked) =>
                          void handleUpdateLink(
                            link,
                            link.courseId ?? null,
                            Boolean(checked),
                          )
                        }
                        className="mt-1 shrink-0"
                      />
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="flex items-center gap-1.5 min-w-0">
                          {link.externalCode &&
                            link.externalCode !== link.externalName && (
                              <span
                                title={link.externalCode}
                                className="text-xs font-semibold text-foreground/85 shrink-0 truncate max-w-[140px]"
                              >
                                {link.externalCode}
                              </span>
                            )}
                          <span
                            title={link.externalName}
                            className="text-[13.5px] font-medium text-foreground truncate min-w-0"
                          >
                            {link.externalName}
                          </span>
                          <Badge variant={conf.variant} className="shrink-0">
                            {conf.label}
                          </Badge>
                        </div>

                        <div className="flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
                          {link.externalTerm && (
                            <span>{link.externalTerm}</span>
                          )}
                          {link.lastSyncedAt && (
                            <>
                              {link.externalTerm && <span>·</span>}
                              <span className="inline-flex items-center gap-1">
                                <CheckCircle2 className="size-3 text-[var(--status-success)] shrink-0" />
                                Synced {formatRelativeTime(link.lastSyncedAt)}
                              </span>
                            </>
                          )}
                        </div>

                        {isStandalone && (
                          <p
                            data-testid={`standalone-helper-${link.id}`}
                            className="flex items-start gap-1.5 text-xs text-muted-foreground/90 leading-snug pt-0.5"
                          >
                            <Info
                              className="size-3 shrink-0 mt-0.5 text-muted-foreground"
                              aria-hidden="true"
                            />
                            <span>
                              You can sync standalone courses now — they&apos;ll
                              auto-link into Canvas as soon as you add that
                              course.
                            </span>
                          </p>
                        )}
                      </div>
                    </div>

                    <div className="w-full sm:w-[220px] shrink-0 min-w-0">
                      <Select
                        value={
                          link.courseId != null
                            ? String(link.courseId)
                            : STANDALONE_VALUE
                        }
                        disabled={busy || startingSync}
                        onValueChange={(raw) => {
                          const nextCourseId =
                            raw === STANDALONE_VALUE ? null : Number(raw);
                          void handleUpdateLink(
                            link,
                            nextCourseId,
                            nextCourseId != null ? true : link.syncEnabled,
                          );
                        }}
                      >
                        <SelectTrigger
                          aria-label={`Canvas course for ${link.externalName}`}
                          className="w-full sm:w-[220px] h-8 shrink-0 text-xs"
                        >
                          <SelectValue placeholder="Standalone (Unlinked)" />
                        </SelectTrigger>
                        <SelectContent className="max-w-[320px]">
                          <SelectItem value={STANDALONE_VALUE}>
                            Standalone (Unlinked)
                          </SelectItem>
                          {canvasCourses.map((c) => (
                            <SelectItem key={c.id} value={String(c.id)}>
                              {c.courseCode} · {c.name}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <DialogFooter className="min-w-0 flex-wrap gap-2 sm:justify-between">
          <Button
            size="sm"
            variant="ghost"
            disabled={linksFetching || startingSync || !activeAccount}
            onClick={() => void refetchLinks()}
          >
            <RefreshCw
              className={`size-3.5 ${linksFetching ? "animate-spin" : ""}`}
            />
            Refresh List
          </Button>

          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              disabled={startingSync}
              onClick={() => handleOpenChange(false)}
            >
              Close
            </Button>
            <Button
              size="sm"
              variant="default"
              disabled={
                startingSync ||
                externalRunning ||
                !activeAccount ||
                enabledCount === 0
              }
              onClick={() => void handleSyncNow()}
            >
              <RefreshCw
                className={`size-3.5 ${startingSync ? "animate-spin" : ""}`}
              />
              {startingSync
                ? "Starting…"
                : `Sync Now${enabledCount > 0 ? ` (${enabledCount})` : ""}`}
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
