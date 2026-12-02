import { create } from "zustand";
import {
  TAURI_EVENTS,
  type AutoSyncStatus,
  type ExternalSyncFinishedEvent,
  type ExternalSyncProgressEvent,
  type ExternalSyncRunSnapshot,
  type ExternalSyncRunStatus,
  type SyncAuthRequiredEvent,
  type SyncCourseProgress,
  type SyncCourseUpdatedEvent,
  type SyncFinishedEvent,
  type SyncProgressEvent,
  type SyncStateSnapshot,
  type SyncWarningEvent,
} from "../lib/types";
import { ipc, subscribeTauriEvent } from "../lib/ipc";

function isTerminalExternalStatus(status: ExternalSyncRunStatus): boolean {
  return (
    status === "completed" ||
    status === "partial" ||
    status === "cancelled" ||
    status === "failed" ||
    status === "paused_auth"
  );
}

export const EMPTY_EXTERNAL_SYNC_SNAPSHOT: ExternalSyncRunSnapshot = {
  runId: null,
  status: "idle",
  startedAt: null,
  finishedAt: null,
  platform: null,
  accountId: null,
  accountName: null,
  activeCourseName: null,
  activeItemLabel: null,
  coursesDone: 0,
  coursesTotal: 0,
  itemsDone: 0,
  itemsTotal: 0,
  filesDownloaded: 0,
  submissionsSynced: 0,
  message: null,
  warnings: [],
  summary: null,
  errorMessage: null,
};

export const EMPTY_SYNC_SNAPSHOT: SyncStateSnapshot = {
  runId: null,
  status: "idle",
  startedAt: null,
  finishedAt: null,
  activeAccountId: null,
  activeCourseId: null,
  activeCourseName: null,
  stage: null,
  message: null,
  coursesTotal: 0,
  coursesDone: 0,
  filesDownloaded: 0,
  articlesArchived: 0,
  bookmarksSaved: 0,
  currentItemProgress: null,
  courses: [],
  warnings: [],
  authRequiredReason: null,
  authRequiredAccountId: null,
  authRequiredInstitutionName: null,
  authRequiredInstitutionUrl: null,
  authRequiredAuthMethod: null,
};

export interface RunWarningCursor {
  runKey: string;
  count: number;
}

export interface SidebarSyncBadge {
  count: number;
  tone: "running" | "warning";
}

export function getSyncRunWarningKey(snapshot: SyncStateSnapshot): string {
  return snapshot.runId ?? "__idle__";
}

function isSameWarning(a: SyncWarningEvent, b: SyncWarningEvent): boolean {
  return (
    a.runId === b.runId &&
    (a.courseId ?? null) === (b.courseId ?? null) &&
    a.stage === b.stage &&
    a.message === b.message
  );
}

/**
 * Warnings that should currently be surfaced in the Sync Center / Sync Drawer
 * banner. Benign fallback notes from a cleanly `completed` run (or an `idle` /
 * `cancelled` snapshot) do not linger after the sync finishes; individual
 * course notes remain inspectable by expanding that course row.
 */
export function getVisibleSyncWarnings(
  state: Pick<SyncStoreState, "snapshot" | "dismissedWarnings">,
): SyncWarningEvent[] {
  const { snapshot, dismissedWarnings } = state;
  if (
    snapshot.status === "idle" ||
    snapshot.status === "completed" ||
    snapshot.status === "cancelled"
  ) {
    return [];
  }
  if (snapshot.warnings.length === 0) return [];
  const runKey = getSyncRunWarningKey(snapshot);
  if (dismissedWarnings?.runKey === runKey) {
    return snapshot.warnings.slice(dismissedWarnings.count);
  }
  return snapshot.warnings;
}

/**
 * Computes the left-rail Sync Center badge across Canvas AND External Platform syncs.
 * - While either Canvas or External sync is running: shows remaining items/courses in the primary accent tone.
 * - While paused for auth: shows an attention badge so the user reconnects.
 * - After a `partial` or `failed` run: shows unread, undismissed warnings only
 *   until the user views Sync Center / Sync Drawer or dismisses them.
 * - After a clean `completed` run (or when `idle` / `cancelled`): returns null.
 */
