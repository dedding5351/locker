use std::fs;
use std::path::PathBuf;

use tauri::{AppHandle, Runtime, State};
use tauri_plugin_opener::OpenerExt;

use crate::commands::auth_cmds::clear_auth_disconnected_flag;
use crate::demo::seed_demo_vault;
use crate::error::{LockerError, LockerResult};
use crate::models::{
    DemoSeedResult, LayoutPreset, LayoutPreviewNode, ReorganizePlan, ReorganizeResult,
    VaultSettings, VaultSettingsPatch,
};
use crate::vault::fs_ops::{resolve_vault_path, validate_directory_target_path};
use crate::vault::layout::{preview_layout, validate_custom_template};
use crate::vault::organizer::{execute_reorganize, plan_reorganize};
use crate::{expand_tilde_path, AppState};

/// Executable and OS-launcher file extensions blocked from direct execution via
/// `vault_open_in_default_app`. Users should reveal these in their file manager instead.
const BLOCKED_DEFAULT_APP_EXTENSIONS: &[&str] = &[
    "command", "sh", "bash", "zsh", "app", "dmg", "pkg", "exe", "bat", "cmd", "ps1", "vbs", "vbe",
    "msi", "scr", "jar", "lnk", "desktop", "com", "pif", "reg", "wsf", "wsh", "hta", "cpl", "msc",
    "appimage", "workflow", "action",
];

#[tauri::command]
pub async fn vault_get_settings(state: State<'_, AppState>) -> LockerResult<VaultSettings> {
    let db = state.database();
    let mut settings = db.get_vault_settings()?;
    settings.vault_root = state.vault_root().to_string_lossy().to_string();
    Ok(settings)
}

#[tauri::command]
pub async fn vault_update_settings(
    state: State<'_, AppState>,
    patch: VaultSettingsPatch,
) -> LockerResult<VaultSettings> {
    let mut remaining_patch = patch;

    if let Some(new_root_raw) = remaining_patch.vault_root.take() {
        let trimmed = new_root_raw.trim();
        if !trimmed.is_empty() {
            let expanded = expand_tilde_path(trimmed);
            let current = state.vault_root();
            if expanded != current {
                let protected = state.protected_dirs();
                let protected_refs: Vec<&std::path::Path> =
                    protected.iter().map(PathBuf::as_path).collect();
                validate_directory_target_path(&expanded, "Vault folder", &protected_refs)?;
                state.switch_vault_root(expanded)?;
            }
        }
    }

    if let Some(ref tpl) = remaining_patch.layout_template {
        if !tpl.trim().is_empty() {
            validate_custom_template(tpl)?;
        }
    }

    let db = state.database();
    let active_root = state.vault_root().to_string_lossy().to_string();
    remaining_patch.vault_root = Some(active_root.clone());

    let mut updated = db.update_vault_settings(&remaining_patch)?;
    updated.vault_root = active_root;
    state.auto_sync_manager().notify_settings_changed();
    Ok(updated)
}

#[tauri::command]
pub async fn vault_preview_layout(
    preset: LayoutPreset,
    custom_template: Option<String>,
) -> LockerResult<Vec<LayoutPreviewNode>> {
    preview_layout(preset, custom_template.as_deref())
}

#[tauri::command]
pub async fn vault_plan_reorganize(
    state: State<'_, AppState>,
    preset: LayoutPreset,
    custom_template: Option<String>,
) -> LockerResult<ReorganizePlan> {
    let db = state.database();
    let vault_root = state.vault_root();
    plan_reorganize(&db, &vault_root, preset, custom_template.as_deref())
}

#[tauri::command]
pub async fn vault_execute_reorganize(
    state: State<'_, AppState>,
    preset: LayoutPreset,
    custom_template: Option<String>,
) -> LockerResult<ReorganizeResult> {
    let db = state.database();
    let vault_root = state.vault_root();
    execute_reorganize(&db, &vault_root, preset, custom_template.as_deref())
}

#[tauri::command]
pub async fn vault_reveal_in_os<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    relative_path: String,
) -> LockerResult<()> {
    let vault_root = state.vault_root();
    fs::create_dir_all(&vault_root)?;
    let target = resolve_contained_target(&vault_root, &relative_path, true)?;

    app.opener().reveal_item_in_dir(&target).map_err(|err| {
        LockerError::vault_io("Failed to reveal item in file manager").with_details(err.to_string())
    })
}

#[tauri::command]
pub async fn vault_open_in_default_app<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    relative_path: String,
) -> LockerResult<()> {
    let vault_root = state.vault_root();
    let target = validate_open_in_default_app_target(&vault_root, &relative_path)?;
    let target_str = target.to_string_lossy().to_string();

    app.opener()
        .open_path(target_str, None::<&str>)
        .map_err(|err| {
            LockerError::vault_io("Failed to open file in default application")
                .with_details(err.to_string())
        })
}

