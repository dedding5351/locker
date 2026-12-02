use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use chrono::Utc;
use tauri::{AppHandle, Emitter, Runtime};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::auth::CredentialStore;
use crate::connectors::ConnectorPlatform;
use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    ExternalSyncFinishedEvent, ExternalSyncProgressEvent, ExternalSyncRunSnapshot, SyncRunStatus,
    EVENT_EXTERNAL_SYNC_FINISHED, EVENT_EXTERNAL_SYNC_PROGRESS,
};
use crate::sync::external_sync::{
    run_external_sync_with_control, ExternalSyncOptions, ExternalSyncProgressCallback,
    ExternalSyncProgressUpdate,
};

// ============================================================================
// External Sync Event Sink (Tauri Production / Noop / Recording Test Double)
// ============================================================================

/// Sink receiving real-time external sync lifecycle events (`external_sync:progress` and
/// `external_sync:finished`).
pub trait ExternalSyncEventSink: Send + Sync {
    fn emit_progress(&self, event: ExternalSyncProgressEvent);
    fn emit_finished(&self, event: ExternalSyncFinishedEvent);
}

/// Production Tauri v2 event sink forwarding external sync events via `tauri::Emitter`.
#[derive(Clone)]
pub struct TauriExternalSyncEventSink<R: Runtime = tauri::Wry> {
    app_handle: AppHandle<R>,
}

impl<R: Runtime> TauriExternalSyncEventSink<R> {
    pub fn new(app_handle: AppHandle<R>) -> Self {
        Self { app_handle }
    }
}

impl<R: Runtime> ExternalSyncEventSink for TauriExternalSyncEventSink<R> {
    fn emit_progress(&self, event: ExternalSyncProgressEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_EXTERNAL_SYNC_PROGRESS, &event) {
            tracing::warn!(error = %err, "Failed to emit external_sync:progress event");
        }
    }

    fn emit_finished(&self, event: ExternalSyncFinishedEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_EXTERNAL_SYNC_FINISHED, &event) {
            tracing::warn!(error = %err, "Failed to emit external_sync:finished event");
        }
    }
}

/// No-op event sink for headless callers that do not subscribe to external sync events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopExternalSyncEventSink;

impl ExternalSyncEventSink for NoopExternalSyncEventSink {
    fn emit_progress(&self, _event: ExternalSyncProgressEvent) {}
    fn emit_finished(&self, _event: ExternalSyncFinishedEvent) {}
}

/// Enumerated record of every external sync event captured by `RecordingExternalSyncEventSink`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedExternalSyncEvent {
    Progress(ExternalSyncProgressEvent),
    Finished(ExternalSyncFinishedEvent),
}

/// Thread-safe event recorder for deterministic async tests of `ExternalSyncManager`.
#[derive(Debug, Default)]
pub struct RecordingExternalSyncEventSink {
    events: Mutex<Vec<RecordedExternalSyncEvent>>,
}

impl RecordingExternalSyncEventSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn all_events(&self) -> Vec<RecordedExternalSyncEvent> {
        self.events
            .lock()
            .expect("external sync events mutex poisoned")
            .clone()
    }

    pub fn progress_events(&self) -> Vec<ExternalSyncProgressEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedExternalSyncEvent::Progress(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    pub fn finished_events(&self) -> Vec<ExternalSyncFinishedEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedExternalSyncEvent::Finished(f) => Some(f),
                _ => None,
            })
            .collect()
    }

    pub fn clear(&self) {
        self.events
            .lock()
            .expect("external sync events mutex poisoned")
            .clear();
    }
}

impl ExternalSyncEventSink for RecordingExternalSyncEventSink {
    fn emit_progress(&self, event: ExternalSyncProgressEvent) {
        self.events
            .lock()
            .expect("external sync events mutex poisoned")
            .push(RecordedExternalSyncEvent::Progress(event));
    }

    fn emit_finished(&self, event: ExternalSyncFinishedEvent) {
        self.events
            .lock()
            .expect("external sync events mutex poisoned")
            .push(RecordedExternalSyncEvent::Finished(event));
    }
}

// ============================================================================
// Non-Blocking Background ExternalSyncManager
// ============================================================================

