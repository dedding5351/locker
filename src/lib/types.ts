/**
 * Canonical TypeScript IPC contract matching:
 * - `src-tauri/src/error.rs`
 * - `src-tauri/src/models.rs`
 *
 * Single source of truth shared across frontend UI components, state stores,
 * demo fixture providers, and Tauri `invoke()` / `listen()` calls.
 */

// ============================================================================
// IPC Command & Event Constants
// ============================================================================

export const IPC_COMMANDS = {
  // Auth
  AUTH_GET_STATUS: "auth_get_status",
  AUTH_LIST_ACCOUNTS: "auth_list_accounts",
  AUTH_START_SSO_LOGIN: "auth_start_sso_login",
  AUTH_CONNECT_PAT: "auth_connect_pat",
  AUTH_VALIDATE_ACCOUNT: "auth_validate_account",
  AUTH_DISCONNECT: "auth_disconnect",
  AUTH_REMOVE_ACCOUNT: "auth_remove_account",

  // Vault & Settings
  VAULT_GET_SETTINGS: "vault_get_settings",
  VAULT_UPDATE_SETTINGS: "vault_update_settings",
  VAULT_PREVIEW_LAYOUT: "vault_preview_layout",
  VAULT_PLAN_REORGANIZE: "vault_plan_reorganize",
  VAULT_EXECUTE_REORGANIZE: "vault_execute_reorganize",
  VAULT_REVEAL_IN_OS: "vault_reveal_in_os",
  VAULT_OPEN_IN_DEFAULT_APP: "vault_open_in_default_app",
  VAULT_SEED_DEMO: "vault_seed_demo",

  // Sync
  SYNC_FETCH_REMOTE_COURSES: "sync_fetch_remote_courses",
  SYNC_ADD_COURSES: "sync_add_courses",
  SYNC_START: "sync_start",
  SYNC_START_SMART: "sync_start_smart",
  SYNC_PAUSE: "sync_pause",
  SYNC_RESUME: "sync_resume",
  SYNC_CANCEL: "sync_cancel",
  SYNC_GET_STATUS: "sync_get_status",
  SYNC_GET_AUTO_STATUS: "sync_get_auto_status",
  SYNC_CHECK_NEW_COURSES: "sync_check_new_courses",
  SYNC_DISMISS_DISCOVERED_COURSE: "sync_dismiss_discovered_course",
  COURSE_SET_SYNC_POLICY: "course_set_sync_policy",

  // Library & Readers
  LIBRARY_GET_DASHBOARD: "library_get_dashboard",
  LIBRARY_LIST_COURSES: "library_list_courses",
  LIBRARY_GET_COURSE_OVERVIEW: "library_get_course_overview",
  LIBRARY_GET_COURSE_MODULES: "library_get_course_modules",
  LIBRARY_GET_COURSE_LIBRARY: "library_get_course_library",
  LIBRARY_GET_PAGE_DETAIL: "library_get_page_detail",
  LIBRARY_GET_COURSE_ASSIGNMENTS: "library_get_course_assignments",
  LIBRARY_GET_ASSIGNMENT_DETAIL: "library_get_assignment_detail",
  LIBRARY_GET_GLOBAL_MY_WORK: "library_get_global_my_work",
  LIBRARY_GET_COURSE_POSTS: "library_get_course_posts",
  LIBRARY_GET_POST_DETAIL: "library_get_post_detail",
  LIBRARY_GET_LINKED_RESOURCE_DETAIL: "library_get_linked_resource_detail",
  LIBRARY_ATTACH_LOCAL_FILE_TO_RESOURCE:
    "library_attach_local_file_to_resource",
  LIBRARY_ATTACH_LOCAL_SUBMISSION: "library_attach_local_submission",
  LIBRARY_READ_TEXT_FILE: "library_read_text_file",

  // External Platform Connectors
  CONNECTOR_LIST_ACCOUNTS: "connector_list_accounts",
  CONNECTOR_CONNECT_GRADESCOPE_WEBVIEW: "connector_connect_gradescope_webview",
  CONNECTOR_DISCONNECT: "connector_disconnect",
  CONNECTOR_REMOVE_ACCOUNT: "connector_remove_account",
  CONNECTOR_FETCH_REMOTE_COURSES: "connector_fetch_remote_courses",
  CONNECTOR_LINK_COURSE: "connector_link_course",
  CONNECTOR_LINK_SUBMISSION: "connector_link_submission",
  CONNECTOR_LIST_EXTERNAL_SUBMISSIONS: "connector_list_external_submissions",
  CONNECTOR_SYNC_START: "connector_sync_start",
  CONNECTOR_SYNC_GET_STATUS: "connector_sync_get_status",
  CONNECTOR_SYNC_CANCEL: "connector_sync_cancel",
  CONNECTOR_DIAGNOSE_GRADESCOPE_SUBMISSION:
    "connector_diagnose_gradescope_submission",

  // Search
  SEARCH_QUERY: "search_query",

  // Gemini Notebook
  NOTEBOOK_GET_AUTH_STATUS: "notebook_get_auth_status",
  NOTEBOOK_CONNECT_GOOGLE: "notebook_connect_google",
  NOTEBOOK_DISCONNECT_GOOGLE: "notebook_disconnect_google",
  NOTEBOOK_SAVE_CUSTOM_OAUTH_CONFIG: "notebook_save_custom_oauth_config",
  NOTEBOOK_CLEAR_CUSTOM_OAUTH_CONFIG: "notebook_clear_custom_oauth_config",
  NOTEBOOK_SET_PLAN_TIER: "notebook_set_plan_tier",
  NOTEBOOK_LIST_COURSE_NOTEBOOKS: "notebook_list_course_notebooks",
  NOTEBOOK_PLAN_EXPORT: "notebook_plan_export",
  NOTEBOOK_START_EXPORT: "notebook_start_export",
  NOTEBOOK_PLAN_APPEND: "notebook_plan_append",
  NOTEBOOK_START_APPEND: "notebook_start_append",
  NOTEBOOK_GET_EXPORT_STATUS: "notebook_get_export_status",
  NOTEBOOK_CANCEL_EXPORT: "notebook_cancel_export",
  NOTEBOOK_REMOVE_COURSE_NOTEBOOK: "notebook_remove_course_notebook",
  NOTEBOOK_RENAME_COURSE_NOTEBOOK: "notebook_rename_course_notebook",
  NOTEBOOK_REVEAL_PACK_DIR: "notebook_reveal_pack_dir",

  // App Info & Release Updates
  APP_GET_INFO: "app_get_info",
  APP_CHECK_FOR_UPDATES: "app_check_for_updates",
  APP_INSTALL_UPDATE: "app_install_update",
} as const;

