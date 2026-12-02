use std::fs;
use std::path::Path;

use chrono::Utc;
use tauri::{AppHandle, State};
use url::Url;

use crate::auth::types::{
    external_account_id, normalize_institution_url, normalized_origin_string, CredentialStore,
    StoredCookie, StoredCredential,
};
use crate::auth::webview_login::{
    run_webview_login, RequiredCookieMode, WebViewLoginConfig, WebViewProbeOutcome,
};
use crate::connectors::gradescope::{
    has_gradescope_session_cookies, GradescopeClient, GradescopeClientConfig,
    GradescopeDomDiagnostic, GradescopeProfile,
};
use crate::connectors::matcher::match_course_with_external_id;
use crate::connectors::ConnectorPlatform;
use crate::db::{
    deterministic_external_course_link_id, Database, UpsertExternalAccount,
    UpsertExternalCourseLink,
};
use crate::error::{LockerError, LockerResult};
use crate::models::{
    ExternalAccount, ExternalCourseLink, ExternalSubmissionDto, ExternalSyncResult,
    ExternalSyncRunSnapshot,
};
use crate::sync::external_sync::{run_external_sync, ExternalSyncOptions};
use crate::sync::reconciliation::{
    build_canvas_course_candidates, reconcile_external_links_for_course_opt_vault,
};
use crate::vault::fs_ops::{prune_empty_dirs, resolve_vault_path};
use crate::AppState;

const DEFAULT_GRADESCOPE_URL: &str = "https://www.gradescope.com";
const GRADESCOPE_WEBVIEW_LABEL: &str = "gradescope-sso-login";
const GRADESCOPE_WEBVIEW_TITLE: &str = "Sign in to Gradescope";

fn gradescope_config(allow_localhost_http: bool) -> GradescopeClientConfig {
    let mut cfg = GradescopeClientConfig {
        allow_localhost_http,
        ..GradescopeClientConfig::default()
    };
    if allow_localhost_http {
        cfg.request_delay_ms = 0;
        cfg.request_jitter_ms = 0;
        cfg.initial_backoff_ms = 10;
        cfg.max_backoff_ms = 50;
    }
    cfg
}

// ============================================================================
// Pure / Headless Inner Functions (100% testable without Tauri runtime)
// ============================================================================

pub fn connector_list_accounts_inner(db: &Database) -> LockerResult<Vec<ExternalAccount>> {
    Ok(db
        .list_external_accounts()?
        .into_iter()
        .filter(|acct| ConnectorPlatform::from_str_opt(&acct.platform).is_some())
        .collect())
}

fn persist_gradescope_account(
    db: &Database,
    credential_store: &dyn CredentialStore,
    base_url: &str,
    profile: &GradescopeProfile,
    credential: &StoredCredential,
) -> LockerResult<ExternalAccount> {
    let external_user_id = profile
        .user_id
        .clone()
        .or_else(|| profile.email.clone())
        .or_else(|| profile.name.clone())
        .unwrap_or_else(|| "default".to_string());
    let account_id = external_account_id("gradescope", base_url, &external_user_id);

    credential_store.save_platform("gradescope", &account_id, credential)?;

    let now = Utc::now().to_rfc3339();
    db.upsert_external_account(&UpsertExternalAccount {
        id: account_id,
        platform: "gradescope".to_string(),
        base_url: base_url.to_string(),
        display_name: "Gradescope".to_string(),
        auth_method: "sso_cookie".to_string(),
        external_user_id: Some(external_user_id),
        user_name: profile.name.clone(),
        user_email: profile.email.clone(),
        metadata_json: None,
        last_verified_at: Some(now),
    })
}

