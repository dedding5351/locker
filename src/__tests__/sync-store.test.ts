import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { IPC_COMMANDS, TAURI_EVENTS } from "../lib/types";
import { demoProvider } from "../lib/demo-provider";
import { emitLocalTauriEvent, ipc } from "../lib/ipc";
import {
  getSidebarSyncBadge,
  getVisibleSyncWarnings,
  useSyncStore,
} from "../stores/sync-store";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("sync-store Tauri event handling", () => {
  beforeEach(() => {
    demoProvider.reset({ seeded: true });
    useSyncStore.getState().reset();
  });

  it("handles sync:progress, sync:course_updated, sync:warning, sync:auth_required, and sync:finished", async () => {
    const onDataChanged = vi.fn();
    const unlisten = await useSyncStore.getState().initListeners(onDataChanged);

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_PROGRESS, {
      runId: "run-42",
      activeCourseId: 101,
      activeCourseName: "CS 101 - Intro to Systems",
      stage: "harvester",
      message: "Downloading linked PDFs",
      coursesDone: 1,
      coursesTotal: 3,
      filesDownloaded: 12,
      articlesArchived: 4,
      bookmarksSaved: 2,
      currentItemProgress: 0.65,
    });

    let state = useSyncStore.getState();
    expect(state.snapshot.status).toBe("running");
    expect(state.snapshot.runId).toBe("run-42");
    expect(state.snapshot.stage).toBe("harvester");
    expect(state.snapshot.filesDownloaded).toBe(12);
    expect(state.snapshot.articlesArchived).toBe(4);
    expect(state.snapshot.bookmarksSaved).toBe(2);

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_WARNING, {
      runId: "run-42",
      courseId: 204,
      stage: "files",
      message: "Files tab disabled (403) — recovered from modules",
    });

    state = useSyncStore.getState();
    expect(
      state.snapshot.warnings.some((w) =>
        w.message.includes("Files tab disabled"),
      ),
    ).toBe(true);

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_COURSE_UPDATED, {
      courseId: 101,
      syncStatus: "synced",
      lastSyncedAt: "2026-11-28T23:00:00Z",
    });

    expect(onDataChanged).toHaveBeenCalledTimes(1);
    const updatedCourse = useSyncStore
      .getState()
      .snapshot.courses.find((c) => c.courseId === 101);
    expect(updatedCourse?.syncStatus).toBe("synced");

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_AUTH_REQUIRED, {
      runId: "run-42",
      institutionUrl: "https://canvas.university.edu",
      reason: "Canvas session cookie expired at item 42/118",
    });

    state = useSyncStore.getState();
    expect(state.snapshot.status).toBe("paused_auth");
    expect(state.sessionExpired?.reason).toContain("expired");
    expect(state.sessionExpired?.institutionUrl).toBe(
      "https://canvas.university.edu",
    );

    emitLocalTauriEvent(TAURI_EVENTS.SYNC_FINISHED, {
      runId: "run-42",
      status: "completed",
      summary: {
        coursesTotal: 3,
        coursesDone: 3,
        filesDownloaded: 18,
        articlesArchived: 5,
        bookmarksSaved: 3,
        warningsCount: 1,
      },
    });

    state = useSyncStore.getState();
    expect(state.snapshot.status).toBe("completed");
    expect(state.snapshot.coursesDone).toBe(3);
    expect(state.snapshot.filesDownloaded).toBe(18);
    expect(state.sessionExpired).toBeNull();
    expect(onDataChanged).toHaveBeenCalledTimes(2);

    unlisten();
  });

  it("replaces placeholder course names on existing rows when live progress arrives", () => {
    useSyncStore.setState({
      snapshot: {
        ...useSyncStore.getState().snapshot,
        courses: [
          {
            courseId: 216318,
            institutionId: "westbridge",
            institutionName: "westbridge.instructure.com",
            courseCode: "COURSE-216318",
            courseName: "Course 216318",
            syncStatus: "pending",
            stage: null,
            message: null,
            filesDownloaded: 0,
            articlesArchived: 0,
            bookmarksSaved: 0,
            warnings: [],
          },
        ],
      },
    });

    useSyncStore.getState().handleProgress({
      runId: "run-50",
      accountId: "westbridge",
      activeCourseId: 216318,
      activeCourseName: "Distributed Networking - CS-5210-O01",
      stage: "modules",
      message: "Syncing modules...",
      coursesDone: 0,
      coursesTotal: 1,
      filesDownloaded: 0,
      articlesArchived: 0,
      bookmarksSaved: 0,
      currentItemProgress: null,
    });

    const row = useSyncStore
      .getState()
      .snapshot.courses.find((c) => c.courseId === 216318);
    expect(row?.courseName).toBe("Distributed Networking - CS-5210-O01");
    expect(row?.syncStatus).toBe("syncing");
  });

  it("clears warning banner and sidebar badge when a run completes cleanly, and resets stale warnings on a new runId", () => {
    const store = useSyncStore.getState();

    store.handleProgress({
      runId: "run-1",
      accountId: "westbridge",
      activeCourseId: 216318,
      activeCourseName: "Distributed Networking - CS-5210-O01",
      stage: "pages",
      message: "Syncing Canvas pages…",
      coursesDone: 0,
      coursesTotal: 6,
      filesDownloaded: 0,
      articlesArchived: 0,
      bookmarksSaved: 0,
      currentItemProgress: null,
    });
    store.handleWarning({
      runId: "run-1",
      accountId: "westbridge",
      courseId: 216318,
      stage: "pages",
      message:
        "Pages disabled or not enabled for this course — fetching any pages linked from Modules instead",
    });
    // Duplicate warning event for the same run/course/stage/message should be deduplicated
    store.handleWarning({
      runId: "run-1",
      accountId: "westbridge",
      courseId: 216318,
      stage: "pages",
      message:
        "Pages disabled or not enabled for this course — fetching any pages linked from Modules instead",
    });

    let state = useSyncStore.getState();
    expect(state.snapshot.warnings).toHaveLength(1);
    expect(getVisibleSyncWarnings(state)).toHaveLength(1);
    expect(getSidebarSyncBadge(state)).toEqual({ count: 6, tone: "running" });

    // Once the sync finishes cleanly (status: "completed"), neither the
    // warnings banner nor the sidebar badge should persist.
    store.handleFinished({
      runId: "run-1",
      status: "completed",
      summary: {
        coursesTotal: 6,
        coursesDone: 6,
        filesDownloaded: 10,
        articlesArchived: 2,
        bookmarksSaved: 1,
        warningsCount: 1,
      },
    });

    state = useSyncStore.getState();
    expect(getVisibleSyncWarnings(state)).toHaveLength(0);
    expect(getSidebarSyncBadge(state)).toBeNull();

    // Starting a new sync run without calling refreshStatus() resets prior warnings
    store.handleProgress({
      runId: "run-2",
      accountId: "westbridge",
      activeCourseId: 300001,
      activeCourseName: "Graduate Algorithms",
      stage: "syllabus",
      message: "Syncing syllabus…",
      coursesDone: 0,
      coursesTotal: 1,
      filesDownloaded: 0,
      articlesArchived: 0,
      bookmarksSaved: 0,
      currentItemProgress: null,
    });

    state = useSyncStore.getState();
    expect(state.snapshot.runId).toBe("run-2");
    expect(state.snapshot.warnings).toHaveLength(0);
    expect(state.snapshot.courses).toHaveLength(1);
  });

  it("tracks seen and dismissed warnings for partial/failed runs", () => {
    const store = useSyncStore.getState();

    store.handleProgress({
      runId: "run-partial",
      activeCourseId: 204,
      activeCourseName: "PHIL 204",
      stage: "files",
      message: "Downloading files…",
      coursesDone: 0,
      coursesTotal: 1,
      filesDownloaded: 0,
      articlesArchived: 0,
      bookmarksSaved: 0,
      currentItemProgress: null,
    });
    store.handleWarning({
      runId: "run-partial",
      courseId: 204,
      stage: "files",
      message: "Failed to download reading.pdf",
    });
    store.handleFinished({
      runId: "run-partial",
      status: "partial",
      summary: {
        coursesTotal: 1,
        coursesDone: 1,
        filesDownloaded: 0,
        articlesArchived: 0,
        bookmarksSaved: 0,
        warningsCount: 1,
      },
    });

    // Unseen partial warning surfaces both in Sync Center and in the sidebar badge
    let state = useSyncStore.getState();
    expect(getVisibleSyncWarnings(state)).toHaveLength(1);
    expect(getSidebarSyncBadge(state)).toEqual({ count: 1, tone: "warning" });

    // Viewing Sync Center acknowledges it and clears the sidebar badge, while keeping the card readable
    store.markWarningsSeen();
    state = useSyncStore.getState();
    expect(getVisibleSyncWarnings(state)).toHaveLength(1);
    expect(getSidebarSyncBadge(state)).toBeNull();

    // Dismissing clears the card too
    store.dismissWarnings();
    state = useSyncStore.getState();
    expect(getVisibleSyncWarnings(state)).toHaveLength(0);
    expect(getSidebarSyncBadge(state)).toBeNull();
  });

  it("handles external_sync:progress and external_sync:finished events and updates getSidebarSyncBadge", async () => {
    const onDataChanged = vi.fn();
    const unlisten = await useSyncStore.getState().initListeners(onDataChanged);

    expect(TAURI_EVENTS.EXTERNAL_SYNC_PROGRESS).toBe("external_sync:progress");
    expect(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED).toBe("external_sync:finished");

    emitLocalTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_PROGRESS, {
      runId: "ext-run-7",
      status: "running",
      platform: "gradescope",
      accountId: "ext-gs-1",
      accountName: "Gradescope",
      activeCourseName: "CS 101 · Intro to Systems",
      activeItemLabel: "HW 3 — Graded Copy.pdf",
      coursesDone: 0,
      coursesTotal: 2,
      itemsDone: 3,
      itemsTotal: 8,
      filesDownloaded: 3,
      submissionsSynced: 2,
      message: "Fetching HW 3 graded PDF…",
    });

    let state = useSyncStore.getState();
    expect(state.externalSnapshot.status).toBe("running");
    expect(state.externalSnapshot.runId).toBe("ext-run-7");
    expect(state.externalSnapshot.activeCourseName).toBe(
      "CS 101 · Intro to Systems",
    );
    expect(state.externalSnapshot.activeItemLabel).toBe(
      "HW 3 — Graded Copy.pdf",
    );
    expect(state.externalSnapshot.itemsDone).toBe(3);
    expect(state.externalSnapshot.itemsTotal).toBe(8);
    expect(getSidebarSyncBadge(state)).toEqual({ count: 2, tone: "running" });

    emitLocalTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED, {
      runId: "ext-run-7",
      status: "completed",
      summary: {
        runId: "ext-run-7",
        accountsSynced: 1,
        coursesSynced: 2,
        submissionsSynced: 4,
        filesDownloaded: 6,
        warnings: [],
      },
      errorMessage: null,
    });

    state = useSyncStore.getState();
    expect(state.externalSnapshot.status).toBe("completed");
    expect(state.externalSnapshot.activeCourseName).toBeNull();
    expect(state.externalSnapshot.activeItemLabel).toBeNull();
    expect(state.externalSnapshot.filesDownloaded).toBe(6);
    expect(state.externalSnapshot.submissionsSynced).toBe(4);
    expect(onDataChanged).toHaveBeenCalledTimes(1);
    expect(onDataChanged).toHaveBeenLastCalledWith("external_sync_finished");
    expect(getSidebarSyncBadge(state)).toBeNull();

    // Partial external sync with warnings surfaces badge until acknowledged
    emitLocalTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED, {
      runId: "ext-run-8",
      status: "partial",
      summary: {
        runId: "ext-run-8",
        accountsSynced: 1,
        coursesSynced: 1,
        submissionsSynced: 1,
        filesDownloaded: 1,
        warnings: ["Skipped 1 ungraded submission PDF"],
      },
      errorMessage: null,
    });

    state = useSyncStore.getState();
    expect(getSidebarSyncBadge(state)).toEqual({ count: 1, tone: "warning" });
    state.markExternalWarningsSeen();
    expect(getSidebarSyncBadge(useSyncStore.getState())).toBeNull();

    unlisten();
  });

  it("emits realistic background progress & finished events in demo mode and supports clean cancellation", async () => {
    demoProvider.connectorConnectGradescopeWebview();
    const progressEvents: string[] = [];
    const finishedStatuses: string[] = [];

    const unlisten = await useSyncStore.getState().initListeners();
    const stopCaptureProgress = await import("../lib/ipc").then((m) =>
      m.subscribeTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_PROGRESS, (ev) => {
        progressEvents.push(ev.message);
      }),
    );
    const stopCaptureFinished = await import("../lib/ipc").then((m) =>
      m.subscribeTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED, (ev) => {
        finishedStatuses.push(ev.status);
      }),
    );

    const startSnap = await ipc.connectorSyncStart();
    expect(startSnap.status).toBe("running");

    // Cancel immediately before background tick completes
    const cancelSnap = await ipc.connectorSyncCancel();
    expect(cancelSnap.status).toBe("cancelled");
    expect(finishedStatuses).toContain("cancelled");

    // Start again and let it complete cleanly
    const secondStart = await ipc.connectorSyncStart();
    expect(secondStart.status).toBe("running");
    await vi.waitFor(() => {
      expect(useSyncStore.getState().externalSnapshot.status).toBe("completed");
    });
    expect(progressEvents.length).toBeGreaterThan(0);
    expect(finishedStatuses).toContain("completed");

    stopCaptureProgress();
    stopCaptureFinished();
    unlisten();
  });

  it("ignores stale running snapshots and late buffered progress events for an already-terminal runId, and merges same-run running snapshots monotonically", () => {
    const store = useSyncStore.getState();

    // Race 1: fast run emits external_sync:finished BEFORE connectorSyncStart() resolves with a "running" snapshot
    store.handleExternalFinished({
      runId: "ext-fast-1",
      status: "completed",
      summary: {
        runId: "ext-fast-1",
        accountsSynced: 1,
        coursesSynced: 1,
        submissionsSynced: 0,
        filesDownloaded: 0,
        warnings: [],
      },
      errorMessage: null,
    });

    store.setExternalSnapshot({
      ...useSyncStore.getState().externalSnapshot,
      runId: "ext-fast-1",
      status: "running",
      finishedAt: null,
      coursesDone: 0,
      coursesTotal: 1,
      itemsDone: 0,
      itemsTotal: 2,
      message: "Starting sync…",
    });

    expect(useSyncStore.getState().externalSnapshot.status).toBe("completed");
    expect(getSidebarSyncBadge(useSyncStore.getState())).toBeNull();

    // Race 2: buffered external_sync:progress arrives AFTER cancel/finish for the same runId
    store.handleExternalProgress({
      runId: "ext-fast-1",
      status: "running",
      platform: "gradescope",
      accountId: "ext-gs-1",
      accountName: "Gradescope",
      activeCourseName: "CS 101",
      activeItemLabel: "HW 1",
      coursesDone: 0,
      coursesTotal: 1,
      itemsDone: 1,
      itemsTotal: 2,
      filesDownloaded: 1,
      submissionsSynced: 0,
      message: "Late buffered progress",
    });
    expect(useSyncStore.getState().externalSnapshot.status).toBe("completed");

    // Same for cancelled runs
    store.handleExternalProgress({
      runId: "ext-cancel-2",
      status: "running",
      platform: "gradescope",
      accountId: "ext-gs-1",
      accountName: "Gradescope",
      activeCourseName: "CS 101",
      activeItemLabel: "HW 2",
      coursesDone: 1,
      coursesTotal: 3,
      itemsDone: 4,
      itemsTotal: 8,
      filesDownloaded: 4,
      submissionsSynced: 2,
      message: "Fetching HW 2…",
    });

    // Monotonic merge: an earlier same-runId running snapshot must not regress itemsDone/coursesDone backward
    store.setExternalSnapshot({
      ...useSyncStore.getState().externalSnapshot,
      runId: "ext-cancel-2",
      status: "running",
      coursesDone: 0,
      coursesTotal: 3,
      itemsDone: 1,
      itemsTotal: 8,
      filesDownloaded: 1,
      submissionsSynced: 0,
      activeItemLabel: "Stale item",
      message: "Stale message",
    });
    expect(useSyncStore.getState().externalSnapshot.itemsDone).toBe(4);
    expect(useSyncStore.getState().externalSnapshot.coursesDone).toBe(1);
    expect(useSyncStore.getState().externalSnapshot.filesDownloaded).toBe(4);
    expect(useSyncStore.getState().externalSnapshot.activeItemLabel).toBe(
      "HW 2",
    );

    // Cancel transitions to terminal "cancelled", and a subsequent buffered progress event is ignored
    store.setExternalSnapshot({
      ...useSyncStore.getState().externalSnapshot,
      runId: "ext-cancel-2",
      status: "cancelled",
      finishedAt: new Date().toISOString(),
      activeCourseName: null,
      activeItemLabel: null,
      message: "External sync cancelled.",
    });
    store.handleExternalProgress({
      runId: "ext-cancel-2",
      status: "running",
      platform: "gradescope",
      accountId: "ext-gs-1",
      accountName: "Gradescope",
      activeCourseName: "CS 101",
      activeItemLabel: "HW 3",
      coursesDone: 2,
      coursesTotal: 3,
      itemsDone: 5,
      itemsTotal: 8,
      filesDownloaded: 5,
      submissionsSynced: 3,
      message: "Buffered post-cancel progress",
    });
    expect(useSyncStore.getState().externalSnapshot.status).toBe("cancelled");
    expect(getSidebarSyncBadge(useSyncStore.getState())).toBeNull();
  });
});