export type IpcCommandName = (typeof IPC_COMMANDS)[keyof typeof IPC_COMMANDS];

export const TAURI_EVENTS = {
  SYNC_PROGRESS: "sync:progress",
  SYNC_COURSE_UPDATED: "sync:course_updated",
  SYNC_WARNING: "sync:warning",
  SYNC_AUTH_REQUIRED: "sync:auth_required",
  SYNC_FINISHED: "sync:finished",
  AUTO_SYNC_STATUS: "sync:auto_status",
  EXTERNAL_SYNC_PROGRESS: "external_sync:progress",
  EXTERNAL_SYNC_FINISHED: "external_sync:finished",
  NOTEBOOK_EXPORT_PROGRESS: "notebook_export:progress",
  NOTEBOOK_EXPORT_FINISHED: "notebook_export:finished",
  UPDATE_PROGRESS: "locker://update-progress",
} as const;

export type TauriEventName = (typeof TAURI_EVENTS)[keyof typeof TAURI_EVENTS];

// ============================================================================
// Errors
// ============================================================================

export type LockerErrorCode =
  | "AUTH_REQUIRED"
  | "NETWORK"
  | "CANVAS_FORBIDDEN"
  | "VAULT_IO"
  | "DB"
  | "INVALID_INPUT"
  | "CANCELLED"
  | "INTERNAL";

export interface LockerErrorPayload {
  code: LockerErrorCode;
  message: string;
  details?: string;
}

// ============================================================================
// Auth
// ============================================================================

export type AuthMethod = "sso_cookie" | "pat" | "demo";

export type SessionState = "connected" | "disconnected" | "expired" | "demo";

export interface InstitutionInfo {
  id: string;
  baseUrl: string;
  displayName: string;
  authMethod: AuthMethod;
  canvasUserId: number | null;
  userName: string | null;
  userEmail: string | null;
  userAvatarUrl: string | null;
  lastVerifiedAt: string | null;
  createdAt: string;
}

export interface AuthStatus {
  authenticated: boolean;
  sessionState: SessionState;
  institution: InstitutionInfo | null;
}

export interface CanvasAccount {
  id: string;
  baseUrl: string;
  displayName: string;
  authMethod: AuthMethod;
  sessionState: SessionState;
  canvasUserId: number | null;
  userName: string | null;
  userEmail: string | null;
  userAvatarUrl: string | null;
  lastVerifiedAt: string | null;
  lastSyncedAt: string | null;
  createdAt: string;
  syncedCoursesCount: number;
}

export interface RemoveAccountResult {
  accountId: string;
  removedCoursesCount: number;
}

// ============================================================================
// Vault & Settings
// ============================================================================

export type LayoutPreset =
  "term_course_category" | "course_module" | "term_course_flat" | "custom";

export type ThemePreference = "system" | "light" | "dark";

export type TermDisplayStyle =
  "season_year" | "year_season" | "short_code" | "original";

export type AutoSyncCadence =
  "off" | "on_launch" | "every_6_hours" | "every_12_hours" | "daily";

export type AutoDiscoverMode = "off" | "notify" | "auto_add_active";

export type CourseActivityStatus = "active_today" | "upcoming" | "archived";

export type CourseSyncPolicy = "auto" | "always" | "manual";

export type SyncScope = "active" | "all";

export type SyncTrigger = "manual" | "auto";

export interface VaultSettings {
  vaultRoot: string;
  layoutPreset: LayoutPreset;
  layoutTemplate: string;
  saveHtmlOnDisk: boolean;
  harvestExternalPdfs: boolean;
  harvestWebArticles: boolean;
  harvestCourseSitePdfs?: boolean;
  maxExternalFileMb: number;
  theme: ThemePreference;
  termDisplayStyle: TermDisplayStyle;
  onboardingCompleted: boolean;
  autoSyncEnabled?: boolean;
  autoSyncCadence?: AutoSyncCadence;
  autoSyncIncludeExternal?: boolean;
  autoDiscoverCourses?: AutoDiscoverMode;
  autoCheckUpdates?: boolean;
  skippedUpdateVersion?: string | null;
  updateSnoozedUntil?: string | null;
  lastUpdateCheckAt?: string | null;
  lastSeenAppVersion?: string | null;
}

export type VaultSettingsPatch = Partial<VaultSettings>;

export interface LayoutPreviewNode {
  name: string;
  relativePath: string;
  isDir: boolean;
  children: LayoutPreviewNode[];
}

