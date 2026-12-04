use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures::stream::{self, StreamExt};
use regex::Regex;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::canvas::client::{is_http_not_found, ConditionalResponse};
use crate::db::deterministic_course_tool_id;
use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::{
    compute_resource_id, extract_domain, normalize_url, HarvesterConfig,
    DEFAULT_COURSE_SITE_MAX_LINKS,
};
use crate::harvester::html_parser::{
    compute_relative_path, extract_html_references, extract_same_prefix_document_links,
    render_canvas_html_snapshot, render_canvas_markdown, LinkRewriteMap, RewrittenExternalTarget,
    RewrittenTarget,
};
use crate::harvester::{DeepLinkHarvester, HarvestOutcome, HarvestRequest};
use crate::models::{
    CourseSyncStatus, ExternalPlatformKind, LinkedResourceStatus, LinkedResourceTier, PostType,
    RubricCriterion, SearchEntityKind, SyncCourseUpdatedEvent, SyncOptions, SyncStage,
    SyncWarningEvent, VaultSettings,
};
use crate::sync::events::SyncEventSink;
use crate::sync::ports::{
    AssignmentRecord, BinaryIndexRequest, CanvasAssignmentData, CanvasCourseData,
    CanvasDiscussionAttachmentData, CanvasExternalToolData, CanvasFileData, CanvasPostData,
    CanvasQuizData, CanvasQuizSubmissionData, CanvasQuizSubmissionQuestionData,
    CanvasSubmissionData, CanvasSyncSource, ContentReferenceRecord, CourseExternalToolRecord,
    CourseSyncRecord, FileRecord, LinkedResourceRecord, ModuleItemRecord, ModuleRecord, PageRecord,
    PostRecord, PostReplyRecord, SearchIndexDocument, SearchIndexer, SubmissionAttachmentRecord,
    SubmissionCommentAttachmentRecord, SubmissionCommentRecord, SubmissionRecord, SyncCourseTarget,
    SyncStorage, VaultItemKind, VaultPathContext, VaultSink,
};

/// Bounded concurrent stream limit for Canvas binary file downloads (Stage 9).
pub const BINARY_DOWNLOAD_CONCURRENCY: usize = 4;

/// Bounded concurrent stream limit for external deep-link harvesting (Stage 10).
pub const HARVESTER_CONCURRENCY: usize = 4;

/// Returns true when Canvas indicates a course tab, feature, or individual item is
/// restricted (`403 Forbidden` / per-resource `401`) or disabled/missing (`404 Not Found`).
/// For example, Canvas returns HTTP 404 on `/api/v1/courses/:id/pages` whenever a course
/// has Pages/Wiki disabled or not yet initialized.
fn is_canvas_unavailable(err: &LockerError) -> bool {
    matches!(err, LockerError::CanvasForbidden { .. }) || is_http_not_found(err)
}

/// Cooperative pause and cancellation handle passed into per-course sync execution.
#[derive(Clone)]
pub struct SyncControl {
    pub cancel_token: CancellationToken,
    pub pause_rx: watch::Receiver<bool>,
}

impl SyncControl {
    /// Suspends while paused and returns `Err(LockerError::Cancelled)` if cancelled.
    pub async fn check_pause_and_cancel(&mut self) -> LockerResult<()> {
        if self.cancel_token.is_cancelled() {
            return Err(LockerError::cancelled("Sync cancelled by user"));
        }

        while *self.pause_rx.borrow() {
            tokio::select! {
                _ = self.cancel_token.cancelled() => {
                    return Err(LockerError::cancelled("Sync cancelled by user"));
                }
                changed = self.pause_rx.changed() => {
                    if changed.is_err() {
                        return Err(LockerError::cancelled("Sync pause channel closed"));
                    }
                }
            }
        }

        if self.cancel_token.is_cancelled() {
            return Err(LockerError::cancelled("Sync cancelled by user"));
        }
        Ok(())
    }
}

/// Callback interface used by `CourseSyncEngine` to keep `SyncOrchestrator`'s live snapshot
/// and event stream synchronized across stages and counters.
pub trait CourseProgressCallback: Send + Sync {
    fn on_stage_progress(
        &self,
        course_id: i64,
        course_name: &str,
        stage: SyncStage,
        message: String,
        item_progress: Option<f32>,
    );
    fn on_file_downloaded(&self, course_id: i64);
    fn on_article_archived(&self, course_id: i64);
    fn on_bookmark_saved(&self, course_id: i64);
    fn on_warning(&self, course_id: i64, stage: SyncStage, message: String);
    fn on_course_status(
        &self,
        course_id: i64,
        status: CourseSyncStatus,
        last_synced_at: Option<String>,
    );
}

/// Outcome returned when a single course completes all 11 stages.
#[derive(Debug, Clone)]
pub struct CourseSyncOutcome {
    pub course_id: i64,
    pub status: CourseSyncStatus,
    pub warnings_count: u64,
    pub files_downloaded: u64,
    pub articles_archived: u64,
    pub bookmarks_saved: u64,
    pub items_changed: u64,
    pub not_modified_stages: u64,
}

#[derive(Debug, Clone)]
enum CollectedDocKind {
    Syllabus,
    Page {
        slug: String,
        canvas_page_id: Option<i64>,
        title: String,
        html_url: Option<String>,
        updated_at: Option<String>,
        is_front_page: bool,
        html_mirror_path: Option<String>,
    },
    Assignment {
        assignment_id: i64,
        name: String,
        html_url: Option<String>,
        due_at: Option<String>,
        points_possible: Option<f64>,
        submission_types: Vec<String>,
        rubric_json: Option<String>,
        updated_at: Option<String>,
        external_tool_url: Option<String>,
        external_platform: Option<String>,
        is_quiz_lti: bool,
        quiz_id: Option<i64>,
        assignment_group_name: Option<String>,
    },
    Post {
        post_id: i64,
        post_type: PostType,
        title: String,
        author_name: Option<String>,
        posted_at: Option<String>,
        html_url: Option<String>,
    },
    Quiz {
        quiz_id: i64,
        title: String,
        html_url: Option<String>,
        qa_md: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct CollectedHtmlDoc {
    source_kind: String,
    source_id: String,
    raw_html: String,
    /// Additional HTML/text fragments (e.g. post replies, submission comments/bodies) scanned in
    /// Stages 8 & 10 for embedded files and external links without altering the document's own body
    /// during Stage 11 link rewriting.
    extra_link_sources: Vec<String>,
    local_md_path: Option<String>,
    snapshot_path: Option<String>,
    module_label: Option<String>,
    doc_kind: CollectedDocKind,
}

#[derive(Debug, Clone)]
struct ModuleExternalUrlEntry {
    item_id: i64,
    item_type: String,
    external_url: String,
    html_url: Option<String>,
    sessionless_launch_url: Option<String>,
    title: String,
    module_label: Option<String>,
}

#[derive(Debug, Clone)]
struct ExternalUrlCandidate {
    /// Custom resource ID override when disambiguating ExternalTool module items sharing a generic URL.
    resource_id_override: Option<String>,
    /// Stored original_url override (e.g. `#module_item=<id>` fragment for colliding HBSP LTI items).
    stored_original_url_override: Option<String>,
    /// Launch URL fallback (e.g. `module_item.html_url` / `sessionless_launch_url`) for ExternalTool items.
    launch_url_fallback: Option<String>,
    is_external_tool: bool,
    original_url: String,
    normalized_url: String,
    anchor_text: Option<String>,
    module_label: Option<String>,
    references: Vec<(String, String, Option<String>)>, // (source_kind, source_id, link_label)
    module_item_ids: Vec<i64>,
}

/// Executes the 11-stage resumable, checkpointed per-course Canvas sync pipeline
/// (syllabus, modules, pages, files, assignments, posts, quizzes, embedded files, downloads,
/// FTS5 indexing, and external reconciliation).
pub struct CourseSyncEngine {
    storage: Arc<dyn SyncStorage>,
    vault: Arc<dyn VaultSink>,
    indexer: Arc<dyn SearchIndexer>,
    events: Arc<dyn SyncEventSink>,
    harvester_base_config: HarvesterConfig,
}

impl CourseSyncEngine {
    pub fn new(
        storage: Arc<dyn SyncStorage>,
        vault: Arc<dyn VaultSink>,
        indexer: Arc<dyn SearchIndexer>,
        events: Arc<dyn SyncEventSink>,
        harvester_base_config: HarvesterConfig,
    ) -> Self {
        Self {
            storage,
            vault,
            indexer,
            events,
            harvester_base_config,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn sync_course(
        &self,
        run_id: &str,
        course_id: i64,
        source: &Arc<dyn CanvasSyncSource>,
        options: &SyncOptions,
        control: &mut SyncControl,
        progress: &dyn CourseProgressCallback,
    ) -> LockerResult<CourseSyncOutcome> {
        self.sync_course_target(
            run_id,
            SyncCourseTarget {
                account_id: None,
                local_course_id: course_id,
                canvas_course_id: course_id,
            },
            source,
            options,
            control,
            progress,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn sync_course_target(
        &self,
        run_id: &str,
        target: SyncCourseTarget,
        source: &Arc<dyn CanvasSyncSource>,
        options: &SyncOptions,
        control: &mut SyncControl,
        progress: &dyn CourseProgressCallback,
    ) -> LockerResult<CourseSyncOutcome> {
        control.check_pause_and_cancel().await?;

        let course_id = target.local_course_id;
        let canvas_course_id = target.canvas_course_id;
        let mut account_id = target.account_id;

        let settings = self.storage.get_vault_settings()?;
        let force_full = options.force_full_resync.unwrap_or(false);
        let save_html_on_disk = options
            .save_html_on_disk
            .unwrap_or(settings.save_html_on_disk);
        let harvester_cfg = self.effective_harvester_config(&settings, options);
        let harvester = DeepLinkHarvester::new(harvester_cfg.clone())?;

        let existing_course = self.storage.get_course_record(course_id)?;
        let previously_synced = existing_course
            .as_ref()
            .is_some_and(|c| c.sync_status == CourseSyncStatus::Synced);
        let can_use_conditional = !force_full && previously_synced;

        if force_full {
            self.storage.clear_course_checkpoints(course_id)?;
            self.storage.clear_course_endpoint_cache(course_id)?;
            self.storage.reset_course_binary_index_flags(course_id)?;
        }

        let completed_stages: Vec<SyncStage> = self.storage.get_completed_stages(course_id)?;

        self.storage
            .update_course_sync_status(course_id, CourseSyncStatus::Syncing, None)?;
        progress.on_course_status(course_id, CourseSyncStatus::Syncing, None);
        self.events.emit_course_updated(SyncCourseUpdatedEvent {
            course_id,
            account_id: account_id.clone(),
            sync_status: CourseSyncStatus::Syncing,
            last_synced_at: None,
        });

        let mut warnings_count: u64 = 0;
        let mut hard_item_failures: u64 = 0;
        let mut files_downloaded: u64 = 0;
        let mut articles_archived: u64 = 0;
        let mut bookmarks_saved: u64 = 0;
        let mut items_changed: u64 = 0;
        let mut not_modified_stages: u64 = 0;
        let mut submissions_changed = false;

        let mut collected_docs: Vec<CollectedHtmlDoc> = Vec::new();
        let mut module_page_slugs: Vec<String> = Vec::new();
        let mut module_file_ids: Vec<(i64, i64)> = Vec::new(); // (canvas_file_id, local_file_id)
        let mut page_module_labels: HashMap<String, String> = HashMap::new();
        let mut file_module_labels: HashMap<i64, String> = HashMap::new();
        let mut assignment_module_labels: HashMap<i64, String> = HashMap::new();
        let mut module_external_urls: Vec<ModuleExternalUrlEntry> = Vec::new();
        let mut submission_link_sources: Vec<(i64, Vec<String>, Vec<String>)> = Vec::new(); // (local_assignment_id, html_bodies, direct_urls_or_texts)
        let mut annotatable_file_refs: Vec<(i64, i64, Option<String>)> = Vec::new(); // (local_assignment_id, canvas_file_id, module_label)

        // --------------------------------------------------------------------
        // Stage 1: Syllabus
        // --------------------------------------------------------------------
        let course_record = if !completed_stages.contains(&SyncStage::Syllabus) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &format!("Course {canvas_course_id}"),
                SyncStage::Syllabus,
                "Fetching course details and syllabus…".to_string(),
                None,
            );

            let detail = source.fetch_course_detail(canvas_course_id).await?;
            let mut record =
                course_record_from_canvas(&detail, course_id, CourseSyncStatus::Syncing);
            if let Some(ref aid) = account_id {
                record.institution_id = aid.clone();
            } else {
                account_id = Some(record.institution_id.clone());
            }
            self.storage
                .upsert_course_with_canvas_id(&record, canvas_course_id)?;

            let ctx = base_vault_ctx(&record, None);
            let syllabus_unchanged = can_use_conditional
                && existing_course.as_ref().is_some_and(|prev| {
                    prev.syllabus_html.as_deref() == detail.syllabus_body.as_deref()
                        && (detail
                            .syllabus_body
                            .as_deref()
                            .map(|h| h.trim().is_empty())
                            .unwrap_or(true)
                            || prev
                                .syllabus_md_path
                                .as_deref()
                                .is_some_and(|p| self.vault.file_exists(p)))
                });
            let mut syllabus_md_path = existing_course
                .as_ref()
                .and_then(|prev| prev.syllabus_md_path.clone());
            if !syllabus_unchanged {
                syllabus_md_path = None;
                if let Some(ref html) = detail.syllabus_body {
                    if !html.trim().is_empty() {
                        let md_rel = self.vault.resolve_path(&ctx, VaultItemKind::Syllabus);
                        let snap_rel = self
                            .vault
                            .resolve_path(&ctx, VaultItemKind::SyllabusSnapshot { course_id });
                        let body_md = render_canvas_markdown(
                            html,
                            &md_rel,
                            Some(source.institution_base_url()),
                            &LinkRewriteMap::default(),
                        );
                        let md_full = build_frontmatter_markdown(
                            "syllabus",
                            &canvas_course_id.to_string(),
                            &record,
                            None,
                            &format!("# {} — Syllabus\n\n{}", record.name, body_md),
                        );
                        self.vault.write_bytes(&md_rel, md_full.as_bytes())?;
                        self.vault.write_bytes(&snap_rel, html.as_bytes())?;
                        self.storage.update_course_syllabus(
                            course_id,
                            Some(html),
                            Some(&md_rel),
                        )?;
                        syllabus_md_path = Some(md_rel.clone());
                        items_changed += 1;

                        collected_docs.push(CollectedHtmlDoc {
                            source_kind: "syllabus".to_string(),
                            source_id: course_id.to_string(),
                            raw_html: html.clone(),
                            extra_link_sources: Vec::new(),
                            local_md_path: Some(md_rel),
                            snapshot_path: Some(snap_rel),
                            module_label: None,
                            doc_kind: CollectedDocKind::Syllabus,
                        });
                    }
                }
            }

            // Discover course-level external tools from Canvas `/visible_course_nav_tools` and `/tabs`.
            // Strictly read-only and tolerant of 401/403/404 when a school restricts nav endpoints.
            self.discover_course_nav_external_tools(course_id, canvas_course_id, source, control)
                .await?;

            // Immediately auto-match unmatched external course links in SQLite (DB-only Step A;
            // full Step B assignment matching + single-pass file relocation runs once at Stage 11
            // after Canvas assignments exist, preventing double-moves).
            if let Err(err) = self.storage.reconcile_course_links_only(course_id) {
                tracing::warn!(
                    course_id,
                    error = %err,
                    "Early Stage 1 external course-link matching warning (non-fatal)"
                );
            }

            let mut updated = record;
            updated.syllabus_md_path = syllabus_md_path;
            self.record_checkpoint(course_id, SyncStage::Syllabus)?;
            updated
        } else {
            match self.storage.get_course_record(course_id)? {
                Some(existing) => {
                    if account_id.is_none() {
                        account_id = Some(existing.institution_id.clone());
                    }
                    existing
                }
                None => {
                    let detail = source.fetch_course_detail(canvas_course_id).await?;
                    let mut rec =
                        course_record_from_canvas(&detail, course_id, CourseSyncStatus::Syncing);
                    if let Some(ref aid) = account_id {
                        rec.institution_id = aid.clone();
                    } else {
                        account_id = Some(rec.institution_id.clone());
                    }
                    self.storage
                        .upsert_course_with_canvas_id(&rec, canvas_course_id)?;
                    rec
                }
            }
        };

        let course_name = course_record.name.clone();
        let course_label = format!(
            "{} · {}",
            course_record.term_name, course_record.course_code
        );

        // --------------------------------------------------------------------
        // Stage 2: Modules
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Modules) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Modules,
                "Syncing course modules and sequence…".to_string(),
                None,
            );

            let cached_modules_validators = if can_use_conditional {
                self.storage.get_endpoint_cache(course_id, "modules")?
            } else {
                None
            };

            match source
                .fetch_modules_conditional(canvas_course_id, cached_modules_validators.as_ref())
                .await
            {
                Ok(ConditionalResponse::NotModified) => {
                    not_modified_stages += 1;
                    self.hydrate_module_mappings(
                        course_id,
                        &mut module_page_slugs,
                        &mut module_file_ids,
                        &mut page_module_labels,
                        &mut file_module_labels,
                        &mut assignment_module_labels,
                        &mut module_external_urls,
                    )?;
                }
                Ok(ConditionalResponse::Modified {
                    data: mut modules,
                    validators,
                }) => {
                    if !validators.is_empty() {
                        let _ =
                            self.storage
                                .upsert_endpoint_cache(course_id, "modules", &validators);
                    }
                    modules.sort_by_key(|m| m.position);
                    for (idx, module) in modules.into_iter().enumerate() {
                        control.check_pause_and_cancel().await?;
                        let local_module_id = self
                            .storage
                            .resolve_or_allocate_child_id("module", course_id, module.id)?;
                        let mod_rec = ModuleRecord {
                            id: local_module_id,
                            course_id,
                            name: module.name.clone(),
                            position: module.position,
                            published: module.published,
                        };
                        self.storage
                            .upsert_module_with_canvas_id(&mod_rec, module.id)?;

                        let label = format!("{:02} - {}", idx + 1, module.name.trim());
                        let needs_items_fetch = module
                            .items_count
                            .map(|c| c > module.items.len())
                            .unwrap_or(module.items.is_empty());

                        let items = if needs_items_fetch {
                            match source.fetch_module_items(canvas_course_id, module.id).await {
                                Ok(fetched) => fetched,
                                Err(err) if is_canvas_unavailable(&err) => {
                                    warnings_count += 1;
                                    self.emit_warning(
                                        run_id,
                                        account_id.as_deref(),
                                        course_id,
                                        SyncStage::Modules,
                                        format!(
                                            "Module `{}` items unavailable: {err}",
                                            module.name
                                        ),
                                        progress,
                                    );
                                    module.items
                                }
                                Err(e) => return Err(e),
                            }
                        } else {
                            module.items
                        };

                        for item in items {
                            let local_item_id = self.storage.resolve_or_allocate_child_id(
                                "module_item",
                                course_id,
                                item.id,
                            )?;
                            let mapped_content_id = match (item.item_type.as_str(), item.content_id)
                            {
                                ("File", Some(raw_fid)) => Some(
                                    self.storage
                                        .resolve_or_allocate_child_id("file", course_id, raw_fid)?,
                                ),
                                ("Assignment", Some(raw_aid)) => {
                                    Some(self.storage.resolve_or_allocate_child_id(
                                        "assignment",
                                        course_id,
                                        raw_aid,
                                    )?)
                                }
                                ("Discussion", Some(raw_pid)) => Some(
                                    self.storage
                                        .resolve_or_allocate_child_id("post", course_id, raw_pid)?,
                                ),
                                (_, other) => other,
                            };

                            let item_rec = ModuleItemRecord {
                                id: local_item_id,
                                module_id: local_module_id,
                                course_id,
                                title: item.title.clone(),
                                item_type: item.item_type.clone(),
                                position: item.position,
                                indent: item.indent,
                                content_id: mapped_content_id,
                                page_url: item.page_url.clone(),
                                external_url: item.external_url.clone(),
                                html_url: item.html_url.clone(),
                                sessionless_launch_url: item.sessionless_launch_url.clone(),
                                linked_resource_id: None,
                            };
                            self.storage
                                .upsert_module_item_with_canvas_id(&item_rec, item.id)?;

                            match item.item_type.as_str() {
                                "Page" => {
                                    if let Some(slug) = item.page_url {
                                        page_module_labels
                                            .entry(slug.clone())
                                            .or_insert_with(|| label.clone());
                                        module_page_slugs.push(slug);
                                    }
                                }
                                "File" => {
                                    if let (Some(raw_fid), Some(local_fid)) =
                                        (item.content_id, mapped_content_id)
                                    {
                                        file_module_labels
                                            .entry(local_fid)
                                            .or_insert_with(|| label.clone());
                                        module_file_ids.push((raw_fid, local_fid));
                                    }
                                }
                                "Assignment" => {
                                    if let Some(local_aid) = mapped_content_id {
                                        assignment_module_labels
                                            .entry(local_aid)
                                            .or_insert_with(|| label.clone());
                                    }
                                }
                                "ExternalUrl" | "ExternalTool" => {
                                    let is_ext_tool = item.item_type == "ExternalTool";
                                    let candidate_url = item
                                        .external_url
                                        .clone()
                                        .filter(|s| !s.trim().is_empty())
                                        .or_else(|| {
                                            if is_ext_tool {
                                                item.html_url
                                                    .clone()
                                                    .filter(|s| !s.trim().is_empty())
                                            } else {
                                                None
                                            }
                                        });
                                    if is_ext_tool {
                                        self.record_module_external_tool(
                                            course_id,
                                            &item.title,
                                            item.external_url
                                                .as_deref()
                                                .or(item.html_url.as_deref()),
                                            item.content_id,
                                        )?;
                                    }
                                    if let Some(ext_url) = candidate_url {
                                        module_external_urls.push(ModuleExternalUrlEntry {
                                            item_id: local_item_id,
                                            item_type: item.item_type,
                                            external_url: ext_url,
                                            html_url: item.html_url,
                                            sessionless_launch_url: item.sessionless_launch_url,
                                            title: item.title,
                                            module_label: Some(label.clone()),
                                        });
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Err(err) if is_canvas_unavailable(&err) => {
                    warnings_count += 1;
                    let msg = if is_http_not_found(&err) {
                        "Modules not enabled for this course — continuing with remaining course surfaces"
                    } else {
                        "Modules tab restricted — continuing with remaining course surfaces"
                    };
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Modules,
                        msg.to_string(),
                        progress,
                    );
                }
                Err(e) => return Err(e),
            }

            self.record_checkpoint(course_id, SyncStage::Modules)?;
        } else {
            // Hydrate module mappings from storage on resume.
            self.hydrate_module_mappings(
                course_id,
                &mut module_page_slugs,
                &mut module_file_ids,
                &mut page_module_labels,
                &mut file_module_labels,
                &mut assignment_module_labels,
                &mut module_external_urls,
            )?;
        }

        // --------------------------------------------------------------------
        // Stage 3: Pages
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Pages) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Pages,
                "Syncing Canvas pages…".to_string(),
                None,
            );

            let mut page_summaries: HashMap<String, (Option<String>, String)> = HashMap::new();
            let mut ordered_slugs: Vec<String> = Vec::new();
            let mut seen_slugs: HashSet<String> = HashSet::new();
            let mut pages_not_modified = false;

            let cached_pages_validators = if can_use_conditional {
                self.storage.get_endpoint_cache(course_id, "pages")?
            } else {
                None
            };

            match source
                .fetch_pages_list_conditional(canvas_course_id, cached_pages_validators.as_ref())
                .await
            {
                Ok(ConditionalResponse::NotModified) => {
                    not_modified_stages += 1;
                    pages_not_modified = true;
                }
                Ok(ConditionalResponse::Modified {
                    data: list,
                    validators,
                }) => {
                    if !validators.is_empty() {
                        let _ = self
                            .storage
                            .upsert_endpoint_cache(course_id, "pages", &validators);
                    }
                    for summary in list {
                        page_summaries.insert(
                            summary.slug.clone(),
                            (summary.updated_at.clone(), summary.title.clone()),
                        );
                        if seen_slugs.insert(summary.slug.clone()) {
                            ordered_slugs.push(summary.slug);
                        }
                    }
                }
                Err(err) if is_canvas_unavailable(&err) => {
                    warnings_count += 1;
                    let msg = if is_http_not_found(&err) {
                        "Pages disabled or not enabled for this course — fetching front page and any pages linked from Modules instead"
                    } else {
                        "Pages index restricted — fetching front page and pages linked from Modules instead"
                    };
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Pages,
                        msg.to_string(),
                        progress,
                    );

                    // Fallback: attempt `GET /courses/:id/front_page` when `/pages` returns 403/404.
                    match source.fetch_front_page(canvas_course_id).await {
                        Ok(Some(mut fp)) => {
                            fp.is_front_page = true;
                            if seen_slugs.insert(fp.slug.clone()) {
                                let module_label = page_module_labels.get(&fp.slug).cloned();
                                let ctx = base_vault_ctx(&course_record, module_label.clone());
                                let md_rel = self.vault.resolve_path(
                                    &ctx,
                                    VaultItemKind::Page {
                                        slug: fp.slug.clone(),
                                        title: fp.title.clone(),
                                    },
                                );
                                let snap_rel = self.vault.resolve_path(
                                    &ctx,
                                    VaultItemKind::PageSnapshot {
                                        course_id,
                                        slug: fp.slug.clone(),
                                    },
                                );
                                let html_mirror = if save_html_on_disk {
                                    Some(self.vault.resolve_path(
                                        &ctx,
                                        VaultItemKind::PageHtmlMirror {
                                            slug: fp.slug.clone(),
                                            title: fp.title.clone(),
                                        },
                                    ))
                                } else {
                                    None
                                };
                                let raw_html = fp.body_html.clone().unwrap_or_default();
                                let body_md = render_canvas_markdown(
                                    &raw_html,
                                    &md_rel,
                                    Some(source.institution_base_url()),
                                    &LinkRewriteMap::default(),
                                );
                                let full_md = build_frontmatter_markdown(
                                    "canvas_page",
                                    &fp.canvas_page_id
                                        .map(|id| id.to_string())
                                        .unwrap_or_else(|| fp.slug.clone()),
                                    &course_record,
                                    fp.html_url.as_deref(),
                                    &format!("# {}\n\n{}", fp.title, body_md),
                                );
                                self.vault.write_bytes(&md_rel, full_md.as_bytes())?;
                                self.vault.write_bytes(&snap_rel, raw_html.as_bytes())?;
                                if let Some(ref mirror) = html_mirror {
                                    self.vault.write_bytes(mirror, raw_html.as_bytes())?;
                                }
                                let page_id = format!("{course_id}:{}", fp.slug);
                                self.storage.upsert_page(&PageRecord {
                                    id: page_id.clone(),
                                    course_id,
                                    canvas_page_id: fp.canvas_page_id,
                                    slug: fp.slug.clone(),
                                    title: fp.title.clone(),
                                    html_url: fp.html_url.clone(),
                                    updated_at: fp.updated_at.clone(),
                                    local_md_path: Some(md_rel.clone()),
                                    snapshot_path: Some(snap_rel.clone()),
                                    body_markdown: Some(body_md),
                                    is_front_page: true,
                                })?;
                                collected_docs.push(CollectedHtmlDoc {
                                    source_kind: "page".to_string(),
                                    source_id: page_id,
                                    raw_html,
                                    extra_link_sources: Vec::new(),
                                    local_md_path: Some(md_rel),
                                    snapshot_path: Some(snap_rel),
                                    module_label,
                                    doc_kind: CollectedDocKind::Page {
                                        slug: fp.slug,
                                        canvas_page_id: fp.canvas_page_id,
                                        title: fp.title,
                                        html_url: fp.html_url,
                                        updated_at: fp.updated_at,
                                        is_front_page: true,
                                        html_mirror_path: html_mirror,
                                    },
                                });
                            }
                        }
                        Ok(None) => {}
                        Err(e) if is_canvas_unavailable(&e) => {}
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            }

            // Always include module-discovered page slugs even if `/pages` returned 403/404.
            // When `/pages` returned `304 Not Modified`, only enqueue module slugs that are missing locally.
            for slug in &module_page_slugs {
                if pages_not_modified {
                    if let Some(existing) = self.storage.get_page_state(course_id, slug)? {
                        let present = existing
                            .local_md_path
                            .as_deref()
                            .map(|p| self.vault.file_exists(p))
                            .unwrap_or(false);
                        if present {
                            continue;
                        }
                    }
                }
                if seen_slugs.insert(slug.clone()) {
                    ordered_slugs.push(slug.clone());
                }
            }

            let total_pages = ordered_slugs.len().max(1);
            for (idx, slug) in ordered_slugs.into_iter().enumerate() {
                control.check_pause_and_cancel().await?;

                // Incremental skip when `updated_at` matches DB AND local `.md` + snapshot exist.
                if !force_full {
                    if let (Some((remote_updated, _)), Some(existing)) = (
                        page_summaries.get(&slug),
                        self.storage.get_page_state(course_id, &slug)?,
                    ) {
                        let unchanged = remote_updated.is_some()
                            && existing.updated_at.as_ref() == remote_updated.as_ref();
                        let files_present = existing
                            .local_md_path
                            .as_deref()
                            .map(|p| self.vault.file_exists(p))
                            .unwrap_or(false)
                            && existing
                                .snapshot_path
                                .as_deref()
                                .map(|p| self.vault.file_exists(p))
                                .unwrap_or(false);
                        if unchanged && files_present {
                            continue;
                        }
                    }
                }

                let page = match source.fetch_page_body(canvas_course_id, &slug).await {
                    Ok(p) => p,
                    Err(err) if is_canvas_unavailable(&err) => {
                        warnings_count += 1;
                        self.emit_warning(
                            run_id,
                            account_id.as_deref(),
                            course_id,
                            SyncStage::Pages,
                            format!("Page `{slug}` unavailable: {err}"),
                            progress,
                        );
                        continue;
                    }
                    Err(e) => return Err(e),
                };

                let module_label = page_module_labels.get(&page.slug).cloned();
                let ctx = base_vault_ctx(&course_record, module_label.clone());
                let md_rel = self.vault.resolve_path(
                    &ctx,
                    VaultItemKind::Page {
                        slug: page.slug.clone(),
                        title: page.title.clone(),
                    },
                );
                let snap_rel = self.vault.resolve_path(
                    &ctx,
                    VaultItemKind::PageSnapshot {
                        course_id,
                        slug: page.slug.clone(),
                    },
                );
                let html_mirror = if save_html_on_disk {
                    Some(self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::PageHtmlMirror {
                            slug: page.slug.clone(),
                            title: page.title.clone(),
                        },
                    ))
                } else {
                    None
                };

                let raw_html = page.body_html.clone().unwrap_or_default();
                let body_md = render_canvas_markdown(
                    &raw_html,
                    &md_rel,
                    Some(source.institution_base_url()),
                    &LinkRewriteMap::default(),
                );
                let full_md = build_frontmatter_markdown(
                    "canvas_page",
                    &page
                        .canvas_page_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| page.slug.clone()),
                    &course_record,
                    page.html_url.as_deref(),
                    &format!("# {}\n\n{}", page.title, body_md),
                );
                self.vault.write_bytes(&md_rel, full_md.as_bytes())?;
                self.vault.write_bytes(&snap_rel, raw_html.as_bytes())?;
                if let Some(ref mirror) = html_mirror {
                    self.vault.write_bytes(mirror, raw_html.as_bytes())?;
                }

                let page_id = format!("{course_id}:{}", page.slug);
                let rec = PageRecord {
                    id: page_id.clone(),
                    course_id,
                    canvas_page_id: page.canvas_page_id,
                    slug: page.slug.clone(),
                    title: page.title.clone(),
                    html_url: page.html_url.clone(),
                    updated_at: page.updated_at.clone(),
                    local_md_path: Some(md_rel.clone()),
                    snapshot_path: Some(snap_rel.clone()),
                    body_markdown: Some(body_md),
                    is_front_page: page.is_front_page,
                };
                self.storage.upsert_page(&rec)?;
                items_changed += 1;

                collected_docs.push(CollectedHtmlDoc {
                    source_kind: "page".to_string(),
                    source_id: page_id,
                    raw_html,
                    extra_link_sources: Vec::new(),
                    local_md_path: Some(md_rel),
                    snapshot_path: Some(snap_rel),
                    module_label,
                    doc_kind: CollectedDocKind::Page {
                        slug: page.slug,
                        canvas_page_id: page.canvas_page_id,
                        title: page.title,
                        html_url: page.html_url,
                        updated_at: page.updated_at,
                        is_front_page: page.is_front_page,
                        html_mirror_path: html_mirror,
                    },
                });

                progress.on_stage_progress(
                    course_id,
                    &course_name,
                    SyncStage::Pages,
                    format!("Synced page {}/{}", idx + 1, total_pages),
                    Some((idx + 1) as f32 / total_pages as f32),
                );
            }

            self.record_checkpoint(course_id, SyncStage::Pages)?;
        }

        // --------------------------------------------------------------------
        // Stage 4: Files (resilient to 403 Forbidden hidden Files tab!)
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Files) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Files,
                "Indexing course files and folders…".to_string(),
                None,
            );

            let cached_files_validators = if can_use_conditional {
                self.storage.get_endpoint_cache(course_id, "files")?
            } else {
                None
            };
            let (folders_res, files_res) = tokio::join!(
                source.fetch_folders(canvas_course_id),
                source.fetch_files_conditional(canvas_course_id, cached_files_validators.as_ref()),
            );

            let folder_map: HashMap<i64, String> = match folders_res {
                Ok(folders) => folders.into_iter().map(|f| (f.id, f.full_name)).collect(),
                Err(err) if is_canvas_unavailable(&err) => HashMap::new(),
                Err(e) => return Err(e),
            };

            match files_res {
                Ok(ConditionalResponse::NotModified) => {
                    not_modified_stages += 1;
                }
                Ok(ConditionalResponse::Modified {
                    data: files,
                    validators,
                }) => {
                    if !validators.is_empty() {
                        let _ = self
                            .storage
                            .upsert_endpoint_cache(course_id, "files", &validators);
                    }
                    for f in files {
                        control.check_pause_and_cancel().await?;
                        let local_fid = self
                            .storage
                            .resolve_or_allocate_child_id("file", course_id, f.id)?;
                        let folder_path = f.folder_id.and_then(|fid| folder_map.get(&fid).cloned());
                        self.upsert_file_preserving_local(
                            course_id,
                            local_fid,
                            &f,
                            folder_path,
                            "files_api",
                            force_full,
                        )?;
                    }
                }
                Err(err) if is_canvas_unavailable(&err) => {
                    warnings_count += 1;
                    let msg = if is_http_not_found(&err) {
                        "Files tab unavailable — harvesting files from Modules, Pages, and Assignments instead"
                    } else {
                        "Files tab restricted — harvesting files from Modules, Pages, and Assignments instead"
                    };
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Files,
                        msg.to_string(),
                        progress,
                    );
                }
                Err(e) => return Err(e),
            }

