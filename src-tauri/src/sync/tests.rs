use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::HarvesterConfig;
use crate::harvester::downloader::{sanitize_filename, sha256_hex};
use crate::models::{
    CourseSyncStatus, EnrollmentState, ExternalPlatformKind, LayoutPreset, LinkedResourceStatus,
    LinkedResourceTier, PostType, RubricCriterion, RubricRating, SearchEntityKind, SyncOptions,
    SyncRunStatus, SyncStage, ThemePreference, VaultSettings,
};
use crate::sync::course_sync::detect_external_platform_kind;
use crate::sync::events::RecordingEventSink;
use crate::sync::orchestrator::SyncOrchestrator;
use crate::sync::ports::{
    AssignmentRecord, BinaryIndexRequest, BoxFuture, CanvasAssignmentData, CanvasCourseData,
    CanvasFileData, CanvasFolderData, CanvasModuleData, CanvasModuleItemData, CanvasPageData,
    CanvasPageSummaryData, CanvasPostData, CanvasPostReplyData, CanvasQuizData,
    CanvasRubricAssessmentEntry, CanvasSubmissionAttachmentData, CanvasSubmissionCommentData,
    CanvasSubmissionData, CanvasSyncSource, ContentReferenceRecord, CourseExternalToolRecord,
    CourseSyncRecord, ExistingFileState, ExistingPageState, FileRecord, LinkedResourceRecord,
    ModuleItemRecord, ModuleRecord, PageRecord, PostRecord, PostReplyRecord, SearchIndexDocument,
    SearchIndexer, SubmissionAttachmentRecord, SubmissionCommentAttachmentRecord,
    SubmissionCommentRecord, SubmissionRecord, SyncCredentialProvider, SyncRunRecord, SyncStorage,
    VaultItemKind, VaultPathContext, VaultSink, WrittenFile,
};

// Minimal valid 1x1 PNG & PDF bytes for real disk writes.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

const SAMPLE_PDF: &[u8] =
    b"%PDF-1.4\n1 0 obj<<>>endobj\n% scaled dot-product attention sample pdf\n%%EOF\n";

// ============================================================================
// In-Memory & TempDir Test Doubles Implementing Sync Ports
// ============================================================================

struct TempVaultSink {
    root: PathBuf,
}

impl TempVaultSink {
    fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

impl VaultSink for TempVaultSink {
    fn vault_root(&self) -> PathBuf {
        self.root.clone()
    }

    fn resolve_path(&self, ctx: &VaultPathContext, kind: VaultItemKind) -> String {
        let term = sanitize_filename(&ctx.term_name);
        let course_dir = format!(
            "{} - {}",
            sanitize_filename(&ctx.course_code),
            sanitize_filename(&ctx.course_name)
        );
        let base = format!("{term}/{course_dir}");

        match kind {
            VaultItemKind::Syllabus => format!("{base}/Syllabus.md"),
            VaultItemKind::SyllabusSnapshot { course_id } => {
                format!(".locker/snapshots/pages/{course_id}/syllabus.html")
            }
            VaultItemKind::Page { title, .. } => {
                let fname = format!("{}.md", sanitize_filename(&title));
                match &ctx.module_label {
                    Some(m) => format!("{base}/Modules/{}/{fname}", sanitize_filename(m)),
                    None => format!("{base}/Pages/{fname}"),
                }
            }
            VaultItemKind::PageHtmlMirror { title, .. } => {
                let fname = format!("{}.html", sanitize_filename(&title));
                match &ctx.module_label {
                    Some(m) => format!("{base}/Modules/{}/{fname}", sanitize_filename(m)),
                    None => format!("{base}/Pages/{fname}"),
                }
            }
            VaultItemKind::PageSnapshot { course_id, slug } => {
                format!(
                    ".locker/snapshots/pages/{course_id}/{}.html",
                    sanitize_filename(&slug)
                )
            }
            VaultItemKind::CanvasFile { filename, .. } => {
                format!("{base}/Files/{}", sanitize_filename(&filename))
            }
            VaultItemKind::AssignmentPrompt {
                assignment_name, ..
            } => {
                format!(
                    "{base}/Assignments/{}/Assignment.md",
                    sanitize_filename(&assignment_name)
                )
            }
            VaultItemKind::AssignmentSnapshot {
                course_id,
                assignment_id,
            } => format!(".locker/snapshots/assignments/{course_id}/{assignment_id}.html"),
            VaultItemKind::SubmissionAttachment {
                assignment_name,
                filename,
                ..
            } => {
                format!(
                    "{base}/Assignments/{}/My Submission/{}",
                    sanitize_filename(&assignment_name),
                    sanitize_filename(&filename)
                )
            }
            VaultItemKind::SubmissionCommentAttachment {
                assignment_name,
                filename,
                ..
            } => {
                format!(
                    "{base}/Assignments/{}/My Submission/Feedback Attachments/{}",
                    sanitize_filename(&assignment_name),
                    sanitize_filename(&filename)
                )
            }
            VaultItemKind::SubmissionFeedback {
                assignment_name, ..
            } => {
                format!(
                    "{base}/Assignments/{}/My Submission/Feedback.md",
                    sanitize_filename(&assignment_name)
                )
            }
            VaultItemKind::ExternalSubmissionFile {
                assignment_name,
                platform,
                filename,
                ..
            } => match assignment_name {
                Some(an) => format!(
                    "{base}/Assignments/{}/My Submission/{}/{}",
                    sanitize_filename(&an),
                    sanitize_filename(&platform),
                    sanitize_filename(&filename)
                ),
                None => format!(
                    "{base}/External/{}/{}",
                    sanitize_filename(&platform),
                    sanitize_filename(&filename)
                ),
            },
            VaultItemKind::ExternalSubmissionFeedback {
                assignment_name,
                platform,
                ..
            } => match assignment_name {
                Some(an) => format!(
                    "{base}/Assignments/{}/My Submission/{} Feedback.md",
                    sanitize_filename(&an),
                    sanitize_filename(&platform)
                ),
                None => format!(
                    "{base}/External/{}/{} Feedback.md",
                    sanitize_filename(&platform),
                    sanitize_filename(&platform)
                ),
            },
            VaultItemKind::ExternalResourceFile {
                platform, filename, ..
            } => format!(
                "{base}/External/{}/{}",
                sanitize_filename(&platform),
                sanitize_filename(&filename)
            ),
            VaultItemKind::Announcement { title, .. } => {
                format!(
                    "{base}/Posts/Announcements/{}.md",
                    sanitize_filename(&title)
                )
            }
            VaultItemKind::Discussion { title, .. } => {
                format!("{base}/Posts/Discussions/{}.md", sanitize_filename(&title))
            }
            VaultItemKind::PostSnapshot { course_id, post_id } => {
                format!(".locker/snapshots/posts/{course_id}/{post_id}.html")
            }
            VaultItemKind::Quiz { title, .. } => {
                format!("{base}/Quizzes/{}.md", sanitize_filename(&title))
            }
            VaultItemKind::HarvestedFile { filename, .. } => match &ctx.module_label {
                Some(m) => format!(
                    "{base}/Modules/{}/Readings/{}",
                    sanitize_filename(m),
                    sanitize_filename(&filename)
                ),
                None => format!("{base}/Readings/{}", sanitize_filename(&filename)),
            },
            VaultItemKind::HarvestedArticleMd { title, .. } => match &ctx.module_label {
                Some(m) => format!(
                    "{base}/Modules/{}/Readings/{}.md",
                    sanitize_filename(m),
                    sanitize_filename(&title)
                ),
                None => format!("{base}/Readings/{}.md", sanitize_filename(&title)),
            },
            VaultItemKind::HarvestedArticleHtmlMirror { title, .. } => match &ctx.module_label {
                Some(m) => format!(
                    "{base}/Modules/{}/Readings/{}.html",
                    sanitize_filename(m),
                    sanitize_filename(&title)
                ),
                None => format!("{base}/Readings/{}.html", sanitize_filename(&title)),
            },
            VaultItemKind::ArticleSnapshot { resource_id } => {
                format!(".locker/snapshots/articles/{resource_id}.html")
            }
        }
    }

    fn file_exists(&self, rel_path: &str) -> bool {
        self.root.join(rel_path).is_file()
    }

    fn read_bytes(&self, rel_path: &str) -> LockerResult<Vec<u8>> {
        Ok(std::fs::read(self.root.join(rel_path))?)
    }

    fn write_bytes(&self, rel_path: &str, bytes: &[u8]) -> LockerResult<WrittenFile> {
        let abs = self.root.join(rel_path);
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&abs, bytes)?;
        Ok(WrittenFile {
            relative_path: rel_path.to_string(),
            size_bytes: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        })
    }

    fn create_temp_file_path(&self) -> LockerResult<PathBuf> {
        let tmp_dir = self.root.join(".locker/tmp");
        std::fs::create_dir_all(&tmp_dir)?;
        Ok(tmp_dir.join(format!("dl-{}.tmp", uuid::Uuid::new_v4())))
    }

    fn commit_temp_file(&self, temp_path: &Path, rel_path: &str) -> LockerResult<WrittenFile> {
        let bytes = std::fs::read(temp_path)?;
        let abs = self.root.join(rel_path);
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(temp_path, &abs)?;
        Ok(WrittenFile {
            relative_path: rel_path.to_string(),
            size_bytes: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
        })
    }
}

#[derive(Default)]
struct InMemoryDbState {
    settings: Option<VaultSettings>,
    courses: HashMap<i64, CourseSyncRecord>,
    modules: HashMap<i64, ModuleRecord>,
    module_items: HashMap<i64, ModuleItemRecord>,
    pages: HashMap<String, PageRecord>,
    files: HashMap<i64, FileRecord>,
    assignments: HashMap<i64, AssignmentRecord>,
    submissions: HashMap<i64, SubmissionRecord>,
    submission_attachments: HashMap<i64, SubmissionAttachmentRecord>,
    submission_comments: HashMap<i64, SubmissionCommentRecord>,
    submission_comment_attachments: HashMap<i64, SubmissionCommentAttachmentRecord>,
    external_tools: HashMap<String, CourseExternalToolRecord>,
    posts: HashMap<i64, PostRecord>,
    post_replies: HashMap<i64, PostReplyRecord>,
    linked_resources: HashMap<String, LinkedResourceRecord>,
    content_references: Vec<ContentReferenceRecord>,
    sync_runs: HashMap<String, SyncRunRecord>,
    checkpoints: HashMap<i64, Vec<SyncStage>>,
}

