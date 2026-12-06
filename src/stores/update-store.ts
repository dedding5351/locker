import { create } from "zustand";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { ipc, normalizeIpcError, subscribeTauriEvent } from "../lib/ipc";
import {
  TAURI_EVENTS,
  type AppBuildInfo,
  type ReleaseInfo,
  type UpdateCheckResult,
  type UpdateCheckSource,
  type UpdateCheckStatus,
  type UpdateInstallPhase,
  type UpdateInstallProgress,
} from "../lib/types";

const MS_PER_DAY = 24 * 60 * 60 * 1000;

export interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  prerelease: string[];
}

export function normalizeVersionString(
  raw: string | null | undefined,
): string | null {
  if (!raw) return null;
  const trimmed = raw.trim().replace(/^[vV]/, "");
  return trimmed.length > 0 ? trimmed : null;
}

export function parseSemver(
  raw: string | null | undefined,
): ParsedSemver | null {
  const normalized = normalizeVersionString(raw);
  if (!normalized) return null;

  // Drop optional +build metadata before parsing core + optional -prerelease
  const withoutBuild = normalized.split("+")[0] ?? "";
  const dashIdx = withoutBuild.indexOf("-");
  const corePart =
    dashIdx === -1 ? withoutBuild : withoutBuild.slice(0, dashIdx);
  const prePart = dashIdx === -1 ? "" : withoutBuild.slice(dashIdx + 1);

  const segments = corePart.split(".");
  if (segments.length !== 3) return null;
  if (!segments.every((seg) => /^\d+$/.test(seg))) return null;

  const major = Number(segments[0]);
  const minor = Number(segments[1]);
  const patch = Number(segments[2]);
  if (
    !Number.isSafeInteger(major) ||
    !Number.isSafeInteger(minor) ||
    !Number.isSafeInteger(patch)
  ) {
    return null;
  }

  const prerelease = prePart
    ? prePart.split(".").filter((part) => part.length > 0)
    : [];

  return { major, minor, patch, prerelease };
}

function comparePrerelease(a: string[], b: string[]): number {
  // Stable (no prerelease) is greater than any prerelease of the same core version
  if (a.length === 0 && b.length === 0) return 0;
  if (a.length === 0) return 1;
  if (b.length === 0) return -1;

  const len = Math.max(a.length, b.length);
  for (let i = 0; i < len; i += 1) {
    const partA = a[i];
    const partB = b[i];
    if (partA === undefined) return -1;
    if (partB === undefined) return 1;
    if (partA === partB) continue;

    const numA = /^\d+$/.test(partA);
    const numB = /^\d+$/.test(partB);
    if (numA && numB) {
      const diff = Number(partA) - Number(partB);
      if (diff !== 0) return diff > 0 ? 1 : -1;
    } else if (numA !== numB) {
      // SemVer 2.0.0: numeric identifiers always have lower precedence than non-numeric
      return numA ? -1 : 1;
    } else {
      return partA < partB ? -1 : 1;
    }
  }
  return 0;
}

/**
 * Returns `true` when `to` is strictly newer than `from` according to SemVer 2.0.0.
 * Safely returns `false` on malformed, empty, or identical version strings.
 */
export function isVersionNewer(
  from: string | null | undefined,
  to: string | null | undefined,
): boolean {
  const parsedFrom = parseSemver(from);
  const parsedTo = parseSemver(to);
  if (!parsedFrom || !parsedTo) return false;

  if (parsedTo.major !== parsedFrom.major) {
    return parsedTo.major > parsedFrom.major;
  }
  if (parsedTo.minor !== parsedFrom.minor) {
    return parsedTo.minor > parsedFrom.minor;
  }
  if (parsedTo.patch !== parsedFrom.patch) {
    return parsedTo.patch > parsedFrom.patch;
  }
  return comparePrerelease(parsedTo.prerelease, parsedFrom.prerelease) > 0;
}

/**
 * Compares two version strings ignoring leading `v`/`V` and surrounding whitespace.
 */
export function isVersionSkipped(
  releaseVersion: string | null | undefined,
  skippedVersion: string | null | undefined,
): boolean {
  const normalizedRelease = normalizeVersionString(releaseVersion);
  const normalizedSkipped = normalizeVersionString(skippedVersion);
  if (!normalizedRelease || !normalizedSkipped) return false;
  return normalizedRelease.toLowerCase() === normalizedSkipped.toLowerCase();
}

/**
 * Returns `true` when `iso` parses to a valid timestamp strictly in the future.
 */
export function isSnoozeActive(
  iso: string | null | undefined,
  nowMs: number = Date.now(),
): boolean {
  if (!iso) return false;
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) return false;
  return parsed > nowMs;
}

/**
 * Computes an ISO-8601 UTC timestamp `days` from `nowMs` (default 7 days).
 */
export function computeSnoozeUntil(
  days = 7,
  nowMs: number = Date.now(),
): string {
  const clampedDays = Number.isFinite(days) && days > 0 ? days : 7;
  return new Date(nowMs + clampedDays * MS_PER_DAY).toISOString();
}

