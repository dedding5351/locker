//! Gemini Notebook Smart Bundler, Local Pack Exporter, Google Desktop OAuth 2.0 client,
//! and background `NotebookExportManager` interface.
//!
//! Coordinates the bundling pipeline (`inventory`, `converters`, `pdf_merge`, `planner`,
//! `bundler`, `local_export`) with Google OAuth / API delivery (`oauth`, `client`, `events`,
//! `manager`) through the object-safe `NotebookBundlerBackend` trait.

pub mod bundler;
pub mod client;
pub mod converters;
pub mod events;
pub mod inventory;
pub mod local_export;
pub mod manager;
pub mod oauth;
pub mod pdf_merge;
pub mod planner;

pub use bundler::SmartNotebookBundler;
pub use events::{
    NoopNotebookEventSink, NotebookEventSink, RecordedNotebookEvent, RecordingNotebookEventSink,
    TauriNotebookEventSink,
};
pub use manager::NotebookExportManager;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::auth::CredentialStore;
use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    GeminiPlanTier, NotebookAppendPlan, NotebookAppendStartRequest, NotebookContentRecipe,
    NotebookExportPlan, NotebookExportPlanRequest, NotebookExportStartRequest,
    NotebookOverflowStrategy, NotebookPlanWarning, NotebookScopeKind, NotebookScopeSelection,
    PlannedSourceKind, SkippedCourseItem,
};

/// Canonical JSON payload stored in `gemini_notebooks.scope_json` so incremental Append
/// and UI labels reconstruct the exact original scope, 5-bucket recipe, and overflow choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredNotebookRecipe {
    pub scope: NotebookScopeSelection,
    pub recipe: NotebookContentRecipe,
    #[serde(default)]
    pub overflow_strategy: NotebookOverflowStrategy,
}

/// Identifies one underlying Locker entity (file, page, syllabus, assignment, post, submission,
/// or external file) packed into a `PreparedSourcePayload` for SHA-256 delta tracking in
/// `gemini_notebook_items`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedSourceConstituent {
    /// Item kind matching `gemini_notebook_items.item_kind` (e.g. `"file"`, `"page"`, `"post"`).
    pub item_kind: String,
    /// Stringified Locker DB ID (e.g. `"5001"`, `"101:week-1"`, `"ext-file-1"`).
    pub item_id: String,
    /// Deterministic SHA-256 hex digest of the item's bytes or normalized text.
    pub content_hash: String,
    /// Grouping key used by incremental Append (e.g. `"standalone"`, `"module:10"`, `"qa_digest"`).
    pub bundle_group_key: Option<String>,
}

/// Concrete payload representation of a single planned source ready for either
/// `notebook.googleapis.com/v1` upload or Local Notebook Pack export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreparedSourceContent {
    /// Inline UTF-8 Markdown or text content (uploaded via `create_source_text` when within
    /// the 1,000,000-byte inline API limit, or `upload_source_binary` otherwise).
    InlineText { content: String },
    /// Public YouTube or web URL uploaded via `create_source_web`.
    WebUrl { url: String },
    /// Concrete file on disk (either an existing vault file or a staged merged PDF).
    BinaryFile {
        path: PathBuf,
        /// True when `path` is a temporary staged artifact (e.g. a `lopdf`-merged PDF).
        is_temp_artifact: bool,
    },
}

/// A single materialized source ready for delivery via Direct API or Local Notebook Pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSourcePayload {
    pub plan_item_id: String,
    pub display_name: String,
    pub kind: PlannedSourceKind,
    pub mime_type: String,
    pub estimated_words: u64,
    pub estimated_bytes: u64,
    pub content: PreparedSourceContent,
    pub constituents: Vec<PreparedSourceConstituent>,
}

/// Materialized source batch corresponding to one Gemini Notebook (or one Local Notebook Pack).
#[derive(Debug, Clone)]
pub struct PreparedNotebookBatch {
    pub title: String,
    pub scope: NotebookScopeSelection,
    pub recipe: NotebookContentRecipe,
    pub plan_tier: GeminiPlanTier,
    pub overflow_strategy: NotebookOverflowStrategy,
    pub sources: Vec<PreparedSourcePayload>,
    pub skipped_items: Vec<SkippedCourseItem>,
    pub warnings: Vec<NotebookPlanWarning>,
    pub total_estimated_words: u64,
}

