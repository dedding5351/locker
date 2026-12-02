use chrono::Utc;
use tauri::{AppHandle, Runtime, State};

use crate::auth::{
    verify_cookies, verify_pat, verify_sso_login, CredentialStore, StoredCookie, StoredCredential,
    VerifiedAuthResult,
};
use crate::canvas::{CanvasClient, CanvasClientConfig};
use crate::db::{Database, InstitutionRecord, UpsertInstitution};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    AuthMethod, AuthStatus, CanvasAccount, RemoveAccountResult, SessionState, SyncRunStatus,
    SyncStateSnapshot,
};
use crate::AppState;

const SETTING_AUTH_DISCONNECTED: &str = "auth_disconnected";

fn set_legacy_auth_disconnected_flag(db: &Database, disconnected: bool) -> LockerResult<()> {
    let now = Utc::now().to_rfc3339();
    let val = if disconnected { "true" } else { "false" };
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO vault_settings (key, value_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 value_json = excluded.value_json,
                 updated_at = excluded.updated_at",
            rusqlite::params![SETTING_AUTH_DISCONNECTED, val, now],
        )?;
        Ok(())
    })
}

/// Computes the live `SessionState` for a persisted `InstitutionRecord` using its DB flags,
/// Keychain presence, and the current `SyncStateSnapshot`.
pub fn compute_account_session_state(
    rec: &InstitutionRecord,
    credential_store: &dyn CredentialStore,
    sync_snapshot: Option<&SyncStateSnapshot>,
) -> LockerResult<SessionState> {
    if rec.auth_method == AuthMethod::Demo {
        return Ok(SessionState::Demo);
    }
    if rec.is_disconnected {
        return Ok(SessionState::Disconnected);
    }

    let has_cred = credential_store.load(&rec.id)?.is_some();
    if !has_cred || rec.session_expired {
        return Ok(SessionState::Expired);
    }

    if let Some(snap) = sync_snapshot {
        if snap.status == SyncRunStatus::PausedAuth && snap.auth_required_account_id.is_none() {
            return Ok(SessionState::Expired);
        }
    }

    Ok(SessionState::Connected)
}

/// Converts an `InstitutionRecord` into the canonical `CanvasAccount` IPC DTO.
pub fn institution_record_to_canvas_account(
    rec: &InstitutionRecord,
    credential_store: &dyn CredentialStore,
    sync_snapshot: Option<&SyncStateSnapshot>,
) -> LockerResult<CanvasAccount> {
    let session_state = compute_account_session_state(rec, credential_store, sync_snapshot)?;
    Ok(CanvasAccount {
        id: rec.id.clone(),
        base_url: rec.base_url.clone(),
        display_name: rec.display_name.clone(),
        auth_method: rec.auth_method,
        session_state,
        canvas_user_id: rec.canvas_user_id,
        user_name: rec.user_name.clone(),
        user_email: rec.user_email.clone(),
        user_avatar_url: rec.user_avatar_url.clone(),
        last_verified_at: rec.last_verified_at.clone(),
        last_synced_at: rec.last_synced_at.clone(),
        created_at: rec.created_at.clone(),
        synced_courses_count: rec.synced_courses_count,
    })
}

/// Persists a verified credential & institution atomically: resolves the canonical multi-account
/// `account_id` BEFORE saving into `CredentialStore` so an existing account's keychain entry
/// on the same host is never overwritten when adding a second user.
pub fn persist_verified_account_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    verified: &VerifiedAuthResult,
    credential: &StoredCredential,
    target_account_id: Option<&str>,
) -> LockerResult<AuthStatus> {
    let resolved_id =
        db.resolve_account_id_for_auth(&verified.base_url, verified.user.id, target_account_id)?;

    credential_store.save(&resolved_id, credential)?;

    let now = Utc::now().to_rfc3339();
    let mut adjusted = verified.clone();
    adjusted.institution_id = resolved_id.clone();

    let info = adjusted.to_institution_info(now.clone());
    let stored = db.upsert_institution(&UpsertInstitution {
        id: info.id.clone(),
        base_url: info.base_url.clone(),
        display_name: info.display_name.clone(),
        auth_method: info.auth_method,
        canvas_user_id: info.canvas_user_id,
        user_name: info.user_name.clone(),
        user_email: info.user_email.clone(),
        user_avatar_url: info.user_avatar_url.clone(),
        last_verified_at: Some(now),
    })?;
    let _ = set_legacy_auth_disconnected_flag(db, false);

    Ok(AuthStatus {
        authenticated: true,
        session_state: SessionState::Connected,
        institution: Some(stored),
    })
}