/// Verifies captured Gradescope session cookies against `GET /account`, stores them under
/// `platform:gradescope:<account_id>`, and persists the `external_accounts` row.
pub async fn connector_connect_gradescope_cookies_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    base_url: Option<&str>,
    cookies: Vec<StoredCookie>,
    allow_localhost_http: bool,
) -> LockerResult<ExternalAccount> {
    if !has_gradescope_session_cookies(&cookies) {
        return Err(LockerError::auth_required(
            "Gradescope sign-in requires both _gradescope_session and signed_token cookies",
        ));
    }

    let raw_base = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_GRADESCOPE_URL);
    let origin_url = normalize_institution_url(raw_base, allow_localhost_http)?;
    let normalized_origin = normalized_origin_string(&origin_url);

    let credential = StoredCredential::SessionCookies {
        base_url: normalized_origin.clone(),
        cookies,
    };
    let client =
        GradescopeClient::with_config(credential.clone(), gradescope_config(allow_localhost_http))?;
    let profile = client.verify_session().await?;

    persist_gradescope_account(
        db,
        credential_store,
        &normalized_origin,
        &profile,
        &credential,
    )
}

pub fn connector_disconnect_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    account_id: &str,
) -> LockerResult<()> {
    let account = db.get_external_account(account_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("External account `{account_id}` not found"))
    })?;
    credential_store.delete_platform(&account.platform, account_id)?;
    db.set_external_account_disconnected(account_id, true)?;
    Ok(())
}

pub fn connector_remove_account_inner(
    db: &Database,
    vault_root: &Path,
    credential_store: &dyn CredentialStore,
    account_id: &str,
    delete_local_data: bool,
) -> LockerResult<()> {
    let account = db.get_external_account(account_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("External account `{account_id}` not found"))
    })?;
    let _ = credential_store.delete_platform(&account.platform, account_id);
    let paths_to_delete =
        db.delete_external_account_with_vault(account_id, delete_local_data, Some(vault_root))?;
    if delete_local_data {
        if let Ok(canonical_root) = fs::canonicalize(vault_root) {
            let locker_internal = canonical_root.join(".locker");
            let mut parent_dirs = Vec::new();
            for rel in paths_to_delete {
                let Ok(abs) = resolve_vault_path(vault_root, &rel) else {
                    continue;
                };
                if abs == canonical_root
                    || !abs.starts_with(&canonical_root)
                    || abs == locker_internal
                    || abs.starts_with(&locker_internal)
                {
                    continue;
                }
                // Guard against symlinks at the raw vault-relative leaf and never remove dirs.
                let raw_leaf = vault_root.join(rel.replace('\\', "/"));
                if fs::symlink_metadata(&raw_leaf)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(&abs) {
                    if meta.file_type().is_file() && fs::remove_file(&abs).is_ok() {
                        if let Some(parent) = abs.parent() {
                            parent_dirs.push(parent.to_path_buf());
                        }
                    }
                }
            }
            if !parent_dirs.is_empty() {
                let _ = prune_empty_dirs(vault_root, &parent_dirs);
            }
        }
    }
    Ok(())
}

