import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookMarked,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  KeyRound,
  LogOut,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import { formatRelativeTime } from "../../lib/aurora";
import { credentialStoreName } from "../../lib/platform";
import { GEMINI_TIER_SOURCE_CAPS, type GeminiPlanTier } from "../../lib/types";
import { validateGoogleOAuthCredentials } from "../../lib/validation";
import { cn } from "@/lib/utils";
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Input,
  Label,
  Skeleton,
} from "../ui";

const PLAN_TIER_OPTIONS: ReadonlyArray<{ id: GeminiPlanTier; label: string }> =
  [
    { id: "free", label: `Free (${GEMINI_TIER_SOURCE_CAPS.free})` },
    { id: "plus", label: `AI Plus (${GEMINI_TIER_SOURCE_CAPS.plus})` },
    { id: "pro", label: `AI Pro (${GEMINI_TIER_SOURCE_CAPS.pro})` },
    { id: "ultra", label: `AI Ultra (${GEMINI_TIER_SOURCE_CAPS.ultra})` },
  ];

interface MappedGoogleError {
  code: string | null;
  message: string;
  showOpenWebAction?: boolean;
}

function mapGoogleConnectError(err: unknown): MappedGoogleError {
  const normalized = normalizeIpcError(err);
  const code = normalized.code ?? null;
  const raw = normalized.message || "Could not sign in to Google.";
  const upper = `${code ?? ""} ${raw}`.toUpperCase();

  if (
    upper.includes("WORKSPACE_ACCOUNT_NOT_SUPPORTED") ||
    upper.includes("403")
  ) {
    return {
      code: "WORKSPACE_ACCOUNT_NOT_SUPPORTED",
      message:
        "Google's Gemini Notebook API currently supports personal @gmail.com accounts only. Sign in with a personal Gmail account, or use Save Pack to Folder inside any course.",
    };
  }
  if (
    upper.includes("NOTEBOOK_ACCOUNT_UNINITIALIZED") ||
    upper.includes("404")
  ) {
    return {
      code: "NOTEBOOK_ACCOUNT_UNINITIALIZED",
      message:
        "Open notebook.google.com once with your personal Gmail account to initialize Gemini Notebook, then try signing in again.",
      showOpenWebAction: true,
    };
  }
  return { code, message: raw };
}