export interface PathMove {
  entityKind: string;
  entityId: string;
  fromPath: string;
  toPath: string;
}

export interface ReorganizePlan {
  fromPreset: LayoutPreset;
  toPreset: LayoutPreset;
  toTemplate: string;
  moves: PathMove[];
  totalFiles: number;
  unchangedFiles: number;
  warnings: string[];
}

export interface ReorganizeResult {
  movedFiles: number;
  prunedDirs: number;
  rewrittenMarkdownFiles: number;
  warnings: string[];
}

export interface DemoSeedResult {
  vaultRoot: string;
  coursesCount: number;
}

// ============================================================================
// Sync & Streaming Events
// ============================================================================

export type EnrollmentState = "active" | "completed" | "invited" | "other";

export type CourseSyncStatus =
  "pending" | "syncing" | "synced" | "partial" | "error";

export interface RemoteCourseSummary {
  id: number;
  accountId?: string;
  localCourseId?: number | null;
  courseCode: string;
  name: string;
  termId: number | null;
  termName: string;
  termStartAt?: string | null;
  termEndAt?: string | null;
  enrollmentState: EnrollmentState;
  workflowState: string;
  startAt: string | null;
  endAt: string | null;
  instructorNames: string[];
  accessRestricted: boolean;
  alreadySynced: boolean;
  alreadyAdded?: boolean;
  syncStatus?: CourseSyncStatus | null;
  lastSyncedAt: string | null;
  activityStatus?: CourseActivityStatus;
  activityReason?: string | null;
}

export interface DiscoveredCourse {
  accountId: string;
  institutionName: string;
  canvasCourseId: number;
  courseCode: string;
  name: string;
  termName: string;
  termStartAt?: string | null;
  termEndAt?: string | null;
  startAt?: string | null;
  endAt?: string | null;
  instructorNames: string[];
  activityReason: string;
  discoveredAt: string;
}

export interface AutoSyncStatus {
  enabled: boolean;
  cadence: AutoSyncCadence;
  discoverMode: AutoDiscoverMode;
  includeExternal: boolean;
  checkingDiscovery: boolean;
  lastAutoSyncAt: string | null;
  nextAutoSyncAt: string | null;
  lastDiscoveryAt: string | null;
  lastAutoSyncSummary: string | null;
  activeCoursesCount: number;
  archivedCoursesCount: number;
  discoveredCourses: DiscoveredCourse[];
}

export interface SyncOptions {
  harvestExternalPdfs?: boolean;
  harvestWebArticles?: boolean;
  harvestCourseSitePdfs?: boolean;
  maxExternalFileMb?: number;
  saveHtmlOnDisk?: boolean;
  forceFullResync?: boolean;
  trigger?: SyncTrigger;
}

export interface SyncStartResult {
  runId: string;
}

export type SyncRunStatus =
  | "idle"
  | "running"
  | "paused"
  | "paused_auth"
  | "completed"
  | "partial"
  | "cancelled"
  | "failed";

export type SyncStage =
  | "syllabus"
  | "modules"
  | "pages"
  | "files"
  | "assignments"
  | "posts"
  | "quizzes"
  | "embedded_files"
  | "downloads"
  | "harvester"
  | "index"
  | "done";

export interface SyncCourseProgress {
  courseId: number;
  institutionId?: string | null;
  institutionName?: string | null;
  courseCode: string;
  courseName: string;
  syncStatus: CourseSyncStatus;
  stage: SyncStage | null;
  message: string | null;
  filesDownloaded: number;
  articlesArchived: number;
  bookmarksSaved: number;
  warnings: string[];
}

export interface SyncSummary {
  coursesTotal: number;
  coursesDone: number;
  filesDownloaded: number;
  articlesArchived: number;
  bookmarksSaved: number;
  warningsCount: number;
}

export interface SyncStateSnapshot {
  runId: string | null;
  status: SyncRunStatus;
  startedAt: string | null;
  finishedAt: string | null;
  activeAccountId?: string | null;
  activeCourseId: number | null;
  activeCourseName: string | null;
  stage: SyncStage | null;
  message: string | null;
  coursesTotal: number;
  coursesDone: number;
  filesDownloaded: number;
  articlesArchived: number;
  bookmarksSaved: number;
  currentItemProgress: number | null;
  courses: SyncCourseProgress[];
  warnings: SyncWarningEvent[];
  authRequiredReason: string | null;
  authRequiredAccountId?: string | null;
  authRequiredInstitutionName?: string | null;
  authRequiredInstitutionUrl?: string | null;
  authRequiredAuthMethod?: AuthMethod | null;
}

export interface SyncProgressEvent {
  runId: string;
  accountId?: string | null;
  activeCourseId: number | null;
  activeCourseName: string | null;
  stage: SyncStage;
  message: string;
  coursesDone: number;
  coursesTotal: number;
  filesDownloaded: number;
  articlesArchived: number;
  bookmarksSaved: number;
  currentItemProgress: number | null;
}

export interface SyncCourseUpdatedEvent {
  accountId?: string | null;
  courseId: number;
  syncStatus: CourseSyncStatus;
  lastSyncedAt: string | null;
}

export interface SyncWarningEvent {
  runId: string;
  accountId?: string | null;
  courseId: number | null;
  stage: SyncStage;
  message: string;
}

export interface SyncAuthRequiredEvent {
  runId: string;
  accountId?: string | null;
  institutionName?: string | null;
  institutionUrl: string;
  authMethod?: AuthMethod | null;
  reason: string;
}

