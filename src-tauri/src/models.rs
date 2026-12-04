use serde::{Deserialize, Serialize};

// ============================================================================
// Tauri Event Names (Backend -> Frontend)
// ============================================================================

pub const EVENT_SYNC_PROGRESS: &str = "sync:progress";
pub const EVENT_SYNC_COURSE_UPDATED: &str = "sync:course_updated";
pub const EVENT_SYNC_WARNING: &str = "sync:warning";
pub const EVENT_SYNC_AUTH_REQUIRED: &str = "sync:auth_required";
pub const EVENT_SYNC_FINISHED: &str = "sync:finished";
pub const EVENT_AUTO_SYNC_STATUS: &str = "sync:auto_status";
pub const EVENT_EXTERNAL_SYNC_PROGRESS: &str = "external_sync:progress";
pub const EVENT_EXTERNAL_SYNC_FINISHED: &str = "external_sync:finished";
pub const EVENT_NOTEBOOK_EXPORT_PROGRESS: &str = "notebook_export:progress";
pub const EVENT_NOTEBOOK_EXPORT_FINISHED: &str = "notebook_export:finished";

// ============================================================================
// Auth Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    SsoCookie,
    Pat,
    Demo,
}

impl AuthMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SsoCookie => "sso_cookie",
            Self::Pat => "pat",
            Self::Demo => "demo",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Connected,
    Disconnected,
    Expired,
    Demo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstitutionInfo {
    pub id: String,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: AuthMethod,
    pub canvas_user_id: Option<i64>,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub user_avatar_url: Option<String>,
    pub last_verified_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub authenticated: bool,
    pub session_state: SessionState,
    pub institution: Option<InstitutionInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasAccount {
    pub id: String,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: AuthMethod,
    pub session_state: SessionState,
    pub canvas_user_id: Option<i64>,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub user_avatar_url: Option<String>,
    pub last_verified_at: Option<String>,
    pub last_synced_at: Option<String>,
    pub created_at: String,
    pub synced_courses_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveAccountResult {
    pub account_id: String,
    pub removed_courses_count: u64,
}

// ============================================================================
// Vault & Settings Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutPreset {
    TermCourseCategory,
    CourseModule,
    TermCourseFlat,
    Custom,
}

impl LayoutPreset {
    pub fn default_template(&self) -> &'static str {
        match self {
            Self::TermCourseCategory => "{term}/{course_code} - {course_name}/{category}",
            Self::CourseModule => "{course_code} - {course_name}/{module}",
            Self::TermCourseFlat => "{term}/{course_code} - {course_name}",
            Self::Custom => "{term}/{course_code} - {course_name}/{category}",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermDisplayStyle {
    #[default]
    SeasonYear,
    YearSeason,
    ShortCode,
    Original,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSyncCadence {
    Off,
    OnLaunch,
    #[serde(rename = "every_6_hours", alias = "every6_hours")]
    Every6Hours,
    #[serde(rename = "every_12_hours", alias = "every12_hours")]
    Every12Hours,
    #[default]
    Daily,
}

impl AutoSyncCadence {
    pub fn interval_secs(self) -> Option<i64> {
        match self {
            Self::Off | Self::OnLaunch => None,
            Self::Every6Hours => Some(6 * 3600),
            Self::Every12Hours => Some(12 * 3600),
            Self::Daily => Some(24 * 3600),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoDiscoverMode {
    Off,
    #[default]
    Notify,
    AutoAddActive,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseActivityStatus {
    #[default]
    ActiveToday,
    Upcoming,
    Archived,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseSyncPolicy {
    #[default]
    Auto,
    Always,
    Manual,
}

impl CourseSyncPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Manual => "manual",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "always" => Self::Always,
            "manual" => Self::Manual,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncScope {
    #[default]
    Active,
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncTrigger {
    #[default]
    Manual,
    Auto,
}

fn default_true() -> bool {
    true
}

/// Deserializes a JSON field into `Option<Option<T>>` so `VaultSettingsPatch` can distinguish
/// between an omitted key (`None` = leave unchanged), an explicit `null` (`Some(None)` = clear),
/// and a value (`Some(Some(v))` = update).
fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSettings {
    pub vault_root: String,
    pub layout_preset: LayoutPreset,
    pub layout_template: String,
    pub save_html_on_disk: bool,
    pub harvest_external_pdfs: bool,
    pub harvest_web_articles: bool,
    #[serde(default = "default_true")]
    pub harvest_course_site_pdfs: bool,
    pub max_external_file_mb: u32,
    pub theme: ThemePreference,
    #[serde(default)]
    pub term_display_style: TermDisplayStyle,
    pub onboarding_completed: bool,
    #[serde(default = "default_true")]
    pub auto_sync_enabled: bool,
    #[serde(default)]
    pub auto_sync_cadence: AutoSyncCadence,
    #[serde(default = "default_true")]
    pub auto_sync_include_external: bool,
    #[serde(default)]
    pub auto_discover_courses: AutoDiscoverMode,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub skipped_update_version: Option<String>,
    #[serde(default)]
    pub update_snoozed_until: Option<String>,
    #[serde(default)]
    pub last_update_check_at: Option<String>,
    #[serde(default)]
    pub last_seen_app_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSettingsPatch {
    pub vault_root: Option<String>,
    pub layout_preset: Option<LayoutPreset>,
    pub layout_template: Option<String>,
    pub save_html_on_disk: Option<bool>,
    pub harvest_external_pdfs: Option<bool>,
    pub harvest_web_articles: Option<bool>,
    pub harvest_course_site_pdfs: Option<bool>,
    pub max_external_file_mb: Option<u32>,
    pub theme: Option<ThemePreference>,
    pub term_display_style: Option<TermDisplayStyle>,
    pub onboarding_completed: Option<bool>,
    pub auto_sync_enabled: Option<bool>,
    pub auto_sync_cadence: Option<AutoSyncCadence>,
    pub auto_sync_include_external: Option<bool>,
    pub auto_discover_courses: Option<AutoDiscoverMode>,
    pub auto_check_updates: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub skipped_update_version: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub update_snoozed_until: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub last_update_check_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub last_seen_app_version: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutPreviewNode {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub children: Vec<LayoutPreviewNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathMove {
    pub entity_kind: String,
    pub entity_id: String,
    pub from_path: String,
    pub to_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReorganizePlan {
    pub from_preset: LayoutPreset,
    pub to_preset: LayoutPreset,
    pub to_template: String,
    pub moves: Vec<PathMove>,
    pub total_files: usize,
    pub unchanged_files: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReorganizeResult {
    pub moved_files: usize,
    pub pruned_dirs: usize,
    pub rewritten_markdown_files: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DemoSeedResult {
    pub vault_root: String,
    pub courses_count: usize,
}

// ============================================================================
// Sync & Streaming Event Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrollmentState {
    Active,
    Completed,
    Invited,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseSyncStatus {
    Pending,
    Syncing,
    Synced,
    Partial,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCourseSummary {
    pub id: i64,
    pub account_id: String,
    pub local_course_id: Option<i64>,
    pub course_code: String,
    pub name: String,
    pub term_id: Option<i64>,
    pub term_name: String,
    #[serde(default)]
    pub term_start_at: Option<String>,
    #[serde(default)]
    pub term_end_at: Option<String>,
    pub enrollment_state: EnrollmentState,
    pub workflow_state: String,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub instructor_names: Vec<String>,
    pub access_restricted: bool,
    pub already_added: bool,
    pub already_synced: bool,
    pub sync_status: Option<CourseSyncStatus>,
    pub last_synced_at: Option<String>,
    #[serde(default)]
    pub activity_status: CourseActivityStatus,
    #[serde(default)]
    pub activity_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredCourse {
    pub account_id: String,
    pub institution_name: String,
    pub canvas_course_id: i64,
    pub course_code: String,
    pub name: String,
    pub term_name: String,
    pub term_start_at: Option<String>,
    pub term_end_at: Option<String>,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub instructor_names: Vec<String>,
    pub activity_reason: String,
    pub discovered_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSyncStatus {
    pub enabled: bool,
    pub cadence: AutoSyncCadence,
    pub discover_mode: AutoDiscoverMode,
    pub include_external: bool,
    pub checking_discovery: bool,
    pub last_auto_sync_at: Option<String>,
    pub next_auto_sync_at: Option<String>,
    pub last_discovery_at: Option<String>,
    pub last_auto_sync_summary: Option<String>,
    pub active_courses_count: u64,
    pub archived_courses_count: u64,
    pub discovered_courses: Vec<DiscoveredCourse>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOptions {
    pub harvest_external_pdfs: Option<bool>,
    pub harvest_web_articles: Option<bool>,
    #[serde(default)]
    pub harvest_course_site_pdfs: Option<bool>,
    pub max_external_file_mb: Option<u32>,
    pub save_html_on_disk: Option<bool>,
    pub force_full_resync: Option<bool>,
    #[serde(default)]
    pub trigger: Option<SyncTrigger>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStartResult {
    pub run_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncRunStatus {
    Idle,
    Running,
    Paused,
    PausedAuth,
    Completed,
    Partial,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStage {
    Syllabus,
    Modules,
    Pages,
    Files,
    Assignments,
    Posts,
    Quizzes,
    EmbeddedFiles,
    Downloads,
    Harvester,
    Index,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCourseProgress {
    pub course_id: i64,
    pub institution_id: Option<String>,
    pub institution_name: Option<String>,
    pub course_code: String,
    pub course_name: String,
    pub sync_status: CourseSyncStatus,
    pub stage: Option<SyncStage>,
    pub message: Option<String>,
    pub files_downloaded: u64,
    pub articles_archived: u64,
    pub bookmarks_saved: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSummary {
    pub courses_total: u64,
    pub courses_done: u64,
    pub files_downloaded: u64,
    pub articles_archived: u64,
    pub bookmarks_saved: u64,
    pub warnings_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStateSnapshot {
    pub run_id: Option<String>,
    pub status: SyncRunStatus,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub active_account_id: Option<String>,
    pub active_course_id: Option<i64>,
    pub active_course_name: Option<String>,
    pub stage: Option<SyncStage>,
    pub message: Option<String>,
    pub courses_total: u64,
    pub courses_done: u64,
    pub files_downloaded: u64,
    pub articles_archived: u64,
    pub bookmarks_saved: u64,
    pub current_item_progress: Option<f32>,
    pub courses: Vec<SyncCourseProgress>,
    pub warnings: Vec<SyncWarningEvent>,
    pub auth_required_reason: Option<String>,
    pub auth_required_account_id: Option<String>,
    pub auth_required_institution_name: Option<String>,
    pub auth_required_institution_url: Option<String>,
    pub auth_required_auth_method: Option<AuthMethod>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgressEvent {
    pub run_id: String,
    pub account_id: Option<String>,
    pub active_course_id: Option<i64>,
    pub active_course_name: Option<String>,
    pub stage: SyncStage,
    pub message: String,
    pub courses_done: u64,
    pub courses_total: u64,
    pub files_downloaded: u64,
    pub articles_archived: u64,
    pub bookmarks_saved: u64,
    pub current_item_progress: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCourseUpdatedEvent {
    pub course_id: i64,
    pub account_id: Option<String>,
    pub sync_status: CourseSyncStatus,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncWarningEvent {
    pub run_id: String,
    pub account_id: Option<String>,
    pub course_id: Option<i64>,
    pub stage: SyncStage,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncAuthRequiredEvent {
    pub run_id: String,
    pub account_id: Option<String>,
    pub institution_name: Option<String>,
    pub institution_url: String,
    pub auth_method: Option<AuthMethod>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFinishedEvent {
    pub run_id: String,
    pub status: SyncRunStatus,
    pub summary: SyncSummary,
}

// ============================================================================
// Library & Reader Models
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentItem {
    pub entity_kind: String,
    pub entity_id: String,
    pub course_id: i64,
    pub course_code: String,
    pub course_name: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub updated_at: Option<String>,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseSummary {
    pub id: i64,
    pub canvas_course_id: i64,
    pub institution_id: String,
    pub institution_name: String,
    pub institution_base_url: String,
    pub course_code: String,
    pub name: String,
    pub term_id: Option<i64>,
    pub term_name: String,
    #[serde(default)]
    pub term_start_at: Option<String>,
    #[serde(default)]
    pub term_end_at: Option<String>,
    pub enrollment_state: EnrollmentState,
    pub workflow_state: String,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub instructor_names: Vec<String>,
    pub accent_hue: i32,
    pub selected_for_sync: bool,
    pub sync_status: CourseSyncStatus,
    pub last_synced_at: Option<String>,
    #[serde(default)]
    pub auto_sync_policy: CourseSyncPolicy,
    #[serde(default)]
    pub activity_status: CourseActivityStatus,
    #[serde(default)]
    pub activity_reason: Option<String>,
    #[serde(default = "default_true")]
    pub auto_sync_eligible: bool,
    pub modules_count: u64,
    pub files_count: u64,
    pub linked_resources_count: u64,
    pub assignments_count: u64,
    pub submissions_count: u64,
    pub posts_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSummary {
    pub courses_archived: u64,
    pub total_files: u64,
    pub total_archived_articles: u64,
    pub total_bookmarks: u64,
    pub total_submissions: u64,
    pub last_synced_at: Option<String>,
    pub recent_items: Vec<RecentItem>,
    pub courses: Vec<CourseSummary>,
}

// ============================================================================
// External Platforms Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalPlatformKind {
    Gradescope,
    Github,
    EdDiscussion,
    Piazza,
    GoogleDrive,
    Onedrive,
    NewQuizzes,
    Hbsp,
    VideoStream,
    Courseware,
    ManualLocal,
    Other,
}

impl ExternalPlatformKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gradescope => "gradescope",
            Self::Github => "github",
            Self::EdDiscussion => "ed_discussion",
            Self::Piazza => "piazza",
            Self::GoogleDrive => "google_drive",
            Self::Onedrive => "onedrive",
            Self::NewQuizzes => "new_quizzes",
            Self::Hbsp => "hbsp",
            Self::VideoStream => "video_stream",
            Self::Courseware => "courseware",
            Self::ManualLocal => "manual_local",
            Self::Other => "other",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gradescope" => Some(Self::Gradescope),
            "github" => Some(Self::Github),
            "ed_discussion" | "ed" | "edstem" => Some(Self::EdDiscussion),
            "piazza" => Some(Self::Piazza),
            "google_drive" | "google_docs" | "drive" => Some(Self::GoogleDrive),
            "onedrive" | "one_drive" | "sharepoint" => Some(Self::Onedrive),
            "new_quizzes" | "canvas_new_quizzes" | "quiz_lti" => Some(Self::NewQuizzes),
            "hbsp" | "harvard_business_publishing" => Some(Self::Hbsp),
            "video_stream" | "streaming" => Some(Self::VideoStream),
            "courseware" => Some(Self::Courseware),
            "manual_local" => Some(Self::ManualLocal),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalAccount {
    pub id: String,
    pub platform: String,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: String,
    pub external_user_id: Option<String>,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub region: Option<String>,
    pub is_disconnected: bool,
    pub session_expired: bool,
    pub linked_courses_count: u64,
    pub last_verified_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseExternalTool {
    pub id: String,
    pub course_id: i64,
    pub tool_id: Option<String>,
    pub label: String,
    pub platform_kind: ExternalPlatformKind,
    pub launch_url: Option<String>,
    pub domain: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalCourseLink {
    pub id: String,
    pub course_id: Option<i64>,
    pub external_account_id: String,
    pub platform: String,
    pub external_course_id: String,
    pub external_code: Option<String>,
    pub external_name: String,
    pub external_term: Option<String>,
    pub match_confidence: String,
    pub sync_enabled: bool,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSubmissionFileDto {
    pub id: String,
    pub external_submission_id: String,
    pub file_role: String,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
    pub download_status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSubmissionDto {
    pub id: String,
    pub course_id: Option<i64>,
    pub assignment_id: Option<i64>,
    pub platform: String,
    pub external_assignment_id: Option<String>,
    pub external_submission_id: Option<String>,
    pub title: String,
    pub source_url: Option<String>,
    pub status: Option<String>,
    pub score: Option<f64>,
    pub max_score: Option<f64>,
    pub submitted_at: Option<String>,
    pub rubric_json: Option<String>,
    pub autograder_json: Option<String>,
    pub regrades_json: Option<String>,
    pub feedback_md_path: Option<String>,
    pub files: Vec<ExternalSubmissionFileDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionCommentAttachmentDto {
    pub id: i64,
    pub comment_id: i64,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
    pub download_status: String,
    #[serde(default)]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub accounts_synced: u64,
    pub courses_synced: u64,
    pub submissions_synced: u64,
    pub files_downloaded: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncProgressEvent {
    pub run_id: String,
    pub status: SyncRunStatus,
    pub platform: Option<String>,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
    pub active_course_name: Option<String>,
    pub active_item_label: Option<String>,
    pub courses_done: u64,
    pub courses_total: u64,
    pub items_done: u64,
    pub items_total: u64,
    pub files_downloaded: u64,
    pub submissions_synced: u64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncFinishedEvent {
    pub run_id: String,
    pub status: SyncRunStatus,
    pub summary: ExternalSyncResult,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncRunSnapshot {
    pub run_id: Option<String>,
    pub status: SyncRunStatus,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub platform: Option<String>,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
    pub active_course_name: Option<String>,
    pub active_item_label: Option<String>,
    pub courses_done: u64,
    pub courses_total: u64,
    pub items_done: u64,
    pub items_total: u64,
    pub files_downloaded: u64,
    pub submissions_synced: u64,
    pub message: Option<String>,
    pub warnings: Vec<String>,
    pub summary: Option<ExternalSyncResult>,
    pub error_message: Option<String>,
}

impl Default for ExternalSyncRunSnapshot {
    fn default() -> Self {
        Self {
            run_id: None,
            status: SyncRunStatus::Idle,
            started_at: None,
            finished_at: None,
            platform: None,
            account_id: None,
            account_name: None,
            active_course_name: None,
            active_item_label: None,
            courses_done: 0,
            courses_total: 0,
            items_done: 0,
            items_total: 0,
            files_downloaded: 0,
            submissions_synced: 0,
            message: None,
            warnings: Vec::new(),
            summary: None,
            error_message: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseOverview {
    pub course: CourseSummary,
    pub syllabus_markdown: Option<String>,
    pub syllabus_md_path: Option<String>,
    pub syllabus_snapshot_asset_url: Option<String>,
    pub syllabus_referenced_resources: Vec<LinkedResourceSummary>,
    pub latest_announcements: Vec<PostSummary>,
    pub recent_files: Vec<LibraryItem>,
    pub vault_course_relative_path: Option<String>,
    #[serde(default)]
    pub external_tools: Vec<CourseExternalTool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleItemDto {
    pub id: i64,
    pub module_id: i64,
    pub course_id: i64,
    pub title: String,
    pub item_type: String,
    pub position: i64,
    pub indent: i64,
    pub content_id: Option<i64>,
    pub page_url: Option<String>,
    pub page_id: Option<String>,
    pub external_url: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub sessionless_launch_url: Option<String>,
    pub linked_resource_id: Option<String>,
    pub local_status: Option<String>,
    pub content_type: Option<String>,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleWithItems {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub position: i64,
    pub published: bool,
    pub items: Vec<ModuleItemDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryItemCategory {
    All,
    Pdfs,
    Slides,
    Documents,
    ArchivedArticles,
    CodeData,
    ImagesMedia,
    Bookmarks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySortBy {
    Name,
    Date,
    Size,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFilter {
    pub category: Option<LibraryItemCategory>,
    pub query: Option<String>,
    pub sort_by: Option<LibrarySortBy>,
    pub sort_desc: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryItemSource {
    CanvasFile,
    ExternalFile,
    WebArticle,
    Bookmark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: String,
    pub course_id: i64,
    pub source: LibraryItemSource,
    pub title: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub category: LibraryItemCategory,
    pub size_bytes: Option<i64>,
    pub status: String,
    #[serde(default)]
    pub error_message: Option<String>,
    pub domain: Option<String>,
    pub original_url: Option<String>,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
    pub snapshot_asset_url: Option<String>,
    pub reading_time_min: Option<i64>,
    pub discovered_via: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkedResourceTier {
    CanvasInternal,
    ExternalFile,
    WebArticle,
    Bookmark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkedResourceStatus {
    Pending,
    Downloaded,
    Archived,
    AuthRequired,
    StreamingEmbed,
    ExternalPlatform,
    Paywalled,
    TooLarge,
    Unreachable,
    ManualAttached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedResourceSummary {
    pub id: String,
    pub course_id: i64,
    pub original_url: String,
    pub final_url: Option<String>,
    pub title: Option<String>,
    pub anchor_text: Option<String>,
    pub domain: Option<String>,
    pub tier: LinkedResourceTier,
    pub status: LinkedResourceStatus,
    pub content_type: Option<String>,
    pub size_bytes: Option<i64>,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
    pub snapshot_asset_url: Option<String>,
    pub reading_time_min: Option<i64>,
    pub http_status: Option<i64>,
    pub error_message: Option<String>,
    pub fetched_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentBacklink {
    pub source_kind: String,
    pub source_id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedResourceDetail {
    pub resource: LinkedResourceSummary,
    pub body_markdown: Option<String>,
    pub referenced_by: Vec<ContentBacklink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageDetail {
    pub id: String,
    pub course_id: i64,
    pub canvas_page_id: Option<i64>,
    pub slug: String,
    pub title: String,
    pub html_url: Option<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub snapshot_asset_url: Option<String>,
    pub body_markdown: String,
    pub is_front_page: bool,
    pub referenced_resources: Vec<LinkedResourceSummary>,
    pub referenced_files: Vec<LibraryItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RubricRating {
    pub id: String,
    pub description: String,
    pub long_description: Option<String>,
    pub points: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RubricCriterion {
    pub id: String,
    pub description: String,
    pub long_description: Option<String>,
    pub points: f64,
    pub ratings: Vec<RubricRating>,
    pub earned_points: Option<f64>,
    pub earned_rating_id: Option<String>,
    pub comments: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionAttachmentDto {
    pub id: i64,
    pub submission_id: i64,
    pub assignment_id: i64,
    pub course_id: i64,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionCommentDto {
    pub id: i64,
    pub submission_id: i64,
    pub author_name: String,
    pub author_id: Option<i64>,
    pub created_at: Option<String>,
    pub comment_text: String,
    #[serde(default)]
    pub attachments: Vec<SubmissionCommentAttachmentDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionDetail {
    pub id: i64,
    pub assignment_id: i64,
    pub course_id: i64,
    pub attempt: Option<i64>,
    pub workflow_state: Option<String>,
    pub submission_type: Option<String>,
    pub submitted_at: Option<String>,
    pub graded_at: Option<String>,
    pub score: Option<f64>,
    pub grade: Option<String>,
    pub late: bool,
    pub missing: bool,
    pub body_html: Option<String>,
    pub body_md: Option<String>,
    pub submitted_url: Option<String>,
    pub feedback_md_path: Option<String>,
    pub attachments: Vec<SubmissionAttachmentDto>,
    pub comments: Vec<SubmissionCommentDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentWithSubmissionSummary {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub html_url: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub submission_types: Vec<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub submission_id: Option<i64>,
    pub workflow_state: Option<String>,
    pub submission_type: Option<String>,
    pub submitted_at: Option<String>,
    pub score: Option<f64>,
    pub grade: Option<String>,
    pub late: bool,
    pub missing: bool,
    pub attachment_names: Vec<String>,
    pub comments_count: u64,
    #[serde(default)]
    pub external_platform: Option<ExternalPlatformKind>,
    #[serde(default)]
    pub external_tool_url: Option<String>,
    #[serde(default)]
    pub is_quiz_lti: bool,
    #[serde(default)]
    pub external_submission_count: u64,
    #[serde(default)]
    pub has_manual_local_submission: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentDetail {
    pub id: i64,
    pub course_id: i64,
    pub course_code: String,
    pub course_name: String,
    pub name: String,
    pub html_url: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub submission_types: Vec<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub snapshot_asset_url: Option<String>,
    pub description_md: String,
    pub rubric: Vec<RubricCriterion>,
    pub submission: Option<SubmissionDetail>,
    pub referenced_resources: Vec<LinkedResourceSummary>,
    pub referenced_files: Vec<LibraryItem>,
    #[serde(default)]
    pub external_platform: Option<ExternalPlatformKind>,
    #[serde(default)]
    pub external_tool_url: Option<String>,
    #[serde(default)]
    pub is_quiz_lti: bool,
    #[serde(default)]
    pub external_submissions: Vec<ExternalSubmissionDto>,
    #[serde(default)]
    pub comment_attachments: Vec<SubmissionCommentAttachmentDto>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MyWorkFilter {
    pub term_name: Option<String>,
    #[serde(default)]
    pub term_names: Option<Vec<String>>,
    pub course_id: Option<i64>,
    pub submission_type: Option<String>,
    pub file_extension: Option<String>,
    pub grade_status: Option<String>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSubmissionEntry {
    pub submission_id: i64,
    pub assignment_id: i64,
    pub assignment_name: String,
    pub course_id: i64,
    pub course_code: String,
    pub course_name: String,
    pub term_name: String,
    pub due_at: Option<String>,
    pub submitted_at: Option<String>,
    pub workflow_state: Option<String>,
    pub submission_type: Option<String>,
    pub score: Option<f64>,
    pub points_possible: Option<f64>,
    pub grade: Option<String>,
    pub late: bool,
    pub missing: bool,
    pub attachments: Vec<SubmissionAttachmentDto>,
    pub comments_count: u64,
    #[serde(default)]
    pub submission_types: Vec<String>,
    #[serde(default)]
    pub submitted_url: Option<String>,
    #[serde(default)]
    pub external_platform: Option<ExternalPlatformKind>,
    #[serde(default)]
    pub external_submission_count: u64,
    #[serde(default)]
    pub external_submission_id: Option<String>,
    #[serde(default)]
    pub is_standalone_external: bool,
    #[serde(default)]
    pub external_course_link_id: Option<String>,
    #[serde(default)]
    pub has_manual_local_submission: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostType {
    Announcement,
    Discussion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostSummary {
    pub id: i64,
    pub course_id: i64,
    pub post_type: PostType,
    pub title: String,
    pub author_name: Option<String>,
    pub posted_at: Option<String>,
    pub html_url: Option<String>,
    pub excerpt: Option<String>,
    pub local_md_path: Option<String>,
    pub reply_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostReplyDto {
    pub id: i64,
    pub post_id: i64,
    pub parent_reply_id: Option<i64>,
    pub author_name: Option<String>,
    pub created_at: Option<String>,
    pub message_md: String,
    pub is_instructor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostDetail {
    pub id: i64,
    pub course_id: i64,
    pub post_type: PostType,
    pub title: String,
    pub author_name: Option<String>,
    pub posted_at: Option<String>,
    pub html_url: Option<String>,
    pub body_markdown: String,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub snapshot_asset_url: Option<String>,
    pub replies: Vec<PostReplyDto>,
    pub referenced_resources: Vec<LinkedResourceSummary>,
    pub referenced_files: Vec<LibraryItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFileContent {
    pub content: String,
    pub language: Option<String>,
    pub size_bytes: u64,
}

// ============================================================================
// Search Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEntityKind {
    Course,
    Page,
    File,
    Assignment,
    Submission,
    Post,
    Article,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilters {
    pub entity_kinds: Option<Vec<SearchEntityKind>>,
    pub course_id: Option<i64>,
    pub term_name: Option<String>,
    #[serde(default)]
    pub term_names: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub entity_kind: SearchEntityKind,
    pub entity_id: String,
    pub course_id: i64,
    pub course_label: String,
    pub title: String,
    pub snippet: String,
    pub rank: f64,
    pub local_path: Option<String>,
    pub asset_url: Option<String>,
    #[serde(default)]
    pub target_assignment_id: Option<i64>,
    #[serde(default)]
    pub external_submission_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub query: String,
    pub total_hits: usize,
    pub elapsed_ms: u64,
    pub hits: Vec<SearchHit>,
}

// ============================================================================
// Gemini Notebook Domain Models
// ============================================================================

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeminiPlanTier {
    #[default]
    Free,
    Plus,
    Pro,
    Ultra,
}

impl GeminiPlanTier {
    pub fn source_cap(self) -> usize {
        match self {
            Self::Free => 50,
            Self::Plus => 100,
            Self::Pro => 300,
            Self::Ultra => 500,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Plus => "plus",
            Self::Pro => "pro",
            Self::Ultra => "ultra",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "plus" => Self::Plus,
            "pro" => Self::Pro,
            "ultra" => Self::Ultra,
            _ => Self::Free,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookDeliveryMode {
    GeminiApi,
    LocalPack,
}

impl NotebookDeliveryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GeminiApi => "gemini_api",
            Self::LocalPack => "local_pack",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local_pack" => Self::LocalPack,
            _ => Self::GeminiApi,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookScopeKind {
    #[default]
    FullCourse,
    Modules,
    Custom,
}

impl NotebookScopeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FullCourse => "full_course",
            Self::Modules => "modules",
            Self::Custom => "custom",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "modules" => Self::Modules,
            "custom" => Self::Custom,
            _ => Self::FullCourse,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookClassQaMode {
    #[default]
    HighSignal,
    All,
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookOverflowStrategy {
    #[default]
    Auto,
    MergePdfsByModule,
    SplitTwoNotebooks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiAccountInfo {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub session_expired: bool,
    pub last_verified_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiAuthStatus {
    pub connected: bool,
    pub account: Option<GeminiAccountInfo>,
    pub plan_tier: GeminiPlanTier,
    pub source_cap: usize,
    pub oauth_configured: bool,
    #[serde(rename = "usingCustomOAuthClient")]
    pub using_custom_oauth_client: bool,
    pub custom_client_id_preview: Option<String>,
    pub custom_quota_project_id: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomGoogleOAuthConfigInput {
    pub client_id: String,
    pub client_secret: String,
    #[serde(default)]
    pub quota_project_id: Option<String>,
}

impl std::fmt::Debug for CustomGoogleOAuthConfigInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomGoogleOAuthConfigInput")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("quota_project_id", &self.quota_project_id)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookContentRecipe {
    pub include_course_materials: bool,
    pub include_assignments: bool,
    pub class_qa_mode: NotebookClassQaMode,
    pub include_my_work: bool,
    pub include_code: bool,
}

impl Default for NotebookContentRecipe {
    fn default() -> Self {
        Self {
            include_course_materials: true,
            include_assignments: true,
            class_qa_mode: NotebookClassQaMode::HighSignal,
            include_my_work: false,
            include_code: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookScopeSelection {
    pub kind: NotebookScopeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_ids: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub included_item_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded_item_keys: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookExportPlanRequest {
    pub course_id: i64,
    #[serde(default)]
    pub title: Option<String>,
    pub scope: NotebookScopeSelection,
    pub recipe: NotebookContentRecipe,
    #[serde(default)]
    pub plan_tier: Option<GeminiPlanTier>,
    #[serde(default)]
    pub overflow_strategy: Option<NotebookOverflowStrategy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannedSourceKind {
    StandaloneFile,
    ConvertedMarkdown,
    ModuleDigest,
    CourseDigest,
    MergedPdf,
    YoutubeUrl,
    WebUrl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookBucket {
    CourseMaterials,
    Assignments,
    ClassQa,
    MyWork,
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedSourceItem {
    pub id: String,
    pub display_name: String,
    pub kind: PlannedSourceKind,
    pub mime_type: String,
    pub estimated_words: u64,
    pub estimated_bytes: u64,
    pub constituent_item_keys: Vec<String>,
    pub constituent_count: usize,
    pub module_name: Option<String>,
    pub bucket: NotebookBucket,
    pub excludable: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkippedCourseItemReason {
    ArchiveZip,
    LocalVideo,
    TooLarge,
    EncryptedPdf,
    UnsupportedBinary,
    TinyImage,
    EmptyContent,
    NotDownloaded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedCourseItem {
    pub item_key: String,
    pub title: String,
    pub reason: SkippedCourseItemReason,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookPlanWarningCode {
    ScannedPdf,
    EncryptedPdf,
    OversizedFile,
    SkippedArchives,
    SkippedVideos,
    OverflowEscalationNeeded,
    EmptySelection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookPlanWarning {
    pub code: NotebookPlanWarningCode,
    pub message: String,
    #[serde(default)]
    pub item_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitNotebookPreview {
    pub part1_title: String,
    pub part1_module_range: String,
    pub part1_source_count: usize,
    pub part2_title: String,
    pub part2_module_range: String,
    pub part2_source_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketInventoryCounts {
    pub course_materials_files: usize,
    pub course_materials_pages: usize,
    pub assignments_count: usize,
    pub class_qa_high_signal_count: usize,
    pub class_qa_total_count: usize,
    pub my_work_count: usize,
    pub code_files_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookExportPlan {
    pub course_id: i64,
    pub suggested_title: String,
    pub plan_tier: GeminiPlanTier,
    pub source_cap: usize,
    pub escalation_tier: u8,
    pub overflow_choice_required: bool,
    pub active_overflow_strategy: NotebookOverflowStrategy,
    pub raw_standalone_count: usize,
    pub planned_source_count: usize,
    pub total_estimated_words: u64,
    pub total_estimated_bytes: u64,
    pub estimated_upload_seconds: u64,
    pub bucket_counts: BucketInventoryCounts,
    pub sources: Vec<PlannedSourceItem>,
    pub skipped_items: Vec<SkippedCourseItem>,
    pub warnings: Vec<NotebookPlanWarning>,
    pub split_preview: Option<SplitNotebookPreview>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookExportStartRequest {
    pub course_id: i64,
    pub title: String,
    pub delivery_mode: NotebookDeliveryMode,
    pub scope: NotebookScopeSelection,
    pub recipe: NotebookContentRecipe,
    #[serde(default)]
    pub plan_tier: Option<GeminiPlanTier>,
    #[serde(default)]
    pub overflow_strategy: Option<NotebookOverflowStrategy>,
    #[serde(default)]
    pub local_target_dir: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookExportStartResult {
    pub run_id: String,
    pub delivery_mode: NotebookDeliveryMode,
    pub notebook_record_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseNotebookStatus {
    Creating,
    Synced,
    Partial,
    Failed,
}

impl CourseNotebookStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Synced => "synced",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "creating" => Self::Creating,
            "partial" => Self::Partial,
            "failed" => Self::Failed,
            _ => Self::Synced,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseNotebookSummary {
    pub id: String,
    pub course_id: i64,
    pub delivery_mode: NotebookDeliveryMode,
    pub title: String,
    pub web_url: Option<String>,
    pub local_pack_path: Option<String>,
    pub scope_kind: NotebookScopeKind,
    pub scope_label: String,
    pub plan_tier: GeminiPlanTier,
    pub source_count: i64,
    pub source_cap: usize,
    pub total_word_estimate: i64,
    pub status: CourseNotebookStatus,
    pub last_exported_at: Option<String>,
    pub created_at: String,
    pub pending_new_count: usize,
    pub pending_modified_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookRenameResult {
    pub notebook: CourseNotebookSummary,
    pub remote_updated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifiedExportedItem {
    pub item_key: String,
    pub title: String,
    pub previous_exported_filename: String,
    pub suggested_append_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookAppendPlan {
    pub notebook_record_id: String,
    pub notebook_title: String,
    pub current_source_count: i64,
    pub source_cap: usize,
    pub current_scope: NotebookScopeSelection,
    pub current_recipe: NotebookContentRecipe,
    pub effective_scope: NotebookScopeSelection,
    pub effective_recipe: NotebookContentRecipe,
    pub exported_item_keys: Vec<String>,
    pub scope_changed: bool,
    pub new_sources: Vec<PlannedSourceItem>,
    pub modified_items: Vec<ModifiedExportedItem>,
    pub would_exceed_cap: bool,
    pub warnings: Vec<NotebookPlanWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookAppendStartRequest {
    pub notebook_record_id: String,
    #[serde(default)]
    pub include_modified_item_keys: Option<Vec<String>>,
    #[serde(default)]
    pub scope_override: Option<NotebookScopeSelection>,
    #[serde(default)]
    pub recipe_override: Option<NotebookContentRecipe>,
    #[serde(default)]
    pub delivery_mode_override: Option<NotebookDeliveryMode>,
    #[serde(default)]
    pub local_target_dir: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotebookExportRunStatus {
    #[default]
    Idle,
    Preparing,
    Uploading,
    RateLimited,
    Completed,
    Partial,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedNotebookSource {
    pub display_name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookExportRunSnapshot {
    pub run_id: Option<String>,
    pub course_id: Option<i64>,
    pub delivery_mode: Option<NotebookDeliveryMode>,
    pub notebook_title: Option<String>,
    pub status: NotebookExportRunStatus,
    pub sources_done: usize,
    pub sources_total: usize,
    pub active_source_label: Option<String>,
    pub retry_wait_seconds: Option<u64>,
    pub web_urls: Vec<String>,
    pub local_pack_paths: Vec<String>,
    pub failed_sources: Vec<FailedNotebookSource>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

impl NotebookExportRunSnapshot {
    pub fn idle() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotebookExportFinishedEvent {
    pub run_id: String,
    pub course_id: i64,
    pub delivery_mode: NotebookDeliveryMode,
    pub status: NotebookExportRunStatus,
    pub notebook_record_ids: Vec<String>,
    pub web_urls: Vec<String>,
    pub local_pack_paths: Vec<String>,
    pub sources_uploaded: usize,
    pub sources_failed: usize,
    pub failed_sources: Vec<FailedNotebookSource>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_sync_cadence_round_trips_all_five_variants_through_json_and_sqlite() {
        let cases = [
            (AutoSyncCadence::Off, "off"),
            (AutoSyncCadence::OnLaunch, "on_launch"),
            (AutoSyncCadence::Every6Hours, "every_6_hours"),
            (AutoSyncCadence::Every12Hours, "every_12_hours"),
            (AutoSyncCadence::Daily, "daily"),
        ];

        let vault = tempfile::TempDir::new().expect("temp vault");
        let db = crate::db::Database::open(vault.path()).expect("open db");

        for (variant, wire) in cases {
            // 1. Direct enum JSON round-trip matches exact frontend wire strings.
            let serialized = serde_json::to_string(&variant).expect("serialize cadence");
            assert_eq!(serialized, format!("\"{wire}\""));
            let parsed: AutoSyncCadence =
                serde_json::from_str(&serialized).expect("deserialize cadence");
            assert_eq!(parsed, variant);

            // 2. VaultSettingsPatch JSON deserialization (exact IPC payload shape from Settings/SyncDrawer).
            let patch_json = format!(r#"{{"autoSyncCadence":"{wire}"}}"#);
            let patch: VaultSettingsPatch =
                serde_json::from_str(&patch_json).expect("deserialize VaultSettingsPatch");
            assert_eq!(patch.auto_sync_cadence, Some(variant));

            // 3. Persist through SQLite vault_settings and round-trip VaultSettings JSON.
            let updated = db
                .update_vault_settings(&patch)
                .expect("update vault settings in sqlite");
            assert_eq!(updated.auto_sync_cadence, variant);

            let settings_json =
                serde_json::to_string(&updated).expect("serialize VaultSettings JSON");
            assert!(
                settings_json.contains(&format!(r#""autoSyncCadence":"{wire}""#)),
                "expected wire cadence `{wire}` in VaultSettings JSON: {settings_json}"
            );
            let round_tripped: VaultSettings =
                serde_json::from_str(&settings_json).expect("deserialize VaultSettings JSON");
            assert_eq!(round_tripped.auto_sync_cadence, variant);
        }

        // 4. Legacy alias compatibility if an older DB stored `every6_hours` / `every12_hours`.
        let legacy_6: AutoSyncCadence =
            serde_json::from_str(r#""every6_hours""#).expect("legacy every6_hours alias");
        assert_eq!(legacy_6, AutoSyncCadence::Every6Hours);
        assert_eq!(
            serde_json::to_string(&legacy_6).unwrap(),
            r#""every_6_hours""#
        );

        let legacy_12: AutoSyncCadence =
            serde_json::from_str(r#""every12_hours""#).expect("legacy every12_hours alias");
        assert_eq!(legacy_12, AutoSyncCadence::Every12Hours);
        assert_eq!(
            serde_json::to_string(&legacy_12).unwrap(),
            r#""every_12_hours""#
        );
    }

    #[test]
    fn update_preferences_migrate_patch_and_clear_through_json_and_sqlite() {
        let vault = tempfile::TempDir::new().expect("temp vault");
        let db = crate::db::Database::open(vault.path()).expect("open db");

        // 1. Existing/fresh SQLite DB without update preference rows defaults safely.
        let initial = db.get_vault_settings().expect("read initial settings");
        assert!(initial.auto_check_updates);
        assert_eq!(initial.skipped_update_version, None);
        assert_eq!(initial.update_snoozed_until, None);
        assert_eq!(initial.last_update_check_at, None);
        assert_eq!(initial.last_seen_app_version, None);

        // Legacy VaultSettings JSON lacking the 5 new keys deserializes with defaults.
        let legacy_json = serde_json::json!({
            "vaultRoot": "/tmp/legacy",
            "layoutPreset": "term_course_category",
            "layoutTemplate": "{term}/{course_code} - {course_name}/{category}",
            "saveHtmlOnDisk": false,
            "harvestExternalPdfs": true,
            "harvestWebArticles": true,
            "maxExternalFileMb": 100,
            "theme": "system",
            "onboardingCompleted": true
        });
        let legacy_parsed: VaultSettings =
            serde_json::from_value(legacy_json).expect("deserialize legacy VaultSettings");
        assert!(legacy_parsed.auto_check_updates);
        assert_eq!(legacy_parsed.skipped_update_version, None);
        assert_eq!(legacy_parsed.update_snoozed_until, None);
        assert_eq!(legacy_parsed.last_update_check_at, None);
        assert_eq!(legacy_parsed.last_seen_app_version, None);

        // 2. Patch sets all 5 update preferences via camelCase JSON.
        let set_patch: VaultSettingsPatch = serde_json::from_str(
            r#"{
                "autoCheckUpdates": false,
                "skippedUpdateVersion": "0.2.0",
                "updateSnoozedUntil": "2026-12-10T12:34:56.789Z",
                "lastUpdateCheckAt": "2026-12-03T21:00:00Z",
                "lastSeenAppVersion": "0.1.0"
            }"#,
        )
        .expect("deserialize set patch");
        assert_eq!(set_patch.auto_check_updates, Some(false));
        assert_eq!(
            set_patch.skipped_update_version,
            Some(Some("0.2.0".to_string()))
        );
        assert_eq!(
            set_patch.update_snoozed_until,
            Some(Some("2026-12-10T12:34:56.789Z".to_string()))
        );
        assert_eq!(
            set_patch.last_update_check_at,
            Some(Some("2026-12-03T21:00:00Z".to_string()))
        );
        assert_eq!(
            set_patch.last_seen_app_version,
            Some(Some("0.1.0".to_string()))
        );

        let updated = db
            .update_vault_settings(&set_patch)
            .expect("persist set patch");
        assert!(!updated.auto_check_updates);
        assert_eq!(updated.skipped_update_version.as_deref(), Some("0.2.0"));
        assert_eq!(
            updated.update_snoozed_until.as_deref(),
            Some("2026-12-10T12:34:56.789Z")
        );
        assert_eq!(
            updated.last_update_check_at.as_deref(),
            Some("2026-12-03T21:00:00Z")
        );
        assert_eq!(updated.last_seen_app_version.as_deref(), Some("0.1.0"));

        // 3. Partial patch with omitted fields leaves all other update fields untouched.
        let partial_patch: VaultSettingsPatch =
            serde_json::from_str(r#"{"autoCheckUpdates": true}"#).expect("deserialize partial");
        assert_eq!(partial_patch.skipped_update_version, None);
        assert_eq!(partial_patch.update_snoozed_until, None);
        assert_eq!(partial_patch.last_update_check_at, None);
        assert_eq!(partial_patch.last_seen_app_version, None);

        let after_partial = db
            .update_vault_settings(&partial_patch)
            .expect("persist partial patch");
        assert!(after_partial.auto_check_updates);
        assert_eq!(
            after_partial.skipped_update_version.as_deref(),
            Some("0.2.0")
        );
        assert_eq!(
            after_partial.update_snoozed_until.as_deref(),
            Some("2026-12-10T12:34:56.789Z")
        );
        assert_eq!(
            after_partial.last_update_check_at.as_deref(),
            Some("2026-12-03T21:00:00Z")
        );
        assert_eq!(
            after_partial.last_seen_app_version.as_deref(),
            Some("0.1.0")
        );

        // 4. Explicit JSON `null` clears only the targeted nullable fields while leaving omitted ones intact.
        let clear_patch: VaultSettingsPatch = serde_json::from_str(
            r#"{
                "skippedUpdateVersion": null,
                "updateSnoozedUntil": null
            }"#,
        )
        .expect("deserialize clear patch");
        assert_eq!(clear_patch.skipped_update_version, Some(None));
        assert_eq!(clear_patch.update_snoozed_until, Some(None));
        assert_eq!(clear_patch.last_update_check_at, None);
        assert_eq!(clear_patch.last_seen_app_version, None);

        // Serialization round-trip preserves omitted (`None`) vs explicit clear (`Some(None)`).
        let clear_round_trip: VaultSettingsPatch =
            serde_json::from_str(&serde_json::to_string(&clear_patch).unwrap())
                .expect("round-trip clear patch");
        assert_eq!(clear_round_trip, clear_patch);

        let after_clear = db
            .update_vault_settings(&clear_patch)
            .expect("persist clear patch");
        assert_eq!(after_clear.skipped_update_version, None);
        assert_eq!(after_clear.update_snoozed_until, None);
        assert_eq!(
            after_clear.last_update_check_at.as_deref(),
            Some("2026-12-03T21:00:00Z")
        );
        assert_eq!(after_clear.last_seen_app_version.as_deref(), Some("0.1.0"));
    }
}