struct ActiveExternalRun {
    run_id: String,
    cancel_token: CancellationToken,
    task_handle: Option<JoinHandle<()>>,
}

/// Single-flight background manager for external platform syncs (currently Gradescope).
///
/// Launches work onto a background Tokio task, immediately returning an `ExternalSyncRunSnapshot`
/// without blocking IPC callers, streams live `external_sync:progress` & `external_sync:finished`
/// events, and supports instant cooperative cancellation via `CancellationToken`.
pub struct ExternalSyncManager {
    db: Database,
    vault_root: PathBuf,
    credential_store: Arc<dyn CredentialStore>,
    events: Arc<dyn ExternalSyncEventSink>,
    allow_localhost_http: bool,
    gradescope_request_delay_ms: Option<u64>,
    snapshot: Arc<RwLock<ExternalSyncRunSnapshot>>,
    active_run: Arc<AsyncMutex<Option<ActiveExternalRun>>>,
}

impl ExternalSyncManager {
    pub fn new(
        db: Database,
        vault_root: PathBuf,
        credential_store: Arc<dyn CredentialStore>,
        events: Arc<dyn ExternalSyncEventSink>,
        allow_localhost_http: bool,
    ) -> Self {
        Self {
            db,
            vault_root,
            credential_store,
            events,
            allow_localhost_http,
            gradescope_request_delay_ms: None,
            snapshot: Arc::new(RwLock::new(ExternalSyncRunSnapshot::default())),
            active_run: Arc::new(AsyncMutex::new(None)),
        }
    }

    /// Optional per-request delay override for Gradescope (useful in deterministic cancel tests).
    pub fn with_gradescope_request_delay_ms(mut self, delay_ms: Option<u64>) -> Self {
        self.gradescope_request_delay_ms = delay_ms;
        self
    }

    /// Returns a cloned snapshot of the current (or most recent) external sync run.
    pub fn get_status(&self) -> ExternalSyncRunSnapshot {
        self.snapshot
            .read()
            .expect("external sync snapshot lock poisoned")
            .clone()
    }

