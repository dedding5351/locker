use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Runtime, State};
use tauri_plugin_opener::OpenerExt;

use crate::error::{LockerError, LockerResult};
use crate::models::{
    CourseNotebookSummary, CustomGoogleOAuthConfigInput, GeminiAuthStatus, GeminiPlanTier,
    NotebookAppendPlan, NotebookAppendStartRequest, NotebookContentRecipe, NotebookExportPlan,
    NotebookExportPlanRequest, NotebookExportRunSnapshot, NotebookExportStartRequest,
    NotebookExportStartResult, NotebookRenameResult, NotebookScopeSelection,
};
use crate::notebook::NotebookExportManager;
use crate::{expand_tilde_path, AppState};

fn normalize_optional_target_dir(raw: Option<String>) -> Option<String> {
    raw.map(|dir| {
        let trimmed = dir.trim();
        if trimmed.starts_with('~') {
            expand_tilde_path(trimmed).to_string_lossy().to_string()
        } else {
            dir
        }
    })
}

fn require_non_empty_notebook_id(notebook_record_id: &str) -> LockerResult<&str> {
    let trimmed = notebook_record_id.trim();
    if trimmed.is_empty() {
        return Err(LockerError::invalid_input(
            "Notebook record ID cannot be empty",
        ));
    }
    Ok(trimmed)
}

async fn run_blocking_manager<T, F>(
    manager: Arc<NotebookExportManager>,
    task_label: &'static str,
    work: F,
) -> LockerResult<T>
where
    T: Send + 'static,
    F: FnOnce(&NotebookExportManager) -> LockerResult<T> + Send + 'static,
{
    tokio::task::spawn_blocking(move || work(manager.as_ref()))
        .await
        .map_err(|err| {
            LockerError::internal(format!("{task_label} failed unexpectedly"))
                .with_details(err.to_string())
        })?
}

// ============================================================================
// Pure / Headless Inner Helpers (testable without Tauri runtime)
// ============================================================================

pub fn notebook_get_auth_status_inner(
    manager: &NotebookExportManager,
) -> LockerResult<GeminiAuthStatus> {
    manager.get_auth_status()
}

pub fn notebook_disconnect_google_inner(manager: &NotebookExportManager) -> LockerResult<()> {
    manager.disconnect_google()
}

pub fn notebook_save_custom_oauth_config_inner(
    manager: &NotebookExportManager,
    config: &CustomGoogleOAuthConfigInput,
) -> LockerResult<GeminiAuthStatus> {
    manager.save_custom_oauth_config(config)
}

pub fn notebook_clear_custom_oauth_config_inner(
    manager: &NotebookExportManager,
) -> LockerResult<GeminiAuthStatus> {
    manager.clear_custom_oauth_config()
}

pub fn notebook_set_plan_tier_inner(
    manager: &NotebookExportManager,
    tier: GeminiPlanTier,
) -> LockerResult<GeminiAuthStatus> {
    manager.set_plan_tier(tier)
}

pub async fn notebook_list_course_notebooks_inner(
    manager: Arc<NotebookExportManager>,
    course_id: i64,
) -> LockerResult<Vec<CourseNotebookSummary>> {
    run_blocking_manager(manager, "Listing course notebooks", move |mgr| {
        mgr.list_course_notebooks(course_id)
    })
    .await
}

pub async fn notebook_plan_export_inner(
    manager: Arc<NotebookExportManager>,
    request: NotebookExportPlanRequest,
) -> LockerResult<NotebookExportPlan> {
    run_blocking_manager(manager, "Planning Gemini Notebook export", move |mgr| {
        mgr.plan_export(&request)
    })
    .await
}

pub async fn notebook_start_export_inner(
    manager: Arc<NotebookExportManager>,
    mut request: NotebookExportStartRequest,
) -> LockerResult<NotebookExportStartResult> {
    request.local_target_dir = normalize_optional_target_dir(request.local_target_dir);
    manager.start_export(request).await
}

pub async fn notebook_plan_append_inner(
    manager: Arc<NotebookExportManager>,
    notebook_record_id: String,
    scope_override: Option<NotebookScopeSelection>,
    recipe_override: Option<NotebookContentRecipe>,
) -> LockerResult<NotebookAppendPlan> {
    let id = require_non_empty_notebook_id(&notebook_record_id)?.to_string();
    run_blocking_manager(manager, "Planning Gemini Notebook append", move |mgr| {
        mgr.plan_append(&id, scope_override.as_ref(), recipe_override.as_ref())
    })
    .await
}

