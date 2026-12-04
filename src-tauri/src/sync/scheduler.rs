use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio_util::sync::CancellationToken;

use crate::auth::CredentialStore;
use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AuthMethod, AutoDiscoverMode, AutoSyncCadence, AutoSyncStatus, CourseActivityStatus,
    DiscoveredCourse, SyncOptions, SyncRunStatus, SyncTrigger, VaultSettings,
};
use crate::sync::activity::{
    classify_course_activity, CourseActivityInput, TermDateContext, TermDateLookup,
};
use crate::sync::adapters::KeychainCredentialProvider;
use crate::sync::events::SyncEventSink;
use crate::sync::external_sync_runner::ExternalSyncManager;
use crate::sync::orchestrator::SyncOrchestrator;
use crate::sync::ports::SyncCourseTarget;

const KV_LAST_AUTO_SYNC_AT: &str = "auto_sync_last_run_at";
const KV_LAST_DISCOVERY_AT: &str = "auto_sync_last_discovery_at";
const KV_LAST_AUTO_SYNC_SUMMARY: &str = "auto_sync_last_summary";

const DEFAULT_STARTUP_DELAY: Duration = Duration::from_secs(15);
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(15 * 60);
const DISCOVERY_FALLBACK_INTERVAL_SECS: i64 = 24 * 3600;

/// Coordinates app-level scheduled auto-sync of active courses and automatic discovery of
/// newly published active Canvas courses across all connected accounts.
pub struct AutoSyncManager {
    db: Database,
    credential_store: Arc<dyn CredentialStore>,
    orchestrator: Arc<SyncOrchestrator>,
    external_sync_manager: Arc<ExternalSyncManager>,
    events: Arc<dyn SyncEventSink>,
    allow_localhost_http: bool,
    discovered_courses: Arc<RwLock<Vec<DiscoveredCourse>>>,
    checking_discovery: Arc<AtomicBool>,
    notify: Arc<Notify>,
    cancel_token: CancellationToken,
    cycle_lock: Arc<AsyncMutex<()>>,
    discovery_lock: Arc<AsyncMutex<()>>,
    startup_delay: Duration,
    poll_interval: Duration,
}

impl AutoSyncManager {
    pub fn new(
        db: Database,
        credential_store: Arc<dyn CredentialStore>,
        orchestrator: Arc<SyncOrchestrator>,
        external_sync_manager: Arc<ExternalSyncManager>,
        events: Arc<dyn SyncEventSink>,
        allow_localhost_http: bool,
    ) -> Self {
        Self {
            db,
            credential_store,
            orchestrator,
            external_sync_manager,
            events,
            allow_localhost_http,
            discovered_courses: Arc::new(RwLock::new(Vec::new())),
            checking_discovery: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            cancel_token: CancellationToken::new(),
            cycle_lock: Arc::new(AsyncMutex::new(())),
            discovery_lock: Arc::new(AsyncMutex::new(())),
            startup_delay: DEFAULT_STARTUP_DELAY,
            poll_interval: DEFAULT_POLL_INTERVAL,
        }
    }

    pub fn with_timings(mut self, startup_delay: Duration, poll_interval: Duration) -> Self {
        self.startup_delay = startup_delay;
        self.poll_interval = poll_interval;
        self
    }

    /// Spawns the lightweight background scheduler loop. Safe to call from Tauri `.setup()`
    /// (outside a Tokio runtime handle) as well as inside async tests. Stop via `shutdown()`.
    pub fn start_background_loop(self: &Arc<Self>) {
        let manager = Arc::clone(self);
        let fut = async move {
            // Brief startup delay so the window finishes rendering before any background network work.
            tokio::select! {
                _ = manager.cancel_token.cancelled() => return,
                _ = tokio::time::sleep(manager.startup_delay) => {}
            }

            if manager.cancel_token.is_cancelled() {
                return;
            }

            // Evaluate startup cycle (OnLaunch or overdue scheduled interval or overdue discovery).
            manager.evaluate_and_run_if_due(true).await;

            loop {
                tokio::select! {
                    _ = manager.cancel_token.cancelled() => break,
                    _ = tokio::time::sleep(manager.poll_interval) => {
                        manager.evaluate_and_run_if_due(false).await;
                    }
                    _ = manager.notify.notified() => {
                        if manager.cancel_token.is_cancelled() {
                            break;
                        }
                        if let Ok(status) = manager.get_status() {
                            manager.events.emit_auto_sync_status(status);
                        }
                        manager.evaluate_and_run_if_due(false).await;
                    }
                }
            }
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(fut);
        } else {
            tauri::async_runtime::spawn(fut);
        }
    }

