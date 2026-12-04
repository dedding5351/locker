use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

use crate::auth::{normalized_origin_string, CredentialStore};
use crate::canvas::client::{
    is_http_not_found, CanvasClient, CanvasClientConfig, ConditionalResponse, HttpValidators,
};
use crate::canvas::models::{
    CanvasAssignment, CanvasAssignmentGroup, CanvasCourse, CanvasCourseTab,
    CanvasDiscussionAttachment, CanvasDiscussionEntry, CanvasDiscussionTopic, CanvasExternalTool,
    CanvasFile, CanvasFolder, CanvasModule, CanvasModuleItem, CanvasPage, CanvasPageSummary,
    CanvasQuiz, CanvasQuizSubmission, CanvasQuizSubmissionQuestion, CanvasSubmission,
    CanvasSubmissionAttachment,
};
use crate::db::{
    AssignmentExternalMetadata, Database, UpsertAssignment, UpsertContentReference, UpsertCourse,
    UpsertCourseExternalTool, UpsertFile, UpsertLinkedResource, UpsertPage, UpsertPost,
    UpsertSubmission, UpsertSubmissionAttachment, UpsertSubmissionCommentAttachment,
};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AuthMethod, CourseSyncStatus, ExternalPlatformKind, LinkedResourceStatus, LinkedResourceTier,
    PostType, RubricCriterion, RubricRating, SyncRunStatus, SyncStage, VaultSettings,
};
use crate::search::extractor::{extract_text_from_bytes, extract_text_from_file};
use crate::search::fts::{upsert_search_document, SearchDocument};
use crate::sync::ports::{
    AssignmentRecord, BinaryIndexRequest, BoxFuture, CanvasAssignmentData,
    CanvasAssignmentGroupData, CanvasCourseData, CanvasCourseTabData,
    CanvasDiscussionAttachmentData, CanvasExternalToolData, CanvasFileData, CanvasFolderData,
    CanvasModuleData, CanvasModuleItemData, CanvasPageData, CanvasPageSummaryData, CanvasPostData,
    CanvasPostReplyData, CanvasQuizData, CanvasQuizSubmissionData,
    CanvasQuizSubmissionQuestionData, CanvasRubricAssessmentEntry, CanvasSubmissionAttachmentData,
    CanvasSubmissionCommentData, CanvasSubmissionData, CanvasSyncSource, ContentReferenceRecord,
    CourseExternalToolRecord, CourseSyncRecord, ExistingFileState, ExistingPageState, FileRecord,
    LinkedResourceRecord, ModuleItemRecord, ModuleRecord, PageRecord, PostRecord, PostReplyRecord,
    SearchIndexDocument, SearchIndexer, SubmissionAttachmentRecord,
    SubmissionCommentAttachmentRecord, SubmissionCommentRecord, SubmissionRecord,
    SyncCredentialProvider, SyncRunRecord, SyncStorage, VaultItemKind, VaultPathContext, VaultSink,
    WrittenFile,
};
use crate::vault::fs_ops::{atomic_write_bytes, resolve_vault_path, sha256_file};
use crate::vault::layout::{
    announcement_path, article_snapshot_path, assignment_prompt_path, assignment_snapshot_path,
    compute_course_disambiguators, course_root_path_for_info, discussion_path,
    external_reading_path, external_resource_path, external_submission_feedback_path,
    external_submission_file_path, file_path, normalize_rel_path, page_path, page_snapshot_path,
    post_snapshot_path, resolve_collision, sanitize_segment, submission_attachment_path,
    submission_comment_attachment_path, submission_feedback_path, syllabus_path,
    syllabus_snapshot_path, CoursePathInfo, ModulePathInfo,
};

// ============================================================================
// 1. CanvasClientSyncSource (CanvasClient -> CanvasSyncSource)
// ============================================================================

/// Production adapter bridging `crate::canvas::CanvasClient` into `crate::sync::ports::CanvasSyncSource`.
pub struct CanvasClientSyncSource {
    client: Arc<CanvasClient>,
    institution_id: String,
    base_url_str: String,
}

impl CanvasClientSyncSource {
    pub fn new(client: CanvasClient, institution_id: impl Into<String>) -> Self {
        let base_url_str = normalized_origin_string(client.base_url());
        Self {
            client: Arc::new(client),
            institution_id: institution_id.into(),
            base_url_str,
        }
    }

    pub fn from_arc(client: Arc<CanvasClient>, institution_id: impl Into<String>) -> Self {
        let base_url_str = normalized_origin_string(client.base_url());
        Self {
            client,
            institution_id: institution_id.into(),
            base_url_str,
        }
    }

    pub fn client(&self) -> &CanvasClient {
        &self.client
    }
}

impl CanvasSyncSource for CanvasClientSyncSource {
    fn institution_base_url(&self) -> &str {
        &self.base_url_str
    }