describe("IPC exact Tauri command & camelCase parameter contract", () => {
  const mockedInvoke = vi.mocked(invoke);

  beforeEach(() => {
    mockedInvoke.mockReset();
    mockedInvoke.mockResolvedValue({});
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("invokes commands with locked camelCase argument names", async () => {
    await ipc.authStartSsoLogin("https://canvas.school.edu");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_START_SSO_LOGIN,
      { baseUrl: "https://canvas.school.edu" },
    );

    await ipc.authConnectPat("https://canvas.school.edu", "tok_123");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_CONNECT_PAT,
      { baseUrl: "https://canvas.school.edu", token: "tok_123" },
    );

    await ipc.vaultPreviewLayout("custom", "{term}/{course_code}");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.VAULT_PREVIEW_LAYOUT,
      { preset: "custom", customTemplate: "{term}/{course_code}" },
    );

    await ipc.vaultPlanReorganize("course_module");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.VAULT_PLAN_REORGANIZE,
      { preset: "course_module", customTemplate: null },
    );

    await ipc.syncStart([101, 204], { harvestExternalPdfs: true });
    expect(mockedInvoke).toHaveBeenLastCalledWith(IPC_COMMANDS.SYNC_START, {
      courseIds: [101, 204],
      options: { harvestExternalPdfs: true },
    });

    await ipc.libraryAttachLocalFileToResource("res:1", "/tmp/paper.pdf");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.LIBRARY_ATTACH_LOCAL_FILE_TO_RESOURCE,
      { resourceId: "res:1", sourceFilePath: "/tmp/paper.pdf" },
    );

    await ipc.searchQuery("attention", { entityKinds: ["file"] });
    expect(mockedInvoke).toHaveBeenLastCalledWith(IPC_COMMANDS.SEARCH_QUERY, {
      query: "attention",
      filters: { entityKinds: ["file"] },
    });

    // Multi-account & incremental Add Courses IPC commands
    await ipc.authListAccounts();
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_LIST_ACCOUNTS,
    );

    await ipc.authStartSsoLogin("https://canvas.school.edu", "acct-1");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_START_SSO_LOGIN,
      { baseUrl: "https://canvas.school.edu", accountId: "acct-1" },
    );

    await ipc.authConnectPat("https://canvas.school.edu", "tok_456", "acct-1");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_CONNECT_PAT,
      {
        baseUrl: "https://canvas.school.edu",
        token: "tok_456",
        accountId: "acct-1",
      },
    );

    await ipc.authValidateAccount("acct-1");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_VALIDATE_ACCOUNT,
      { accountId: "acct-1" },
    );

    await ipc.authDisconnect("acct-1");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_DISCONNECT,
      { accountId: "acct-1" },
    );

    await ipc.authRemoveAccount("acct-1", false);
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.AUTH_REMOVE_ACCOUNT,
      { accountId: "acct-1", deleteLocalCourses: false },
    );

    await ipc.syncFetchRemoteCourses("acct-1");
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.SYNC_FETCH_REMOTE_COURSES,
      { accountId: "acct-1" },
    );

    await ipc.syncAddCourses("acct-1", [220, 105], {
      harvestExternalPdfs: true,
    });
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.SYNC_ADD_COURSES,
      {
        accountId: "acct-1",
        remoteCourseIds: [220, 105],
        options: { harvestExternalPdfs: true },
      },
    );

    await ipc.syncStart([220], { harvestExternalPdfs: false }, "acct-1");
    expect(mockedInvoke).toHaveBeenLastCalledWith(IPC_COMMANDS.SYNC_START, {
      courseIds: [220],
      options: { harvestExternalPdfs: false },
      accountId: "acct-1",
    });

    // Wave 3 background external sync IPC commands
    await ipc.connectorSyncStart({ accountId: "ext-gs-1", courseId: 101 });
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.CONNECTOR_SYNC_START,
      { accountId: "ext-gs-1", courseId: 101 },
    );

    await ipc.connectorSyncGetStatus();
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.CONNECTOR_SYNC_GET_STATUS,
    );

    await ipc.connectorSyncCancel();
    expect(mockedInvoke).toHaveBeenLastCalledWith(
      IPC_COMMANDS.CONNECTOR_SYNC_CANCEL,
    );
  });
});