/// Resolves and security-checks a vault file before handing it to the OS default-app opener:
/// - Rejects any path inside `.locker/`
/// - Rejects macOS `.app` bundles and all executable/script/launcher extensions
/// - Rejects directories and non-regular files
pub(crate) fn validate_open_in_default_app_target(
    vault_root: &std::path::Path,
    relative_path: &str,
) -> LockerResult<PathBuf> {
    let target = resolve_contained_target(vault_root, relative_path, false)?;
    let canonical_root = fs::canonicalize(vault_root)?;
    let rel_canonical = target
        .strip_prefix(&canonical_root)
        .map_err(|_| LockerError::canvas_forbidden("Path escapes the active vault directory"))?;

    if let Some(std::path::Component::Normal(first)) = rel_canonical.components().next() {
        if first.to_string_lossy().eq_ignore_ascii_case(".locker") {
            return Err(LockerError::canvas_forbidden(
                "Opening internal .locker files directly is not allowed. Reveal the item in your file manager instead.",
            ));
        }
    }

    // Block macOS `.app` bundles even when traversed or targeted as a directory
    for comp in rel_canonical.components() {
        if let std::path::Component::Normal(part) = comp {
            let lower = part.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".app") {
                return Err(LockerError::canvas_forbidden(
                    "Opening application bundles (.app) directly is blocked for security. Reveal the item in your file manager instead to inspect or open it manually.",
                ));
            }
        }
    }

    if let Some(ext) = target.extension().and_then(|e| e.to_str()) {
        let lower_ext = ext.to_ascii_lowercase();
        if BLOCKED_DEFAULT_APP_EXTENSIONS.contains(&lower_ext.as_str()) {
            return Err(LockerError::canvas_forbidden(format!(
                "Opening executable or launcher files (.{lower_ext}) directly is blocked for security. Reveal the file in your file manager instead to inspect or open it manually."
            )));
        }
    }

    let meta = fs::metadata(&target)?;
    if !meta.is_file() {
        return Err(LockerError::invalid_input(
            "Only regular files can be opened in a default app. Reveal the folder in your file manager instead.",
        ));
    }

    Ok(target)
}

#[tauri::command]
pub async fn vault_seed_demo(state: State<'_, AppState>) -> LockerResult<DemoSeedResult> {
    let vault_root = state.vault_root();
    let db = state.database();
    let result = seed_demo_vault(&vault_root, &db)?;
    clear_auth_disconnected_flag(&db)?;
    Ok(result)
}

fn resolve_contained_target(
    vault_root: &std::path::Path,
    relative_path: &str,
    allow_vault_root: bool,
) -> LockerResult<PathBuf> {
    let trimmed = relative_path.trim();
    if trimmed.is_empty() || trimmed == "." {
        if allow_vault_root {
            return fs::canonicalize(vault_root).map_err(|err| {
                LockerError::vault_io("Vault directory is inaccessible")
                    .with_details(err.to_string())
            });
        }
        return Err(LockerError::invalid_input(
            "File path cannot be empty when opening in default app",
        ));
    }

    let resolved = resolve_vault_path(vault_root, trimmed)?;
    if !resolved.exists() {
        return Err(LockerError::vault_io(format!(
            "Path does not exist in vault: {trimmed}"
        )));
    }
    let canonical_root = fs::canonicalize(vault_root)?;
    let canonical_target = fs::canonicalize(&resolved)?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(LockerError::canvas_forbidden(
            "Path escapes the active vault directory",
        ));
    }
    Ok(canonical_target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::LockerErrorCode;
    use crate::vault::fs_ops::atomic_write_str;
    use tempfile::TempDir;

    #[test]
    fn open_in_default_app_blocks_locker_internal_and_executables() {
        let vault = TempDir::new().expect("vault");

        atomic_write_str(&vault.path().join(".locker/locker.db"), "sqlite").unwrap();
        atomic_write_str(
            &vault.path().join(".locker/snapshots/pages/101/syl.html"),
            "<html></html>",
        )
        .unwrap();
        atomic_write_str(&vault.path().join("CS 101/notes.pdf"), "%PDF-1.4").unwrap();
        atomic_write_str(&vault.path().join("CS 101/solution.py"), "print(1)\n").unwrap();

        // Allowed benign files
        assert!(validate_open_in_default_app_target(vault.path(), "CS 101/notes.pdf").is_ok());
        assert!(validate_open_in_default_app_target(vault.path(), "CS 101/solution.py").is_ok());

        // Internal `.locker/` paths blocked
        for internal in [".locker/locker.db", ".locker/snapshots/pages/101/syl.html"] {
            let err = validate_open_in_default_app_target(vault.path(), internal).unwrap_err();
            assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);
            assert!(err
                .to_string()
                .to_ascii_lowercase()
                .contains("file manager"));
        }

        // All required executable/launcher extensions blocked (case-insensitive)
        for ext in [
            "command", "sh", "app", "dmg", "pkg", "exe", "EXE", "bat", "cmd", "ps1", "vbs", "msi",
            "scr", "jar", "lnk", "desktop", "com", "pif", "reg",
        ] {
            let rel = format!("CS 101/payload.{ext}");
            atomic_write_str(&vault.path().join(&rel), "payload").unwrap();
            let err = validate_open_in_default_app_target(vault.path(), &rel).unwrap_err();
            assert_eq!(
                err.code(),
                LockerErrorCode::CanvasForbidden,
                "expected CanvasForbidden for .{ext}"
            );
            assert!(
                err.to_string()
                    .to_ascii_lowercase()
                    .contains("file manager"),
                "expected actionable file-manager guidance for .{ext}"
            );
        }

        // macOS `.app` bundle directories and files inside `.app` bundles blocked
        let app_inner = vault.path().join("CS 101/Fake.app/Contents/MacOS/run");
        atomic_write_str(&app_inner, "#!/bin/sh").unwrap();
        for app_path in ["CS 101/Fake.app", "CS 101/Fake.app/Contents/MacOS/run"] {
            let err = validate_open_in_default_app_target(vault.path(), app_path).unwrap_err();
            assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);
        }
    }
}