export function getSidebarSyncBadge(
  state: Pick<
    SyncStoreState,
    "snapshot" | "dismissedWarnings" | "seenWarnings"
  > &
    Partial<
      Pick<
        SyncStoreState,
        | "externalSnapshot"
        | "externalWarningsSeenRunId"
        | "externalBannerDismissedRunId"
      >
    >,
): SidebarSyncBadge | null {
  const { snapshot, dismissedWarnings, seenWarnings } = state;
  const ext = state.externalSnapshot;

  const canvasRunning = snapshot.status === "running";
  const extRunning = ext?.status === "running";
  if (canvasRunning || extRunning) {
    const canvasRemaining = canvasRunning
      ? Math.max(1, snapshot.coursesTotal - snapshot.coursesDone)
      : 0;
    const extRemaining = extRunning
      ? Math.max(1, ext.coursesTotal - ext.coursesDone)
      : 0;
    return {
      count: canvasRemaining + extRemaining,
      tone: "running",
    };
  }

  const pausedAuthCount =
    (snapshot.status === "paused_auth" ? 1 : 0) +
    (ext?.status === "paused_auth" ? 1 : 0);
  if (pausedAuthCount > 0) {
    return { count: pausedAuthCount, tone: "warning" };
  }

  let unreadCount = 0;

  if (snapshot.status === "partial" || snapshot.status === "failed") {
    const visible = getVisibleSyncWarnings(state);
    if (visible.length > 0) {
      const runKey = getSyncRunWarningKey(snapshot);
      const dismissedCount =
        dismissedWarnings?.runKey === runKey ? dismissedWarnings.count : 0;
      const seenCount =
        seenWarnings?.runKey === runKey ? seenWarnings.count : 0;
      const acknowledgedCount = Math.max(dismissedCount, seenCount);
      unreadCount += Math.max(0, snapshot.warnings.length - acknowledgedCount);
    }
  }

  if (ext && (ext.status === "partial" || ext.status === "failed")) {
    const extRunKey = ext.runId ?? "__ext_idle__";
    const acknowledged =
      state.externalWarningsSeenRunId === extRunKey ||
      state.externalBannerDismissedRunId === extRunKey;
    if (!acknowledged) {
      unreadCount +=
        ext.warnings.length > 0
          ? ext.warnings.length
          : ext.errorMessage
            ? 1
            : 0;
    }
  }

  return unreadCount > 0 ? { count: unreadCount, tone: "warning" } : null;
}

export type SyncDataChangedReason =
  | "course_updated"
  | "sync_finished"
  | "external_sync_finished"
  | "auto_sync_status";

export interface SyncStoreState {
  snapshot: SyncStateSnapshot;
  externalSnapshot: ExternalSyncRunSnapshot;
  autoStatus: AutoSyncStatus | null;
  sessionExpired: SyncAuthRequiredEvent | null;
  listenersInitialized: boolean;
  dismissedWarnings: RunWarningCursor | null;
  seenWarnings: RunWarningCursor | null;
  externalWarningsSeenRunId: string | null;
  externalBannerDismissedRunId: string | null;

  refreshStatus: () => Promise<void>;
  refreshExternalStatus: () => Promise<void>;
  refreshAutoStatus: () => Promise<void>;
  setAutoStatus: (status: AutoSyncStatus) => void;
  setExternalSnapshot: (snapshot: ExternalSyncRunSnapshot) => void;
  initListeners: (
    onDataChanged?: (reason?: SyncDataChangedReason) => void,
  ) => Promise<() => void>;

  handleProgress: (event: SyncProgressEvent) => void;
  handleCourseUpdated: (event: SyncCourseUpdatedEvent) => void;
  handleWarning: (event: SyncWarningEvent) => void;
  handleAuthRequired: (event: SyncAuthRequiredEvent) => void;
  handleFinished: (event: SyncFinishedEvent) => void;
  handleAutoSyncStatus: (event: AutoSyncStatus) => void;
  handleExternalProgress: (event: ExternalSyncProgressEvent) => void;
  handleExternalFinished: (event: ExternalSyncFinishedEvent) => void;

  markWarningsSeen: () => void;
  dismissWarnings: () => void;
  markExternalWarningsSeen: () => void;
  dismissExternalBanner: () => void;
  dismissSessionExpired: () => void;
  reset: () => void;
}