    /// Cancels the background scheduler loop (called when switching vaults or shutting down).
    pub fn shutdown(&self) {
        self.cancel_token.cancel();
        self.notify.notify_waiters();
    }

    /// Wakes the scheduler and emits a fresh `sync:auto_status` snapshot whenever auto-sync
    /// settings, course sync policies, or connected accounts change.
    pub fn notify_settings_changed(&self) {
        if let Ok(status) = self.get_status() {
            self.events.emit_auto_sync_status(status);
        }
        self.notify.notify_one();
    }

    /// Computes the live `AutoSyncStatus` snapshot (settings, course eligibility counts,
    /// persisted timestamps/summaries, next run time, and pending discovered courses).
    pub fn get_status(&self) -> LockerResult<AutoSyncStatus> {
        let settings = self.db.get_vault_settings()?;
        let courses = self.db.list_courses()?;
        let dismissals = self.db.list_dismissed_discovered_courses(None)?;

        let mut active_courses_count = 0u64;
        let mut archived_courses_count = 0u64;
        let mut local_keys: HashSet<(String, i64)> = HashSet::with_capacity(courses.len());
        for c in &courses {
            local_keys.insert((c.institution_id.clone(), c.canvas_course_id));
            if c.auto_sync_eligible {
                active_courses_count += 1;
            } else {
                archived_courses_count += 1;
            }
        }

        let last_auto_sync_at = self.db.get_vault_kv_string(KV_LAST_AUTO_SYNC_AT)?;
        let last_discovery_at = self.db.get_vault_kv_string(KV_LAST_DISCOVERY_AT)?;
        let last_auto_sync_summary = self.db.get_vault_kv_string(KV_LAST_AUTO_SYNC_SUMMARY)?;

        let now = Utc::now();
        let next_auto_sync_at = compute_next_auto_sync_at(
            settings.auto_sync_enabled,
            settings.auto_sync_cadence,
            last_auto_sync_at.as_deref(),
            now,
        );

        let discovered_courses: Vec<DiscoveredCourse> = {
            let mut guard = self
                .discovered_courses
                .write()
                .expect("discovered_courses lock poisoned");
            guard.retain(|d| {
                !local_keys.contains(&(d.account_id.clone(), d.canvas_course_id))
                    && !dismissals.contains(&(d.account_id.clone(), d.canvas_course_id))
            });
            guard.clone()
        };

        Ok(AutoSyncStatus {
            enabled: settings.auto_sync_enabled,
            cadence: settings.auto_sync_cadence,
            discover_mode: settings.auto_discover_courses,
            include_external: settings.auto_sync_include_external,
            checking_discovery: self.checking_discovery.load(Ordering::SeqCst),
            last_auto_sync_at,
            next_auto_sync_at,
            last_discovery_at,
            last_auto_sync_summary,
            active_courses_count,
            archived_courses_count,
            discovered_courses,
        })
    }