export interface SyncFinishedEvent {
  runId: string;
  status: SyncRunStatus;
  summary: SyncSummary;
}

export interface TauriEventPayloadMap {
  "sync:progress": SyncProgressEvent;
  "sync:course_updated": SyncCourseUpdatedEvent;
  "sync:warning": SyncWarningEvent;
  "sync:auth_required": SyncAuthRequiredEvent;
  "sync:finished": SyncFinishedEvent;
  "sync:auto_status": AutoSyncStatus;
  "external_sync:progress": ExternalSyncProgressEvent;
  "external_sync:finished": ExternalSyncFinishedEvent;
  "notebook_export:progress": NotebookExportRunSnapshot;
  "notebook_export:finished": NotebookExportFinishedEvent;
  "locker://update-progress": UpdateInstallProgress;
}

// ============================================================================
// Library & Readers
// ============================================================================

export interface RecentItem {
  entityKind: string;
  entityId: string;
  courseId: number;
  courseCode: string;
  courseName: string;
  title: string;
  subtitle: string | null;
  updatedAt: string | null;
  localPath: string | null;
  assetUrl: string | null;
}

export interface CourseSummary {
  id: number;
  canvasCourseId?: number;
  institutionId: string;
  institutionName?: string;
  institutionBaseUrl?: string;
  courseCode: string;
  name: string;
  termId: number | null;
  termName: string;
  termStartAt?: string | null;
  termEndAt?: string | null;
  enrollmentState: EnrollmentState;
  workflowState: string;
  startAt: string | null;
  endAt: string | null;
  instructorNames: string[];
  accentHue: number;
  selectedForSync: boolean;
  syncStatus: CourseSyncStatus;
  lastSyncedAt: string | null;
  modulesCount: number;
  filesCount: number;
  linkedResourcesCount: number;
  assignmentsCount: number;
  submissionsCount: number;
  postsCount: number;
  autoSyncPolicy?: CourseSyncPolicy;
  activityStatus?: CourseActivityStatus;
  activityReason?: string | null;
  autoSyncEligible?: boolean;
}

export interface DashboardSummary {
  coursesArchived: number;
  totalFiles: number;
  totalArchivedArticles: number;
  totalBookmarks: number;
  totalSubmissions: number;
  lastSyncedAt: string | null;
  recentItems: RecentItem[];
  courses: CourseSummary[];
}

export interface CourseOverview {
  course: CourseSummary;
  syllabusMarkdown: string | null;
  syllabusMdPath: string | null;
  syllabusSnapshotAssetUrl: string | null;
  syllabusReferencedResources: LinkedResourceSummary[];
  latestAnnouncements: PostSummary[];
  recentFiles: LibraryItem[];
  vaultCourseRelativePath: string | null;
  externalTools?: CourseExternalTool[];
}

export interface ModuleItemDto {
  id: number;
  moduleId: number;
  courseId: number;
  title: string;
  itemType: string;
  position: number;
  indent: number;
  contentId: number | null;
  pageUrl: string | null;
  pageId: string | null;
  externalUrl: string | null;
  htmlUrl?: string | null;
  sessionlessLaunchUrl?: string | null;
  linkedResourceId: string | null;
  localStatus: string | null;
  contentType: string | null;
  localPath: string | null;
  assetUrl: string | null;
}

export interface ModuleWithItems {
  id: number;
  courseId: number;
  name: string;
  position: number;
  published: boolean;
  items: ModuleItemDto[];
}

export type LibraryItemCategory =
  | "all"
  | "pdfs"
  | "slides"
  | "documents"
  | "archived_articles"
  | "code_data"
  | "images_media"
  | "bookmarks";

export type LibrarySortBy = "name" | "date" | "size";

export interface LibraryFilter {
  category?: LibraryItemCategory;
  query?: string;
  sortBy?: LibrarySortBy;
  sortDesc?: boolean;
}

export type LibraryItemSource =
  "canvas_file" | "external_file" | "web_article" | "bookmark";

export interface LibraryItem {
  id: string;
  courseId: number;
  source: LibraryItemSource;
  title: string;
  filename: string | null;
  contentType: string | null;
  category: LibraryItemCategory;
  sizeBytes: number | null;
  status: string;
  errorMessage?: string | null;
  domain: string | null;
  originalUrl: string | null;
  localPath: string | null;
  assetUrl: string | null;
  snapshotAssetUrl: string | null;
  readingTimeMin: number | null;
  discoveredVia: string | null;
  updatedAt: string | null;
}

export type LinkedResourceTier =
  "canvas_internal" | "external_file" | "web_article" | "bookmark";

export type LinkedResourceStatus =
  | "pending"
  | "downloaded"
  | "archived"
  | "auth_required"
  | "streaming_embed"
  | "external_platform"
  | "paywalled"
  | "too_large"
  | "unreachable"
  | "manual_attached";

export interface LinkedResourceSummary {
  id: string;
  courseId: number;
  originalUrl: string;
  finalUrl: string | null;
  title: string | null;
  anchorText: string | null;
  domain: string | null;
  tier: LinkedResourceTier;
  status: LinkedResourceStatus;
  contentType: string | null;
  sizeBytes: number | null;
  localPath: string | null;
  assetUrl: string | null;
  snapshotAssetUrl: string | null;
  readingTimeMin: number | null;
  httpStatus: number | null;
  errorMessage: string | null;
  fetchedAt: string | null;
}

export interface ContentBacklink {
  sourceKind: string;
  sourceId: string;
  title: string;
}

