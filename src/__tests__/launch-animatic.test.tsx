import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { LaunchAnimatic } from "../components/launch";
import { SettingsView } from "../components/settings/SettingsView";
import { demoProvider } from "../lib/demo-provider";
import { ipc } from "../lib/ipc";
import {
  readStoredLaunchAnimationEnabled,
  useUiStore,
} from "../stores/ui-store";
import { useSyncStore } from "../stores/sync-store";
import { renderWithQueryClient } from "./test-utils";

const originalMatchMedia = window.matchMedia;

function mockMatchMedia(matchesMap: Record<string, boolean>) {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    configurable: true,
    value: (query: string) => ({
      matches: Boolean(matchesMap[query]),
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }),
  });
}

describe("LaunchAnimatic & startup integration", () => {
  beforeEach(() => {
    window.localStorage.clear();
    demoProvider.reset();
    useUiStore.getState().reset();
    useSyncStore.getState().reset();
    document.documentElement.classList.remove("dark");
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.accent;
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      configurable: true,
      value: originalMatchMedia,
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      configurable: true,
      value: originalMatchMedia,
    });
  });

  describe("<LaunchAnimatic> component", () => {
    it("renders the accessible 7-beat SVG scene on a gallery-white surface even in Dark Mode and exposes Signature + Plus Jakarta Sans layers", () => {
      vi.useFakeTimers();
      const onComplete = vi.fn();

      render(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="dark"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
        />,
      );

      const overlay = screen.getByRole("status", { name: "Opening Locker" });
      expect(overlay).toBeInTheDocument();
      expect(overlay).toHaveAttribute("aria-live", "polite");
      expect(overlay).toHaveAttribute("data-testid", "launch-animatic");
      expect(overlay).toHaveAttribute("data-destination-theme", "dark");
      expect(overlay).toHaveAttribute("data-beat", "1");
      expect(overlay).toHaveAttribute("data-reduced-motion", "false");

      // Cold open MUST start on gallery-white (#f7f8fb) inside a 100% opaque backdrop shell
      const backdropShell = screen.getByTestId("launch-backdrop-shell");
      const lightBackdrop = screen.getByTestId("launch-backdrop-light");
      const darkBackdrop = screen.getByTestId("launch-backdrop-dark");
      expect(backdropShell).toHaveClass("launch-animatic-backdrop-shell");
      expect(backdropShell).toContainElement(lightBackdrop);
      expect(backdropShell).toContainElement(darkBackdrop);
      expect(lightBackdrop).toHaveClass("launch-animatic-backdrop-light");
      expect(darkBackdrop).toHaveClass("launch-animatic-backdrop-dark");
      expect(Number(backdropShell.style.opacity)).toBe(1);
      expect(Number(lightBackdrop.style.opacity)).toBe(1);
      expect(Number(darkBackdrop.style.opacity)).toBe(0);

      // 7-beat SVG stage and Beat 6 calligraphic Signature + Plus Jakarta Sans layers exist
      const svg = screen.getByTestId("launch-animatic-svg");
      expect(svg).toHaveAttribute("viewBox", "0 0 960 560");
      expect(svg.querySelector("clipPath")).toBeNull();

      const signatureLayer = screen.getByTestId("launch-wordmark-signature");
      expect(
        signatureLayer.querySelectorAll("path").length,
      ).toBeGreaterThanOrEqual(3);

      const typesetLayer = screen.getByTestId("launch-wordmark-typeset");
      const typesetText = typesetLayer.querySelector(
        ".launch-animatic-wordmark-text",
      );
      const typesetLetters = typesetLayer.querySelectorAll(
        ".launch-animatic-wordmark-letter",
      );
      expect(typesetText).not.toBeNull();
      expect(typesetText).toHaveTextContent("Locker");
      expect(typesetLetters).toHaveLength(6);

      // Advance into Beat 6 Signature breathing hold (~4900ms): Dark Mode backdrop settled, Signature fully legible
      act(() => {
        vi.advanceTimersByTime(4900);
      });
      expect(overlay).toHaveAttribute("data-beat", "6");
      expect(Number(backdropShell.style.opacity)).toBe(1);
      expect(Number(lightBackdrop.style.opacity)).toBe(1);
      expect(Number(darkBackdrop.style.opacity)).toBe(1);
      expect(Number(signatureLayer.getAttribute("opacity"))).toBeGreaterThan(
        0.9,
      );
      expect(
        Number(signatureLayer.querySelector("path")?.getAttribute("opacity")),
      ).toBeGreaterThan(0.9);
      expect(Number(typesetLayer.style.opacity)).toBe(0);
      expect(typesetLayer).toHaveAttribute("data-resolved", "false");

      // Advance into Beat 6 resolved lockup (~6150ms): Plus Jakarta Sans wordmark is cleanly revealed
      act(() => {
        vi.advanceTimersByTime(1250);
      });
      expect(overlay).toHaveAttribute("data-beat", "6");
      expect(Number(typesetLayer.style.opacity)).toBe(1);
      expect(typesetLayer).toHaveAttribute("data-resolved", "true");
      typesetLetters.forEach((letter) => {
        expect(Number((letter as HTMLElement).style.opacity)).toBe(1);
      });
      expect(Number(signatureLayer.getAttribute("opacity"))).toBe(0);
      expect(
        Number(signatureLayer.querySelector("path")?.getAttribute("opacity")),
      ).toBe(0);
    });

    it("keeps launch-backdrop-shell and launch-backdrop-light strictly opaque (opacity: 1) during Dark Mode Beat 6 mid-transition and signature write to prevent app bleed-through", () => {
      vi.useFakeTimers();
      const onComplete = vi.fn();

      render(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="dark"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
        />,
      );

      const backdropShell = screen.getByTestId("launch-backdrop-shell");
      const lightBackdrop = screen.getByTestId("launch-backdrop-light");
      const darkBackdrop = screen.getByTestId("launch-backdrop-dark");

      // Dark Mode Beat 6 backdrop transition midpoint (~3720ms): dark layer partially faded in,
      // yet unified shell and underlying light layer MUST remain strictly opacity: 1 (zero bleed-through!)
      act(() => {
        vi.advanceTimersByTime(3720);
      });
      expect(Number(backdropShell.style.opacity)).toBe(1);
      expect(Number(lightBackdrop.style.opacity)).toBe(1);
      expect(Number(darkBackdrop.style.opacity)).toBeGreaterThan(0.1);
      expect(Number(darkBackdrop.style.opacity)).toBeLessThan(0.95);

      // While signature is actively writing (~4100ms): dark layer settled at 1, shell & light strictly 1
      act(() => {
        vi.advanceTimersByTime(380);
      });
      expect(Number(backdropShell.style.opacity)).toBe(1);
      expect(Number(lightBackdrop.style.opacity)).toBe(1);
      expect(Number(darkBackdrop.style.opacity)).toBe(1);

      // Mid-dissolve (~5600ms): still 100% opaque throughout Beat 6
      act(() => {
        vi.advanceTimersByTime(1500);
      });
      expect(Number(backdropShell.style.opacity)).toBe(1);
      expect(Number(lightBackdrop.style.opacity)).toBe(1);
      expect(Number(darkBackdrop.style.opacity)).toBe(1);

      // Beat 7 reveal (~6720ms): ONLY the unified backdrop shell fades out over the live app
      act(() => {
        vi.advanceTimersByTime(1120);
      });
      expect(Number(backdropShell.style.opacity)).toBeLessThan(1);
      expect(Number(lightBackdrop.style.opacity)).toBe(1);
      expect(Number(darkBackdrop.style.opacity)).toBe(1);
    });

    it("does NOT dismiss on click, Escape, or Space while bootReady is false, then skips cleanly once bootReady becomes true", () => {
      vi.useFakeTimers();
      const onComplete = vi.fn();
      const onFlightLanded = vi.fn();

      const { rerender } = render(
        <LaunchAnimatic
          bootReady={false}
          destinationTheme="light"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
          onFlightLanded={onFlightLanded}
        />,
      );

      const overlay = screen.getByTestId("launch-animatic");

      // Attempt click, Escape, and Space while bootReady={false}
      fireEvent.click(overlay);
      fireEvent.keyDown(window, { key: "Escape" });
      fireEvent.keyDown(window, { key: " " });

      act(() => {
        vi.advanceTimersByTime(600);
      });
      expect(onComplete).not.toHaveBeenCalled();
      expect(onFlightLanded).not.toHaveBeenCalled();

      // Flip bootReady -> true, then click overlay to dismiss
      rerender(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="light"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
          onFlightLanded={onFlightLanded}
        />,
      );

      fireEvent.click(overlay);
      act(() => {
        vi.advanceTimersByTime(260);
      });

      expect(onFlightLanded).toHaveBeenCalledTimes(1);
      expect(onComplete).toHaveBeenCalledTimes(1);
    });

    it("invokes onComplete cleanly on Escape and Space once bootReady is true", () => {
      vi.useFakeTimers();

      // Escape key skip
      const onCompleteEsc = vi.fn();
      const { unmount } = render(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="light"
          accentPreset="indigo"
          destinationKind="app"
          onComplete={onCompleteEsc}
        />,
      );

      fireEvent.keyDown(window, { key: "Escape" });
      act(() => {
        vi.advanceTimersByTime(260);
      });
      expect(onCompleteEsc).toHaveBeenCalledTimes(1);
      unmount();

      // Space key skip
      const onCompleteSpace = vi.fn();
      render(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="dark"
          accentPreset="forest"
          destinationKind="onboarding"
          onComplete={onCompleteSpace}
        />,
      );

      fireEvent.keyDown(window, { key: " " });
      act(() => {
        vi.advanceTimersByTime(260);
      });
      expect(onCompleteSpace).toHaveBeenCalledTimes(1);
    });

    it("pauses gently at Beat 6 with boot status when bootReady is still false, then completes Beat 7 once ready", () => {
      vi.useFakeTimers();
      const onComplete = vi.fn();
      const onFlightLanded = vi.fn();

      const { rerender } = render(
        <LaunchAnimatic
          bootReady={false}
          destinationTheme="light"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
          onFlightLanded={onFlightLanded}
        />,
      );

      // Advance past Beat 6 end (6380ms) while bootReady is still false
      act(() => {
        vi.advanceTimersByTime(6600);
      });

      const typesetLayer = screen.getByTestId("launch-wordmark-typeset");
      expect(Number(typesetLayer.style.opacity)).toBe(1);
      expect(typesetLayer).toHaveAttribute("data-resolved", "true");
      expect(screen.getByTestId("launch-flight-proxy").style.visibility).toBe(
        "hidden",
      );
      expect(screen.getByTestId("launch-boot-status")).toHaveTextContent(
        "Opening local vault...",
      );
      expect(
        Number(screen.getByTestId("launch-boot-status").style.opacity),
      ).toBeGreaterThan(0);
      expect(onComplete).not.toHaveBeenCalled();
      expect(onFlightLanded).not.toHaveBeenCalled();

      // Flip bootReady -> true and advance through Beat 7 (580ms)
      rerender(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="light"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
          onFlightLanded={onFlightLanded}
        />,
      );

      act(() => {
        vi.advanceTimersByTime(720);
      });

      expect(onFlightLanded).toHaveBeenCalledTimes(1);
      expect(onComplete).toHaveBeenCalledTimes(1);
    });

    it("resolves briskly under prefers-reduced-motion: reduce without waiting for the full 6.3s+ timeline", () => {
      vi.useFakeTimers();
      mockMatchMedia({ "(prefers-reduced-motion: reduce)": true });

      const onComplete = vi.fn();
      const onFlightLanded = vi.fn();

      render(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="dark"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
          onFlightLanded={onFlightLanded}
        />,
      );

      const overlay = screen.getByTestId("launch-animatic");
      expect(overlay).toHaveAttribute("data-reduced-motion", "true");
      expect(overlay).toHaveAttribute("data-beat", "6");

      // Resolved lockup is immediately displayed without running Beats 1-5
      const typesetLayer = screen.getByTestId("launch-wordmark-typeset");
      expect(Number(typesetLayer.style.opacity)).toBe(1);
      expect(typesetLayer).toHaveAttribute("data-resolved", "true");
      typesetLayer
        .querySelectorAll(".launch-animatic-wordmark-letter")
        .forEach((letter) => {
          expect(Number((letter as HTMLElement).style.opacity)).toBe(1);
        });

      // Resolves well under 1s (120ms hold + 180ms fade = ~300ms)
      act(() => {
        vi.advanceTimersByTime(500);
      });

      expect(onFlightLanded).toHaveBeenCalledTimes(1);
      expect(onComplete).toHaveBeenCalledTimes(1);
    });

    it("holds on boot status under prefers-reduced-motion: reduce until bootReady flips true", () => {
      vi.useFakeTimers();
      mockMatchMedia({ "(prefers-reduced-motion: reduce)": true });

      const onComplete = vi.fn();

      const { rerender } = render(
        <LaunchAnimatic
          bootReady={false}
          destinationTheme="light"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
        />,
      );

      act(() => {
        vi.advanceTimersByTime(500);
      });

      expect(onComplete).not.toHaveBeenCalled();
      expect(
        Number(screen.getByTestId("launch-boot-status").style.opacity),
      ).toBeGreaterThan(0);

      rerender(
        <LaunchAnimatic
          bootReady={true}
          destinationTheme="light"
          accentPreset="cobalt"
          destinationKind="app"
          onComplete={onComplete}
        />,
      );

      act(() => {
        vi.advanceTimersByTime(500);
      });

      expect(onComplete).toHaveBeenCalledTimes(1);
    });
  });

  describe("<App> startup hydration, launch handoff & Vitest auto-bypass", () => {
    it("displays launch animatic on <App enableLaunchAnimation />, prefetches all 5 startup queries, and hands off cleanly to the hydrated workspace", async () => {
      demoProvider.reset({ seeded: true });

      const vaultSpy = vi.spyOn(ipc, "vaultGetSettings");
      const authStatusSpy = vi.spyOn(ipc, "authGetStatus");
      const dashboardSpy = vi.spyOn(ipc, "libraryGetDashboard");
      const coursesSpy = vi.spyOn(ipc, "libraryListCourses");
      const accountsSpy = vi.spyOn(ipc, "authListAccounts");

      const { queryClient } = renderWithQueryClient(
        <App enableLaunchAnimation />,
      );

      // Launch animatic is shown immediately on boot
      const overlay = screen.getByTestId("launch-animatic");
      expect(overlay).toBeInTheDocument();

      // Parallel startup prefetch populates all 5 core queries in queryClient
      await waitFor(() => {
        expect(vaultSpy).toHaveBeenCalled();
        expect(authStatusSpy).toHaveBeenCalled();
        expect(dashboardSpy).toHaveBeenCalled();
        expect(coursesSpy).toHaveBeenCalled();
        expect(accountsSpy).toHaveBeenCalled();

        expect(queryClient.getQueryData(["vault-settings"])).toBeDefined();
        expect(queryClient.getQueryData(["auth-status"])).toBeDefined();
        expect(queryClient.getQueryData(["dashboard"])).toBeDefined();
        expect(queryClient.getQueryData(["courses"])).toBeDefined();
        expect(queryClient.getQueryData(["auth-accounts"])).toBeDefined();
      });

      // Underlying workspace is already hydrated beneath the overlay with sidebar flight target
      await waitFor(() => {
        expect(
          document.querySelector('[data-launch-flight-pending="true"]'),
        ).not.toBeNull();
        expect(
          document.querySelector('[data-launch-brand-target="sidebar"]'),
        ).not.toBeNull();
      });

      // Click overlay once bootReady is true to skip cleanly into the workspace
      fireEvent.click(overlay);

      await waitFor(() => {
        expect(screen.queryByTestId("launch-animatic")).not.toBeInTheDocument();
      });

      expect(useUiStore.getState().launchFlightPending).toBe(false);
      expect(
        document.querySelector('[data-launch-flight-pending="true"]'),
      ).toBeNull();
      expect(await screen.findByText("Your Vault")).toBeInTheDocument();
      expect(
        (await screen.findAllByText("Intro to Systems")).length,
      ).toBeGreaterThanOrEqual(1);
    });

    it("bypasses the launch animatic automatically for default <App /> in Vitest so existing tests stay instant", async () => {
      demoProvider.reset({ seeded: true });
      expect(useUiStore.getState().launchAnimationEnabled).toBe(true);

      renderWithQueryClient(<App />);

      expect(screen.queryByTestId("launch-animatic")).not.toBeInTheDocument();
      expect(await screen.findByText("Your Vault")).toBeInTheDocument();
      expect(screen.queryByTestId("launch-animatic")).not.toBeInTheDocument();
    });
  });

  describe("Settings -> Appearance launch animation controls", () => {
    it("renders the startup toggle (persisted to ui-store and localStorage) and Replay button", async () => {
      demoProvider.reset({ seeded: true });
      const user = userEvent.setup();

      renderWithQueryClient(<SettingsView />);

      await user.click(await screen.findByRole("tab", { name: "Appearance" }));

      expect(
        await screen.findByTestId("settings-launch-animation-card"),
      ).toBeInTheDocument();

      const startupSwitch = screen.getByRole("switch", {
        name: /Play launch animation on startup/i,
      });
      expect(startupSwitch).toHaveAttribute("aria-checked", "true");
      expect(useUiStore.getState().launchAnimationEnabled).toBe(true);

      // Toggle OFF -> persists to ui-store and localStorage
      await user.click(startupSwitch);
      expect(startupSwitch).toHaveAttribute("aria-checked", "false");
      expect(useUiStore.getState().launchAnimationEnabled).toBe(false);
      expect(
        window.localStorage.getItem("locker:launch-animation-enabled"),
      ).toBe("false");
      expect(readStoredLaunchAnimationEnabled()).toBe(false);

      // Toggle back ON -> persists "true"
      await user.click(startupSwitch);
      expect(startupSwitch).toHaveAttribute("aria-checked", "true");
      expect(useUiStore.getState().launchAnimationEnabled).toBe(true);
      expect(
        window.localStorage.getItem("locker:launch-animation-enabled"),
      ).toBe("true");
      expect(readStoredLaunchAnimationEnabled()).toBe(true);

      // Replay button invokes triggerLaunchReplay()
      const replayButton = screen.getByRole("button", {
        name: /Replay launch animation/i,
      });
      expect(useUiStore.getState().launchReplayCounter).toBe(0);

      await user.click(replayButton);
      expect(useUiStore.getState().launchReplayCounter).toBe(1);

      await user.click(replayButton);
      expect(useUiStore.getState().launchReplayCounter).toBe(2);
    });

    it("replays the live LaunchAnimatic overlay from Settings -> Appearance inside <App />", async () => {
      demoProvider.reset({ seeded: true });
      const user = userEvent.setup();

      renderWithQueryClient(<App />);
      expect(await screen.findByText("Your Vault")).toBeInTheDocument();
      expect(screen.queryByTestId("launch-animatic")).not.toBeInTheDocument();

      // Open Settings -> Appearance and click Replay
      act(() => {
        useUiStore.getState().openSettings("appearance");
      });

      const replayButton = await screen.findByRole("button", {
        name: /Replay launch animation/i,
      });
      await user.click(replayButton);

      // Launch animatic re-mounts over the hydrated workspace
      expect(await screen.findByTestId("launch-animatic")).toBeInTheDocument();

      // Pressing Escape dismisses replay cleanly back to Settings
      fireEvent.keyDown(window, { key: "Escape" });

      await waitFor(() => {
        expect(screen.queryByTestId("launch-animatic")).not.toBeInTheDocument();
      });
      expect(
        screen.getByTestId("settings-launch-animation-card"),
      ).toBeInTheDocument();
    });
  });
});
