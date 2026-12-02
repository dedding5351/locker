use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use crate::canvas::{ConditionalResponse, HttpValidators};
use crate::error::LockerResult;
use crate::models::{
    AuthMethod, CourseSyncStatus, EnrollmentState, ExternalPlatformKind, LinkedResourceStatus,
    LinkedResourceTier, PostType, RubricCriterion, SearchEntityKind, SyncRunStatus, SyncStage,
    VaultSettings,
};

/// Identifies a single course sync job with both its Locker local `courses.id` and its
/// remote Canvas `canvas_course_id`, plus the owning Canvas account ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncCourseTarget {
    pub account_id: Option<String>,
    pub local_course_id: i64,
    pub canvas_course_id: i64,
}

/// Object-safe boxed async future alias used across sync port traits.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// ============================================================================
// Canvas Source DTOs & Trait
// ============================================================================

#[derive(Debug, Clone)]
pub struct CanvasCourseData {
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
    pub syllabus_body: Option<String>,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasModuleData {
    pub id: i64,
    pub name: String,
    pub position: i64,
    pub published: bool,
    pub items_count: Option<usize>,
    pub items: Vec<CanvasModuleItemData>,
}

#[derive(Debug, Clone)]
pub struct CanvasModuleItemData {
    pub id: i64,
    pub module_id: i64,
    pub title: String,
    pub item_type: String,
    pub position: i64,
    pub indent: i64,
    pub content_id: Option<i64>,
    pub page_url: Option<String>,
    pub external_url: Option<String>,
    pub html_url: Option<String>,
    pub sessionless_launch_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasCourseTabData {
    pub id: String,
    pub label: String,
    pub tab_type: Option<String>,
    pub full_url: Option<String>,
    pub html_url: Option<String>,
    pub position: Option<i64>,
    pub hidden: bool,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasExternalToolData {
    pub id: i64,
    pub name: String,
    pub domain: Option<String>,
    pub launch_url: Option<String>,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasAssignmentGroupData {
    pub id: i64,
    pub name: String,
    pub position: Option<i64>,
    pub group_weight: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct CanvasPageSummaryData {
    pub canvas_page_id: Option<i64>,
    pub slug: String,
    pub title: String,
    pub html_url: Option<String>,
    pub updated_at: Option<String>,
    pub is_front_page: bool,
}

#[derive(Debug, Clone)]
pub struct CanvasPageData {
    pub canvas_page_id: Option<i64>,
    pub slug: String,
    pub title: String,
    pub html_url: Option<String>,
    pub updated_at: Option<String>,
    pub body_html: Option<String>,
    pub is_front_page: bool,
}

#[derive(Debug, Clone)]
pub struct CanvasFolderData {
    pub id: i64,
    pub name: String,
    pub full_name: String,
}

#[derive(Debug, Clone)]
pub struct CanvasFileData {
    pub id: i64,
    pub folder_id: Option<i64>,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub url: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasRubricAssessmentEntry {
    pub points: Option<f64>,
    pub rating_id: Option<String>,
    pub comments: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasSubmissionAttachmentData {
    pub id: i64,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub url: Option<String>,
    pub preview_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasSubmissionCommentData {
    pub id: i64,
    pub author_name: String,
    pub author_id: Option<i64>,
    pub created_at: Option<String>,
    pub comment_text: String,
    pub attachments: Vec<CanvasSubmissionAttachmentData>,
}

#[derive(Debug, Clone)]
pub struct CanvasSubmissionData {
    pub id: Option<i64>,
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
    pub submitted_url: Option<String>,
    pub external_tool_url: Option<String>,
    pub preview_url: Option<String>,
    pub media_comment_url: Option<String>,
    pub discussion_entry_htmls: Vec<String>,
    pub rubric_assessment: HashMap<String, CanvasRubricAssessmentEntry>,
    pub attachments: Vec<CanvasSubmissionAttachmentData>,
    pub comments: Vec<CanvasSubmissionCommentData>,
}

#[derive(Debug, Clone)]
pub struct CanvasAssignmentData {
    pub id: i64,
    pub name: String,
    pub html_url: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub submission_types: Vec<String>,
    pub rubric: Vec<RubricCriterion>,
    pub updated_at: Option<String>,
    pub description_html: Option<String>,
    pub external_tool_url: Option<String>,
    pub external_tool_id: Option<i64>,
    pub is_quiz_lti: bool,
    pub quiz_id: Option<i64>,
    pub assignment_group_id: Option<i64>,
    pub annotatable_attachment_id: Option<i64>,
    pub turnitin_enabled: bool,
    pub submission: Option<CanvasSubmissionData>,
}

#[derive(Debug, Clone)]
pub struct CanvasDiscussionAttachmentData {
    pub id: Option<i64>,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasPostData {
    pub id: i64,
    pub post_type: PostType,
    pub title: String,
    pub author_name: Option<String>,
    pub posted_at: Option<String>,
    pub last_reply_at: Option<String>,
    pub discussion_subentry_count: Option<i64>,
    pub html_url: Option<String>,
    pub message_html: Option<String>,
    pub attachments: Vec<CanvasDiscussionAttachmentData>,
}

#[derive(Debug, Clone)]
pub struct CanvasPostReplyData {
    pub id: i64,
    pub parent_reply_id: Option<i64>,
    pub author_name: Option<String>,
    pub created_at: Option<String>,
    pub message_html: String,
    pub attachment: Option<CanvasDiscussionAttachmentData>,
}

#[derive(Debug, Clone)]
pub struct CanvasQuizData {
    pub id: i64,
    pub title: String,
    pub html_url: Option<String>,
    pub description_html: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub assignment_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CanvasQuizSubmissionData {
    pub id: i64,
    pub quiz_id: Option<i64>,
    pub submission_id: Option<i64>,
    pub attempt: Option<i64>,
    pub score: Option<f64>,
    pub kept_score: Option<f64>,
    pub quiz_points_possible: Option<f64>,
    pub workflow_state: Option<String>,
    pub finished_at: Option<String>,
    pub html_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CanvasQuizSubmissionQuestionData {
    pub id: i64,
    pub position: Option<i64>,
    pub question_name: Option<String>,
    pub question_type: Option<String>,
    pub question_text: Option<String>,
    pub points_possible: Option<f64>,
    pub answer_text: Option<String>,
    pub correct: Option<String>,
    pub comments: Vec<String>,
}

/// Read-only Canvas data source consumed by `CourseSyncEngine`.
///
/// Implemented in `sync::adapters` as a thin wrapper around `canvas::CanvasClient`.
pub trait CanvasSyncSource: Send + Sync {
    /// Normalized base URL of the connected Canvas institution (e.g. `"https://canvas.school.edu"`).
    fn institution_base_url(&self) -> &str;

    fn fetch_course_detail(&self, course_id: i64) -> BoxFuture<'_, LockerResult<CanvasCourseData>>;

    fn fetch_modules(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleData>>>;

    fn fetch_module_items(
        &self,
        course_id: i64,
        module_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleItemData>>>;

    fn fetch_pages_list(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPageSummaryData>>>;

    fn fetch_page_body(
        &self,
        course_id: i64,
        slug: &str,
    ) -> BoxFuture<'_, LockerResult<CanvasPageData>>;

    fn fetch_folders(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFolderData>>>;

    fn fetch_files(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFileData>>>;

    fn fetch_file_metadata(&self, file_id: i64) -> BoxFuture<'_, LockerResult<CanvasFileData>>;

    fn fetch_assignments_with_submissions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasAssignmentData>>>;

    fn fetch_self_submission(
        &self,
        course_id: i64,
        assignment_id: i64,
    ) -> BoxFuture<'_, LockerResult<Option<CanvasSubmissionData>>>;

    fn fetch_announcements(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>>;

    fn fetch_discussions(&self, course_id: i64)
        -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>>;

    fn fetch_discussion_view(
        &self,
        course_id: i64,
        topic_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostReplyData>>>;

    fn fetch_quizzes(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizData>>>;

    fn fetch_course_tabs(
        &self,
        _course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasCourseTabData>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_visible_course_nav_tools(
        &self,
        _course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasExternalToolData>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_assignment_groups(
        &self,
        _course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasAssignmentGroupData>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_front_page(
        &self,
        _course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Option<CanvasPageData>>> {
        Box::pin(async { Ok(None) })
    }

    fn fetch_quiz_submissions(
        &self,
        _course_id: i64,
        _quiz_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizSubmissionData>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_quiz_submission_questions(
        &self,
        _quiz_submission_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizSubmissionQuestionData>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Streams a Canvas file (following safe cross-origin S3 redirects without leaking cookies)
    /// directly into `dest_path`, returning the total byte count written.
    fn download_to_path<'a>(
        &'a self,
        download_url: &'a str,
        dest_path: &'a Path,
    ) -> BoxFuture<'a, LockerResult<u64>>;

    // --- Conditional GET hooks (ETag / If-Modified-Since -> 304 Not Modified) ---

    fn fetch_modules_conditional<'a>(
        &'a self,
        course_id: i64,
        _validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasModuleData>>>> {
        Box::pin(async move {
            let data = self.fetch_modules(course_id).await?;
            Ok(ConditionalResponse::Modified {
                data,
                validators: HttpValidators::default(),
            })
        })
    }

    fn fetch_pages_list_conditional<'a>(
        &'a self,
        course_id: i64,
        _validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasPageSummaryData>>>> {
        Box::pin(async move {
            let data = self.fetch_pages_list(course_id).await?;
            Ok(ConditionalResponse::Modified {
                data,
                validators: HttpValidators::default(),
            })
        })
    }

    fn fetch_files_conditional<'a>(
        &'a self,
        course_id: i64,
        _validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasFileData>>>> {
        Box::pin(async move {
            let data = self.fetch_files(course_id).await?;
            Ok(ConditionalResponse::Modified {
                data,
                validators: HttpValidators::default(),
            })
        })
    }

    fn fetch_assignments_with_submissions_conditional<'a>(
        &'a self,
        course_id: i64,
        _validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasAssignmentData>>>> {
        Box::pin(async move {
            let data = self.fetch_assignments_with_submissions(course_id).await?;
            Ok(ConditionalResponse::Modified {
                data,
                validators: HttpValidators::default(),
            })
        })
    }

    fn fetch_announcements_conditional<'a>(
        &'a self,
        course_id: i64,
        _validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasPostData>>>> {
        Box::pin(async move {
            let data = self.fetch_announcements(course_id).await?;
            Ok(ConditionalResponse::Modified {
                data,
                validators: HttpValidators::default(),
            })
        })
    }

    fn fetch_discussions_conditional<'a>(
        &'a self,
        course_id: i64,
        _validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasPostData>>>> {
        Box::pin(async move {
            let data = self.fetch_discussions(course_id).await?;
            Ok(ConditionalResponse::Modified {
                data,
                validators: HttpValidators::default(),
            })
        })
    }
}

/// Factory allowing `SyncOrchestrator` to construct fresh authenticated `CanvasSyncSource`
/// instances per Canvas account (supporting multi-account sync and targeted session-expiry resume).
pub trait SyncCredentialProvider: Send + Sync {
    fn build_canvas_source(&self) -> BoxFuture<'_, LockerResult<Arc<dyn CanvasSyncSource>>>;
    fn institution_url(&self) -> String;

    fn build_canvas_source_for_account(
        &self,
        _account_id: &str,
    ) -> BoxFuture<'_, LockerResult<Arc<dyn CanvasSyncSource>>> {
        self.build_canvas_source()
    }

    fn institution_url_for_account(&self, _account_id: &str) -> String {
        self.institution_url()
    }

    fn account_display_name(&self, _account_id: &str) -> Option<String> {
        None
    }

    fn account_auth_method(&self, _account_id: &str) -> Option<AuthMethod> {
        None
    }

    fn active_account_id(&self) -> Option<String> {
        None
    }

    fn is_account_disconnected_or_hidden(&self, _account_id: &str) -> bool {
        false
    }

    fn mark_account_session_expired(&self, _account_id: &str) -> LockerResult<()> {
        Ok(())
    }
}

// ============================================================================
// Storage Records & Trait (`SyncStorage`)
// ============================================================================

#[derive(Debug, Clone)]
pub struct CourseSyncRecord {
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
    pub accent_hue: i32,
    pub selected_for_sync: bool,
    pub sync_status: CourseSyncStatus,
    pub last_synced_at: Option<String>,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ModuleRecord {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub position: i64,
    pub published: bool,
}

#[derive(Debug, Clone)]
pub struct ModuleItemRecord {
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
    pub html_url: Option<String>,
    pub sessionless_launch_url: Option<String>,
    pub linked_resource_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExistingPageState {
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
}

#[derive(Debug, Clone)]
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
pub struct ExistingFileState {
    pub canvas_updated_at: Option<String>,
    pub size_bytes: i64,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
    pub download_status: String,
    pub extracted_text_indexed: bool,
}

#[derive(Debug, Clone)]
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
pub struct AssignmentRecord {
    pub id: i64,
    pub course_id: i64,
    pub name: String,
    pub html_url: Option<String>,
    pub due_at: Option<String>,
    pub points_possible: Option<f64>,
    pub submission_types_json: String,
    pub rubric_json: Option<String>,
    pub updated_at: Option<String>,
    pub local_md_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub description_md: Option<String>,
    pub external_tool_url: Option<String>,
    pub external_platform: Option<String>,
    pub is_quiz_lti: bool,
    pub quiz_id: Option<i64>,
    pub assignment_group_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CourseExternalToolRecord {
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

#[derive(Debug, Clone)]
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
pub struct SubmissionCommentRecord {
    pub id: i64,
    pub submission_id: i64,
    pub author_name: String,
    pub author_id: Option<i64>,
    pub created_at: Option<String>,
    pub comment_text: String,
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
pub struct PostReplyRecord {
    pub id: i64,
    pub post_id: i64,
    pub parent_reply_id: Option<i64>,
    pub author_name: Option<String>,
    pub created_at: Option<String>,
    pub message_md: String,
}

#[derive(Debug, Clone)]
pub struct LinkedResourceRecord {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentReferenceRecord {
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
    pub courses_total: u64,
    pub courses_done: u64,
    pub files_downloaded: u64,
    pub articles_archived: u64,
    pub bookmarks_saved: u64,
    pub warnings_json: Option<String>,
}

/// Persistent SQLite storage boundary for the sync engine.
///
/// Implemented in `sync::adapters` on `db::Database` using `rusqlite`.
pub trait SyncStorage: Send + Sync {
    fn get_vault_settings(&self) -> LockerResult<VaultSettings>;

    fn get_course_record(&self, course_id: i64) -> LockerResult<Option<CourseSyncRecord>>;
    fn upsert_course(&self, course: &CourseSyncRecord) -> LockerResult<()>;
    fn update_course_sync_status(
        &self,
        course_id: i64,
        status: CourseSyncStatus,
        last_synced_at: Option<&str>,
    ) -> LockerResult<()>;
    fn update_course_syllabus(
        &self,
        course_id: i64,
        syllabus_html: Option<&str>,
        syllabus_md_path: Option<&str>,
    ) -> LockerResult<()>;

    fn upsert_module(&self, module: &ModuleRecord) -> LockerResult<()>;
    fn upsert_module_item(&self, item: &ModuleItemRecord) -> LockerResult<()>;
    fn update_module_item_linked_resource(
        &self,
        item_id: i64,
        resource_id: &str,
    ) -> LockerResult<()>;
    fn list_course_modules(&self, course_id: i64) -> LockerResult<Vec<ModuleRecord>>;
    fn list_course_module_items(&self, course_id: i64) -> LockerResult<Vec<ModuleItemRecord>>;

    fn get_page_state(&self, course_id: i64, slug: &str)
        -> LockerResult<Option<ExistingPageState>>;
    fn upsert_page(&self, page: &PageRecord) -> LockerResult<()>;
    fn list_course_pages(&self, course_id: i64) -> LockerResult<Vec<PageRecord>>;

    fn get_file_state(&self, file_id: i64) -> LockerResult<Option<ExistingFileState>>;
    fn upsert_file(&self, file: &FileRecord) -> LockerResult<()>;
    fn mark_file_downloaded(
        &self,
        file_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()>;
    fn mark_file_failed(&self, file_id: i64, error_message: &str) -> LockerResult<()>;
    fn mark_file_indexed(&self, file_id: i64) -> LockerResult<()>;
    fn list_course_files(&self, course_id: i64) -> LockerResult<Vec<FileRecord>>;

    fn upsert_assignment(&self, assignment: &AssignmentRecord) -> LockerResult<()>;
    fn list_course_assignments(&self, course_id: i64) -> LockerResult<Vec<AssignmentRecord>>;

    fn upsert_submission(&self, submission: &SubmissionRecord) -> LockerResult<()>;
    fn list_course_submissions(&self, course_id: i64) -> LockerResult<Vec<SubmissionRecord>>;

    fn get_submission_attachment_state(
        &self,
        attachment_id: i64,
    ) -> LockerResult<Option<ExistingFileState>>;
    fn upsert_submission_attachment(
        &self,
        attachment: &SubmissionAttachmentRecord,
    ) -> LockerResult<()>;
    fn mark_submission_attachment_downloaded(
        &self,
        attachment_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()>;
    fn mark_submission_attachment_failed(
        &self,
        attachment_id: i64,
        error_message: &str,
    ) -> LockerResult<()>;
    fn list_course_submission_attachments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionAttachmentRecord>>;

    fn upsert_submission_comment(&self, comment: &SubmissionCommentRecord) -> LockerResult<()>;
    fn list_submission_comments(
        &self,
        submission_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentRecord>>;

    fn upsert_post(&self, post: &PostRecord) -> LockerResult<()>;
    fn list_course_posts(&self, course_id: i64) -> LockerResult<Vec<PostRecord>>;
    fn upsert_post_reply(&self, reply: &PostReplyRecord) -> LockerResult<()>;
    fn list_post_replies(&self, post_id: i64) -> LockerResult<Vec<PostReplyRecord>>;

    fn get_linked_resource(&self, resource_id: &str) -> LockerResult<Option<LinkedResourceRecord>>;
    fn upsert_linked_resource(&self, resource: &LinkedResourceRecord) -> LockerResult<()>;
    fn list_course_linked_resources(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<LinkedResourceRecord>>;

    fn upsert_content_reference(&self, reference: &ContentReferenceRecord) -> LockerResult<()>;

    fn upsert_sync_run(&self, run: &SyncRunRecord) -> LockerResult<()>;
    fn get_completed_stages(&self, course_id: i64) -> LockerResult<Vec<SyncStage>>;
    fn record_stage_checkpoint(
        &self,
        course_id: i64,
        stage: SyncStage,
        completed_at: &str,
    ) -> LockerResult<()>;
    fn clear_course_checkpoints(&self, course_id: i64) -> LockerResult<()>;

    // --- Multi-Account Collision-Free ID & Metadata Hooks (defaulted for simple test doubles) ---

    fn resolve_or_allocate_course_id(
        &self,
        _institution_id: &str,
        canvas_course_id: i64,
    ) -> LockerResult<i64> {
        Ok(canvas_course_id)
    }

    fn resolve_or_allocate_child_id(
        &self,
        _entity_kind: &str,
        _scope_id: i64,
        canvas_id: i64,
    ) -> LockerResult<i64> {
        Ok(canvas_id)
    }

    fn get_course_canvas_id(&self, local_course_id: i64) -> LockerResult<Option<i64>> {
        Ok(Some(local_course_id))
    }

    fn get_file_canvas_id(&self, local_file_id: i64) -> LockerResult<Option<i64>> {
        Ok(Some(local_file_id))
    }

    fn institution_display_name(&self, _institution_id: &str) -> Option<String> {
        None
    }

    fn upsert_course_with_canvas_id(
        &self,
        course: &CourseSyncRecord,
        _canvas_course_id: i64,
    ) -> LockerResult<()> {
        self.upsert_course(course)
    }

    fn upsert_module_with_canvas_id(
        &self,
        module: &ModuleRecord,
        _canvas_module_id: i64,
    ) -> LockerResult<()> {
        self.upsert_module(module)
    }

    fn upsert_module_item_with_canvas_id(
        &self,
        item: &ModuleItemRecord,
        _canvas_item_id: i64,
    ) -> LockerResult<()> {
        self.upsert_module_item(item)
    }

    fn upsert_file_with_canvas_id(
        &self,
        file: &FileRecord,
        _canvas_file_id: i64,
    ) -> LockerResult<()> {
        self.upsert_file(file)
    }

    fn upsert_assignment_with_canvas_id(
        &self,
        assignment: &AssignmentRecord,
        _canvas_assignment_id: i64,
    ) -> LockerResult<()> {
        self.upsert_assignment(assignment)
    }

    fn upsert_submission_with_canvas_id(
        &self,
        submission: &SubmissionRecord,
        _canvas_submission_id: i64,
    ) -> LockerResult<()> {
        self.upsert_submission(submission)
    }

    fn upsert_submission_attachment_with_canvas_id(
        &self,
        attachment: &SubmissionAttachmentRecord,
        _canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        self.upsert_submission_attachment(attachment)
    }

    fn upsert_submission_comment_with_canvas_id(
        &self,
        comment: &SubmissionCommentRecord,
        _canvas_comment_id: i64,
    ) -> LockerResult<()> {
        self.upsert_submission_comment(comment)
    }

    fn upsert_post_with_canvas_id(
        &self,
        post: &PostRecord,
        _canvas_post_id: i64,
    ) -> LockerResult<()> {
        self.upsert_post(post)
    }

    fn upsert_post_reply_with_canvas_id(
        &self,
        reply: &PostReplyRecord,
        _canvas_reply_id: i64,
    ) -> LockerResult<()> {
        self.upsert_post_reply(reply)
    }

    fn upsert_sync_run_for_account(
        &self,
        run: &SyncRunRecord,
        _institution_id: Option<&str>,
    ) -> LockerResult<()> {
        self.upsert_sync_run(run)
    }

    /// Returns the most recent persisted sync run record (and its optional `institution_id`),
    /// used to hydrate `SyncOrchestrator::get_status()` on startup or after Demo Vault seeding.
    fn get_latest_sync_run(&self) -> LockerResult<Option<(SyncRunRecord, Option<String>)>> {
        Ok(None)
    }

    // --- External Tools & Submission Comment Attachment Hooks ---

    fn upsert_course_external_tool(&self, _tool: &CourseExternalToolRecord) -> LockerResult<()> {
        Ok(())
    }

    fn list_course_external_tools(
        &self,
        _course_id: i64,
    ) -> LockerResult<Vec<CourseExternalToolRecord>> {
        Ok(Vec::new())
    }

    fn get_submission_comment_attachment_state(
        &self,
        _attachment_id: i64,
    ) -> LockerResult<Option<ExistingFileState>> {
        Ok(None)
    }

    fn upsert_submission_comment_attachment_with_canvas_id(
        &self,
        _attachment: &SubmissionCommentAttachmentRecord,
        _canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        Ok(())
    }

    fn mark_submission_comment_attachment_downloaded(
        &self,
        _attachment_id: i64,
        _local_path: &str,
        _sha256: &str,
        _size_bytes: i64,
    ) -> LockerResult<()> {
        Ok(())
    }

    fn mark_submission_comment_attachment_failed(
        &self,
        _attachment_id: i64,
        _error_message: &str,
    ) -> LockerResult<()> {
        Ok(())
    }

    fn list_course_submission_comment_attachments(
        &self,
        _course_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentAttachmentRecord>> {
        Ok(Vec::new())
    }

    // --- Automatic Two-Way External Platform Reconciliation ---

    fn reconcile_course_links_only(&self, _course_id: i64) -> LockerResult<usize> {
        Ok(0)
    }

    fn reconcile_external_links_for_course(
        &self,
        _vault_root: &Path,
        _course_id: i64,
    ) -> LockerResult<Vec<String>> {
        Ok(Vec::new())
    }

    // --- Fast Incremental Re-Sync Storage Hooks ---

    fn get_endpoint_cache(
        &self,
        _course_id: i64,
        _endpoint: &str,
    ) -> LockerResult<Option<HttpValidators>> {
        Ok(None)
    }

    fn upsert_endpoint_cache(
        &self,
        _course_id: i64,
        _endpoint: &str,
        _validators: &HttpValidators,
    ) -> LockerResult<()> {
        Ok(())
    }

    fn clear_course_endpoint_cache(&self, _course_id: i64) -> LockerResult<()> {
        Ok(())
    }

    fn get_post_last_reply_at(&self, _post_id: i64) -> LockerResult<Option<String>> {
        Ok(None)
    }

    fn set_post_last_reply_at(
        &self,
        _post_id: i64,
        _last_reply_at: Option<&str>,
    ) -> LockerResult<()> {
        Ok(())
    }

    fn list_indexed_submission_attachment_ids(
        &self,
        _course_id: i64,
    ) -> LockerResult<HashSet<i64>> {
        Ok(HashSet::new())
    }

    fn mark_submission_attachment_indexed(&self, _attachment_id: i64) -> LockerResult<()> {
        Ok(())
    }

    fn list_indexed_submission_comment_attachment_ids(
        &self,
        _course_id: i64,
    ) -> LockerResult<HashSet<i64>> {
        Ok(HashSet::new())
    }

    fn mark_submission_comment_attachment_indexed(&self, _attachment_id: i64) -> LockerResult<()> {
        Ok(())
    }

    fn list_indexed_linked_resource_ids(&self, _course_id: i64) -> LockerResult<HashSet<String>> {
        Ok(HashSet::new())
    }

    fn mark_linked_resource_indexed(&self, _resource_id: &str) -> LockerResult<()> {
        Ok(())
    }

    fn reset_course_binary_index_flags(&self, _course_id: i64) -> LockerResult<()> {
        Ok(())
    }
}

// ============================================================================
// Vault Filesystem & Layout Sink (`VaultSink`)
// ============================================================================

#[derive(Debug, Clone)]
pub struct VaultPathContext {
    pub term_name: String,
    pub course_id: i64,
    pub course_code: String,
    pub course_name: String,
    pub module_label: Option<String>,
}

#[derive(Debug, Clone)]
pub enum VaultItemKind {
    Syllabus,
    SyllabusSnapshot {
        course_id: i64,
    },
    Page {
        slug: String,
        title: String,
    },
    PageHtmlMirror {
        slug: String,
        title: String,
    },
    PageSnapshot {
        course_id: i64,
        slug: String,
    },
    CanvasFile {
        file_id: i64,
        folder_path: Option<String>,
        filename: String,
    },
    AssignmentPrompt {
        assignment_id: i64,
        assignment_name: String,
    },
    AssignmentSnapshot {
        course_id: i64,
        assignment_id: i64,
    },
    SubmissionAttachment {
        assignment_id: i64,
        assignment_name: String,
        attachment_id: i64,
        filename: String,
    },
    SubmissionCommentAttachment {
        assignment_id: i64,
        assignment_name: String,
        attachment_id: i64,
        filename: String,
    },
    SubmissionFeedback {
        assignment_id: i64,
        assignment_name: String,
    },
    ExternalSubmissionFile {
        assignment_id: Option<i64>,
        assignment_name: Option<String>,
        standalone_folder: Option<String>,
        platform: String,
        file_id: String,
        filename: String,
    },
    ExternalSubmissionFeedback {
        assignment_id: Option<i64>,
        assignment_name: Option<String>,
        standalone_folder: Option<String>,
        platform: String,
        submission_id: String,
    },
    ExternalResourceFile {
        platform: String,
        subpath: Option<String>,
        resource_key: String,
        filename: String,
    },
    Announcement {
        post_id: i64,
        posted_at: Option<String>,
        title: String,
    },
    Discussion {
        post_id: i64,
        title: String,
    },
    PostSnapshot {
        course_id: i64,
        post_id: i64,
    },
    Quiz {
        quiz_id: i64,
        title: String,
    },
    HarvestedFile {
        resource_id: String,
        filename: String,
    },
    HarvestedArticleMd {
        resource_id: String,
        title: String,
    },
    HarvestedArticleHtmlMirror {
        resource_id: String,
        title: String,
    },
    ArticleSnapshot {
        resource_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenFile {
    pub relative_path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Vault filesystem & layout resolution boundary.
///
/// Implemented in `sync::adapters` over `vault::layout` and `vault::fs_ops`.
pub trait VaultSink: Send + Sync {
    fn vault_root(&self) -> PathBuf;
    fn resolve_path(&self, ctx: &VaultPathContext, kind: VaultItemKind) -> String;
    fn file_exists(&self, rel_path: &str) -> bool;
    fn read_bytes(&self, rel_path: &str) -> LockerResult<Vec<u8>>;
    fn write_bytes(&self, rel_path: &str, bytes: &[u8]) -> LockerResult<WrittenFile>;
    fn create_temp_file_path(&self) -> LockerResult<PathBuf>;
    fn commit_temp_file(&self, temp_path: &Path, rel_path: &str) -> LockerResult<WrittenFile>;
}

// ============================================================================
// Full-Text Search Indexer Sink (`SearchIndexer`)
// ============================================================================

#[derive(Debug, Clone)]
pub struct SearchIndexDocument {
    pub entity_kind: SearchEntityKind,
    pub entity_id: String,
    pub course_id: i64,
    pub course_label: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct BinaryIndexRequest {
    pub entity_kind: SearchEntityKind,
    pub entity_id: String,
    pub course_id: i64,
    pub course_label: String,
    pub title: String,
    pub local_path: String,
    pub content_type: Option<String>,
}

/// Full-text search indexing boundary.
///
/// Implemented in `sync::adapters` over `search::extractor` and `search::fts`.
pub trait SearchIndexer: Send + Sync {
    fn index_document(&self, doc: &SearchIndexDocument) -> LockerResult<()>;
    fn index_binary_file(&self, req: &BinaryIndexRequest) -> LockerResult<()>;
}