export interface LinkedResourceDetail {
  resource: LinkedResourceSummary;
  bodyMarkdown: string | null;
  referencedBy: ContentBacklink[];
}

export interface PageDetail {
  id: string;
  courseId: number;
  canvasPageId: number | null;
  slug: string;
  title: string;
  htmlUrl: string | null;
  updatedAt: string | null;
  localMdPath: string | null;
  snapshotPath: string | null;
  snapshotAssetUrl: string | null;
  bodyMarkdown: string;
  isFrontPage: boolean;
  referencedResources: LinkedResourceSummary[];
  referencedFiles: LibraryItem[];
}

export interface RubricRating {
  id: string;
  description: string;
  longDescription: string | null;
  points: number;
}

export interface RubricCriterion {
  id: string;
  description: string;
  longDescription: string | null;
  points: number;
  ratings: RubricRating[];
  earnedPoints: number | null;
  earnedRatingId: string | null;
  comments: string | null;
}

export interface SubmissionAttachmentDto {
  id: number;
  submissionId: number;
  assignmentId: number;
  courseId: number;
  displayName: string;
  filename: string;
  contentType: string;
  sizeBytes: number;
  sourceUrl: string | null;
  localPath: string | null;
  assetUrl: string | null;
  downloadStatus: string;
  errorMessage: string | null;
}

export interface SubmissionCommentAttachmentDto {
  id: number;
  commentId: number;
  displayName: string;
  filename: string;
  contentType: string;
  sizeBytes: number;
  localPath?: string | null;
  assetUrl?: string | null;
  downloadStatus: string;
  errorMessage?: string | null;
}

export interface SubmissionCommentDto {
  id: number;
  submissionId: number;
  authorName: string;
  authorId: number | null;
  createdAt: string | null;
  commentText: string;
  attachments?: SubmissionCommentAttachmentDto[];
}

export interface SubmissionDetail {
  id: number;
  assignmentId: number;
  courseId: number;
  attempt: number | null;
  workflowState: string | null;
  submissionType: string | null;
  submittedAt: string | null;
  gradedAt: string | null;
  score: number | null;
  grade: string | null;
  late: boolean;
  missing: boolean;
  bodyHtml: string | null;
  bodyMd: string | null;
  submittedUrl: string | null;
  feedbackMdPath: string | null;
  attachments: SubmissionAttachmentDto[];
  comments: SubmissionCommentDto[];
}

export interface AssignmentWithSubmissionSummary {
  id: number;
  courseId: number;
  name: string;
  htmlUrl: string | null;
  dueAt: string | null;
  pointsPossible: number | null;
  submissionTypes: string[];
  updatedAt: string | null;
  localMdPath: string | null;
  submissionId: number | null;
  workflowState: string | null;
  submissionType: string | null;
  submittedAt: string | null;
  score: number | null;
  grade: string | null;
  late: boolean;
  missing: boolean;
  attachmentNames: string[];
  commentsCount: number;
  externalPlatform?: ExternalPlatformKind | null;
  externalToolUrl?: string | null;
  isQuizLti?: boolean;
  externalSubmissionCount?: number;
  hasManualLocalSubmission?: boolean;
}

export interface AssignmentDetail {
  id: number;
  courseId: number;
  courseCode: string;
  courseName: string;
  name: string;
  htmlUrl: string | null;
  dueAt: string | null;
  pointsPossible: number | null;
  submissionTypes: string[];
  updatedAt: string | null;
  localMdPath: string | null;
  snapshotPath: string | null;
  snapshotAssetUrl: string | null;
  descriptionMd: string;
  rubric: RubricCriterion[];
  submission: SubmissionDetail | null;
  referencedResources: LinkedResourceSummary[];
  referencedFiles: LibraryItem[];
  externalPlatform?: ExternalPlatformKind | null;
  externalToolUrl?: string | null;
  isQuizLti?: boolean;
  externalSubmissions?: ExternalSubmissionDto[];
  commentAttachments?: SubmissionCommentAttachmentDto[];
}

export interface MyWorkFilter {
  termName?: string;
  termNames?: string[];
  courseId?: number;
  submissionType?: string;
  fileExtension?: string;
  gradeStatus?: string;
  query?: string;
}

export interface GlobalSubmissionEntry {
  submissionId: number;
  assignmentId: number;
  assignmentName: string;
  courseId: number;
  courseCode: string;
  courseName: string;
  termName: string;
  dueAt: string | null;
  submittedAt: string | null;
  workflowState: string | null;
  submissionType: string | null;
  submissionTypes?: string[];
  submittedUrl?: string | null;
  score: number | null;
  pointsPossible: number | null;
  grade: string | null;
  late: boolean;
  missing: boolean;
  attachments: SubmissionAttachmentDto[];
  commentsCount: number;
  externalPlatform?: ExternalPlatformKind | null;
  externalSubmissionCount?: number;
  externalSubmissionId?: string | null;
  isStandaloneExternal?: boolean;
  externalCourseLinkId?: string | null;
  hasManualLocalSubmission?: boolean;
}

export type PostType = "announcement" | "discussion";

export interface PostSummary {
  id: number;
  courseId: number;
  postType: PostType;
  title: string;
  authorName: string | null;
  postedAt: string | null;
  htmlUrl: string | null;
  excerpt: string | null;
  localMdPath: string | null;
  replyCount: number;
}

export interface PostReplyDto {
  id: number;
  postId: number;
  parentReplyId: number | null;
  authorName: string | null;
  createdAt: string | null;
  messageMd: string;
  isInstructor: boolean;
}