    /// Scans all connected, non-demo Canvas accounts for newly published courses that are
    /// classified as `ActiveToday`, and silently refreshes term/enrollment metadata on
    /// already-local courses so concluded classes move to Archived automatically.
    pub async fn check_for_new_courses(&self) -> LockerResult<AutoSyncStatus> {
        let _guard = self.discovery_lock.lock().await;
        self.checking_discovery.store(true, Ordering::SeqCst);
        if let Ok(s) = self.get_status() {
            self.events.emit_auto_sync_status(s);
        }

        let scan_result = self.scan_connected_accounts_for_discovery().await;

        self.checking_discovery.store(false, Ordering::SeqCst);

        match scan_result {
            Ok(discovered) => {
                {
                    let mut guard = self
                        .discovered_courses
                        .write()
                        .expect("discovered_courses lock poisoned");
                    *guard = discovered;
                }
                let now_iso = Utc::now().to_rfc3339();
                let _ = self
                    .db
                    .set_vault_kv_string(KV_LAST_DISCOVERY_AT, Some(&now_iso));
                let status = self.get_status()?;
                self.events.emit_auto_sync_status(status.clone());
                Ok(status)
            }
            Err(err) => {
                if let Ok(s) = self.get_status() {
                    self.events.emit_auto_sync_status(s);
                }
                Err(err)
            }
        }
    }

    async fn scan_connected_accounts_for_discovery(&self) -> LockerResult<Vec<DiscoveredCourse>> {
        let institutions = self.db.list_institutions(false)?;
        let dismissals = self.db.list_dismissed_discovered_courses(None)?;
        let provider = KeychainCredentialProvider::new(
            Arc::clone(&self.credential_store),
            self.db.clone(),
            self.allow_localhost_http,
        );

        let now = Utc::now();
        let now_iso = now.to_rfc3339();
        let mut discovered = Vec::new();

        for inst in institutions {
            if inst.auth_method == AuthMethod::Demo || inst.is_disconnected || inst.session_expired
            {
                continue;
            }

            let (client, inst_id) = match provider.build_canvas_client_for_account(&inst.id) {
                Ok(pair) => pair,
                Err(LockerError::AuthRequired { .. }) => {
                    let _ = self.db.set_institution_session_expired(&inst.id, true);
                    continue;
                }
                Err(err) => {
                    tracing::warn!(
                        account_id = %inst.id,
                        error = %err,
                        "Auto-discovery skipped account due to client error"
                    );
                    continue;
                }
            };

            let remote_courses = match client.list_courses().await {
                Ok(list) => list,
                Err(LockerError::AuthRequired { .. }) => {
                    let _ = self.db.set_institution_session_expired(&inst_id, true);
                    continue;
                }
                Err(err) => {
                    tracing::warn!(
                        account_id = %inst_id,
                        error = %err,
                        "Auto-discovery failed to list remote courses"
                    );
                    continue;
                }
            };

            let local_by_canvas_id: HashMap<i64, i64> = self
                .db
                .list_courses_for_institution(&inst_id)?
                .into_iter()
                .map(|c| (c.canvas_course_id, c.id))
                .collect();

            let mut date_lookup = TermDateLookup::default();
            for rc in &remote_courses {
                let term_id = rc.term.as_ref().map(|t| t.id).or(rc.enrollment_term_id);
                date_lookup.record(
                    &inst_id,
                    term_id,
                    &rc.term_name(),
                    &TermDateContext {
                        term_start_at: rc.term.as_ref().and_then(|t| t.start_at.clone()),
                        term_end_at: rc.term.as_ref().and_then(|t| t.end_at.clone()),
                        start_at: rc.start_at.clone(),
                        end_at: rc.end_at.clone(),
                    },
                );
            }

            for rc in remote_courses {
                let term_id = rc.term.as_ref().map(|t| t.id).or(rc.enrollment_term_id);
                let term_name = rc.term_name();
                let enrollment_state = rc.derived_enrollment_state();
                let workflow_state = rc
                    .workflow_state
                    .clone()
                    .unwrap_or_else(|| "available".to_string());

                // Silently keep local course metadata (enrollment/workflow/term/dates) fresh
                // so newly concluded courses automatically age into Archived.
                if let Some(&local_cid) = local_by_canvas_id.get(&rc.id) {
                    let raw_json = serde_json::to_string(&rc).ok();
                    let _ = self.db.refresh_course_remote_metadata(
                        local_cid,
                        enrollment_state,
                        &workflow_state,
                        term_id,
                        &term_name,
                        rc.start_at.as_deref(),
                        rc.end_at.as_deref(),
                        raw_json.as_deref(),
                    );
                    continue;
                }

                if rc.is_access_restricted() || dismissals.contains(&(inst_id.clone(), rc.id)) {
                    continue;
                }

                let course_code = rc.display_code();
                let name = rc.display_name();
                let own_dates = TermDateContext {
                    term_start_at: rc.term.as_ref().and_then(|t| t.start_at.clone()),
                    term_end_at: rc.term.as_ref().and_then(|t| t.end_at.clone()),
                    start_at: rc.start_at.clone(),
                    end_at: rc.end_at.clone(),
                };
                let resolved_dates = date_lookup.resolve(&inst_id, term_id, &term_name, &own_dates);
                let assessment = classify_course_activity(
                    &CourseActivityInput {
                        institution_id: &inst_id,
                        is_demo: false,
                        course_code: &course_code,
                        name: &name,
                        term_name: &term_name,
                        enrollment_state,
                        workflow_state: &workflow_state,
                        access_restricted: false,
                        dates: resolved_dates,
                        last_synced_at: None,
                        latest_activity_at: None,
                    },
                    now,
                );

                if assessment.status == CourseActivityStatus::ActiveToday {
                    discovered.push(DiscoveredCourse {
                        account_id: inst_id.clone(),
                        institution_name: inst.display_name.clone(),
                        canvas_course_id: rc.id,
                        course_code,
                        name,
                        term_name,
                        term_start_at: rc.term.as_ref().and_then(|t| t.start_at.clone()),
                        term_end_at: rc.term.as_ref().and_then(|t| t.end_at.clone()),
                        start_at: rc.start_at.clone(),
                        end_at: rc.end_at.clone(),
                        instructor_names: rc.instructor_names(),
                        activity_reason: assessment.reason,
                        discovered_at: now_iso.clone(),
                    });
                }
            }
        }

        discovered.sort_by(|a, b| {
            a.institution_name
                .cmp(&b.institution_name)
                .then_with(|| a.course_code.cmp(&b.course_code))
        });

        Ok(discovered)
    }