#[derive(Default)]
struct InMemorySyncStorage {
    state: Mutex<InMemoryDbState>,
}

impl InMemorySyncStorage {
    fn new(vault_root: &Path) -> Self {
        let st = InMemoryDbState {
            settings: Some(VaultSettings {
                vault_root: vault_root.to_string_lossy().into_owned(),
                layout_preset: LayoutPreset::TermCourseCategory,
                layout_template: LayoutPreset::TermCourseCategory
                    .default_template()
                    .to_string(),
                save_html_on_disk: false,
                harvest_external_pdfs: true,
                harvest_web_articles: true,
                harvest_course_site_pdfs: true,
                max_external_file_mb: 100,
                theme: ThemePreference::System,
                term_display_style: crate::models::TermDisplayStyle::SeasonYear,
                onboarding_completed: true,
                auto_sync_enabled: true,
                auto_sync_cadence: crate::models::AutoSyncCadence::Daily,
                auto_sync_include_external: true,
                auto_discover_courses: crate::models::AutoDiscoverMode::Notify,
                auto_check_updates: true,
                skipped_update_version: None,
                update_snoozed_until: None,
                last_update_check_at: None,
                last_seen_app_version: None,
            }),
            ..Default::default()
        };
        Self {
            state: Mutex::new(st),
        }
    }
}

impl SyncStorage for InMemorySyncStorage {
    fn get_vault_settings(&self) -> LockerResult<VaultSettings> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .settings
            .clone()
            .expect("settings initialized"))
    }

    fn get_course_record(&self, course_id: i64) -> LockerResult<Option<CourseSyncRecord>> {
        Ok(self.state.lock().unwrap().courses.get(&course_id).cloned())
    }

    fn upsert_course(&self, course: &CourseSyncRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .courses
            .insert(course.id, course.clone());
        Ok(())
    }

    fn update_course_sync_status(
        &self,
        course_id: i64,
        status: CourseSyncStatus,
        last_synced_at: Option<&str>,
    ) -> LockerResult<()> {
        if let Some(c) = self.state.lock().unwrap().courses.get_mut(&course_id) {
            c.sync_status = status;
            if let Some(ts) = last_synced_at {
                c.last_synced_at = Some(ts.to_string());
            }
        }
        Ok(())
    }

    fn update_course_syllabus(
        &self,
        course_id: i64,
        syllabus_html: Option<&str>,
        syllabus_md_path: Option<&str>,
    ) -> LockerResult<()> {
        if let Some(c) = self.state.lock().unwrap().courses.get_mut(&course_id) {
            c.syllabus_html = syllabus_html.map(ToOwned::to_owned);
            c.syllabus_md_path = syllabus_md_path.map(ToOwned::to_owned);
        }
        Ok(())
    }

    fn upsert_module(&self, module: &ModuleRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .modules
            .insert(module.id, module.clone());
        Ok(())
    }

    fn upsert_module_item(&self, item: &ModuleItemRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .module_items
            .insert(item.id, item.clone());
        Ok(())
    }

    fn update_module_item_linked_resource(
        &self,
        item_id: i64,
        resource_id: &str,
    ) -> LockerResult<()> {
        if let Some(it) = self.state.lock().unwrap().module_items.get_mut(&item_id) {
            it.linked_resource_id = Some(resource_id.to_string());
        }
        Ok(())
    }

    fn list_course_modules(&self, course_id: i64) -> LockerResult<Vec<ModuleRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .modules
            .values()
            .filter(|m| m.course_id == course_id)
            .cloned()
            .collect())
    }

    fn list_course_module_items(&self, course_id: i64) -> LockerResult<Vec<ModuleItemRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .module_items
            .values()
            .filter(|m| m.course_id == course_id)
            .cloned()
            .collect())
    }

    fn get_page_state(
        &self,
        course_id: i64,
        slug: &str,
    ) -> LockerResult<Option<ExistingPageState>> {
        let key = format!("{course_id}:{slug}");
        Ok(self
            .state
            .lock()
            .unwrap()
            .pages
            .get(&key)
            .map(|p| ExistingPageState {
                updated_at: p.updated_at.clone(),
                local_md_path: p.local_md_path.clone(),
                snapshot_path: p.snapshot_path.clone(),
            }))
    }

    fn upsert_page(&self, page: &PageRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .pages
            .insert(page.id.clone(), page.clone());
        Ok(())
    }

    fn list_course_pages(&self, course_id: i64) -> LockerResult<Vec<PageRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .pages
            .values()
            .filter(|p| p.course_id == course_id)
            .cloned()
            .collect())
    }

    fn get_file_state(&self, file_id: i64) -> LockerResult<Option<ExistingFileState>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .files
            .get(&file_id)
            .map(|f| ExistingFileState {
                canvas_updated_at: f.canvas_updated_at.clone(),
                size_bytes: f.size_bytes,
                local_path: f.local_path.clone(),
                sha256: f.sha256.clone(),
                download_status: f.download_status.clone(),
                extracted_text_indexed: f.extracted_text_indexed,
            }))
    }

    fn upsert_file(&self, file: &FileRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .files
            .insert(file.id, file.clone());
        Ok(())
    }

    fn mark_file_downloaded(
        &self,
        file_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        if let Some(f) = self.state.lock().unwrap().files.get_mut(&file_id) {
            f.local_path = Some(local_path.to_string());
            f.sha256 = Some(sha256.to_string());
            f.size_bytes = size_bytes;
            f.download_status = "downloaded".to_string();
            f.error_message = None;
        }
        Ok(())
    }

    fn mark_file_failed(&self, file_id: i64, error_message: &str) -> LockerResult<()> {
        if let Some(f) = self.state.lock().unwrap().files.get_mut(&file_id) {
            f.download_status = "failed".to_string();
            f.error_message = Some(error_message.to_string());
        }
        Ok(())
    }

    fn mark_file_indexed(&self, file_id: i64) -> LockerResult<()> {
        if let Some(f) = self.state.lock().unwrap().files.get_mut(&file_id) {
            f.extracted_text_indexed = true;
        }
        Ok(())
    }

    fn list_course_files(&self, course_id: i64) -> LockerResult<Vec<FileRecord>> {
        let mut files: Vec<FileRecord> = self
            .state
            .lock()
            .unwrap()
            .files
            .values()
            .filter(|f| f.course_id == course_id)
            .cloned()
            .collect();
        files.sort_by_key(|f| f.id);
        Ok(files)
    }

    fn upsert_assignment(&self, assignment: &AssignmentRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .assignments
            .insert(assignment.id, assignment.clone());
        Ok(())
    }

    fn list_course_assignments(&self, course_id: i64) -> LockerResult<Vec<AssignmentRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .assignments
            .values()
            .filter(|a| a.course_id == course_id)
            .cloned()
            .collect())
    }

    fn upsert_submission(&self, submission: &SubmissionRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .submissions
            .insert(submission.id, submission.clone());
        Ok(())
    }

    fn list_course_submissions(&self, course_id: i64) -> LockerResult<Vec<SubmissionRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .submissions
            .values()
            .filter(|s| s.course_id == course_id)
            .cloned()
            .collect())
    }

    fn get_submission_attachment_state(
        &self,
        attachment_id: i64,
    ) -> LockerResult<Option<ExistingFileState>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .submission_attachments
            .get(&attachment_id)
            .map(|a| ExistingFileState {
                canvas_updated_at: None,
                size_bytes: a.size_bytes,
                local_path: a.local_path.clone(),
                sha256: a.sha256.clone(),
                download_status: a.download_status.clone(),
                extracted_text_indexed: false,
            }))
    }

    fn upsert_submission_attachment(
        &self,
        attachment: &SubmissionAttachmentRecord,
    ) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .submission_attachments
            .insert(attachment.id, attachment.clone());
        Ok(())
    }

    fn mark_submission_attachment_downloaded(
        &self,
        attachment_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        if let Some(a) = self
            .state
            .lock()
            .unwrap()
            .submission_attachments
            .get_mut(&attachment_id)
        {
            a.local_path = Some(local_path.to_string());
            a.sha256 = Some(sha256.to_string());
            a.size_bytes = size_bytes;
            a.download_status = "downloaded".to_string();
        }
        Ok(())
    }

    fn mark_submission_attachment_failed(
        &self,
        attachment_id: i64,
        error_message: &str,
    ) -> LockerResult<()> {
        if let Some(a) = self
            .state
            .lock()
            .unwrap()
            .submission_attachments
            .get_mut(&attachment_id)
        {
            a.download_status = "failed".to_string();
            a.error_message = Some(error_message.to_string());
        }
        Ok(())
    }

    fn list_course_submission_attachments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionAttachmentRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .submission_attachments
            .values()
            .filter(|a| a.course_id == course_id)
            .cloned()
            .collect())
    }

    fn upsert_submission_comment(&self, comment: &SubmissionCommentRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .submission_comments
            .insert(comment.id, comment.clone());
        Ok(())
    }

    fn list_submission_comments(
        &self,
        submission_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .submission_comments
            .values()
            .filter(|c| c.submission_id == submission_id)
            .cloned()
            .collect())
    }

    fn upsert_post(&self, post: &PostRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .posts
            .insert(post.id, post.clone());
        Ok(())
    }

    fn list_course_posts(&self, course_id: i64) -> LockerResult<Vec<PostRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .posts
            .values()
            .filter(|p| p.course_id == course_id)
            .cloned()
            .collect())
    }

    fn upsert_post_reply(&self, reply: &PostReplyRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .post_replies
            .insert(reply.id, reply.clone());
        Ok(())
    }

    fn list_post_replies(&self, post_id: i64) -> LockerResult<Vec<PostReplyRecord>> {
        let mut replies: Vec<PostReplyRecord> = self
            .state
            .lock()
            .unwrap()
            .post_replies
            .values()
            .filter(|r| r.post_id == post_id)
            .cloned()
            .collect();
        replies.sort_by_key(|r| r.id);
        Ok(replies)
    }

    fn get_linked_resource(&self, resource_id: &str) -> LockerResult<Option<LinkedResourceRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .linked_resources
            .get(resource_id)
            .cloned())
    }

    fn upsert_linked_resource(&self, resource: &LinkedResourceRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .linked_resources
            .insert(resource.id.clone(), resource.clone());
        Ok(())
    }

    fn list_course_linked_resources(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<LinkedResourceRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .linked_resources
            .values()
            .filter(|r| r.course_id == course_id)
            .cloned()
            .collect())
    }

    fn upsert_content_reference(&self, reference: &ContentReferenceRecord) -> LockerResult<()> {
        let mut st = self.state.lock().unwrap();
        if !st.content_references.contains(reference) {
            st.content_references.push(reference.clone());
        }
        Ok(())
    }

    fn upsert_sync_run(&self, run: &SyncRunRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .sync_runs
            .insert(run.id.clone(), run.clone());
        Ok(())
    }

    fn get_completed_stages(&self, course_id: i64) -> LockerResult<Vec<SyncStage>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .checkpoints
            .get(&course_id)
            .cloned()
            .unwrap_or_default())
    }

    fn record_stage_checkpoint(
        &self,
        course_id: i64,
        stage: SyncStage,
        _completed_at: &str,
    ) -> LockerResult<()> {
        let mut st = self.state.lock().unwrap();
        let entry = st.checkpoints.entry(course_id).or_default();
        if !entry.contains(&stage) {
            entry.push(stage);
        }
        Ok(())
    }

    fn clear_course_checkpoints(&self, course_id: i64) -> LockerResult<()> {
        self.state.lock().unwrap().checkpoints.remove(&course_id);
        Ok(())
    }

    fn upsert_course_external_tool(&self, tool: &CourseExternalToolRecord) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .external_tools
            .insert(tool.id.clone(), tool.clone());
        Ok(())
    }

    fn get_submission_comment_attachment_state(
        &self,
        attachment_id: i64,
    ) -> LockerResult<Option<ExistingFileState>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .submission_comment_attachments
            .get(&attachment_id)
            .map(|a| ExistingFileState {
                canvas_updated_at: None,
                size_bytes: a.size_bytes,
                local_path: a.local_path.clone(),
                sha256: a.sha256.clone(),
                download_status: a.download_status.clone(),
                extracted_text_indexed: false,
            }))
    }

    fn upsert_submission_comment_attachment_with_canvas_id(
        &self,
        attachment: &SubmissionCommentAttachmentRecord,
        _canvas_attachment_id: i64,
    ) -> LockerResult<()> {
        self.state
            .lock()
            .unwrap()
            .submission_comment_attachments
            .insert(attachment.id, attachment.clone());
        Ok(())
    }

    fn mark_submission_comment_attachment_downloaded(
        &self,
        attachment_id: i64,
        local_path: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> LockerResult<()> {
        if let Some(a) = self
            .state
            .lock()
            .unwrap()
            .submission_comment_attachments
            .get_mut(&attachment_id)
        {
            a.local_path = Some(local_path.to_string());
            a.sha256 = Some(sha256.to_string());
            a.size_bytes = size_bytes;
            a.download_status = "downloaded".to_string();
        }
        Ok(())
    }

    fn mark_submission_comment_attachment_failed(
        &self,
        attachment_id: i64,
        error_message: &str,
    ) -> LockerResult<()> {
        if let Some(a) = self
            .state
            .lock()
            .unwrap()
            .submission_comment_attachments
            .get_mut(&attachment_id)
        {
            a.download_status = "failed".to_string();
            a.error_message = Some(error_message.to_string());
        }
        Ok(())
    }

    fn list_course_submission_comment_attachments(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<SubmissionCommentAttachmentRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .submission_comment_attachments
            .values()
            .filter(|a| a.course_id == course_id)
            .cloned()
            .collect())
    }
}