/// Discovers remote courses or repositories for `account_id`, runs deterministic Canvas
/// auto-matching (`matcher::match_course_with_external_id`), upserts `external_course_links`,
/// and returns all course links for the account.
pub async fn connector_fetch_remote_courses_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    account_id: &str,
    allow_localhost_http: bool,
) -> LockerResult<Vec<ExternalCourseLink>> {
    let account = db.get_external_account(account_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("External account `{account_id}` not found"))
    })?;
    if account.is_disconnected {
        return Err(LockerError::auth_required(format!(
            "{} is disconnected. Reconnect it in Settings first.",
            account.display_name
        )));
    }

    if account.auth_method.eq_ignore_ascii_case("demo") {
        let _ = db.set_external_account_session_expired(&account.id, false);
        return db.list_external_course_links(Some(&account.id), None);
    }

    let Some(platform) = ConnectorPlatform::from_str_opt(&account.platform) else {
        return Err(LockerError::invalid_input(format!(
            "Unsupported external platform `{}`",
            account.platform
        )));
    };

    let cred = credential_store
        .load_platform(platform.as_str(), &account.id)?
        .ok_or_else(|| {
            let _ = db.set_external_account_session_expired(&account.id, true);
            LockerError::auth_required(format!(
                "No stored credentials for {}. Please reconnect.",
                account.display_name
            ))
        })?;

    let canvas_candidates = build_canvas_course_candidates(db)?;

    let fetch_res: LockerResult<()> = match platform {
        ConnectorPlatform::Gradescope => {
            let client =
                GradescopeClient::with_config(cred, gradescope_config(allow_localhost_http))?;
            let remote_courses = client.list_student_courses().await?;
            for gc in remote_courses {
                let matched = match_course_with_external_id(
                    Some(&gc.course_id),
                    Some(&gc.short_name),
                    &gc.name,
                    gc.term.as_deref(),
                    &canvas_candidates,
                );
                let (course_id, confidence, sync_enabled) = match matched {
                    Some((cid, conf)) => (Some(cid), conf.as_str().to_string(), true),
                    None => (None, "unmatched".to_string(), false),
                };
                let link_id = deterministic_external_course_link_id(&account.id, &gc.course_id);
                db.upsert_external_course_link(&UpsertExternalCourseLink {
                    id: link_id,
                    course_id,
                    external_account_id: account.id.clone(),
                    platform: "gradescope".to_string(),
                    external_course_id: gc.course_id,
                    external_code: if gc.short_name.trim().is_empty() {
                        None
                    } else {
                        Some(gc.short_name)
                    },
                    external_name: gc.name,
                    external_term: gc.term,
                    match_confidence: confidence,
                    sync_enabled,
                })?;
            }
            Ok(())
        }
    };

    if let Err(err) = fetch_res {
        if matches!(err, LockerError::AuthRequired { .. }) {
            let _ = db.set_external_account_session_expired(&account.id, true);
        }
        return Err(err);
    }

    let _ = db.set_external_account_session_expired(&account.id, false);
    db.list_external_course_links(Some(&account.id), None)
}

pub fn connector_link_course_with_vault_inner(
    db: &Database,
    vault_root: Option<&Path>,
    link_id: &str,
    course_id: Option<i64>,
    sync_enabled: bool,
) -> LockerResult<ExternalCourseLink> {
    let updated = db.update_external_course_link(link_id, course_id, sync_enabled)?;
    if let Some(cid) = course_id {
        let effective_root = vault_root.or_else(|| db.vault_root());
        if let Err(err) = reconcile_external_links_for_course_opt_vault(db, effective_root, cid) {
            tracing::warn!(
                link_id,
                course_id = cid,
                error = %err,
                "External reconciliation after manual course link failed (non-fatal)"
            );
        }
    }
    Ok(updated)
}

pub fn connector_link_course_inner(
    db: &Database,
    link_id: &str,
    course_id: Option<i64>,
    sync_enabled: bool,
) -> LockerResult<ExternalCourseLink> {
    connector_link_course_with_vault_inner(db, db.vault_root(), link_id, course_id, sync_enabled)
}

pub fn connector_link_submission_inner(
    db: &Database,
    external_submission_id: &str,
    assignment_id: Option<i64>,
) -> LockerResult<()> {
    db.link_external_submission_to_assignment(external_submission_id, assignment_id)
}

pub fn connector_list_external_submissions_inner(
    db: &Database,
    course_id: i64,
) -> LockerResult<Vec<ExternalSubmissionDto>> {
    db.list_external_submissions_for_course(course_id)
}

/// Blocking external sync helper retained for deterministic synchronous tests and direct callers.
pub async fn run_external_sync_blocking_inner(
    db: &Database,
    vault_root: &Path,
    credential_store: &dyn CredentialStore,
    account_id: Option<String>,
    course_id: Option<i64>,
    allow_localhost_http: bool,
) -> LockerResult<ExternalSyncResult> {
    run_external_sync(
        db,
        vault_root,
        credential_store,
        &ExternalSyncOptions {
            account_id,
            course_id,
            allow_localhost_http,
            gradescope_request_delay_ms: None,
        },
    )
    .await
}