export interface PostDetail {
  id: number;
  courseId: number;
  postType: PostType;
  title: string;
  authorName: string | null;
  postedAt: string | null;
  htmlUrl: string | null;
  bodyMarkdown: string;
  localMdPath: string | null;
  snapshotPath: string | null;
  snapshotAssetUrl: string | null;
  replies: PostReplyDto[];
  referencedResources: LinkedResourceSummary[];
  referencedFiles: LibraryItem[];
}

export interface TextFileContent {
  content: string;
  language: string | null;
  sizeBytes: number;
}

// ============================================================================
// Search
// ============================================================================

export type SearchEntityKind =
  "course" | "page" | "file" | "assignment" | "submission" | "post" | "article";

export interface SearchFilters {
  entityKinds?: SearchEntityKind[];
  courseId?: number;
  termName?: string;
  termNames?: string[];
  limit?: number;
  offset?: number;
}

export interface SearchHit {
  entityKind: SearchEntityKind;
  entityId: string;
  courseId: number;
  courseLabel: string;
  title: string;
  snippet: string;
  rank: number;
  localPath: string | null;
  assetUrl: string | null;
  targetAssignmentId?: number | null;
  externalSubmissionId?: string | null;
}

export interface SearchResponse {
  query: string;
  totalHits: number;
  elapsedMs: number;
  hits: SearchHit[];
}

// ============================================================================
// External Platforms & Connectors
// ============================================================================

export type ExternalPlatformKind =
  | "gradescope"
  | "github"
  | "ed_discussion"
  | "piazza"
  | "google_drive"
  | "onedrive"
  | "new_quizzes"
  | "hbsp"
  | "video_stream"
  | "courseware"
  | "manual_local"
  | "other";

export type ConnectorPlatform = "gradescope";

export interface ExternalAccount {
  id: string;
  platform: ConnectorPlatform;
  baseUrl: string;
  displayName: string;
  authMethod: string;
  externalUserId?: string | null;
  userName?: string | null;
  userEmail?: string | null;
  region?: string | null;
  isDisconnected: boolean;
  sessionExpired: boolean;
  linkedCoursesCount: number;
  lastVerifiedAt?: string | null;
  createdAt: string;
}

export interface CourseExternalTool {
  id: string;
  courseId: number;
  toolId?: string | null;
  label: string;
  platformKind: ExternalPlatformKind;
  launchUrl?: string | null;
  domain?: string | null;
  source: string;
}

export interface ExternalCourseLink {
  id: string;
  courseId?: number | null;
  externalAccountId: string;
  platform: string;
  externalCourseId: string;
  externalCode?: string | null;
  externalName: string;
  externalTerm?: string | null;
  matchConfidence: string;
  syncEnabled: boolean;
  lastSyncedAt?: string | null;
}

export interface ExternalSubmissionFileDto {
  id: string;
  externalSubmissionId: string;
  fileRole: string;
  displayName: string;
  filename: string;
  contentType: string;
  sizeBytes: number;
  localPath?: string | null;
  assetUrl?: string | null;
  downloadStatus: string;
  errorMessage?: string | null;
}

export interface ExternalSubmissionDto {
  id: string;
  courseId?: number | null;
  assignmentId?: number | null;
  platform: string;
  externalAssignmentId?: string | null;
  externalSubmissionId?: string | null;
  title: string;
  sourceUrl?: string | null;
  status?: string | null;
  score?: number | null;
  maxScore?: number | null;
  submittedAt?: string | null;
  rubricJson?: string | null;
  autograderJson?: string | null;
  regradesJson?: string | null;
  feedbackMdPath?: string | null;
  files: ExternalSubmissionFileDto[];
}

export interface ExternalSyncResult {
  runId?: string;
  accountsSynced: number;
  coursesSynced: number;
  submissionsSynced: number;
  filesDownloaded: number;
  warnings: string[];
}

export type ExternalSyncRunStatus =
  | "idle"
  | "running"
  | "completed"
  | "partial"
  | "cancelled"
  | "failed"
  | "paused_auth";

export interface ExternalSyncProgressEvent {
  runId: string;
  status: "running";
  platform?: string | null;
  accountId?: string | null;
  accountName?: string | null;
  activeCourseName?: string | null;
  activeItemLabel?: string | null;
  coursesDone: number;
  coursesTotal: number;
  itemsDone: number;
  itemsTotal: number;
  filesDownloaded: number;
  submissionsSynced: number;
  message: string;
}

export interface ExternalSyncFinishedEvent {
  runId: string;
  status: "completed" | "partial" | "cancelled" | "failed" | "paused_auth";
  summary: ExternalSyncResult;
  errorMessage?: string | null;
}

export interface ExternalSyncRunSnapshot {
  runId: string | null;
  status: ExternalSyncRunStatus;
  startedAt: string | null;
  finishedAt: string | null;
  platform: string | null;
  accountId: string | null;
  accountName: string | null;
  activeCourseName: string | null;
  activeItemLabel: string | null;
  coursesDone: number;
  coursesTotal: number;
  itemsDone: number;
  itemsTotal: number;
  filesDownloaded: number;
  submissionsSynced: number;
  message: string | null;
  warnings: string[];
  summary: ExternalSyncResult | null;
  errorMessage: string | null;
}

export interface GradescopeDomComponentKeys {
  componentName: string;
  keys: string[];
  keyTree?: unknown;
}

export interface GradescopeDomDiagnostic {
  components: GradescopeDomComponentKeys[];
  linkTemplates: string[];
  hasPdfLink: boolean;
  hasGradedPdfLink: boolean;
  hasOriginalPdfLink: boolean;
  hasRubricData: boolean;
  hasAutograderData: boolean;
  detectedSelectors?: string[];
}