pub async fn notebook_start_append_inner(
    manager: Arc<NotebookExportManager>,
    mut request: NotebookAppendStartRequest,
) -> LockerResult<NotebookExportStartResult> {
    let trimmed_id = require_non_empty_notebook_id(&request.notebook_record_id)?.to_string();
    request.notebook_record_id = trimmed_id;
    request.local_target_dir = normalize_optional_target_dir(request.local_target_dir);
    manager.start_append(request).await
}

pub fn notebook_get_export_status_inner(
    manager: &NotebookExportManager,
) -> NotebookExportRunSnapshot {
    manager.get_export_status()
}

pub async fn notebook_cancel_export_inner(manager: &NotebookExportManager) -> LockerResult<()> {
    manager.cancel_export().await
}

pub fn notebook_remove_course_notebook_inner(
    manager: &NotebookExportManager,
    notebook_record_id: &str,
) -> LockerResult<()> {
    let id = require_non_empty_notebook_id(notebook_record_id)?;
    manager.remove_course_notebook(id)
}

pub async fn notebook_rename_course_notebook_inner(
    manager: Arc<NotebookExportManager>,
    notebook_record_id: String,
    title: String,
) -> LockerResult<NotebookRenameResult> {
    let id = require_non_empty_notebook_id(&notebook_record_id)?.to_string();
    manager.rename_course_notebook(&id, &title).await
}

/// Validates that `pack_path` matches a DB-recorded `gemini_notebooks.local_pack_path`
/// and exists on disk as a directory before revealing it in the OS file manager.
pub fn resolve_registered_notebook_pack_dir(
    db: &crate::db::Database,
    pack_path: &str,
) -> LockerResult<PathBuf> {
    let trimmed = pack_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(LockerError::invalid_input(
            "Notebook pack folder path cannot be empty",
        ));
    }

    let matched = db.find_local_pack_path_match(trimmed)?.ok_or_else(|| {
        LockerError::canvas_forbidden(
            "Folder is not a registered Locker notebook pack and cannot be revealed",
        )
    })?;

    if !matched.exists() {
        return Err(LockerError::vault_io(
            "Local notebook pack folder no longer exists on disk",
        ));
    }
    if !matched.is_dir() {
        return Err(LockerError::invalid_input(
            "Registered notebook pack path is not a directory",
        ));
    }

    std::fs::canonicalize(&matched).map_err(|err| {
        LockerError::vault_io("Notebook pack folder is inaccessible").with_details(err.to_string())
    })
}

// ============================================================================
// Tauri v2 IPC Commands (16 locked commands matching `src/lib/ipc.ts`)
// ============================================================================

#[tauri::command]
pub async fn notebook_get_auth_status(
    state: State<'_, AppState>,
) -> LockerResult<GeminiAuthStatus> {
    let manager = state.notebook_export_manager();
    notebook_get_auth_status_inner(&manager)
}

#[tauri::command]
pub async fn notebook_connect_google<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> LockerResult<GeminiAuthStatus> {
    let manager = state.notebook_export_manager();
    manager
        .connect_google(move |url| {
            app.opener().open_url(url, None::<&str>).map_err(|err| {
                LockerError::internal("Failed to open Google sign-in in your default browser")
                    .with_details(err.to_string())
            })
        })
        .await
}

#[tauri::command]
pub async fn notebook_disconnect_google(state: State<'_, AppState>) -> LockerResult<()> {
    let manager = state.notebook_export_manager();
    notebook_disconnect_google_inner(&manager)
}

#[tauri::command]
pub async fn notebook_save_custom_oauth_config(
    state: State<'_, AppState>,
    config: CustomGoogleOAuthConfigInput,
) -> LockerResult<GeminiAuthStatus> {
    let manager = state.notebook_export_manager();
    notebook_save_custom_oauth_config_inner(&manager, &config)
}

#[tauri::command]
pub async fn notebook_clear_custom_oauth_config(
    state: State<'_, AppState>,
) -> LockerResult<GeminiAuthStatus> {
    let manager = state.notebook_export_manager();
    notebook_clear_custom_oauth_config_inner(&manager)
}