pub async fn connector_sync_start_inner(
    db: &Database,
    vault_root: &Path,
    credential_store: &dyn CredentialStore,
    account_id: Option<String>,
    course_id: Option<i64>,
    allow_localhost_http: bool,
) -> LockerResult<ExternalSyncResult> {
    run_external_sync_blocking_inner(
        db,
        vault_root,
        credential_store,
        account_id,
        course_id,
        allow_localhost_http,
    )
    .await
}

pub async fn connector_diagnose_gradescope_submission_inner(
    db: &Database,
    credential_store: &dyn CredentialStore,
    account_id: &str,
    course_id: &str,
    assignment_id: &str,
    submission_id: &str,
    allow_localhost_http: bool,
) -> LockerResult<GradescopeDomDiagnostic> {
    let account = db.get_external_account(account_id)?.ok_or_else(|| {
        LockerError::invalid_input(format!("External account `{account_id}` not found"))
    })?;
    if account.platform != "gradescope" {
        return Err(LockerError::invalid_input(format!(
            "Account `{account_id}` is not a Gradescope account"
        )));
    }
    if account.auth_method.eq_ignore_ascii_case("demo") {
        return Err(LockerError::invalid_input(
            "DOM diagnostics are only available for live Gradescope accounts",
        ));
    }
    let cred = credential_store
        .load_platform("gradescope", &account.id)?
        .ok_or_else(|| {
            let _ = db.set_external_account_session_expired(&account.id, true);
            LockerError::auth_required("Gradescope session cookies are missing; please reconnect.")
        })?;
    let client = GradescopeClient::with_config(cred, gradescope_config(allow_localhost_http))?;
    match client
        .diagnose_submission_dom(course_id, assignment_id, submission_id)
        .await
    {
        Ok(diag) => Ok(diag),
        Err(err) => {
            if matches!(err, LockerError::AuthRequired { .. }) {
                let _ = db.set_external_account_session_expired(&account.id, true);
            }
            Err(err)
        }
    }
}

// ============================================================================
// Tauri v2 IPC Commands (exact 1:1 match with `src/lib/ipc.ts` & `src/lib/types.ts`)
// ============================================================================

#[tauri::command]
pub async fn connector_list_accounts(
    state: State<'_, AppState>,
) -> LockerResult<Vec<ExternalAccount>> {
    let db = state.database();
    connector_list_accounts_inner(&db)
}

#[tauri::command]
pub async fn connector_connect_gradescope_webview(
    app: AppHandle,
    state: State<'_, AppState>,
    base_url: Option<String>,
) -> LockerResult<ExternalAccount> {
    let allow_localhost_http = state.allow_localhost_http();
    let raw_base = base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_GRADESCOPE_URL);
    let origin_url = normalize_institution_url(raw_base, allow_localhost_http)?;
    let normalized_origin = normalized_origin_string(&origin_url);
    let login_url = Url::parse(&format!("{normalized_origin}/login")).map_err(|err| {
        LockerError::invalid_input("Invalid Gradescope login URL").with_details(err.to_string())
    })?;

    let config = WebViewLoginConfig::new(
        GRADESCOPE_WEBVIEW_LABEL,
        GRADESCOPE_WEBVIEW_TITLE,
        login_url,
    )
    .with_allow_origin_redirect(false)
    .with_allow_localhost_http(allow_localhost_http)
    .with_incognito(true)
    .with_required_cookies(
        &["_gradescope_session", "signed_token"],
        RequiredCookieMode::All,
    )
    .with_verify_path("/account")
    .with_platform_label("Gradescope");

    let (profile, credential) = run_webview_login(
        &app,
        config,
        move |candidate_origin, stored_cookies| async move {
            let origin_str = normalized_origin_string(&candidate_origin);
            let cred = StoredCredential::SessionCookies {
                base_url: origin_str,
                cookies: stored_cookies,
            };
            let Ok(client) = GradescopeClient::with_config(
                cred.clone(),
                gradescope_config(allow_localhost_http),
            ) else {
                return Ok(WebViewProbeOutcome::Pending);
            };
            match client.verify_session().await {
                Ok(profile) => Ok(WebViewProbeOutcome::Verified((profile, cred))),
                Err(LockerError::AuthRequired { .. }) => Ok(WebViewProbeOutcome::Pending),
                Err(LockerError::Network { .. }) => Ok(WebViewProbeOutcome::TransientPending),
                Err(_) => Ok(WebViewProbeOutcome::Pending),
            }
        },
    )
    .await?;

    let db = state.database();
    let cred_store = state.credential_store();
    persist_gradescope_account(
        &db,
        cred_store.as_ref(),
        credential.base_url(),
        &profile,
        &credential,
    )
}

