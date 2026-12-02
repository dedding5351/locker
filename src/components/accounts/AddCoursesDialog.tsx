import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Archive,
  Building2,
  ChevronDown,
  Globe,
  Plus,
  RefreshCw,
  SlidersHorizontal,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type { CanvasAccount } from "../../lib/types";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import { useSyncStore } from "../../stores/sync-store";
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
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
  Switch,
} from "../ui";
import { RemoteCoursePicker, isCourseInVault } from "./RemoteCoursePicker";

function accountStatusDotClass(state: CanvasAccount["sessionState"]): string {
  switch (state) {
    case "connected":
    case "demo":
      return "bg-[var(--status-success)]";
    case "expired":
      return "bg-[var(--status-warning)]";
    default:
      return "bg-muted-foreground/50";
  }
}

function syncOptionsSummary(pdfs: boolean, articles: boolean): string {
  if (pdfs && articles) return "External PDFs & web articles enabled";
  if (pdfs) return "External PDFs enabled";
  if (articles) return "Web articles enabled";
  return "Linked readings off";
}

export function AddCoursesDialog() {
  const modal = useUiStore((s) => s.addCoursesModal);
  const closeAddCoursesModal = useUiStore((s) => s.closeAddCoursesModal);
  const openAddAccountModal = useUiStore((s) => s.openAddAccountModal);
  const setSyncDrawerOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const refreshSyncStatus = useSyncStore((s) => s.refreshStatus);
  const queryClient = useQueryClient();

  const [selectedAccountId, setSelectedAccountId] = useState<string>("");
  const [selectedRemoteIds, setSelectedRemoteIds] = useState<Set<number>>(
    new Set(),
  );
  const [harvestPdfs, setHarvestPdfs] = useState(true);
  const [harvestArticles, setHarvestArticles] = useState(true);
  const [syncOptionsOpen, setSyncOptionsOpen] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);

  const { data: settings } = useQuery({
    queryKey: ["vault-settings"],
    queryFn: () => ipc.vaultGetSettings(),
    enabled: modal.open,
  });

  const {
    data: accounts = [],
    isLoading: accountsLoading,
    isFetching: accountsFetching,
  } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
    enabled: modal.open,
  });

  // Sync harvesting overrides from vault defaults whenever dialog opens
  useEffect(() => {
    if (!modal.open || !settings) return;
    setHarvestPdfs(settings.harvestExternalPdfs);
    setHarvestArticles(settings.harvestWebArticles);
  }, [modal.open, settings]);

  useEffect(() => {
    if (!modal.open) setSyncOptionsOpen(false);
  }, [modal.open]);

  // Select requested account on open (once per open session) without fighting manual account switching
  const appliedOpenKeyRef = useRef<string | null>(null);
  const openSessionKey = modal.open ? (modal.accountId ?? "__default__") : null;

  useEffect(() => {
    if (!modal.open) {
      appliedOpenKeyRef.current = null;
      setSelectedAccountId("");
      return;
    }

    const pickPreferredId = () => {
      const preferred =
        accounts.find(
          (a) => a.sessionState === "connected" || a.sessionState === "demo",
        ) ?? accounts[0];
      return preferred?.id ?? "";
    };

    if (appliedOpenKeyRef.current !== openSessionKey) {
      if (modal.accountId) {
        if (accounts.some((a) => a.id === modal.accountId)) {
          appliedOpenKeyRef.current = openSessionKey;
          setSelectedAccountId(modal.accountId);
          return;
        }
        // Wait for freshly invalidated auth-accounts query before falling back
        if (accountsFetching) {
          return;
        }
      }
      if (accounts.length > 0) {
        appliedOpenKeyRef.current = openSessionKey;
        setSelectedAccountId(pickPreferredId());
        return;
      }
      setSelectedAccountId("");
      return;
    }

    // StrictMode / initial-commit guard before selectedAccountId state commits
    if (
      !selectedAccountId &&
      modal.accountId &&
      accounts.some((a) => a.id === modal.accountId)
    ) {
      setSelectedAccountId(modal.accountId);
      return;
    }

    // Keep user's manual selection unless that account was removed
    if (selectedAccountId && accounts.some((a) => a.id === selectedAccountId)) {
      return;
    }
    setSelectedAccountId(pickPreferredId());
  }, [
    modal.open,
    modal.accountId,
    openSessionKey,
    accounts,
    accountsFetching,
    selectedAccountId,
  ]);

  // Reset selection when switching account or reopening (picker filters reset via key)
  useEffect(() => {
    setSelectedRemoteIds(new Set());
    setSubmitError(null);
  }, [selectedAccountId, modal.open]);

  const activeAccount = useMemo(
    () => accounts.find((a) => a.id === selectedAccountId) ?? null,
    [accounts, selectedAccountId],
  );

  const accountReady =
    activeAccount != null &&
    (activeAccount.sessionState === "connected" ||
      activeAccount.sessionState === "demo");

  const {
    data: remoteCourses = [],
    isLoading: coursesLoading,
    isFetching: coursesFetching,
    error: fetchError,
    refetch: refetchRemoteCourses,
  } = useQuery({
    queryKey: ["remote-courses", selectedAccountId],
    queryFn: () => ipc.syncFetchRemoteCourses(selectedAccountId),
    enabled: modal.open && Boolean(selectedAccountId) && accountReady,
    retry: false,
  });

  const normalizedFetchError = fetchError
    ? normalizeIpcError(fetchError)
    : null;

  const selectionBreakdown = useMemo(() => {
    let newCount = 0;
    let refreshCount = 0;
    for (const c of remoteCourses) {
      if (!selectedRemoteIds.has(c.id)) continue;
      if (isCourseInVault(c)) refreshCount += 1;
      else newCount += 1;
    }
    return { newCount, refreshCount, total: newCount + refreshCount };
  }, [remoteCourses, selectedRemoteIds]);

  if (!modal.open) return null;

  function handleReconnectSelected() {
    if (!activeAccount) return;
    openAddAccountModal({
      mode: "reconnect",
      accountId: activeAccount.id,
      defaultBaseUrl: activeAccount.baseUrl,
      defaultMethod: activeAccount.authMethod === "pat" ? "pat" : "sso",
      returnToAddCourses: true,
      previousCoursesAccountId: activeAccount.id,
    });
  }

  async function handleStartAddSync() {
    if (!activeAccount || selectedRemoteIds.size === 0) return;
    setSubmitting(true);
    setSubmitError(null);
    try {
      const ids = Array.from(selectedRemoteIds);
      await ipc.syncAddCourses(activeAccount.id, ids, {
        harvestExternalPdfs: harvestPdfs,
        harvestWebArticles: harvestArticles,
        maxExternalFileMb: settings?.maxExternalFileMb ?? 100,
        saveHtmlOnDisk: settings?.saveHtmlOnDisk ?? false,
      });
      await refreshSyncStatus();
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
        queryClient.invalidateQueries({ queryKey: ["courses"] }),
        queryClient.invalidateQueries({ queryKey: ["auth-accounts"] }),
        queryClient.invalidateQueries({
          queryKey: ["remote-courses", activeAccount.id],
        }),
      ]);
      closeAddCoursesModal();
      setSyncDrawerOpen(true);
      toast.success(
        `Syncing ${ids.length} ${ids.length === 1 ? "course" : "courses"} from ${activeAccount.displayName}.`,
      );
    } catch (err) {
      const norm = normalizeIpcError(err);
      setSubmitError(norm.message);
      if (norm.code === "AUTH_REQUIRED") {
        void queryClient.invalidateQueries({ queryKey: ["auth-accounts"] });
      }
    } finally {
      setSubmitting(false);
    }
  }

  const fetchErrorSlot = normalizedFetchError ? (
    <div className="rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] p-4 space-y-3">
      <p className="text-[13.5px] font-medium text-[var(--status-error)]">
        {normalizedFetchError.message}
      </p>
      <div className="flex items-center gap-2">
        {normalizedFetchError.code === "AUTH_REQUIRED" ? (
          <Button size="xs" variant="default" onClick={handleReconnectSelected}>
            <Globe className="size-3.5" />
            Reconnect Account
          </Button>
        ) : (
          <Button
            size="xs"
            variant="outline"
            onClick={() => void refetchRemoteCourses()}
          >
            <RefreshCw className="size-3.5" />
            Retry
          </Button>
        )}
      </div>
    </div>
  ) : null;

  return (
    <Dialog
      open={modal.open}
      onOpenChange={(open) => {
        if (!open) closeAddCoursesModal();
      }}
    >
      <DialogContent className="sm:max-w-[680px] max-h-[86vh] flex flex-col p-0 gap-0 overflow-hidden">
        {/* Header */}
        <DialogHeader className="px-5 pt-5 pb-3 shrink-0">
          <DialogTitle>Add Courses from Canvas</DialogTitle>
          <DialogDescription>
            Choose courses from any connected Canvas account. Courses already in
            your vault stay untouched.
          </DialogDescription>
        </DialogHeader>

        {/* Account selector */}
        <div className="px-5 pb-3.5 border-b border-border flex flex-wrap items-center gap-2 shrink-0">
          {accountsLoading ? (
            <Skeleton className="h-9 flex-1 min-w-[220px]" />
          ) : accounts.length > 0 ? (
            <>
              <div className="flex-1 min-w-[220px]">
                <Select
                  value={selectedAccountId}
                  onValueChange={setSelectedAccountId}
                >
                  <SelectTrigger
                    aria-label="Canvas account"
                    className="w-full h-9 text-[13.5px]"
                  >
                    <SelectValue placeholder="Choose a Canvas account" />
                  </SelectTrigger>
                  <SelectContent>
                    {accounts.map((acct) => (
                      <SelectItem key={acct.id} value={acct.id}>
                        <span className="inline-flex items-center gap-2 min-w-0 max-w-full whitespace-nowrap">
                          <span
                            className={cn(
                              "size-1.5 rounded-full shrink-0",
                              accountStatusDotClass(acct.sessionState),
                            )}
                          />
                          <span className="font-medium shrink-0">
                            {acct.displayName}
                          </span>
                          {acct.userName && (
                            <span className="text-muted-foreground truncate min-w-0">
                              · {acct.userName}
                            </span>
                          )}
                        </span>
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              {accountReady && (
                <Button
                  size="icon-sm"
                  variant="ghost"
                  aria-label="Refresh courses"
                  disabled={coursesFetching}
                  onClick={() => void refetchRemoteCourses()}
                >
                  <RefreshCw
                    className={cn(
                      "size-3.5",
                      coursesFetching && "animate-spin",
                    )}
                  />
                </Button>
              )}
            </>
          ) : (
            <span className="text-[13.5px] text-muted-foreground flex items-center gap-1.5 flex-1">
              <Building2 className="size-3.5" />
              No Canvas accounts connected yet
            </span>
          )}

          <Button
            size="sm"
            variant="outline"
            onClick={() =>
              openAddAccountModal({
                mode: "add",
                returnToAddCourses: true,
                previousCoursesAccountId: selectedAccountId || null,
              })
            }
          >
            <Plus className="size-3.5" />
            Add Canvas Account
          </Button>
        </div>

        {/* Body */}
        {!accountsLoading && accounts.length === 0 ? (
          <div className="px-6 py-12 text-center space-y-3.5 flex-1">
            <div className="mx-auto size-10 rounded-lg bg-accent text-accent-foreground flex items-center justify-center">
              <Globe className="size-5" />
            </div>
            <div className="space-y-1">
              <p className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                Connect a Canvas account to browse courses
              </p>
              <p className="text-[13.5px] text-muted-foreground max-w-sm mx-auto">
                Sign in with your school&apos;s SSO login or a Personal Access
                Token. You can add more schools anytime.
              </p>
            </div>
            <Button
              size="sm"
              variant="default"
              onClick={() =>
                openAddAccountModal({
                  mode: "add",
                  returnToAddCourses: true,
                })
              }
            >
              <Plus className="size-3.5" />
              Connect Canvas Account
            </Button>
          </div>
        ) : activeAccount && !accountReady ? (
          <div className="px-6 py-10 text-center space-y-3.5 flex-1">
            <div className="mx-auto max-w-md rounded-lg border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] p-4 text-left">
              <div className="flex items-start gap-2.5 text-[var(--status-warning)]">
                <AlertTriangle className="size-4 shrink-0 mt-0.5" />
                <div className="space-y-0.5">
                  <p className="text-[13.5px] font-medium">
                    {activeAccount.displayName} is{" "}
                    {activeAccount.sessionState === "expired"
                      ? "expired"
                      : "disconnected"}
                    .
                  </p>
                  <p className="text-xs">
                    Reconnect this account to fetch remote courses and archive
                    new classes.
                  </p>
                </div>
              </div>
            </div>
            <Button
              size="sm"
              variant="default"
              onClick={handleReconnectSelected}
            >
              <Globe className="size-3.5" />
              Reconnect {activeAccount.displayName}
            </Button>
          </div>
        ) : (
          <>
            <RemoteCoursePicker
              key={selectedAccountId || "none"}
              mode="add"
              courses={remoteCourses}
              selectedIds={selectedRemoteIds}
              onSelectedIdsChange={setSelectedRemoteIds}
              loading={coursesLoading}
              searchLabel="Filter remote courses"
              errorSlot={fetchErrorSlot}
              className="flex-1"
              toolbarClassName="px-5 py-3 border-b border-border bg-[var(--surface-sunken)]/35"
              listClassName="flex-1 min-h-[220px] max-h-[400px] px-5 py-4"
              listFooter={
                submitError ? (
                  <div
                    role="alert"
                    className="px-3.5 py-2.5 rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] text-[var(--status-error)] text-[13.5px] font-medium"
                  >
                    {submitError}
                  </div>
                ) : null
              }
            />

            {/* Compact sync options disclosure */}
            <Collapsible
              open={syncOptionsOpen}
              onOpenChange={setSyncOptionsOpen}
              className="border-t border-border bg-[var(--surface-sunken)]/50 shrink-0"
            >
              <div className="px-5 py-2 flex items-center justify-between gap-3">
                <p className="text-[13px] text-muted-foreground inline-flex items-center gap-1.5 min-w-0">
                  <SlidersHorizontal className="size-3.5 shrink-0" />
                  <span className="truncate">
                    <span className="font-medium text-secondary-foreground">
                      Sync options:
                    </span>{" "}
                    {syncOptionsSummary(harvestPdfs, harvestArticles)}
                  </span>
                </p>
                <CollapsibleTrigger asChild>
                  <Button size="xs" variant="ghost" className="shrink-0">
                    Customize
                    <ChevronDown
                      className={cn(
                        "size-3.5 transition-transform duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
                        syncOptionsOpen && "rotate-180",
                      )}
                    />
                  </Button>
                </CollapsibleTrigger>
              </div>
              <CollapsibleContent className="px-5 pb-3 pt-0.5 flex flex-wrap items-center gap-x-6 gap-y-2">
                <label
                  htmlFor="add-courses-harvest-pdfs"
                  className="inline-flex items-center gap-2.5 text-[13.5px] text-foreground cursor-pointer select-none"
                >
                  <Switch
                    id="add-courses-harvest-pdfs"
                    checked={harvestPdfs}
                    onCheckedChange={setHarvestPdfs}
                  />
                  <span>External PDFs</span>
                </label>
                <label
                  htmlFor="add-courses-harvest-articles"
                  className="inline-flex items-center gap-2.5 text-[13.5px] text-foreground cursor-pointer select-none"
                >
                  <Switch
                    id="add-courses-harvest-articles"
                    checked={harvestArticles}
                    onCheckedChange={setHarvestArticles}
                  />
                  <span>Web Articles</span>
                </label>
              </CollapsibleContent>
            </Collapsible>
          </>
        )}

        {/* Footer */}
        <DialogFooter className="px-5 py-3.5 border-t border-border flex flex-wrap items-center justify-between gap-3 shrink-0">
          <p className="text-[13px] text-muted-foreground tabular-nums">
            {selectionBreakdown.total === 0
              ? "Select one or more courses to sync."
              : selectionBreakdown.refreshCount > 0 &&
                  selectionBreakdown.newCount > 0
                ? `${selectionBreakdown.newCount} new · ${selectionBreakdown.refreshCount} re-sync selected`
                : selectionBreakdown.refreshCount > 0
                  ? `${selectionBreakdown.refreshCount} existing ${selectionBreakdown.refreshCount === 1 ? "course" : "courses"} selected to re-sync`
                  : `${selectionBreakdown.newCount} new ${selectionBreakdown.newCount === 1 ? "course" : "courses"} ready to archive`}
          </p>
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" onClick={closeAddCoursesModal}>
              Cancel
            </Button>
            <Button
              variant="default"
              size="sm"
              disabled={
                !accountReady || selectionBreakdown.total === 0 || submitting
              }
              onClick={() => void handleStartAddSync()}
            >
              {submitting ? (
                <RefreshCw className="size-3.5 animate-spin" />
              ) : (
                <Archive className="size-3.5" />
              )}
              {submitting
                ? "Starting Sync…"
                : `Add & Sync (${selectionBreakdown.total})`}
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
