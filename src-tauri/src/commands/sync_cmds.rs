use std::collections::HashMap;

use tauri::State;

use crate::auth::CredentialStore;
use crate::db::Database;
use crate::demo::list_demo_remote_courses;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AuthMethod, AutoSyncStatus, CourseSummary, CourseSyncPolicy, CourseSyncStatus,
    RemoteCourseSummary, SyncOptions, SyncScope, SyncStartResult, SyncStateSnapshot, SyncTrigger,
};
use crate::sync::KeychainCredentialProvider;
use crate::AppState;

/// Core account-scoped remote course fetcher (directly testable without `tauri::State`).
pub async fn fetch_remote_courses_for_account_inner(
    db: &Database,
    credential_store: std::sync::Arc<dyn CredentialStore>,
    account_id: Option<&str>,
    allow_localhost_http: bool,
) -> LockerResult<Vec<RemoteCourseSummary>> {
    let target = match account_id {
        Some(aid) => db.get_institution(aid)?.ok_or_else(|| {
            LockerError::invalid_input(format!("Canvas account `{aid}` not found"))
        })?,
        None => db.get_active_institution_record()?.ok_or_else(|| {
            LockerError::auth_required("Connect your Canvas account before fetching courses")
        })?,
    };

    if target.auth_method == AuthMethod::Demo {
        return list_demo_remote_courses(db, &target.id);
    }

    let provider =
        KeychainCredentialProvider::new(credential_store, db.clone(), allow_localhost_http);
    let (client, inst_id) = match provider.build_canvas_client_for_account(&target.id) {
        Ok(pair) => pair,
        Err(err @ LockerError::AuthRequired { .. }) => {
            if !target.is_disconnected {
                let _ = db.set_institution_session_expired(&target.id, true);
            }
            return Err(err);
        }
        Err(err) => return Err(err),
    };

    let remote_courses = match client.list_courses().await {
        Ok(list) => list,
        Err(err @ LockerError::AuthRequired { .. }) => {
            let _ = db.set_institution_session_expired(&inst_id, true);
            return Err(err);
        }
        Err(err) => return Err(err),
    };

    let local_map: HashMap<i64, CourseSummary> = db
        .list_courses_for_institution(&inst_id)?
        .into_iter()
        .map(|c| (c.canvas_course_id, c))
        .collect();

    let now = chrono::Utc::now();
    let mut date_lookup = crate::sync::activity::TermDateLookup::default();
    for course in &remote_courses {
        let term_id = course
            .term
            .as_ref()
            .map(|t| t.id)
            .or(course.enrollment_term_id);
        date_lookup.record(
            &inst_id,
            term_id,
            &course.term_name(),
            &crate::sync::activity::TermDateContext {
                term_start_at: course.term.as_ref().and_then(|t| t.start_at.clone()),
                term_end_at: course.term.as_ref().and_then(|t| t.end_at.clone()),
                start_at: course.start_at.clone(),
                end_at: course.end_at.clone(),
            },
        );
    }

    let mut summaries = Vec::with_capacity(remote_courses.len());
    for course in remote_courses {
        let local = local_map.get(&course.id);
        let already_added = local.is_some();
        let already_synced = local
            .map(|l| {
                matches!(
                    l.sync_status,
                    CourseSyncStatus::Synced | CourseSyncStatus::Partial
                )
            })
            .unwrap_or(false);
        let sync_status = local.map(|l| l.sync_status);
        let last_synced_at = local.and_then(|l| l.last_synced_at.clone());
        let term_id = course
            .term
            .as_ref()
            .map(|t| t.id)
            .or(course.enrollment_term_id);
        let term_name = course.term_name();
        let course_code = course.display_code();
        let name = course.display_name();
        let enrollment_state = course.derived_enrollment_state();
        let workflow_state = course
            .workflow_state
            .clone()
            .unwrap_or_else(|| "available".to_string());
        let access_restricted = course.is_access_restricted();
        let own_dates = crate::sync::activity::TermDateContext {
            term_start_at: course.term.as_ref().and_then(|t| t.start_at.clone()),
            term_end_at: course.term.as_ref().and_then(|t| t.end_at.clone()),
            start_at: course.start_at.clone(),
            end_at: course.end_at.clone(),
        };
        let resolved_dates = date_lookup.resolve(&inst_id, term_id, &term_name, &own_dates);
        let assessment = crate::sync::activity::classify_course_activity(
            &crate::sync::activity::CourseActivityInput {
                institution_id: &inst_id,
                is_demo: false,
                course_code: &course_code,
                name: &name,
                term_name: &term_name,
                enrollment_state,
                workflow_state: &workflow_state,
                access_restricted,
                dates: resolved_dates,
                last_synced_at: last_synced_at.as_deref(),
                latest_activity_at: None,
            },
            now,
        );

        summaries.push(RemoteCourseSummary {
            id: course.id,
            account_id: inst_id.clone(),
            local_course_id: local.map(|l| l.id),
            course_code,
            name,
            term_id,
            term_name,
            term_start_at: course.term.as_ref().and_then(|t| t.start_at.clone()),
            term_end_at: course.term.as_ref().and_then(|t| t.end_at.clone()),
            enrollment_state,
            workflow_state,
            start_at: course.start_at.clone(),
            end_at: course.end_at.clone(),
            instructor_names: course.instructor_names(),
            access_restricted,
            already_added,
            already_synced,
            sync_status,
            last_synced_at,
            activity_status: assessment.status,
            activity_reason: Some(assessment.reason),
        });
    }

    Ok(summaries)
}

