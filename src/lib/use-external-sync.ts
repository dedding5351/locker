import { useCallback, useMemo, useState } from "react";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { ipc, normalizeIpcError } from "./ipc";
import type {
  ExternalAccount,
  ExternalCourseLink,
  ExternalSyncRunSnapshot,
} from "./types";
import { getPlatformInfo } from "./external-platforms";
import { useSyncStore } from "../stores/sync-store";
import { useUiStore } from "../stores/ui-store";

export function isExternalAccountActive(account: ExternalAccount): boolean {
  return !account.isDisconnected && !account.sessionExpired;
}

export function getExternalPlatformLabel(
  platform: string | null | undefined,
  accountName?: string | null,
): string {
  if (accountName?.trim()) return accountName.trim();
  if (!platform) return "External Platforms";
  return getPlatformInfo(platform).label;
}

export function getExternalSyncProgressPercent(
  snapshot: ExternalSyncRunSnapshot,
): number {
  if (snapshot.status === "completed") return 100;
  if (snapshot.itemsTotal > 0) {
    return Math.min(
      100,
      Math.round((snapshot.itemsDone / snapshot.itemsTotal) * 100),
    );
  }
  if (snapshot.coursesTotal > 0) {
    return Math.min(
      100,
      Math.round((snapshot.coursesDone / snapshot.coursesTotal) * 100),
    );
  }
  return snapshot.status === "running" ? 14 : 0;
}

export function useExternalAccounts(enabled = true) {
  return useQuery({
    queryKey: ["external-accounts"],
    enabled,
    queryFn: () => ipc.connectorListAccounts(),
  });
}

export function useExternalLinksForAccounts(
  accounts: ExternalAccount[],
  enabled = true,
) {
  const activeAccounts = useMemo(
    () => accounts.filter(isExternalAccountActive),
    [accounts],
  );

  const linkQueries = useQueries({
    queries: activeAccounts.map((acct) => ({
      queryKey: ["external-course-links", acct.id] as const,
      enabled: enabled && Boolean(acct.id),
      queryFn: () => ipc.connectorFetchRemoteCourses(acct.id),
      staleTime: 5 * 60_000,
    })),
  });

  const linksByAccount = useMemo(() => {
    const map = new Map<string, ExternalCourseLink[]>();
    activeAccounts.forEach((acct, idx) => {
      const data = linkQueries[idx]?.data;
      if (data) {
        map.set(acct.id, data);
      }
    });
    return map;
  }, [activeAccounts, linkQueries]);

  const allLinks = useMemo(() => {
    const combined: ExternalCourseLink[] = [];
    for (const links of linksByAccount.values()) {
      combined.push(...links);
    }
    return combined;
  }, [linksByAccount]);

  const isLoading = linkQueries.some((q) => q.isLoading);

  return {
    activeAccounts,
    linksByAccount,
    allLinks,
    isLoading,
  };
}

export function useExternalSyncActions() {
  const externalSnapshot = useSyncStore((s) => s.externalSnapshot);
  const setExternalSnapshot = useSyncStore((s) => s.setExternalSnapshot);
  const showToast = useUiStore((s) => s.showToast);
  const queryClient = useQueryClient();

  const [starting, setStarting] = useState(false);
  const [cancelling, setCancelling] = useState(false);

  const isExternalRunning = externalSnapshot.status === "running";

  const startExternalSync = useCallback(
    async (
      params?: { accountId?: string; courseId?: number },
      label?: string,
    ): Promise<ExternalSyncRunSnapshot | null> => {
      setStarting(true);
      try {
        const snap = await ipc.connectorSyncStart(params);
        setExternalSnapshot(snap);
        void queryClient.invalidateQueries({ queryKey: ["external-accounts"] });
        const displayLabel =
          label?.trim() ||
          snap.accountName ||
          (snap.platform
            ? getPlatformInfo(snap.platform).label
            : "external platforms");
        showToast(
          `Syncing ${displayLabel} in the background — track progress in Sync Center`,
          "info",
        );
        return snap;
      } catch (err) {
        showToast(normalizeIpcError(err).message, "error");
        return null;
      } finally {
        setStarting(false);
      }
    },
    [queryClient, setExternalSnapshot, showToast],
  );

  const cancelExternalSync = useCallback(async () => {
    setCancelling(true);
    try {
      const snap = await ipc.connectorSyncCancel();
      setExternalSnapshot(snap);
      showToast("External sync cancelled.", "info");
      return snap;
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
      return null;
    } finally {
      setCancelling(false);
    }
  }, [setExternalSnapshot, showToast]);

  return {
    externalSnapshot,
    isExternalRunning,
    starting,
    cancelling,
    startExternalSync,
    cancelExternalSync,
  };
}