// ============================================================================
// Gemini Notebook Domain Types
// ============================================================================

export type GeminiPlanTier = "free" | "plus" | "pro" | "ultra";

export const GEMINI_TIER_SOURCE_CAPS: Record<GeminiPlanTier, number> = {
  free: 50,
  plus: 100,
  pro: 300,
  ultra: 500,
};

export type NotebookDeliveryMode = "gemini_api" | "local_pack";

export type NotebookScopeKind = "full_course" | "modules" | "custom";

export type NotebookClassQaMode = "high_signal" | "all" | "off";

export type NotebookOverflowStrategy =
  "auto" | "merge_pdfs_by_module" | "split_two_notebooks";

export interface GeminiAccountInfo {
  id: string;
  email: string;
  displayName: string | null;
  avatarUrl: string | null;
  sessionExpired: boolean;
  lastVerifiedAt: string | null;
}

export interface GeminiAuthStatus {
  connected: boolean;
  account: GeminiAccountInfo | null;
  planTier: GeminiPlanTier;
  sourceCap: number;
  /** True when either build-time official OAuth creds OR custom user creds are configured. */
  oauthConfigured: boolean;
  /** True when the user saved custom OAuth credentials in Settings. */
  usingCustomOAuthClient: boolean;
  /** Masked preview of custom client ID if set (never exposes client secret). */
  customClientIdPreview: string | null;
  customQuotaProjectId: string | null;
}

export interface CustomGoogleOAuthConfigInput {
  clientId: string;
  clientSecret: string;
  quotaProjectId?: string | null;
}

export interface NotebookContentRecipe {
  includeCourseMaterials: boolean;
  includeAssignments: boolean;
  classQaMode: NotebookClassQaMode;
  includeMyWork: boolean;
  includeCode: boolean;
}

export interface NotebookScopeSelection {
  kind: NotebookScopeKind;
  /** Used when kind === "modules" */
  moduleIds?: number[];
  /** Used when kind === "custom": item keys in format "<item_kind>:<item_id>" */
  includedItemKeys?: string[];
  /** Optional exclusions in full_course or modules mode ("<item_kind>:<item_id>") */
  excludedItemKeys?: string[];
}

export interface NotebookExportPlanRequest {
  courseId: number;
  title?: string;
  scope: NotebookScopeSelection;
  recipe: NotebookContentRecipe;
  planTier?: GeminiPlanTier;
  overflowStrategy?: NotebookOverflowStrategy;
}

export type PlannedSourceKind =
  | "standalone_file"
  | "converted_markdown"
  | "module_digest"
  | "course_digest"
  | "merged_pdf"
  | "youtube_url"
  | "web_url";

export interface PlannedSourceItem {
  id: string; // deterministic plan entry ID
  displayName: string;
  kind: PlannedSourceKind;
  mimeType: string;
  estimatedWords: number;
  estimatedBytes: number;
  /** Constituent Locker item keys ("<item_kind>:<item_id>") */
  constituentItemKeys: string[];
  constituentCount: number;
  moduleName: string | null;
  bucket: "course_materials" | "assignments" | "class_qa" | "my_work" | "code";
  /** True if user can exclude this individual item in the preview drawer */
  excludable: boolean;
  warnings: string[];
}

export interface SkippedCourseItem {
  itemKey: string;
  title: string;
  reason:
    | "archive_zip"
    | "local_video"
    | "too_large"
    | "encrypted_pdf"
    | "unsupported_binary"
    | "tiny_image"
    | "empty_content"
    | "not_downloaded";
  message: string;
}

export interface NotebookPlanWarning {
  code:
    | "scanned_pdf"
    | "encrypted_pdf"
    | "oversized_file"
    | "skipped_archives"
    | "skipped_videos"
    | "overflow_escalation_needed"
    | "empty_selection";
  message: string;
  itemKeys: string[];
}

export interface SplitNotebookPreview {
  part1Title: string;
  part1ModuleRange: string;
  part1SourceCount: number;
  part2Title: string;
  part2ModuleRange: string;
  part2SourceCount: number;
}

export interface BucketInventoryCounts {
  courseMaterialsFiles: number;
  courseMaterialsPages: number;
  assignmentsCount: number;
  classQaHighSignalCount: number;
  classQaTotalCount: number;
  myWorkCount: number;
  codeFilesCount: number;
}

export interface NotebookExportPlan {
  courseId: number;
  suggestedTitle: string;
  planTier: GeminiPlanTier;
  sourceCap: number;
  /** Escalation level applied: 0 = normal, 1 = compacted text digests, 2 = PDF merge or split required */
  escalationTier: 0 | 1 | 2;
  /** True when user should be offered Merge PDFs vs Split into 2 Notebooks */
  overflowChoiceRequired: boolean;
  activeOverflowStrategy: NotebookOverflowStrategy;
  rawStandaloneCount: number;
  plannedSourceCount: number;
  totalEstimatedWords: number;
  totalEstimatedBytes: number;
  estimatedUploadSeconds: number;
  bucketCounts: BucketInventoryCounts;
  sources: PlannedSourceItem[];
  skippedItems: SkippedCourseItem[];
  warnings: NotebookPlanWarning[];
  splitPreview: SplitNotebookPreview | null;
}