#[tauri::command]
pub async fn notebook_set_plan_tier(
    state: State<'_, AppState>,
    tier: GeminiPlanTier,
) -> LockerResult<GeminiAuthStatus> {
    let manager = state.notebook_export_manager();
    notebook_set_plan_tier_inner(&manager, tier)
}

#[tauri::command]
pub async fn notebook_list_course_notebooks(
    state: State<'_, AppState>,
    course_id: i64,
) -> LockerResult<Vec<CourseNotebookSummary>> {
    let manager = state.notebook_export_manager();
    notebook_list_course_notebooks_inner(manager, course_id).await
}

#[tauri::command]
pub async fn notebook_plan_export(
    state: State<'_, AppState>,
    request: NotebookExportPlanRequest,
) -> LockerResult<NotebookExportPlan> {
    let manager = state.notebook_export_manager();
    notebook_plan_export_inner(manager, request).await
}

#[tauri::command]
pub async fn notebook_start_export(
    state: State<'_, AppState>,
    request: NotebookExportStartRequest,
) -> LockerResult<NotebookExportStartResult> {
    let manager = state.notebook_export_manager();
    notebook_start_export_inner(manager, request).await
}

#[tauri::command]
pub async fn notebook_plan_append(
    state: State<'_, AppState>,
    notebook_record_id: String,
    scope_override: Option<NotebookScopeSelection>,
    recipe_override: Option<NotebookContentRecipe>,
) -> LockerResult<NotebookAppendPlan> {
    let manager = state.notebook_export_manager();
    notebook_plan_append_inner(manager, notebook_record_id, scope_override, recipe_override).await
}

#[tauri::command]
pub async fn notebook_start_append(
    state: State<'_, AppState>,
    request: NotebookAppendStartRequest,
) -> LockerResult<NotebookExportStartResult> {
    let manager = state.notebook_export_manager();
    notebook_start_append_inner(manager, request).await
}

#[tauri::command]
pub async fn notebook_get_export_status(
    state: State<'_, AppState>,
) -> LockerResult<NotebookExportRunSnapshot> {
    let manager = state.notebook_export_manager();
    Ok(notebook_get_export_status_inner(&manager))
}

#[tauri::command]
pub async fn notebook_cancel_export(state: State<'_, AppState>) -> LockerResult<()> {
    let manager = state.notebook_export_manager();
    notebook_cancel_export_inner(&manager).await
}

#[tauri::command]
pub async fn notebook_remove_course_notebook(
    state: State<'_, AppState>,
    notebook_record_id: String,
) -> LockerResult<()> {
    let manager = state.notebook_export_manager();
    notebook_remove_course_notebook_inner(&manager, &notebook_record_id)
}

#[tauri::command]
pub async fn notebook_rename_course_notebook(
    state: State<'_, AppState>,
    notebook_record_id: String,
    title: String,
) -> LockerResult<NotebookRenameResult> {
    let manager = state.notebook_export_manager();
    notebook_rename_course_notebook_inner(manager, notebook_record_id, title).await
}

