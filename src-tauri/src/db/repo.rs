use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Row};
use sha2::{Digest, Sha256};

use crate::db::{asset_url_for_relative_path, default_vault_root, Database};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AssignmentDetail, AssignmentWithSubmissionSummary, AuthMethod, AutoDiscoverMode,
    AutoSyncCadence, ContentBacklink, CourseActivityStatus, CourseExternalTool, CourseOverview,
    CourseSummary, CourseSyncPolicy, CourseSyncStatus, DashboardSummary, EnrollmentState,
    ExternalAccount, ExternalCourseLink, ExternalPlatformKind, ExternalSubmissionDto,
    ExternalSubmissionFileDto, GlobalSubmissionEntry, InstitutionInfo, LayoutPreset, LibraryFilter,
    LibraryItem, LibraryItemCategory, LibraryItemSource, LibrarySortBy, LinkedResourceDetail,
    LinkedResourceStatus, LinkedResourceSummary, LinkedResourceTier, ModuleItemDto,
    ModuleWithItems, MyWorkFilter, PageDetail, PathMove, PostDetail, PostReplyDto, PostSummary,
    PostType, RecentItem, RubricCriterion, SubmissionAttachmentDto, SubmissionCommentAttachmentDto,
    SubmissionCommentDto, SubmissionDetail, SyncRunStatus, TermDisplayStyle, ThemePreference,
    VaultSettings, VaultSettingsPatch,
};
use crate::sync::activity::{
    classify_course_activity, is_auto_sync_eligible, CourseActivityInput, TermDateContext,
    TermDateLookup,
};

// ============================================================================
// Input & Internal Record Structs
// ============================================================================