function upsertCourseProgress(
  courses: SyncCourseProgress[],
  courseId: number,
  updater: (existing: SyncCourseProgress) => SyncCourseProgress,
  fallbackName?: string | null,
  accountId?: string | null,
): SyncCourseProgress[] {
  const idx = courses.findIndex((c) => c.courseId === courseId);
  if (idx >= 0) {
    const copy = [...courses];
    copy[idx] = updater(copy[idx]);
    return copy;
  }
  const created: SyncCourseProgress = {
    courseId,
    institutionId: accountId ?? null,
    institutionName: null,
    courseCode: fallbackName
      ? fallbackName.split(" - ")[0]
      : `Course ${courseId}`,
    courseName: fallbackName ?? `Course ${courseId}`,
    syncStatus: "syncing",
    stage: null,
    message: null,
    filesDownloaded: 0,
    articlesArchived: 0,
    bookmarksSaved: 0,
    warnings: [],
  };
  return [...courses, updater(created)];
}

export const useSyncStore = create<SyncStoreState>((set, get) => ({
  snapshot: { ...EMPTY_SYNC_SNAPSHOT },
  externalSnapshot: { ...EMPTY_EXTERNAL_SYNC_SNAPSHOT },
  autoStatus: null,
  sessionExpired: null,
  listenersInitialized: false,
  dismissedWarnings: null,
  seenWarnings: null,
  externalWarningsSeenRunId: null,
  externalBannerDismissedRunId: null,

  refreshStatus: async () => {
    try {
      const snap = await ipc.syncGetStatus();
      set((state) => {
        const nextRunKey = getSyncRunWarningKey(snap);
        const keepDismissed =
          state.dismissedWarnings?.runKey === nextRunKey
            ? state.dismissedWarnings
            : null;
        const keepSeen =
          state.seenWarnings?.runKey === nextRunKey ? state.seenWarnings : null;
        return {
          snapshot: snap,
          dismissedWarnings: keepDismissed,
          seenWarnings: keepSeen,
          sessionExpired:
            snap.status === "paused_auth" && snap.authRequiredReason
              ? {
                  runId: snap.runId ?? "",
                  accountId:
                    snap.authRequiredAccountId ?? snap.activeAccountId ?? null,
                  institutionName: snap.authRequiredInstitutionName ?? null,
                  institutionUrl: snap.authRequiredInstitutionUrl ?? "",
                  authMethod: snap.authRequiredAuthMethod ?? null,
                  reason: snap.authRequiredReason,
                }
              : state.sessionExpired,
        };
      });
    } catch {
      // Keep existing state if backend isn't initialized yet
    }
  },

  refreshExternalStatus: async () => {
    try {
      const snap = await ipc.connectorSyncGetStatus();
      get().setExternalSnapshot(snap);
    } catch {
      // Keep existing state if backend isn't initialized yet
    }
  },

  refreshAutoStatus: async () => {
    try {
      const status = await ipc.syncGetAutoStatus();
      set({ autoStatus: status });
    } catch {
      // Keep existing state if backend isn't initialized yet
    }
  },

  setAutoStatus: (status) => set({ autoStatus: status }),

  setExternalSnapshot: (snap) =>
    set((state) => {
      const prev = state.externalSnapshot;
      const prevRunId = prev.runId || null;
      const incomingRunId = snap.runId || null;
      const isSameRun = Boolean(incomingRunId) && incomingRunId === prevRunId;

      // Never allow a stale "running" snapshot (e.g. a late connectorSyncStart
      // response) to overwrite an already-terminal run of the same runId.
      if (
        isSameRun &&
        snap.status === "running" &&
        isTerminalExternalStatus(prev.status)
      ) {
        return state;
      }

      // If both previous and incoming snapshots are "running" for the same runId,
      // merge monotonically so progress counters never regress backward.
      let nextSnap: ExternalSyncRunSnapshot = snap;
      if (isSameRun && snap.status === "running" && prev.status === "running") {
        const incomingIsBehind =
          snap.itemsDone < prev.itemsDone ||
          snap.coursesDone < prev.coursesDone;
        nextSnap = {
          ...snap,
          startedAt: prev.startedAt ?? snap.startedAt,
          coursesDone: Math.max(prev.coursesDone, snap.coursesDone),
          coursesTotal: Math.max(prev.coursesTotal, snap.coursesTotal),
          itemsDone: Math.max(prev.itemsDone, snap.itemsDone),
          itemsTotal: Math.max(prev.itemsTotal, snap.itemsTotal),
          filesDownloaded: Math.max(prev.filesDownloaded, snap.filesDownloaded),
          submissionsSynced: Math.max(
            prev.submissionsSynced,
            snap.submissionsSynced,
          ),
          activeCourseName: incomingIsBehind
            ? (prev.activeCourseName ?? snap.activeCourseName)
            : (snap.activeCourseName ?? prev.activeCourseName),
          activeItemLabel: incomingIsBehind
            ? (prev.activeItemLabel ?? snap.activeItemLabel)
            : (snap.activeItemLabel ?? prev.activeItemLabel),
          message: incomingIsBehind
            ? (prev.message ?? snap.message)
            : (snap.message ?? prev.message),
        };
      }

      const nextRunKey = incomingRunId ?? "__ext_idle__";
      const isNewRun =
        (Boolean(incomingRunId) && incomingRunId !== prevRunId) ||
        (snap.status === "running" && !isSameRun);

      return {
        externalSnapshot: nextSnap,
        externalBannerDismissedRunId: isNewRun
          ? null
          : state.externalBannerDismissedRunId === nextRunKey
            ? state.externalBannerDismissedRunId
            : null,
        externalWarningsSeenRunId: isNewRun
          ? null
          : state.externalWarningsSeenRunId === nextRunKey
            ? state.externalWarningsSeenRunId
            : null,
      };
    }),

  initListeners: async (onDataChanged) => {
    const unlisteners = await Promise.all([
      subscribeTauriEvent(TAURI_EVENTS.SYNC_PROGRESS, (ev) => {
        get().handleProgress(ev);
      }),
      subscribeTauriEvent(TAURI_EVENTS.SYNC_COURSE_UPDATED, (ev) => {
        get().handleCourseUpdated(ev);
        onDataChanged?.("course_updated");
      }),
      subscribeTauriEvent(TAURI_EVENTS.SYNC_WARNING, (ev) => {
        get().handleWarning(ev);
      }),
      subscribeTauriEvent(TAURI_EVENTS.SYNC_AUTH_REQUIRED, (ev) => {
        get().handleAuthRequired(ev);
      }),
      subscribeTauriEvent(TAURI_EVENTS.SYNC_FINISHED, (ev) => {
        get().handleFinished(ev);
        void get().refreshAutoStatus();
        onDataChanged?.("sync_finished");
      }),
      subscribeTauriEvent(TAURI_EVENTS.AUTO_SYNC_STATUS, (ev) => {
        get().handleAutoSyncStatus(ev);
      }),
      subscribeTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_PROGRESS, (ev) => {
        get().handleExternalProgress(ev);
      }),
      subscribeTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED, (ev) => {
        get().handleExternalFinished(ev);
        onDataChanged?.("external_sync_finished");
      }),
    ]);

    set({ listenersInitialized: true });
    await Promise.all([
      get().refreshStatus(),
      get().refreshExternalStatus(),
      get().refreshAutoStatus(),
    ]);

    return () => {
      for (const unlisten of unlisteners) {
        unlisten();
      }
      set({ listenersInitialized: false });
    };
  },

  handleProgress: (event) =>
    set((state) => {
      const isNewRun =
        Boolean(event.runId) &&
        ((state.snapshot.runId !== null &&
          event.runId !== state.snapshot.runId) ||
          (state.snapshot.runId === null &&
            state.snapshot.warnings.length > 0));
      const baseSnapshot = isNewRun
        ? { ...EMPTY_SYNC_SNAPSHOT }
        : state.snapshot;

      const nextCourses =
        event.activeCourseId != null
          ? upsertCourseProgress(
              baseSnapshot.courses,
              event.activeCourseId,
              (c) => {
                const incomingName = event.activeCourseName?.trim();
                const hasRealIncomingName =
                  Boolean(incomingName) &&
                  !/^Course\s+\d+$/i.test(incomingName!);
                const nextName =
                  hasRealIncomingName || /^Course\s+\d+$/i.test(c.courseName)
                    ? (incomingName ?? c.courseName)
                    : c.courseName;
                return {
                  ...c,
                  institutionId: event.accountId ?? c.institutionId ?? null,
                  courseName: nextName,
                  syncStatus: event.stage === "done" ? "synced" : "syncing",
                  stage: event.stage,
                  message: event.message,
                };
              },
              event.activeCourseName,
              event.accountId,
            )
          : baseSnapshot.courses;

      return {
        ...(isNewRun ? { dismissedWarnings: null, seenWarnings: null } : {}),
        snapshot: {
          ...baseSnapshot,
          runId: event.runId,
          status:
            baseSnapshot.status === "paused_auth" ? "paused_auth" : "running",
          activeAccountId:
            event.accountId ?? baseSnapshot.activeAccountId ?? null,
          activeCourseId: event.activeCourseId,
          activeCourseName: event.activeCourseName,
          stage: event.stage,
          message: event.message,
          coursesDone: event.coursesDone,
          coursesTotal: event.coursesTotal,
          filesDownloaded: event.filesDownloaded,
          articlesArchived: event.articlesArchived,
          bookmarksSaved: event.bookmarksSaved,
          currentItemProgress: event.currentItemProgress,
          courses: nextCourses,
        },
      };
    }),

  handleCourseUpdated: (event) =>
    set((state) => ({
      snapshot: {
        ...state.snapshot,
        courses: upsertCourseProgress(
          state.snapshot.courses,
          event.courseId,
          (c) => ({
            ...c,
            institutionId: event.accountId ?? c.institutionId ?? null,
            syncStatus: event.syncStatus,
            stage: event.syncStatus === "synced" ? "done" : c.stage,
          }),
          undefined,
          event.accountId,
        ),
      },
    })),

  handleWarning: (event) =>
    set((state) => {
      const isNewRun =
        Boolean(event.runId) &&
        ((state.snapshot.runId !== null &&
          event.runId !== state.snapshot.runId) ||
          (state.snapshot.runId === null &&
            state.snapshot.warnings.length > 0));
      const baseSnapshot = isNewRun
        ? { ...EMPTY_SYNC_SNAPSHOT, runId: event.runId }
        : state.snapshot;

      const alreadyRecorded = baseSnapshot.warnings.some((existing) =>
        isSameWarning(existing, event),
      );
      const nextWarnings = alreadyRecorded
        ? baseSnapshot.warnings
        : [...baseSnapshot.warnings, event];
      const nextCourses =
        event.courseId != null
          ? upsertCourseProgress(
              baseSnapshot.courses,
              event.courseId,
              (c) => ({
                ...c,
                warnings: c.warnings.includes(event.message)
                  ? c.warnings
                  : [...c.warnings, event.message],
              }),
              undefined,
              event.accountId,
            )
          : baseSnapshot.courses;

      return {
        ...(isNewRun ? { dismissedWarnings: null, seenWarnings: null } : {}),
        snapshot: {
          ...baseSnapshot,
          runId: baseSnapshot.runId ?? event.runId,
          warnings: nextWarnings,
          courses: nextCourses,
        },
      };
    }),

  handleAuthRequired: (event) =>
    set((state) => ({
      sessionExpired: event,
      snapshot: {
        ...state.snapshot,
        runId: event.runId,
        status: "paused_auth",
        authRequiredReason: event.reason,
        authRequiredAccountId: event.accountId ?? null,
        authRequiredInstitutionName: event.institutionName ?? null,
        authRequiredInstitutionUrl: event.institutionUrl,
        authRequiredAuthMethod: event.authMethod ?? null,
        message: event.reason,
      },
    })),

  handleFinished: (event) =>
    set((state) => ({
      sessionExpired:
        event.status === "paused_auth" ? state.sessionExpired : null,
      snapshot: {
        ...state.snapshot,
        runId: event.runId,
        status: event.status,
        finishedAt: new Date().toISOString(),
        stage: event.status === "completed" ? "done" : state.snapshot.stage,
        coursesTotal: event.summary.coursesTotal,
        coursesDone: event.summary.coursesDone,
        filesDownloaded: event.summary.filesDownloaded,
        articlesArchived: event.summary.articlesArchived,
        bookmarksSaved: event.summary.bookmarksSaved,
        currentItemProgress: null,
      },
    })),

  handleAutoSyncStatus: (event) => set({ autoStatus: event }),

  handleExternalProgress: (event) =>
    set((state) => {
      const prev = state.externalSnapshot;
      const prevRunId = prev.runId || null;
      const incomingRunId = event.runId || null;

      // Ignore buffered/late progress events for a run that already reached a terminal state.
      if (
        Boolean(incomingRunId) &&
        incomingRunId === prevRunId &&
        isTerminalExternalStatus(prev.status)
      ) {
        return state;
      }

      const isNewRun =
        Boolean(incomingRunId) &&
        Boolean(prevRunId) &&
        incomingRunId !== prevRunId;
      const base = isNewRun ? { ...EMPTY_EXTERNAL_SYNC_SNAPSHOT } : prev;

      return {
        ...(isNewRun
          ? {
              externalBannerDismissedRunId: null,
              externalWarningsSeenRunId: null,
            }
          : {}),
        externalSnapshot: {
          ...base,
          runId: event.runId,
          status: "running",
          startedAt: base.startedAt ?? new Date().toISOString(),
          finishedAt: null,
          platform: event.platform ?? base.platform ?? null,
          accountId: event.accountId ?? base.accountId ?? null,
          accountName: event.accountName ?? base.accountName ?? null,
          activeCourseName: event.activeCourseName ?? null,
          activeItemLabel: event.activeItemLabel ?? null,
          coursesDone: event.coursesDone,
          coursesTotal: event.coursesTotal,
          itemsDone: event.itemsDone,
          itemsTotal: event.itemsTotal,
          filesDownloaded: event.filesDownloaded,
          submissionsSynced: event.submissionsSynced,
          message: event.message,
          errorMessage: null,
        },
      };
    }),

  handleExternalFinished: (event) =>
    set((state) => {
      const prev = state.externalSnapshot;
      const summary = event.summary;
      const warnings = summary.warnings ?? [];
      const coursesTotal = Math.max(prev.coursesTotal, summary.coursesSynced);
      const coursesDone =
        event.status === "completed"
          ? Math.max(coursesTotal, summary.coursesSynced)
          : Math.max(prev.coursesDone, summary.coursesSynced);
      return {
        externalBannerDismissedRunId:
          state.externalBannerDismissedRunId === event.runId
            ? state.externalBannerDismissedRunId
            : null,
        externalSnapshot: {
          ...prev,
          runId: event.runId,
          status: event.status,
          finishedAt: new Date().toISOString(),
          activeCourseName: null,
          activeItemLabel: null,
          coursesDone,
          coursesTotal,
          itemsDone:
            event.status === "completed" && prev.itemsTotal > 0
              ? prev.itemsTotal
              : prev.itemsDone,
          filesDownloaded: summary.filesDownloaded,
          submissionsSynced: summary.submissionsSynced,
          warnings,
          summary,
          errorMessage: event.errorMessage ?? null,
          message:
            event.errorMessage ??
            (event.status === "cancelled"
              ? "External sync cancelled."
              : event.status === "paused_auth"
                ? "Sign-in expired — reconnect in Settings."
                : event.status === "completed"
                  ? summary.submissionsSynced > 0 || summary.filesDownloaded > 0
                    ? "External sync complete."
                    : "External platforms are up to date."
                  : prev.message),
        },
      };
    }),

  markWarningsSeen: () =>
    set((state) => {
      const count = state.snapshot.warnings.length;
      if (count === 0) return state;
      const runKey = getSyncRunWarningKey(state.snapshot);
      if (
        state.seenWarnings?.runKey === runKey &&
        state.seenWarnings.count >= count
      ) {
        return state;
      }
      return { seenWarnings: { runKey, count } };
    }),

  dismissWarnings: () =>
    set((state) => {
      const count = state.snapshot.warnings.length;
      const runKey = getSyncRunWarningKey(state.snapshot);
      return {
        dismissedWarnings: { runKey, count },
        seenWarnings: { runKey, count },
      };
    }),

  markExternalWarningsSeen: () =>
    set((state) => {
      const ext = state.externalSnapshot;
      if (ext.status !== "partial" && ext.status !== "failed") return state;
      const runKey = ext.runId ?? "__ext_idle__";
      if (state.externalWarningsSeenRunId === runKey) return state;
      return { externalWarningsSeenRunId: runKey };
    }),

  dismissExternalBanner: () =>
    set((state) => {
      const runKey = state.externalSnapshot.runId ?? "__ext_idle__";
      return {
        externalBannerDismissedRunId: runKey,
        externalWarningsSeenRunId: runKey,
      };
    }),

  dismissSessionExpired: () => set({ sessionExpired: null }),

  reset: () =>
    set({
      snapshot: { ...EMPTY_SYNC_SNAPSHOT },
      externalSnapshot: { ...EMPTY_EXTERNAL_SYNC_SNAPSHOT },
      autoStatus: null,
      sessionExpired: null,
      listenersInitialized: false,
      dismissedWarnings: null,
      seenWarnings: null,
      externalWarningsSeenRunId: null,
      externalBannerDismissedRunId: null,
    }),
}));
