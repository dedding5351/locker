import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Building2,
  Globe,
  KeyRound,
  RefreshCw,
} from "lucide-react";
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
            Sync paused safely for {accountLabel} with your checkpoint
            preserved. No downloaded files were lost.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-3.5">
          {/* Account Context Pill */}
          <div className="rounded-lg border border-border bg-[var(--surface-sunken)] px-3 py-2.5 flex items-center gap-2.5">
            <Building2 className="size-4 text-muted-foreground shrink-0" />
            <div className="min-w-0">
              <p className="text-[13px] font-semibold text-foreground truncate">
                {accountLabel}
              </p>
              <p className="text-xs text-muted-foreground truncate">
                {targetUrl}
                {accountUser ? ` · ${accountUser}` : ""}
              </p>
            </div>
          </div>

          <div className="flex items-start gap-2.5 p-3 rounded-lg border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] text-[var(--status-warning)] text-xs leading-relaxed">
            <AlertTriangle className="size-4 shrink-0 mt-0.5" />
            <span>{sessionExpired.reason}</span>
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
            <div
              role="alert"
              className="px-3 py-2 rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] text-[var(--status-error)] text-xs"
            >
              {error}
            </div>
          )}
        </div>

        <DialogFooter>
          <Button variant="outline" size="sm" onClick={dismissSessionExpired}>
            Pause for Now
          </Button>
          <Button
            variant="default"
            size="sm"
            disabled={busy || (method === "pat" && !patToken.trim())}
            onClick={() => void handleSignInAndResume()}
          >
            {busy ? (
              <RefreshCw className="size-3.5 animate-spin" />
            ) : method === "pat" ? (
              <KeyRound className="size-3.5" />
            ) : (
              <Globe className="size-3.5" />
            )}
            {busy
              ? "Re-authenticating…"
              : method === "pat"
                ? "Save Token & Resume"
                : "Sign in Again to Resume"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