#[derive(Default)]
struct RecordingSearchIndexer {
    docs: Mutex<Vec<SearchIndexDocument>>,
    binaries: Mutex<Vec<BinaryIndexRequest>>,
}

impl SearchIndexer for RecordingSearchIndexer {
    fn index_document(&self, doc: &SearchIndexDocument) -> LockerResult<()> {
        self.docs.lock().unwrap().push(doc.clone());
        Ok(())
    }

    fn index_binary_file(&self, req: &BinaryIndexRequest) -> LockerResult<()> {
        self.binaries.lock().unwrap().push(req.clone());
        Ok(())
    }
}

struct FakeCourseFixture {
    course: CanvasCourseData,
    modules: Vec<CanvasModuleData>,
    pages: Vec<CanvasPageData>,
    folders: Vec<CanvasFolderData>,
    files: Vec<CanvasFileData>,
    extra_files_by_id: HashMap<i64, CanvasFileData>,
    assignments: Vec<CanvasAssignmentData>,
    announcements: Vec<CanvasPostData>,
    discussions: Vec<CanvasPostData>,
    replies: HashMap<i64, Vec<CanvasPostReplyData>>,
    quizzes: Vec<CanvasQuizData>,
    binary_payloads: HashMap<String, Vec<u8>>,
    forbid_files_tab: bool,
    forbid_pages_index: bool,
    forbid_file_metadata_ids: Vec<i64>,
}

struct FakeCanvasSource {
    base_url: String,
    fixtures: HashMap<i64, FakeCourseFixture>,
    page_body_fetches: Arc<AtomicUsize>,
    module_fetches: Arc<AtomicUsize>,
    download_counts: Arc<Mutex<HashMap<String, usize>>>,
    /// If `Some(url_substring)`, returns `AuthRequired` when downloading a matching URL
    /// while `auth_expired` is true!
    auth_expired: Arc<AtomicBool>,
    fail_auth_on_download_substr: Option<String>,
    /// Optional synchronization hooks for deterministic pause/cancel tests.
    pause_gate_notify_entered: Option<Arc<Notify>>,
    pause_gate_release: Option<Arc<Notify>>,
}

impl CanvasSyncSource for FakeCanvasSource {
    fn institution_base_url(&self) -> &str {
        &self.base_url
    }

    fn fetch_course_detail(&self, course_id: i64) -> BoxFuture<'_, LockerResult<CanvasCourseData>> {
        let course = self.fixtures.get(&course_id).map(|f| f.course.clone());
        Box::pin(async move {
            course.ok_or_else(|| LockerError::invalid_input(format!("Unknown course {course_id}")))
        })
    }

    fn fetch_modules(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleData>>> {
        self.module_fetches.fetch_add(1, Ordering::SeqCst);
        let mods = self
            .fixtures
            .get(&course_id)
            .map(|f| f.modules.clone())
            .unwrap_or_default();
        let entered = self.pause_gate_notify_entered.clone();
        let release = self.pause_gate_release.clone();
        Box::pin(async move {
            if let Some(n) = entered {
                n.notify_one();
            }
            if let Some(r) = release {
                r.notified().await;
            }
            Ok(mods)
        })
    }

    fn fetch_module_items(
        &self,
        course_id: i64,
        module_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleItemData>>> {
        let items = self
            .fixtures
            .get(&course_id)
            .and_then(|f| f.modules.iter().find(|m| m.id == module_id))
            .map(|m| m.items.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(items) })
    }

    fn fetch_pages_list(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPageSummaryData>>> {
        let res = match self.fixtures.get(&course_id) {
            Some(f) if f.forbid_pages_index => {
                Err(LockerError::canvas_forbidden("Pages tab disabled"))
            }
            Some(f) => Ok(f
                .pages
                .iter()
                .map(|p| CanvasPageSummaryData {
                    canvas_page_id: p.canvas_page_id,
                    slug: p.slug.clone(),
                    title: p.title.clone(),
                    html_url: p.html_url.clone(),
                    updated_at: p.updated_at.clone(),
                    is_front_page: p.is_front_page,
                })
                .collect()),
            None => Ok(Vec::new()),
        };
        Box::pin(async move { res })
    }

    fn fetch_page_body(
        &self,
        course_id: i64,
        slug: &str,
    ) -> BoxFuture<'_, LockerResult<CanvasPageData>> {
        self.page_body_fetches.fetch_add(1, Ordering::SeqCst);
        let page = self
            .fixtures
            .get(&course_id)
            .and_then(|f| f.pages.iter().find(|p| p.slug == slug))
            .cloned();
        let slug_owned = slug.to_string();
        Box::pin(async move {
            page.ok_or_else(|| {
                LockerError::canvas_forbidden(format!("Page `{slug_owned}` not found"))
            })
        })
    }

    fn fetch_folders(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFolderData>>> {
        let res = match self.fixtures.get(&course_id) {
            Some(f) if f.forbid_files_tab => {
                Err(LockerError::canvas_forbidden("Folders tab disabled"))
            }
            Some(f) => Ok(f.folders.clone()),
            None => Ok(Vec::new()),
        };
        Box::pin(async move { res })
    }

    fn fetch_files(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFileData>>> {
        let res = match self.fixtures.get(&course_id) {
            Some(f) if f.forbid_files_tab => {
                Err(LockerError::canvas_forbidden("Files tab disabled (403)"))
            }
            Some(f) => Ok(f.files.clone()),
            None => Ok(Vec::new()),
        };
        Box::pin(async move { res })
    }

    fn fetch_file_metadata(&self, file_id: i64) -> BoxFuture<'_, LockerResult<CanvasFileData>> {
        for f in self.fixtures.values() {
            if f.forbid_file_metadata_ids.contains(&file_id) {
                return Box::pin(async move {
                    Err(LockerError::canvas_forbidden(format!(
                        "Metadata for file {file_id} forbidden"
                    )))
                });
            }
            if let Some(found) = f
                .files
                .iter()
                .find(|x| x.id == file_id)
                .or_else(|| f.extra_files_by_id.get(&file_id))
            {
                let cloned = found.clone();
                return Box::pin(async move { Ok(cloned) });
            }
        }
        Box::pin(async move {
            Err(LockerError::canvas_forbidden(format!(
                "Unknown file {file_id}"
            )))
        })
    }

    fn fetch_assignments_with_submissions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasAssignmentData>>> {
        let list = self
            .fixtures
            .get(&course_id)
            .map(|f| f.assignments.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(list) })
    }

    fn fetch_self_submission(
        &self,
        _course_id: i64,
        _assignment_id: i64,
    ) -> BoxFuture<'_, LockerResult<Option<CanvasSubmissionData>>> {
        Box::pin(async move { Ok(None) })
    }

    fn fetch_announcements(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>> {
        let list = self
            .fixtures
            .get(&course_id)
            .map(|f| f.announcements.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(list) })
    }

    fn fetch_discussions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>> {
        let list = self
            .fixtures
            .get(&course_id)
            .map(|f| f.discussions.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(list) })
    }

    fn fetch_discussion_view(
        &self,
        course_id: i64,
        topic_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostReplyData>>> {
        let list = self
            .fixtures
            .get(&course_id)
            .and_then(|f| f.replies.get(&topic_id))
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(list) })
    }

    fn fetch_quizzes(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizData>>> {
        let list = self
            .fixtures
            .get(&course_id)
            .map(|f| f.quizzes.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(list) })
    }

    fn download_to_path<'a>(
        &'a self,
        download_url: &'a str,
        dest_path: &'a Path,
    ) -> BoxFuture<'a, LockerResult<u64>> {
        let expired = self.auth_expired.load(Ordering::SeqCst);
        let should_fail_auth = expired
            && self
                .fail_auth_on_download_substr
                .as_deref()
                .map(|sub| download_url.contains(sub))
                .unwrap_or(false);

        let payload = self
            .fixtures
            .values()
            .find_map(|f| f.binary_payloads.get(download_url).cloned())
            .unwrap_or_else(|| SAMPLE_PDF.to_vec());
        let counts = self.download_counts.clone();
        let url_owned = download_url.to_string();

        Box::pin(async move {
            if should_fail_auth {
                return Err(LockerError::auth_required(
                    "Canvas session expired mid-download",
                ));
            }
            *counts.lock().unwrap().entry(url_owned).or_insert(0) += 1;
            std::fs::write(dest_path, &payload)?;
            Ok(payload.len() as u64)
        })
    }
}

