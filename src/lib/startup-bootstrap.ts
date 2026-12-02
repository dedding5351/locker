import type { QueryClient } from "@tanstack/react-query";
import { ipc } from "./ipc";

const STARTUP_PREFETCH_STALE_TIME_MS = 10_000;

type IdleWindow = Window & {
  requestIdleCallback?: (
    callback: () => void,
    options?: { timeout?: number },
  ) => number;
};

let heavyChunksPrewarmed = false;

function waitForDocumentFonts(): Promise<unknown> {
  if (typeof document === "undefined") {
    return Promise.resolve();
  }
  const fonts = (
    document as Document & { fonts?: { ready?: Promise<unknown> } }
  ).fonts;
  if (!fonts?.ready || typeof fonts.ready.then !== "function") {
    return Promise.resolve();
  }
  return fonts.ready;
}

/**
 * Prefetches initial workspace queries and awaits locally bundled fonts in
 * parallel while the launch animatic plays, ensuring zero post-splash skeleton
 * flash when the workspace hands off.
 */
export async function prefetchStartupData(
  queryClient: QueryClient,
): Promise<void> {
  await Promise.allSettled([
    queryClient.prefetchQuery({
      queryKey: ["vault-settings"],
      queryFn: () => ipc.vaultGetSettings(),
      staleTime: STARTUP_PREFETCH_STALE_TIME_MS,
    }),
    queryClient.prefetchQuery({
      queryKey: ["auth-status"],
      queryFn: () => ipc.authGetStatus(),
      staleTime: STARTUP_PREFETCH_STALE_TIME_MS,
    }),
    queryClient.prefetchQuery({
      queryKey: ["dashboard"],
      queryFn: () => ipc.libraryGetDashboard(),
      staleTime: STARTUP_PREFETCH_STALE_TIME_MS,
    }),
    queryClient.prefetchQuery({
      queryKey: ["courses"],
      queryFn: () => ipc.libraryListCourses(),
      staleTime: STARTUP_PREFETCH_STALE_TIME_MS,
    }),
    queryClient.prefetchQuery({
      queryKey: ["auth-accounts"],
      queryFn: () => ipc.authListAccounts(),
      staleTime: STARTUP_PREFETCH_STALE_TIME_MS,
    }),
    waitForDocumentFonts(),
  ]);
}

/**
 * Schedules a low-priority idle preload of heavy reader chunks (pdfjs-dist)
 * once the launch animatic finishes. Guarded to never run under Vitest or SSR.
 */
export function prewarmHeavyChunks(): void {
  if (heavyChunksPrewarmed) return;
  if (import.meta.env.MODE === "test") return;
  if (typeof window === "undefined") return;

  heavyChunksPrewarmed = true;

  const preload = () => {
    void import("pdfjs-dist").catch(() => {
      // Best-effort idle preload; PdfReader still imports pdfjs-dist on demand.
    });
  };

  try {
    const idleWindow = window as IdleWindow;
    if (typeof idleWindow.requestIdleCallback === "function") {
      idleWindow.requestIdleCallback(preload, { timeout: 2500 });
    } else {
      window.setTimeout(preload, 400);
    }
  } catch {
    // Ignore scheduling failures in restricted browser/test environments.
  }
}
