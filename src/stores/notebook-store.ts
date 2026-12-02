import { create } from "zustand";
import {
  TAURI_EVENTS,
  type NotebookExportFinishedEvent,
  type NotebookExportRunSnapshot,
} from "../lib/types";
import { ipc, subscribeTauriEvent } from "../lib/ipc";

export const EMPTY_NOTEBOOK_EXPORT_SNAPSHOT: NotebookExportRunSnapshot = {
  runId: null,
  courseId: null,
  deliveryMode: null,
  notebookTitle: null,
  status: "idle",
  sourcesDone: 0,
  sourcesTotal: 0,
  activeSourceLabel: null,
  retryWaitSeconds: null,
  webUrls: [],
  localPackPaths: [],
  failedSources: [],
  errorCode: null,
  errorMessage: null,
  startedAt: null,
  finishedAt: null,
};

export interface NotebookModalState {
  open: boolean;
  courseId: number | null;
  initialMode: "create" | "append";
  appendNotebookId?: string | null;
  expandScope?: boolean;
}

export const INITIAL_NOTEBOOK_MODAL_STATE: NotebookModalState = {
  open: false,
  courseId: null,
  initialMode: "create",
  appendNotebookId: null,
  expandScope: false,
};

export interface NotebookStoreState {
  modalState: NotebookModalState;
  exportSnapshot: NotebookExportRunSnapshot;
  lastFinishedEvent: NotebookExportFinishedEvent | null;

  openCreateModal: (courseId: number) => void;
  openAppendModal: (
    courseId: number,
    notebookRecordId: string,
    expandScope?: boolean,
  ) => void;
  closeModal: () => void;
  setExportSnapshot: (snap: NotebookExportRunSnapshot) => void;
  handleFinishedEvent: (ev: NotebookExportFinishedEvent) => void;
  clearLastFinishedEvent: () => void;
  refreshExportStatus: () => Promise<void>;
  subscribeToEvents: () => Promise<() => void>;
  reset: () => void;
}

export const useNotebookStore = create<NotebookStoreState>((set, get) => ({
  modalState: { ...INITIAL_NOTEBOOK_MODAL_STATE },
  exportSnapshot: { ...EMPTY_NOTEBOOK_EXPORT_SNAPSHOT },
  lastFinishedEvent: null,

  openCreateModal: (courseId) =>
    set({
      modalState: {
        open: true,
        courseId,
        initialMode: "create",
        appendNotebookId: null,
        expandScope: false,
      },
    }),

  openAppendModal: (courseId, notebookRecordId, expandScope = false) =>
    set({
      modalState: {
        open: true,
        courseId,
        initialMode: "append",
        appendNotebookId: notebookRecordId,
        expandScope,
      },
    }),

  closeModal: () =>
    set((state) => ({
      modalState: {
        ...state.modalState,
        open: false,
      },
    })),

  setExportSnapshot: (snap) =>
    set({
      exportSnapshot: {
        ...snap,
        webUrls: [...snap.webUrls],
        localPackPaths: [...snap.localPackPaths],
        failedSources: snap.failedSources.map((item) => ({ ...item })),
      },
    }),

  handleFinishedEvent: (ev) =>
    set((state) => {
      const prev = state.exportSnapshot;
      const total = Math.max(
        prev.sourcesTotal,
        ev.sourcesUploaded + ev.sourcesFailed,
      );
      return {
        lastFinishedEvent: ev,
        exportSnapshot: {
          ...prev,
          runId: ev.runId,
          courseId: ev.courseId,
          deliveryMode: ev.deliveryMode,
          status: ev.status,
          sourcesDone: ev.sourcesUploaded,
          sourcesTotal: total,
          activeSourceLabel: null,
          retryWaitSeconds: null,
          webUrls: [...ev.webUrls],
          localPackPaths: [...ev.localPackPaths],
          failedSources: ev.failedSources.map((item) => ({ ...item })),
          errorCode: ev.errorCode,
          errorMessage: ev.errorMessage,
          finishedAt: prev.finishedAt ?? new Date().toISOString(),
        },
      };
    }),

  clearLastFinishedEvent: () => set({ lastFinishedEvent: null }),

  refreshExportStatus: async () => {
    try {
      const snap = await ipc.notebookGetExportStatus();
      get().setExportSnapshot(snap);
    } catch {
      // Ignore transient status fetch errors during startup
    }
  },

  subscribeToEvents: async () => {
    const unlistenProgress = await subscribeTauriEvent(
      TAURI_EVENTS.NOTEBOOK_EXPORT_PROGRESS,
      (snap) => {
        get().setExportSnapshot(snap);
      },
    );
    const unlistenFinished = await subscribeTauriEvent(
      TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED,
      (ev) => {
        get().handleFinishedEvent(ev);
      },
    );
    return () => {
      unlistenProgress();
      unlistenFinished();
    };
  },

  reset: () =>
    set({
      modalState: { ...INITIAL_NOTEBOOK_MODAL_STATE },
      exportSnapshot: { ...EMPTY_NOTEBOOK_EXPORT_SNAPSHOT },
      lastFinishedEvent: null,
    }),
}));