struct SwappableCredentialProvider {
    inst_url: String,
    source: Mutex<Arc<dyn CanvasSyncSource>>,
}

impl SyncCredentialProvider for SwappableCredentialProvider {
    fn build_canvas_source(&self) -> BoxFuture<'_, LockerResult<Arc<dyn CanvasSyncSource>>> {
        let src = self.source.lock().unwrap().clone();
        Box::pin(async move { Ok(src) })
    }

    fn institution_url(&self) -> String {
        self.inst_url.clone()
    }
}

async fn spawn_external_readings_server() -> String {
    let article_html = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Memory Hierarchy Deep Dive</title></head>
      <body>
        <nav>Skip Navigation</nav>
        <article>
          <h1>Memory Hierarchy Deep Dive</h1>
          <p>Caches exploit spatial and temporal locality across L1, L2, and L3 levels to hide DRAM access latencies in modern out-of-order superscalar processors.</p>
          <p>Understanding associativity, write-back buffers, and virtual memory TLBs allows systems programmers to write dramatically faster data structures.</p>
          <img src="/img/diagram.png" alt="Cache Levels" />
        </article>
      </body>
    </html>
    "#;

    let app = Router::new()
        .route(
            "/papers/attention.pdf",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/pdf")
                    .body(Body::from(SAMPLE_PDF))
                    .unwrap()
            }),
        )
        .route(
            "/articles/memory-hierarchy",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Body::from(article_html))
                    .unwrap()
            }),
        )
        .route(
            "/img/diagram.png",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "image/png")
                    .body(Body::from(TINY_PNG))
                    .unwrap()
            }),
        )
        .route(
            "/journal/locked",
            get(|| async { (StatusCode::FORBIDDEN, "Institutional login required") }),
        );

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ext server");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

