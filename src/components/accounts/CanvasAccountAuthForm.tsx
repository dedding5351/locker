import {
  useEffect,
  useId,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { Globe, KeyRound, Lock, ShieldCheck } from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import { credentialStoreName } from "../../lib/platform";
import type { AuthStatus } from "../../lib/types";
import { validateCanvasHostInput } from "../../lib/validation";
import { cn } from "@/lib/utils";
import { Button, Input, Label, Tabs, TabsList, TabsTrigger } from "../ui";

export interface CanvasAccountAuthFormProps {
  defaultBaseUrl?: string;
  lockBaseUrl?: boolean;
  defaultMethod?: "sso" | "pat";
  accountId?: string | null;
  ssoButtonLabel?: string;
  patButtonLabel?: string;
  /** Optional header rendered beside the segmented SSO/PAT switcher (used in OnboardingWizard). */
  headerSlot?: ReactNode;
  /** Optional footer slot rendered beneath the form inputs. */
  footerSlot?: ReactNode;
  /** Optional external error message to display alongside form errors. */
  externalError?: string | null;
  /** Optional callback fired whenever the user toggles between SSO and PAT tabs. */
  onMethodChange?: (method: "sso" | "pat") => void;
  onConnected: (status: AuthStatus) => void;
  className?: string;
}

export function CanvasAccountAuthForm({
  defaultBaseUrl = "",
  lockBaseUrl = false,
  defaultMethod = "sso",
  accountId = null,
  ssoButtonLabel = "Open School Login",
  patButtonLabel = "Connect with Access Token",
  headerSlot,
  footerSlot,
  externalError = null,
  onMethodChange,
  onConnected,
  className,
}: CanvasAccountAuthFormProps) {
  const idPrefix = useId();
  const [authTab, setAuthTab] = useState<"sso" | "pat">(defaultMethod);
  const [canvasUrl, setCanvasUrl] = useState(defaultBaseUrl);
  const [patToken, setPatToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setAuthTab(defaultMethod);
  }, [defaultMethod]);

  useEffect(() => {
    setCanvasUrl(defaultBaseUrl);
  }, [defaultBaseUrl]);

  const effectiveError = error ?? externalError;

  async function handleSsoLogin() {
    if (!canvasUrl.trim()) return;
    if (!lockBaseUrl) {
      const validationError = validateCanvasHostInput(canvasUrl);
      if (validationError) {
        setError(validationError);
        return;
      }
    }
    setError(null);
    setBusy(true);
    try {
      const status = await ipc.authStartSsoLogin(
        canvasUrl.trim(),
        accountId ?? undefined,
      );
      onConnected(status);
    } catch (err) {
      setError(normalizeIpcError(err).message);
    } finally {
      setBusy(false);
    }
  }

  async function handlePatConnect() {
    if (!canvasUrl.trim() || !patToken.trim()) return;
    if (!lockBaseUrl) {
      const validationError = validateCanvasHostInput(canvasUrl);
      if (validationError) {
        setError(validationError);
        return;
      }
    }
    setError(null);
    setBusy(true);
    try {
      const status = await ipc.authConnectPat(
        canvasUrl.trim(),
        patToken.trim(),
        accountId ?? undefined,
      );
      onConnected(status);
    } catch (err) {
      setError(normalizeIpcError(err).message);
    } finally {
      setBusy(false);
    }
  }

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    if (authTab === "sso") {
      void handleSsoLogin();
    } else {
      void handlePatConnect();
    }
  }

  const urlInputId = `${idPrefix}-canvas-domain`;
  const patInputId = `${idPrefix}-canvas-pat`;

  const methodTabs = (
    <Tabs
      value={authTab}
      onValueChange={(v) => {
        const next = v as "sso" | "pat";
        setAuthTab(next);
        setError(null);
        onMethodChange?.(next);
      }}
    >
      <TabsList variant="segmented" aria-label="Canvas connection method">
        <TabsTrigger value="sso">
          <Globe className="size-3.5" />
          Sign in with School (SSO)
        </TabsTrigger>
        <TabsTrigger value="pat">
          <KeyRound className="size-3.5" />
          Access Token (PAT)
        </TabsTrigger>
      </TabsList>
    </Tabs>
  );

  return (
    <div className={cn("space-y-4", className)}>
      {headerSlot ? (
        <div className="flex flex-wrap items-start justify-between gap-4">
          {headerSlot}
          {methodTabs}
        </div>
      ) : (
        <div>{methodTabs}</div>
      )}

      {/* Read-only & Keychain Reassurance */}
      <div className="flex items-center gap-2.5 px-3.5 py-2.5 rounded-lg border border-[var(--status-success-border)] bg-[var(--status-success-bg)] text-[var(--status-success)] text-[13.5px] font-medium">
        <ShieldCheck className="size-4 shrink-0" />
        <span>
          Read-only access · Credentials stay encrypted in your{" "}
          {credentialStoreName()} · Never leaves your device.
        </span>
      </div>

      <form onSubmit={handleSubmit} className="space-y-4 max-w-lg">
        <div className="space-y-1.5">
          <Label htmlFor={urlInputId}>School Canvas URL</Label>
          <div className="relative">
            <Lock className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              id={urlInputId}
              aria-invalid={Boolean(effectiveError) || undefined}
              value={canvasUrl}
              onChange={(e) => {
                setCanvasUrl(e.target.value);
                if (error) setError(null);
              }}
              placeholder="canvas.university.edu"
              disabled={lockBaseUrl || busy}
              className="pl-8 h-9 text-[13.5px]"
            />
          </div>
          {lockBaseUrl && (
            <p className="text-xs text-muted-foreground">
              Reconnecting existing institution credentials in place.
            </p>
          )}
        </div>

        {authTab === "sso" ? (
          <div className="space-y-2 pt-0.5">
            <Button
              type="submit"
              variant="default"
              size="lg"
              disabled={busy || !canvasUrl.trim()}
            >
              <Globe className="size-4" />
              {busy ? "Waiting for School Login…" : ssoButtonLabel}
            </Button>
            <p className="text-xs text-muted-foreground">
              Supports Duo MFA, Okta, Shibboleth, Microsoft Entra ID, and Google
              Workspace.
            </p>
          </div>
        ) : (
          <div className="space-y-3">
            <div className="space-y-1.5">
              <Label htmlFor={patInputId}>Personal Access Token</Label>
              <Input
                id={patInputId}
                type="password"
                value={patToken}
                onChange={(e) => setPatToken(e.target.value)}
                placeholder="Paste your Canvas access token"
                disabled={busy}
                className="h-9 text-[13.5px]"
              />
              <p className="text-xs text-muted-foreground">
                Create one in Canvas → Account → Settings → Approved
                Integrations → + New Access Token.
              </p>
            </div>
            <Button
              type="submit"
              variant="default"
              size="lg"
              disabled={busy || !canvasUrl.trim() || !patToken.trim()}
            >
              <KeyRound className="size-4" />
              {busy ? "Verifying Token…" : patButtonLabel}
            </Button>
          </div>
        )}

        {effectiveError && (
          <div
            role="alert"
            className="px-3.5 py-2.5 rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)] text-[var(--status-error)] text-[13.5px] font-medium"
          >
            {effectiveError}
          </div>
        )}
      </form>

      {footerSlot}
    </div>
  );
}