#[tauri::command]
pub async fn notebook_reveal_pack_dir<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    pack_path: String,
) -> LockerResult<()> {
    let db = state.database();
    let target = resolve_registered_notebook_pack_dir(&db, &pack_path)?;
    app.opener().reveal_item_in_dir(&target).map_err(|err| {
        LockerError::vault_io("Failed to reveal notebook pack folder in file manager")
            .with_details(err.to_string())
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use tempfile::TempDir;

    use super::*;
    use crate::auth::MemoryCredentialStore;
    use crate::demo::seed_demo_vault;
    use crate::models::{
        NotebookContentRecipe, NotebookDeliveryMode, NotebookExportRunStatus,
        NotebookScopeSelection,
    };
    use crate::new_test_app_state;
    use crate::vault::fs_ops::atomic_write_str;

    #[tokio::test]
    async fn app_state_wires_smart_bundler_and_manager_end_to_end_and_across_vault_switch() {
        let vault_a = TempDir::new().unwrap();
        let vault_b = TempDir::new().unwrap();
        let cred_store = Arc::new(MemoryCredentialStore::default());

        let state = new_test_app_state(vault_a.path().to_path_buf(), cred_store, true)
            .expect("initialize test AppState");
        seed_demo_vault(vault_a.path(), &state.database()).expect("seed demo vault A");

        let mgr_a = state.notebook_export_manager();

        // 1. Auth status, plan tier & BYO OAuth client config roundtrip
        let initial_auth = notebook_get_auth_status_inner(&mgr_a).unwrap();
        assert!(!initial_auth.connected);
        assert_eq!(initial_auth.plan_tier, GeminiPlanTier::Free);
        assert_eq!(initial_auth.source_cap, 50);

        let updated_tier = notebook_set_plan_tier_inner(&mgr_a, GeminiPlanTier::Pro).unwrap();
        assert_eq!(updated_tier.plan_tier, GeminiPlanTier::Pro);
        assert_eq!(updated_tier.source_cap, 300);

        let with_custom = notebook_save_custom_oauth_config_inner(
            &mgr_a,
            &CustomGoogleOAuthConfigInput {
                client_id: "1234567890-testcustom.apps.googleusercontent.com".into(),
                client_secret: "test-custom-secret-placeholder".into(),
                quota_project_id: Some("my-quota-proj".into()),
            },
        )
        .unwrap();
        assert!(with_custom.oauth_configured);
        assert!(with_custom.using_custom_oauth_client);
        assert_eq!(
            with_custom.custom_quota_project_id.as_deref(),
            Some("my-quota-proj")
        );

        let cleared_custom = notebook_clear_custom_oauth_config_inner(&mgr_a).unwrap();
        assert!(!cleared_custom.using_custom_oauth_client);
        assert!(cleared_custom.custom_quota_project_id.is_none());

        // Disconnect is a safe no-op when disconnected
        notebook_disconnect_google_inner(&mgr_a).unwrap();

        // 2. Plan & Local Pack export on seeded demo CS 101
        let plan = notebook_plan_export_inner(
            Arc::clone(&mgr_a),
            NotebookExportPlanRequest {
                course_id: 101,
                title: None,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
            },
        )
        .await
        .expect("plan export");
        assert!(plan.planned_source_count > 0);
        assert!(plan.planned_source_count <= 50);

        let start_res = notebook_start_export_inner(
            Arc::clone(&mgr_a),
            NotebookExportStartRequest {
                course_id: 101,
                title: plan.suggested_title.clone(),
                delivery_mode: NotebookDeliveryMode::LocalPack,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(GeminiPlanTier::Free),
                overflow_strategy: None,
                local_target_dir: None,
            },
        )
        .await
        .expect("start local pack export");
        assert_eq!(start_res.delivery_mode, NotebookDeliveryMode::LocalPack);
        assert_eq!(start_res.notebook_record_ids.len(), 1);
        let nb_id = start_res.notebook_record_ids[0].clone();

        let status = notebook_get_export_status_inner(&mgr_a);
        assert_eq!(status.status, NotebookExportRunStatus::Completed);
        assert_eq!(status.local_pack_paths.len(), 1);
        let exported_pack_dir = PathBuf::from(&status.local_pack_paths[0]);
        assert!(exported_pack_dir.join("README-UPLOAD.txt").is_file());

        // 2b. `resolve_registered_notebook_pack_dir` allows the DB-recorded pack path (with or
        //     without trailing slash) and rejects arbitrary unregistered directories!
        let revealed =
            resolve_registered_notebook_pack_dir(&state.database(), &status.local_pack_paths[0])
                .expect("registered local pack path must pass DB validation");
        assert_eq!(revealed, std::fs::canonicalize(&exported_pack_dir).unwrap());
        let with_slash = format!("{}/", status.local_pack_paths[0]);
        assert_eq!(
            resolve_registered_notebook_pack_dir(&state.database(), &with_slash).unwrap(),
            revealed
        );

        let unregistered_dir = TempDir::new().unwrap();
        let unreg_err = resolve_registered_notebook_pack_dir(
            &state.database(),
            &unregistered_dir.path().to_string_lossy(),
        )
        .unwrap_err();
        assert_eq!(
            unreg_err.code(),
            crate::error::LockerErrorCode::CanvasForbidden
        );

        let empty_err = resolve_registered_notebook_pack_dir(&state.database(), "   ").unwrap_err();
        assert_eq!(
            empty_err.code(),
            crate::error::LockerErrorCode::InvalidInput
        );

        // Cancel is a safe no-op when idle
        notebook_cancel_export_inner(&mgr_a).await.unwrap();

        // 3. List course notebooks shows synced notebook with 0 pending changes
        let listed = notebook_list_course_notebooks_inner(Arc::clone(&mgr_a), 101)
            .await
            .expect("list course notebooks");
        let created = listed
            .iter()
            .find(|n| n.id == nb_id)
            .expect("newly exported notebook should appear in course notebooks list");
        assert_eq!(created.pending_new_count, 0);
        assert_eq!(created.pending_modified_count, 0);

        // 4. Modify syllabus and verify plan_append + start_append detect & append delta
        let syl_rel: String = state
            .database()
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT syllabus_md_path FROM courses WHERE id = 101",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        atomic_write_str(
            &vault_a.path().join(syl_rel),
            "# CS 101 Syllabus (Revised)\nFinal exam moved to Room 204.\n",
        )
        .unwrap();

        let append_plan = notebook_plan_append_inner(Arc::clone(&mgr_a), nb_id.clone(), None, None)
            .await
            .expect("plan append");
        assert_eq!(append_plan.modified_items.len(), 1);
        assert_eq!(append_plan.modified_items[0].item_key, "syllabus:101");

        let append_res = notebook_start_append_inner(
            Arc::clone(&mgr_a),
            NotebookAppendStartRequest {
                notebook_record_id: nb_id.clone(),
                include_modified_item_keys: Some(vec!["syllabus:101".into()]),
                scope_override: None,
                recipe_override: None,
                delivery_mode_override: Some(NotebookDeliveryMode::LocalPack),
                local_target_dir: None,
            },
        )
        .await
        .expect("start append");
        assert_eq!(append_res.notebook_record_ids, vec![nb_id.clone()]);

        // 4b. Rename local pack notebook persists to SQLite with remote_updated == false
        let renamed = notebook_rename_course_notebook_inner(
            Arc::clone(&mgr_a),
            nb_id.clone(),
            "CS 101 · Midterm Study Pack".into(),
        )
        .await
        .expect("rename local pack notebook");
        assert!(!renamed.remote_updated);
        assert_eq!(renamed.notebook.title, "CS 101 · Midterm Study Pack");

        // 5. Validation on empty ID & removal of linked notebook
        assert!(
            notebook_plan_append_inner(Arc::clone(&mgr_a), "   ".into(), None, None)
                .await
                .is_err()
        );
        assert!(notebook_rename_course_notebook_inner(
            Arc::clone(&mgr_a),
            nb_id.clone(),
            "   ".into(),
        )
        .await
        .is_err());
        assert!(notebook_remove_course_notebook_inner(&mgr_a, " ").is_err());
        notebook_remove_course_notebook_inner(&mgr_a, &nb_id).unwrap();
        let after_remove = notebook_list_course_notebooks_inner(Arc::clone(&mgr_a), 101)
            .await
            .unwrap();
        assert!(!after_remove.iter().any(|n| n.id == nb_id));

        // 6. Vault switching re-initializes NotebookExportManager for the new vault
        state
            .switch_vault_root(vault_b.path().to_path_buf())
            .expect("switch to vault B");
        let mgr_b = state.notebook_export_manager();
        assert!(!Arc::ptr_eq(&mgr_a, &mgr_b));

        // Vault B has a fresh DB so plan tier resets to default Free (not Pro from Vault A)
        let auth_b = notebook_get_auth_status_inner(&mgr_b).unwrap();
        assert_eq!(auth_b.plan_tier, GeminiPlanTier::Free);
        // Course 101 does not exist in empty Vault B
        assert!(notebook_plan_export_inner(
            Arc::clone(&mgr_b),
            NotebookExportPlanRequest {
                course_id: 101,
                title: None,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: None,
                overflow_strategy: None,
            },
        )
        .await
        .is_err());

        // Seeding Vault B immediately works through the re-initialized manager
        seed_demo_vault(vault_b.path(), &state.database()).expect("seed demo vault B");
        let plan_b = notebook_plan_export_inner(
            Arc::clone(&mgr_b),
            NotebookExportPlanRequest {
                course_id: 101,
                title: None,
                scope: NotebookScopeSelection::default(),
                recipe: NotebookContentRecipe::default(),
                plan_tier: None,
                overflow_strategy: None,
            },
        )
        .await
        .expect("plan export on vault B");
        assert!(plan_b.planned_source_count > 0);
    }
}
