import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Globe, KeyRound, RefreshCw } from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import { useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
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
  Tabs,
  TabsList,
  TabsTrigger,
} from "../ui";

export function SessionExpiredModal() {
  const sessionExpired = useSyncStore((s) => s.sessionExpired);
  const dismissSessionExpired = useSyncStore((s) => s.dismissSessionExpired);
  const refreshStatus = useSyncStore((s) => s.refreshStatus);
  const showToast = useUiStore((s) => s.showToast);
  const queryClient = useQueryClient();

  const { data: accounts = [] } = useQuery({
    queryKey: ["auth-accounts"],
    queryFn: () => ipc.authListAccounts(),
    enabled: sessionExpired != null,
  });

  const normalizedExpiredUrl = sessionExpired?.institutionUrl
    ?.replace(/\/+$/, "")
    .toLowerCase();
  const matchedAccount = sessionExpired?.accountId
    ? accounts.find((a) => a.id === sessionExpired.accountId)
    : normalizedExpiredUrl
      ? accounts.find(
          (a) =>
            a.baseUrl.replace(/\/+$/, "").toLowerCase() ===
            normalizedExpiredUrl,
        )
      : undefined;

  const preferredMethod: "sso" | "pat" =
    (sessionExpired?.authMethod ?? matchedAccount?.authMethod) === "pat"
      ? "pat"
      : "sso";

  const [method, setMethod] = useState<"sso" | "pat">(preferredMethod);
  const [patToken, setPatToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setMethod(preferredMethod);
    setPatToken("");
    setError(null);
  }, [
    preferredMethod,
    sessionExpired?.accountId,
    sessionExpired?.institutionUrl,
    sessionExpired?.runId,
  ]);

  if (!sessionExpired) return null;

  const targetUrl =
    sessionExpired.institutionUrl ||
    matchedAccount?.baseUrl ||
    "canvas.university.edu";
  const accountLabel =
    sessionExpired.institutionName ||
    matchedAccount?.displayName ||
    targetUrl.replace(/^https?:\/\//i, "");
  const accountUser = matchedAccount?.userName ?? matchedAccount?.userEmail;
  const secondaryContext =
    accountUser ??
    (targetUrl.replace(/^https?:\/\//i, "") !== accountLabel
      ? targetUrl.replace(/^https?:\/\//i, "")
      : null);

  async function handleSignInAndResume() {
    if (method === "pat" && !patToken.trim()) return;
    setBusy(true);
    setError(null);
    try {
      if (method === "pat") {
        await ipc.authConnectPat(
          targetUrl,
          patToken.trim(),
          sessionExpired?.accountId ?? matchedAccount?.id,
        );
      } else {
        await ipc.authStartSsoLogin(
          targetUrl,
          sessionExpired?.accountId ?? matchedAccount?.id,
        );
      }
      await ipc.syncResume();
      dismissSessionExpired();
      await Promise.all([
        refreshStatus(),
        queryClient.invalidateQueries({ queryKey: ["auth-accounts"] }),
        queryClient.invalidateQueries({ queryKey: ["auth-status"] }),
      ]);
      showToast(
        `Session refreshed for ${accountLabel}. Resuming sync from checkpoint.`,
        "success",
      );
    } catch (err) {
      setError(normalizeIpcError(err).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog
      open={true}
      onOpenChange={(open) => {
        if (!open) dismissSessionExpired();
      }}
    >
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>Your school session expired</DialogTitle>
          <DialogDescription>
            Sync paused safely at your last checkpoint with all downloaded files
            intact. Re-authenticate to continue.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4">
          <div className="border-y border-border py-3 space-y-1">
            <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5 text-[13.5px]">
              <span className="font-semibold text-foreground">
                {accountLabel}
              </span>
              {secondaryContext && (
                <span className="text-xs text-muted-foreground truncate">
                  · {secondaryContext}
                </span>
              )}
            </div>
            <p className="text-xs text-muted-foreground leading-relaxed">
              {sessionExpired.reason}
            </p>
          </div>

          <Tabs
            value={method}
            onValueChange={(v) => {
              setMethod(v as "sso" | "pat");
              setError(null);
            }}
          >
            <TabsList variant="segmented" aria-label="Re-authentication method">
              <TabsTrigger value="sso">
                <Globe className="size-3.5" />
                School SSO
              </TabsTrigger>
              <TabsTrigger value="pat">
                <KeyRound className="size-3.5" />
                Access Token
              </TabsTrigger>
            </TabsList>
          </Tabs>

          {method === "pat" && (
            <div className="space-y-1.5">
              <Label htmlFor="session-expired-pat">
                New Personal Access Token
              </Label>
              <Input
                id="session-expired-pat"
                type="password"
                value={patToken}
                onChange={(e) => setPatToken(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && patToken.trim() && !busy) {
                    e.preventDefault();
                    void handleSignInAndResume();
                  }
                }}
                placeholder="Paste your Canvas access token"
                className="h-9 text-[13.5px]"
              />
            </div>
          )}

          {error && (
            <p role="alert" className="text-xs text-[var(--status-error)]">
              {error}
            </p>
          )}
        </div>

        <DialogFooter>
          <Button variant="outline" size="sm" onClick={dismissSessionExpired}>
            Cancel
          </Button>
          <Button
            variant="default"
            size="sm"
            disabled={busy || (method === "pat" && !patToken.trim())}
            onClick={() => void handleSignInAndResume()}
          >
            {busy ? (
              <RefreshCw className="size-3.5 motion-safe:animate-spin" />
            ) : method === "pat" ? (
              <KeyRound className="size-3.5" />
            ) : (
              <Globe className="size-3.5" />
            )}
            {busy
              ? "Re-authenticating…"
              : method === "pat"
                ? "Save token & resume"
                : "Sign in again to resume"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
