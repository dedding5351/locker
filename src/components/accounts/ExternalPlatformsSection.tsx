import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  FileCheck2,
  Globe,
  Link2,
  LogOut,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type { ExternalAccount } from "../../lib/types";
import { formatRelativeTime } from "../../lib/aurora";
import { useExternalSyncActions } from "../../lib/use-external-sync";
import { useUiStore } from "../../stores/ui-store";
import { cn } from "@/lib/utils";
import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Skeleton,
} from "../ui";
import { ExternalCourseMappingDialog } from "./ExternalCourseMappingDialog";

function accountStatusMeta(account: ExternalAccount): {
  label: string;
  dotClass: string;
  textClass: string;
} {
  if (account.sessionExpired) {
    return {
      label: "Session expired",
      dotClass: "bg-[var(--status-warning)]",
      textClass: "text-[var(--status-warning)]",
    };
  }
  if (account.isDisconnected) {
    return {
      label: "Disconnected",
      dotClass: "bg-muted-foreground/55",
      textClass: "text-muted-foreground",
    };
  }
  return {
    label: "Connected",
    dotClass: "bg-[var(--status-success)]",
    textClass: "text-[var(--status-success)]",
  };
}

export function ExternalPlatformsSection() {
  const queryClient = useQueryClient();
  const appShellMounted = useUiStore((s) => s.appShellMounted);
  const openExternalMappingModal = useUiStore(
    (s) => s.openExternalMappingModal,
  );
  const { externalSnapshot, isExternalRunning, startExternalSync } =
    useExternalSyncActions();

  const { data: accounts = [], isLoading } = useQuery({
    queryKey: ["external-accounts"],
    queryFn: () => ipc.connectorListAccounts(),
  });

  // Connect panel state
  const [gradescopeConnecting, setGradescopeConnecting] = useState(false);

  // Account actions state
  const [syncingAccountId, setSyncingAccountId] = useState<string | null>(null);
  const [disconnectingId, setDisconnectingId] = useState<string | null>(null);
  const [removeTarget, setRemoveTarget] = useState<ExternalAccount | null>(
    null,
  );
  const [deleteLocalData, setDeleteLocalData] = useState(false);
  const [removing, setRemoving] = useState(false);

  async function handleConnectGradescope(baseUrl?: string) {
    setGradescopeConnecting(true);
    try {
      const account = await ipc.connectorConnectGradescopeWebview(baseUrl);
      await queryClient.invalidateQueries({ queryKey: ["external-accounts"] });
      toast.success(
        `Connected ${account.displayName}. Map your courses to sync.`,
      );
      openExternalMappingModal(account.id);
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setGradescopeConnecting(false);
    }
  }

  function handleReconnect(account: ExternalAccount) {
    const customBase =
      account.baseUrl && account.baseUrl !== "https://www.gradescope.com"
        ? account.baseUrl
        : undefined;
    void handleConnectGradescope(customBase);
  }

  async function handleSyncAccount(account: ExternalAccount) {
    setSyncingAccountId(account.id);
    try {
      await startExternalSync({ accountId: account.id }, account.displayName);
    } finally {
      setSyncingAccountId(null);
    }
  }

  async function handleDisconnect(account: ExternalAccount) {
    setDisconnectingId(account.id);
    try {
      await ipc.connectorDisconnect(account.id);
      await queryClient.invalidateQueries({ queryKey: ["external-accounts"] });
      toast.info(
        `Disconnected ${account.displayName}. Local vault files remain untouched.`,
      );
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setDisconnectingId(null);
    }
  }

  async function handleConfirmRemove() {
    if (!removeTarget) return;
    setRemoving(true);
    try {
      await ipc.connectorRemoveAccount(removeTarget.id, deleteLocalData);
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
      toast.info(
        deleteLocalData
          ? `Removed ${removeTarget.displayName} and permanently deleted its locally archived files and synced records from your vault.`
          : `Removed ${removeTarget.displayName}. Locally archived files in your vault were kept safely.`,
      );
      setRemoveTarget(null);
      setDeleteLocalData(false);
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setRemoving(false);
    }
  }

  return (
    <section
      id="connected-external-platforms"
      data-testid="external-platforms-section"
      className="space-y-4 border-b border-border pb-8"
    >
      <div>
        <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
          Connected External Platforms
        </h2>
        <p className="text-[13.5px] text-muted-foreground mt-0.5">
          Sync graded homework PDFs, rubrics, regrades, and programming
          autograder results from Gradescope with strictly read-only local
          credentials.
        </p>
      </div>

      {/* Connected external accounts list: clean hairline rows */}
      {isLoading ? (
        <Skeleton className="h-16 w-full" />
      ) : accounts.length > 0 ? (
        <div className="divide-y divide-border border-y border-border">
          {accounts.map((account) => {
            const status = accountStatusMeta(account);
            const active = !account.isDisconnected && !account.sessionExpired;
            return (
              <div
                key={account.id}
                data-testid={`external-account-row-${account.id}`}
                className="py-3.5 flex flex-col @2xl:flex-row @2xl:items-center justify-between gap-3"
              >
                <div className="min-w-0 flex items-start gap-3">
                  <span
                    aria-hidden="true"
                    className="size-8.5 shrink-0 rounded-lg bg-accent text-accent-foreground inline-flex items-center justify-center mt-0.5"
                  >
                    <FileCheck2 className="size-4" />
                  </span>
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-[13.5px] font-semibold text-foreground truncate">
                        {account.displayName}
                      </span>
                      <span
                        className={cn(
                          "inline-flex items-center gap-1.5 text-xs font-medium",
                          status.textClass,
                        )}
                      >
                        <span
                          aria-hidden="true"
                          className={cn(
                            "size-1.5 rounded-full shrink-0",
                            status.dotClass,
                          )}
                        />
                        <span>{status.label}</span>
                      </span>
                    </div>

                    <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground">
                      <span>
                        {account.authMethod === "sso_cookie" ? "SSO" : "Token"}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span>
                        {account.userName ?? "Connected Student"}
                        {account.userEmail ? ` (${account.userEmail})` : ""}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className="tabular-nums font-medium text-foreground/80">
                        {account.linkedCoursesCount}{" "}
                        {account.linkedCoursesCount === 1
                          ? "course linked"
                          : "courses linked"}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className="truncate max-w-[220px]">
                        {account.baseUrl.replace(/^https?:\/\//, "")}
                      </span>
                      {account.lastVerifiedAt && (
                        <>
                          <span aria-hidden="true">·</span>
                          <span>
                            Verified{" "}
                            {formatRelativeTime(account.lastVerifiedAt)}
                          </span>
                        </>
                      )}
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                  {!active && (
                    <Button
                      size="xs"
                      variant="default"
                      aria-label={`Reconnect ${account.displayName}`}
                      disabled={gradescopeConnecting}
                      onClick={() => handleReconnect(account)}
                    >
                      <RefreshCw
                        className={cn(
                          "size-3",
                          gradescopeConnecting && "animate-spin",
                        )}
                      />
                      Reconnect
                    </Button>
                  )}

                  <Button
                    size="xs"
                    variant="outline"
                    disabled={!active}
                    onClick={() => openExternalMappingModal(account.id)}
                  >
                    <Link2 className="size-3" />
                    Map &amp; Sync Courses
                  </Button>

                  {active &&
                    (() => {
                      const isThisAccountSyncing =
                        syncingAccountId === account.id ||
                        (isExternalRunning &&
                          (!externalSnapshot.accountId ||
                            externalSnapshot.accountId === account.id));
                      return (
                        <Button
                          size="xs"
                          variant="secondary"
                          disabled={isThisAccountSyncing || isExternalRunning}
                          onClick={() => void handleSyncAccount(account)}
                        >
                          <RefreshCw
                            className={cn(
                              "size-3",
                              isThisAccountSyncing && "animate-spin",
                            )}
                          />
                          {isThisAccountSyncing ? "Syncing…" : "Sync"}
                        </Button>
                      );
                    })()}

                  {!account.isDisconnected && (
                    <Button
                      size="xs"
                      variant="ghost"
                      aria-label={`Disconnect ${account.displayName}`}
                      disabled={disconnectingId === account.id}
                      onClick={() => void handleDisconnect(account)}
                    >
                      <LogOut className="size-3" />
                      Disconnect
                    </Button>
                  )}

                  <Button
                    size="xs"
                    variant="ghost"
                    aria-label={`Remove ${account.displayName}`}
                    className="text-muted-foreground hover:text-destructive hover:bg-[var(--status-error-bg)]"
                    onClick={() => {
                      setRemoveTarget(account);
                      setDeleteLocalData(false);
                    }}
                  >
                    <Trash2 className="size-3" />
                    Remove
                  </Button>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}

      {/* Gradescope WebView SSO Connect Panel */}
      <div
        data-testid="connect-panel-gradescope"
        className={cn(
          "flex flex-col @2xl:flex-row @2xl:items-center justify-between gap-3",
          accounts.length === 0 && "border-y border-border py-4",
        )}
      >
        <div className="space-y-0.5 max-w-2xl">
          <div className="flex items-center gap-2 text-[13.5px] font-semibold text-foreground">
            <FileCheck2 className="size-4 text-[var(--status-info)] shrink-0" />
            <span>Gradescope</span>
          </div>
          <p className="text-[13px] text-muted-foreground leading-relaxed">
            Sign in via Gradescope&apos;s isolated WebView (supports School
            Credentials, campus SSO + Duo MFA, or direct email login) to archive
            original &amp; graded annotated PDFs, rubrics, regrades, and
            autograder results.
          </p>
        </div>
        <div className="shrink-0">
          <Button
            size="sm"
            variant={accounts.length === 0 ? "default" : "outline"}
            disabled={gradescopeConnecting}
            onClick={() => void handleConnectGradescope()}
          >
            <Globe className="size-3.5" />
            {gradescopeConnecting
              ? "Opening Gradescope Sign-In…"
              : "Sign in to Gradescope (WebView SSO)"}
          </Button>
        </div>
      </div>

      <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <ShieldCheck className="size-3.5 text-[var(--status-success)] shrink-0" />
        <span>
          Strictly read-only sync. Credentials stay encrypted locally and are
          never forwarded to third-party CDNs or S3.
        </span>
      </div>

      {/* Standalone fallback when SettingsView is rendered outside AppShell */}
      {!appShellMounted && <ExternalCourseMappingDialog />}

      {/* Safe Remove External Account Dialog */}
      <Dialog
        open={removeTarget != null}
        onOpenChange={(open) => {
          if (!open) {
            setRemoveTarget(null);
            setDeleteLocalData(false);
          }
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>Remove {removeTarget?.displayName}?</DialogTitle>
            <DialogDescription>
              Locker will delete stored credentials for this external platform
              account.
            </DialogDescription>
          </DialogHeader>

          {removeTarget && (
            <div className="space-y-3.5">
              {deleteLocalData ? (
                <div
                  data-testid="remove-external-destructive-banner"
                  className="rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] px-3.5 py-2.5 text-[13.5px] text-[var(--status-error)] flex items-start gap-2"
                >
                  <AlertTriangle className="size-4 shrink-0 mt-0.5" />
                  <span>
                    Warning: Checking this box will permanently delete locally
                    downloaded files for this account from your Locker vault on
                    disk and clear their index entries.
                  </span>
                </div>
              ) : (
                <p
                  data-testid="remove-external-safety-banner"
                  className="text-[13.5px] text-secondary-foreground flex items-start gap-2 leading-relaxed"
                >
                  <ShieldCheck className="size-4 shrink-0 mt-0.5 text-[var(--status-success)]" />
                  <span>
                    Your locally archived PDFs and Markdown files on disk will
                    be kept safely in your vault.
                  </span>
                </p>
              )}

              <label className="flex items-start gap-3 border-t border-border pt-3 cursor-pointer">
                <Checkbox
                  checked={deleteLocalData}
                  onCheckedChange={(checked) =>
                    setDeleteLocalData(Boolean(checked))
                  }
                  className="mt-0.5"
                />
                <span className="text-[13.5px] text-foreground leading-relaxed">
                  Also permanently delete locally archived files and synced
                  records for this account from my vault
                </span>
              </label>

              <DialogFooter>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={removing}
                  onClick={() => {
                    setRemoveTarget(null);
                    setDeleteLocalData(false);
                  }}
                >
                  Cancel
                </Button>
                <Button
                  variant="destructive"
                  size="sm"
                  disabled={removing}
                  onClick={() => void handleConfirmRemove()}
                >
                  {removing ? (
                    <RefreshCw className="size-3.5 animate-spin" />
                  ) : (
                    <Trash2 className="size-3.5" />
                  )}
                  {removing ? "Removing…" : "Remove Account"}
                </Button>
              </DialogFooter>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </section>
  );
}
