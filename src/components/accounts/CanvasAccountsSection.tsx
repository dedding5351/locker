import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Building2,
  Globe,
  LogOut,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import type { CanvasAccount } from "../../lib/types";
import { formatRelativeTime } from "../../lib/aurora";
import { formatAccountBadge } from "../../lib/format";
import { credentialStoreName } from "../../lib/platform";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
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

function sessionStatusDotClass(state: CanvasAccount["sessionState"]): string {
  switch (state) {
    case "connected":
      return "bg-[var(--status-success)]";
    case "demo":
      return "bg-[var(--status-info)]";
    case "expired":
      return "bg-[var(--status-warning)]";
    default:
      return "bg-muted-foreground/55";
  }
}

function sessionStatusTextClass(state: CanvasAccount["sessionState"]): string {
  switch (state) {
    case "connected":
      return "text-[var(--status-success)]";
    case "demo":
      return "text-[var(--status-info)]";
    case "expired":
      return "text-[var(--status-warning)]";
    default:
      return "text-muted-foreground";
  }
}

const MONOGRAM_STOP_WORDS = new Set([
  "canvas",
  "www",
  "edu",
  "com",
  "org",
  "net",
  "instructure",
  "of",
  "the",
  "and",
]);

/** Two-letter institution monogram (e.g. "Pacific Tech" -> "PT", "canvas.extension.edu" -> "EX"). */
function institutionMonogram(account: CanvasAccount): string {
  const cleaned = account.displayName.replace(/\(.*?\)/g, "").trim();
  const isDomain = /^[\w-]+(\.[\w-]+)+$/.test(cleaned);
  if (isDomain) {
    const parts = cleaned
      .split(".")
      .filter((p) => p && !MONOGRAM_STOP_WORDS.has(p.toLowerCase()));
    const base = parts[0] ?? cleaned;
    return base.slice(0, 2).toUpperCase();
  }
  const words = cleaned
    .split(/[\s-]+/)
    .filter((w) => w && !MONOGRAM_STOP_WORDS.has(w.toLowerCase()));
  if (words.length >= 2) {
    return `${words[0][0]}${words[1][0]}`.toUpperCase();
  }
  const single = words[0] ?? cleaned;
  return single.slice(0, 2).toUpperCase() || "CA";
}

function AccountAvatar({ account }: { account: CanvasAccount }) {
  const [imageFailed, setImageFailed] = useState(false);
  const showImage = Boolean(account.userAvatarUrl) && !imageFailed;

  return (
    <span
      aria-hidden="true"
      className="relative size-9 shrink-0 overflow-hidden rounded-lg bg-accent text-accent-foreground inline-flex items-center justify-center text-xs font-semibold tracking-[0.02em] select-none"
    >
      {showImage ? (
        <img
          src={account.userAvatarUrl ?? undefined}
          alt=""
          className="size-full object-cover"
          onError={() => setImageFailed(true)}
        />
      ) : (
        institutionMonogram(account)
      )}
    </span>
  );
}