/**
 * Returns `true` when there is a non-skipped update currently available in store state.
 */
export function isActionableUpdate(
  status: UpdateCheckStatus | "idle",
  release: ReleaseInfo | null,
  skippedVersion?: string | null,
): boolean {
  if (status !== "update_available" || !release) return false;
  return !isVersionSkipped(release.version, skippedVersion);
}

export type UpdateInstallState = "idle" | UpdateInstallPhase | "error";

export function isUpdateInstallActive(
  installState: UpdateInstallState,
): boolean {
  return (
    installState === "downloading" ||
    installState === "verifying" ||
    installState === "installing" ||
    installState === "restarting"
  );
}

export function canAutoInstallRelease(
  release: ReleaseInfo | null | undefined,
): boolean {
  return Boolean(
    release?.canAutoInstall &&
    typeof release.updaterManifestUrl === "string" &&
    release.updaterManifestUrl.trim().length > 0,
  );
}

export interface UpdateStoreState {
  appInfo: AppBuildInfo | null;
  status: UpdateCheckStatus | "idle";
  source: UpdateCheckSource;
  release: ReleaseInfo | null;
  lastCheckedAt: string | null;
  error: string | null;
  isChecking: boolean;
  lastCheckWasManual: boolean;
  modalOpen: boolean;
  bannerDismissedForSession: boolean;
  hasRunStartupCheck: boolean;
  installState: UpdateInstallState;
  installProgress: UpdateInstallProgress | null;
  installError: string | null;

  loadAppInfo: (options?: { force?: boolean }) => Promise<AppBuildInfo | null>;
  checkForUpdates: (options?: {
    manual?: boolean;
  }) => Promise<UpdateCheckResult | null>;
  installUpdate: () => Promise<boolean>;
  clearInstallError: () => void;
  openModal: () => void;
  closeModal: () => void;
  dismissBannerForSession: () => void;
  markStartupCheckRun: () => void;
  reset: () => void;
}

const INITIAL_UPDATE_STATE = {
  appInfo: null as AppBuildInfo | null,
  status: "idle" as UpdateCheckStatus | "idle",
  source: "none" as UpdateCheckSource,
  release: null as ReleaseInfo | null,
  lastCheckedAt: null as string | null,
  error: null as string | null,
  isChecking: false,
  lastCheckWasManual: false,
  modalOpen: false,
  bannerDismissedForSession: false,
  hasRunStartupCheck: false,
  installState: "idle" as UpdateInstallState,
  installProgress: null as UpdateInstallProgress | null,
  installError: null as string | null,
};

let inFlightAppInfoPromise: Promise<AppBuildInfo | null> | null = null;
let activeCheckSeq = 0;
let activeInstallSeq = 0;
let activeInstallUnlisten: UnlistenFn | null = null;

function cleanupActiveInstallListener(): void {
  const unlisten = activeInstallUnlisten;
  activeInstallUnlisten = null;
  if (unlisten) {
    try {
      unlisten();
    } catch {
      // Ignore unlisten errors during teardown
    }
  }
}