/// Core multi-account PAT connect helper (testable without `tauri::State`).
pub async fn connect_pat_account_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    base_url: &str,
    token: &str,
    account_id: Option<&str>,
    allow_localhost_http: bool,
) -> LockerResult<AuthStatus> {
    let effective_url = resolve_effective_base_url(db, base_url, account_id)?;
    let (verified, credential) = verify_pat(&effective_url, token, allow_localhost_http).await?;
    persist_verified_account_inner(db, credential_store, &verified, &credential, account_id)
}

/// Core multi-account cookie connect helper (used in headless tests and cookie refresh flows).
pub async fn connect_cookie_account_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    base_url: &str,
    cookies: Vec<StoredCookie>,
    account_id: Option<&str>,
    allow_localhost_http: bool,
) -> LockerResult<AuthStatus> {
    let effective_url = resolve_effective_base_url(db, base_url, account_id)?;
    let (verified, credential) =
        verify_cookies(&effective_url, cookies, allow_localhost_http).await?;
    persist_verified_account_inner(db, credential_store, &verified, &credential, account_id)
}

/// Core account listing helper (testable without `tauri::State`).
pub fn list_accounts_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    sync_snapshot: Option<&SyncStateSnapshot>,
) -> LockerResult<Vec<CanvasAccount>> {
    let records = db.list_institutions(false)?;
    let mut accounts = Vec::with_capacity(records.len());
    for rec in &records {
        accounts.push(institution_record_to_canvas_account(
            rec,
            credential_store,
            sync_snapshot,
        )?);
    }
    Ok(accounts)
}

/// Core account validation helper probing `GET /api/v1/users/self` for a specific account.
pub async fn validate_account_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    account_id: &str,
    allow_localhost_http: bool,
    sync_snapshot: Option<&SyncStateSnapshot>,
) -> LockerResult<CanvasAccount> {
    let Some(rec) = db.get_institution(account_id)? else {
        return Err(LockerError::invalid_input(format!(
            "Canvas account `{account_id}` not found"
        )));
    };

    if rec.auth_method == AuthMethod::Demo {
        return institution_record_to_canvas_account(&rec, credential_store, sync_snapshot);
    }

    let Some(credential) = credential_store.load(&rec.id)? else {
        if !rec.is_disconnected {
            db.set_institution_session_expired(&rec.id, true)?;
        }
        let refreshed = db.get_institution(&rec.id)?.unwrap_or(rec);
        return institution_record_to_canvas_account(&refreshed, credential_store, sync_snapshot);
    };

    let client = CanvasClient::with_config(
        credential,
        CanvasClientConfig {
            allow_localhost_http,
            ..CanvasClientConfig::default()
        },
    )?;

    match client.get_current_user().await {
        Ok(user) => {
            let now = Utc::now().to_rfc3339();
            let user_name = if user.name.trim().is_empty() {
                user.short_name.clone().or(rec.user_name.clone())
            } else {
                Some(user.name.clone())
            };
            let user_email = user
                .best_email()
                .map(ToOwned::to_owned)
                .or(rec.user_email.clone());
            let user_avatar_url = user.avatar_url.clone().or(rec.user_avatar_url.clone());

            db.upsert_institution(&UpsertInstitution {
                id: rec.id.clone(),
                base_url: rec.base_url.clone(),
                display_name: rec.display_name.clone(),
                auth_method: rec.auth_method,
                canvas_user_id: Some(user.id),
                user_name,
                user_email,
                user_avatar_url,
                last_verified_at: Some(now),
            })?;

            let updated = db
                .get_institution(&rec.id)?
                .ok_or_else(|| LockerError::internal("Account disappeared after validation"))?;
            institution_record_to_canvas_account(&updated, credential_store, sync_snapshot)
        }
        Err(LockerError::AuthRequired { .. }) => {
            db.set_institution_session_expired(&rec.id, true)?;
            let updated = db.get_institution(&rec.id)?.unwrap_or(rec);
            institution_record_to_canvas_account(&updated, credential_store, sync_snapshot)
        }
        Err(err) => Err(err),
    }
}