#[tauri::command]
pub async fn sync_fetch_remote_courses(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> LockerResult<Vec<RemoteCourseSummary>> {
    let db = state.database();
    fetch_remote_courses_for_account_inner(
        &db,
        state.credential_store(),
        account_id.as_deref(),
        state.allow_localhost_http(),
    )
    .await
}

#[tauri::command]
pub async fn sync_add_courses(
    state: State<'_, AppState>,
    account_id: String,
    remote_course_ids: Vec<i64>,
    options: Option<SyncOptions>,
) -> LockerResult<SyncStartResult> {
    let db = state.database();
    let Some(inst) = db.get_institution(&account_id)? else {
        return Err(LockerError::invalid_input(format!(
            "Canvas account `{account_id}` not found"
        )));
    };

    let orchestrator = state.orchestrator();
    if inst.auth_method == AuthMethod::Demo {
        let mut seen = std::collections::HashSet::new();
        let deduped: Vec<i64> = remote_course_ids
            .into_iter()
            .filter(|id| seen.insert(*id))
            .collect();
        let catalog = list_demo_remote_courses(&db, &account_id)?;
        let by_id: HashMap<i64, RemoteCourseSummary> =
            catalog.into_iter().map(|c| (c.id, c)).collect();
        let mut courses_meta = Vec::with_capacity(deduped.len());
        for cid in deduped {
            let meta = by_id.get(&cid).ok_or_else(|| {
                LockerError::invalid_input(format!(
                    "Demo course {cid} is not in the Demo Vault catalog"
                ))
            })?;
            courses_meta.push((cid, meta.course_code.clone(), meta.name.clone()));
        }
        let vault_root = state.vault_root();
        let db_clone = db.clone();
        let aid_clone = account_id.clone();
        return orchestrator
            .run_demo_incremental_sync(
                account_id,
                inst.display_name,
                courses_meta,
                move |remote_cid| {
                    let (local_cid, added_files) = crate::demo::seed_demo_course_with_stats(
                        &vault_root,
                        &db_clone,
                        &aid_clone,
                        remote_cid,
                    )?;
                    if let Err(err) =
                        crate::sync::reconciliation::reconcile_external_links_for_course(
                            &db_clone,
                            &vault_root,
                            local_cid,
                        )
                    {
                        tracing::warn!(
                            course_id = local_cid,
                            error = %err,
                            "Demo course external reconciliation warning (non-fatal)"
                        );
                    }
                    Ok((local_cid, added_files))
                },
            )
            .await;
    }

    let start_res = orchestrator
        .start_for_account(account_id, remote_course_ids, options)
        .await?;

    // Run DB-only Step A course-link matching (no filesystem relocation here so we never race
    // with the background Canvas orchestrator; Stage 11 performs single-pass file relocation).
    if let Err(err) = crate::sync::reconciliation::reconcile_course_links_only(&db, None) {
        tracing::warn!(
            error = %err,
            "sync_add_courses external course-link matching warning (non-fatal)"
        );
    }

    Ok(start_res)
}

#[tauri::command]
pub async fn sync_start(
    state: State<'_, AppState>,
    course_ids: Vec<i64>,
    options: Option<SyncOptions>,
    account_id: Option<String>,
) -> LockerResult<SyncStartResult> {
    if let Some(aid) = account_id {
        return sync_add_courses(state, aid, course_ids, options).await;
    }
    let orchestrator = state.orchestrator();
    orchestrator.start(course_ids, options).await
}

#[tauri::command]
pub async fn sync_pause(state: State<'_, AppState>) -> LockerResult<()> {
    let orchestrator = state.orchestrator();
    orchestrator.pause().await
}

#[tauri::command]
pub async fn sync_resume(state: State<'_, AppState>) -> LockerResult<()> {
    let orchestrator = state.orchestrator();
    orchestrator.resume().await
}

#[tauri::command]
pub async fn sync_cancel(state: State<'_, AppState>) -> LockerResult<()> {
    let orchestrator = state.orchestrator();
    orchestrator.cancel().await
}

#[tauri::command]
pub async fn sync_get_status(state: State<'_, AppState>) -> LockerResult<SyncStateSnapshot> {
    Ok(state.orchestrator().get_status())
}

#[tauri::command]
pub async fn sync_get_auto_status(state: State<'_, AppState>) -> LockerResult<AutoSyncStatus> {
    state.auto_sync_manager().get_status()
}

#[tauri::command]
pub async fn sync_check_new_courses(state: State<'_, AppState>) -> LockerResult<AutoSyncStatus> {
    state.auto_sync_manager().check_for_new_courses().await
}

#[tauri::command]
pub async fn sync_dismiss_discovered_course(
    state: State<'_, AppState>,
    account_id: String,
    canvas_course_id: i64,
) -> LockerResult<AutoSyncStatus> {
    state
        .auto_sync_manager()
        .dismiss_discovered_course(&account_id, canvas_course_id)
}

#[tauri::command]
pub async fn sync_start_smart(
    state: State<'_, AppState>,
    scope: SyncScope,
    force_full: Option<bool>,
) -> LockerResult<SyncStartResult> {
    let db = state.database();
    let courses = db.list_courses()?;
    let selected_ids: Vec<i64> = match scope {
        SyncScope::Active => courses
            .into_iter()
            .filter(|c| c.auto_sync_eligible)
            .map(|c| c.id)
            .collect(),
        SyncScope::All => courses.into_iter().map(|c| c.id).collect(),
    };

    if selected_ids.is_empty() {
        return Err(LockerError::invalid_input(match scope {
            SyncScope::Active => {
                "No active courses are scheduled for sync. Choose Sync all courses or pin a course to Always include."
            }
            SyncScope::All => "No courses are archived in Locker yet.",
        }));
    }

    let options = SyncOptions {
        force_full_resync: force_full,
        trigger: Some(SyncTrigger::Manual),
        ..Default::default()
    };
    state
        .orchestrator()
        .start(selected_ids, Some(options))
        .await
}

#[tauri::command]
pub async fn course_set_sync_policy(
    state: State<'_, AppState>,
    course_id: i64,
    policy: CourseSyncPolicy,
) -> LockerResult<CourseSummary> {
    let db = state.database();
    let updated = db
        .set_course_sync_policy(course_id, policy)?
        .ok_or_else(|| LockerError::invalid_input(format!("Course {course_id} not found")))?;
    state.auto_sync_manager().notify_settings_changed();
    Ok(updated)
}