fn build_rich_cs101_fixture(ext_base: &str) -> FakeCourseFixture {
    let canvas_base = "https://canvas.school.edu";
    let five_link_page_html = format!(
        r#"
        <h2>Week 4 Readings</h2>
        <p>Please read all five items below before Thursday's seminar:</p>
        <ul>
          <li><a href="{canvas_base}/courses/101/files/5002">Lecture 04 Slides</a></li>
          <li><a href="{ext_base}/papers/attention.pdf">Attention Is All You Need</a></li>
          <li><a href="{ext_base}/articles/memory-hierarchy">Memory Hierarchy Deep Dive</a></li>
          <li><a href="{ext_base}/journal/locked">ACM Locked Journal Paper</a></li>
          <li><a href="https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123">Week 4 Recorded Lecture</a></li>
        </ul>
        "#
    );

    let mut binary_payloads = HashMap::new();
    binary_payloads.insert(
        format!("{canvas_base}/courses/101/files/5001/download"),
        SAMPLE_PDF.to_vec(),
    );
    binary_payloads.insert(
        format!("{canvas_base}/courses/101/files/5002/download"),
        SAMPLE_PDF.to_vec(),
    );
    binary_payloads.insert(
        format!("{canvas_base}/files/7001/download"),
        b"/* custom allocator.c */\nint main() { return 0; }\n".to_vec(),
    );
    binary_payloads.insert(
        format!("{canvas_base}/files/7002/download"),
        SAMPLE_PDF.to_vec(),
    );

    let mut extra_files = HashMap::new();
    extra_files.insert(
        5002,
        CanvasFileData {
            id: 5002,
            folder_id: None,
            display_name: "Lecture 04 Slides.pdf".to_string(),
            filename: "Lecture 04 Slides.pdf".to_string(),
            content_type: "application/pdf".to_string(),
            size_bytes: SAMPLE_PDF.len() as i64,
            url: Some(format!("{canvas_base}/courses/101/files/5002/download")),
            updated_at: Some("2025-09-20T12:00:00Z".to_string()),
        },
    );

    let mut rubric_assessment = HashMap::new();
    rubric_assessment.insert(
        "crit_1".to_string(),
        CanvasRubricAssessmentEntry {
            points: Some(48.0),
            rating_id: Some("rat_full".to_string()),
            comments: Some("Clean coalescing implementation!".to_string()),
        },
    );

    let mut replies = HashMap::new();
    replies.insert(
        8002,
        vec![
            CanvasPostReplyData {
                id: 901,
                parent_reply_id: None,
                author_name: Some("Alice Student".to_string()),
                created_at: Some("2025-10-01T14:00:00Z".to_string()),
                message_html: "<p>Can we build a lock-free ring buffer?</p>".to_string(),
                attachment: None,
            },
            CanvasPostReplyData {
                id: 902,
                parent_reply_id: Some(901),
                author_name: Some("Prof. Systems".to_string()),
                created_at: Some("2025-10-01T15:00:00Z".to_string()),
                message_html: "<p>Yes, great topic! Document memory ordering.</p>".to_string(),
                attachment: None,
            },
        ],
    );

    FakeCourseFixture {
        course: CanvasCourseData {
            id: 101,
            institution_id: "inst_test".to_string(),
            course_code: "CS 101".to_string(),
            name: "Intro to Systems".to_string(),
            term_id: Some(20251),
            term_name: "2025 Fall".to_string(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".to_string(),
            start_at: Some("2025-09-01T00:00:00Z".to_string()),
            end_at: Some("2025-12-15T00:00:00Z".to_string()),
            instructor_names: vec!["Prof. Systems".to_string()],
            syllabus_body: Some(
                "<p>Welcome to CS 101! Grading is 50% projects, 50% exams.</p>".to_string(),
            ),
            raw_json: None,
        },
        modules: vec![CanvasModuleData {
            id: 1001,
            name: "Foundations & Memory".to_string(),
            position: 1,
            published: true,
            items_count: Some(2),
            items: vec![
                CanvasModuleItemData {
                    id: 2001,
                    module_id: 1001,
                    title: "Week 4 Readings".to_string(),
                    item_type: "Page".to_string(),
                    position: 1,
                    indent: 0,
                    content_id: None,
                    page_url: Some("week-4-readings".to_string()),
                    external_url: None,
                    html_url: None,
                    sessionless_launch_url: None,
                },
                CanvasModuleItemData {
                    id: 2002,
                    module_id: 1001,
                    title: "Lecture 01 Slides".to_string(),
                    item_type: "File".to_string(),
                    position: 2,
                    indent: 1,
                    content_id: Some(5001),
                    page_url: None,
                    external_url: None,
                    html_url: None,
                    sessionless_launch_url: None,
                },
            ],
        }],
        pages: vec![CanvasPageData {
            canvas_page_id: Some(3001),
            slug: "week-4-readings".to_string(),
            title: "Week 4 Readings".to_string(),
            html_url: Some(format!("{canvas_base}/courses/101/pages/week-4-readings")),
            updated_at: Some("2025-09-21T10:00:00Z".to_string()),
            body_html: Some(five_link_page_html),
            is_front_page: false,
        }],
        folders: vec![CanvasFolderData {
            id: 10,
            name: "Lectures".to_string(),
            full_name: "course files/Lectures".to_string(),
        }],
        files: vec![CanvasFileData {
            id: 5001,
            folder_id: Some(10),
            display_name: "Lecture 01 Slides.pdf".to_string(),
            filename: "Lecture 01 Slides.pdf".to_string(),
            content_type: "application/pdf".to_string(),
            size_bytes: SAMPLE_PDF.len() as i64,
            url: Some(format!("{canvas_base}/courses/101/files/5001/download")),
            updated_at: Some("2025-09-02T09:00:00Z".to_string()),
        }],
        extra_files_by_id: extra_files,
        assignments: vec![
            CanvasAssignmentData {
                id: 4001,
                name: "HW 01 - Custom Allocator".to_string(),
                html_url: Some(format!("{canvas_base}/courses/101/assignments/4001")),
                due_at: Some("2025-09-30T23:59:00Z".to_string()),
                points_possible: Some(50.0),
                submission_types: vec!["online_upload".to_string()],
                rubric: vec![RubricCriterion {
                    id: "crit_1".to_string(),
                    description: "Correctness & Coalescing".to_string(),
                    long_description: Some("Free list coalesces adjacent blocks".to_string()),
                    points: 50.0,
                    ratings: vec![RubricRating {
                        id: "rat_full".to_string(),
                        description: "Full Marks".to_string(),
                        long_description: None,
                        points: 50.0,
                    }],
                    earned_points: Some(48.0),
                    earned_rating_id: Some("rat_full".to_string()),
                    comments: Some("Clean coalescing implementation!".to_string()),
                }],
                updated_at: Some("2025-09-10T00:00:00Z".to_string()),
                description_html: Some(
                    "<p>Implement malloc and free using an explicit free list.</p>".to_string(),
                ),
                external_tool_url: None,
                external_tool_id: None,
                is_quiz_lti: false,
                quiz_id: None,
                assignment_group_id: None,
                annotatable_attachment_id: None,
                turnitin_enabled: false,
                submission: Some(CanvasSubmissionData {
                    id: Some(6001),
                    attempt: Some(1),
                    workflow_state: Some("graded".to_string()),
                    submission_type: Some("online_upload".to_string()),
                    submitted_at: Some("2025-09-29T18:00:00Z".to_string()),
                    graded_at: Some("2025-10-03T12:00:00Z".to_string()),
                    score: Some(48.0),
                    grade: Some("48/50".to_string()),
                    late: false,
                    missing: false,
                    body_html: None,
                    submitted_url: None,
                    external_tool_url: None,
                    preview_url: None,
                    media_comment_url: None,
                    discussion_entry_htmls: Vec::new(),
                    rubric_assessment,
                    attachments: vec![
                        CanvasSubmissionAttachmentData {
                            id: 7001,
                            display_name: "allocator.c".to_string(),
                            filename: "allocator.c".to_string(),
                            content_type: "text/x-c".to_string(),
                            size_bytes: b"/* custom allocator.c */\nint main() { return 0; }\n"
                                .len() as i64,
                            url: Some(format!("{canvas_base}/files/7001/download")),
                            preview_url: None,
                        },
                        CanvasSubmissionAttachmentData {
                            id: 7002,
                            display_name: "report.pdf".to_string(),
                            filename: "report.pdf".to_string(),
                            content_type: "application/pdf".to_string(),
                            size_bytes: SAMPLE_PDF.len() as i64,
                            url: Some(format!("{canvas_base}/files/7002/download")),
                            preview_url: None,
                        },
                    ],
                    comments: vec![CanvasSubmissionCommentData {
                        id: 7501,
                        author_name: "TA Jordan".to_string(),
                        author_id: Some(88),
                        created_at: Some("2025-10-03T12:05:00Z".to_string()),
                        comment_text: "Great throughput benchmarks on large allocations!"
                            .to_string(),
                        attachments: Vec::new(),
                    }],
                }),
            },
            CanvasAssignmentData {
                id: 4002,
                name: "Reflection Essay".to_string(),
                html_url: None,
                due_at: Some("2025-10-15T23:59:00Z".to_string()),
                points_possible: Some(20.0),
                submission_types: vec!["online_text_entry".to_string()],
                rubric: Vec::new(),
                updated_at: None,
                description_html: Some(
                    "<p>Write a short reflection on cache locality.</p>".to_string(),
                ),
                external_tool_url: None,
                external_tool_id: None,
                is_quiz_lti: false,
                quiz_id: None,
                assignment_group_id: None,
                annotatable_attachment_id: None,
                turnitin_enabled: false,
                submission: Some(CanvasSubmissionData {
                    id: Some(6002),
                    attempt: Some(1),
                    workflow_state: Some("graded".to_string()),
                    submission_type: Some("online_text_entry".to_string()),
                    submitted_at: Some("2025-10-14T20:00:00Z".to_string()),
                    graded_at: Some("2025-10-16T09:00:00Z".to_string()),
                    score: Some(20.0),
                    grade: Some("A".to_string()),
                    late: false,
                    missing: false,
                    body_html: Some(
                        "<p>Cache blocking improved matrix multiply speed by 4x.</p>".to_string(),
                    ),
                    submitted_url: None,
                    external_tool_url: None,
                    preview_url: None,
                    media_comment_url: None,
                    discussion_entry_htmls: Vec::new(),
                    rubric_assessment: HashMap::new(),
                    attachments: Vec::new(),
                    comments: Vec::new(),
                }),
            },
            CanvasAssignmentData {
                id: 4003,
                name: "Final Project Proposal".to_string(),
                html_url: None,
                due_at: Some("2025-11-30T23:59:00Z".to_string()),
                points_possible: Some(100.0),
                submission_types: vec!["online_upload".to_string()],
                rubric: Vec::new(),
                updated_at: None,
                description_html: Some("<p>Upcoming unsubmitted project proposal.</p>".to_string()),
                external_tool_url: None,
                external_tool_id: None,
                is_quiz_lti: false,
                quiz_id: None,
                assignment_group_id: None,
                annotatable_attachment_id: None,
                turnitin_enabled: false,
                submission: None,
            },
        ],
        announcements: vec![CanvasPostData {
            id: 8001,
            post_type: PostType::Announcement,
            title: "Welcome to CS 101".to_string(),
            author_name: Some("Prof. Systems".to_string()),
            posted_at: Some("2025-09-01T08:00:00Z".to_string()),
            last_reply_at: None,
            discussion_subentry_count: Some(0),
            html_url: None,
            message_html: Some("<p>Office hours start next Tuesday.</p>".to_string()),
            attachments: Vec::new(),
        }],
        discussions: vec![CanvasPostData {
            id: 8002,
            post_type: PostType::Discussion,
            title: "Final Project Ideas".to_string(),
            author_name: Some("Prof. Systems".to_string()),
            posted_at: Some("2025-10-01T10:00:00Z".to_string()),
            last_reply_at: None,
            discussion_subentry_count: None,
            html_url: None,
            message_html: Some("<p>Post your project pitch below.</p>".to_string()),
            attachments: Vec::new(),
        }],
        replies,
        quizzes: vec![CanvasQuizData {
            id: 9501,
            title: "Week 1 Readiness Quiz".to_string(),
            html_url: None,
            description_html: Some("<p>Covers pointer arithmetic basics.</p>".to_string()),
            due_at: None,
            points_possible: Some(10.0),
            assignment_id: None,
        }],
        binary_payloads,
        forbid_files_tab: false,
        forbid_pages_index: false,
        forbid_file_metadata_ids: Vec::new(),
    }
}

fn test_harvester_config() -> HarvesterConfig {
    HarvesterConfig {
        allow_loopback_for_tests: true,
        ..HarvesterConfig::default()
    }
}

// ============================================================================
// 1. Full 11-Stage Course Sync + 5-Link Deep Reading Page + Rewriting + FTS
// ============================================================================

#[tokio::test]
async fn orchestrator_runs_all_11_stages_harvests_five_links_rewrites_and_indexes() {
    let tmp = TempDir::new().expect("tempdir");
    let ext_base = spawn_external_readings_server().await;

    let mut fixtures = HashMap::new();
    fixtures.insert(101, build_rich_cs101_fixture(&ext_base));

    let source = Arc::new(FakeCanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
        fixtures,
        page_body_fetches: Arc::new(AtomicUsize::new(0)),
        module_fetches: Arc::new(AtomicUsize::new(0)),
        download_counts: Arc::new(Mutex::new(HashMap::new())),
        auth_expired: Arc::new(AtomicBool::new(false)),
        fail_auth_on_download_substr: None,
        pause_gate_notify_entered: None,
        pause_gate_release: None,
    });
    let cred_provider = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source.clone()),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred_provider,
        storage.clone(),
        vault.clone(),
        indexer.clone(),
        events.clone(),
        test_harvester_config(),
    );

    let start_res = orchestrator
        .start(vec![101], None)
        .await
        .expect("start sync");
    assert!(!start_res.run_id.is_empty());

    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);
    assert_eq!(snap.courses_done, 1);
    assert_eq!(snap.courses_total, 1);
    // 2 Canvas files (5001 + embedded 5002) + 2 submission attachments (7001, 7002) + 1 harvested external PDF = 5!
    assert_eq!(snap.files_downloaded, 5);
    assert_eq!(snap.articles_archived, 1);
    // 1 auth_required (403 locked journal) + 1 streaming_embed (Panopto) = 2!
    assert_eq!(snap.bookmarks_saved, 2);

    // Verify Stage 8 discovered embedded Canvas file 5002 via html_link.
    let files = storage.list_course_files(101).unwrap();
    let f5002 = files
        .iter()
        .find(|f| f.id == 5002)
        .expect("file 5002 discovered");
    assert_eq!(f5002.discovered_via, "html_link");
    assert_eq!(f5002.download_status, "downloaded");
    assert!(f5002.extracted_text_indexed);

    // Verify Stage 10 harvested all 4 external links with exact 4-tier statuses!
    let linked = storage.list_course_linked_resources(101).unwrap();
    assert_eq!(linked.len(), 4);
    assert!(linked
        .iter()
        .any(|r| r.tier == LinkedResourceTier::ExternalFile
            && r.status == LinkedResourceStatus::Downloaded));
    assert!(linked
        .iter()
        .any(|r| r.tier == LinkedResourceTier::WebArticle
            && r.status == LinkedResourceStatus::Archived));
    assert!(linked.iter().any(|r| r.tier == LinkedResourceTier::Bookmark
        && r.status == LinkedResourceStatus::AuthRequired));
    assert!(linked.iter().any(|r| r.tier == LinkedResourceTier::Bookmark
        && r.status == LinkedResourceStatus::StreamingEmbed));

    // Verify Stage 11 rewrote Markdown links & HTML snapshot annotations on disk!
    let page = storage.list_course_pages(101).unwrap().pop().unwrap();
    let page_md = String::from_utf8(
        vault
            .read_bytes(page.local_md_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(page_md.contains("Lecture%2004%20Slides.pdf"));
    assert!(page_md.contains("./Readings/attention.pdf"));
    assert!(page_md.contains("./Readings/Memory%20Hierarchy%20Deep%20Dive.md"));
    assert!(page_md.contains("External link — sign-in required"));
    assert!(page_md.contains("External link — streaming/interactive"));

    let page_snap = String::from_utf8(
        vault
            .read_bytes(page.snapshot_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(page_snap.contains("data-locker-kind=\"file\""));
    assert!(page_snap.contains("data-locker-kind=\"article\""));
    assert!(page_snap.contains("data-locker-kind=\"bookmark\""));

    // Verify My Work Feedback.md contains submitted files, rubric assessment, and TA comments!
    let subs = storage.list_course_submissions(101).unwrap();
    let hw1_sub = subs.iter().find(|s| s.assignment_id == 4001).unwrap();
    let fb_md = String::from_utf8(
        vault
            .read_bytes(hw1_sub.feedback_md_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(fb_md.contains("allocator.c"));
    assert!(fb_md.contains("report.pdf"));
    assert!(fb_md.contains("TA Jordan"));
    assert!(fb_md.contains("Clean coalescing implementation"));

    // Verify nested discussion reply tree in Markdown!
    let posts = storage.list_course_posts(101).unwrap();
    let disc = posts.iter().find(|p| p.id == 8002).unwrap();
    let disc_md = String::from_utf8(
        vault
            .read_bytes(disc.local_md_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(disc_md.contains("Alice Student"));
    assert!(disc_md.contains("> **Prof. Systems**"));

    // Verify Stage 11 indexed course, page, assignments, submissions, posts, files, & article!
    let indexed_docs = indexer.docs.lock().unwrap();
    let indexed_bins = indexer.binaries.lock().unwrap();
    assert!(indexed_docs
        .iter()
        .any(|d| d.entity_kind == SearchEntityKind::Course));
    assert!(indexed_docs
        .iter()
        .any(|d| d.entity_kind == SearchEntityKind::Page));
    assert!(indexed_docs
        .iter()
        .any(|d| d.entity_kind == SearchEntityKind::Assignment));
    assert!(indexed_docs
        .iter()
        .any(|d| d.entity_kind == SearchEntityKind::Submission && d.body.contains("TA Jordan")));
    assert!(indexed_docs
        .iter()
        .any(|d| d.entity_kind == SearchEntityKind::Post));
    assert!(indexed_docs
        .iter()
        .any(|d| d.entity_kind == SearchEntityKind::Article));
    // 2 Canvas files + 2 submission attachments + 1 external PDF = 5 binary index requests!
    assert_eq!(indexed_bins.len(), 5);

    // Verify sync:finished event emitted once with matching summary.
    let finished = events.finished_events();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].status, SyncRunStatus::Completed);
    assert_eq!(finished[0].summary.files_downloaded, 5);
}

// ============================================================================
// 2. Hidden Files Tab (403 Forbidden) Recovery + Verifier File Download
// ============================================================================

#[tokio::test]
async fn hidden_files_tab_403_emits_warning_and_recovers_html_and_verifier_files() {
    let tmp = TempDir::new().expect("tempdir");
    let canvas_base = "https://canvas.school.edu";

    let mut extra_files = HashMap::new();
    extra_files.insert(
        9001,
        CanvasFileData {
            id: 9001,
            folder_id: None,
            display_name: "Kant Critique.pdf".to_string(),
            filename: "Kant Critique.pdf".to_string(),
            content_type: "application/pdf".to_string(),
            size_bytes: SAMPLE_PDF.len() as i64,
            url: Some(format!("{canvas_base}/courses/204/files/9001/download")),
            updated_at: Some("2025-09-12T00:00:00Z".to_string()),
        },
    );

    let mut payloads = HashMap::new();
    payloads.insert(
        format!("{canvas_base}/courses/204/files/9001/download"),
        SAMPLE_PDF.to_vec(),
    );
    payloads.insert(
        format!("{canvas_base}/courses/204/files/9002/download?verifier=abc"),
        SAMPLE_PDF.to_vec(),
    );

    let fixture = FakeCourseFixture {
        course: CanvasCourseData {
            id: 204,
            institution_id: "inst_test".to_string(),
            course_code: "PHIL 204".to_string(),
            name: "Epistemology".to_string(),
            term_id: Some(20251),
            term_name: "2025 Fall".to_string(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".to_string(),
            start_at: None,
            end_at: None,
            instructor_names: vec![],
            syllabus_body: None,
            raw_json: None,
        },
        modules: vec![CanvasModuleData {
            id: 2041,
            name: "Week 1".to_string(),
            position: 1,
            published: true,
            items_count: Some(1),
            items: vec![CanvasModuleItemData {
                id: 20411,
                module_id: 2041,
                title: "Primary Texts".to_string(),
                item_type: "Page".to_string(),
                position: 1,
                indent: 0,
                content_id: None,
                page_url: Some("primary-texts".to_string()),
                external_url: None,
                html_url: None,
                sessionless_launch_url: None,
            }],
        }],
        pages: vec![CanvasPageData {
            canvas_page_id: Some(2049),
            slug: "primary-texts".to_string(),
            title: "Primary Texts".to_string(),
            html_url: None,
            updated_at: Some("2025-09-12T00:00:00Z".to_string()),
            body_html: Some(
                r#"<p>Read <a href="/courses/204/files/9001">Kant Critique</a> and <a href="/files/9002/download?verifier=abc">Hume Addendum.pdf</a>.</p>"#
                    .to_string(),
            ),
            is_front_page: false,
        }],
        folders: Vec::new(),
        files: Vec::new(),
        extra_files_by_id: extra_files,
        assignments: Vec::new(),
        announcements: Vec::new(),
        discussions: Vec::new(),
        replies: HashMap::new(),
        quizzes: Vec::new(),
        binary_payloads: payloads,
        forbid_files_tab: true,
        forbid_pages_index: true, // Also test module-discovered page fallback when `/pages` is 403!
        forbid_file_metadata_ids: vec![9002], // Even `/api/v1/files/9002` is 403 -> download via verifier!
    };

    let mut fixtures = HashMap::new();
    fixtures.insert(204, fixture);

    let source = Arc::new(FakeCanvasSource {
        base_url: canvas_base.to_string(),
        fixtures,
        page_body_fetches: Arc::new(AtomicUsize::new(0)),
        module_fetches: Arc::new(AtomicUsize::new(0)),
        download_counts: Arc::new(Mutex::new(HashMap::new())),
        auth_expired: Arc::new(AtomicBool::new(false)),
        fail_auth_on_download_substr: None,
        pause_gate_notify_entered: None,
        pause_gate_release: None,
    });

    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: canvas_base.to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage.clone(),
        vault.clone(),
        indexer,
        events.clone(),
        test_harvester_config(),
    );

    orchestrator.start(vec![204], None).await.unwrap();
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);
    assert_eq!(snap.files_downloaded, 2);

    // Non-fatal warning emitted for restricted Files tab & Pages index.
    let warnings = events.warning_events();
    assert!(warnings
        .iter()
        .any(|w| w.stage == SyncStage::Files && w.message.contains("Files tab restricted")));
    assert!(warnings
        .iter()
        .any(|w| w.stage == SyncStage::Pages && w.message.contains("Pages index restricted")));

    // Both hidden files were discovered and downloaded cleanly!
    let files = storage.list_course_files(204).unwrap();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|f| f.download_status == "downloaded"));
    assert!(files.iter().all(|f| f.discovered_via == "html_link"));
}

// ============================================================================
// 3. Incremental Skip on Re-Sync (Zero Duplicate Page Fetches or Downloads)
// ============================================================================

#[tokio::test]
async fn incremental_resync_skips_unchanged_pages_and_binaries() {
    let tmp = TempDir::new().expect("tempdir");
    let ext_base = spawn_external_readings_server().await;

    let mut fixtures = HashMap::new();
    fixtures.insert(101, build_rich_cs101_fixture(&ext_base));

    let page_fetches = Arc::new(AtomicUsize::new(0));
    let download_counts = Arc::new(Mutex::new(HashMap::new()));

    let source = Arc::new(FakeCanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
        fixtures,
        page_body_fetches: page_fetches.clone(),
        module_fetches: Arc::new(AtomicUsize::new(0)),
        download_counts: download_counts.clone(),
        auth_expired: Arc::new(AtomicBool::new(false)),
        fail_auth_on_download_substr: None,
        pause_gate_notify_entered: None,
        pause_gate_release: None,
    });
    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage.clone(),
        vault.clone(),
        indexer,
        events,
        test_harvester_config(),
    );

    // First sync: fetches page + downloads all 4 Canvas binaries (2 files + 2 attachments).
    orchestrator.start(vec![101], None).await.unwrap();
    let first = orchestrator.wait_until_settled().await;
    assert_eq!(first.status, SyncRunStatus::Completed);
    assert_eq!(page_fetches.load(Ordering::SeqCst), 1);
    let first_dl_total: usize = download_counts.lock().unwrap().values().sum();
    assert_eq!(first_dl_total, 4);

    // Capture rewritten page Markdown after first sync.
    let page = storage.list_course_pages(101).unwrap().pop().unwrap();
    let page_md_after_first = String::from_utf8(
        vault
            .read_bytes(page.local_md_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(page_md_after_first.contains("./Readings/attention.pdf"));

    // Second incremental sync: skips unchanged page body & all unchanged binaries!
    orchestrator.start(vec![101], None).await.unwrap();
    let second = orchestrator.wait_until_settled().await;
    assert_eq!(second.status, SyncRunStatus::Completed);
    assert_eq!(
        page_fetches.load(Ordering::SeqCst),
        1,
        "Unchanged page must not be re-fetched on incremental sync"
    );
    let second_dl_total: usize = download_counts.lock().unwrap().values().sum();
    assert_eq!(
        second_dl_total, 4,
        "Unchanged Canvas files & submission attachments must not be re-downloaded"
    );
    let page_md_after_second = String::from_utf8(
        vault
            .read_bytes(page.local_md_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        page_md_after_first, page_md_after_second,
        "Incremental re-sync must preserve already-rewritten Markdown links intact"
    );
}

// ============================================================================
// 4. Mid-Sync AuthRequired Pause -> Re-Auth -> Resume Without Duplicate Downloads
// ============================================================================

#[tokio::test]
async fn auth_required_mid_sync_pauses_preserves_checkpoints_and_resumes_cleanly() {
    let tmp = TempDir::new().expect("tempdir");
    let ext_base = spawn_external_readings_server().await;

    let mut fixtures = HashMap::new();
    fixtures.insert(101, build_rich_cs101_fixture(&ext_base));

    let auth_expired = Arc::new(AtomicBool::new(true));
    let module_fetches = Arc::new(AtomicUsize::new(0));
    let download_counts = Arc::new(Mutex::new(HashMap::new()));

    // Fail with AuthRequired specifically when downloading file 5002 (leaving 5001 downloaded!).
    let source = Arc::new(FakeCanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
        fixtures,
        page_body_fetches: Arc::new(AtomicUsize::new(0)),
        module_fetches: module_fetches.clone(),
        download_counts: download_counts.clone(),
        auth_expired: auth_expired.clone(),
        fail_auth_on_download_substr: Some("/files/5002/".to_string()),
        pause_gate_notify_entered: None,
        pause_gate_release: None,
    });
    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage.clone(),
        vault.clone(),
        indexer,
        events.clone(),
        test_harvester_config(),
    );

    orchestrator.start(vec![101], None).await.unwrap();
    let paused = orchestrator.wait_until_settled().await;
    assert_eq!(paused.status, SyncRunStatus::PausedAuth);
    assert!(paused.auth_required_reason.is_some());

    // `sync:auth_required` emitted; `sync:finished` NOT yet emitted!
    assert_eq!(events.auth_required_events().len(), 1);
    assert!(events.finished_events().is_empty());

    // Checkpoints for Stages 1..=8 persisted; Stage 9 NOT checkpointed!
    let checkpoints = storage.get_completed_stages(101).unwrap();
    assert!(checkpoints.contains(&SyncStage::Syllabus));
    assert!(checkpoints.contains(&SyncStage::Modules));
    assert!(checkpoints.contains(&SyncStage::Pages));
    assert!(checkpoints.contains(&SyncStage::Files));
    assert!(checkpoints.contains(&SyncStage::Assignments));
    assert!(checkpoints.contains(&SyncStage::Posts));
    assert!(checkpoints.contains(&SyncStage::Quizzes));
    assert!(checkpoints.contains(&SyncStage::EmbeddedFiles));
    assert!(!checkpoints.contains(&SyncStage::Downloads));
    assert_eq!(module_fetches.load(Ordering::SeqCst), 1);

    // Simulate user completing SSO re-auth, then call `resume()`!
    auth_expired.store(false, Ordering::SeqCst);
    orchestrator.resume().await.expect("resume after re-auth");

    let final_snap = orchestrator.wait_until_settled().await;
    assert_eq!(final_snap.status, SyncRunStatus::Completed);
    assert_eq!(final_snap.courses_done, 1);

    // Checkpointed stages (e.g. Modules) were NOT re-fetched!
    assert_eq!(
        module_fetches.load(Ordering::SeqCst),
        1,
        "Checkpointed stages must not re-run on resume"
    );

    // Every Canvas binary was downloaded EXACTLY ONCE (zero duplicate downloads!).
    let counts = download_counts.lock().unwrap();
    for (url, &count) in counts.iter() {
        assert_eq!(
            count, 1,
            "Expected zero duplicate downloads for `{url}`, got {count}"
        );
    }
    assert_eq!(counts.len(), 4);

    // Stage 10 & Stage 11 completed cleanly after resume (check rewritten Markdown links!).
    let page = storage.list_course_pages(101).unwrap().pop().unwrap();
    let page_md = String::from_utf8(
        vault
            .read_bytes(page.local_md_path.as_deref().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(page_md.contains("./Readings/attention.pdf"));
    assert!(page_md.contains("./Readings/Memory%20Hierarchy%20Deep%20Dive.md"));
    assert_eq!(events.finished_events().len(), 1);
}

// ============================================================================
// 5. Cooperative Pause/Resume & Cancellation Tests
// ============================================================================

#[tokio::test]
async fn orchestrator_supports_cooperative_pause_resume_and_cancellation() {
    let tmp = TempDir::new().expect("tempdir");
    let ext_base = spawn_external_readings_server().await;

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let mut fixtures = HashMap::new();
    fixtures.insert(101, build_rich_cs101_fixture(&ext_base));

    let source = Arc::new(FakeCanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
        fixtures,
        page_body_fetches: Arc::new(AtomicUsize::new(0)),
        module_fetches: Arc::new(AtomicUsize::new(0)),
        download_counts: Arc::new(Mutex::new(HashMap::new())),
        auth_expired: Arc::new(AtomicBool::new(false)),
        fail_auth_on_download_substr: None,
        pause_gate_notify_entered: Some(entered.clone()),
        pause_gate_release: Some(release.clone()),
    });

    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage,
        vault,
        indexer,
        events.clone(),
        test_harvester_config(),
    );

    // 1. Start -> wait until inside Stage 2 -> pause -> release gate -> confirm Paused -> resume -> Completed!
    orchestrator.start(vec![101], None).await.unwrap();
    entered.notified().await;
    orchestrator.pause().await.unwrap();
    assert_eq!(orchestrator.get_status().status, SyncRunStatus::Paused);
    release.notify_one();

    // Yield briefly to confirm it stays parked while paused.
    tokio::task::yield_now().await;
    assert_eq!(orchestrator.get_status().status, SyncRunStatus::Paused);

    orchestrator.resume().await.unwrap();
    let done = orchestrator.wait_until_settled().await;
    assert_eq!(done.status, SyncRunStatus::Completed);

    // 2. Start a second run with force_full_resync -> cancel while blocked -> confirm Cancelled!
    orchestrator
        .start(
            vec![101],
            Some(SyncOptions {
                force_full_resync: Some(true),
                ..SyncOptions::default()
            }),
        )
        .await
        .unwrap();
    entered.notified().await;
    orchestrator.cancel().await.unwrap();
    release.notify_one();

    let cancelled = orchestrator.wait_until_settled().await;
    assert_eq!(cancelled.status, SyncRunStatus::Cancelled);
    let finished = events.finished_events();
    assert_eq!(finished.last().unwrap().status, SyncRunStatus::Cancelled);
}

#[tokio::test]
async fn cancel_from_paused_auth_finalizes_cleanly() {
    let tmp = TempDir::new().expect("tempdir");
    let ext_base = spawn_external_readings_server().await;

    let mut fixtures = HashMap::new();
    fixtures.insert(101, build_rich_cs101_fixture(&ext_base));

    let source = Arc::new(FakeCanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
        fixtures,
        page_body_fetches: Arc::new(AtomicUsize::new(0)),
        module_fetches: Arc::new(AtomicUsize::new(0)),
        download_counts: Arc::new(Mutex::new(HashMap::new())),
        auth_expired: Arc::new(AtomicBool::new(true)),
        fail_auth_on_download_substr: Some("/files/5002/".to_string()),
        pause_gate_notify_entered: None,
        pause_gate_release: None,
    });
    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage,
        vault,
        indexer,
        events.clone(),
        test_harvester_config(),
    );

    orchestrator.start(vec![101], None).await.unwrap();
    let paused = orchestrator.wait_until_settled().await;
    assert_eq!(paused.status, SyncRunStatus::PausedAuth);

    orchestrator
        .cancel()
        .await
        .expect("cancel from paused_auth");
    assert_eq!(orchestrator.get_status().status, SyncRunStatus::Cancelled);
    assert_eq!(events.finished_events().len(), 1);
    assert_eq!(events.finished_events()[0].status, SyncRunStatus::Cancelled);
}

