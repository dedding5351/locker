/**
 * Typed IPC client bridging React UI <-> Tauri v2 Rust commands & events.
 * Outside Tauri (browser dev / Vitest), cleanly lazy-loads `demoProvider`
 * and an in-memory event bus so the workspace runs & tests 100% standalone
 * without bundling the browser mock fixtures into the production Tauri main chunk.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  IPC_COMMANDS,
  TAURI_EVENTS,
  type AppBuildInfo,
  type AssignmentDetail,
  type AssignmentWithSubmissionSummary,
  type AuthStatus,
  type AutoSyncStatus,
  type CanvasAccount,
  type CourseNotebookSummary,
  type CourseOverview,
  type CourseSummary,
  type CourseSyncPolicy,
  type CustomGoogleOAuthConfigInput,
  type DashboardSummary,
  type DemoSeedResult,
  type ExternalAccount,
  type ExternalCourseLink,
  type ExternalSubmissionDto,
  type ExternalSyncRunSnapshot,
  type GeminiAuthStatus,
  type GeminiPlanTier,
  type GlobalSubmissionEntry,
  type GradescopeDomDiagnostic,
  type LayoutPreset,
  type LayoutPreviewNode,
  type LibraryFilter,
  type LibraryItem,
  type LinkedResourceDetail,
  type LockerErrorPayload,
  type ModuleWithItems,
  type MyWorkFilter,
  type NotebookAppendPlan,
  type NotebookAppendStartRequest,
  type NotebookContentRecipe,
  type NotebookExportPlan,
  type NotebookExportPlanRequest,
  type NotebookExportRunSnapshot,
  type NotebookExportStartRequest,
  type NotebookExportStartResult,
  type NotebookRenameResult,
  type NotebookScopeSelection,
  type PageDetail,
  type PostDetail,
  type PostSummary,
  type PostType,
  type RemoteCourseSummary,
  type RemoveAccountResult,
  type ReorganizePlan,
  type ReorganizeResult,
  type SearchFilters,
  type SearchResponse,
  type SyncOptions,
  type SyncScope,
  type SyncStartResult,
  type SyncStateSnapshot,
  type TauriEventName,
  type TauriEventPayloadMap,
  type TextFileContent,
  type UpdateCheckResult,
  type VaultSettings,
  type VaultSettingsPatch,
} from "./types";

type DemoProvider = typeof import("./demo-provider").demoProvider;

let demoProviderPromise: Promise<DemoProvider> | null = null;

function getDemoProvider(): Promise<DemoProvider> {
  if (!demoProviderPromise) {
    demoProviderPromise = import("./demo-provider").then((m) => m.demoProvider);
  }
  return demoProviderPromise;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function normalizeIpcError(err: unknown): LockerErrorPayload {
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    return err as LockerErrorPayload;
  }
  if (err instanceof Error) {
    return { code: "INTERNAL", message: err.message };
  }
  if (typeof err === "string") {
    return { code: "INTERNAL", message: err };
  }
  return { code: "INTERNAL", message: "An unexpected error occurred." };
}

// ============================================================================
// Typed Event Bus (Tauri `listen` + standalone in-memory bus for dev/tests)
// ============================================================================

type EventHandler<K extends TauriEventName> = (
  payload: TauriEventPayloadMap[K],
) => void;

const localListeners = new Map<
  TauriEventName,
  Set<EventHandler<TauriEventName>>
>();

export function emitLocalTauriEvent<K extends TauriEventName>(
  event: K,
  payload: TauriEventPayloadMap[K],
): void {
  const handlers = localListeners.get(event);
  if (!handlers) return;
  for (const fn of handlers) {
    (fn as EventHandler<K>)(payload);
  }
}

export async function subscribeTauriEvent<K extends TauriEventName>(
  event: K,
  handler: EventHandler<K>,
): Promise<UnlistenFn> {
  if (isTauriRuntime()) {
    return listen<TauriEventPayloadMap[K]>(event, (ev) => {
      handler(ev.payload);
    });
  }
  let set = localListeners.get(event);
  if (!set) {
    set = new Set();
    localListeners.set(event, set);
  }
  const wrapped = handler as EventHandler<TauriEventName>;
  set.add(wrapped);
  return () => {
    set?.delete(wrapped);
  };
}

function emitDemoSyncSnapshot(demo: DemoProvider, runId: string): void {
  const snap = demo.syncGetStatus();
  const now = new Date().toISOString();
  for (const c of snap.courses) {
    emitLocalTauriEvent(TAURI_EVENTS.SYNC_COURSE_UPDATED, {
      accountId: c.institutionId ?? snap.activeAccountId ?? null,
      courseId: c.courseId,
      syncStatus: c.syncStatus,
      lastSyncedAt: now,
    });
  }
  for (const w of snap.warnings) {
    emitLocalTauriEvent(TAURI_EVENTS.SYNC_WARNING, w);
  }
  emitLocalTauriEvent(TAURI_EVENTS.SYNC_FINISHED, {
    runId,
    status: snap.status,
    summary: {
      coursesTotal: snap.coursesTotal,
      coursesDone: snap.coursesDone,
      filesDownloaded: snap.filesDownloaded,
      articlesArchived: snap.articlesArchived,
      bookmarksSaved: snap.bookmarksSaved,
      warningsCount: snap.warnings.length,
    },
  });
}

// ============================================================================
// Native OS Pickers & External URL Opener
// ============================================================================

const SAFE_EXTERNAL_URL_RE = /^https?:\/\//i;

export function isSafeExternalUrl(url: string): boolean {
  const trimmed = url.trim();
  if (!SAFE_EXTERNAL_URL_RE.test(trimmed)) return false;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      return false;
    }
    if (parsed.hostname.toLowerCase() === "locker-asset.localhost") {
      return false;
    }
    return true;
  } catch {
    return false;
  }
}

export async function pickDirectory(
  defaultPath?: string,
): Promise<string | null> {
  if (isTauriRuntime()) {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      defaultPath,
      title: "Select Locker Vault Folder",
    });
    return typeof selected === "string" ? selected : null;
  }
  // Standalone browser / test fallback
  return defaultPath || "~/Documents/Locker";
}

export async function pickLocalFile(options?: {
  title?: string;
  extensions?: string[];
}): Promise<string | null> {
  if (isTauriRuntime()) {
    const selected = await openDialog({
      directory: false,
      multiple: false,
      title: options?.title ?? "Attach Local Reading File",
      filters: options?.extensions
        ? [{ name: "Documents", extensions: options.extensions }]
        : undefined,
    });
    return typeof selected === "string" ? selected : null;
  }
  // Standalone fallback returns a realistic sample file path
  return "/Users/student/Downloads/cache-conscious-algorithms.pdf";
}

export async function openExternalUrl(url: string): Promise<void> {
  const trimmed = url.trim();
  if (!isSafeExternalUrl(trimmed)) {
    return;
  }
  if (isTauriRuntime()) {
    await openUrl(trimmed);
    return;
  }
  if (typeof window !== "undefined") {
    window.open(trimmed, "_blank", "noopener,noreferrer");
  }
}

// ============================================================================
// Typed IPC Commands (exact camelCase parameter contract)
// ============================================================================

export const ipc = {
  // --- Auth ---
  async authGetStatus(): Promise<AuthStatus> {
    if (isTauriRuntime()) {
      return invoke<AuthStatus>(IPC_COMMANDS.AUTH_GET_STATUS);
    }
    return (await getDemoProvider()).authGetStatus();
  },

  async authListAccounts(): Promise<CanvasAccount[]> {
    if (isTauriRuntime()) {
      return invoke<CanvasAccount[]>(IPC_COMMANDS.AUTH_LIST_ACCOUNTS);
    }
    return (await getDemoProvider()).authListAccounts();
  },

  async authStartSsoLogin(
    baseUrl: string,
    accountId?: string,
  ): Promise<AuthStatus> {
    if (isTauriRuntime()) {
      return invoke<AuthStatus>(IPC_COMMANDS.AUTH_START_SSO_LOGIN, {
        baseUrl,
        ...(accountId ? { accountId } : {}),
      });
    }
    return (await getDemoProvider()).authStartSsoLogin(baseUrl, accountId);
  },

  async authConnectPat(
    baseUrl: string,
    token: string,
    accountId?: string,
  ): Promise<AuthStatus> {
    if (isTauriRuntime()) {
      return invoke<AuthStatus>(IPC_COMMANDS.AUTH_CONNECT_PAT, {
        baseUrl,
        token,
        ...(accountId ? { accountId } : {}),
      });
    }
    return (await getDemoProvider()).authConnectPat(baseUrl, token, accountId);
  },

  async authValidateAccount(accountId: string): Promise<CanvasAccount> {
    if (isTauriRuntime()) {
      return invoke<CanvasAccount>(IPC_COMMANDS.AUTH_VALIDATE_ACCOUNT, {
        accountId,
      });
    }
    return (await getDemoProvider()).authValidateAccount(accountId);
  },

  async authDisconnect(accountId?: string): Promise<void> {
    if (isTauriRuntime()) {
      if (accountId) {
        return invoke<void>(IPC_COMMANDS.AUTH_DISCONNECT, { accountId });
      }
      return invoke<void>(IPC_COMMANDS.AUTH_DISCONNECT);
    }
    (await getDemoProvider()).authDisconnect(accountId);
  },

  async authRemoveAccount(
    accountId: string,
    deleteLocalCourses?: boolean,
  ): Promise<RemoveAccountResult> {
    if (isTauriRuntime()) {
      return invoke<RemoveAccountResult>(IPC_COMMANDS.AUTH_REMOVE_ACCOUNT, {
        accountId,
        ...(deleteLocalCourses !== undefined ? { deleteLocalCourses } : {}),
      });
    }
    return (await getDemoProvider()).authRemoveAccount(
      accountId,
      deleteLocalCourses,
    );
  },

  // --- Vault & Settings ---
  async vaultGetSettings(): Promise<VaultSettings> {
    if (isTauriRuntime()) {
      return invoke<VaultSettings>(IPC_COMMANDS.VAULT_GET_SETTINGS);
    }
    return (await getDemoProvider()).vaultGetSettings();
  },

  async vaultUpdateSettings(patch: VaultSettingsPatch): Promise<VaultSettings> {
    if (isTauriRuntime()) {
      return invoke<VaultSettings>(IPC_COMMANDS.VAULT_UPDATE_SETTINGS, {
        patch,
      });
    }
    const demo = await getDemoProvider();
    const updated = demo.vaultUpdateSettings(patch);
    emitLocalTauriEvent(
      TAURI_EVENTS.AUTO_SYNC_STATUS,
      demo.syncGetAutoStatus(),
    );
    return updated;
  },

  async vaultPreviewLayout(
    preset: LayoutPreset,
    customTemplate?: string,
  ): Promise<LayoutPreviewNode[]> {
    if (isTauriRuntime()) {
      return invoke<LayoutPreviewNode[]>(IPC_COMMANDS.VAULT_PREVIEW_LAYOUT, {
        preset,
        customTemplate: customTemplate ?? null,
      });
    }
    return (await getDemoProvider()).vaultPreviewLayout(preset, customTemplate);
  },

  async vaultPlanReorganize(
    preset: LayoutPreset,
    customTemplate?: string,
  ): Promise<ReorganizePlan> {
    if (isTauriRuntime()) {
      return invoke<ReorganizePlan>(IPC_COMMANDS.VAULT_PLAN_REORGANIZE, {
        preset,
        customTemplate: customTemplate ?? null,
      });
    }
    return (await getDemoProvider()).vaultPlanReorganize(
      preset,
      customTemplate,
    );
  },

  async vaultExecuteReorganize(
    preset: LayoutPreset,
    customTemplate?: string,
  ): Promise<ReorganizeResult> {
    if (isTauriRuntime()) {
      return invoke<ReorganizeResult>(IPC_COMMANDS.VAULT_EXECUTE_REORGANIZE, {
        preset,
        customTemplate: customTemplate ?? null,
      });
    }
    return (await getDemoProvider()).vaultExecuteReorganize(
      preset,
      customTemplate,
    );
  },

  async vaultRevealInOs(relativePath: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.VAULT_REVEAL_IN_OS, { relativePath });
    }
  },

  async vaultOpenInDefaultApp(relativePath: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.VAULT_OPEN_IN_DEFAULT_APP, {
        relativePath,
      });
    }
  },

  async vaultSeedDemo(): Promise<DemoSeedResult> {
    if (isTauriRuntime()) {
      return invoke<DemoSeedResult>(IPC_COMMANDS.VAULT_SEED_DEMO);
    }
    return (await getDemoProvider()).vaultSeedDemo();
  },

  // --- Sync ---
  async syncFetchRemoteCourses(
    accountId?: string,
  ): Promise<RemoteCourseSummary[]> {
    if (isTauriRuntime()) {
      if (accountId) {
        return invoke<RemoteCourseSummary[]>(
          IPC_COMMANDS.SYNC_FETCH_REMOTE_COURSES,
          { accountId },
        );
      }
      return invoke<RemoteCourseSummary[]>(
        IPC_COMMANDS.SYNC_FETCH_REMOTE_COURSES,
      );
    }
    return (await getDemoProvider()).syncFetchRemoteCourses(accountId);
  },

  async syncAddCourses(
    accountId: string,
    remoteCourseIds: number[],
    options?: SyncOptions,
  ): Promise<SyncStartResult> {
    if (isTauriRuntime()) {
      return invoke<SyncStartResult>(IPC_COMMANDS.SYNC_ADD_COURSES, {
        accountId,
        remoteCourseIds,
        options: options ?? null,
      });
    }
    const demo = await getDemoProvider();
    const result = demo.syncAddCourses(accountId, remoteCourseIds, options);
    emitDemoSyncSnapshot(demo, result.runId);
    emitLocalTauriEvent(
      TAURI_EVENTS.AUTO_SYNC_STATUS,
      demo.syncGetAutoStatus(),
    );
    return result;
  },

  async syncStart(
    courseIds: number[],
    options?: SyncOptions,
    accountId?: string,
  ): Promise<SyncStartResult> {
    if (isTauriRuntime()) {
      return invoke<SyncStartResult>(IPC_COMMANDS.SYNC_START, {
        courseIds,
        options: options ?? null,
        ...(accountId ? { accountId } : {}),
      });
    }
    const demo = await getDemoProvider();
    const result = demo.syncStart(courseIds, options, accountId);
    emitDemoSyncSnapshot(demo, result.runId);
    return result;
  },

  async syncPause(): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.SYNC_PAUSE);
    }
    (await getDemoProvider()).syncPause();
  },

  async syncResume(): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.SYNC_RESUME);
    }
    (await getDemoProvider()).syncResume();
  },

  async syncCancel(): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.SYNC_CANCEL);
    }
    (await getDemoProvider()).syncCancel();
  },

  async syncGetStatus(): Promise<SyncStateSnapshot> {
    if (isTauriRuntime()) {
      return invoke<SyncStateSnapshot>(IPC_COMMANDS.SYNC_GET_STATUS);
    }
    return (await getDemoProvider()).syncGetStatus();
  },

  async syncStartSmart(
    scope: SyncScope,
    forceFull?: boolean,
  ): Promise<SyncStartResult> {
    if (isTauriRuntime()) {
      return invoke<SyncStartResult>(IPC_COMMANDS.SYNC_START_SMART, {
        scope,
        forceFull: forceFull ?? null,
      });
    }
    const demo = await getDemoProvider();
    const result = demo.syncStartSmart(scope, forceFull);
    emitDemoSyncSnapshot(demo, result.runId);
    emitLocalTauriEvent(
      TAURI_EVENTS.AUTO_SYNC_STATUS,
      demo.syncGetAutoStatus(),
    );
    return result;
  },

  async syncGetAutoStatus(): Promise<AutoSyncStatus> {
    if (isTauriRuntime()) {
      return invoke<AutoSyncStatus>(IPC_COMMANDS.SYNC_GET_AUTO_STATUS);
    }
    return (await getDemoProvider()).syncGetAutoStatus();
  },

  async syncCheckNewCourses(): Promise<AutoSyncStatus> {
    if (isTauriRuntime()) {
      return invoke<AutoSyncStatus>(IPC_COMMANDS.SYNC_CHECK_NEW_COURSES);
    }
    const demo = await getDemoProvider();
    const status = demo.syncCheckNewCourses();
    emitLocalTauriEvent(TAURI_EVENTS.AUTO_SYNC_STATUS, status);
    return status;
  },

  async syncDismissDiscoveredCourse(
    accountId: string,
    canvasCourseId: number,
  ): Promise<AutoSyncStatus> {
    if (isTauriRuntime()) {
      return invoke<AutoSyncStatus>(
        IPC_COMMANDS.SYNC_DISMISS_DISCOVERED_COURSE,
        {
          accountId,
          canvasCourseId,
        },
      );
    }
    const demo = await getDemoProvider();
    const status = demo.syncDismissDiscoveredCourse(accountId, canvasCourseId);
    emitLocalTauriEvent(TAURI_EVENTS.AUTO_SYNC_STATUS, status);
    return status;
  },

  async courseSetSyncPolicy(
    courseId: number,
    policy: CourseSyncPolicy,
  ): Promise<CourseSummary> {
    if (isTauriRuntime()) {
      return invoke<CourseSummary>(IPC_COMMANDS.COURSE_SET_SYNC_POLICY, {
        courseId,
        policy,
      });
    }
    const demo = await getDemoProvider();
    const updated = demo.courseSetSyncPolicy(courseId, policy);
    emitLocalTauriEvent(
      TAURI_EVENTS.AUTO_SYNC_STATUS,
      demo.syncGetAutoStatus(),
    );
    return updated;
  },

  // --- Library & Readers ---
  async libraryGetDashboard(): Promise<DashboardSummary> {
    if (isTauriRuntime()) {
      return invoke<DashboardSummary>(IPC_COMMANDS.LIBRARY_GET_DASHBOARD);
    }
    return (await getDemoProvider()).libraryGetDashboard();
  },

  async libraryListCourses(): Promise<CourseSummary[]> {
    if (isTauriRuntime()) {
      return invoke<CourseSummary[]>(IPC_COMMANDS.LIBRARY_LIST_COURSES);
    }
    return (await getDemoProvider()).libraryListCourses();
  },

  async libraryGetCourseOverview(courseId: number): Promise<CourseOverview> {
    if (isTauriRuntime()) {
      return invoke<CourseOverview>(IPC_COMMANDS.LIBRARY_GET_COURSE_OVERVIEW, {
        courseId,
      });
    }
    return (await getDemoProvider()).libraryGetCourseOverview(courseId);
  },

  async libraryGetCourseModules(courseId: number): Promise<ModuleWithItems[]> {
    if (isTauriRuntime()) {
      return invoke<ModuleWithItems[]>(
        IPC_COMMANDS.LIBRARY_GET_COURSE_MODULES,
        { courseId },
      );
    }
    return (await getDemoProvider()).libraryGetCourseModules(courseId);
  },

  async libraryGetCourseLibrary(
    courseId: number,
    filter?: LibraryFilter,
  ): Promise<LibraryItem[]> {
    if (isTauriRuntime()) {
      return invoke<LibraryItem[]>(IPC_COMMANDS.LIBRARY_GET_COURSE_LIBRARY, {
        courseId,
        filter: filter ?? null,
      });
    }
    return (await getDemoProvider()).libraryGetCourseLibrary(courseId, filter);
  },

  async libraryGetPageDetail(pageId: string): Promise<PageDetail> {
    if (isTauriRuntime()) {
      return invoke<PageDetail>(IPC_COMMANDS.LIBRARY_GET_PAGE_DETAIL, {
        pageId,
      });
    }
    return (await getDemoProvider()).libraryGetPageDetail(pageId);
  },

  async libraryGetCourseAssignments(
    courseId: number,
  ): Promise<AssignmentWithSubmissionSummary[]> {
    if (isTauriRuntime()) {
      return invoke<AssignmentWithSubmissionSummary[]>(
        IPC_COMMANDS.LIBRARY_GET_COURSE_ASSIGNMENTS,
        { courseId },
      );
    }
    return (await getDemoProvider()).libraryGetCourseAssignments(courseId);
  },

  async libraryGetAssignmentDetail(
    assignmentId: number,
  ): Promise<AssignmentDetail> {
    if (isTauriRuntime()) {
      return invoke<AssignmentDetail>(
        IPC_COMMANDS.LIBRARY_GET_ASSIGNMENT_DETAIL,
        { assignmentId },
      );
    }
    return (await getDemoProvider()).libraryGetAssignmentDetail(assignmentId);
  },

  async libraryGetGlobalMyWork(
    filter?: MyWorkFilter,
  ): Promise<GlobalSubmissionEntry[]> {
    if (isTauriRuntime()) {
      return invoke<GlobalSubmissionEntry[]>(
        IPC_COMMANDS.LIBRARY_GET_GLOBAL_MY_WORK,
        { filter: filter ?? null },
      );
    }
    return (await getDemoProvider()).libraryGetGlobalMyWork(filter);
  },

  async libraryGetCoursePosts(
    courseId: number,
    postType?: PostType,
  ): Promise<PostSummary[]> {
    if (isTauriRuntime()) {
      return invoke<PostSummary[]>(IPC_COMMANDS.LIBRARY_GET_COURSE_POSTS, {
        courseId,
        postType: postType ?? null,
      });
    }
    return (await getDemoProvider()).libraryGetCoursePosts(courseId, postType);
  },

  async libraryGetPostDetail(postId: number): Promise<PostDetail> {
    if (isTauriRuntime()) {
      return invoke<PostDetail>(IPC_COMMANDS.LIBRARY_GET_POST_DETAIL, {
        postId,
      });
    }
    return (await getDemoProvider()).libraryGetPostDetail(postId);
  },

  async libraryGetLinkedResourceDetail(
    resourceId: string,
  ): Promise<LinkedResourceDetail> {
    if (isTauriRuntime()) {
      return invoke<LinkedResourceDetail>(
        IPC_COMMANDS.LIBRARY_GET_LINKED_RESOURCE_DETAIL,
        { resourceId },
      );
    }
    return (await getDemoProvider()).libraryGetLinkedResourceDetail(resourceId);
  },

  async libraryAttachLocalFileToResource(
    resourceId: string,
    sourceFilePath: string,
  ): Promise<LinkedResourceDetail> {
    if (isTauriRuntime()) {
      return invoke<LinkedResourceDetail>(
        IPC_COMMANDS.LIBRARY_ATTACH_LOCAL_FILE_TO_RESOURCE,
        { resourceId, sourceFilePath },
      );
    }
    return (await getDemoProvider()).libraryAttachLocalFileToResource(
      resourceId,
      sourceFilePath,
    );
  },

  async libraryAttachLocalSubmission(
    assignmentId: number,
    filePaths: string[],
  ): Promise<AssignmentDetail> {
    if (isTauriRuntime()) {
      return invoke<AssignmentDetail>(
        IPC_COMMANDS.LIBRARY_ATTACH_LOCAL_SUBMISSION,
        { assignmentId, filePaths },
      );
    }
    return (await getDemoProvider()).libraryAttachLocalSubmission(
      assignmentId,
      filePaths,
    );
  },

  async libraryReadTextFile(relativePath: string): Promise<TextFileContent> {
    if (isTauriRuntime()) {
      return invoke<TextFileContent>(IPC_COMMANDS.LIBRARY_READ_TEXT_FILE, {
        relativePath,
      });
    }
    return (await getDemoProvider()).libraryReadTextFile(relativePath);
  },

  // --- External Platform Connectors ---
  async connectorListAccounts(): Promise<ExternalAccount[]> {
    if (isTauriRuntime()) {
      return invoke<ExternalAccount[]>(IPC_COMMANDS.CONNECTOR_LIST_ACCOUNTS);
    }
    return (await getDemoProvider()).connectorListAccounts();
  },

  async connectorConnectGradescopeWebview(
    baseUrl?: string,
  ): Promise<ExternalAccount> {
    if (isTauriRuntime()) {
      return invoke<ExternalAccount>(
        IPC_COMMANDS.CONNECTOR_CONNECT_GRADESCOPE_WEBVIEW,
        baseUrl ? { baseUrl } : {},
      );
    }
    return (await getDemoProvider()).connectorConnectGradescopeWebview(baseUrl);
  },

  async connectorDisconnect(accountId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.CONNECTOR_DISCONNECT, { accountId });
    }
    (await getDemoProvider()).connectorDisconnect(accountId);
  },

  async connectorRemoveAccount(
    accountId: string,
    deleteLocalData: boolean,
  ): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.CONNECTOR_REMOVE_ACCOUNT, {
        accountId,
        deleteLocalData,
      });
    }
    (await getDemoProvider()).connectorRemoveAccount(
      accountId,
      deleteLocalData,
    );
  },

  async connectorFetchRemoteCourses(
    accountId: string,
  ): Promise<ExternalCourseLink[]> {
    if (isTauriRuntime()) {
      return invoke<ExternalCourseLink[]>(
        IPC_COMMANDS.CONNECTOR_FETCH_REMOTE_COURSES,
        { accountId },
      );
    }
    return (await getDemoProvider()).connectorFetchRemoteCourses(accountId);
  },

  async connectorLinkCourse(
    linkId: string,
    courseId: number | null,
    syncEnabled: boolean,
  ): Promise<ExternalCourseLink> {
    if (isTauriRuntime()) {
      return invoke<ExternalCourseLink>(IPC_COMMANDS.CONNECTOR_LINK_COURSE, {
        linkId,
        courseId,
        syncEnabled,
      });
    }
    return (await getDemoProvider()).connectorLinkCourse(
      linkId,
      courseId,
      syncEnabled,
    );
  },

  async connectorLinkSubmission(
    externalSubmissionId: string,
    assignmentId: number | null,
  ): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.CONNECTOR_LINK_SUBMISSION, {
        externalSubmissionId,
        assignmentId,
      });
    }
    (await getDemoProvider()).connectorLinkSubmission(
      externalSubmissionId,
      assignmentId,
    );
  },

  async connectorListExternalSubmissions(
    courseId: number,
  ): Promise<ExternalSubmissionDto[]> {
    if (isTauriRuntime()) {
      return invoke<ExternalSubmissionDto[]>(
        IPC_COMMANDS.CONNECTOR_LIST_EXTERNAL_SUBMISSIONS,
        { courseId },
      );
    }
    return (await getDemoProvider()).connectorListExternalSubmissions(courseId);
  },

  async connectorSyncStart(params?: {
    accountId?: string;
    courseId?: number;
  }): Promise<ExternalSyncRunSnapshot> {
    if (isTauriRuntime()) {
      return invoke<ExternalSyncRunSnapshot>(
        IPC_COMMANDS.CONNECTOR_SYNC_START,
        {
          ...(params?.accountId ? { accountId: params.accountId } : {}),
          ...(params?.courseId !== undefined
            ? { courseId: params.courseId }
            : {}),
        },
      );
    }
    return (await getDemoProvider()).connectorSyncStart(params, {
      onProgress: (ev) =>
        emitLocalTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_PROGRESS, ev),
      onFinished: (ev) =>
        emitLocalTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED, ev),
    });
  },

  async connectorSyncGetStatus(): Promise<ExternalSyncRunSnapshot> {
    if (isTauriRuntime()) {
      return invoke<ExternalSyncRunSnapshot>(
        IPC_COMMANDS.CONNECTOR_SYNC_GET_STATUS,
      );
    }
    return (await getDemoProvider()).connectorSyncGetStatus();
  },

  async connectorSyncCancel(): Promise<ExternalSyncRunSnapshot> {
    if (isTauriRuntime()) {
      return invoke<ExternalSyncRunSnapshot>(
        IPC_COMMANDS.CONNECTOR_SYNC_CANCEL,
      );
    }
    return (await getDemoProvider()).connectorSyncCancel((ev) =>
      emitLocalTauriEvent(TAURI_EVENTS.EXTERNAL_SYNC_FINISHED, ev),
    );
  },

  async connectorDiagnoseGradescopeSubmission(params: {
    accountId: string;
    courseId: string;
    assignmentId: string;
    submissionId: string;
  }): Promise<GradescopeDomDiagnostic> {
    if (isTauriRuntime()) {
      return invoke<GradescopeDomDiagnostic>(
        IPC_COMMANDS.CONNECTOR_DIAGNOSE_GRADESCOPE_SUBMISSION,
        params,
      );
    }
    return (await getDemoProvider()).connectorDiagnoseGradescopeSubmission(
      params,
    );
  },

  // --- Search ---
  async searchQuery(
    query: string,
    filters?: SearchFilters,
  ): Promise<SearchResponse> {
    if (isTauriRuntime()) {
      return invoke<SearchResponse>(IPC_COMMANDS.SEARCH_QUERY, {
        query,
        filters: filters ?? null,
      });
    }
    return (await getDemoProvider()).searchQuery(query, filters);
  },

  // --- Gemini Notebook ---
  async notebookGetAuthStatus(): Promise<GeminiAuthStatus> {
    if (isTauriRuntime()) {
      return invoke<GeminiAuthStatus>(IPC_COMMANDS.NOTEBOOK_GET_AUTH_STATUS);
    }
    return (await getDemoProvider()).notebookGetAuthStatus();
  },

  async notebookConnectGoogle(): Promise<GeminiAuthStatus> {
    if (isTauriRuntime()) {
      return invoke<GeminiAuthStatus>(IPC_COMMANDS.NOTEBOOK_CONNECT_GOOGLE);
    }
    return (await getDemoProvider()).notebookConnectGoogle();
  },

  async notebookDisconnectGoogle(): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.NOTEBOOK_DISCONNECT_GOOGLE);
    }
    (await getDemoProvider()).notebookDisconnectGoogle();
  },

  async notebookSaveCustomOAuthConfig(
    config: CustomGoogleOAuthConfigInput,
  ): Promise<GeminiAuthStatus> {
    if (isTauriRuntime()) {
      return invoke<GeminiAuthStatus>(
        IPC_COMMANDS.NOTEBOOK_SAVE_CUSTOM_OAUTH_CONFIG,
        { config },
      );
    }
    return (await getDemoProvider()).notebookSaveCustomOAuthConfig(config);
  },

  async notebookClearCustomOAuthConfig(): Promise<GeminiAuthStatus> {
    if (isTauriRuntime()) {
      return invoke<GeminiAuthStatus>(
        IPC_COMMANDS.NOTEBOOK_CLEAR_CUSTOM_OAUTH_CONFIG,
      );
    }
    return (await getDemoProvider()).notebookClearCustomOAuthConfig();
  },

  async notebookSetPlanTier(tier: GeminiPlanTier): Promise<GeminiAuthStatus> {
    if (isTauriRuntime()) {
      return invoke<GeminiAuthStatus>(IPC_COMMANDS.NOTEBOOK_SET_PLAN_TIER, {
        tier,
      });
    }
    return (await getDemoProvider()).notebookSetPlanTier(tier);
  },

  async notebookListCourseNotebooks(
    courseId: number,
  ): Promise<CourseNotebookSummary[]> {
    if (isTauriRuntime()) {
      return invoke<CourseNotebookSummary[]>(
        IPC_COMMANDS.NOTEBOOK_LIST_COURSE_NOTEBOOKS,
        { courseId },
      );
    }
    return (await getDemoProvider()).notebookListCourseNotebooks(courseId);
  },

  async notebookPlanExport(
    request: NotebookExportPlanRequest,
  ): Promise<NotebookExportPlan> {
    if (isTauriRuntime()) {
      return invoke<NotebookExportPlan>(IPC_COMMANDS.NOTEBOOK_PLAN_EXPORT, {
        request,
      });
    }
    return (await getDemoProvider()).notebookPlanExport(request);
  },

  async notebookStartExport(
    request: NotebookExportStartRequest,
  ): Promise<NotebookExportStartResult> {
    if (isTauriRuntime()) {
      return invoke<NotebookExportStartResult>(
        IPC_COMMANDS.NOTEBOOK_START_EXPORT,
        { request },
      );
    }
    return (await getDemoProvider()).notebookStartExport(request, {
      onProgress: (snap) =>
        emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_PROGRESS, snap),
      onFinished: (ev) =>
        emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED, ev),
    });
  },

  async notebookPlanAppend(
    notebookRecordId: string,
    scopeOverride?: NotebookScopeSelection,
    recipeOverride?: NotebookContentRecipe,
  ): Promise<NotebookAppendPlan> {
    if (isTauriRuntime()) {
      return invoke<NotebookAppendPlan>(IPC_COMMANDS.NOTEBOOK_PLAN_APPEND, {
        notebookRecordId,
        ...(scopeOverride !== undefined ? { scopeOverride } : {}),
        ...(recipeOverride !== undefined ? { recipeOverride } : {}),
      });
    }
    return (await getDemoProvider()).notebookPlanAppend(
      notebookRecordId,
      scopeOverride,
      recipeOverride,
    );
  },

  async notebookStartAppend(
    request: NotebookAppendStartRequest,
  ): Promise<NotebookExportStartResult> {
    if (isTauriRuntime()) {
      return invoke<NotebookExportStartResult>(
        IPC_COMMANDS.NOTEBOOK_START_APPEND,
        { request },
      );
    }
    return (await getDemoProvider()).notebookStartAppend(request, {
      onProgress: (snap) =>
        emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_PROGRESS, snap),
      onFinished: (ev) =>
        emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED, ev),
    });
  },

  async notebookGetExportStatus(): Promise<NotebookExportRunSnapshot> {
    if (isTauriRuntime()) {
      return invoke<NotebookExportRunSnapshot>(
        IPC_COMMANDS.NOTEBOOK_GET_EXPORT_STATUS,
      );
    }
    return (await getDemoProvider()).notebookGetExportStatus();
  },

  async notebookCancelExport(): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.NOTEBOOK_CANCEL_EXPORT);
    }
    (await getDemoProvider()).notebookCancelExport((ev) =>
      emitLocalTauriEvent(TAURI_EVENTS.NOTEBOOK_EXPORT_FINISHED, ev),
    );
  },

  async notebookRemoveCourseNotebook(notebookRecordId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.NOTEBOOK_REMOVE_COURSE_NOTEBOOK, {
        notebookRecordId,
      });
    }
    (await getDemoProvider()).notebookRemoveCourseNotebook(notebookRecordId);
  },

  async notebookRenameCourseNotebook(
    notebookRecordId: string,
    title: string,
  ): Promise<NotebookRenameResult> {
    if (isTauriRuntime()) {
      return invoke<NotebookRenameResult>(
        IPC_COMMANDS.NOTEBOOK_RENAME_COURSE_NOTEBOOK,
        { notebookRecordId, title },
      );
    }
    return (await getDemoProvider()).notebookRenameCourseNotebook(
      notebookRecordId,
      title,
    );
  },

  async notebookRevealPackDir(packPath: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.NOTEBOOK_REVEAL_PACK_DIR, { packPath });
    }
  },

  // --- App Info & Release Updates ---
  async appGetInfo(): Promise<AppBuildInfo> {
    if (isTauriRuntime()) {
      return invoke<AppBuildInfo>(IPC_COMMANDS.APP_GET_INFO);
    }
    return (await getDemoProvider()).appGetInfo();
  },

  async appCheckForUpdates(force?: boolean): Promise<UpdateCheckResult> {
    if (isTauriRuntime()) {
      return invoke<UpdateCheckResult>(IPC_COMMANDS.APP_CHECK_FOR_UPDATES, {
        force: Boolean(force),
      });
    }
    return (await getDemoProvider()).appCheckForUpdates(Boolean(force));
  },

  async appInstallUpdate(manifestUrl: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>(IPC_COMMANDS.APP_INSTALL_UPDATE, { manifestUrl });
    }
    return (await getDemoProvider()).appInstallUpdate(manifestUrl, {
      onProgress: (progress) =>
        emitLocalTauriEvent(TAURI_EVENTS.UPDATE_PROGRESS, progress),
    });
  },
};
