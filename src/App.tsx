import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Toaster } from "sonner";
import { ipc, isTauriRuntime } from "./lib/ipc";
import {
  prefetchStartupData,
  prewarmHeavyChunks,
} from "./lib/startup-bootstrap";
import type { ThemePreference } from "./lib/types";
import {
  applyAccentToDocument,
  applyThemeToDocument,
  readStoredResolvedTheme,
  resolveEffectiveTheme,
  useUiStore,
} from "./stores/ui-store";
import { useSyncStore } from "./stores/sync-store";
import { OnboardingWizard } from "./components/onboarding/OnboardingWizard";
import { AppShell } from "./components/layout/AppShell";
import { LaunchAnimatic } from "./components/launch";
import { UpdateController } from "./components/updates";
import { Skeleton, TooltipProvider } from "./components/ui";

const THEME_PREFERENCE_STORAGE_KEY = "locker:theme";

function readStoredThemePreference(): ThemePreference | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage?.getItem(THEME_PREFERENCE_STORAGE_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") {
      return raw;
    }
  } catch {
    // Ignore storage access errors in restricted contexts
  }
  return null;
}

function writeStoredThemePreference(theme: ThemePreference): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage?.setItem(THEME_PREFERENCE_STORAGE_KEY, theme);
  } catch {
    // Ignore storage access errors in restricted contexts
  }
}

export interface AppProps {
  enableLaunchAnimation?: boolean;
}

