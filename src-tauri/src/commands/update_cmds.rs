use tauri::State;

use crate::error::LockerResult;
use crate::updater::{
    check_for_updates, current_app_build_info, AppBuildInfo, UpdateCheckResult, UpdaterConfig,
};
use crate::AppState;

#[tauri::command]
pub async fn app_get_info() -> LockerResult<AppBuildInfo> {
    Ok(current_app_build_info())
}

#[tauri::command]
pub async fn app_check_for_updates(
    state: State<'_, AppState>,
    force: Option<bool>,
) -> LockerResult<UpdateCheckResult> {
    let db = state.database();
    let config = UpdaterConfig::production();
    check_for_updates(&db, force.unwrap_or(false), &config).await
}
