use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tauri::{Emitter, State};
use tauri_plugin_updater::UpdaterExt;
use url::Url;

use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::updater::{
    check_for_updates, configured_updater_pubkey, current_app_build_info,
    current_platform_supports_in_app_update, is_valid_updater_pubkey,
    validate_updater_manifest_url, AppBuildInfo, UpdateCheckResult, UpdateInstallProgress,
    UpdaterConfig, EVENT_UPDATE_PROGRESS,
};
use crate::AppState;

const MAIN_WINDOW_LABEL: &str = "main";
const PROGRESS_EMIT_MIN_STEP_BYTES: u64 = 64 * 1024; // 64 KiB throttle between chunk events

fn resolve_app_updater_pubkey(app: &tauri::AppHandle) -> Option<String> {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(configured_updater_pubkey)
}

fn emit_update_progress(
    app: &tauri::AppHandle,
    phase: &str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
) {
    let payload = UpdateInstallProgress {
        phase: phase.to_string(),
        downloaded_bytes,
        total_bytes,
    };
    if let Err(err) = app.emit_to(MAIN_WINDOW_LABEL, EVENT_UPDATE_PROGRESS, payload) {
        tracing::warn!(
            error = %err,
            phase,
            "Failed to emit locker://update-progress event"
        );
    }
}

fn checkpoint_database_best_effort(db: &Database) {
    if let Err(err) = db.with_conn(|conn| {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }) {
        tracing::warn!(
            error = %err,
            "Best-effort SQLite WAL checkpoint before update restart failed"
        );
    }
}

fn map_updater_error(err: tauri_plugin_updater::Error) -> LockerError {
    use tauri_plugin_updater::Error as UErr;
    let details = err.to_string();
    match err {
        UErr::Reqwest(_) | UErr::Network(_) | UErr::ReleaseNotFound => LockerError::network(
            "Could not download the update package. Check your internet connection or download from GitHub Releases.",
        )
        .with_details(details),
        UErr::Minisign(_)
        | UErr::Base64(_)
        | UErr::SignatureUtf8(_)
        | UErr::SignedVersionMismatch { .. }
        | UErr::MissingSignedVersion => LockerError::invalid_input(
            "Update signature verification failed. Please download the update manually from GitHub Releases.",
        )
        .with_details(details),
        UErr::Io(_)
        | UErr::TempDirNotOnSameMountPoint
        | UErr::PreviousAppNotRestored(_)
        | UErr::TempDirNotFound
        | UErr::FailedToDetermineExtractPath
        | UErr::AuthenticationFailed
        | UErr::DebInstallFailed
        | UErr::PackageInstallFailed
        | UErr::InvalidUpdaterFormat
        | UErr::BinaryNotFoundInArchive => LockerError::vault_io(
            "Could not install the update into Locker's application directory. Please download the update manually from GitHub Releases.",
        )
        .with_details(details),
        UErr::TargetNotFound(_)
        | UErr::TargetsNotFound(_)
        | UErr::UnsupportedArch
        | UErr::UnsupportedOs
        | UErr::EmptyEndpoints
        | UErr::InsecureTransportProtocol
        | UErr::UrlParse(_) => LockerError::invalid_input(
            "This release does not include an in-app update package for your platform. Please download from GitHub Releases.",
        )
        .with_details(details),
        _ => LockerError::internal(
            "In-app update failed. Please download the update manually from GitHub Releases.",
        )
        .with_details(details),
    }
}

#[tauri::command]
pub async fn app_get_info() -> LockerResult<AppBuildInfo> {
    Ok(current_app_build_info())
}

#[tauri::command]
pub async fn app_check_for_updates(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    force: Option<bool>,
) -> LockerResult<UpdateCheckResult> {
    let db = state.database();
    let config = UpdaterConfig::production_with_pubkey(resolve_app_updater_pubkey(&app));
    check_for_updates(&db, force.unwrap_or(false), &config).await
}