// ============================================================================
// 6. Canvas HTTP 404 Resilience Tests (disabled tabs, wiki disabled, stale links)
// ============================================================================

struct Pages404CanvasSource {
    base_url: String,
}

impl Pages404CanvasSource {
    fn not_found(path: &str) -> LockerError {
        LockerError::network(format!("Canvas resource not found: {path} (HTTP 404)"))
            .with_details(r#"HTTP 404: {"status":"not_found","errors":[{"message":"The specified resource does not exist."}]}"#)
    }
}

impl CanvasSyncSource for Pages404CanvasSource {
    fn institution_base_url(&self) -> &str {
        &self.base_url
    }

    fn fetch_course_detail(&self, course_id: i64) -> BoxFuture<'_, LockerResult<CanvasCourseData>> {
        Box::pin(async move {
            Ok(CanvasCourseData {
                id: course_id,
                institution_id: "inst_real".to_string(),
                course_code: "HIST 301".to_string(),
                name: "Course With Disabled Pages".to_string(),
                term_id: Some(1),
                term_name: "2026 Fall".to_string(),
                enrollment_state: EnrollmentState::Active,
                workflow_state: "available".to_string(),
                start_at: None,
                end_at: None,
                instructor_names: vec!["Prof. Turing".to_string()],
                syllabus_body: Some(format!(
                    "<p>Welcome! See old broken file <a href=\"/courses/{course_id}/files/99999\">Missing.pdf</a></p>"
                )),
                raw_json: None,
            })
        })
    }

