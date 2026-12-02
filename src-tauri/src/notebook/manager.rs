use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use chrono::Utc;
use tokio::sync::{watch, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::auth::CredentialStore;
use crate::db::{Database, GeminiExportRunRecord, GeminiNotebookItemRecord, GeminiNotebookRecord};
use crate::error::{LockerError, LockerErrorCode, LockerResult};
use crate::models::{
    CourseNotebookStatus, CourseNotebookSummary, CustomGoogleOAuthConfigInput,
    FailedNotebookSource, GeminiAuthStatus, GeminiPlanTier, NotebookAppendPlan,
    NotebookAppendStartRequest, NotebookContentRecipe, NotebookDeliveryMode,
    NotebookExportFinishedEvent, NotebookExportPlan, NotebookExportPlanRequest,
    NotebookExportRunSnapshot, NotebookExportRunStatus, NotebookExportStartRequest,
    NotebookExportStartResult, NotebookRenameResult, NotebookScopeSelection,
};
use crate::notebook::client::{
    classify_error_code, GeminiNotebookClient, NotebookClientConfig, RemoteSource,
    RemoteSourceState, RequestAuth, ERR_CODE_RATE_LIMITED, MAX_NOTEBOOK_TITLE_CHARS,
};
use crate::notebook::events::NotebookEventSink;
use crate::notebook::oauth::{
    GoogleOAuthClient, ERR_CODE_ACCOUNT_UNINITIALIZED, ERR_CODE_AUTH_EXPIRED,
    ERR_CODE_WORKSPACE_NOT_SUPPORTED,
};
use crate::notebook::{
    format_scope_label, NotebookBundlerBackend, PreparedNotebookBatch, PreparedNotebookBundle,
    PreparedSourceContent, PreparedSourcePayload, StoredNotebookRecipe,
};

struct ActiveNotebookRun {
    cancel_token: CancellationToken,
    done_rx: watch::Receiver<bool>,
}

/// RAII guard that guarantees staging directories and temporary merged PDFs are removed
/// on every exit path (success, error, cancellation, or panic).
struct StagingCleanupGuard {
    staging_dir: Option<PathBuf>,
    temp_files: Vec<PathBuf>,
}

impl StagingCleanupGuard {
    fn from_bundle(bundle: &PreparedNotebookBundle) -> Self {
        let mut temp_files = Vec::new();
        for batch in &bundle.batches {
            collect_temp_files(batch, &mut temp_files);
        }
        Self {
            staging_dir: bundle.staging_dir.clone(),
            temp_files,
        }
    }

    fn from_batch(batch: &PreparedNotebookBatch) -> Self {
        let mut temp_files = Vec::new();
        collect_temp_files(batch, &mut temp_files);
        Self {
            staging_dir: None,
            temp_files,
        }
    }
}

impl Drop for StagingCleanupGuard {
    fn drop(&mut self) {
        for path in &self.temp_files {
            let _ = std::fs::remove_file(path);
        }
        if let Some(ref dir) = self.staging_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn collect_temp_files(batch: &PreparedNotebookBatch, out: &mut Vec<PathBuf>) {
    for src in &batch.sources {
        if let PreparedSourceContent::BinaryFile {
            path,
            is_temp_artifact: true,
        } = &src.content
        {
            out.push(path.clone());
        }
    }
}

/// Background manager coordinating Google OAuth 2.0, `notebook.googleapis.com/v1` uploads,
/// Split-into-2 exports, incremental Appends, Local Notebook Pack generation, live status
/// snapshots, and cooperative cancellation.
pub struct NotebookExportManager {
    db: Database,
    credential_store: Arc<dyn CredentialStore>,
    bundler: Arc<dyn NotebookBundlerBackend>,
    events: Arc<dyn NotebookEventSink>,
    oauth: GoogleOAuthClient,
    client_config: NotebookClientConfig,
    snapshot: Arc<RwLock<NotebookExportRunSnapshot>>,
    active_run: Arc<AsyncMutex<Option<ActiveNotebookRun>>>,
    active_oauth_cancel: Arc<AsyncMutex<Option<CancellationToken>>>,
}

impl NotebookExportManager {
    /// Creates a production `NotebookExportManager` targeting Google's live OAuth and
    /// `notebook.googleapis.com/v1` endpoints.
    pub fn new(
        db: Database,
        credential_store: Arc<dyn CredentialStore>,
        bundler: Arc<dyn NotebookBundlerBackend>,
        events: Arc<dyn NotebookEventSink>,
    ) -> LockerResult<Self> {
        let oauth = GoogleOAuthClient::new()?;
        Ok(Self::with_config(
            db,
            credential_store,
            bundler,
            events,
            oauth,
            NotebookClientConfig::default(),
        ))
    }

    /// Creates a `NotebookExportManager` with explicit OAuth endpoints and REST client config
    /// (used for offline Axum mock HTTP tests).
    pub fn with_config(
        db: Database,
        credential_store: Arc<dyn CredentialStore>,
        bundler: Arc<dyn NotebookBundlerBackend>,
        events: Arc<dyn NotebookEventSink>,
        oauth: GoogleOAuthClient,
        client_config: NotebookClientConfig,
    ) -> Self {
        Self {
            db,
            credential_store,
            bundler,
            events,
            oauth,
            client_config,
            snapshot: Arc::new(RwLock::new(NotebookExportRunSnapshot::idle())),
            active_run: Arc::new(AsyncMutex::new(None)),
            active_oauth_cancel: Arc::new(AsyncMutex::new(None)),
        }
    }

    // ========================================================================
    // Google OAuth & Plan Tier Helpers
    // ========================================================================

    pub fn get_auth_status(&self) -> LockerResult<GeminiAuthStatus> {
        self.oauth
            .get_auth_status(&self.db, self.credential_store.as_ref())
    }

    pub async fn connect_google<F>(&self, open_browser: F) -> LockerResult<GeminiAuthStatus>
    where
        F: FnOnce(&str) -> LockerResult<()>,
    {
        let cancel = CancellationToken::new();
        {
            let mut guard = self.active_oauth_cancel.lock().await;
            if let Some(prev) = guard.take() {
                prev.cancel();
            }
            *guard = Some(cancel.clone());
        }

        let res = self
            .oauth
            .connect_google_account(
                &self.db,
                self.credential_store.as_ref(),
                cancel,
                open_browser,
            )
            .await;

        let mut guard = self.active_oauth_cancel.lock().await;
        *guard = None;
        res
    }

    pub fn disconnect_google(&self) -> LockerResult<()> {
        self.oauth
            .disconnect_google_account(&self.db, self.credential_store.as_ref())
    }

    pub fn save_custom_oauth_config(
        &self,
        config: &CustomGoogleOAuthConfigInput,
    ) -> LockerResult<GeminiAuthStatus> {
        self.oauth
            .save_custom_oauth_config(&self.db, self.credential_store.as_ref(), config)
    }

    pub fn clear_custom_oauth_config(&self) -> LockerResult<GeminiAuthStatus> {
        self.oauth
            .clear_custom_oauth_config(&self.db, self.credential_store.as_ref())
    }

    pub fn set_plan_tier(&self, tier: GeminiPlanTier) -> LockerResult<GeminiAuthStatus> {
        self.db.set_gemini_plan_tier(tier)?;
        self.get_auth_status()
    }

    // ========================================================================
    // Planning, Listing & Removal
    // ========================================================================

    pub fn plan_export(
        &self,
        request: &NotebookExportPlanRequest,
    ) -> LockerResult<NotebookExportPlan> {
        self.bundler.plan_export(request)
    }

    pub fn plan_append(
        &self,
        notebook_record_id: &str,
        scope_override: Option<&NotebookScopeSelection>,
        recipe_override: Option<&NotebookContentRecipe>,
    ) -> LockerResult<NotebookAppendPlan> {
        self.bundler
            .plan_append(notebook_record_id, scope_override, recipe_override)
    }

    fn build_course_notebook_summary(&self, rec: GeminiNotebookRecord) -> CourseNotebookSummary {
        let scope_selection = serde_json::from_str::<StoredNotebookRecipe>(&rec.scope_json)
            .map(|stored| stored.scope)
            .unwrap_or_else(|_| NotebookScopeSelection {
                kind: rec.scope_kind,
                ..Default::default()
            });
        let scope_label = format_scope_label(&scope_selection, None);
        let (pending_new_count, pending_modified_count) = self
            .bundler
            .compute_pending_delta(&rec.id)
            .unwrap_or((0, 0));

        CourseNotebookSummary {
            id: rec.id,
            course_id: rec.course_id,
            delivery_mode: rec.delivery_mode,
            title: rec.title,
            web_url: rec.web_url,
            local_pack_path: rec.local_pack_path,
            scope_kind: rec.scope_kind,
            scope_label,
            plan_tier: rec.plan_tier,
            source_count: rec.source_count,
            source_cap: rec.plan_tier.source_cap(),
            total_word_estimate: rec.total_word_estimate,
            status: CourseNotebookStatus::from_str_lossy(&rec.status),
            last_exported_at: rec.last_exported_at,
            created_at: rec.created_at,
            pending_new_count,
            pending_modified_count,
        }
    }

    pub fn list_course_notebooks(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CourseNotebookSummary>> {
        let records = self.db.list_course_gemini_notebooks(course_id)?;
        let summaries = records
            .into_iter()
            .map(|rec| self.build_course_notebook_summary(rec))
            .collect();
        Ok(summaries)
    }

    /// Renames a linked course notebook locally in SQLite and, when the notebook is a cloud
    /// `GeminiApi` notebook and a Google account is connected, sends `PATCH /v1/{name}?updateMask=displayName`
    /// with transparent OAuth token refresh on expiry/401.
    pub async fn rename_course_notebook(
        &self,
        notebook_record_id: &str,
        title: &str,
    ) -> LockerResult<NotebookRenameResult> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(LockerError::invalid_input("Notebook title cannot be empty"));
        }
        let capped_title: String = trimmed.chars().take(MAX_NOTEBOOK_TITLE_CHARS).collect();

        let existing = self
            .db
            .get_gemini_notebook(notebook_record_id)?
            .ok_or_else(|| {
                LockerError::invalid_input(format!(
                    "Linked notebook `{notebook_record_id}` was not found"
                ))
            })?;

        let remote_name = existing
            .remote_notebook_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let remote_updated = if existing.delivery_mode == NotebookDeliveryMode::GeminiApi
            && remote_name.is_some()
            && self.db.get_active_gemini_account()?.is_some()
        {
            let target_remote_name = remote_name.unwrap_or_default();
            let valid_tok = self
                .oauth
                .get_valid_access_token(&self.db, self.credential_store.as_ref(), false)
                .await?;
            let mut auth = RequestAuth::from(&valid_tok);
            let client = GeminiNotebookClient::with_config(self.client_config.clone())?;
            let cancel = CancellationToken::new();

            let patched = GeminiNotebookClient::execute_with_auto_refresh(
                &self.oauth,
                &self.db,
                self.credential_store.as_ref(),
                &mut auth,
                |a| {
                    let c = client.clone();
                    let rn = target_remote_name.clone();
                    let t = capped_title.clone();
                    let tok = cancel.clone();
                    async move { c.update_notebook_display_name(&a, &rn, &t, &tok).await }
                },
            )
            .await?;

            patched.is_some()
        } else {
            false
        };

        self.db
            .update_gemini_notebook_title(&existing.id, &capped_title)?;

        let updated_rec = self.db.get_gemini_notebook(&existing.id)?.ok_or_else(|| {
            LockerError::internal(format!(
                "Notebook `{}` disappeared immediately after rename",
                existing.id
            ))
        })?;
        let notebook = self.build_course_notebook_summary(updated_rec);

        Ok(NotebookRenameResult {
            notebook,
            remote_updated,
        })
    }

    pub fn remove_course_notebook(&self, notebook_record_id: &str) -> LockerResult<()> {
        self.db.delete_gemini_notebook(notebook_record_id)
    }

    // ========================================================================
    // Active Export Status & Cooperative Cancellation
    // ========================================================================

    pub fn get_export_status(&self) -> NotebookExportRunSnapshot {
        self.snapshot
            .read()
            .expect("notebook export snapshot lock poisoned")
            .clone()
    }

    pub async fn cancel_export(&self) -> LockerResult<()> {
        let guard = self.active_run.lock().await;
        if let Some(ref active) = *guard {
            active.cancel_token.cancel();
        }
        Ok(())
    }

    /// Awaits completion of any currently running background export/append task (returns
    /// immediately if idle). Primarily useful for deterministic integration tests.
    pub async fn wait_for_idle(&self) {
        let mut rx = {
            let guard = self.active_run.lock().await;
            match *guard {
                Some(ref active) => active.done_rx.clone(),
                None => return,
            }
        };
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    // ========================================================================
    // Background Export & Incremental Append Execution
    // ========================================================================

    /// Starts a new Gemini Notebook export (Direct OAuth API or Local Notebook Pack, including
    /// Split-into-2 when the bundler returns 2 batches).
    pub async fn start_export(
        &self,
        request: NotebookExportStartRequest,
    ) -> LockerResult<NotebookExportStartResult> {
        if request.title.trim().is_empty() {
            return Err(LockerError::invalid_input("Notebook title cannot be empty"));
        }

        let mut active_guard = self.active_run.lock().await;
        ensure_no_active_run(&active_guard)?;

        let active_account_id = if request.delivery_mode == NotebookDeliveryMode::GeminiApi {
            let acct = self.db.get_active_gemini_account()?.ok_or_else(|| {
                LockerError::auth_required(
                    "Sign in with a personal @gmail.com account to create a Gemini Notebook",
                )
            })?;
            Some(acct.id)
        } else {
            None
        };

        let bundler = Arc::clone(&self.bundler);
        let req_clone = request.clone();
        let bundle = tokio::task::spawn_blocking(move || bundler.materialize_export(&req_clone))
            .await
            .map_err(|err| {
                LockerError::internal("Notebook bundler task failed unexpectedly")
                    .with_details(err.to_string())
            })??;
        let staging_guard = StagingCleanupGuard::from_bundle(&bundle);

        let total_sources: usize = bundle.batches.iter().map(|b| b.sources.len()).sum();
        if bundle.batches.is_empty() || total_sources == 0 {
            drop(staging_guard);
            return Err(LockerError::invalid_input(
                "No exportable sources were selected for this notebook",
            ));
        }

        let run_id = Uuid::new_v4().to_string();
        let started_at = Utc::now().to_rfc3339();
        let initial_title = bundle.batches[0].title.clone();

        match request.delivery_mode {
            NotebookDeliveryMode::LocalPack => {
                // Local pack runs fast on local disk via spawn_blocking while still updating
                // snapshot and emitting canonical progress + finished events.
                let cancel_token = CancellationToken::new();
                let (done_tx, done_rx) = watch::channel(false);
                *active_guard = Some(ActiveNotebookRun {
                    cancel_token: cancel_token.clone(),
                    done_rx,
                });
                drop(active_guard);

                update_and_emit_snapshot(
                    &self.snapshot,
                    self.events.as_ref(),
                    NotebookExportRunSnapshot {
                        run_id: Some(run_id.clone()),
                        course_id: Some(request.course_id),
                        delivery_mode: Some(NotebookDeliveryMode::LocalPack),
                        notebook_title: Some(initial_title),
                        status: NotebookExportRunStatus::Preparing,
                        sources_done: 0,
                        sources_total: total_sources,
                        active_source_label: Some("Writing Notebook Pack to disk...".into()),
                        started_at: Some(started_at.clone()),
                        ..NotebookExportRunSnapshot::idle()
                    },
                );

                let local_res = self
                    .execute_local_pack_batches(
                        &run_id,
                        request.course_id,
                        &bundle.batches,
                        request.local_target_dir.as_deref(),
                        None,
                        &started_at,
                        &cancel_token,
                    )
                    .await;

                drop(staging_guard);
                {
                    let mut guard = self.active_run.lock().await;
                    *guard = None;
                }
                let _ = done_tx.send(true);

                let notebook_record_ids = local_res?;
                Ok(NotebookExportStartResult {
                    run_id,
                    delivery_mode: NotebookDeliveryMode::LocalPack,
                    notebook_record_ids,
                })
            }

            NotebookDeliveryMode::GeminiApi => {
                let client = GeminiNotebookClient::with_config(self.client_config.clone())?;
                let multi_batch = bundle.batches.len() > 1;
                let mut prepared_batches = Vec::with_capacity(bundle.batches.len());
                let mut notebook_record_ids = Vec::with_capacity(bundle.batches.len());

                for (idx, batch) in bundle.batches.into_iter().enumerate() {
                    let nb_record_id = Uuid::new_v4().to_string();
                    let export_run_id = if multi_batch {
                        format!("{run_id}-part-{}", idx + 1)
                    } else {
                        run_id.clone()
                    };
                    let scope_json = serde_json::to_string(&StoredNotebookRecipe {
                        scope: batch.scope.clone(),
                        recipe: batch.recipe.clone(),
                        overflow_strategy: batch.overflow_strategy,
                    })?;

                    self.db.insert_gemini_notebook(&GeminiNotebookRecord {
                        id: nb_record_id.clone(),
                        course_id: request.course_id,
                        gemini_account_id: active_account_id.clone(),
                        delivery_mode: NotebookDeliveryMode::GeminiApi,
                        remote_notebook_name: None,
                        remote_notebook_id: None,
                        web_url: None,
                        local_pack_path: None,
                        title: batch.title.clone(),
                        scope_kind: batch.scope.kind,
                        scope_json,
                        plan_tier: batch.plan_tier,
                        source_count: 0,
                        total_word_estimate: 0,
                        status: CourseNotebookStatus::Creating.as_str().to_string(),
                        last_exported_at: None,
                        created_at: started_at.clone(),
                    })?;

                    let warnings_json = if batch.warnings.is_empty() {
                        None
                    } else {
                        serde_json::to_string(&batch.warnings).ok()
                    };
                    self.db.insert_gemini_export_run(&GeminiExportRunRecord {
                        id: export_run_id.clone(),
                        notebook_record_id: nb_record_id.clone(),
                        course_id: request.course_id,
                        operation: "create".to_string(),
                        status: "running".to_string(),
                        sources_planned: batch.sources.len() as i64,
                        sources_uploaded: 0,
                        sources_failed: 0,
                        warnings_json,
                        error_message: None,
                        started_at: started_at.clone(),
                        finished_at: None,
                    })?;

                    notebook_record_ids.push(nb_record_id.clone());
                    prepared_batches.push(CreateBatchJob {
                        notebook_record_id: nb_record_id,
                        export_run_id,
                        batch,
                    });
                }

                let cancel_token = CancellationToken::new();
                let (done_tx, done_rx) = watch::channel(false);
                *active_guard = Some(ActiveNotebookRun {
                    cancel_token: cancel_token.clone(),
                    done_rx,
                });

                update_and_emit_snapshot(
                    &self.snapshot,
                    self.events.as_ref(),
                    NotebookExportRunSnapshot {
                        run_id: Some(run_id.clone()),
                        course_id: Some(request.course_id),
                        delivery_mode: Some(NotebookDeliveryMode::GeminiApi),
                        notebook_title: Some(initial_title),
                        status: NotebookExportRunStatus::Preparing,
                        sources_done: 0,
                        sources_total: total_sources,
                        active_source_label: Some("Connecting to Gemini Notebook...".into()),
                        started_at: Some(started_at.clone()),
                        ..NotebookExportRunSnapshot::idle()
                    },
                );

                let ctx = BackgroundTaskContext {
                    run_id: run_id.clone(),
                    course_id: request.course_id,
                    db: self.db.clone(),
                    credential_store: Arc::clone(&self.credential_store),
                    events: Arc::clone(&self.events),
                    oauth: self.oauth.clone(),
                    client,
                    snapshot: Arc::clone(&self.snapshot),
                    active_run: Arc::clone(&self.active_run),
                    cancel_token,
                    done_tx,
                };

                tokio::spawn(async move {
                    let _staging_guard = staging_guard;
                    run_direct_create_task(ctx, prepared_batches).await;
                });

                Ok(NotebookExportStartResult {
                    run_id,
                    delivery_mode: NotebookDeliveryMode::GeminiApi,
                    notebook_record_ids,
                })
            }
        }
    }

    /// Starts an incremental Append run adding newly arrived (and optional user-approved
    /// modified) sources into an existing linked notebook.
    pub async fn start_append(
        &self,
        request: NotebookAppendStartRequest,
    ) -> LockerResult<NotebookExportStartResult> {
        let existing = self
            .db
            .get_gemini_notebook(&request.notebook_record_id)?
            .ok_or_else(|| {
                LockerError::invalid_input(format!(
                    "Linked notebook `{}` was not found",
                    request.notebook_record_id
                ))
            })?;

        let delivery_mode = request
            .delivery_mode_override
            .unwrap_or(existing.delivery_mode);

        let mut active_guard = self.active_run.lock().await;
        ensure_no_active_run(&active_guard)?;

        if delivery_mode == NotebookDeliveryMode::GeminiApi {
            if existing
                .remote_notebook_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err(LockerError::invalid_input(
                    "This notebook does not have a remote Gemini Notebook ID and can only be exported locally",
                ));
            }
            if self.db.get_active_gemini_account()?.is_none() {
                return Err(LockerError::auth_required(
                    "Sign in with a personal @gmail.com account to sync new sources to Gemini Notebook",
                ));
            }
        }

        let scope_expanded = request.scope_override.is_some() || request.recipe_override.is_some();

        let bundler = Arc::clone(&self.bundler);
        let req_clone = request.clone();
        let batch = tokio::task::spawn_blocking(move || bundler.materialize_append(&req_clone))
            .await
            .map_err(|err| {
                LockerError::internal("Notebook append bundler task failed unexpectedly")
                    .with_details(err.to_string())
            })??;
        let staging_guard = StagingCleanupGuard::from_batch(&batch);

        if batch.sources.is_empty() {
            drop(staging_guard);
            return Err(LockerError::invalid_input(
                "No new or modified sources found to append to this notebook",
            ));
        }

        let run_id = Uuid::new_v4().to_string();
        let started_at = Utc::now().to_rfc3339();
        let total_sources = batch.sources.len();

        match delivery_mode {
            NotebookDeliveryMode::LocalPack => {
                let updated_scope_meta = if scope_expanded {
                    let stored = StoredNotebookRecipe {
                        scope: batch.scope.clone(),
                        recipe: batch.recipe.clone(),
                        overflow_strategy: batch.overflow_strategy,
                    };
                    let scope_label = format_scope_label(&stored.scope, None);
                    let scope_json = serde_json::to_string(&stored)?;
                    Some((stored.scope.kind, scope_label, scope_json))
                } else {
                    None
                };

                let cancel_token = CancellationToken::new();
                let (done_tx, done_rx) = watch::channel(false);
                *active_guard = Some(ActiveNotebookRun {
                    cancel_token: cancel_token.clone(),
                    done_rx,
                });
                drop(active_guard);

                update_and_emit_snapshot(
                    &self.snapshot,
                    self.events.as_ref(),
                    NotebookExportRunSnapshot {
                        run_id: Some(run_id.clone()),
                        course_id: Some(existing.course_id),
                        delivery_mode: Some(NotebookDeliveryMode::LocalPack),
                        notebook_title: Some(existing.title.clone()),
                        status: NotebookExportRunStatus::Preparing,
                        sources_done: 0,
                        sources_total: total_sources,
                        active_source_label: Some("Writing Notebook Pack update...".into()),
                        started_at: Some(started_at.clone()),
                        ..NotebookExportRunSnapshot::idle()
                    },
                );

                let local_res = self
                    .execute_local_pack_batches(
                        &run_id,
                        existing.course_id,
                        &[batch],
                        request.local_target_dir.as_deref(),
                        Some(&existing.id),
                        &started_at,
                        &cancel_token,
                    )
                    .await;

                drop(staging_guard);
                {
                    let mut guard = self.active_run.lock().await;
                    *guard = None;
                }
                let _ = done_tx.send(true);

                let notebook_record_ids = local_res?;
                if let Some((scope_kind, scope_label, scope_json)) = updated_scope_meta {
                    self.db.update_gemini_notebook_scope(
                        &existing.id,
                        scope_kind,
                        &scope_label,
                        &scope_json,
                    )?;
                }
                Ok(NotebookExportStartResult {
                    run_id,
                    delivery_mode: NotebookDeliveryMode::LocalPack,
                    notebook_record_ids,
                })
            }

            NotebookDeliveryMode::GeminiApi => {
                let client = GeminiNotebookClient::with_config(self.client_config.clone())?;
                let remote_notebook_name =
                    existing.remote_notebook_name.clone().unwrap_or_default();
                let warnings_json = if batch.warnings.is_empty() {
                    None
                } else {
                    serde_json::to_string(&batch.warnings).ok()
                };
                self.db.insert_gemini_export_run(&GeminiExportRunRecord {
                    id: run_id.clone(),
                    notebook_record_id: existing.id.clone(),
                    course_id: existing.course_id,
                    operation: "append".to_string(),
                    status: "running".to_string(),
                    sources_planned: total_sources as i64,
                    sources_uploaded: 0,
                    sources_failed: 0,
                    warnings_json,
                    error_message: None,
                    started_at: started_at.clone(),
                    finished_at: None,
                })?;

                let cancel_token = CancellationToken::new();
                let (done_tx, done_rx) = watch::channel(false);
                *active_guard = Some(ActiveNotebookRun {
                    cancel_token: cancel_token.clone(),
                    done_rx,
                });

                update_and_emit_snapshot(
                    &self.snapshot,
                    self.events.as_ref(),
                    NotebookExportRunSnapshot {
                        run_id: Some(run_id.clone()),
                        course_id: Some(existing.course_id),
                        delivery_mode: Some(NotebookDeliveryMode::GeminiApi),
                        notebook_title: Some(existing.title.clone()),
                        status: NotebookExportRunStatus::Preparing,
                        sources_done: 0,
                        sources_total: total_sources,
                        active_source_label: Some("Connecting to Gemini Notebook...".into()),
                        web_urls: existing.web_url.clone().into_iter().collect(),
                        started_at: Some(started_at.clone()),
                        ..NotebookExportRunSnapshot::idle()
                    },
                );

                let ctx = BackgroundTaskContext {
                    run_id: run_id.clone(),
                    course_id: existing.course_id,
                    db: self.db.clone(),
                    credential_store: Arc::clone(&self.credential_store),
                    events: Arc::clone(&self.events),
                    oauth: self.oauth.clone(),
                    client,
                    snapshot: Arc::clone(&self.snapshot),
                    active_run: Arc::clone(&self.active_run),
                    cancel_token,
                    done_tx,
                };

                let nb_id = existing.id.clone();
                tokio::spawn(async move {
                    let _staging_guard = staging_guard;
                    run_direct_append_task(
                        ctx,
                        existing,
                        remote_notebook_name,
                        batch,
                        scope_expanded,
                    )
                    .await;
                });

                Ok(NotebookExportStartResult {
                    run_id,
                    delivery_mode: NotebookDeliveryMode::GeminiApi,
                    notebook_record_ids: vec![nb_id],
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_local_pack_batches(
        &self,
        run_id: &str,
        course_id: i64,
        batches: &[PreparedNotebookBatch],
        target_dir: Option<&str>,
        existing_notebook_record_id: Option<&str>,
        started_at: &str,
        cancel_token: &CancellationToken,
    ) -> LockerResult<Vec<String>> {
        let mut notebook_record_ids = Vec::with_capacity(batches.len());
        let mut local_pack_paths = Vec::with_capacity(batches.len());
        let mut total_written = 0usize;
        let multi_batch = batches.len() > 1;

        for (idx, batch) in batches.iter().enumerate() {
            if cancel_token.is_cancelled() {
                let finished_at = Utc::now().to_rfc3339();
                finalize_snapshot_and_emit(
                    &self.snapshot,
                    self.events.as_ref(),
                    run_id,
                    course_id,
                    NotebookDeliveryMode::LocalPack,
                    NotebookExportRunStatus::Cancelled,
                    &notebook_record_ids,
                    Vec::new(),
                    local_pack_paths,
                    total_written,
                    0,
                    Vec::new(),
                    None,
                    Some("Local Notebook Pack export was cancelled".into()),
                    &finished_at,
                );
                return Ok(notebook_record_ids);
            }

            let per_batch_target = target_dir.map(|base| {
                if multi_batch {
                    PathBuf::from(base).join(format!("Part {}", idx + 1))
                } else {
                    PathBuf::from(base)
                }
            });
            let bundler = Arc::clone(&self.bundler);
            let batch_clone = batch.clone();
            let existing_id_owned = existing_notebook_record_id.map(ToOwned::to_owned);

            let write_res = tokio::task::spawn_blocking(move || {
                bundler.write_local_pack(
                    course_id,
                    &batch_clone,
                    per_batch_target.as_deref(),
                    existing_id_owned.as_deref(),
                )
            })
            .await
            .map_err(|err| {
                LockerError::internal("Local pack export task failed unexpectedly")
                    .with_details(err.to_string())
            })?;

            match write_res {
                Ok(pack) => {
                    let export_run_id = if multi_batch {
                        format!("{run_id}-part-{}", idx + 1)
                    } else {
                        run_id.to_string()
                    };
                    let finished_now = Utc::now().to_rfc3339();
                    let warnings_json = if pack.warnings.is_empty() {
                        None
                    } else {
                        serde_json::to_string(&pack.warnings).ok()
                    };
                    let _ = self.db.insert_gemini_export_run(&GeminiExportRunRecord {
                        id: export_run_id,
                        notebook_record_id: pack.notebook_record_id.clone(),
                        course_id,
                        operation: "local_pack".to_string(),
                        status: "completed".to_string(),
                        sources_planned: batch.sources.len() as i64,
                        sources_uploaded: pack.files_written as i64,
                        sources_failed: 0,
                        warnings_json,
                        error_message: None,
                        started_at: started_at.to_string(),
                        finished_at: Some(finished_now),
                    });

                    notebook_record_ids.push(pack.notebook_record_id);
                    local_pack_paths.push(pack.output_dir.to_string_lossy().to_string());
                    total_written += pack.files_written;
                }
                Err(err) => {
                    let finished_at = Utc::now().to_rfc3339();
                    finalize_snapshot_and_emit(
                        &self.snapshot,
                        self.events.as_ref(),
                        run_id,
                        course_id,
                        NotebookDeliveryMode::LocalPack,
                        NotebookExportRunStatus::Failed,
                        &notebook_record_ids,
                        Vec::new(),
                        local_pack_paths,
                        total_written,
                        batch.sources.len(),
                        Vec::new(),
                        classify_error_code(&err),
                        Some(err.to_string()),
                        &finished_at,
                    );
                    return Err(err);
                }
            }
        }

        let finished_at = Utc::now().to_rfc3339();
        finalize_snapshot_and_emit(
            &self.snapshot,
            self.events.as_ref(),
            run_id,
            course_id,
            NotebookDeliveryMode::LocalPack,
            NotebookExportRunStatus::Completed,
            &notebook_record_ids,
            Vec::new(),
            local_pack_paths,
            total_written,
            0,
            Vec::new(),
            None,
            None,
            &finished_at,
        );

        Ok(notebook_record_ids)
    }
}

struct CreateBatchJob {
    notebook_record_id: String,
    export_run_id: String,
    batch: PreparedNotebookBatch,
}

struct BackgroundTaskContext {
    run_id: String,
    course_id: i64,
    db: Database,
    credential_store: Arc<dyn CredentialStore>,
    events: Arc<dyn NotebookEventSink>,
    oauth: GoogleOAuthClient,
    client: GeminiNotebookClient,
    snapshot: Arc<RwLock<NotebookExportRunSnapshot>>,
    active_run: Arc<AsyncMutex<Option<ActiveNotebookRun>>>,
    cancel_token: CancellationToken,
    done_tx: watch::Sender<bool>,
}

async fn run_direct_create_task(ctx: BackgroundTaskContext, jobs: Vec<CreateBatchJob>) {
    let notebook_record_ids: Vec<String> =
        jobs.iter().map(|j| j.notebook_record_id.clone()).collect();
    let mut web_urls: Vec<String> = Vec::new();
    let mut failed_sources: Vec<FailedNotebookSource> = Vec::new();
    let mut total_uploaded = 0usize;
    let mut total_failed = 0usize;
    let mut total_processed = 0usize;
    let mut fatal_error_code: Option<String> = None;
    let mut fatal_error_message: Option<String> = None;
    let mut was_cancelled = false;

    let mut auth = match ctx
        .oauth
        .get_valid_access_token(&ctx.db, ctx.credential_store.as_ref(), false)
        .await
    {
        Ok(tok) => RequestAuth::from(&tok),
        Err(err) => {
            let err_code = classify_error_code(&err);
            let err_msg = err.to_string();
            let now = Utc::now().to_rfc3339();
            for job in &jobs {
                let _ = ctx.db.update_gemini_notebook_status(
                    &job.notebook_record_id,
                    CourseNotebookStatus::Failed.as_str(),
                    None,
                    None,
                    None,
                    None,
                    0,
                    0,
                    Some(&now),
                );
                let _ = ctx.db.finish_gemini_export_run(
                    &job.export_run_id,
                    "failed",
                    0,
                    job.batch.sources.len() as i64,
                    None,
                    Some(&err_msg),
                    &now,
                );
            }
            finish_background_run(
                &ctx,
                NotebookExportRunStatus::Failed,
                &notebook_record_ids,
                web_urls,
                0,
                jobs.iter().map(|j| j.batch.sources.len()).sum(),
                failed_sources,
                err_code,
                Some(err_msg),
            )
            .await;
            return;
        }
    };

    for job in &jobs {
        if ctx.cancel_token.is_cancelled() {
            was_cancelled = true;
            let now = Utc::now().to_rfc3339();
            let _ = ctx.db.update_gemini_notebook_status(
                &job.notebook_record_id,
                CourseNotebookStatus::Failed.as_str(),
                None,
                None,
                None,
                None,
                0,
                0,
                Some(&now),
            );
            let _ = ctx.db.finish_gemini_export_run(
                &job.export_run_id,
                "cancelled",
                0,
                0,
                None,
                Some("Cancelled before notebook creation"),
                &now,
            );
            continue;
        }

        if fatal_error_code.is_some() {
            let now = Utc::now().to_rfc3339();
            let _ = ctx.db.update_gemini_notebook_status(
                &job.notebook_record_id,
                CourseNotebookStatus::Failed.as_str(),
                None,
                None,
                None,
                None,
                0,
                0,
                Some(&now),
            );
            let _ = ctx.db.finish_gemini_export_run(
                &job.export_run_id,
                "failed",
                0,
                job.batch.sources.len() as i64,
                None,
                fatal_error_message.as_deref(),
                &now,
            );
            continue;
        }

        mutate_and_emit_snapshot(&ctx.snapshot, ctx.events.as_ref(), |snap| {
            snap.notebook_title = Some(job.batch.title.clone());
            snap.status = NotebookExportRunStatus::Uploading;
            snap.active_source_label = Some(format!("Creating \"{}\"...", job.batch.title));
            snap.retry_wait_seconds = None;
        });

        let rl_cb = make_rate_limit_callback(&ctx.snapshot, &ctx.events);
        let title = job.batch.title.clone();
        let create_res = GeminiNotebookClient::execute_with_auto_refresh(
            &ctx.oauth,
            &ctx.db,
            ctx.credential_store.as_ref(),
            &mut auth,
            |a| {
                let c = ctx.client.clone();
                let cancel = ctx.cancel_token.clone();
                let t = title.clone();
                let cb = Arc::clone(&rl_cb);
                async move { c.create_notebook(&a, &t, &cancel, Some(cb.as_ref())).await }
            },
        )
        .await;

        let remote_nb = match create_res {
            Ok(nb) => nb,
            Err(err)
                if err.code() == LockerErrorCode::Cancelled || ctx.cancel_token.is_cancelled() =>
            {
                was_cancelled = true;
                let now = Utc::now().to_rfc3339();
                let _ = ctx.db.update_gemini_notebook_status(
                    &job.notebook_record_id,
                    CourseNotebookStatus::Failed.as_str(),
                    None,
                    None,
                    None,
                    None,
                    0,
                    0,
                    Some(&now),
                );
                let _ = ctx.db.finish_gemini_export_run(
                    &job.export_run_id,
                    "cancelled",
                    0,
                    0,
                    None,
                    Some("Export cancelled"),
                    &now,
                );
                break;
            }
            Err(err) => {
                let code = classify_error_code(&err);
                let msg = err.to_string();
                let now = Utc::now().to_rfc3339();
                let _ = ctx.db.update_gemini_notebook_status(
                    &job.notebook_record_id,
                    CourseNotebookStatus::Failed.as_str(),
                    None,
                    None,
                    None,
                    None,
                    0,
                    0,
                    Some(&now),
                );
                let _ = ctx.db.finish_gemini_export_run(
                    &job.export_run_id,
                    "failed",
                    0,
                    job.batch.sources.len() as i64,
                    None,
                    Some(&msg),
                    &now,
                );
                total_failed += job.batch.sources.len();
                fatal_error_code = code;
                fatal_error_message = Some(msg);
                continue;
            }
        };

        let remote_id = remote_nb.notebook_id();
        let web_url = remote_nb.web_url();
        web_urls.push(web_url.clone());

        let _ = ctx.db.update_gemini_notebook_status(
            &job.notebook_record_id,
            CourseNotebookStatus::Creating.as_str(),
            Some(&remote_nb.name),
            Some(&remote_id),
            Some(&web_url),
            None,
            0,
            0,
            None,
        );
        mutate_and_emit_snapshot(&ctx.snapshot, ctx.events.as_ref(), |snap| {
            snap.web_urls = web_urls.clone();
        });

        let batch_outcome = upload_sources_for_notebook(
            &ctx,
            &mut auth,
            &job.notebook_record_id,
            &remote_nb.name,
            &job.batch.sources,
            0,
            0,
            &mut total_processed,
            &mut failed_sources,
        )
        .await;

        total_uploaded += batch_outcome.uploaded;
        total_failed += batch_outcome.failed;
        if batch_outcome.cancelled {
            was_cancelled = true;
        }
        if batch_outcome.fatal_error_code.is_some() {
            fatal_error_code = batch_outcome.fatal_error_code;
            fatal_error_message = batch_outcome.fatal_error_message;
        }

        let now = Utc::now().to_rfc3339();
        let nb_status = derive_notebook_status(
            batch_outcome.uploaded,
            batch_outcome.failed,
            batch_outcome.cancelled,
        );
        let run_status_str = derive_export_run_status_str(
            batch_outcome.uploaded,
            batch_outcome.failed,
            batch_outcome.cancelled,
        );

        let _ = ctx.db.update_gemini_notebook_status(
            &job.notebook_record_id,
            nb_status.as_str(),
            None,
            None,
            None,
            None,
            batch_outcome.uploaded as i64,
            batch_outcome.uploaded_words as i64,
            Some(&now),
        );
        let warnings_json = if job.batch.warnings.is_empty() {
            None
        } else {
            serde_json::to_string(&job.batch.warnings).ok()
        };
        let _ = ctx.db.finish_gemini_export_run(
            &job.export_run_id,
            run_status_str,
            batch_outcome.uploaded as i64,
            batch_outcome.failed as i64,
            warnings_json.as_deref(),
            fatal_error_message.as_deref(),
            &now,
        );
    }

    let overall_status = derive_overall_run_status(
        total_uploaded,
        total_failed,
        was_cancelled,
        fatal_error_code.is_some() || fatal_error_message.is_some(),
    );

    finish_background_run(
        &ctx,
        overall_status,
        &notebook_record_ids,
        web_urls,
        total_uploaded,
        total_failed,
        failed_sources,
        fatal_error_code,
        fatal_error_message,
    )
    .await;
}

async fn run_direct_append_task(
    ctx: BackgroundTaskContext,
    existing: GeminiNotebookRecord,
    remote_notebook_name: String,
    batch: PreparedNotebookBatch,
    scope_expanded: bool,
) {
    let notebook_record_ids = vec![existing.id.clone()];
    let web_urls: Vec<String> = existing.web_url.clone().into_iter().collect();
    let mut failed_sources: Vec<FailedNotebookSource> = Vec::new();
    let mut total_processed = 0usize;

    let mut auth = match ctx
        .oauth
        .get_valid_access_token(&ctx.db, ctx.credential_store.as_ref(), false)
        .await
    {
        Ok(tok) => RequestAuth::from(&tok),
        Err(err) => {
            let err_code = classify_error_code(&err);
            let err_msg = err.to_string();
            let now = Utc::now().to_rfc3339();
            let _ = ctx.db.finish_gemini_export_run(
                &ctx.run_id,
                "failed",
                0,
                batch.sources.len() as i64,
                None,
                Some(&err_msg),
                &now,
            );
            finish_background_run(
                &ctx,
                NotebookExportRunStatus::Failed,
                &notebook_record_ids,
                web_urls,
                0,
                batch.sources.len(),
                failed_sources,
                err_code,
                Some(err_msg),
            )
            .await;
            return;
        }
    };

    let outcome = upload_sources_for_notebook(
        &ctx,
        &mut auth,
        &existing.id,
        &remote_notebook_name,
        &batch.sources,
        existing.source_count.max(0) as usize,
        existing.total_word_estimate.max(0) as u64,
        &mut total_processed,
        &mut failed_sources,
    )
    .await;

    let now = Utc::now().to_rfc3339();
    let new_source_count = existing.source_count + outcome.uploaded as i64;
    let new_word_estimate = existing.total_word_estimate + outcome.uploaded_words as i64;
    let nb_status =
        if outcome.failed == 0 && !outcome.cancelled && outcome.fatal_error_code.is_none() {
            CourseNotebookStatus::Synced
        } else if new_source_count > 0 {
            CourseNotebookStatus::Partial
        } else {
            CourseNotebookStatus::Failed
        };

    let _ = ctx.db.update_gemini_notebook_status(
        &existing.id,
        nb_status.as_str(),
        None,
        None,
        None,
        None,
        new_source_count,
        new_word_estimate,
        Some(&now),
    );
    if scope_expanded
        && (outcome.uploaded > 0
            || (outcome.failed == 0 && !outcome.cancelled && outcome.fatal_error_code.is_none()))
    {
        let stored_recipe = StoredNotebookRecipe {
            scope: batch.scope.clone(),
            recipe: batch.recipe.clone(),
            overflow_strategy: batch.overflow_strategy,
        };
        if let Ok(scope_json) = serde_json::to_string(&stored_recipe) {
            let scope_label = format_scope_label(&stored_recipe.scope, None);
            if let Err(err) = ctx.db.update_gemini_notebook_scope(
                &existing.id,
                stored_recipe.scope.kind,
                &scope_label,
                &scope_json,
            ) {
                tracing::warn!(error = %err, "Failed to persist expanded notebook scope");
            }
        }
    }
    let warnings_json = if batch.warnings.is_empty() {
        None
    } else {
        serde_json::to_string(&batch.warnings).ok()
    };
    let run_status_str =
        derive_export_run_status_str(outcome.uploaded, outcome.failed, outcome.cancelled);
    let _ = ctx.db.finish_gemini_export_run(
        &ctx.run_id,
        run_status_str,
        outcome.uploaded as i64,
        outcome.failed as i64,
        warnings_json.as_deref(),
        outcome.fatal_error_message.as_deref(),
        &now,
    );

    let overall_status = derive_overall_run_status(
        outcome.uploaded,
        outcome.failed,
        outcome.cancelled,
        outcome.fatal_error_code.is_some() || outcome.fatal_error_message.is_some(),
    );

    finish_background_run(
        &ctx,
        overall_status,
        &notebook_record_ids,
        web_urls,
        outcome.uploaded,
        outcome.failed,
        failed_sources,
        outcome.fatal_error_code,
        outcome.fatal_error_message,
    )
    .await;
}

struct BatchUploadOutcome {
    uploaded: usize,
    failed: usize,
    uploaded_words: u64,
    cancelled: bool,
    fatal_error_code: Option<String>,
    fatal_error_message: Option<String>,
}

#[allow(clippy::too_many_arguments)]
async fn upload_sources_for_notebook(
    ctx: &BackgroundTaskContext,
    auth: &mut RequestAuth,
    notebook_record_id: &str,
    remote_notebook_name: &str,
    sources: &[PreparedSourcePayload],
    base_source_count: usize,
    base_word_count: u64,
    global_processed: &mut usize,
    failed_sources: &mut Vec<FailedNotebookSource>,
) -> BatchUploadOutcome {
    let mut uploaded = 0usize;
    let mut failed = 0usize;
    let mut uploaded_words = 0u64;
    let mut cancelled = false;
    let mut fatal_error_code: Option<String> = None;
    let mut fatal_error_message: Option<String> = None;
    let mut processing_sources: Vec<(String, String)> = Vec::new();

    for source in sources {
        if ctx.cancel_token.is_cancelled() {
            cancelled = true;
            break;
        }

        mutate_and_emit_snapshot(&ctx.snapshot, ctx.events.as_ref(), |snap| {
            snap.status = NotebookExportRunStatus::Uploading;
            snap.active_source_label = Some(source.display_name.clone());
            snap.retry_wait_seconds = None;
            snap.error_code = None;
        });

        let rl_cb = make_rate_limit_callback(&ctx.snapshot, &ctx.events);
        let upload_res = upload_single_source(ctx, auth, remote_notebook_name, source, rl_cb).await;

        match upload_res {
            Ok(remote_src) => {
                uploaded += 1;
                uploaded_words += source.estimated_words;
                *global_processed += 1;

                // Immediately checkpoint constituents in SQLite so mid-upload cancellation
                // preserves all already-uploaded sources for zero-duplication resume.
                let exported_at = Utc::now().to_rfc3339();
                let item_records: Vec<GeminiNotebookItemRecord> = source
                    .constituents
                    .iter()
                    .map(|c| GeminiNotebookItemRecord {
                        id: 0,
                        notebook_record_id: notebook_record_id.to_string(),
                        item_kind: c.item_kind.clone(),
                        item_id: c.item_id.clone(),
                        content_hash: c.content_hash.clone(),
                        bundle_group_key: c.bundle_group_key.clone(),
                        remote_source_name: Some(remote_src.name.clone()),
                        exported_filename: source.display_name.clone(),
                        exported_at: exported_at.clone(),
                    })
                    .collect();
                if let Err(err) = ctx
                    .db
                    .upsert_gemini_notebook_items(notebook_record_id, &item_records)
                {
                    tracing::warn!(error = %err, "Failed to checkpoint uploaded notebook item");
                }
                let _ = ctx.db.update_gemini_notebook_status(
                    notebook_record_id,
                    CourseNotebookStatus::Creating.as_str(),
                    None,
                    None,
                    None,
                    None,
                    (base_source_count + uploaded) as i64,
                    (base_word_count + uploaded_words) as i64,
                    Some(&exported_at),
                );

                if remote_src.state == RemoteSourceState::Processing {
                    processing_sources.push((remote_src.name, source.display_name.clone()));
                }

                mutate_and_emit_snapshot(&ctx.snapshot, ctx.events.as_ref(), |snap| {
                    snap.status = NotebookExportRunStatus::Uploading;
                    snap.sources_done = *global_processed;
                    snap.retry_wait_seconds = None;
                    snap.error_code = None;
                });
            }
            Err(err)
                if err.code() == LockerErrorCode::Cancelled || ctx.cancel_token.is_cancelled() =>
            {
                cancelled = true;
                break;
            }
            Err(err) => {
                let code = classify_error_code(&err);
                let reason = err.to_string();
                failed += 1;
                *global_processed += 1;
                failed_sources.push(FailedNotebookSource {
                    display_name: source.display_name.clone(),
                    reason: reason.clone(),
                });

                mutate_and_emit_snapshot(&ctx.snapshot, ctx.events.as_ref(), |snap| {
                    snap.sources_done = *global_processed;
                    snap.failed_sources = failed_sources.clone();
                });

                if matches!(
                    code.as_deref(),
                    Some(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
                        | Some(ERR_CODE_ACCOUNT_UNINITIALIZED)
                        | Some(ERR_CODE_AUTH_EXPIRED)
                        | Some(ERR_CODE_RATE_LIMITED)
                ) {
                    fatal_error_code = code;
                    fatal_error_message = Some(reason);
                    break;
                }
            }
        }
    }

    // Lightweight bounded polling of sources still in PROCESSING to catch immediate server failures.
    if !cancelled && fatal_error_code.is_none() && !processing_sources.is_empty() {
        for (src_name, display_name) in processing_sources {
            if ctx.cancel_token.is_cancelled() {
                cancelled = true;
                break;
            }
            match ctx
                .client
                .poll_source_until_settled(auth, &src_name, &ctx.cancel_token)
                .await
            {
                Ok(settled) if settled.state == RemoteSourceState::Failed => {
                    let msg = settled
                        .error
                        .and_then(|e| e.message)
                        .unwrap_or_else(|| "Gemini Notebook failed to process this source".into());
                    failed += 1;
                    failed_sources.push(FailedNotebookSource {
                        display_name,
                        reason: msg,
                    });
                }
                Ok(_) => {}
                Err(err) if err.code() == LockerErrorCode::Cancelled => {
                    cancelled = true;
                    break;
                }
                Err(err) => {
                    tracing::debug!(error = %err, source = %src_name, "Non-fatal error while polling source state");
                }
            }
        }
    }

    BatchUploadOutcome {
        uploaded,
        failed,
        uploaded_words,
        cancelled,
        fatal_error_code,
        fatal_error_message,
    }
}

async fn upload_single_source(
    ctx: &BackgroundTaskContext,
    auth: &mut RequestAuth,
    remote_notebook_name: &str,
    source: &PreparedSourcePayload,
    rl_cb: Arc<dyn Fn(u64) + Send + Sync>,
) -> LockerResult<RemoteSource> {
    match &source.content {
        PreparedSourceContent::InlineText { content } => {
            let nb = remote_notebook_name.to_string();
            let display_name = source.display_name.clone();
            let mime = source.mime_type.clone();
            let text = content.clone();
            GeminiNotebookClient::execute_with_auto_refresh(
                &ctx.oauth,
                &ctx.db,
                ctx.credential_store.as_ref(),
                auth,
                |a| {
                    let c = ctx.client.clone();
                    let cancel = ctx.cancel_token.clone();
                    let nb_c = nb.clone();
                    let dn = display_name.clone();
                    let m = mime.clone();
                    let body = text.clone();
                    let cb = Arc::clone(&rl_cb);
                    async move {
                        c.create_source_text(&a, &nb_c, &dn, &m, &body, &cancel, Some(cb.as_ref()))
                            .await
                    }
                },
            )
            .await
        }
        PreparedSourceContent::WebUrl { url } => {
            let nb = remote_notebook_name.to_string();
            let display_name = source.display_name.clone();
            let web_url = url.clone();
            GeminiNotebookClient::execute_with_auto_refresh(
                &ctx.oauth,
                &ctx.db,
                ctx.credential_store.as_ref(),
                auth,
                |a| {
                    let c = ctx.client.clone();
                    let cancel = ctx.cancel_token.clone();
                    let nb_c = nb.clone();
                    let dn = display_name.clone();
                    let u = web_url.clone();
                    let cb = Arc::clone(&rl_cb);
                    async move {
                        c.create_source_web(&a, &nb_c, &dn, &u, &cancel, Some(cb.as_ref()))
                            .await
                    }
                },
            )
            .await
        }
        PreparedSourceContent::BinaryFile { path, .. } => {
            let bytes = tokio::fs::read(path).await.map_err(|err| {
                LockerError::vault_io(format!(
                    "Failed to read source file \"{}\" before upload",
                    source.display_name
                ))
                .with_details(err.to_string())
            })?;
            let nb = remote_notebook_name.to_string();
            let display_name = source.display_name.clone();
            let mime = source.mime_type.clone();
            let shared_bytes = Arc::new(bytes);
            GeminiNotebookClient::execute_with_auto_refresh(
                &ctx.oauth,
                &ctx.db,
                ctx.credential_store.as_ref(),
                auth,
                |a| {
                    let c = ctx.client.clone();
                    let cancel = ctx.cancel_token.clone();
                    let nb_c = nb.clone();
                    let dn = display_name.clone();
                    let m = mime.clone();
                    let payload = (*shared_bytes).clone();
                    let cb = Arc::clone(&rl_cb);
                    async move {
                        c.upload_source_binary(
                            &a,
                            &nb_c,
                            &dn,
                            &m,
                            payload,
                            &cancel,
                            Some(cb.as_ref()),
                        )
                        .await
                    }
                },
            )
            .await
        }
    }
}

fn make_rate_limit_callback(
    snapshot: &Arc<RwLock<NotebookExportRunSnapshot>>,
    events: &Arc<dyn NotebookEventSink>,
) -> Arc<dyn Fn(u64) + Send + Sync> {
    let snap_ref = Arc::clone(snapshot);
    let events_ref = Arc::clone(events);
    Arc::new(move |wait_secs: u64| {
        mutate_and_emit_snapshot(&snap_ref, events_ref.as_ref(), |snap| {
            snap.status = NotebookExportRunStatus::RateLimited;
            snap.retry_wait_seconds = Some(wait_secs);
            snap.error_code = Some(ERR_CODE_RATE_LIMITED.to_string());
        });
    })
}

#[allow(clippy::too_many_arguments)]
async fn finish_background_run(
    ctx: &BackgroundTaskContext,
    status: NotebookExportRunStatus,
    notebook_record_ids: &[String],
    web_urls: Vec<String>,
    sources_uploaded: usize,
    sources_failed: usize,
    failed_sources: Vec<FailedNotebookSource>,
    error_code: Option<String>,
    error_message: Option<String>,
) {
    let finished_at = Utc::now().to_rfc3339();
    finalize_snapshot_and_emit(
        &ctx.snapshot,
        ctx.events.as_ref(),
        &ctx.run_id,
        ctx.course_id,
        NotebookDeliveryMode::GeminiApi,
        status,
        notebook_record_ids,
        web_urls,
        Vec::new(),
        sources_uploaded,
        sources_failed,
        failed_sources,
        error_code,
        error_message,
        &finished_at,
    );

    {
        let mut guard = ctx.active_run.lock().await;
        *guard = None;
    }
    let _ = ctx.done_tx.send(true);
}

#[allow(clippy::too_many_arguments)]
fn finalize_snapshot_and_emit(
    snapshot: &Arc<RwLock<NotebookExportRunSnapshot>>,
    events: &dyn NotebookEventSink,
    run_id: &str,
    course_id: i64,
    delivery_mode: NotebookDeliveryMode,
    status: NotebookExportRunStatus,
    notebook_record_ids: &[String],
    web_urls: Vec<String>,
    local_pack_paths: Vec<String>,
    sources_uploaded: usize,
    sources_failed: usize,
    failed_sources: Vec<FailedNotebookSource>,
    error_code: Option<String>,
    error_message: Option<String>,
    finished_at: &str,
) {
    let final_snap = {
        let mut guard = snapshot
            .write()
            .expect("notebook export snapshot lock poisoned");
        guard.status = status;
        guard.active_source_label = None;
        guard.retry_wait_seconds = None;
        guard.web_urls = web_urls.clone();
        guard.local_pack_paths = local_pack_paths.clone();
        guard.failed_sources = failed_sources.clone();
        guard.error_code = error_code.clone();
        guard.error_message = error_message.clone();
        guard.finished_at = Some(finished_at.to_string());
        if status == NotebookExportRunStatus::Completed {
            guard.sources_done = guard.sources_total;
        }
        guard.clone()
    };
    events.emit_progress(final_snap);
    events.emit_finished(NotebookExportFinishedEvent {
        run_id: run_id.to_string(),
        course_id,
        delivery_mode,
        status,
        notebook_record_ids: notebook_record_ids.to_vec(),
        web_urls,
        local_pack_paths,
        sources_uploaded,
        sources_failed,
        failed_sources,
        error_code,
        error_message,
    });
}

fn update_and_emit_snapshot(
    snapshot: &Arc<RwLock<NotebookExportRunSnapshot>>,
    events: &dyn NotebookEventSink,
    next: NotebookExportRunSnapshot,
) {
    {
        let mut guard = snapshot
            .write()
            .expect("notebook export snapshot lock poisoned");
        *guard = next.clone();
    }
    events.emit_progress(next);
}

fn mutate_and_emit_snapshot<F>(
    snapshot: &Arc<RwLock<NotebookExportRunSnapshot>>,
    events: &dyn NotebookEventSink,
    mutator: F,
) where
    F: FnOnce(&mut NotebookExportRunSnapshot),
{
    let cloned = {
        let mut guard = snapshot
            .write()
            .expect("notebook export snapshot lock poisoned");
        mutator(&mut guard);
        guard.clone()
    };
    events.emit_progress(cloned);
}

fn ensure_no_active_run(guard: &Option<ActiveNotebookRun>) -> LockerResult<()> {
    if guard.is_some() {
        return Err(LockerError::invalid_input(
            "A Gemini Notebook export is already running. Wait for it to finish or cancel it first.",
        ));
    }
    Ok(())
}

fn derive_notebook_status(uploaded: usize, failed: usize, cancelled: bool) -> CourseNotebookStatus {
    if cancelled {
        if uploaded > 0 {
            CourseNotebookStatus::Partial
        } else {
            CourseNotebookStatus::Failed
        }
    } else if failed == 0 && uploaded > 0 {
        CourseNotebookStatus::Synced
    } else if uploaded > 0 {
        CourseNotebookStatus::Partial
    } else {
        CourseNotebookStatus::Failed
    }
}

fn derive_export_run_status_str(uploaded: usize, failed: usize, cancelled: bool) -> &'static str {
    if cancelled {
        "cancelled"
    } else if failed == 0 && uploaded > 0 {
        "completed"
    } else if uploaded > 0 {
        "partial"
    } else {
        "failed"
    }
}

fn derive_overall_run_status(
    total_uploaded: usize,
    total_failed: usize,
    was_cancelled: bool,
    had_fatal_error: bool,
) -> NotebookExportRunStatus {
    if was_cancelled {
        NotebookExportRunStatus::Cancelled
    } else if had_fatal_error && total_uploaded == 0 {
        NotebookExportRunStatus::Failed
    } else if total_failed > 0 && total_uploaded > 0 {
        NotebookExportRunStatus::Partial
    } else if total_failed > 0 {
        NotebookExportRunStatus::Failed
    } else {
        NotebookExportRunStatus::Completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use axum::body::Bytes;
    use axum::extract::{Path as AxumPath, State};
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use tempfile::TempDir;
    use tokio::net::TcpListener;

    use crate::auth::types::{
        GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID, GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
        GEMINI_NOTEBOOK_PLATFORM,
    };
    use crate::auth::{MemoryCredentialStore, StoredCredential};
    use crate::db::{
        gemini_account_id_for_email, GeminiAccountRecord, UpsertCourse, UpsertInstitution,
    };
    use crate::models::{
        AuthMethod, CourseSyncStatus, EnrollmentState, NotebookContentRecipe,
        NotebookOverflowStrategy, NotebookScopeKind, PlannedSourceKind,
    };
    use crate::notebook::events::RecordingNotebookEventSink;
    use crate::notebook::oauth::GoogleOAuthEndpoints;
    use crate::notebook::{LocalPackWriteResult, PreparedSourceConstituent};

    fn seed_db_and_auth(db: &Database, store: &MemoryCredentialStore, course_id: i64) {
        db.upsert_institution(&UpsertInstitution {
            id: "inst_mgr".into(),
            base_url: "https://canvas.test.edu".into(),
            display_name: "Test Univ".into(),
            auth_method: AuthMethod::Pat,
            canvas_user_id: Some(1),
            user_name: Some("Tester".into()),
            user_email: Some("tester@test.edu".into()),
            user_avatar_url: None,
            last_verified_at: Some(Utc::now().to_rfc3339()),
        })
        .unwrap();
        db.upsert_course(&UpsertCourse {
            id: course_id,
            institution_id: "inst_mgr".into(),
            course_code: format!("CS {course_id}"),
            name: "Systems".into(),
            term_id: Some(1),
            term_name: "Fall 2026".into(),
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available".into(),
            start_at: None,
            end_at: None,
            instructor_names: vec!["Prof. Vance".into()],
            syllabus_html: None,
            syllabus_md_path: None,
            accent_hue: Some(210),
            selected_for_sync: true,
            sync_status: CourseSyncStatus::Synced,
            last_synced_at: Some(Utc::now().to_rfc3339()),
            raw_json: None,
        })
        .unwrap();

        let acct_id = gemini_account_id_for_email("student@gmail.com");
        db.upsert_gemini_account(&GeminiAccountRecord {
            id: acct_id.clone(),
            email: "student@gmail.com".into(),
            display_name: Some("Student".into()),
            avatar_url: None,
            plan_tier: GeminiPlanTier::Free,
            is_disconnected: false,
            session_expired: false,
            last_verified_at: Some(Utc::now().to_rfc3339()),
            created_at: Utc::now().to_rfc3339(),
        })
        .unwrap();

        store
            .save_platform(
                GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
                GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
                &StoredCredential::GoogleOAuthClientConfig {
                    client_id: "test-mgr-client-id".into(),
                    client_secret: "test-mgr-client-secret".into(),
                    quota_project_id: None,
                },
            )
            .unwrap();
        store
            .save_platform(
                GEMINI_NOTEBOOK_PLATFORM,
                &acct_id,
                &StoredCredential::GoogleOAuth {
                    access_token: "valid-mgr-token".into(),
                    refresh_token: "valid-mgr-refresh".into(),
                    expires_at: Some((Utc::now() + chrono::Duration::seconds(3600)).to_rfc3339()),
                    scopes: vec!["openid".into()],
                    email: "student@gmail.com".into(),
                },
            )
            .unwrap();
    }

    type BundleFactory = Box<dyn Fn(&NotebookExportStartRequest) -> PreparedNotebookBundle + Send>;
    type AppendFactory = Box<dyn Fn(&NotebookAppendStartRequest) -> PreparedNotebookBatch + Send>;

    struct MockBundler {
        db: Database,
        bundle_fn: Mutex<BundleFactory>,
        append_fn: Mutex<Option<AppendFactory>>,
    }

    impl MockBundler {
        fn new<F>(db: Database, bundle_fn: F) -> Self
        where
            F: Fn(&NotebookExportStartRequest) -> PreparedNotebookBundle + Send + 'static,
        {
            Self {
                db,
                bundle_fn: Mutex::new(Box::new(bundle_fn)),
                append_fn: Mutex::new(None),
            }
        }

        fn with_append<F>(self, append_fn: F) -> Self
        where
            F: Fn(&NotebookAppendStartRequest) -> PreparedNotebookBatch + Send + 'static,
        {
            *self.append_fn.lock().unwrap() = Some(Box::new(append_fn));
            self
        }
    }

    impl NotebookBundlerBackend for MockBundler {
        fn plan_export(
            &self,
            _req: &NotebookExportPlanRequest,
        ) -> LockerResult<NotebookExportPlan> {
            Err(LockerError::internal("not used in manager tests"))
        }

        fn materialize_export(
            &self,
            request: &NotebookExportStartRequest,
        ) -> LockerResult<PreparedNotebookBundle> {
            Ok((self.bundle_fn.lock().unwrap())(request))
        }

        fn plan_append(
            &self,
            _id: &str,
            _scope_override: Option<&NotebookScopeSelection>,
            _recipe_override: Option<&NotebookContentRecipe>,
        ) -> LockerResult<NotebookAppendPlan> {
            Err(LockerError::internal("not used in manager tests"))
        }

        fn materialize_append(
            &self,
            request: &NotebookAppendStartRequest,
        ) -> LockerResult<PreparedNotebookBatch> {
            let guard = self.append_fn.lock().unwrap();
            let f = guard
                .as_ref()
                .ok_or_else(|| LockerError::internal("append not configured"))?;
            Ok(f(request))
        }

        fn write_local_pack(
            &self,
            course_id: i64,
            batch: &PreparedNotebookBatch,
            target_dir: Option<&Path>,
            existing_notebook_record_id: Option<&str>,
        ) -> LockerResult<LocalPackWriteResult> {
            let out_dir = target_dir
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join(format!("pack-{}", Uuid::new_v4())));
            std::fs::create_dir_all(&out_dir)?;
            let nb_id = existing_notebook_record_id
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let now = Utc::now().to_rfc3339();
            if existing_notebook_record_id.is_none() {
                self.db.insert_gemini_notebook(&GeminiNotebookRecord {
                    id: nb_id.clone(),
                    course_id,
                    gemini_account_id: None,
                    delivery_mode: NotebookDeliveryMode::LocalPack,
                    remote_notebook_name: None,
                    remote_notebook_id: None,
                    web_url: None,
                    local_pack_path: Some(out_dir.to_string_lossy().to_string()),
                    title: batch.title.clone(),
                    scope_kind: batch.scope.kind,
                    scope_json: serde_json::to_string(&StoredNotebookRecipe {
                        scope: batch.scope.clone(),
                        recipe: batch.recipe.clone(),
                        overflow_strategy: batch.overflow_strategy,
                    })?,
                    plan_tier: batch.plan_tier,
                    source_count: batch.sources.len() as i64,
                    total_word_estimate: batch.total_estimated_words as i64,
                    status: CourseNotebookStatus::Synced.as_str().to_string(),
                    last_exported_at: Some(now.clone()),
                    created_at: now,
                })?;
            }
            Ok(LocalPackWriteResult {
                notebook_record_id: nb_id,
                output_dir: out_dir,
                files_written: batch.sources.len(),
                total_estimated_words: batch.total_estimated_words,
                warnings: vec![],
            })
        }

        fn compute_pending_delta(&self, _id: &str) -> LockerResult<(usize, usize)> {
            Ok((2, 1))
        }
    }

    #[derive(Clone, Default)]
    struct MockServerControl {
        nb_counter: Arc<AtomicUsize>,
        src_counter: Arc<AtomicUsize>,
        upload_delay_ms: Arc<AtomicUsize>,
        fail_first_upload_429: Arc<AtomicUsize>,
        create_nb_override: Arc<Mutex<Option<(StatusCode, Value)>>>,
        cancel_after_n_uploads: Arc<Mutex<Option<(usize, CancellationToken)>>>,
    }

    async fn spawn_manager_mock_server(ctrl: MockServerControl) -> String {
        let app = Router::new()
            .route(
                "/v1/notebooks",
                post(
                    |State(st): State<MockServerControl>, Json(body): Json<Value>| async move {
                        if let Some((code, val)) = st.create_nb_override.lock().unwrap().clone() {
                            return (code, Json(val));
                        }
                        let idx = st.nb_counter.fetch_add(1, Ordering::SeqCst) + 1;
                        let title = body
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("Untitled");
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/remote-nb-{idx}"),
                                "displayName": title
                            })),
                        )
                    },
                ),
            )
            .route(
                "/v1/notebooks/{nb_id}/sources",
                post(
                    |State(st): State<MockServerControl>,
                     AxumPath(nb_id): AxumPath<String>,
                     Json(body): Json<Value>| async move {
                        let delay = st.upload_delay_ms.load(Ordering::SeqCst);
                        if delay > 0 {
                            tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                        }
                        if st.fail_first_upload_429.load(Ordering::SeqCst) > 0 {
                            let prev = st.fail_first_upload_429.fetch_sub(1, Ordering::SeqCst);
                            if prev > 0 {
                                return (
                                    StatusCode::TOO_MANY_REQUESTS,
                                    Json(json!({
                                        "error": {
                                            "code": 429,
                                            "details": [{
                                                "@type": "type.googleapis.com/google.rpc.RetryInfo",
                                                "retryDelay": "0.05s"
                                            }]
                                        }
                                    })),
                                );
                            }
                        }
                        let idx = st.src_counter.fetch_add(1, Ordering::SeqCst) + 1;
                        if let Some((trigger_at, token)) =
                            st.cancel_after_n_uploads.lock().unwrap().clone()
                        {
                            if idx >= trigger_at {
                                token.cancel();
                            }
                        }
                        let title = body
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("Source");
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}/sources/src-{idx}"),
                                "displayName": title,
                                "state": "ACTIVE"
                            })),
                        )
                    },
                ),
            )
            .route(
                "/upload/v1/notebooks/{nb_id}/sources:upload",
                post(
                    |State(st): State<MockServerControl>,
                     AxumPath(nb_id): AxumPath<String>,
                     _body: Bytes| async move {
                        let idx = st.src_counter.fetch_add(1, Ordering::SeqCst) + 1;
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}/sources/bin-{idx}"),
                                "state": "ACTIVE"
                            })),
                        )
                    },
                ),
            )
            .route(
                "/v1/notebooks/{nb_id}/sources/{src_id}",
                get(
                    |AxumPath((nb_id, src_id)): AxumPath<(String, String)>| async move {
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}/sources/{src_id}"),
                                "state": "ACTIVE"
                            })),
                        )
                    },
                ),
            )
            .with_state(ctrl);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    fn text_source(id: &str, name: &str, item_id: &str) -> PreparedSourcePayload {
        PreparedSourcePayload {
            plan_item_id: id.into(),
            display_name: name.into(),
            kind: PlannedSourceKind::CourseDigest,
            mime_type: "text/markdown".into(),
            estimated_words: 250,
            estimated_bytes: 1200,
            content: PreparedSourceContent::InlineText {
                content: format!("# {name}\nBody"),
            },
            constituents: vec![PreparedSourceConstituent {
                item_kind: "page".into(),
                item_id: item_id.into(),
                content_hash: format!("hash-{item_id}"),
                bundle_group_key: Some("module:1".into()),
            }],
        }
    }

    fn sample_request(mode: NotebookDeliveryMode) -> NotebookExportStartRequest {
        NotebookExportStartRequest {
            course_id: 101,
            title: "CS 101 · Systems".into(),
            delivery_mode: mode,
            scope: NotebookScopeSelection {
                kind: NotebookScopeKind::FullCourse,
                ..Default::default()
            },
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: Some(NotebookOverflowStrategy::Auto),
            local_target_dir: None,
        }
    }

    #[tokio::test]
    async fn direct_create_split_append_and_staging_cleanup() {
        let db = Database::open_in_memory().unwrap();
        let store = Arc::new(MemoryCredentialStore::new());
        seed_db_and_auth(&db, &store, 101);

        let ctrl = MockServerControl::default();
        ctrl.fail_first_upload_429.store(1, Ordering::SeqCst);
        let base_url = spawn_manager_mock_server(ctrl).await;

        let staging_root = TempDir::new().unwrap();
        let staged_dir = staging_root.path().join("run-stage");
        std::fs::create_dir_all(&staged_dir).unwrap();
        let staged_pdf = staged_dir.join("merged.pdf");
        std::fs::write(&staged_pdf, b"%PDF-1.4 mock").unwrap();
        let staged_dir_clone = staged_dir.clone();
        let staged_pdf_clone = staged_pdf.clone();

        let bundler = Arc::new(
            MockBundler::new(db.clone(), move |_req| PreparedNotebookBundle {
                course_id: 101,
                batches: vec![
                    PreparedNotebookBatch {
                        title: "CS 101 (Part 1)".into(),
                        scope: NotebookScopeSelection::default(),
                        recipe: NotebookContentRecipe::default(),
                        plan_tier: GeminiPlanTier::Free,
                        overflow_strategy: NotebookOverflowStrategy::SplitTwoNotebooks,
                        sources: vec![
                            text_source("s1", "Syllabus.md", "page-1"),
                            PreparedSourcePayload {
                                plan_item_id: "s2".into(),
                                display_name: "Merged.pdf".into(),
                                kind: PlannedSourceKind::MergedPdf,
                                mime_type: "application/pdf".into(),
                                estimated_words: 500,
                                estimated_bytes: 13,
                                content: PreparedSourceContent::BinaryFile {
                                    path: staged_pdf_clone.clone(),
                                    is_temp_artifact: true,
                                },
                                constituents: vec![PreparedSourceConstituent {
                                    item_kind: "file".into(),
                                    item_id: "file-1".into(),
                                    content_hash: "hash-file-1".into(),
                                    bundle_group_key: Some("standalone".into()),
                                }],
                            },
                        ],
                        skipped_items: vec![],
                        warnings: vec![],
                        total_estimated_words: 750,
                    },
                    PreparedNotebookBatch {
                        title: "CS 101 (Part 2)".into(),
                        scope: NotebookScopeSelection::default(),
                        recipe: NotebookContentRecipe::default(),
                        plan_tier: GeminiPlanTier::Free,
                        overflow_strategy: NotebookOverflowStrategy::SplitTwoNotebooks,
                        sources: vec![PreparedSourcePayload {
                            plan_item_id: "s3".into(),
                            display_name: "Lecture Video".into(),
                            kind: PlannedSourceKind::YoutubeUrl,
                            mime_type: "text/uri-list".into(),
                            estimated_words: 100,
                            estimated_bytes: 40,
                            content: PreparedSourceContent::WebUrl {
                                url: "https://www.youtube.com/watch?v=abc123".into(),
                            },
                            constituents: vec![PreparedSourceConstituent {
                                item_kind: "linked_resource".into(),
                                item_id: "yt-1".into(),
                                content_hash: "hash-yt-1".into(),
                                bundle_group_key: Some("standalone".into()),
                            }],
                        }],
                        skipped_items: vec![],
                        warnings: vec![],
                        total_estimated_words: 100,
                    },
                ],
                staging_dir: Some(staged_dir_clone.clone()),
            })
            .with_append(|_req| PreparedNotebookBatch {
                title: "CS 101 (Part 1)".into(),
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: GeminiPlanTier::Free,
                overflow_strategy: NotebookOverflowStrategy::Auto,
                sources: vec![text_source("s4", "Week 5 Update.md", "page-5")],
                skipped_items: vec![],
                warnings: vec![],
                total_estimated_words: 250,
            }),
        );

        let events = Arc::new(RecordingNotebookEventSink::new());
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();
        let mgr = NotebookExportManager::with_config(
            db.clone(),
            store,
            bundler,
            events.clone(),
            oauth,
            NotebookClientConfig::fast_for_tests(&base_url),
        );

        let start = mgr
            .start_export(sample_request(NotebookDeliveryMode::GeminiApi))
            .await
            .unwrap();
        assert_eq!(start.notebook_record_ids.len(), 2);

        mgr.wait_for_idle().await;

        // Staging dir MUST have been cleaned up automatically
        assert!(
            !staged_dir.exists(),
            "staging_dir must be deleted on completion"
        );

        let finished = events.finished_events();
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].status, NotebookExportRunStatus::Completed);
        assert_eq!(finished[0].sources_uploaded, 3);
        assert_eq!(finished[0].web_urls.len(), 2);

        // Verify 429 progress event was emitted before succeeding
        assert!(events
            .progress_events()
            .iter()
            .any(|p| p.status == NotebookExportRunStatus::RateLimited));

        // Verify DB persistence & CourseNotebookSummary listing
        let summaries = mgr.list_course_notebooks(101).unwrap();
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].pending_new_count, 2);

        let part1_id = &start.notebook_record_ids[0];
        assert_eq!(db.list_gemini_notebook_items(part1_id).unwrap().len(), 2);

        // Incremental Append to Part 1
        events.clear();
        let append_res = mgr
            .start_append(NotebookAppendStartRequest {
                notebook_record_id: part1_id.clone(),
                include_modified_item_keys: None,
                scope_override: None,
                recipe_override: None,
                delivery_mode_override: None,
                local_target_dir: None,
            })
            .await
            .unwrap();
        assert_eq!(append_res.notebook_record_ids, vec![part1_id.clone()]);
        mgr.wait_for_idle().await;

        let app_finished = events.finished_events();
        assert_eq!(app_finished.len(), 1);
        assert_eq!(app_finished[0].status, NotebookExportRunStatus::Completed);
        assert_eq!(app_finished[0].sources_uploaded, 1);

        let part1_rec = db.get_gemini_notebook(part1_id).unwrap().unwrap();
        assert_eq!(part1_rec.source_count, 3);
        assert_eq!(db.list_gemini_notebook_items(part1_id).unwrap().len(), 3);
    }

    #[tokio::test]
    async fn mid_upload_cancellation_preserves_uploaded_checkpoint_and_cleans_staging() {
        let db = Database::open_in_memory().unwrap();
        let store = Arc::new(MemoryCredentialStore::new());
        seed_db_and_auth(&db, &store, 101);

        let ctrl = MockServerControl::default();
        ctrl.upload_delay_ms.store(35, Ordering::SeqCst);
        let base_url = spawn_manager_mock_server(ctrl.clone()).await;

        let staging_root = TempDir::new().unwrap();
        let staged_dir = staging_root.path().join("cancel-stage");
        std::fs::create_dir_all(&staged_dir).unwrap();
        let staged_dir_clone = staged_dir.clone();

        let bundler = Arc::new(MockBundler::new(db.clone(), move |_req| {
            PreparedNotebookBundle {
                course_id: 101,
                batches: vec![PreparedNotebookBatch {
                    title: "CS 101".into(),
                    scope: NotebookScopeSelection::default(),
                    recipe: NotebookContentRecipe::default(),
                    plan_tier: GeminiPlanTier::Free,
                    overflow_strategy: NotebookOverflowStrategy::Auto,
                    sources: vec![
                        text_source("s1", "Item 1.md", "item-1"),
                        text_source("s2", "Item 2.md", "item-2"),
                        text_source("s3", "Item 3.md", "item-3"),
                        text_source("s4", "Item 4.md", "item-4"),
                    ],
                    skipped_items: vec![],
                    warnings: vec![],
                    total_estimated_words: 1000,
                }],
                staging_dir: Some(staged_dir_clone.clone()),
            }
        }));

        let events = Arc::new(RecordingNotebookEventSink::new());
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();
        let mgr = NotebookExportManager::with_config(
            db.clone(),
            store,
            bundler,
            events.clone(),
            oauth,
            NotebookClientConfig::fast_for_tests(&base_url),
        );

        let start = mgr
            .start_export(sample_request(NotebookDeliveryMode::GeminiApi))
            .await
            .unwrap();
        let nb_id = &start.notebook_record_ids[0];

        // Wait until 1 source is uploaded, then trigger cooperative cancel
        loop {
            if mgr.get_export_status().sources_done >= 1 {
                mgr.cancel_export().await.unwrap();
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        mgr.wait_for_idle().await;

        assert!(!staged_dir.exists());
        let finished = events.finished_events();
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].status, NotebookExportRunStatus::Cancelled);
        assert!(finished[0].sources_uploaded >= 1 && finished[0].sources_uploaded < 4);

        // Already-uploaded items ARE persisted in SQLite for incremental resume
        let persisted_items = db.list_gemini_notebook_items(nb_id).unwrap();
        assert_eq!(persisted_items.len(), finished[0].sources_uploaded);
    }

    #[tokio::test]
    async fn local_pack_export_and_403_workspace_error_propagation() {
        let db = Database::open_in_memory().unwrap();
        let store = Arc::new(MemoryCredentialStore::new());
        seed_db_and_auth(&db, &store, 101);

        let ctrl = MockServerControl::default();
        *ctrl.create_nb_override.lock().unwrap() = Some((
            StatusCode::FORBIDDEN,
            json!({ "error": { "code": 403, "message": "WORKSPACE_ACCOUNT_NOT_SUPPORTED" } }),
        ));
        let base_url = spawn_manager_mock_server(ctrl).await;

        let bundler = Arc::new(MockBundler::new(db.clone(), |_req| {
            PreparedNotebookBundle {
                course_id: 101,
                batches: vec![PreparedNotebookBatch {
                    title: "CS 101".into(),
                    scope: NotebookScopeSelection::default(),
                    recipe: NotebookContentRecipe::default(),
                    plan_tier: GeminiPlanTier::Free,
                    overflow_strategy: NotebookOverflowStrategy::Auto,
                    sources: vec![text_source("s1", "Syllabus.md", "p1")],
                    skipped_items: vec![],
                    warnings: vec![],
                    total_estimated_words: 250,
                }],
                staging_dir: None,
            }
        }));

        let events = Arc::new(RecordingNotebookEventSink::new());
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();
        let mgr = NotebookExportManager::with_config(
            db.clone(),
            store,
            bundler,
            events.clone(),
            oauth,
            NotebookClientConfig::fast_for_tests(&base_url),
        );

        // 1. Direct API returns 403 WORKSPACE_ACCOUNT_NOT_SUPPORTED cleanly in finished event
        let _ = mgr
            .start_export(sample_request(NotebookDeliveryMode::GeminiApi))
            .await
            .unwrap();
        mgr.wait_for_idle().await;
        let fin = events.finished_events();
        assert_eq!(fin.len(), 1);
        assert_eq!(fin[0].status, NotebookExportRunStatus::Failed);
        assert_eq!(
            fin[0].error_code.as_deref(),
            Some(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
        );

        // 2. Local Pack succeeds cleanly with zero network dependency
        events.clear();
        let pack_dir = TempDir::new().unwrap();
        let mut local_req = sample_request(NotebookDeliveryMode::LocalPack);
        local_req.local_target_dir = Some(pack_dir.path().to_string_lossy().to_string());

        let local_start = mgr.start_export(local_req).await.unwrap();
        assert_eq!(local_start.delivery_mode, NotebookDeliveryMode::LocalPack);
        assert_eq!(local_start.notebook_record_ids.len(), 1);

        let local_fin = events.finished_events();
        assert_eq!(local_fin.len(), 1);
        assert_eq!(local_fin[0].status, NotebookExportRunStatus::Completed);
        assert_eq!(local_fin[0].local_pack_paths.len(), 1);
    }
}