#[tauri::command]
pub async fn connector_disconnect(
    state: State<'_, AppState>,
    account_id: String,
) -> LockerResult<()> {
    let db = state.database();
    let cred_store = state.credential_store();
    connector_disconnect_inner(&db, cred_store.as_ref(), &account_id)
}

#[tauri::command]
pub async fn connector_remove_account(
    state: State<'_, AppState>,
    account_id: String,
    delete_local_data: bool,
) -> LockerResult<()> {
    let db = state.database();
    let vault_root = state.vault_root();
    let cred_store = state.credential_store();
    connector_remove_account_inner(
        &db,
        &vault_root,
        cred_store.as_ref(),
        &account_id,
        delete_local_data,
    )
}

#[tauri::command]
pub async fn connector_fetch_remote_courses(
    state: State<'_, AppState>,
    account_id: String,
) -> LockerResult<Vec<ExternalCourseLink>> {
    let db = state.database();
    let cred_store = state.credential_store();
    let allow_localhost = state.allow_localhost_http();
    connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), &account_id, allow_localhost)
        .await
}

#[tauri::command]
pub async fn connector_link_course(
    state: State<'_, AppState>,
    link_id: String,
    course_id: Option<i64>,
    sync_enabled: bool,
) -> LockerResult<ExternalCourseLink> {
    let db = state.database();
    let vault_root = state.vault_root();
    connector_link_course_with_vault_inner(
        &db,
        Some(&vault_root),
        &link_id,
        course_id,
        sync_enabled,
    )
}

#[tauri::command]
pub async fn connector_link_submission(
    state: State<'_, AppState>,
    external_submission_id: String,
    assignment_id: Option<i64>,
) -> LockerResult<()> {
    let db = state.database();
    connector_link_submission_inner(&db, &external_submission_id, assignment_id)
}

#[tauri::command]
pub async fn connector_list_external_submissions(
    state: State<'_, AppState>,
    course_id: i64,
) -> LockerResult<Vec<ExternalSubmissionDto>> {
    let db = state.database();
    connector_list_external_submissions_inner(&db, course_id)
}

#[tauri::command]
pub async fn connector_sync_start(
    state: State<'_, AppState>,
    account_id: Option<String>,
    course_id: Option<i64>,
) -> LockerResult<ExternalSyncRunSnapshot> {
    let manager = state.external_sync_manager();
    manager.start(account_id, course_id).await
}

#[tauri::command]
pub async fn connector_sync_get_status(
    state: State<'_, AppState>,
) -> LockerResult<ExternalSyncRunSnapshot> {
    Ok(state.external_sync_manager().get_status())
}

#[tauri::command]
pub async fn connector_sync_cancel(
    state: State<'_, AppState>,
) -> LockerResult<ExternalSyncRunSnapshot> {
    let manager = state.external_sync_manager();
    manager.cancel().await
}

#[tauri::command]
pub async fn connector_diagnose_gradescope_submission(
    state: State<'_, AppState>,
    account_id: String,
    course_id: String,
    assignment_id: String,
    submission_id: String,
) -> LockerResult<GradescopeDomDiagnostic> {
    let db = state.database();
    let cred_store = state.credential_store();
    let allow_localhost = state.allow_localhost_http();
    connector_diagnose_gradescope_submission_inner(
        &db,
        cred_store.as_ref(),
        &account_id,
        &course_id,
        &assignment_id,
        &submission_id,
        allow_localhost,
    )
    .await
}