    fn fetch_modules(&self, _course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleData>>> {
        Box::pin(async move {
            Ok(vec![CanvasModuleData {
                id: 10,
                name: "Week 1".to_string(),
                position: 1,
                published: true,
                items_count: Some(2),
                items: vec![
                    CanvasModuleItemData {
                        id: 101,
                        module_id: 10,
                        title: "Deleted Page Link".to_string(),
                        item_type: "Page".to_string(),
                        position: 1,
                        indent: 0,
                        content_id: None,
                        page_url: Some("deleted-page-slug".to_string()),
                        external_url: None,
                        html_url: None,
                        sessionless_launch_url: None,
                    },
                    CanvasModuleItemData {
                        id: 102,
                        module_id: 10,
                        title: "Deleted File Link".to_string(),
                        item_type: "File".to_string(),
                        position: 2,
                        indent: 0,
                        content_id: Some(88888),
                        page_url: None,
                        external_url: None,
                        html_url: None,
                        sessionless_launch_url: None,
                    },
                ],
            }])
        })
    }

    fn fetch_module_items(
        &self,
        course_id: i64,
        module_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasModuleItemData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/modules/{module_id}/items"
            )))
        })
    }

    fn fetch_pages_list(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPageSummaryData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/pages"
            )))
        })
    }

    fn fetch_page_body(
        &self,
        course_id: i64,
        slug: &str,
    ) -> BoxFuture<'_, LockerResult<CanvasPageData>> {
        let slug = slug.to_string();
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/pages/{slug}"
            )))
        })
    }

    fn fetch_folders(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFolderData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/folders"
            )))
        })
    }

    fn fetch_files(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasFileData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/files"
            )))
        })
    }

    fn fetch_file_metadata(&self, file_id: i64) -> BoxFuture<'_, LockerResult<CanvasFileData>> {
        Box::pin(async move { Err(Self::not_found(&format!("/api/v1/files/{file_id}"))) })
    }

    fn fetch_assignments_with_submissions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasAssignmentData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/assignments"
            )))
        })
    }

    fn fetch_self_submission(
        &self,
        course_id: i64,
        assignment_id: i64,
    ) -> BoxFuture<'_, LockerResult<Option<CanvasSubmissionData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/assignments/{assignment_id}/submissions/self"
            )))
        })
    }

    fn fetch_announcements(
        &self,
        _course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>> {
        Box::pin(async move { Err(Self::not_found("/api/v1/announcements")) })
    }

    fn fetch_discussions(
        &self,
        course_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/discussion_topics"
            )))
        })
    }

    fn fetch_discussion_view(
        &self,
        course_id: i64,
        topic_id: i64,
    ) -> BoxFuture<'_, LockerResult<Vec<CanvasPostReplyData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/discussion_topics/{topic_id}/view"
            )))
        })
    }

    fn fetch_quizzes(&self, course_id: i64) -> BoxFuture<'_, LockerResult<Vec<CanvasQuizData>>> {
        Box::pin(async move {
            Err(Self::not_found(&format!(
                "/api/v1/courses/{course_id}/quizzes"
            )))
        })
    }

    fn download_to_path<'a>(
        &'a self,
        download_url: &'a str,
        _dest_path: &'a Path,
    ) -> BoxFuture<'a, LockerResult<u64>> {
        Box::pin(async move { Err(Self::not_found(download_url)) })
    }
}

