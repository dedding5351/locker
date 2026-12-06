import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { ipc, isTauriRuntime, openExternalUrl } from "../../lib/ipc";
import type { VaultSettings } from "../../lib/types";
import {
  canAutoInstallRelease,
  computeSnoozeUntil,
  isSnoozeActive,
  isVersionNewer,
  isVersionSkipped,
  normalizeVersionString,
  useUpdateStore,
} from "../../stores/update-store";

const DEFAULT_STARTUP_CHECK_DELAY_MS = 2500;

export interface UpdateControllerProps {
  settings?: VaultSettings;
  /** True while the launch animatic is visible; suppresses all update prompts. */
  isLaunchAnimaticActive: boolean;
  /** Delay before triggering the automatic background check after entering AppShell. */
  startupDelayMs?: number;
  /** Test-only hook to exercise the Tauri release startup check flow inside Vitest. */
  allowAutoCheckInTest?: boolean;
}

export function UpdateController({
  settings,
  isLaunchAnimaticActive,
  startupDelayMs = DEFAULT_STARTUP_CHECK_DELAY_MS,
  allowAutoCheckInTest = false,
}: UpdateControllerProps) {
  const queryClient = useQueryClient();
  const appInfo = useUpdateStore((s) => s.appInfo);
  const loadAppInfo = useUpdateStore((s) => s.loadAppInfo);
  const checkForUpdates = useUpdateStore((s) => s.checkForUpdates);
  const openModal = useUpdateStore((s) => s.openModal);
  const markStartupCheckRun = useUpdateStore((s) => s.markStartupCheckRun);

  const settingsRef = useRef<VaultSettings | undefined>(settings);
  settingsRef.current = settings;

  const handledLastSeenRef = useRef<string | null>(null);
  const active =
    Boolean(settings?.onboardingCompleted) && !isLaunchAnimaticActive;

  // 1. Load build metadata once active in AppShell
  useEffect(() => {
    if (!active) return;
    void loadAppInfo();
  }, [active, loadAppInfo]);

  // 2. Post-update confirmation: compare persisted lastSeenAppVersion vs running app version
  useEffect(() => {
    if (!active || !settings || !appInfo?.version) return;
    const currentVersion = normalizeVersionString(appInfo.version);
    if (!currentVersion) return;

    const handleKey = `${currentVersion}::${settings.lastSeenAppVersion ?? "null"}`;
    if (handledLastSeenRef.current === handleKey) return;

    const prevVersion = settings.lastSeenAppVersion ?? null;
    if (prevVersion == null) {
      handledLastSeenRef.current = handleKey;
      void ipc
        .vaultUpdateSettings({ lastSeenAppVersion: currentVersion })
        .then(() =>
          queryClient.invalidateQueries({ queryKey: ["vault-settings"] }),
        )
        .catch(() => {
          // Non-fatal; will retry next launch
        });
      return;
    }

    const normalizedPrev = normalizeVersionString(prevVersion);
    if (normalizedPrev === currentVersion) {
      handledLastSeenRef.current = handleKey;
      return;
    }

    handledLastSeenRef.current = handleKey;
    const upgraded = isVersionNewer(prevVersion, currentVersion);

    void ipc
      .vaultUpdateSettings({ lastSeenAppVersion: currentVersion })
      .then(() =>
        queryClient.invalidateQueries({ queryKey: ["vault-settings"] }),
      )
      .catch(() => {
        // Non-fatal
      });

    if (upgraded) {
      toast.success(`Updated to Locker v${currentVersion}`, {
        description: "Your local vault and archived courses are ready.",
        duration: 8000,
        action: {
          label: "What's New",
          onClick: () => void openExternalUrl(appInfo.changelogUrl),
        },
      });
    }
  }, [active, settings, appInfo, queryClient]);

  // 3. Delayed automatic startup update check (Tauri release builds only)
  useEffect(() => {
    if (!active || !appInfo) return;
    if (useUpdateStore.getState().hasRunStartupCheck) return;

    // Never auto-check in browser/demo mode, debug builds, or unit tests (unless opted in)
    const isTestEnv = import.meta.env.MODE === "test";
    if (
      !isTauriRuntime() ||
      appInfo.isDebug ||
      (isTestEnv && !allowAutoCheckInTest)
    ) {
      return;
    }

    if (settingsRef.current?.autoCheckUpdates === false) {
      return;
    }

    let cancelled = false;
    const timer = setTimeout(() => {
      if (cancelled) return;
      const latestSettings = settingsRef.current;
      if (latestSettings?.autoCheckUpdates === false) {
        return;
      }
      if (useUpdateStore.getState().hasRunStartupCheck) {
        return;
      }
      markStartupCheckRun();

      void checkForUpdates({ manual: false }).then((result) => {
        if (cancelled || !result) return;

        if (
          result.status === "update_available" ||
          result.status === "up_to_date"
        ) {
          void queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
        }

        if (result.status !== "update_available" || !result.release) {
          // Silent on error, throttled, disabled, and up_to_date
          return;
        }

        const release = result.release;
        const currentSettings = settingsRef.current;
        if (
          isVersionSkipped(
            release.version,
            currentSettings?.skippedUpdateVersion,
          )
        ) {
          return;
        }
        if (isSnoozeActive(currentSettings?.updateSnoozedUntil)) {
          return;
        }

        const versionLabel =
          normalizeVersionString(release.version) ?? release.version;
        const readyAction = canAutoInstallRelease(release)
          ? "ready to install"
          : "ready to download";
        toast(`Locker v${versionLabel} is available`, {
          description: release.isPrerelease
            ? `A new pre-release is ${readyAction}.`
            : `New features and fixes are ${readyAction}.`,
          duration: 12000,
          action: {
            label: "View Update",
            onClick: () => {
              openModal();
            },
          },
          cancel: {
            label: "Later",
            onClick: () => {
              const snoozeUntil = computeSnoozeUntil(7);
              void ipc
                .vaultUpdateSettings({ updateSnoozedUntil: snoozeUntil })
                .then(() =>
                  queryClient.invalidateQueries({
                    queryKey: ["vault-settings"],
                  }),
                )
                .catch(() => {
                  // Non-fatal
                });
            },
          },
        });
      });
    }, startupDelayMs);

    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [
    active,
    appInfo,
    startupDelayMs,
    allowAutoCheckInTest,
    checkForUpdates,
    markStartupCheckRun,
    openModal,
    queryClient,
  ]);

  return null;
}