    /// Launches a non-blocking background external sync run and returns its initial running
    /// `ExternalSyncRunSnapshot` immediately. Rejects cleanly if another external sync run is
    /// already active.
    pub async fn start(
        &self,
        account_id: Option<String>,
        course_id: Option<i64>,
    ) -> LockerResult<ExternalSyncRunSnapshot> {
        let mut guard = self.active_run.lock().await;
        if let Some(ref existing) = *guard {
            if self.get_status().status == SyncRunStatus::Running {
                return Err(LockerError::invalid_input(format!(
                    "External platform sync `{}` is already running",
                    existing.run_id
                )));
            }
        }

        // Fast synchronous pre-flight validation so bad account IDs or disconnected single
        // accounts fail immediately before spawning a background task.
        let all_accounts = self.db.list_external_accounts()?;
        let target_accounts = if let Some(ref aid) = account_id {
            let Some(acct) = all_accounts.into_iter().find(|a| a.id == *aid) else {
                return Err(LockerError::invalid_input(format!(
                    "External account `{aid}` not found"
                )));
            };
            if ConnectorPlatform::from_str_opt(&acct.platform).is_none() {
                return Err(LockerError::invalid_input(format!(
                    "Unsupported external platform `{}`",
                    acct.platform
                )));
            }
            if acct.is_disconnected {
                return Err(LockerError::auth_required(format!(
                    "{} is disconnected. Reconnect it in Settings before syncing.",
                    acct.display_name
                )));
            }
            vec![acct]
        } else {
            all_accounts
                .into_iter()
                .filter(|a| {
                    !a.is_disconnected && ConnectorPlatform::from_str_opt(&a.platform).is_some()
                })
                .collect()
        };

        let mut courses_total = 0u64;
        for acct in &target_accounts {
            if let Ok(links) = self
                .db
                .list_external_course_links(Some(&acct.id), course_id)
            {
                courses_total += links
                    .into_iter()
                    .filter(|l| l.sync_enabled && (course_id.is_none() || l.course_id == course_id))
                    .count() as u64;
            }
        }

        let initial_account = target_accounts.first();
        let initial_platform = initial_account.map(|a| a.platform.clone());
        let initial_account_id = account_id
            .clone()
            .or_else(|| initial_account.map(|a| a.id.clone()));
        let initial_account_name = initial_account.map(|a| a.display_name.clone());

        let run_id = Uuid::new_v4().to_string();
        let started_at = Utc::now().to_rfc3339();
        let start_msg = match initial_account_name.as_deref() {
            Some(name) if target_accounts.len() == 1 => format!("Starting {name} sync…"),
            _ => "Starting external platform sync…".to_string(),
        };

        let initial_snapshot = ExternalSyncRunSnapshot {
            run_id: Some(run_id.clone()),
            status: SyncRunStatus::Running,
            started_at: Some(started_at),
            finished_at: None,
            platform: initial_platform.clone(),
            account_id: initial_account_id.clone(),
            account_name: initial_account_name.clone(),
            active_course_name: None,
            active_item_label: None,
            courses_done: 0,
            courses_total,
            items_done: 0,
            items_total: 0,
            files_downloaded: 0,
            submissions_synced: 0,
            message: Some(start_msg.clone()),
            warnings: Vec::new(),
            summary: None,
            error_message: None,
        };

        {
            let mut snap = self
                .snapshot
                .write()
                .expect("external sync snapshot lock poisoned");
            *snap = initial_snapshot.clone();
        }

        self.events.emit_progress(ExternalSyncProgressEvent {
            run_id: run_id.clone(),
            status: SyncRunStatus::Running,
            platform: initial_platform,
            account_id: initial_account_id,
            account_name: initial_account_name,
            active_course_name: None,
            active_item_label: None,
            courses_done: 0,
            courses_total,
            items_done: 0,
            items_total: 0,
            files_downloaded: 0,
            submissions_synced: 0,
            message: start_msg,
        });

        let cancel_token = CancellationToken::new();
        let task_cancel = cancel_token.clone();
        let db = self.db.clone();
        let vault_root = self.vault_root.clone();
        let credential_store = Arc::clone(&self.credential_store);
        let events = Arc::clone(&self.events);
        let snapshot = Arc::clone(&self.snapshot);
        let active_run = Arc::clone(&self.active_run);
        let task_run_id = run_id.clone();
        let options = ExternalSyncOptions {
            account_id,
            course_id,
            allow_localhost_http: self.allow_localhost_http,
            gradescope_request_delay_ms: self.gradescope_request_delay_ms,
        };

        let handle = tokio::spawn(async move {
            let callback = ManagerProgressCallback {
                run_id: task_run_id.clone(),
                snapshot: Arc::clone(&snapshot),
                events: Arc::clone(&events),
            };

            let outcome = run_external_sync_with_control(
                &db,
                &vault_root,
                credential_store.as_ref(),
                &options,
                Some(task_run_id.clone()),
                task_cancel.clone(),
                Some(&callback),
            )
            .await;

            let (final_status, summary, error_message, final_message) = match outcome {
                Ok(res) => {
                    if task_cancel.is_cancelled() {
                        (
                            SyncRunStatus::Cancelled,
                            res,
                            None,
                            "External sync cancelled".to_string(),
                        )
                    } else if !res.warnings.is_empty() {
                        (
                            SyncRunStatus::Partial,
                            res,
                            None,
                            "External sync completed with warnings".to_string(),
                        )
                    } else {
                        (
                            SyncRunStatus::Completed,
                            res,
                            None,
                            "External sync completed".to_string(),
                        )
                    }
                }
                Err(boxed) => match *boxed {
                    (LockerError::Cancelled { .. }, partial) => (
                        SyncRunStatus::Cancelled,
                        partial,
                        None,
                        "External sync cancelled".to_string(),
                    ),
                    (err @ LockerError::AuthRequired { .. }, partial) => {
                        let msg = err.to_string();
                        (
                            SyncRunStatus::PausedAuth,
                            partial,
                            Some(msg.clone()),
                            format!("External sync paused — {msg}"),
                        )
                    }
                    (err, partial) => {
                        let msg = err.to_string();
                        (
                            SyncRunStatus::Failed,
                            partial,
                            Some(msg.clone()),
                            format!("External sync failed: {msg}"),
                        )
                    }
                },
            };

            let finished_at = Utc::now().to_rfc3339();
            {
                let mut snap = snapshot
                    .write()
                    .expect("external sync snapshot lock poisoned");
                snap.status = final_status;
                snap.finished_at = Some(finished_at);
                snap.active_course_name = None;
                snap.active_item_label = None;
                snap.courses_done = summary.courses_synced;
                snap.courses_total = snap.courses_total.max(summary.courses_synced);
                snap.files_downloaded = summary.files_downloaded;
                snap.submissions_synced = summary.submissions_synced;
                snap.warnings = summary.warnings.clone();
                snap.message = Some(final_message);
                snap.summary = Some(summary.clone());
                snap.error_message = error_message.clone();
            }

            events.emit_finished(ExternalSyncFinishedEvent {
                run_id: task_run_id.clone(),
                status: final_status,
                summary,
                error_message,
            });

            let mut active_guard = active_run.lock().await;
            if active_guard
                .as_ref()
                .is_some_and(|a| a.run_id == task_run_id)
            {
                *active_guard = None;
            }
        });

        *guard = Some(ActiveExternalRun {
            run_id,
            cancel_token,
            task_handle: Some(handle),
        });

        Ok(initial_snapshot)
    }