/// Core account disconnect helper (deletes Keychain credentials, sets `is_disconnected = 1`,
/// keeps SQLite courses and local vault files untouched).
pub fn disconnect_account_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    account_id: Option<&str>,
) -> LockerResult<()> {
    let target = match account_id {
        Some(aid) => db.get_institution(aid)?,
        None => db.get_active_institution_record()?,
    };

    if let Some(inst) = target {
        if inst.auth_method != AuthMethod::Demo {
            if let Err(err) = credential_store.delete(&inst.id) {
                tracing::warn!(
                    institution_id = %inst.id,
                    error = %err,
                    "Failed to delete stored Canvas credential during disconnect"
                );
            }
        }
        db.set_institution_disconnected(&inst.id, true)?;
    }

    // Keep legacy flag aligned only when no remaining connected non-demo accounts exist.
    let any_connected = db
        .list_institutions(false)?
        .into_iter()
        .any(|r| !r.is_disconnected);
    if !any_connected {
        let _ = set_legacy_auth_disconnected_flag(db, true);
    }

    Ok(())
}

/// Core account removal helper (refuses if sync active for that account, deletes Keychain entry,
/// soft-hides or hard-deletes SQLite metadata per `delete_local_courses`; never deletes disk files).
pub fn remove_account_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    sync_snapshot: Option<&SyncStateSnapshot>,
    account_id: &str,
    delete_local_courses: bool,
) -> LockerResult<RemoveAccountResult> {
    if let Some(snap) = sync_snapshot {
        let sync_in_flight = matches!(
            snap.status,
            SyncRunStatus::Running | SyncRunStatus::Paused | SyncRunStatus::PausedAuth
        );
        if sync_in_flight {
            let touches_account = snap.active_account_id.as_deref() == Some(account_id)
                || snap.auth_required_account_id.as_deref() == Some(account_id)
                || snap
                    .courses
                    .iter()
                    .any(|c| c.institution_id.as_deref() == Some(account_id));
            if touches_account {
                return Err(LockerError::invalid_input(
                    "Cancel or finish the active sync for this account before removing it",
                ));
            }
        }
    }

    let Some(inst) = db.get_institution(account_id)? else {
        return Err(LockerError::invalid_input(format!(
            "Canvas account `{account_id}` not found"
        )));
    };

    if inst.auth_method != AuthMethod::Demo {
        if let Err(err) = credential_store.delete(&inst.id) {
            tracing::warn!(
                institution_id = %inst.id,
                error = %err,
                "Failed to delete stored Canvas credential during account removal"
            );
        }
    }

    let removed_courses_count = db.remove_institution(&inst.id, delete_local_courses)?;

    Ok(RemoveAccountResult {
        account_id: inst.id,
        removed_courses_count,
    })
}

fn resolve_effective_base_url(
    db: &Database,
    base_url: &str,
    account_id: Option<&str>,
) -> LockerResult<String> {
    let trimmed = base_url.trim();
    if !trimmed.is_empty() {
        return Ok(trimmed.to_string());
    }
    if let Some(aid) = account_id {
        if let Some(existing) = db.get_institution(aid)? {
            return Ok(existing.base_url);
        }
        return Err(LockerError::invalid_input(format!(
            "Canvas account `{aid}` not found"
        )));
    }
    Err(LockerError::invalid_input(
        "Canvas institution URL cannot be empty",
    ))
}

