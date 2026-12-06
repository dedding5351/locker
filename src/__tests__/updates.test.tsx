import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { LeftRail } from "../components/layout/LeftRail";
import { SettingsView } from "../components/settings/SettingsView";
import { UpdateController, UpdateModal } from "../components/updates";
import { demoProvider } from "../lib/demo-provider";
import { ipc } from "../lib/ipc";
import {
  IPC_COMMANDS,
  TAURI_EVENTS,
  type AppBuildInfo,
  type ReleaseInfo,
  type UpdateCheckResult,
  type UpdateInstallProgress,
} from "../lib/types";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";
import {
  computeSnoozeUntil,
  isSnoozeActive,
  isVersionNewer,
  isVersionSkipped,
  useUpdateStore,
} from "../stores/update-store";
import { renderWithQueryClient } from "./test-utils";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(),
}));

const MAC_APP_INFO: AppBuildInfo = {
  version: "0.1.0",
  os: "macos",
  arch: "aarch64",
  platformKey: "darwin-aarch64",
  platformLabel: "macOS (Apple Silicon)",
  isDebug: false,
  releasesUrl: "https://github.com/dedding5351/locker/releases",
  changelogUrl: "https://github.com/dedding5351/locker/blob/main/CHANGELOG.md",
  securityPolicyUrl:
    "https://github.com/dedding5351/locker/blob/main/SECURITY.md",
  noticesUrl:
    "https://github.com/dedding5351/locker/blob/main/THIRD_PARTY_NOTICES.md",
};

const SAMPLE_RELEASE: ReleaseInfo = {
  version: "0.2.0",
  tagName: "v0.2.0",
  name: "Locker v0.2.0 — Calm Updates & Faster Sync",
  publishedAt: "2026-12-01T18:00:00Z",
  notes: [
    "### Highlights",
    "- Added calm in-app release notifications with zero telemetry.",
    "- Faster local search indexing across large PDF vaults.",
    "",
    "Read the [full changelog](https://github.com/dedding5351/locker/blob/main/CHANGELOG.md) or [ignore unsafe](javascript:alert(1)).",
  ].join("\n"),
  releaseUrl: "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
  checksumsUrl:
    "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
  recommendedAsset: {
    id: "darwin-aarch64-dmg",
    label: "macOS Disk Image (Apple Silicon)",
    format: "dmg",
    filename: "Locker_0.2.0_aarch64.dmg",
    url: "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_aarch64.dmg",
    sha256: "a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0",
    sizeBytes: 18_874_368,
    recommended: true,
  },
  alternateAssets: [
    {
      id: "windows-msi",
      label: "Windows MSI Installer (.msi)",
      format: "msi",
      filename: "Locker_0.2.0_x64_en-US.msi",
      url: "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_x64_en-US.msi",
      sha256: null,
      sizeBytes: 14_680_064,
      recommended: false,
    },
  ],
  isSigned: false,
};

const AUTO_INSTALL_RELEASE: ReleaseInfo = {
  ...SAMPLE_RELEASE,
  canAutoInstall: true,
  updaterManifestUrl:
    "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
};

function makeUpdateAvailableResult(
  overrides: Partial<UpdateCheckResult> = {},
): UpdateCheckResult {
  return {
    status: "update_available",
    currentVersion: "0.1.0",
    checkedAt: "2026-12-03T20:00:00Z",
    source: "manifest",
    release: SAMPLE_RELEASE,
    error: null,
    ...overrides,
  };
}