    /// Persists a user dismissal for a discovered course so Locker never prompts for it again.
    pub fn dismiss_discovered_course(
        &self,
        account_id: &str,
        canvas_course_id: i64,
    ) -> LockerResult<AutoSyncStatus> {
        self.db
            .dismiss_discovered_course(account_id, canvas_course_id)?;
        {
            let mut guard = self
                .discovered_courses
                .write()
                .expect("discovered_courses lock poisoned");
            guard.retain(|d| {
                !(d.account_id == account_id && d.canvas_course_id == canvas_course_id)
            });
        }
        let status = self.get_status()?;
        self.events.emit_auto_sync_status(status.clone());
        Ok(status)
    }

    /// Evaluates whether an auto-sync cycle or standalone discovery check is currently due
    /// and executes it quietly in the background.
    async fn evaluate_and_run_if_due(&self, is_launch: bool) {
        let Ok(settings) = self.db.get_vault_settings() else {
            return;
        };

        let now = Utc::now();
        let last_run = self
            .db
            .get_vault_kv_string(KV_LAST_AUTO_SYNC_AT)
            .ok()
            .flatten();

        if is_auto_sync_due(&settings, last_run.as_deref(), now, is_launch) {
            if let Err(err) = self.run_auto_sync_cycle().await {
                tracing::warn!(error = %err, "Scheduled auto-sync cycle finished with error");
            }
            return;
        }

        // Even if scheduled file sync is Off, still perform lightweight course discovery
        // when the user enabled automatic course discovery and >= 24h elapsed since last check.
        if settings.auto_discover_courses != AutoDiscoverMode::Off {
            let last_disc = self
                .db
                .get_vault_kv_string(KV_LAST_DISCOVERY_AT)
                .ok()
                .flatten();
            let disc_due = is_launch
                || last_disc
                    .as_deref()
                    .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
                    .map(|dt| {
                        now.signed_duration_since(dt.with_timezone(&Utc))
                            .num_seconds()
                            >= DISCOVERY_FALLBACK_INTERVAL_SECS
                    })
                    .unwrap_or(true);
            if disc_due {
                let _ = self.check_for_new_courses().await;
            }
        }
    }