#[tauri::command]
pub async fn auth_get_status(state: State<'_, AppState>) -> LockerResult<AuthStatus> {
    let db = state.database();
    let Some(rec) = db.get_active_institution_record()? else {
        return Ok(AuthStatus {
            authenticated: false,
            session_state: SessionState::Disconnected,
            institution: None,
        });
    };

    let sync_snap = state.orchestrator().get_status();
    let session_state =
        compute_account_session_state(&rec, state.credential_store().as_ref(), Some(&sync_snap))?;

    if session_state == SessionState::Disconnected {
        return Ok(AuthStatus {
            authenticated: false,
            session_state: SessionState::Disconnected,
            institution: None,
        });
    }

    Ok(AuthStatus {
        authenticated: matches!(session_state, SessionState::Connected | SessionState::Demo),
        session_state,
        institution: Some(rec.to_institution_info()),
    })
}

#[tauri::command]
pub async fn auth_list_accounts(state: State<'_, AppState>) -> LockerResult<Vec<CanvasAccount>> {
    let db = state.database();
    let sync_snap = state.orchestrator().get_status();
    list_accounts_inner(&db, state.credential_store().as_ref(), Some(&sync_snap))
}

#[tauri::command]
pub async fn auth_start_sso_login<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    base_url: String,
    account_id: Option<String>,
) -> LockerResult<AuthStatus> {
    let db = state.database();
    let effective_url = resolve_effective_base_url(&db, &base_url, account_id.as_deref())?;
    let use_incognito = true;
    let allow_origin_redirect = account_id.is_none();
    let (verified, credential) = verify_sso_login(
        &app,
        &effective_url,
        state.allow_localhost_http(),
        use_incognito,
        allow_origin_redirect,
    )
    .await?;

    persist_verified_account_inner(
        &db,
        state.credential_store().as_ref(),
        &verified,
        &credential,
        account_id.as_deref(),
    )
}

#[tauri::command]
pub async fn auth_connect_pat(
    state: State<'_, AppState>,
    base_url: String,
    token: String,
    account_id: Option<String>,
) -> LockerResult<AuthStatus> {
    let db = state.database();
    connect_pat_account_inner(
        &db,
        state.credential_store().as_ref(),
        &base_url,
        &token,
        account_id.as_deref(),
        state.allow_localhost_http(),
    )
    .await
}

#[tauri::command]
pub async fn auth_validate_account(
    state: State<'_, AppState>,
    account_id: String,
) -> LockerResult<CanvasAccount> {
    let db = state.database();
    let sync_snap = state.orchestrator().get_status();
    validate_account_inner(
        &db,
        state.credential_store().as_ref(),
        &account_id,
        state.allow_localhost_http(),
        Some(&sync_snap),
    )
    .await
}