/// Complete materialized output of the Smart Bundler.
/// Contains 1 batch normally, or 2 batches when `NotebookOverflowStrategy::SplitTwoNotebooks`
/// splits a heavy course across two notebooks.
#[derive(Debug, Clone)]
pub struct PreparedNotebookBundle {
    pub course_id: i64,
    pub batches: Vec<PreparedNotebookBatch>,
    /// Optional staging directory holding temporary merged PDFs created during materialization.
    pub staging_dir: Option<PathBuf>,
}

impl PreparedNotebookBundle {
    /// Best-effort cleanup of any temporary staging directory once upload/export completes.
    pub fn cleanup_staging(&self) {
        if let Some(ref dir) = self.staging_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Result returned after atomically writing a flat Local Notebook Pack to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPackWriteResult {
    pub notebook_record_id: String,
    pub output_dir: PathBuf,
    pub files_written: usize,
    pub total_estimated_words: u64,
    pub warnings: Vec<NotebookPlanWarning>,
}

/// Object-safe seam between the Smart Bundler engine and `NotebookExportManager`.
///
/// Decouples bundle planning/materialization from OAuth transport and background export
/// orchestration so both layers can be unit-tested independently.
pub trait NotebookBundlerBackend: Send + Sync {
    /// Computes a deterministic preview plan without writing files or calling remote APIs.
    fn plan_export(&self, request: &NotebookExportPlanRequest) -> LockerResult<NotebookExportPlan>;

    /// Materializes a full export request into 1 (or 2 for Split) `PreparedNotebookBatch` payloads.
    fn materialize_export(
        &self,
        request: &NotebookExportStartRequest,
    ) -> LockerResult<PreparedNotebookBundle>;

    /// Computes the incremental delta against previously exported `gemini_notebook_items`,
    /// optionally expanding the notebook's scope and/or 5-bucket content recipe.
    fn plan_append(
        &self,
        notebook_record_id: &str,
        scope_override: Option<&NotebookScopeSelection>,
        recipe_override: Option<&NotebookContentRecipe>,
    ) -> LockerResult<NotebookAppendPlan>;

    /// Materializes only newly added (and optionally user-selected modified) sources for append.
    fn materialize_append(
        &self,
        request: &NotebookAppendStartRequest,
    ) -> LockerResult<PreparedNotebookBatch>;

    /// Atomically writes a flat Local Notebook Pack (`<= cap` files + `README-UPLOAD.txt`)
    /// and persists tracking rows in SQLite.
    fn write_local_pack(
        &self,
        course_id: i64,
        batch: &PreparedNotebookBatch,
        target_dir: Option<&Path>,
        existing_notebook_record_id: Option<&str>,
    ) -> LockerResult<LocalPackWriteResult>;

    /// Computes live `(pending_new_count, pending_modified_count)` for a linked course notebook.
    fn compute_pending_delta(&self, notebook_record_id: &str) -> LockerResult<(usize, usize)>;
}

/// Placeholder bundler backend used in unit tests when no concrete Smart Bundler is attached.
#[derive(Debug, Default, Clone, Copy)]
pub struct StubNotebookBundler;

impl NotebookBundlerBackend for StubNotebookBundler {
    fn plan_export(
        &self,
        _request: &NotebookExportPlanRequest,
    ) -> LockerResult<NotebookExportPlan> {
        Err(LockerError::internal(
            "Smart bundler backend is not wired yet",
        ))
    }

    fn materialize_export(
        &self,
        _request: &NotebookExportStartRequest,
    ) -> LockerResult<PreparedNotebookBundle> {
        Err(LockerError::internal(
            "Smart bundler backend is not wired yet",
        ))
    }

    fn plan_append(
        &self,
        _notebook_record_id: &str,
        _scope_override: Option<&NotebookScopeSelection>,
        _recipe_override: Option<&NotebookContentRecipe>,
    ) -> LockerResult<NotebookAppendPlan> {
        Err(LockerError::internal(
            "Smart bundler backend is not wired yet",
        ))
    }

    fn materialize_append(
        &self,
        _request: &NotebookAppendStartRequest,
    ) -> LockerResult<PreparedNotebookBatch> {
        Err(LockerError::internal(
            "Smart bundler backend is not wired yet",
        ))
    }

    fn write_local_pack(
        &self,
        _course_id: i64,
        _batch: &PreparedNotebookBatch,
        _target_dir: Option<&Path>,
        _existing_notebook_record_id: Option<&str>,
    ) -> LockerResult<LocalPackWriteResult> {
        Err(LockerError::internal(
            "Smart bundler backend is not wired yet",
        ))
    }

    fn compute_pending_delta(&self, _notebook_record_id: &str) -> LockerResult<(usize, usize)> {
        Ok((0, 0))
    }
}

/// Builds the canonical Gemini Notebook web URL from a remote notebook UUID.
pub fn gemini_notebook_web_url(remote_notebook_id: &str) -> String {
    let clean = remote_notebook_id
        .trim()
        .trim_start_matches("notebooks/")
        .trim_matches('/');
    format!("https://notebook.google.com/notebook/{clean}")
}

/// Formats a concise human-readable scope tag for `CourseNotebookSummary.scope_label`.
pub fn format_scope_label(
    scope: &NotebookScopeSelection,
    module_count_hint: Option<usize>,
) -> String {
    match scope.kind {
        NotebookScopeKind::FullCourse => "Full course".to_string(),
        NotebookScopeKind::Modules => {
            let count = module_count_hint
                .or_else(|| scope.module_ids.as_ref().map(Vec::len))
                .unwrap_or(0);
            if count == 1 {
                "1 module".to_string()
            } else if count > 1 {
                format!("{count} modules")
            } else {
                "By module".to_string()
            }
        }
        NotebookScopeKind::Custom => "Custom".to_string(),
    }
}

/// Builds a production `NotebookExportManager` wired to the pure-Rust `SmartNotebookBundler`
/// for the active Locker `Database`, `vault_root`, encrypted `CredentialStore`, and event sink.
pub fn build_notebook_export_manager(
    db: Database,
    vault_root: impl Into<PathBuf>,
    credential_store: Arc<dyn CredentialStore>,
    events: Arc<dyn NotebookEventSink>,
) -> LockerResult<NotebookExportManager> {
    let bundler: Arc<dyn NotebookBundlerBackend> =
        Arc::new(SmartNotebookBundler::new(db.clone(), vault_root));
    NotebookExportManager::new(db, credential_store, bundler, events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        BucketInventoryCounts, CourseNotebookStatus, CourseNotebookSummary, FailedNotebookSource,
        GeminiAccountInfo, GeminiAuthStatus, ModifiedExportedItem, NotebookBucket,
        NotebookClassQaMode, NotebookDeliveryMode, NotebookExportFinishedEvent,
        NotebookExportRunSnapshot, NotebookExportRunStatus, NotebookPlanWarningCode,
        PlannedSourceItem, SkippedCourseItemReason, SplitNotebookPreview,
        EVENT_NOTEBOOK_EXPORT_FINISHED, EVENT_NOTEBOOK_EXPORT_PROGRESS,
    };

    #[test]
    fn gemini_notebook_dtos_serialize_with_exact_camel_case_contract() {
        assert_eq!(EVENT_NOTEBOOK_EXPORT_PROGRESS, "notebook_export:progress");
        assert_eq!(EVENT_NOTEBOOK_EXPORT_FINISHED, "notebook_export:finished");
        assert_eq!(
            gemini_notebook_web_url("notebooks/abc-123"),
            "https://notebook.google.com/notebook/abc-123"
        );

        let auth = GeminiAuthStatus {
            connected: true,
            account: Some(GeminiAccountInfo {
                id: "acct-1".into(),
                email: "student@gmail.com".into(),
                display_name: Some("Demo Student".into()),
                avatar_url: None,
                session_expired: false,
                last_verified_at: Some("2026-12-01T00:00:00Z".into()),
            }),
            plan_tier: GeminiPlanTier::Pro,
            source_cap: GeminiPlanTier::Pro.source_cap(),
            oauth_configured: true,
            using_custom_oauth_client: false,
            custom_client_id_preview: None,
            custom_quota_project_id: None,
        };
        let auth_json = serde_json::to_value(&auth).unwrap();
        assert_eq!(auth_json["planTier"], "pro");
        assert_eq!(auth_json["sourceCap"], 300);
        assert_eq!(auth_json["oauthConfigured"], true);
        assert_eq!(auth_json["usingCustomOAuthClient"], false);
        assert_eq!(auth_json["account"]["displayName"], "Demo Student");
        assert_eq!(auth_json["account"]["sessionExpired"], false);

        let split = SplitNotebookPreview {
            part1_title: "CS 101 · Part 1".into(),
            part1_module_range: "Modules 1-4".into(),
            part1_source_count: 34,
            part2_title: "CS 101 · Part 2".into(),
            part2_module_range: "Modules 5-8".into(),
            part2_source_count: 34,
        };
        let split_json = serde_json::to_value(&split).unwrap();
        assert_eq!(split_json["part1Title"], "CS 101 · Part 1");
        assert_eq!(split_json["part1ModuleRange"], "Modules 1-4");
        assert_eq!(split_json["part1SourceCount"], 34);
        assert_eq!(split_json["part2Title"], "CS 101 · Part 2");
        assert_eq!(split_json["part2ModuleRange"], "Modules 5-8");
        assert_eq!(split_json["part2SourceCount"], 34);

        let plan = NotebookExportPlan {
            course_id: 101,
            suggested_title: "CS 101 · Intro to Systems".into(),
            plan_tier: GeminiPlanTier::Free,
            source_cap: 50,
            escalation_tier: 2,
            overflow_choice_required: true,
            active_overflow_strategy: NotebookOverflowStrategy::MergePdfsByModule,
            raw_standalone_count: 68,
            planned_source_count: 18,
            total_estimated_words: 48_000,
            total_estimated_bytes: 12_500_000,
            estimated_upload_seconds: 56,
            bucket_counts: BucketInventoryCounts {
                course_materials_files: 68,
                course_materials_pages: 12,
                assignments_count: 6,
                class_qa_high_signal_count: 8,
                class_qa_total_count: 20,
                my_work_count: 4,
                code_files_count: 10,
            },
            sources: vec![PlannedSourceItem {
                id: "src-1".into(),
                display_name: "Module 01 - Merged Slides.pdf".into(),
                kind: PlannedSourceKind::MergedPdf,
                mime_type: "application/pdf".into(),
                estimated_words: 6_200,
                estimated_bytes: 2_100_000,
                constituent_item_keys: vec!["file:5001".into(), "file:5002".into()],
                constituent_count: 2,
                module_name: Some("Module 01".into()),
                bucket: NotebookBucket::CourseMaterials,
                excludable: true,
                warnings: vec![],
            }],
            skipped_items: vec![SkippedCourseItem {
                item_key: "file:9001".into(),
                title: "starter.zip".into(),
                reason: SkippedCourseItemReason::ArchiveZip,
                message: "Archive files are skipped".into(),
            }],
            warnings: vec![NotebookPlanWarning {
                code: NotebookPlanWarningCode::OverflowEscalationNeeded,
                message: "Exceeds 50-source cap".into(),
                item_keys: vec![],
            }],
            split_preview: Some(split),
        };
        let plan_json = serde_json::to_value(&plan).unwrap();
        assert_eq!(plan_json["courseId"], 101);
        assert_eq!(plan_json["escalationTier"], 2);
        assert_eq!(plan_json["overflowChoiceRequired"], true);
        assert_eq!(plan_json["activeOverflowStrategy"], "merge_pdfs_by_module");
        assert_eq!(plan_json["sources"][0]["kind"], "merged_pdf");
        assert_eq!(plan_json["sources"][0]["bucket"], "course_materials");
        assert_eq!(plan_json["skippedItems"][0]["reason"], "archive_zip");
        assert_eq!(
            plan_json["warnings"][0]["code"],
            "overflow_escalation_needed"
        );

        let summary = CourseNotebookSummary {
            id: "nb-1".into(),
            course_id: 101,
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            title: "CS 101 · Intro to Systems".into(),
            web_url: Some("https://notebook.google.com/notebook/abc".into()),
            local_pack_path: None,
            scope_kind: NotebookScopeKind::FullCourse,
            scope_label: "Full course".into(),
            plan_tier: GeminiPlanTier::Free,
            source_count: 18,
            source_cap: 50,
            total_word_estimate: 48_000,
            status: CourseNotebookStatus::Synced,
            last_exported_at: Some("2026-12-01T00:00:00Z".into()),
            created_at: "2026-12-01T00:00:00Z".into(),
            pending_new_count: 2,
            pending_modified_count: 1,
        };
        let summary_json = serde_json::to_value(&summary).unwrap();
        assert_eq!(summary_json["deliveryMode"], "gemini_api");
        assert_eq!(summary_json["scopeKind"], "full_course");
        assert_eq!(summary_json["pendingNewCount"], 2);
        assert_eq!(summary_json["pendingModifiedCount"], 1);

        let snap = NotebookExportRunSnapshot {
            run_id: Some("run-1".into()),
            course_id: Some(101),
            delivery_mode: Some(NotebookDeliveryMode::GeminiApi),
            notebook_title: Some("CS 101".into()),
            status: NotebookExportRunStatus::RateLimited,
            sources_done: 5,
            sources_total: 12,
            active_source_label: Some("Lecture 06.pdf".into()),
            retry_wait_seconds: Some(15),
            web_urls: vec![],
            local_pack_paths: vec![],
            failed_sources: vec![FailedNotebookSource {
                display_name: "corrupt.pdf".into(),
                reason: "encrypted".into(),
            }],
            error_code: Some("RATE_LIMITED".into()),
            error_message: None,
            started_at: Some("2026-12-01T00:00:00Z".into()),
            finished_at: None,
        };
        let snap_json = serde_json::to_value(&snap).unwrap();
        assert_eq!(snap_json["status"], "rate_limited");
        assert_eq!(snap_json["retryWaitSeconds"], 15);
        assert_eq!(snap_json["failedSources"][0]["displayName"], "corrupt.pdf");

        let finished = NotebookExportFinishedEvent {
            run_id: "run-1".into(),
            course_id: 101,
            delivery_mode: NotebookDeliveryMode::LocalPack,
            status: NotebookExportRunStatus::Completed,
            notebook_record_ids: vec!["nb-1".into()],
            web_urls: vec![],
            local_pack_paths: vec!["/tmp/pack".into()],
            sources_uploaded: 12,
            sources_failed: 0,
            failed_sources: vec![],
            error_code: None,
            error_message: None,
        };
        let fin_json = serde_json::to_value(&finished).unwrap();
        assert_eq!(fin_json["deliveryMode"], "local_pack");
        assert_eq!(fin_json["notebookRecordIds"][0], "nb-1");

        let recipe = StoredNotebookRecipe {
            scope: NotebookScopeSelection {
                kind: NotebookScopeKind::Modules,
                module_ids: Some(vec![10, 11]),
                included_item_keys: None,
                excluded_item_keys: Some(vec!["file:999".into()]),
            },
            recipe: NotebookContentRecipe {
                include_course_materials: true,
                include_assignments: true,
                class_qa_mode: NotebookClassQaMode::HighSignal,
                include_my_work: false,
                include_code: true,
            },
            overflow_strategy: NotebookOverflowStrategy::SplitTwoNotebooks,
        };
        let recipe_str = serde_json::to_string(&recipe).unwrap();
        let recipe_rt: StoredNotebookRecipe = serde_json::from_str(&recipe_str).unwrap();
        assert_eq!(recipe_rt, recipe);
        assert_eq!(format_scope_label(&recipe.scope, None), "2 modules");

        let modified = ModifiedExportedItem {
            item_key: "syllabus:101".into(),
            title: "Course Syllabus".into(),
            previous_exported_filename: "Course Overview & Syllabus.md".into(),
            suggested_append_name: "Course Overview & Syllabus (Updated Dec 1).md".into(),
        };
        let mod_json = serde_json::to_value(&modified).unwrap();
        assert_eq!(mod_json["itemKey"], "syllabus:101");
        assert_eq!(
            mod_json["suggestedAppendName"],
            "Course Overview & Syllabus (Updated Dec 1).md"
        );

        let rename_res = crate::models::NotebookRenameResult {
            notebook: summary,
            remote_updated: true,
        };
        let rename_json = serde_json::to_value(&rename_res).unwrap();
        assert_eq!(rename_json["remoteUpdated"], true);
        assert_eq!(
            rename_json["notebook"]["title"],
            "CS 101 · Intro to Systems"
        );

        let append_plan = NotebookAppendPlan {
            notebook_record_id: "nb-1".into(),
            notebook_title: "CS 101 · Intro to Systems".into(),
            current_source_count: 5,
            source_cap: 50,
            current_scope: recipe.scope.clone(),
            current_recipe: recipe.recipe.clone(),
            effective_scope: NotebookScopeSelection {
                kind: NotebookScopeKind::Modules,
                module_ids: Some(vec![10, 11, 12]),
                included_item_keys: None,
                excluded_item_keys: None,
            },
            effective_recipe: recipe.recipe.clone(),
            exported_item_keys: vec!["file:5001".into()],
            scope_changed: true,
            new_sources: vec![],
            modified_items: vec![modified],
            would_exceed_cap: false,
            warnings: vec![],
        };
        let append_json = serde_json::to_value(&append_plan).unwrap();
        assert_eq!(append_json["scopeChanged"], true);
        assert_eq!(append_json["exportedItemKeys"][0], "file:5001");
        assert_eq!(append_json["currentScope"]["kind"], "modules");
        assert_eq!(append_json["effectiveScope"]["moduleIds"][2], 12);
    }
}