#[tauri::command]
pub async fn app_install_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    manifest_url: String,
) -> LockerResult<()> {
    let validated_url_str = validate_updater_manifest_url(&manifest_url).ok_or_else(|| {
        LockerError::invalid_input(
            "Update manifest URL is not a trusted Locker GitHub Release updater.json endpoint.",
        )
    })?;
    let parsed_url = Url::parse(&validated_url_str)?;

    let pubkey = resolve_app_updater_pubkey(&app);
    if !pubkey.as_deref().is_some_and(is_valid_updater_pubkey) {
        return Err(LockerError::invalid_input(
            "In-app updates are not enabled in this build because no Ed25519 updater public key is configured. Please download the update from GitHub Releases.",
        ));
    }

    if !current_platform_supports_in_app_update() {
        return Err(LockerError::invalid_input(
            "In-app updates are not supported for this installation format. Please download the update from GitHub Releases.",
        ));
    }

    if cfg!(debug_assertions) {
        return Err(LockerError::invalid_input(
            "In-app updates are only available in release builds of Locker. Please download the update from GitHub Releases.",
        ));
    }

    let db = state.database();
    let db_for_exit = db.clone();
    let app_for_exit = app.clone();

    let updater = app
        .updater_builder()
        .endpoints(vec![parsed_url])
        .map_err(map_updater_error)?
        .on_before_exit(move || {
            checkpoint_database_best_effort(&db_for_exit);
            app_for_exit.cleanup_before_exit();
        })
        .build()
        .map_err(map_updater_error)?;

    let Some(update) = updater.check().await.map_err(map_updater_error)? else {
        return Err(LockerError::invalid_input(
            "No installable update was found in the release updater manifest. Please download the update from GitHub Releases.",
        ));
    };

    emit_update_progress(&app, "downloading", 0, None);

    let downloaded_counter = Arc::new(AtomicU64::new(0));
    let total_counter = Arc::new(AtomicU64::new(0));
    let last_emitted = Arc::new(AtomicU64::new(0));

    let app_for_chunk = app.clone();
    let downloaded_for_chunk = Arc::clone(&downloaded_counter);
    let total_for_chunk = Arc::clone(&total_counter);
    let last_emitted_for_chunk = Arc::clone(&last_emitted);

    let app_for_finish = app.clone();
    let downloaded_for_finish = Arc::clone(&downloaded_counter);
    let total_for_finish = Arc::clone(&total_counter);

    update
        .download_and_install(
            move |chunk_len, content_length| {
                let downloaded = downloaded_for_chunk
                    .fetch_add(chunk_len as u64, Ordering::SeqCst)
                    .saturating_add(chunk_len as u64);
                if let Some(total) = content_length {
                    total_for_chunk.store(total, Ordering::SeqCst);
                }
                let prev = last_emitted_for_chunk.load(Ordering::Relaxed);
                let is_complete = content_length.is_some_and(|total| downloaded >= total);
                if prev == 0
                    || is_complete
                    || downloaded.saturating_sub(prev) >= PROGRESS_EMIT_MIN_STEP_BYTES
                {
                    last_emitted_for_chunk.store(downloaded, Ordering::Relaxed);
                    emit_update_progress(&app_for_chunk, "downloading", downloaded, content_length);
                }
            },
            move || {
                let downloaded = downloaded_for_finish.load(Ordering::SeqCst);
                let stored_total = total_for_finish.load(Ordering::SeqCst);
                let total = if stored_total > 0 {
                    Some(stored_total)
                } else if downloaded > 0 {
                    Some(downloaded)
                } else {
                    None
                };
                emit_update_progress(&app_for_finish, "verifying", downloaded, total);
            },
        )
        .await
        .map_err(map_updater_error)?;

    let final_downloaded = downloaded_counter.load(Ordering::SeqCst);
    let stored_total = total_counter.load(Ordering::SeqCst);
    let final_total = if stored_total > 0 {
        Some(stored_total)
    } else if final_downloaded > 0 {
        Some(final_downloaded)
    } else {
        None
    };

    emit_update_progress(&app, "installing", final_downloaded, final_total);
    checkpoint_database_best_effort(&db);
    emit_update_progress(&app, "restarting", final_downloaded, final_total);

    app.restart();
}
