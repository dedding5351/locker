import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  Copy,
  Download,
  ExternalLink,
  RefreshCw,
} from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import { formatDate, formatRelativeTime } from "../../lib/aurora";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import {
  canAutoInstallRelease,
  isSnoozeActive,
  isVersionSkipped,
  normalizeVersionString,
  useUpdateStore,
} from "../../stores/update-store";
import { Button, Card, Switch } from "../ui";
import { UnsignedUpdateGuidance } from "./UnsignedUpdateGuidance";

type SaveStatus = "idle" | "saving" | "saved" | "error";

const DEFAULT_RELEASES_URL = "https://github.com/dedding5351/locker/releases";
const DEFAULT_CHANGELOG_URL =
  "https://github.com/dedding5351/locker/blob/main/CHANGELOG.md";
const DEFAULT_SECURITY_URL =
  "https://github.com/dedding5351/locker/blob/main/SECURITY.md";
const DEFAULT_NOTICES_URL =
  "https://github.com/dedding5351/locker/blob/main/THIRD_PARTY_NOTICES.md";

export function UpdatesSettingsSection() {
  const queryClient = useQueryClient();
  const appInfo = useUpdateStore((s) => s.appInfo);
  const status = useUpdateStore((s) => s.status);
  const release = useUpdateStore((s) => s.release);
  const lastCheckedAt = useUpdateStore((s) => s.lastCheckedAt);
  const error = useUpdateStore((s) => s.error);
  const isChecking = useUpdateStore((s) => s.isChecking);
  const lastCheckWasManual = useUpdateStore((s) => s.lastCheckWasManual);
  const loadAppInfo = useUpdateStore((s) => s.loadAppInfo);
  const checkForUpdates = useUpdateStore((s) => s.checkForUpdates);
  const openModal = useUpdateStore((s) => s.openModal);

  const { data: settings } = useQuery({
    queryKey: ["vault-settings"],
    queryFn: () => ipc.vaultGetSettings(),
  });

  const [autoCheckUpdates, setAutoCheckUpdates] = useState(true);
  const [saveStatus, setSaveStatus] = useState<SaveStatus>("idle");
  const [clearingSkip, setClearingSkip] = useState(false);
  const [copiedSha, setCopiedSha] = useState(false);
  const saveTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    void loadAppInfo();
  }, [loadAppInfo]);

  useEffect(() => {
    if (settings?.autoCheckUpdates != null) {
      setAutoCheckUpdates(settings.autoCheckUpdates);
    }
  }, [settings?.autoCheckUpdates]);

  useEffect(() => {
    setCopiedSha(false);
  }, [release?.version]);

  useEffect(
    () => () => {
      if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    },
    [],
  );

  const currentVersion = normalizeVersionString(appInfo?.version) ?? "0.1.0";
  const platformLabel = appInfo?.platformLabel ?? "Desktop";
  const effectiveLastCheckedAt =
    lastCheckedAt ?? settings?.lastUpdateCheckAt ?? null;
  const releasesUrl = appInfo?.releasesUrl ?? DEFAULT_RELEASES_URL;
  const changelogUrl = appInfo?.changelogUrl ?? DEFAULT_CHANGELOG_URL;
  const securityPolicyUrl = appInfo?.securityPolicyUrl ?? DEFAULT_SECURITY_URL;
  const noticesUrl = appInfo?.noticesUrl ?? DEFAULT_NOTICES_URL;

  const isCurrentReleaseSkipped =
    release != null &&
    isVersionSkipped(release.version, settings?.skippedUpdateVersion);
  const snoozed = isSnoozeActive(settings?.updateSnoozedUntil);

  async function handleManualCheck() {
    const result = await checkForUpdates({ manual: true });
    if (
      result &&
      (result.status === "update_available" || result.status === "up_to_date")
    ) {
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
    }
  }

  async function handleToggleAutoCheck(next: boolean) {
    if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    setAutoCheckUpdates(next);
    setSaveStatus("saving");
    try {
      await ipc.vaultUpdateSettings({ autoCheckUpdates: next });
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
      setSaveStatus("saved");
      saveTimerRef.current = setTimeout(() => setSaveStatus("idle"), 2000);
    } catch (err) {
      setAutoCheckUpdates(!next);
      setSaveStatus("error");
      toast.error(normalizeIpcError(err).message);
    }
  }

  async function handleClearSkip() {
    setClearingSkip(true);
    try {
      await ipc.vaultUpdateSettings({
        skippedUpdateVersion: null,
        updateSnoozedUntil: null,
      });
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
      toast.success("Update reminders re-enabled for this release.");
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setClearingSkip(false);
    }
  }

  async function handleCopySha256(hash: string) {
    try {
      await navigator.clipboard?.writeText(hash);
      setCopiedSha(true);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopiedSha(false), 2000);
    } catch {
      toast.error("Couldn't copy SHA-256 checksum to clipboard.");
    }
  }

  const nextVersionLabel = release
    ? (normalizeVersionString(release.version) ?? release.version)
    : null;
  const canAutoInstall = canAutoInstallRelease(release);
  const hasUpdateAvailable =
    status === "update_available" &&
    release != null &&
    nextVersionLabel != null;

  return (
    <div className="space-y-5">
      {/* 1. Release Header & Update Preferences */}
      <Card data-testid="settings-updates-card" className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-1">
              <h2 className="text-ui-heading font-semibold text-foreground">
                Locker
              </h2>
              <span
                data-testid="settings-app-version-badge"
                className="text-ui-body text-secondary-foreground tabular-nums"
              >
                v{currentVersion} · {platformLabel}
              </span>
            </div>
            <p
              data-testid="settings-last-checked"
              className="text-ui-compact text-muted-foreground tabular-nums"
            >
              {effectiveLastCheckedAt
                ? `Last checked ${formatRelativeTime(effectiveLastCheckedAt)}`
                : "Not checked yet"}
              {" · "}
              {autoCheckUpdates ? "Daily check enabled" : "Manual checks only"}
            </p>
          </div>

          <div className="flex items-center gap-2.5 shrink-0">
            <span
              role="status"
              aria-live="polite"
              className={cn(
                "inline-flex items-center gap-1.5 text-ui-compact text-muted-foreground h-6 transition-opacity duration-[var(--duration-normal)] ease-[var(--ease-out-quart)]",
                saveStatus === "idle" ? "opacity-0" : "opacity-100",
              )}
            >
              {saveStatus === "saving" && (
                <>
                  <RefreshCw className="size-3 animate-spin motion-reduce:animate-none" />
                  Saving
                </>
              )}
              {saveStatus === "saved" && (
                <>
                  <Check className="size-3 text-[var(--status-success)]" />
                  Saved
                </>
              )}
              {saveStatus === "error" && "Not saved"}
            </span>
            <Button
              size="sm"
              variant={hasUpdateAvailable ? "ghost" : "default"}
              disabled={isChecking}
              onClick={() => void handleManualCheck()}
            >
              <RefreshCw
                className={cn(
                  "size-3.5",
                  isChecking && "animate-spin motion-reduce:animate-none",
                )}
                aria-hidden="true"
              />
              {isChecking ? "Checking…" : "Check for updates"}
            </Button>
          </div>
        </div>

        {/* Status Row: Update Available */}
        {hasUpdateAvailable && release && nextVersionLabel && (
          <div
            data-testid="settings-update-available-banner"
            className="border-t border-border pt-4 flex flex-wrap items-start justify-between gap-3"
          >
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <span
                  aria-hidden="true"
                  className="size-2 rounded-full bg-primary shrink-0"
                />
                <p className="text-ui-body font-semibold text-foreground tabular-nums">
                  Locker v{nextVersionLabel} is available
                </p>
                {release.isPrerelease && (
                  <span
                    data-testid="settings-update-prerelease-badge"
                    className="text-ui-compact font-medium text-[var(--status-warning)]"
                  >
                    Pre-release
                  </span>
                )}
                {isCurrentReleaseSkipped && (
                  <span className="text-ui-compact font-medium text-muted-foreground">
                    · Skipped
                  </span>
                )}
              </div>
              <p className="text-ui-compact text-secondary-foreground leading-relaxed max-w-[65ch]">
                {isCurrentReleaseSkipped
                  ? "Reminders are muted for this release. You can still view release notes or clear the skip."
                  : snoozed && settings?.updateSnoozedUntil
                    ? `Update reminders are paused until ${formatDate(settings.updateSnoozedUntil)}.`
                    : canAutoInstall
                      ? release.publishedAt
                        ? `Released ${formatDate(release.publishedAt)}. Ready to verify and install inside Locker.`
                        : "Ready to verify and install inside Locker."
                      : release.publishedAt
                        ? `Released ${formatDate(release.publishedAt)}. Installer available for ${platformLabel}.`
                        : `Installer available for ${platformLabel}.`}
              </p>

              <div className="flex flex-wrap items-center gap-x-3.5 gap-y-1 pt-0.5 text-ui-compact">
                <button
                  type="button"
                  onClick={() => void openExternalUrl(release.releaseUrl)}
                  className="inline-flex items-center gap-1 font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
                >
                  Release notes
                  <ExternalLink className="size-3" aria-hidden="true" />
                </button>
                {release.recommendedAsset?.sha256 && (
                  <button
                    type="button"
                    onClick={() =>
                      void handleCopySha256(release.recommendedAsset!.sha256!)
                    }
                    aria-label="Copy SHA-256 checksum"
                    className="inline-flex items-center gap-1 font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
                  >
                    {copiedSha ? (
                      <>
                        <Check
                          className="size-3 text-[var(--status-success)]"
                          aria-hidden="true"
                        />
                        Copied SHA-256
                      </>
                    ) : (
                      <>
                        <Copy className="size-3" aria-hidden="true" />
                        Copy SHA-256
                      </>
                    )}
                  </button>
                )}
                {isCurrentReleaseSkipped && (
                  <button
                    type="button"
                    disabled={clearingSkip}
                    onClick={() => void handleClearSkip()}
                    className="inline-flex items-center gap-1 font-medium text-primary hover:underline disabled:opacity-50 cursor-pointer"
                  >
                    Clear skip
                  </button>
                )}
              </div>
            </div>

            <Button
              size="sm"
              variant="default"
              className="shrink-0"
              onClick={openModal}
            >
              <Download className="size-3.5" aria-hidden="true" />
              {canAutoInstall
                ? "View update & install"
                : "View update & download"}
            </Button>
          </div>
        )}

        {/* Status Row: Up to Date */}
        {status === "up_to_date" && (
          <div
            data-testid="settings-update-up-to-date"
            className="border-t border-border pt-3.5 flex items-center gap-2 text-ui-body text-secondary-foreground"
          >
            <CheckCircle2
              className="size-4 shrink-0 text-[var(--status-success)]"
              aria-hidden="true"
            />
            <p className="tabular-nums">
              Locker v{currentVersion} is the latest release.
            </p>
          </div>
        )}

        {/* Status Row: Manual Check Error */}
        {status === "error" && lastCheckWasManual && (
          <div
            data-testid="settings-update-error"
            role="alert"
            className="border-t border-border pt-3.5 flex flex-wrap items-start justify-between gap-3"
          >
            <div className="flex items-start gap-2.5 min-w-0 flex-1">
              <AlertCircle
                className="size-4 shrink-0 text-[var(--status-error)] mt-0.5"
                aria-hidden="true"
              />
              <div className="min-w-0 space-y-0.5">
                <p className="text-ui-body font-medium text-foreground">
                  Couldn&apos;t check for updates
                </p>
                <p className="text-ui-compact text-secondary-foreground leading-relaxed max-w-[65ch]">
                  {error ||
                    "Unable to reach GitHub Releases right now. Check your connection and try again."}
                </p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-3 shrink-0">
              <Button
                size="xs"
                variant="outline"
                disabled={isChecking}
                onClick={() => void handleManualCheck()}
              >
                Retry
              </Button>
              <button
                type="button"
                onClick={() => void openExternalUrl(releasesUrl)}
                className="inline-flex items-center gap-1 text-ui-compact font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
              >
                Open GitHub Releases
                <ExternalLink className="size-3" aria-hidden="true" />
              </button>
            </div>
          </div>
        )}

        {/* Automatic update check preference */}
        <div className="border-t border-border pt-4">
          <div className="flex items-start justify-between gap-4">
            <label
              htmlFor="settings-auto-check-updates"
              className="cursor-pointer space-y-0.5"
            >
              <span className="block text-ui-body font-medium text-foreground">
                Check for updates automatically
              </span>
              <span className="block text-ui-compact text-muted-foreground leading-relaxed max-w-[65ch]">
                Checks GitHub Releases (including pre-releases) at most once
                every 24 hours with zero telemetry, device IDs, or vault data.
                Updates never download or install without your confirmation.
              </span>
            </label>
            <Switch
              id="settings-auto-check-updates"
              checked={autoCheckUpdates}
              onCheckedChange={(next) => void handleToggleAutoCheck(next)}
            />
          </div>
        </div>
      </Card>

      {/* 2. About & OS Delivery Sheet */}
      <Card data-testid="settings-about-card" className="p-5 space-y-4">
        <div className="space-y-2">
          <div>
            <h2 className="text-ui-heading font-semibold text-foreground">
              About Locker
            </h2>
            <p className="mt-0.5 text-ui-body text-secondary-foreground max-w-[65ch]">
              Local-first academic archive for Canvas, Gradescope, and course
              readings.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-ui-compact">
            {(
              [
                { label: "Changelog", url: changelogUrl },
                { label: "GitHub Releases", url: releasesUrl },
                { label: "Security policy", url: securityPolicyUrl },
                { label: "Third-party notices", url: noticesUrl },
              ] as const
            ).map((link, idx) => (
              <span
                key={link.label}
                className="inline-flex items-center gap-x-3"
              >
                {idx > 0 && (
                  <span aria-hidden="true" className="text-border-strong">
                    ·
                  </span>
                )}
                <button
                  type="button"
                  onClick={() => void openExternalUrl(link.url)}
                  className="inline-flex items-center gap-1 font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
                >
                  <span>{link.label}</span>
                  <ExternalLink className="size-3" aria-hidden="true" />
                </button>
              </span>
            ))}
          </div>
        </div>

        <div className="border-t border-border pt-4">
          <UnsignedUpdateGuidance
            os={appInfo?.os}
            inAppUpdaterAvailable={canAutoInstall}
            compact
          />
        </div>
      </Card>
    </div>
  );
}