    fn fetch_course_detail(&self, course_id: i64) -> BoxFuture<'_, LockerResult<CanvasCourseData>> {
        Box::pin(async move {
            let course = self.client.get_course_with_syllabus(course_id).await?;
            Ok(map_canvas_course(&course, &self.institution_id))
        })
    }

    fn fetch_modules(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleData>>> {
        Box::pin(async move {
            let modules = self.client.list_modules(course_id).await?;
            Ok(modules.into_iter().map(map_canvas_module).collect())
        })
    }

    fn fetch_module_items(
        &self,
        course_id: i64,
        module_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleItemData>>> {
        Box::pin(async move {
            let items = self.client.list_module_items(course_id, module_id).await?;
            Ok(items
                .into_iter()
                .map(|item| map_canvas_module_item(item, module_id))
                .collect())
        })
    }

    fn fetch_pages_list(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPageSummaryData>>> {
        Box::pin(async move {
            let pages = self.client.list_pages(course_id).await?;
            Ok(pages.into_iter().map(map_canvas_page_summary).collect())
        })
    }

    fn fetch_page_body(
        &self,
        course_id: i64,
        slug: &str,
    ) -> BoxFuture<'_, LockerResult<CanvasPageData>> {
        let slug = slug.to_string();
        Box::pin(async move {
            let page = self.client.get_page(course_id, &slug).await?;
            Ok(map_canvas_page(page, &slug))
        })
    }

    fn fetch_folders(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFolderData>>> {
        Box::pin(async move {
            let folders = self.client.list_folders(course_id).await?;
            Ok(folders.into_iter().map(map_canvas_folder).collect())
        })
    }

    fn fetch_files(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFileData>>> {
        Box::pin(async move {
            let files = self.client.list_files(course_id).await?;
            Ok(files.into_iter().map(map_canvas_file).collect())
        })
    }

    fn fetch_file_metadata(&self, file_id: i64) -> BoxFuture<'_, LockerResult<CanvasFileData>> {
        Box::pin(async move {
            let file = self.client.get_file(file_id).await?;
            Ok(map_canvas_file(file))
        })
    }

    fn fetch_assignments_with_submissions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasAssignmentData>>> {
        Box::pin(async move {
            let assignments = self
                .client
                .list_assignments_with_submissions(course_id)
                .await?;
            Ok(assignments.into_iter().map(map_canvas_assignment).collect())
        })
    }

    fn fetch_self_submission(
        &self,
        course_id: i64,
        assignment_id: i64,
    ) -> BoxFuture<'_, LockerResult<Option<CanvasSubmissionData>>> {
        Box::pin(async move {
            match self
                .client
                .get_self_submission(course_id, assignment_id)
                .await
            {
                Ok(sub) => Ok(Some(map_canvas_submission(sub))),
                Err(err) if is_http_not_found(&err) => Ok(None),
                Err(err) => Err(err),
            }
        })
    }

    fn fetch_announcements(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>> {
        Box::pin(async move {
            let topics = self.client.list_announcements(course_id).await?;
            Ok(topics
                .into_iter()
                .map(|t| map_canvas_post(t, PostType::Announcement))
                .collect())
        })
    }

    fn fetch_discussions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>> {
        Box::pin(async move {
            let topics = self.client.list_discussion_topics(course_id).await?;
            Ok(topics
                .into_iter()
                .filter(|t| !t.is_announcement)
                .map(|t| map_canvas_post(t, PostType::Discussion))
                .collect())
        })
    }

    fn fetch_discussion_view(
        &self,
        course_id: i64,
        topic_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostReplyData>>> {
        Box::pin(async move {
            let view = self.client.get_discussion_view(course_id, topic_id).await?;
            let participants: HashMap<i64, String> = view
                .participants
                .into_iter()
                .filter(|p| !p.display_name.trim().is_empty())
                .map(|p| (p.id, p.display_name))
                .collect();

            let mut flattened = Vec::new();
            for entry in view.view {
                flatten_discussion_entry(entry, None, &participants, &mut flattened);
            }
            Ok(flattened)
        })
    }

    fn fetch_quizzes(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizData>>> {
        Box::pin(async move {
            let quizzes = self.client.list_quizzes(course_id).await?;
            Ok(quizzes.into_iter().map(map_canvas_quiz).collect())
        })
    }

    fn fetch_course_tabs(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasCourseTabData>>> {
        Box::pin(async move {
            let tabs = self.client.list_course_tabs(course_id).await?;
            Ok(tabs.into_iter().map(map_canvas_course_tab).collect())
        })
    }

    fn fetch_visible_course_nav_tools(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasExternalToolData>>> {
        Box::pin(async move {
            let tools = self.client.list_visible_course_nav_tools(course_id).await?;
            Ok(tools.into_iter().map(map_canvas_external_tool).collect())
        })
    }

    fn fetch_assignment_groups(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasAssignmentGroupData>>> {
        Box::pin(async move {
            let groups = self.client.list_assignment_groups(course_id).await?;
            Ok(groups
                .into_iter()
                .map(map_canvas_assignment_group)
                .collect())
        })
    }

    fn fetch_front_page(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Option<CanvasPageData>>> {
        Box::pin(async move {
            match self.client.get_front_page(course_id).await {
                Ok(page) => Ok(Some(map_canvas_page(page, "front-page"))),
                Err(err) if is_http_not_found(&err) => Ok(None),
                Err(err) => Err(err),
            }
        })
    }

    fn fetch_quiz_submissions(
        &self,
        course_id: i64,
        quiz_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizSubmissionData>>> {
        Box::pin(async move {
            let subs = self
                .client
                .list_quiz_submissions(course_id, quiz_id)
                .await?;
            Ok(subs.into_iter().map(map_canvas_quiz_submission).collect())
        })
    }

    fn fetch_quiz_submission_questions(
        &self,
        quiz_submission_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizSubmissionQuestionData>>> {
        Box::pin(async move {
            let questions = self
                .client
                .list_quiz_submission_questions(quiz_submission_id)
                .await?;
            Ok(questions
                .into_iter()
                .map(map_canvas_quiz_submission_question)
                .collect())
        })
    }

    fn download_to_path<'a>(
        &'a self,
        download_url: &'a str,
        dest_path: &'a Path,
    ) -> BoxFuture<'a, LockerResult<u64>> {
        Box::pin(async move {
            // Send the HTTP download request and await response headers before creating any
            // local directory or file descriptor so failed/redirecting/DNS-failing requests
            // never hold open file handles or touch disk.
            let stream = self.client.get_bytes_stream(download_url).await?;

            if let Some(parent) = dest_path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let mut file = tokio::fs::File::create(dest_path).await?;
            let write_result = async {
                let meta = stream.write_to(&mut file).await?;
                file.sync_all().await?;
                Ok::<u64, LockerError>(meta.bytes_written)
            }
            .await;

            match write_result {
                Ok(bytes_written) => Ok(bytes_written),
                Err(err) => {
                    drop(file);
                    let _ = tokio::fs::remove_file(dest_path).await;
                    Err(err)
                }
            }
        })
    }

    fn fetch_modules_conditional<'a>(
        &'a self,
        course_id: i64,
        validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasModuleData>>>> {
        Box::pin(async move {
            match self
                .client
                .list_modules_conditional(course_id, validators)
                .await?
            {
                ConditionalResponse::NotModified => Ok(ConditionalResponse::NotModified),
                ConditionalResponse::Modified { data, validators } => {
                    Ok(ConditionalResponse::Modified {
                        data: data.into_iter().map(map_canvas_module).collect(),
                        validators,
                    })
                }
            }
        })
    }

    fn fetch_pages_list_conditional<'a>(
        &'a self,
        course_id: i64,
        validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasPageSummaryData>>>> {
        Box::pin(async move {
            match self
                .client
                .list_pages_conditional(course_id, validators)
                .await?
            {
                ConditionalResponse::NotModified => Ok(ConditionalResponse::NotModified),
                ConditionalResponse::Modified { data, validators } => {
                    Ok(ConditionalResponse::Modified {
                        data: data.into_iter().map(map_canvas_page_summary).collect(),
                        validators,
                    })
                }
            }
        })
    }

    fn fetch_files_conditional<'a>(
        &'a self,
        course_id: i64,
        validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasFileData>>>> {
        Box::pin(async move {
            match self
                .client
                .list_files_conditional(course_id, validators)
                .await?
            {
                ConditionalResponse::NotModified => Ok(ConditionalResponse::NotModified),
                ConditionalResponse::Modified { data, validators } => {
                    Ok(ConditionalResponse::Modified {
                        data: data.into_iter().map(map_canvas_file).collect(),
                        validators,
                    })
                }
            }
        })
    }

    fn fetch_assignments_with_submissions_conditional<'a>(
        &'a self,
        course_id: i64,
        validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasAssignmentData>>>> {
        Box::pin(async move {
            match self
                .client
                .list_assignments_with_submissions_conditional(course_id, validators)
                .await?
            {
                ConditionalResponse::NotModified => Ok(ConditionalResponse::NotModified),
                ConditionalResponse::Modified { data, validators } => {
                    Ok(ConditionalResponse::Modified {
                        data: data.into_iter().map(map_canvas_assignment).collect(),
                        validators,
                    })
                }
            }
        })
    }

    fn fetch_announcements_conditional<'a>(
        &'a self,
        course_id: i64,
        validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasPostData>>>> {
        Box::pin(async move {
            match self
                .client
                .list_announcements_conditional(course_id, validators)
                .await?
            {
                ConditionalResponse::NotModified => Ok(ConditionalResponse::NotModified),
                ConditionalResponse::Modified { data, validators } => {
                    Ok(ConditionalResponse::Modified {
                        data: data
                            .into_iter()
                            .map(|t| map_canvas_post(t, PostType::Announcement))
                            .collect(),
                        validators,
                    })
                }
            }
        })
    }

    fn fetch_discussions_conditional<'a>(
        &'a self,
        course_id: i64,
        validators: Option<&'a HttpValidators>,
    ) -> BoxFuture<'a, LockerResult<ConditionalResponse<Vec<CanvasPostData>>>> {
        Box::pin(async move {
            match self
                .client
                .list_discussion_topics_conditional(course_id, validators)
                .await?
            {
                ConditionalResponse::NotModified => Ok(ConditionalResponse::NotModified),
                ConditionalResponse::Modified { data, validators } => {
                    Ok(ConditionalResponse::Modified {
                        data: data
                            .into_iter()
                            .filter(|t| !t.is_announcement)
                            .map(|t| map_canvas_post(t, PostType::Discussion))
                            .collect(),
                        validators,
                    })
                }
            }
        })
    }
}

fn map_canvas_course(course: &CanvasCourse, institution_id: &str) -> CanvasCourseData {
    CanvasCourseData {
        id: course.id,
        institution_id: institution_id.to_string(),
        course_code: course.display_code(),
        name: course.display_name(),
        term_id: course
            .term
            .as_ref()
            .map(|t| t.id)
            .or(course.enrollment_term_id),
        term_name: course.term_name(),
        enrollment_state: course.derived_enrollment_state(),
        workflow_state: course
            .workflow_state
            .clone()
            .unwrap_or_else(|| "available".to_string()),
        start_at: course.start_at.clone(),
        end_at: course.end_at.clone(),
        instructor_names: course.instructor_names(),
        syllabus_body: course.syllabus_body.clone(),
        raw_json: serde_json::to_string(course).ok(),
    }
}

fn map_canvas_module(module: CanvasModule) -> CanvasModuleData {
    let module_id = module.id;
    let items = module
        .items
        .into_iter()
        .map(|item| map_canvas_module_item(item, module_id))
        .collect();
    CanvasModuleData {
        id: module_id,
        name: module.name,
        position: module.position.unwrap_or(0),
        published: module.published.unwrap_or(true),
        items_count: module.items_count.and_then(|c| usize::try_from(c).ok()),
        items,
    }
}

fn map_canvas_module_item(item: CanvasModuleItem, fallback_module_id: i64) -> CanvasModuleItemData {
    CanvasModuleItemData {
        id: item.id,
        module_id: item.module_id.unwrap_or(fallback_module_id),
        title: item.title,
        item_type: item.item_type,
        position: item.position.unwrap_or(0),
        indent: item.indent.unwrap_or(0),
        content_id: item.content_id,
        page_url: item.page_url,
        external_url: item.external_url,
        html_url: item.html_url,
        sessionless_launch_url: item.url,
    }
}

fn map_canvas_course_tab(tab: CanvasCourseTab) -> CanvasCourseTabData {
    let raw_json = serde_json::to_string(&tab).ok();
    CanvasCourseTabData {
        id: tab.id,
        label: tab.label,
        tab_type: tab.tab_type,
        full_url: tab.full_url,
        html_url: tab.html_url.or(tab.url),
        position: tab.position,
        hidden: tab.hidden.unwrap_or(false),
        raw_json,
    }
}

fn map_canvas_external_tool(tool: CanvasExternalTool) -> CanvasExternalToolData {
    let launch_url = tool.resolved_launch_url();
    let raw_json = serde_json::to_string(&tool).ok();
    CanvasExternalToolData {
        id: tool.id,
        name: tool.name,
        domain: tool.domain,
        launch_url,
        raw_json,
    }
}

fn map_canvas_assignment_group(group: CanvasAssignmentGroup) -> CanvasAssignmentGroupData {
    CanvasAssignmentGroupData {
        id: group.id,
        name: group.name,
        position: group.position,
        group_weight: group.group_weight,
    }
}

fn map_canvas_page_summary(page: CanvasPageSummary) -> CanvasPageSummaryData {
    CanvasPageSummaryData {
        canvas_page_id: page.page_id,
        slug: page.url,
        title: page.title,
        html_url: page.html_url,
        updated_at: page.updated_at.or(page.created_at),
        is_front_page: page.front_page,
    }
}

fn map_canvas_page(page: CanvasPage, fallback_slug: &str) -> CanvasPageData {
    CanvasPageData {
        canvas_page_id: page.page_id,
        slug: if page.url.trim().is_empty() {
            fallback_slug.to_string()
        } else {
            page.url
        },
        title: page.title,
        html_url: page.html_url,
        updated_at: page.updated_at.or(page.created_at),
        body_html: page.body,
        is_front_page: page.front_page,
    }
}

fn map_canvas_folder(folder: CanvasFolder) -> CanvasFolderData {
    let full_name = folder.full_name.unwrap_or_else(|| folder.name.clone());
    CanvasFolderData {
        id: folder.id,
        name: folder.name,
        full_name,
    }
}

fn map_canvas_file(file: CanvasFile) -> CanvasFileData {
    let display_name = if file.display_name.trim().is_empty() {
        file.filename.clone()
    } else {
        file.display_name
    };
    let filename = if file.filename.trim().is_empty() {
        display_name.clone()
    } else {
        file.filename
    };
    CanvasFileData {
        id: file.id,
        folder_id: file.folder_id,
        display_name,
        filename,
        content_type: file
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_string()),
        size_bytes: i64::try_from(file.size).unwrap_or(i64::MAX),
        url: file.url,
        updated_at: file.updated_at.or(file.modified_at).or(file.created_at),
    }
}

fn map_canvas_submission_attachment(
    att: CanvasSubmissionAttachment,
) -> CanvasSubmissionAttachmentData {
    let display_name = if att.display_name.trim().is_empty() {
        att.filename.clone()
    } else {
        att.display_name
    };
    let filename = if att.filename.trim().is_empty() {
        display_name.clone()
    } else {
        att.filename
    };
    CanvasSubmissionAttachmentData {
        id: att.id,
        display_name,
        filename,
        content_type: att
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_string()),
        size_bytes: i64::try_from(att.size).unwrap_or(i64::MAX),
        url: att.url,
        preview_url: att.preview_url,
    }
}

fn map_canvas_discussion_attachment(
    att: CanvasDiscussionAttachment,
) -> CanvasDiscussionAttachmentData {
    let display_name = if att.display_name.trim().is_empty() {
        att.filename.clone()
    } else {
        att.display_name
    };
    let filename = if att.filename.trim().is_empty() {
        display_name.clone()
    } else {
        att.filename
    };
    CanvasDiscussionAttachmentData {
        id: att.id,
        display_name,
        filename,
        content_type: att
            .content_type
            .unwrap_or_else(|| "application/octet-stream".to_string()),
        size_bytes: i64::try_from(att.size).unwrap_or(i64::MAX),
        url: att.url,
    }
}

fn map_canvas_assignment(assign: CanvasAssignment) -> CanvasAssignmentData {
    let rubric = assign
        .rubric
        .into_iter()
        .map(|crit| RubricCriterion {
            id: crit.id,
            description: crit.description,
            long_description: crit.long_description,
            points: crit.points,
            ratings: crit
                .ratings
                .into_iter()
                .map(|r| RubricRating {
                    id: r.id,
                    description: r.description,
                    long_description: r.long_description,
                    points: r.points,
                })
                .collect(),
            earned_points: None,
            earned_rating_id: None,
            comments: None,
        })
        .collect();

    let external_tool_url = assign
        .external_tool_tag_attributes
        .as_ref()
        .and_then(|attr| attr.url.clone())
        .filter(|s| !s.trim().is_empty());
    let external_tool_id = assign
        .external_tool_tag_attributes
        .as_ref()
        .and_then(|attr| attr.content_id);

    CanvasAssignmentData {
        id: assign.id,
        name: assign.name,
        html_url: assign.html_url,
        due_at: assign.due_at,
        points_possible: assign.points_possible,
        submission_types: assign.submission_types,
        rubric,
        updated_at: assign.updated_at,
        description_html: assign.description,
        external_tool_url,
        external_tool_id,
        is_quiz_lti: assign.is_quiz_lti_assignment,
        quiz_id: assign.quiz_id,
        assignment_group_id: assign.assignment_group_id,
        annotatable_attachment_id: assign.annotatable_attachment_id,
        turnitin_enabled: assign.turnitin_enabled.unwrap_or(false),
        submission: assign.submission.map(map_canvas_submission),
    }
}

fn map_canvas_submission(sub: CanvasSubmission) -> CanvasSubmissionData {
    let rubric_assessment = sub
        .rubric_assessment
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                CanvasRubricAssessmentEntry {
                    points: v.points,
                    rating_id: v.rating_id,
                    comments: v.comments,
                },
            )
        })
        .collect();

    let mut seen_att_ids = HashSet::new();
    let mut attachments: Vec<CanvasSubmissionAttachmentData> = Vec::new();
    for att in sub.attachments {
        if seen_att_ids.insert(att.id) {
            attachments.push(map_canvas_submission_attachment(att));
        }
    }
    // Preserve any unique attachments from prior attempts in `submission_history`.
    for prior in sub.submission_history {
        for att in prior.attachments {
            if seen_att_ids.insert(att.id) {
                attachments.push(map_canvas_submission_attachment(att));
            }
        }
    }

    let comments = sub
        .submission_comments
        .into_iter()
        .map(|c| {
            let comment_attachments = c
                .attachments
                .into_iter()
                .map(map_canvas_submission_attachment)
                .collect();
            CanvasSubmissionCommentData {
                id: c.id,
                author_name: if c.author_name.trim().is_empty() {
                    "Instructor".to_string()
                } else {
                    c.author_name
                },
                author_id: c.author_id,
                created_at: c.created_at,
                comment_text: c.comment,
                attachments: comment_attachments,
            }
        })
        .collect();

    let discussion_entry_htmls: Vec<String> = sub
        .discussion_entries
        .into_iter()
        .filter_map(|e| e.message)
        .filter(|m| !m.trim().is_empty())
        .collect();

    let media_comment_url = sub
        .media_comment
        .as_ref()
        .and_then(|mc| mc.url.clone())
        .filter(|s| !s.trim().is_empty());

    CanvasSubmissionData {
        id: sub.id,
        attempt: sub.attempt,
        workflow_state: sub.workflow_state,
        submission_type: sub.submission_type,
        submitted_at: sub.submitted_at,
        graded_at: sub.graded_at,
        score: sub.score,
        grade: sub.grade,
        late: sub.late,
        missing: sub.missing,
        body_html: sub.body,
        submitted_url: sub.url,
        external_tool_url: sub.external_tool_url,
        preview_url: sub.preview_url,
        media_comment_url,
        discussion_entry_htmls,
        rubric_assessment,
        attachments,
        comments,
    }
}

fn map_canvas_post(topic: CanvasDiscussionTopic, post_type: PostType) -> CanvasPostData {
    let author_name = topic.resolved_author_name().map(str::to_owned);
    let attachments = topic
        .attachments
        .into_iter()
        .map(map_canvas_discussion_attachment)
        .collect();
    CanvasPostData {
        id: topic.id,
        post_type,
        title: topic.title,
        author_name,
        posted_at: topic.posted_at.or(topic.created_at),
        last_reply_at: topic.last_reply_at,
        discussion_subentry_count: topic.discussion_subentry_count,
        html_url: topic.html_url,
        message_html: topic.message,
        attachments,
    }
}

fn flatten_discussion_entry(
    entry: CanvasDiscussionEntry,
    parent_id: Option<i64>,
    participants: &HashMap<i64, String>,
    out: &mut Vec<CanvasPostReplyData>,
) {
    let author_name = entry
        .user_name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            entry
                .user_id
                .and_then(|uid| participants.get(&uid).cloned())
        });

    let resolved_parent = entry.parent_id.or(parent_id);
    let entry_id = entry.id;
    let attachment = entry.attachment.map(map_canvas_discussion_attachment);
    if let Some(msg) = entry.message {
        out.push(CanvasPostReplyData {
            id: entry_id,
            parent_reply_id: resolved_parent,
            author_name,
            created_at: entry.created_at.or(entry.updated_at),
            message_html: msg,
            attachment,
        });
    } else if attachment.is_some() {
        out.push(CanvasPostReplyData {
            id: entry_id,
            parent_reply_id: resolved_parent,
            author_name,
            created_at: entry.created_at.or(entry.updated_at),
            message_html: String::new(),
            attachment,
        });
    }

    for child in entry.replies {
        flatten_discussion_entry(child, Some(entry_id), participants, out);
    }
}