export function CanvasAccountsSection() {
  const queryClient = useQueryClient();
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const openAddAccountModal = useUiStore((s) => s.openAddAccountModal);

  const { data: accounts = [], isLoading } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
  });

  const [removeTarget, setRemoveTarget] = useState<CanvasAccount | null>(null);
  const [deleteLocalCourses, setDeleteLocalCourses] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [disconnectingId, setDisconnectingId] = useState<string | null>(null);
  const [demoBusy, setDemoBusy] = useState(false);

  async function handleDisconnect(account: CanvasAccount) {
    setDisconnectingId(account.id);
    try {
      await ipc.authDisconnect(account.id);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["auth-accounts"] }),
        queryClient.invalidateQueries({ queryKey: ["auth-status"] }),
      ]);
      toast.info(
        `Disconnected ${account.displayName}. Your local courses and vault files remain untouched.`,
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
      const result = await ipc.authRemoveAccount(
        removeTarget.id,
        deleteLocalCourses,
      );
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["auth-accounts"] }),
        queryClient.invalidateQueries({ queryKey: ["auth-status"] }),
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
        queryClient.invalidateQueries({ queryKey: ["courses"] }),
      ]);
      toast.info(
        deleteLocalCourses && result.removedCoursesCount > 0
          ? `Removed ${removeTarget.displayName} and cleared ${result.removedCoursesCount} indexed ${result.removedCoursesCount === 1 ? "course" : "courses"}. Vault files on disk remain untouched.`
          : `Removed ${removeTarget.displayName} credentials. Your local courses and vault files remain untouched.`,
      );
      setRemoveTarget(null);
      setDeleteLocalCourses(false);
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setRemoving(false);
    }
  }

  async function handleLoadDemo() {
    setDemoBusy(true);
    try {
      await ipc.vaultSeedDemo();
      await queryClient.invalidateQueries();
      toast.success("Demo Vault loaded.");
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setDemoBusy(false);
    }
  }

  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex-1 min-w-0">
          <div className="flex items-baseline gap-2">
            <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
              Canvas Accounts
            </h2>
          </div>
          <p className="text-[13.5px] text-muted-foreground mt-0.5">
            Connect one or more school Canvas accounts to archive courses across
            institutions into a single local vault.
          </p>
        </div>

        <Button
          size="sm"
          variant="default"
          className="shrink-0"
          onClick={() =>
            openAddAccountModal({
              mode: "add",
              returnToAddCourses: true,
            })
          }
        >
          <Plus className="size-3.5" />
          Add Canvas Account
        </Button>
      </div>

      {isLoading ? (
        <div className="space-y-2.5">
          <Skeleton className="h-20 w-full" />
        </div>
      ) : accounts.length === 0 ? (
        <div className="border-y border-border py-8 text-center space-y-2.5">
          <Building2 className="size-5 mx-auto text-muted-foreground" />
          <div className="space-y-0.5">
            <p className="text-[13.5px] font-medium text-foreground">
              No Canvas accounts connected
            </p>
            <p className="text-xs text-muted-foreground">
              Your local vault remains browsable offline. Add a school account
              to discover and archive more classes.
            </p>
          </div>
          <div className="flex items-center justify-center gap-2 pt-1">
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
              Add Canvas Account
            </Button>
          </div>
        </div>
      ) : (
        <div className="divide-y divide-border border-y border-border">
          {accounts.map((account) => {
            const isConnected =
              account.sessionState === "connected" ||
              account.sessionState === "demo";
            const needsReconnect =
              account.sessionState === "expired" ||
              account.sessionState === "disconnected";
            const badge = formatAccountBadge(
              account.sessionState,
              account.authMethod,
            );
            const isDemo = badge.methodLabel === null;

            return (
              <div
                key={account.id}
                data-testid={`canvas-account-row-${account.id}`}
                className="py-3.5 flex flex-col @2xl:flex-row @2xl:items-center justify-between gap-3"
              >
                <div className="min-w-0 flex items-start gap-3">
                  <AccountAvatar account={account} />
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-[13.5px] font-semibold text-foreground truncate">
                        {account.displayName}
                      </span>
                      <span
                        className={cn(
                          "inline-flex items-center gap-1.5 text-xs font-medium",
                          sessionStatusTextClass(account.sessionState),
                          !isDemo && "capitalize",
                        )}
                      >
                        <span
                          aria-hidden="true"
                          className={cn(
                            "size-1.5 rounded-full shrink-0",
                            sessionStatusDotClass(account.sessionState),
                          )}
                        />
                        <span>{badge.stateLabel}</span>
                      </span>
                    </div>

                    <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground">
                      {badge.methodLabel && (
                        <>
                          <span>{badge.methodLabel}</span>
                          <span aria-hidden="true">·</span>
                        </>
                      )}
                      <span>
                        {account.userName ?? "Connected Student"}
                        {account.userEmail ? ` (${account.userEmail})` : ""}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className="tabular-nums font-medium text-foreground/80">
                        {account.syncedCoursesCount}{" "}
                        {account.syncedCoursesCount === 1
                          ? "course"
                          : "courses"}{" "}
                        synced
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className="truncate max-w-[240px]">
                        {account.baseUrl}
                      </span>
                      {account.lastSyncedAt && (
                        <>
                          <span aria-hidden="true">·</span>
                          <span>
                            Last synced{" "}
                            {formatRelativeTime(account.lastSyncedAt)}
                          </span>
                        </>
                      )}
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                  <Button
                    size="xs"
                    variant="outline"
                    disabled={!isConnected}
                    onClick={() => openAddCoursesModal(account.id)}
                  >
                    <Plus className="size-3" />
                    Add Courses
                  </Button>

                  {account.authMethod !== "demo" && (
                    <Button
                      size="xs"
                      variant={needsReconnect ? "default" : "outline"}
                      onClick={() =>
                        openAddAccountModal({
                          mode: "reconnect",
                          accountId: account.id,
                          defaultBaseUrl: account.baseUrl,
                          defaultMethod:
                            account.authMethod === "pat" ? "pat" : "sso",
                          returnToAddCourses: false,
                        })
                      }
                    >
                      <Globe className="size-3" />
                      Reconnect
                    </Button>
                  )}

                  {account.authMethod !== "demo" &&
                    account.sessionState === "connected" && (
                      <Button
                        size="xs"
                        variant="ghost"
                        aria-label={`Disconnect ${account.displayName}`}
                        disabled={disconnectingId === account.id}
                        onClick={() => void handleDisconnect(account)}
                      >
                        <LogOut className="size-3" />
                        {disconnectingId === account.id
                          ? "Disconnecting…"
                          : "Disconnect"}
                      </Button>
                    )}

                  <Button
                    size="xs"
                    variant="ghost"
                    aria-label={`Remove ${account.displayName}`}
                    className="text-muted-foreground hover:text-destructive hover:bg-[var(--status-error-bg)]"
                    onClick={() => {
                      setRemoveTarget(account);
                      setDeleteLocalCourses(false);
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
      )}

      {/* Footer Keychain Note + Demo Seed */}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-1 text-xs text-muted-foreground">
        <span className="inline-flex items-center gap-1.5">
          <ShieldCheck className="size-3.5 text-[var(--status-success)] shrink-0" />
          Credentials stay encrypted in your {credentialStoreName()}. Removing
          an account never deletes files on disk.
        </span>
        <Button
          size="xs"
          variant="ghost"
          disabled={demoBusy}
          onClick={() => void handleLoadDemo()}
        >
          {demoBusy ? "Loading…" : "Seed Demo Vault"}
        </Button>
      </div>

      {/* Safe Remove Account Confirmation Dialog */}
      <Dialog
        open={removeTarget != null}
        onOpenChange={(open) => {
          if (!open) {
            setRemoveTarget(null);
            setDeleteLocalCourses(false);
          }
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>Remove {removeTarget?.displayName}?</DialogTitle>
            <DialogDescription>
              Locker will delete stored credentials for this Canvas account from
              your {credentialStoreName()}.
            </DialogDescription>
          </DialogHeader>

          {removeTarget && (
            <div className="space-y-3.5">
              <p className="text-[13.5px] text-secondary-foreground flex items-start gap-2 leading-relaxed">
                <ShieldCheck className="size-4 shrink-0 mt-0.5 text-[var(--status-success)]" />
                <span>
                  Your downloaded Markdown notes, PDFs, and submissions on disk
                  are never deleted.
                </span>
              </p>

              {removeTarget.syncedCoursesCount > 0 && (
                <label className="flex items-start gap-3 border-t border-border pt-3 cursor-pointer">
                  <Checkbox
                    checked={deleteLocalCourses}
                    onCheckedChange={setDeleteLocalCourses}
                    className="mt-0.5"
                  />
                  <span className="text-[13.5px] text-foreground leading-relaxed">
                    Also remove{" "}
                    <strong className="font-semibold tabular-nums">
                      {removeTarget.syncedCoursesCount}
                    </strong>{" "}
                    {removeTarget.syncedCoursesCount === 1
                      ? "course"
                      : "courses"}{" "}
                    from Locker&apos;s local library index (files on disk still
                    remain untouched)
                  </span>
                </label>
              )}

              <DialogFooter>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={removing}
                  onClick={() => {
                    setRemoveTarget(null);
                    setDeleteLocalCourses(false);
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