    /// Triggers cooperative cancellation on the active background external sync run and returns
    /// the current snapshot immediately.
    pub async fn cancel(&self) -> LockerResult<ExternalSyncRunSnapshot> {
        let guard = self.active_run.lock().await;
        if let Some(ref active) = *guard {
            active.cancel_token.cancel();
            let mut snap = self
                .snapshot
                .write()
                .expect("external sync snapshot lock poisoned");
            if snap.status == SyncRunStatus::Running {
                snap.message = Some("Cancelling external sync…".to_string());
            }
        }
        Ok(self.get_status())
    }

    /// Awaits completion (or cancellation/failure) of the currently spawned external sync task.
    /// Ideal for deterministic async tests without sleep loops.
    pub async fn wait_until_settled(&self) -> ExternalSyncRunSnapshot {
        let handle_opt = {
            let mut guard = self.active_run.lock().await;
            guard.as_mut().and_then(|a| a.task_handle.take())
        };
        if let Some(handle) = handle_opt {
            let _ = handle.await;
        }
        self.get_status()
    }
}

struct ManagerProgressCallback {
    run_id: String,
    snapshot: Arc<RwLock<ExternalSyncRunSnapshot>>,
    events: Arc<dyn ExternalSyncEventSink>,
}

impl ExternalSyncProgressCallback for ManagerProgressCallback {
    fn on_progress(&self, update: ExternalSyncProgressUpdate) {
        {
            let mut snap = self
                .snapshot
                .write()
                .expect("external sync snapshot lock poisoned");
            if snap.status != SyncRunStatus::Running {
                return;
            }
            if update.platform.is_some() {
                snap.platform = update.platform.clone();
            }
            if update.account_id.is_some() {
                snap.account_id = update.account_id.clone();
            }
            if update.account_name.is_some() {
                snap.account_name = update.account_name.clone();
            }
            snap.active_course_name = update.active_course_name.clone();
            snap.active_item_label = update.active_item_label.clone();
            snap.courses_done = update.courses_done;
            snap.courses_total = update.courses_total;
            snap.items_done = update.items_done;
            snap.items_total = update.items_total;
            snap.files_downloaded = update.files_downloaded;
            snap.submissions_synced = update.submissions_synced;
            snap.message = Some(update.message.clone());
        }

        self.events.emit_progress(ExternalSyncProgressEvent {
            run_id: self.run_id.clone(),
            status: SyncRunStatus::Running,
            platform: update.platform,
            account_id: update.account_id,
            account_name: update.account_name,
            active_course_name: update.active_course_name,
            active_item_label: update.active_item_label,
            courses_done: update.courses_done,
            courses_total: update.courses_total,
            items_done: update.items_done,
            items_total: update.items_total,
            files_downloaded: update.files_downloaded,
            submissions_synced: update.submissions_synced,
            message: update.message,
        });
    }

    fn on_warning(&self, warning: String) {
        let mut snap = self
            .snapshot
            .write()
            .expect("external sync snapshot lock poisoned");
        snap.warnings.push(warning);
    }
}