            // Ensure any File IDs referenced directly in Modules are registered.
            for (raw_fid, local_fid) in &module_file_ids {
                control.check_pause_and_cancel().await?;
                if self.storage.get_file_state(*local_fid)?.is_some() {
                    continue;
                }
                match source.fetch_file_metadata(*raw_fid).await {
                    Ok(meta) => {
                        let folder_path = meta
                            .folder_id
                            .and_then(|folder_id| folder_map.get(&folder_id).cloned());
                        self.upsert_file_preserving_local(
                            course_id,
                            *local_fid,
                            &meta,
                            folder_path,
                            "module",
                            force_full,
                        )?;
                    }
                    Err(err) if is_canvas_unavailable(&err) => {
                        warnings_count += 1;
                        self.emit_warning(
                            run_id,
                            account_id.as_deref(),
                            course_id,
                            SyncStage::Files,
                            format!("Module file {raw_fid} unavailable: {err}"),
                            progress,
                        );
                    }
                    Err(e) => return Err(e),
                }
            }

            self.record_checkpoint(course_id, SyncStage::Files)?;
        }

        // --------------------------------------------------------------------
        // Stage 5: Assignments & My Work
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Assignments) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Assignments,
                "Archiving assignments, rubrics, and your submissions…".to_string(),
                None,
            );

            let cached_assignments_validators = if can_use_conditional {
                self.storage.get_endpoint_cache(course_id, "assignments")?
            } else {
                None
            };
            let (groups_res, assignments_res) = tokio::join!(
                source.fetch_assignment_groups(canvas_course_id),
                source.fetch_assignments_with_submissions_conditional(
                    canvas_course_id,
                    cached_assignments_validators.as_ref(),
                ),
            );

            let assignment_groups_by_id: HashMap<i64, String> = match groups_res {
                Ok(groups) => groups.into_iter().map(|g| (g.id, g.name)).collect(),
                Err(err) if is_canvas_unavailable(&err) => HashMap::new(),
                Err(e) => return Err(e),
            };

            match assignments_res {
                Ok(ConditionalResponse::NotModified) => {
                    not_modified_stages += 1;
                }
                Ok(ConditionalResponse::Modified {
                    data: assignments,
                    validators,
                }) => {
                    if !validators.is_empty() {
                        let _ = self.storage.upsert_endpoint_cache(
                            course_id,
                            "assignments",
                            &validators,
                        );
                    }
                    let existing_assignments: HashMap<i64, AssignmentRecord> =
                        if can_use_conditional {
                            self.storage
                                .list_course_assignments(course_id)?
                                .into_iter()
                                .map(|a| (a.id, a))
                                .collect()
                        } else {
                            HashMap::new()
                        };
                    let existing_submissions: HashMap<i64, SubmissionRecord> =
                        if can_use_conditional {
                            self.storage
                                .list_course_submissions(course_id)?
                                .into_iter()
                                .map(|s| (s.assignment_id, s))
                                .collect()
                        } else {
                            HashMap::new()
                        };
                    let mut existing_sub_att_counts: HashMap<i64, usize> = HashMap::new();
                    if can_use_conditional {
                        for att in self.storage.list_course_submission_attachments(course_id)? {
                            *existing_sub_att_counts
                                .entry(att.submission_id)
                                .or_insert(0) += 1;
                        }
                    }

                    let total_a = assignments.len().max(1);
                    for (idx, mut assignment) in assignments.into_iter().enumerate() {
                        control.check_pause_and_cancel().await?;

                        let local_assignment_id = self.storage.resolve_or_allocate_child_id(
                            "assignment",
                            course_id,
                            assignment.id,
                        )?;

                        let prev_assign = existing_assignments.get(&local_assignment_id);
                        let prev_sub = existing_submissions.get(&local_assignment_id);

                        let assignment_unchanged = can_use_conditional
                            && prev_assign.is_some_and(|pa| {
                                assignment.updated_at.is_some()
                                    && pa.updated_at == assignment.updated_at
                                    && pa.name == assignment.name
                                    && pa.due_at == assignment.due_at
                                    && pa.points_possible == assignment.points_possible
                                    && pa
                                        .local_md_path
                                        .as_deref()
                                        .is_some_and(|p| self.vault.file_exists(p))
                            });

                        let skip_fallback_self_sub = can_use_conditional
                            && assignment_unchanged
                            && prev_sub.is_some_and(|ps| ps.graded_at.is_some());

                        if assignment.submission.is_none() && !skip_fallback_self_sub {
                            match source
                                .fetch_self_submission(canvas_course_id, assignment.id)
                                .await
                            {
                                Ok(sub) => assignment.submission = sub,
                                Err(err) if is_canvas_unavailable(&err) => {}
                                Err(e) => return Err(e),
                            }
                        }

                        let submission_unchanged = can_use_conditional
                            && match (assignment.submission.as_ref(), prev_sub) {
                                (None, None) => true,
                                (None, Some(_)) if skip_fallback_self_sub => true,
                                (Some(sub), Some(ps)) => {
                                    let existing_comments_len =
                                        self.storage.list_submission_comments(ps.id)?.len();
                                    let existing_atts_len =
                                        existing_sub_att_counts.get(&ps.id).copied().unwrap_or(0);
                                    ps.attempt == sub.attempt
                                        && ps.workflow_state == sub.workflow_state
                                        && ps.submitted_at == sub.submitted_at
                                        && ps.graded_at == sub.graded_at
                                        && ps.score == sub.score
                                        && ps.grade == sub.grade
                                        && ps.late == sub.late
                                        && ps.missing == sub.missing
                                        && ps.submitted_url == sub.submitted_url
                                        && sub.comments.len() == existing_comments_len
                                        && sub.attachments.len() == existing_atts_len
                                        && ps
                                            .feedback_md_path
                                            .as_deref()
                                            .is_none_or(|p| self.vault.file_exists(p))
                                }
                                _ => false,
                            };

                        if assignment_unchanged && submission_unchanged {
                            progress.on_stage_progress(
                                course_id,
                                &course_name,
                                SyncStage::Assignments,
                                format!("Verified assignment {}/{}", idx + 1, total_a),
                                Some((idx + 1) as f32 / total_a as f32),
                            );
                            continue;
                        }

                        items_changed += 1;
                        if !submission_unchanged {
                            submissions_changed = true;
                        }

                        let assignment_group_name = assignment
                            .assignment_group_id
                            .and_then(|gid| assignment_groups_by_id.get(&gid).cloned())
                            .filter(|s| !s.trim().is_empty());

                        let resolved_ext_tool_url = assignment
                            .external_tool_url
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                assignment
                                    .submission
                                    .as_ref()
                                    .and_then(|s| s.external_tool_url.clone())
                                    .filter(|u| !u.trim().is_empty())
                            })
                            .or_else(|| {
                                let sub = assignment.submission.as_ref()?;
                                let is_lti_sub = sub
                                    .submission_type
                                    .as_deref()
                                    .map(|st| st == "basic_lti_launch" || st == "external_tool")
                                    .unwrap_or(false)
                                    || assignment.is_quiz_lti;
                                if is_lti_sub {
                                    sub.submitted_url.clone().filter(|u| !u.trim().is_empty())
                                } else {
                                    None
                                }
                            });

                        let submitted_url_ref = assignment
                            .submission
                            .as_ref()
                            .and_then(|s| s.submitted_url.as_deref());

                        let detected_platform: Option<ExternalPlatformKind> =
                            if assignment.is_quiz_lti {
                                Some(ExternalPlatformKind::NewQuizzes)
                            } else if let Some(kind) = detect_external_platform_opt(
                                resolved_ext_tool_url.as_deref(),
                                assignment_group_name.as_deref(),
                                false,
                            ) {
                                Some(kind)
                            } else if let Some(kind) =
                                detect_external_platform_opt(submitted_url_ref, None, false)
                            {
                                Some(kind)
                            } else if resolved_ext_tool_url.is_some() {
                                Some(ExternalPlatformKind::Other)
                            } else {
                                None
                            };

                        if let Some(ref tool_url) = assignment.external_tool_url {
                            self.record_assignment_external_tool(
                                course_id,
                                assignment.external_tool_id,
                                assignment_group_name
                                    .as_deref()
                                    .unwrap_or(assignment.name.as_str()),
                                tool_url,
                                assignment.is_quiz_lti,
                            )?;
                        }

                        let module_label =
                            assignment_module_labels.get(&local_assignment_id).cloned();
                        let ctx = base_vault_ctx(&course_record, module_label.clone());
                        let prompt_md_rel = self.vault.resolve_path(
                            &ctx,
                            VaultItemKind::AssignmentPrompt {
                                assignment_id: local_assignment_id,
                                assignment_name: assignment.name.clone(),
                            },
                        );
                        let snap_rel = self.vault.resolve_path(
                            &ctx,
                            VaultItemKind::AssignmentSnapshot {
                                course_id,
                                assignment_id: local_assignment_id,
                            },
                        );

                        let raw_desc_html = assignment.description_html.clone().unwrap_or_default();
                        let desc_md = render_canvas_markdown(
                            &raw_desc_html,
                            &prompt_md_rel,
                            Some(source.institution_base_url()),
                            &LinkRewriteMap::default(),
                        );

                        let rubric_json = if assignment.rubric.is_empty() {
                            None
                        } else {
                            Some(serde_json::to_string(&assignment.rubric)?)
                        };
                        let submission_types_json =
                            serde_json::to_string(&assignment.submission_types)?;

                        let full_prompt_md = render_assignment_markdown(
                            &course_record,
                            &assignment,
                            &desc_md,
                            assignment
                                .submission
                                .as_ref()
                                .map(|s| (s.grade.as_deref(), s.score)),
                        );
                        self.vault
                            .write_bytes(&prompt_md_rel, full_prompt_md.as_bytes())?;
                        if !raw_desc_html.trim().is_empty() {
                            self.vault
                                .write_bytes(&snap_rel, raw_desc_html.as_bytes())?;
                        }

                        let external_platform_str =
                            detected_platform.map(|p| p.as_str().to_string());

                        let a_rec = AssignmentRecord {
                            id: local_assignment_id,
                            course_id,
                            name: assignment.name.clone(),
                            html_url: assignment.html_url.clone(),
                            due_at: assignment.due_at.clone(),
                            points_possible: assignment.points_possible,
                            submission_types_json,
                            rubric_json: rubric_json.clone(),
                            updated_at: assignment.updated_at.clone(),
                            local_md_path: Some(prompt_md_rel.clone()),
                            snapshot_path: if raw_desc_html.trim().is_empty() {
                                None
                            } else {
                                Some(snap_rel.clone())
                            },
                            description_md: Some(desc_md),
                            external_tool_url: resolved_ext_tool_url.clone(),
                            external_platform: external_platform_str.clone(),
                            is_quiz_lti: assignment.is_quiz_lti,
                            quiz_id: assignment.quiz_id,
                            assignment_group_name: assignment_group_name.clone(),
                        };
                        self.storage
                            .upsert_assignment_with_canvas_id(&a_rec, assignment.id)?;

                        if let Some(annot_fid) = assignment.annotatable_attachment_id {
                            annotatable_file_refs.push((
                                local_assignment_id,
                                annot_fid,
                                module_label.clone(),
                            ));
                        }

                        if !raw_desc_html.trim().is_empty() {
                            collected_docs.push(CollectedHtmlDoc {
                                source_kind: "assignment".to_string(),
                                source_id: local_assignment_id.to_string(),
                                raw_html: raw_desc_html,
                                extra_link_sources: Vec::new(),
                                local_md_path: Some(prompt_md_rel),
                                snapshot_path: Some(snap_rel),
                                module_label,
                                doc_kind: CollectedDocKind::Assignment {
                                    assignment_id: local_assignment_id,
                                    name: assignment.name.clone(),
                                    html_url: assignment.html_url.clone(),
                                    due_at: assignment.due_at.clone(),
                                    points_possible: assignment.points_possible,
                                    submission_types: assignment.submission_types.clone(),
                                    rubric_json,
                                    updated_at: assignment.updated_at.clone(),
                                    external_tool_url: resolved_ext_tool_url,
                                    external_platform: external_platform_str,
                                    is_quiz_lti: assignment.is_quiz_lti,
                                    quiz_id: assignment.quiz_id,
                                    assignment_group_name,
                                },
                            });
                        }

                        // Persist submission, attachments, comments (+ comment attachments), and Feedback.md.
                        if let Some(sub) = assignment.submission.as_ref() {
                            self.persist_submission(
                                course_id,
                                local_assignment_id,
                                &course_record,
                                &ctx,
                                &assignment,
                                sub,
                                source.institution_base_url(),
                                force_full,
                            )?;

                            // Collect submission surfaces (submitted_url, body_html, submission_comments)
                            // so Stages 8 & 10 discover embedded Canvas files and external links!
                            let mut sub_htmls = Vec::new();
                            let mut sub_texts = Vec::new();
                            if let Some(ref b) = sub.body_html {
                                if !b.trim().is_empty() && !is_canvas_quiz_debug_body(b) {
                                    sub_htmls.push(b.clone());
                                }
                            }
                            for de in &sub.discussion_entry_htmls {
                                if !de.trim().is_empty() {
                                    sub_htmls.push(de.clone());
                                }
                            }
                            if let Some(ref u) = sub.submitted_url {
                                if !u.trim().is_empty() {
                                    sub_texts.push(u.clone());
                                }
                            }
                            for c in &sub.comments {
                                if !c.comment_text.trim().is_empty() {
                                    sub_texts.push(c.comment_text.clone());
                                }
                            }
                            if !sub_htmls.is_empty() || !sub_texts.is_empty() {
                                submission_link_sources.push((
                                    local_assignment_id,
                                    sub_htmls,
                                    sub_texts,
                                ));
                            }
                        }

                        progress.on_stage_progress(
                            course_id,
                            &course_name,
                            SyncStage::Assignments,
                            format!("Archived assignment {}/{}", idx + 1, total_a),
                            Some((idx + 1) as f32 / total_a as f32),
                        );
                    }
                }
                Err(err) if is_canvas_unavailable(&err) => {
                    warnings_count += 1;
                    let msg = if is_http_not_found(&err) {
                        "Assignments not enabled for this course — skipping assignments"
                    } else {
                        "Assignments tab restricted — skipping assignments"
                    };
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Assignments,
                        msg.to_string(),
                        progress,
                    );
                }
                Err(e) => return Err(e),
            }

            self.record_checkpoint(course_id, SyncStage::Assignments)?;
        }

        // --------------------------------------------------------------------
        // Stage 6: Announcements & Discussions
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Posts) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Posts,
                "Syncing announcements and discussions…".to_string(),
                None,
            );

            let mut posts_by_id: HashMap<i64, CanvasPostData> = HashMap::new();
            let mut ordered_post_ids: Vec<i64> = Vec::new();

            let cached_ann_validators = if can_use_conditional {
                self.storage
                    .get_endpoint_cache(course_id, "announcements")?
            } else {
                None
            };
            let cached_disc_validators = if can_use_conditional {
                self.storage.get_endpoint_cache(course_id, "discussions")?
            } else {
                None
            };

            let (anns_res, discs_res) = tokio::join!(
                source.fetch_announcements_conditional(
                    canvas_course_id,
                    cached_ann_validators.as_ref(),
                ),
                source.fetch_discussions_conditional(
                    canvas_course_id,
                    cached_disc_validators.as_ref(),
                ),
            );

            match anns_res {
                Ok(ConditionalResponse::NotModified) => {
                    not_modified_stages += 1;
                }
                Ok(ConditionalResponse::Modified {
                    data: anns,
                    validators,
                }) => {
                    if !validators.is_empty() {
                        let _ = self.storage.upsert_endpoint_cache(
                            course_id,
                            "announcements",
                            &validators,
                        );
                    }
                    for mut p in anns {
                        p.post_type = PostType::Announcement;
                        if !posts_by_id.contains_key(&p.id) {
                            ordered_post_ids.push(p.id);
                        }
                        posts_by_id.insert(p.id, p);
                    }
                }
                Err(err) if is_canvas_unavailable(&err) => {
                    warnings_count += 1;
                    let msg = if is_http_not_found(&err) {
                        "Announcements unavailable for this course"
                    } else {
                        "Announcements restricted for this course"
                    };
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Posts,
                        msg.to_string(),
                        progress,
                    );
                }
                Err(e) => return Err(e),
            }

            match discs_res {
                Ok(ConditionalResponse::NotModified) => {
                    not_modified_stages += 1;
                }
                Ok(ConditionalResponse::Modified {
                    data: discs,
                    validators,
                }) => {
                    if !validators.is_empty() {
                        let _ = self.storage.upsert_endpoint_cache(
                            course_id,
                            "discussions",
                            &validators,
                        );
                    }
                    for p in discs {
                        posts_by_id.entry(p.id).or_insert_with(|| {
                            ordered_post_ids.push(p.id);
                            p
                        });
                    }
                }
                Err(err) if is_canvas_unavailable(&err) => {
                    warnings_count += 1;
                    let msg = if is_http_not_found(&err) {
                        "Discussions unavailable for this course"
                    } else {
                        "Discussions tab restricted for this course"
                    };
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Posts,
                        msg.to_string(),
                        progress,
                    );
                }
                Err(e) => return Err(e),
            }

            let existing_posts: HashMap<i64, PostRecord> = if can_use_conditional {
                self.storage
                    .list_course_posts(course_id)?
                    .into_iter()
                    .map(|p| (p.id, p))
                    .collect()
            } else {
                HashMap::new()
            };

            let ctx = base_vault_ctx(&course_record, None);
            for raw_post_id in ordered_post_ids {
                control.check_pause_and_cancel().await?;
                let Some(post) = posts_by_id.remove(&raw_post_id) else {
                    continue;
                };

                let local_post_id = self
                    .storage
                    .resolve_or_allocate_child_id("post", course_id, post.id)?;

                if can_use_conditional {
                    if let Some(pp) = existing_posts.get(&local_post_id) {
                        let prev_last_reply_at =
                            self.storage.get_post_last_reply_at(local_post_id)?;
                        let files_ok = pp
                            .local_md_path
                            .as_deref()
                            .is_some_and(|p| self.vault.file_exists(p));
                        let meta_ok = pp.title == post.title && pp.posted_at == post.posted_at;
                        let replies_ok =
                            match (post.discussion_subentry_count, post.last_reply_at.as_ref()) {
                                (Some(remote_count), Some(remote_last)) => {
                                    pp.reply_count == remote_count
                                        && prev_last_reply_at.as_deref()
                                            == Some(remote_last.as_str())
                                }
                                (Some(remote_count), None) => {
                                    pp.reply_count == remote_count && prev_last_reply_at.is_none()
                                }
                                (None, Some(remote_last)) => {
                                    prev_last_reply_at.as_deref() == Some(remote_last.as_str())
                                }
                                (None, None) => false,
                            };
                        if files_ok && meta_ok && replies_ok {
                            continue;
                        }
                    }
                }

                let replies =
                    if post.discussion_subentry_count == Some(0) && post.last_reply_at.is_none() {
                        Vec::new()
                    } else {
                        match source
                            .fetch_discussion_view(canvas_course_id, post.id)
                            .await
                        {
                            Ok(r) => r,
                            Err(err) if is_canvas_unavailable(&err) => Vec::new(),
                            Err(e) => return Err(e),
                        }
                    };

                let md_rel = match post.post_type {
                    PostType::Announcement => self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::Announcement {
                            post_id: local_post_id,
                            posted_at: post.posted_at.clone(),
                            title: post.title.clone(),
                        },
                    ),
                    PostType::Discussion => self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::Discussion {
                            post_id: local_post_id,
                            title: post.title.clone(),
                        },
                    ),
                };
                let snap_rel = self.vault.resolve_path(
                    &ctx,
                    VaultItemKind::PostSnapshot {
                        course_id,
                        post_id: local_post_id,
                    },
                );

                let raw_html = post.message_html.clone().unwrap_or_default();
                let body_md = render_canvas_markdown(
                    &raw_html,
                    &md_rel,
                    Some(source.institution_base_url()),
                    &LinkRewriteMap::default(),
                );

                let mut reply_records: Vec<(i64, PostReplyRecord)> =
                    Vec::with_capacity(replies.len());
                let mut reply_html_sources: Vec<String> = Vec::new();
                for reply in &replies {
                    let local_reply_id = self.storage.resolve_or_allocate_child_id(
                        "post_reply",
                        local_post_id,
                        reply.id,
                    )?;
                    let mapped_parent = match reply.parent_reply_id {
                        Some(pid) => Some(self.storage.resolve_or_allocate_child_id(
                            "post_reply",
                            local_post_id,
                            pid,
                        )?),
                        None => None,
                    };
                    let msg_md = render_canvas_markdown(
                        &reply.message_html,
                        &md_rel,
                        Some(source.institution_base_url()),
                        &LinkRewriteMap::default(),
                    );
                    if !reply.message_html.trim().is_empty() {
                        reply_html_sources.push(reply.message_html.clone());
                    }
                    let r_rec = PostReplyRecord {
                        id: local_reply_id,
                        post_id: local_post_id,
                        parent_reply_id: mapped_parent,
                        author_name: reply.author_name.clone(),
                        created_at: reply.created_at.clone(),
                        message_md: msg_md,
                    };
                    reply_records.push((reply.id, r_rec));

                    // Register any file directly attached to a discussion reply into course files!
                    if let Some(ref att) = reply.attachment {
                        self.register_discussion_attachment_as_course_file(
                            course_id,
                            local_post_id,
                            reply.id,
                            att,
                            force_full,
                        )?;
                    }
                }

                // Register any direct file attachments on the announcement/discussion topic itself!
                for (att_idx, att) in post.attachments.iter().enumerate() {
                    self.register_discussion_attachment_as_course_file(
                        course_id,
                        local_post_id,
                        post.id.wrapping_mul(1000).wrapping_add(att_idx as i64 + 1),
                        att,
                        force_full,
                    )?;
                }

                let plain_replies: Vec<PostReplyRecord> =
                    reply_records.iter().map(|(_, r)| r.clone()).collect();
                let full_post_md =
                    render_post_markdown(&course_record, &post, &body_md, &plain_replies);
                self.vault.write_bytes(&md_rel, full_post_md.as_bytes())?;
                if !raw_html.trim().is_empty() {
                    self.vault.write_bytes(&snap_rel, raw_html.as_bytes())?;
                }

                let post_rec = PostRecord {
                    id: local_post_id,
                    course_id,
                    post_type: post.post_type,
                    title: post.title.clone(),
                    author_name: post.author_name.clone(),
                    posted_at: post.posted_at.clone(),
                    html_url: post.html_url.clone(),
                    body_markdown: Some(body_md),
                    local_md_path: Some(md_rel.clone()),
                    snapshot_path: if raw_html.trim().is_empty() {
                        None
                    } else {
                        Some(snap_rel.clone())
                    },
                    reply_count: reply_records.len() as i64,
                };
                self.storage
                    .upsert_post_with_canvas_id(&post_rec, post.id)?;
                self.storage
                    .set_post_last_reply_at(local_post_id, post.last_reply_at.as_deref())?;
                items_changed += 1;
                for (raw_rid, r_rec) in &reply_records {
                    self.storage
                        .upsert_post_reply_with_canvas_id(r_rec, *raw_rid)?;
                }

                if !raw_html.trim().is_empty() || !reply_html_sources.is_empty() {
                    collected_docs.push(CollectedHtmlDoc {
                        source_kind: "post".to_string(),
                        source_id: local_post_id.to_string(),
                        raw_html: raw_html.clone(),
                        extra_link_sources: reply_html_sources,
                        local_md_path: Some(md_rel),
                        snapshot_path: if raw_html.trim().is_empty() {
                            None
                        } else {
                            Some(snap_rel)
                        },
                        module_label: None,
                        doc_kind: CollectedDocKind::Post {
                            post_id: local_post_id,
                            post_type: post.post_type,
                            title: post.title,
                            author_name: post.author_name,
                            posted_at: post.posted_at,
                            html_url: post.html_url,
                        },
                    });
                }
            }

            self.record_checkpoint(course_id, SyncStage::Posts)?;
        }

        // --------------------------------------------------------------------
        // Stage 7: Classic Quizzes (best-effort, silent skip on 403/404)
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Quizzes) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Quizzes,
                "Checking classic quizzes metadata…".to_string(),
                None,
            );

            match source.fetch_quizzes(canvas_course_id).await {
                Ok(quizzes) => {
                    let ctx = base_vault_ctx(&course_record, None);
                    let course_assignments = self.storage.list_course_assignments(course_id)?;
                    let course_submissions = self.storage.list_course_submissions(course_id)?;

                    for quiz in quizzes {
                        control.check_pause_and_cancel().await?;

                        let md_rel = self.vault.resolve_path(
                            &ctx,
                            VaultItemKind::Quiz {
                                quiz_id: quiz.id,
                                title: quiz.title.clone(),
                            },
                        );
                        if can_use_conditional
                            && !submissions_changed
                            && self.vault.file_exists(&md_rel)
                        {
                            continue;
                        }

                        // Best-effort Classic Quiz submissions + questions (401/403/404 silently ignored!)
                        let quiz_subs = match source
                            .fetch_quiz_submissions(canvas_course_id, quiz.id)
                            .await
                        {
                            Ok(subs) => subs,
                            Err(err @ LockerError::Cancelled { .. }) => return Err(err),
                            Err(_) => Vec::new(),
                        };

                        let latest_qsub = quiz_subs
                            .into_iter()
                            .max_by_key(|s| (s.attempt.unwrap_or(0), s.id));

                        let questions = if let Some(ref qsub) = latest_qsub {
                            match source.fetch_quiz_submission_questions(qsub.id).await {
                                Ok(qs) => qs,
                                Err(err @ LockerError::Cancelled { .. }) => return Err(err),
                                Err(_) => Vec::new(),
                            }
                        } else {
                            Vec::new()
                        };

                        let has_desc = quiz
                            .description_html
                            .as_deref()
                            .map(|d| !d.trim().is_empty())
                            .unwrap_or(false);
                        let has_qa = !questions.is_empty();

                        if has_desc || has_qa {
                            items_changed += 1;
                            let desc_md = quiz
                                .description_html
                                .as_deref()
                                .filter(|d| !d.trim().is_empty())
                                .map(|desc_html| {
                                    render_canvas_markdown(
                                        desc_html,
                                        &md_rel,
                                        Some(source.institution_base_url()),
                                        &LinkRewriteMap::default(),
                                    )
                                })
                                .unwrap_or_default();

                            let qa_md = if has_qa {
                                Some(render_quiz_qa_markdown(
                                    &quiz,
                                    latest_qsub.as_ref(),
                                    &questions,
                                    &md_rel,
                                    source.institution_base_url(),
                                ))
                            } else {
                                None
                            };

                            let mut combined_body = format!("# {}\n\n", quiz.title);
                            if !desc_md.trim().is_empty() {
                                combined_body.push_str(desc_md.trim());
                                combined_body.push_str("\n\n");
                            }
                            if let Some(ref qa) = qa_md {
                                combined_body.push_str(qa.trim());
                                combined_body.push('\n');
                            }

                            let md_full = build_frontmatter_markdown(
                                "quiz",
                                &quiz.id.to_string(),
                                &course_record,
                                quiz.html_url.as_deref(),
                                &combined_body,
                            );
                            self.vault.write_bytes(&md_rel, md_full.as_bytes())?;

                            // Replace Canvas's ugly `'user: ..., quiz: ..., score: ...'` debug string
                            // on the matching assignment submission with our clean Quiz Q&A Markdown!
                            if let Some(ref qa) = qa_md {
                                let matching_assignment = course_assignments
                                    .iter()
                                    .find(|a| a.quiz_id == Some(quiz.id))
                                    .or_else(|| {
                                        let aid = quiz.assignment_id?;
                                        let local_aid = self
                                            .storage
                                            .resolve_or_allocate_child_id(
                                                "assignment",
                                                course_id,
                                                aid,
                                            )
                                            .ok()?;
                                        course_assignments.iter().find(|a| a.id == local_aid)
                                    });
                                if let Some(assign) = matching_assignment {
                                    if let Some(sub) = course_submissions
                                        .iter()
                                        .find(|s| s.assignment_id == assign.id)
                                    {
                                        let should_replace = sub
                                            .body_md
                                            .as_deref()
                                            .map(|b| {
                                                b.trim().is_empty() || is_canvas_quiz_debug_body(b)
                                            })
                                            .unwrap_or(true);
                                        if should_replace {
                                            let mut updated_sub = sub.clone();
                                            updated_sub.body_md = Some(qa.clone());
                                            self.storage.upsert_submission(&updated_sub)?;
                                        }
                                    }
                                }
                            }

                            if has_desc {
                                if let Some(desc_html) = quiz.description_html.as_deref() {
                                    collected_docs.push(CollectedHtmlDoc {
                                        source_kind: "quiz".to_string(),
                                        source_id: quiz.id.to_string(),
                                        raw_html: desc_html.to_string(),
                                        extra_link_sources: Vec::new(),
                                        local_md_path: Some(md_rel),
                                        snapshot_path: None,
                                        module_label: None,
                                        doc_kind: CollectedDocKind::Quiz {
                                            quiz_id: quiz.id,
                                            title: quiz.title,
                                            html_url: quiz.html_url,
                                            qa_md,
                                        },
                                    });
                                }
                            }
                        }
                    }
                }
                Err(err @ LockerError::AuthRequired { .. })
                | Err(err @ LockerError::Cancelled { .. }) => {
                    return Err(err);
                }
                Err(_) => {
                    // Spec §3.2 Stage 7: silent skip on 403/404 or New Quizzes LTI.
                }
            }

            self.record_checkpoint(course_id, SyncStage::Quizzes)?;
        }

        // Hydrate un-rewritten HTML docs from DB/vault when resuming past earlier checkpointed stages!
        let resumed_past_crawl = [
            SyncStage::Syllabus,
            SyncStage::Pages,
            SyncStage::Assignments,
            SyncStage::Posts,
        ]
        .iter()
        .any(|s| completed_stages.contains(s));
        if resumed_past_crawl {
            self.hydrate_collected_docs_from_storage(
                course_id,
                &course_record,
                &page_module_labels,
                &assignment_module_labels,
                save_html_on_disk,
                &mut collected_docs,
                &mut submission_link_sources,
            )?;
        }

        // --------------------------------------------------------------------
        // Stage 8: Embedded Canvas File Discovery
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::EmbeddedFiles) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::EmbeddedFiles,
                "Discovering Canvas files embedded in pages and assignments…".to_string(),
                None,
            );

            struct DiscoveredCanvasFileInfo {
                local_file_id: i64,
                verifier: Option<String>,
                raw_url: Option<String>,
                label: Option<String>,
            }

            let inst_base = source.institution_base_url();
            let mut discovered_files: HashMap<i64, DiscoveredCanvasFileInfo> = HashMap::new();

            for doc in &collected_docs {
                let mut html_slices: Vec<&str> = vec![doc.raw_html.as_str()];
                for extra in &doc.extra_link_sources {
                    html_slices.push(extra.as_str());
                }
                for html_slice in html_slices {
                    let refs =
                        extract_html_references(html_slice, Some(inst_base), canvas_course_id);

                    for cfile in refs.canvas_files {
                        let local_fid = self.storage.resolve_or_allocate_child_id(
                            "file",
                            course_id,
                            cfile.file_id,
                        )?;
                        self.storage
                            .upsert_content_reference(&ContentReferenceRecord {
                                course_id,
                                source_kind: doc.source_kind.clone(),
                                source_id: doc.source_id.clone(),
                                target_kind: "canvas_file".to_string(),
                                target_id: local_fid.to_string(),
                                link_label: cfile.anchor_text.clone(),
                            })?;

                        discovered_files
                            .entry(cfile.file_id)
                            .and_modify(|existing| {
                                if existing.verifier.is_none() && cfile.verifier.is_some() {
                                    existing.verifier = cfile.verifier.clone();
                                    existing.raw_url = Some(cfile.raw_url.clone());
                                }
                                if existing
                                    .label
                                    .as_deref()
                                    .map(str::trim)
                                    .is_none_or(str::is_empty)
                                    && cfile
                                        .anchor_text
                                        .as_deref()
                                        .map(str::trim)
                                        .is_some_and(|s| !s.is_empty())
                                {
                                    existing.label = cfile.anchor_text.clone();
                                }
                            })
                            .or_insert_with(|| DiscoveredCanvasFileInfo {
                                local_file_id: local_fid,
                                verifier: cfile.verifier.clone(),
                                raw_url: Some(cfile.raw_url.clone()),
                                label: cfile.anchor_text.clone(),
                            });
                        if let Some(ref ml) = doc.module_label {
                            file_module_labels
                                .entry(local_fid)
                                .or_insert_with(|| ml.clone());
                        }
                    }

                    for cpage in refs.canvas_pages {
                        let target_course_id = if cpage.course_id == canvas_course_id {
                            course_id
                        } else {
                            cpage.course_id
                        };
                        self.storage
                            .upsert_content_reference(&ContentReferenceRecord {
                                course_id,
                                source_kind: doc.source_kind.clone(),
                                source_id: doc.source_id.clone(),
                                target_kind: "canvas_page".to_string(),
                                target_id: format!("{target_course_id}:{}", cpage.slug),
                                link_label: cpage.anchor_text.clone(),
                            })?;
                    }
                }
            }

            // Also discover Canvas files embedded inside student `submission.body_html`!
            for (local_aid, html_bodies, _) in &submission_link_sources {
                let mod_label = assignment_module_labels.get(local_aid).cloned();
                for body_html in html_bodies {
                    let refs =
                        extract_html_references(body_html, Some(inst_base), canvas_course_id);
                    for cfile in refs.canvas_files {
                        let local_fid = self.storage.resolve_or_allocate_child_id(
                            "file",
                            course_id,
                            cfile.file_id,
                        )?;
                        self.storage
                            .upsert_content_reference(&ContentReferenceRecord {
                                course_id,
                                source_kind: "assignment".to_string(),
                                source_id: local_aid.to_string(),
                                target_kind: "canvas_file".to_string(),
                                target_id: local_fid.to_string(),
                                link_label: cfile.anchor_text.clone(),
                            })?;
                        discovered_files
                            .entry(cfile.file_id)
                            .and_modify(|existing| {
                                if existing.verifier.is_none() && cfile.verifier.is_some() {
                                    existing.verifier = cfile.verifier.clone();
                                    existing.raw_url = Some(cfile.raw_url.clone());
                                }
                                if existing
                                    .label
                                    .as_deref()
                                    .map(str::trim)
                                    .is_none_or(str::is_empty)
                                    && cfile
                                        .anchor_text
                                        .as_deref()
                                        .map(str::trim)
                                        .is_some_and(|s| !s.is_empty())
                                {
                                    existing.label = cfile.anchor_text.clone();
                                }
                            })
                            .or_insert_with(|| DiscoveredCanvasFileInfo {
                                local_file_id: local_fid,
                                verifier: cfile.verifier.clone(),
                                raw_url: Some(cfile.raw_url.clone()),
                                label: cfile.anchor_text.clone(),
                            });
                        if let Some(ref ml) = mod_label {
                            file_module_labels
                                .entry(local_fid)
                                .or_insert_with(|| ml.clone());
                        }
                    }
                }
            }

            // Also register Student Annotation assignment template PDFs (`annotatable_attachment_id`).
            for (local_aid, raw_fid, mod_label) in &annotatable_file_refs {
                let local_fid = self
                    .storage
                    .resolve_or_allocate_child_id("file", course_id, *raw_fid)?;
                self.storage
                    .upsert_content_reference(&ContentReferenceRecord {
                        course_id,
                        source_kind: "assignment".to_string(),
                        source_id: local_aid.to_string(),
                        target_kind: "canvas_file".to_string(),
                        target_id: local_fid.to_string(),
                        link_label: Some("Annotatable template".to_string()),
                    })?;
                discovered_files
                    .entry(*raw_fid)
                    .or_insert_with(|| DiscoveredCanvasFileInfo {
                        local_file_id: local_fid,
                        verifier: None,
                        raw_url: None,
                        label: Some("Annotatable template".to_string()),
                    });
                if let Some(ref ml) = mod_label {
                    file_module_labels
                        .entry(local_fid)
                        .or_insert_with(|| ml.clone());
                }
            }

            for (raw_fid, info) in discovered_files {
                let DiscoveredCanvasFileInfo {
                    local_file_id,
                    verifier,
                    raw_url,
                    label,
                } = info;
                control.check_pause_and_cancel().await?;
                if self.storage.get_file_state(local_file_id)?.is_some() {
                    continue;
                }

                let verifier_download_url = build_canvas_file_download_url(
                    inst_base,
                    canvas_course_id,
                    raw_fid,
                    verifier.as_deref(),
                    raw_url.as_deref(),
                );

                match source.fetch_file_metadata(raw_fid).await {
                    Ok(mut meta) => {
                        if meta.url.is_none() {
                            meta.url = Some(verifier_download_url);
                        }
                        self.upsert_file_preserving_local(
                            course_id,
                            local_file_id,
                            &meta,
                            None,
                            "html_link",
                            force_full,
                        )?;
                    }
                    Err(err) if is_canvas_unavailable(&err) => {
                        if verifier.is_some() {
                            // Even when `/api/v1/files/:fid` metadata is 403/404, a captured Canvas
                            // verifier URL may still permit direct download.
                            let fallback_name = label
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| format!("file-{raw_fid}.bin"));
                            let rec = FileRecord {
                                id: local_file_id,
                                course_id,
                                folder_path: None,
                                display_name: fallback_name.clone(),
                                filename: fallback_name,
                                content_type: "application/octet-stream".to_string(),
                                size_bytes: 0,
                                source_url: Some(verifier_download_url),
                                canvas_updated_at: None,
                                discovered_via: "html_link".to_string(),
                                local_path: None,
                                sha256: None,
                                download_status: "pending".to_string(),
                                error_message: None,
                                extracted_text_indexed: false,
                            };
                            self.storage.upsert_file_with_canvas_id(&rec, raw_fid)?;
                        } else {
                            warnings_count += 1;
                            self.emit_warning(
                                run_id,
                                account_id.as_deref(),
                                course_id,
                                SyncStage::EmbeddedFiles,
                                format_embedded_canvas_file_unavailable_warning(
                                    raw_fid,
                                    label.as_deref(),
                                    &err,
                                ),
                                progress,
                            );
                        }
                    }
                    Err(e) => return Err(e),
                }
            }

            self.record_checkpoint(course_id, SyncStage::EmbeddedFiles)?;
        }

        // --------------------------------------------------------------------
        // Stage 9: Binary Downloads (bounded concurrency = 4, incremental skip)
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Downloads) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Downloads,
                "Downloading course files and student submissions…".to_string(),
                None,
            );

            #[derive(Clone)]
            enum DownloadJob {
                CourseFile {
                    file_id: i64,
                    download_url: String,
                    rel_path: String,
                    display_name: String,
                },
                SubmissionAttachment {
                    attachment_id: i64,
                    download_url: String,
                    rel_path: String,
                    display_name: String,
                },
                CommentAttachment {
                    attachment_id: i64,
                    download_url: String,
                    rel_path: String,
                    display_name: String,
                },
            }

            let mut jobs: Vec<DownloadJob> = Vec::new();
            let inst_base = source.institution_base_url();

            for file in self.storage.list_course_files(course_id)? {
                let already_downloaded = !force_full
                    && file.download_status == "downloaded"
                    && file
                        .local_path
                        .as_deref()
                        .map(|p| self.vault.file_exists(p))
                        .unwrap_or(false);
                if already_downloaded {
                    continue;
                }

                let download_url = file.source_url.clone().unwrap_or_else(|| {
                    let raw_fid = self
                        .storage
                        .get_file_canvas_id(file.id)
                        .ok()
                        .flatten()
                        .unwrap_or(file.id);
                    format!(
                        "{}/courses/{canvas_course_id}/files/{raw_fid}/download?download_frd=1",
                        inst_base.trim_end_matches('/'),
                    )
                });
                let module_label = file_module_labels.get(&file.id).cloned();
                let ctx = base_vault_ctx(&course_record, module_label);
                let rel_path = file.local_path.clone().unwrap_or_else(|| {
                    self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::CanvasFile {
                            file_id: file.id,
                            folder_path: file.folder_path.clone(),
                            filename: file.filename.clone(),
                        },
                    )
                });

                jobs.push(DownloadJob::CourseFile {
                    file_id: file.id,
                    download_url,
                    rel_path,
                    display_name: file.display_name,
                });
            }

            let assignments_by_id: HashMap<i64, String> = self
                .storage
                .list_course_assignments(course_id)?
                .into_iter()
                .map(|a| (a.id, a.name))
                .collect();

            for att in self.storage.list_course_submission_attachments(course_id)? {
                let already_downloaded = !force_full
                    && att.download_status == "downloaded"
                    && att
                        .local_path
                        .as_deref()
                        .map(|p| self.vault.file_exists(p))
                        .unwrap_or(false);
                if already_downloaded {
                    continue;
                }
                let Some(download_url) = att.source_url.clone() else {
                    continue;
                };
                let assignment_name = assignments_by_id
                    .get(&att.assignment_id)
                    .cloned()
                    .unwrap_or_else(|| format!("Assignment {}", att.assignment_id));
                let module_label = assignment_module_labels.get(&att.assignment_id).cloned();
                let ctx = base_vault_ctx(&course_record, module_label);
                let rel_path = att.local_path.clone().unwrap_or_else(|| {
                    self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::SubmissionAttachment {
                            assignment_id: att.assignment_id,
                            assignment_name,
                            attachment_id: att.id,
                            filename: att.filename.clone(),
                        },
                    )
                });

                jobs.push(DownloadJob::SubmissionAttachment {
                    attachment_id: att.id,
                    download_url,
                    rel_path,
                    display_name: att.display_name,
                });
            }

            // Also download TA/instructor feedback attachments from `submission_comment_attachments`!
            for catt in self
                .storage
                .list_course_submission_comment_attachments(course_id)?
            {
                let already_downloaded = !force_full
                    && catt.download_status == "downloaded"
                    && catt
                        .local_path
                        .as_deref()
                        .map(|p| self.vault.file_exists(p))
                        .unwrap_or(false);
                if already_downloaded {
                    continue;
                }
                let Some(download_url) = catt.source_url.clone() else {
                    continue;
                };
                let assignment_name = assignments_by_id
                    .get(&catt.assignment_id)
                    .cloned()
                    .unwrap_or_else(|| format!("Assignment {}", catt.assignment_id));
                let module_label = assignment_module_labels.get(&catt.assignment_id).cloned();
                let ctx = base_vault_ctx(&course_record, module_label);
                let rel_path = catt.local_path.clone().unwrap_or_else(|| {
                    self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::SubmissionCommentAttachment {
                            assignment_id: catt.assignment_id,
                            assignment_name,
                            attachment_id: catt.id,
                            filename: catt.filename.clone(),
                        },
                    )
                });
                jobs.push(DownloadJob::CommentAttachment {
                    attachment_id: catt.id,
                    download_url,
                    rel_path,
                    display_name: catt.display_name,
                });
            }

            let total_jobs = jobs.len();
            if total_jobs > 0 {
                let auth_tripped = Arc::new(AtomicBool::new(false));
                let storage = self.storage.clone();
                let vault = self.vault.clone();
                let cancel_token = control.cancel_token.clone();
                let pause_rx = control.pause_rx.clone();

                let mut stream = stream::iter(jobs.into_iter().map(|job| {
                    let source = source.clone();
                    let storage = storage.clone();
                    let vault = vault.clone();
                    let auth_tripped = auth_tripped.clone();
                    let mut job_control = SyncControl {
                        cancel_token: cancel_token.clone(),
                        pause_rx: pause_rx.clone(),
                    };

                    async move {
                        if auth_tripped.load(Ordering::SeqCst) {
                            return Ok::<(bool, Option<String>), LockerError>((false, None));
                        }
                        job_control.check_pause_and_cancel().await?;
                        if auth_tripped.load(Ordering::SeqCst) {
                            return Ok((false, None));
                        }

                        let (download_url, rel_path, display_name) = match &job {
                            DownloadJob::CourseFile {
                                download_url,
                                rel_path,
                                display_name,
                                ..
                            }
                            | DownloadJob::SubmissionAttachment {
                                download_url,
                                rel_path,
                                display_name,
                                ..
                            }
                            | DownloadJob::CommentAttachment {
                                download_url,
                                rel_path,
                                display_name,
                                ..
                            } => (download_url.clone(), rel_path.clone(), display_name.clone()),
                        };

                        let temp_path = vault.create_temp_file_path()?;
                        match source.download_to_path(&download_url, &temp_path).await {
                            Ok(_) => {
                                let written = vault.commit_temp_file(&temp_path, &rel_path)?;
                                match job {
                                    DownloadJob::CourseFile { file_id, .. } => {
                                        storage.mark_file_downloaded(
                                            file_id,
                                            &written.relative_path,
                                            &written.sha256,
                                            written.size_bytes as i64,
                                        )?;
                                    }
                                    DownloadJob::SubmissionAttachment { attachment_id, .. } => {
                                        storage.mark_submission_attachment_downloaded(
                                            attachment_id,
                                            &written.relative_path,
                                            &written.sha256,
                                            written.size_bytes as i64,
                                        )?;
                                    }
                                    DownloadJob::CommentAttachment { attachment_id, .. } => {
                                        storage.mark_submission_comment_attachment_downloaded(
                                            attachment_id,
                                            &written.relative_path,
                                            &written.sha256,
                                            written.size_bytes as i64,
                                        )?;
                                    }
                                }
                                Ok((true, None))
                            }
                            Err(err @ LockerError::AuthRequired { .. }) => {
                                let _ = std::fs::remove_file(&temp_path);
                                auth_tripped.store(true, Ordering::SeqCst);
                                Err(err)
                            }
                            Err(err @ LockerError::Cancelled { .. }) => {
                                let _ = std::fs::remove_file(&temp_path);
                                Err(err)
                            }
                            Err(err) => {
                                let _ = std::fs::remove_file(&temp_path);
                                tracing::warn!(
                                    display_name = %display_name,
                                    code = ?err.code(),
                                    message = %err,
                                    details = err.details(),
                                    "Binary download failed"
                                );
                                let msg = format!(
                                    "Failed to download `{display_name}`: {}",
                                    err.display_with_details()
                                );
                                match job {
                                    DownloadJob::CourseFile { file_id, .. } => {
                                        let _ = storage.mark_file_failed(file_id, &msg);
                                    }
                                    DownloadJob::SubmissionAttachment { attachment_id, .. } => {
                                        let _ = storage
                                            .mark_submission_attachment_failed(attachment_id, &msg);
                                    }
                                    DownloadJob::CommentAttachment { attachment_id, .. } => {
                                        let _ = storage.mark_submission_comment_attachment_failed(
                                            attachment_id,
                                            &msg,
                                        );
                                    }
                                }
                                Ok((false, Some(msg)))
                            }
                        }
                    }
                }))
                .buffer_unordered(BINARY_DOWNLOAD_CONCURRENCY);

                let mut done_count = 0usize;
                let mut fatal_err: Option<LockerError> = None;

                while let Some(res) = stream.next().await {
                    done_count += 1;
                    match res {
                        Ok((downloaded, warning_opt)) => {
                            if downloaded {
                                files_downloaded += 1;
                                progress.on_file_downloaded(course_id);
                            }
                            if let Some(warn_msg) = warning_opt {
                                warnings_count += 1;
                                hard_item_failures += 1;
                                self.emit_warning(
                                    run_id,
                                    account_id.as_deref(),
                                    course_id,
                                    SyncStage::Downloads,
                                    warn_msg,
                                    progress,
                                );
                            }
                            progress.on_stage_progress(
                                course_id,
                                &course_name,
                                SyncStage::Downloads,
                                format!("Downloaded {done_count}/{total_jobs} binaries"),
                                Some(done_count as f32 / total_jobs as f32),
                            );
                        }
                        Err(err) => {
                            if fatal_err.is_none()
                                || matches!(err, LockerError::AuthRequired { .. })
                            {
                                fatal_err = Some(err);
                            }
                        }
                    }
                }

                if let Some(err) = fatal_err {
                    // Do NOT checkpoint Stage 9 on AuthRequired / Cancel so resume picks up remaining files!
                    return Err(err);
                }
            }

            self.record_checkpoint(course_id, SyncStage::Downloads)?;
        }

        // --------------------------------------------------------------------
        // Stage 10: Deep Link Harvester (strictly depth = 1!)
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Harvester) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Harvester,
                "Harvesting linked external readings and PDFs…".to_string(),
                None,
            );

            let inst_base = source.institution_base_url();
            let mut candidates: HashMap<String, ExternalUrlCandidate> = HashMap::new();

            // 1. External links inside collected Canvas HTML bodies + extra sources (e.g. post replies).
            for doc in &collected_docs {
                let mut html_slices: Vec<&str> = vec![doc.raw_html.as_str()];
                for extra in &doc.extra_link_sources {
                    html_slices.push(extra.as_str());
                }
                for html_slice in html_slices {
                    let refs =
                        extract_html_references(html_slice, Some(inst_base), canvas_course_id);
                    for ext in refs.external_links {
                        let entry =
                            candidates
                                .entry(ext.normalized_url.clone())
                                .or_insert_with(|| ExternalUrlCandidate {
                                    resource_id_override: None,
                                    stored_original_url_override: None,
                                    launch_url_fallback: None,
                                    is_external_tool: false,
                                    original_url: ext.original_url.clone(),
                                    normalized_url: ext.normalized_url.clone(),
                                    anchor_text: ext.anchor_text.clone(),
                                    module_label: doc.module_label.clone(),
                                    references: Vec::new(),
                                    module_item_ids: Vec::new(),
                                });
                        if entry.anchor_text.is_none() && ext.anchor_text.is_some() {
                            entry.anchor_text = ext.anchor_text.clone();
                        }
                        entry.references.push((
                            doc.source_kind.clone(),
                            doc.source_id.clone(),
                            ext.anchor_text,
                        ));
                    }
                    // Also harvest embedded <iframe>/<embed>/<object>/LTI-retrieve links AND record
                    // detected external platforms in `course_external_tools` (`source = "iframe_embed"`).
                    for emb in refs.embedded_links {
                        if let Some(kind) = detect_external_platform_opt(
                            Some(&emb.original_url),
                            emb.anchor_text.as_deref(),
                            false,
                        ) {
                            let _ = self.record_iframe_external_tool(
                                course_id,
                                &emb.original_url,
                                emb.anchor_text.as_deref(),
                                kind,
                            );
                        }
                        let entry =
                            candidates
                                .entry(emb.normalized_url.clone())
                                .or_insert_with(|| ExternalUrlCandidate {
                                    resource_id_override: None,
                                    stored_original_url_override: None,
                                    launch_url_fallback: None,
                                    is_external_tool: false,
                                    original_url: emb.original_url.clone(),
                                    normalized_url: emb.normalized_url.clone(),
                                    anchor_text: emb.anchor_text.clone(),
                                    module_label: doc.module_label.clone(),
                                    references: Vec::new(),
                                    module_item_ids: Vec::new(),
                                });
                        if entry.anchor_text.is_none() && emb.anchor_text.is_some() {
                            entry.anchor_text = emb.anchor_text.clone();
                        }
                        entry.references.push((
                            doc.source_kind.clone(),
                            doc.source_id.clone(),
                            emb.anchor_text,
                        ));
                    }
                    // Also harvest plain-text URLs present inside resumed post replies (stored as Markdown).
                    if doc.source_kind == "post" && !doc.extra_link_sources.is_empty() {
                        for plain_url in extract_plain_urls(html_slice) {
                            if is_same_origin_url(&plain_url, inst_base) {
                                continue;
                            }
                            let norm = normalize_url(&plain_url)
                                .map(|u| u.to_string())
                                .unwrap_or_else(|_| plain_url.clone());
                            let entry = candidates.entry(norm.clone()).or_insert_with(|| {
                                ExternalUrlCandidate {
                                    resource_id_override: None,
                                    stored_original_url_override: None,
                                    launch_url_fallback: None,
                                    is_external_tool: false,
                                    original_url: plain_url.clone(),
                                    normalized_url: norm,
                                    anchor_text: None,
                                    module_label: doc.module_label.clone(),
                                    references: Vec::new(),
                                    module_item_ids: Vec::new(),
                                }
                            });
                            entry.references.push((
                                doc.source_kind.clone(),
                                doc.source_id.clone(),
                                None,
                            ));
                        }
                    }
                }
            }

            // 2. External links from student submission surfaces (`submitted_url`, `body_html`, `submission_comments`).
            for (local_aid, html_bodies, texts_and_urls) in &submission_link_sources {
                let mod_label = assignment_module_labels.get(local_aid).cloned();
                let aid_str = local_aid.to_string();
                for body_html in html_bodies {
                    let refs =
                        extract_html_references(body_html, Some(inst_base), canvas_course_id);
                    for ext in refs.external_links.into_iter().chain(refs.embedded_links) {
                        let entry =
                            candidates
                                .entry(ext.normalized_url.clone())
                                .or_insert_with(|| ExternalUrlCandidate {
                                    resource_id_override: None,
                                    stored_original_url_override: None,
                                    launch_url_fallback: None,
                                    is_external_tool: false,
                                    original_url: ext.original_url.clone(),
                                    normalized_url: ext.normalized_url.clone(),
                                    anchor_text: ext.anchor_text.clone(),
                                    module_label: mod_label.clone(),
                                    references: Vec::new(),
                                    module_item_ids: Vec::new(),
                                });
                        entry.references.push((
                            "assignment".to_string(),
                            aid_str.clone(),
                            ext.anchor_text,
                        ));
                    }
                }
                for raw_text in texts_and_urls {
                    // Check HTML anchors if comment text happens to contain HTML
                    let refs = extract_html_references(raw_text, Some(inst_base), canvas_course_id);
                    for ext in refs.external_links.into_iter().chain(refs.embedded_links) {
                        let entry =
                            candidates
                                .entry(ext.normalized_url.clone())
                                .or_insert_with(|| ExternalUrlCandidate {
                                    resource_id_override: None,
                                    stored_original_url_override: None,
                                    launch_url_fallback: None,
                                    is_external_tool: false,
                                    original_url: ext.original_url.clone(),
                                    normalized_url: ext.normalized_url.clone(),
                                    anchor_text: ext.anchor_text.clone(),
                                    module_label: mod_label.clone(),
                                    references: Vec::new(),
                                    module_item_ids: Vec::new(),
                                });
                        entry.references.push((
                            "assignment".to_string(),
                            aid_str.clone(),
                            ext.anchor_text,
                        ));
                    }
                    // Also extract plain-text URLs (e.g. `submitted_url`, TA S3 log URL, Drive link in comment)
                    for plain_url in extract_plain_urls(raw_text) {
                        if is_same_origin_url(&plain_url, inst_base) {
                            continue;
                        }
                        let norm = normalize_url(&plain_url)
                            .map(|u| u.to_string())
                            .unwrap_or_else(|_| plain_url.clone());
                        let entry = candidates.entry(norm.clone()).or_insert_with(|| {
                            ExternalUrlCandidate {
                                resource_id_override: None,
                                stored_original_url_override: None,
                                launch_url_fallback: None,
                                is_external_tool: false,
                                original_url: plain_url.clone(),
                                normalized_url: norm,
                                anchor_text: None,
                                module_label: mod_label.clone(),
                                references: Vec::new(),
                                module_item_ids: Vec::new(),
                            }
                        });
                        entry
                            .references
                            .push(("assignment".to_string(), aid_str.clone(), None));
                    }
                }
            }

            // 3. External URLs / Tools directly attached to Modules.
            // Disambiguate `ExternalTool` items by `(module_item_id, external_url)` so two distinct
            // LTI items sharing a generic launch URL (e.g. HBSP `/lti/links/content-launch`) NEVER
            // collide into a single `linked_resources` row!
            let mut ext_tool_url_counts: HashMap<String, usize> = HashMap::new();
            for m in &module_external_urls {
                if m.item_type == "ExternalTool" {
                    let effective = decode_canvas_lti_retrieve_url(&m.external_url)
                        .unwrap_or_else(|| m.external_url.clone());
                    let norm = normalize_url(&effective)
                        .map(|u| u.to_string())
                        .unwrap_or_else(|_| effective.trim().to_string());
                    *ext_tool_url_counts.entry(norm).or_insert(0) += 1;
                }
            }

            for m in &module_external_urls {
                let effective_url = decode_canvas_lti_retrieve_url(&m.external_url)
                    .unwrap_or_else(|| m.external_url.clone());
                let norm = normalize_url(&effective_url)
                    .map(|u| u.to_string())
                    .unwrap_or_else(|_| effective_url.trim().to_string());
                let is_ext_tool = m.item_type == "ExternalTool";

                let (map_key, resource_id_override, stored_original_url_override) = if is_ext_tool {
                    let disamb_key = format!("{norm}#module_item={}", m.item_id);
                    let rid = compute_resource_id(course_id, &disamb_key);
                    let needs_url_disamb = ext_tool_url_counts.get(&norm).copied().unwrap_or(0) > 1
                        || candidates.contains_key(&norm);
                    let stored_orig = if needs_url_disamb {
                        Some(format!(
                            "{}#module_item={}",
                            effective_url.split('#').next().unwrap_or(&effective_url),
                            m.item_id
                        ))
                    } else {
                        None
                    };
                    (
                        format!("external_tool:{}:{norm}", m.item_id),
                        Some(rid),
                        stored_orig,
                    )
                } else {
                    (norm.clone(), None, None)
                };

                let entry = candidates
                    .entry(map_key)
                    .or_insert_with(|| ExternalUrlCandidate {
                        resource_id_override,
                        stored_original_url_override,
                        launch_url_fallback: m
                            .html_url
                            .clone()
                            .or_else(|| m.sessionless_launch_url.clone()),
                        is_external_tool: is_ext_tool,
                        original_url: effective_url.clone(),
                        normalized_url: norm,
                        anchor_text: Some(m.title.clone()),
                        module_label: m.module_label.clone(),
                        references: Vec::new(),
                        module_item_ids: Vec::new(),
                    });
                entry.references.push((
                    "module_item".to_string(),
                    m.item_id.to_string(),
                    Some(m.title.clone()),
                ));
                entry.module_item_ids.push(m.item_id);
            }

            let candidate_list: Vec<ExternalUrlCandidate> = candidates.into_values().collect();
            let seen_depth1_urls: HashSet<String> = candidate_list
                .iter()
                .map(|c| c.normalized_url.clone())
                .collect();
            let total_ext = candidate_list.len();
            let harvest_course_site_pdfs =
                harvester_cfg.harvest_course_site_pdfs && harvester_cfg.harvest_external_pdfs;

            struct CourseSiteHop2Candidate {
                original_url: String,
                normalized_url: String,
                anchor_text: Option<String>,
                module_label: Option<String>,
                references: Vec<(String, String, Option<String>)>,
            }

            let mut hop2_candidates_raw: Vec<CourseSiteHop2Candidate> = Vec::new();

            if total_ext > 0 {
                let storage = self.storage.clone();
                let vault = self.vault.clone();
                let cancel_token = control.cancel_token.clone();
                let pause_rx = control.pause_rx.clone();
                let inst_base_owned = inst_base.to_string();
                let course_rec_clone = course_record.clone();

                let mut stream = stream::iter(candidate_list.into_iter().map(|cand| {
                    let harvester = harvester.clone();
                    let storage = storage.clone();
                    let vault = vault.clone();
                    let inst_base = inst_base_owned.clone();
                    let course_rec = course_rec_clone.clone();
                    let mut task_control = SyncControl {
                        cancel_token: cancel_token.clone(),
                        pause_rx: pause_rx.clone(),
                    };

                    async move {
                        task_control.check_pause_and_cancel().await?;

                        let is_course_site_source = cand
                            .references
                            .iter()
                            .any(|(src_kind, _, _)| src_kind == "syllabus" || src_kind == "page");
                        let course_site_refs: Vec<(String, String)> = cand
                            .references
                            .iter()
                            .filter(|(src_kind, _, _)| src_kind == "syllabus" || src_kind == "page")
                            .map(|(k, id, _)| (k.clone(), id.clone()))
                            .collect();

                        let resource_id = cand.resource_id_override.clone().unwrap_or_else(|| {
                            compute_resource_id(course_id, &cand.normalized_url)
                        });

                        // Incremental skip if already downloaded / archived / manually attached on disk,
                        // OR already classified as a non-downloadable bookmark (external platform, video
                        // embed, auth/paywall, too large, or recently checked unreachable within 24h).
                        if !force_full {
                            if let Some(existing) = storage.get_linked_resource(&resource_id)? {
                                let preserved_local = matches!(
                                    existing.status,
                                    LinkedResourceStatus::Downloaded
                                        | LinkedResourceStatus::Archived
                                        | LinkedResourceStatus::ManualAttached
                                ) && existing
                                    .local_path
                                    .as_deref()
                                    .map(|p| vault.file_exists(p))
                                    .unwrap_or(false);
                                let preserved_bookmark = matches!(
                                    existing.status,
                                    LinkedResourceStatus::ExternalPlatform
                                        | LinkedResourceStatus::StreamingEmbed
                                        | LinkedResourceStatus::AuthRequired
                                        | LinkedResourceStatus::Paywalled
                                        | LinkedResourceStatus::TooLarge
                                ) || (existing.status
                                    == LinkedResourceStatus::Unreachable
                                    && is_recently_fetched_within_hours(
                                        existing.fetched_at.as_deref(),
                                        24,
                                    ));
                                if preserved_local || preserved_bookmark {
                                    for (src_kind, src_id, label) in &cand.references {
                                        storage.upsert_content_reference(
                                            &ContentReferenceRecord {
                                                course_id,
                                                source_kind: src_kind.clone(),
                                                source_id: src_id.clone(),
                                                target_kind: "linked_resource".to_string(),
                                                target_id: resource_id.clone(),
                                                link_label: label.clone(),
                                            },
                                        )?;
                                    }
                                    for mid in &cand.module_item_ids {
                                        storage.update_module_item_linked_resource(
                                            *mid,
                                            &resource_id,
                                        )?;
                                    }

                                    let mut hop2 = Vec::new();
                                    if harvest_course_site_pdfs
                                        && is_course_site_source
                                        && existing.tier == LinkedResourceTier::WebArticle
                                        && existing.status == LinkedResourceStatus::Archived
                                    {
                                        if let (Some(final_url), Some(snap_path)) = (
                                            existing.final_url.as_deref(),
                                            existing.snapshot_path.as_deref(),
                                        ) {
                                            if let (Ok(parsed_url), Ok(snap_bytes)) = (
                                                url::Url::parse(final_url),
                                                vault.read_bytes(snap_path),
                                            ) {
                                                let snap_html =
                                                    String::from_utf8_lossy(&snap_bytes);
                                                for link in extract_same_prefix_document_links(
                                                    &snap_html,
                                                    &parsed_url,
                                                    DEFAULT_COURSE_SITE_MAX_LINKS,
                                                ) {
                                                    let refs = course_site_refs
                                                        .iter()
                                                        .map(|(k, id)| {
                                                            (
                                                                k.clone(),
                                                                id.clone(),
                                                                link.anchor_text.clone(),
                                                            )
                                                        })
                                                        .collect();
                                                    hop2.push(CourseSiteHop2Candidate {
                                                        original_url: link.original_url,
                                                        normalized_url: link.normalized_url,
                                                        anchor_text: link.anchor_text,
                                                        module_label: cand.module_label.clone(),
                                                        references: refs,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                    return Ok::<
                                        (
                                            Option<HarvestedCounterDelta>,
                                            Vec<CourseSiteHop2Candidate>,
                                        ),
                                        LockerError,
                                    >((None, hop2));
                                }
                            }
                        }

                        let now = chrono::Utc::now().to_rfc3339();
                        let ctx = base_vault_ctx(&course_rec, cand.module_label.clone());
                        let effective_rid = resource_id.clone();
                        let stored_original_url = cand
                            .stored_original_url_override
                            .clone()
                            .unwrap_or_else(|| cand.original_url.clone());

                        // Short-circuit known LTI external platform tools (HBSP, Gradescope, Ed,
                        // Piazza, Courseware, New Quizzes, Video streams) so we NEVER issue
                        // unauthenticated HTTP GETs against LTI launch endpoints!
                        if cand.is_external_tool {
                            if let Some(kind) =
                                detect_external_platform_opt(Some(&cand.original_url), None, false)
                            {
                                if !matches!(
                                    kind,
                                    ExternalPlatformKind::GoogleDrive
                                        | ExternalPlatformKind::Github
                                        | ExternalPlatformKind::Other
                                ) {
                                    let status = if kind == ExternalPlatformKind::VideoStream {
                                        LinkedResourceStatus::StreamingEmbed
                                    } else {
                                        LinkedResourceStatus::ExternalPlatform
                                    };
                                    let rec = LinkedResourceRecord {
                                        id: effective_rid.clone(),
                                        course_id,
                                        original_url: stored_original_url,
                                        final_url: cand
                                            .launch_url_fallback
                                            .clone()
                                            .or_else(|| Some(cand.original_url.clone())),
                                        title: cand
                                            .anchor_text
                                            .clone()
                                            .or_else(|| Some("External Tool".to_string())),
                                        anchor_text: cand.anchor_text.clone(),
                                        tier: LinkedResourceTier::Bookmark,
                                        status,
                                        content_type: None,
                                        size_bytes: None,
                                        local_path: None,
                                        snapshot_path: None,
                                        reading_time_min: None,
                                        http_status: None,
                                        error_message: Some(
                                            "External tool — open in Canvas to launch".to_string(),
                                        ),
                                        fetched_at: Some(now),
                                    };
                                    storage.upsert_linked_resource(&rec)?;
                                    for (src_kind, src_id, label) in &cand.references {
                                        storage.upsert_content_reference(
                                            &ContentReferenceRecord {
                                                course_id,
                                                source_kind: src_kind.clone(),
                                                source_id: src_id.clone(),
                                                target_kind: "linked_resource".to_string(),
                                                target_id: effective_rid.clone(),
                                                link_label: label.clone(),
                                            },
                                        )?;
                                    }
                                    for mid in &cand.module_item_ids {
                                        storage.update_module_item_linked_resource(
                                            *mid,
                                            &effective_rid,
                                        )?;
                                    }
                                    return Ok::<
                                        (
                                            Option<HarvestedCounterDelta>,
                                            Vec<CourseSiteHop2Candidate>,
                                        ),
                                        LockerError,
                                    >((
                                        Some(HarvestedCounterDelta::BookmarkSaved),
                                        Vec::new(),
                                    ));
                                }
                            }
                        }

                        let outcome = harvester
                            .harvest_url(HarvestRequest {
                                course_id,
                                original_url: cand.original_url.clone(),
                                anchor_text: cand.anchor_text.clone(),
                                institution_base_url: Some(inst_base),
                            })
                            .await;

                        let mut hop2_found: Vec<CourseSiteHop2Candidate> = Vec::new();

                        let (record_opt, delta) = match outcome {
                            HarvestOutcome::IgnoredScheme { .. } => (None, None),
                            HarvestOutcome::CanvasInternal { .. } => {
                                // Do not silently discard Canvas-hosted `ExternalTool` module items!
                                if cand.is_external_tool {
                                    let rec = LinkedResourceRecord {
                                        id: effective_rid,
                                        course_id,
                                        original_url: stored_original_url,
                                        final_url: cand
                                            .launch_url_fallback
                                            .clone()
                                            .or_else(|| Some(cand.original_url.clone())),
                                        title: cand
                                            .anchor_text
                                            .clone()
                                            .or_else(|| Some("External Tool".to_string())),
                                        anchor_text: cand.anchor_text.clone(),
                                        tier: LinkedResourceTier::Bookmark,
                                        status: LinkedResourceStatus::ExternalPlatform,
                                        content_type: None,
                                        size_bytes: None,
                                        local_path: None,
                                        snapshot_path: None,
                                        reading_time_min: None,
                                        http_status: None,
                                        error_message: Some(
                                            "External tool — open in Canvas to launch".to_string(),
                                        ),
                                        fetched_at: Some(now),
                                    };
                                    (Some(rec), Some(HarvestedCounterDelta::BookmarkSaved))
                                } else {
                                    (None, None)
                                }
                            }
                            HarvestOutcome::DownloadedFile {
                                resource_id: _,
                                original_url: _,
                                final_url,
                                title,
                                filename,
                                content_type,
                                size_bytes,
                                http_status,
                                bytes,
                                ..
                            } => {
                                let rel_path = vault.resolve_path(
                                    &ctx,
                                    VaultItemKind::HarvestedFile {
                                        resource_id: effective_rid.clone(),
                                        filename,
                                    },
                                );
                                let written = vault.write_bytes(&rel_path, &bytes)?;
                                let rec = LinkedResourceRecord {
                                    id: effective_rid,
                                    course_id,
                                    original_url: stored_original_url,
                                    final_url: Some(final_url),
                                    title: Some(title),
                                    anchor_text: cand.anchor_text.clone(),
                                    tier: LinkedResourceTier::ExternalFile,
                                    status: LinkedResourceStatus::Downloaded,
                                    content_type: Some(content_type),
                                    size_bytes: Some(size_bytes),
                                    local_path: Some(written.relative_path),
                                    snapshot_path: None,
                                    reading_time_min: None,
                                    http_status: Some(http_status),
                                    error_message: None,
                                    fetched_at: Some(now),
                                };
                                (Some(rec), Some(HarvestedCounterDelta::FileDownloaded))
                            }
                            HarvestOutcome::ArchivedArticle {
                                resource_id: _,
                                original_url: _,
                                final_url,
                                title,
                                markdown,
                                snapshot_html,
                                reading_time_min,
                                http_status,
                                blobs,
                                ..
                            } => {
                                for blob in blobs {
                                    let _ = vault.write_bytes(&blob.relative_path, &blob.bytes);
                                }
                                let md_rel = vault.resolve_path(
                                    &ctx,
                                    VaultItemKind::HarvestedArticleMd {
                                        resource_id: effective_rid.clone(),
                                        title: title.clone(),
                                    },
                                );
                                let snap_rel = vault.resolve_path(
                                    &ctx,
                                    VaultItemKind::ArticleSnapshot {
                                        resource_id: effective_rid.clone(),
                                    },
                                );
                                let written_md = vault.write_bytes(&md_rel, markdown.as_bytes())?;
                                let written_snap =
                                    vault.write_bytes(&snap_rel, snapshot_html.as_bytes())?;
                                if save_html_on_disk {
                                    let mirror_rel = vault.resolve_path(
                                        &ctx,
                                        VaultItemKind::HarvestedArticleHtmlMirror {
                                            resource_id: effective_rid.clone(),
                                            title: title.clone(),
                                        },
                                    );
                                    let _ =
                                        vault.write_bytes(&mirror_rel, snapshot_html.as_bytes());
                                }
                                // Bounded 2-hop same-prefix document harvesting for external course websites
                                // linked from a Syllabus or Page/Front-Page.
                                if harvest_course_site_pdfs && is_course_site_source {
                                    if let Ok(parsed_final_url) = url::Url::parse(&final_url) {
                                        for link in extract_same_prefix_document_links(
                                            &snapshot_html,
                                            &parsed_final_url,
                                            DEFAULT_COURSE_SITE_MAX_LINKS,
                                        ) {
                                            let refs = course_site_refs
                                                .iter()
                                                .map(|(k, id)| {
                                                    (
                                                        k.clone(),
                                                        id.clone(),
                                                        link.anchor_text.clone(),
                                                    )
                                                })
                                                .collect();
                                            hop2_found.push(CourseSiteHop2Candidate {
                                                original_url: link.original_url,
                                                normalized_url: link.normalized_url,
                                                anchor_text: link.anchor_text,
                                                module_label: cand.module_label.clone(),
                                                references: refs,
                                            });
                                        }
                                    }
                                }
                                let rec = LinkedResourceRecord {
                                    id: effective_rid,
                                    course_id,
                                    original_url: stored_original_url,
                                    final_url: Some(final_url),
                                    title: Some(title),
                                    anchor_text: cand.anchor_text.clone(),
                                    tier: LinkedResourceTier::WebArticle,
                                    status: LinkedResourceStatus::Archived,
                                    content_type: Some("text/markdown".to_string()),
                                    size_bytes: Some(written_md.size_bytes as i64),
                                    local_path: Some(written_md.relative_path),
                                    snapshot_path: Some(written_snap.relative_path),
                                    reading_time_min: Some(reading_time_min),
                                    http_status: Some(http_status),
                                    error_message: None,
                                    fetched_at: Some(now),
                                };
                                (Some(rec), Some(HarvestedCounterDelta::ArticleArchived))
                            }
                            HarvestOutcome::Bookmark {
                                resource_id: _,
                                original_url: _,
                                final_url,
                                title,
                                status,
                                http_status,
                                error_message,
                            } => {
                                // Reclassify non-video external platforms (Gradescope, Piazza, Ed, HBSP,
                                // Courseware, etc.) from `StreamingEmbed` to `ExternalPlatform` so they
                                // never display as "Video / Stream"!
                                let detected = detect_external_platform_opt(
                                    final_url.as_deref().or(Some(&cand.original_url)),
                                    cand.anchor_text.as_deref().or(Some(&title)),
                                    false,
                                );
                                let refined_status = match (status, detected) {
                                    (LinkedResourceStatus::StreamingEmbed, Some(kind))
                                        if kind != ExternalPlatformKind::VideoStream =>
                                    {
                                        LinkedResourceStatus::ExternalPlatform
                                    }
                                    (
                                        LinkedResourceStatus::AuthRequired
                                        | LinkedResourceStatus::Unreachable,
                                        _,
                                    ) if cand.is_external_tool => {
                                        LinkedResourceStatus::ExternalPlatform
                                    }
                                    (other, _) => other,
                                };
                                let resolved_title = if cand.is_external_tool {
                                    cand.anchor_text.clone().unwrap_or(title)
                                } else {
                                    title
                                };
                                let rec = LinkedResourceRecord {
                                    id: effective_rid,
                                    course_id,
                                    original_url: stored_original_url,
                                    final_url: final_url
                                        .or_else(|| cand.launch_url_fallback.clone()),
                                    title: Some(resolved_title),
                                    anchor_text: cand.anchor_text.clone(),
                                    tier: LinkedResourceTier::Bookmark,
                                    status: refined_status,
                                    content_type: None,
                                    size_bytes: None,
                                    local_path: None,
                                    snapshot_path: None,
                                    reading_time_min: None,
                                    http_status,
                                    error_message,
                                    fetched_at: Some(now),
                                };
                                (Some(rec), Some(HarvestedCounterDelta::BookmarkSaved))
                            }
                        };

                        if let Some(rec) = record_opt {
                            let rid = rec.id.clone();
                            storage.upsert_linked_resource(&rec)?;
                            for (src_kind, src_id, label) in &cand.references {
                                storage.upsert_content_reference(&ContentReferenceRecord {
                                    course_id,
                                    source_kind: src_kind.clone(),
                                    source_id: src_id.clone(),
                                    target_kind: "linked_resource".to_string(),
                                    target_id: rid.clone(),
                                    link_label: label.clone(),
                                })?;
                            }
                            for mid in &cand.module_item_ids {
                                storage.update_module_item_linked_resource(*mid, &rid)?;
                            }
                        }

                        Ok((delta, hop2_found))
                    }
                }))
                .buffer_unordered(HARVESTER_CONCURRENCY);

                let mut done_ext = 0usize;
                while let Some(res) = stream.next().await {
                    done_ext += 1;
                    match res {
                        Ok((delta, hop2)) => {
                            hop2_candidates_raw.extend(hop2);
                            match delta {
                                Some(HarvestedCounterDelta::FileDownloaded) => {
                                    files_downloaded += 1;
                                    progress.on_file_downloaded(course_id);
                                }
                                Some(HarvestedCounterDelta::ArticleArchived) => {
                                    articles_archived += 1;
                                    progress.on_article_archived(course_id);
                                }
                                Some(HarvestedCounterDelta::BookmarkSaved) => {
                                    bookmarks_saved += 1;
                                    progress.on_bookmark_saved(course_id);
                                }
                                None => {}
                            }
                        }
                        Err(err @ LockerError::Cancelled { .. }) => return Err(err),
                        Err(err) => {
                            warnings_count += 1;
                            self.emit_warning(
                                run_id,
                                account_id.as_deref(),
                                course_id,
                                SyncStage::Harvester,
                                format!("External link harvest warning: {err}"),
                                progress,
                            );
                        }
                    }

                    progress.on_stage_progress(
                        course_id,
                        &course_name,
                        SyncStage::Harvester,
                        format!("Harvested {done_ext}/{total_ext} external links"),
                        Some(done_ext as f32 / total_ext as f32),
                    );
                }

                // Bounded 2-hop pass: harvest same-prefix course-site PDFs/documents discovered on
                // archived Syllabus / Page external course websites (strictly depth 2; no 3rd hop).
                if harvest_course_site_pdfs && !hop2_candidates_raw.is_empty() {
                    let mut dedup_hop2: HashMap<String, CourseSiteHop2Candidate> = HashMap::new();
                    for cand in hop2_candidates_raw {
                        if seen_depth1_urls.contains(&cand.normalized_url) {
                            continue;
                        }
                        let entry = dedup_hop2
                            .entry(cand.normalized_url.clone())
                            .or_insert_with(|| CourseSiteHop2Candidate {
                                original_url: cand.original_url.clone(),
                                normalized_url: cand.normalized_url.clone(),
                                anchor_text: cand.anchor_text.clone(),
                                module_label: cand.module_label.clone(),
                                references: Vec::new(),
                            });
                        if entry.anchor_text.is_none() && cand.anchor_text.is_some() {
                            entry.anchor_text = cand.anchor_text.clone();
                        }
                        entry.references.extend(cand.references);
                    }

                    let hop2_list: Vec<CourseSiteHop2Candidate> =
                        dedup_hop2.into_values().collect();
                    let total_hop2 = hop2_list.len();
                    if total_hop2 > 0 {
                        let mut hop2_stream = stream::iter(hop2_list.into_iter().map(|cand| {
                            let harvester = harvester.clone();
                            let storage = storage.clone();
                            let vault = vault.clone();
                            let inst_base = inst_base_owned.clone();
                            let course_rec = course_rec_clone.clone();
                            let mut task_control = SyncControl {
                                cancel_token: cancel_token.clone(),
                                pause_rx: pause_rx.clone(),
                            };

                            async move {
                                task_control.check_pause_and_cancel().await?;

                                let resource_id =
                                    compute_resource_id(course_id, &cand.normalized_url);

                                if !force_full {
                                    if let Some(existing) =
                                        storage.get_linked_resource(&resource_id)?
                                    {
                                        let preserved_local = matches!(
                                            existing.status,
                                            LinkedResourceStatus::Downloaded
                                                | LinkedResourceStatus::ManualAttached
                                        ) && existing
                                            .local_path
                                            .as_deref()
                                            .map(|p| vault.file_exists(p))
                                            .unwrap_or(false);
                                        let preserved_bookmark = matches!(
                                            existing.status,
                                            LinkedResourceStatus::ExternalPlatform
                                                | LinkedResourceStatus::StreamingEmbed
                                                | LinkedResourceStatus::AuthRequired
                                                | LinkedResourceStatus::Paywalled
                                                | LinkedResourceStatus::TooLarge
                                        ) || (existing.status
                                            == LinkedResourceStatus::Unreachable
                                            && is_recently_fetched_within_hours(
                                                existing.fetched_at.as_deref(),
                                                24,
                                            ));
                                        if preserved_local || preserved_bookmark {
                                            for (src_kind, src_id, label) in &cand.references {
                                                storage.upsert_content_reference(
                                                    &ContentReferenceRecord {
                                                        course_id,
                                                        source_kind: src_kind.clone(),
                                                        source_id: src_id.clone(),
                                                        target_kind: "linked_resource".to_string(),
                                                        target_id: resource_id.clone(),
                                                        link_label: label.clone(),
                                                    },
                                                )?;
                                            }
                                            return Ok::<Option<HarvestedCounterDelta>, LockerError>(
                                                None,
                                            );
                                        }
                                    }
                                }

                                let now = chrono::Utc::now().to_rfc3339();
                                let ctx = base_vault_ctx(&course_rec, cand.module_label.clone());
                                let outcome = harvester
                                    .harvest_url(HarvestRequest {
                                        course_id,
                                        original_url: cand.original_url.clone(),
                                        anchor_text: cand.anchor_text.clone(),
                                        institution_base_url: Some(inst_base),
                                    })
                                    .await;

                                let (record_opt, delta) = match outcome {
                                    HarvestOutcome::DownloadedFile {
                                        resource_id: _,
                                        original_url: _,
                                        final_url,
                                        title,
                                        filename,
                                        content_type,
                                        size_bytes,
                                        http_status,
                                        bytes,
                                        ..
                                    } => {
                                        let rel_path = vault.resolve_path(
                                            &ctx,
                                            VaultItemKind::HarvestedFile {
                                                resource_id: resource_id.clone(),
                                                filename,
                                            },
                                        );
                                        let written = vault.write_bytes(&rel_path, &bytes)?;
                                        let rec = LinkedResourceRecord {
                                            id: resource_id.clone(),
                                            course_id,
                                            original_url: cand.original_url.clone(),
                                            final_url: Some(final_url),
                                            title: Some(title),
                                            anchor_text: cand.anchor_text.clone(),
                                            tier: LinkedResourceTier::ExternalFile,
                                            status: LinkedResourceStatus::Downloaded,
                                            content_type: Some(content_type),
                                            size_bytes: Some(size_bytes),
                                            local_path: Some(written.relative_path),
                                            snapshot_path: None,
                                            reading_time_min: None,
                                            http_status: Some(http_status),
                                            error_message: None,
                                            fetched_at: Some(now),
                                        };
                                        (Some(rec), Some(HarvestedCounterDelta::FileDownloaded))
                                    }
                                    HarvestOutcome::Bookmark {
                                        resource_id: _,
                                        original_url: _,
                                        final_url,
                                        title,
                                        status,
                                        http_status,
                                        error_message,
                                    } => {
                                        let rec = LinkedResourceRecord {
                                            id: resource_id.clone(),
                                            course_id,
                                            original_url: cand.original_url.clone(),
                                            final_url,
                                            title: Some(title),
                                            anchor_text: cand.anchor_text.clone(),
                                            tier: LinkedResourceTier::Bookmark,
                                            status,
                                            content_type: None,
                                            size_bytes: None,
                                            local_path: None,
                                            snapshot_path: None,
                                            reading_time_min: None,
                                            http_status,
                                            error_message,
                                            fetched_at: Some(now),
                                        };
                                        (Some(rec), Some(HarvestedCounterDelta::BookmarkSaved))
                                    }
                                    // 2-hop pass only harvests documents (never recurses on HTML).
                                    HarvestOutcome::ArchivedArticle { .. }
                                    | HarvestOutcome::CanvasInternal { .. }
                                    | HarvestOutcome::IgnoredScheme { .. } => (None, None),
                                };

                                if let Some(rec) = record_opt {
                                    let rid = rec.id.clone();
                                    storage.upsert_linked_resource(&rec)?;
                                    for (src_kind, src_id, label) in &cand.references {
                                        storage.upsert_content_reference(
                                            &ContentReferenceRecord {
                                                course_id,
                                                source_kind: src_kind.clone(),
                                                source_id: src_id.clone(),
                                                target_kind: "linked_resource".to_string(),
                                                target_id: rid.clone(),
                                                link_label: label.clone(),
                                            },
                                        )?;
                                    }
                                }

                                Ok(delta)
                            }
                        }))
                        .buffer_unordered(HARVESTER_CONCURRENCY);

                        let mut done_hop2 = 0usize;
                        while let Some(res) = hop2_stream.next().await {
                            done_hop2 += 1;
                            match res {
                                Ok(Some(HarvestedCounterDelta::FileDownloaded)) => {
                                    files_downloaded += 1;
                                    progress.on_file_downloaded(course_id);
                                }
                                Ok(Some(HarvestedCounterDelta::BookmarkSaved)) => {
                                    bookmarks_saved += 1;
                                    progress.on_bookmark_saved(course_id);
                                }
                                Ok(Some(HarvestedCounterDelta::ArticleArchived)) | Ok(None) => {}
                                Err(err @ LockerError::Cancelled { .. }) => return Err(err),
                                Err(err) => {
                                    warnings_count += 1;
                                    self.emit_warning(
                                        run_id,
                                        account_id.as_deref(),
                                        course_id,
                                        SyncStage::Harvester,
                                        format!("Course-site 2-hop harvest warning: {err}"),
                                        progress,
                                    );
                                }
                            }
                            progress.on_stage_progress(
                                course_id,
                                &course_name,
                                SyncStage::Harvester,
                                format!(
                                    "Harvested {done_hop2}/{total_hop2} course website documents"
                                ),
                                Some(done_hop2 as f32 / total_hop2 as f32),
                            );
                        }
                    }
                }
            }

            self.record_checkpoint(course_id, SyncStage::Harvester)?;
        }

        // --------------------------------------------------------------------
        // Stage 11: Link Rewriting & Search Indexing
        // --------------------------------------------------------------------
        if !completed_stages.contains(&SyncStage::Index) {
            control.check_pause_and_cancel().await?;
            progress.on_stage_progress(
                course_id,
                &course_name,
                SyncStage::Index,
                "Rewriting local links and indexing full-text search…".to_string(),
                None,
            );

            let inst_base = source.institution_base_url();

            // 11a. Rewrite Markdown files + HTML snapshots for all collected course HTML docs.
            if !collected_docs.is_empty() {
                let rewrite_map = self.build_course_rewrite_map(course_id, canvas_course_id)?;
                let submissions_by_assignment: HashMap<i64, SubmissionRecord> = self
                    .storage
                    .list_course_submissions(course_id)?
                    .into_iter()
                    .map(|s| (s.assignment_id, s))
                    .collect();

                for doc in &collected_docs {
                    control.check_pause_and_cancel().await?;
                    self.rewrite_collected_doc(
                        course_id,
                        canvas_course_id,
                        &course_record,
                        doc,
                        inst_base,
                        &rewrite_map,
                        &submissions_by_assignment,
                    )?;
                }
            }

            // Also update Feedback.md files with relative links to downloaded submission attachments.
            if force_full || !previously_synced || submissions_changed || files_downloaded > 0 {
                self.refresh_submission_feedback_files(course_id, &course_record)?;
            }

            // 11b. Index course artifacts into FTS5 via `SearchIndexer`.
            // Skip redundant Markdown/PDF text extraction on incremental syncs when nothing changed.
            let full_text_reindex = force_full
                || !previously_synced
                || items_changed > 0
                || files_downloaded > 0
                || articles_archived > 0
                || submissions_changed;
            self.index_course_content(
                course_id,
                &course_record,
                &course_label,
                full_text_reindex,
                force_full,
                control,
            )
            .await?;

            self.record_checkpoint(course_id, SyncStage::Index)?;
        }

        // Automatic two-way external platform reconciliation (auto-match unmatched external course
        // links, backfill course_id + assignment_id on standalone submissions, relocate files into
        // My Submission/<Platform>/, and refresh FTS5). Non-fatal on warning/error!
        match self
            .storage
            .reconcile_external_links_for_course(&self.vault.vault_root(), course_id)
        {
            Ok(reconcile_warnings) => {
                for msg in reconcile_warnings {
                    warnings_count += 1;
                    self.emit_warning(
                        run_id,
                        account_id.as_deref(),
                        course_id,
                        SyncStage::Index,
                        msg,
                        progress,
                    );
                }
            }
            Err(err) => {
                warnings_count += 1;
                self.emit_warning(
                    run_id,
                    account_id.as_deref(),
                    course_id,
                    SyncStage::Index,
                    format!("External platform reconciliation warning: {err}"),
                    progress,
                );
            }
        }

        // Clear per-course checkpoints once all 11 stages succeed so subsequent sync runs
        // perform item-level incremental updates instead of skipping stage discovery.
        self.storage.clear_course_checkpoints(course_id)?;

        let final_status = if hard_item_failures > 0 {
            CourseSyncStatus::Partial
        } else {
            CourseSyncStatus::Synced
        };
        let finished_at = chrono::Utc::now().to_rfc3339();
        self.storage
            .update_course_sync_status(course_id, final_status, Some(&finished_at))?;
        progress.on_course_status(course_id, final_status, Some(finished_at.clone()));
        self.events.emit_course_updated(SyncCourseUpdatedEvent {
            course_id,
            account_id: account_id.clone(),
            sync_status: final_status,
            last_synced_at: Some(finished_at),
        });

        Ok(CourseSyncOutcome {
            course_id,
            status: final_status,
            warnings_count,
            files_downloaded,
            articles_archived,
            bookmarks_saved,
            items_changed,
            not_modified_stages,
        })
    }

    fn effective_harvester_config(
        &self,
        settings: &VaultSettings,
        options: &SyncOptions,
    ) -> HarvesterConfig {
        let mut cfg = self.harvester_base_config.clone();
        cfg.harvest_external_pdfs = options
            .harvest_external_pdfs
            .unwrap_or(settings.harvest_external_pdfs);
        cfg.harvest_web_articles = options
            .harvest_web_articles
            .unwrap_or(settings.harvest_web_articles);
        cfg.harvest_course_site_pdfs = options
            .harvest_course_site_pdfs
            .unwrap_or(settings.harvest_course_site_pdfs);
        cfg.max_external_file_mb = options
            .max_external_file_mb
            .unwrap_or(settings.max_external_file_mb);
        cfg.save_html_on_disk = options
            .save_html_on_disk
            .unwrap_or(settings.save_html_on_disk);
        cfg
    }

    fn record_checkpoint(&self, course_id: i64, stage: SyncStage) -> LockerResult<()> {
        let now = chrono::Utc::now().to_rfc3339();
        self.storage.record_stage_checkpoint(course_id, stage, &now)
    }

    fn emit_warning(
        &self,
        run_id: &str,
        account_id: Option<&str>,
        course_id: i64,
        stage: SyncStage,
        message: String,
        progress: &dyn CourseProgressCallback,
    ) {
        progress.on_warning(course_id, stage, message.clone());
        self.events.emit_warning(SyncWarningEvent {
            run_id: run_id.to_string(),
            account_id: account_id.map(str::to_string),
            course_id: Some(course_id),
            stage,
            message,
        });
    }

    fn upsert_file_preserving_local(
        &self,
        course_id: i64,
        local_file_id: i64,
        meta: &CanvasFileData,
        folder_path: Option<String>,
        discovered_via: &str,
        force_full: bool,
    ) -> LockerResult<()> {
        let existing = self.storage.get_file_state(local_file_id)?;
        let (local_path, sha256, download_status, extracted_text_indexed) =
            if let Some(ex) = existing {
                let unchanged = !force_full
                    && ex.download_status == "downloaded"
                    && ex.canvas_updated_at == meta.updated_at
                    && (meta.size_bytes == 0 || ex.size_bytes == meta.size_bytes)
                    && ex
                        .local_path
                        .as_deref()
                        .map(|p| self.vault.file_exists(p))
                        .unwrap_or(false);
                if unchanged {
                    (
                        ex.local_path,
                        ex.sha256,
                        "downloaded".to_string(),
                        ex.extracted_text_indexed,
                    )
                } else {
                    (ex.local_path, None, "pending".to_string(), false)
                }
            } else {
                (None, None, "pending".to_string(), false)
            };

        let rec = FileRecord {
            id: local_file_id,
            course_id,
            folder_path,
            display_name: meta.display_name.clone(),
            filename: meta.filename.clone(),
            content_type: meta.content_type.clone(),
            size_bytes: meta.size_bytes,
            source_url: meta.url.clone(),
            canvas_updated_at: meta.updated_at.clone(),
            discovered_via: discovered_via.to_string(),
            local_path,
            sha256,
            download_status,
            error_message: None,
            extracted_text_indexed,
        };
        self.storage.upsert_file_with_canvas_id(&rec, meta.id)
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_submission(
        &self,
        course_id: i64,
        local_assignment_id: i64,
        course_record: &CourseSyncRecord,
        ctx: &VaultPathContext,
        assignment: &CanvasAssignmentData,
        sub: &CanvasSubmissionData,
        institution_base_url: &str,
        force_full: bool,
    ) -> LockerResult<()> {
        let raw_submission_id = sub.id.unwrap_or(-assignment.id);
        let submission_id = self.storage.resolve_or_allocate_child_id(
            "submission",
            local_assignment_id,
            raw_submission_id,
        )?;
        let feedback_md_rel = self.vault.resolve_path(
            ctx,
            VaultItemKind::SubmissionFeedback {
                assignment_id: local_assignment_id,
                assignment_name: assignment.name.clone(),
            },
        );

        let combined_body_html = sub
            .body_html
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if sub.discussion_entry_htmls.is_empty() {
                    None
                } else {
                    Some(sub.discussion_entry_htmls.join("\n<hr/>\n"))
                }
            });

        let body_md = combined_body_html.as_deref().map(|html| {
            render_canvas_markdown(
                html,
                &feedback_md_rel,
                Some(institution_base_url),
                &LinkRewriteMap::default(),
            )
        });

        let rubric_assessment_json = if sub.rubric_assessment.is_empty() {
            None
        } else {
            let map_val: serde_json::Map<String, serde_json::Value> = sub
                .rubric_assessment
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        serde_json::json!({
                            "points": v.points,
                            "ratingId": v.rating_id,
                            "comments": v.comments,
                        }),
                    )
                })
                .collect();
            Some(serde_json::Value::Object(map_val).to_string())
        };

        let has_meaningful_submission = sub
            .workflow_state
            .as_deref()
            .map(|s| s != "unsubmitted")
            .unwrap_or(false)
            || !sub.attachments.is_empty()
            || !sub.comments.is_empty()
            || combined_body_html
                .as_deref()
                .map(|b| !b.trim().is_empty())
                .unwrap_or(false)
            || sub.submitted_url.is_some()
            || sub.score.is_some();

        let feedback_path_opt = if has_meaningful_submission {
            Some(feedback_md_rel.clone())
        } else {
            None
        };

        let sub_rec = SubmissionRecord {
            id: submission_id,
            assignment_id: local_assignment_id,
            course_id,
            attempt: sub.attempt,
            workflow_state: sub.workflow_state.clone(),
            submission_type: sub.submission_type.clone(),
            submitted_at: sub.submitted_at.clone(),
            graded_at: sub.graded_at.clone(),
            score: sub.score,
            grade: sub.grade.clone(),
            late: sub.late,
            missing: sub.missing,
            body_html: combined_body_html,
            body_md: body_md.clone(),
            submitted_url: sub.submitted_url.clone(),
            rubric_assessment_json,
            feedback_md_path: feedback_path_opt.clone(),
        };
        self.storage
            .upsert_submission_with_canvas_id(&sub_rec, raw_submission_id)?;

        let mut att_records = Vec::with_capacity(sub.attachments.len());
        for att in &sub.attachments {
            let local_att_id = self.storage.resolve_or_allocate_child_id(
                "submission_attachment",
                submission_id,
                att.id,
            )?;
            let existing = self.storage.get_submission_attachment_state(local_att_id)?;
            let (local_path, sha256, download_status) = if let Some(ex) = existing {
                let unchanged = !force_full
                    && ex.download_status == "downloaded"
                    && (att.size_bytes == 0 || ex.size_bytes == att.size_bytes)
                    && ex
                        .local_path
                        .as_deref()
                        .map(|p| self.vault.file_exists(p))
                        .unwrap_or(false);
                if unchanged {
                    (ex.local_path, ex.sha256, "downloaded".to_string())
                } else {
                    (ex.local_path, None, "pending".to_string())
                }
            } else {
                (None, None, "pending".to_string())
            };

            let att_rec = SubmissionAttachmentRecord {
                id: local_att_id,
                submission_id,
                assignment_id: local_assignment_id,
                course_id,
                display_name: att.display_name.clone(),
                filename: att.filename.clone(),
                content_type: att.content_type.clone(),
                size_bytes: att.size_bytes,
                source_url: att.url.clone(),
                local_path,
                sha256,
                download_status,
                error_message: None,
            };
            self.storage
                .upsert_submission_attachment_with_canvas_id(&att_rec, att.id)?;
            att_records.push(att_rec);
        }

        let mut comment_records = Vec::with_capacity(sub.comments.len());
        let mut comment_att_records = Vec::new();
        for c in &sub.comments {
            let local_comment_id = self.storage.resolve_or_allocate_child_id(
                "submission_comment",
                submission_id,
                c.id,
            )?;
            let c_rec = SubmissionCommentRecord {
                id: local_comment_id,
                submission_id,
                author_name: c.author_name.clone(),
                author_id: c.author_id,
                created_at: c.created_at.clone(),
                comment_text: c.comment_text.clone(),
            };
            self.storage
                .upsert_submission_comment_with_canvas_id(&c_rec, c.id)?;
            comment_records.push(c_rec);

            // Persist TA/instructor comment attachments into `submission_comment_attachments`!
            for catt in &c.attachments {
                let local_catt_id = self.storage.resolve_or_allocate_child_id(
                    "submission_comment_attachment",
                    local_comment_id,
                    catt.id,
                )?;
                let existing = self
                    .storage
                    .get_submission_comment_attachment_state(local_catt_id)?;
                let (local_path, sha256, download_status) = if let Some(ex) = existing {
                    let unchanged = !force_full
                        && ex.download_status == "downloaded"
                        && (catt.size_bytes == 0 || ex.size_bytes == catt.size_bytes)
                        && ex
                            .local_path
                            .as_deref()
                            .map(|p| self.vault.file_exists(p))
                            .unwrap_or(false);
                    if unchanged {
                        (ex.local_path, ex.sha256, "downloaded".to_string())
                    } else {
                        (ex.local_path, None, "pending".to_string())
                    }
                } else {
                    (None, None, "pending".to_string())
                };
                let catt_rec = SubmissionCommentAttachmentRecord {
                    id: local_catt_id,
                    comment_id: local_comment_id,
                    submission_id,
                    assignment_id: local_assignment_id,
                    course_id,
                    display_name: catt.display_name.clone(),
                    filename: catt.filename.clone(),
                    content_type: catt.content_type.clone(),
                    size_bytes: catt.size_bytes,
                    source_url: catt.url.clone(),
                    local_path,
                    sha256,
                    download_status,
                    error_message: None,
                };
                self.storage
                    .upsert_submission_comment_attachment_with_canvas_id(&catt_rec, catt.id)?;
                comment_att_records.push(catt_rec);
            }
        }

        if let Some(ref fb_rel) = feedback_path_opt {
            let feedback_md = render_feedback_markdown(
                course_record,
                &assignment.name,
                assignment.points_possible,
                &sub_rec,
                &att_records,
                &comment_records,
                &comment_att_records,
                fb_rel,
            );
            self.vault.write_bytes(fb_rel, feedback_md.as_bytes())?;
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn hydrate_collected_docs_from_storage(
        &self,
        course_id: i64,
        course_record: &CourseSyncRecord,
        page_module_labels: &HashMap<String, String>,
        assignment_module_labels: &HashMap<i64, String>,
        save_html_on_disk: bool,
        out: &mut Vec<CollectedHtmlDoc>,
        submission_link_sources: &mut Vec<(i64, Vec<String>, Vec<String>)>,
    ) -> LockerResult<()> {
        let already_present: HashSet<(String, String)> = out
            .iter()
            .map(|d| (d.source_kind.clone(), d.source_id.clone()))
            .collect();

        if let Some(ref html) = course_record.syllabus_html {
            if !html.trim().is_empty()
                && !already_present.contains(&("syllabus".to_string(), course_id.to_string()))
            {
                let ctx = base_vault_ctx(course_record, None);
                let snap_rel = self
                    .vault
                    .resolve_path(&ctx, VaultItemKind::SyllabusSnapshot { course_id });
                out.push(CollectedHtmlDoc {
                    source_kind: "syllabus".to_string(),
                    source_id: course_id.to_string(),
                    raw_html: html.clone(),
                    extra_link_sources: Vec::new(),
                    local_md_path: course_record.syllabus_md_path.clone(),
                    snapshot_path: Some(snap_rel),
                    module_label: None,
                    doc_kind: CollectedDocKind::Syllabus,
                });
            }
        }

        for page in self.storage.list_course_pages(course_id)? {
            if already_present.contains(&("page".to_string(), page.id.clone())) {
                continue;
            }
            let Some(ref snap_path) = page.snapshot_path else {
                continue;
            };
            if let Ok(bytes) = self.vault.read_bytes(snap_path) {
                let raw_html = String::from_utf8_lossy(&bytes).into_owned();
                if raw_html.contains("name=\"locker-rewritten\"") {
                    continue;
                }
                let module_label = page_module_labels.get(&page.slug).cloned();
                let html_mirror = if save_html_on_disk {
                    let ctx = base_vault_ctx(course_record, module_label.clone());
                    Some(self.vault.resolve_path(
                        &ctx,
                        VaultItemKind::PageHtmlMirror {
                            slug: page.slug.clone(),
                            title: page.title.clone(),
                        },
                    ))
                } else {
                    None
                };
                out.push(CollectedHtmlDoc {
                    source_kind: "page".to_string(),
                    source_id: page.id.clone(),
                    raw_html,
                    extra_link_sources: Vec::new(),
                    local_md_path: page.local_md_path.clone(),
                    snapshot_path: Some(snap_path.clone()),
                    module_label,
                    doc_kind: CollectedDocKind::Page {
                        slug: page.slug,
                        canvas_page_id: page.canvas_page_id,
                        title: page.title,
                        html_url: page.html_url,
                        updated_at: page.updated_at,
                        is_front_page: page.is_front_page,
                        html_mirror_path: html_mirror,
                    },
                });
            }
        }

        for assignment in self.storage.list_course_assignments(course_id)? {
            if already_present.contains(&("assignment".to_string(), assignment.id.to_string())) {
                continue;
            }
            let Some(ref snap_path) = assignment.snapshot_path else {
                continue;
            };
            if let Ok(bytes) = self.vault.read_bytes(snap_path) {
                let raw_html = String::from_utf8_lossy(&bytes).into_owned();
                if raw_html.contains("name=\"locker-rewritten\"") {
                    continue;
                }
                let sub_types: Vec<String> =
                    serde_json::from_str(&assignment.submission_types_json).unwrap_or_default();
                out.push(CollectedHtmlDoc {
                    source_kind: "assignment".to_string(),
                    source_id: assignment.id.to_string(),
                    raw_html,
                    extra_link_sources: Vec::new(),
                    local_md_path: assignment.local_md_path.clone(),
                    snapshot_path: Some(snap_path.clone()),
                    module_label: assignment_module_labels.get(&assignment.id).cloned(),
                    doc_kind: CollectedDocKind::Assignment {
                        assignment_id: assignment.id,
                        name: assignment.name,
                        html_url: assignment.html_url,
                        due_at: assignment.due_at,
                        points_possible: assignment.points_possible,
                        submission_types: sub_types,
                        rubric_json: assignment.rubric_json,
                        updated_at: assignment.updated_at,
                        external_tool_url: assignment.external_tool_url,
                        external_platform: assignment.external_platform,
                        is_quiz_lti: assignment.is_quiz_lti,
                        quiz_id: assignment.quiz_id,
                        assignment_group_name: assignment.assignment_group_name,
                    },
                });
            }
        }

        // Hydrate post bodies AND persisted post replies on resume so links in replies are never lost!
        for post in self.storage.list_course_posts(course_id)? {
            if already_present.contains(&("post".to_string(), post.id.to_string())) {
                continue;
            }
            let replies = self.storage.list_post_replies(post.id)?;
            let reply_sources: Vec<String> = replies
                .into_iter()
                .filter(|r| !r.message_md.trim().is_empty())
                .map(|r| r.message_md)
                .collect();

            let raw_html_opt = post
                .snapshot_path
                .as_deref()
                .and_then(|snap_path| self.vault.read_bytes(snap_path).ok())
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .filter(|html| !html.contains("name=\"locker-rewritten\""));

            if raw_html_opt.is_none() && reply_sources.is_empty() {
                continue;
            }
            let has_unrewritten_raw = raw_html_opt.is_some();
            out.push(CollectedHtmlDoc {
                source_kind: "post".to_string(),
                source_id: post.id.to_string(),
                raw_html: raw_html_opt.unwrap_or_default(),
                extra_link_sources: reply_sources,
                local_md_path: if has_unrewritten_raw {
                    post.local_md_path.clone()
                } else {
                    None
                },
                snapshot_path: if has_unrewritten_raw {
                    post.snapshot_path.clone()
                } else {
                    None
                },
                module_label: None,
                doc_kind: CollectedDocKind::Post {
                    post_id: post.id,
                    post_type: post.post_type,
                    title: post.title,
                    author_name: post.author_name,
                    posted_at: post.posted_at,
                    html_url: post.html_url,
                },
            });
        }

        // Hydrate submission link surfaces (`submitted_url`, `body_html`, `submission_comments`) on resume.
        let existing_sub_aids: HashSet<i64> = submission_link_sources
            .iter()
            .map(|(aid, _, _)| *aid)
            .collect();
        for sub in self.storage.list_course_submissions(course_id)? {
            if existing_sub_aids.contains(&sub.assignment_id) {
                continue;
            }
            let mut htmls = Vec::new();
            let mut texts = Vec::new();
            if let Some(ref b) = sub.body_html {
                if !b.trim().is_empty() && !is_canvas_quiz_debug_body(b) {
                    htmls.push(b.clone());
                }
            }
            if let Some(ref u) = sub.submitted_url {
                if !u.trim().is_empty() {
                    texts.push(u.clone());
                }
            }
            for c in self.storage.list_submission_comments(sub.id)? {
                if !c.comment_text.trim().is_empty() {
                    texts.push(c.comment_text);
                }
            }
            if !htmls.is_empty() || !texts.is_empty() {
                submission_link_sources.push((sub.assignment_id, htmls, texts));
            }
        }

        Ok(())
    }

    fn build_course_rewrite_map(
        &self,
        course_id: i64,
        canvas_course_id: i64,
    ) -> LockerResult<LinkRewriteMap> {
        let mut map = LinkRewriteMap::default();

        for file in self.storage.list_course_files(course_id)? {
            if let Some(local_path) = file.local_path {
                let raw_fid = self.storage.get_file_canvas_id(file.id)?.unwrap_or(file.id);
                map.canvas_files.insert(
                    raw_fid,
                    RewrittenTarget {
                        entity_id: file.id.to_string(),
                        local_path,
                        label: Some(file.display_name),
                    },
                );
            }
        }

        for page in self.storage.list_course_pages(course_id)? {
            if let Some(local_path) = page.local_md_path {
                map.canvas_pages.insert(
                    (canvas_course_id, page.slug),
                    RewrittenTarget {
                        entity_id: page.id,
                        local_path,
                        label: Some(page.title),
                    },
                );
            }
        }

        for res in self.storage.list_course_linked_resources(course_id)? {
            let domain = extract_domain(res.final_url.as_deref().unwrap_or(&res.original_url));
            map.insert_external(RewrittenExternalTarget {
                resource_id: res.id,
                original_url: res.original_url,
                domain,
                tier: res.tier,
                status: res.status,
                local_path: res.local_path,
                snapshot_path: res.snapshot_path,
                title: res.title,
            });
        }

        Ok(map)
    }

    #[allow(clippy::too_many_arguments)]
    fn rewrite_collected_doc(
        &self,
        course_id: i64,
        canvas_course_id: i64,
        course_record: &CourseSyncRecord,
        doc: &CollectedHtmlDoc,
        institution_base_url: &str,
        rewrite_map: &LinkRewriteMap,
        submissions_by_assignment: &HashMap<i64, SubmissionRecord>,
    ) -> LockerResult<()> {
        let Some(ref md_rel) = doc.local_md_path else {
            return Ok(());
        };

        let rewritten_body_md = render_canvas_markdown(
            &doc.raw_html,
            md_rel,
            Some(institution_base_url),
            rewrite_map,
        );
        let rewritten_snapshot_html =
            render_canvas_html_snapshot(&doc.raw_html, Some(institution_base_url), rewrite_map);

        if let Some(ref snap_rel) = doc.snapshot_path {
            let wrapped = wrap_canvas_snapshot_html(&doc.source_id, &rewritten_snapshot_html);
            self.vault.write_bytes(snap_rel, wrapped.as_bytes())?;
        }

        match &doc.doc_kind {
            CollectedDocKind::Syllabus => {
                let full_md = build_frontmatter_markdown(
                    "syllabus",
                    &canvas_course_id.to_string(),
                    course_record,
                    None,
                    &format!(
                        "# {} — Syllabus\n\n{}",
                        course_record.name, rewritten_body_md
                    ),
                );
                self.vault.write_bytes(md_rel, full_md.as_bytes())?;
            }
            CollectedDocKind::Page {
                slug,
                canvas_page_id,
                title,
                html_url,
                updated_at,
                is_front_page,
                html_mirror_path,
            } => {
                let full_md = build_frontmatter_markdown(
                    "canvas_page",
                    &canvas_page_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| slug.clone()),
                    course_record,
                    html_url.as_deref(),
                    &format!("# {title}\n\n{rewritten_body_md}"),
                );
                self.vault.write_bytes(md_rel, full_md.as_bytes())?;
                if let Some(ref mirror) = html_mirror_path {
                    let wrapped = wrap_canvas_snapshot_html(title, &rewritten_snapshot_html);
                    self.vault.write_bytes(mirror, wrapped.as_bytes())?;
                }
                self.storage.upsert_page(&PageRecord {
                    id: doc.source_id.clone(),
                    course_id,
                    canvas_page_id: *canvas_page_id,
                    slug: slug.clone(),
                    title: title.clone(),
                    html_url: html_url.clone(),
                    updated_at: updated_at.clone(),
                    local_md_path: Some(md_rel.clone()),
                    snapshot_path: doc.snapshot_path.clone(),
                    body_markdown: Some(rewritten_body_md),
                    is_front_page: *is_front_page,
                })?;
            }
            CollectedDocKind::Assignment {
                assignment_id,
                name,
                html_url,
                due_at,
                points_possible,
                submission_types,
                rubric_json,
                updated_at,
                external_tool_url,
                external_platform,
                is_quiz_lti,
                quiz_id,
                assignment_group_name,
            } => {
                let rubric: Vec<RubricCriterion> = rubric_json
                    .as_deref()
                    .and_then(|j| serde_json::from_str(j).ok())
                    .unwrap_or_default();
                let stub = CanvasAssignmentData {
                    id: *assignment_id,
                    name: name.clone(),
                    html_url: html_url.clone(),
                    due_at: due_at.clone(),
                    points_possible: *points_possible,
                    submission_types: submission_types.clone(),
                    rubric,
                    updated_at: updated_at.clone(),
                    description_html: None,
                    external_tool_url: external_tool_url.clone(),
                    external_tool_id: None,
                    is_quiz_lti: *is_quiz_lti,
                    quiz_id: *quiz_id,
                    assignment_group_id: None,
                    annotatable_attachment_id: None,
                    turnitin_enabled: false,
                    submission: None,
                };
                // Preserve Grade / Score summary when Stage 11 rewrites `Assignment.md`!
                let sub_grade_score = submissions_by_assignment
                    .get(assignment_id)
                    .map(|s| (s.grade.as_deref(), s.score));
                let full_md = render_assignment_markdown(
                    course_record,
                    &stub,
                    &rewritten_body_md,
                    sub_grade_score,
                );
                self.vault.write_bytes(md_rel, full_md.as_bytes())?;
                self.storage.upsert_assignment(&AssignmentRecord {
                    id: *assignment_id,
                    course_id,
                    name: name.clone(),
                    html_url: html_url.clone(),
                    due_at: due_at.clone(),
                    points_possible: *points_possible,
                    submission_types_json: serde_json::to_string(submission_types)?,
                    rubric_json: rubric_json.clone(),
                    updated_at: updated_at.clone(),
                    local_md_path: Some(md_rel.clone()),
                    snapshot_path: doc.snapshot_path.clone(),
                    description_md: Some(rewritten_body_md),
                    external_tool_url: external_tool_url.clone(),
                    external_platform: external_platform.clone(),
                    is_quiz_lti: *is_quiz_lti,
                    quiz_id: *quiz_id,
                    assignment_group_name: assignment_group_name.clone(),
                })?;
            }
            CollectedDocKind::Post {
                post_id,
                post_type,
                title,
                author_name,
                posted_at,
                html_url,
            } => {
                let replies = self.storage.list_post_replies(*post_id)?;
                let post_stub = CanvasPostData {
                    id: *post_id,
                    post_type: *post_type,
                    title: title.clone(),
                    author_name: author_name.clone(),
                    posted_at: posted_at.clone(),
                    last_reply_at: None,
                    discussion_subentry_count: None,
                    html_url: html_url.clone(),
                    message_html: None,
                    attachments: Vec::new(),
                };
                let full_md =
                    render_post_markdown(course_record, &post_stub, &rewritten_body_md, &replies);
                self.vault.write_bytes(md_rel, full_md.as_bytes())?;
                self.storage.upsert_post(&PostRecord {
                    id: *post_id,
                    course_id,
                    post_type: *post_type,
                    title: title.clone(),
                    author_name: author_name.clone(),
                    posted_at: posted_at.clone(),
                    html_url: html_url.clone(),
                    body_markdown: Some(rewritten_body_md),
                    local_md_path: Some(md_rel.clone()),
                    snapshot_path: doc.snapshot_path.clone(),
                    reply_count: replies.len() as i64,
                })?;
            }
            CollectedDocKind::Quiz {
                quiz_id,
                title,
                html_url,
                qa_md,
            } => {
                let mut combined = format!("# {title}\n\n");
                if !rewritten_body_md.trim().is_empty() {
                    combined.push_str(rewritten_body_md.trim());
                    combined.push_str("\n\n");
                }
                if let Some(ref qa) = qa_md {
                    combined.push_str(qa.trim());
                    combined.push('\n');
                }
                let full_md = build_frontmatter_markdown(
                    "quiz",
                    &quiz_id.to_string(),
                    course_record,
                    html_url.as_deref(),
                    &combined,
                );
                self.vault.write_bytes(md_rel, full_md.as_bytes())?;
            }
        }

        Ok(())
    }

    fn refresh_submission_feedback_files(
        &self,
        course_id: i64,
        course_record: &CourseSyncRecord,
    ) -> LockerResult<()> {
        let assignments: HashMap<i64, AssignmentRecord> = self
            .storage
            .list_course_assignments(course_id)?
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        let all_attachments = self.storage.list_course_submission_attachments(course_id)?;
        let all_comment_atts = self
            .storage
            .list_course_submission_comment_attachments(course_id)?;

        for sub in self.storage.list_course_submissions(course_id)? {
            let Some(ref fb_rel) = sub.feedback_md_path else {
                continue;
            };
            let Some(assign) = assignments.get(&sub.assignment_id) else {
                continue;
            };
            let sub_atts: Vec<SubmissionAttachmentRecord> = all_attachments
                .iter()
                .filter(|a| a.submission_id == sub.id)
                .cloned()
                .collect();
            let sub_comment_atts: Vec<SubmissionCommentAttachmentRecord> = all_comment_atts
                .iter()
                .filter(|a| a.submission_id == sub.id)
                .cloned()
                .collect();
            let comments = self.storage.list_submission_comments(sub.id)?;
            let md = render_feedback_markdown(
                course_record,
                &assign.name,
                assign.points_possible,
                &sub,
                &sub_atts,
                &comments,
                &sub_comment_atts,
                fb_rel,
            );
            self.vault.write_bytes(fb_rel, md.as_bytes())?;
        }
        Ok(())
    }

    async fn index_course_content(
        &self,
        course_id: i64,
        course_record: &CourseSyncRecord,
        course_label: &str,
        full_text_reindex: bool,
        force_full: bool,
        control: &mut SyncControl,
    ) -> LockerResult<()> {
        let all_sub_atts = self.storage.list_course_submission_attachments(course_id)?;
        let indexed_sub_atts = if force_full {
            HashSet::new()
        } else {
            self.storage
                .list_indexed_submission_attachment_ids(course_id)?
        };
        let indexed_comment_atts = if force_full {
            HashSet::new()
        } else {
            self.storage
                .list_indexed_submission_comment_attachment_ids(course_id)?
        };
        let indexed_linked_resources = if force_full {
            HashSet::new()
        } else {
            self.storage.list_indexed_linked_resource_ids(course_id)?
        };

        if full_text_reindex {
            // 1. Course & syllabus
            let syllabus_body = course_record
                .syllabus_md_path
                .as_deref()
                .and_then(|p| self.vault.read_bytes(p).ok())
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            self.indexer.index_document(&SearchIndexDocument {
                entity_kind: SearchEntityKind::Course,
                entity_id: course_id.to_string(),
                course_id,
                course_label: course_label.to_string(),
                title: format!("{} - {}", course_record.course_code, course_record.name),
                body: syllabus_body,
            })?;

            // 2. Pages
            for page in self.storage.list_course_pages(course_id)? {
                control.check_pause_and_cancel().await?;
                let body = page.body_markdown.unwrap_or_default();
                self.indexer.index_document(&SearchIndexDocument {
                    entity_kind: SearchEntityKind::Page,
                    entity_id: page.id,
                    course_id,
                    course_label: course_label.to_string(),
                    title: page.title,
                    body,
                })?;
            }

            // 3. Assignments
            let course_assignments = self.storage.list_course_assignments(course_id)?;
            let mut assignment_titles: HashMap<i64, String> =
                HashMap::with_capacity(course_assignments.len());
            for assignment in course_assignments {
                control.check_pause_and_cancel().await?;
                assignment_titles.insert(assignment.id, assignment.name.clone());
                self.indexer.index_document(&SearchIndexDocument {
                    entity_kind: SearchEntityKind::Assignment,
                    entity_id: assignment.id.to_string(),
                    course_id,
                    course_label: course_label.to_string(),
                    title: assignment.name,
                    body: assignment.description_md.unwrap_or_default(),
                })?;
            }

            // 4. Submissions (text body, URL, attachment filenames, comments)
            for sub in self.storage.list_course_submissions(course_id)? {
                control.check_pause_and_cancel().await?;
                let comments = self.storage.list_submission_comments(sub.id)?;
                let mut body_parts = Vec::new();
                if let Some(ref b) = sub.body_md {
                    body_parts.push(b.clone());
                }
                if let Some(ref u) = sub.submitted_url {
                    body_parts.push(u.clone());
                }
                for att in all_sub_atts.iter().filter(|a| a.submission_id == sub.id) {
                    body_parts.push(att.display_name.clone());
                    body_parts.push(att.filename.clone());
                }
                for c in &comments {
                    body_parts.push(format!("{}: {}", c.author_name, c.comment_text));
                }
                let title = assignment_titles
                    .get(&sub.assignment_id)
                    .cloned()
                    .unwrap_or_else(|| format!("Submission {}", sub.id));
                self.indexer.index_document(&SearchIndexDocument {
                    entity_kind: SearchEntityKind::Submission,
                    entity_id: sub.id.to_string(),
                    course_id,
                    course_label: course_label.to_string(),
                    title: format!("{title} — My Submission"),
                    body: body_parts.join("\n"),
                })?;
            }

            // 5. Posts & nested replies
            for post in self.storage.list_course_posts(course_id)? {
                control.check_pause_and_cancel().await?;
                let mut parts = vec![post.body_markdown.unwrap_or_default()];
                for reply in self.storage.list_post_replies(post.id)? {
                    parts.push(reply.message_md);
                }
                self.indexer.index_document(&SearchIndexDocument {
                    entity_kind: SearchEntityKind::Post,
                    entity_id: post.id.to_string(),
                    course_id,
                    course_label: course_label.to_string(),
                    title: post.title,
                    body: parts.join("\n\n"),
                })?;
            }
        }

        // 4b. Downloaded submission attachments (skip already-indexed binaries unless Hard Sync)
        for att in all_sub_atts {
            control.check_pause_and_cancel().await?;
            if att.download_status == "downloaded" && !indexed_sub_atts.contains(&att.id) {
                if let Some(local_path) = att.local_path {
                    if self
                        .indexer
                        .index_binary_file(&BinaryIndexRequest {
                            entity_kind: SearchEntityKind::Submission,
                            entity_id: format!("attachment:{}", att.id),
                            course_id,
                            course_label: course_label.to_string(),
                            title: att.display_name,
                            local_path,
                            content_type: Some(att.content_type),
                        })
                        .is_ok()
                    {
                        let _ = self.storage.mark_submission_attachment_indexed(att.id);
                    }
                }
            }
        }

        // 4c. Downloaded submission comment feedback attachments
        for catt in self
            .storage
            .list_course_submission_comment_attachments(course_id)?
        {
            control.check_pause_and_cancel().await?;
            if catt.download_status == "downloaded" && !indexed_comment_atts.contains(&catt.id) {
                if let Some(local_path) = catt.local_path {
                    if self
                        .indexer
                        .index_binary_file(&BinaryIndexRequest {
                            entity_kind: SearchEntityKind::Submission,
                            entity_id: format!("comment_attachment:{}", catt.id),
                            course_id,
                            course_label: course_label.to_string(),
                            title: catt.display_name,
                            local_path,
                            content_type: Some(catt.content_type),
                        })
                        .is_ok()
                    {
                        let _ = self
                            .storage
                            .mark_submission_comment_attachment_indexed(catt.id);
                    }
                }
            }
        }

        // 6. Downloaded Canvas files
        for file in self.storage.list_course_files(course_id)? {
            control.check_pause_and_cancel().await?;
            if file.download_status == "downloaded" && (force_full || !file.extracted_text_indexed)
            {
                if let Some(local_path) = file.local_path {
                    if self
                        .indexer
                        .index_binary_file(&BinaryIndexRequest {
                            entity_kind: SearchEntityKind::File,
                            entity_id: file.id.to_string(),
                            course_id,
                            course_label: course_label.to_string(),
                            title: file.display_name,
                            local_path,
                            content_type: Some(file.content_type),
                        })
                        .is_ok()
                    {
                        let _ = self.storage.mark_file_indexed(file.id);
                    }
                }
            }
        }

        // 7. Harvested external files (Tier 2) & archived articles (Tier 3)
        for res in self.storage.list_course_linked_resources(course_id)? {
            control.check_pause_and_cancel().await?;
            let title = res
                .title
                .clone()
                .or_else(|| res.anchor_text.clone())
                .unwrap_or_else(|| res.original_url.clone());

            match (res.tier, res.status) {
                (
                    LinkedResourceTier::ExternalFile,
                    LinkedResourceStatus::Downloaded | LinkedResourceStatus::ManualAttached,
                ) => {
                    if !indexed_linked_resources.contains(&res.id) {
                        if let Some(local_path) = res.local_path {
                            if self
                                .indexer
                                .index_binary_file(&BinaryIndexRequest {
                                    entity_kind: SearchEntityKind::File,
                                    entity_id: res.id.clone(),
                                    course_id,
                                    course_label: course_label.to_string(),
                                    title,
                                    local_path,
                                    content_type: res.content_type,
                                })
                                .is_ok()
                            {
                                let _ = self.storage.mark_linked_resource_indexed(&res.id);
                            }
                        }
                    }
                }
                (LinkedResourceTier::WebArticle, LinkedResourceStatus::Archived)
                    if full_text_reindex =>
                {
                    if let Some(local_path) = res.local_path {
                        let body = self
                            .vault
                            .read_bytes(&local_path)
                            .map(|b| String::from_utf8_lossy(&b).into_owned())
                            .unwrap_or_default();
                        let _ = self.indexer.index_document(&SearchIndexDocument {
                            entity_kind: SearchEntityKind::Article,
                            entity_id: res.id,
                            course_id,
                            course_label: course_label.to_string(),
                            title,
                            body,
                        });
                    }
                }
                _ => {}
            }
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn hydrate_module_mappings(
        &self,
        course_id: i64,
        module_page_slugs: &mut Vec<String>,
        module_file_ids: &mut Vec<(i64, i64)>,
        page_module_labels: &mut HashMap<String, String>,
        file_module_labels: &mut HashMap<i64, String>,
        assignment_module_labels: &mut HashMap<i64, String>,
        module_external_urls: &mut Vec<ModuleExternalUrlEntry>,
    ) -> LockerResult<()> {
        let mut mods = self.storage.list_course_modules(course_id)?;
        mods.sort_by_key(|m| m.position);
        let mod_labels: HashMap<i64, String> = mods
            .into_iter()
            .enumerate()
            .map(|(idx, m)| (m.id, format!("{:02} - {}", idx + 1, m.name.trim())))
            .collect();
        for item in self.storage.list_course_module_items(course_id)? {
            let label = mod_labels.get(&item.module_id).cloned();
            match item.item_type.as_str() {
                "Page" => {
                    if let Some(slug) = item.page_url {
                        if let Some(ref l) = label {
                            page_module_labels
                                .entry(slug.clone())
                                .or_insert_with(|| l.clone());
                        }
                        module_page_slugs.push(slug);
                    }
                }
                "File" => {
                    if let Some(local_fid) = item.content_id {
                        if let Some(ref l) = label {
                            file_module_labels
                                .entry(local_fid)
                                .or_insert_with(|| l.clone());
                        }
                        let raw_fid = self
                            .storage
                            .get_file_canvas_id(local_fid)?
                            .unwrap_or(local_fid);
                        module_file_ids.push((raw_fid, local_fid));
                    }
                }
                "Assignment" => {
                    if let Some(aid) = item.content_id {
                        if let Some(ref l) = label {
                            assignment_module_labels
                                .entry(aid)
                                .or_insert_with(|| l.clone());
                        }
                    }
                }
                "ExternalUrl" | "ExternalTool" => {
                    let is_ext_tool = item.item_type == "ExternalTool";
                    let candidate_url =
                        item.external_url
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                if is_ext_tool {
                                    item.html_url.clone().filter(|s| !s.trim().is_empty())
                                } else {
                                    None
                                }
                            });
                    if let Some(ext_url) = candidate_url {
                        module_external_urls.push(ModuleExternalUrlEntry {
                            item_id: item.id,
                            item_type: item.item_type,
                            external_url: ext_url,
                            html_url: item.html_url,
                            sessionless_launch_url: item.sessionless_launch_url,
                            title: item.title,
                            module_label: label,
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    async fn discover_course_nav_external_tools(
        &self,
        course_id: i64,
        canvas_course_id: i64,
        source: &Arc<dyn CanvasSyncSource>,
        control: &mut SyncControl,
    ) -> LockerResult<()> {
        control.check_pause_and_cancel().await?;

        let (tools_res, tabs_res) = tokio::join!(
            source.fetch_visible_course_nav_tools(canvas_course_id),
            source.fetch_course_tabs(canvas_course_id),
        );

        let mut nav_tools_by_id: HashMap<String, CanvasExternalToolData> = HashMap::new();
        match tools_res {
            Ok(tools) => {
                for tool in tools {
                    let tool_id_str = tool.id.to_string();
                    let domain = tool
                        .domain
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| tool.launch_url.as_deref().and_then(extract_domain));
                    let platform_kind = detect_external_platform_kind(
                        tool.launch_url.as_deref().or(domain.as_deref()),
                        Some(&tool.name),
                        false,
                    );
                    let id =
                        deterministic_course_tool_id(course_id, "visible_nav_tool", &tool_id_str);
                    let label = if tool.name.trim().is_empty() {
                        domain
                            .clone()
                            .unwrap_or_else(|| format!("External Tool {}", tool.id))
                    } else {
                        tool.name.clone()
                    };
                    self.storage
                        .upsert_course_external_tool(&CourseExternalToolRecord {
                            id,
                            course_id,
                            tool_id: Some(tool_id_str.clone()),
                            label,
                            platform_kind,
                            launch_url: tool.launch_url.clone(),
                            domain,
                            source: "visible_nav_tool".to_string(),
                            raw_json: tool.raw_json.clone(),
                        })?;
                    nav_tools_by_id.insert(tool_id_str, tool);
                }
            }
            Err(err) if is_canvas_unavailable(&err) => {}
            Err(e) => return Err(e),
        }

        control.check_pause_and_cancel().await?;

        match tabs_res {
            Ok(tabs) => {
                for tab in tabs {
                    if tab.hidden {
                        continue;
                    }
                    let is_external = tab
                        .tab_type
                        .as_deref()
                        .map(|t| t.eq_ignore_ascii_case("external"))
                        .unwrap_or(false)
                        || tab.id.starts_with("context_external_tool_");
                    if !is_external {
                        continue;
                    }
                    let numeric_tool_id = tab
                        .id
                        .strip_prefix("context_external_tool_")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);

                    // If already recorded with richer launch_url/domain from `visible_course_nav_tools`,
                    // skip creating a duplicate row for the same tool ID.
                    if let Some(ref tid) = numeric_tool_id {
                        if nav_tools_by_id.contains_key(tid) {
                            continue;
                        }
                    }

                    let launch_url = tab
                        .full_url
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| tab.html_url.clone().filter(|s| !s.trim().is_empty()));
                    let domain = launch_url.as_deref().and_then(extract_domain);
                    let platform_kind = detect_external_platform_kind(
                        launch_url.as_deref(),
                        Some(&tab.label),
                        false,
                    );
                    let tool_key = numeric_tool_id.as_deref().unwrap_or(tab.id.as_str());
                    let id = deterministic_course_tool_id(course_id, "canvas_tab", tool_key);
                    let label = if tab.label.trim().is_empty() {
                        tab.id.clone()
                    } else {
                        tab.label.clone()
                    };
                    self.storage
                        .upsert_course_external_tool(&CourseExternalToolRecord {
                            id,
                            course_id,
                            tool_id: numeric_tool_id.or_else(|| Some(tab.id.clone())),
                            label,
                            platform_kind,
                            launch_url,
                            domain,
                            source: "canvas_tab".to_string(),
                            raw_json: tab.raw_json,
                        })?;
                }
            }
            Err(err) if is_canvas_unavailable(&err) => {}
            Err(e) => return Err(e),
        }

        Ok(())
    }

    fn record_module_external_tool(
        &self,
        course_id: i64,
        title: &str,
        raw_url: Option<&str>,
        content_id: Option<i64>,
    ) -> LockerResult<()> {
        let decoded_url = raw_url.and_then(decode_canvas_lti_retrieve_url);
        let effective_url = decoded_url.as_deref().or(raw_url);
        let domain = effective_url.and_then(extract_domain);
        let platform_kind = detect_external_platform_kind(effective_url, Some(title), false);
        let tool_key = domain
            .clone()
            .or_else(|| effective_url.map(|u| u.to_string()))
            .unwrap_or_else(|| title.to_string());
        let id = deterministic_course_tool_id(course_id, "module_item", &tool_key);
        let label = match platform_kind {
            ExternalPlatformKind::Hbsp => "Harvard Business Publishing".to_string(),
            ExternalPlatformKind::Gradescope => "Gradescope".to_string(),
            ExternalPlatformKind::EdDiscussion => "Ed Discussion".to_string(),
            ExternalPlatformKind::Piazza => "Piazza".to_string(),
            ExternalPlatformKind::Github => "GitHub".to_string(),
            ExternalPlatformKind::GoogleDrive => "Google Drive".to_string(),
            ExternalPlatformKind::Onedrive => "OneDrive".to_string(),
            ExternalPlatformKind::NewQuizzes => "Canvas New Quizzes".to_string(),
            _ if !title.trim().is_empty() => title.trim().to_string(),
            _ => domain
                .clone()
                .unwrap_or_else(|| "External Tool".to_string()),
        };
        self.storage
            .upsert_course_external_tool(&CourseExternalToolRecord {
                id,
                course_id,
                tool_id: content_id.map(|c| c.to_string()),
                label,
                platform_kind,
                launch_url: effective_url.map(str::to_string),
                domain,
                source: "module_item".to_string(),
                raw_json: None,
            })
    }

    fn record_assignment_external_tool(
        &self,
        course_id: i64,
        tool_id: Option<i64>,
        fallback_label: &str,
        tool_url: &str,
        is_quiz_lti: bool,
    ) -> LockerResult<()> {
        let domain = extract_domain(tool_url);
        let platform_kind =
            detect_external_platform_kind(Some(tool_url), Some(fallback_label), is_quiz_lti);
        let tool_key = domain
            .clone()
            .unwrap_or_else(|| platform_kind.as_str().to_string());
        let id = deterministic_course_tool_id(course_id, "assignment_lti", &tool_key);
        let label = match platform_kind {
            ExternalPlatformKind::Gradescope => "Gradescope".to_string(),
            ExternalPlatformKind::NewQuizzes => "Canvas New Quizzes".to_string(),
            ExternalPlatformKind::Hbsp => "Harvard Business Publishing".to_string(),
            ExternalPlatformKind::Github => "GitHub".to_string(),
            ExternalPlatformKind::GoogleDrive => "Google Drive".to_string(),
            ExternalPlatformKind::Onedrive => "OneDrive".to_string(),
            ExternalPlatformKind::EdDiscussion => "Ed Discussion".to_string(),
            ExternalPlatformKind::Piazza => "Piazza".to_string(),
            _ if !fallback_label.trim().is_empty() => fallback_label.trim().to_string(),
            _ => domain
                .clone()
                .unwrap_or_else(|| "External Tool".to_string()),
        };
        self.storage
            .upsert_course_external_tool(&CourseExternalToolRecord {
                id,
                course_id,
                tool_id: tool_id.map(|t| t.to_string()),
                label,
                platform_kind,
                launch_url: Some(tool_url.to_string()),
                domain,
                source: "assignment_lti".to_string(),
                raw_json: None,
            })
    }

    fn record_iframe_external_tool(
        &self,
        course_id: i64,
        raw_url: &str,
        fallback_label: Option<&str>,
        platform_kind: ExternalPlatformKind,
    ) -> LockerResult<()> {
        let domain = extract_domain(raw_url);
        let tool_key = domain
            .clone()
            .unwrap_or_else(|| platform_kind.as_str().to_string());
        let id = deterministic_course_tool_id(course_id, "iframe_embed", &tool_key);
        let label = match platform_kind {
            ExternalPlatformKind::Gradescope => "Gradescope".to_string(),
            ExternalPlatformKind::NewQuizzes => "Canvas New Quizzes".to_string(),
            ExternalPlatformKind::Hbsp => "Harvard Business Publishing".to_string(),
            ExternalPlatformKind::Github => "GitHub".to_string(),
            ExternalPlatformKind::GoogleDrive => "Google Drive".to_string(),
            ExternalPlatformKind::Onedrive => "OneDrive".to_string(),
            ExternalPlatformKind::EdDiscussion => "Ed Discussion".to_string(),
            ExternalPlatformKind::Piazza => "Piazza".to_string(),
            ExternalPlatformKind::VideoStream => fallback_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| domain.clone())
                .unwrap_or_else(|| "Embedded Video".to_string()),
            _ => fallback_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| domain.clone())
                .unwrap_or_else(|| "Embedded Platform".to_string()),
        };
        self.storage
            .upsert_course_external_tool(&CourseExternalToolRecord {
                id,
                course_id,
                tool_id: None,
                label,
                platform_kind,
                launch_url: Some(raw_url.to_string()),
                domain,
                source: "iframe_embed".to_string(),
                raw_json: None,
            })
    }

    fn register_discussion_attachment_as_course_file(
        &self,
        course_id: i64,
        local_post_id: i64,
        fallback_seed: i64,
        att: &CanvasDiscussionAttachmentData,
        force_full: bool,
    ) -> LockerResult<()> {
        let Some(ref download_url) = att.url else {
            return Ok(());
        };
        if download_url.trim().is_empty() {
            return Ok(());
        }
        let raw_file_id = att.id.unwrap_or_else(|| -fallback_seed.abs().max(1));
        let local_fid =
            self.storage
                .resolve_or_allocate_child_id("file", course_id, raw_file_id)?;
        let meta = CanvasFileData {
            id: raw_file_id,
            folder_id: None,
            display_name: att.display_name.clone(),
            filename: att.filename.clone(),
            content_type: att.content_type.clone(),
            size_bytes: att.size_bytes,
            url: Some(download_url.clone()),
            updated_at: None,
        };
        self.upsert_file_preserving_local(
            course_id,
            local_fid,
            &meta,
            Some("Post Attachments".to_string()),
            "post_attachment",
            force_full,
        )?;
        self.storage
            .upsert_content_reference(&ContentReferenceRecord {
                course_id,
                source_kind: "post".to_string(),
                source_id: local_post_id.to_string(),
                target_kind: "canvas_file".to_string(),
                target_id: local_fid.to_string(),
                link_label: Some(att.display_name.clone()),
            })?;
        Ok(())
    }
}

enum HarvestedCounterDelta {
    FileDownloaded,
    ArticleArchived,
    BookmarkSaved,
}

fn course_record_from_canvas(
    detail: &CanvasCourseData,
    local_course_id: i64,
    sync_status: CourseSyncStatus,
) -> CourseSyncRecord {
    // Deterministic Aurora hue seed based on local_course_id.
    let accent_hue = ((local_course_id.unsigned_abs() * 47) % 360) as i32;
    CourseSyncRecord {
        id: local_course_id,
        institution_id: detail.institution_id.clone(),
        course_code: detail.course_code.clone(),
        name: detail.name.clone(),
        term_id: detail.term_id,
        term_name: detail.term_name.clone(),
        enrollment_state: detail.enrollment_state,
        workflow_state: detail.workflow_state.clone(),
        start_at: detail.start_at.clone(),
        end_at: detail.end_at.clone(),
        instructor_names: detail.instructor_names.clone(),
        syllabus_html: detail.syllabus_body.clone(),
        syllabus_md_path: None,
        accent_hue,
        selected_for_sync: true,
        sync_status,
        last_synced_at: None,
        raw_json: detail.raw_json.clone(),
    }
}

fn base_vault_ctx(record: &CourseSyncRecord, module_label: Option<String>) -> VaultPathContext {
    VaultPathContext {
        term_name: record.term_name.clone(),
        course_id: record.id,
        course_code: record.course_code.clone(),
        course_name: record.name.clone(),
        module_label,
    }
}

fn build_canvas_file_download_url(
    inst_base: &str,
    course_id: i64,
    file_id: i64,
    verifier: Option<&str>,
    raw_url: Option<&str>,
) -> String {
    let base = inst_base.trim_end_matches('/');
    if let Some(v) = verifier {
        return format!("{base}/courses/{course_id}/files/{file_id}/download?verifier={v}");
    }
    if let Some(raw) = raw_url {
        if raw.starts_with("http://") || raw.starts_with("https://") {
            return raw.to_string();
        }
        if raw.starts_with('/') {
            return format!("{base}{raw}");
        }
    }
    format!("{base}/courses/{course_id}/files/{file_id}/download?download_frd=1")
}

fn yaml_escape(s: &str) -> String {
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
        .replace('\r', "");
    format!("\"{escaped}\"")
}

fn build_frontmatter_markdown(
    locker_type: &str,
    canvas_id: &str,
    course: &CourseSyncRecord,
    source_url: Option<&str>,
    body: &str,
) -> String {
    let synced_at = chrono::Utc::now().to_rfc3339();
    let course_str = format!("{} - {}", course.course_code, course.name);
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("locker_type: {locker_type}\n"));
    out.push_str(&format!("canvas_id: {}\n", yaml_escape(canvas_id)));
    out.push_str(&format!("course: {}\n", yaml_escape(&course_str)));
    out.push_str(&format!("term: {}\n", yaml_escape(&course.term_name)));
    if let Some(url) = source_url {
        out.push_str(&format!("source_url: {}\n", yaml_escape(url)));
    }
    out.push_str(&format!("synced_at: {}\n", yaml_escape(&synced_at)));
    out.push_str("---\n\n");
    out.push_str(body.trim());
    out.push('\n');
    out
}

fn render_assignment_markdown(
    course: &CourseSyncRecord,
    assignment: &CanvasAssignmentData,
    desc_md: &str,
    submission_grade_score: Option<(Option<&str>, Option<f64>)>,
) -> String {
    let mut body = String::new();
    body.push_str(&format!("# {}\n\n", assignment.name));
    if let Some(ref due) = assignment.due_at {
        body.push_str(&format!("- **Due:** {due}\n"));
    }
    if let Some(pts) = assignment.points_possible {
        body.push_str(&format!("- **Points Possible:** {pts}\n"));
    }
    if !assignment.submission_types.is_empty() {
        body.push_str(&format!(
            "- **Submission Types:** {}\n",
            assignment.submission_types.join(", ")
        ));
    }
    if let Some((grade_opt, score_opt)) = submission_grade_score {
        match (grade_opt.filter(|g| !g.trim().is_empty()), score_opt) {
            (Some(grade), Some(score)) => {
                if grade.trim() == score.to_string() {
                    body.push_str(&format!("- **Score:** {score}\n"));
                } else {
                    body.push_str(&format!("- **Grade:** {grade} ({score})\n"));
                }
            }
            (Some(grade), None) => {
                body.push_str(&format!("- **Grade:** {grade}\n"));
            }
            (None, Some(score)) => {
                body.push_str(&format!("- **Score:** {score}\n"));
            }
            (None, None) => {}
        }
    }
    body.push('\n');
    if !desc_md.trim().is_empty() {
        body.push_str("## Prompt\n\n");
        body.push_str(desc_md.trim());
        body.push_str("\n\n");
    }

    if !assignment.rubric.is_empty() {
        body.push_str("## Rubric\n\n");
        body.push_str("| Criterion | Points | Details |\n| :--- | :---: | :--- |\n");
        for crit in &assignment.rubric {
            let details = crit
                .long_description
                .as_deref()
                .unwrap_or("")
                .replace('\n', " ");
            body.push_str(&format!(
                "| {} | {} | {} |\n",
                crit.description.replace('|', "\\|"),
                crit.points,
                details.replace('|', "\\|")
            ));
        }
        body.push('\n');
    }

    build_frontmatter_markdown(
        "assignment",
        &assignment.id.to_string(),
        course,
        assignment.html_url.as_deref(),
        &body,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_feedback_markdown(
    course: &CourseSyncRecord,
    assignment_name: &str,
    points_possible: Option<f64>,
    sub: &SubmissionRecord,
    attachments: &[SubmissionAttachmentRecord],
    comments: &[SubmissionCommentRecord],
    comment_attachments: &[SubmissionCommentAttachmentRecord],
    feedback_md_rel: &str,
) -> String {
    let mut body = String::new();
    body.push_str(&format!(
        "# {assignment_name} — My Submission & Feedback\n\n"
    ));

    if let Some(ref wf) = sub.workflow_state {
        body.push_str(&format!("- **Status:** {wf}\n"));
    }
    if let Some(attempt) = sub.attempt {
        body.push_str(&format!("- **Attempt:** {attempt}\n"));
    }
    if let Some(ref submitted_at) = sub.submitted_at {
        body.push_str(&format!("- **Submitted At:** {submitted_at}\n"));
    }
    if let Some(score) = sub.score {
        match points_possible {
            Some(pts) => body.push_str(&format!("- **Score:** {score} / {pts}\n")),
            None => body.push_str(&format!("- **Score:** {score}\n")),
        }
    }
    if let Some(ref grade) = sub.grade {
        body.push_str(&format!("- **Grade:** {grade}\n"));
    }
    if sub.late {
        body.push_str("- **Late:** Yes\n");
    }
    if sub.missing {
        body.push_str("- **Missing:** Yes\n");
    }
    body.push('\n');

    if !attachments.is_empty() {
        body.push_str("## Submitted Files\n\n");
        for att in attachments {
            if let Some(ref lp) = att.local_path {
                let rel = compute_relative_path(feedback_md_rel, lp);
                body.push_str(&format!("- [{}]({})\n", att.display_name, rel));
            } else {
                body.push_str(&format!("- {}\n", att.display_name));
            }
        }
        body.push('\n');
    }

    if let Some(ref url) = sub.submitted_url {
        body.push_str(&format!("## Submitted URL\n\n<{url}>\n\n"));
    }

    if let Some(ref text_md) = sub.body_md {
        if !text_md.trim().is_empty() {
            body.push_str("## Text Submission\n\n");
            body.push_str(text_md.trim());
            body.push_str("\n\n");
        }
    }

    if let Some(ref rubric_json) = sub.rubric_assessment_json {
        if let Ok(serde_json::Value::Object(map)) =
            serde_json::from_str::<serde_json::Value>(rubric_json)
        {
            if !map.is_empty() {
                body.push_str("## Rubric Assessment\n\n");
                let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
                entries.sort_by_key(|(k, _)| *k);
                for (criterion_id, val) in entries {
                    let pts = val
                        .get("points")
                        .and_then(|v| v.as_f64())
                        .map(|p| format!("{p} pts"))
                        .unwrap_or_else(|| "—".to_string());
                    let comment = val
                        .get("comments")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty());
                    match comment {
                        Some(c) => body.push_str(&format!("- **{criterion_id}:** {pts} — {c}\n")),
                        None => body.push_str(&format!("- **{criterion_id}:** {pts}\n")),
                    }
                }
                body.push('\n');
            }
        }
    }

    if !comments.is_empty() {
        body.push_str("## Comments & Feedback\n\n");
        for c in comments {
            let ts = c.created_at.as_deref().unwrap_or("");
            if ts.is_empty() {
                body.push_str(&format!("**{}:**\n\n{}\n\n", c.author_name, c.comment_text));
            } else {
                body.push_str(&format!(
                    "**{}** *({ts})*:\n\n{}\n\n",
                    c.author_name, c.comment_text
                ));
            }
            let attached: Vec<&SubmissionCommentAttachmentRecord> = comment_attachments
                .iter()
                .filter(|ca| ca.comment_id == c.id)
                .collect();
            if !attached.is_empty() {
                for ca in attached {
                    if let Some(ref lp) = ca.local_path {
                        let rel = compute_relative_path(feedback_md_rel, lp);
                        body.push_str(&format!("- Attachment: [{}]({})\n", ca.display_name, rel));
                    } else {
                        body.push_str(&format!("- Attachment: {}\n", ca.display_name));
                    }
                }
                body.push('\n');
            }
        }
    }

    build_frontmatter_markdown("feedback", &sub.id.to_string(), course, None, &body)
}

fn render_post_markdown(
    course: &CourseSyncRecord,
    post: &CanvasPostData,
    body_md: &str,
    replies: &[PostReplyRecord],
) -> String {
    let locker_type = match post.post_type {
        PostType::Announcement => "announcement",
        PostType::Discussion => "discussion",
    };

    let mut body = String::new();
    body.push_str(&format!("# {}\n\n", post.title));
    if let Some(ref author) = post.author_name {
        body.push_str(&format!("- **Author:** {author}\n"));
    }
    if let Some(ref posted) = post.posted_at {
        body.push_str(&format!("- **Posted:** {posted}\n"));
    }
    body.push('\n');
    if !body_md.trim().is_empty() {
        body.push_str(body_md.trim());
        body.push_str("\n\n");
    }

    if !replies.is_empty() {
        body.push_str("## Replies\n\n");
        let reply_ids: HashSet<i64> = replies.iter().map(|r| r.id).collect();
        let mut children_by_parent: HashMap<Option<i64>, Vec<&PostReplyRecord>> = HashMap::new();
        for reply in replies {
            let parent_key = reply.parent_reply_id.filter(|pid| reply_ids.contains(pid));
            children_by_parent
                .entry(parent_key)
                .or_default()
                .push(reply);
        }
        render_reply_tree(None, 0, &children_by_parent, &mut body);
    }

    build_frontmatter_markdown(
        locker_type,
        &post.id.to_string(),
        course,
        post.html_url.as_deref(),
        &body,
    )
}

fn render_reply_tree(
    parent_id: Option<i64>,
    depth: usize,
    children_by_parent: &HashMap<Option<i64>, Vec<&PostReplyRecord>>,
    out: &mut String,
) {
    let Some(children) = children_by_parent.get(&parent_id) else {
        return;
    };
    let capped_depth = depth.min(6);
    let prefix = if capped_depth == 0 {
        String::new()
    } else {
        format!("{} ", ">".repeat(capped_depth))
    };

    for reply in children {
        let author = reply.author_name.as_deref().unwrap_or("Unknown");
        let ts = reply.created_at.as_deref().unwrap_or("");
        if ts.is_empty() {
            out.push_str(&format!("{prefix}**{author}**\n"));
        } else {
            out.push_str(&format!("{prefix}**{author}** *({ts})*\n"));
        }
        for line in reply.message_md.trim().lines() {
            out.push_str(&format!("{prefix}{line}\n"));
        }
        out.push('\n');

        render_reply_tree(Some(reply.id), depth + 1, children_by_parent, out);
    }
}

fn wrap_canvas_snapshot_html(title: &str, body_html: &str) -> String {
    let safe_title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"locker-rewritten\" content=\"1\">\n<title>{safe_title}</title>\n</head>\n<body>\n{body_html}\n</body>\n</html>\n"
    )
}

/// Detects an external platform from a URL, domain, label, or Canvas `is_quiz_lti` flag,
/// returning `ExternalPlatformKind::Other` when unrecognized.
pub fn detect_external_platform_kind(
    url_or_domain: Option<&str>,
    label: Option<&str>,
    is_quiz_lti: bool,
) -> ExternalPlatformKind {
    detect_external_platform_opt(url_or_domain, label, is_quiz_lti)
        .unwrap_or(ExternalPlatformKind::Other)
}

/// Detects a known external platform from URL/domain or human label; returns `None` when no
/// known external platform signature matches.
pub fn detect_external_platform_opt(
    url_or_domain: Option<&str>,
    label: Option<&str>,
    is_quiz_lti: bool,
) -> Option<ExternalPlatformKind> {
    if is_quiz_lti {
        return Some(ExternalPlatformKind::NewQuizzes);
    }

    if let Some(raw) = url_or_domain.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = raw.to_ascii_lowercase();
        let host = extract_domain(raw)
            .unwrap_or_else(|| lower.clone())
            .to_ascii_lowercase();

        if lower.contains("quiz-lti") {
            return Some(ExternalPlatformKind::NewQuizzes);
        }
        if host.contains("gradescope.")
            || lower.contains("gradescope")
            || label
                .map(|l| l.to_ascii_lowercase().contains("gradescope"))
                .unwrap_or(false)
        {
            return Some(ExternalPlatformKind::Gradescope);
        }
        if host == "github.com"
            || host.ends_with(".github.com")
            || host.starts_with("github.")
            || host.contains(".github.")
        {
            return Some(ExternalPlatformKind::Github);
        }
        if host.contains("edstem.org") {
            return Some(ExternalPlatformKind::EdDiscussion);
        }
        if host.contains("piazza.com") {
            return Some(ExternalPlatformKind::Piazza);
        }
        if host.contains("drive.google.com") || host.contains("docs.google.com") {
            return Some(ExternalPlatformKind::GoogleDrive);
        }
        if host.contains("onedrive.live.com")
            || host.contains("sharepoint.com")
            || host == "1drv.ms"
        {
            return Some(ExternalPlatformKind::Onedrive);
        }
        if host.contains("hbsp.harvard.edu") {
            return Some(ExternalPlatformKind::Hbsp);
        }
        if host.contains("panopto.com")
            || host.contains("kaltura.com")
            || host.contains("mediaspace.")
            || host.contains("echo360.org")
            || host.contains("echo360.com")
            || host.contains("zoom.us")
            || host.contains("youtube.com")
            || host == "youtu.be"
            || host.contains("vimeo.com")
            || host.contains("instructuremedia.com")
            || host.contains("mediasite.com")
        {
            return Some(ExternalPlatformKind::VideoStream);
        }
        if host.contains("webassign.net")
            || host.contains("pearson.com")
            || host.contains("mheducation.com")
            || host.contains("zybooks.com")
            || host.contains("vocareum.com")
            || host.contains("prairielearn.com")
            || host.contains("pollev.com")
            || host.contains("turnitin.com")
            || host.contains("perusall.com")
            || host.contains("honorlock.com")
            || host.contains("qualtrics.com")
            || host.contains("catme.org")
            || host.contains("voicethread.com")
            || host.contains("campuswire.com")
            || host.contains("slack.com")
            || host.contains("posit.cloud")
            || host.contains("kahoot.it")
            || host.contains("webwork")
        {
            return Some(ExternalPlatformKind::Courseware);
        }
    }

    if let Some(lbl) = label.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = lbl.to_ascii_lowercase();
        if lower.contains("gradescope") {
            return Some(ExternalPlatformKind::Gradescope);
        }
        if lower.contains("github") {
            return Some(ExternalPlatformKind::Github);
        }
        if lower.contains("ed discussion") || lower.contains("edstem") || lower.contains("ed stem")
        {
            return Some(ExternalPlatformKind::EdDiscussion);
        }
        if lower.contains("piazza") {
            return Some(ExternalPlatformKind::Piazza);
        }
        if lower.contains("google drive")
            || lower.contains("google docs")
            || lower.contains("google assignments")
        {
            return Some(ExternalPlatformKind::GoogleDrive);
        }
        if lower.contains("onedrive")
            || lower.contains("office 365")
            || lower.contains("sharepoint")
        {
            return Some(ExternalPlatformKind::Onedrive);
        }
        if lower.contains("new quiz") {
            return Some(ExternalPlatformKind::NewQuizzes);
        }
        if lower.contains("harvard business") || lower.contains("hbsp") {
            return Some(ExternalPlatformKind::Hbsp);
        }
        if lower.contains("kaltura")
            || lower.contains("panopto")
            || lower.contains("zoom")
            || lower.contains("echo360")
            || lower.contains("canvas studio")
            || lower.contains("mediaspace")
            || lower.contains("media gallery")
        {
            return Some(ExternalPlatformKind::VideoStream);
        }
        if lower.contains("webassign")
            || lower.contains("pearson")
            || lower.contains("mcgraw")
            || lower.contains("zybooks")
            || lower.contains("vocareum")
            || lower.contains("prairielearn")
            || lower.contains("poll everywhere")
            || lower.contains("pollev")
            || lower.contains("turnitin")
            || lower.contains("perusall")
            || lower.contains("honorlock")
            || lower.contains("qualtrics")
            || lower.contains("catme")
            || lower.contains("voicethread")
            || lower.contains("campuswire")
            || lower.contains("slack")
            || lower.contains("webwork")
            || lower.contains("posit")
        {
            return Some(ExternalPlatformKind::Courseware);
        }
    }

    None
}