describe("In-app release updates (store, controller, modal, rail, and Settings)", () => {
  beforeEach(() => {
    toast.dismiss();
    demoProvider.reset({ seeded: true });
    demoProvider.setDemoAppBuildInfo(MAC_APP_INFO);
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    useUpdateStore.getState().reset();
    vi.mocked(invoke).mockReset();
    vi.mocked(listen).mockReset();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    toast.dismiss();
    vi.useRealTimers();
    vi.restoreAllMocks();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  describe("update-store helpers & IPC contract", () => {
    it("compares SemVer versions, skipped versions, and snooze windows accurately", () => {
      expect(isVersionNewer("0.1.0", "0.2.0")).toBe(true);
      expect(isVersionNewer("v0.1.0", "v0.1.1")).toBe(true);
      expect(isVersionNewer("0.2.0-beta.1", "0.2.0")).toBe(true);
      expect(isVersionNewer("0.2.0-beta.2", "0.2.0-beta.10")).toBe(true);
      expect(isVersionNewer("0.2.0", "0.2.0")).toBe(false);
      expect(isVersionNewer("0.2.0", "0.1.9")).toBe(false);
      expect(isVersionNewer("0.2.0", "0.2.0-beta.1")).toBe(false);
      expect(isVersionNewer(null, "0.2.0")).toBe(false);
      expect(isVersionNewer("bad", "0.2.0")).toBe(false);

      expect(isVersionSkipped("0.2.0", "v0.2.0")).toBe(true);
      expect(isVersionSkipped("v0.2.0", "0.2.0")).toBe(true);
      expect(isVersionSkipped("0.2.1", "0.2.0")).toBe(false);
      expect(isVersionSkipped("0.2.0", null)).toBe(false);

      const baseNow = Date.parse("2026-12-03T12:00:00Z");
      const sevenDaysLater = computeSnoozeUntil(7, baseNow);
      expect(sevenDaysLater).toBe("2026-12-10T12:00:00.000Z");
      expect(isSnoozeActive(sevenDaysLater, baseNow)).toBe(true);
      expect(isSnoozeActive("2026-12-02T12:00:00.000Z", baseNow)).toBe(false);
      expect(isSnoozeActive(null, baseNow)).toBe(false);
      expect(isSnoozeActive("invalid-date", baseNow)).toBe(false);
    });

    it("invokes exact Tauri IPC command names and { force } payload in Tauri runtime", async () => {
      const mockedInvoke = vi.mocked(invoke);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      mockedInvoke.mockResolvedValueOnce(MAC_APP_INFO);
      const info = await ipc.appGetInfo();
      expect(mockedInvoke).toHaveBeenCalledWith(IPC_COMMANDS.APP_GET_INFO);
      expect(info.version).toBe("0.1.0");

      mockedInvoke.mockResolvedValueOnce(makeUpdateAvailableResult());
      await ipc.appCheckForUpdates(false);
      expect(mockedInvoke).toHaveBeenLastCalledWith(
        IPC_COMMANDS.APP_CHECK_FOR_UPDATES,
        { force: false },
      );

      mockedInvoke.mockResolvedValueOnce(makeUpdateAvailableResult());
      await ipc.appCheckForUpdates(true);
      expect(mockedInvoke).toHaveBeenLastCalledWith(
        IPC_COMMANDS.APP_CHECK_FOR_UPDATES,
        { force: true },
      );

      mockedInvoke.mockResolvedValueOnce(undefined);
      await ipc.appInstallUpdate(AUTO_INSTALL_RELEASE.updaterManifestUrl!);
      expect(mockedInvoke).toHaveBeenLastCalledWith(
        IPC_COMMANDS.APP_INSTALL_UPDATE,
        { manifestUrl: AUTO_INSTALL_RELEASE.updaterManifestUrl },
      );
    });

    it("subscribes to locker://update-progress in Tauri runtime, updates install progress, and cleans up listener on settle or error", async () => {
      const mockedInvoke = vi.mocked(invoke);
      const mockedListen = vi.mocked(listen);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      const unlistenSpy = vi.fn();
      const captured: {
        handler: ((event: { payload: UpdateInstallProgress }) => void) | null;
      } = { handler: null };
      mockedListen.mockImplementation(async (eventName, handler) => {
        expect(eventName).toBe(TAURI_EVENTS.UPDATE_PROGRESS);
        captured.handler = handler as unknown as (event: {
          payload: UpdateInstallProgress;
        }) => void;
        return unlistenSpy;
      });

      let resolveInstall!: () => void;
      mockedInvoke.mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            resolveInstall = resolve;
          }),
      );

      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: AUTO_INSTALL_RELEASE,
        modalOpen: true,
      });

      const installPromise = useUpdateStore.getState().installUpdate();
      await waitFor(() => {
        expect(mockedListen).toHaveBeenCalledTimes(1);
      });

      // Emit progress updates through the Tauri listener
      captured.handler?.({
        payload: {
          phase: "downloading",
          downloadedBytes: 8_808_038,
          totalBytes: 14_889_779,
        },
      });
      expect(useUpdateStore.getState().installState).toBe("downloading");
      expect(useUpdateStore.getState().installProgress?.downloadedBytes).toBe(
        8_808_038,
      );

      captured.handler?.({
        payload: {
          phase: "verifying",
          downloadedBytes: 14_889_779,
          totalBytes: 14_889_779,
        },
      });
      expect(useUpdateStore.getState().installState).toBe("verifying");

      // Modal cannot be closed while install is active
      useUpdateStore.getState().closeModal();
      expect(useUpdateStore.getState().modalOpen).toBe(true);

      resolveInstall();
      const ok = await installPromise;
      expect(ok).toBe(true);
      expect(useUpdateStore.getState().installState).toBe("restarting");
      expect(unlistenSpy).toHaveBeenCalledTimes(1);

      // Reset and test error teardown + clearInstallError
      useUpdateStore.getState().reset();
      expect(useUpdateStore.getState().installState).toBe("idle");
      expect(useUpdateStore.getState().installProgress).toBeNull();

      const errorUnlistenSpy = vi.fn();
      mockedListen.mockResolvedValueOnce(errorUnlistenSpy);
      mockedInvoke.mockRejectedValueOnce({
        code: "INTERNAL",
        message: "Signature verification failed.",
      });
      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: AUTO_INSTALL_RELEASE,
        modalOpen: true,
      });

      const failed = await useUpdateStore.getState().installUpdate();
      expect(failed).toBe(false);
      expect(useUpdateStore.getState().installState).toBe("error");
      expect(useUpdateStore.getState().installError).toBe(
        "Signature verification failed.",
      );
      expect(errorUnlistenSpy).toHaveBeenCalledTimes(1);

      useUpdateStore.getState().clearInstallError();
      expect(useUpdateStore.getState().installState).toBe("idle");
      expect(useUpdateStore.getState().installError).toBeNull();
    });

    it("separates automatic vs manual check state and resets session banner dismissal on a newer version", async () => {
      demoProvider.setDemoUpdateCheckResult(makeUpdateAvailableResult());
      await useUpdateStore.getState().checkForUpdates({ manual: false });
      expect(useUpdateStore.getState().status).toBe("update_available");
      expect(useUpdateStore.getState().lastCheckWasManual).toBe(false);

      useUpdateStore.getState().dismissBannerForSession();
      expect(useUpdateStore.getState().bannerDismissedForSession).toBe(true);

      // Discovering a different newer version re-shows the ambient banner
      demoProvider.setDemoUpdateCheckResult(
        makeUpdateAvailableResult({
          release: { ...SAMPLE_RELEASE, version: "0.3.0", tagName: "v0.3.0" },
        }),
      );
      await useUpdateStore.getState().checkForUpdates({ manual: true });
      expect(useUpdateStore.getState().release?.version).toBe("0.3.0");
      expect(useUpdateStore.getState().bannerDismissedForSession).toBe(false);
      expect(useUpdateStore.getState().lastCheckWasManual).toBe(true);
    });
  });

  describe("UpdateController startup & post-update behavior", () => {
    it("silently records lastSeenAppVersion on first run without showing a toast", async () => {
      const successSpy = vi.spyOn(toast, "success");
      const settings = demoProvider.vaultGetSettings();
      expect(settings.lastSeenAppVersion).toBeNull();

      renderWithQueryClient(
        <UpdateController
          settings={settings}
          isLaunchAnimaticActive={false}
          startupDelayMs={10}
        />,
      );

      await waitFor(() => {
        expect(demoProvider.vaultGetSettings().lastSeenAppVersion).toBe(
          "0.1.0",
        );
      });
      expect(successSpy).not.toHaveBeenCalled();
    });

    it("does nothing while onboarding is incomplete or launch animatic is playing", async () => {
      const successSpy = vi.spyOn(toast, "success");
      demoProvider.setDemoAppBuildInfo({ version: "0.2.0" });
      const settings = demoProvider.vaultUpdateSettings({
        onboardingCompleted: true,
        lastSeenAppVersion: "0.1.0",
      });

      const first = renderWithQueryClient(
        <UpdateController
          settings={{ ...settings, onboardingCompleted: false }}
          isLaunchAnimaticActive={false}
          startupDelayMs={10}
        />,
      );

      await new Promise((resolve) => setTimeout(resolve, 30));
      expect(successSpy).not.toHaveBeenCalled();
      first.unmount();

      renderWithQueryClient(
        <UpdateController
          settings={settings}
          isLaunchAnimaticActive={true}
          startupDelayMs={10}
        />,
      );
      await new Promise((resolve) => setTimeout(resolve, 30));
      expect(successSpy).not.toHaveBeenCalled();
    });

    it("shows a one-time post-update toast when running a newer version than lastSeenAppVersion", async () => {
      const successSpy = vi
        .spyOn(toast, "success")
        .mockImplementation(() => "toast-id");
      const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);

      demoProvider.setDemoAppBuildInfo({ version: "0.2.0" });
      const settings = demoProvider.vaultUpdateSettings({
        onboardingCompleted: true,
        lastSeenAppVersion: "0.1.0",
      });

      renderWithQueryClient(
        <UpdateController
          settings={settings}
          isLaunchAnimaticActive={false}
          startupDelayMs={10}
        />,
      );

      await waitFor(() => {
        expect(successSpy).toHaveBeenCalledWith(
          "Updated to Locker v0.2.0",
          expect.objectContaining({
            action: expect.objectContaining({ label: "What's new" }),
          }),
        );
      });

      expect(demoProvider.vaultGetSettings().lastSeenAppVersion).toBe("0.2.0");

      // Triggering the action opens the changelog URL
      const toastOptions = successSpy.mock.calls[0]?.[1] as {
        action?: { onClick?: () => void };
      };
      toastOptions?.action?.onClick?.();
      expect(openSpy).toHaveBeenCalledWith(
        MAC_APP_INFO.changelogUrl,
        "_blank",
        "noopener,noreferrer",
      );
    });

    it("surfaces a polished startup toast in Tauri release runtime with View Update & Later (7-day snooze)", async () => {
      const mockedInvoke = vi.mocked(invoke);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      const updatedSettings = {
        ...demoProvider.vaultGetSettings(),
        onboardingCompleted: true,
        autoCheckUpdates: true,
        lastSeenAppVersion: "0.1.0",
        skippedUpdateVersion: null,
        updateSnoozedUntil: null,
      };

      mockedInvoke.mockImplementation(async (cmd, args) => {
        if (cmd === IPC_COMMANDS.APP_GET_INFO) {
          return MAC_APP_INFO;
        }
        if (cmd === IPC_COMMANDS.APP_CHECK_FOR_UPDATES) {
          expect(args).toEqual({ force: false });
          return makeUpdateAvailableResult();
        }
        if (cmd === IPC_COMMANDS.VAULT_UPDATE_SETTINGS) {
          return {
            ...updatedSettings,
            ...((args as { patch?: Record<string, unknown> })?.patch ?? {}),
          };
        }
        return updatedSettings;
      });

      const { Toaster } = await import("sonner");
      const user = userEvent.setup();

      renderWithQueryClient(
        <>
          <UpdateController
            settings={updatedSettings}
            isLaunchAnimaticActive={false}
            startupDelayMs={15}
            allowAutoCheckInTest
          />
          <Toaster />
        </>,
      );

      expect(
        await screen.findByText("Locker v0.2.0 is available"),
      ).toBeInTheDocument();
      expect(
        screen.getByText("A new release is ready to download."),
      ).toBeInTheDocument();

      // Clicking "View update" opens UpdateModal
      await user.click(screen.getByRole("button", { name: "View update" }));
      expect(useUpdateStore.getState().modalOpen).toBe(true);
    });

    it("persists a 7-day snooze when clicking Later on the startup update toast", async () => {
      const mockedInvoke = vi.mocked(invoke);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      const baseSettings = {
        ...demoProvider.vaultGetSettings(),
        onboardingCompleted: true,
        autoCheckUpdates: true,
        lastSeenAppVersion: "0.1.0",
      };
      const patches: Array<Record<string, unknown>> = [];

      mockedInvoke.mockImplementation(async (cmd, args) => {
        if (cmd === IPC_COMMANDS.APP_GET_INFO) return MAC_APP_INFO;
        if (cmd === IPC_COMMANDS.APP_CHECK_FOR_UPDATES) {
          return makeUpdateAvailableResult();
        }
        if (cmd === IPC_COMMANDS.VAULT_UPDATE_SETTINGS) {
          const patch = (args as { patch: Record<string, unknown> }).patch;
          patches.push(patch);
          return { ...baseSettings, ...patch };
        }
        return baseSettings;
      });

      const { Toaster } = await import("sonner");
      const user = userEvent.setup();

      renderWithQueryClient(
        <>
          <UpdateController
            settings={baseSettings}
            isLaunchAnimaticActive={false}
            startupDelayMs={15}
            allowAutoCheckInTest
          />
          <Toaster />
        </>,
      );

      expect(
        await screen.findByText("Locker v0.2.0 is available"),
      ).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Later" }));

      await waitFor(() => {
        const snoozePatch = patches.find(
          (p) => typeof p.updateSnoozedUntil === "string",
        );
        expect(snoozePatch).toBeDefined();
        expect(isSnoozeActive(snoozePatch?.updateSnoozedUntil as string)).toBe(
          true,
        );
      });
    });

    it("stays completely silent on offline/network errors during automatic startup checks", async () => {
      const mockedInvoke = vi.mocked(invoke);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      const baseSettings = {
        ...demoProvider.vaultGetSettings(),
        onboardingCompleted: true,
        autoCheckUpdates: true,
        lastSeenAppVersion: "0.1.0",
      };

      mockedInvoke.mockImplementation(async (cmd) => {
        if (cmd === IPC_COMMANDS.APP_GET_INFO) return MAC_APP_INFO;
        if (cmd === IPC_COMMANDS.APP_CHECK_FOR_UPDATES) {
          return {
            status: "error",
            currentVersion: "0.1.0",
            checkedAt: null,
            source: "none",
            release: null,
            error: "Network unreachable",
          } satisfies UpdateCheckResult;
        }
        return baseSettings;
      });

      const { Toaster } = await import("sonner");

      renderWithQueryClient(
        <>
          <UpdateController
            settings={baseSettings}
            isLaunchAnimaticActive={false}
            startupDelayMs={10}
            allowAutoCheckInTest
          />
          <Toaster />
        </>,
      );

      await waitFor(() => {
        expect(useUpdateStore.getState().hasRunStartupCheck).toBe(true);
      });
      await waitFor(() => {
        expect(useUpdateStore.getState().isChecking).toBe(false);
      });

      expect(
        screen.queryByText(/Network unreachable/i),
      ).not.toBeInTheDocument();
      expect(
        screen.queryByText(/Couldn't check for updates/i),
      ).not.toBeInTheDocument();
      expect(useUpdateStore.getState().lastCheckWasManual).toBe(false);
    });

    it("suppresses startup toast when the version is skipped or snoozed", async () => {
      const mockedInvoke = vi.mocked(invoke);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      const skippedSettings = {
        ...demoProvider.vaultGetSettings(),
        onboardingCompleted: true,
        autoCheckUpdates: true,
        lastSeenAppVersion: "0.1.0",
        skippedUpdateVersion: "0.2.0",
      };

      mockedInvoke.mockImplementation(async (cmd) => {
        if (cmd === IPC_COMMANDS.APP_GET_INFO) return MAC_APP_INFO;
        if (cmd === IPC_COMMANDS.APP_CHECK_FOR_UPDATES) {
          return makeUpdateAvailableResult();
        }
        return skippedSettings;
      });

      const { Toaster } = await import("sonner");

      renderWithQueryClient(
        <>
          <UpdateController
            settings={skippedSettings}
            isLaunchAnimaticActive={false}
            startupDelayMs={10}
            allowAutoCheckInTest
          />
          <Toaster />
        </>,
      );

      await waitFor(() => {
        expect(useUpdateStore.getState().status).toBe("update_available");
      });
      expect(
        screen.queryByText("Locker v0.2.0 is available"),
      ).not.toBeInTheDocument();
    });
  });

  describe("UpdateModal rendering, Markdown safety, guidance & actions", () => {
    it("renders release notes, safe Markdown links, download card, unsigned macOS guidance, and Skip/Remind actions", async () => {
      const user = userEvent.setup();
      const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
      const writeTextMock = vi.fn().mockResolvedValue(undefined);
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { writeText: writeTextMock },
      });

      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: SAMPLE_RELEASE,
        modalOpen: true,
      });

      renderWithQueryClient(<UpdateModal />);

      const modal = await screen.findByTestId("update-available-modal");
      expect(
        within(modal).getByTestId("update-version-transition"),
      ).toHaveTextContent("v0.1.0");
      expect(
        within(modal).getByTestId("update-version-transition"),
      ).toHaveTextContent("v0.2.0");
      expect(
        within(modal).getByText("Locker v0.2.0 — Calm Updates & Faster Sync"),
      ).toBeInTheDocument();

      // Markdown release notes + safe MarkdownLink
      const notes = within(modal).getByTestId("update-release-notes");
      expect(
        within(notes).getByText(
          /Added calm in-app release notifications with zero telemetry/i,
        ),
      ).toBeInTheDocument();
      const safeLink = within(notes).getByRole("link", {
        name: "full changelog",
      });
      await user.click(safeLink);
      expect(openSpy).toHaveBeenCalledWith(
        "https://github.com/dedding5351/locker/blob/main/CHANGELOG.md",
        "_blank",
        "noopener,noreferrer",
      );
      const blockedLink = within(notes).getByText("ignore unsafe");
      expect(blockedLink).not.toHaveAttribute("href");

      // Download section + SHA-256 copy + collapsed alternate installers disclosure
      const downloadSection = within(modal).getByTestId("update-download-card");
      expect(
        within(downloadSection).getByText("Locker_0.2.0_aarch64.dmg"),
      ).toBeInTheDocument();
      expect(within(downloadSection).getByText("18 MB")).toBeInTheDocument();

      await user.click(
        within(downloadSection).getByRole("button", {
          name: "Copy SHA-256 checksum",
        }),
      );
      expect(writeTextMock).toHaveBeenCalledWith(
        SAMPLE_RELEASE.recommendedAsset?.sha256,
      );

      // Alternate installers and checksums start collapsed behind quiet disclosure
      expect(
        within(downloadSection).queryByText(/Windows MSI Installer/i),
      ).not.toBeInTheDocument();
      await user.click(
        within(downloadSection).getByRole("button", {
          name: /Other platforms & checksums/i,
        }),
      );
      expect(
        within(downloadSection).getByText(/Windows MSI Installer/i),
      ).toBeInTheDocument();
      await user.click(
        within(downloadSection).getByRole("button", { name: "SHA256SUMS.txt" }),
      );
      expect(openSpy).toHaveBeenCalledWith(
        SAMPLE_RELEASE.checksumsUrl,
        "_blank",
        "noopener,noreferrer",
      );

      // Unsigned guidance shows ONLY primary macOS steps prominently; secondary OSes are collapsed
      const guidance = within(modal).getByTestId("unsigned-update-guidance");
      expect(guidance).toHaveTextContent(/Privacy & Security/i);
      expect(guidance).toHaveTextContent(/Open Anyway/i);
      expect(guidance).toHaveTextContent(
        /xattr -cr \/Applications\/Locker\.app/i,
      );
      expect(guidance).toHaveTextContent(/io\.github\.dedding5351\.locker/i);
      expect(guidance).toHaveTextContent(/Always Allow/i);
      expect(
        within(guidance).getByTestId("update-guidance-macos"),
      ).toHaveAttribute("data-primary", "true");
      expect(
        within(guidance).queryByTestId("update-guidance-windows"),
      ).not.toBeInTheDocument();
      expect(
        within(guidance).queryByTestId("update-guidance-linux"),
      ).not.toBeInTheDocument();

      await user.click(
        within(guidance).getByRole("button", {
          name: "Copy Gatekeeper command",
        }),
      );
      expect(writeTextMock).toHaveBeenCalledWith(
        "xattr -cr /Applications/Locker.app",
      );

      // Expanding "Other operating systems" reveals Windows and Linux guidance
      await user.click(
        within(guidance).getByRole("button", {
          name: /Other operating systems/i,
        }),
      );
      expect(
        within(guidance).getByTestId("update-guidance-windows"),
      ).not.toHaveAttribute("data-primary");
      expect(guidance).toHaveTextContent(/More info → Run anyway/i);
      expect(
        within(guidance).getByTestId("update-guidance-linux"),
      ).not.toHaveAttribute("data-primary");
      expect(guidance).toHaveTextContent(/Linux Secret Service/i);

      // Primary download CTA opens recommended asset URL
      await user.click(
        within(modal).getByRole("button", {
          name: /Download for macOS \(Apple Silicon\)/i,
        }),
      );
      expect(openSpy).toHaveBeenCalledWith(
        SAMPLE_RELEASE.recommendedAsset?.url,
        "_blank",
        "noopener,noreferrer",
      );

      // Skip this version persists skippedUpdateVersion and closes modal
      await user.click(
        within(modal).getByRole("button", { name: "Skip this version" }),
      );
      await waitFor(() => {
        expect(demoProvider.vaultGetSettings().skippedUpdateVersion).toBe(
          "0.2.0",
        );
        expect(useUpdateStore.getState().modalOpen).toBe(false);
      });
    });

    it("highlights Windows SmartScreen first on Windows, falls back to Open GitHub Release when no asset matches, and persists 7-day snooze on Remind me later", async () => {
      const user = userEvent.setup();
      const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);

      useUpdateStore.setState({
        appInfo: {
          ...MAC_APP_INFO,
          os: "windows",
          arch: "x86_64",
          platformKey: "windows-x86_64",
          platformLabel: "Windows (x64)",
        },
        status: "update_available",
        release: {
          ...SAMPLE_RELEASE,
          recommendedAsset: null,
          alternateAssets: [],
        },
        modalOpen: true,
      });

      renderWithQueryClient(<UpdateModal />);

      const modal = await screen.findByTestId("update-available-modal");
      expect(
        within(modal).getByTestId("update-guidance-windows"),
      ).toHaveAttribute("data-primary", "true");
      expect(
        within(modal).queryByTestId("update-guidance-macos"),
      ).not.toBeInTheDocument();

      await user.click(
        within(modal).getByRole("button", { name: /Open GitHub release/i }),
      );
      expect(openSpy).toHaveBeenCalledWith(
        SAMPLE_RELEASE.releaseUrl,
        "_blank",
        "noopener,noreferrer",
      );

      await user.click(
        within(modal).getByRole("button", { name: "Remind me later" }),
      );
      await waitFor(() => {
        expect(
          isSnoozeActive(demoProvider.vaultGetSettings().updateSnoozedUntil),
        ).toBe(true);
        expect(useUpdateStore.getState().modalOpen).toBe(false);
      });
    });

    it("highlights Linux Secret Service guidance prominently on Linux and keeps other OSes collapsed", async () => {
      const user = userEvent.setup();
      useUpdateStore.setState({
        appInfo: {
          ...MAC_APP_INFO,
          os: "linux",
          arch: "x86_64",
          platformKey: "linux-x86_64",
          platformLabel: "Linux (x86_64)",
        },
        status: "update_available",
        release: SAMPLE_RELEASE,
        modalOpen: true,
      });

      renderWithQueryClient(<UpdateModal />);

      const modal = await screen.findByTestId("update-available-modal");
      const guidance = within(modal).getByTestId("unsigned-update-guidance");
      expect(
        within(guidance).getByTestId("update-guidance-linux"),
      ).toHaveAttribute("data-primary", "true");
      expect(guidance).toHaveTextContent(/Linux Secret Service/i);
      expect(
        within(guidance).queryByTestId("update-guidance-macos"),
      ).not.toBeInTheDocument();
      expect(
        within(guidance).queryByTestId("update-guidance-windows"),
      ).not.toBeInTheDocument();

      await user.click(
        within(guidance).getByRole("button", {
          name: /Other operating systems/i,
        }),
      );
      expect(
        within(guidance).getByTestId("update-guidance-macos"),
      ).toBeInTheDocument();
      expect(
        within(guidance).getByTestId("update-guidance-windows"),
      ).toBeInTheDocument();
    });

    it("omits the unsigned guidance callout when release.isSigned is true", async () => {
      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: { ...SAMPLE_RELEASE, isSigned: true },
        modalOpen: true,
      });

      renderWithQueryClient(<UpdateModal />);
      expect(
        await screen.findByTestId("update-available-modal"),
      ).toBeInTheDocument();
      expect(
        screen.queryByTestId("unsigned-update-guidance"),
      ).not.toBeInTheDocument();
    });

    it("renders 1-click Install Update & Restart, calm macOS Keychain-only guidance, progress phases with byte readout, and disables close/skip/remind while active", async () => {
      const user = userEvent.setup();
      const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);

      let emitProgress: ((progress: UpdateInstallProgress) => void) | undefined;
      let finishInstall!: () => void;
      demoProvider.setDemoUpdateInstallHandler(
        async (manifestUrl, onProgress) => {
          expect(manifestUrl).toBe(AUTO_INSTALL_RELEASE.updaterManifestUrl);
          emitProgress = onProgress;
          await new Promise<void>((resolve) => {
            finishInstall = resolve;
          });
        },
      );

      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: AUTO_INSTALL_RELEASE,
        modalOpen: true,
      });

      renderWithQueryClient(<UpdateModal />);

      const modal = await screen.findByTestId("update-available-modal");
      expect(modal).toHaveTextContent(
        "A new version of Locker is ready. Updates only install when you click below.",
      );

      // Primary button is 1-click install, NOT external download
      const installBtn = within(modal).getByRole("button", {
        name: /Install Update & Restart/i,
      });
      expect(installBtn).toBeInTheDocument();
      expect(
        within(modal).queryByRole("button", {
          name: /Download for macOS \(Apple Silicon\)/i,
        }),
      ).not.toBeInTheDocument();

      // Subtle manual fallback link exists before errors
      const manualLink = within(modal).getByRole("button", {
        name: /Download manually from GitHub/i,
      });
      await user.click(manualLink);
      expect(openSpy).toHaveBeenCalledWith(
        AUTO_INSTALL_RELEASE.recommendedAsset?.url,
        "_blank",
        "noopener,noreferrer",
      );

      // macOS guidance shows Keychain-only reassurance without Gatekeeper steps
      const guidance = within(modal).getByTestId("unsigned-update-guidance");
      expect(guidance).toHaveTextContent(/No Gatekeeper warnings/i);
      expect(guidance).toHaveTextContent(/io\.github\.dedding5351\.locker/i);
      expect(guidance).toHaveTextContent(/Always Allow/i);
      expect(guidance).not.toHaveTextContent(/Privacy & Security/i);
      expect(guidance).not.toHaveTextContent(/Open Anyway/i);
      expect(guidance).not.toHaveTextContent(/xattr -cr/i);

      // Click Install Update & Restart -> renders progress card & locks actions
      await user.click(installBtn);

      const progressCard = await within(modal).findByTestId(
        "update-install-progress",
      );
      expect(progressCard).toHaveTextContent("Downloading Locker v0.2.0…");

      // Close button hidden and Skip / Remind Later disabled while installing
      expect(
        within(modal).queryByRole("button", { name: "Close dialog" }),
      ).not.toBeInTheDocument();
      expect(
        within(modal).getByRole("button", { name: "Skip this version" }),
      ).toBeDisabled();
      expect(
        within(modal).getByRole("button", { name: "Remind me later" }),
      ).toBeDisabled();

      // Emit downloading progress with known total -> 8.4 MB / 14.2 MB
      act(() => {
        emitProgress?.({
          phase: "downloading",
          downloadedBytes: Math.round(8.4 * 1024 * 1024),
          totalBytes: Math.round(14.2 * 1024 * 1024),
        });
      });
      expect(
        within(progressCard).getByTestId("update-install-bytes"),
      ).toHaveTextContent("8.4 MB / 14.2 MB");

      // Emit verifying -> installing -> restarting phases
      act(() => {
        emitProgress?.({
          phase: "verifying",
          downloadedBytes: Math.round(14.2 * 1024 * 1024),
          totalBytes: Math.round(14.2 * 1024 * 1024),
        });
      });
      expect(progressCard).toHaveTextContent("Verifying signature…");

      act(() => {
        emitProgress?.({
          phase: "installing",
          downloadedBytes: Math.round(14.2 * 1024 * 1024),
          totalBytes: Math.round(14.2 * 1024 * 1024),
        });
      });
      expect(progressCard).toHaveTextContent("Installing update…");

      await act(async () => {
        emitProgress?.({
          phase: "restarting",
          downloadedBytes: Math.round(14.2 * 1024 * 1024),
          totalBytes: Math.round(14.2 * 1024 * 1024),
        });
        finishInstall();
        await Promise.resolve();
      });
      expect(progressCard).toHaveTextContent("Restarting Locker…");
    });

    it("shows calm error alert with Retry Install and prominent manual GitHub download fallback when in-app install fails", async () => {
      const user = userEvent.setup();
      const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);

      let attempt = 0;
      demoProvider.setDemoUpdateInstallHandler(
        async (_manifestUrl, onProgress) => {
          attempt += 1;
          if (attempt === 1) {
            throw {
              code: "NETWORK",
              message: "Download interrupted while fetching updater bundle.",
            };
          }
          onProgress?.({
            phase: "restarting",
            downloadedBytes: 1024,
            totalBytes: 1024,
          });
        },
      );

      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: AUTO_INSTALL_RELEASE,
        modalOpen: true,
      });

      renderWithQueryClient(<UpdateModal />);
      const modal = await screen.findByTestId("update-available-modal");

      await user.click(
        within(modal).getByRole("button", {
          name: /Install Update & Restart/i,
        }),
      );

      const errAlert = await within(modal).findByTestId("update-install-error");
      expect(errAlert).toHaveTextContent(
        "Couldn't install update automatically",
      );
      expect(errAlert).toHaveTextContent(
        "Download interrupted while fetching updater bundle.",
      );

      // Fallback button opens GitHub asset download
      await user.click(
        within(errAlert).getByRole("button", {
          name: /Download manually from GitHub/i,
        }),
      );
      expect(openSpy).toHaveBeenCalledWith(
        AUTO_INSTALL_RELEASE.recommendedAsset?.url,
        "_blank",
        "noopener,noreferrer",
      );

      // Retry Install re-invokes updater and succeeds on attempt 2
      await user.click(
        within(errAlert).getByRole("button", { name: /Retry Install/i }),
      );
      await waitFor(() => {
        expect(useUpdateStore.getState().installState).toBe("restarting");
      });
      expect(attempt).toBe(2);
    });
  });

  describe("LeftRail ambient update pill & settings accent dot", () => {
    it("shows the update pill and accent dot, opens UpdateModal on click, and retains the dot after dismissing for the session", async () => {
      const user = userEvent.setup();
      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: SAMPLE_RELEASE,
        bannerDismissedForSession: false,
      });

      renderWithQueryClient(<LeftRail />);

      const pill = await screen.findByTestId("rail-update-pill");
      expect(pill).toHaveTextContent("Update · v0.2.0");
      expect(
        screen.getByTestId("rail-settings-update-dot"),
      ).toBeInTheDocument();

      // Clicking the pill opens UpdateModal
      await user.click(
        within(pill).getByRole("button", {
          name: /View available update v0\.2\.0/i,
        }),
      );
      expect(useUpdateStore.getState().modalOpen).toBe(true);

      // Dismissing hides the pill for the session while keeping the Settings dot visible
      await user.click(
        within(pill).getByRole("button", {
          name: /Dismiss update indicator/i,
        }),
      );
      expect(screen.queryByTestId("rail-update-pill")).not.toBeInTheDocument();
      expect(
        screen.getByTestId("rail-settings-update-dot"),
      ).toBeInTheDocument();
    });

    it("hides both the rail pill and settings dot when the release version is skipped", async () => {
      demoProvider.vaultUpdateSettings({ skippedUpdateVersion: "0.2.0" });
      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: SAMPLE_RELEASE,
      });

      renderWithQueryClient(<LeftRail />);

      await waitFor(() => {
        expect(
          screen.queryByTestId("rail-update-pill"),
        ).not.toBeInTheDocument();
        expect(
          screen.queryByTestId("rail-settings-update-dot"),
        ).not.toBeInTheDocument();
      });
    });
  });

  describe("SettingsView About & Updates tab", () => {
    it("toggles automatic update checks and handles up-to-date, update-available (with clear skip), and manual error states", async () => {
      const user = userEvent.setup();
      const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);

      useUiStore.getState().openSettings("updates");
      renderWithQueryClient(<SettingsView />);

      const updatesCard = await screen.findByTestId("settings-updates-card");
      expect(
        within(updatesCard).getByRole("heading", { name: "Locker" }),
      ).toBeInTheDocument();
      expect(
        await screen.findByTestId("settings-app-version-badge"),
      ).toHaveTextContent("v0.1.0 · macOS (Apple Silicon)");
      expect(screen.getByTestId("settings-last-checked")).toBeInTheDocument();

      // Toggle automatic update checks off -> persists to vault settings
      const autoCheckSwitch = screen.getByRole("switch", {
        name: /Check for updates automatically/i,
      });
      expect(autoCheckSwitch).toBeChecked();
      await user.click(autoCheckSwitch);
      await waitFor(() => {
        expect(demoProvider.vaultGetSettings().autoCheckUpdates).toBe(false);
      });
      expect(autoCheckSwitch).not.toBeChecked();

      // 1. Manual check -> up to date (even while auto-check is disabled)
      await user.click(
        screen.getByRole("button", { name: /Check for updates/i }),
      );
      expect(
        await screen.findByTestId("settings-update-up-to-date"),
      ).toHaveTextContent("Locker v0.1.0 is the latest release.");

      // 2. Manual check -> error surfaces Retry + Open GitHub Releases
      demoProvider.setDemoUpdateCheckResult({
        status: "error",
        currentVersion: "0.1.0",
        checkedAt: null,
        source: "none",
        release: null,
        error: "Could not reach github.com (offline).",
      });
      await user.click(
        screen.getByRole("button", { name: /Check for updates/i }),
      );
      const errBanner = await screen.findByTestId("settings-update-error");
      expect(errBanner).toHaveTextContent("Couldn't check for updates");
      expect(errBanner).toHaveTextContent(
        "Could not reach github.com (offline).",
      );
      await user.click(
        within(errBanner).getByRole("button", {
          name: /Open GitHub Releases/i,
        }),
      );
      expect(openSpy).toHaveBeenCalledWith(
        MAC_APP_INFO.releasesUrl,
        "_blank",
        "noopener,noreferrer",
      );

      // 3. Manual check -> update_available while skipped shows Skipped badge + Clear skip + View Update
      demoProvider.vaultUpdateSettings({ skippedUpdateVersion: "0.2.0" });
      demoProvider.setDemoUpdateCheckResult(makeUpdateAvailableResult());
      await user.click(
        within(errBanner).getByRole("button", { name: /Retry/i }),
      );

      const updateBanner = await screen.findByTestId(
        "settings-update-available-banner",
      );
      expect(updateBanner).toHaveTextContent("Locker v0.2.0 is available");
      expect(updateBanner).toHaveTextContent("Skipped");

      await user.click(
        within(updateBanner).getByRole("button", { name: /Clear skip/i }),
      );
      await waitFor(() => {
        expect(demoProvider.vaultGetSettings().skippedUpdateVersion).toBeNull();
      });

      const writeTextMock = vi.fn().mockResolvedValue(undefined);
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { writeText: writeTextMock },
      });

      await user.click(
        within(updateBanner).getByRole("button", {
          name: "Copy SHA-256 checksum",
        }),
      );
      expect(writeTextMock).toHaveBeenCalledWith(
        SAMPLE_RELEASE.recommendedAsset?.sha256,
      );

      await user.click(
        within(updateBanner).getByRole("button", {
          name: /View Update & Download/i,
        }),
      );
      expect(useUpdateStore.getState().modalOpen).toBe(true);

      // About card quick external links + collapsed secondary OS disclosure
      const aboutCard = screen.getByTestId("settings-about-card");
      await user.click(
        within(aboutCard).getByRole("button", { name: /Security Policy/i }),
      );
      expect(openSpy).toHaveBeenCalledWith(
        MAC_APP_INFO.securityPolicyUrl,
        "_blank",
        "noopener,noreferrer",
      );
      expect(
        within(aboutCard).getByTestId("update-guidance-macos"),
      ).toHaveAttribute("data-primary", "true");
      expect(
        within(aboutCard).queryByTestId("update-guidance-windows"),
      ).not.toBeInTheDocument();
      await user.click(
        within(aboutCard).getByRole("button", {
          name: /Other operating systems/i,
        }),
      );
      expect(
        within(aboutCard).getByTestId("update-guidance-windows"),
      ).toBeInTheDocument();
    });

    it("does not display a red error banner in Settings for a silent automatic check failure", async () => {
      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "error",
        error: "Offline on startup",
        lastCheckWasManual: false,
      });

      useUiStore.getState().openSettings("updates");
      renderWithQueryClient(<SettingsView />);

      expect(
        await screen.findByTestId("settings-updates-card"),
      ).toBeInTheDocument();
      await act(async () => {
        await Promise.resolve();
      });
      expect(
        screen.queryByTestId("settings-update-error"),
      ).not.toBeInTheDocument();
    });

    it("renders Pre-release badges in Settings and UpdateModal when release.isPrerelease is true", async () => {
      const prereleaseInfo: ReleaseInfo = {
        ...SAMPLE_RELEASE,
        version: "0.1.2",
        tagName: "v0.1.2",
        name: "Locker v0.1.2",
        isPrerelease: true,
      };

      useUpdateStore.setState({
        appInfo: MAC_APP_INFO,
        status: "update_available",
        release: prereleaseInfo,
        modalOpen: true,
      });
      useUiStore.getState().openSettings("updates");

      renderWithQueryClient(
        <>
          <SettingsView />
          <UpdateModal />
        </>,
      );

      expect(
        await screen.findByTestId("settings-update-prerelease-badge"),
      ).toHaveTextContent("Pre-release");
      expect(
        await screen.findByTestId("update-prerelease-badge"),
      ).toHaveTextContent("Pre-release");
    });

    it("aligns Settings and UpdateController copy for in-app install readiness when canAutoInstall is true", async () => {
      const mockedInvoke = vi.mocked(invoke);
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

      const baseSettings = {
        ...demoProvider.vaultGetSettings(),
        onboardingCompleted: true,
        autoCheckUpdates: true,
        lastSeenAppVersion: "0.1.0",
      };

      mockedInvoke.mockImplementation(async (cmd) => {
        if (cmd === IPC_COMMANDS.APP_GET_INFO) return MAC_APP_INFO;
        if (cmd === IPC_COMMANDS.APP_CHECK_FOR_UPDATES) {
          return makeUpdateAvailableResult({ release: AUTO_INSTALL_RELEASE });
        }
        return baseSettings;
      });

      const { Toaster } = await import("sonner");
      useUiStore.getState().openSettings("updates");

      renderWithQueryClient(
        <>
          <UpdateController
            settings={baseSettings}
            isLaunchAnimaticActive={false}
            startupDelayMs={10}
            allowAutoCheckInTest
          />
          <SettingsView />
          <Toaster />
        </>,
      );

      expect(
        await screen.findByText("A new release is ready to install."),
      ).toBeInTheDocument();

      const updateBanner = await screen.findByTestId(
        "settings-update-available-banner",
      );
      expect(
        within(updateBanner).getByRole("button", {
          name: /View Update & Install/i,
        }),
      ).toBeInTheDocument();

      const guidance = screen.getByTestId("unsigned-update-guidance");
      expect(guidance).toHaveTextContent(/No Gatekeeper warnings/i);
      expect(guidance).not.toHaveTextContent(/xattr -cr/i);
    });
  });
});