export function App({ enableLaunchAnimation }: AppProps = {}) {
  const queryClient = useQueryClient();
  const theme = useUiStore((s) => s.theme);
  const accentPreset = useUiStore((s) => s.accentPreset);
  const setTheme = useUiStore((s) => s.setTheme);
  const setTermDisplayStyle = useUiStore((s) => s.setTermDisplayStyle);
  const launchReplayCounter = useUiStore((s) => s.launchReplayCounter);
  const setLaunchFlightPending = useUiStore((s) => s.setLaunchFlightPending);
  const initListeners = useSyncStore((s) => s.initListeners);

  const [startupPrefetchDone, setStartupPrefetchDone] = useState(false);
  const [showLaunchAnimatic, setShowLaunchAnimatic] = useState<boolean>(() => {
    if (enableLaunchAnimation !== undefined) {
      return enableLaunchAnimation;
    }
    return (
      import.meta.env.MODE !== "test" &&
      useUiStore.getState().launchAnimationEnabled
    );
  });
  const [flightLanded, setFlightLanded] = useState(false);

  const prevReplayCounterRef = useRef(launchReplayCounter);
  const lastSyncedSettingsThemeRef = useRef<ThemePreference | undefined>(
    undefined,
  );
  const hasHydratedThemeRef = useRef(false);

  const {
    data: settings,
    isLoading: settingsLoading,
    refetch: refetchSettings,
  } = useQuery({
    queryKey: ["vault-settings"],
    queryFn: () => ipc.vaultGetSettings(),
  });

  const { data: auth, isLoading: authLoading } = useQuery({
    queryKey: ["auth-status"],
    queryFn: () => ipc.authGetStatus(),
  });

  // Kick off parallel workspace data & font prefetch immediately on boot
  useEffect(() => {
    let active = true;
    void prefetchStartupData(queryClient).finally(() => {
      if (active) {
        setStartupPrefetchDone(true);
      }
    });
    return () => {
      active = false;
    };
  }, [queryClient]);

  // Apply the persisted accent preset to <html data-accent> on boot
  useEffect(() => {
    applyAccentToDocument(useUiStore.getState().accentPreset);
  }, []);

  // Sync saved theme preference into DOM when settings load/update.
  // In standalone browser mode (non-Tauri), preserve a user-selected `locker:theme`
  // from localStorage across page reloads instead of letting a fresh default
  // `"system"` from the in-memory demo provider overwrite it.
  useEffect(() => {
    const browserMode = !isTauriRuntime();
    const storedBrowserTheme = browserMode ? readStoredThemePreference() : null;

    if (settings?.theme) {
      const isInitialHydration = !hasHydratedThemeRef.current;
      hasHydratedThemeRef.current = true;
      lastSyncedSettingsThemeRef.current = settings.theme;

      if (
        isInitialHydration &&
        browserMode &&
        settings.theme === "system" &&
        storedBrowserTheme &&
        storedBrowserTheme !== "system"
      ) {
        setTheme(storedBrowserTheme);
      } else {
        setTheme(settings.theme);
        if (
          browserMode &&
          (!isInitialHydration || settings.theme !== "system")
        ) {
          writeStoredThemePreference(settings.theme);
        }
      }
    } else if (browserMode && storedBrowserTheme) {
      if (useUiStore.getState().theme !== storedBrowserTheme) {
        setTheme(storedBrowserTheme);
      } else {
        applyThemeToDocument(storedBrowserTheme);
      }
    } else {
      applyThemeToDocument(useUiStore.getState().theme);
    }
  }, [settings?.theme, setTheme]);

  // Sync saved term display style into UI store when settings load/update
  useEffect(() => {
    if (settings?.termDisplayStyle) {
      setTermDisplayStyle(settings.termDisplayStyle);
    }
  }, [settings?.termDisplayStyle, setTermDisplayStyle]);

  // Re-open the launch animatic whenever Settings -> Replay increments the counter
  useEffect(() => {
    if (
      launchReplayCounter > 0 &&
      launchReplayCounter !== prevReplayCounterRef.current
    ) {
      prevReplayCounterRef.current = launchReplayCounter;
      setFlightLanded(false);
      setLaunchFlightPending(true);
      setShowLaunchAnimatic(true);
    } else {
      prevReplayCounterRef.current = launchReplayCounter;
    }
  }, [launchReplayCounter, setLaunchFlightPending]);

  const flightPending = showLaunchAnimatic && !flightLanded;

  useEffect(() => {
    setLaunchFlightPending(flightPending);
  }, [flightPending, setLaunchFlightPending]);

  useEffect(() => {
    return () => {
      useUiStore.getState().setLaunchFlightPending(false);
    };
  }, []);

  // React to OS dark-mode changes when theme === "system"
  useEffect(() => {
    if (
      typeof window === "undefined" ||
      typeof window.matchMedia !== "function"
    ) {
      return;
    }
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const handleChange = () => {
      if (useUiStore.getState().theme === "system") {
        applyThemeToDocument("system");
      }
    };
    mq.addEventListener?.("change", handleChange);
    return () => mq.removeEventListener?.("change", handleChange);
  }, []);

  // Subscribe to Tauri sync events once on mount
  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let mounted = true;
    void initListeners((reason) => {
      void queryClient.invalidateQueries({ queryKey: ["dashboard"] });
      void queryClient.invalidateQueries({ queryKey: ["courses"] });
      void queryClient.invalidateQueries({ queryKey: ["course-overview"] });
      void queryClient.invalidateQueries({ queryKey: ["auth-accounts"] });
      void queryClient.invalidateQueries({ queryKey: ["auth-status"] });

      if (reason !== "course_updated") {
        void queryClient.invalidateQueries({ queryKey: ["external-accounts"] });
        void queryClient.invalidateQueries({
          queryKey: ["external-course-links"],
        });
        void queryClient.invalidateQueries({
          queryKey: ["course-assignments"],
        });
        void queryClient.invalidateQueries({ queryKey: ["assignment-detail"] });
        void queryClient.invalidateQueries({
          queryKey: ["course-external-submissions"],
        });
        void queryClient.invalidateQueries({ queryKey: ["global-my-work"] });
        void queryClient.invalidateQueries({
          queryKey: ["global-my-work-all"],
        });
        void queryClient.invalidateQueries({ queryKey: ["course-posts"] });
        void queryClient.invalidateQueries({ queryKey: ["post-detail"] });
        void queryClient.invalidateQueries({ queryKey: ["course-library"] });
      }
    }).then((unlisten) => {
      if (mounted) {
        cleanup = unlisten;
      } else {
        unlisten();
      }
    });
    return () => {
      mounted = false;
      cleanup?.();
    };
  }, [initListeners, queryClient]);

  const coreQueriesLoaded = !settingsLoading && !authLoading;
  const bootReady = coreQueriesLoaded && startupPrefetchDone;

  useEffect(() => {
    if (!showLaunchAnimatic && bootReady) {
      prewarmHeavyChunks();
    }
  }, [showLaunchAnimatic, bootReady]);

  const handleLaunchFlightLanded = useCallback(() => {
    setFlightLanded(true);
    setLaunchFlightPending(false);
  }, [setLaunchFlightPending]);

  const handleLaunchComplete = useCallback(() => {
    setFlightLanded(false);
    setLaunchFlightPending(false);
    setShowLaunchAnimatic(false);
    prewarmHeavyChunks();
  }, [setLaunchFlightPending]);

  const storedBrowserTheme = !isTauriRuntime()
    ? readStoredThemePreference()
    : null;
  const resolvedIncomingTheme: ThemePreference | undefined =
    settings?.theme === "system" &&
    !hasHydratedThemeRef.current &&
    storedBrowserTheme &&
    storedBrowserTheme !== "system"
      ? storedBrowserTheme
      : settings?.theme;
  const effectiveSourceTheme =
    resolvedIncomingTheme &&
    settings?.theme !== lastSyncedSettingsThemeRef.current
      ? resolvedIncomingTheme
      : theme;
  const effectiveTheme =
    settingsLoading && theme === "system"
      ? storedBrowserTheme
        ? resolveEffectiveTheme(storedBrowserTheme)
        : (readStoredResolvedTheme() ?? resolveEffectiveTheme(theme))
      : resolveEffectiveTheme(effectiveSourceTheme);
  const destinationKind: "app" | "onboarding" = settings?.onboardingCompleted
    ? "app"
    : "onboarding";

  return (
    <TooltipProvider delayDuration={250}>
      {settingsLoading || authLoading ? (
        !showLaunchAnimatic ? (
          <div className="h-screen w-screen flex items-center justify-center bg-background p-8">
            <div className="w-full max-w-sm space-y-3">
              <Skeleton className="h-6 w-32" />
              <Skeleton className="h-24 w-full" />
            </div>
          </div>
        ) : null
      ) : (
        <div
          className="h-screen w-screen"
          data-launch-flight-pending={flightPending ? "true" : undefined}
          aria-hidden={showLaunchAnimatic || undefined}
          inert={showLaunchAnimatic || undefined}
        >
          {!settings?.onboardingCompleted ? (
            <OnboardingWizard
              initialSettings={settings}
              initialAuth={auth}
              onComplete={() => {
                void queryClient.invalidateQueries();
                void refetchSettings();
              }}
            />
          ) : (
            <AppShell />
          )}
        </div>
      )}
      {showLaunchAnimatic && (
        <LaunchAnimatic
          key={launchReplayCounter}
          bootReady={bootReady}
          destinationTheme={effectiveTheme}
          accentPreset={accentPreset}
          destinationKind={destinationKind}
          onFlightLanded={handleLaunchFlightLanded}
          onComplete={handleLaunchComplete}
        />
      )}
      <UpdateController
        settings={settings}
        isLaunchAnimaticActive={showLaunchAnimatic}
      />
      <Toaster
        position="bottom-right"
        theme={effectiveTheme}
        closeButton
        toastOptions={{
          classNames: {
            toast:
              "bg-popover text-popover-foreground border border-border shadow-md text-xs font-sans flex-wrap",
            content: "min-w-[180px] flex-1",
            description: "text-muted-foreground text-xs",
          },
        }}
      />
    </TooltipProvider>
  );
}

export default App;