#[tokio::test]
async fn course_sync_survives_canvas_404_on_pages_and_disabled_tabs() {
    let tmp = TempDir::new().expect("tempdir");
    let course_id = 72952;
    let source = Arc::new(Pages404CanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
    });
    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage.clone(),
        vault.clone(),
        indexer,
        events.clone(),
        test_harvester_config(),
    );

    orchestrator.start(vec![course_id], None).await.unwrap();
    let snap = orchestrator.wait_until_settled().await;

    assert_eq!(snap.status, SyncRunStatus::Completed);
    assert_eq!(snap.courses_done, 1);

    let course = storage
        .get_course_record(course_id)
        .unwrap()
        .expect("course persisted");
    assert_eq!(course.sync_status, CourseSyncStatus::Synced);
    assert!(
        course
            .syllabus_md_path
            .as_deref()
            .map(|p| vault.file_exists(p))
            .unwrap_or(false),
        "Syllabus.md must still be written when /pages returns 404"
    );

    // Ensure informative warnings were emitted rather than failing the course.
    let warnings = events.warning_events();
    assert!(
        warnings
            .iter()
            .any(|w| w.stage == SyncStage::Pages && w.message.contains("Pages disabled")),
        "expected Pages 404 warning, got: {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.stage == SyncStage::EmbeddedFiles && w.message.contains("99999")),
        "expected missing embedded file warning, got: {warnings:?}"
    );
}

#[test]
fn detects_all_external_platform_kinds_cleanly() {
    assert_eq!(
        detect_external_platform_kind(
            Some("https://www.gradescope.com/courses/12345"),
            Some("Gradescope"),
            false
        ),
        ExternalPlatformKind::Gradescope
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://github.com/org/repo"),
            Some("GitHub Classroom"),
            false
        ),
        ExternalPlatformKind::Github
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://us.edstem.org/courses/999/discussion"),
            Some("Ed Discussion"),
            false
        ),
        ExternalPlatformKind::EdDiscussion
    );
    assert_eq!(
        detect_external_platform_kind(Some("https://piazza.com/class/abc"), Some("Piazza"), false),
        ExternalPlatformKind::Piazza
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://drive.google.com/file/d/abc/view"),
            None,
            false
        ),
        ExternalPlatformKind::GoogleDrive
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://school.quiz-lti-iad-prod.instructure.com/lti/launch"),
            None,
            true
        ),
        ExternalPlatformKind::NewQuizzes
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://services.hbsp.harvard.edu/lti/links/content-launch"),
            Some("HBSP Case"),
            false
        ),
        ExternalPlatformKind::Hbsp
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=1"),
            None,
            false
        ),
        ExternalPlatformKind::VideoStream
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://connect.mheducation.com/connect/launch"),
            Some("McGraw-Hill Connect"),
            false
        ),
        ExternalPlatformKind::Courseware
    );
    assert_eq!(
        detect_external_platform_kind(
            Some("https://cs101.university.edu/syllabus"),
            Some("Course Website"),
            false
        ),
        ExternalPlatformKind::Other
    );
}

#[tokio::test]
async fn resume_hydrates_post_replies_for_harvester_and_preserves_assignment_grade_in_stage11() {
    let ext_base = spawn_external_readings_server().await;
    let tmp = TempDir::new().expect("tempdir");
    let course_id = 301;

    let mut fixtures = HashMap::new();
    fixtures.insert(course_id, build_rich_cs101_fixture(&ext_base));
    let source = Arc::new(FakeCanvasSource {
        base_url: "https://canvas.school.edu".to_string(),
        fixtures,
        page_body_fetches: Arc::new(AtomicUsize::new(0)),
        module_fetches: Arc::new(AtomicUsize::new(0)),
        download_counts: Arc::new(Mutex::new(HashMap::new())),
        auth_expired: Arc::new(AtomicBool::new(false)),
        fail_auth_on_download_substr: None,
        pause_gate_notify_entered: None,
        pause_gate_release: None,
    });
    let cred = Arc::new(SwappableCredentialProvider {
        inst_url: "https://canvas.school.edu".to_string(),
        source: Mutex::new(source),
    });
    let storage = Arc::new(InMemorySyncStorage::new(tmp.path()));
    let vault = Arc::new(TempVaultSink::new(tmp.path().to_path_buf()));
    let indexer = Arc::new(RecordingSearchIndexer::default());
    let events = Arc::new(RecordingEventSink::new());

    // Pre-seed storage + vault as if Stages 1..=7 already completed before pause,
    // including a graded assignment snapshot + a discussion post with a reply linking to attention.pdf!
    storage
        .upsert_course(&CourseSyncRecord {
            id: course_id,
            institution_id: "inst-test".to_string(),
            course_code: "CS 301".to_string(),
            name: "Systems Lab".to_string(),
            term_id: Some(1),
            term_name: "Fall 2025".to_string(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".to_string(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Hopper".to_string()],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: 210,
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Syncing,
            last_synced_at: None,
            raw_json: None,
        })
        .unwrap();

    let assign_md_rel = "Fall 2025/CS 301 - Systems Lab/Assignments/HW 1/Assignment.md";
    let assign_snap_rel = ".locker/snapshots/assignments/301/501.html";
    vault
        .write_bytes(
            assign_snap_rel,
            b"<p>Build a lock-free queue and analyze throughput.</p>",
        )
        .unwrap();
    storage
        .upsert_assignment(&AssignmentRecord {
            id: 501,
            course_id,
            name: "HW 1".to_string(),
            html_url: Some("https://canvas.school.edu/courses/301/assignments/501".to_string()),
            due_at: None,
            points_possible: Some(100.0),
            submission_types_json: "[\"online_upload\"]".to_string(),
            rubric_json: None,
            updated_at: None,
            local_md_path: Some(assign_md_rel.to_string()),
            snapshot_path: Some(assign_snap_rel.to_string()),
            description_md: Some("Build a lock-free queue.".to_string()),
            external_tool_url: None,
            external_platform: None,
            is_quiz_lti: false,
            quiz_id: None,
            assignment_group_name: Some("Homework".to_string()),
        })
        .unwrap();
    storage
        .upsert_submission(&SubmissionRecord {
            id: 9501,
            assignment_id: 501,
            course_id,
            attempt: Some(1),
            workflow_state: Some("graded".to_string()),
            submission_type: Some("online_upload".to_string()),
            submitted_at: None,
            graded_at: None,
            score: Some(97.5),
            grade: Some("A+".to_string()),
            late: false,
            missing: false,
            body_html: None,
            body_md: None,
            submitted_url: None,
            rubric_assessment_json: None,
            feedback_md_path: None,
        })
        .unwrap();

    let post_md_rel = "Fall 2025/CS 301 - Systems Lab/Posts/Discussions/Reading Thread.md";
    let post_snap_rel = ".locker/snapshots/posts/301/601.html";
    vault
        .write_bytes(
            post_snap_rel,
            b"<p>Share helpful references in replies below.</p>",
        )
        .unwrap();
    storage
        .upsert_post(&PostRecord {
            id: 601,
            course_id,
            post_type: PostType::Discussion,
            title: "Reading Thread".to_string(),
            author_name: Some("Prof. Hopper".to_string()),
            posted_at: Some("2025-10-01T12:00:00Z".to_string()),
            html_url: Some(
                "https://canvas.school.edu/courses/301/discussion_topics/601".to_string(),
            ),
            body_markdown: Some("Share helpful references in replies below.".to_string()),
            local_md_path: Some(post_md_rel.to_string()),
            snapshot_path: Some(post_snap_rel.to_string()),
            reply_count: 1,
        })
        .unwrap();
    storage
        .upsert_post_reply(&PostReplyRecord {
            id: 6001,
            post_id: 601,
            parent_reply_id: None,
            author_name: Some("Ada Lovelace".to_string()),
            created_at: Some("2025-10-02T09:00:00Z".to_string()),
            message_md: format!(
                "Check out [Attention Paper]({ext_base}/papers/attention.pdf) for context!"
            ),
        })
        .unwrap();

    // Mark Stages 1..=7 as already checkpointed so resume starts at Stage 8 and hydrates from storage!
    for stage in [
        SyncStage::Syllabus,
        SyncStage::Modules,
        SyncStage::Pages,
        SyncStage::Files,
        SyncStage::Assignments,
        SyncStage::Posts,
        SyncStage::Quizzes,
    ] {
        storage
            .record_stage_checkpoint(course_id, stage, "2025-10-02T10:00:00Z")
            .unwrap();
    }

    let orchestrator = SyncOrchestrator::new(
        cred,
        storage.clone(),
        vault.clone(),
        indexer,
        events,
        test_harvester_config(),
    );
    orchestrator.start(vec![course_id], None).await.unwrap();
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);

    // Verify resumed post reply external PDF link was hydrated & harvested in Stage 10!
    let resources = storage.list_course_linked_resources(course_id).unwrap();
    assert!(
        resources.iter().any(|r| {
            r.original_url.ends_with("/papers/attention.pdf")
                && r.status == LinkedResourceStatus::Downloaded
        }),
        "post reply link must be hydrated and harvested on resume, got: {resources:?}"
    );

    // Verify Stage 11 preserved submission grade & score when rewriting Assignment.md!
    let rewritten_md = String::from_utf8(vault.read_bytes(assign_md_rel).unwrap()).unwrap();
    assert!(
        rewritten_md.contains("A+") && rewritten_md.contains("97.5"),
        "Stage 11 must preserve grade/score in Assignment.md after resume, got:\n{rewritten_md}"
    );
}