    /// Executes one full auto-sync cycle:
    /// 1. Skips cleanly if a manual/active sync is already in progress.
    /// 2. Optionally runs course discovery (and auto-adds active courses if `AutoAddActive`).
    /// 3. Runs a fast incremental sync (`force_full_resync = false`, `trigger = Auto`) across
    ///    all local courses eligible for auto-sync (`auto_sync_eligible == true`) on healthy
    ///    connected Canvas accounts, silently skipping expired accounts without modal hijacks.
    /// 4. Optionally triggers connected external platform sync if `auto_sync_include_external`.
    pub async fn run_auto_sync_cycle(&self) -> LockerResult<AutoSyncStatus> {
        let Ok(_cycle_guard) = self.cycle_lock.try_lock() else {
            return self.get_status();
        };

        let current_status = self.orchestrator.get_status().status;
        if matches!(
            current_status,
            SyncRunStatus::Running | SyncRunStatus::Paused | SyncRunStatus::PausedAuth
        ) {
            return self.get_status();
        }

        let settings = self.db.get_vault_settings()?;

        // 1. Optional course discovery (also refreshes remote term/enrollment metadata on local courses).
        let mut auto_added_targets: Vec<SyncCourseTarget> = Vec::new();
        if settings.auto_discover_courses != AutoDiscoverMode::Off {
            if let Ok(disc_status) = self.check_for_new_courses().await {
                if settings.auto_discover_courses == AutoDiscoverMode::AutoAddActive
                    && !disc_status.discovered_courses.is_empty()
                {
                    for dc in &disc_status.discovered_courses {
                        if let Ok(local_cid) = self
                            .db
                            .resolve_or_allocate_course_id(&dc.account_id, dc.canvas_course_id)
                        {
                            auto_added_targets.push(SyncCourseTarget {
                                account_id: Some(dc.account_id.clone()),
                                local_course_id: local_cid,
                                canvas_course_id: dc.canvas_course_id,
                            });
                        }
                    }
                    if !auto_added_targets.is_empty() {
                        let queued_keys: HashSet<(String, i64)> = auto_added_targets
                            .iter()
                            .filter_map(|t| {
                                t.account_id
                                    .as_ref()
                                    .map(|aid| (aid.clone(), t.canvas_course_id))
                            })
                            .collect();
                        let mut guard = self
                            .discovered_courses
                            .write()
                            .expect("discovered_courses lock poisoned");
                        guard.retain(|d| {
                            !queued_keys.contains(&(d.account_id.clone(), d.canvas_course_id))
                        });
                    }
                }
            }
        }

        // 2. Gather local courses eligible for auto-sync on connected, healthy, non-demo accounts.
        let healthy_accounts: HashSet<String> = self
            .db
            .list_institutions(false)?
            .into_iter()
            .filter(|i| {
                i.auth_method != AuthMethod::Demo && !i.is_disconnected && !i.session_expired
            })
            .map(|i| i.id)
            .collect();

        let local_courses = self.db.list_courses()?;
        let mut targets: Vec<SyncCourseTarget> = Vec::new();
        let mut seen_local_ids: HashSet<i64> = HashSet::new();

        for t in auto_added_targets.iter() {
            if seen_local_ids.insert(t.local_course_id) {
                targets.push(t.clone());
            }
        }
        let auto_added_count = targets.len();

        for course in local_courses {
            if !course.auto_sync_eligible || !healthy_accounts.contains(&course.institution_id) {
                continue;
            }
            if seen_local_ids.insert(course.id) {
                targets.push(SyncCourseTarget {
                    account_id: Some(course.institution_id),
                    local_course_id: course.id,
                    canvas_course_id: course.canvas_course_id,
                });
            }
        }

        let summary = if targets.is_empty() {
            "No active courses to sync".to_string()
        } else {
            let total_targets = targets.len();
            let opts = SyncOptions {
                force_full_resync: Some(false),
                trigger: Some(SyncTrigger::Auto),
                ..Default::default()
            };
            match self.orchestrator.start_targets(targets, Some(opts)).await {
                Ok(_) => {
                    let final_snap = self.orchestrator.wait_until_settled().await;
                    format_auto_sync_summary(
                        total_targets,
                        auto_added_count,
                        final_snap.files_downloaded,
                        final_snap.articles_archived,
                        final_snap.bookmarks_saved,
                        final_snap.status,
                    )
                }
                Err(err) => {
                    tracing::warn!(error = %err, "Auto-sync could not start Canvas sync run");
                    format!("Auto-sync skipped: {err}")
                }
            }
        };

        // 3. Optional connected external platforms sync (e.g. Gradescope).
        // Skip offline demo accounts just like Canvas auto-sync does above.
        if settings.auto_sync_include_external
            && self.external_sync_manager.get_status().status != SyncRunStatus::Running
        {
            let has_healthy_external = self
                .db
                .list_external_accounts()
                .map(|accts| {
                    accts.into_iter().any(|a| {
                        !a.auth_method.eq_ignore_ascii_case("demo")
                            && !a.is_disconnected
                            && !a.session_expired
                    })
                })
                .unwrap_or(false);
            if has_healthy_external {
                let _ = self.external_sync_manager.start(None, None).await;
            }
        }

        let now_iso = Utc::now().to_rfc3339();
        let _ = self
            .db
            .set_vault_kv_string(KV_LAST_AUTO_SYNC_AT, Some(&now_iso));
        let _ = self
            .db
            .set_vault_kv_string(KV_LAST_AUTO_SYNC_SUMMARY, Some(&summary));

        let status = self.get_status()?;
        self.events.emit_auto_sync_status(status.clone());
        Ok(status)
    }
}