export interface NotebookExportStartRequest {
  courseId: number;
  title: string;
  deliveryMode: NotebookDeliveryMode;
  scope: NotebookScopeSelection;
  recipe: NotebookContentRecipe;
  planTier?: GeminiPlanTier;
  overflowStrategy?: NotebookOverflowStrategy;
  /** Optional user-picked target directory when deliveryMode === "local_pack" */
  localTargetDir?: string | null;
}

export interface NotebookExportStartResult {
  runId: string;
  deliveryMode: NotebookDeliveryMode;
  notebookRecordIds: string[];
}

export interface CourseNotebookSummary {
  id: string;
  courseId: number;
  deliveryMode: NotebookDeliveryMode;
  title: string;
  webUrl: string | null;
  localPackPath: string | null;
  scopeKind: NotebookScopeKind;
  scopeLabel: string; // e.g. "Full course", "Modules 1-4", "Custom"
  planTier: GeminiPlanTier;
  sourceCount: number;
  sourceCap: number;
  totalWordEstimate: number;
  status: "creating" | "synced" | "partial" | "failed";
  lastExportedAt: string | null;
  createdAt: string;
  /** Computed live from local SQLite diff against gemini_notebook_items */
  pendingNewCount: number;
  pendingModifiedCount: number;
}

export interface NotebookRenameResult {
  notebook: CourseNotebookSummary;
  remoteUpdated: boolean;
}

export interface ModifiedExportedItem {
  itemKey: string;
  title: string;
  previousExportedFilename: string;
  suggestedAppendName: string;
}

export interface NotebookAppendPlan {
  notebookRecordId: string;
  notebookTitle: string;
  currentSourceCount: number;
  sourceCap: number;
  currentScope: NotebookScopeSelection;
  currentRecipe: NotebookContentRecipe;
  effectiveScope: NotebookScopeSelection;
  effectiveRecipe: NotebookContentRecipe;
  exportedItemKeys: string[];
  scopeChanged: boolean;
  newSources: PlannedSourceItem[];
  modifiedItems: ModifiedExportedItem[];
  wouldExceedCap: boolean;
  warnings: NotebookPlanWarning[];
}

export interface NotebookAppendStartRequest {
  notebookRecordId: string;
  /** Optional modified item keys the user chose to append as updated copies */
  includeModifiedItemKeys?: string[];
  /** Optional expanded scope override ("Add sources…") */
  scopeOverride?: NotebookScopeSelection;
  /** Optional expanded 5-bucket recipe override ("Add sources…") */
  recipeOverride?: NotebookContentRecipe;
  deliveryModeOverride?: NotebookDeliveryMode;
  localTargetDir?: string | null;
}

export type NotebookExportRunStatus =
  | "idle"
  | "preparing"
  | "uploading"
  | "rate_limited"
  | "completed"
  | "partial"
  | "cancelled"
  | "failed";

export interface NotebookExportRunSnapshot {
  runId: string | null;
  courseId: number | null;
  deliveryMode: NotebookDeliveryMode | null;
  notebookTitle: string | null;
  status: NotebookExportRunStatus;
  sourcesDone: number;
  sourcesTotal: number;
  activeSourceLabel: string | null;
  retryWaitSeconds: number | null;
  webUrls: string[];
  localPackPaths: string[];
  failedSources: Array<{ displayName: string; reason: string }>;
  errorCode: string | null; // e.g. "WORKSPACE_ACCOUNT_NOT_SUPPORTED" | "NOTEBOOK_ACCOUNT_UNINITIALIZED" | "RATE_LIMITED"
  errorMessage: string | null;
  startedAt: string | null;
  finishedAt: string | null;
}

export interface NotebookExportFinishedEvent {
  runId: string;
  courseId: number;
  deliveryMode: NotebookDeliveryMode;
  status: NotebookExportRunStatus;
  notebookRecordIds: string[];
  webUrls: string[];
  localPackPaths: string[];
  sourcesUploaded: number;
  sourcesFailed: number;
  failedSources: Array<{ displayName: string; reason: string }>;
  errorCode: string | null;
  errorMessage: string | null;
}

// ============================================================================
// App Build Info & In-App Release Update Checking
// ============================================================================

export interface AppBuildInfo {
  version: string;
  os: string;
  arch: string;
  platformKey: string;
  platformLabel: string;
  isDebug: boolean;
  releasesUrl: string;
  changelogUrl: string;
  securityPolicyUrl: string;
  noticesUrl: string;
}

export type UpdateCheckStatus =
  "update_available" | "up_to_date" | "throttled" | "disabled" | "error";

export type UpdateCheckSource = "manifest" | "github_api" | "none";

export interface ReleaseAssetOption {
  id: string;
  label: string;
  format: string;
  filename: string;
  url: string;
  sha256: string | null;
  sizeBytes: number | null;
  recommended: boolean;
}

export interface ReleaseInfo {
  version: string;
  tagName: string;
  name: string;
  publishedAt: string | null;
  notes: string;
  releaseUrl: string;
  checksumsUrl: string | null;
  recommendedAsset: ReleaseAssetOption | null;
  alternateAssets: ReleaseAssetOption[];
  isSigned: boolean;
  isPrerelease?: boolean;
  canAutoInstall?: boolean;
  updaterManifestUrl?: string | null;
}

export type UpdateInstallPhase =
  "downloading" | "verifying" | "installing" | "restarting";

export interface UpdateInstallProgress {
  phase: UpdateInstallPhase;
  downloadedBytes: number;
  totalBytes: number | null;
}

export interface UpdateCheckResult {
  status: UpdateCheckStatus;
  currentVersion: string;
  checkedAt: string | null;
  source: UpdateCheckSource;
  release: ReleaseInfo | null;
  error: string | null;
}