fn map_canvas_quiz(quiz: CanvasQuiz) -> CanvasQuizData {
    CanvasQuizData {
        id: quiz.id,
        title: quiz.title,
        html_url: quiz.html_url,
        description_html: quiz.description,
        due_at: quiz.due_at,
        points_possible: quiz.points_possible,
        assignment_id: quiz.assignment_id,
    }
}

fn map_canvas_quiz_submission(sub: CanvasQuizSubmission) -> CanvasQuizSubmissionData {
    CanvasQuizSubmissionData {
        id: sub.id,
        quiz_id: sub.quiz_id,
        submission_id: sub.submission_id,
        attempt: sub.attempt,
        score: sub.score,
        kept_score: sub.kept_score,
        quiz_points_possible: sub.quiz_points_possible,
        workflow_state: sub.workflow_state,
        finished_at: sub.finished_at,
        html_url: sub.html_url,
    }
}

fn map_canvas_quiz_submission_question(
    q: CanvasQuizSubmissionQuestion,
) -> CanvasQuizSubmissionQuestionData {
    let answer_text = resolve_quiz_answer_text(q.answer.as_ref(), q.answers.as_ref());
    let correct = q.correct.as_ref().and_then(|v| match v {
        serde_json::Value::Bool(b) => Some(if *b { "Correct" } else { "Incorrect" }.to_string()),
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    });
    let mut comments = Vec::new();
    for c in [q.neutral_comments, q.correct_comments, q.incorrect_comments]
        .into_iter()
        .flatten()
    {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            comments.push(trimmed.to_string());
        }
    }

    CanvasQuizSubmissionQuestionData {
        id: q.id,
        position: q.position,
        question_name: q.question_name,
        question_type: q.question_type,
        question_text: q.question_text,
        points_possible: q.points_possible,
        answer_text,
        correct,
        comments,
    }
}

fn resolve_quiz_answer_text(
    answer: Option<&serde_json::Value>,
    choices: Option<&serde_json::Value>,
) -> Option<String> {
    let ans = answer?;
    if ans.is_null() {
        return None;
    }

    // If `answer` is an answer ID matching one of the `answers` choices array, resolve its human label.
    if let Some(arr) = choices.and_then(|c| c.as_array()) {
        if let Some(ans_id) = ans.as_i64() {
            for item in arr {
                if item.get("id").and_then(|v| v.as_i64()) == Some(ans_id) {
                    if let Some(txt) = item
                        .get("text")
                        .or_else(|| item.get("html"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        return Some(txt.trim().to_string());
                    }
                }
            }
        }
    }

    match ans {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .filter_map(|v| resolve_quiz_answer_text(Some(v), choices))
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        }
        serde_json::Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| {
                    let rendered = match v {
                        serde_json::Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    format!("{k}: {rendered}")
                })
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("; "))
            }
        }
        serde_json::Value::Null => None,
    }
}

// ============================================================================
// 2. KeychainCredentialProvider (CredentialStore + Database -> SyncCredentialProvider)
// ============================================================================

/// Loads fresh Canvas credentials from the configured `CredentialStore` (OS Keychain in production,
/// `MemoryCredentialStore` in tests) for the active SQLite institution so `SyncOrchestrator::resume()`
/// automatically picks up newly refreshed SSO cookies.
pub struct KeychainCredentialProvider {
    credential_store: Arc<dyn CredentialStore>,
    db: Database,
    client_config: CanvasClientConfig,
}

impl KeychainCredentialProvider {
    pub fn new(
        credential_store: Arc<dyn CredentialStore>,
        db: Database,
        allow_localhost_http: bool,
    ) -> Self {
        let client_config = CanvasClientConfig {
            allow_localhost_http,
            ..CanvasClientConfig::default()
        };
        Self {
            credential_store,
            db,
            client_config,
        }
    }

    pub fn with_client_config(
        credential_store: Arc<dyn CredentialStore>,
        db: Database,
        client_config: CanvasClientConfig,
    ) -> Self {
        Self {
            credential_store,
            db,
            client_config,
        }
    }

    /// Constructs a live authenticated `CanvasClient` for a specific Canvas `account_id`.
    pub fn build_canvas_client_for_account(
        &self,
        account_id: &str,
    ) -> LockerResult<(CanvasClient, String)> {
        let Some(inst) = self.db.get_institution(account_id)? else {
            return Err(LockerError::invalid_input(format!(
                "Canvas account `{account_id}` not found"
            )));
        };

        if inst.auth_method == AuthMethod::Demo {
            return Err(LockerError::invalid_input(
                "Demo Vault is offline and does not connect to a live Canvas server",
            ));
        }

        if inst.is_disconnected {
            return Err(LockerError::auth_required(format!(
                "Account `{}` is disconnected — please sign in again",
                inst.display_name
            )));
        }

        let Some(credential) = self.credential_store.load(&inst.id)? else {
            return Err(LockerError::auth_required(format!(
                "Saved Canvas credentials for `{}` are missing — please sign in again",
                inst.display_name
            )));
        };

        let client = CanvasClient::with_config(credential, self.client_config.clone())?;
        Ok((client, inst.id))
    }

    /// Constructs a live authenticated `CanvasClient` (plus active institution ID) for IPC calls
    /// such as `sync_fetch_remote_courses` when no explicit `account_id` is provided.
    pub fn build_canvas_client(&self) -> LockerResult<(CanvasClient, String)> {
        let Some(inst) = self.db.get_active_institution_record()? else {
            return Err(LockerError::auth_required(
                "Connect your Canvas account before syncing",
            ));
        };
        self.build_canvas_client_for_account(&inst.id)
    }
}

impl SyncCredentialProvider for KeychainCredentialProvider {
    fn build_canvas_source(&self) -> BoxFuture<'_, LockerResult<Arc<dyn CanvasSyncSource>>> {
        Box::pin(async move {
            let (client, inst_id) = self.build_canvas_client()?;
            Ok(Arc::new(CanvasClientSyncSource::new(client, inst_id)) as Arc<dyn CanvasSyncSource>)
        })
    }

    fn build_canvas_source_for_account(
        &self,
        account_id: &str,
    ) -> BoxFuture<'_, LockerResult<Arc<dyn CanvasSyncSource>>> {
        let account_id = account_id.to_string();
        Box::pin(async move {
            let (client, inst_id) = self.build_canvas_client_for_account(&account_id)?;
            Ok(Arc::new(CanvasClientSyncSource::new(client, inst_id)) as Arc<dyn CanvasSyncSource>)
        })
    }

    fn institution_url(&self) -> String {
        self.db
            .get_active_institution()
            .ok()
            .flatten()
            .map(|inst| inst.base_url)
            .unwrap_or_default()
    }

    fn institution_url_for_account(&self, account_id: &str) -> String {
        self.db
            .get_institution(account_id)
            .ok()
            .flatten()
            .map(|inst| inst.base_url)
            .unwrap_or_else(|| self.institution_url())
    }

    fn account_display_name(&self, account_id: &str) -> Option<String> {
        self.db
            .get_institution(account_id)
            .ok()
            .flatten()
            .map(|inst| inst.display_name)
    }

    fn account_auth_method(&self, account_id: &str) -> Option<AuthMethod> {
        self.db
            .get_institution(account_id)
            .ok()
            .flatten()
            .map(|inst| inst.auth_method)
    }

    fn active_account_id(&self) -> Option<String> {
        self.db
            .get_active_institution_record()
            .ok()
            .flatten()
            .map(|inst| inst.id)
    }

    fn is_account_disconnected_or_hidden(&self, account_id: &str) -> bool {
        self.db
            .get_institution(account_id)
            .ok()
            .flatten()
            .map(|inst| inst.is_disconnected || inst.is_hidden)
            .unwrap_or(false)
    }

    fn mark_account_session_expired(&self, account_id: &str) -> LockerResult<()> {
        let _ = self.db.set_institution_session_expired(account_id, true)?;
        Ok(())
    }
}

// ============================================================================
// 3. DatabaseSyncStorage (crate::db::Database -> SyncStorage)
// ============================================================================

/// SQLite-backed implementation of `crate::sync::ports::SyncStorage`.
pub struct DatabaseSyncStorage {
    db: Database,
}

impl DatabaseSyncStorage {
    pub fn new(db: Database) -> Self {
        Self { db }
    }
}

impl SyncStorage for DatabaseSyncStorage {
    fn get_vault_settings(&self) -> LockerResult<VaultSettings> {
        self.db.get_vault_settings()
    }