pub fn is_auto_sync_due(
    settings: &VaultSettings,
    last_auto_sync_at: Option<&str>,
    now: DateTime<Utc>,
    is_launch: bool,
) -> bool {
    if !settings.auto_sync_enabled {
        return false;
    }
    match settings.auto_sync_cadence {
        AutoSyncCadence::Off => false,
        AutoSyncCadence::OnLaunch => is_launch,
        cadence => {
            let Some(interval_secs) = cadence.interval_secs() else {
                return false;
            };
            let Some(last_dt) = last_auto_sync_at
                .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
                .map(|dt| dt.with_timezone(&Utc))
            else {
                return true;
            };
            now.signed_duration_since(last_dt).num_seconds() >= interval_secs
        }
    }
}

pub fn compute_next_auto_sync_at(
    enabled: bool,
    cadence: AutoSyncCadence,
    last_auto_sync_at: Option<&str>,
    now: DateTime<Utc>,
) -> Option<String> {
    if !enabled {
        return None;
    }
    let interval_secs = cadence.interval_secs()?;
    let next_dt = match last_auto_sync_at
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Utc))
    {
        Some(last_dt) => {
            let target = last_dt + chrono::Duration::seconds(interval_secs);
            if target > now {
                target
            } else {
                now
            }
        }
        None => now,
    };
    Some(next_dt.to_rfc3339())
}