export const useUpdateStore = create<UpdateStoreState>((set, get) => ({
  ...INITIAL_UPDATE_STATE,

  loadAppInfo: async (options) => {
    const force = Boolean(options?.force);
    const cached = get().appInfo;
    if (cached && !force) {
      return cached;
    }
    if (inFlightAppInfoPromise && !force) {
      return inFlightAppInfoPromise;
    }

    const promise = ipc
      .appGetInfo()
      .then((info) => {
        set({ appInfo: info });
        return info;
      })
      .catch(() => null)
      .finally(() => {
        if (inFlightAppInfoPromise === promise) {
          inFlightAppInfoPromise = null;
        }
      });

    inFlightAppInfoPromise = promise;
    return promise;
  },

  checkForUpdates: async (options) => {
    const manual = Boolean(options?.manual);
    const seq = ++activeCheckSeq;

    set((state) => ({
      isChecking: true,
      ...(manual ? { error: null } : {}),
      lastCheckWasManual: manual ? true : state.lastCheckWasManual,
    }));

    try {
      const result = await ipc.appCheckForUpdates(manual);
      if (seq !== activeCheckSeq) {
        return result;
      }

      set((state) => {
        if (result.status === "update_available" && result.release) {
          const prevVersion = normalizeVersionString(state.release?.version);
          const nextVersion = normalizeVersionString(result.release.version);
          const isDifferentRelease =
            prevVersion !== null && prevVersion !== nextVersion;
          return {
            status: "update_available",
            source: result.source,
            release: result.release,
            lastCheckedAt: result.checkedAt ?? state.lastCheckedAt,
            error: null,
            isChecking: false,
            lastCheckWasManual: manual,
            bannerDismissedForSession: isDifferentRelease
              ? false
              : state.bannerDismissedForSession,
            ...(isDifferentRelease && !isUpdateInstallActive(state.installState)
              ? {
                  installState: "idle" as UpdateInstallState,
                  installProgress: null,
                  installError: null,
                }
              : {}),
          };
        }

        if (result.status === "up_to_date") {
          return {
            status: "up_to_date",
            source: result.source,
            release: null,
            lastCheckedAt: result.checkedAt ?? state.lastCheckedAt,
            error: null,
            isChecking: false,
            lastCheckWasManual: manual,
            ...(!isUpdateInstallActive(state.installState)
              ? {
                  installState: "idle" as UpdateInstallState,
                  installProgress: null,
                  installError: null,
                }
              : {}),
          };
        }

        if (result.status === "throttled") {
          const keepExistingUpdate =
            state.status === "update_available" && state.release != null;
          return {
            status: keepExistingUpdate ? state.status : "throttled",
            source: keepExistingUpdate ? state.source : result.source,
            lastCheckedAt: result.checkedAt ?? state.lastCheckedAt,
            error: null,
            isChecking: false,
            lastCheckWasManual: manual,
          };
        }

        if (result.status === "disabled") {
          return {
            status: "disabled",
            source: result.source,
            lastCheckedAt: result.checkedAt ?? state.lastCheckedAt,
            error: null,
            isChecking: false,
            lastCheckWasManual: manual,
          };
        }

        // Error result
        const message =
          result.error ||
          "Unable to check GitHub Releases right now. Check your connection and try again.";
        if (!manual && state.status === "update_available" && state.release) {
          return {
            isChecking: false,
          };
        }
        return {
          status: "error",
          source: result.source,
          error: message,
          lastCheckedAt: result.checkedAt ?? state.lastCheckedAt,
          isChecking: false,
          lastCheckWasManual: manual,
        };
      });

      return result;
    } catch (err) {
      const message =
        normalizeIpcError(err).message ||
        "Unable to check GitHub Releases right now. Check your connection and try again.";
      const fallbackResult: UpdateCheckResult = {
        status: "error",
        currentVersion: get().appInfo?.version ?? "0.1.0",
        checkedAt: get().lastCheckedAt,
        source: "none",
        release: null,
        error: message,
      };
      if (seq === activeCheckSeq) {
        set((state) => {
          if (!manual && state.status === "update_available" && state.release) {
            return { isChecking: false };
          }
          return {
            status: "error",
            source: "none",
            error: message,
            isChecking: false,
            lastCheckWasManual: manual,
          };
        });
      }
      return fallbackResult;
    }
  },

  installUpdate: async () => {
    const state = get();
    if (isUpdateInstallActive(state.installState)) {
      return false;
    }
    const release = state.release;
    const manifestUrl = release?.updaterManifestUrl?.trim() ?? "";
    if (!release?.canAutoInstall || !manifestUrl) {
      set({
        installState: "error",
        installProgress: null,
        installError:
          "In-app installation is not available for this release. Please download the installer from GitHub Releases.",
      });
      return false;
    }

    const seq = ++activeInstallSeq;
    cleanupActiveInstallListener();

    set({
      installState: "downloading",
      installProgress: {
        phase: "downloading",
        downloadedBytes: 0,
        totalBytes: null,
      },
      installError: null,
    });

    let unlisten: UnlistenFn | null = null;
    try {
      unlisten = await subscribeTauriEvent(
        TAURI_EVENTS.UPDATE_PROGRESS,
        (payload) => {
          if (seq !== activeInstallSeq) return;
          set({
            installState: payload.phase,
            installProgress: payload,
            installError: null,
          });
        },
      );
      if (seq !== activeInstallSeq) {
        unlisten();
        return false;
      }
      activeInstallUnlisten = unlisten;

      await ipc.appInstallUpdate(manifestUrl);

      if (seq === activeInstallSeq) {
        set((curr) => ({
          installState: "restarting",
          installProgress: {
            phase: "restarting",
            downloadedBytes: curr.installProgress?.downloadedBytes ?? 0,
            totalBytes: curr.installProgress?.totalBytes ?? null,
          },
          installError: null,
        }));
      }
      return true;
    } catch (err) {
      const message =
        normalizeIpcError(err).message ||
        "Couldn't install the update automatically. You can retry or download the installer from GitHub Releases.";
      if (seq === activeInstallSeq) {
        set({
          installState: "error",
          installError: message,
        });
      }
      return false;
    } finally {
      if (activeInstallUnlisten === unlisten) {
        activeInstallUnlisten = null;
      }
      if (unlisten) {
        try {
          unlisten();
        } catch {
          // Ignore unlisten errors during teardown
        }
      }
    }
  },

  clearInstallError: () =>
    set((state) =>
      state.installState === "error"
        ? { installState: "idle", installProgress: null, installError: null }
        : { installError: null },
    ),

  openModal: () => set({ modalOpen: true }),

  closeModal: () => {
    if (isUpdateInstallActive(get().installState)) {
      return;
    }
    set({ modalOpen: false });
  },

  dismissBannerForSession: () => set({ bannerDismissedForSession: true }),

  markStartupCheckRun: () => set({ hasRunStartupCheck: true }),

  reset: () => {
    inFlightAppInfoPromise = null;
    activeCheckSeq += 1;
    activeInstallSeq += 1;
    cleanupActiveInstallListener();
    set({ ...INITIAL_UPDATE_STATE });
  },
}));