#[derive(Debug, Clone)]
pub struct UpsertInstitution {
    pub id: String,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: AuthMethod,
    pub canvas_user_id: Option<i64>,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub user_avatar_url: Option<String>,
    pub last_verified_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InstitutionRecord {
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
    pub is_disconnected: bool,
    pub session_expired: bool,
    pub is_hidden: bool,
    pub last_synced_at: Option<String>,
    pub synced_courses_count: u64,
}

impl InstitutionRecord {
    pub fn to_institution_info(&self) -> InstitutionInfo {
        InstitutionInfo {
            id: self.id.clone(),
            base_url: self.base_url.clone(),
            display_name: self.display_name.clone(),
            auth_method: self.auth_method,
            canvas_user_id: self.canvas_user_id,
            user_name: self.user_name.clone(),
            user_email: self.user_email.clone(),
            user_avatar_url: self.user_avatar_url.clone(),
            last_verified_at: self.last_verified_at.clone(),
            created_at: self.created_at.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpsertCourse {
    pub id: i64,
    pub institution_id: String,
    pub course_code: String,
    pub name: String,
    pub term_id: Option<i64>,
    pub term_name: String,
    pub enrollment_state: EnrollmentState,
    pub workflow_state: String,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub instructor_names: Vec<String>,
    pub syllabus_html: Option<String>,
    pub syllabus_md_path: Option<String>,
    pub accent_hue: Option<i32>,
    pub selected_for_sync: bool,
    pub sync_status: CourseSyncStatus,
    pub last_synced_at: Option<String>,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CourseRecord {
    pub id: i64,
    pub canvas_course_id: i64,
    pub institution_id: String,
    pub institution_name: String,
    pub institution_base_url: String,
    pub course_code: String,
    pub name: String,
    pub term_id: Option<i64>,
    pub term_name: String,
    pub enrollment_state: EnrollmentState,
    pub workflow_state: String,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub instructor_names: Vec<String>,
    pub syllabus_html: Option<String>,
    pub syllabus_md_path: Option<String>,
    pub accent_hue: i32,
    pub selected_for_sync: bool,
    pub sync_status: CourseSyncStatus,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertModule {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub position: i64,
    pub published: bool,
}

#[derive(Debug, Clone)]
pub struct UpsertModuleItem {
    pub id: i64,
    pub module_id: i64,
    pub course_id: i64,
    pub title: String,
    pub item_type: String,
    pub position: i64,
    pub indent: i64,
    pub content_id: Option<i64>,
    pub page_url: Option<String>,
    pub external_url: Option<String>,
    pub linked_resource_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertPage {
    pub id: String,
    pub course_id: i64,
    pub canvas_page_id: Option<i64>,
    pub slug: String,
    pub title: String,
    pub html_url: Option<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub body_markdown: Option<String>,
    pub is_front_page: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRecord {
    pub id: String,
    pub course_id: i64,
    pub canvas_page_id: Option<i64>,
    pub slug: String,
    pub title: String,
    pub html_url: Option<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub body_markdown: Option<String>,
    pub is_front_page: bool,
}

#[derive(Debug, Clone)]
pub struct UpsertFile {
    pub id: i64,
    pub course_id: i64,
    pub folder_path: Option<String>,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub canvas_updated_at: Option<String>,
    pub discovered_via: String,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    pub id: i64,
    pub course_id: i64,
    pub folder_path: Option<String>,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub canvas_updated_at: Option<String>,
    pub discovered_via: String,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
    pub extracted_text_indexed: bool,
}

#[derive(Debug, Clone)]
pub struct UpsertAssignment {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub html_url: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub submission_types: Vec<String>,
    pub rubric_json: Option<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub description_md: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AssignmentRecord {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub html_url: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub submission_types: Vec<String>,
    pub rubric_json: Option<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub description_md: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertSubmission {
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
    pub rubric_assessment_json: Option<String>,
    pub feedback_md_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SubmissionRecord {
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
    pub rubric_assessment_json: Option<String>,
    pub feedback_md_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertSubmissionAttachment {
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
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmissionAttachmentRecord {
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
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertSubmissionComment {
    pub id: i64,
    pub submission_id: i64,
    pub author_name: String,
    pub author_id: Option<i64>,
    pub created_at: Option<String>,
    pub comment_text: String,
}

#[derive(Debug, Clone)]
pub struct UpsertSubmissionCommentAttachment {
    pub id: i64,
    pub comment_id: i64,
    pub submission_id: i64,
    pub assignment_id: i64,
    pub course_id: i64,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmissionCommentAttachmentRecord {
    pub id: i64,
    pub comment_id: i64,
    pub submission_id: i64,
    pub assignment_id: i64,
    pub course_id: i64,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertCourseExternalTool {
    pub id: String,
    pub course_id: i64,
    pub tool_id: Option<String>,
    pub label: String,
    pub platform_kind: ExternalPlatformKind,
    pub launch_url: Option<String>,
    pub domain: Option<String>,
    pub source: String,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AssignmentExternalMetadata {
    pub external_tool_url: Option<String>,
    pub external_platform: Option<ExternalPlatformKind>,
    pub is_quiz_lti: bool,
    pub quiz_id: Option<i64>,
    pub assignment_group_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertExternalSubmission {
    pub id: String,
    pub course_id: Option<i64>,
    pub assignment_id: Option<i64>,
    pub external_course_link_id: Option<String>,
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
    pub synced_at: String,
}

#[derive(Debug, Clone)]
pub struct UpsertExternalSubmissionFile {
    pub id: String,
    pub external_submission_id: String,
    pub course_id: Option<i64>,
    pub file_role: String,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
    pub download_status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertPost {
    pub id: i64,
    pub course_id: i64,
    pub post_type: PostType,
    pub title: String,
    pub author_name: Option<String>,
    pub posted_at: Option<String>,
    pub html_url: Option<String>,
    pub body_markdown: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub reply_count: i64,
}

#[derive(Debug, Clone)]
pub struct PostRecord {
    pub id: i64,
    pub course_id: i64,
    pub post_type: PostType,
    pub title: String,
    pub author_name: Option<String>,
    pub posted_at: Option<String>,
    pub html_url: Option<String>,
    pub body_markdown: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub reply_count: i64,
}

#[derive(Debug, Clone)]
pub struct UpsertPostReply {
    pub id: i64,
    pub post_id: i64,
    pub parent_reply_id: Option<i64>,
    pub author_name: Option<String>,
    pub created_at: Option<String>,
    pub message_md: String,
}

#[derive(Debug, Clone)]
pub struct UpsertLinkedResource {
    pub id: String,
    pub course_id: i64,
    pub original_url: String,
    pub final_url: Option<String>,
    pub title: Option<String>,
    pub anchor_text: Option<String>,
    pub tier: LinkedResourceTier,
    pub status: LinkedResourceStatus,
    pub content_type: Option<String>,
    pub size_bytes: Option<i64>,
    pub local_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub reading_time_min: Option<i64>,
    pub http_status: Option<i64>,
    pub error_message: Option<String>,
    pub fetched_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertContentReference {
    pub course_id: i64,
    pub source_kind: String,
    pub source_id: String,
    pub target_kind: String,
    pub target_id: String,
    pub link_label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SyncRunRecord {
    pub id: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub status: SyncRunStatus,
    pub courses_total: i64,
    pub courses_done: i64,
    pub files_downloaded: i64,
    pub articles_archived: i64,
    pub bookmarks_saved: i64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncRunUpdate {
    pub id: String,
    pub finished_at: Option<String>,
    pub status: Option<SyncRunStatus>,
    pub courses_total: Option<i64>,
    pub courses_done: Option<i64>,
    pub files_downloaded: Option<i64>,
    pub articles_archived: Option<i64>,
    pub bookmarks_saved: Option<i64>,
    pub warnings: Option<Vec<String>>,
}

/// Metadata for a tracked file on disk used by `vault::organizer` during layout reorganization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedVaultFile {
    pub entity_kind: String,
    pub entity_id: String,
    pub course_id: i64,
    pub institution_id: String,
    pub institution_name: String,
    pub course_code: String,
    pub course_name: String,
    pub term_name: String,
    pub module_name: Option<String>,
    pub module_position: Option<i64>,
    pub title: String,
    pub filename: String,
    pub current_path: String,
    pub assignment_name: Option<String>,
    pub folder_path: Option<String>,
    pub posted_at: Option<String>,
    pub post_type: Option<PostType>,
    pub is_markdown: bool,
    pub platform: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertExternalAccount {
    pub id: String,
    pub platform: String,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: String,
    pub external_user_id: Option<String>,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub metadata_json: Option<String>,
    pub last_verified_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpsertExternalCourseLink {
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
}

#[derive(Debug, Clone)]
pub struct ReconcileExternalSubmissionFileRecord {
    pub id: String,
    pub external_submission_id: String,
    pub course_id: Option<i64>,
    pub file_role: String,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub local_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReconcileExternalSubmissionRecord {
    pub id: String,
    pub course_id: Option<i64>,
    pub assignment_id: Option<i64>,
    pub external_course_link_id: Option<String>,
    pub platform: String,
    pub external_assignment_id: Option<String>,
    pub external_submission_id: Option<String>,
    pub title: String,
    pub source_url: Option<String>,
    pub feedback_md_path: Option<String>,
    pub files: Vec<ReconcileExternalSubmissionFileRecord>,
}

/// Summary of each course's identity and institution metadata used for cross-account
/// vault folder collision detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseRootOwner {
    pub course_id: i64,
    pub institution_id: String,
    pub institution_name: String,
    pub term_name: String,
    pub course_code: String,
    pub course_name: String,
    pub existing_root_hint: Option<String>,
}

// ============================================================================
// Pure Helper Functions
// ============================================================================

/// Computes a deterministic institution ID from a normalized Canvas base URL.
pub fn deterministic_institution_id(normalized_base_url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(normalized_base_url.trim().to_ascii_lowercase().as_bytes());
    hex::encode(hasher.finalize())
}

/// Derives a stable positive 63-bit integer scope key from an `institution_id` string for
/// `entity_id_map`.
pub fn institution_scope_id(institution_id: &str) -> i64 {
    let digest = Sha256::digest(institution_id.as_bytes());
    let raw = u64::from_le_bytes(digest[..8].try_into().expect("sha256 >= 8 bytes"));
    (raw & 0x7FFF_FFFF_FFFF_FFFF) as i64
}

/// Computes a deterministic, collision-safe positive 51-bit integer ID in
/// `[2^50, 2^51)` (strictly `< Number.MAX_SAFE_INTEGER = 2^53 - 1`, never colliding with
/// negative synthetic IDs or typical small Canvas IDs).
pub fn deterministic_scoped_local_id(
    entity_kind: &str,
    scope_id: i64,
    canvas_id: i64,
    attempt: u32,
) -> i64 {
    let digest =
        Sha256::digest(format!("{entity_kind}:{scope_id}:{canvas_id}:{attempt}").as_bytes());
    let raw = u64::from_le_bytes(digest[..8].try_into().expect("sha256 >= 8 bytes"));
    let masked = (raw & ((1u64 << 50) - 1)) | (1u64 << 50);
    masked as i64
}

/// Computes a deterministic linked resource ID (`SHA-256(course_id + "\n" + normalized_url)`).
pub fn deterministic_linked_resource_id(course_id: i64, normalized_url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{course_id}\n{}", normalized_url.trim()).as_bytes());
    hex::encode(hasher.finalize())
}

/// Computes a deterministic ID for a discovered course external tool (`SHA-256(course_id + source + tool_key)`).
pub fn deterministic_course_tool_id(course_id: i64, source: &str, tool_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{course_id}\n{}\n{}",
            source.trim().to_ascii_lowercase(),
            tool_key.trim().to_ascii_lowercase()
        )
        .as_bytes(),
    );
    hex::encode(hasher.finalize())
}

/// Derives a deterministic, JS-safe negative i64 identifier for synthetic/standalone UI entries.
pub fn synthetic_negative_id(key: &str) -> i64 {
    let digest = Sha256::digest(key.as_bytes());
    let raw = u64::from_le_bytes(digest[..8].try_into().expect("sha256 >= 8 bytes"));
    -((raw % 900_000_000) as i64 + 1_000_000)
}

/// Computes a deterministic ID for an external course link (`SHA-256(external_account_id + external_course_id)`).
pub fn deterministic_external_course_link_id(
    external_account_id: &str,
    external_course_id: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}\n{}",
            external_account_id.trim(),
            external_course_id.trim()
        )
        .as_bytes(),
    );
    hex::encode(hasher.finalize())
}

/// Computes a deterministic ID for an external submission (`SHA-256(platform + scope + external_id)`).
pub fn deterministic_external_submission_id(platform: &str, scope: &str, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}\n{}\n{}",
            platform.trim().to_ascii_lowercase(),
            scope.trim(),
            key.trim()
        )
        .as_bytes(),
    );
    hex::encode(hasher.finalize())
}

/// Computes a deterministic ID for an external submission file (`SHA-256(submission_id + role + name)`).
pub fn deterministic_external_submission_file_id(
    external_submission_id: &str,
    role: &str,
    relative_name: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}\n{}\n{}",
            external_submission_id.trim(),
            role.trim().to_ascii_lowercase(),
            relative_name.trim().to_ascii_lowercase()
        )
        .as_bytes(),
    );
    hex::encode(hasher.finalize())
}

/// Picks a deterministic Aurora palette hue seed for a course.
pub fn compute_accent_hue(course_id: i64, course_code: &str) -> i32 {
    const AURORA_HUES: [i32; 6] = [225, 178, 275, 28, 152, 205];
    let mut hasher = Sha256::new();
    hasher.update(course_id.to_le_bytes());
    hasher.update(course_code.as_bytes());
    let digest = hasher.finalize();
    let idx = (digest[0] as usize) % AURORA_HUES.len();
    AURORA_HUES[idx]
}

/// Extracts the display host/domain from a URL string (stripping leading `www.`).
pub fn extract_domain(url_str: &str) -> Option<String> {
    url::Url::parse(url_str)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_string())
}

/// Classifies a file/resource into a `LibraryItemCategory` using MIME type and filename extension.
pub fn classify_library_category(
    content_type: Option<&str>,
    filename_or_path: Option<&str>,
) -> LibraryItemCategory {
    let ct = content_type.unwrap_or("").to_ascii_lowercase();
    let ext = filename_or_path
        .and_then(|f| Path::new(f).extension())
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    if ct.contains("pdf") || ext == "pdf" {
        return LibraryItemCategory::Pdfs;
    }

    if matches!(ext.as_str(), "ppt" | "pptx" | "key" | "odp")
        || ct.contains("presentation")
        || ct.contains("powerpoint")
    {
        return LibraryItemCategory::Slides;
    }

    if ct.starts_with("image/")
        || ct.starts_with("audio/")
        || ct.starts_with("video/")
        || matches!(
            ext.as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "svg"
                | "bmp"
                | "ico"
                | "mp3"
                | "wav"
                | "ogg"
                | "m4a"
                | "flac"
                | "mp4"
                | "mov"
                | "webm"
                | "mkv"
        )
    {
        return LibraryItemCategory::ImagesMedia;
    }

    if matches!(
        ext.as_str(),
        "py" | "rs"
            | "c"
            | "h"
            | "cpp"
            | "cc"
            | "cxx"
            | "hpp"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "java"
            | "kt"
            | "go"
            | "rb"
            | "php"
            | "swift"
            | "cs"
            | "sh"
            | "bash"
            | "zsh"
            | "sql"
            | "r"
            | "m"
            | "jl"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "csv"
            | "tsv"
            | "ipynb"
            | "zip"
            | "tar"
            | "gz"
            | "tgz"
            | "7z"
            | "xlsx"
            | "xls"
            | "parquet"
    ) || ct.contains("spreadsheet")
        || ct.contains("csv")
        || ct.contains("json")
        || ct.contains("zip")
    {
        return LibraryItemCategory::CodeData;
    }

    LibraryItemCategory::Documents
}

/// Strips a leading YAML frontmatter block (`---\n...\n---\n`) from Markdown content.
pub fn strip_yaml_frontmatter(md: &str) -> &str {
    let trimmed = md.trim_start_matches('\u{feff}');
    if let Some(rest) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
    {
        if let Some(end_idx) = rest.find("\n---") {
            let after_marker = &rest[end_idx + 4..];
            let after_newline = after_marker
                .strip_prefix("\r\n")
                .or_else(|| after_marker.strip_prefix('\n'))
                .unwrap_or(after_marker);
            return after_newline.trim_start_matches(['\r', '\n']);
        }
    }
    trimmed
}

fn make_excerpt(md: Option<&str>) -> Option<String> {
    let raw = md?;
    let body = strip_yaml_frontmatter(raw);
    let compact: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return None;
    }
    if compact.chars().count() <= 180 {
        Some(compact)
    } else {
        let truncated: String = compact.chars().take(179).collect();
        Some(format!("{}…", truncated.trim_end()))
    }
}

fn auth_method_from_str(s: &str) -> AuthMethod {
    match s {
        "pat" => AuthMethod::Pat,
        "demo" => AuthMethod::Demo,
        _ => AuthMethod::SsoCookie,
    }
}

fn enrollment_state_to_str(s: EnrollmentState) -> &'static str {
    match s {
        EnrollmentState::Active => "active",
        EnrollmentState::Completed => "completed",
        EnrollmentState::Invited => "invited",
        EnrollmentState::Other => "other",
    }
}

fn enrollment_state_from_str(s: &str) -> EnrollmentState {
    match s {
        "active" => EnrollmentState::Active,
        "completed" => EnrollmentState::Completed,
        "invited" => EnrollmentState::Invited,
        _ => EnrollmentState::Other,
    }
}

fn course_sync_status_to_str(s: CourseSyncStatus) -> &'static str {
    match s {
        CourseSyncStatus::Pending => "pending",
        CourseSyncStatus::Syncing => "syncing",
        CourseSyncStatus::Synced => "synced",
        CourseSyncStatus::Partial => "partial",
        CourseSyncStatus::Error => "error",
    }
}

fn course_sync_status_from_str(s: &str) -> CourseSyncStatus {
    match s {
        "syncing" => CourseSyncStatus::Syncing,
        "synced" => CourseSyncStatus::Synced,
        "partial" => CourseSyncStatus::Partial,
        "error" => CourseSyncStatus::Error,
        _ => CourseSyncStatus::Pending,
    }
}

fn post_type_to_str(t: PostType) -> &'static str {
    match t {
        PostType::Announcement => "announcement",
        PostType::Discussion => "discussion",
    }
}

fn post_type_from_str(s: &str) -> PostType {
    match s {
        "announcement" => PostType::Announcement,
        _ => PostType::Discussion,
    }
}

fn linked_tier_to_str(t: LinkedResourceTier) -> &'static str {
    match t {
        LinkedResourceTier::CanvasInternal => "canvas_internal",
        LinkedResourceTier::ExternalFile => "external_file",
        LinkedResourceTier::WebArticle => "web_article",
        LinkedResourceTier::Bookmark => "bookmark",
    }
}

fn linked_tier_from_str(s: &str) -> LinkedResourceTier {
    match s {
        "canvas_internal" => LinkedResourceTier::CanvasInternal,
        "external_file" => LinkedResourceTier::ExternalFile,
        "web_article" => LinkedResourceTier::WebArticle,
        _ => LinkedResourceTier::Bookmark,
    }
}

fn linked_status_to_str(s: LinkedResourceStatus) -> &'static str {
    match s {
        LinkedResourceStatus::Pending => "pending",
        LinkedResourceStatus::Downloaded => "downloaded",
        LinkedResourceStatus::Archived => "archived",
        LinkedResourceStatus::AuthRequired => "auth_required",
        LinkedResourceStatus::StreamingEmbed => "streaming_embed",
        LinkedResourceStatus::ExternalPlatform => "external_platform",
        LinkedResourceStatus::Paywalled => "paywalled",
        LinkedResourceStatus::TooLarge => "too_large",
        LinkedResourceStatus::Unreachable => "unreachable",
        LinkedResourceStatus::ManualAttached => "manual_attached",
    }
}

fn linked_status_from_str(s: &str) -> LinkedResourceStatus {
    match s {
        "downloaded" => LinkedResourceStatus::Downloaded,
        "archived" => LinkedResourceStatus::Archived,
        "auth_required" => LinkedResourceStatus::AuthRequired,
        "streaming_embed" => LinkedResourceStatus::StreamingEmbed,
        "external_platform" => LinkedResourceStatus::ExternalPlatform,
        "paywalled" => LinkedResourceStatus::Paywalled,
        "too_large" => LinkedResourceStatus::TooLarge,
        "unreachable" => LinkedResourceStatus::Unreachable,
        "manual_attached" => LinkedResourceStatus::ManualAttached,
        _ => LinkedResourceStatus::Pending,
    }
}

fn sync_run_status_to_str(s: SyncRunStatus) -> &'static str {
    match s {
        SyncRunStatus::Idle => "idle",
        SyncRunStatus::Running => "running",
        SyncRunStatus::Paused => "paused",
        SyncRunStatus::PausedAuth => "paused_auth",
        SyncRunStatus::Completed => "completed",
        SyncRunStatus::Partial => "partial",
        SyncRunStatus::Cancelled => "cancelled",
        SyncRunStatus::Failed => "failed",
    }
}

fn sync_run_status_from_str(s: &str) -> SyncRunStatus {
    match s {
        "idle" => SyncRunStatus::Idle,
        "running" => SyncRunStatus::Running,
        "paused" => SyncRunStatus::Paused,
        "paused_auth" => SyncRunStatus::PausedAuth,
        "completed" => SyncRunStatus::Completed,
        "partial" => SyncRunStatus::Partial,
        "cancelled" => SyncRunStatus::Cancelled,
        _ => SyncRunStatus::Failed,
    }
}

fn parse_string_vec_json(raw: Option<String>) -> Vec<String> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

fn parse_rubric_criteria(
    rubric_json: Option<&str>,
    assessment_json: Option<&str>,
) -> Vec<RubricCriterion> {
    let mut criteria: Vec<RubricCriterion> = rubric_json
        .and_then(|raw| serde_json::from_str::<Vec<RubricCriterion>>(raw).ok())
        .unwrap_or_default();

    if let Some(raw_assessment) = assessment_json {
        if let Ok(map) = serde_json::from_str::<HashMap<String, serde_json::Value>>(raw_assessment)
        {
            for crit in &mut criteria {
                if let Some(entry) = map.get(&crit.id) {
                    if let Some(pts) = entry.get("points").and_then(|v| v.as_f64()) {
                        crit.earned_points = Some(pts);
                    }
                    if let Some(rid) = entry
                        .get("rating_id")
                        .or_else(|| entry.get("ratingId"))
                        .and_then(|v| v.as_str())
                    {
                        crit.earned_rating_id = Some(rid.to_string());
                    }
                    if let Some(comment) = entry.get("comments").and_then(|v| v.as_str()) {
                        if !comment.trim().is_empty() {
                            crit.comments = Some(comment.to_string());
                        }
                    }
                }
            }
        }
    }

    criteria
}

fn row_to_institution(row: &Row<'_>) -> rusqlite::Result<InstitutionInfo> {
    let auth_method_str: String = row.get(3)?;
    Ok(InstitutionInfo {
        id: row.get(0)?,
        base_url: row.get(1)?,
        display_name: row.get(2)?,
        auth_method: auth_method_from_str(&auth_method_str),
        canvas_user_id: row.get(4)?,
        user_name: row.get(5)?,
        user_email: row.get(6)?,
        user_avatar_url: row.get(7)?,
        last_verified_at: row.get(8)?,
        created_at: row.get(9)?,
    })
}

fn row_to_institution_record(row: &Row<'_>) -> rusqlite::Result<InstitutionRecord> {
    let auth_method_str: String = row.get(3)?;
    Ok(InstitutionRecord {
        id: row.get(0)?,
        base_url: row.get(1)?,
        display_name: row.get(2)?,
        auth_method: auth_method_from_str(&auth_method_str),
        canvas_user_id: row.get(4)?,
        user_name: row.get(5)?,
        user_email: row.get(6)?,
        user_avatar_url: row.get(7)?,
        last_verified_at: row.get(8)?,
        created_at: row.get(9)?,
        is_disconnected: row.get::<_, i64>(10)? != 0,
        session_expired: row.get::<_, i64>(11)? != 0,
        is_hidden: row.get::<_, i64>(12)? != 0,
        last_synced_at: row.get(13)?,
        synced_courses_count: row.get::<_, i64>(14)?.max(0) as u64,
    })
}

fn extract_term_dates_from_raw_json(raw_json: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(raw) = raw_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return (None, None);
    };
    let term = match val.get("term") {
        Some(t) => t,
        None => return (None, None),
    };
    let start_at = term
        .get("start_at")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let end_at = term
        .get("end_at")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    (start_at, end_at)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointCacheEntry {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

struct CourseSummaryRow {
    summary: CourseSummary,
    is_demo: bool,
    latest_activity_at: Option<String>,
}

fn row_to_course_summary_raw(row: &Row<'_>) -> rusqlite::Result<CourseSummaryRow> {
    let enrollment_str: String = row.get(9)?;
    let instructor_json: Option<String> = row.get(13)?;
    let selected_int: i64 = row.get(15)?;
    let sync_status_str: String = row.get(16)?;
    let raw_json: Option<String> = row.get(24)?;
    let policy_str: String = row.get(25)?;
    let auth_method_str: Option<String> = row.get(26)?;
    let latest_activity_at: Option<String> = row.get(27)?;
    let (term_start_at, term_end_at) = extract_term_dates_from_raw_json(raw_json.as_deref());
    let policy = CourseSyncPolicy::from_str_lossy(&policy_str);
    let is_demo = auth_method_str
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("demo"));

    Ok(CourseSummaryRow {
        summary: CourseSummary {
            id: row.get(0)?,
            canvas_course_id: row.get(1)?,
            institution_id: row.get(2)?,
            institution_name: row.get(3)?,
            institution_base_url: row.get(4)?,
            course_code: row.get(5)?,
            name: row.get(6)?,
            term_id: row.get(7)?,
            term_name: row.get(8)?,
            term_start_at,
            term_end_at,
            enrollment_state: enrollment_state_from_str(&enrollment_str),
            workflow_state: row.get(10)?,
            start_at: row.get(11)?,
            end_at: row.get(12)?,
            instructor_names: parse_string_vec_json(instructor_json),
            accent_hue: row.get(14)?,
            selected_for_sync: selected_int != 0,
            sync_status: course_sync_status_from_str(&sync_status_str),
            last_synced_at: row.get(17)?,
            auto_sync_policy: policy,
            activity_status: CourseActivityStatus::ActiveToday,
            activity_reason: None,
            auto_sync_eligible: true,
            modules_count: row.get::<_, i64>(18)?.max(0) as u64,
            files_count: row.get::<_, i64>(19)?.max(0) as u64,
            linked_resources_count: row.get::<_, i64>(20)?.max(0) as u64,
            assignments_count: row.get::<_, i64>(21)?.max(0) as u64,
            submissions_count: row.get::<_, i64>(22)?.max(0) as u64,
            posts_count: row.get::<_, i64>(23)?.max(0) as u64,
        },
        is_demo,
        latest_activity_at,
    })
}

fn finalize_course_summaries(rows: Vec<CourseSummaryRow>) -> Vec<CourseSummary> {
    let now = Utc::now();
    let mut lookup = TermDateLookup::default();
    for row in &rows {
        let c = &row.summary;
        lookup.record(
            &c.institution_id,
            c.term_id,
            &c.term_name,
            &TermDateContext {
                term_start_at: c.term_start_at.clone(),
                term_end_at: c.term_end_at.clone(),
                start_at: c.start_at.clone(),
                end_at: c.end_at.clone(),
            },
        );
    }

    rows.into_iter()
        .map(|mut row| {
            let own_dates = TermDateContext {
                term_start_at: row.summary.term_start_at.clone(),
                term_end_at: row.summary.term_end_at.clone(),
                start_at: row.summary.start_at.clone(),
                end_at: row.summary.end_at.clone(),
            };
            let resolved_dates = lookup.resolve(
                &row.summary.institution_id,
                row.summary.term_id,
                &row.summary.term_name,
                &own_dates,
            );
            let assessment = classify_course_activity(
                &CourseActivityInput {
                    institution_id: &row.summary.institution_id,
                    is_demo: row.is_demo,
                    course_code: &row.summary.course_code,
                    name: &row.summary.name,
                    term_name: &row.summary.term_name,
                    enrollment_state: row.summary.enrollment_state,
                    workflow_state: &row.summary.workflow_state,
                    access_restricted: false,
                    dates: resolved_dates,
                    last_synced_at: row.summary.last_synced_at.as_deref(),
                    latest_activity_at: row.latest_activity_at.as_deref(),
                },
                now,
            );
            row.summary.activity_status = assessment.status;
            row.summary.activity_reason = Some(assessment.reason);
            row.summary.auto_sync_eligible = is_auto_sync_eligible(
                row.summary.auto_sync_policy,
                assessment.status,
                row.summary.sync_status,
            );
            row.summary
        })
        .collect()
}

fn row_to_course_record(row: &Row<'_>) -> rusqlite::Result<CourseRecord> {
    let enrollment_str: String = row.get(9)?;
    let instructors_json: Option<String> = row.get(13)?;
    let sync_str: String = row.get(18)?;
    Ok(CourseRecord {
        id: row.get(0)?,
        canvas_course_id: row.get(1)?,
        institution_id: row.get(2)?,
        institution_name: row.get(3)?,
        institution_base_url: row.get(4)?,
        course_code: row.get(5)?,
        name: row.get(6)?,
        term_id: row.get(7)?,
        term_name: row.get(8)?,
        enrollment_state: enrollment_state_from_str(&enrollment_str),
        workflow_state: row.get(10)?,
        start_at: row.get(11)?,
        end_at: row.get(12)?,
        instructor_names: parse_string_vec_json(instructors_json),
        syllabus_html: row.get(14)?,
        syllabus_md_path: row.get(15)?,
        accent_hue: row.get(16)?,
        selected_for_sync: row.get::<_, i64>(17)? != 0,
        sync_status: course_sync_status_from_str(&sync_str),
        last_synced_at: row.get(19)?,
    })
}

fn row_to_page_record(row: &Row<'_>) -> rusqlite::Result<PageRecord> {
    Ok(PageRecord {
        id: row.get(0)?,
        course_id: row.get(1)?,
        canvas_page_id: row.get(2)?,
        slug: row.get(3)?,
        title: row.get(4)?,
        html_url: row.get(5)?,
        updated_at: row.get(6)?,
        local_md_path: row.get(7)?,
        snapshot_path: row.get(8)?,
        body_markdown: row.get(9)?,
        is_front_page: row.get::<_, i64>(10)? != 0,
    })
}

fn row_to_file_record(row: &Row<'_>) -> rusqlite::Result<FileRecord> {
    Ok(FileRecord {
        id: row.get(0)?,
        course_id: row.get(1)?,
        folder_path: row.get(2)?,
        display_name: row.get(3)?,
        filename: row.get(4)?,
        content_type: row.get(5)?,
        size_bytes: row.get(6)?,
        source_url: row.get(7)?,
        canvas_updated_at: row.get(8)?,
        discovered_via: row.get(9)?,
        local_path: row.get(10)?,
        sha256: row.get(11)?,
        download_status: row.get(12)?,
        error_message: row.get(13)?,
        extracted_text_indexed: row.get::<_, i64>(14)? != 0,
    })
}

fn file_record_to_library_item(file: &FileRecord) -> LibraryItem {
    let category = classify_library_category(Some(&file.content_type), Some(&file.filename));
    let asset_url = file.local_path.as_deref().map(asset_url_for_relative_path);
    LibraryItem {
        id: file.id.to_string(),
        course_id: file.course_id,
        source: LibraryItemSource::CanvasFile,
        title: file.display_name.clone(),
        filename: Some(file.filename.clone()),
        content_type: Some(file.content_type.clone()),
        category,
        size_bytes: Some(file.size_bytes),
        status: file.download_status.clone(),
        error_message: file.error_message.clone(),
        domain: file.source_url.as_deref().and_then(extract_domain),
        original_url: file.source_url.clone(),
        local_path: file.local_path.clone(),
        asset_url,
        snapshot_asset_url: None,
        reading_time_min: None,
        discovered_via: Some(file.discovered_via.clone()),
        updated_at: file.canvas_updated_at.clone(),
    }
}

fn row_to_linked_resource_summary(row: &Row<'_>) -> rusqlite::Result<LinkedResourceSummary> {
    let original_url: String = row.get(2)?;
    let final_url: Option<String> = row.get(3)?;
    let tier_str: String = row.get(6)?;
    let status_str: String = row.get(7)?;
    let local_path: Option<String> = row.get(10)?;
    let snapshot_path: Option<String> = row.get(11)?;

    let domain = final_url
        .as_deref()
        .and_then(extract_domain)
        .or_else(|| extract_domain(&original_url));
    let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
    let snapshot_asset_url = snapshot_path.as_deref().map(asset_url_for_relative_path);

    Ok(LinkedResourceSummary {
        id: row.get(0)?,
        course_id: row.get(1)?,
        original_url,
        final_url,
        title: row.get(4)?,
        anchor_text: row.get(5)?,
        domain,
        tier: linked_tier_from_str(&tier_str),
        status: linked_status_from_str(&status_str),
        content_type: row.get(8)?,
        size_bytes: row.get(9)?,
        local_path,
        asset_url,
        snapshot_asset_url,
        reading_time_min: row.get(12)?,
        http_status: row.get(13)?,
        error_message: row.get(14)?,
        fetched_at: row.get(15)?,
    })
}

fn linked_resource_to_library_item(lr: &LinkedResourceSummary) -> LibraryItem {
    let filename = lr
        .local_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string);

    let (source, category) = if lr.status == LinkedResourceStatus::Archived
        || lr.tier == LinkedResourceTier::WebArticle
    {
        (
            LibraryItemSource::WebArticle,
            LibraryItemCategory::ArchivedArticles,
        )
    } else if lr.tier == LinkedResourceTier::ExternalFile
        || matches!(
            lr.status,
            LinkedResourceStatus::Downloaded | LinkedResourceStatus::ManualAttached
        )
    {
        (
            LibraryItemSource::ExternalFile,
            classify_library_category(lr.content_type.as_deref(), filename.as_deref()),
        )
    } else {
        (LibraryItemSource::Bookmark, LibraryItemCategory::Bookmarks)
    };

    let title = lr
        .title
        .clone()
        .or_else(|| lr.anchor_text.clone())
        .or_else(|| filename.clone())
        .unwrap_or_else(|| lr.original_url.clone());

    LibraryItem {
        id: lr.id.clone(),
        course_id: lr.course_id,
        source,
        title,
        filename,
        content_type: lr.content_type.clone(),
        category,
        size_bytes: lr.size_bytes,
        status: linked_status_to_str(lr.status).to_string(),
        error_message: lr.error_message.clone(),
        domain: lr.domain.clone(),
        original_url: Some(lr.original_url.clone()),
        local_path: lr.local_path.clone(),
        asset_url: lr.asset_url.clone(),
        snapshot_asset_url: lr.snapshot_asset_url.clone(),
        reading_time_min: lr.reading_time_min,
        discovered_via: Some(linked_tier_to_str(lr.tier).to_string()),
        updated_at: lr.fetched_at.clone(),
    }
}

fn row_to_submission_attachment_record(
    row: &Row<'_>,
) -> rusqlite::Result<SubmissionAttachmentRecord> {
    Ok(SubmissionAttachmentRecord {
        id: row.get(0)?,
        submission_id: row.get(1)?,
        assignment_id: row.get(2)?,
        course_id: row.get(3)?,
        display_name: row.get(4)?,
        filename: row.get(5)?,
        content_type: row.get(6)?,
        size_bytes: row.get(7)?,
        source_url: row.get(8)?,
        local_path: row.get(9)?,
        sha256: row.get(10)?,
        download_status: row.get(11)?,
        error_message: row.get(12)?,
    })
}

fn submission_attachment_to_dto(att: SubmissionAttachmentRecord) -> SubmissionAttachmentDto {
    let asset_url = att.local_path.as_deref().map(asset_url_for_relative_path);
    SubmissionAttachmentDto {
        id: att.id,
        submission_id: att.submission_id,
        assignment_id: att.assignment_id,
        course_id: att.course_id,
        display_name: att.display_name,
        filename: att.filename,
        content_type: att.content_type,
        size_bytes: att.size_bytes,
        source_url: att.source_url,
        local_path: att.local_path,
        asset_url,
        download_status: att.download_status,
        error_message: att.error_message,
    }
}

fn row_to_post_record(row: &Row<'_>) -> rusqlite::Result<PostRecord> {
    let post_type_str: String = row.get(2)?;
    Ok(PostRecord {
        id: row.get(0)?,
        course_id: row.get(1)?,
        post_type: post_type_from_str(&post_type_str),
        title: row.get(3)?,
        author_name: row.get(4)?,
        posted_at: row.get(5)?,
        html_url: row.get(6)?,
        body_markdown: row.get(7)?,
        local_md_path: row.get(8)?,
        snapshot_path: row.get(9)?,
        reply_count: row.get(10)?,
    })
}

const INSTITUTION_RECORD_SELECT: &str = "
SELECT
    i.id,
    i.base_url,
    i.display_name,
    i.auth_method,
    i.canvas_user_id,
    i.user_name,
    i.user_email,
    i.user_avatar_url,
    i.last_verified_at,
    i.created_at,
    i.is_disconnected,
    i.session_expired,
    i.is_hidden,
    (SELECT MAX(c.last_synced_at) FROM courses c WHERE c.institution_id = i.id) AS last_synced_at,
    (SELECT COUNT(*) FROM courses c WHERE c.institution_id = i.id) AS synced_courses_count
FROM institutions i
";

const COURSE_SUMMARY_SELECT: &str = "
SELECT
    c.id,
    COALESCE(c.canvas_course_id, c.id) AS canvas_course_id,
    c.institution_id,
    COALESCE(i.display_name, '') AS institution_name,
    COALESCE(i.base_url, '') AS institution_base_url,
    c.course_code,
    c.name,
    c.term_id,
    c.term_name,
    c.enrollment_state,
    c.workflow_state,
    c.start_at,
    c.end_at,
    c.instructor_names,
    c.accent_hue,
    c.selected_for_sync,
    c.sync_status,
    c.last_synced_at,
    (SELECT COUNT(*) FROM modules m WHERE m.course_id = c.id) AS modules_count,
    (SELECT COUNT(*) FROM files f WHERE f.course_id = c.id) AS files_count,
    (SELECT COUNT(*) FROM linked_resources lr WHERE lr.course_id = c.id AND lr.tier != 'canvas_internal') AS linked_resources_count,
    (SELECT COUNT(*) FROM assignments a WHERE a.course_id = c.id) AS assignments_count,
    (SELECT COUNT(*) FROM submissions s
     WHERE s.course_id = c.id
       AND (COALESCE(s.workflow_state, '') != 'unsubmitted'
            OR s.submitted_at IS NOT NULL
            OR EXISTS(SELECT 1 FROM submission_attachments sa WHERE sa.submission_id = s.id))
    ) AS submissions_count,
    (SELECT COUNT(*) FROM posts p WHERE p.course_id = c.id) AS posts_count,
    c.raw_json,
    c.auto_sync_policy,
    i.auth_method,
    (SELECT MAX(ts) FROM (
        SELECT MAX(a.due_at) AS ts FROM assignments a WHERE a.course_id = c.id
        UNION ALL
        SELECT MAX(a.updated_at) FROM assignments a WHERE a.course_id = c.id
        UNION ALL
        SELECT MAX(p.posted_at) FROM posts p WHERE p.course_id = c.id
        UNION ALL
        SELECT MAX(f.canvas_updated_at) FROM files f WHERE f.course_id = c.id
        UNION ALL
        SELECT MAX(pg.updated_at) FROM pages pg WHERE pg.course_id = c.id
    )) AS latest_activity_at
FROM courses c
LEFT JOIN institutions i ON i.id = c.institution_id
";

const LINKED_RESOURCE_SELECT: &str = "
SELECT
    id, course_id, original_url, final_url, title, anchor_text,
    tier, status, content_type, size_bytes, local_path, snapshot_path,
    reading_time_min, http_status, error_message, fetched_at
FROM linked_resources
";

const FILE_SELECT: &str = "
SELECT
    id, course_id, folder_path, display_name, filename, content_type,
    size_bytes, source_url, canvas_updated_at, discovered_via,
    local_path, sha256, download_status, error_message, extracted_text_indexed
FROM files
";

// ============================================================================
// Repository Implementation on Database
// ============================================================================

impl Database {
    // ------------------------------------------------------------------------
    // Institutions / Canvas Accounts
    // ------------------------------------------------------------------------

    pub fn upsert_institution(&self, inst: &UpsertInstitution) -> LockerResult<InstitutionInfo> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO institutions (
                    id, base_url, display_name, auth_method, canvas_user_id,
                    user_name, user_email, user_avatar_url, last_verified_at, created_at,
                    is_disconnected, session_expired, is_hidden
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0, 0)
                ON CONFLICT(id) DO UPDATE SET
                    base_url = excluded.base_url,
                    display_name = excluded.display_name,
                    auth_method = excluded.auth_method,
                    canvas_user_id = COALESCE(excluded.canvas_user_id, institutions.canvas_user_id),
                    user_name = excluded.user_name,
                    user_email = excluded.user_email,
                    user_avatar_url = excluded.user_avatar_url,
                    last_verified_at = COALESCE(excluded.last_verified_at, institutions.last_verified_at),
                    is_disconnected = 0,
                    session_expired = 0,
                    is_hidden = 0",
                params![
                    inst.id,
                    inst.base_url,
                    inst.display_name,
                    inst.auth_method.as_str(),
                    inst.canvas_user_id,
                    inst.user_name,
                    inst.user_email,
                    inst.user_avatar_url,
                    inst.last_verified_at,
                    now,
                ],
            )?;

            let info = conn.query_row(
                "SELECT id, base_url, display_name, auth_method, canvas_user_id,
                        user_name, user_email, user_avatar_url, last_verified_at, created_at
                 FROM institutions WHERE id = ?1",
                params![inst.id],
                row_to_institution,
            )?;
            Ok(info)
        })
    }

    pub fn get_institution(&self, institution_id: &str) -> LockerResult<Option<InstitutionRecord>> {
        self.with_conn(|conn| {
            let sql = format!("{INSTITUTION_RECORD_SELECT} WHERE i.id = ?1");
            let rec = conn
                .query_row(&sql, params![institution_id], row_to_institution_record)
                .optional()?;
            Ok(rec)
        })
    }

    pub fn list_institutions(&self, include_hidden: bool) -> LockerResult<Vec<InstitutionRecord>> {
        self.with_conn(|conn| {
            let where_clause = if include_hidden {
                ""
            } else {
                "WHERE i.is_hidden = 0"
            };
            let sql = format!(
                "{INSTITUTION_RECORD_SELECT}
                 {where_clause}
                 ORDER BY
                     i.is_disconnected ASC,
                     i.session_expired ASC,
                     COALESCE(i.last_verified_at, i.created_at) DESC,
                     i.created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], row_to_institution_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    /// Resolves the canonical `institutions.id` for an authenticated `(base_url, canvas_user_id)`
    /// pair before storing credentials in OS Keychain.
    ///
    /// - When `target_account_id` is `Some(id)` (targeted reconnect), verifies the row exists and
    ///   ensures the signed-in Canvas user matches if `canvas_user_id` was previously recorded.
    /// - When `target_account_id` is `None` (add/connect flow), reuses any existing row matching
    ///   `(base_url, canvas_user_id)` (including previously soft-removed hidden rows), or a legacy
    ///   row on `base_url` with `canvas_user_id IS NULL`. For a brand-new user on an unused host,
    ///   returns `institution_id_for_url(base_url)` for v1 compatibility; for a second user on an
    ///   already-present host, returns `account_id_for_url_and_user(base_url, canvas_user_id)`.
    pub fn resolve_account_id_for_auth(
        &self,
        normalized_base_url: &str,
        canvas_user_id: i64,
        target_account_id: Option<&str>,
    ) -> LockerResult<String> {
        if let Some(target_id) = target_account_id {
            let Some(existing) = self.get_institution(target_id)? else {
                return Err(LockerError::invalid_input(format!(
                    "Canvas account `{target_id}` not found"
                )));
            };
            if !existing
                .base_url
                .eq_ignore_ascii_case(normalized_base_url.trim().trim_end_matches('/'))
            {
                return Err(LockerError::invalid_input(format!(
                    "Reconnecting account `{}` requires URL `{}` (got `{}`)",
                    existing.display_name, existing.base_url, normalized_base_url
                )));
            }
            if let Some(expected_uid) = existing.canvas_user_id {
                if expected_uid != canvas_user_id {
                    let who = existing.user_name.as_deref().unwrap_or("the original user");
                    return Err(LockerError::invalid_input(format!(
                        "Signed into a different Canvas account than {who}. Sign in as {who} to reconnect, or use Add Canvas Account to connect a second account."
                    )));
                }
            }
            return Ok(existing.id);
        }

        self.with_conn(|conn| {
            // 1. Exact (base_url, canvas_user_id) match (including soft-removed rows -> seamless relink!)
            let exact: Option<String> = conn
                .query_row(
                    "SELECT id FROM institutions
                     WHERE lower(base_url) = lower(?1) AND canvas_user_id = ?2
                     LIMIT 1",
                    params![normalized_base_url, canvas_user_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = exact {
                return Ok(id);
            }

            // 2. Legacy row on same base_url with unknown canvas_user_id
            let legacy: Option<String> = conn
                .query_row(
                    "SELECT id FROM institutions
                     WHERE lower(base_url) = lower(?1) AND canvas_user_id IS NULL
                     LIMIT 1",
                    params![normalized_base_url],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = legacy {
                return Ok(id);
            }

            // 3. First account on this host uses v1-compatible `institution_id_for_url`.
            let default_id = crate::auth::institution_id_for_url(normalized_base_url);
            let default_taken: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM institutions WHERE id = ?1)",
                params![default_id],
                |r| r.get::<_, i64>(0),
            )? != 0;

            if !default_taken {
                Ok(default_id)
            } else {
                Ok(crate::auth::account_id_for_url_and_user(
                    normalized_base_url,
                    canvas_user_id,
                ))
            }
        })
    }

    pub fn get_active_institution_record(&self) -> LockerResult<Option<InstitutionRecord>> {
        self.with_conn(|conn| {
            let sql = format!(
                "{INSTITUTION_RECORD_SELECT}
                 WHERE i.is_hidden = 0
                 ORDER BY
                     i.is_disconnected ASC,
                     i.session_expired ASC,
                     CASE WHEN i.auth_method = 'demo' THEN 1 ELSE 0 END ASC,
                     COALESCE(i.last_verified_at, i.created_at) DESC,
                     i.created_at DESC
                 LIMIT 1"
            );
            let rec = conn
                .query_row(&sql, [], row_to_institution_record)
                .optional()?;
            Ok(rec)
        })
    }

    pub fn get_active_institution(&self) -> LockerResult<Option<InstitutionInfo>> {
        Ok(self
            .get_active_institution_record()?
            .map(|r| r.to_institution_info()))
    }

    pub fn set_institution_disconnected(
        &self,
        institution_id: &str,
        disconnected: bool,
    ) -> LockerResult<bool> {
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE institutions
                 SET is_disconnected = ?2,
                     session_expired = CASE WHEN ?2 = 0 THEN 0 ELSE session_expired END
                 WHERE id = ?1",
                params![institution_id, i64::from(disconnected)],
            )?;
            Ok(updated > 0)
        })
    }

    pub fn set_institution_session_expired(
        &self,
        institution_id: &str,
        expired: bool,
    ) -> LockerResult<bool> {
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE institutions SET session_expired = ?2 WHERE id = ?1",
                params![institution_id, i64::from(expired)],
            )?;
            Ok(updated > 0)
        })
    }

    /// Removes an account from Locker's account list safely.
    ///
    /// - When `delete_local_courses == false` (default) and the account still owns synced courses,
    ///   soft-hides the account (`is_disconnected = 1, is_hidden = 1`) so foreign keys, offline
    ///   courses, FTS5 search, and `institutionName` badges remain intact. Re-adding the same
    ///   account later seamlessly un-hides and re-links it.
    /// - When `delete_local_courses == true` OR the account has 0 courses, deletes its FTS5 index
    ///   rows, `entity_id_map` reservations, and the `institutions` row (cascading SQLite course
    ///   metadata only; visible vault files on disk are NEVER deleted).
    pub fn remove_institution(
        &self,
        institution_id: &str,
        delete_local_courses: bool,
    ) -> LockerResult<u64> {
        self.with_tx(|tx| {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM institutions WHERE id = ?1)",
                params![institution_id],
                |r| r.get::<_, i64>(0),
            )? != 0;
            if !exists {
                return Err(LockerError::invalid_input(format!(
                    "Canvas account `{institution_id}` not found"
                )));
            }

            let mut stmt = tx.prepare("SELECT id FROM courses WHERE institution_id = ?1")?;
            let course_ids: Vec<i64> = stmt
                .query_map(params![institution_id], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);

            if delete_local_courses || course_ids.is_empty() {
                for &cid in &course_ids {
                    tx.execute(
                        "DELETE FROM search_index WHERE course_id = ?1",
                        params![cid],
                    )?;
                    tx.execute(
                        "DELETE FROM entity_id_map
                         WHERE (entity_kind IN ('module', 'module_item', 'file', 'assignment', 'post') AND scope_id = ?1)
                            OR (entity_kind = 'post_reply' AND scope_id IN (SELECT id FROM posts WHERE course_id = ?1))
                            OR (entity_kind = 'submission' AND scope_id IN (SELECT id FROM assignments WHERE course_id = ?1))
                            OR (entity_kind IN ('submission_attachment', 'submission_comment') AND scope_id IN (SELECT id FROM submissions WHERE course_id = ?1))
                            OR (entity_kind = 'course' AND local_id = ?1)",
                        params![cid],
                    )?;
                }
                let inst_scope = institution_scope_id(institution_id);
                tx.execute(
                    "DELETE FROM entity_id_map WHERE entity_kind = 'course' AND scope_id = ?1",
                    params![inst_scope],
                )?;
                tx.execute(
                    "DELETE FROM institutions WHERE id = ?1",
                    params![institution_id],
                )?;
                Ok(course_ids.len() as u64)
            } else {
                tx.execute(
                    "UPDATE institutions SET is_disconnected = 1, is_hidden = 1 WHERE id = ?1",
                    params![institution_id],
                )?;
                Ok(0)
            }
        })
    }

    pub fn delete_institution(&self, institution_id: &str) -> LockerResult<bool> {
        self.with_conn(|conn| {
            let deleted = conn.execute(
                "DELETE FROM institutions WHERE id = ?1",
                params![institution_id],
            )?;
            Ok(deleted > 0)
        })
    }

    pub fn update_institution_verified(
        &self,
        institution_id: &str,
        verified_at: &str,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE institutions
                 SET last_verified_at = ?2, is_disconnected = 0, session_expired = 0
                 WHERE id = ?1",
                params![institution_id, verified_at],
            )?;
            Ok(())
        })
    }

    // ------------------------------------------------------------------------
    // Collision-Free Multi-Account Local ID Allocation
    // ------------------------------------------------------------------------

    /// Resolves an existing local `courses.id` for `(institution_id, canvas_course_id)`,
    /// or allocates and reserves a collision-free local `i64` (strictly `< 2^52` so JS `number`
    /// stays lossless). Reuses `canvas_course_id` verbatim when unoccupied so single-account,
    /// v1-migrated, and demo vaults preserve raw Canvas IDs.
    pub fn resolve_or_allocate_course_id(
        &self,
        institution_id: &str,
        canvas_course_id: i64,
    ) -> LockerResult<i64> {
        let scope = institution_scope_id(institution_id);
        self.with_tx(|tx| {
            if let Some(existing) = tx
                .query_row(
                    "SELECT id FROM courses WHERE institution_id = ?1 AND canvas_course_id = ?2",
                    params![institution_id, canvas_course_id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                tx.execute(
                    "INSERT OR IGNORE INTO entity_id_map (entity_kind, scope_id, canvas_id, local_id)
                     VALUES ('course', ?1, ?2, ?3)",
                    params![scope, canvas_course_id, existing],
                )?;
                return Ok(existing);
            }

            if let Some(mapped) = tx
                .query_row(
                    "SELECT local_id FROM entity_id_map
                     WHERE entity_kind = 'course' AND scope_id = ?1 AND canvas_id = ?2",
                    params![scope, canvas_course_id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                return Ok(mapped);
            }

            let is_taken = |candidate: i64| -> rusqlite::Result<bool> {
                let in_table: i64 = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM courses WHERE id = ?1)",
                    params![candidate],
                    |r| r.get(0),
                )?;
                if in_table != 0 {
                    return Ok(true);
                }
                let in_map: i64 = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM entity_id_map WHERE entity_kind = 'course' AND local_id = ?1)",
                    params![candidate],
                    |r| r.get(0),
                )?;
                Ok(in_map != 0)
            };

            let chosen = if !is_taken(canvas_course_id)? {
                canvas_course_id
            } else {
                let mut attempt = 0u32;
                loop {
                    let cand = deterministic_scoped_local_id("course", scope, canvas_course_id, attempt);
                    if !is_taken(cand)? {
                        break cand;
                    }
                    attempt = attempt.saturating_add(1);
                }
            };

            tx.execute(
                "INSERT INTO entity_id_map (entity_kind, scope_id, canvas_id, local_id)
                 VALUES ('course', ?1, ?2, ?3)",
                params![scope, canvas_course_id, chosen],
            )?;
            Ok(chosen)
        })
    }

    /// Resolves or allocates a collision-free local `i64` ID for a child entity
    /// (`module`, `module_item`, `file`, `assignment`, `submission`, `submission_attachment`,
    /// `submission_comment`, `post`, `post_reply`) scoped to `scope_id` (parent local ID).
    pub fn resolve_or_allocate_child_id(
        &self,
        entity_kind: &str,
        scope_id: i64,
        canvas_id: i64,
    ) -> LockerResult<i64> {
        let (table, scope_col, canvas_col) = match entity_kind {
            "module" => ("modules", "course_id", "canvas_module_id"),
            "module_item" => ("module_items", "course_id", "canvas_item_id"),
            "file" => ("files", "course_id", "canvas_file_id"),
            "assignment" => ("assignments", "course_id", "canvas_assignment_id"),
            "submission" => ("submissions", "assignment_id", "canvas_submission_id"),
            "submission_attachment" => (
                "submission_attachments",
                "submission_id",
                "canvas_attachment_id",
            ),
            "submission_comment" => ("submission_comments", "submission_id", "canvas_comment_id"),
            "submission_comment_attachment" => (
                "submission_comment_attachments",
                "comment_id",
                "canvas_attachment_id",
            ),
            "post" => ("posts", "course_id", "canvas_post_id"),
            "post_reply" => ("post_replies", "post_id", "canvas_reply_id"),
            other => {
                return Err(LockerError::internal(format!(
                    "Unsupported entity_kind for local ID allocation: `{other}`"
                )));
            }
        };

        self.with_tx(|tx| {
            let existing_sql =
                format!("SELECT id FROM {table} WHERE {scope_col} = ?1 AND {canvas_col} = ?2");
            if let Some(existing) = tx
                .query_row(&existing_sql, params![scope_id, canvas_id], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
            {
                tx.execute(
                    "INSERT OR IGNORE INTO entity_id_map (entity_kind, scope_id, canvas_id, local_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![entity_kind, scope_id, canvas_id, existing],
                )?;
                return Ok(existing);
            }

            if let Some(mapped) = tx
                .query_row(
                    "SELECT local_id FROM entity_id_map
                     WHERE entity_kind = ?1 AND scope_id = ?2 AND canvas_id = ?3",
                    params![entity_kind, scope_id, canvas_id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                return Ok(mapped);
            }

            let exists_table_sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)");
            let is_taken = |candidate: i64| -> rusqlite::Result<bool> {
                let in_table: i64 = tx.query_row(&exists_table_sql, params![candidate], |r| r.get(0))?;
                if in_table != 0 {
                    return Ok(true);
                }
                let in_map: i64 = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM entity_id_map WHERE entity_kind = ?1 AND local_id = ?2)",
                    params![entity_kind, candidate],
                    |r| r.get(0),
                )?;
                Ok(in_map != 0)
            };

            let chosen = if !is_taken(canvas_id)? {
                canvas_id
            } else {
                let mut attempt = 0u32;
                loop {
                    let cand =
                        deterministic_scoped_local_id(entity_kind, scope_id, canvas_id, attempt);
                    if !is_taken(cand)? {
                        break cand;
                    }
                    attempt = attempt.saturating_add(1);
                }
            };

            tx.execute(
                "INSERT INTO entity_id_map (entity_kind, scope_id, canvas_id, local_id)
                 VALUES (?1, ?2, ?3, ?4)",
                params![entity_kind, scope_id, canvas_id, chosen],
            )?;
            Ok(chosen)
        })
    }

    // ------------------------------------------------------------------------
    // Vault Settings
    // ------------------------------------------------------------------------

    pub fn get_vault_settings(&self) -> LockerResult<VaultSettings> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT key, value_json FROM vault_settings")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;

            let mut map = HashMap::new();
            for pair in rows {
                let (k, v) = pair?;
                map.insert(k, v);
            }

            let default_root = self
                .vault_root()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| default_vault_root().to_string_lossy().to_string());

            let vault_root = map
                .get("vault_root")
                .and_then(|v| serde_json::from_str::<String>(v).ok())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(default_root);

            let layout_preset = map
                .get("layout_preset")
                .and_then(|v| serde_json::from_str::<LayoutPreset>(v).ok())
                .unwrap_or(LayoutPreset::TermCourseCategory);

            let layout_template = map
                .get("layout_template")
                .and_then(|v| serde_json::from_str::<String>(v).ok())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| layout_preset.default_template().to_string());

            let save_html_on_disk = map
                .get("save_html_on_disk")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(false);

            let harvest_external_pdfs = map
                .get("harvest_external_pdfs")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(true);

            let harvest_web_articles = map
                .get("harvest_web_articles")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(true);

            let harvest_course_site_pdfs = map
                .get("harvest_course_site_pdfs")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(true);

            let max_external_file_mb = map
                .get("max_external_file_mb")
                .and_then(|v| serde_json::from_str::<u32>(v).ok())
                .unwrap_or(100);

            let theme = map
                .get("theme")
                .and_then(|v| serde_json::from_str::<ThemePreference>(v).ok())
                .unwrap_or(ThemePreference::System);

            let term_display_style = map
                .get("term_display_style")
                .and_then(|v| serde_json::from_str::<TermDisplayStyle>(v).ok())
                .unwrap_or(TermDisplayStyle::SeasonYear);

            let onboarding_completed = map
                .get("onboarding_completed")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(false);

            let auto_sync_enabled = map
                .get("auto_sync_enabled")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(true);

            let auto_sync_cadence = map
                .get("auto_sync_cadence")
                .and_then(|v| serde_json::from_str::<AutoSyncCadence>(v).ok())
                .unwrap_or(AutoSyncCadence::Daily);

            let auto_sync_include_external = map
                .get("auto_sync_include_external")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(true);

            let auto_discover_courses = map
                .get("auto_discover_courses")
                .and_then(|v| serde_json::from_str::<AutoDiscoverMode>(v).ok())
                .unwrap_or(AutoDiscoverMode::Notify);

            let auto_check_updates = map
                .get("auto_check_updates")
                .and_then(|v| serde_json::from_str::<bool>(v).ok())
                .unwrap_or(true);

            let read_optional_string = |key: &str| -> Option<String> {
                map.get(key)
                    .and_then(|v| serde_json::from_str::<Option<String>>(v).ok())
                    .flatten()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };

            let skipped_update_version = read_optional_string("skipped_update_version");
            let update_snoozed_until = read_optional_string("update_snoozed_until");
            let last_update_check_at = read_optional_string("last_update_check_at");
            let last_seen_app_version = read_optional_string("last_seen_app_version");

            Ok(VaultSettings {
                vault_root,
                layout_preset,
                layout_template,
                save_html_on_disk,
                harvest_external_pdfs,
                harvest_web_articles,
                harvest_course_site_pdfs,
                max_external_file_mb,
                theme,
                term_display_style,
                onboarding_completed,
                auto_sync_enabled,
                auto_sync_cadence,
                auto_sync_include_external,
                auto_discover_courses,
                auto_check_updates,
                skipped_update_version,
                update_snoozed_until,
                last_update_check_at,
                last_seen_app_version,
            })
        })
    }

    pub fn update_vault_settings(&self, patch: &VaultSettingsPatch) -> LockerResult<VaultSettings> {
        let now = Utc::now().to_rfc3339();
        self.with_tx(|tx| {
            let put = |key: &str, value_json: String| -> LockerResult<()> {
                tx.execute(
                    "INSERT INTO vault_settings (key, value_json, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET
                         value_json = excluded.value_json,
                         updated_at = excluded.updated_at",
                    params![key, value_json, now],
                )?;
                Ok(())
            };

            let put_opt_string = |key: &str, value: &Option<Option<String>>| -> LockerResult<()> {
                if let Some(inner) = value {
                    match inner.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        Some(trimmed) => put(key, serde_json::to_string(trimmed)?)?,
                        None => {
                            tx.execute("DELETE FROM vault_settings WHERE key = ?1", params![key])?;
                        }
                    }
                }
                Ok(())
            };

            if let Some(ref root) = patch.vault_root {
                put("vault_root", serde_json::to_string(root)?)?;
            }
            if let Some(preset) = patch.layout_preset {
                put("layout_preset", serde_json::to_string(&preset)?)?;
                if patch.layout_template.is_none() && preset != LayoutPreset::Custom {
                    put(
                        "layout_template",
                        serde_json::to_string(preset.default_template())?,
                    )?;
                }
            }
            if let Some(ref template) = patch.layout_template {
                put("layout_template", serde_json::to_string(template)?)?;
            }
            if let Some(v) = patch.save_html_on_disk {
                put("save_html_on_disk", serde_json::to_string(&v)?)?;
            }
            if let Some(v) = patch.harvest_external_pdfs {
                put("harvest_external_pdfs", serde_json::to_string(&v)?)?;
            }
            if let Some(v) = patch.harvest_web_articles {
                put("harvest_web_articles", serde_json::to_string(&v)?)?;
            }
            if let Some(v) = patch.harvest_course_site_pdfs {
                put("harvest_course_site_pdfs", serde_json::to_string(&v)?)?;
            }
            if let Some(v) = patch.max_external_file_mb {
                put("max_external_file_mb", serde_json::to_string(&v)?)?;
            }
            if let Some(theme) = patch.theme {
                put("theme", serde_json::to_string(&theme)?)?;
            }
            if let Some(style) = patch.term_display_style {
                put("term_display_style", serde_json::to_string(&style)?)?;
            }
            if let Some(v) = patch.onboarding_completed {
                put("onboarding_completed", serde_json::to_string(&v)?)?;
            }
            if let Some(v) = patch.auto_sync_enabled {
                put("auto_sync_enabled", serde_json::to_string(&v)?)?;
            }
            if let Some(cadence) = patch.auto_sync_cadence {
                put("auto_sync_cadence", serde_json::to_string(&cadence)?)?;
            }
            if let Some(v) = patch.auto_sync_include_external {
                put("auto_sync_include_external", serde_json::to_string(&v)?)?;
            }
            if let Some(mode) = patch.auto_discover_courses {
                put("auto_discover_courses", serde_json::to_string(&mode)?)?;
            }
            if let Some(v) = patch.auto_check_updates {
                put("auto_check_updates", serde_json::to_string(&v)?)?;
            }
            put_opt_string("skipped_update_version", &patch.skipped_update_version)?;
            put_opt_string("update_snoozed_until", &patch.update_snoozed_until)?;
            put_opt_string("last_update_check_at", &patch.last_update_check_at)?;
            put_opt_string("last_seen_app_version", &patch.last_seen_app_version)?;
            Ok(())
        })?;

        self.get_vault_settings()
    }

    pub fn get_vault_kv_string(&self, key: &str) -> LockerResult<Option<String>> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value_json FROM vault_settings WHERE key = ?1",
                    params![key],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw.and_then(|s| serde_json::from_str::<String>(&s).ok()))
        })
    }

    pub fn set_vault_kv_string(&self, key: &str, value: Option<&str>) -> LockerResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            match value {
                Some(v) => {
                    let encoded = serde_json::to_string(v)?;
                    conn.execute(
                        "INSERT INTO vault_settings (key, value_json, updated_at)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(key) DO UPDATE SET
                             value_json = excluded.value_json,
                             updated_at = excluded.updated_at",
                        params![key, encoded, now],
                    )?;
                }
                None => {
                    conn.execute("DELETE FROM vault_settings WHERE key = ?1", params![key])?;
                }
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------------------
    // Courses
    // ------------------------------------------------------------------------

    pub fn upsert_course(&self, course: &UpsertCourse) -> LockerResult<()> {
        self.upsert_course_with_canvas_id(course, course.id)
    }

    pub fn upsert_course_with_canvas_id(
        &self,
        course: &UpsertCourse,
        canvas_course_id: i64,
    ) -> LockerResult<()> {
        let instructors_json = serde_json::to_string(&course.instructor_names)?;
        let term_name = if course.term_name.trim().is_empty() {
            "Undated"
        } else {
            course.term_name.as_str()
        };
        let accent_hue = course
            .accent_hue
            .unwrap_or_else(|| compute_accent_hue(course.id, &course.course_code));

        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO courses (
                    id, canvas_course_id, institution_id, course_code, name, term_id, term_name,
                    enrollment_state, workflow_state, start_at, end_at,
                    instructor_names, syllabus_html, syllabus_md_path,
                    accent_hue, selected_for_sync, sync_status, last_synced_at, raw_json
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19
                )
                ON CONFLICT(id) DO UPDATE SET
                    canvas_course_id = COALESCE(excluded.canvas_course_id, courses.canvas_course_id),
                    institution_id = excluded.institution_id,
                    course_code = excluded.course_code,
                    name = excluded.name,
                    term_id = excluded.term_id,
                    term_name = excluded.term_name,
                    enrollment_state = excluded.enrollment_state,
                    workflow_state = excluded.workflow_state,
                    start_at = excluded.start_at,
                    end_at = excluded.end_at,
                    instructor_names = excluded.instructor_names,
                    syllabus_html = COALESCE(excluded.syllabus_html, courses.syllabus_html),
                    syllabus_md_path = COALESCE(excluded.syllabus_md_path, courses.syllabus_md_path),
                    accent_hue = excluded.accent_hue,
                    selected_for_sync = excluded.selected_for_sync,
                    sync_status = excluded.sync_status,
                    last_synced_at = COALESCE(excluded.last_synced_at, courses.last_synced_at),
                    raw_json = COALESCE(excluded.raw_json, courses.raw_json)",
                params![
                    course.id,
                    canvas_course_id,
                    course.institution_id,
                    course.course_code,
                    course.name,
                    course.term_id,
                    term_name,
                    enrollment_state_to_str(course.enrollment_state),
                    course.workflow_state,
                    course.start_at,
                    course.end_at,
                    instructors_json,
                    course.syllabus_html,
                    course.syllabus_md_path,
                    accent_hue,
                    i64::from(course.selected_for_sync),
                    course_sync_status_to_str(course.sync_status),
                    course.last_synced_at,
                    course.raw_json,
                ],
            )?;
            Ok(())
        })
    }

    pub fn update_course_syllabus(
        &self,
        course_id: i64,
        syllabus_html: Option<&str>,
        syllabus_md_path: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE courses
                 SET syllabus_html = COALESCE(?2, syllabus_html),
                     syllabus_md_path = COALESCE(?3, syllabus_md_path)
                 WHERE id = ?1",
                params![course_id, syllabus_html, syllabus_md_path],
            )?;
            Ok(())
        })
    }

    pub fn get_course_record(&self, course_id: i64) -> LockerResult<Option<CourseRecord>> {
        self.with_conn(|conn| {
            let rec = conn
                .query_row(
                    "SELECT c.id, COALESCE(c.canvas_course_id, c.id), c.institution_id,
                            COALESCE(i.display_name, ''), COALESCE(i.base_url, ''),
                            c.course_code, c.name, c.term_id, c.term_name,
                            c.enrollment_state, c.workflow_state, c.start_at, c.end_at,
                            c.instructor_names, c.syllabus_html, c.syllabus_md_path,
                            c.accent_hue, c.selected_for_sync, c.sync_status, c.last_synced_at
                     FROM courses c
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE c.id = ?1",
                    params![course_id],
                    row_to_course_record,
                )
                .optional()?;
            Ok(rec)
        })
    }

    pub fn get_course_by_institution_and_canvas_id(
        &self,
        institution_id: &str,
        canvas_course_id: i64,
    ) -> LockerResult<Option<CourseRecord>> {
        self.with_conn(|conn| {
            let rec = conn
                .query_row(
                    "SELECT c.id, COALESCE(c.canvas_course_id, c.id), c.institution_id,
                            COALESCE(i.display_name, ''), COALESCE(i.base_url, ''),
                            c.course_code, c.name, c.term_id, c.term_name,
                            c.enrollment_state, c.workflow_state, c.start_at, c.end_at,
                            c.instructor_names, c.syllabus_html, c.syllabus_md_path,
                            c.accent_hue, c.selected_for_sync, c.sync_status, c.last_synced_at
                     FROM courses c
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE c.institution_id = ?1 AND COALESCE(c.canvas_course_id, c.id) = ?2",
                    params![institution_id, canvas_course_id],
                    row_to_course_record,
                )
                .optional()?;
            Ok(rec)
        })
    }

    pub fn list_courses(&self) -> LockerResult<Vec<CourseSummary>> {
        let rows = self.with_conn(|conn| {
            let sql = format!(
                "{COURSE_SUMMARY_SELECT} ORDER BY c.term_name DESC, c.course_code ASC, c.name ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map([], row_to_course_summary_raw)?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            Ok(out)
        })?;
        Ok(finalize_course_summaries(rows))
    }

    pub fn list_courses_for_institution(
        &self,
        institution_id: &str,
    ) -> LockerResult<Vec<CourseSummary>> {
        let rows = self.with_conn(|conn| {
            let sql = format!(
                "{COURSE_SUMMARY_SELECT} WHERE c.institution_id = ?1 ORDER BY c.term_name DESC, c.course_code ASC, c.name ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map(params![institution_id], row_to_course_summary_raw)?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            Ok(out)
        })?;
        Ok(finalize_course_summaries(rows))
    }

    pub fn set_course_sync_policy(
        &self,
        course_id: i64,
        policy: CourseSyncPolicy,
    ) -> LockerResult<Option<CourseSummary>> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE courses SET auto_sync_policy = ?2 WHERE id = ?1",
                params![course_id, policy.as_str()],
            )?;
            Ok(())
        })?;
        self.get_course_summary(course_id)
    }

    /// Lightweight metadata refresh when a discovery scan pulls fresh course metadata from Canvas
    /// (updates enrollment/workflow state, dates, and raw term JSON so newly concluded courses
    /// automatically graduate out of the active-today auto-sync pool).
    #[allow(clippy::too_many_arguments)]
    pub fn refresh_course_remote_metadata(
        &self,
        course_id: i64,
        enrollment_state: EnrollmentState,
        workflow_state: &str,
        term_id: Option<i64>,
        term_name: &str,
        start_at: Option<&str>,
        end_at: Option<&str>,
        raw_json: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE courses
                 SET enrollment_state = ?2,
                     workflow_state = ?3,
                     term_id = COALESCE(?4, term_id),
                     term_name = CASE WHEN TRIM(?5) != '' THEN ?5 ELSE term_name END,
                     start_at = COALESCE(?6, start_at),
                     end_at = COALESCE(?7, end_at),
                     raw_json = COALESCE(?8, raw_json)
                 WHERE id = ?1",
                params![
                    course_id,
                    enrollment_state_to_str(enrollment_state),
                    workflow_state,
                    term_id,
                    term_name,
                    start_at,
                    end_at,
                    raw_json,
                ],
            )?;
            Ok(())
        })
    }

    /// Returns lightweight course-root ownership metadata across all courses for cross-account
    /// vault folder collision detection.
    pub fn list_course_root_owners(&self) -> LockerResult<Vec<CourseRootOwner>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.id, c.institution_id, COALESCE(i.display_name, ''),
                        c.term_name, c.course_code, c.name, c.syllabus_md_path
                 FROM courses c
                 LEFT JOIN institutions i ON i.id = c.institution_id
                 ORDER BY c.id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                let syl: Option<String> = r.get(6)?;
                let existing_root_hint = syl
                    .as_deref()
                    .and_then(|p| Path::new(p).parent())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .filter(|s| !s.is_empty());
                Ok(CourseRootOwner {
                    course_id: r.get(0)?,
                    institution_id: r.get(1)?,
                    institution_name: r.get(2)?,
                    term_name: r.get(3)?,
                    course_code: r.get(4)?,
                    course_name: r.get(5)?,
                    existing_root_hint,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    /// Lists all existing `(entity_key, relative_path)` pairs persisted across SQLite tables so
    /// `VaultLayoutSink` can hydrate its collision registry across app restarts and multi-account runs.
    pub fn list_all_existing_vault_paths(&self) -> LockerResult<Vec<(String, String)>> {
        let tracked = self.list_all_tracked_vault_files()?;
        let mut out: Vec<(String, String)> = tracked
            .into_iter()
            .map(|t| {
                let key = match t.entity_kind.as_str() {
                    "syllabus" => format!("syllabus:{}", t.course_id),
                    "page" => format!("page:{}", t.entity_id),
                    "file" => format!("file:{}", t.entity_id),
                    "assignment" => format!("assignment:{}", t.entity_id),
                    "submission_feedback" => format!("sub_fb:{}", t.entity_id),
                    "submission_attachment" => format!("sub_att:{}", t.entity_id),
                    "post" => format!("post:{}", t.entity_id),
                    "linked_resource" => format!("linked:{}", t.entity_id),
                    other => format!("{other}:{}", t.entity_id),
                };
                (key, t.current_path)
            })
            .collect();

        // Also hydrate paths from v3 tables (comment attachments & external submission files)
        self.with_conn(|conn| {
            let mut stmt1 = conn.prepare(
                "SELECT id, local_path FROM submission_comment_attachments WHERE local_path IS NOT NULL",
            )?;
            let rows1 = stmt1.query_map([], |r| {
                Ok((format!("sub_comment_att:{}", r.get::<_, i64>(0)?), r.get::<_, String>(1)?))
            })?;
            for row in rows1 {
                out.push(row?);
            }

            let mut stmt2 = conn.prepare(
                "SELECT id, local_path FROM external_submission_files WHERE local_path IS NOT NULL",
            )?;
            let rows2 = stmt2.query_map([], |r| {
                Ok((format!("ext_sub_file:{}", r.get::<_, String>(0)?), r.get::<_, String>(1)?))
            })?;
            for row in rows2 {
                out.push(row?);
            }
            Ok(())
        })?;

        Ok(out)
    }

    pub fn get_course_summary(&self, course_id: i64) -> LockerResult<Option<CourseSummary>> {
        let all = self.list_courses()?;
        Ok(all.into_iter().find(|c| c.id == course_id))
    }

    pub fn get_course_overview(&self, course_id: i64) -> LockerResult<Option<CourseOverview>> {
        self.get_course_overview_with_vault(course_id, self.vault_root())
    }

    pub fn get_course_overview_with_vault(
        &self,
        course_id: i64,
        vault_root: Option<&Path>,
    ) -> LockerResult<Option<CourseOverview>> {
        let Some(course) = self.get_course_summary(course_id)? else {
            return Ok(None);
        };

        let (syllabus_html, syllabus_md_path): (Option<String>, Option<String>) =
            self.with_conn(|conn| {
                let row = conn.query_row(
                    "SELECT syllabus_html, syllabus_md_path FROM courses WHERE id = ?1",
                    params![course_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                Ok(row)
            })?;

        let syllabus_markdown = syllabus_md_path
            .as_deref()
            .and_then(|rel| {
                vault_root.and_then(|root| {
                    let abs = root.join(rel);
                    fs::read_to_string(abs)
                        .ok()
                        .map(|raw| strip_yaml_frontmatter(&raw).to_string())
                })
            })
            .or_else(|| {
                syllabus_html
                    .as_deref()
                    .filter(|h| !h.trim().is_empty())
                    .map(|h| h.to_string())
            });

        let snapshot_rel = crate::vault::layout::syllabus_snapshot_path(course_id);
        let syllabus_snapshot_asset_url = if vault_root
            .map(|r| r.join(&snapshot_rel).is_file())
            .unwrap_or(false)
        {
            Some(asset_url_for_relative_path(&snapshot_rel))
        } else {
            None
        };

        let syllabus_referenced_resources =
            self.list_referenced_resources_for_source("syllabus", &course_id.to_string())?;

        let mut latest_announcements =
            self.list_course_posts(course_id, Some(PostType::Announcement))?;
        latest_announcements.truncate(5);

        let mut recent_files = self.list_course_library(
            course_id,
            Some(&LibraryFilter {
                category: None,
                query: None,
                sort_by: Some(LibrarySortBy::Date),
                sort_desc: Some(true),
            }),
        )?;
        recent_files.truncate(8);

        let settings = self.get_vault_settings()?;
        let vault_course_relative_path = syllabus_md_path
            .as_deref()
            .and_then(|p| Path::new(p).parent())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let owners = self.list_course_root_owners().ok().unwrap_or_default();
                let disambiguators = crate::vault::layout::compute_course_disambiguators(
                    &owners,
                    settings.layout_preset,
                    Some(&settings.layout_template),
                    true,
                );
                Some(crate::vault::layout::course_root_path_for_info(
                    settings.layout_preset,
                    Some(&settings.layout_template),
                    crate::vault::layout::CoursePathInfo {
                        term_name: &course.term_name,
                        course_code: &course.course_code,
                        course_name: &course.name,
                        institution_name: Some(&course.institution_name),
                        disambiguator: disambiguators.get(&course.id).map(String::as_str),
                    },
                ))
            });

        let external_tools = self.list_course_external_tools(course_id)?;

        Ok(Some(CourseOverview {
            course,
            syllabus_markdown,
            syllabus_md_path,
            syllabus_snapshot_asset_url,
            syllabus_referenced_resources,
            latest_announcements,
            recent_files,
            vault_course_relative_path,
            external_tools,
        }))
    }

    pub fn update_course_sync_status(
        &self,
        course_id: i64,
        status: CourseSyncStatus,
        last_synced_at: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE courses
                 SET sync_status = ?2,
                     last_synced_at = COALESCE(?3, last_synced_at)
                 WHERE id = ?1",
                params![course_id, course_sync_status_to_str(status), last_synced_at],
            )?;
            Ok(())
        })
    }

    // ------------------------------------------------------------------------
    // Modules & Module Items
    // ------------------------------------------------------------------------

    pub fn replace_course_modules(
        &self,
        course_id: i64,
        modules: &[UpsertModule],
        items: &[UpsertModuleItem],
    ) -> LockerResult<()> {
        self.with_tx(|tx| {
            tx.execute(
                "DELETE FROM modules WHERE course_id = ?1",
                params![course_id],
            )?;

            for m in modules {
                tx.execute(
                    "INSERT INTO modules (id, course_id, name, position, published, canvas_module_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?1)",
                    params![
                        m.id,
                        m.course_id,
                        m.name,
                        m.position,
                        i64::from(m.published)
                    ],
                )?;
            }

            for item in items {
                tx.execute(
                    "INSERT INTO module_items (
                        id, module_id, course_id, title, item_type, position, indent,
                        content_id, page_url, external_url, linked_resource_id, canvas_item_id
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?1)",
                    params![
                        item.id,
                        item.module_id,
                        item.course_id,
                        item.title,
                        item.item_type,
                        item.position,
                        item.indent,
                        item.content_id,
                        item.page_url,
                        item.external_url,
                        item.linked_resource_id,
                    ],
                )?;
            }
            Ok(())
        })
    }

    pub fn set_module_item_linked_resource(
        &self,
        module_item_id: i64,
        linked_resource_id: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE module_items SET linked_resource_id = ?2 WHERE id = ?1",
                params![module_item_id, linked_resource_id],
            )?;
            Ok(())
        })
    }

    pub fn get_course_modules(&self, course_id: i64) -> LockerResult<Vec<ModuleWithItems>> {
        self.with_conn(|conn| {
            let mut mod_stmt = conn.prepare(
                "SELECT id, course_id, name, position, published
                 FROM modules
                 WHERE course_id = ?1
                 ORDER BY position ASC, id ASC",
            )?;
            let mod_rows = mod_stmt.query_map(params![course_id], |row| {
                Ok(ModuleWithItems {
                    id: row.get(0)?,
                    course_id: row.get(1)?,
                    name: row.get(2)?,
                    position: row.get(3)?,
                    published: row.get::<_, i64>(4)? != 0,
                    items: Vec::new(),
                })
            })?;

            let mut modules = Vec::new();
            let mut mod_idx = HashMap::new();
            for m in mod_rows {
                let module = m?;
                mod_idx.insert(module.id, modules.len());
                modules.push(module);
            }

            if modules.is_empty() {
                return Ok(modules);
            }

            let mut item_stmt = conn.prepare(
                "SELECT
                    mi.id,
                    mi.module_id,
                    mi.course_id,
                    mi.title,
                    mi.item_type,
                    mi.position,
                    mi.indent,
                    mi.content_id,
                    mi.page_url,
                    mi.external_url,
                    mi.linked_resource_id,
                    f.download_status,
                    f.content_type,
                    f.local_path,
                    p.id,
                    p.local_md_path,
                    a.local_md_path,
                    po.local_md_path,
                    lr.status,
                    lr.content_type,
                    lr.local_path,
                    mi.html_url,
                    mi.sessionless_launch_url
                 FROM module_items mi
                 LEFT JOIN files f
                     ON mi.item_type = 'File' AND mi.content_id = f.id
                 LEFT JOIN pages p
                     ON mi.item_type = 'Page'
                    AND p.course_id = mi.course_id
                    AND p.slug = mi.page_url
                 LEFT JOIN assignments a
                     ON mi.item_type = 'Assignment' AND mi.content_id = a.id
                 LEFT JOIN posts po
                     ON mi.item_type = 'Discussion' AND mi.content_id = po.id
                 LEFT JOIN linked_resources lr
                     ON mi.linked_resource_id = lr.id
                 WHERE mi.course_id = ?1
                 ORDER BY mi.position ASC, mi.id ASC",
            )?;

            let item_rows = item_stmt.query_map(params![course_id], |row| {
                let item_type: String = row.get(4)?;
                let page_url: Option<String> = row.get(8)?;
                let file_status: Option<String> = row.get(11)?;
                let file_ct: Option<String> = row.get(12)?;
                let file_path: Option<String> = row.get(13)?;
                let page_id_joined: Option<String> = row.get(14)?;
                let page_path: Option<String> = row.get(15)?;
                let assign_path: Option<String> = row.get(16)?;
                let post_path: Option<String> = row.get(17)?;
                let lr_status: Option<String> = row.get(18)?;
                let lr_ct: Option<String> = row.get(19)?;
                let lr_path: Option<String> = row.get(20)?;
                let html_url: Option<String> = row.get(21)?;
                let sessionless_launch_url: Option<String> = row.get(22)?;

                let page_id = page_id_joined.or_else(|| {
                    if item_type == "Page" {
                        page_url.as_ref().map(|slug| format!("{course_id}:{slug}"))
                    } else {
                        None
                    }
                });

                let (local_status, content_type, local_path) = match item_type.as_str() {
                    "File" => (file_status, file_ct, file_path),
                    "Page" => (
                        page_path.as_ref().map(|_| "saved".to_string()),
                        Some("text/markdown".to_string()),
                        page_path,
                    ),
                    "Assignment" => (
                        assign_path.as_ref().map(|_| "saved".to_string()),
                        Some("text/markdown".to_string()),
                        assign_path,
                    ),
                    "Discussion" => (
                        post_path.as_ref().map(|_| "saved".to_string()),
                        Some("text/markdown".to_string()),
                        post_path,
                    ),
                    "ExternalUrl" | "ExternalTool" => (lr_status, lr_ct, lr_path),
                    _ => (None, None, None),
                };

                let asset_url = local_path.as_deref().map(asset_url_for_relative_path);

                Ok(ModuleItemDto {
                    id: row.get(0)?,
                    module_id: row.get(1)?,
                    course_id: row.get(2)?,
                    title: row.get(3)?,
                    item_type,
                    position: row.get(5)?,
                    indent: row.get(6)?,
                    content_id: row.get(7)?,
                    page_url,
                    page_id,
                    external_url: row.get(9)?,
                    html_url,
                    sessionless_launch_url,
                    linked_resource_id: row.get(10)?,
                    local_status,
                    content_type,
                    local_path,
                    asset_url,
                })
            })?;

            for item_res in item_rows {
                let item = item_res?;
                if let Some(&idx) = mod_idx.get(&item.module_id) {
                    modules[idx].items.push(item);
                }
            }

            Ok(modules)
        })
    }

    // ------------------------------------------------------------------------
    // Pages
    // ------------------------------------------------------------------------

    pub fn upsert_page(&self, page: &UpsertPage) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pages (
                    id, course_id, canvas_page_id, slug, title, html_url, updated_at,
                    local_md_path, snapshot_path, body_markdown, is_front_page
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                ON CONFLICT(id) DO UPDATE SET
                    canvas_page_id = COALESCE(excluded.canvas_page_id, pages.canvas_page_id),
                    slug = excluded.slug,
                    title = excluded.title,
                    html_url = COALESCE(excluded.html_url, pages.html_url),
                    updated_at = COALESCE(excluded.updated_at, pages.updated_at),
                    local_md_path = COALESCE(excluded.local_md_path, pages.local_md_path),
                    snapshot_path = COALESCE(excluded.snapshot_path, pages.snapshot_path),
                    body_markdown = COALESCE(excluded.body_markdown, pages.body_markdown),
                    is_front_page = excluded.is_front_page",
                params![
                    page.id,
                    page.course_id,
                    page.canvas_page_id,
                    page.slug,
                    page.title,
                    page.html_url,
                    page.updated_at,
                    page.local_md_path,
                    page.snapshot_path,
                    page.body_markdown,
                    i64::from(page.is_front_page),
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_page_by_id(&self, page_id: &str) -> LockerResult<Option<PageRecord>> {
        self.with_conn(|conn| {
            let page = conn
                .query_row(
                    "SELECT id, course_id, canvas_page_id, slug, title, html_url, updated_at,
                            local_md_path, snapshot_path, body_markdown, is_front_page
                     FROM pages WHERE id = ?1",
                    params![page_id],
                    row_to_page_record,
                )
                .optional()?;
            Ok(page)
        })
    }

    pub fn get_page_detail(&self, page_id: &str) -> LockerResult<Option<PageDetail>> {
        let Some(page) = self.get_page_by_id(page_id)? else {
            return Ok(None);
        };
        let referenced_resources = self.list_referenced_resources_for_source("page", page_id)?;
        let referenced_files = self.list_referenced_files_for_source("page", page_id)?;
        let snapshot_asset_url = page
            .snapshot_path
            .as_deref()
            .map(asset_url_for_relative_path);

        Ok(Some(PageDetail {
            id: page.id,
            course_id: page.course_id,
            canvas_page_id: page.canvas_page_id,
            slug: page.slug,
            title: page.title,
            html_url: page.html_url,
            updated_at: page.updated_at,
            local_md_path: page.local_md_path,
            snapshot_path: page.snapshot_path,
            snapshot_asset_url,
            body_markdown: page.body_markdown.unwrap_or_default(),
            is_front_page: page.is_front_page,
            referenced_resources,
            referenced_files,
        }))
    }

    pub fn list_course_pages(&self, course_id: i64) -> LockerResult<Vec<PageRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, canvas_page_id, slug, title, html_url, updated_at,
                        local_md_path, snapshot_path, body_markdown, is_front_page
                 FROM pages
                 WHERE course_id = ?1
                 ORDER BY is_front_page DESC, title ASC",
            )?;
            let rows = stmt.query_map(params![course_id], row_to_page_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    // ------------------------------------------------------------------------
    // Files & Unified Course Library
    // ------------------------------------------------------------------------

    pub fn upsert_file(&self, file: &UpsertFile) -> LockerResult<()> {
        self.upsert_file_with_canvas_id(file, file.id)
    }

    pub fn upsert_file_with_canvas_id(
        &self,
        file: &UpsertFile,
        canvas_file_id: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO files (
                    id, canvas_file_id, course_id, folder_path, display_name, filename, content_type,
                    size_bytes, source_url, canvas_updated_at, discovered_via,
                    local_path, sha256, download_status, error_message
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                ON CONFLICT(id) DO UPDATE SET
                    canvas_file_id = COALESCE(excluded.canvas_file_id, files.canvas_file_id),
                    folder_path = COALESCE(excluded.folder_path, files.folder_path),
                    display_name = excluded.display_name,
                    filename = excluded.filename,
                    content_type = excluded.content_type,
                    size_bytes = excluded.size_bytes,
                    source_url = COALESCE(excluded.source_url, files.source_url),
                    canvas_updated_at = COALESCE(excluded.canvas_updated_at, files.canvas_updated_at),
                    discovered_via = excluded.discovered_via,
                    local_path = COALESCE(excluded.local_path, files.local_path),
                    sha256 = COALESCE(excluded.sha256, files.sha256),
                    download_status = CASE
                        WHEN excluded.local_path IS NOT NULL OR excluded.download_status != 'pending'
                        THEN excluded.download_status
                        ELSE files.download_status
                    END,
                    error_message = excluded.error_message",
                params![
                    file.id,
                    canvas_file_id,
                    file.course_id,
                    file.folder_path,
                    file.display_name,
                    file.filename,
                    file.content_type,
                    file.size_bytes,
                    file.source_url,
                    file.canvas_updated_at,
                    file.discovered_via,
                    file.local_path,
                    file.sha256,
                    file.download_status,
                    file.error_message,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_file(&self, file_id: i64) -> LockerResult<Option<FileRecord>> {
        self.with_conn(|conn| {
            let sql = format!("{FILE_SELECT} WHERE id = ?1");
            let file = conn
                .query_row(&sql, params![file_id], row_to_file_record)
                .optional()?;
            Ok(file)
        })
    }

    pub fn list_course_files(&self, course_id: i64) -> LockerResult<Vec<FileRecord>> {
        self.with_conn(|conn| {
            let sql =
                format!("{FILE_SELECT} WHERE course_id = ?1 ORDER BY display_name ASC, id ASC");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![course_id], row_to_file_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_pending_files(&self, course_id: i64) -> LockerResult<Vec<FileRecord>> {
        self.with_conn(|conn| {
            let sql = format!(
                "{FILE_SELECT}
                 WHERE course_id = ?1 AND download_status IN ('pending', 'failed')
                 ORDER BY id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![course_id], row_to_file_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn update_file_download(
        &self,
        file_id: i64,
        local_path: Option<&str>,
        sha256: Option<&str>,
        status: &str,
        error_message: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE files
                 SET local_path = COALESCE(?2, local_path),
                     sha256 = COALESCE(?3, sha256),
                     download_status = ?4,
                     error_message = ?5
                 WHERE id = ?1",
                params![file_id, local_path, sha256, status, error_message],
            )?;
            Ok(())
        })
    }

    pub fn mark_file_indexed(&self, file_id: i64, indexed: bool) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE files SET extracted_text_indexed = ?2 WHERE id = ?1",
                params![file_id, i64::from(indexed)],
            )?;
            Ok(())
        })
    }

    pub fn list_course_library(
        &self,
        course_id: i64,
        filter: Option<&LibraryFilter>,
    ) -> LockerResult<Vec<LibraryItem>> {
        let files = self.list_course_files(course_id)?;
        let linked = self.list_course_linked_resources(course_id)?;
        let mut items: Vec<LibraryItem> = Vec::with_capacity(files.len() + linked.len());

        for f in &files {
            items.push(file_record_to_library_item(f));
        }
        for lr in &linked {
            if lr.tier == LinkedResourceTier::CanvasInternal {
                continue;
            }
            items.push(linked_resource_to_library_item(lr));
        }

        apply_library_filter_and_sort(&mut items, filter);
        Ok(items)
    }

    // ------------------------------------------------------------------------
    // Assignments, Submissions, Attachments & Comments
    // ------------------------------------------------------------------------

    pub fn upsert_assignment(&self, assignment: &UpsertAssignment) -> LockerResult<()> {
        self.upsert_assignment_with_canvas_id(assignment, assignment.id)
    }

    pub fn upsert_assignment_with_canvas_id(
        &self,
        assignment: &UpsertAssignment,
        canvas_assignment_id: i64,
    ) -> LockerResult<()> {
        let sub_types_json = serde_json::to_string(&assignment.submission_types)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO assignments (
                    id, canvas_assignment_id, course_id, name, html_url, due_at, points_possible,
                    submission_types, rubric_json, updated_at,
                    local_md_path, snapshot_path, description_md
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                ON CONFLICT(id) DO UPDATE SET
                    canvas_assignment_id = COALESCE(excluded.canvas_assignment_id, assignments.canvas_assignment_id),
                    name = excluded.name,
                    html_url = COALESCE(excluded.html_url, assignments.html_url),
                    due_at = excluded.due_at,
                    points_possible = excluded.points_possible,
                    submission_types = excluded.submission_types,
                    rubric_json = COALESCE(excluded.rubric_json, assignments.rubric_json),
                    updated_at = COALESCE(excluded.updated_at, assignments.updated_at),
                    local_md_path = COALESCE(excluded.local_md_path, assignments.local_md_path),
                    snapshot_path = COALESCE(excluded.snapshot_path, assignments.snapshot_path),
                    description_md = COALESCE(excluded.description_md, assignments.description_md)",
                params![
                    assignment.id,
                    canvas_assignment_id,
                    assignment.course_id,
                    assignment.name,
                    assignment.html_url,
                    assignment.due_at,
                    assignment.points_possible,
                    sub_types_json,
                    assignment.rubric_json,
                    assignment.updated_at,
                    assignment.local_md_path,
                    assignment.snapshot_path,
                    assignment.description_md,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_course_assignment_records(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<AssignmentRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, name, html_url, due_at, points_possible,
                        submission_types, rubric_json, updated_at,
                        local_md_path, snapshot_path, description_md
                 FROM assignments
                 WHERE course_id = ?1
                 ORDER BY COALESCE(due_at, '9999-12-31') ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |row| {
                let st_json: Option<String> = row.get(6)?;
                Ok(AssignmentRecord {
                    id: row.get(0)?,
                    course_id: row.get(1)?,
                    name: row.get(2)?,
                    html_url: row.get(3)?,
                    due_at: row.get(4)?,
                    points_possible: row.get(5)?,
                    submission_types: parse_string_vec_json(st_json),
                    rubric_json: row.get(7)?,
                    updated_at: row.get(8)?,
                    local_md_path: row.get(9)?,
                    snapshot_path: row.get(10)?,
                    description_md: row.get(11)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn upsert_submission(&self, submission: &UpsertSubmission) -> LockerResult<()> {
        self.upsert_submission_with_canvas_id(submission, submission.id)
    }

    pub fn upsert_submission_with_canvas_id(
        &self,
        submission: &UpsertSubmission,
        canvas_submission_id: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO submissions (
                    id, canvas_submission_id, assignment_id, course_id, attempt, workflow_state, submission_type,
                    submitted_at, graded_at, score, grade, late, missing,
                    body_html, body_md, submitted_url, rubric_assessment_json, feedback_md_path
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                ON CONFLICT(id) DO UPDATE SET
                    canvas_submission_id = COALESCE(excluded.canvas_submission_id, submissions.canvas_submission_id),
                    attempt = excluded.attempt,
                    workflow_state = excluded.workflow_state,
                    submission_type = excluded.submission_type,
                    submitted_at = excluded.submitted_at,
                    graded_at = excluded.graded_at,
                    score = excluded.score,
                    grade = excluded.grade,
                    late = excluded.late,
                    missing = excluded.missing,
                    body_html = COALESCE(excluded.body_html, submissions.body_html),
                    body_md = COALESCE(excluded.body_md, submissions.body_md),
                    submitted_url = COALESCE(excluded.submitted_url, submissions.submitted_url),
                    rubric_assessment_json = COALESCE(excluded.rubric_assessment_json, submissions.rubric_assessment_json),
                    feedback_md_path = COALESCE(excluded.feedback_md_path, submissions.feedback_md_path)",
                params![
                    submission.id,
                    canvas_submission_id,
                    submission.assignment_id,
                    submission.course_id,
                    submission.attempt,
                    submission.workflow_state,
                    submission.submission_type,
                    submission.submitted_at,
                    submission.graded_at,
                    submission.score,
                    submission.grade,
                    i64::from(submission.late),
                    i64::from(submission.missing),
                    submission.body_html,
                    submission.body_md,
                    submission.submitted_url,
                    submission.rubric_assessment_json,
                    submission.feedback_md_path,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_course_submission_records(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, assignment_id, course_id, attempt, workflow_state, submission_type,
                        submitted_at, graded_at, score, grade, late, missing,
                        body_html, body_md, submitted_url, rubric_assessment_json, feedback_md_path
                 FROM submissions
                 WHERE course_id = ?1
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |row| {
                Ok(SubmissionRecord {
                    id: row.get(0)?,
                    assignment_id: row.get(1)?,
                    course_id: row.get(2)?,
                    attempt: row.get(3)?,
                    workflow_state: row.get(4)?,
                    submission_type: row.get(5)?,
                    submitted_at: row.get(6)?,
                    graded_at: row.get(7)?,
                    score: row.get(8)?,
                    grade: row.get(9)?,
                    late: row.get::<_, i64>(10)? != 0,
                    missing: row.get::<_, i64>(11)? != 0,
                    body_html: row.get(12)?,
                    body_md: row.get(13)?,
                    submitted_url: row.get(14)?,
                    rubric_assessment_json: row.get(15)?,
                    feedback_md_path: row.get(16)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn upsert_submission_attachment(
        &self,
        attachment: &UpsertSubmissionAttachment,
    ) -> LockerResult<()> {
        self.upsert_submission_attachment_with_canvas_id(attachment, attachment.id)
    }

    pub fn upsert_submission_attachment_with_canvas_id(
        &self,
        attachment: &UpsertSubmissionAttachment,
        canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO submission_attachments (
                    id, canvas_attachment_id, submission_id, assignment_id, course_id, display_name, filename,
                    content_type, size_bytes, source_url, local_path, sha256,
                    download_status, error_message
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                ON CONFLICT(id) DO UPDATE SET
                    canvas_attachment_id = COALESCE(excluded.canvas_attachment_id, submission_attachments.canvas_attachment_id),
                    display_name = excluded.display_name,
                    filename = excluded.filename,
                    content_type = excluded.content_type,
                    size_bytes = excluded.size_bytes,
                    source_url = COALESCE(excluded.source_url, submission_attachments.source_url),
                    local_path = COALESCE(excluded.local_path, submission_attachments.local_path),
                    sha256 = COALESCE(excluded.sha256, submission_attachments.sha256),
                    download_status = CASE
                        WHEN excluded.local_path IS NOT NULL OR excluded.download_status != 'pending'
                        THEN excluded.download_status
                        ELSE submission_attachments.download_status
                    END,
                    error_message = excluded.error_message",
                params![
                    attachment.id,
                    canvas_attachment_id,
                    attachment.submission_id,
                    attachment.assignment_id,
                    attachment.course_id,
                    attachment.display_name,
                    attachment.filename,
                    attachment.content_type,
                    attachment.size_bytes,
                    attachment.source_url,
                    attachment.local_path,
                    attachment.sha256,
                    attachment.download_status,
                    attachment.error_message,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_submission_attachments(
        &self,
        submission_id: i64,
    ) -> LockerResult<Vec<SubmissionAttachmentRecord>> {
        self.with_conn(|conn| list_submission_attachments_with_conn(conn, submission_id))
    }

    pub fn update_submission_attachment_download(
        &self,
        attachment_id: i64,
        local_path: Option<&str>,
        sha256: Option<&str>,
        status: &str,
        error_message: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE submission_attachments
                 SET local_path = COALESCE(?2, local_path),
                     sha256 = COALESCE(?3, sha256),
                     download_status = ?4,
                     error_message = ?5
                 WHERE id = ?1",
                params![attachment_id, local_path, sha256, status, error_message],
            )?;
            Ok(())
        })
    }

    pub fn replace_submission_comments(
        &self,
        submission_id: i64,
        comments: &[UpsertSubmissionComment],
    ) -> LockerResult<()> {
        self.with_tx(|tx| {
            tx.execute(
                "DELETE FROM submission_comments WHERE submission_id = ?1",
                params![submission_id],
            )?;
            for c in comments {
                tx.execute(
                    "INSERT INTO submission_comments (
                        id, submission_id, author_name, author_id, created_at, comment_text
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        c.id,
                        c.submission_id,
                        c.author_name,
                        c.author_id,
                        c.created_at,
                        c.comment_text,
                    ],
                )?;
            }
            Ok(())
        })
    }

    pub fn list_submission_comments(
        &self,
        submission_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentDto>> {
        self.with_conn(|conn| list_submission_comments_with_conn(conn, submission_id))
    }

    pub fn get_course_assignments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<AssignmentWithSubmissionSummary>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT
                    a.id, a.course_id, a.name, a.html_url, a.due_at, a.points_possible,
                    a.submission_types, a.updated_at, a.local_md_path,
                    s.id, s.workflow_state, s.submission_type, s.submitted_at,
                    s.score, s.grade, s.late, s.missing,
                    a.external_platform, a.external_tool_url, a.is_quiz_lti
                 FROM assignments a
                 LEFT JOIN submissions s
                     ON s.id = (
                         SELECT s2.id FROM submissions s2
                         WHERE s2.assignment_id = a.id
                         ORDER BY COALESCE(s2.attempt, 0) DESC, s2.id DESC
                         LIMIT 1
                     )
                 WHERE a.course_id = ?1
                 ORDER BY COALESCE(a.due_at, '9999-12-31') ASC, a.id ASC",
            )?;

            let mut out = Vec::new();
            let rows = stmt.query_map(params![course_id], |row| {
                let st_json: Option<String> = row.get(6)?;
                let late_opt: Option<i64> = row.get(15)?;
                let missing_opt: Option<i64> = row.get(16)?;
                let ext_plat_raw: Option<String> = row.get(17)?;
                let is_quiz_lti_int: i64 = row.get(19)?;
                Ok(AssignmentWithSubmissionSummary {
                    id: row.get(0)?,
                    course_id: row.get(1)?,
                    name: row.get(2)?,
                    html_url: row.get(3)?,
                    due_at: row.get(4)?,
                    points_possible: row.get(5)?,
                    submission_types: parse_string_vec_json(st_json),
                    updated_at: row.get(7)?,
                    local_md_path: row.get(8)?,
                    submission_id: row.get(9)?,
                    workflow_state: row.get(10)?,
                    submission_type: row.get(11)?,
                    submitted_at: row.get(12)?,
                    score: row.get(13)?,
                    grade: row.get(14)?,
                    late: late_opt.unwrap_or(0) != 0,
                    missing: missing_opt.unwrap_or(0) != 0,
                    attachment_names: Vec::new(),
                    comments_count: 0,
                    external_platform: ext_plat_raw
                        .as_deref()
                        .and_then(ExternalPlatformKind::from_str_opt),
                    external_tool_url: row.get(18)?,
                    is_quiz_lti: is_quiz_lti_int != 0,
                    external_submission_count: 0,
                    has_manual_local_submission: false,
                })
            })?;

            for r in rows {
                let mut entry = r?;
                if let Some(sub_id) = entry.submission_id {
                    let atts = list_submission_attachments_with_conn(conn, sub_id)?;
                    entry.attachment_names = atts.into_iter().map(|a| a.display_name).collect();
                    let count: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM submission_comments WHERE submission_id = ?1",
                        params![sub_id],
                        |c| c.get(0),
                    )?;
                    entry.comments_count = count.max(0) as u64;
                }
                let (ext_count, has_manual): (i64, i64) = conn.query_row(
                    "SELECT COUNT(*),
                            EXISTS(
                                SELECT 1 FROM external_submissions es
                                WHERE es.assignment_id = ?1 AND es.platform = 'manual_local'
                            )
                     FROM external_submissions
                     WHERE assignment_id = ?1",
                    params![entry.id],
                    |c| Ok((c.get(0)?, c.get(1)?)),
                )?;
                entry.external_submission_count = ext_count.max(0) as u64;
                entry.has_manual_local_submission = has_manual != 0;
                out.push(entry);
            }

            Ok(out)
        })
    }

    pub fn get_assignment_detail(
        &self,
        assignment_id: i64,
    ) -> LockerResult<Option<AssignmentDetail>> {
        let base = self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT
                        a.id, a.course_id, c.course_code, c.name, a.name, a.html_url,
                        a.due_at, a.points_possible, a.submission_types, a.rubric_json,
                        a.updated_at, a.local_md_path, a.snapshot_path, a.description_md,
                        a.external_platform, a.external_tool_url, a.is_quiz_lti
                     FROM assignments a
                     JOIN courses c ON c.id = a.course_id
                     WHERE a.id = ?1",
                    params![assignment_id],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                            r.get::<_, Option<f64>>(7)?,
                            r.get::<_, Option<String>>(8)?,
                            r.get::<_, Option<String>>(9)?,
                            r.get::<_, Option<String>>(10)?,
                            r.get::<_, Option<String>>(11)?,
                            r.get::<_, Option<String>>(12)?,
                            r.get::<_, Option<String>>(13)?,
                            r.get::<_, Option<String>>(14)?,
                            r.get::<_, Option<String>>(15)?,
                            r.get::<_, i64>(16)?,
                        ))
                    },
                )
                .optional()?;

            let Some((
                id,
                course_id,
                course_code,
                course_name,
                name,
                html_url,
                due_at,
                points_possible,
                sub_types_json,
                rubric_json,
                updated_at,
                local_md_path,
                snapshot_path,
                description_md,
                ext_plat_raw,
                external_tool_url,
                is_quiz_lti_int,
            )) = row
            else {
                return Ok(None);
            };

            let sub_row = conn
                .query_row(
                    "SELECT id, assignment_id, course_id, attempt, workflow_state, submission_type,
                            submitted_at, graded_at, score, grade, late, missing,
                            body_html, body_md, submitted_url, rubric_assessment_json, feedback_md_path
                     FROM submissions
                     WHERE assignment_id = ?1
                     ORDER BY COALESCE(attempt, 0) DESC, id DESC
                     LIMIT 1",
                    params![assignment_id],
                    |r| {
                        Ok(SubmissionRecord {
                            id: r.get(0)?,
                            assignment_id: r.get(1)?,
                            course_id: r.get(2)?,
                            attempt: r.get(3)?,
                            workflow_state: r.get(4)?,
                            submission_type: r.get(5)?,
                            submitted_at: r.get(6)?,
                            graded_at: r.get(7)?,
                            score: r.get(8)?,
                            grade: r.get(9)?,
                            late: r.get::<_, i64>(10)? != 0,
                            missing: r.get::<_, i64>(11)? != 0,
                            body_html: r.get(12)?,
                            body_md: r.get(13)?,
                            submitted_url: r.get(14)?,
                            rubric_assessment_json: r.get(15)?,
                            feedback_md_path: r.get(16)?,
                        })
                    },
                )
                .optional()?;

            let rubric = parse_rubric_criteria(
                rubric_json.as_deref(),
                sub_row
                    .as_ref()
                    .and_then(|s| s.rubric_assessment_json.as_deref()),
            );

            let comment_attachments =
                list_comment_attachments_for_assignment_with_conn(conn, assignment_id)?;
            let external_submissions =
                list_external_submissions_for_assignment_with_conn(conn, assignment_id)?;

            let submission = if let Some(s) = sub_row {
                let attachments = list_submission_attachments_with_conn(conn, s.id)?
                    .into_iter()
                    .map(submission_attachment_to_dto)
                    .collect();
                let comments = list_submission_comments_with_conn(conn, s.id)?;
                Some(SubmissionDetail {
                    id: s.id,
                    assignment_id: s.assignment_id,
                    course_id: s.course_id,
                    attempt: s.attempt,
                    workflow_state: s.workflow_state,
                    submission_type: s.submission_type,
                    submitted_at: s.submitted_at,
                    graded_at: s.graded_at,
                    score: s.score,
                    grade: s.grade,
                    late: s.late,
                    missing: s.missing,
                    body_html: s.body_html,
                    body_md: s.body_md,
                    submitted_url: s.submitted_url,
                    feedback_md_path: s.feedback_md_path,
                    attachments,
                    comments,
                })
            } else {
                None
            };

            let snapshot_asset_url = snapshot_path
                .as_deref()
                .map(asset_url_for_relative_path);

            Ok(Some(AssignmentDetail {
                id,
                course_id,
                course_code,
                course_name,
                name,
                html_url,
                due_at,
                points_possible,
                submission_types: parse_string_vec_json(sub_types_json),
                updated_at,
                local_md_path,
                snapshot_path,
                snapshot_asset_url,
                description_md: description_md.unwrap_or_default(),
                rubric,
                submission,
                referenced_resources: Vec::new(),
                referenced_files: Vec::new(),
                external_platform: ext_plat_raw
                    .as_deref()
                    .and_then(ExternalPlatformKind::from_str_opt),
                external_tool_url,
                is_quiz_lti: is_quiz_lti_int != 0,
                external_submissions,
                comment_attachments,
            }))
        })?;

        let Some(mut detail) = base else {
            return Ok(None);
        };
        let aid_str = assignment_id.to_string();
        detail.referenced_resources =
            self.list_referenced_resources_for_source("assignment", &aid_str)?;
        detail.referenced_files = self.list_referenced_files_for_source("assignment", &aid_str)?;
        Ok(Some(detail))
    }

    pub fn get_global_my_work(
        &self,
        filter: Option<&MyWorkFilter>,
    ) -> LockerResult<Vec<GlobalSubmissionEntry>> {
        let mut entries = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT
                    s.id, s.assignment_id, a.name, s.course_id,
                    c.course_code, c.name, c.term_name,
                    a.due_at, s.submitted_at, s.workflow_state, s.submission_type,
                    s.score, a.points_possible, s.grade, s.late, s.missing,
                    s.body_md, s.submitted_url, a.submission_types, a.external_platform
                 FROM submissions s
                 JOIN assignments a ON a.id = s.assignment_id
                 JOIN courses c ON c.id = s.course_id
                 ORDER BY COALESCE(s.submitted_at, a.due_at, '') DESC, s.id DESC",
            )?;

            let rows = stmt.query_map([], |row| {
                let sub_types_json: Option<String> = row.get(18)?;
                let ext_plat_raw: Option<String> = row.get(19)?;
                let submitted_url: Option<String> = row.get(17)?;
                Ok((
                    GlobalSubmissionEntry {
                        submission_id: row.get(0)?,
                        assignment_id: row.get(1)?,
                        assignment_name: row.get(2)?,
                        course_id: row.get(3)?,
                        course_code: row.get(4)?,
                        course_name: row.get(5)?,
                        term_name: row.get(6)?,
                        due_at: row.get(7)?,
                        submitted_at: row.get(8)?,
                        workflow_state: row.get(9)?,
                        submission_type: row.get(10)?,
                        score: row.get(11)?,
                        points_possible: row.get(12)?,
                        grade: row.get(13)?,
                        late: row.get::<_, i64>(14)? != 0,
                        missing: row.get::<_, i64>(15)? != 0,
                        attachments: Vec::new(),
                        comments_count: 0,
                        submission_types: parse_string_vec_json(sub_types_json),
                        submitted_url: submitted_url.clone(),
                        external_platform: ext_plat_raw
                            .as_deref()
                            .and_then(ExternalPlatformKind::from_str_opt),
                        external_submission_count: 0,
                        external_submission_id: None,
                        is_standalone_external: false,
                        external_course_link_id: None,
                        has_manual_local_submission: false,
                    },
                    row.get::<_, Option<String>>(16)?,
                    submitted_url,
                ))
            })?;

            let mut out = Vec::new();
            let mut seen_assignment_ids = HashSet::new();
            for r in rows {
                let (mut entry, body_md, submitted_url) = r?;
                seen_assignment_ids.insert(entry.assignment_id);
                let atts = list_submission_attachments_with_conn(conn, entry.submission_id)?
                    .into_iter()
                    .map(submission_attachment_to_dto)
                    .collect::<Vec<_>>();
                let comments_count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM submission_comments WHERE submission_id = ?1",
                    params![entry.submission_id],
                    |c| c.get(0),
                )?;
                let (ext_count, has_manual): (i64, i64) = conn.query_row(
                    "SELECT COUNT(*),
                            EXISTS(
                                SELECT 1 FROM external_submissions es
                                WHERE es.assignment_id = ?1 AND es.platform = 'manual_local'
                            )
                     FROM external_submissions
                     WHERE assignment_id = ?1",
                    params![entry.assignment_id],
                    |c| Ok((c.get(0)?, c.get(1)?)),
                )?;
                entry.attachments = atts;
                entry.comments_count = comments_count.max(0) as u64;
                entry.external_submission_count = ext_count.max(0) as u64;
                entry.has_manual_local_submission = has_manual != 0;

                if ext_count > 0 {
                    let ext_files = list_assignment_external_submission_files_with_conn(
                        conn,
                        entry.assignment_id,
                        entry.submission_id,
                        entry.course_id,
                    )?;
                    let existing_paths: HashSet<String> = entry
                        .attachments
                        .iter()
                        .filter_map(|a| a.local_path.as_ref().map(|p| p.to_ascii_lowercase()))
                        .collect();
                    for ef in ext_files {
                        let dup = ef
                            .local_path
                            .as_ref()
                            .is_some_and(|p| existing_paths.contains(&p.to_ascii_lowercase()));
                        if !dup {
                            entry.attachments.push(ef);
                        }
                    }

                    // If Canvas only has an unsubmitted/unscored placeholder stub, propagate
                    // external submission status/score (e.g. Gradescope grade or Attach Local).
                    if entry.score.is_none()
                        && matches!(entry.workflow_state.as_deref(), None | Some("unsubmitted"))
                    {
                        if let Some(primary) =
                            fetch_primary_assignment_external_submission_with_conn(
                                conn,
                                entry.assignment_id,
                            )?
                        {
                            entry.score = primary.score;
                            if entry.points_possible.is_none() {
                                entry.points_possible = primary.max_score;
                            }
                            entry.workflow_state = normalize_external_workflow_state(
                                primary.status.as_deref(),
                                primary.score,
                            );
                        }
                    }
                }

                let explicit_unsubmitted_ok = filter
                    .and_then(|f| f.grade_status.as_deref())
                    .map(|gs| {
                        let lower = gs.to_ascii_lowercase();
                        lower == "unsubmitted" || lower == "missing" || lower == "all"
                    })
                    .unwrap_or(false);

                let is_empty_unsubmitted = entry.workflow_state.as_deref() == Some("unsubmitted")
                    && entry.submitted_at.is_none()
                    && entry.score.is_none()
                    && entry.grade.is_none()
                    && !entry.missing
                    && entry.attachments.is_empty()
                    && entry.external_submission_count == 0
                    && body_md.is_none()
                    && submitted_url.is_none();

                if !is_empty_unsubmitted || explicit_unsubmitted_ok {
                    out.push(entry);
                }
            }

            // Also include assignments that have external_submissions (e.g. Gradescope or manual
            // local attachments) even when Canvas returned no native submission row.
            let mut ext_only_stmt = conn.prepare(
                "SELECT
                    a.id, a.name, a.course_id, c.course_code, c.name, c.term_name,
                    a.due_at, a.points_possible, a.submission_types, a.external_platform,
                    COUNT(es.id), MAX(es.submitted_at),
                    EXISTS(
                        SELECT 1 FROM external_submissions es2
                        WHERE es2.assignment_id = a.id AND es2.platform = 'manual_local'
                    )
                 FROM assignments a
                 JOIN courses c ON c.id = a.course_id
                 JOIN external_submissions es ON es.assignment_id = a.id
                 GROUP BY a.id
                 ORDER BY COALESCE(MAX(es.submitted_at), a.due_at, '') DESC, a.id DESC",
            )?;
            let ext_rows = ext_only_stmt.query_map([], |row| {
                let sub_types_json: Option<String> = row.get(8)?;
                let ext_plat_raw: Option<String> = row.get(9)?;
                let ext_count: i64 = row.get(10)?;
                let has_manual: i64 = row.get(12)?;
                let aid: i64 = row.get(0)?;
                Ok(GlobalSubmissionEntry {
                    submission_id: -aid,
                    assignment_id: aid,
                    assignment_name: row.get(1)?,
                    course_id: row.get(2)?,
                    course_code: row.get(3)?,
                    course_name: row.get(4)?,
                    term_name: row.get(5)?,
                    due_at: row.get(6)?,
                    submitted_at: row.get(11)?,
                    workflow_state: Some("submitted".to_string()),
                    submission_type: Some("external_tool".to_string()),
                    score: None,
                    points_possible: row.get(7)?,
                    grade: None,
                    late: false,
                    missing: false,
                    attachments: Vec::new(),
                    comments_count: 0,
                    submission_types: parse_string_vec_json(sub_types_json),
                    submitted_url: None,
                    external_platform: ext_plat_raw
                        .as_deref()
                        .and_then(ExternalPlatformKind::from_str_opt),
                    external_submission_count: ext_count.max(0) as u64,
                    external_submission_id: None,
                    is_standalone_external: false,
                    external_course_link_id: None,
                    has_manual_local_submission: has_manual != 0,
                })
            })?;
            for r in ext_rows {
                let mut entry = r?;
                if !seen_assignment_ids.contains(&entry.assignment_id) {
                    if let Some(primary) = fetch_primary_assignment_external_submission_with_conn(
                        conn,
                        entry.assignment_id,
                    )? {
                        entry.score = primary.score;
                        if entry.points_possible.is_none() {
                            entry.points_possible = primary.max_score;
                        }
                        entry.workflow_state = normalize_external_workflow_state(
                            primary.status.as_deref(),
                            primary.score,
                        );
                        entry.external_submission_id = Some(primary.id);
                        entry.external_course_link_id = primary.external_course_link_id;
                        entry.submitted_url = primary.source_url;
                        if entry.external_platform.is_none() {
                            entry.external_platform =
                                ExternalPlatformKind::from_str_opt(&primary.platform);
                        }
                    }
                    entry.attachments = list_assignment_external_submission_files_with_conn(
                        conn,
                        entry.assignment_id,
                        entry.submission_id,
                        entry.course_id,
                    )?;
                    out.push(entry);
                }
            }

            // Also include standalone / unmatched external submissions (`course_id IS NULL` OR
            // `assignment_id IS NULL`) so Gradescope or other external work synced before adding
            // Canvas courses (or unlinked to a Canvas assignment) is visible right away in Global My Work.
            let mut standalone_stmt = conn.prepare(
                "SELECT
                    es.id, es.course_id, es.external_course_link_id, es.platform,
                    es.title, es.source_url, es.status, es.score, es.max_score, es.submitted_at,
                    c.course_code, c.name, c.term_name,
                    ecl.external_code, ecl.external_name, ecl.external_term
                 FROM external_submissions es
                 LEFT JOIN courses c ON c.id = es.course_id
                 LEFT JOIN external_course_links ecl ON ecl.id = es.external_course_link_id
                 WHERE es.course_id IS NULL OR es.assignment_id IS NULL
                 ORDER BY COALESCE(es.submitted_at, es.synced_at, '') DESC, es.id ASC",
            )?;
            let standalone_rows = standalone_stmt.query_map([], |row| {
                let ext_sub_id: String = row.get(0)?;
                let course_id_opt: Option<i64> = row.get(1)?;
                let link_id: Option<String> = row.get(2)?;
                let platform_raw: String = row.get(3)?;
                let title: String = row.get(4)?;
                let source_url: Option<String> = row.get(5)?;
                let status: Option<String> = row.get(6)?;
                let score: Option<f64> = row.get(7)?;
                let max_score: Option<f64> = row.get(8)?;
                let submitted_at: Option<String> = row.get(9)?;
                let canvas_code: Option<String> = row.get(10)?;
                let canvas_name: Option<String> = row.get(11)?;
                let canvas_term: Option<String> = row.get(12)?;
                let ext_code: Option<String> = row.get(13)?;
                let ext_name: Option<String> = row.get(14)?;
                let ext_term: Option<String> = row.get(15)?;

                let synthetic_id = synthetic_negative_id(&format!("ext_sub:{ext_sub_id}"));
                let resolved_course_id = course_id_opt.unwrap_or(0);
                let course_code = canvas_code
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| ext_code.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .or_else(|| ext_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .unwrap_or(&platform_raw)
                    .to_string();
                let course_name = canvas_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| ext_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .unwrap_or("Standalone Course")
                    .to_string();
                let term_name = canvas_term
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| ext_term.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .unwrap_or("Standalone")
                    .to_string();
                let workflow_state = status.or_else(|| {
                    Some(if score.is_some() {
                        "graded".to_string()
                    } else {
                        "submitted".to_string()
                    })
                });

                Ok(GlobalSubmissionEntry {
                    submission_id: synthetic_id,
                    assignment_id: synthetic_id,
                    assignment_name: title,
                    course_id: resolved_course_id,
                    course_code,
                    course_name,
                    term_name,
                    due_at: None,
                    submitted_at,
                    workflow_state,
                    submission_type: Some("external_tool".to_string()),
                    score,
                    points_possible: max_score,
                    grade: None,
                    late: false,
                    missing: false,
                    attachments: Vec::new(),
                    comments_count: 0,
                    submission_types: vec!["external_tool".to_string()],
                    submitted_url: source_url,
                    external_platform: ExternalPlatformKind::from_str_opt(&platform_raw),
                    external_submission_count: 1,
                    external_submission_id: Some(ext_sub_id),
                    is_standalone_external: course_id_opt.is_none(),
                    external_course_link_id: link_id,
                    has_manual_local_submission: platform_raw.eq_ignore_ascii_case("manual_local"),
                })
            })?;

            for r in standalone_rows {
                let mut entry = r?;
                if let Some(ref ext_sub_id) = entry.external_submission_id {
                    let mut fstmt = conn.prepare(
                        "SELECT id, display_name, filename, content_type, size_bytes,
                                source_url, local_path, download_status, error_message
                         FROM external_submission_files
                         WHERE external_submission_id = ?1
                         ORDER BY id ASC",
                    )?;
                    let frows = fstmt.query_map(params![ext_sub_id], |fr| {
                        let fid: String = fr.get(0)?;
                        let local_path: Option<String> = fr.get(6)?;
                        let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
                        Ok(SubmissionAttachmentDto {
                            id: synthetic_negative_id(&format!("ext_file:{fid}")),
                            submission_id: entry.submission_id,
                            assignment_id: entry.assignment_id,
                            course_id: entry.course_id,
                            display_name: fr.get(1)?,
                            filename: fr.get(2)?,
                            content_type: fr.get(3)?,
                            size_bytes: fr.get(4)?,
                            source_url: fr.get(5)?,
                            local_path,
                            asset_url,
                            download_status: fr.get(7)?,
                            error_message: fr.get(8)?,
                        })
                    })?;
                    for fr in frows {
                        entry.attachments.push(fr?);
                    }
                }
                out.push(entry);
            }

            out.sort_by(|a, b| {
                let a_ts = a
                    .submitted_at
                    .as_deref()
                    .or(a.due_at.as_deref())
                    .unwrap_or("");
                let b_ts = b
                    .submitted_at
                    .as_deref()
                    .or(b.due_at.as_deref())
                    .unwrap_or("");
                b_ts.cmp(a_ts)
                    .then_with(|| b.submission_id.cmp(&a.submission_id))
            });

            Ok(out)
        })?;

        if let Some(f) = filter {
            entries.retain(|e| {
                if let Some(ref terms) = f.term_names {
                    let cleaned: Vec<&str> = terms
                        .iter()
                        .map(String::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !cleaned.is_empty()
                        && !cleaned
                            .iter()
                            .any(|t| terms_match_canonically(&e.term_name, t))
                    {
                        return false;
                    }
                } else if let Some(ref term) = f.term_name {
                    if !term.trim().is_empty()
                        && !terms_match_canonically(&e.term_name, term.trim())
                    {
                        return false;
                    }
                }
                if let Some(cid) = f.course_id {
                    if e.course_id != cid {
                        return false;
                    }
                }
                if let Some(ref st) = f.submission_type {
                    let needle = st.trim().to_ascii_lowercase();
                    if !needle.is_empty() {
                        let matched = match needle.as_str() {
                            "external_tool" => {
                                e.submission_type
                                    .as_deref()
                                    .map(|s| {
                                        s.eq_ignore_ascii_case("external_tool")
                                            || s.eq_ignore_ascii_case("basic_lti_launch")
                                    })
                                    .unwrap_or(false)
                                    || e.submission_types
                                        .iter()
                                        .any(|t| t.eq_ignore_ascii_case("external_tool"))
                                    || e.external_platform.is_some()
                            }
                            "online_quiz" | "quizzes" => {
                                e.submission_type
                                    .as_deref()
                                    .map(|s| s.eq_ignore_ascii_case("online_quiz"))
                                    .unwrap_or(false)
                                    || e.submission_types
                                        .iter()
                                        .any(|t| t.eq_ignore_ascii_case("online_quiz"))
                                    || e.external_platform == Some(ExternalPlatformKind::NewQuizzes)
                            }
                            "on_paper" => {
                                e.submission_type
                                    .as_deref()
                                    .map(|s| {
                                        s.eq_ignore_ascii_case("on_paper")
                                            || s.eq_ignore_ascii_case("none")
                                    })
                                    .unwrap_or(false)
                                    || e.submission_types.iter().any(|t| {
                                        t.eq_ignore_ascii_case("on_paper")
                                            || t.eq_ignore_ascii_case("none")
                                    })
                            }
                            "has_files" | "local_files" | "has_local_files" => {
                                !e.attachments.is_empty() || e.external_submission_count > 0
                            }
                            _ => {
                                e.submission_type
                                    .as_deref()
                                    .unwrap_or("")
                                    .eq_ignore_ascii_case(&needle)
                                    || e.submission_types
                                        .iter()
                                        .any(|t| t.eq_ignore_ascii_case(&needle))
                            }
                        };
                        if !matched {
                            return false;
                        }
                    }
                }
                if let Some(ref ext_raw) = f.file_extension {
                    let ext = ext_raw.trim().trim_start_matches('.').to_ascii_lowercase();
                    if !ext.is_empty() {
                        let has_ext = e.attachments.iter().any(|a| {
                            Path::new(&a.filename)
                                .extension()
                                .and_then(|x| x.to_str())
                                .map(|x| x.eq_ignore_ascii_case(&ext))
                                .unwrap_or(false)
                        });
                        if !has_ext {
                            return false;
                        }
                    }
                }
                if let Some(ref gs) = f.grade_status {
                    let status = gs.trim().to_ascii_lowercase();
                    let matches_status = match status.as_str() {
                        "" | "all" => true,
                        "graded" => {
                            e.score.is_some()
                                || e.grade.is_some()
                                || e.workflow_state.as_deref() == Some("graded")
                        }
                        "submitted" => matches!(
                            e.workflow_state.as_deref(),
                            Some("submitted") | Some("pending_review")
                        ),
                        "missing" => e.missing,
                        "late" => e.late,
                        "unsubmitted" => e.workflow_state.as_deref() == Some("unsubmitted"),
                        other => e
                            .workflow_state
                            .as_deref()
                            .map(|w| w.eq_ignore_ascii_case(other))
                            .unwrap_or(false),
                    };
                    if !matches_status {
                        return false;
                    }
                }
                if let Some(ref q) = f.query {
                    let needle = q.trim().to_ascii_lowercase();
                    if !needle.is_empty() {
                        let hay_match = e.assignment_name.to_ascii_lowercase().contains(&needle)
                            || e.course_code.to_ascii_lowercase().contains(&needle)
                            || e.course_name.to_ascii_lowercase().contains(&needle)
                            || e.term_name.to_ascii_lowercase().contains(&needle)
                            || e.attachments.iter().any(|a| {
                                a.filename.to_ascii_lowercase().contains(&needle)
                                    || a.display_name.to_ascii_lowercase().contains(&needle)
                            });
                        if !hay_match {
                            return false;
                        }
                    }
                }
                true
            });
        }

        Ok(entries)
    }

    // ------------------------------------------------------------------------
    // Posts & Replies
    // ------------------------------------------------------------------------

    pub fn upsert_post(&self, post: &UpsertPost) -> LockerResult<()> {
        self.upsert_post_with_canvas_id(post, post.id)
    }

    pub fn upsert_post_with_canvas_id(
        &self,
        post: &UpsertPost,
        canvas_post_id: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO posts (
                    id, canvas_post_id, course_id, post_type, title, author_name, posted_at,
                    html_url, body_markdown, local_md_path, snapshot_path, reply_count
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                ON CONFLICT(id) DO UPDATE SET
                    canvas_post_id = COALESCE(excluded.canvas_post_id, posts.canvas_post_id),
                    post_type = excluded.post_type,
                    title = excluded.title,
                    author_name = COALESCE(excluded.author_name, posts.author_name),
                    posted_at = COALESCE(excluded.posted_at, posts.posted_at),
                    html_url = COALESCE(excluded.html_url, posts.html_url),
                    body_markdown = COALESCE(excluded.body_markdown, posts.body_markdown),
                    local_md_path = COALESCE(excluded.local_md_path, posts.local_md_path),
                    snapshot_path = COALESCE(excluded.snapshot_path, posts.snapshot_path),
                    reply_count = excluded.reply_count",
                params![
                    post.id,
                    canvas_post_id,
                    post.course_id,
                    post_type_to_str(post.post_type),
                    post.title,
                    post.author_name,
                    post.posted_at,
                    post.html_url,
                    post.body_markdown,
                    post.local_md_path,
                    post.snapshot_path,
                    post.reply_count,
                ],
            )?;
            Ok(())
        })
    }

    pub fn replace_post_replies(
        &self,
        post_id: i64,
        replies: &[UpsertPostReply],
    ) -> LockerResult<()> {
        self.with_tx(|tx| {
            tx.execute(
                "DELETE FROM post_replies WHERE post_id = ?1",
                params![post_id],
            )?;
            for r in replies {
                tx.execute(
                    "INSERT INTO post_replies (
                        id, post_id, parent_reply_id, author_name, created_at, message_md
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        r.id,
                        r.post_id,
                        r.parent_reply_id,
                        r.author_name,
                        r.created_at,
                        r.message_md,
                    ],
                )?;
            }
            tx.execute(
                "UPDATE posts SET reply_count = ?2 WHERE id = ?1",
                params![post_id, replies.len() as i64],
            )?;
            Ok(())
        })
    }

    pub fn list_course_post_records(&self, course_id: i64) -> LockerResult<Vec<PostRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, post_type, title, author_name, posted_at,
                        html_url, body_markdown, local_md_path, snapshot_path, reply_count
                 FROM posts
                 WHERE course_id = ?1
                 ORDER BY COALESCE(posted_at, '') DESC, id DESC",
            )?;
            let rows = stmt.query_map(params![course_id], row_to_post_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_course_posts(
        &self,
        course_id: i64,
        post_type: Option<PostType>,
    ) -> LockerResult<Vec<PostSummary>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            let mapper = |row: &Row<'_>| -> rusqlite::Result<PostSummary> {
                let rec = row_to_post_record(row)?;
                let excerpt = make_excerpt(rec.body_markdown.as_deref());
                Ok(PostSummary {
                    id: rec.id,
                    course_id: rec.course_id,
                    post_type: rec.post_type,
                    title: rec.title,
                    author_name: rec.author_name,
                    posted_at: rec.posted_at,
                    html_url: rec.html_url,
                    excerpt,
                    local_md_path: rec.local_md_path,
                    reply_count: rec.reply_count,
                })
            };

            if let Some(pt) = post_type {
                let mut stmt = conn.prepare(
                    "SELECT id, course_id, post_type, title, author_name, posted_at,
                            html_url, body_markdown, local_md_path, snapshot_path, reply_count
                     FROM posts
                     WHERE course_id = ?1 AND post_type = ?2
                     ORDER BY COALESCE(posted_at, '') DESC, id DESC",
                )?;
                for row in stmt.query_map(params![course_id, post_type_to_str(pt)], mapper)? {
                    out.push(row?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, course_id, post_type, title, author_name, posted_at,
                            html_url, body_markdown, local_md_path, snapshot_path, reply_count
                     FROM posts
                     WHERE course_id = ?1
                     ORDER BY COALESCE(posted_at, '') DESC, id DESC",
                )?;
                for row in stmt.query_map(params![course_id], mapper)? {
                    out.push(row?);
                }
            }
            Ok(out)
        })
    }

    pub fn list_post_replies(&self, post_id: i64) -> LockerResult<Vec<PostReplyDto>> {
        self.with_conn(|conn| {
            let instructors_json: Option<String> = conn
                .query_row(
                    "SELECT c.instructor_names
                     FROM posts p
                     JOIN courses c ON c.id = p.course_id
                     WHERE p.id = ?1",
                    params![post_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            let instructors: HashSet<String> = parse_string_vec_json(instructors_json)
                .into_iter()
                .map(|n| n.trim().to_ascii_lowercase())
                .collect();

            let mut stmt = conn.prepare(
                "SELECT id, post_id, parent_reply_id, author_name, created_at, message_md
                 FROM post_replies
                 WHERE post_id = ?1
                 ORDER BY COALESCE(created_at, '') ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![post_id], |row| {
                let author_name: Option<String> = row.get(3)?;
                let is_instructor = author_name
                    .as_deref()
                    .map(|n| instructors.contains(&n.trim().to_ascii_lowercase()))
                    .unwrap_or(false);
                Ok(PostReplyDto {
                    id: row.get(0)?,
                    post_id: row.get(1)?,
                    parent_reply_id: row.get(2)?,
                    author_name,
                    created_at: row.get(4)?,
                    message_md: row.get(5)?,
                    is_instructor,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_post_detail(&self, post_id: i64) -> LockerResult<Option<PostDetail>> {
        let post = self.with_conn(|conn| {
            let rec = conn
                .query_row(
                    "SELECT id, course_id, post_type, title, author_name, posted_at,
                            html_url, body_markdown, local_md_path, snapshot_path, reply_count
                     FROM posts WHERE id = ?1",
                    params![post_id],
                    row_to_post_record,
                )
                .optional()?;
            Ok(rec)
        })?;

        let Some(rec) = post else {
            return Ok(None);
        };

        let replies = self.list_post_replies(post_id)?;
        let pid_str = post_id.to_string();
        let referenced_resources = self.list_referenced_resources_for_source("post", &pid_str)?;
        let referenced_files = self.list_referenced_files_for_source("post", &pid_str)?;
        let snapshot_asset_url = rec
            .snapshot_path
            .as_deref()
            .map(asset_url_for_relative_path);

        Ok(Some(PostDetail {
            id: rec.id,
            course_id: rec.course_id,
            post_type: rec.post_type,
            title: rec.title,
            author_name: rec.author_name,
            posted_at: rec.posted_at,
            html_url: rec.html_url,
            body_markdown: rec.body_markdown.unwrap_or_default(),
            local_md_path: rec.local_md_path,
            snapshot_path: rec.snapshot_path,
            snapshot_asset_url,
            replies,
            referenced_resources,
            referenced_files,
        }))
    }

    // ------------------------------------------------------------------------
    // Linked Resources & Content References
    // ------------------------------------------------------------------------

    pub fn upsert_linked_resource(&self, resource: &UpsertLinkedResource) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO linked_resources (
                    id, course_id, original_url, final_url, title, anchor_text,
                    tier, status, content_type, size_bytes, local_path, snapshot_path,
                    reading_time_min, http_status, error_message, fetched_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                ON CONFLICT(id) DO UPDATE SET
                    final_url = COALESCE(excluded.final_url, linked_resources.final_url),
                    title = COALESCE(excluded.title, linked_resources.title),
                    anchor_text = COALESCE(excluded.anchor_text, linked_resources.anchor_text),
                    tier = CASE
                        WHEN linked_resources.status = 'manual_attached'
                             AND excluded.status IN ('pending', 'auth_required', 'paywalled', 'streaming_embed', 'external_platform', 'too_large', 'unreachable')
                        THEN linked_resources.tier
                        ELSE excluded.tier
                    END,
                    status = CASE
                        WHEN linked_resources.status = 'manual_attached'
                             AND excluded.status IN ('pending', 'auth_required', 'paywalled', 'streaming_embed', 'external_platform', 'too_large', 'unreachable')
                        THEN linked_resources.status
                        ELSE excluded.status
                    END,
                    content_type = COALESCE(excluded.content_type, linked_resources.content_type),
                    size_bytes = COALESCE(excluded.size_bytes, linked_resources.size_bytes),
                    local_path = COALESCE(excluded.local_path, linked_resources.local_path),
                    snapshot_path = COALESCE(excluded.snapshot_path, linked_resources.snapshot_path),
                    reading_time_min = COALESCE(excluded.reading_time_min, linked_resources.reading_time_min),
                    http_status = COALESCE(excluded.http_status, linked_resources.http_status),
                    error_message = CASE
                        WHEN linked_resources.status = 'manual_attached'
                             AND excluded.status IN ('pending', 'auth_required', 'paywalled', 'streaming_embed', 'external_platform', 'too_large', 'unreachable')
                        THEN linked_resources.error_message
                        ELSE excluded.error_message
                    END,
                    fetched_at = COALESCE(excluded.fetched_at, linked_resources.fetched_at)",
                params![
                    resource.id,
                    resource.course_id,
                    resource.original_url,
                    resource.final_url,
                    resource.title,
                    resource.anchor_text,
                    linked_tier_to_str(resource.tier),
                    linked_status_to_str(resource.status),
                    resource.content_type,
                    resource.size_bytes,
                    resource.local_path,
                    resource.snapshot_path,
                    resource.reading_time_min,
                    resource.http_status,
                    resource.error_message,
                    resource.fetched_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_linked_resource_by_id(
        &self,
        resource_id: &str,
    ) -> LockerResult<Option<LinkedResourceSummary>> {
        self.with_conn(|conn| {
            let sql = format!("{LINKED_RESOURCE_SELECT} WHERE id = ?1");
            let item = conn
                .query_row(&sql, params![resource_id], row_to_linked_resource_summary)
                .optional()?;
            Ok(item)
        })
    }

    pub fn get_linked_resource_detail(
        &self,
        resource_id: &str,
    ) -> LockerResult<Option<LinkedResourceDetail>> {
        self.get_linked_resource_detail_with_vault(resource_id, self.vault_root())
    }

    pub fn get_linked_resource_detail_with_vault(
        &self,
        resource_id: &str,
        vault_root: Option<&Path>,
    ) -> LockerResult<Option<LinkedResourceDetail>> {
        let Some(resource) = self.get_linked_resource_by_id(resource_id)? else {
            return Ok(None);
        };

        let body_markdown = resource
            .local_path
            .as_deref()
            .filter(|p| {
                let lower = p.to_ascii_lowercase();
                lower.ends_with(".md") || lower.ends_with(".markdown")
            })
            .and_then(|rel| {
                vault_root.and_then(|root| {
                    fs::read_to_string(root.join(rel))
                        .ok()
                        .map(|raw| strip_yaml_frontmatter(&raw).to_string())
                })
            });

        let referenced_by = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT source_kind, source_id
                 FROM content_references
                 WHERE target_kind = 'linked_resource' AND target_id = ?1
                 ORDER BY id ASC",
            )?;
            let refs = stmt.query_map(params![resource_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;

            let mut out = Vec::new();
            for pair in refs {
                let (source_kind, source_id) = pair?;
                let title = resolve_source_title(conn, &source_kind, &source_id)?
                    .unwrap_or_else(|| format!("{source_kind} #{source_id}"));
                out.push(ContentBacklink {
                    source_kind,
                    source_id,
                    title,
                });
            }
            Ok(out)
        })?;

        Ok(Some(LinkedResourceDetail {
            resource,
            body_markdown,
            referenced_by,
        }))
    }

    pub fn list_course_linked_resources(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<LinkedResourceSummary>> {
        self.with_conn(|conn| {
            let sql = format!(
                "{LINKED_RESOURCE_SELECT} WHERE course_id = ?1 ORDER BY COALESCE(title, anchor_text, original_url) ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![course_id], row_to_linked_resource_summary)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn upsert_content_reference(&self, reference: &UpsertContentReference) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO content_references (
                    course_id, source_kind, source_id, target_kind, target_id, link_label
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(source_kind, source_id, target_kind, target_id) DO UPDATE SET
                    link_label = COALESCE(excluded.link_label, content_references.link_label)",
                params![
                    reference.course_id,
                    reference.source_kind,
                    reference.source_id,
                    reference.target_kind,
                    reference.target_id,
                    reference.link_label,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_referenced_resources_for_source(
        &self,
        source_kind: &str,
        source_id: &str,
    ) -> LockerResult<Vec<LinkedResourceSummary>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT
                    lr.id, lr.course_id, lr.original_url, lr.final_url, lr.title, lr.anchor_text,
                    lr.tier, lr.status, lr.content_type, lr.size_bytes, lr.local_path,
                    lr.snapshot_path, lr.reading_time_min, lr.http_status,
                    lr.error_message, lr.fetched_at
                 FROM content_references cr
                 JOIN linked_resources lr ON lr.id = cr.target_id
                 WHERE cr.source_kind = ?1
                   AND cr.source_id = ?2
                   AND cr.target_kind = 'linked_resource'
                 ORDER BY cr.id ASC",
            )?;
            let rows = stmt.query_map(
                params![source_kind, source_id],
                row_to_linked_resource_summary,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_referenced_files_for_source(
        &self,
        source_kind: &str,
        source_id: &str,
    ) -> LockerResult<Vec<LibraryItem>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT
                    f.id, f.course_id, f.folder_path, f.display_name, f.filename,
                    f.content_type, f.size_bytes, f.source_url, f.canvas_updated_at,
                    f.discovered_via, f.local_path, f.sha256, f.download_status,
                    f.error_message, f.extracted_text_indexed
                 FROM content_references cr
                 JOIN files f ON CAST(f.id AS TEXT) = cr.target_id
                 WHERE cr.source_kind = ?1
                   AND cr.source_id = ?2
                   AND cr.target_kind IN ('canvas_file', 'file')
                 ORDER BY cr.id ASC",
            )?;
            let rows = stmt.query_map(params![source_kind, source_id], row_to_file_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(file_record_to_library_item(&row?));
            }
            Ok(out)
        })
    }

    pub fn upgrade_linked_resource_manual_attachment(
        &self,
        resource_id: &str,
        local_path: &str,
        content_type: &str,
        size_bytes: i64,
        title: Option<&str>,
    ) -> LockerResult<LinkedResourceSummary> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE linked_resources
                 SET tier = 'external_file',
                     status = 'manual_attached',
                     local_path = ?2,
                     content_type = ?3,
                     size_bytes = ?4,
                     title = COALESCE(?5, title),
                     error_message = NULL,
                     fetched_at = ?6
                 WHERE id = ?1",
                params![
                    resource_id,
                    local_path,
                    content_type,
                    size_bytes,
                    title,
                    now
                ],
            )?;
            if changed == 0 {
                return Err(LockerError::invalid_input(format!(
                    "Linked resource `{resource_id}` not found"
                )));
            }
            let sql = format!("{LINKED_RESOURCE_SELECT} WHERE id = ?1");
            let updated =
                conn.query_row(&sql, params![resource_id], row_to_linked_resource_summary)?;
            Ok(updated)
        })
    }

    // ------------------------------------------------------------------------
    // Sync Runs & Checkpoints
    // ------------------------------------------------------------------------

    pub fn create_sync_run(&self, run_id: &str, courses_total: i64) -> LockerResult<SyncRunRecord> {
        let started_at = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_runs (
                    id, started_at, status, courses_total, courses_done,
                    files_downloaded, articles_archived, bookmarks_saved, warnings_json
                 ) VALUES (?1, ?2, 'running', ?3, 0, 0, 0, 0, '[]')",
                params![run_id, started_at, courses_total],
            )?;
            Ok(SyncRunRecord {
                id: run_id.to_string(),
                started_at,
                finished_at: None,
                status: SyncRunStatus::Running,
                courses_total,
                courses_done: 0,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings: Vec::new(),
            })
        })
    }

    pub fn update_sync_run(&self, update: &SyncRunUpdate) -> LockerResult<()> {
        let warnings_json = match &update.warnings {
            Some(w) => Some(serde_json::to_string(w)?),
            None => None,
        };
        let status_str = update.status.map(sync_run_status_to_str);

        self.with_conn(|conn| {
            conn.execute(
                "UPDATE sync_runs
                 SET finished_at = COALESCE(?2, finished_at),
                     status = COALESCE(?3, status),
                     courses_total = COALESCE(?4, courses_total),
                     courses_done = COALESCE(?5, courses_done),
                     files_downloaded = COALESCE(?6, files_downloaded),
                     articles_archived = COALESCE(?7, articles_archived),
                     bookmarks_saved = COALESCE(?8, bookmarks_saved),
                     warnings_json = COALESCE(?9, warnings_json)
                 WHERE id = ?1",
                params![
                    update.id,
                    update.finished_at,
                    status_str,
                    update.courses_total,
                    update.courses_done,
                    update.files_downloaded,
                    update.articles_archived,
                    update.bookmarks_saved,
                    warnings_json,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_latest_sync_run(&self) -> LockerResult<Option<SyncRunRecord>> {
        self.with_conn(|conn| {
            let rec = conn
                .query_row(
                    "SELECT id, started_at, finished_at, status, courses_total, courses_done,
                            files_downloaded, articles_archived, bookmarks_saved, warnings_json
                     FROM sync_runs
                     ORDER BY started_at DESC
                     LIMIT 1",
                    [],
                    |row| {
                        let status_str: String = row.get(3)?;
                        let warnings_json: Option<String> = row.get(9)?;
                        Ok(SyncRunRecord {
                            id: row.get(0)?,
                            started_at: row.get(1)?,
                            finished_at: row.get(2)?,
                            status: sync_run_status_from_str(&status_str),
                            courses_total: row.get(4)?,
                            courses_done: row.get(5)?,
                            files_downloaded: row.get(6)?,
                            articles_archived: row.get(7)?,
                            bookmarks_saved: row.get(8)?,
                            warnings: parse_string_vec_json(warnings_json),
                        })
                    },
                )
                .optional()?;
            Ok(rec)
        })
    }

    pub fn record_checkpoint(&self, course_id: i64, stage: &str) -> LockerResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_checkpoints (course_id, stage, completed_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(course_id, stage) DO UPDATE SET
                     completed_at = excluded.completed_at",
                params![course_id, stage, now],
            )?;
            Ok(())
        })
    }

    pub fn has_checkpoint(&self, course_id: i64, stage: &str) -> LockerResult<bool> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sync_checkpoints WHERE course_id = ?1 AND stage = ?2",
                params![course_id, stage],
                |r| r.get(0),
            )?;
            Ok(count > 0)
        })
    }

    pub fn clear_course_checkpoints(&self, course_id: i64) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM sync_checkpoints WHERE course_id = ?1",
                params![course_id],
            )?;
            Ok(())
        })
    }

    // ------------------------------------------------------------------------
    // Fast Incremental Re-Sync Helpers (ETag cache, post reply meta, binary FTS flags)
    // ------------------------------------------------------------------------

    pub fn get_endpoint_cache(
        &self,
        course_id: i64,
        endpoint: &str,
    ) -> LockerResult<Option<EndpointCacheEntry>> {
        self.with_conn(|conn| {
            let entry = conn
                .query_row(
                    "SELECT etag, last_modified FROM sync_endpoint_cache
                     WHERE course_id = ?1 AND endpoint = ?2",
                    params![course_id, endpoint],
                    |r| {
                        Ok(EndpointCacheEntry {
                            etag: r.get(0)?,
                            last_modified: r.get(1)?,
                        })
                    },
                )
                .optional()?;
            Ok(entry)
        })
    }

    pub fn upsert_endpoint_cache(
        &self,
        course_id: i64,
        endpoint: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> LockerResult<()> {
        if etag.is_none() && last_modified.is_none() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_endpoint_cache (course_id, endpoint, etag, last_modified, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(course_id, endpoint) DO UPDATE SET
                     etag = excluded.etag,
                     last_modified = excluded.last_modified,
                     updated_at = excluded.updated_at",
                params![course_id, endpoint, etag, last_modified, now],
            )?;
            Ok(())
        })
    }

    pub fn clear_course_endpoint_cache(&self, course_id: i64) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM sync_endpoint_cache WHERE course_id = ?1",
                params![course_id],
            )?;
            Ok(())
        })
    }

    pub fn list_dismissed_discovered_courses(
        &self,
        account_id: Option<&str>,
    ) -> LockerResult<HashSet<(String, i64)>> {
        self.with_conn(|conn| {
            let mut set = HashSet::new();
            if let Some(aid) = account_id {
                let mut stmt = conn.prepare(
                    "SELECT account_id, canvas_course_id FROM discovered_course_dismissals
                     WHERE account_id = ?1",
                )?;
                let rows = stmt.query_map(params![aid], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })?;
                for row in rows {
                    set.insert(row?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT account_id, canvas_course_id FROM discovered_course_dismissals",
                )?;
                let rows =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
                for row in rows {
                    set.insert(row?);
                }
            }
            Ok(set)
        })
    }

    pub fn dismiss_discovered_course(
        &self,
        account_id: &str,
        canvas_course_id: i64,
    ) -> LockerResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO discovered_course_dismissals (account_id, canvas_course_id, dismissed_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_id, canvas_course_id) DO UPDATE SET
                     dismissed_at = excluded.dismissed_at",
                params![account_id, canvas_course_id, now],
            )?;
            Ok(())
        })
    }

    pub fn get_post_last_reply_at(&self, post_id: i64) -> LockerResult<Option<String>> {
        self.with_conn(|conn| {
            let val = conn
                .query_row(
                    "SELECT last_reply_at FROM posts WHERE id = ?1",
                    params![post_id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten();
            Ok(val)
        })
    }

    pub fn set_post_last_reply_at(
        &self,
        post_id: i64,
        last_reply_at: Option<&str>,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE posts SET last_reply_at = ?2 WHERE id = ?1",
                params![post_id, last_reply_at],
            )?;
            Ok(())
        })
    }

    pub fn list_indexed_submission_attachment_ids(
        &self,
        course_id: i64,
    ) -> LockerResult<HashSet<i64>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM submission_attachments
                 WHERE course_id = ?1 AND extracted_text_indexed = 1",
            )?;
            let rows = stmt.query_map(params![course_id], |r| r.get::<_, i64>(0))?;
            let mut set = HashSet::new();
            for row in rows {
                set.insert(row?);
            }
            Ok(set)
        })
    }

    pub fn mark_submission_attachment_indexed(&self, attachment_id: i64) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE submission_attachments SET extracted_text_indexed = 1 WHERE id = ?1",
                params![attachment_id],
            )?;
            Ok(())
        })
    }

    pub fn list_indexed_submission_comment_attachment_ids(
        &self,
        course_id: i64,
    ) -> LockerResult<HashSet<i64>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM submission_comment_attachments
                 WHERE course_id = ?1 AND extracted_text_indexed = 1",
            )?;
            let rows = stmt.query_map(params![course_id], |r| r.get::<_, i64>(0))?;
            let mut set = HashSet::new();
            for row in rows {
                set.insert(row?);
            }
            Ok(set)
        })
    }

    pub fn mark_submission_comment_attachment_indexed(
        &self,
        attachment_id: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE submission_comment_attachments SET extracted_text_indexed = 1 WHERE id = ?1",
                params![attachment_id],
            )?;
            Ok(())
        })
    }

    pub fn list_indexed_linked_resource_ids(
        &self,
        course_id: i64,
    ) -> LockerResult<HashSet<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM linked_resources
                 WHERE course_id = ?1 AND extracted_text_indexed = 1",
            )?;
            let rows = stmt.query_map(params![course_id], |r| r.get::<_, String>(0))?;
            let mut set = HashSet::new();
            for row in rows {
                set.insert(row?);
            }
            Ok(set)
        })
    }

    pub fn mark_linked_resource_indexed(&self, resource_id: &str) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE linked_resources SET extracted_text_indexed = 1 WHERE id = ?1",
                params![resource_id],
            )?;
            Ok(())
        })
    }

    /// Resets binary FTS5 `extracted_text_indexed` flags across a course during a Hard Sync
    /// so every file, submission attachment, and harvested external PDF is freshly re-indexed.
    pub fn reset_course_binary_index_flags(&self, course_id: i64) -> LockerResult<()> {
        self.with_tx(|tx| {
            tx.execute(
                "UPDATE files SET extracted_text_indexed = 0 WHERE course_id = ?1",
                params![course_id],
            )?;
            tx.execute(
                "UPDATE submission_attachments SET extracted_text_indexed = 0 WHERE course_id = ?1",
                params![course_id],
            )?;
            tx.execute(
                "UPDATE submission_comment_attachments SET extracted_text_indexed = 0 WHERE course_id = ?1",
                params![course_id],
            )?;
            tx.execute(
                "UPDATE linked_resources SET extracted_text_indexed = 0 WHERE course_id = ?1",
                params![course_id],
            )?;
            Ok(())
        })
    }

    // ------------------------------------------------------------------------
    // Dashboard Summary
    // ------------------------------------------------------------------------

    pub fn get_dashboard_summary(&self) -> LockerResult<DashboardSummary> {
        let courses = self.list_courses()?;
        let courses_archived = courses
            .iter()
            .filter(|c| {
                matches!(
                    c.sync_status,
                    CourseSyncStatus::Synced | CourseSyncStatus::Partial
                )
            })
            .count() as u64;

        self.with_conn(|conn| {
            let total_canvas_files: i64 =
                conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
            let total_external_files: i64 = conn.query_row(
                "SELECT COUNT(*) FROM linked_resources
                 WHERE tier = 'external_file' AND status IN ('downloaded', 'manual_attached')",
                [],
                |r| r.get(0),
            )?;
            let total_archived_articles: i64 = conn.query_row(
                "SELECT COUNT(*) FROM linked_resources WHERE status = 'archived'",
                [],
                |r| r.get(0),
            )?;
            let total_bookmarks: i64 = conn.query_row(
                "SELECT COUNT(*) FROM linked_resources
                 WHERE tier = 'bookmark'
                   AND status NOT IN ('downloaded', 'archived', 'manual_attached')",
                [],
                |r| r.get(0),
            )?;
            let total_submissions: i64 = conn.query_row(
                "SELECT COUNT(*) FROM submissions
                 WHERE COALESCE(workflow_state, '') != 'unsubmitted'
                    OR submitted_at IS NOT NULL
                    OR EXISTS(SELECT 1 FROM submission_attachments sa WHERE sa.submission_id = submissions.id)",
                [],
                |r| r.get(0),
            )?;

            let last_synced_at: Option<String> = conn
                .query_row(
                    "SELECT COALESCE(
                        (SELECT MAX(last_synced_at) FROM courses),
                        (SELECT MAX(finished_at) FROM sync_runs)
                     )",
                    [],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();

            let mut recent_items: Vec<RecentItem> = Vec::new();

            // Recent Canvas files
            {
                let mut stmt = conn.prepare(
                    "SELECT f.id, f.course_id, c.course_code, c.name, f.display_name,
                            f.content_type, f.canvas_updated_at, f.local_path
                     FROM files f
                     JOIN courses c ON c.id = f.course_id
                     WHERE f.download_status = 'downloaded'
                     ORDER BY COALESCE(f.canvas_updated_at, '') DESC, f.id DESC
                     LIMIT 6",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let local_path: Option<String> = r.get(7)?;
                    let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
                    Ok(RecentItem {
                        entity_kind: "file".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        course_code: r.get(2)?,
                        course_name: r.get(3)?,
                        title: r.get(4)?,
                        subtitle: r.get(5)?,
                        updated_at: r.get(6)?,
                        local_path,
                        asset_url,
                    })
                })? {
                    recent_items.push(row?);
                }
            }

            // Recent Pages
            {
                let mut stmt = conn.prepare(
                    "SELECT p.id, p.course_id, c.course_code, c.name, p.title,
                            p.updated_at, p.local_md_path
                     FROM pages p
                     JOIN courses c ON c.id = p.course_id
                     ORDER BY COALESCE(p.updated_at, '') DESC, p.id DESC
                     LIMIT 4",
                )?;
                for row in stmt.query_map([], |r| {
                    let local_path: Option<String> = r.get(6)?;
                    let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
                    Ok(RecentItem {
                        entity_kind: "page".to_string(),
                        entity_id: r.get(0)?,
                        course_id: r.get(1)?,
                        course_code: r.get(2)?,
                        course_name: r.get(3)?,
                        title: r.get(4)?,
                        subtitle: Some("Canvas Page".to_string()),
                        updated_at: r.get(5)?,
                        local_path,
                        asset_url,
                    })
                })? {
                    recent_items.push(row?);
                }
            }

            // Recent Harvested Articles & External Files
            {
                let mut stmt = conn.prepare(
                    "SELECT lr.id, lr.course_id, c.course_code, c.name,
                            COALESCE(lr.title, lr.anchor_text, lr.original_url),
                            lr.status, lr.fetched_at, lr.local_path
                     FROM linked_resources lr
                     JOIN courses c ON c.id = lr.course_id
                     WHERE lr.status IN ('archived', 'downloaded', 'manual_attached')
                     ORDER BY COALESCE(lr.fetched_at, '') DESC
                     LIMIT 4",
                )?;
                for row in stmt.query_map([], |r| {
                    let status: String = r.get(5)?;
                    let local_path: Option<String> = r.get(7)?;
                    let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
                    let entity_kind = if status == "archived" {
                        "article"
                    } else {
                        "file"
                    };
                    Ok(RecentItem {
                        entity_kind: entity_kind.to_string(),
                        entity_id: r.get(0)?,
                        course_id: r.get(1)?,
                        course_code: r.get(2)?,
                        course_name: r.get(3)?,
                        title: r.get(4)?,
                        subtitle: Some(status),
                        updated_at: r.get(6)?,
                        local_path,
                        asset_url,
                    })
                })? {
                    recent_items.push(row?);
                }
            }

            recent_items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            recent_items.truncate(10);

            Ok(DashboardSummary {
                courses_archived,
                total_files: (total_canvas_files + total_external_files).max(0) as u64,
                total_archived_articles: total_archived_articles.max(0) as u64,
                total_bookmarks: total_bookmarks.max(0) as u64,
                total_submissions: total_submissions.max(0) as u64,
                last_synced_at,
                recent_items,
                courses,
            })
        })
    }

    // ------------------------------------------------------------------------
    // Bulk Path Tracking & Atomic Updates for `vault::organizer`
    // ------------------------------------------------------------------------

    pub fn list_all_tracked_vault_files(&self) -> LockerResult<Vec<TrackedVaultFile>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();

            // 1. Course syllabi
            {
                let mut stmt = conn.prepare(
                    "SELECT c.id, c.institution_id, COALESCE(i.display_name, ''),
                            c.course_code, c.name, c.term_name, c.syllabus_md_path
                     FROM courses c
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE c.syllabus_md_path IS NOT NULL AND c.syllabus_md_path != ''
                     ORDER BY c.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    Ok(TrackedVaultFile {
                        entity_kind: "syllabus".to_string(),
                        entity_id: id.to_string(),
                        course_id: id,
                        institution_id: r.get(1)?,
                        institution_name: r.get(2)?,
                        course_code: r.get(3)?,
                        course_name: r.get(4)?,
                        term_name: r.get(5)?,
                        module_name: None,
                        module_position: None,
                        title: "Syllabus".to_string(),
                        filename: "Syllabus.md".to_string(),
                        current_path: r.get(6)?,
                        assignment_name: None,
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: true,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 2. Pages (with optional owning module)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        p.id, p.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        p.title, p.local_md_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = p.course_id
                           AND mi.item_type = 'Page'
                           AND mi.page_url = p.slug
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = p.course_id
                           AND mi.item_type = 'Page'
                           AND mi.page_url = p.slug
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM pages p
                     JOIN courses c ON c.id = p.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE p.local_md_path IS NOT NULL AND p.local_md_path != ''
                     ORDER BY p.course_id ASC, p.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let current_path: String = r.get(8)?;
                    let filename = Path::new(&current_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Page.md")
                        .to_string();
                    Ok(TrackedVaultFile {
                        entity_kind: "page".to_string(),
                        entity_id: r.get(0)?,
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(9)?,
                        module_position: r.get(10)?,
                        title: r.get(7)?,
                        filename,
                        current_path,
                        assignment_name: None,
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: true,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 3. Canvas Files (with optional owning module)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        f.id, f.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        f.display_name, f.filename, f.folder_path, f.local_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = f.course_id
                           AND mi.item_type = 'File'
                           AND mi.content_id = f.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = f.course_id
                           AND mi.item_type = 'File'
                           AND mi.content_id = f.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM files f
                     JOIN courses c ON c.id = f.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE f.local_path IS NOT NULL AND f.local_path != ''
                     ORDER BY f.course_id ASC, f.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let current_path: String = r.get(10)?;
                    let is_md = current_path.to_ascii_lowercase().ends_with(".md");
                    Ok(TrackedVaultFile {
                        entity_kind: "file".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(11)?,
                        module_position: r.get(12)?,
                        title: r.get(7)?,
                        filename: r.get(8)?,
                        current_path,
                        assignment_name: None,
                        folder_path: r.get(9)?,
                        posted_at: None,
                        post_type: None,
                        is_markdown: is_md,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 4. Assignments (prompt .md)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        a.id, a.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        a.name, a.local_md_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM assignments a
                     JOIN courses c ON c.id = a.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE a.local_md_path IS NOT NULL AND a.local_md_path != ''
                     ORDER BY a.course_id ASC, a.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let name: String = r.get(7)?;
                    Ok(TrackedVaultFile {
                        entity_kind: "assignment".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(9)?,
                        module_position: r.get(10)?,
                        title: name.clone(),
                        filename: "Assignment.md".to_string(),
                        current_path: r.get(8)?,
                        assignment_name: Some(name),
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: true,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 5. Submissions (Feedback.md)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        s.id, s.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        a.name, s.feedback_md_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM submissions s
                     JOIN assignments a ON a.id = s.assignment_id
                     JOIN courses c ON c.id = s.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE s.feedback_md_path IS NOT NULL AND s.feedback_md_path != ''
                     ORDER BY s.course_id ASC, s.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let assign_name: String = r.get(7)?;
                    Ok(TrackedVaultFile {
                        entity_kind: "submission_feedback".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(9)?,
                        module_position: r.get(10)?,
                        title: format!("{assign_name} Feedback"),
                        filename: "Feedback.md".to_string(),
                        current_path: r.get(8)?,
                        assignment_name: Some(assign_name),
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: true,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 6. Submission attachments
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        sa.id, sa.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        a.name, sa.display_name, sa.filename, sa.local_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM submission_attachments sa
                     JOIN assignments a ON a.id = sa.assignment_id
                     JOIN courses c ON c.id = sa.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE sa.local_path IS NOT NULL AND sa.local_path != ''
                     ORDER BY sa.course_id ASC, sa.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let current_path: String = r.get(10)?;
                    let is_md = current_path.to_ascii_lowercase().ends_with(".md");
                    Ok(TrackedVaultFile {
                        entity_kind: "submission_attachment".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(11)?,
                        module_position: r.get(12)?,
                        title: r.get(8)?,
                        filename: r.get(9)?,
                        current_path,
                        assignment_name: Some(r.get(7)?),
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: is_md,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 7. Posts (Announcements & Discussions)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        po.id, po.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        po.post_type, po.title, po.posted_at, po.local_md_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = po.course_id
                           AND mi.item_type = 'Discussion'
                           AND mi.content_id = po.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = po.course_id
                           AND mi.item_type = 'Discussion'
                           AND mi.content_id = po.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM posts po
                     JOIN courses c ON c.id = po.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE po.local_md_path IS NOT NULL AND po.local_md_path != ''
                     ORDER BY po.course_id ASC, po.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let pt_str: String = r.get(7)?;
                    let current_path: String = r.get(10)?;
                    let filename = Path::new(&current_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Post.md")
                        .to_string();
                    Ok(TrackedVaultFile {
                        entity_kind: "post".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(11)?,
                        module_position: r.get(12)?,
                        title: r.get(8)?,
                        filename,
                        current_path,
                        assignment_name: None,
                        folder_path: None,
                        posted_at: r.get(9)?,
                        post_type: Some(post_type_from_str(&pt_str)),
                        is_markdown: true,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 8. Linked Resources with local files on disk (external PDFs, archived articles, manual attachments)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        lr.id, lr.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        COALESCE(lr.title, lr.anchor_text, lr.original_url),
                        lr.local_path,
                        COALESCE(
                            (SELECT m.name FROM module_items mi
                             JOIN modules m ON m.id = mi.module_id
                             WHERE mi.linked_resource_id = lr.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                            (SELECT m.name FROM content_references cr
                             JOIN pages p ON cr.source_kind = 'page' AND cr.source_id = p.id
                             JOIN module_items mi ON mi.course_id = p.course_id
                                 AND mi.item_type = 'Page' AND mi.page_url = p.slug
                             JOIN modules m ON m.id = mi.module_id
                             WHERE cr.target_kind = 'linked_resource' AND cr.target_id = lr.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                        ),
                        COALESCE(
                            (SELECT m.position FROM module_items mi
                             JOIN modules m ON m.id = mi.module_id
                             WHERE mi.linked_resource_id = lr.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                            (SELECT m.position FROM content_references cr
                             JOIN pages p ON cr.source_kind = 'page' AND cr.source_id = p.id
                             JOIN module_items mi ON mi.course_id = p.course_id
                                 AND mi.item_type = 'Page' AND mi.page_url = p.slug
                             JOIN modules m ON m.id = mi.module_id
                             WHERE cr.target_kind = 'linked_resource' AND cr.target_id = lr.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                        )
                     FROM linked_resources lr
                     JOIN courses c ON c.id = lr.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE lr.local_path IS NOT NULL AND lr.local_path != ''
                     ORDER BY lr.course_id ASC, lr.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let current_path: String = r.get(8)?;
                    let filename = Path::new(&current_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("reading")
                        .to_string();
                    let is_md = current_path.to_ascii_lowercase().ends_with(".md");
                    Ok(TrackedVaultFile {
                        entity_kind: "linked_resource".to_string(),
                        entity_id: r.get(0)?,
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(9)?,
                        module_position: r.get(10)?,
                        title: r.get(7)?,
                        filename,
                        current_path,
                        assignment_name: None,
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: is_md,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 9. Submission comment attachments (instructor/TA feedback attachments)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        sca.id, sca.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        a.name, sca.display_name, sca.filename, sca.local_path,
                        (SELECT m.name FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1),
                        (SELECT m.position FROM module_items mi
                         JOIN modules m ON m.id = mi.module_id
                         WHERE mi.course_id = a.course_id
                           AND mi.item_type = 'Assignment'
                           AND mi.content_id = a.id
                         ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                     FROM submission_comment_attachments sca
                     JOIN assignments a ON a.id = sca.assignment_id
                     JOIN courses c ON c.id = sca.course_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE sca.local_path IS NOT NULL AND sca.local_path != ''
                     ORDER BY sca.course_id ASC, sca.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let id: i64 = r.get(0)?;
                    let current_path: String = r.get(10)?;
                    let is_md = current_path.to_ascii_lowercase().ends_with(".md");
                    Ok(TrackedVaultFile {
                        entity_kind: "submission_comment_attachment".to_string(),
                        entity_id: id.to_string(),
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(11)?,
                        module_position: r.get(12)?,
                        title: r.get(8)?,
                        filename: r.get(9)?,
                        current_path,
                        assignment_name: Some(r.get(7)?),
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: is_md,
                        platform: None,
                    })
                })? {
                    out.push(row?);
                }
            }

            // 10. Course-linked external submission feedback Markdown (e.g. Gradescope Feedback.md)
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        es.id, es.course_id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        es.platform, es.title, a.name, es.feedback_md_path,
                        CASE WHEN a.id IS NOT NULL THEN
                            (SELECT m.name FROM module_items mi
                             JOIN modules m ON m.id = mi.module_id
                             WHERE mi.course_id = a.course_id
                               AND mi.item_type = 'Assignment'
                               AND mi.content_id = a.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                        END,
                        CASE WHEN a.id IS NOT NULL THEN
                            (SELECT m.position FROM module_items mi
                             JOIN modules m ON m.id = mi.module_id
                             WHERE mi.course_id = a.course_id
                               AND mi.item_type = 'Assignment'
                               AND mi.content_id = a.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                        END
                     FROM external_submissions es
                     JOIN courses c ON c.id = es.course_id
                     LEFT JOIN assignments a ON a.id = es.assignment_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE es.feedback_md_path IS NOT NULL AND es.feedback_md_path != ''
                     ORDER BY es.course_id ASC, es.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let current_path: String = r.get(10)?;
                    let filename = Path::new(&current_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Feedback.md")
                        .to_string();
                    let platform: String = r.get(7)?;
                    Ok(TrackedVaultFile {
                        entity_kind: "external_submission_feedback".to_string(),
                        entity_id: r.get(0)?,
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(11)?,
                        module_position: r.get(12)?,
                        title: r.get(8)?,
                        filename,
                        current_path,
                        assignment_name: r.get(9)?,
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: true,
                        platform: Some(platform),
                    })
                })? {
                    out.push(row?);
                }
            }

            // 11. Course-linked external & manual local submission files
            {
                let mut stmt = conn.prepare(
                    "SELECT
                        esf.id, c.id, c.institution_id, COALESCE(i.display_name, ''),
                        c.course_code, c.name, c.term_name,
                        es.platform, es.title, a.name, esf.filename, esf.local_path,
                        CASE WHEN a.id IS NOT NULL THEN
                            (SELECT m.name FROM module_items mi
                             JOIN modules m ON m.id = mi.module_id
                             WHERE mi.course_id = a.course_id
                               AND mi.item_type = 'Assignment'
                               AND mi.content_id = a.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                        END,
                        CASE WHEN a.id IS NOT NULL THEN
                            (SELECT m.position FROM module_items mi
                             JOIN modules m ON m.id = mi.module_id
                             WHERE mi.course_id = a.course_id
                               AND mi.item_type = 'Assignment'
                               AND mi.content_id = a.id
                             ORDER BY m.position ASC, mi.position ASC LIMIT 1)
                        END
                     FROM external_submission_files esf
                     JOIN external_submissions es ON es.id = esf.external_submission_id
                     JOIN courses c ON c.id = COALESCE(esf.course_id, es.course_id)
                     LEFT JOIN assignments a ON a.id = es.assignment_id
                     LEFT JOIN institutions i ON i.id = c.institution_id
                     WHERE esf.local_path IS NOT NULL AND esf.local_path != ''
                     ORDER BY c.id ASC, esf.id ASC",
                )?;
                for row in stmt.query_map([], |r| {
                    let current_path: String = r.get(11)?;
                    let is_md = current_path.to_ascii_lowercase().ends_with(".md");
                    let platform: String = r.get(7)?;
                    Ok(TrackedVaultFile {
                        entity_kind: "external_submission_file".to_string(),
                        entity_id: r.get(0)?,
                        course_id: r.get(1)?,
                        institution_id: r.get(2)?,
                        institution_name: r.get(3)?,
                        course_code: r.get(4)?,
                        course_name: r.get(5)?,
                        term_name: r.get(6)?,
                        module_name: r.get(12)?,
                        module_position: r.get(13)?,
                        title: r.get(8)?,
                        filename: r.get(10)?,
                        current_path,
                        assignment_name: r.get(9)?,
                        folder_path: None,
                        posted_at: None,
                        post_type: None,
                        is_markdown: is_md,
                        platform: Some(platform),
                    })
                })? {
                    out.push(row?);
                }
            }

            Ok(out)
        })
    }

    pub fn apply_vault_path_moves(
        &self,
        moves: &[PathMove],
        new_preset: LayoutPreset,
        new_template: &str,
    ) -> LockerResult<()> {
        let now = Utc::now().to_rfc3339();
        let preset_json = serde_json::to_string(&new_preset)?;
        let template_json = serde_json::to_string(new_template)?;

        self.with_tx(|tx| {
            for mv in moves {
                match mv.entity_kind.as_str() {
                    "syllabus" => {
                        let course_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!("Invalid syllabus course_id: {}", mv.entity_id))
                        })?;
                        tx.execute(
                            "UPDATE courses SET syllabus_md_path = ?2 WHERE id = ?1",
                            params![course_id, mv.to_path],
                        )?;
                    }
                    "page" => {
                        tx.execute(
                            "UPDATE pages SET local_md_path = ?2 WHERE id = ?1",
                            params![mv.entity_id, mv.to_path],
                        )?;
                    }
                    "file" => {
                        let file_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!("Invalid file id: {}", mv.entity_id))
                        })?;
                        tx.execute(
                            "UPDATE files SET local_path = ?2 WHERE id = ?1",
                            params![file_id, mv.to_path],
                        )?;
                    }
                    "assignment" => {
                        let assignment_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!("Invalid assignment id: {}", mv.entity_id))
                        })?;
                        tx.execute(
                            "UPDATE assignments SET local_md_path = ?2 WHERE id = ?1",
                            params![assignment_id, mv.to_path],
                        )?;
                    }
                    "submission_feedback" => {
                        let submission_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!("Invalid submission id: {}", mv.entity_id))
                        })?;
                        tx.execute(
                            "UPDATE submissions SET feedback_md_path = ?2 WHERE id = ?1",
                            params![submission_id, mv.to_path],
                        )?;
                    }
                    "submission_attachment" => {
                        let att_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!("Invalid attachment id: {}", mv.entity_id))
                        })?;
                        tx.execute(
                            "UPDATE submission_attachments SET local_path = ?2 WHERE id = ?1",
                            params![att_id, mv.to_path],
                        )?;
                    }
                    "post" => {
                        let post_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!("Invalid post id: {}", mv.entity_id))
                        })?;
                        tx.execute(
                            "UPDATE posts SET local_md_path = ?2 WHERE id = ?1",
                            params![post_id, mv.to_path],
                        )?;
                    }
                    "linked_resource" => {
                        tx.execute(
                            "UPDATE linked_resources SET local_path = ?2 WHERE id = ?1",
                            params![mv.entity_id, mv.to_path],
                        )?;
                    }
                    "submission_comment_attachment" => {
                        let att_id: i64 = mv.entity_id.parse().map_err(|_| {
                            LockerError::db(format!(
                                "Invalid submission comment attachment id: {}",
                                mv.entity_id
                            ))
                        })?;
                        tx.execute(
                            "UPDATE submission_comment_attachments SET local_path = ?2 WHERE id = ?1",
                            params![att_id, mv.to_path],
                        )?;
                    }
                    "external_submission_feedback" => {
                        tx.execute(
                            "UPDATE external_submissions SET feedback_md_path = ?2 WHERE id = ?1",
                            params![mv.entity_id, mv.to_path],
                        )?;
                    }
                    "external_submission_file" => {
                        tx.execute(
                            "UPDATE external_submission_files SET local_path = ?2 WHERE id = ?1",
                            params![mv.entity_id, mv.to_path],
                        )?;
                    }
                    other => {
                        return Err(LockerError::invalid_input(format!(
                            "Unknown entity_kind in vault move: {other}"
                        )));
                    }
                }
            }

            tx.execute(
                "INSERT INTO vault_settings (key, value_json, updated_at)
                 VALUES ('layout_preset', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                     value_json = excluded.value_json,
                     updated_at = excluded.updated_at",
                params![preset_json, now],
            )?;
            tx.execute(
                "INSERT INTO vault_settings (key, value_json, updated_at)
                 VALUES ('layout_template', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                     value_json = excluded.value_json,
                     updated_at = excluded.updated_at",
                params![template_json, now],
            )?;

            Ok(())
        })
    }

    /// Rewrites Markdown and HTML columns in SQLite (`pages.body_markdown`,
    /// `assignments.description_md`, `posts.body_markdown`, `submissions.body_md`,
    /// and `courses.syllabus_html`) after a vault reorganization so Clean Reader
    /// and Markdown previews stay consistent with the rewritten files on disk.
    pub fn rewrite_vault_text_columns<F, G>(
        &self,
        tracked: &[TrackedVaultFile],
        path_map_exact: &HashMap<String, String>,
        mut rewrite_md: F,
        mut rewrite_html: G,
    ) -> LockerResult<usize>
    where
        F: FnMut(&str, &str, &str) -> String,
        G: FnMut(&str) -> String,
    {
        self.with_tx(|tx| {
            let mut updated_rows = 0usize;

            for item in tracked {
                let old_path = crate::vault::layout::normalize_rel_path(&item.current_path);
                let new_path = path_map_exact
                    .get(&old_path)
                    .map(String::as_str)
                    .unwrap_or(&old_path);

                match item.entity_kind.as_str() {
                    "page" => {
                        let current: Option<String> = tx
                            .query_row(
                                "SELECT body_markdown FROM pages WHERE id = ?1",
                                params![item.entity_id],
                                |r| r.get(0),
                            )
                            .optional()?
                            .flatten();
                        if let Some(md) = current {
                            let rewritten = rewrite_md(&md, &old_path, new_path);
                            if rewritten != md {
                                tx.execute(
                                    "UPDATE pages SET body_markdown = ?2 WHERE id = ?1",
                                    params![item.entity_id, rewritten],
                                )?;
                                updated_rows += 1;
                            }
                        }
                    }
                    "assignment" => {
                        if let Ok(assignment_id) = item.entity_id.parse::<i64>() {
                            let current: Option<String> = tx
                                .query_row(
                                    "SELECT description_md FROM assignments WHERE id = ?1",
                                    params![assignment_id],
                                    |r| r.get(0),
                                )
                                .optional()?
                                .flatten();
                            if let Some(md) = current {
                                let rewritten = rewrite_md(&md, &old_path, new_path);
                                if rewritten != md {
                                    tx.execute(
                                        "UPDATE assignments SET description_md = ?2 WHERE id = ?1",
                                        params![assignment_id, rewritten],
                                    )?;
                                    updated_rows += 1;
                                }
                            }
                        }
                    }
                    "post" => {
                        if let Ok(post_id) = item.entity_id.parse::<i64>() {
                            let current: Option<String> = tx
                                .query_row(
                                    "SELECT body_markdown FROM posts WHERE id = ?1",
                                    params![post_id],
                                    |r| r.get(0),
                                )
                                .optional()?
                                .flatten();
                            if let Some(md) = current {
                                let rewritten = rewrite_md(&md, &old_path, new_path);
                                if rewritten != md {
                                    tx.execute(
                                        "UPDATE posts SET body_markdown = ?2 WHERE id = ?1",
                                        params![post_id, rewritten],
                                    )?;
                                    updated_rows += 1;
                                }
                            }
                        }
                    }
                    "submission_feedback" => {
                        if let Ok(submission_id) = item.entity_id.parse::<i64>() {
                            let current: Option<String> = tx
                                .query_row(
                                    "SELECT body_md FROM submissions WHERE id = ?1",
                                    params![submission_id],
                                    |r| r.get(0),
                                )
                                .optional()?
                                .flatten();
                            if let Some(md) = current {
                                let rewritten = rewrite_md(&md, &old_path, new_path);
                                if rewritten != md {
                                    tx.execute(
                                        "UPDATE submissions SET body_md = ?2 WHERE id = ?1",
                                        params![submission_id, rewritten],
                                    )?;
                                    updated_rows += 1;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            // Also rewrite any moved `locker-asset://` URLs stored in `courses.syllabus_html`.
            let syllabi: Vec<(i64, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, syllabus_html FROM courses
                     WHERE syllabus_html IS NOT NULL AND syllabus_html != ''",
                )?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (course_id, html) in syllabi {
                let rewritten = rewrite_html(&html);
                if rewritten != html {
                    tx.execute(
                        "UPDATE courses SET syllabus_html = ?2 WHERE id = ?1",
                        params![course_id, rewritten],
                    )?;
                    updated_rows += 1;
                }
            }

            Ok(updated_rows)
        })
    }

    // ------------------------------------------------------------------------
    // Course External Tools, Comment Attachments, External Submissions,
    // and Additive Metadata Helpers
    // ------------------------------------------------------------------------

    pub fn upsert_course_external_tool(&self, tool: &UpsertCourseExternalTool) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO course_external_tools (
                    id, course_id, tool_id, label, platform_kind, launch_url, domain, source, raw_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                     tool_id = COALESCE(excluded.tool_id, course_external_tools.tool_id),
                     label = excluded.label,
                     platform_kind = excluded.platform_kind,
                     launch_url = COALESCE(excluded.launch_url, course_external_tools.launch_url),
                     domain = COALESCE(excluded.domain, course_external_tools.domain),
                     source = excluded.source,
                     raw_json = COALESCE(excluded.raw_json, course_external_tools.raw_json)",
                params![
                    tool.id,
                    tool.course_id,
                    tool.tool_id,
                    tool.label,
                    tool.platform_kind.as_str(),
                    tool.launch_url,
                    tool.domain,
                    tool.source,
                    tool.raw_json,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_course_external_tools(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CourseExternalTool>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, tool_id, label, platform_kind, launch_url, domain, source
                 FROM course_external_tools
                 WHERE course_id = ?1
                 ORDER BY label ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |r| {
                let kind_raw: String = r.get(4)?;
                Ok(CourseExternalTool {
                    id: r.get(0)?,
                    course_id: r.get(1)?,
                    tool_id: r.get(2)?,
                    label: r.get(3)?,
                    platform_kind: ExternalPlatformKind::from_str_opt(&kind_raw)
                        .unwrap_or(ExternalPlatformKind::Other),
                    launch_url: r.get(5)?,
                    domain: r.get(6)?,
                    source: r.get(7)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn update_assignment_external_metadata(
        &self,
        assignment_id: i64,
        meta: &AssignmentExternalMetadata,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE assignments
                 SET external_tool_url = COALESCE(?2, external_tool_url),
                     external_platform = COALESCE(?3, external_platform),
                     is_quiz_lti = CASE WHEN ?4 != 0 THEN 1 ELSE is_quiz_lti END,
                     quiz_id = COALESCE(?5, quiz_id),
                     assignment_group_name = COALESCE(?6, assignment_group_name)
                 WHERE id = ?1",
                params![
                    assignment_id,
                    meta.external_tool_url,
                    meta.external_platform.map(|p| p.as_str()),
                    i64::from(meta.is_quiz_lti),
                    meta.quiz_id,
                    meta.assignment_group_name,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_assignment_external_metadata(
        &self,
        assignment_id: i64,
    ) -> LockerResult<Option<AssignmentExternalMetadata>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT external_tool_url, external_platform, is_quiz_lti, quiz_id, assignment_group_name
                     FROM assignments WHERE id = ?1",
                    params![assignment_id],
                    |r| {
                        let plat_raw: Option<String> = r.get(1)?;
                        Ok(AssignmentExternalMetadata {
                            external_tool_url: r.get(0)?,
                            external_platform: plat_raw
                                .as_deref()
                                .and_then(ExternalPlatformKind::from_str_opt),
                            is_quiz_lti: r.get::<_, i64>(2)? != 0,
                            quiz_id: r.get(3)?,
                            assignment_group_name: r.get(4)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn get_assignment_record(
        &self,
        assignment_id: i64,
    ) -> LockerResult<Option<AssignmentRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, course_id, name, html_url, due_at, points_possible,
                            submission_types, rubric_json, updated_at,
                            local_md_path, snapshot_path, description_md
                     FROM assignments WHERE id = ?1",
                    params![assignment_id],
                    |row| {
                        let st_json: Option<String> = row.get(6)?;
                        Ok(AssignmentRecord {
                            id: row.get(0)?,
                            course_id: row.get(1)?,
                            name: row.get(2)?,
                            html_url: row.get(3)?,
                            due_at: row.get(4)?,
                            points_possible: row.get(5)?,
                            submission_types: parse_string_vec_json(st_json),
                            rubric_json: row.get(7)?,
                            updated_at: row.get(8)?,
                            local_md_path: row.get(9)?,
                            snapshot_path: row.get(10)?,
                            description_md: row.get(11)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn upsert_submission_comment_attachment_with_canvas_id(
        &self,
        att: &UpsertSubmissionCommentAttachment,
        canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO submission_comment_attachments (
                    id, canvas_attachment_id, comment_id, submission_id, assignment_id, course_id,
                    display_name, filename, content_type, size_bytes, source_url,
                    local_path, sha256, download_status, error_message
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(id) DO UPDATE SET
                     canvas_attachment_id = COALESCE(excluded.canvas_attachment_id, submission_comment_attachments.canvas_attachment_id),
                     display_name = excluded.display_name,
                     filename = excluded.filename,
                     content_type = excluded.content_type,
                     size_bytes = excluded.size_bytes,
                     source_url = COALESCE(excluded.source_url, submission_comment_attachments.source_url),
                     local_path = COALESCE(excluded.local_path, submission_comment_attachments.local_path),
                     sha256 = COALESCE(excluded.sha256, submission_comment_attachments.sha256),
                     download_status = CASE
                         WHEN excluded.local_path IS NOT NULL OR excluded.download_status != 'pending'
                         THEN excluded.download_status
                         ELSE submission_comment_attachments.download_status
                     END,
                     error_message = excluded.error_message",
                params![
                    att.id,
                    canvas_attachment_id,
                    att.comment_id,
                    att.submission_id,
                    att.assignment_id,
                    att.course_id,
                    att.display_name,
                    att.filename,
                    att.content_type,
                    att.size_bytes,
                    att.source_url,
                    att.local_path,
                    att.sha256,
                    att.download_status,
                    att.error_message,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_course_submission_comment_attachments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentAttachmentRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, comment_id, submission_id, assignment_id, course_id,
                        display_name, filename, content_type, size_bytes, source_url,
                        local_path, sha256, download_status, error_message
                 FROM submission_comment_attachments
                 WHERE course_id = ?1
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |r| {
                Ok(SubmissionCommentAttachmentRecord {
                    id: r.get(0)?,
                    comment_id: r.get(1)?,
                    submission_id: r.get(2)?,
                    assignment_id: r.get(3)?,
                    course_id: r.get(4)?,
                    display_name: r.get(5)?,
                    filename: r.get(6)?,
                    content_type: r.get(7)?,
                    size_bytes: r.get(8)?,
                    source_url: r.get(9)?,
                    local_path: r.get(10)?,
                    sha256: r.get(11)?,
                    download_status: r.get(12)?,
                    error_message: r.get(13)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn mark_submission_comment_attachment_downloaded(
        &self,
        attachment_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE submission_comment_attachments
                 SET local_path = ?2,
                     sha256 = ?3,
                     size_bytes = CASE WHEN ?4 > 0 THEN ?4 ELSE size_bytes END,
                     download_status = 'downloaded',
                     error_message = NULL
                 WHERE id = ?1",
                params![attachment_id, local_path, sha256, size_bytes],
            )?;
            Ok(())
        })
    }

    pub fn mark_submission_comment_attachment_failed(
        &self,
        attachment_id: i64,
        error_message: &str,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE submission_comment_attachments
                 SET download_status = 'failed',
                     error_message = ?2
                 WHERE id = ?1",
                params![attachment_id, error_message],
            )?;
            Ok(())
        })
    }

    pub fn upsert_external_submission(&self, sub: &UpsertExternalSubmission) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO external_submissions (
                    id, course_id, assignment_id, external_course_link_id, platform,
                    external_assignment_id, external_submission_id, title, source_url,
                    status, score, max_score, submitted_at, rubric_json,
                    autograder_json, regrades_json, feedback_md_path, synced_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                 ON CONFLICT(id) DO UPDATE SET
                     course_id = COALESCE(excluded.course_id, external_submissions.course_id),
                     assignment_id = COALESCE(excluded.assignment_id, external_submissions.assignment_id),
                     external_course_link_id = COALESCE(excluded.external_course_link_id, external_submissions.external_course_link_id),
                     title = excluded.title,
                     source_url = COALESCE(excluded.source_url, external_submissions.source_url),
                     status = COALESCE(excluded.status, external_submissions.status),
                     score = COALESCE(excluded.score, external_submissions.score),
                     max_score = COALESCE(excluded.max_score, external_submissions.max_score),
                     submitted_at = COALESCE(excluded.submitted_at, external_submissions.submitted_at),
                     rubric_json = COALESCE(excluded.rubric_json, external_submissions.rubric_json),
                     autograder_json = COALESCE(excluded.autograder_json, external_submissions.autograder_json),
                     regrades_json = COALESCE(excluded.regrades_json, external_submissions.regrades_json),
                     feedback_md_path = COALESCE(excluded.feedback_md_path, external_submissions.feedback_md_path),
                     synced_at = excluded.synced_at",
                params![
                    sub.id,
                    sub.course_id,
                    sub.assignment_id,
                    sub.external_course_link_id,
                    sub.platform,
                    sub.external_assignment_id,
                    sub.external_submission_id,
                    sub.title,
                    sub.source_url,
                    sub.status,
                    sub.score,
                    sub.max_score,
                    sub.submitted_at,
                    sub.rubric_json,
                    sub.autograder_json,
                    sub.regrades_json,
                    sub.feedback_md_path,
                    sub.synced_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn upsert_external_submission_file(
        &self,
        file: &UpsertExternalSubmissionFile,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO external_submission_files (
                    id, external_submission_id, course_id, file_role, display_name, filename,
                    content_type, size_bytes, source_url, local_path, sha256,
                    download_status, error_message
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                     course_id = COALESCE(excluded.course_id, external_submission_files.course_id),
                     display_name = excluded.display_name,
                     filename = excluded.filename,
                     content_type = excluded.content_type,
                     size_bytes = excluded.size_bytes,
                     source_url = COALESCE(excluded.source_url, external_submission_files.source_url),
                     local_path = COALESCE(excluded.local_path, external_submission_files.local_path),
                     sha256 = COALESCE(excluded.sha256, external_submission_files.sha256),
                     download_status = excluded.download_status,
                     error_message = excluded.error_message",
                params![
                    file.id,
                    file.external_submission_id,
                    file.course_id,
                    file.file_role,
                    file.display_name,
                    file.filename,
                    file.content_type,
                    file.size_bytes,
                    file.source_url,
                    file.local_path,
                    file.sha256,
                    file.download_status,
                    file.error_message,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_external_submissions_for_course(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<ExternalSubmissionDto>> {
        self.with_conn(|conn| list_external_submissions_for_course_with_conn(conn, course_id))
    }

    pub fn link_external_submission_to_assignment(
        &self,
        external_submission_id: &str,
        assignment_id: Option<i64>,
    ) -> LockerResult<()> {
        self.with_tx(|tx| {
            let exists: i64 = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM external_submissions WHERE id = ?1)",
                params![external_submission_id],
                |r| r.get(0),
            )?;
            if exists == 0 {
                return Err(LockerError::invalid_input(format!(
                    "External submission `{external_submission_id}` not found"
                )));
            }
            if let Some(aid) = assignment_id {
                let assignment_course_id: Option<i64> = tx
                    .query_row(
                        "SELECT course_id FROM assignments WHERE id = ?1",
                        params![aid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(cid) = assignment_course_id else {
                    return Err(LockerError::invalid_input(format!(
                        "Canvas assignment {aid} not found"
                    )));
                };
                tx.execute(
                    "UPDATE external_submissions
                     SET assignment_id = ?2,
                         course_id = COALESCE(course_id, ?3)
                     WHERE id = ?1",
                    params![external_submission_id, aid, cid],
                )?;
            } else {
                tx.execute(
                    "UPDATE external_submissions SET assignment_id = NULL WHERE id = ?1",
                    params![external_submission_id],
                )?;
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------------------
    // External Platform Accounts & Course Links (v3)
    // ------------------------------------------------------------------------

    pub fn upsert_external_account(
        &self,
        acct: &UpsertExternalAccount,
    ) -> LockerResult<ExternalAccount> {
        let now = Utc::now().to_rfc3339();
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO external_accounts (
                    id, platform, base_url, display_name, auth_method,
                    external_user_id, user_name, user_email, metadata_json,
                    is_disconnected, session_expired, last_verified_at, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                     platform = excluded.platform,
                     base_url = excluded.base_url,
                     display_name = excluded.display_name,
                     auth_method = excluded.auth_method,
                     external_user_id = COALESCE(excluded.external_user_id, external_accounts.external_user_id),
                     user_name = COALESCE(excluded.user_name, external_accounts.user_name),
                     user_email = COALESCE(excluded.user_email, external_accounts.user_email),
                     metadata_json = COALESCE(excluded.metadata_json, external_accounts.metadata_json),
                     is_disconnected = 0,
                     session_expired = 0,
                     last_verified_at = COALESCE(excluded.last_verified_at, external_accounts.last_verified_at)",
                params![
                    acct.id,
                    acct.platform,
                    acct.base_url,
                    acct.display_name,
                    acct.auth_method,
                    acct.external_user_id,
                    acct.user_name,
                    acct.user_email,
                    acct.metadata_json,
                    acct.last_verified_at.as_deref().unwrap_or(&now),
                    now,
                ],
            )?;
            get_external_account_with_conn(tx, &acct.id)?.ok_or_else(|| {
                LockerError::internal("External account disappeared immediately after upsert")
            })
        })
    }

    pub fn list_external_accounts(&self) -> LockerResult<Vec<ExternalAccount>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT ea.id, ea.platform, ea.base_url, ea.display_name, ea.auth_method,
                        ea.external_user_id, ea.user_name, ea.user_email, ea.metadata_json,
                        ea.is_disconnected, ea.session_expired, ea.last_verified_at, ea.created_at,
                        (SELECT COUNT(*) FROM external_course_links ecl
                         WHERE ecl.external_account_id = ea.id AND ecl.course_id IS NOT NULL) AS linked_count
                 FROM external_accounts ea
                 ORDER BY ea.created_at ASC, ea.id ASC",
            )?;
            let rows = stmt.query_map([], row_to_external_account)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_external_account(&self, account_id: &str) -> LockerResult<Option<ExternalAccount>> {
        self.with_conn(|conn| get_external_account_with_conn(conn, account_id))
    }

    pub fn set_external_account_disconnected(
        &self,
        account_id: &str,
        disconnected: bool,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE external_accounts
                 SET is_disconnected = ?2,
                     session_expired = CASE WHEN ?2 != 0 THEN 0 ELSE session_expired END
                 WHERE id = ?1",
                params![account_id, i64::from(disconnected)],
            )?;
            if changed == 0 {
                return Err(LockerError::invalid_input(format!(
                    "External account `{account_id}` not found"
                )));
            }
            Ok(())
        })
    }

    pub fn set_external_account_session_expired(
        &self,
        account_id: &str,
        expired: bool,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE external_accounts SET session_expired = ?2 WHERE id = ?1",
                params![account_id, i64::from(expired)],
            )?;
            Ok(())
        })
    }

    /// Removes an `external_accounts` row and its `external_course_links`.
    ///
    /// When `delete_local_data == false`, any previously archived `external_submissions` and FTS5
    /// entries stay intact (submissions are detached via `external_course_link_id = NULL`).
    /// When `delete_local_data == true`, removes scoped external submissions and FTS5 entries
    /// belonging solely to this account's links, and returns the vault-relative paths of files
    /// owned by deleted items so the caller can remove them safely.
    pub fn delete_external_account(
        &self,
        account_id: &str,
        delete_local_data: bool,
    ) -> LockerResult<Vec<String>> {
        self.delete_external_account_with_vault(account_id, delete_local_data, self.vault_root())
    }

    pub fn delete_external_account_with_vault(
        &self,
        account_id: &str,
        delete_local_data: bool,
        _vault_root: Option<&Path>,
    ) -> LockerResult<Vec<String>> {
        let mut paths_to_delete = self.with_tx(|tx| {
            let exists: i64 = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM external_accounts WHERE id = ?1)",
                params![account_id],
                |r| r.get(0),
            )?;
            if exists == 0 {
                return Err(LockerError::invalid_input(format!(
                    "External account `{account_id}` not found"
                )));
            }

            let mut paths_to_delete = Vec::new();
            if delete_local_data {
                let mut fstmt = tx.prepare(
                    "SELECT esf.id, esf.local_path
                     FROM external_submission_files esf
                     JOIN external_submissions es ON es.id = esf.external_submission_id
                     JOIN external_course_links ecl ON ecl.id = es.external_course_link_id
                     WHERE ecl.external_account_id = ?1",
                )?;
                let frows = fstmt.query_map(params![account_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?;
                let mut file_ids = Vec::new();
                for row in frows {
                    let (fid, path_opt) = row?;
                    file_ids.push(fid);
                    if let Some(p) = path_opt {
                        paths_to_delete.push(p);
                    }
                }
                drop(fstmt);

                let mut sstmt = tx.prepare(
                    "SELECT es.id, es.feedback_md_path
                     FROM external_submissions es
                     JOIN external_course_links ecl ON ecl.id = es.external_course_link_id
                     WHERE ecl.external_account_id = ?1",
                )?;
                let srows = sstmt.query_map(params![account_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?;
                let mut sub_ids = Vec::new();
                for row in srows {
                    let (sid, path_opt) = row?;
                    sub_ids.push(sid);
                    if let Some(p) = path_opt {
                        paths_to_delete.push(p);
                    }
                }
                drop(sstmt);

                for fid in file_ids {
                    tx.execute(
                        "DELETE FROM search_index WHERE entity_kind = 'submission' AND entity_id = ?1",
                        params![format!("external_submission_file:{fid}")],
                    )?;
                }
                for sid in sub_ids {
                    tx.execute(
                        "DELETE FROM search_index WHERE entity_kind = 'submission' AND entity_id = ?1",
                        params![format!("external_submission_feedback:{sid}")],
                    )?;
                }
            } else {
                // Detach archived external submissions so ON DELETE CASCADE on external_course_links
                // never deletes previously archived local coursework.
                tx.execute(
                    "UPDATE external_submissions
                     SET external_course_link_id = NULL
                     WHERE external_course_link_id IN (
                         SELECT id FROM external_course_links WHERE external_account_id = ?1
                     )",
                    params![account_id],
                )?;
            }

            tx.execute(
                "DELETE FROM external_accounts WHERE id = ?1",
                params![account_id],
            )?;
            Ok(paths_to_delete)
        })?;

        let mut seen = HashSet::new();
        paths_to_delete.retain(|p| seen.insert(p.clone()));
        Ok(paths_to_delete)
    }

    pub fn upsert_external_course_link(
        &self,
        link: &UpsertExternalCourseLink,
    ) -> LockerResult<ExternalCourseLink> {
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO external_course_links (
                    id, course_id, external_account_id, platform, external_course_id,
                    external_code, external_name, external_term, match_confidence, sync_enabled
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(external_account_id, external_course_id) DO UPDATE SET
                     external_code = COALESCE(excluded.external_code, external_course_links.external_code),
                     external_name = excluded.external_name,
                     external_term = COALESCE(excluded.external_term, external_course_links.external_term),
                     course_id = CASE
                         WHEN external_course_links.match_confidence = 'manual'
                         THEN external_course_links.course_id
                         ELSE COALESCE(excluded.course_id, external_course_links.course_id)
                     END,
                     match_confidence = CASE
                         WHEN external_course_links.match_confidence = 'manual'
                         THEN external_course_links.match_confidence
                         WHEN excluded.course_id IS NOT NULL
                         THEN excluded.match_confidence
                         ELSE external_course_links.match_confidence
                     END",
                params![
                    link.id,
                    link.course_id,
                    link.external_account_id,
                    link.platform,
                    link.external_course_id,
                    link.external_code,
                    link.external_name,
                    link.external_term,
                    link.match_confidence,
                    i64::from(link.sync_enabled),
                ],
            )?;
            tx.query_row(
                "SELECT id, course_id, external_account_id, platform, external_course_id,
                        external_code, external_name, external_term, match_confidence,
                        sync_enabled, last_synced_at
                 FROM external_course_links
                 WHERE external_account_id = ?1 AND external_course_id = ?2",
                params![link.external_account_id, link.external_course_id],
                row_to_external_course_link,
            )
            .map_err(LockerError::from)
        })
    }

    pub fn list_external_course_links(
        &self,
        account_id: Option<&str>,
        course_id: Option<i64>,
    ) -> LockerResult<Vec<ExternalCourseLink>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            match (account_id, course_id) {
                (Some(aid), Some(cid)) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, course_id, external_account_id, platform, external_course_id,
                                external_code, external_name, external_term, match_confidence,
                                sync_enabled, last_synced_at
                         FROM external_course_links
                         WHERE external_account_id = ?1 AND course_id = ?2
                         ORDER BY external_name ASC, id ASC",
                    )?;
                    for row in stmt.query_map(params![aid, cid], row_to_external_course_link)? {
                        out.push(row?);
                    }
                }
                (Some(aid), None) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, course_id, external_account_id, platform, external_course_id,
                                external_code, external_name, external_term, match_confidence,
                                sync_enabled, last_synced_at
                         FROM external_course_links
                         WHERE external_account_id = ?1
                         ORDER BY external_name ASC, id ASC",
                    )?;
                    for row in stmt.query_map(params![aid], row_to_external_course_link)? {
                        out.push(row?);
                    }
                }
                (None, Some(cid)) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, course_id, external_account_id, platform, external_course_id,
                                external_code, external_name, external_term, match_confidence,
                                sync_enabled, last_synced_at
                         FROM external_course_links
                         WHERE course_id = ?1
                         ORDER BY external_name ASC, id ASC",
                    )?;
                    for row in stmt.query_map(params![cid], row_to_external_course_link)? {
                        out.push(row?);
                    }
                }
                (None, None) => {
                    let mut stmt = conn.prepare(
                        "SELECT id, course_id, external_account_id, platform, external_course_id,
                                external_code, external_name, external_term, match_confidence,
                                sync_enabled, last_synced_at
                         FROM external_course_links
                         ORDER BY external_name ASC, id ASC",
                    )?;
                    for row in stmt.query_map([], row_to_external_course_link)? {
                        out.push(row?);
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn update_external_course_link(
        &self,
        link_id: &str,
        course_id: Option<i64>,
        sync_enabled: bool,
    ) -> LockerResult<ExternalCourseLink> {
        self.with_tx(|tx| {
            if let Some(cid) = course_id {
                let exists: i64 = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM courses WHERE id = ?1)",
                    params![cid],
                    |r| r.get(0),
                )?;
                if exists == 0 {
                    return Err(LockerError::invalid_input(format!(
                        "Canvas course {cid} not found"
                    )));
                }
            }
            let existing: Option<(Option<i64>, String)> = tx
                .query_row(
                    "SELECT course_id, match_confidence
                     FROM external_course_links
                     WHERE id = ?1",
                    params![link_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((existing_course_id, existing_confidence)) = existing else {
                return Err(LockerError::invalid_input(format!(
                    "External course link `{link_id}` not found"
                )));
            };
            // Preserve existing confidence when only `sync_enabled` is toggled (e.g. enabling
            // sync on an `"unmatched"` standalone course still lets it auto-match later, while
            // toggling an `"exact"` course preserves `"exact"`). Any explicit `course_id` change
            // — including unlinking `Some(cid) -> None` — pins `match_confidence = 'manual'` so
            // automatic reconciliation never overrides the user's explicit choice.
            let confidence = if course_id == existing_course_id {
                existing_confidence
            } else {
                "manual".to_string()
            };
            tx.execute(
                "UPDATE external_course_links
                 SET course_id = ?2,
                     sync_enabled = ?3,
                     match_confidence = ?4
                 WHERE id = ?1",
                params![link_id, course_id, i64::from(sync_enabled), confidence],
            )?;
            tx.query_row(
                "SELECT id, course_id, external_account_id, platform, external_course_id,
                        external_code, external_name, external_term, match_confidence,
                        sync_enabled, last_synced_at
                 FROM external_course_links WHERE id = ?1",
                params![link_id],
                row_to_external_course_link,
            )
            .map_err(LockerError::from)
        })
    }

    pub fn mark_external_course_link_synced(
        &self,
        link_id: &str,
        synced_at: &str,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE external_course_links SET last_synced_at = ?2 WHERE id = ?1",
                params![link_id, synced_at],
            )?;
            Ok(())
        })
    }

    pub fn get_external_course_link(
        &self,
        link_id: &str,
    ) -> LockerResult<Option<ExternalCourseLink>> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, course_id, external_account_id, platform, external_course_id,
                        external_code, external_name, external_term, match_confidence,
                        sync_enabled, last_synced_at
                 FROM external_course_links WHERE id = ?1",
                params![link_id],
                row_to_external_course_link,
            )
            .optional()
            .map_err(LockerError::from)
        })
    }

    /// Lists all unmatched `external_course_links` eligible for automatic reconciliation
    /// (`course_id IS NULL` and `match_confidence != 'manual'`).
    pub fn list_unmatched_auto_external_course_links(
        &self,
    ) -> LockerResult<Vec<ExternalCourseLink>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, external_account_id, platform, external_course_id,
                        external_code, external_name, external_term, match_confidence,
                        sync_enabled, last_synced_at
                 FROM external_course_links
                 WHERE course_id IS NULL AND match_confidence != 'manual'
                 ORDER BY external_name ASC, id ASC",
            )?;
            let rows = stmt.query_map([], row_to_external_course_link)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    /// Atomically links an unmatched non-manual `external_course_links` row to a Canvas `course_id`.
    /// Never overwrites rows with `match_confidence = 'manual'` or an existing `course_id`.
    pub fn auto_match_external_course_link(
        &self,
        link_id: &str,
        course_id: i64,
        match_confidence: &str,
    ) -> LockerResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE external_course_links
                 SET course_id = ?2,
                     match_confidence = ?3,
                     sync_enabled = 1
                 WHERE id = ?1 AND course_id IS NULL AND match_confidence != 'manual'",
                params![link_id, course_id, match_confidence],
            )?;
            Ok(changed > 0)
        })
    }

    /// Lists all `external_submissions` (with their files) belonging to `course_id` or attached
    /// to an `external_course_link` now linked to `course_id`.
    pub fn list_external_submissions_for_reconciliation(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<ReconcileExternalSubmissionRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT es.id, es.course_id, es.assignment_id, es.external_course_link_id,
                        es.platform, es.external_assignment_id, es.external_submission_id,
                        es.title, es.source_url, es.feedback_md_path
                 FROM external_submissions es
                 LEFT JOIN external_course_links ecl ON ecl.id = es.external_course_link_id
                 WHERE es.course_id = ?1 OR ecl.course_id = ?1
                 ORDER BY es.id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |r| {
                Ok(ReconcileExternalSubmissionRecord {
                    id: r.get(0)?,
                    course_id: r.get(1)?,
                    assignment_id: r.get(2)?,
                    external_course_link_id: r.get(3)?,
                    platform: r.get(4)?,
                    external_assignment_id: r.get(5)?,
                    external_submission_id: r.get(6)?,
                    title: r.get(7)?,
                    source_url: r.get(8)?,
                    feedback_md_path: r.get(9)?,
                    files: Vec::new(),
                })
            })?;

            let mut out = Vec::new();
            for row in rows {
                let mut sub = row?;
                let mut fstmt = conn.prepare(
                    "SELECT id, external_submission_id, course_id, file_role,
                            display_name, filename, content_type, local_path
                     FROM external_submission_files
                     WHERE external_submission_id = ?1
                     ORDER BY id ASC",
                )?;
                let frows = fstmt.query_map(params![sub.id], |fr| {
                    Ok(ReconcileExternalSubmissionFileRecord {
                        id: fr.get(0)?,
                        external_submission_id: fr.get(1)?,
                        course_id: fr.get(2)?,
                        file_role: fr.get(3)?,
                        display_name: fr.get(4)?,
                        filename: fr.get(5)?,
                        content_type: fr.get(6)?,
                        local_path: fr.get(7)?,
                    })
                })?;
                for fr in frows {
                    sub.files.push(fr?);
                }
                out.push(sub);
            }
            Ok(out)
        })
    }

    /// Backfills `course_id`, optional matched `assignment_id`, and optional relocated
    /// `feedback_md_path` on an `external_submissions` row and its `external_submission_files`.
    pub fn update_external_submission_reconciliation(
        &self,
        submission_id: &str,
        course_id: i64,
        assignment_id: Option<i64>,
        feedback_md_path: Option<&str>,
    ) -> LockerResult<()> {
        self.with_tx(|tx| {
            tx.execute(
                "UPDATE external_submissions
                 SET course_id = ?2,
                     assignment_id = COALESCE(?3, assignment_id),
                     feedback_md_path = COALESCE(?4, feedback_md_path)
                 WHERE id = ?1",
                params![submission_id, course_id, assignment_id, feedback_md_path],
            )?;
            tx.execute(
                "UPDATE external_submission_files
                 SET course_id = ?2
                 WHERE external_submission_id = ?1",
                params![submission_id, course_id],
            )?;
            Ok(())
        })
    }

    /// Updates `course_id` and relocated `local_path` on a single `external_submission_files` row.
    pub fn update_external_submission_file_reconciliation(
        &self,
        file_id: &str,
        course_id: i64,
        local_path: &str,
    ) -> LockerResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE external_submission_files
                 SET course_id = ?2,
                     local_path = ?3
                 WHERE id = ?1",
                params![file_id, course_id, local_path],
            )?;
            Ok(())
        })
    }
}

fn parse_region_from_metadata(metadata_json: Option<&str>) -> Option<String> {
    let raw = metadata_json?.trim();
    if raw.is_empty() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    val.get("region")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn row_to_external_account(r: &Row<'_>) -> rusqlite::Result<ExternalAccount> {
    let metadata_json: Option<String> = r.get(8)?;
    let region = parse_region_from_metadata(metadata_json.as_deref());
    Ok(ExternalAccount {
        id: r.get(0)?,
        platform: r.get(1)?,
        base_url: r.get(2)?,
        display_name: r.get(3)?,
        auth_method: r.get(4)?,
        external_user_id: r.get(5)?,
        user_name: r.get(6)?,
        user_email: r.get(7)?,
        region,
        is_disconnected: r.get::<_, i64>(9)? != 0,
        session_expired: r.get::<_, i64>(10)? != 0,
        last_verified_at: r.get(11)?,
        created_at: r.get(12)?,
        linked_courses_count: r.get::<_, i64>(13)?.max(0) as u64,
    })
}

fn get_external_account_with_conn(
    conn: &Connection,
    account_id: &str,
) -> LockerResult<Option<ExternalAccount>> {
    let row = conn
        .query_row(
            "SELECT ea.id, ea.platform, ea.base_url, ea.display_name, ea.auth_method,
                    ea.external_user_id, ea.user_name, ea.user_email, ea.metadata_json,
                    ea.is_disconnected, ea.session_expired, ea.last_verified_at, ea.created_at,
                    (SELECT COUNT(*) FROM external_course_links ecl
                     WHERE ecl.external_account_id = ea.id AND ecl.course_id IS NOT NULL) AS linked_count
             FROM external_accounts ea
             WHERE ea.id = ?1",
            params![account_id],
            row_to_external_account,
        )
        .optional()?;
    Ok(row)
}

fn row_to_external_course_link(r: &Row<'_>) -> rusqlite::Result<ExternalCourseLink> {
    Ok(ExternalCourseLink {
        id: r.get(0)?,
        course_id: r.get(1)?,
        external_account_id: r.get(2)?,
        platform: r.get(3)?,
        external_course_id: r.get(4)?,
        external_code: r.get(5)?,
        external_name: r.get(6)?,
        external_term: r.get(7)?,
        match_confidence: r.get(8)?,
        sync_enabled: r.get::<_, i64>(9)? != 0,
        last_synced_at: r.get(10)?,
    })
}

fn list_external_submissions_for_course_with_conn(
    conn: &Connection,
    course_id: i64,
) -> LockerResult<Vec<ExternalSubmissionDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, course_id, assignment_id, platform, external_assignment_id,
                external_submission_id, title, source_url, status, score, max_score,
                submitted_at, rubric_json, autograder_json, regrades_json, feedback_md_path
         FROM external_submissions
         WHERE course_id = ?1
         ORDER BY COALESCE(submitted_at, synced_at) DESC, id ASC",
    )?;
    let rows = stmt.query_map(params![course_id], |r| {
        Ok(ExternalSubmissionDto {
            id: r.get(0)?,
            course_id: r.get(1)?,
            assignment_id: r.get(2)?,
            platform: r.get(3)?,
            external_assignment_id: r.get(4)?,
            external_submission_id: r.get(5)?,
            title: r.get(6)?,
            source_url: r.get(7)?,
            status: r.get(8)?,
            score: r.get(9)?,
            max_score: r.get(10)?,
            submitted_at: r.get(11)?,
            rubric_json: r.get(12)?,
            autograder_json: r.get(13)?,
            regrades_json: r.get(14)?,
            feedback_md_path: r.get(15)?,
            files: Vec::new(),
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        let mut sub = r?;
        let mut fstmt = conn.prepare(
            "SELECT id, external_submission_id, file_role, display_name, filename,
                    content_type, size_bytes, local_path, download_status
             FROM external_submission_files
             WHERE external_submission_id = ?1
             ORDER BY id ASC",
        )?;
        let frows = fstmt.query_map(params![sub.id], |fr| {
            let local_path: Option<String> = fr.get(7)?;
            let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
            Ok(ExternalSubmissionFileDto {
                id: fr.get(0)?,
                external_submission_id: fr.get(1)?,
                file_role: fr.get(2)?,
                display_name: fr.get(3)?,
                filename: fr.get(4)?,
                content_type: fr.get(5)?,
                size_bytes: fr.get(6)?,
                local_path,
                asset_url,
                download_status: fr.get(8)?,
            })
        })?;
        for fr in frows {
            sub.files.push(fr?);
        }
        out.push(sub);
    }
    Ok(out)
}

// ============================================================================
// Private Connection Helpers
// ============================================================================

fn list_comment_attachments_for_assignment_with_conn(
    conn: &Connection,
    assignment_id: i64,
) -> LockerResult<Vec<SubmissionCommentAttachmentDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, comment_id, display_name, filename, content_type, size_bytes,
                local_path, download_status, error_message
         FROM submission_comment_attachments
         WHERE assignment_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(params![assignment_id], |r| {
        let local_path: Option<String> = r.get(6)?;
        let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
        Ok(SubmissionCommentAttachmentDto {
            id: r.get(0)?,
            comment_id: r.get(1)?,
            display_name: r.get(2)?,
            filename: r.get(3)?,
            content_type: r.get(4)?,
            size_bytes: r.get(5)?,
            local_path,
            asset_url,
            download_status: r.get(7)?,
            error_message: r.get(8)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn list_comment_attachments_for_comment_with_conn(
    conn: &Connection,
    comment_id: i64,
) -> LockerResult<Vec<SubmissionCommentAttachmentDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, comment_id, display_name, filename, content_type, size_bytes,
                local_path, download_status, error_message
         FROM submission_comment_attachments
         WHERE comment_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(params![comment_id], |r| {
        let local_path: Option<String> = r.get(6)?;
        let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
        Ok(SubmissionCommentAttachmentDto {
            id: r.get(0)?,
            comment_id: r.get(1)?,
            display_name: r.get(2)?,
            filename: r.get(3)?,
            content_type: r.get(4)?,
            size_bytes: r.get(5)?,
            local_path,
            asset_url,
            download_status: r.get(7)?,
            error_message: r.get(8)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn list_external_submissions_for_assignment_with_conn(
    conn: &Connection,
    assignment_id: i64,
) -> LockerResult<Vec<ExternalSubmissionDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, course_id, assignment_id, platform, external_assignment_id,
                external_submission_id, title, source_url, status, score, max_score,
                submitted_at, rubric_json, autograder_json, regrades_json, feedback_md_path
         FROM external_submissions
         WHERE assignment_id = ?1
         ORDER BY COALESCE(submitted_at, synced_at) DESC, id ASC",
    )?;
    let rows = stmt.query_map(params![assignment_id], |r| {
        Ok(ExternalSubmissionDto {
            id: r.get(0)?,
            course_id: r.get(1)?,
            assignment_id: r.get(2)?,
            platform: r.get(3)?,
            external_assignment_id: r.get(4)?,
            external_submission_id: r.get(5)?,
            title: r.get(6)?,
            source_url: r.get(7)?,
            status: r.get(8)?,
            score: r.get(9)?,
            max_score: r.get(10)?,
            submitted_at: r.get(11)?,
            rubric_json: r.get(12)?,
            autograder_json: r.get(13)?,
            regrades_json: r.get(14)?,
            feedback_md_path: r.get(15)?,
            files: Vec::new(),
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        let mut sub = r?;
        let mut fstmt = conn.prepare(
            "SELECT id, external_submission_id, file_role, display_name, filename,
                    content_type, size_bytes, local_path, download_status
             FROM external_submission_files
             WHERE external_submission_id = ?1
             ORDER BY id ASC",
        )?;
        let frows = fstmt.query_map(params![sub.id], |fr| {
            let local_path: Option<String> = fr.get(7)?;
            let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
            Ok(ExternalSubmissionFileDto {
                id: fr.get(0)?,
                external_submission_id: fr.get(1)?,
                file_role: fr.get(2)?,
                display_name: fr.get(3)?,
                filename: fr.get(4)?,
                content_type: fr.get(5)?,
                size_bytes: fr.get(6)?,
                local_path,
                asset_url,
                download_status: fr.get(8)?,
            })
        })?;
        for fr in frows {
            sub.files.push(fr?);
        }
        out.push(sub);
    }
    Ok(out)
}

fn list_submission_attachments_with_conn(
    conn: &Connection,
    submission_id: i64,
) -> LockerResult<Vec<SubmissionAttachmentRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, submission_id, assignment_id, course_id, display_name, filename,
                content_type, size_bytes, source_url, local_path, sha256,
                download_status, error_message
         FROM submission_attachments
         WHERE submission_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(params![submission_id], row_to_submission_attachment_record)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn list_submission_comments_with_conn(
    conn: &Connection,
    submission_id: i64,
) -> LockerResult<Vec<SubmissionCommentDto>> {
    let mut stmt = conn.prepare(
        "SELECT id, submission_id, author_name, author_id, created_at, comment_text
         FROM submission_comments
         WHERE submission_id = ?1
         ORDER BY COALESCE(created_at, '') ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![submission_id], |row| {
        Ok(SubmissionCommentDto {
            id: row.get(0)?,
            submission_id: row.get(1)?,
            author_name: row.get(2)?,
            author_id: row.get(3)?,
            created_at: row.get(4)?,
            comment_text: row.get(5)?,
            attachments: Vec::new(),
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        let mut comment = row?;
        comment.attachments = list_comment_attachments_for_comment_with_conn(conn, comment.id)?;
        out.push(comment);
    }
    Ok(out)
}

fn resolve_source_title(
    conn: &Connection,
    source_kind: &str,
    source_id: &str,
) -> LockerResult<Option<String>> {
    match source_kind {
        "page" => Ok(conn
            .query_row(
                "SELECT title FROM pages WHERE id = ?1",
                params![source_id],
                |r| r.get(0),
            )
            .optional()?),
        "assignment" => {
            if let Ok(id) = source_id.parse::<i64>() {
                Ok(conn
                    .query_row(
                        "SELECT name FROM assignments WHERE id = ?1",
                        params![id],
                        |r| r.get(0),
                    )
                    .optional()?)
            } else {
                Ok(None)
            }
        }
        "post" => {
            if let Ok(id) = source_id.parse::<i64>() {
                Ok(conn
                    .query_row("SELECT title FROM posts WHERE id = ?1", params![id], |r| {
                        r.get(0)
                    })
                    .optional()?)
            } else {
                Ok(None)
            }
        }
        "syllabus" => {
            if let Ok(id) = source_id.parse::<i64>() {
                Ok(conn
                    .query_row(
                        "SELECT course_code || ' Syllabus' FROM courses WHERE id = ?1",
                        params![id],
                        |r| r.get(0),
                    )
                    .optional()?)
            } else {
                Ok(Some("Syllabus".to_string()))
            }
        }
        "module_item" => {
            if let Ok(id) = source_id.parse::<i64>() {
                Ok(conn
                    .query_row(
                        "SELECT title FROM module_items WHERE id = ?1",
                        params![id],
                        |r| r.get(0),
                    )
                    .optional()?)
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

fn apply_library_filter_and_sort(items: &mut Vec<LibraryItem>, filter: Option<&LibraryFilter>) {
    if let Some(f) = filter {
        if let Some(cat) = f.category {
            if cat != LibraryItemCategory::All {
                items.retain(|i| i.category == cat);
            }
        }
        if let Some(ref q) = f.query {
            let needle = q.trim().to_ascii_lowercase();
            if !needle.is_empty() {
                items.retain(|i| {
                    i.title.to_ascii_lowercase().contains(&needle)
                        || i.filename
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&needle)
                        || i.domain
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&needle)
                        || i.original_url
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&needle)
                });
            }
        }
    }

    let sort_by = filter
        .and_then(|f| f.sort_by)
        .unwrap_or(LibrarySortBy::Name);
    let sort_desc = filter.and_then(|f| f.sort_desc).unwrap_or(false);

    items.sort_by(|a, b| match sort_by {
        LibrarySortBy::Name => {
            let ord = a
                .title
                .to_ascii_lowercase()
                .cmp(&b.title.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id));
            if sort_desc {
                ord.reverse()
            } else {
                ord
            }
        }
        LibrarySortBy::Date => {
            let a_date = a.updated_at.as_deref().filter(|s| !s.is_empty());
            let b_date = b.updated_at.as_deref().filter(|s| !s.is_empty());
            let primary = match (a_date, b_date) {
                (Some(ad), Some(bd)) => {
                    let cmp = ad.cmp(bd);
                    if sort_desc {
                        cmp.reverse()
                    } else {
                        cmp
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            primary
                .then_with(|| {
                    a.title
                        .to_ascii_lowercase()
                        .cmp(&b.title.to_ascii_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        }
        LibrarySortBy::Size => {
            let primary = match (a.size_bytes, b.size_bytes) {
                (Some(asize), Some(bsize)) => {
                    let cmp = asize.cmp(&bsize);
                    if sort_desc {
                        cmp.reverse()
                    } else {
                        cmp
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            primary
                .then_with(|| {
                    a.title
                        .to_ascii_lowercase()
                        .cmp(&b.title.to_ascii_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        }
    });
}

struct PrimaryExternalSubmissionSummary {
    id: String,
    external_course_link_id: Option<String>,
    platform: String,
    status: Option<String>,
    score: Option<f64>,
    max_score: Option<f64>,
    source_url: Option<String>,
}

fn fetch_primary_assignment_external_submission_with_conn(
    conn: &Connection,
    assignment_id: i64,
) -> rusqlite::Result<Option<PrimaryExternalSubmissionSummary>> {
    conn.query_row(
        "SELECT id, external_course_link_id, platform, status, score, max_score, source_url
         FROM external_submissions
         WHERE assignment_id = ?1
         ORDER BY CASE WHEN score IS NOT NULL THEN 0 ELSE 1 END ASC,
                  CASE WHEN platform != 'manual_local' THEN 0 ELSE 1 END ASC,
                  COALESCE(submitted_at, synced_at, '') DESC,
                  id ASC
         LIMIT 1",
        params![assignment_id],
        |row| {
            Ok(PrimaryExternalSubmissionSummary {
                id: row.get(0)?,
                external_course_link_id: row.get(1)?,
                platform: row.get(2)?,
                status: row.get(3)?,
                score: row.get(4)?,
                max_score: row.get(5)?,
                source_url: row.get(6)?,
            })
        },
    )
    .optional()
}

fn list_assignment_external_submission_files_with_conn(
    conn: &Connection,
    assignment_id: i64,
    submission_id: i64,
    course_id: i64,
) -> rusqlite::Result<Vec<SubmissionAttachmentDto>> {
    let mut fstmt = conn.prepare(
        "SELECT esf.id, esf.display_name, esf.filename, esf.content_type, esf.size_bytes,
                esf.source_url, esf.local_path, esf.download_status, esf.error_message
         FROM external_submission_files esf
         JOIN external_submissions es ON es.id = esf.external_submission_id
         WHERE es.assignment_id = ?1
         ORDER BY esf.id ASC",
    )?;
    let rows = fstmt.query_map(params![assignment_id], |fr| {
        let fid: String = fr.get(0)?;
        let local_path: Option<String> = fr.get(6)?;
        let asset_url = local_path.as_deref().map(asset_url_for_relative_path);
        Ok(SubmissionAttachmentDto {
            id: synthetic_negative_id(&format!("ext_file:{fid}")),
            submission_id,
            assignment_id,
            course_id,
            display_name: fr.get(1)?,
            filename: fr.get(2)?,
            content_type: fr.get(3)?,
            size_bytes: fr.get(4)?,
            source_url: fr.get(5)?,
            local_path,
            asset_url,
            download_status: fr.get(7)?,
            error_message: fr.get(8)?,
        })
    })?;
    rows.collect()
}

fn normalize_external_workflow_state(status: Option<&str>, score: Option<f64>) -> Option<String> {
    let raw = status.map(str::trim).filter(|s| !s.is_empty());
    match raw.map(str::to_ascii_lowercase).as_deref() {
        Some("graded") => Some("graded".to_string()),
        Some("pending_review") => Some("pending_review".to_string()),
        Some("submitted") => Some(if score.is_some() {
            "graded".to_string()
        } else {
            "submitted".to_string()
        }),
        _ => Some(if score.is_some() {
            "graded".to_string()
        } else {
            "submitted".to_string()
        }),
    }
}

fn terms_match_canonically(a: &str, b: &str) -> bool {
    let a_trim = a.trim();
    let b_trim = b.trim();
    if a_trim.eq_ignore_ascii_case(b_trim) {
        return true;
    }
    match (
        crate::connectors::matcher::normalize_term(a_trim),
        crate::connectors::matcher::normalize_term(b_trim),
    ) {
        (Some(na), Some(nb)) => na == nb,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{RubricRating, VaultSettingsPatch};
    use tempfile::TempDir;

    fn seed_institution_and_course(db: &Database) -> (String, i64) {
        let inst_id = deterministic_institution_id("https://canvas.university.edu");
        db.upsert_institution(&UpsertInstitution {
            id: inst_id.clone(),
            base_url: "https://canvas.university.edu".into(),
            display_name: "State University".into(),
            auth_method: AuthMethod::SsoCookie,
            canvas_user_id: Some(42),
            user_name: Some("Alex Student".into()),
            user_email: Some("alex@university.edu".into()),
            user_avatar_url: None,
            last_verified_at: Some("2026-11-28T20:00:00Z".into()),
        })
        .expect("upsert institution");

        db.upsert_course(&UpsertCourse {
            id: 101,
            institution_id: inst_id.clone(),
            course_code: "CS 101".into(),
            name: "Intro to Systems".into(),
            term_id: Some(1),
            term_name: "2025 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: Some("2025-09-01T00:00:00Z".into()),
            end_at: Some("2025-12-15T00:00:00Z".into()),
            instructor_names: vec!["Prof. Ada Lovelace".into()],
            syllabus_html: Some("<p>Welcome to Systems!</p>".into()),
            syllabus_md_path: Some("2025 Fall/CS 101 - Intro to Systems/Syllabus.md".into()),
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: Some("2026-11-28T22:00:00Z".into()),
            raw_json: None,
        })
        .expect("upsert course");

        (inst_id, 101)
    }

    #[test]
    fn database_open_and_in_memory_pragmas_and_persistence() {
        let tmp = TempDir::new().expect("temp dir");
        let db = Database::open(tmp.path()).expect("open file db");

        assert!(tmp.path().join(".locker/locker.db").is_file());

        db.with_conn(|conn| {
            let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
            let busy: i64 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
            let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
            assert_eq!(fk, 1);
            assert_eq!(busy, 5000);
            assert_eq!(mode.to_ascii_lowercase(), "wal");
            Ok(())
        })
        .expect("verify pragmas");

        // In-memory DB persists across pool checkouts
        let mem = Database::open_in_memory().expect("open in-memory db");
        let (inst_id, _) = seed_institution_and_course(&mem);
        let active = mem
            .get_active_institution()
            .expect("get active")
            .expect("institution exists");
        assert_eq!(active.id, inst_id);
        assert_eq!(active.display_name, "State University");
    }

    #[test]
    fn asset_url_encoding_is_deterministic() {
        let url = asset_url_for_relative_path("2025 Fall/CS 101/Notes #1 (Final)%20.pdf");
        assert_eq!(
            url,
            format!(
                "{}/2025%20Fall/CS%20101/Notes%20%231%20%28Final%29%2520.pdf",
                crate::db::LOCKER_ASSET_ORIGIN
            )
        );
    }

    #[test]
    fn full_repository_crud_and_dto_queries() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let (inst_id, cid) = seed_institution_and_course(&db);

        // Vault settings defaults & patching
        let defaults = db.get_vault_settings().expect("default settings");
        assert_eq!(defaults.layout_preset, LayoutPreset::TermCourseCategory);
        assert_eq!(defaults.max_external_file_mb, 100);
        assert_eq!(defaults.term_display_style, TermDisplayStyle::SeasonYear);
        assert!(!defaults.save_html_on_disk);

        let updated = db
            .update_vault_settings(&VaultSettingsPatch {
                layout_preset: Some(LayoutPreset::CourseModule),
                max_external_file_mb: Some(250),
                theme: Some(ThemePreference::Dark),
                term_display_style: Some(TermDisplayStyle::ShortCode),
                onboarding_completed: Some(true),
                ..Default::default()
            })
            .expect("update settings");
        assert_eq!(updated.layout_preset, LayoutPreset::CourseModule);
        assert_eq!(
            updated.layout_template,
            LayoutPreset::CourseModule.default_template()
        );
        assert_eq!(updated.max_external_file_mb, 250);
        assert_eq!(updated.theme, ThemePreference::Dark);
        assert_eq!(updated.term_display_style, TermDisplayStyle::ShortCode);
        assert!(updated.onboarding_completed);

        // Pages + Linked Resources + Files + Content References
        db.upsert_page(&UpsertPage {
            id: format!("{cid}:week-4-readings"),
            course_id: cid,
            canvas_page_id: Some(7001),
            slug: "week-4-readings".into(),
            title: "Week 4 Readings".into(),
            html_url: Some(
                "https://canvas.university.edu/courses/101/pages/week-4-readings".into(),
            ),
            updated_at: Some("2025-10-01T12:00:00Z".into()),
            local_md_path: Some(
                "2025 Fall/CS 101 - Intro to Systems/Modules/01 - Memory/Week 4 Readings.md".into(),
            ),
            snapshot_path: Some(".locker/snapshots/pages/101/week-4-readings.html".into()),
            body_markdown: Some("# Week 4 Readings\nRead the papers below.".into()),
            is_front_page: false,
        })
        .expect("upsert page");

        db.upsert_file(&UpsertFile {
            id: 5001,
            course_id: cid,
            folder_path: Some("course files/Lectures".into()),
            display_name: "Lecture 04 Slides.pdf".into(),
            filename: "Lecture 04 Slides.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 1_234_567,
            source_url: Some(
                "https://canvas.university.edu/courses/101/files/5001/download".into(),
            ),
            canvas_updated_at: Some("2025-10-01T10:00:00Z".into()),
            discovered_via: "files_api".into(),
            local_path: None,
            sha256: None,
            download_status: "pending".into(),
            error_message: None,
        })
        .expect("upsert file");

        assert_eq!(db.list_pending_files(cid).unwrap().len(), 1);
        db.update_file_download(
            5001,
            Some("2025 Fall/CS 101 - Intro to Systems/Files/Lecture 04 Slides.pdf"),
            Some("deadbeef"),
            "downloaded",
            None,
        )
        .expect("mark file downloaded");
        assert_eq!(db.list_pending_files(cid).unwrap().len(), 0);
        db.mark_file_indexed(5001, true).expect("mark indexed");
        assert!(db.get_file(5001).unwrap().unwrap().extracted_text_indexed);

        let lr_pdf_id =
            deterministic_linked_resource_id(cid, "https://arxiv.org/pdf/1706.03762.pdf");
        db.upsert_linked_resource(&UpsertLinkedResource {
            id: lr_pdf_id.clone(),
            course_id: cid,
            original_url: "https://arxiv.org/pdf/1706.03762.pdf".into(),
            final_url: Some("https://arxiv.org/pdf/1706.03762.pdf".into()),
            title: Some("Attention Is All You Need".into()),
            anchor_text: Some("Attention Paper".into()),
            tier: LinkedResourceTier::ExternalFile,
            status: LinkedResourceStatus::Downloaded,
            content_type: Some("application/pdf".into()),
            size_bytes: Some(2_200_000),
            local_path: Some("2025 Fall/CS 101 - Intro to Systems/Readings/attention.pdf".into()),
            snapshot_path: None,
            reading_time_min: None,
            http_status: Some(200),
            error_message: None,
            fetched_at: Some("2025-10-01T13:00:00Z".into()),
        })
        .expect("upsert external pdf");

        let lr_gated_id =
            deterministic_linked_resource_id(cid, "https://journal.example.org/locked");
        db.upsert_linked_resource(&UpsertLinkedResource {
            id: lr_gated_id.clone(),
            course_id: cid,
            original_url: "https://journal.example.org/locked".into(),
            final_url: None,
            title: Some("Locked Journal Article".into()),
            anchor_text: Some("Locked Article".into()),
            tier: LinkedResourceTier::Bookmark,
            status: LinkedResourceStatus::AuthRequired,
            content_type: None,
            size_bytes: None,
            local_path: None,
            snapshot_path: None,
            reading_time_min: None,
            http_status: Some(403),
            error_message: Some("Sign-in required".into()),
            fetched_at: Some("2025-10-01T13:05:00Z".into()),
        })
        .expect("upsert gated bookmark");

        db.upsert_content_reference(&UpsertContentReference {
            course_id: cid,
            source_kind: "page".into(),
            source_id: format!("{cid}:week-4-readings"),
            target_kind: "linked_resource".into(),
            target_id: lr_pdf_id.clone(),
            link_label: Some("Attention Paper".into()),
        })
        .expect("ref lr");

        db.upsert_content_reference(&UpsertContentReference {
            course_id: cid,
            source_kind: "page".into(),
            source_id: format!("{cid}:week-4-readings"),
            target_kind: "canvas_file".into(),
            target_id: "5001".into(),
            link_label: Some("Slides".into()),
        })
        .expect("ref file");

        // Modules & Module Items
        db.replace_course_modules(
            cid,
            &[UpsertModule {
                id: 3001,
                course_id: cid,
                name: "Memory & Pointers".into(),
                position: 1,
                published: true,
            }],
            &[
                UpsertModuleItem {
                    id: 3101,
                    module_id: 3001,
                    course_id: cid,
                    title: "Week 4 Readings".into(),
                    item_type: "Page".into(),
                    position: 1,
                    indent: 0,
                    content_id: None,
                    page_url: Some("week-4-readings".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 3102,
                    module_id: 3001,
                    course_id: cid,
                    title: "Lecture 04 Slides.pdf".into(),
                    item_type: "File".into(),
                    position: 2,
                    indent: 1,
                    content_id: Some(5001),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
            ],
        )
        .expect("replace modules");

        let mods = db.get_course_modules(cid).expect("get modules");
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].items.len(), 2);
        assert_eq!(
            mods[0].items[0].page_id.as_deref(),
            Some("101:week-4-readings")
        );
        assert_eq!(mods[0].items[1].local_status.as_deref(), Some("downloaded"));
        assert!(mods[0].items[1].asset_url.is_some());

        // Page detail hydrates referenced resources & files
        let page_detail = db
            .get_page_detail("101:week-4-readings")
            .expect("page detail")
            .expect("exists");
        assert_eq!(page_detail.referenced_resources.len(), 1);
        assert_eq!(page_detail.referenced_files.len(), 1);
        assert!(page_detail.snapshot_asset_url.is_some());

        // Linked resource detail backlinks + manual attachment upgrade
        let lr_detail = db
            .get_linked_resource_detail(&lr_pdf_id)
            .expect("lr detail")
            .expect("exists");
        assert_eq!(lr_detail.referenced_by.len(), 1);
        assert_eq!(lr_detail.referenced_by[0].title, "Week 4 Readings");

        let upgraded = db
            .upgrade_linked_resource_manual_attachment(
                &lr_gated_id,
                "2025 Fall/CS 101 - Intro to Systems/Readings/locked.pdf",
                "application/pdf",
                42_000,
                Some("Locked Journal Article (PDF)"),
            )
            .expect("upgrade manual attachment");
        assert_eq!(upgraded.status, LinkedResourceStatus::ManualAttached);
        assert_eq!(upgraded.tier, LinkedResourceTier::ExternalFile);
        assert!(upgraded.asset_url.is_some());

        // Course library filtering
        let pdfs = db
            .list_course_library(
                cid,
                Some(&LibraryFilter {
                    category: Some(LibraryItemCategory::Pdfs),
                    ..Default::default()
                }),
            )
            .expect("filter pdfs");
        assert_eq!(pdfs.len(), 3);

        // Assignments + Submissions + Rubric Assessment Overlay + Attachments + Comments
        let rubric = vec![RubricCriterion {
            id: "crit_1".into(),
            description: "Correctness".into(),
            long_description: Some("All allocator tests pass".into()),
            points: 50.0,
            ratings: vec![RubricRating {
                id: "rat_full".into(),
                description: "Full Marks".into(),
                long_description: None,
                points: 50.0,
            }],
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        }];
        db.upsert_assignment(&UpsertAssignment {
            id: 6001,
            course_id: cid,
            name: "HW 01 - Custom Allocator".into(),
            html_url: None,
            due_at: Some("2025-10-10T23:59:00Z".into()),
            points_possible: Some(50.0),
            submission_types: vec!["online_upload".into()],
            rubric_json: Some(serde_json::to_string(&rubric).unwrap()),
            updated_at: Some("2025-10-02T00:00:00Z".into()),
            local_md_path: Some("2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/Assignment.md".into()),
            snapshot_path: None,
            description_md: Some("Implement malloc and free.".into()),
        })
        .expect("upsert assignment");

        db.upsert_submission(&UpsertSubmission {
            id: 6101,
            assignment_id: 6001,
            course_id: cid,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_upload".into()),
            submitted_at: Some("2025-10-09T18:00:00Z".into()),
            graded_at: Some("2025-10-12T10:00:00Z".into()),
            score: Some(48.0),
            grade: Some("A".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: Some(
                r#"{"crit_1":{"points":48.0,"rating_id":"rat_full","comments":"Clean coalescing!"}}"#
                    .into(),
            ),
            feedback_md_path: Some("2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/My Submission/Feedback.md".into()),
        })
        .expect("upsert submission");

        db.upsert_submission_attachment(&UpsertSubmissionAttachment {
            id: 6201,
            submission_id: 6101,
            assignment_id: 6001,
            course_id: cid,
            display_name: "allocator.c".into(),
            filename: "allocator.c".into(),
            content_type: "text/x-c".into(),
            size_bytes: 4096,
            source_url: None,
            local_path: Some("2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/My Submission/allocator.c".into()),
            sha256: Some("abc".into()),
            download_status: "downloaded".into(),
            error_message: None,
        })
        .expect("upsert attachment");

        db.replace_submission_comments(
            6101,
            &[UpsertSubmissionComment {
                id: 6301,
                submission_id: 6101,
                author_name: "TA Grace".into(),
                author_id: Some(99),
                created_at: Some("2025-10-12T10:05:00Z".into()),
                comment_text: "Great work on boundary tags!".into(),
            }],
        )
        .expect("replace comments");

        let detail = db
            .get_assignment_detail(6001)
            .expect("assignment detail")
            .expect("exists");
        assert_eq!(detail.rubric[0].earned_points, Some(48.0));
        assert_eq!(
            detail.rubric[0].earned_rating_id.as_deref(),
            Some("rat_full")
        );
        assert_eq!(
            detail.rubric[0].comments.as_deref(),
            Some("Clean coalescing!")
        );
        let sub = detail.submission.expect("submission present");
        assert_eq!(sub.attachments.len(), 1);
        assert_eq!(sub.comments.len(), 1);

        let my_work_c = db
            .get_global_my_work(Some(&MyWorkFilter {
                file_extension: Some(".c".into()),
                grade_status: Some("graded".into()),
                ..Default::default()
            }))
            .expect("global my work");
        assert_eq!(my_work_c.len(), 1);
        assert_eq!(my_work_c[0].assignment_name, "HW 01 - Custom Allocator");

        // Posts & Replies with instructor detection
        db.upsert_post(&UpsertPost {
            id: 8001,
            course_id: cid,
            post_type: PostType::Announcement,
            title: "Welcome to CS 101".into(),
            author_name: Some("Prof. Ada Lovelace".into()),
            posted_at: Some("2025-09-02T09:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Welcome everyone! Read the syllabus carefully.".into()),
            local_md_path: Some("2025 Fall/CS 101 - Intro to Systems/Posts/Announcements/2025-09-02 - Welcome to CS 101.md".into()),
            snapshot_path: None,
            reply_count: 0,
        })
        .expect("upsert post");

        db.replace_post_replies(
            8001,
            &[
                UpsertPostReply {
                    id: 8101,
                    post_id: 8001,
                    parent_reply_id: None,
                    author_name: Some("Alex Student".into()),
                    created_at: Some("2025-09-02T10:00:00Z".into()),
                    message_md: "Excited for class!".into(),
                },
                UpsertPostReply {
                    id: 8102,
                    post_id: 8001,
                    parent_reply_id: Some(8101),
                    author_name: Some("Prof. Ada Lovelace".into()),
                    created_at: Some("2025-09-02T10:30:00Z".into()),
                    message_md: "Welcome Alex!".into(),
                },
            ],
        )
        .expect("replace replies");

        let post_detail = db
            .get_post_detail(8001)
            .expect("post detail")
            .expect("exists");
        assert_eq!(post_detail.replies.len(), 2);
        assert!(!post_detail.replies[0].is_instructor);
        assert!(post_detail.replies[1].is_instructor);

        // Sync runs & checkpoints
        db.create_sync_run("run-1", 1).expect("create sync run");
        db.update_sync_run(&SyncRunUpdate {
            id: "run-1".into(),
            status: Some(SyncRunStatus::Completed),
            courses_done: Some(1),
            files_downloaded: Some(2),
            finished_at: Some("2026-11-28T22:05:00Z".into()),
            warnings: Some(vec!["Files tab restricted on PHIL 204".into()]),
            ..Default::default()
        })
        .expect("update sync run");
        let latest = db.get_latest_sync_run().expect("latest").expect("exists");
        assert_eq!(latest.status, SyncRunStatus::Completed);
        assert_eq!(latest.warnings.len(), 1);

        db.record_checkpoint(cid, "syllabus").expect("record cp");
        assert!(db.has_checkpoint(cid, "syllabus").unwrap());
        db.clear_course_checkpoints(cid).expect("clear cp");
        assert!(!db.has_checkpoint(cid, "syllabus").unwrap());

        // Dashboard summary & course overview
        let dash = db.get_dashboard_summary().expect("dashboard");
        assert_eq!(dash.courses_archived, 1);
        assert_eq!(dash.total_files, 3);
        assert_eq!(dash.total_submissions, 1);
        assert!(!dash.recent_items.is_empty());

        let overview = db
            .get_course_overview(cid)
            .expect("overview")
            .expect("exists");
        assert_eq!(overview.latest_announcements.len(), 1);
        assert_eq!(overview.recent_files.len(), 3);

        // Institution verify & delete
        db.update_institution_verified(&inst_id, "2026-11-28T23:00:00Z")
            .expect("verify");
        assert!(db.delete_institution(&inst_id).expect("delete"));
        assert!(db.get_active_institution().unwrap().is_none());
    }

    #[test]
    fn my_work_has_manual_local_submission_standalone_flag_and_has_local_files_filter() {
        let db = Database::open_in_memory().expect("in-memory db");
        let inst_id = deterministic_institution_id("https://canvas.westbridge.edu");
        db.upsert_institution(&UpsertInstitution {
            id: inst_id.clone(),
            base_url: "https://canvas.westbridge.edu".into(),
            display_name: "Westbridge University".into(),
            auth_method: AuthMethod::Demo,
            canvas_user_id: Some(7),
            user_name: Some("Student".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();

        db.upsert_course(&UpsertCourse {
            id: 201,
            institution_id: inst_id,
            course_code: "BUSN 30200".into(),
            name: "Corporate Strategy".into(),
            term_id: Some(1),
            term_name: "2025 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec![],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        // Assignment 1: Google Drive external platform + manual_local submission (no native Canvas submission row)
        db.upsert_assignment(&UpsertAssignment {
            id: 2001,
            course_id: 201,
            name: "Apex Manufacturing Case Memo".into(),
            html_url: None,
            due_at: Some("2025-10-10T23:59:00Z".into()),
            points_possible: Some(100.0),
            submission_types: vec!["external_tool".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: None,
        })
        .unwrap();
        db.update_assignment_external_metadata(
            2001,
            &AssignmentExternalMetadata {
                external_tool_url: Some("https://drive.google.com/drive/folders/abc".into()),
                external_platform: Some(ExternalPlatformKind::GoogleDrive),
                is_quiz_lti: false,
                quiz_id: None,
                assignment_group_name: None,
            },
        )
        .unwrap();
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "manual-sub-2001".into(),
            course_id: Some(201),
            assignment_id: Some(2001),
            external_course_link_id: None,
            platform: "manual_local".into(),
            external_assignment_id: None,
            external_submission_id: None,
            title: "Apex Manufacturing Case Memo".into(),
            source_url: None,
            status: Some("manual".into()),
            score: None,
            max_score: Some(100.0),
            submitted_at: Some("2025-10-10T20:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2025-10-10T20:00:00Z".into(),
        })
        .unwrap();

        // Assignment 2: Null external_platform + Gradescope submission (with native Canvas submission row)
        // MUST have has_manual_local_submission == false!
        db.upsert_assignment(&UpsertAssignment {
            id: 2002,
            course_id: 201,
            name: "HW 1 Quantitative Analysis".into(),
            html_url: None,
            due_at: Some("2025-10-12T23:59:00Z".into()),
            points_possible: Some(100.0),
            submission_types: vec!["online_upload".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: None,
        })
        .unwrap();
        db.upsert_submission(&UpsertSubmission {
            id: 2102,
            assignment_id: 2002,
            course_id: 201,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("external_tool".into()),
            submitted_at: Some("2025-10-12T18:00:00Z".into()),
            graded_at: Some("2025-10-14T18:00:00Z".into()),
            score: Some(94.0),
            grade: Some("A".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "gs-sub-2002".into(),
            course_id: Some(201),
            assignment_id: Some(2002),
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("gs-1".into()),
            external_submission_id: Some("gs-s1".into()),
            title: "HW 1".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(94.0),
            max_score: Some(100.0),
            submitted_at: Some("2025-10-12T18:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2025-10-12T18:00:00Z".into(),
        })
        .unwrap();

        // Assignment 3: Native text-only submission with NO files/external submissions (excluded by has_local_files)
        db.upsert_assignment(&UpsertAssignment {
            id: 2003,
            course_id: 201,
            name: "Reflection Paragraph".into(),
            html_url: None,
            due_at: Some("2025-10-15T23:59:00Z".into()),
            points_possible: Some(10.0),
            submission_types: vec!["online_text_entry".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: None,
        })
        .unwrap();
        db.upsert_submission(&UpsertSubmission {
            id: 2103,
            assignment_id: 2003,
            course_id: 201,
            attempt: Some(1),
            workflow_state: Some("submitted".into()),
            submission_type: Some("online_text_entry".into()),
            submitted_at: Some("2025-10-15T10:00:00Z".into()),
            graded_at: None,
            score: None,
            grade: None,
            late: false,
            missing: false,
            body_html: Some("<p>My reflection</p>".into()),
            body_md: Some("My reflection".into()),
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();

        // Unmatched external submission on LINKED course 201 (`course_id = Some(201), assignment_id = None`)
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "gs-linked-course-unmatched".into(),
            course_id: Some(201),
            assignment_id: None,
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("gs-unmatched-a1".into()),
            external_submission_id: Some("gs-unmatched-s1".into()),
            title: "Bonus Workshop".into(),
            source_url: None,
            status: Some("archived".into()),
            score: None,
            max_score: None,
            submitted_at: Some("2025-10-16T00:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2025-10-16T00:00:00Z".into(),
        })
        .unwrap();

        // Truly standalone external submission (`course_id = None, assignment_id = None`)
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "gs-truly-standalone".into(),
            course_id: None,
            assignment_id: None,
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("gs-standalone-a1".into()),
            external_submission_id: Some("gs-standalone-s1".into()),
            title: "Standalone Lab 1".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(88.0),
            max_score: Some(100.0),
            submitted_at: Some("2025-10-17T00:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2025-10-17T00:00:00Z".into(),
        })
        .unwrap();

        // 1. Check Course Assignments summary (`has_manual_local_submission`)
        let course_assigns = db.get_course_assignments(201).expect("course assignments");
        let a_drive = course_assigns.iter().find(|a| a.id == 2001).unwrap();
        assert_eq!(
            a_drive.external_platform,
            Some(ExternalPlatformKind::GoogleDrive)
        );
        assert!(a_drive.has_manual_local_submission);

        let a_gs = course_assigns.iter().find(|a| a.id == 2002).unwrap();
        assert_eq!(a_gs.external_platform, None);
        assert_eq!(a_gs.external_submission_count, 1);
        assert!(!a_gs.has_manual_local_submission);

        // 2. Check Global My Work (`has_manual_local_submission` & `is_standalone_external`)
        let all_work = db.get_global_my_work(None).expect("all global my work");
        let g_drive = all_work.iter().find(|e| e.assignment_id == 2001).unwrap();
        assert!(g_drive.has_manual_local_submission);
        assert!(!g_drive.is_standalone_external);

        let g_gs = all_work.iter().find(|e| e.assignment_id == 2002).unwrap();
        assert!(!g_gs.has_manual_local_submission);
        assert!(!g_gs.is_standalone_external);

        let g_linked_unmatched = all_work
            .iter()
            .find(|e| e.external_submission_id.as_deref() == Some("gs-linked-course-unmatched"))
            .expect("linked-course unmatched Gradescope entry");
        assert_eq!(g_linked_unmatched.course_id, 201);
        assert!(
            !g_linked_unmatched.is_standalone_external,
            "unmatched external submission on a linked Canvas course MUST NOT be marked standalone"
        );
        assert!(!g_linked_unmatched.has_manual_local_submission);

        let g_standalone = all_work
            .iter()
            .find(|e| e.external_submission_id.as_deref() == Some("gs-truly-standalone"))
            .expect("truly standalone Gradescope entry");
        assert_eq!(g_standalone.course_id, 0);
        assert!(
            g_standalone.is_standalone_external,
            "external submission with course_id IS NULL MUST be marked standalone"
        );
        assert!(!g_standalone.has_manual_local_submission);

        // 3. Check `has_local_files` filter works identically to `has_files` / `local_files`
        let local_only = db
            .get_global_my_work(Some(&MyWorkFilter {
                submission_type: Some("has_local_files".into()),
                ..Default::default()
            }))
            .expect("has_local_files filter");
        assert!(local_only.iter().any(|e| e.assignment_id == 2001));
        assert!(local_only.iter().any(|e| e.assignment_id == 2002));
        assert!(local_only
            .iter()
            .any(|e| e.external_submission_id.as_deref() == Some("gs-linked-course-unmatched")));
        assert!(
            !local_only.iter().any(|e| e.assignment_id == 2003),
            "text-only submission with no files should be filtered out by has_local_files"
        );
    }

    #[test]
    fn delete_external_account_scopes_gradescope_cleanup_and_preserves_canvas_and_other_accounts() {
        use crate::search::{search_query, upsert_search_document, SearchDocument};
        use tempfile::TempDir;

        let vault = TempDir::new().expect("temp vault");
        let db = Database::open(vault.path()).expect("open db");

        let inst_id = deterministic_institution_id("https://canvas.northstate.edu");
        db.upsert_institution(&UpsertInstitution {
            id: inst_id.clone(),
            base_url: "https://canvas.northstate.edu".into(),
            display_name: "Northstate University".into(),
            auth_method: AuthMethod::Demo,
            canvas_user_id: Some(1),
            user_name: Some("Jordan".into()),
            user_email: None,
            user_avatar_url: None,
            last_verified_at: None,
        })
        .unwrap();

        db.upsert_course(&UpsertCourse {
            id: 101,
            institution_id: inst_id,
            course_code: "CS 3250".into(),
            name: "Computer Networks".into(),
            term_id: Some(1),
            term_name: "2025 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec![],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        // Native Canvas post (MUST NEVER BE TOUCHED!)
        let canvas_post_md = "2025 Fall/CS 3250 - Computer Networks/Posts/Announcements/Welcome.md";
        db.upsert_post(&UpsertPost {
            id: 500,
            course_id: 101,
            post_type: PostType::Announcement,
            title: "Canvas Welcome".into(),
            author_name: Some("Prof".into()),
            posted_at: None,
            html_url: Some(
                "https://canvas.northstate.edu/courses/101/discussion_topics/500".into(),
            ),
            body_markdown: Some("Native Canvas announcement".into()),
            local_md_path: Some(canvas_post_md.into()),
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();
        upsert_search_document(
            &db,
            &SearchDocument {
                entity_kind: crate::models::SearchEntityKind::Post,
                entity_id: "500".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 3250".into(),
                title: "Canvas Welcome".into(),
                body: "canvas_post_must_survive_token".into(),
            },
        )
        .unwrap();

        for (acct_id, user_id) in [
            ("gs-acct-a", "10"),
            ("gs-acct-b", "20"),
            ("gs-acct-preserve", "30"),
        ] {
            db.upsert_external_account(&UpsertExternalAccount {
                id: acct_id.into(),
                platform: "gradescope".into(),
                base_url: "https://www.gradescope.com".into(),
                display_name: format!("Gradescope {acct_id}"),
                auth_method: "sso_cookie".into(),
                external_user_id: Some(user_id.into()),
                user_name: Some("Student".into()),
                user_email: None,
                metadata_json: None,
                last_verified_at: None,
            })
            .unwrap();
        }

        let link_a = db
            .upsert_external_course_link(&UpsertExternalCourseLink {
                id: "link-gs-a".into(),
                course_id: Some(101),
                external_account_id: "gs-acct-a".into(),
                platform: "gradescope".into(),
                external_course_id: "701001".into(),
                external_code: Some("CS 3250".into()),
                external_name: "Computer Networks".into(),
                external_term: Some("Fall 2025".into()),
                match_confidence: "manual".into(),
                sync_enabled: true,
            })
            .unwrap();
        let link_b = db
            .upsert_external_course_link(&UpsertExternalCourseLink {
                id: "link-gs-b".into(),
                course_id: Some(101),
                external_account_id: "gs-acct-b".into(),
                platform: "gradescope".into(),
                external_course_id: "701002".into(),
                external_code: Some("CS 3250".into()),
                external_name: "Computer Networks Section B".into(),
                external_term: Some("Fall 2025".into()),
                match_confidence: "manual".into(),
                sync_enabled: true,
            })
            .unwrap();
        let link_preserve = db
            .upsert_external_course_link(&UpsertExternalCourseLink {
                id: "link-gs-preserve".into(),
                course_id: Some(101),
                external_account_id: "gs-acct-preserve".into(),
                platform: "gradescope".into(),
                external_course_id: "701003".into(),
                external_code: Some("CS 3250".into()),
                external_name: "Computer Networks Preserve".into(),
                external_term: Some("Fall 2025".into()),
                match_confidence: "manual".into(),
                sync_enabled: true,
            })
            .unwrap();

        let gs_a_fb =
            "2025 Fall/CS 3250 - Computer Networks/External/Gradescope/HW 1/Gradescope Feedback.md";
        let gs_a_pdf =
            "2025 Fall/CS 3250 - Computer Networks/External/Gradescope/HW 1/Graded Copy.pdf";
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "sub-gs-a".into(),
            course_id: Some(101),
            assignment_id: None,
            external_course_link_id: Some(link_a.id.clone()),
            platform: "gradescope".into(),
            external_assignment_id: Some("801".into()),
            external_submission_id: Some("901".into()),
            title: "HW 1".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(95.0),
            max_score: Some(100.0),
            submitted_at: None,
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: Some(gs_a_fb.into()),
            synced_at: "2025-10-01T00:00:00Z".into(),
        })
        .unwrap();
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "file-gs-a".into(),
            external_submission_id: "sub-gs-a".into(),
            course_id: Some(101),
            file_role: "graded_pdf".into(),
            display_name: "Graded Copy.pdf".into(),
            filename: "Graded Copy.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 1200,
            source_url: None,
            local_path: Some(gs_a_pdf.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();
        upsert_search_document(
            &db,
            &SearchDocument {
                entity_kind: crate::models::SearchEntityKind::Submission,
                entity_id: "external_submission_feedback:sub-gs-a".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 3250".into(),
                title: "HW 1 — Gradescope Feedback".into(),
                body: "gs_account_a_delete_token".into(),
            },
        )
        .unwrap();

        let gs_b_fb =
            "2025 Fall/CS 3250 - Computer Networks/External/Gradescope/HW 2/Gradescope Feedback.md";
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "sub-gs-b".into(),
            course_id: Some(101),
            assignment_id: None,
            external_course_link_id: Some(link_b.id.clone()),
            platform: "gradescope".into(),
            external_assignment_id: Some("802".into()),
            external_submission_id: Some("902".into()),
            title: "HW 2".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(88.0),
            max_score: Some(100.0),
            submitted_at: None,
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: Some(gs_b_fb.into()),
            synced_at: "2025-10-02T00:00:00Z".into(),
        })
        .unwrap();
        upsert_search_document(
            &db,
            &SearchDocument {
                entity_kind: crate::models::SearchEntityKind::Submission,
                entity_id: "external_submission_feedback:sub-gs-b".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 3250".into(),
                title: "HW 2 — Gradescope Feedback".into(),
                body: "gs_account_b_must_survive_token".into(),
            },
        )
        .unwrap();

        let gs_preserve_fb =
            "2025 Fall/CS 3250 - Computer Networks/External/Gradescope/HW 3/Gradescope Feedback.md";
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "sub-gs-preserve".into(),
            course_id: Some(101),
            assignment_id: None,
            external_course_link_id: Some(link_preserve.id.clone()),
            platform: "gradescope".into(),
            external_assignment_id: Some("803".into()),
            external_submission_id: Some("903".into()),
            title: "HW 3".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(91.0),
            max_score: Some(100.0),
            submitted_at: None,
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: Some(gs_preserve_fb.into()),
            synced_at: "2025-10-03T00:00:00Z".into(),
        })
        .unwrap();
        upsert_search_document(
            &db,
            &SearchDocument {
                entity_kind: crate::models::SearchEntityKind::Submission,
                entity_id: "external_submission_feedback:sub-gs-preserve".into(),
                course_id: 101,
                course_label: "2025 Fall · CS 3250".into(),
                title: "HW 3 — Gradescope Feedback".into(),
                body: "gs_preserve_account_token".into(),
            },
        )
        .unwrap();

        // 1. Delete `gs-acct-preserve` with `delete_local_data = false` -> preserves submissions & FTS!
        let kept_paths = db
            .delete_external_account("gs-acct-preserve", false)
            .expect("delete keep local");
        assert!(kept_paths.is_empty());
        assert_eq!(
            search_query(&db, "gs_preserve_account_token", None)
                .unwrap()
                .total_hits,
            1
        );

        // 2. Delete `gs-acct-a` with `delete_local_data = true` -> removes ONLY Account A's data!
        let deleted_paths = db
            .delete_external_account("gs-acct-a", true)
            .expect("delete gs-acct-a with local data");
        assert!(deleted_paths.contains(&gs_a_fb.to_string()));
        assert!(deleted_paths.contains(&gs_a_pdf.to_string()));
        assert!(!deleted_paths.contains(&canvas_post_md.to_string()));
        assert!(!deleted_paths.contains(&gs_b_fb.to_string()));

        assert_eq!(
            search_query(&db, "gs_account_a_delete_token", None)
                .unwrap()
                .total_hits,
            0
        );
        assert!(db.get_post_detail(500).unwrap().is_some());
        assert_eq!(
            search_query(&db, "canvas_post_must_survive_token", None)
                .unwrap()
                .total_hits,
            1
        );
        assert_eq!(
            search_query(&db, "gs_account_b_must_survive_token", None)
                .unwrap()
                .total_hits,
            1
        );
    }

    #[test]
    fn global_my_work_matches_canonical_term_names_and_hydrates_external_only_attachments_and_scores(
    ) {
        let db = Database::open_in_memory().expect("in-memory db");
        let (inst_id, _) = seed_institution_and_course(&db);

        // Course with `2026 Fall` term
        db.upsert_course(&UpsertCourse {
            id: 301,
            institution_id: inst_id,
            course_code: "CS 3100".into(),
            name: "Algorithms".into(),
            term_id: Some(20263),
            term_name: "2026 Fall".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Knuth".into()],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: None,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

        // Course-linked assignment with NO native Canvas `submissions` row (Gradescope external-only!)
        db.upsert_assignment(&UpsertAssignment {
            id: 3001,
            course_id: 301,
            name: "PS 01 - Dynamic Programming".into(),
            html_url: None,
            due_at: Some("2026-10-05T23:59:00Z".into()),
            points_possible: Some(100.0),
            submission_types: vec!["external_tool".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: None,
        })
        .unwrap();

        db.upsert_external_account(&UpsertExternalAccount {
            id: "gs-acct-m2".into(),
            platform: "gradescope".into(),
            base_url: "https://www.gradescope.com".into(),
            display_name: "Gradescope".into(),
            auth_method: "session_cookie".into(),
            external_user_id: Some("1".into()),
            user_name: Some("Alex".into()),
            user_email: None,
            metadata_json: None,
            last_verified_at: None,
        })
        .unwrap();

        let standalone_link = db
            .upsert_external_course_link(&UpsertExternalCourseLink {
                id: "gs-link-standalone-f26".into(),
                course_id: None,
                external_account_id: "gs-acct-m2".into(),
                platform: "gradescope".into(),
                external_course_id: "888".into(),
                external_code: Some("PHYS 201".into()),
                external_name: "Electromagnetism".into(),
                external_term: Some("Fall 2026".into()), // Opposite word order vs "2026 Fall"!
                match_confidence: "unmatched".into(),
                sync_enabled: true,
            })
            .unwrap();

        // Linked Gradescope external-only submission on CS 3100 PS 01
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "gs-sub-linked-only".into(),
            course_id: Some(301),
            assignment_id: Some(3001),
            external_course_link_id: None,
            platform: "gradescope".into(),
            external_assignment_id: Some("9001".into()),
            external_submission_id: Some("99001".into()),
            title: "PS 01 - Dynamic Programming".into(),
            source_url: Some("https://www.gradescope.com/courses/1/assignments/9001".into()),
            status: Some("graded".into()),
            score: Some(94.0),
            max_score: Some(100.0),
            submitted_at: Some("2026-10-05T20:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2026-10-06T00:00:00Z".into(),
        })
        .unwrap();
        db.upsert_external_submission_file(&UpsertExternalSubmissionFile {
            id: "gs-file-linked-pdf".into(),
            external_submission_id: "gs-sub-linked-only".into(),
            course_id: Some(301),
            file_role: "graded_pdf".into(),
            display_name: "ps01_graded_copy.pdf".into(),
            filename: "ps01_graded_copy.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 2048,
            source_url: None,
            local_path: Some("2026 Fall/CS 3100 - Algorithms/Assignments/PS 01/My Submission/Gradescope/ps01_graded_copy.pdf".into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();

        // Standalone Gradescope submission whose term is `"Fall 2026"`
        db.upsert_external_submission(&UpsertExternalSubmission {
            id: "gs-sub-standalone-f26".into(),
            course_id: None,
            assignment_id: None,
            external_course_link_id: Some(standalone_link.id),
            platform: "gradescope".into(),
            external_assignment_id: Some("9002".into()),
            external_submission_id: Some("99002".into()),
            title: "Lab 03 - Gauss Law".into(),
            source_url: None,
            status: Some("graded".into()),
            score: Some(48.0),
            max_score: Some(50.0),
            submitted_at: Some("2026-10-06T12:00:00Z".into()),
            rubric_json: None,
            autograder_json: None,
            regrades_json: None,
            feedback_md_path: None,
            synced_at: "2026-10-06T12:05:00Z".into(),
        })
        .unwrap();

        // 1. BUG-M2: Filtering by `"2026 Fall"` must include BOTH Canvas `"2026 Fall"` AND standalone `"Fall 2026"`!
        let fall_2026 = db
            .get_global_my_work(Some(&MyWorkFilter {
                term_name: Some("2026 Fall".into()),
                ..Default::default()
            }))
            .expect("filter by 2026 Fall");
        assert!(
            fall_2026.iter().any(|e| e.assignment_id == 3001),
            "expected linked CS 3100 PS 01 under 2026 Fall"
        );
        assert!(
            fall_2026
                .iter()
                .any(|e| e.external_submission_id.as_deref() == Some("gs-sub-standalone-f26")),
            "expected standalone `Fall 2026` row to match canonical `2026 Fall` filter"
        );

        let term_names_filter = db
            .get_global_my_work(Some(&MyWorkFilter {
                term_names: Some(vec!["Autumn 2026".into()]),
                ..Default::default()
            }))
            .expect("filter by term_names Autumn 2026");
        assert_eq!(term_names_filter.len(), 2);

        // 2. BUG-M3: External-only course assignment hydrates attachments, score, status, platform, and supports PDF/query/grade filters!
        let ps1 = fall_2026
            .iter()
            .find(|e| e.assignment_id == 3001)
            .expect("PS 01 row");
        assert_eq!(ps1.score, Some(94.0));
        assert_eq!(ps1.workflow_state.as_deref(), Some("graded"));
        assert_eq!(
            ps1.external_platform,
            Some(ExternalPlatformKind::Gradescope)
        );
        assert_eq!(ps1.attachments.len(), 1);
        assert_eq!(ps1.attachments[0].filename, "ps01_graded_copy.pdf");
        assert!(ps1.attachments[0].asset_url.is_some());

        let pdf_filtered = db
            .get_global_my_work(Some(&MyWorkFilter {
                file_extension: Some("pdf".into()),
                grade_status: Some("graded".into()),
                query: Some("ps01_graded_copy".into()),
                ..Default::default()
            }))
            .expect("filter external-only by pdf + graded + filename");
        assert_eq!(pdf_filtered.len(), 1);
        assert_eq!(pdf_filtered[0].assignment_id, 3001);
    }

    #[test]
    fn library_sort_desc_size_and_date_places_nulls_last_and_breaks_ties_ascending() {
        fn mk_item(id: &str, title: &str, size: Option<i64>, updated: Option<&str>) -> LibraryItem {
            LibraryItem {
                id: id.into(),
                course_id: 101,
                source: LibraryItemSource::CanvasFile,
                title: title.into(),
                filename: Some(title.into()),
                content_type: Some("application/pdf".into()),
                category: LibraryItemCategory::Pdfs,
                size_bytes: size,
                status: "downloaded".into(),
                error_message: None,
                domain: None,
                original_url: None,
                local_path: None,
                asset_url: None,
                snapshot_asset_url: None,
                reading_time_min: None,
                discovered_via: None,
                updated_at: updated.map(ToOwned::to_owned),
            }
        }

        let base = vec![
            mk_item("a", "Bookmark No Size", None, None),
            mk_item("b", "Small.pdf", Some(500), Some("2026-09-01T10:00:00Z")),
            mk_item("c", "Large.pdf", Some(5000), Some("2026-10-15T10:00:00Z")),
            mk_item(
                "d",
                "Alpha Tie.pdf",
                Some(500),
                Some("2026-10-15T10:00:00Z"),
            ),
            mk_item("e", "Zero Byte.txt", Some(0), Some("")),
        ];

        // Size descending: largest first, ties A->Z, None ALWAYS last!
        let mut by_size_desc = base.clone();
        apply_library_filter_and_sort(
            &mut by_size_desc,
            Some(&LibraryFilter {
                sort_by: Some(LibrarySortBy::Size),
                sort_desc: Some(true),
                ..Default::default()
            }),
        );
        let ids_size_desc: Vec<&str> = by_size_desc.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids_size_desc, vec!["c", "d", "b", "e", "a"]);

        // Date descending: newest first, ties A->Z, None/empty ALWAYS last!
        let mut by_date_desc = base.clone();
        apply_library_filter_and_sort(
            &mut by_date_desc,
            Some(&LibraryFilter {
                sort_by: Some(LibrarySortBy::Date),
                sort_desc: Some(true),
                ..Default::default()
            }),
        );
        let ids_date_desc: Vec<&str> = by_date_desc.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids_date_desc, vec!["d", "c", "b", "a", "e"]);

        // Size ascending: smallest first, None STILL last!
        let mut by_size_asc = base;
        apply_library_filter_and_sort(
            &mut by_size_asc,
            Some(&LibraryFilter {
                sort_by: Some(LibrarySortBy::Size),
                sort_desc: Some(false),
                ..Default::default()
            }),
        );
        let ids_size_asc: Vec<&str> = by_size_asc.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids_size_asc, vec!["e", "d", "b", "c", "a"]);
    }

    #[test]
    fn library_item_and_comment_attachment_expose_download_error_messages() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let (_inst_id, cid) = seed_institution_and_course(&db);

        db.upsert_file(&UpsertFile {
            id: 9001,
            course_id: cid,
            folder_path: None,
            display_name: "Lecture 1.pdf".into(),
            filename: "Lecture 1.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 12345,
            source_url: Some("https://canvas.example.edu/files/9001/download".into()),
            canvas_updated_at: None,
            discovered_via: "files_api".into(),
            local_path: None,
            sha256: None,
            download_status: "failed".into(),
            error_message: Some("Failed to download `Lecture 1.pdf`: HTTP 503".into()),
        })
        .unwrap();

        let lib_items = db.list_course_library(cid, None).unwrap();
        assert_eq!(lib_items.len(), 1);
        assert_eq!(lib_items[0].status, "failed");
        assert_eq!(
            lib_items[0].error_message.as_deref(),
            Some("Failed to download `Lecture 1.pdf`: HTTP 503")
        );

        db.upsert_assignment(&UpsertAssignment {
            id: 3001,
            course_id: cid,
            name: "HW3".into(),
            html_url: None,
            due_at: None,
            points_possible: Some(100.0),
            submission_types: vec!["online_upload".into()],
            rubric_json: None,
            updated_at: None,
            local_md_path: None,
            snapshot_path: None,
            description_md: None,
        })
        .unwrap();
        db.upsert_submission(&UpsertSubmission {
            id: 7001,
            assignment_id: 3001,
            course_id: cid,
            attempt: Some(1),
            workflow_state: Some("graded".into()),
            submission_type: Some("online_upload".into()),
            submitted_at: None,
            graded_at: None,
            score: Some(95.0),
            grade: Some("95".into()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();
        db.replace_submission_comments(
            7001,
            &[UpsertSubmissionComment {
                id: 8001,
                submission_id: 7001,
                author_name: "TA".into(),
                author_id: Some(2),
                created_at: None,
                comment_text: "See feedback".into(),
            }],
        )
        .unwrap();
        db.upsert_submission_comment_attachment_with_canvas_id(
            &UpsertSubmissionCommentAttachment {
                id: 8101,
                comment_id: 8001,
                submission_id: 7001,
                assignment_id: 3001,
                course_id: cid,
                display_name: "HW3_graded.pdf".into(),
                filename: "HW3_graded.pdf".into(),
                content_type: "application/pdf".into(),
                size_bytes: 55000,
                source_url: Some("https://canvas.example.edu/files/8101/download".into()),
                local_path: None,
                sha256: None,
                download_status: "failed".into(),
                error_message: Some("Failed to download `HW3_graded.pdf`: HTTP 502".into()),
            },
            8101,
        )
        .unwrap();

        let detail = db.get_assignment_detail(3001).unwrap().unwrap();
        assert_eq!(detail.comment_attachments.len(), 1);
        assert_eq!(
            detail.comment_attachments[0].error_message.as_deref(),
            Some("Failed to download `HW3_graded.pdf`: HTTP 502")
        );
        let sub = detail.submission.unwrap();
        assert_eq!(sub.comments[0].attachments.len(), 1);
        assert_eq!(
            sub.comments[0].attachments[0].error_message.as_deref(),
            Some("Failed to download `HW3_graded.pdf`: HTTP 502")
        );
    }
}