export function GeminiNotebookSection() {
  const queryClient = useQueryClient();

  const { data: authStatus, isLoading } = useQuery({
    queryKey: ["gemini-auth-status"],
    queryFn: () => ipc.notebookGetAuthStatus(),
  });

  const [connecting, setConnecting] = useState(false);
  const [disconnecting, setDisconnecting] = useState(false);
  const [updatingTier, setUpdatingTier] = useState(false);
  const [connectError, setConnectError] = useState<MappedGoogleError | null>(
    null,
  );

  // Collapsible Advanced BYO OAuth Credentials form
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [quotaProjectId, setQuotaProjectId] = useState("");
  const [savingOAuth, setSavingOAuth] = useState(false);
  const [clearingOAuth, setClearingOAuth] = useState(false);
  const [oauthError, setOauthError] = useState<string | null>(null);

  async function handleConnectGoogle() {
    setConnecting(true);
    setConnectError(null);
    try {
      const next = await ipc.notebookConnectGoogle();
      queryClient.setQueryData(["gemini-auth-status"], next);
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
      toast.success(
        next.account?.email
          ? `Connected ${next.account.email} for Gemini Notebook.`
          : "Connected Google account for Gemini Notebook.",
      );
    } catch (err) {
      const mapped = mapGoogleConnectError(err);
      setConnectError(mapped);
      toast.error(mapped.message);
    } finally {
      setConnecting(false);
    }
  }

  async function handleDisconnectGoogle() {
    setDisconnecting(true);
    setConnectError(null);
    try {
      await ipc.notebookDisconnectGoogle();
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
      toast.info(
        "Disconnected Google account. Your linked notebook history stays in Locker.",
      );
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setDisconnecting(false);
    }
  }

  async function handleTierChange(nextTier: GeminiPlanTier) {
    if (!authStatus || nextTier === authStatus.planTier) return;
    setUpdatingTier(true);
    try {
      const next = await ipc.notebookSetPlanTier(nextTier);
      queryClient.setQueryData(["gemini-auth-status"], next);
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
      await queryClient.invalidateQueries({ queryKey: ["course-notebooks"] });
      toast.success(
        `Updated notebook source limit to ${next.sourceCap} sources.`,
      );
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setUpdatingTier(false);
    }
  }

  async function handleSaveCustomOAuth(e: React.FormEvent) {
    e.preventDefault();
    const validationError = validateGoogleOAuthCredentials(
      clientId,
      clientSecret,
    );
    if (validationError) {
      setOauthError(validationError);
      return;
    }
    const trimmedId = clientId.trim();
    const trimmedSecret = clientSecret.trim();
    setOauthError(null);
    setSavingOAuth(true);
    try {
      const next = await ipc.notebookSaveCustomOAuthConfig({
        clientId: trimmedId,
        clientSecret: trimmedSecret,
        quotaProjectId: quotaProjectId.trim() || null,
      });
      // Immediately clear secret from memory/DOM so plaintext is never retained
      setClientSecret("");
      setClientId("");
      setQuotaProjectId(next.customQuotaProjectId ?? "");
      queryClient.setQueryData(["gemini-auth-status"], next);
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
      toast.success(
        `Saved custom Google OAuth credentials in your ${credentialStoreName()}.`,
      );
    } catch (err) {
      const msg = normalizeIpcError(err).message;
      setOauthError(msg);
      toast.error(msg);
    } finally {
      setSavingOAuth(false);
    }
  }

  async function handleResetCustomOAuth() {
    setClearingOAuth(true);
    setOauthError(null);
    try {
      const next = await ipc.notebookClearCustomOAuthConfig();
      setClientId("");
      setClientSecret("");
      setQuotaProjectId("");
      queryClient.setQueryData(["gemini-auth-status"], next);
      await queryClient.invalidateQueries({ queryKey: ["gemini-auth-status"] });
      toast.info("Reset Google OAuth credentials to default.");
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setClearingOAuth(false);
    }
  }

  if (isLoading || !authStatus) {
    return (
      <div className="space-y-4">
        <Skeleton className="h-5 w-40" />
        <Skeleton className="h-20 w-full" />
      </div>
    );
  }

  const isConnected = authStatus.connected && authStatus.account !== null;
  const sessionExpired = Boolean(authStatus.account?.sessionExpired);

  return (
    <section
      className="space-y-4"
      data-testid="gemini-notebook-settings-section"
    >
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex-1 min-w-0">
          <h2 className="flex items-center gap-2 text-[15px] font-semibold tracking-[-0.015em] text-foreground">
            <BookMarked className="size-4 text-primary shrink-0" />
            Gemini Notebook
          </h2>
          <p className="text-[13.5px] text-muted-foreground mt-0.5">
            Connect a personal Gmail account to create and update study
            notebooks directly from Locker.
          </p>
        </div>
        <Button
          size="xs"
          variant="outline"
          className="shrink-0"
          onClick={() => void openExternalUrl("https://notebook.google.com")}
        >
          <ExternalLink className="size-3" />
          Open Gemini Notebook
        </Button>
      </div>

      {/* Account connection surface: clean hairline rows */}
      <div className="divide-y divide-border border-y border-border">
        <div className="py-3.5 space-y-3">
          {isConnected && authStatus.account ? (
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 space-y-0.5">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[13.5px] font-semibold text-foreground truncate">
                    {authStatus.account.email}
                  </span>
                  <span
                    data-testid="gemini-account-status"
                    className={cn(
                      "inline-flex items-center gap-1.5 text-xs font-medium",
                      sessionExpired
                        ? "text-[var(--status-warning)]"
                        : "text-[var(--status-success)]",
                    )}
                  >
                    <span
                      aria-hidden="true"
                      className={cn(
                        "size-1.5 rounded-full shrink-0",
                        sessionExpired
                          ? "bg-[var(--status-warning)]"
                          : "bg-[var(--status-success)]",
                      )}
                    />
                    <span>
                      {sessionExpired ? "Session expired" : "Connected"}
                    </span>
                  </span>
                </div>
                <p className="text-xs text-muted-foreground">
                  {authStatus.account.displayName
                    ? `${authStatus.account.displayName} · `
                    : ""}
                  {authStatus.account.lastVerifiedAt
                    ? `Verified ${formatRelativeTime(authStatus.account.lastVerifiedAt)}`
                    : "Personal Gmail account ready for direct upload"}
                </p>
              </div>

              <div className="flex flex-wrap items-center gap-2 shrink-0">
                {sessionExpired && (
                  <Button
                    size="sm"
                    variant="default"
                    data-testid="gemini-notebook-connect-btn"
                    disabled={connecting}
                    onClick={() => void handleConnectGoogle()}
                  >
                    <RefreshCw
                      className={
                        connecting ? "size-3.5 animate-spin" : "size-3.5"
                      }
                    />
                    {connecting ? "Connecting…" : "Reconnect Google"}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="outline"
                  disabled={disconnecting}
                  onClick={() => void handleDisconnectGoogle()}
                >
                  <LogOut className="size-3.5" />
                  {disconnecting ? "Disconnecting…" : "Disconnect"}
                </Button>
              </div>
            </div>
          ) : authStatus.oauthConfigured ? (
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 space-y-0.5 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[13.5px] font-medium text-foreground">
                    Personal Google account
                  </span>
                  <span
                    data-testid="gemini-account-status"
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-muted-foreground"
                  >
                    <span
                      aria-hidden="true"
                      className="size-1.5 rounded-full bg-muted-foreground/55 shrink-0"
                    />
                    <span>Not connected</span>
                  </span>
                </div>
                <p className="text-[13px] text-muted-foreground leading-relaxed">
                  Works with personal @gmail.com accounts. Make sure you have
                  visited notebook.google.com at least once.
                </p>
              </div>

              <Button
                size="sm"
                variant="default"
                data-testid="gemini-notebook-connect-btn"
                disabled={connecting}
                onClick={() => void handleConnectGoogle()}
              >
                <ShieldCheck className="size-3.5" />
                {connecting ? "Signing in…" : "Sign in with Google"}
              </Button>
            </div>
          ) : (
            <div className="space-y-1">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[13.5px] font-medium text-foreground">
                  Direct cloud upload not configured
                </span>
                <span
                  data-testid="gemini-account-status"
                  className="inline-flex items-center gap-1.5 text-xs font-medium text-muted-foreground"
                >
                  <span
                    aria-hidden="true"
                    className="size-1.5 rounded-full bg-muted-foreground/55 shrink-0"
                  />
                  <span>Local pack ready</span>
                </span>
              </div>
              <p className="text-[13px] text-muted-foreground leading-relaxed">
                Source builds work right away using Save Pack to Folder inside
                any course. To enable 1-click cloud upload, add your own Google
                Cloud Desktop OAuth Client ID below.
              </p>
            </div>
          )}

          {connectError && (
            <div
              role="alert"
              className="rounded-lg border border-[var(--status-warning-border)] bg-[var(--status-warning-bg)] px-3.5 py-2.5 flex flex-wrap items-start justify-between gap-3"
            >
              <div className="flex items-start gap-2 min-w-0 flex-1">
                <AlertTriangle className="size-4 shrink-0 text-[var(--status-warning)] mt-0.5" />
                <p className="text-[13px] text-foreground leading-relaxed">
                  {connectError.message}
                </p>
              </div>
              {connectError.showOpenWebAction && (
                <Button
                  size="xs"
                  variant="outline"
                  onClick={() =>
                    void openExternalUrl("https://notebook.google.com")
                  }
                >
                  <ExternalLink className="size-3" />
                  Open notebook.google.com
                </Button>
              )}
            </div>
          )}
        </div>

        {/* Plan source limit connected segmented control */}
        <div className="py-3.5 flex flex-wrap items-center justify-between gap-3">
          <div>
            <h3 className="text-[13.5px] font-medium text-foreground">
              Notebook source limit
            </h3>
            <p className="text-xs text-muted-foreground mt-0.5">
              Sizes exported study bundles to match your Google plan cap.
            </p>
          </div>

          <div
            role="group"
            aria-label="Notebook source limit"
            className="inline-flex flex-wrap items-center rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
          >
            {PLAN_TIER_OPTIONS.map((opt) => {
              const selected = authStatus.planTier === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  disabled={updatingTier}
                  aria-pressed={selected}
                  onClick={() => void handleTierChange(opt.id)}
                  className={cn(
                    "h-7.5 px-3 rounded-md text-[13px] whitespace-nowrap tabular-nums cursor-pointer disabled:pointer-events-none disabled:opacity-50 outline-none focus-visible:ring-2 focus-visible:ring-ring/40 transition-[background-color,color,box-shadow] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
                    selected
                      ? "bg-card text-foreground font-medium shadow-2xs"
                      : "text-muted-foreground hover:text-foreground",
                  )}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>
      </div>

      {/* Collapsed Advanced: Custom Google OAuth Credentials */}
      <div>
        <Collapsible open={advancedOpen} onOpenChange={setAdvancedOpen}>
          <CollapsibleTrigger asChild>
            <button
              type="button"
              data-testid="gemini-advanced-oauth-toggle"
              className="w-full flex items-center justify-between gap-2 text-left py-1 rounded-md text-[13.5px] font-medium text-foreground hover:text-primary transition-colors duration-[var(--duration-fast)] cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40"
            >
              <span className="inline-flex items-center gap-2 min-w-0">
                {advancedOpen ? (
                  <ChevronDown className="size-4 text-muted-foreground shrink-0" />
                ) : (
                  <ChevronRight className="size-4 text-muted-foreground shrink-0" />
                )}
                <KeyRound className="size-3.5 text-muted-foreground shrink-0" />
                <span className="truncate">
                  Advanced: Custom Google OAuth Credentials
                </span>
              </span>
              {authStatus.usingCustomOAuthClient && (
                <span className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--status-info)] shrink-0">
                  <span
                    aria-hidden="true"
                    className="size-1.5 rounded-full bg-[var(--status-info)] shrink-0"
                  />
                  <span>Custom active</span>
                </span>
              )}
            </button>
          </CollapsibleTrigger>

          <CollapsibleContent className="pt-3.5 space-y-4">
            <p className="text-[13px] text-muted-foreground leading-relaxed">
              Optional override for self-builders or dedicated Google Cloud
              projects. Your Client Secret is stored encrypted in your{" "}
              {credentialStoreName()} and is never shown again after saving.
            </p>

            {authStatus.usingCustomOAuthClient &&
              authStatus.customClientIdPreview && (
                <div className="rounded-lg bg-[var(--surface-sunken)] px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs">
                  <div className="min-w-0 space-y-0.5">
                    <p className="font-medium text-foreground">
                      Using custom OAuth client:{" "}
                      <span className="font-mono">
                        {authStatus.customClientIdPreview}
                      </span>
                    </p>
                    {authStatus.customQuotaProjectId && (
                      <p className="text-muted-foreground">
                        Quota Project ID:{" "}
                        <span className="font-mono">
                          {authStatus.customQuotaProjectId}
                        </span>
                      </p>
                    )}
                  </div>
                  <span className="inline-flex items-center gap-1.5 font-medium text-[var(--status-success)]">
                    <ShieldCheck className="size-3.5 shrink-0" />
                    <span>Saved in {credentialStoreName()}</span>
                  </span>
                </div>
              )}

            <form
              onSubmit={(e) => void handleSaveCustomOAuth(e)}
              className="space-y-3.5 max-w-xl"
            >
              <div className="space-y-1.5">
                <Label htmlFor="gemini-oauth-client-id">
                  Desktop OAuth Client ID
                </Label>
                <Input
                  id="gemini-oauth-client-id"
                  aria-invalid={Boolean(oauthError) || undefined}
                  value={clientId}
                  onChange={(e) => {
                    setClientId(e.target.value);
                    if (oauthError) setOauthError(null);
                  }}
                  placeholder="1234567890-abc.apps.googleusercontent.com"
                  autoComplete="off"
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="gemini-oauth-client-secret">
                  Client Secret
                </Label>
                <Input
                  id="gemini-oauth-client-secret"
                  type="password"
                  aria-invalid={Boolean(oauthError) || undefined}
                  value={clientSecret}
                  onChange={(e) => {
                    setClientSecret(e.target.value);
                    if (oauthError) setOauthError(null);
                  }}
                  placeholder={`Stored encrypted in your ${credentialStoreName()}`}
                  autoComplete="new-password"
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="gemini-oauth-quota-project">
                  Quota Project ID (optional)
                </Label>
                <Input
                  id="gemini-oauth-quota-project"
                  value={quotaProjectId}
                  onChange={(e) => setQuotaProjectId(e.target.value)}
                  placeholder="Leave blank unless required"
                  autoComplete="off"
                />
                <p className="text-xs text-muted-foreground">
                  Leave blank unless your custom client requires a billing quota
                  project header.
                </p>
              </div>

              {oauthError && (
                <div
                  role="alert"
                  data-testid="gemini-oauth-validation-error"
                  className="px-3.5 py-2.5 rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] text-[var(--status-error)] text-xs font-medium leading-relaxed"
                >
                  {oauthError}
                </div>
              )}

              <div className="flex flex-wrap items-center gap-2 pt-1">
                <Button
                  type="submit"
                  size="sm"
                  variant="default"
                  disabled={savingOAuth}
                >
                  {savingOAuth ? "Saving…" : "Save Credentials"}
                </Button>
                {authStatus.usingCustomOAuthClient && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={clearingOAuth}
                    onClick={() => void handleResetCustomOAuth()}
                  >
                    {clearingOAuth ? "Resetting…" : "Reset to Default"}
                  </Button>
                )}
              </div>
            </form>
          </CollapsibleContent>
        </Collapsible>
      </div>
    </section>
  );
}
