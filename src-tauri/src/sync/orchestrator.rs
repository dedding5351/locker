use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use tokio::sync::{watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::HarvesterConfig;
use crate::models::{
    AuthMethod, CourseSyncStatus, SyncAuthRequiredEvent, SyncCourseProgress,
    SyncCourseUpdatedEvent, SyncFinishedEvent, SyncOptions, SyncProgressEvent, SyncRunStatus,
    SyncStage, SyncStartResult, SyncStateSnapshot, SyncSummary, SyncTrigger, SyncWarningEvent,
};
use crate::sync::course_sync::{CourseProgressCallback, CourseSyncEngine, SyncControl};
use crate::sync::events::SyncEventSink;
use crate::sync::ports::{
    CanvasSyncSource, CourseSyncRecord, SearchIndexer, SyncCourseTarget, SyncCredentialProvider,
    SyncRunRecord, SyncStorage, VaultSink,
};

struct ActiveRunState {
    run_id: String,
    started_at: String,
    run_institution_id: Option<String>,
    remaining_targets: Vec<SyncCourseTarget>,
    options: SyncOptions,
    cancel_token: CancellationToken,
    pause_tx: watch::Sender<bool>,
    task_handle: Option<JoinHandle<()>>,
}

/// Top-level multi-account course sync queue manager with live `SyncStateSnapshot`, cooperative
/// cancellation, pause/resume, per-account routing, and targeted `LockerError::AuthRequired`
/// checkpointed recovery.
pub struct SyncOrchestrator {
    credential_provider: Arc<dyn SyncCredentialProvider>,
    storage: Arc<dyn SyncStorage>,
    vault: Arc<dyn VaultSink>,
    indexer: Arc<dyn SearchIndexer>,
    events: Arc<dyn SyncEventSink>,
    harvester_base_config: HarvesterConfig,
    snapshot: Arc<RwLock<SyncStateSnapshot>>,
    active_run: Arc<AsyncMutex<Option<ActiveRunState>>>,
}

impl SyncOrchestrator {
    pub fn new(
        credential_provider: Arc<dyn SyncCredentialProvider>,
        storage: Arc<dyn SyncStorage>,
        vault: Arc<dyn VaultSink>,
        indexer: Arc<dyn SearchIndexer>,
        events: Arc<dyn SyncEventSink>,
        harvester_base_config: HarvesterConfig,
    ) -> Self {
        Self {
            credential_provider,
            storage,
            vault,
            indexer,
            events,
            harvester_base_config,
            snapshot: Arc::new(RwLock::new(idle_snapshot())),
            active_run: Arc::new(AsyncMutex::new(None)),
        }
    }

    /// Returns a cloned snapshot of the current sync run state.
    ///
    /// When the in-memory orchestrator has not yet run a sync since startup (`Idle` with no
    /// `run_id`), hydrates the latest completed/partial run persisted in SQLite (for example the
    /// seeded Demo Vault `demo-seed-run-v1` with `PHIL 204`'s Files-tab recovery note).
    pub fn get_status(&self) -> SyncStateSnapshot {
        let current = self
            .snapshot
            .read()
            .expect("sync snapshot lock poisoned")
            .clone();
        if current.run_id.is_none() && current.status == SyncRunStatus::Idle {
            if let Some(hydrated) = self.hydrate_latest_persisted_run() {
                return hydrated;
            }
        }
        current
    }

    fn hydrate_latest_persisted_run(&self) -> Option<SyncStateSnapshot> {
        let (run, institution_id) = self.storage.get_latest_sync_run().ok().flatten()?;
        if !matches!(
            run.status,
            SyncRunStatus::Completed
                | SyncRunStatus::Partial
                | SyncRunStatus::Cancelled
                | SyncRunStatus::Failed
        ) {
            return None;
        }

        let warnings = parse_persisted_run_warnings(
            &run.id,
            institution_id.as_deref(),
            run.warnings_json.as_deref(),
        );
        let message = match run.status {
            SyncRunStatus::Partial => Some("Synced with notes".to_string()),
            SyncRunStatus::Completed => Some("Sync completed".to_string()),
            SyncRunStatus::Cancelled => Some("Sync cancelled".to_string()),
            SyncRunStatus::Failed => Some("Last sync failed".to_string()),
            _ => None,
        };

        Some(SyncStateSnapshot {
            run_id: Some(run.id),
            status: run.status,
            started_at: Some(run.started_at),
            finished_at: run.finished_at,
            active_account_id: institution_id,
            active_course_id: None,
            active_course_name: None,
            stage: Some(SyncStage::Done),
            message,
            courses_total: run.courses_total,
            courses_done: run.courses_done,
            files_downloaded: run.files_downloaded,
            articles_archived: run.articles_archived,
            bookmarks_saved: run.bookmarks_saved,
            current_item_progress: None,
            courses: Vec::new(),
            warnings,
            auth_required_reason: None,
            auth_required_account_id: None,
            auth_required_institution_name: None,
            auth_required_institution_url: None,
            auth_required_auth_method: None,
        })
    }

    /// Starts an incremental sync adding/syncing specific remote Canvas `remote_course_ids`
    /// belonging to `account_id`. Resolves or allocates collision-free local course IDs and
    /// never wipes or re-syncs unrelated courses.
    pub async fn start_for_account(
        &self,
        account_id: String,
        remote_course_ids: Vec<i64>,
        options: Option<SyncOptions>,
    ) -> LockerResult<SyncStartResult> {
        let deduped = dedup_i64(remote_course_ids);
        if deduped.is_empty() {
            return Err(LockerError::invalid_input(
                "Select at least one course to sync",
            ));
        }

        let mut guard = self.active_run.lock().await;
        self.ensure_not_active(&guard)?;

        let source = match self
            .credential_provider
            .build_canvas_source_for_account(&account_id)
            .await
        {
            Ok(s) => s,
            Err(err @ LockerError::AuthRequired { .. }) => {
                let _ = self
                    .credential_provider
                    .mark_account_session_expired(&account_id);
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        let mut targets = Vec::with_capacity(deduped.len());
        for canvas_cid in deduped {
            let local_cid = self
                .storage
                .resolve_or_allocate_course_id(&account_id, canvas_cid)?;
            targets.push(SyncCourseTarget {
                account_id: Some(account_id.clone()),
                local_course_id: local_cid,
                canvas_course_id: canvas_cid,
            });
        }

        let mut initial_sources = HashMap::new();
        initial_sources.insert(Some(account_id.clone()), source);

        self.launch_targets(
            &mut guard,
            targets,
            options.unwrap_or_default(),
            Some(account_id),
            initial_sources,
            Vec::new(),
        )
    }

    /// Starts a unified sync run over pre-resolved multi-account `SyncCourseTarget` entries
    /// (used by `AutoSyncManager` to combine newly discovered courses and active local courses
    /// into a single background run).
    pub async fn start_targets(
        &self,
        targets: Vec<SyncCourseTarget>,
        options: Option<SyncOptions>,
    ) -> LockerResult<SyncStartResult> {
        let mut seen = HashSet::new();
        let deduped: Vec<SyncCourseTarget> = targets
            .into_iter()
            .filter(|t| seen.insert(t.local_course_id))
            .collect();
        if deduped.is_empty() {
            return Err(LockerError::invalid_input(
                "Select at least one course to sync",
            ));
        }

        let mut guard = self.active_run.lock().await;
        self.ensure_not_active(&guard)?;

        let distinct_accounts: Vec<Option<String>> = {
            let mut seen_a = HashSet::new();
            let mut out = Vec::new();
            for t in &deduped {
                if seen_a.insert(t.account_id.clone()) {
                    out.push(t.account_id.clone());
                }
            }
            out
        };
        let run_institution_id = if distinct_accounts.len() == 1 {
            distinct_accounts[0].clone()
        } else {
            None
        };

        self.launch_targets(
            &mut guard,
            deduped,
            options.unwrap_or_default(),
            run_institution_id,
            HashMap::new(),
            Vec::new(),
        )
    }

    /// Starts a sync run over `course_ids` (without an explicit `account_id`).
    ///
    /// - Existing local `courses.id` values are routed automatically to their owning Canvas
    ///   account and `canvas_course_id` (enabling single-course re-sync and cross-account
    ///   "Sync All").
    /// - During a multi-course "Sync All", courses owned by disconnected/hidden/demo accounts are
    ///   gracefully skipped with a warning; targeting a single disconnected/expired course raises
    ///   `LockerError::AuthRequired`.
    /// - Brand-new IDs not yet in SQLite (e.g., initial onboarding or unit tests) fall back to
    ///   the active Canvas account.
    pub async fn start(
        &self,
        course_ids: Vec<i64>,
        options: Option<SyncOptions>,
    ) -> LockerResult<SyncStartResult> {
        let deduped = dedup_i64(course_ids);
        if deduped.is_empty() {
            return Err(LockerError::invalid_input(
                "Select at least one course to sync",
            ));
        }

        let mut guard = self.active_run.lock().await;
        self.ensure_not_active(&guard)?;

        let single_course_mode = deduped.len() == 1;
        let mut targets: Vec<SyncCourseTarget> = Vec::with_capacity(deduped.len());
        let mut demo_courses: Vec<CourseSyncRecord> = Vec::new();
        let mut pre_warnings: Vec<(Option<String>, i64, String)> = Vec::new();
        let mut skipped_disconnected = false;

        for cid in deduped {
            if let Some(existing) = self.storage.get_course_record(cid)? {
                let owner_id = existing.institution_id.clone();
                let is_disconnected = self
                    .credential_provider
                    .is_account_disconnected_or_hidden(&owner_id);
                let is_demo = self.credential_provider.account_auth_method(&owner_id)
                    == Some(AuthMethod::Demo);

                if is_disconnected {
                    skipped_disconnected = true;
                    let inst_label = self
                        .credential_provider
                        .account_display_name(&owner_id)
                        .unwrap_or_else(|| owner_id.clone());
                    if single_course_mode {
                        return Err(LockerError::auth_required(format!(
                            "Account `{inst_label}` is disconnected — reconnect before syncing {}",
                            existing.course_code
                        )));
                    }
                    pre_warnings.push((
                        Some(owner_id),
                        cid,
                        format!(
                            "Skipped {} — account `{inst_label}` is disconnected",
                            existing.course_code
                        ),
                    ));
                    continue;
                }

                if is_demo {
                    demo_courses.push(existing);
                    continue;
                }

                let canvas_cid = self
                    .storage
                    .get_course_canvas_id(existing.id)?
                    .unwrap_or(existing.id);
                targets.push(SyncCourseTarget {
                    account_id: Some(owner_id),
                    local_course_id: existing.id,
                    canvas_course_id: canvas_cid,
                });
            } else {
                let active_aid = self.credential_provider.active_account_id();
                let local_cid = match active_aid.as_deref() {
                    Some(aid) => self.storage.resolve_or_allocate_course_id(aid, cid)?,
                    None => cid,
                };
                targets.push(SyncCourseTarget {
                    account_id: active_aid,
                    local_course_id: local_cid,
                    canvas_course_id: cid,
                });
            }
        }

        if targets.is_empty() {
            if !demo_courses.is_empty() && !skipped_disconnected {
                return self.run_demo_refresh_sync(&mut guard, demo_courses);
            }
            return Err(LockerError::auth_required(
                "No connected Canvas accounts are available to sync the selected courses",
            ));
        }

        // Mixed real + demo "Sync All": sync real Canvas courses and record non-fatal skip notes
        // for offline Demo Vault courses.
        for demo_course in demo_courses {
            pre_warnings.push((
                Some(demo_course.institution_id),
                demo_course.id,
                format!(
                    "Skipped {} — Demo Vault course is offline",
                    demo_course.course_code
                ),
            ));
        }

        let distinct_accounts: Vec<Option<String>> = {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for t in &targets {
                if seen.insert(t.account_id.clone()) {
                    out.push(t.account_id.clone());
                }
            }
            out
        };

        let mut initial_sources: HashMap<Option<String>, Arc<dyn CanvasSyncSource>> =
            HashMap::new();

        if distinct_accounts.len() == 1 {
            let only_account = &distinct_accounts[0];
            let source = match only_account.as_deref() {
                Some(aid) => match self
                    .credential_provider
                    .build_canvas_source_for_account(aid)
                    .await
                {
                    Ok(s) => s,
                    Err(err @ LockerError::AuthRequired { .. }) => {
                        let _ = self.credential_provider.mark_account_session_expired(aid);
                        return Err(err);
                    }
                    Err(err) => return Err(err),
                },
                None => self.credential_provider.build_canvas_source().await?,
            };
            initial_sources.insert(only_account.clone(), source);
        }

        let run_institution_id = if distinct_accounts.len() == 1 {
            distinct_accounts[0].clone()
        } else {
            None
        };

        self.launch_targets(
            &mut guard,
            targets,
            options.unwrap_or_default(),
            run_institution_id,
            initial_sources,
            pre_warnings,
        )
    }

    /// Runs a clean, fast simulated refresh for offline Demo Vault courses instead of failing with
    /// an offline error toast, preserving the `PHIL 204` Files-tab recovery note when present.
    fn run_demo_refresh_sync(
        &self,
        guard: &mut Option<ActiveRunState>,
        demo_courses: Vec<CourseSyncRecord>,
    ) -> LockerResult<SyncStartResult> {
        let run_id = Uuid::new_v4().to_string();
        let started_at = chrono::Utc::now().to_rfc3339();
        let total = demo_courses.len() as u64;
        let account_id = demo_courses.first().map(|c| c.institution_id.clone());

        let mut warnings: Vec<SyncWarningEvent> = Vec::new();
        let mut course_rows: Vec<SyncCourseProgress> = Vec::with_capacity(demo_courses.len());

        for course in &demo_courses {
            let inst_name = self
                .credential_provider
                .account_display_name(&course.institution_id)
                .or_else(|| {
                    self.storage
                        .institution_display_name(&course.institution_id)
                });
            let is_phil_partial = course.course_code.eq_ignore_ascii_case("PHIL 204")
                || course.sync_status == CourseSyncStatus::Partial;
            let course_status = if is_phil_partial {
                CourseSyncStatus::Partial
            } else {
                CourseSyncStatus::Synced
            };
            let mut row_warnings = Vec::new();
            if is_phil_partial {
                let note = "PHIL 204: Files tab restricted by instructor (HTTP 403) — recovered 2 files directly from Modules and Pages.".to_string();
                let ev = SyncWarningEvent {
                    run_id: run_id.clone(),
                    account_id: Some(course.institution_id.clone()),
                    course_id: Some(course.id),
                    stage: SyncStage::Files,
                    message: note.clone(),
                };
                self.events.emit_warning(ev.clone());
                warnings.push(ev);
                row_warnings.push(note);
            }
            let _ =
                self.storage
                    .update_course_sync_status(course.id, course_status, Some(&started_at));
            self.events.emit_course_updated(SyncCourseUpdatedEvent {
                course_id: course.id,
                account_id: Some(course.institution_id.clone()),
                sync_status: course_status,
                last_synced_at: Some(started_at.clone()),
            });
            course_rows.push(SyncCourseProgress {
                course_id: course.id,
                institution_id: Some(course.institution_id.clone()),
                institution_name: inst_name,
                course_code: course.course_code.clone(),
                course_name: course.name.clone(),
                sync_status: course_status,
                stage: Some(SyncStage::Done),
                message: Some("Demo Vault archive verified".to_string()),
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings: row_warnings,
            });
        }

        let final_status = if warnings.is_empty() {
            SyncRunStatus::Completed
        } else {
            SyncRunStatus::Partial
        };
        let finished_at = chrono::Utc::now().to_rfc3339();
        let final_msg = "Demo Vault verified — offline sample archive up to date".to_string();

        self.events.emit_progress(SyncProgressEvent {
            run_id: run_id.clone(),
            account_id: account_id.clone(),
            active_course_id: demo_courses.last().map(|c| c.id),
            active_course_name: demo_courses.last().map(|c| c.name.clone()),
            stage: SyncStage::Done,
            message: final_msg.clone(),
            courses_done: total,
            courses_total: total,
            files_downloaded: 0,
            articles_archived: 0,
            bookmarks_saved: 0,
            current_item_progress: Some(1.0),
        });

        let summary = {
            let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
            *snap = SyncStateSnapshot {
                run_id: Some(run_id.clone()),
                status: final_status,
                started_at: Some(started_at.clone()),
                finished_at: Some(finished_at.clone()),
                active_account_id: account_id.clone(),
                active_course_id: None,
                active_course_name: None,
                stage: Some(SyncStage::Done),
                message: Some(final_msg),
                courses_total: total,
                courses_done: total,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                current_item_progress: None,
                courses: course_rows,
                warnings: warnings.clone(),
                auth_required_reason: None,
                auth_required_account_id: None,
                auth_required_institution_name: None,
                auth_required_institution_url: None,
                auth_required_auth_method: None,
            };
            summary_from_snapshot(&snap)
        };

        let warnings_json = if warnings.is_empty() {
            None
        } else {
            let msgs: Vec<String> = warnings.iter().map(|w| w.message.clone()).collect();
            serde_json::to_string(&msgs).ok()
        };
        let _ = self.storage.upsert_sync_run_for_account(
            &SyncRunRecord {
                id: run_id.clone(),
                started_at,
                finished_at: Some(finished_at),
                status: final_status,
                courses_total: total,
                courses_done: total,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings_json,
            },
            account_id.as_deref(),
        );

        self.events.emit_finished(SyncFinishedEvent {
            run_id: run_id.clone(),
            status: final_status,
            summary,
        });
        *guard = None;

        Ok(SyncStartResult { run_id })
    }

    /// Runs a lightweight synchronous demo-mode incremental course seed while emitting real
    /// `sync:progress`, `sync:course_updated`, and `sync:finished` events and updating
    /// `SyncStateSnapshot` so the Sync Drawer & dashboard react identically to live syncs.
    pub async fn run_demo_incremental_sync<F>(
        &self,
        account_id: String,
        institution_name: String,
        courses_meta: Vec<(i64, String, String)>,
        seed_course_fn: F,
    ) -> LockerResult<SyncStartResult>
    where
        F: Fn(i64) -> LockerResult<(i64, u64)> + Send + 'static,
    {
        if courses_meta.is_empty() {
            return Err(LockerError::invalid_input(
                "Select at least one course to add",
            ));
        }

        let mut guard = self.active_run.lock().await;
        self.ensure_not_active(&guard)?;

        let run_id = Uuid::new_v4().to_string();
        let started_at = chrono::Utc::now().to_rfc3339();
        let total = courses_meta.len() as u64;

        let course_rows: Vec<SyncCourseProgress> = courses_meta
            .iter()
            .map(|(cid, code, name)| SyncCourseProgress {
                course_id: *cid,
                institution_id: Some(account_id.clone()),
                institution_name: Some(institution_name.clone()),
                course_code: code.clone(),
                course_name: name.clone(),
                sync_status: CourseSyncStatus::Pending,
                stage: None,
                message: None,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings: Vec::new(),
            })
            .collect();

        {
            let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
            *snap = SyncStateSnapshot {
                run_id: Some(run_id.clone()),
                status: SyncRunStatus::Running,
                started_at: Some(started_at.clone()),
                finished_at: None,
                active_account_id: Some(account_id.clone()),
                active_course_id: courses_meta.first().map(|(id, _, _)| *id),
                active_course_name: courses_meta.first().map(|(_, _, n)| n.clone()),
                stage: Some(SyncStage::Syllabus),
                message: Some("Adding Demo Vault courses…".to_string()),
                courses_total: total,
                courses_done: 0,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                current_item_progress: None,
                courses: course_rows,
                warnings: Vec::new(),
                auth_required_reason: None,
                auth_required_account_id: None,
                auth_required_institution_name: None,
                auth_required_institution_url: None,
                auth_required_auth_method: None,
            };
        }

        let mut done = 0u64;
        let mut total_files = 0u64;
        for (remote_cid, _code, name) in courses_meta {
            let (local_cid, added_files) = seed_course_fn(remote_cid)?;
            done += 1;
            total_files += added_files;
            let now = chrono::Utc::now().to_rfc3339();
            {
                let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
                snap.courses_done = done;
                snap.files_downloaded = total_files;
                snap.active_course_id = Some(local_cid);
                snap.active_course_name = Some(name.clone());
                snap.stage = Some(SyncStage::Done);
                snap.message = Some(format!("Added {name}"));
                if let Some(row) = snap
                    .courses
                    .iter_mut()
                    .find(|c| c.course_id == remote_cid || c.course_id == local_cid)
                {
                    row.course_id = local_cid;
                    row.sync_status = CourseSyncStatus::Synced;
                    row.stage = Some(SyncStage::Done);
                    row.files_downloaded = added_files;
                    row.message = Some("Course synced".to_string());
                }
            }
            self.events.emit_progress(SyncProgressEvent {
                run_id: run_id.clone(),
                account_id: Some(account_id.clone()),
                active_course_id: Some(local_cid),
                active_course_name: Some(name.clone()),
                stage: SyncStage::Done,
                message: format!("Added {name}"),
                courses_done: done,
                courses_total: total,
                files_downloaded: total_files,
                articles_archived: 0,
                bookmarks_saved: 0,
                current_item_progress: Some(1.0),
            });
            self.events.emit_course_updated(SyncCourseUpdatedEvent {
                course_id: local_cid,
                account_id: Some(account_id.clone()),
                sync_status: CourseSyncStatus::Synced,
                last_synced_at: Some(now),
            });
        }

        let finished_at = chrono::Utc::now().to_rfc3339();
        let summary = {
            let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
            snap.status = SyncRunStatus::Completed;
            snap.finished_at = Some(finished_at.clone());
            snap.stage = Some(SyncStage::Done);
            snap.current_item_progress = None;
            snap.message = Some("Sync completed".to_string());
            summary_from_snapshot(&snap)
        };
        let _ = self.storage.upsert_sync_run_for_account(
            &SyncRunRecord {
                id: run_id.clone(),
                started_at,
                finished_at: Some(finished_at),
                status: SyncRunStatus::Completed,
                courses_total: total,
                courses_done: done,
                files_downloaded: total_files,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings_json: None,
            },
            Some(&account_id),
        );
        self.events.emit_finished(SyncFinishedEvent {
            run_id: run_id.clone(),
            status: SyncRunStatus::Completed,
            summary,
        });
        *guard = None;

        Ok(SyncStartResult { run_id })
    }

    fn ensure_not_active(&self, guard: &Option<ActiveRunState>) -> LockerResult<()> {
        if let Some(ref existing) = *guard {
            let status = self.get_status().status;
            if matches!(
                status,
                SyncRunStatus::Running | SyncRunStatus::Paused | SyncRunStatus::PausedAuth
            ) {
                return Err(LockerError::invalid_input(format!(
                    "Sync run `{}` is already active ({status:?})",
                    existing.run_id
                )));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_targets(
        &self,
        guard: &mut Option<ActiveRunState>,
        targets: Vec<SyncCourseTarget>,
        opts: SyncOptions,
        run_institution_id: Option<String>,
        initial_sources: HashMap<Option<String>, Arc<dyn CanvasSyncSource>>,
        pre_warnings: Vec<(Option<String>, i64, String)>,
    ) -> LockerResult<SyncStartResult> {
        let run_id = Uuid::new_v4().to_string();
        let started_at = chrono::Utc::now().to_rfc3339();

        let mut course_rows = Vec::with_capacity(targets.len());
        for target in &targets {
            let cached = self.storage.get_course_record(target.local_course_id)?;
            let inst_id = target
                .account_id
                .clone()
                .or_else(|| cached.as_ref().map(|c| c.institution_id.clone()));
            let inst_name = inst_id.as_deref().and_then(|aid| {
                self.credential_provider
                    .account_display_name(aid)
                    .or_else(|| self.storage.institution_display_name(aid))
            });
            let (code, name) = match cached {
                Some(c) => (c.course_code, c.name),
                None => (
                    format!("COURSE-{}", target.canvas_course_id),
                    format!("Course {}", target.canvas_course_id),
                ),
            };
            course_rows.push(SyncCourseProgress {
                course_id: target.local_course_id,
                institution_id: inst_id,
                institution_name: inst_name,
                course_code: code,
                course_name: name,
                sync_status: CourseSyncStatus::Pending,
                stage: None,
                message: None,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings: Vec::new(),
            });
        }

        let mut initial_warnings = Vec::with_capacity(pre_warnings.len());
        for (aid, cid, msg) in pre_warnings {
            let ev = SyncWarningEvent {
                run_id: run_id.clone(),
                account_id: aid,
                course_id: Some(cid),
                stage: SyncStage::Syllabus,
                message: msg,
            };
            self.events.emit_warning(ev.clone());
            initial_warnings.push(ev);
        }

        {
            let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
            *snap = SyncStateSnapshot {
                run_id: Some(run_id.clone()),
                status: SyncRunStatus::Running,
                started_at: Some(started_at.clone()),
                finished_at: None,
                active_account_id: targets.first().and_then(|t| t.account_id.clone()),
                active_course_id: targets.first().map(|t| t.local_course_id),
                active_course_name: course_rows.first().map(|c| c.course_name.clone()),
                stage: Some(SyncStage::Syllabus),
                message: Some("Starting course sync…".to_string()),
                courses_total: targets.len() as u64,
                courses_done: 0,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                current_item_progress: None,
                courses: course_rows,
                warnings: initial_warnings,
                auth_required_reason: None,
                auth_required_account_id: None,
                auth_required_institution_name: None,
                auth_required_institution_url: None,
                auth_required_auth_method: None,
            };
        }

        self.storage.upsert_sync_run_for_account(
            &SyncRunRecord {
                id: run_id.clone(),
                started_at: started_at.clone(),
                finished_at: None,
                status: SyncRunStatus::Running,
                courses_total: targets.len() as u64,
                courses_done: 0,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings_json: None,
            },
            run_institution_id.as_deref(),
        )?;

        let cancel_token = CancellationToken::new();
        let (pause_tx, pause_rx) = watch::channel(false);

        let handle = self.spawn_runner_task(
            run_id.clone(),
            started_at.clone(),
            run_institution_id.clone(),
            targets.clone(),
            opts.clone(),
            initial_sources,
            SyncControl {
                cancel_token: cancel_token.clone(),
                pause_rx,
            },
        );

        *guard = Some(ActiveRunState {
            run_id: run_id.clone(),
            started_at,
            run_institution_id,
            remaining_targets: targets,
            options: opts,
            cancel_token,
            pause_tx,
            task_handle: Some(handle),
        });

        Ok(SyncStartResult { run_id })
    }

    /// Cooperatively pauses an active sync run.
    pub async fn pause(&self) -> LockerResult<()> {
        let guard = self.active_run.lock().await;
        let Some(ref active) = *guard else {
            return Err(LockerError::invalid_input("No active sync run to pause"));
        };

        let status = self.get_status().status;
        if status != SyncRunStatus::Running {
            return Ok(());
        }

        let _ = active.pause_tx.send(true);
        {
            let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
            snap.status = SyncRunStatus::Paused;
            snap.message = Some("Sync paused".to_string());
        }
        self.persist_run_snapshot(
            &active.run_id,
            &active.started_at,
            active.run_institution_id.as_deref(),
        )?;
        Ok(())
    }

    /// Resumes either a user-paused run (`SyncRunStatus::Paused`) or a session-expired run
    /// (`SyncRunStatus::PausedAuth`) by rebuilding a fresh `CanvasSyncSource` for the specific
    /// expired account and continuing from the first incomplete course/stage checkpoint.
    pub async fn resume(&self) -> LockerResult<()> {
        let mut guard = self.active_run.lock().await;
        let Some(ref mut active) = *guard else {
            return Err(LockerError::invalid_input("No sync run to resume"));
        };

        let current_snap = self.get_status();
        match current_snap.status {
            SyncRunStatus::Paused => {
                {
                    let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
                    snap.status = SyncRunStatus::Running;
                    snap.message = Some("Resuming sync…".to_string());
                }
                let _ = active.pause_tx.send(false);
                self.persist_run_snapshot(
                    &active.run_id,
                    &active.started_at,
                    active.run_institution_id.as_deref(),
                )?;
                Ok(())
            }
            SyncRunStatus::PausedAuth => {
                let paused_account_id = current_snap.auth_required_account_id.clone();

                // Rebuild fresh authenticated Canvas source strictly for the account that paused.
                let fresh_source = match paused_account_id.as_deref() {
                    Some(aid) => {
                        self.credential_provider
                            .build_canvas_source_for_account(aid)
                            .await?
                    }
                    None => self.credential_provider.build_canvas_source().await?,
                };

                // Compute remaining incomplete targets preserving original (account_id, local, canvas).
                let done_ids: HashSet<i64> = {
                    let snap = self.snapshot.read().expect("sync snapshot lock poisoned");
                    snap.courses
                        .iter()
                        .filter(|c| {
                            matches!(
                                c.sync_status,
                                CourseSyncStatus::Synced | CourseSyncStatus::Partial
                            )
                        })
                        .map(|c| c.course_id)
                        .collect()
                };
                let remaining: Vec<SyncCourseTarget> = active
                    .remaining_targets
                    .iter()
                    .filter(|t| !done_ids.contains(&t.local_course_id))
                    .cloned()
                    .collect();

                active.remaining_targets = remaining.clone();
                let cancel_token = CancellationToken::new();
                let (pause_tx, pause_rx) = watch::channel(false);
                active.cancel_token = cancel_token.clone();
                active.pause_tx = pause_tx;

                {
                    let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
                    snap.status = SyncRunStatus::Running;
                    snap.auth_required_reason = None;
                    snap.auth_required_account_id = None;
                    snap.auth_required_institution_name = None;
                    snap.auth_required_institution_url = None;
                    snap.auth_required_auth_method = None;
                    snap.message = Some("Session refreshed — resuming sync…".to_string());
                }
                self.persist_run_snapshot(
                    &active.run_id,
                    &active.started_at,
                    active.run_institution_id.as_deref(),
                )?;

                // Clear `force_full_resync` on resume so completed checkpoints & files are preserved!
                let mut resume_opts = active.options.clone();
                resume_opts.force_full_resync = Some(false);

                let mut initial_sources = HashMap::new();
                initial_sources.insert(paused_account_id, fresh_source);

                let handle = self.spawn_runner_task(
                    active.run_id.clone(),
                    active.started_at.clone(),
                    active.run_institution_id.clone(),
                    remaining,
                    resume_opts,
                    initial_sources,
                    SyncControl {
                        cancel_token,
                        pause_rx,
                    },
                );
                active.task_handle = Some(handle);
                Ok(())
            }
            SyncRunStatus::Running => Ok(()),
            other => Err(LockerError::invalid_input(format!(
                "Cannot resume sync run in state `{other:?}`"
            ))),
        }
    }

    /// Cancels an active or paused sync run cleanly.
    pub async fn cancel(&self) -> LockerResult<()> {
        let mut guard = self.active_run.lock().await;
        let Some(ref mut active) = *guard else {
            return Ok(());
        };

        let status = self.get_status().status;
        active.cancel_token.cancel();
        let _ = active.pause_tx.send(false);

        // If already parked in `PausedAuth` (no background task running), finalize immediately.
        if status == SyncRunStatus::PausedAuth {
            let finished_at = chrono::Utc::now().to_rfc3339();
            let summary = {
                let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
                snap.status = SyncRunStatus::Cancelled;
                snap.finished_at = Some(finished_at.clone());
                snap.message = Some("Sync cancelled by user".to_string());
                summary_from_snapshot(&snap)
            };
            self.persist_run_snapshot(
                &active.run_id,
                &active.started_at,
                active.run_institution_id.as_deref(),
            )?;
            self.events.emit_finished(SyncFinishedEvent {
                run_id: active.run_id.clone(),
                status: SyncRunStatus::Cancelled,
                summary,
            });
            *guard = None;
        }

        Ok(())
    }

    /// Awaits completion (or auth-pause) of the currently spawned sync background task.
    /// Ideal for deterministic automated tests without polling sleeps.
    pub async fn wait_until_settled(&self) -> SyncStateSnapshot {
        let handle_opt = {
            let mut guard = self.active_run.lock().await;
            guard.as_mut().and_then(|a| a.task_handle.take())
        };
        if let Some(handle) = handle_opt {
            let _ = handle.await;
        }
        self.get_status()
    }

    fn persist_run_snapshot(
        &self,
        run_id: &str,
        started_at: &str,
        institution_id: Option<&str>,
    ) -> LockerResult<()> {
        let snap = self.get_status();
        let warnings_json = if snap.warnings.is_empty() {
            None
        } else {
            serde_json::to_string(&snap.warnings).ok()
        };
        self.storage.upsert_sync_run_for_account(
            &SyncRunRecord {
                id: run_id.to_string(),
                started_at: started_at.to_string(),
                finished_at: snap.finished_at,
                status: snap.status,
                courses_total: snap.courses_total,
                courses_done: snap.courses_done,
                files_downloaded: snap.files_downloaded,
                articles_archived: snap.articles_archived,
                bookmarks_saved: snap.bookmarks_saved,
                warnings_json,
            },
            institution_id,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_runner_task(
        &self,
        run_id: String,
        started_at: String,
        run_institution_id: Option<String>,
        targets: Vec<SyncCourseTarget>,
        options: SyncOptions,
        mut sources_by_account: HashMap<Option<String>, Arc<dyn CanvasSyncSource>>,
        mut control: SyncControl,
    ) -> JoinHandle<()> {
        let credential_provider = self.credential_provider.clone();
        let storage = self.storage.clone();
        let vault = self.vault.clone();
        let indexer = self.indexer.clone();
        let events = self.events.clone();
        let snapshot = self.snapshot.clone();
        let active_run = self.active_run.clone();
        let harvester_cfg = self.harvester_base_config.clone();

        tokio::spawn(async move {
            let engine = CourseSyncEngine::new(
                storage.clone(),
                vault,
                indexer,
                events.clone(),
                harvester_cfg,
            );
            let callback = OrchestratorProgressCallback {
                run_id: run_id.clone(),
                storage: storage.clone(),
                snapshot: snapshot.clone(),
                events: events.clone(),
            };

            let is_auto = options.trigger == Some(SyncTrigger::Auto);
            let mut expired_accounts: HashSet<Option<String>> = HashSet::new();
            let mut any_partial = false;
            let mut any_error = false;
            let mut paused_for_auth: Option<(Option<String>, String)> = None;
            let mut was_cancelled = false;

            for target in targets {
                if let Err(err) = control.check_pause_and_cancel().await {
                    if matches!(err, LockerError::Cancelled { .. }) {
                        was_cancelled = true;
                        break;
                    }
                }

                let course_id = target.local_course_id;
                let account_key = target.account_id.clone();

                if is_auto && expired_accounts.contains(&account_key) {
                    continue;
                }

                {
                    let mut snap = snapshot.write().expect("sync snapshot lock poisoned");
                    snap.active_account_id = account_key.clone();
                }

                let source = if let Some(cached_src) = sources_by_account.get(&account_key) {
                    Arc::clone(cached_src)
                } else {
                    let built = match account_key.as_deref() {
                        Some(aid) => {
                            credential_provider
                                .build_canvas_source_for_account(aid)
                                .await
                        }
                        None => credential_provider.build_canvas_source().await,
                    };
                    match built {
                        Ok(src) => {
                            sources_by_account.insert(account_key.clone(), Arc::clone(&src));
                            src
                        }
                        Err(LockerError::AuthRequired { message, details }) => {
                            if let Some(ref aid) = account_key {
                                let _ = credential_provider.mark_account_session_expired(aid);
                            }
                            let reason = match details {
                                Some(d) => format!("{message} ({d})"),
                                None => message,
                            };
                            if is_auto {
                                expired_accounts.insert(account_key.clone());
                                any_partial = true;
                                let inst_label = account_key
                                    .as_deref()
                                    .and_then(|aid| credential_provider.account_display_name(aid))
                                    .unwrap_or_else(|| "Canvas account".to_string());
                                let warn_msg = format!(
                                    "Skipped {inst_label} during auto-sync: session expired ({reason})"
                                );
                                callback.on_warning(
                                    course_id,
                                    SyncStage::Syllabus,
                                    warn_msg.clone(),
                                );
                                events.emit_warning(SyncWarningEvent {
                                    run_id: run_id.clone(),
                                    account_id: account_key,
                                    course_id: Some(course_id),
                                    stage: SyncStage::Syllabus,
                                    message: warn_msg,
                                });
                                continue;
                            }
                            paused_for_auth = Some((account_key, reason));
                            break;
                        }
                        Err(err) => {
                            any_error = true;
                            let err_msg = format!("Course {course_id} failed: {err}");
                            let _ = storage.update_course_sync_status(
                                course_id,
                                CourseSyncStatus::Error,
                                None,
                            );
                            callback.on_course_status(course_id, CourseSyncStatus::Error, None);
                            callback.on_warning(course_id, SyncStage::Done, err_msg.clone());
                            events.emit_warning(SyncWarningEvent {
                                run_id: run_id.clone(),
                                account_id: account_key,
                                course_id: Some(course_id),
                                stage: SyncStage::Done,
                                message: err_msg,
                            });
                            continue;
                        }
                    }
                };

                match engine
                    .sync_course_target(&run_id, target, &source, &options, &mut control, &callback)
                    .await
                {
                    Ok(outcome) => {
                        if outcome.status == CourseSyncStatus::Partial {
                            any_partial = true;
                        }
                        let resolved_meta = storage
                            .get_course_record(course_id)
                            .ok()
                            .flatten()
                            .map(|c| (c.course_code, c.name));
                        {
                            let mut snap = snapshot.write().expect("sync snapshot lock poisoned");
                            snap.courses_done = snap
                                .courses
                                .iter()
                                .filter(|c| {
                                    matches!(
                                        c.sync_status,
                                        CourseSyncStatus::Synced | CourseSyncStatus::Partial
                                    )
                                })
                                .count() as u64;
                            if let Some(row) =
                                snap.courses.iter_mut().find(|c| c.course_id == course_id)
                            {
                                if let Some((code, name)) = resolved_meta {
                                    if !code.trim().is_empty() {
                                        row.course_code = code;
                                    }
                                    if !name.trim().is_empty() {
                                        row.course_name = name;
                                    }
                                }
                                row.stage = Some(SyncStage::Done);
                                row.message = Some(
                                    if outcome.files_downloaded == 0
                                        && outcome.articles_archived == 0
                                        && outcome.bookmarks_saved == 0
                                        && outcome.items_changed == 0
                                    {
                                        "Up to date".to_string()
                                    } else {
                                        "Course synced".to_string()
                                    },
                                );
                            }
                        }
                    }
                    Err(LockerError::AuthRequired { message, details }) => {
                        if let Some(ref aid) = account_key {
                            let _ = credential_provider.mark_account_session_expired(aid);
                        }
                        let reason = match details {
                            Some(d) => format!("{message} ({d})"),
                            None => message,
                        };
                        if is_auto {
                            expired_accounts.insert(account_key.clone());
                            any_partial = true;
                            let inst_label = account_key
                                .as_deref()
                                .and_then(|aid| credential_provider.account_display_name(aid))
                                .unwrap_or_else(|| "Canvas account".to_string());
                            let warn_msg = format!(
                                "Skipped {inst_label} during auto-sync: session expired ({reason})"
                            );
                            callback.on_warning(course_id, SyncStage::Done, warn_msg.clone());
                            events.emit_warning(SyncWarningEvent {
                                run_id: run_id.clone(),
                                account_id: account_key,
                                course_id: Some(course_id),
                                stage: SyncStage::Done,
                                message: warn_msg,
                            });
                            continue;
                        }
                        paused_for_auth = Some((account_key, reason));
                        break;
                    }
                    Err(LockerError::Cancelled { .. }) => {
                        was_cancelled = true;
                        break;
                    }
                    Err(err) => {
                        any_error = true;
                        let err_msg = format!("Course {course_id} failed: {err}");
                        let _ = storage.update_course_sync_status(
                            course_id,
                            CourseSyncStatus::Error,
                            None,
                        );
                        callback.on_course_status(course_id, CourseSyncStatus::Error, None);
                        callback.on_warning(course_id, SyncStage::Done, err_msg.clone());
                        events.emit_warning(SyncWarningEvent {
                            run_id: run_id.clone(),
                            account_id: account_key,
                            course_id: Some(course_id),
                            stage: SyncStage::Done,
                            message: err_msg,
                        });
                    }
                }
            }

            if let Some((paused_account_id, reason)) = paused_for_auth {
                let institution_url = match paused_account_id.as_deref() {
                    Some(aid) => credential_provider.institution_url_for_account(aid),
                    None => credential_provider.institution_url(),
                };
                let institution_name = paused_account_id
                    .as_deref()
                    .and_then(|aid| credential_provider.account_display_name(aid));
                let auth_method = paused_account_id
                    .as_deref()
                    .and_then(|aid| credential_provider.account_auth_method(aid));

                {
                    let mut snap = snapshot.write().expect("sync snapshot lock poisoned");
                    snap.status = SyncRunStatus::PausedAuth;
                    snap.auth_required_reason = Some(reason.clone());
                    snap.auth_required_account_id = paused_account_id.clone();
                    snap.auth_required_institution_name = institution_name.clone();
                    snap.auth_required_institution_url = Some(institution_url.clone());
                    snap.auth_required_auth_method = auth_method;
                    snap.message =
                        Some("Your school session expired — sign in again to resume".to_string());
                }
                let snap = snapshot
                    .read()
                    .expect("sync snapshot lock poisoned")
                    .clone();
                let warnings_json = if snap.warnings.is_empty() {
                    None
                } else {
                    serde_json::to_string(&snap.warnings).ok()
                };
                let _ = storage.upsert_sync_run_for_account(
                    &SyncRunRecord {
                        id: run_id.clone(),
                        started_at,
                        finished_at: None,
                        status: SyncRunStatus::PausedAuth,
                        courses_total: snap.courses_total,
                        courses_done: snap.courses_done,
                        files_downloaded: snap.files_downloaded,
                        articles_archived: snap.articles_archived,
                        bookmarks_saved: snap.bookmarks_saved,
                        warnings_json,
                    },
                    run_institution_id.as_deref(),
                );
                events.emit_auth_required(SyncAuthRequiredEvent {
                    run_id,
                    account_id: paused_account_id,
                    institution_name,
                    institution_url,
                    auth_method,
                    reason,
                });
                return;
            }

            let final_status = if was_cancelled {
                SyncRunStatus::Cancelled
            } else if any_error {
                let done = snapshot
                    .read()
                    .expect("sync snapshot lock poisoned")
                    .courses_done;
                if done > 0 {
                    SyncRunStatus::Partial
                } else {
                    SyncRunStatus::Failed
                }
            } else if any_partial {
                SyncRunStatus::Partial
            } else {
                SyncRunStatus::Completed
            };

            let finished_at = chrono::Utc::now().to_rfc3339();
            let summary = {
                let mut snap = snapshot.write().expect("sync snapshot lock poisoned");
                snap.status = final_status;
                snap.finished_at = Some(finished_at.clone());
                snap.stage = Some(SyncStage::Done);
                snap.current_item_progress = None;
                snap.message = Some(match final_status {
                    SyncRunStatus::Completed => "Sync completed".to_string(),
                    SyncRunStatus::Partial => "Sync completed with warnings".to_string(),
                    SyncRunStatus::Cancelled => "Sync cancelled".to_string(),
                    _ => "Sync failed".to_string(),
                });
                summary_from_snapshot(&snap)
            };

            let snap = snapshot
                .read()
                .expect("sync snapshot lock poisoned")
                .clone();
            let warnings_json = if snap.warnings.is_empty() {
                None
            } else {
                serde_json::to_string(&snap.warnings).ok()
            };
            let _ = storage.upsert_sync_run_for_account(
                &SyncRunRecord {
                    id: run_id.clone(),
                    started_at,
                    finished_at: Some(finished_at),
                    status: final_status,
                    courses_total: snap.courses_total,
                    courses_done: snap.courses_done,
                    files_downloaded: snap.files_downloaded,
                    articles_archived: snap.articles_archived,
                    bookmarks_saved: snap.bookmarks_saved,
                    warnings_json,
                },
                run_institution_id.as_deref(),
            );

            events.emit_finished(SyncFinishedEvent {
                run_id,
                status: final_status,
                summary,
            });

            // Clear active run slot once terminal state is reached.
            let mut guard = active_run.lock().await;
            *guard = None;
        })
    }
}

fn dedup_i64(ids: Vec<i64>) -> Vec<i64> {
    let mut seen = HashSet::with_capacity(ids.len());
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if seen.insert(id) {
            out.push(id);
        }
    }
    out
}

struct OrchestratorProgressCallback {
    run_id: String,
    storage: Arc<dyn SyncStorage>,
    snapshot: Arc<RwLock<SyncStateSnapshot>>,
    events: Arc<dyn SyncEventSink>,
}

impl CourseProgressCallback for OrchestratorProgressCallback {
    fn on_stage_progress(
        &self,
        course_id: i64,
        course_name: &str,
        stage: SyncStage,
        message: String,
        item_progress: Option<f32>,
    ) {
        let needs_meta = {
            let snap = self.snapshot.read().expect("sync snapshot lock poisoned");
            snap.courses
                .iter()
                .find(|c| c.course_id == course_id)
                .is_some_and(|row| row.course_code.starts_with("COURSE-"))
        };
        let resolved_meta = if needs_meta {
            self.storage
                .get_course_record(course_id)
                .ok()
                .flatten()
                .map(|c| (c.course_code, c.name))
        } else {
            None
        };

        let event = {
            let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
            snap.active_course_id = Some(course_id);
            snap.active_course_name = Some(course_name.to_string());
            snap.stage = Some(stage);
            snap.message = Some(message.clone());
            snap.current_item_progress = item_progress;

            let mut account_id = snap.active_account_id.clone();
            if let Some(row) = snap.courses.iter_mut().find(|c| c.course_id == course_id) {
                if let Some((ref code, ref name)) = resolved_meta {
                    if !code.trim().is_empty() {
                        row.course_code = code.clone();
                    }
                    if !name.trim().is_empty() {
                        row.course_name = name.clone();
                    }
                } else if !course_name.starts_with("Course ")
                    || row.course_name.starts_with("Course ")
                {
                    row.course_name = course_name.to_string();
                }
                row.stage = Some(stage);
                row.message = Some(message.clone());
                if row.institution_id.is_some() {
                    account_id = row.institution_id.clone();
                }
            }

            SyncProgressEvent {
                run_id: self.run_id.clone(),
                account_id,
                active_course_id: Some(course_id),
                active_course_name: Some(course_name.to_string()),
                stage,
                message,
                courses_done: snap.courses_done,
                courses_total: snap.courses_total,
                files_downloaded: snap.files_downloaded,
                articles_archived: snap.articles_archived,
                bookmarks_saved: snap.bookmarks_saved,
                current_item_progress: item_progress,
            }
        };
        self.events.emit_progress(event);
    }

    fn on_file_downloaded(&self, course_id: i64) {
        let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
        snap.files_downloaded += 1;
        if let Some(row) = snap.courses.iter_mut().find(|c| c.course_id == course_id) {
            row.files_downloaded += 1;
        }
    }

    fn on_article_archived(&self, course_id: i64) {
        let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
        snap.articles_archived += 1;
        if let Some(row) = snap.courses.iter_mut().find(|c| c.course_id == course_id) {
            row.articles_archived += 1;
        }
    }

    fn on_bookmark_saved(&self, course_id: i64) {
        let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
        snap.bookmarks_saved += 1;
        if let Some(row) = snap.courses.iter_mut().find(|c| c.course_id == course_id) {
            row.bookmarks_saved += 1;
        }
    }

    fn on_warning(&self, course_id: i64, stage: SyncStage, message: String) {
        let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
        let account_id = snap
            .courses
            .iter()
            .find(|c| c.course_id == course_id)
            .and_then(|c| c.institution_id.clone())
            .or_else(|| snap.active_account_id.clone());
        snap.warnings.push(SyncWarningEvent {
            run_id: self.run_id.clone(),
            account_id,
            course_id: Some(course_id),
            stage,
            message: message.clone(),
        });
        if let Some(row) = snap.courses.iter_mut().find(|c| c.course_id == course_id) {
            row.warnings.push(message);
        }
    }

    fn on_course_status(
        &self,
        course_id: i64,
        status: CourseSyncStatus,
        _last_synced_at: Option<String>,
    ) {
        let mut snap = self.snapshot.write().expect("sync snapshot lock poisoned");
        if let Some(row) = snap.courses.iter_mut().find(|c| c.course_id == course_id) {
            row.sync_status = status;
        }
    }
}

fn idle_snapshot() -> SyncStateSnapshot {
    SyncStateSnapshot {
        run_id: None,
        status: SyncRunStatus::Idle,
        started_at: None,
        finished_at: None,
        active_account_id: None,
        active_course_id: None,
        active_course_name: None,
        stage: None,
        message: None,
        courses_total: 0,
        courses_done: 0,
        files_downloaded: 0,
        articles_archived: 0,
        bookmarks_saved: 0,
        current_item_progress: None,
        courses: Vec::new(),
        warnings: Vec::new(),
        auth_required_reason: None,
        auth_required_account_id: None,
        auth_required_institution_name: None,
        auth_required_institution_url: None,
        auth_required_auth_method: None,
    }
}

fn parse_persisted_run_warnings(
    run_id: &str,
    account_id: Option<&str>,
    raw_json: Option<&str>,
) -> Vec<SyncWarningEvent> {
    let Some(raw) = raw_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if let Ok(events) = serde_json::from_str::<Vec<SyncWarningEvent>>(raw) {
        return events;
    }
    if let Ok(messages) = serde_json::from_str::<Vec<String>>(raw) {
        return messages
            .into_iter()
            .filter(|m| !m.trim().is_empty())
            .map(|message| {
                let stage = if message.contains("Files tab") || message.contains("403") {
                    SyncStage::Files
                } else {
                    SyncStage::Done
                };
                let course_id = if message.starts_with("PHIL 204") {
                    Some(204)
                } else {
                    None
                };
                SyncWarningEvent {
                    run_id: run_id.to_string(),
                    account_id: account_id.map(str::to_string),
                    course_id,
                    stage,
                    message,
                }
            })
            .collect();
    }
    Vec::new()
}

fn summary_from_snapshot(snap: &SyncStateSnapshot) -> SyncSummary {
    SyncSummary {
        courses_total: snap.courses_total,
        courses_done: snap.courses_done,
        files_downloaded: snap.files_downloaded,
        articles_archived: snap.articles_archived,
        bookmarks_saved: snap.bookmarks_saved,
        warnings_count: snap.warnings.len() as u64,
    }
}