fn format_auto_sync_summary(
    courses_count: usize,
    auto_added_count: usize,
    files_downloaded: u64,
    articles_archived: u64,
    bookmarks_saved: u64,
    status: SyncRunStatus,
) -> String {
    let course_noun = if courses_count == 1 {
        "active course"
    } else {
        "active courses"
    };

    if matches!(status, SyncRunStatus::Failed | SyncRunStatus::Cancelled) {
        return format!("Checked {courses_count} {course_noun} (incomplete)");
    }

    let mut additions = Vec::new();
    if files_downloaded > 0 {
        additions.push(if files_downloaded == 1 {
            "1 new file".to_string()
        } else {
            format!("{files_downloaded} new files")
        });
    }
    if articles_archived > 0 {
        additions.push(if articles_archived == 1 {
            "1 article".to_string()
        } else {
            format!("{articles_archived} articles")
        });
    }
    if bookmarks_saved > 0 {
        additions.push(if bookmarks_saved == 1 {
            "1 link".to_string()
        } else {
            format!("{bookmarks_saved} links")
        });
    }

    let prefix = if auto_added_count > 0 {
        let new_noun = if auto_added_count == 1 {
            "new course"
        } else {
            "new courses"
        };
        format!("Added {auto_added_count} {new_noun} and synced {courses_count} {course_noun}")
    } else if additions.is_empty() {
        format!("Checked {courses_count} {course_noun}, all up to date")
    } else {
        format!("Synced {courses_count} {course_noun}")
    };

    if additions.is_empty() {
        prefix
    } else {
        format!("{prefix} ({})", additions.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn schedule_due_checks_respect_cadence_and_launch() {
        let now = Utc.with_ymd_and_hms(2026, 10, 15, 14, 0, 0).unwrap();
        let mut settings = VaultSettings {
            vault_root: "/tmp/vault".to_string(),
            layout_preset: crate::models::LayoutPreset::TermCourseCategory,
            layout_template: String::new(),
            save_html_on_disk: false,
            harvest_external_pdfs: true,
            harvest_web_articles: true,
            harvest_course_site_pdfs: true,
            max_external_file_mb: 50,
            theme: crate::models::ThemePreference::System,
            term_display_style: crate::models::TermDisplayStyle::SeasonYear,
            onboarding_completed: true,
            auto_sync_enabled: true,
            auto_sync_cadence: AutoSyncCadence::Daily,
            auto_sync_include_external: true,
            auto_discover_courses: AutoDiscoverMode::Notify,
            auto_check_updates: true,
            skipped_update_version: None,
            update_snoozed_until: None,
            last_update_check_at: None,
            last_seen_app_version: None,
        };

        // Never synced before -> due immediately.
        assert!(is_auto_sync_due(&settings, None, now, false));

        // Synced 5 hours ago -> not due for Daily, not due for Every6Hours.
        let five_hours_ago = (now - chrono::Duration::hours(5)).to_rfc3339();
        assert!(!is_auto_sync_due(
            &settings,
            Some(&five_hours_ago),
            now,
            false
        ));

        // Synced 25 hours ago -> due for Daily.
        let twenty_five_hours_ago = (now - chrono::Duration::hours(25)).to_rfc3339();
        assert!(is_auto_sync_due(
            &settings,
            Some(&twenty_five_hours_ago),
            now,
            false
        ));

        // OnLaunch -> only due when `is_launch` is true.
        settings.auto_sync_cadence = AutoSyncCadence::OnLaunch;
        assert!(is_auto_sync_due(
            &settings,
            Some(&five_hours_ago),
            now,
            true
        ));
        assert!(!is_auto_sync_due(
            &settings,
            Some(&twenty_five_hours_ago),
            now,
            false
        ));

        // Disabled -> never due.
        settings.auto_sync_enabled = false;
        assert!(!is_auto_sync_due(&settings, None, now, true));
    }

    #[test]
    fn compute_next_auto_sync_handles_intervals_and_disabled() {
        let now = Utc.with_ymd_and_hms(2026, 10, 15, 14, 0, 0).unwrap();
        assert_eq!(
            compute_next_auto_sync_at(false, AutoSyncCadence::Daily, None, now),
            None
        );
        assert_eq!(
            compute_next_auto_sync_at(true, AutoSyncCadence::OnLaunch, None, now),
            None
        );

        let two_hours_ago = (now - chrono::Duration::hours(2)).to_rfc3339();
        let next = compute_next_auto_sync_at(
            true,
            AutoSyncCadence::Every6Hours,
            Some(&two_hours_ago),
            now,
        )
        .expect("should compute next run");
        let parsed = DateTime::parse_from_rfc3339(&next)
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(parsed, now + chrono::Duration::hours(4));
    }
}
