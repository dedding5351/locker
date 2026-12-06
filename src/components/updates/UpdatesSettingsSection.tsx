import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  Download,
  ExternalLink,
  RefreshCw,
  RotateCcw,
  Sparkles,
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
import { Badge, Button, Card, Switch } from "../ui";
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
  const saveTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    void loadAppInfo();
  }, [loadAppInfo]);

  useEffect(() => {
    if (settings?.autoCheckUpdates != null) {
      setAutoCheckUpdates(settings.autoCheckUpdates);
    }
  }, [settings?.autoCheckUpdates]);

  useEffect(
    () => () => {
      if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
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

  const nextVersionLabel = release
    ? (normalizeVersionString(release.version) ?? release.version)
    : null;
  const canAutoInstall = canAutoInstallRelease(release);

  return (
    <div className="space-y-6">
      {/* 1. Software Updates Card */}
      <Card data-testid="settings-updates-card" className="p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                Software Updates
              </h2>
              <Badge
                variant="secondary"
                data-testid="settings-app-version-badge"
                className="font-mono tabular-nums"
              >
                Locker v{currentVersion} · {platformLabel}
              </Badge>
            </div>
            <p
              data-testid="settings-last-checked"
              className="text-xs text-muted-foreground tabular-nums"
            >
              {effectiveLastCheckedAt
                ? `Last checked ${formatRelativeTime(effectiveLastCheckedAt)}`
                : "Not checked yet"}
            </p>
          </div>

          <div className="flex items-center gap-2.5 shrink-0">
            <span
              role="status"
              aria-live="polite"
              className={cn(
                "inline-flex items-center gap-1.5 text-xs text-muted-foreground h-6 transition-opacity duration-[var(--duration-normal)] ease-[var(--ease-out-quart)]",
                saveStatus === "idle" ? "opacity-0" : "opacity-100",
              )}
            >
              {saveStatus === "saving" && (
                <>
                  <RefreshCw className="size-3 animate-spin" />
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
              variant="outline"
              disabled={isChecking}
              onClick={() => void handleManualCheck()}
            >
              <RefreshCw
                className={cn("size-3.5", isChecking && "animate-spin")}
                aria-hidden="true"
              />
              {isChecking ? "Checking…" : "Check for updates"}
            </Button>
          </div>
        </div>

        {/* Status Card: Update Available */}
        {status === "update_available" && release && nextVersionLabel && (
          <div
            data-testid="settings-update-available-banner"
            className="rounded-lg border border-[var(--status-info-border)] bg-[var(--status-info-bg)]/65 p-3.5 flex flex-wrap items-center justify-between gap-3"
          >
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex flex-wrap items-center gap-2">
                <Sparkles
                  className="size-4 shrink-0 text-[var(--status-info)]"
                  aria-hidden="true"
                />
                <p className="text-[13.5px] font-semibold text-foreground">
                  Locker v{nextVersionLabel} is available
                </p>
                {release.isPrerelease && (
                  <Badge
                    variant="warning"
                    data-testid="settings-update-prerelease-badge"
                    className="text-[11px]"
                  >
                    Pre-release
                  </Badge>
                )}
                {isCurrentReleaseSkipped && (
                  <Badge variant="outline" className="text-[11px]">
                    Skipped
                  </Badge>
                )}
              </div>
              <p className="text-xs text-secondary-foreground leading-relaxed">
                {isCurrentReleaseSkipped
                  ? "You chose to skip reminders for this release. You can still inspect the release notes or clear the skip."
                  : snoozed && settings?.updateSnoozedUntil
                    ? `Update reminders are snoozed until ${formatDate(settings.updateSnoozedUntil)}.`
                    : canAutoInstall
                      ? release.publishedAt
                        ? `Released ${formatDate(release.publishedAt)}. Review what's new and install directly inside Locker.`
                        : "Review what's new and install directly inside Locker."
                      : release.publishedAt
                        ? `Released ${formatDate(release.publishedAt)}. Review what's new and download the installer for ${platformLabel}.`
                        : `Review what's new and download the installer for ${platformLabel}.`}
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-2 shrink-0">
              {isCurrentReleaseSkipped && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={clearingSkip}
                  onClick={() => void handleClearSkip()}
                >
                  <RotateCcw className="size-3.5" aria-hidden="true" />
                  Clear skip
                </Button>
              )}
              <Button size="sm" variant="default" onClick={openModal}>
                <Download className="size-3.5" aria-hidden="true" />
                {canAutoInstall
                  ? "View Update & Install"
                  : "View Update & Download"}
              </Button>
            </div>
          </div>
        )}

        {/* Status Card: Up to Date */}
        {status === "up_to_date" && (
          <div
            data-testid="settings-update-up-to-date"
            className="rounded-lg border border-[var(--status-success-border)] bg-[var(--status-success-bg)]/55 px-3.5 py-2.5 flex items-center gap-2.5"
          >
            <CheckCircle2
              className="size-4 shrink-0 text-[var(--status-success)]"
              aria-hidden="true"
            />
            <p className="text-[13.5px] text-foreground">
              You&apos;re up to date — Locker v{currentVersion} is the latest
              release.
            </p>
          </div>
        )}

        {/* Status Card: Manual Check Error */}
        {status === "error" && lastCheckWasManual && (
          <div
            data-testid="settings-update-error"
            className="rounded-lg border border-[var(--status-error-border)] bg-[var(--status-error-bg)]/60 p-3.5 flex flex-wrap items-start justify-between gap-3"
          >
            <div className="flex items-start gap-2.5 min-w-0 flex-1">
              <AlertCircle
                className="size-4 shrink-0 text-[var(--status-error)] mt-0.5"
                aria-hidden="true"
              />
              <div className="min-w-0 space-y-0.5">
                <p className="text-[13.5px] font-medium text-foreground">
                  Couldn&apos;t check for updates
                </p>
                <p className="text-xs text-secondary-foreground leading-relaxed">
                  {error ||
                    "Unable to reach GitHub Releases right now. Check your connection and try again."}
                </p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-2 shrink-0">
              <Button
                size="xs"
                variant="outline"
                disabled={isChecking}
                onClick={() => void handleManualCheck()}
              >
                <RefreshCw className="size-3" aria-hidden="true" />
                Retry
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => void openExternalUrl(releasesUrl)}
              >
                <ExternalLink className="size-3" aria-hidden="true" />
                Open GitHub Releases
              </Button>
            </div>
          </div>
        )}

        {/* Automatic update check preference */}
        <div className="border-t border-border pt-3.5">
          <div className="flex items-start justify-between gap-4">
            <label
              htmlFor="settings-auto-check-updates"
              className="cursor-pointer space-y-0.5"
            >
              <span className="block text-[13.5px] font-medium text-foreground">
                Check for updates automatically
              </span>
              <span className="block text-xs text-muted-foreground leading-relaxed">
                Checks GitHub Releases (including pre-releases) at most once
                every 24 hours. Sends no telemetry, device IDs, or vault data.
                Updates never download or install automatically.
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

      {/* 2. About & Updating Guide Card */}
      <Card data-testid="settings-about-card" className="p-5 space-y-4">
        <div>
          <h2 className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
            About &amp; Updating Guide
          </h2>
          <p className="text-[13.5px] text-muted-foreground mt-0.5">
            Local-first academic archive for Canvas, Gradescope, and course
            readings.
          </p>
        </div>

        <dl className="grid grid-cols-1 @lg:grid-cols-3 gap-2.5 text-xs">
          <div className="rounded-lg border border-border/80 bg-[var(--surface-sunken)]/55 px-3 py-2">
            <dt className="text-muted-foreground">Version</dt>
            <dd className="mt-0.5 font-mono font-medium text-foreground tabular-nums">
              v{currentVersion}
            </dd>
          </div>
          <div className="rounded-lg border border-border/80 bg-[var(--surface-sunken)]/55 px-3 py-2">
            <dt className="text-muted-foreground">Platform</dt>
            <dd className="mt-0.5 font-medium text-foreground">
              {platformLabel}
            </dd>
          </div>
          <div className="rounded-lg border border-border/80 bg-[var(--surface-sunken)]/55 px-3 py-2">
            <dt className="text-muted-foreground">Architecture</dt>
            <dd className="mt-0.5 font-mono font-medium text-foreground">
              {appInfo?.arch ?? "unknown"}
            </dd>
          </div>
        </dl>

        <div className="flex flex-wrap items-center gap-2">
          {(
            [
              { label: "Changelog", url: changelogUrl },
              { label: "GitHub Releases", url: releasesUrl },
              { label: "Security Policy", url: securityPolicyUrl },
              { label: "Third-Party Notices", url: noticesUrl },
            ] as const
          ).map((link) => (
            <Button
              key={link.label}
              size="xs"
              variant="outline"
              onClick={() => void openExternalUrl(link.url)}
            >
              <span>{link.label}</span>
              <ExternalLink className="size-3" aria-hidden="true" />
            </Button>
          ))}
        </div>

        <div className="border-t border-border pt-4 space-y-2.5">
          <div>
            <h3 className="text-xs font-semibold text-muted-foreground">
              How updates work
            </h3>
            <p className="mt-0.5 text-xs text-secondary-foreground leading-relaxed">
              When a new release is available, Locker can download, verify, and
              install the update directly when you click Install, or link you to
              the official GitHub Release installer and SHA-256 checksums. You
              always stay in full control of when updates install.
            </p>
          </div>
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