/// Decodes Canvas's `/courses/:cid/external_tools/retrieve?...&url=<encoded_target>` wrapper
/// into the underlying external target URL when present.
fn decode_canvas_lti_retrieve_url(raw_url: &str) -> Option<String> {
    let parsed = url::Url::parse(raw_url).ok()?;
    if !parsed.path().contains("/external_tools/retrieve") {
        return None;
    }
    for (k, v) in parsed.query_pairs() {
        if k == "url" {
            let trimmed = v.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Extracts plain-text `http://` and `https://` URLs from free-form text (such as Canvas
/// submission comments, `submitted_url`, or Markdown post replies).
fn extract_plain_urls(text: &str) -> Vec<String> {
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let re =
        URL_RE.get_or_init(|| Regex::new(r#"https?://[^\s<>"'\)\]]+"#).expect("valid url regex"));
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for m in re.find_iter(text) {
        let cleaned = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if !cleaned.is_empty() && seen.insert(cleaned.to_string()) {
            out.push(cleaned.to_string());
        }
    }
    out
}

fn is_same_origin_url(raw_url: &str, institution_base_url: &str) -> bool {
    match (
        url::Url::parse(raw_url),
        url::Url::parse(institution_base_url),
    ) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// Detects Canvas's internal Classic Quiz submission debug string
/// (e.g. `"user: 4505, quiz: 101059, score: 24.0, time: ..."`).
fn is_canvas_quiz_debug_body(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("user:") && lower.contains("quiz:")
}

/// Renders clean Classic Quiz Q&A Markdown from Canvas quiz submissions & questions.
fn render_quiz_qa_markdown(
    quiz: &CanvasQuizData,
    quiz_sub: Option<&CanvasQuizSubmissionData>,
    questions: &[CanvasQuizSubmissionQuestionData],
    md_rel: &str,
    institution_base_url: &str,
) -> String {
    let mut out = String::new();
    out.push_str("## Quiz Submission & Questions\n\n");
    if let Some(sub) = quiz_sub {
        if let Some(attempt) = sub.attempt {
            out.push_str(&format!("- **Attempt:** {attempt}\n"));
        }
        if let Some(score) = sub.kept_score.or(sub.score) {
            match sub.quiz_points_possible.or(quiz.points_possible) {
                Some(pts) => out.push_str(&format!("- **Score:** {score} / {pts}\n")),
                None => out.push_str(&format!("- **Score:** {score}\n")),
            }
        }
        if let Some(ref finished) = sub.finished_at {
            out.push_str(&format!("- **Completed:** {finished}\n"));
        }
        out.push('\n');
    }

    let mut sorted: Vec<&CanvasQuizSubmissionQuestionData> = questions.iter().collect();
    sorted.sort_by_key(|q| (q.position.unwrap_or(i64::MAX), q.id));

    for (idx, q) in sorted.into_iter().enumerate() {
        let num = q.position.unwrap_or((idx + 1) as i64);
        let q_title = q
            .question_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|n| format!("Question {num}: {n}"))
            .unwrap_or_else(|| format!("Question {num}"));
        if let Some(pts) = q.points_possible {
            out.push_str(&format!("### {q_title} ({pts} pts)\n\n"));
        } else {
            out.push_str(&format!("### {q_title}\n\n"));
        }
        if let Some(ref html) = q.question_text {
            let prompt_md = render_canvas_markdown(
                html,
                md_rel,
                Some(institution_base_url),
                &LinkRewriteMap::default(),
            );
            if !prompt_md.trim().is_empty() {
                out.push_str(prompt_md.trim());
                out.push_str("\n\n");
            }
        }
        if let Some(ref ans) = q.answer_text {
            out.push_str(&format!("- **Your Answer:** {ans}\n"));
        }
        if let Some(ref corr) = q.correct {
            out.push_str(&format!("- **Result:** {corr}\n"));
        }
        for comment in &q.comments {
            out.push_str(&format!("- **Feedback:** {comment}\n"));
        }
        out.push('\n');
    }

    out
}

fn is_recently_fetched_within_hours(fetched_at: Option<&str>, hours: i64) -> bool {
    fetched_at
        .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
        .is_some_and(|dt| {
            chrono::Utc::now().signed_duration_since(dt.with_timezone(&chrono::Utc))
                < chrono::Duration::hours(hours)
        })
}

fn format_embedded_canvas_file_unavailable_warning(
    raw_fid: i64,
    label: Option<&str>,
    err: &LockerError,
) -> String {
    match label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(trimmed) => {
            format!("Embedded Canvas file {raw_fid} (\"{trimmed}\") unavailable: {err}")
        }
        None => format!("Embedded Canvas file {raw_fid} unavailable: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_canvas_file_warning_includes_anchor_label_when_present() {
        let err = LockerError::canvas_forbidden("HTTP 403 Forbidden");
        assert_eq!(
            format_embedded_canvas_file_unavailable_warning(
                15120752,
                Some("  Week 4 Lecture Slides.pdf  "),
                &err,
            ),
            "Embedded Canvas file 15120752 (\"Week 4 Lecture Slides.pdf\") unavailable: HTTP 403 Forbidden"
        );
        assert_eq!(
            format_embedded_canvas_file_unavailable_warning(15120752, None, &err),
            "Embedded Canvas file 15120752 unavailable: HTTP 403 Forbidden"
        );
        assert_eq!(
            format_embedded_canvas_file_unavailable_warning(15120752, Some("   "), &err),
            "Embedded Canvas file 15120752 unavailable: HTTP 403 Forbidden"
        );
    }
}