#[tauri::command]
pub async fn auth_disconnect(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> LockerResult<()> {
    let db = state.database();
    disconnect_account_inner(
        &db,
        state.credential_store().as_ref(),
        account_id.as_deref(),
    )
}

#[tauri::command]
pub async fn auth_remove_account(
    state: State<'_, AppState>,
    account_id: String,
    delete_local_courses: Option<bool>,
) -> LockerResult<RemoveAccountResult> {
    let db = state.database();
    let sync_snap = state.orchestrator().get_status();
    remove_account_inner(
        &db,
        state.credential_store().as_ref(),
        Some(&sync_snap),
        &account_id,
        delete_local_courses.unwrap_or(false),
    )
}

/// Clears the legacy disconnected flag when Demo Vault is seeded.
pub(crate) fn clear_auth_disconnected_flag(db: &Database) -> LockerResult<()> {
    set_legacy_auth_disconnected_flag(db, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{MemoryCredentialStore, VerifiedAuthResult};
    use crate::canvas::CanvasUser;
    use crate::db::{UpsertCourse, UpsertFile};
    use crate::models::{CourseSyncStatus, EnrollmentState, SyncCourseProgress};
    use crate::search::fts::{reindex_course, search_query};
    use crate::vault::fs_ops::atomic_write_str;
    use tempfile::TempDir;

    fn sample_verified(url: &str, display: &str, user_id: i64, name: &str) -> VerifiedAuthResult {
        VerifiedAuthResult {
            institution_id: crate::auth::institution_id_for_url(url),
            base_url: url.to_string(),
            display_name: display.to_string(),
            auth_method: AuthMethod::Pat,
            user: CanvasUser {
                id: user_id,
                name: name.to_string(),
                short_name: Some(name.to_string()),
                sortable_name: None,
                primary_email: Some(format!("u{user_id}@example.edu")),
                email: None,
                login_id: None,
                avatar_url: None,
            },
        }
    }

    fn pat_cred(url: &str, token: &str) -> StoredCredential {
        StoredCredential::PersonalAccessToken {
            base_url: url.to_string(),
            token: token.to_string(),
        }
    }

    fn extract_pat_token(cred: Option<StoredCredential>) -> Option<String> {
        match cred {
            Some(StoredCredential::PersonalAccessToken { token, .. }) => Some(token),
            _ => None,
        }
    }

    #[test]
    fn multi_account_same_host_two_users_and_distinct_hosts_do_not_overwrite_credentials() {
        let db = Database::open_in_memory().expect("in-memory db");
        let store = MemoryCredentialStore::new();

        // Account 1: Host A, User 42
        let v1 = sample_verified("https://canvas.pacifictech.edu", "Pacific Tech", 42, "Ada");
        let s1 = persist_verified_account_inner(
            &db,
            &store,
            &v1,
            &pat_cred(&v1.base_url, "token-user-42"),
            None,
        )
        .expect("connect user 42");
        let id1 = s1.institution.as_ref().unwrap().id.clone();

        // Account 2: SAME Host A, DIFFERENT User 99 -> must get distinct account_id & keychain slot!
        let v2 = sample_verified(
            "https://canvas.pacifictech.edu",
            "Pacific Tech",
            99,
            "Grace",
        );
        let s2 = persist_verified_account_inner(
            &db,
            &store,
            &v2,
            &pat_cred(&v2.base_url, "token-user-99"),
            None,
        )
        .expect("connect user 99 on same host");
        let id2 = s2.institution.as_ref().unwrap().id.clone();

        // Account 3: DIFFERENT Host B, User 42
        let v3 = sample_verified("https://canvas.stateext.edu", "State Extension", 42, "Ada");
        let s3 = persist_verified_account_inner(
            &db,
            &store,
            &v3,
            &pat_cred(&v3.base_url, "token-host-b"),
            None,
        )
        .expect("connect host B");
        let id3 = s3.institution.as_ref().unwrap().id.clone();

        assert_ne!(id1, id2);
        assert_ne!(id1, id3);
        assert_ne!(id2, id3);

        // Verify all 3 credentials are isolated in credential store
        assert_eq!(
            extract_pat_token(store.load(&id1).unwrap()).as_deref(),
            Some("token-user-42")
        );
        assert_eq!(
            extract_pat_token(store.load(&id2).unwrap()).as_deref(),
            Some("token-user-99")
        );
        assert_eq!(
            extract_pat_token(store.load(&id3).unwrap()).as_deref(),
            Some("token-host-b")
        );

        let listed = list_accounts_inner(&db, &store, None).unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed
            .iter()
            .all(|a| a.session_state == SessionState::Connected));

        // Targeted reconnect with WRONG user on Account 1 is rejected without overwriting Keychain!
        let wrong_user = sample_verified(
            "https://canvas.pacifictech.edu",
            "Pacific Tech",
            99,
            "Grace",
        );
        let err = persist_verified_account_inner(
            &db,
            &store,
            &wrong_user,
            &pat_cred(&wrong_user.base_url, "bad-overwrite"),
            Some(&id1),
        )
        .expect_err("reconnecting with different Canvas user must fail");
        assert!(matches!(err, LockerError::InvalidInput { .. }));
        assert_eq!(
            extract_pat_token(store.load(&id1).unwrap()).as_deref(),
            Some("token-user-42"),
            "rejected reconnect must not overwrite original credential"
        );

        // Disconnecting Account 2 leaves Account 1 and Account 3 Connected!
        disconnect_account_inner(&db, &store, Some(&id2)).expect("disconnect account 2");
        assert!(store.load(&id2).unwrap().is_none());
        assert!(store.load(&id1).unwrap().is_some());
        assert!(store.load(&id3).unwrap().is_some());

        let after_disc = list_accounts_inner(&db, &store, None).unwrap();
        assert_eq!(
            after_disc
                .iter()
                .find(|a| a.id == id2)
                .unwrap()
                .session_state,
            SessionState::Disconnected
        );
        assert_eq!(
            after_disc
                .iter()
                .find(|a| a.id == id1)
                .unwrap()
                .session_state,
            SessionState::Connected
        );
        assert_eq!(
            after_disc
                .iter()
                .find(|a| a.id == id3)
                .unwrap()
                .session_state,
            SessionState::Connected
        );
    }

    #[test]
    fn remove_account_soft_hides_relinks_deletes_index_safely_and_guards_active_sync() {
        let vault = TempDir::new().expect("tempdir");
        let db = Database::open(vault.path()).expect("open db");
        let store = MemoryCredentialStore::new();

        let v_a = sample_verified("https://canvas.schoola.edu", "School A", 10, "Ada");
        let id_a = persist_verified_account_inner(
            &db,
            &store,
            &v_a,
            &pat_cred(&v_a.base_url, "pat-a"),
            None,
        )
        .unwrap()
        .institution
        .unwrap()
        .id;

        let v_b = sample_verified("https://canvas.schoolb.edu", "School B", 20, "Ada");
        let id_b = persist_verified_account_inner(
            &db,
            &store,
            &v_b,
            &pat_cred(&v_b.base_url, "pat-b"),
            None,
        )
        .unwrap()
        .institution
        .unwrap()
        .id;

        let cid_a = db.resolve_or_allocate_course_id(&id_a, 101).unwrap();
        let syl_a_rel = "2025 Fall/CS 101 - Systems/Syllabus.md";
        atomic_write_str(&vault.path().join(syl_a_rel), "# Quantum Cache Study\n").unwrap();
        db.upsert_course_with_canvas_id(
            &UpsertCourse {
                id: cid_a,
                institution_id: id_a.clone(),
                course_code: "CS 101".into(),
                name: "Systems".into(),
                term_id: Some(1),
                term_name: "2025 Fall".into(),
                enrollment_state: EnrollmentState::Active,
                workflow_state: "available".into(),
                start_at: None,
                end_at: None,
                instructor_names: vec![],
                syllabus_html: Some("<p>Quantum Cache Study</p>".into()),
                syllabus_md_path: Some(syl_a_rel.into()),
                accent_hue: None,
                selected_for_sync: true,
                sync_status: CourseSyncStatus::Synced,
                last_synced_at: Some("2025-10-18T10:00:00Z".into()),
                raw_json: None,
            },
            101,
        )
        .unwrap();
        let fid_a = db
            .resolve_or_allocate_child_id("file", cid_a, 5001)
            .unwrap();
        db.upsert_file_with_canvas_id(
            &UpsertFile {
                id: fid_a,
                course_id: cid_a,
                folder_path: None,
                display_name: "Lec.pdf".into(),
                filename: "Lec.pdf".into(),
                content_type: "application/pdf".into(),
                size_bytes: 10,
                source_url: None,
                canvas_updated_at: None,
                discovered_via: "files_api".into(),
                local_path: None,
                sha256: None,
                download_status: "downloaded".into(),
                error_message: None,
            },
            5001,
        )
        .unwrap();
        reindex_course(&db, vault.path(), cid_a).unwrap();

        // Guard: cannot remove account A while a sync touching account A is running
        let running_snap = SyncStateSnapshot {
            run_id: Some("run-1".into()),
            status: SyncRunStatus::Running,
            started_at: Some("2025-10-18T10:00:00Z".into()),
            finished_at: None,
            active_account_id: Some(id_a.clone()),
            active_course_id: Some(cid_a),
            active_course_name: Some("Systems".into()),
            stage: Some(crate::models::SyncStage::Files),
            message: None,
            courses_total: 1,
            courses_done: 0,
            files_downloaded: 0,
            articles_archived: 0,
            bookmarks_saved: 0,
            current_item_progress: None,
            courses: vec![SyncCourseProgress {
                course_id: cid_a,
                institution_id: Some(id_a.clone()),
                institution_name: Some("School A".into()),
                course_code: "CS 101".into(),
                course_name: "Systems".into(),
                sync_status: CourseSyncStatus::Syncing,
                stage: Some(crate::models::SyncStage::Files),
                message: None,
                files_downloaded: 0,
                articles_archived: 0,
                bookmarks_saved: 0,
                warnings: vec![],
            }],
            warnings: vec![],
            auth_required_reason: None,
            auth_required_account_id: None,
            auth_required_institution_name: None,
            auth_required_institution_url: None,
            auth_required_auth_method: None,
        };
        assert!(remove_account_inner(&db, &store, Some(&running_snap), &id_a, false).is_err());
        // Removing unrelated Account B IS allowed while Account A is syncing!
        let rem_b = remove_account_inner(&db, &store, Some(&running_snap), &id_b, false)
            .expect("unrelated account B can be removed");
        assert_eq!(rem_b.removed_courses_count, 0);

        // Soft-remove Account A (`delete_local_courses = false`): hidden from list, Keychain wiped,
        // local course + FTS5 + institution badge + disk file ALL preserved!
        let soft = remove_account_inner(&db, &store, None, &id_a, false).expect("soft remove A");
        assert_eq!(soft.account_id, id_a);
        assert_eq!(soft.removed_courses_count, 0);
        assert!(store.load(&id_a).unwrap().is_none());
        assert!(list_accounts_inner(&db, &store, None).unwrap().is_empty());

        let courses_preserved = db.list_courses().unwrap();
        assert_eq!(courses_preserved.len(), 1);
        assert_eq!(courses_preserved[0].institution_name, "School A");
        assert!(!search_query(&db, "Quantum Cache", None)
            .unwrap()
            .hits
            .is_empty());
        assert!(vault.path().join(syl_a_rel).is_file());

        // Re-adding the same `(base_url, canvas_user_id)` un-hides and seamlessly re-links Account A!
        let relinked = persist_verified_account_inner(
            &db,
            &store,
            &v_a,
            &pat_cred(&v_a.base_url, "pat-a-v2"),
            None,
        )
        .expect("relink account A");
        assert_eq!(relinked.institution.unwrap().id, id_a);
        let accounts_relinked = list_accounts_inner(&db, &store, None).unwrap();
        assert_eq!(accounts_relinked.len(), 1);
        assert_eq!(accounts_relinked[0].synced_courses_count, 1);
        assert_eq!(accounts_relinked[0].session_state, SessionState::Connected);

        // Hard-remove Account A (`delete_local_courses = true`): clears SQLite courses + FTS5 +
        // entity_id_map, NEVER deletes user vault files on disk!
        let hard = remove_account_inner(&db, &store, None, &id_a, true).expect("hard remove A");
        assert_eq!(hard.removed_courses_count, 1);
        assert!(db.list_courses().unwrap().is_empty());
        assert!(search_query(&db, "Quantum Cache", None)
            .unwrap()
            .hits
            .is_empty());
        assert!(
            vault.path().join(syl_a_rel).is_file(),
            "vault files on disk must NEVER be deleted when removing an account"
        );
    }
}