    fn get_course_record(&self, course_id: i64) -> LockerResult<Option<CourseSyncRecord>> {
        let Some(c) = self.db.get_course_record(course_id)? else {
            return Ok(None);
        };
        let raw_json: Option<String> = self.db.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT raw_json FROM courses WHERE id = ?1",
                    params![course_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten())
        })?;
        Ok(Some(CourseSyncRecord {
            id: c.id,
            institution_id: c.institution_id,
            course_code: c.course_code,
            name: c.name,
            term_id: c.term_id,
            term_name: c.term_name,
            enrollment_state: c.enrollment_state,
            workflow_state: c.workflow_state,
            start_at: c.start_at,
            end_at: c.end_at,
            instructor_names: c.instructor_names,
            syllabus_html: c.syllabus_html,
            syllabus_md_path: c.syllabus_md_path,
            accent_hue: c.accent_hue,
            selected_for_sync: c.selected_for_sync,
            sync_status: c.sync_status,
            last_synced_at: c.last_synced_at,
            raw_json,
        }))
    }

    fn upsert_course(&self, course: &CourseSyncRecord) -> LockerResult<()> {
        self.db.upsert_course(&UpsertCourse {
            id: course.id,
            institution_id: course.institution_id.clone(),
            course_code: course.course_code.clone(),
            name: course.name.clone(),
            term_id: course.term_id,
            term_name: course.term_name.clone(),
            enrollment_state: course.enrollment_state,
            workflow_state: course.workflow_state.clone(),
            start_at: course.start_at.clone(),
            end_at: course.end_at.clone(),
            instructor_names: course.instructor_names.clone(),
            syllabus_html: course.syllabus_html.clone(),
            syllabus_md_path: course.syllabus_md_path.clone(),
            accent_hue: Some(course.accent_hue),
            selected_for_sync: course.selected_for_sync,
            sync_status: course.sync_status,
            last_synced_at: course.last_synced_at.clone(),
            raw_json: course.raw_json.clone(),
        })
    }

    fn update_course_sync_status(
        &self,
        course_id: i64,
        status: CourseSyncStatus,
        last_synced_at: Option<&str>,
    ) -> LockerResult<()> {
        self.db
            .update_course_sync_status(course_id, status, last_synced_at)
    }

    fn update_course_syllabus(
        &self,
        course_id: i64,
        syllabus_html: Option<&str>,
        syllabus_md_path: Option<&str>,
    ) -> LockerResult<()> {
        self.db
            .update_course_syllabus(course_id, syllabus_html, syllabus_md_path)
    }

    fn upsert_module(&self, module: &ModuleRecord) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO modules (id, course_id, name, position, published)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                     course_id = excluded.course_id,
                     name = excluded.name,
                     position = excluded.position,
                     published = excluded.published",
                params![
                    module.id,
                    module.course_id,
                    module.name,
                    module.position,
                    i64::from(module.published),
                ],
            )?;
            Ok(())
        })
    }

    fn upsert_module_item(&self, item: &ModuleItemRecord) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO module_items (
                    id, module_id, course_id, title, item_type, position, indent,
                    content_id, page_url, external_url, html_url, sessionless_launch_url, linked_resource_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                     module_id = excluded.module_id,
                     course_id = excluded.course_id,
                     title = excluded.title,
                     item_type = excluded.item_type,
                     position = excluded.position,
                     indent = excluded.indent,
                     content_id = excluded.content_id,
                     page_url = excluded.page_url,
                     external_url = excluded.external_url,
                     html_url = COALESCE(excluded.html_url, module_items.html_url),
                     sessionless_launch_url = COALESCE(excluded.sessionless_launch_url, module_items.sessionless_launch_url),
                     linked_resource_id = COALESCE(excluded.linked_resource_id, module_items.linked_resource_id)",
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
                    item.html_url,
                    item.sessionless_launch_url,
                    item.linked_resource_id,
                ],
            )?;
            Ok(())
        })
    }

    fn update_module_item_linked_resource(
        &self,
        item_id: i64,
        resource_id: &str,
    ) -> LockerResult<()> {
        self.db
            .set_module_item_linked_resource(item_id, Some(resource_id))
    }

    fn list_course_modules(&self, course_id: i64) -> LockerResult<Vec<ModuleRecord>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, name, position, published
                 FROM modules
                 WHERE course_id = ?1
                 ORDER BY position ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |r| {
                Ok(ModuleRecord {
                    id: r.get(0)?,
                    course_id: r.get(1)?,
                    name: r.get(2)?,
                    position: r.get(3)?,
                    published: r.get::<_, i64>(4)? != 0,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn list_course_module_items(&self, course_id: i64) -> LockerResult<Vec<ModuleItemRecord>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, module_id, course_id, title, item_type, position, indent,
                        content_id, page_url, external_url, html_url, sessionless_launch_url, linked_resource_id
                 FROM module_items
                 WHERE course_id = ?1
                 ORDER BY position ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |r| {
                Ok(ModuleItemRecord {
                    id: r.get(0)?,
                    module_id: r.get(1)?,
                    course_id: r.get(2)?,
                    title: r.get(3)?,
                    item_type: r.get(4)?,
                    position: r.get(5)?,
                    indent: r.get(6)?,
                    content_id: r.get(7)?,
                    page_url: r.get(8)?,
                    external_url: r.get(9)?,
                    html_url: r.get(10)?,
                    sessionless_launch_url: r.get(11)?,
                    linked_resource_id: r.get(12)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn get_page_state(
        &self,
        course_id: i64,
        slug: &str,
    ) -> LockerResult<Option<ExistingPageState>> {
        let page_id = format!("{course_id}:{slug}");
        let Some(p) = self.db.get_page_by_id(&page_id)? else {
            return Ok(None);
        };
        Ok(Some(ExistingPageState {
            updated_at: p.updated_at,
            local_md_path: p.local_md_path,
            snapshot_path: p.snapshot_path,
        }))
    }

    fn upsert_page(&self, page: &PageRecord) -> LockerResult<()> {
        self.db.upsert_page(&UpsertPage {
            id: page.id.clone(),
            course_id: page.course_id,
            canvas_page_id: page.canvas_page_id,
            slug: page.slug.clone(),
            title: page.title.clone(),
            html_url: page.html_url.clone(),
            updated_at: page.updated_at.clone(),
            local_md_path: page.local_md_path.clone(),
            snapshot_path: page.snapshot_path.clone(),
            body_markdown: page.body_markdown.clone(),
            is_front_page: page.is_front_page,
        })
    }

    fn list_course_pages(&self, course_id: i64) -> LockerResult<Vec<PageRecord>> {
        Ok(self
            .db
            .list_course_pages(course_id)?
            .into_iter()
            .map(|p| PageRecord {
                id: p.id,
                course_id: p.course_id,
                canvas_page_id: p.canvas_page_id,
                slug: p.slug,
                title: p.title,
                html_url: p.html_url,
                updated_at: p.updated_at,
                local_md_path: p.local_md_path,
                snapshot_path: p.snapshot_path,
                body_markdown: p.body_markdown,
                is_front_page: p.is_front_page,
            })
            .collect())
    }

    fn get_file_state(&self, file_id: i64) -> LockerResult<Option<ExistingFileState>> {
        let Some(f) = self.db.get_file(file_id)? else {
            return Ok(None);
        };
        Ok(Some(ExistingFileState {
            canvas_updated_at: f.canvas_updated_at,
            size_bytes: f.size_bytes,
            local_path: f.local_path,
            sha256: f.sha256,
            download_status: f.download_status,
            extracted_text_indexed: f.extracted_text_indexed,
        }))
    }

    fn upsert_file(&self, file: &FileRecord) -> LockerResult<()> {
        self.db.upsert_file(&UpsertFile {
            id: file.id,
            course_id: file.course_id,
            folder_path: file.folder_path.clone(),
            display_name: file.display_name.clone(),
            filename: file.filename.clone(),
            content_type: file.content_type.clone(),
            size_bytes: file.size_bytes,
            source_url: file.source_url.clone(),
            canvas_updated_at: file.canvas_updated_at.clone(),
            discovered_via: file.discovered_via.clone(),
            local_path: file.local_path.clone(),
            sha256: file.sha256.clone(),
            download_status: file.download_status.clone(),
            error_message: file.error_message.clone(),
        })
    }

    fn mark_file_downloaded(
        &self,
        file_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE files
                 SET local_path = ?2,
                     sha256 = ?3,
                     size_bytes = CASE WHEN ?4 > 0 THEN ?4 ELSE size_bytes END,
                     download_status = 'downloaded',
                     error_message = NULL
                 WHERE id = ?1",
                params![file_id, local_path, sha256, size_bytes],
            )?;
            Ok(())
        })
    }

    fn mark_file_failed(&self, file_id: i64, error_message: &str) -> LockerResult<()> {
        self.db
            .update_file_download(file_id, None, None, "failed", Some(error_message))
    }

    fn mark_file_indexed(&self, file_id: i64) -> LockerResult<()> {
        self.db.mark_file_indexed(file_id, true)
    }

    fn list_course_files(&self, course_id: i64) -> LockerResult<Vec<FileRecord>> {
        Ok(self
            .db
            .list_course_files(course_id)?
            .into_iter()
            .map(|f| FileRecord {
                id: f.id,
                course_id: f.course_id,
                folder_path: f.folder_path,
                display_name: f.display_name,
                filename: f.filename,
                content_type: f.content_type,
                size_bytes: f.size_bytes,
                source_url: f.source_url,
                canvas_updated_at: f.canvas_updated_at,
                discovered_via: f.discovered_via,
                local_path: f.local_path,
                sha256: f.sha256,
                download_status: f.download_status,
                error_message: f.error_message,
                extracted_text_indexed: f.extracted_text_indexed,
            })
            .collect())
    }

    fn upsert_assignment(&self, assignment: &AssignmentRecord) -> LockerResult<()> {
        let submission_types: Vec<String> =
            serde_json::from_str(&assignment.submission_types_json).unwrap_or_default();
        self.db.upsert_assignment(&UpsertAssignment {
            id: assignment.id,
            course_id: assignment.course_id,
            name: assignment.name.clone(),
            html_url: assignment.html_url.clone(),
            due_at: assignment.due_at.clone(),
            points_possible: assignment.points_possible,
            submission_types,
            rubric_json: assignment.rubric_json.clone(),
            updated_at: assignment.updated_at.clone(),
            local_md_path: assignment.local_md_path.clone(),
            snapshot_path: assignment.snapshot_path.clone(),
            description_md: assignment.description_md.clone(),
        })?;
        self.db.update_assignment_external_metadata(
            assignment.id,
            &AssignmentExternalMetadata {
                external_tool_url: assignment.external_tool_url.clone(),
                external_platform: assignment
                    .external_platform
                    .as_deref()
                    .and_then(ExternalPlatformKind::from_str_opt),
                is_quiz_lti: assignment.is_quiz_lti,
                quiz_id: assignment.quiz_id,
                assignment_group_name: assignment.assignment_group_name.clone(),
            },
        )
    }

    fn list_course_assignments(&self, course_id: i64) -> LockerResult<Vec<AssignmentRecord>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, name, html_url, due_at, points_possible,
                        submission_types, rubric_json, updated_at,
                        local_md_path, snapshot_path, description_md,
                        external_tool_url, external_platform, is_quiz_lti, quiz_id, assignment_group_name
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
                    submission_types_json: st_json.unwrap_or_else(|| "[]".to_string()),
                    rubric_json: row.get(7)?,
                    updated_at: row.get(8)?,
                    local_md_path: row.get(9)?,
                    snapshot_path: row.get(10)?,
                    description_md: row.get(11)?,
                    external_tool_url: row.get(12)?,
                    external_platform: row.get(13)?,
                    is_quiz_lti: row.get::<_, i64>(14)? != 0,
                    quiz_id: row.get(15)?,
                    assignment_group_name: row.get(16)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn upsert_submission(&self, submission: &SubmissionRecord) -> LockerResult<()> {
        self.db.upsert_submission(&UpsertSubmission {
            id: submission.id,
            assignment_id: submission.assignment_id,
            course_id: submission.course_id,
            attempt: submission.attempt,
            workflow_state: submission.workflow_state.clone(),
            submission_type: submission.submission_type.clone(),
            submitted_at: submission.submitted_at.clone(),
            graded_at: submission.graded_at.clone(),
            score: submission.score,
            grade: submission.grade.clone(),
            late: submission.late,
            missing: submission.missing,
            body_html: submission.body_html.clone(),
            body_md: submission.body_md.clone(),
            submitted_url: submission.submitted_url.clone(),
            rubric_assessment_json: submission.rubric_assessment_json.clone(),
            feedback_md_path: submission.feedback_md_path.clone(),
        })
    }

    fn list_course_submissions(&self, course_id: i64) -> LockerResult<Vec<SubmissionRecord>> {
        Ok(self
            .db
            .list_course_submission_records(course_id)?
            .into_iter()
            .map(|s| SubmissionRecord {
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
                rubric_assessment_json: s.rubric_assessment_json,
                feedback_md_path: s.feedback_md_path,
            })
            .collect())
    }

    fn get_submission_attachment_state(
        &self,
        attachment_id: i64,
    ) -> LockerResult<Option<ExistingFileState>> {
        self.db.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT size_bytes, local_path, sha256, download_status
                     FROM submission_attachments WHERE id = ?1",
                    params![attachment_id],
                    |r| {
                        Ok(ExistingFileState {
                            canvas_updated_at: None,
                            size_bytes: r.get(0)?,
                            local_path: r.get(1)?,
                            sha256: r.get(2)?,
                            download_status: r.get(3)?,
                            extracted_text_indexed: false,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    fn upsert_submission_attachment(
        &self,
        attachment: &SubmissionAttachmentRecord,
    ) -> LockerResult<()> {
        self.db
            .upsert_submission_attachment(&UpsertSubmissionAttachment {
                id: attachment.id,
                submission_id: attachment.submission_id,
                assignment_id: attachment.assignment_id,
                course_id: attachment.course_id,
                display_name: attachment.display_name.clone(),
                filename: attachment.filename.clone(),
                content_type: attachment.content_type.clone(),
                size_bytes: attachment.size_bytes,
                source_url: attachment.source_url.clone(),
                local_path: attachment.local_path.clone(),
                sha256: attachment.sha256.clone(),
                download_status: attachment.download_status.clone(),
                error_message: attachment.error_message.clone(),
            })
    }

    fn mark_submission_attachment_downloaded(
        &self,
        attachment_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE submission_attachments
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

    fn mark_submission_attachment_failed(
        &self,
        attachment_id: i64,
        error_message: &str,
    ) -> LockerResult<()> {
        self.db.update_submission_attachment_download(
            attachment_id,
            None,
            None,
            "failed",
            Some(error_message),
        )
    }

    fn list_course_submission_attachments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionAttachmentRecord>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, submission_id, assignment_id, course_id, display_name, filename,
                        content_type, size_bytes, source_url, local_path, sha256,
                        download_status, error_message
                 FROM submission_attachments
                 WHERE course_id = ?1
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], |r| {
                Ok(SubmissionAttachmentRecord {
                    id: r.get(0)?,
                    submission_id: r.get(1)?,
                    assignment_id: r.get(2)?,
                    course_id: r.get(3)?,
                    display_name: r.get(4)?,
                    filename: r.get(5)?,
                    content_type: r.get(6)?,
                    size_bytes: r.get(7)?,
                    source_url: r.get(8)?,
                    local_path: r.get(9)?,
                    sha256: r.get(10)?,
                    download_status: r.get(11)?,
                    error_message: r.get(12)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn upsert_submission_comment(&self, comment: &SubmissionCommentRecord) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO submission_comments (
                    id, submission_id, author_name, author_id, created_at, comment_text
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     author_name = excluded.author_name,
                     author_id = excluded.author_id,
                     created_at = excluded.created_at,
                     comment_text = excluded.comment_text",
                params![
                    comment.id,
                    comment.submission_id,
                    comment.author_name,
                    comment.author_id,
                    comment.created_at,
                    comment.comment_text,
                ],
            )?;
            Ok(())
        })
    }

    fn list_submission_comments(
        &self,
        submission_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentRecord>> {
        Ok(self
            .db
            .list_submission_comments(submission_id)?
            .into_iter()
            .map(|c| SubmissionCommentRecord {
                id: c.id,
                submission_id: c.submission_id,
                author_name: c.author_name,
                author_id: c.author_id,
                created_at: c.created_at,
                comment_text: c.comment_text,
            })
            .collect())
    }

    fn upsert_post(&self, post: &PostRecord) -> LockerResult<()> {
        self.db.upsert_post(&UpsertPost {
            id: post.id,
            course_id: post.course_id,
            post_type: post.post_type,
            title: post.title.clone(),
            author_name: post.author_name.clone(),
            posted_at: post.posted_at.clone(),
            html_url: post.html_url.clone(),
            body_markdown: post.body_markdown.clone(),
            local_md_path: post.local_md_path.clone(),
            snapshot_path: post.snapshot_path.clone(),
            reply_count: post.reply_count,
        })
    }

    fn list_course_posts(&self, course_id: i64) -> LockerResult<Vec<PostRecord>> {
        Ok(self
            .db
            .list_course_post_records(course_id)?
            .into_iter()
            .map(|p| PostRecord {
                id: p.id,
                course_id: p.course_id,
                post_type: p.post_type,
                title: p.title,
                author_name: p.author_name,
                posted_at: p.posted_at,
                html_url: p.html_url,
                body_markdown: p.body_markdown,
                local_md_path: p.local_md_path,
                snapshot_path: p.snapshot_path,
                reply_count: p.reply_count,
            })
            .collect())
    }

    fn upsert_post_reply(&self, reply: &PostReplyRecord) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO post_replies (
                    id, post_id, parent_reply_id, author_name, created_at, message_md
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     parent_reply_id = excluded.parent_reply_id,
                     author_name = excluded.author_name,
                     created_at = excluded.created_at,
                     message_md = excluded.message_md",
                params![
                    reply.id,
                    reply.post_id,
                    reply.parent_reply_id,
                    reply.author_name,
                    reply.created_at,
                    reply.message_md,
                ],
            )?;
            Ok(())
        })
    }

    fn list_post_replies(&self, post_id: i64) -> LockerResult<Vec<PostReplyRecord>> {
        Ok(self
            .db
            .list_post_replies(post_id)?
            .into_iter()
            .map(|r| PostReplyRecord {
                id: r.id,
                post_id: r.post_id,
                parent_reply_id: r.parent_reply_id,
                author_name: r.author_name,
                created_at: r.created_at,
                message_md: r.message_md,
            })
            .collect())
    }

    fn get_linked_resource(&self, resource_id: &str) -> LockerResult<Option<LinkedResourceRecord>> {
        self.db.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, course_id, original_url, final_url, title, anchor_text,
                            tier, status, content_type, size_bytes, local_path, snapshot_path,
                            reading_time_min, http_status, error_message, fetched_at
                     FROM linked_resources WHERE id = ?1",
                    params![resource_id],
                    row_to_linked_resource_record,
                )
                .optional()?;
            Ok(row)
        })
    }

    fn upsert_linked_resource(&self, resource: &LinkedResourceRecord) -> LockerResult<()> {
        self.db.upsert_linked_resource(&UpsertLinkedResource {
            id: resource.id.clone(),
            course_id: resource.course_id,
            original_url: resource.original_url.clone(),
            final_url: resource.final_url.clone(),
            title: resource.title.clone(),
            anchor_text: resource.anchor_text.clone(),
            tier: resource.tier,
            status: resource.status,
            content_type: resource.content_type.clone(),
            size_bytes: resource.size_bytes,
            local_path: resource.local_path.clone(),
            snapshot_path: resource.snapshot_path.clone(),
            reading_time_min: resource.reading_time_min,
            http_status: resource.http_status,
            error_message: resource.error_message.clone(),
            fetched_at: resource.fetched_at.clone(),
        })
    }

    fn list_course_linked_resources(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<LinkedResourceRecord>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, course_id, original_url, final_url, title, anchor_text,
                        tier, status, content_type, size_bytes, local_path, snapshot_path,
                        reading_time_min, http_status, error_message, fetched_at
                 FROM linked_resources
                 WHERE course_id = ?1
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![course_id], row_to_linked_resource_record)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn upsert_content_reference(&self, reference: &ContentReferenceRecord) -> LockerResult<()> {
        self.db.upsert_content_reference(&UpsertContentReference {
            course_id: reference.course_id,
            source_kind: reference.source_kind.clone(),
            source_id: reference.source_id.clone(),
            target_kind: reference.target_kind.clone(),
            target_id: reference.target_id.clone(),
            link_label: reference.link_label.clone(),
        })
    }

    fn upsert_sync_run(&self, run: &SyncRunRecord) -> LockerResult<()> {
        let status_str = sync_run_status_to_str(run.status);
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_runs (
                    id, started_at, finished_at, status, courses_total, courses_done,
                    files_downloaded, articles_archived, bookmarks_saved, warnings_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(id) DO UPDATE SET
                     finished_at = COALESCE(excluded.finished_at, sync_runs.finished_at),
                     status = excluded.status,
                     courses_total = excluded.courses_total,
                     courses_done = excluded.courses_done,
                     files_downloaded = excluded.files_downloaded,
                     articles_archived = excluded.articles_archived,
                     bookmarks_saved = excluded.bookmarks_saved,
                     warnings_json = COALESCE(excluded.warnings_json, sync_runs.warnings_json)",
                params![
                    run.id,
                    run.started_at,
                    run.finished_at,
                    status_str,
                    run.courses_total as i64,
                    run.courses_done as i64,
                    run.files_downloaded as i64,
                    run.articles_archived as i64,
                    run.bookmarks_saved as i64,
                    run.warnings_json,
                ],
            )?;
            Ok(())
        })
    }

    fn get_completed_stages(&self, course_id: i64) -> LockerResult<Vec<SyncStage>> {
        self.db.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT stage FROM sync_checkpoints WHERE course_id = ?1")?;
            let rows = stmt.query_map(params![course_id], |r| r.get::<_, String>(0))?;
            let mut stages = Vec::new();
            for row in rows {
                if let Some(stage) = sync_stage_from_str(&row?) {
                    stages.push(stage);
                }
            }
            Ok(stages)
        })
    }

    fn record_stage_checkpoint(
        &self,
        course_id: i64,
        stage: SyncStage,
        completed_at: &str,
    ) -> LockerResult<()> {
        let stage_str = sync_stage_to_str(stage);
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_checkpoints (course_id, stage, completed_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(course_id, stage) DO UPDATE SET
                     completed_at = excluded.completed_at",
                params![course_id, stage_str, completed_at],
            )?;
            Ok(())
        })
    }

    fn clear_course_checkpoints(&self, course_id: i64) -> LockerResult<()> {
        self.db.clear_course_checkpoints(course_id)
    }

    fn resolve_or_allocate_course_id(
        &self,
        institution_id: &str,
        canvas_course_id: i64,
    ) -> LockerResult<i64> {
        self.db
            .resolve_or_allocate_course_id(institution_id, canvas_course_id)
    }

    fn resolve_or_allocate_child_id(
        &self,
        entity_kind: &str,
        scope_id: i64,
        canvas_id: i64,
    ) -> LockerResult<i64> {
        self.db
            .resolve_or_allocate_child_id(entity_kind, scope_id, canvas_id)
    }

    fn get_course_canvas_id(&self, local_course_id: i64) -> LockerResult<Option<i64>> {
        Ok(self
            .db
            .get_course_record(local_course_id)?
            .map(|c| c.canvas_course_id))
    }

    fn get_file_canvas_id(&self, local_file_id: i64) -> LockerResult<Option<i64>> {
        self.db.with_conn(|conn| {
            let val: Option<i64> = conn
                .query_row(
                    "SELECT COALESCE(canvas_file_id, id) FROM files WHERE id = ?1",
                    params![local_file_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(val)
        })
    }

    fn institution_display_name(&self, institution_id: &str) -> Option<String> {
        self.db
            .get_institution(institution_id)
            .ok()
            .flatten()
            .map(|i| i.display_name)
    }

    fn upsert_course_with_canvas_id(
        &self,
        course: &CourseSyncRecord,
        canvas_course_id: i64,
    ) -> LockerResult<()> {
        self.db.upsert_course_with_canvas_id(
            &UpsertCourse {
                id: course.id,
                institution_id: course.institution_id.clone(),
                course_code: course.course_code.clone(),
                name: course.name.clone(),
                term_id: course.term_id,
                term_name: course.term_name.clone(),
                enrollment_state: course.enrollment_state,
                workflow_state: course.workflow_state.clone(),
                start_at: course.start_at.clone(),
                end_at: course.end_at.clone(),
                instructor_names: course.instructor_names.clone(),
                syllabus_html: course.syllabus_html.clone(),
                syllabus_md_path: course.syllabus_md_path.clone(),
                accent_hue: Some(course.accent_hue),
                selected_for_sync: course.selected_for_sync,
                sync_status: course.sync_status,
                last_synced_at: course.last_synced_at.clone(),
                raw_json: course.raw_json.clone(),
            },
            canvas_course_id,
        )
    }

    fn upsert_module_with_canvas_id(
        &self,
        module: &ModuleRecord,
        canvas_module_id: i64,
    ) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO modules (id, canvas_module_id, course_id, name, position, published)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                     canvas_module_id = COALESCE(excluded.canvas_module_id, modules.canvas_module_id),
                     course_id = excluded.course_id,
                     name = excluded.name,
                     position = excluded.position,
                     published = excluded.published",
                params![
                    module.id,
                    canvas_module_id,
                    module.course_id,
                    module.name,
                    module.position,
                    i64::from(module.published),
                ],
            )?;
            Ok(())
        })
    }

    fn upsert_module_item_with_canvas_id(
        &self,
        item: &ModuleItemRecord,
        canvas_item_id: i64,
    ) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO module_items (
                    id, canvas_item_id, module_id, course_id, title, item_type, position, indent,
                    content_id, page_url, external_url, html_url, sessionless_launch_url, linked_resource_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(id) DO UPDATE SET
                     canvas_item_id = COALESCE(excluded.canvas_item_id, module_items.canvas_item_id),
                     module_id = excluded.module_id,
                     course_id = excluded.course_id,
                     title = excluded.title,
                     item_type = excluded.item_type,
                     position = excluded.position,
                     indent = excluded.indent,
                     content_id = excluded.content_id,
                     page_url = excluded.page_url,
                     external_url = excluded.external_url,
                     html_url = COALESCE(excluded.html_url, module_items.html_url),
                     sessionless_launch_url = COALESCE(excluded.sessionless_launch_url, module_items.sessionless_launch_url),
                     linked_resource_id = COALESCE(excluded.linked_resource_id, module_items.linked_resource_id)",
                params![
                    item.id,
                    canvas_item_id,
                    item.module_id,
                    item.course_id,
                    item.title,
                    item.item_type,
                    item.position,
                    item.indent,
                    item.content_id,
                    item.page_url,
                    item.external_url,
                    item.html_url,
                    item.sessionless_launch_url,
                    item.linked_resource_id,
                ],
            )?;
            Ok(())
        })
    }

    fn upsert_file_with_canvas_id(
        &self,
        file: &FileRecord,
        canvas_file_id: i64,
    ) -> LockerResult<()> {
        self.db.upsert_file_with_canvas_id(
            &UpsertFile {
                id: file.id,
                course_id: file.course_id,
                folder_path: file.folder_path.clone(),
                display_name: file.display_name.clone(),
                filename: file.filename.clone(),
                content_type: file.content_type.clone(),
                size_bytes: file.size_bytes,
                source_url: file.source_url.clone(),
                canvas_updated_at: file.canvas_updated_at.clone(),
                discovered_via: file.discovered_via.clone(),
                local_path: file.local_path.clone(),
                sha256: file.sha256.clone(),
                download_status: file.download_status.clone(),
                error_message: file.error_message.clone(),
            },
            canvas_file_id,
        )
    }

    fn upsert_assignment_with_canvas_id(
        &self,
        assignment: &AssignmentRecord,
        canvas_assignment_id: i64,
    ) -> LockerResult<()> {
        let sub_types: Vec<String> =
            serde_json::from_str(&assignment.submission_types_json).unwrap_or_default();
        self.db.upsert_assignment_with_canvas_id(
            &UpsertAssignment {
                id: assignment.id,
                course_id: assignment.course_id,
                name: assignment.name.clone(),
                html_url: assignment.html_url.clone(),
                due_at: assignment.due_at.clone(),
                points_possible: assignment.points_possible,
                submission_types: sub_types,
                rubric_json: assignment.rubric_json.clone(),
                updated_at: assignment.updated_at.clone(),
                local_md_path: assignment.local_md_path.clone(),
                snapshot_path: assignment.snapshot_path.clone(),
                description_md: assignment.description_md.clone(),
            },
            canvas_assignment_id,
        )?;
        self.db.update_assignment_external_metadata(
            assignment.id,
            &AssignmentExternalMetadata {
                external_tool_url: assignment.external_tool_url.clone(),
                external_platform: assignment
                    .external_platform
                    .as_deref()
                    .and_then(ExternalPlatformKind::from_str_opt),
                is_quiz_lti: assignment.is_quiz_lti,
                quiz_id: assignment.quiz_id,
                assignment_group_name: assignment.assignment_group_name.clone(),
            },
        )
    }

    fn upsert_submission_with_canvas_id(
        &self,
        submission: &SubmissionRecord,
        canvas_submission_id: i64,
    ) -> LockerResult<()> {
        self.db.upsert_submission_with_canvas_id(
            &UpsertSubmission {
                id: submission.id,
                assignment_id: submission.assignment_id,
                course_id: submission.course_id,
                attempt: submission.attempt,
                workflow_state: submission.workflow_state.clone(),
                submission_type: submission.submission_type.clone(),
                submitted_at: submission.submitted_at.clone(),
                graded_at: submission.graded_at.clone(),
                score: submission.score,
                grade: submission.grade.clone(),
                late: submission.late,
                missing: submission.missing,
                body_html: submission.body_html.clone(),
                body_md: submission.body_md.clone(),
                submitted_url: submission.submitted_url.clone(),
                rubric_assessment_json: submission.rubric_assessment_json.clone(),
                feedback_md_path: submission.feedback_md_path.clone(),
            },
            canvas_submission_id,
        )
    }

    fn upsert_submission_attachment_with_canvas_id(
        &self,
        attachment: &SubmissionAttachmentRecord,
        canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        self.db.upsert_submission_attachment_with_canvas_id(
            &UpsertSubmissionAttachment {
                id: attachment.id,
                submission_id: attachment.submission_id,
                assignment_id: attachment.assignment_id,
                course_id: attachment.course_id,
                display_name: attachment.display_name.clone(),
                filename: attachment.filename.clone(),
                content_type: attachment.content_type.clone(),
                size_bytes: attachment.size_bytes,
                source_url: attachment.source_url.clone(),
                local_path: attachment.local_path.clone(),
                sha256: attachment.sha256.clone(),
                download_status: attachment.download_status.clone(),
                error_message: attachment.error_message.clone(),
            },
            canvas_attachment_id,
        )
    }

    fn upsert_submission_comment_with_canvas_id(
        &self,
        comment: &SubmissionCommentRecord,
        canvas_comment_id: i64,
    ) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO submission_comments (
                    id, canvas_comment_id, submission_id, author_name, author_id, created_at, comment_text
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                     canvas_comment_id = COALESCE(excluded.canvas_comment_id, submission_comments.canvas_comment_id),
                     author_name = excluded.author_name,
                     author_id = excluded.author_id,
                     created_at = excluded.created_at,
                     comment_text = excluded.comment_text",
                params![
                    comment.id,
                    canvas_comment_id,
                    comment.submission_id,
                    comment.author_name,
                    comment.author_id,
                    comment.created_at,
                    comment.comment_text,
                ],
            )?;
            Ok(())
        })
    }

    fn upsert_post_with_canvas_id(
        &self,
        post: &PostRecord,
        canvas_post_id: i64,
    ) -> LockerResult<()> {
        self.db.upsert_post_with_canvas_id(
            &UpsertPost {
                id: post.id,
                course_id: post.course_id,
                post_type: post.post_type,
                title: post.title.clone(),
                author_name: post.author_name.clone(),
                posted_at: post.posted_at.clone(),
                html_url: post.html_url.clone(),
                body_markdown: post.body_markdown.clone(),
                local_md_path: post.local_md_path.clone(),
                snapshot_path: post.snapshot_path.clone(),
                reply_count: post.reply_count,
            },
            canvas_post_id,
        )
    }

    fn upsert_post_reply_with_canvas_id(
        &self,
        reply: &PostReplyRecord,
        canvas_reply_id: i64,
    ) -> LockerResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO post_replies (
                    id, canvas_reply_id, post_id, parent_reply_id, author_name, created_at, message_md
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                     canvas_reply_id = COALESCE(excluded.canvas_reply_id, post_replies.canvas_reply_id),
                     parent_reply_id = excluded.parent_reply_id,
                     author_name = excluded.author_name,
                     created_at = excluded.created_at,
                     message_md = excluded.message_md",
                params![
                    reply.id,
                    canvas_reply_id,
                    reply.post_id,
                    reply.parent_reply_id,
                    reply.author_name,
                    reply.created_at,
                    reply.message_md,
                ],
            )?;
            Ok(())
        })
    }

    fn upsert_sync_run_for_account(
        &self,
        run: &SyncRunRecord,
        institution_id: Option<&str>,
    ) -> LockerResult<()> {
        let status_str = sync_run_status_to_str(run.status);
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_runs (
                    id, institution_id, started_at, finished_at, status, courses_total, courses_done,
                    files_downloaded, articles_archived, bookmarks_saved, warnings_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                     institution_id = COALESCE(excluded.institution_id, sync_runs.institution_id),
                     finished_at = COALESCE(excluded.finished_at, sync_runs.finished_at),
                     status = excluded.status,
                     courses_total = excluded.courses_total,
                     courses_done = excluded.courses_done,
                     files_downloaded = excluded.files_downloaded,
                     articles_archived = excluded.articles_archived,
                     bookmarks_saved = excluded.bookmarks_saved,
                     warnings_json = COALESCE(excluded.warnings_json, sync_runs.warnings_json)",
                params![
                    run.id,
                    institution_id,
                    run.started_at,
                    run.finished_at,
                    status_str,
                    run.courses_total as i64,
                    run.courses_done as i64,
                    run.files_downloaded as i64,
                    run.articles_archived as i64,
                    run.bookmarks_saved as i64,
                    run.warnings_json,
                ],
            )?;
            Ok(())
        })
    }

    fn get_latest_sync_run(&self) -> LockerResult<Option<(SyncRunRecord, Option<String>)>> {
        self.db.with_conn(|conn| {
            let rec = conn
                .query_row(
                    "SELECT id, institution_id, started_at, finished_at, status,
                            courses_total, courses_done, files_downloaded,
                            articles_archived, bookmarks_saved, warnings_json
                     FROM sync_runs
                     ORDER BY COALESCE(finished_at, started_at) DESC, started_at DESC
                     LIMIT 1",
                    [],
                    |r| {
                        let status_str: String = r.get(4)?;
                        Ok((
                            SyncRunRecord {
                                id: r.get(0)?,
                                started_at: r.get(2)?,
                                finished_at: r.get(3)?,
                                status: sync_run_status_from_str(&status_str),
                                courses_total: r.get::<_, i64>(5)?.max(0) as u64,
                                courses_done: r.get::<_, i64>(6)?.max(0) as u64,
                                files_downloaded: r.get::<_, i64>(7)?.max(0) as u64,
                                articles_archived: r.get::<_, i64>(8)?.max(0) as u64,
                                bookmarks_saved: r.get::<_, i64>(9)?.max(0) as u64,
                                warnings_json: r.get(10)?,
                            },
                            r.get::<_, Option<String>>(1)?,
                        ))
                    },
                )
                .optional()?;
            Ok(rec)
        })
    }

    fn upsert_course_external_tool(&self, tool: &CourseExternalToolRecord) -> LockerResult<()> {
        self.db
            .upsert_course_external_tool(&UpsertCourseExternalTool {
                id: tool.id.clone(),
                course_id: tool.course_id,
                tool_id: tool.tool_id.clone(),
                label: tool.label.clone(),
                platform_kind: tool.platform_kind,
                launch_url: tool.launch_url.clone(),
                domain: tool.domain.clone(),
                source: tool.source.clone(),
                raw_json: tool.raw_json.clone(),
            })
    }

    fn list_course_external_tools(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CourseExternalToolRecord>> {
        Ok(self
            .db
            .list_course_external_tools(course_id)?
            .into_iter()
            .map(|t| CourseExternalToolRecord {
                id: t.id,
                course_id: t.course_id,
                tool_id: t.tool_id,
                label: t.label,
                platform_kind: t.platform_kind,
                launch_url: t.launch_url,
                domain: t.domain,
                source: t.source,
                raw_json: None,
            })
            .collect())
    }

    fn get_submission_comment_attachment_state(
        &self,
        attachment_id: i64,
    ) -> LockerResult<Option<ExistingFileState>> {
        self.db.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT size_bytes, local_path, sha256, download_status
                     FROM submission_comment_attachments WHERE id = ?1",
                    params![attachment_id],
                    |r| {
                        Ok(ExistingFileState {
                            canvas_updated_at: None,
                            size_bytes: r.get(0)?,
                            local_path: r.get(1)?,
                            sha256: r.get(2)?,
                            download_status: r.get(3)?,
                            extracted_text_indexed: false,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    fn upsert_submission_comment_attachment_with_canvas_id(
        &self,
        attachment: &SubmissionCommentAttachmentRecord,
        canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        self.db.upsert_submission_comment_attachment_with_canvas_id(
            &UpsertSubmissionCommentAttachment {
                id: attachment.id,
                comment_id: attachment.comment_id,
                submission_id: attachment.submission_id,
                assignment_id: attachment.assignment_id,
                course_id: attachment.course_id,
                display_name: attachment.display_name.clone(),
                filename: attachment.filename.clone(),
                content_type: attachment.content_type.clone(),
                size_bytes: attachment.size_bytes,
                source_url: attachment.source_url.clone(),
                local_path: attachment.local_path.clone(),
                sha256: attachment.sha256.clone(),
                download_status: attachment.download_status.clone(),
                error_message: attachment.error_message.clone(),
            },
            canvas_attachment_id,
        )
    }

    fn mark_submission_comment_attachment_downloaded(
        &self,
        attachment_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        self.db.mark_submission_comment_attachment_downloaded(
            attachment_id,
            local_path,
            sha256,
            size_bytes,
        )
    }

    fn mark_submission_comment_attachment_failed(
        &self,
        attachment_id: i64,
        error_message: &str,
    ) -> LockerResult<()> {
        self.db
            .mark_submission_comment_attachment_failed(attachment_id, error_message)
    }

    fn list_course_submission_comment_attachments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentAttachmentRecord>> {
        Ok(self
            .db
            .list_course_submission_comment_attachments(course_id)?
            .into_iter()
            .map(|a| SubmissionCommentAttachmentRecord {
                id: a.id,
                comment_id: a.comment_id,
                submission_id: a.submission_id,
                assignment_id: a.assignment_id,
                course_id: a.course_id,
                display_name: a.display_name,
                filename: a.filename,
                content_type: a.content_type,
                size_bytes: a.size_bytes,
                source_url: a.source_url,
                local_path: a.local_path,
                sha256: a.sha256,
                download_status: a.download_status,
                error_message: a.error_message,
            })
            .collect())
    }

    fn reconcile_course_links_only(&self, course_id: i64) -> LockerResult<usize> {
        crate::sync::reconciliation::reconcile_course_links_only(&self.db, Some(course_id))
    }

    fn reconcile_external_links_for_course(
        &self,
        vault_root: &Path,
        course_id: i64,
    ) -> LockerResult<Vec<String>> {
        let outcome = crate::sync::reconciliation::reconcile_external_links_for_course(
            &self.db, vault_root, course_id,
        )?;
        Ok(outcome.warnings)
    }

    fn get_endpoint_cache(
        &self,
        course_id: i64,
        endpoint: &str,
    ) -> LockerResult<Option<HttpValidators>> {
        Ok(self
            .db
            .get_endpoint_cache(course_id, endpoint)?
            .map(|entry| HttpValidators {
                etag: entry.etag,
                last_modified: entry.last_modified,
            }))
    }

    fn upsert_endpoint_cache(
        &self,
        course_id: i64,
        endpoint: &str,
        validators: &HttpValidators,
    ) -> LockerResult<()> {
        self.db.upsert_endpoint_cache(
            course_id,
            endpoint,
            validators.etag.as_deref(),
            validators.last_modified.as_deref(),
        )
    }

    fn clear_course_endpoint_cache(&self, course_id: i64) -> LockerResult<()> {
        self.db.clear_course_endpoint_cache(course_id)
    }

    fn get_post_last_reply_at(&self, post_id: i64) -> LockerResult<Option<String>> {
        self.db.get_post_last_reply_at(post_id)
    }

    fn set_post_last_reply_at(
        &self,
        post_id: i64,
        last_reply_at: Option<&str>,
    ) -> LockerResult<()> {
        self.db.set_post_last_reply_at(post_id, last_reply_at)
    }

    fn list_indexed_submission_attachment_ids(&self, course_id: i64) -> LockerResult<HashSet<i64>> {
        self.db.list_indexed_submission_attachment_ids(course_id)
    }

    fn mark_submission_attachment_indexed(&self, attachment_id: i64) -> LockerResult<()> {
        self.db.mark_submission_attachment_indexed(attachment_id)
    }

    fn list_indexed_submission_comment_attachment_ids(
        &self,
        course_id: i64,
    ) -> LockerResult<HashSet<i64>> {
        self.db
            .list_indexed_submission_comment_attachment_ids(course_id)
    }

    fn mark_submission_comment_attachment_indexed(&self, attachment_id: i64) -> LockerResult<()> {
        self.db
            .mark_submission_comment_attachment_indexed(attachment_id)
    }

    fn list_indexed_linked_resource_ids(&self, course_id: i64) -> LockerResult<HashSet<String>> {
        self.db.list_indexed_linked_resource_ids(course_id)
    }

    fn mark_linked_resource_indexed(&self, resource_id: &str) -> LockerResult<()> {
        self.db.mark_linked_resource_indexed(resource_id)
    }

    fn reset_course_binary_index_flags(&self, course_id: i64) -> LockerResult<()> {
        self.db.reset_course_binary_index_flags(course_id)
    }
}

fn row_to_linked_resource_record(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<LinkedResourceRecord> {
    let tier_str: String = row.get(6)?;
    let status_str: String = row.get(7)?;
    Ok(LinkedResourceRecord {
        id: row.get(0)?,
        course_id: row.get(1)?,
        original_url: row.get(2)?,
        final_url: row.get(3)?,
        title: row.get(4)?,
        anchor_text: row.get(5)?,
        tier: linked_tier_from_str(&tier_str),
        status: linked_status_from_str(&status_str),
        content_type: row.get(8)?,
        size_bytes: row.get(9)?,
        local_path: row.get(10)?,
        snapshot_path: row.get(11)?,
        reading_time_min: row.get(12)?,
        http_status: row.get(13)?,
        error_message: row.get(14)?,
        fetched_at: row.get(15)?,
    })
}

fn linked_tier_from_str(s: &str) -> LinkedResourceTier {
    match s {
        "canvas_internal" => LinkedResourceTier::CanvasInternal,
        "external_file" => LinkedResourceTier::ExternalFile,
        "web_article" => LinkedResourceTier::WebArticle,
        _ => LinkedResourceTier::Bookmark,
    }
}

fn linked_status_from_str(s: &str) -> LinkedResourceStatus {
    match s {
        "pending" => LinkedResourceStatus::Pending,
        "downloaded" => LinkedResourceStatus::Downloaded,
        "archived" => LinkedResourceStatus::Archived,
        "auth_required" => LinkedResourceStatus::AuthRequired,
        "streaming_embed" => LinkedResourceStatus::StreamingEmbed,
        "external_platform" => LinkedResourceStatus::ExternalPlatform,
        "paywalled" => LinkedResourceStatus::Paywalled,
        "too_large" => LinkedResourceStatus::TooLarge,
        "manual_attached" => LinkedResourceStatus::ManualAttached,
        _ => LinkedResourceStatus::Unreachable,
    }
}

fn sync_run_status_to_str(status: SyncRunStatus) -> &'static str {
    match status {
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

fn sync_run_status_from_str(raw: &str) -> SyncRunStatus {
    match raw {
        "running" => SyncRunStatus::Running,
        "paused" => SyncRunStatus::Paused,
        "paused_auth" => SyncRunStatus::PausedAuth,
        "completed" => SyncRunStatus::Completed,
        "partial" => SyncRunStatus::Partial,
        "cancelled" => SyncRunStatus::Cancelled,
        "failed" => SyncRunStatus::Failed,
        _ => SyncRunStatus::Idle,
    }
}

fn sync_stage_to_str(stage: SyncStage) -> &'static str {
    match stage {
        SyncStage::Syllabus => "syllabus",
        SyncStage::Modules => "modules",
        SyncStage::Pages => "pages",
        SyncStage::Files => "files",
        SyncStage::Assignments => "assignments",
        SyncStage::Posts => "posts",
        SyncStage::Quizzes => "quizzes",
        SyncStage::EmbeddedFiles => "embedded_files",
        SyncStage::Downloads => "downloads",
        SyncStage::Harvester => "harvester",
        SyncStage::Index => "index",
        SyncStage::Done => "done",
    }
}

fn sync_stage_from_str(s: &str) -> Option<SyncStage> {
    match s {
        "syllabus" => Some(SyncStage::Syllabus),
        "modules" => Some(SyncStage::Modules),
        "pages" => Some(SyncStage::Pages),
        "files" => Some(SyncStage::Files),
        "assignments" => Some(SyncStage::Assignments),
        "posts" => Some(SyncStage::Posts),
        "quizzes" => Some(SyncStage::Quizzes),
        "embedded_files" => Some(SyncStage::EmbeddedFiles),
        "downloads" => Some(SyncStage::Downloads),
        "harvester" => Some(SyncStage::Harvester),
        "index" => Some(SyncStage::Index),
        "done" => Some(SyncStage::Done),
        _ => None,
    }
}

// ============================================================================
// 4. VaultLayoutSink (vault::layout + vault::fs_ops -> VaultSink)
// ============================================================================

#[derive(Default)]
struct PathRegistry {
    hydrated_from_db: bool,
    assigned_by_entity: HashMap<String, String>,
    used_paths_lower: HashSet<String>,
}

/// Vault filesystem and template-layout adapter implementing `crate::sync::ports::VaultSink`.
pub struct VaultLayoutSink {
    vault_root: PathBuf,
    db: Database,
    registry: Mutex<PathRegistry>,
}

impl VaultLayoutSink {
    pub fn new(vault_root: PathBuf, db: Database) -> Self {
        Self {
            vault_root,
            db,
            registry: Mutex::new(PathRegistry::default()),
        }
    }

    fn resolve_with_collision(
        &self,
        entity_key: String,
        short_id: String,
        desired: String,
    ) -> String {
        let mut reg = self.registry.lock().expect("path registry lock poisoned");
        if !reg.hydrated_from_db {
            reg.hydrated_from_db = true;
            if let Ok(existing_paths) = self.db.list_all_existing_vault_paths() {
                for (ek, rel) in existing_paths {
                    let norm = normalize_rel_path(&rel);
                    if !norm.is_empty() {
                        reg.used_paths_lower.insert(norm.to_ascii_lowercase());
                        reg.assigned_by_entity.entry(ek).or_insert(norm);
                    }
                }
            }
        }
        if let Some(existing) = reg.assigned_by_entity.get(&entity_key) {
            return existing.clone();
        }
        let chosen = resolve_collision(&desired, &mut reg.used_paths_lower, &short_id);
        reg.assigned_by_entity.insert(entity_key, chosen.clone());
        chosen
    }
}

impl VaultSink for VaultLayoutSink {
    fn vault_root(&self) -> PathBuf {
        self.vault_root.clone()
    }

    fn resolve_path(&self, ctx: &VaultPathContext, kind: VaultItemKind) -> String {
        let settings = self.db.get_vault_settings().ok();
        let preset = settings
            .as_ref()
            .map(|s| s.layout_preset)
            .unwrap_or(crate::models::LayoutPreset::TermCourseCategory);
        let custom_template = settings.as_ref().map(|s| s.layout_template.as_str());

        let owners = self.db.list_course_root_owners().ok().unwrap_or_default();
        let institution_name = owners
            .iter()
            .find(|o| o.course_id == ctx.course_id)
            .map(|o| o.institution_name.clone())
            .filter(|s| !s.trim().is_empty());
        let disambiguators = compute_course_disambiguators(&owners, preset, custom_template, true);
        let disambiguator = disambiguators.get(&ctx.course_id).cloned();

        let course = CoursePathInfo {
            term_name: &ctx.term_name,
            course_code: &ctx.course_code,
            course_name: &ctx.course_name,
            institution_name: institution_name.as_deref(),
            disambiguator: disambiguator.as_deref(),
        };
        let parsed_module = ctx.module_label.as_deref().map(parse_module_label);
        let module_info = parsed_module.as_ref().map(|(pos, name)| ModulePathInfo {
            position: *pos,
            name: name.as_str(),
        });

        match kind {
            VaultItemKind::Syllabus => {
                let desired = syllabus_path(preset, custom_template, course);
                self.resolve_with_collision(
                    format!("syllabus:{}", ctx.course_id),
                    ctx.course_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::SyllabusSnapshot { course_id } => syllabus_snapshot_path(course_id),
            VaultItemKind::Page { slug, title } => {
                let desired = page_path(preset, custom_template, course, module_info, &title);
                self.resolve_with_collision(
                    format!("page:{}:{slug}", ctx.course_id),
                    short_id(&slug),
                    desired,
                )
            }
            VaultItemKind::PageHtmlMirror { slug, title } => {
                let md = page_path(preset, custom_template, course, module_info, &title);
                let desired = replace_md_ext(&md, "html");
                self.resolve_with_collision(
                    format!("page_html:{}:{slug}", ctx.course_id),
                    short_id(&slug),
                    desired,
                )
            }
            VaultItemKind::PageSnapshot { course_id, slug } => page_snapshot_path(course_id, &slug),
            VaultItemKind::CanvasFile {
                file_id,
                folder_path,
                filename,
            } => {
                let desired = file_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    folder_path.as_deref(),
                    &filename,
                );
                self.resolve_with_collision(format!("file:{file_id}"), file_id.to_string(), desired)
            }
            VaultItemKind::AssignmentPrompt {
                assignment_id,
                assignment_name,
            } => {
                let desired = assignment_prompt_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    &assignment_name,
                );
                self.resolve_with_collision(
                    format!("assignment:{assignment_id}"),
                    assignment_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::AssignmentSnapshot {
                course_id,
                assignment_id,
            } => assignment_snapshot_path(course_id, assignment_id),
            VaultItemKind::SubmissionAttachment {
                assignment_id: _,
                assignment_name,
                attachment_id,
                filename,
            } => {
                let desired = submission_attachment_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    &assignment_name,
                    &filename,
                );
                self.resolve_with_collision(
                    format!("sub_att:{attachment_id}"),
                    attachment_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::SubmissionCommentAttachment {
                assignment_id: _,
                assignment_name,
                attachment_id,
                filename,
            } => {
                let desired = submission_comment_attachment_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    &assignment_name,
                    &filename,
                );
                self.resolve_with_collision(
                    format!("sub_comment_att:{attachment_id}"),
                    attachment_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::SubmissionFeedback {
                assignment_id,
                assignment_name,
            } => {
                let desired = submission_feedback_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    &assignment_name,
                );
                self.resolve_with_collision(
                    format!("sub_fb:{assignment_id}"),
                    assignment_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::ExternalSubmissionFile {
                assignment_id: _,
                assignment_name,
                standalone_folder,
                platform,
                file_id,
                filename,
            } => {
                let desired = external_submission_file_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    assignment_name.as_deref(),
                    standalone_folder.as_deref(),
                    &platform,
                    &filename,
                );
                self.resolve_with_collision(
                    format!("ext_sub_file:{file_id}"),
                    short_id(&file_id),
                    desired,
                )
            }
            VaultItemKind::ExternalSubmissionFeedback {
                assignment_id: _,
                assignment_name,
                standalone_folder,
                platform,
                submission_id,
            } => {
                let desired = external_submission_feedback_path(
                    preset,
                    custom_template,
                    course,
                    module_info,
                    assignment_name.as_deref(),
                    standalone_folder.as_deref(),
                    &platform,
                );
                self.resolve_with_collision(
                    format!("ext_sub_fb:{submission_id}"),
                    short_id(&submission_id),
                    desired,
                )
            }
            VaultItemKind::ExternalResourceFile {
                platform,
                subpath,
                resource_key,
                filename,
            } => {
                let desired = external_resource_path(
                    preset,
                    custom_template,
                    course,
                    &platform,
                    subpath.as_deref(),
                    &filename,
                );
                self.resolve_with_collision(
                    format!("ext_res:{resource_key}"),
                    short_id(&resource_key),
                    desired,
                )
            }
            VaultItemKind::Announcement {
                post_id,
                posted_at,
                title,
            } => {
                let desired = announcement_path(
                    preset,
                    custom_template,
                    course,
                    posted_at.as_deref(),
                    &title,
                );
                self.resolve_with_collision(
                    format!("announcement:{post_id}"),
                    post_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::Discussion { post_id, title } => {
                let desired = discussion_path(preset, custom_template, course, module_info, &title);
                self.resolve_with_collision(
                    format!("discussion:{post_id}"),
                    post_id.to_string(),
                    desired,
                )
            }
            VaultItemKind::PostSnapshot { course_id, post_id } => {
                post_snapshot_path(course_id, post_id)
            }
            VaultItemKind::Quiz { quiz_id, title } => {
                let root = course_root_path_for_info(preset, custom_template, course);
                let filename = ensure_ext(&title, "md");
                let desired = format!("{root}/Quizzes/{}", sanitize_segment(&filename));
                self.resolve_with_collision(format!("quiz:{quiz_id}"), quiz_id.to_string(), desired)
            }
            VaultItemKind::HarvestedFile {
                resource_id,
                filename,
            } => {
                let desired =
                    external_reading_path(preset, custom_template, course, module_info, &filename);
                self.resolve_with_collision(
                    format!("harvest_file:{resource_id}"),
                    short_id(&resource_id),
                    desired,
                )
            }
            VaultItemKind::HarvestedArticleMd { resource_id, title } => {
                let filename = ensure_ext(&title, "md");
                let desired =
                    external_reading_path(preset, custom_template, course, module_info, &filename);
                self.resolve_with_collision(
                    format!("harvest_md:{resource_id}"),
                    short_id(&resource_id),
                    desired,
                )
            }
            VaultItemKind::HarvestedArticleHtmlMirror { resource_id, title } => {
                let filename = ensure_ext(&title, "html");
                let desired =
                    external_reading_path(preset, custom_template, course, module_info, &filename);
                self.resolve_with_collision(
                    format!("harvest_html:{resource_id}"),
                    short_id(&resource_id),
                    desired,
                )
            }
            VaultItemKind::ArticleSnapshot { resource_id } => article_snapshot_path(&resource_id),
        }
    }

    fn file_exists(&self, rel_path: &str) -> bool {
        resolve_vault_path(&self.vault_root, rel_path)
            .map(|p| p.is_file())
            .unwrap_or(false)
    }

    fn read_bytes(&self, rel_path: &str) -> LockerResult<Vec<u8>> {
        let abs = resolve_vault_path(&self.vault_root, rel_path)?;
        Ok(fs::read(&abs)?)
    }

    fn write_bytes(&self, rel_path: &str, bytes: &[u8]) -> LockerResult<WrittenFile> {
        let norm = normalize_rel_path(rel_path);
        let abs = resolve_vault_path(&self.vault_root, &norm)?;
        let sha256 = atomic_write_bytes(&abs, bytes)?;
        Ok(WrittenFile {
            relative_path: norm,
            size_bytes: bytes.len() as u64,
            sha256,
        })
    }

    fn create_temp_file_path(&self) -> LockerResult<PathBuf> {
        let tmp_dir = self.vault_root.join(".locker").join("tmp");
        fs::create_dir_all(&tmp_dir)?;
        Ok(tmp_dir.join(format!(".dl-{}.tmp", Uuid::new_v4())))
    }

    fn commit_temp_file(&self, temp_path: &Path, rel_path: &str) -> LockerResult<WrittenFile> {
        let norm = normalize_rel_path(rel_path);
        let dest = resolve_vault_path(&self.vault_root, &norm)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        let size_bytes = fs::metadata(temp_path)?.len();
        let sha256 = sha256_file(temp_path)?;

        if let Err(_rename_err) = fs::rename(temp_path, &dest) {
            fs::copy(temp_path, &dest)?;
            let _ = fs::remove_file(temp_path);
        }

        Ok(WrittenFile {
            relative_path: norm,
            size_bytes,
            sha256,
        })
    }
}

fn parse_module_label(label: &str) -> (i64, String) {
    let trimmed = label.trim();
    if let Some((prefix, _rest)) = trimmed.split_once(" - ") {
        if let Ok(pos) = prefix.trim().parse::<i64>() {
            return (pos.max(1), trimmed.to_string());
        }
    }
    (1, trimmed.to_string())
}

fn ensure_ext(raw: &str, ext: &str) -> String {
    let trimmed = raw.trim();
    let suffix = format!(".{ext}");
    if trimmed.to_ascii_lowercase().ends_with(&suffix) {
        trimmed.to_string()
    } else if trimmed.is_empty() {
        format!("Untitled{suffix}")
    } else {
        format!("{trimmed}{suffix}")
    }
}

fn replace_md_ext(path: &str, new_ext: &str) -> String {
    if let Some(stem) = path.strip_suffix(".md") {
        format!("{stem}.{new_ext}")
    } else {
        format!("{path}.{new_ext}")
    }
}

fn short_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if cleaned.is_empty() {
        "dup".to_string()
    } else {
        cleaned
    }
}

// ============================================================================
// 5. FtsSearchIndexer (Database + search::extractor + search::fts -> SearchIndexer)
// ============================================================================

/// Full-text search indexing adapter extracting text from local vault files (PDF/DOCX/PPTX/code/MD)
/// and upserting documents into SQLite's `search_index` FTS5 table.
pub struct FtsSearchIndexer {
    db: Database,
    vault_root: PathBuf,
}

impl FtsSearchIndexer {
    pub fn new(db: Database, vault_root: PathBuf) -> Self {
        Self { db, vault_root }
    }
}

impl SearchIndexer for FtsSearchIndexer {
    fn index_document(&self, doc: &SearchIndexDocument) -> LockerResult<()> {
        upsert_search_document(
            &self.db,
            &SearchDocument {
                entity_kind: doc.entity_kind,
                entity_id: doc.entity_id.clone(),
                course_id: doc.course_id,
                course_label: doc.course_label.clone(),
                title: doc.title.clone(),
                body: doc.body.clone(),
            },
        )
    }

    fn index_binary_file(&self, req: &BinaryIndexRequest) -> LockerResult<()> {
        let abs = resolve_vault_path(&self.vault_root, &req.local_path)?;
        let mut extracted = extract_text_from_file(&abs)?;

        if extracted.is_none() {
            if let Some(ref ct) = req.content_type {
                if let Ok(bytes) = fs::read(&abs) {
                    extracted = extract_text_from_bytes(&bytes, ct)?;
                }
            }
        }

        let mut parts = Vec::new();
        if let Some(name) = Path::new(&req.local_path)
            .file_name()
            .and_then(|n| n.to_str())
        {
            parts.push(name.to_string());
        }
        if let Some(text) = extracted {
            if !text.trim().is_empty() {
                parts.push(text);
            }
        }

        upsert_search_document(
            &self.db,
            &SearchDocument {
                entity_kind: req.entity_kind,
                entity_id: req.entity_id.clone(),
                course_id: req.course_id,
                course_label: req.course_label.clone(),
                title: req.title.clone(),
                body: parts.join("\n\n"),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::Router;
    use tokio::net::TcpListener;

    use super::*;
    use crate::auth::StoredCredential;

    #[tokio::test]
    async fn download_to_path_does_not_create_file_when_http_request_fails() {
        let app = Router::new()
            .route("/fail-404", get(|| async { StatusCode::NOT_FOUND }))
            .route(
                "/ok-file",
                get(|| async { (StatusCode::OK, "hello locker") }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let client = CanvasClient::with_config(
            StoredCredential::PersonalAccessToken {
                base_url: base_url.clone(),
                token: "test-token".to_string(),
            },
            CanvasClientConfig {
                allow_localhost_http: true,
                max_retries: 0,
                ..CanvasClientConfig::default()
            },
        )
        .unwrap();
        let source = CanvasClientSyncSource::new(client, "inst-test");

        let tmp = tempfile::TempDir::new().unwrap();
        let failed_dir = tmp.path().join("deferred-parent");
        let failed_dest = failed_dir.join("should-not-exist.tmp");

        let err = source
            .download_to_path(&format!("{base_url}/fail-404"), &failed_dest)
            .await
            .expect_err("404 download must fail");
        assert!(
            !failed_dest.exists(),
            "dest_path must not be created when HTTP download fails (err={err})"
        );
        assert!(
            !failed_dir.exists(),
            "parent directory must not be created before HTTP headers succeed"
        );

        let ok_dest = tmp.path().join("ok-parent").join("downloaded.bin");
        let written = source
            .download_to_path(&format!("{base_url}/ok-file"), &ok_dest)
            .await
            .expect("200 download must succeed");
        assert_eq!(written, 12);
        assert_eq!(fs::read(&ok_dest).unwrap(), b"hello locker");

        server_handle.abort();
    }
}
