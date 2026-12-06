pub mod auth;
pub mod canvas;
pub mod commands;
pub mod connectors;
pub mod db;
pub mod demo;
pub mod error;
pub mod harvester;
pub mod models;
pub mod notebook;
pub mod search;
pub mod sync;
pub mod updater;
pub mod vault;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::auth::{CredentialStore, EncryptedCredentialStore, ENCRYPTED_CREDENTIALS_FILENAME};
#[cfg(debug_assertions)]
use crate::auth::{DEV_ENCRYPTED_CREDENTIALS_FILENAME, DEV_MASTER_KEY_FILENAME};
use crate::canvas::CanvasClient;
use crate::db::{default_vault_root, Database};
use crate::demo::seed_demo_vault;
use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::HarvesterConfig;
use crate::models::{NotebookExportRunStatus, SyncRunStatus, VaultSettings, VaultSettingsPatch};
use crate::notebook::{
    build_notebook_export_manager, NoopNotebookEventSink, NotebookEventSink, NotebookExportManager,
    TauriNotebookEventSink,
};
use crate::sync::{
    AutoSyncManager, DatabaseSyncStorage, ExternalSyncEventSink, ExternalSyncManager,
    FtsSearchIndexer, KeychainCredentialProvider, NoopEventSink, NoopExternalSyncEventSink,
    SyncEventSink, SyncOrchestrator, TauriEventSink, TauriExternalSyncEventSink, VaultLayoutSink,
};
use crate::vault::fs_ops::{atomic_write_str, validate_directory_target_path};
use crate::vault::protocol::{handle_locker_asset_request, LOCKER_ASSET_SCHEME};

const APP_CONFIG_FILENAME: &str = "locker-config.json";
const APP_IDENTIFIER: &str = "io.github.dedding5351.locker";

/// Small pointer config stored in `<app_config_dir>/locker-config.json` remembering which
/// portable Vault directory the user selected across app restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedAppConfig {
    pub vault_root: String,
}

struct ActiveVault {
    vault_root: PathBuf,
    db: Database,
    orchestrator: Arc<SyncOrchestrator>,
    external_sync_manager: Arc<ExternalSyncManager>,
    auto_sync_manager: Arc<AutoSyncManager>,
    notebook_export_manager: Arc<NotebookExportManager>,
}

/// Shared application state managed by Tauri across IPC commands and the `locker-asset://` protocol.
pub struct AppState {
    active: RwLock<ActiveVault>,
    config_path: Option<PathBuf>,
    protected_dirs: Vec<PathBuf>,
    credential_store: Arc<dyn CredentialStore>,
    event_sink: Arc<dyn SyncEventSink>,
    external_event_sink: Arc<dyn ExternalSyncEventSink>,
    notebook_event_sink: Arc<dyn NotebookEventSink>,
    allow_localhost_http: bool,
    harvester_base_config: HarvesterConfig,
    auto_sync_loop_enabled: AtomicBool,
}

impl AppState {
    /// Initializes `AppState` for a specific vault root, credential store, and sync/export event sinks.
    #[allow(clippy::too_many_arguments)]
    pub fn initialize(
        vault_root: PathBuf,
        config_path: Option<PathBuf>,
        credential_store: Arc<dyn CredentialStore>,
        event_sink: Arc<dyn SyncEventSink>,
        external_event_sink: Arc<dyn ExternalSyncEventSink>,
        notebook_event_sink: Arc<dyn NotebookEventSink>,
        allow_localhost_http: bool,
        harvester_base_config: HarvesterConfig,
    ) -> LockerResult<Self> {
        fs::create_dir_all(&vault_root)?;
        let db = Database::open(&vault_root)?;
        let _ = db.update_vault_settings(&VaultSettingsPatch {
            vault_root: Some(vault_root.to_string_lossy().to_string()),
            ..Default::default()
        });

        let orchestrator = build_orchestrator(
            &vault_root,
            &db,
            Arc::clone(&credential_store),
            Arc::clone(&event_sink),
            allow_localhost_http,
            harvester_base_config.clone(),
        );
        let external_sync_manager = Arc::new(ExternalSyncManager::new(
            db.clone(),
            vault_root.clone(),
            Arc::clone(&credential_store),
            Arc::clone(&external_event_sink),
            allow_localhost_http,
        ));
        let auto_sync_manager = Arc::new(AutoSyncManager::new(
            db.clone(),
            Arc::clone(&credential_store),
            Arc::clone(&orchestrator),
            Arc::clone(&external_sync_manager),
            Arc::clone(&event_sink),
            allow_localhost_http,
        ));
        let notebook_export_manager = Arc::new(build_notebook_export_manager(
            db.clone(),
            vault_root.clone(),
            Arc::clone(&credential_store),
            Arc::clone(&notebook_event_sink),
        )?);

        let mut protected_dirs = Vec::new();
        if let Some(cfg_parent) = config_path.as_deref().and_then(Path::parent) {
            protected_dirs.push(cfg_parent.to_path_buf());
        }

        Ok(Self {
            active: RwLock::new(ActiveVault {
                vault_root,
                db,
                orchestrator,
                external_sync_manager,
                auto_sync_manager,
                notebook_export_manager,
            }),
            config_path,
            protected_dirs,
            credential_store,
            event_sink,
            external_event_sink,
            notebook_event_sink,
            allow_localhost_http,
            harvester_base_config,
            auto_sync_loop_enabled: AtomicBool::new(false),
        })
    }

    /// Registers additional OS app-data/config directories that user-supplied filesystem paths
    /// (vault roots, local attachments) must never target.
    pub fn with_protected_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        for dir in dirs {
            if !self.protected_dirs.contains(&dir) {
                self.protected_dirs.push(dir);
            }
        }
        self
    }

    pub fn protected_dirs(&self) -> &[PathBuf] {
        &self.protected_dirs
    }

    pub fn vault_root(&self) -> PathBuf {
        self.active
            .read()
            .expect("AppState active vault lock poisoned")
            .vault_root
            .clone()
    }

    pub fn database(&self) -> Database {
        self.active
            .read()
            .expect("AppState active vault lock poisoned")
            .db
            .clone()
    }

    pub fn orchestrator(&self) -> Arc<SyncOrchestrator> {
        Arc::clone(
            &self
                .active
                .read()
                .expect("AppState active vault lock poisoned")
                .orchestrator,
        )
    }

    pub fn external_sync_manager(&self) -> Arc<ExternalSyncManager> {
        Arc::clone(
            &self
                .active
                .read()
                .expect("AppState active vault lock poisoned")
                .external_sync_manager,
        )
    }

    pub fn auto_sync_manager(&self) -> Arc<AutoSyncManager> {
        Arc::clone(
            &self
                .active
                .read()
                .expect("AppState active vault lock poisoned")
                .auto_sync_manager,
        )
    }

    /// Starts the background auto-sync & discovery scheduler loop (invoked during Tauri `.setup()`).
    pub fn start_auto_sync_scheduler(&self) {
        self.auto_sync_loop_enabled.store(true, Ordering::SeqCst);
        self.auto_sync_manager().start_background_loop();
    }

    pub fn notebook_export_manager(&self) -> Arc<NotebookExportManager> {
        Arc::clone(
            &self
                .active
                .read()
                .expect("AppState active vault lock poisoned")
                .notebook_export_manager,
        )
    }

    pub fn credential_store(&self) -> Arc<dyn CredentialStore> {
        Arc::clone(&self.credential_store)
    }

    pub fn allow_localhost_http(&self) -> bool {
        self.allow_localhost_http
    }

    /// Builds a live authenticated `CanvasClient` (and active institution ID) from the Keychain.
    pub fn build_canvas_client(&self) -> LockerResult<(CanvasClient, String)> {
        let provider = KeychainCredentialProvider::new(
            self.credential_store(),
            self.database(),
            self.allow_localhost_http,
        );
        provider.build_canvas_client()
    }

    /// Builds a live authenticated `CanvasClient` for a specific Canvas `account_id`.
    pub fn build_canvas_client_for_account(
        &self,
        account_id: &str,
    ) -> LockerResult<(CanvasClient, String)> {
        let provider = KeychainCredentialProvider::new(
            self.credential_store(),
            self.database(),
            self.allow_localhost_http,
        );
        provider.build_canvas_client_for_account(account_id)
    }

    /// Switches the active Vault directory cleanly: opens/migrates `<new_root>/.locker/locker.db`,
    /// rebuilds `SyncOrchestrator`, `ExternalSyncManager`, and `NotebookExportManager` for the new
    /// vault, and persists `<app_config_dir>/locker-config.json`.
    pub fn switch_vault_root(&self, new_root: PathBuf) -> LockerResult<VaultSettings> {
        let protected_refs: Vec<&Path> = self.protected_dirs.iter().map(PathBuf::as_path).collect();
        validate_directory_target_path(&new_root, "Vault folder", &protected_refs)?;

        let current_sync = self.orchestrator().get_status().status;
        let current_ext_sync = self.external_sync_manager().get_status().status;
        if matches!(
            current_sync,
            SyncRunStatus::Running | SyncRunStatus::Paused | SyncRunStatus::PausedAuth
        ) || current_ext_sync == SyncRunStatus::Running
        {
            return Err(LockerError::invalid_input(
                "Cancel or finish the active sync before changing the Vault folder",
            ));
        }

        let current_notebook_export = self.notebook_export_manager().get_export_status().status;
        if matches!(
            current_notebook_export,
            NotebookExportRunStatus::Preparing
                | NotebookExportRunStatus::Uploading
                | NotebookExportRunStatus::RateLimited
        ) {
            return Err(LockerError::invalid_input(
                "Cancel or finish the active Gemini Notebook export before changing the Vault folder",
            ));
        }

        fs::create_dir_all(&new_root)?;
        let new_db = Database::open(&new_root)?;
        let new_root_str = new_root.to_string_lossy().to_string();
        let settings = new_db.update_vault_settings(&VaultSettingsPatch {
            vault_root: Some(new_root_str.clone()),
            ..Default::default()
        })?;

        let new_orchestrator = build_orchestrator(
            &new_root,
            &new_db,
            Arc::clone(&self.credential_store),
            Arc::clone(&self.event_sink),
            self.allow_localhost_http,
            self.harvester_base_config.clone(),
        );
        let new_external_sync_manager = Arc::new(ExternalSyncManager::new(
            new_db.clone(),
            new_root.clone(),
            Arc::clone(&self.credential_store),
            Arc::clone(&self.external_event_sink),
            self.allow_localhost_http,
        ));
        let new_auto_sync_manager = Arc::new(AutoSyncManager::new(
            new_db.clone(),
            Arc::clone(&self.credential_store),
            Arc::clone(&new_orchestrator),
            Arc::clone(&new_external_sync_manager),
            Arc::clone(&self.event_sink),
            self.allow_localhost_http,
        ));
        let new_notebook_export_manager = Arc::new(build_notebook_export_manager(
            new_db.clone(),
            new_root.clone(),
            Arc::clone(&self.credential_store),
            Arc::clone(&self.notebook_event_sink),
        )?);

        let old_auto_sync = {
            let mut active = self
                .active
                .write()
                .expect("AppState active vault lock poisoned");
            let prev_auto = Arc::clone(&active.auto_sync_manager);
            *active = ActiveVault {
                vault_root: new_root,
                db: new_db,
                orchestrator: new_orchestrator,
                external_sync_manager: new_external_sync_manager,
                auto_sync_manager: Arc::clone(&new_auto_sync_manager),
                notebook_export_manager: new_notebook_export_manager,
            };
            prev_auto
        };
        old_auto_sync.shutdown();
        if self.auto_sync_loop_enabled.load(Ordering::SeqCst) {
            new_auto_sync_manager.start_background_loop();
        }

        if let Some(ref cfg_path) = self.config_path {
            save_persisted_config(cfg_path, &new_root_str)?;
        }

        Ok(settings)
    }
}

fn build_orchestrator(
    vault_root: &Path,
    db: &Database,
    credential_store: Arc<dyn CredentialStore>,
    event_sink: Arc<dyn SyncEventSink>,
    allow_localhost_http: bool,
    harvester_base_config: HarvesterConfig,
) -> Arc<SyncOrchestrator> {
    let cred_provider = Arc::new(KeychainCredentialProvider::new(
        credential_store,
        db.clone(),
        allow_localhost_http,
    ));
    let storage = Arc::new(DatabaseSyncStorage::new(db.clone()));
    let vault = Arc::new(VaultLayoutSink::new(vault_root.to_path_buf(), db.clone()));
    let indexer = Arc::new(FtsSearchIndexer::new(db.clone(), vault_root.to_path_buf()));

    Arc::new(SyncOrchestrator::new(
        cred_provider,
        storage,
        vault,
        indexer,
        event_sink,
        harvester_base_config,
    ))
}

/// Expands a leading `~` or `~/` to the user's home directory when present.
pub fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    } else if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn load_persisted_config(config_path: &Path) -> Option<PersistedAppConfig> {
    let raw = fs::read_to_string(config_path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_persisted_config(config_path: &Path, vault_root: &str) -> LockerResult<()> {
    let cfg = PersistedAppConfig {
        vault_root: vault_root.to_string(),
    };
    let json = serde_json::to_string_pretty(&cfg)?;
    atomic_write_str(config_path, &json)?;
    Ok(())
}

fn env_truthy(key: &str) -> bool {
    matches!(
        std::env::var(key).ok().as_deref().map(str::trim),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

fn resolve_initial_vault_root(config_path: Option<&Path>) -> PathBuf {
    if let Ok(env_root) = std::env::var("LOCKER_VAULT_ROOT") {
        let trimmed = env_root.trim();
        if !trimmed.is_empty() {
            return expand_tilde_path(trimmed);
        }
    }

    if let Some(cfg_path) = config_path {
        if let Some(cfg) = load_persisted_config(cfg_path) {
            let trimmed = cfg.vault_root.trim();
            if !trimmed.is_empty() {
                return expand_tilde_path(trimmed);
            }
        }
    }

    default_vault_root()
}

fn should_auto_seed_demo() -> bool {
    env_truthy("LOCKER_DEMO") || std::env::args().any(|arg| arg == "--demo")
}

#[cfg(debug_assertions)]
fn build_app_credential_store(app_data_dir: &Path) -> Arc<dyn CredentialStore> {
    if env_truthy("LOCKER_USE_OS_KEYCHAIN") {
        let credentials_path = app_data_dir.join(ENCRYPTED_CREDENTIALS_FILENAME);
        tracing::info!(
            credentials_path = %credentials_path.display(),
            "Using OS Keychain credential store (LOCKER_USE_OS_KEYCHAIN enabled)"
        );
        Arc::new(EncryptedCredentialStore::new(credentials_path))
    } else {
        let credentials_path = app_data_dir.join(DEV_ENCRYPTED_CREDENTIALS_FILENAME);
        let key_path = app_data_dir.join(DEV_MASTER_KEY_FILENAME);
        tracing::info!(
            credentials_path = %credentials_path.display(),
            key_path = %key_path.display(),
            "Using local dev file-backed credential store (set LOCKER_USE_OS_KEYCHAIN=1 to use the OS Keychain)"
        );
        Arc::new(EncryptedCredentialStore::new_dev_file(
            credentials_path,
            key_path,
        ))
    }
}

#[cfg(not(debug_assertions))]
fn build_app_credential_store(app_data_dir: &Path) -> Arc<dyn CredentialStore> {
    let credentials_path = app_data_dir.join(ENCRYPTED_CREDENTIALS_FILENAME);
    Arc::new(EncryptedCredentialStore::new(credentials_path))
}

/// Returns `true` only for Locker's local application origins (plus `about:blank` / `about:srcdoc`
/// for sandboxed reader iframes), preventing external navigations inside the privileged `"main"`
/// WebView.
pub(crate) fn is_allowed_main_window_navigation(url: &url::Url) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" => {
            if url.host_str() == Some("tauri.localhost") {
                return true;
            }
            #[cfg(debug_assertions)]
            if url.scheme() == "http"
                && url.host_str() == Some("localhost")
                && url.port() == Some(1420)
            {
                return true;
            }
            false
        }
        "about" => matches!(url.as_str(), "about:blank" | "about:srcdoc"),
        _ => false,
    }
}

/// Raises the process soft `RLIMIT_NOFILE` file-descriptor limit on Unix/macOS so large
/// multi-course syncs do not exhaust `launchd`'s default 256-FD soft cap (`EMFILE`) when
/// launched from Finder or the Dock. No-op on non-Unix platforms. Never panics.
#[cfg(unix)]
pub fn raise_nofile_limit() {
    const DESIRED_TARGETS: [libc::rlim_t; 3] = [10_240, 4_096, 1_024];

    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };

    // SAFETY: `getrlimit` writes into the valid `rlimit` struct pointer.
    let rc = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        tracing::warn!(error = %err, "Failed to query RLIMIT_NOFILE via getrlimit");
        return;
    }

    let prior_cur = limit.rlim_cur;
    let max = limit.rlim_max;
    let mut last_attempted: Option<libc::rlim_t> = None;

    for desired in DESIRED_TARGETS {
        let target = if max != libc::RLIM_INFINITY {
            desired.min(max)
        } else {
            desired
        };

        if target <= prior_cur {
            tracing::debug!(
                rlim_cur = prior_cur,
                rlim_max = max,
                "RLIMIT_NOFILE soft limit already meets or exceeds target"
            );
            return;
        }

        if last_attempted == Some(target) {
            continue;
        }
        last_attempted = Some(target);

        let new_limit = libc::rlimit {
            rlim_cur: target,
            rlim_max: max,
        };

        // SAFETY: `setrlimit` reads from the valid `rlimit` struct pointer.
        let set_rc = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &new_limit) };
        if set_rc == 0 {
            tracing::debug!(
                prior_cur,
                new_cur = target,
                rlim_max = max,
                "Raised soft RLIMIT_NOFILE"
            );
            return;
        }

        let err = std::io::Error::last_os_error();
        let is_einval = err.raw_os_error() == Some(libc::EINVAL);
        tracing::warn!(
            prior_cur,
            attempted = target,
            rlim_max = max,
            error = %err,
            "Failed to raise soft RLIMIT_NOFILE"
        );
        if !is_einval {
            return;
        }
    }
}

/// Raises the process soft `RLIMIT_NOFILE` file-descriptor limit (no-op on non-Unix platforms).
#[cfg(not(unix))]
pub fn raise_nofile_limit() {}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("locker=info")),
        )
        .try_init();

    raise_nofile_limit();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        // In-app updater plugin (Ed25519 signature verification).
        // `Builder::new().build()` does not panic when `plugins.updater.pubkey` in
        // `src-tauri/tauri.conf.json` is empty during local dev/test builds; paste the
        // generated base64 minisign public key from `pnpm tauri signer generate` into
        // `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`) before cutting signed releases.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri::plugin::Builder::<_, ()>::new("locker-navigation-guard")
                .on_navigation(|webview, url| {
                    if webview.label() != "main" {
                        return true;
                    }
                    let allowed = is_allowed_main_window_navigation(url);
                    if !allowed {
                        tracing::warn!(
                            scheme = url.scheme(),
                            host = url.host_str().unwrap_or(""),
                            "Blocked external navigation in main window"
                        );
                    }
                    allowed
                })
                .build(),
        )
        .register_uri_scheme_protocol(LOCKER_ASSET_SCHEME, |ctx, request| {
            if ctx.webview_label() != "main" {
                return http::Response::builder()
                    .status(http::StatusCode::FORBIDDEN)
                    .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
                    .header(http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                    .body(
                        b"Forbidden: locker-asset protocol is restricted to the main window"
                            .to_vec(),
                    )
                    .expect("valid 403 response");
            }
            if let Some(app_state) = ctx.app_handle().try_state::<AppState>() {
                let vault_root = app_state.vault_root();
                handle_locker_asset_request(&vault_root, request)
            } else {
                http::Response::builder()
                    .status(http::StatusCode::SERVICE_UNAVAILABLE)
                    .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
                    .header(http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                    .body(b"Locker vault is initializing".to_vec())
                    .expect("valid 503 response")
            }
        })
        .setup(|app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .ok()
                .or_else(|| dirs::config_dir().map(|d| d.join(APP_IDENTIFIER)));
            let config_path = config_dir.as_ref().map(|d| d.join(APP_CONFIG_FILENAME));

            let app_data_dir = app
                .path()
                .app_data_dir()
                .ok()
                .or_else(|| dirs::data_local_dir().map(|d| d.join(APP_IDENTIFIER)))
                .or_else(|| config_dir.clone())
                .ok_or_else(|| -> Box<dyn std::error::Error> {
                    Box::new(LockerError::internal(
                        "Unable to resolve OS app data directory for encrypted credential storage",
                    ))
                })?;

            let mut protected_dirs = vec![app_data_dir.clone()];
            if let Some(ref cfg_dir) = config_dir {
                protected_dirs.push(cfg_dir.clone());
            }

            let vault_root = resolve_initial_vault_root(config_path.as_deref());
            let allow_localhost_http =
                cfg!(debug_assertions) || env_truthy("LOCKER_ALLOW_LOCALHOST_HTTP");
            let harvester_cfg = HarvesterConfig {
                allow_loopback_for_tests: env_truthy("LOCKER_ALLOW_LOCALHOST_HTTP"),
                ..HarvesterConfig::default()
            };

            let credential_store = build_app_credential_store(&app_data_dir);
            let event_sink: Arc<dyn SyncEventSink> =
                Arc::new(TauriEventSink::new(app.handle().clone()));
            let external_event_sink: Arc<dyn ExternalSyncEventSink> =
                Arc::new(TauriExternalSyncEventSink::new(app.handle().clone()));
            let notebook_event_sink: Arc<dyn NotebookEventSink> =
                Arc::new(TauriNotebookEventSink::new(app.handle().clone()));

            let state = AppState::initialize(
                vault_root.clone(),
                config_path.clone(),
                credential_store,
                event_sink,
                external_event_sink,
                notebook_event_sink,
                allow_localhost_http,
                harvester_cfg,
            )
            .map_err(|err| -> Box<dyn std::error::Error> { Box::new(err) })?
            .with_protected_dirs(protected_dirs);

            if let Some(ref cfg_path) = config_path {
                if std::env::var("LOCKER_VAULT_ROOT").is_err() && !cfg_path.exists() {
                    let _ = save_persisted_config(cfg_path, &vault_root.to_string_lossy());
                }
            }

            if should_auto_seed_demo() {
                tracing::info!(
                    vault_root = %vault_root.display(),
                    "Auto-seeding Demo Vault (--demo / LOCKER_DEMO)"
                );
                let db = state.database();
                seed_demo_vault(&vault_root, &db)
                    .map_err(|err| -> Box<dyn std::error::Error> { Box::new(err) })?;
            }

            state.start_auto_sync_scheduler();
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Auth (7)
            commands::auth_cmds::auth_get_status,
            commands::auth_cmds::auth_list_accounts,
            commands::auth_cmds::auth_start_sso_login,
            commands::auth_cmds::auth_connect_pat,
            commands::auth_cmds::auth_validate_account,
            commands::auth_cmds::auth_disconnect,
            commands::auth_cmds::auth_remove_account,
            // Vault & Settings (8)
            commands::vault_cmds::vault_get_settings,
            commands::vault_cmds::vault_update_settings,
            commands::vault_cmds::vault_preview_layout,
            commands::vault_cmds::vault_plan_reorganize,
            commands::vault_cmds::vault_execute_reorganize,
            commands::vault_cmds::vault_reveal_in_os,
            commands::vault_cmds::vault_open_in_default_app,
            commands::vault_cmds::vault_seed_demo,
            // Sync (12)
            commands::sync_cmds::sync_fetch_remote_courses,
            commands::sync_cmds::sync_add_courses,
            commands::sync_cmds::sync_start,
            commands::sync_cmds::sync_start_smart,
            commands::sync_cmds::sync_pause,
            commands::sync_cmds::sync_resume,
            commands::sync_cmds::sync_cancel,
            commands::sync_cmds::sync_get_status,
            commands::sync_cmds::sync_get_auto_status,
            commands::sync_cmds::sync_check_new_courses,
            commands::sync_cmds::sync_dismiss_discovered_course,
            commands::sync_cmds::course_set_sync_policy,
            // Library & Readers (15)
            commands::library_cmds::library_get_dashboard,
            commands::library_cmds::library_list_courses,
            commands::library_cmds::library_get_course_overview,
            commands::library_cmds::library_get_course_modules,
            commands::library_cmds::library_get_course_library,
            commands::library_cmds::library_get_page_detail,
            commands::library_cmds::library_get_course_assignments,
            commands::library_cmds::library_get_assignment_detail,
            commands::library_cmds::library_get_global_my_work,
            commands::library_cmds::library_get_course_posts,
            commands::library_cmds::library_get_post_detail,
            commands::library_cmds::library_get_linked_resource_detail,
            commands::library_cmds::library_attach_local_file_to_resource,
            commands::library_cmds::library_attach_local_submission,
            commands::library_cmds::library_read_text_file,
            // External Platform Connectors (12)
            commands::connector_cmds::connector_list_accounts,
            commands::connector_cmds::connector_connect_gradescope_webview,
            commands::connector_cmds::connector_disconnect,
            commands::connector_cmds::connector_remove_account,
            commands::connector_cmds::connector_fetch_remote_courses,
            commands::connector_cmds::connector_link_course,
            commands::connector_cmds::connector_link_submission,
            commands::connector_cmds::connector_list_external_submissions,
            commands::connector_cmds::connector_sync_start,
            commands::connector_cmds::connector_sync_get_status,
            commands::connector_cmds::connector_sync_cancel,
            commands::connector_cmds::connector_diagnose_gradescope_submission,
            // Search (1)
            commands::search_cmds::search_query,
            // Gemini Notebook (16)
            commands::notebook_cmds::notebook_get_auth_status,
            commands::notebook_cmds::notebook_connect_google,
            commands::notebook_cmds::notebook_disconnect_google,
            commands::notebook_cmds::notebook_save_custom_oauth_config,
            commands::notebook_cmds::notebook_clear_custom_oauth_config,
            commands::notebook_cmds::notebook_set_plan_tier,
            commands::notebook_cmds::notebook_list_course_notebooks,
            commands::notebook_cmds::notebook_plan_export,
            commands::notebook_cmds::notebook_start_export,
            commands::notebook_cmds::notebook_plan_append,
            commands::notebook_cmds::notebook_start_append,
            commands::notebook_cmds::notebook_get_export_status,
            commands::notebook_cmds::notebook_cancel_export,
            commands::notebook_cmds::notebook_remove_course_notebook,
            commands::notebook_cmds::notebook_rename_course_notebook,
            commands::notebook_cmds::notebook_reveal_pack_dir,
            // App Info & Updates (3)
            commands::update_cmds::app_get_info,
            commands::update_cmds::app_check_for_updates,
            commands::update_cmds::app_install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Locker Tauri application");
}

/// Convenience helper for constructing a headless `AppState` in integration tests.
pub fn new_test_app_state(
    vault_root: PathBuf,
    credential_store: Arc<dyn CredentialStore>,
    allow_localhost_http: bool,
) -> LockerResult<AppState> {
    AppState::initialize(
        vault_root,
        None,
        credential_store,
        Arc::new(NoopEventSink),
        Arc::new(NoopExternalSyncEventSink),
        Arc::new(NoopNotebookEventSink),
        allow_localhost_http,
        HarvesterConfig {
            allow_loopback_for_tests: allow_localhost_http,
            ..HarvesterConfig::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use crate::error::{LockerError, LockerErrorCode, LockerErrorPayload};
    use crate::models::{
        AuthMethod, LayoutPreset, TermDisplayStyle, ThemePreference, VaultSettings,
    };

    #[test]
    fn error_serializes_to_canonical_payload() {
        let err = LockerError::auth_required("Session expired").with_details("HTTP 401");
        let json = serde_json::to_value(&err).expect("serialize LockerError");
        assert_eq!(json["code"], "AUTH_REQUIRED");
        assert_eq!(json["message"], "Session expired");
        assert_eq!(json["details"], "HTTP 401");

        let decoded: LockerErrorPayload =
            serde_json::from_value(json).expect("deserialize LockerErrorPayload");
        assert_eq!(decoded.code, LockerErrorCode::AuthRequired);
    }

    #[test]
    fn models_serialize_with_camel_case_fields() {
        let settings = VaultSettings {
            vault_root: "/tmp/locker".into(),
            layout_preset: LayoutPreset::TermCourseCategory,
            layout_template: LayoutPreset::TermCourseCategory.default_template().into(),
            save_html_on_disk: false,
            harvest_external_pdfs: true,
            harvest_web_articles: true,
            harvest_course_site_pdfs: true,
            max_external_file_mb: 100,
            theme: ThemePreference::System,
            term_display_style: TermDisplayStyle::SeasonYear,
            onboarding_completed: false,
            auto_sync_enabled: true,
            auto_sync_cadence: crate::models::AutoSyncCadence::Daily,
            auto_sync_include_external: true,
            auto_discover_courses: crate::models::AutoDiscoverMode::Notify,
            auto_check_updates: true,
            skipped_update_version: Some("0.2.0".into()),
            update_snoozed_until: Some("2026-12-10T00:00:00Z".into()),
            last_update_check_at: Some("2026-12-03T21:00:00Z".into()),
            last_seen_app_version: Some("0.1.0".into()),
        };
        let json = serde_json::to_value(&settings).expect("serialize VaultSettings");
        assert_eq!(json["vaultRoot"], "/tmp/locker");
        assert_eq!(json["layoutPreset"], "term_course_category");
        assert_eq!(json["harvestCourseSitePdfs"], true);
        assert_eq!(json["maxExternalFileMb"], 100);
        assert_eq!(json["termDisplayStyle"], "season_year");
        assert_eq!(json["autoCheckUpdates"], true);
        assert_eq!(json["skippedUpdateVersion"], "0.2.0");
        assert_eq!(json["updateSnoozedUntil"], "2026-12-10T00:00:00Z");
        assert_eq!(json["lastUpdateCheckAt"], "2026-12-03T21:00:00Z");
        assert_eq!(json["lastSeenAppVersion"], "0.1.0");
        assert_eq!(
            serde_json::to_value(AuthMethod::SsoCookie).unwrap(),
            "sso_cookie"
        );

        // Verify ExternalSync IPC & Event camelCase serialization contract
        let snap = crate::models::ExternalSyncRunSnapshot {
            run_id: Some("run-ext-1".into()),
            status: crate::models::SyncRunStatus::Running,
            started_at: Some("2026-11-30T00:00:00Z".into()),
            platform: Some("gradescope".into()),
            account_id: Some("acct-1".into()),
            account_name: Some("Gradescope".into()),
            active_course_name: Some("CS 4510".into()),
            active_item_label: Some("HW 1".into()),
            courses_done: 0,
            courses_total: 2,
            items_done: 1,
            items_total: 4,
            files_downloaded: 2,
            submissions_synced: 1,
            message: Some("Downloading HW 1 graded PDF…".into()),
            ..Default::default()
        };
        let snap_json = serde_json::to_value(&snap).expect("serialize ExternalSyncRunSnapshot");
        assert_eq!(snap_json["runId"], "run-ext-1");
        assert_eq!(snap_json["status"], "running");
        assert_eq!(snap_json["activeCourseName"], "CS 4510");
        assert_eq!(snap_json["activeItemLabel"], "HW 1");
        assert_eq!(snap_json["coursesTotal"], 2);
        assert_eq!(snap_json["itemsDone"], 1);
        assert_eq!(snap_json["itemsTotal"], 4);
        assert_eq!(snap_json["filesDownloaded"], 2);
        assert_eq!(snap_json["submissionsSynced"], 1);
        assert!(snap_json["errorMessage"].is_null());

        let finished = crate::models::ExternalSyncFinishedEvent {
            run_id: "run-ext-1".into(),
            status: crate::models::SyncRunStatus::PausedAuth,
            summary: crate::models::ExternalSyncResult::default(),
            error_message: Some("Session expired".into()),
        };
        let fin_json =
            serde_json::to_value(&finished).expect("serialize ExternalSyncFinishedEvent");
        assert_eq!(fin_json["runId"], "run-ext-1");
        assert_eq!(fin_json["status"], "paused_auth");
        assert_eq!(fin_json["errorMessage"], "Session expired");
        assert_eq!(
            crate::models::EVENT_EXTERNAL_SYNC_PROGRESS,
            "external_sync:progress"
        );
        assert_eq!(
            crate::models::EVENT_EXTERNAL_SYNC_FINISHED,
            "external_sync:finished"
        );

        // Verify shared DTO contract for SearchHit, AssignmentWithSubmissionSummary & GlobalSubmissionEntry
        let hit = crate::models::SearchHit {
            entity_kind: crate::models::SearchEntityKind::Submission,
            entity_id: "external_submission_file:f1".into(),
            course_id: 101,
            course_label: "2025 Fall · CS 101".into(),
            title: "HW 1 — Graded Copy".into(),
            snippet: "rubric <mark>comment</mark>".into(),
            rank: -1.5,
            local_path: Some("2025 Fall/CS 101/Assignments/HW 1/My Submission/Gradescope/HW 1 Graded.pdf".into()),
            asset_url: Some("locker-asset://localhost/2025%20Fall/CS%20101/Assignments/HW%201/My%20Submission/Gradescope/HW%201%20Graded.pdf".into()),
            target_assignment_id: Some(1001),
            external_submission_id: Some("ext-sub-1".into()),
        };
        let hit_json = serde_json::to_value(&hit).expect("serialize SearchHit");
        assert_eq!(hit_json["targetAssignmentId"], 1001);
        assert_eq!(hit_json["externalSubmissionId"], "ext-sub-1");

        let assign_sum = crate::models::AssignmentWithSubmissionSummary {
            id: 1001,
            course_id: 101,
            name: "Case Memo".into(),
            html_url: None,
            due_at: None,
            points_possible: Some(100.0),
            submission_types: vec!["external_tool".into()],
            updated_at: None,
            local_md_path: None,
            submission_id: None,
            workflow_state: None,
            submission_type: None,
            submitted_at: None,
            score: None,
            grade: None,
            late: false,
            missing: false,
            attachment_names: vec![],
            comments_count: 0,
            external_platform: Some(crate::models::ExternalPlatformKind::GoogleDrive),
            external_tool_url: None,
            is_quiz_lti: false,
            external_submission_count: 1,
            has_manual_local_submission: true,
        };
        let assign_json =
            serde_json::to_value(&assign_sum).expect("serialize AssignmentWithSubmissionSummary");
        assert_eq!(assign_json["hasManualLocalSubmission"], true);

        let global_entry = crate::models::GlobalSubmissionEntry {
            submission_id: -1001,
            assignment_id: 1001,
            assignment_name: "Case Memo".into(),
            course_id: 101,
            course_code: "BUSN 43100".into(),
            course_name: "Strategy".into(),
            term_name: "2025 Fall".into(),
            due_at: None,
            submitted_at: None,
            workflow_state: Some("submitted".into()),
            submission_type: Some("external_tool".into()),
            score: None,
            points_possible: Some(100.0),
            grade: None,
            late: false,
            missing: false,
            attachments: vec![],
            comments_count: 0,
            submission_types: vec!["external_tool".into()],
            submitted_url: None,
            external_platform: Some(crate::models::ExternalPlatformKind::GoogleDrive),
            external_submission_count: 1,
            external_submission_id: None,
            is_standalone_external: false,
            external_course_link_id: None,
            has_manual_local_submission: true,
        };
        let global_json =
            serde_json::to_value(&global_entry).expect("serialize GlobalSubmissionEntry");
        assert_eq!(global_json["hasManualLocalSubmission"], true);
        assert_eq!(global_json["isStandaloneExternal"], false);
    }

    #[test]
    fn main_window_navigation_guard_blocks_external_origins() {
        assert!(super::is_allowed_main_window_navigation(
            &url::Url::parse("tauri://localhost/index.html").unwrap()
        ));
        assert!(super::is_allowed_main_window_navigation(
            &url::Url::parse("http://tauri.localhost/index.html").unwrap()
        ));
        assert!(super::is_allowed_main_window_navigation(
            &url::Url::parse("https://tauri.localhost/index.html").unwrap()
        ));
        assert!(super::is_allowed_main_window_navigation(
            &url::Url::parse("about:blank").unwrap()
        ));
        assert!(super::is_allowed_main_window_navigation(
            &url::Url::parse("about:srcdoc").unwrap()
        ));

        for blocked in [
            "https://example.com/phish",
            "http://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "locker-asset://localhost/.locker/locker.db",
            "http://locker-asset.localhost/file.pdf",
        ] {
            assert!(
                !super::is_allowed_main_window_navigation(&url::Url::parse(blocked).unwrap()),
                "expected main window navigation guard to block {blocked}"
            );
        }
    }

    #[test]
    fn switch_vault_root_rejects_root_home_and_app_data_dirs() {
        let vault_a = tempfile::TempDir::new().unwrap();
        let protected_app_data = tempfile::TempDir::new().unwrap();
        let cred_store = std::sync::Arc::new(crate::auth::MemoryCredentialStore::default());
        let state = super::new_test_app_state(vault_a.path().to_path_buf(), cred_store, true)
            .unwrap()
            .with_protected_dirs(vec![protected_app_data.path().to_path_buf()]);

        #[cfg(unix)]
        {
            let err = state
                .switch_vault_root(std::path::PathBuf::from("/"))
                .unwrap_err();
            assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);
        }

        if let Some(home) = dirs::home_dir() {
            let err = state.switch_vault_root(home).unwrap_err();
            assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);
        }

        let err = state
            .switch_vault_root(protected_app_data.path().join("nested"))
            .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::CanvasForbidden);
    }

    #[cfg(unix)]
    #[test]
    fn raise_nofile_limit_preserves_or_raises_soft_limit() {
        let mut before = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut before) },
            0,
            "getrlimit before raise_nofile_limit must succeed"
        );

        super::raise_nofile_limit();

        let mut after = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut after) },
            0,
            "getrlimit after raise_nofile_limit must succeed"
        );
        assert!(
            after.rlim_cur >= before.rlim_cur,
            "soft RLIMIT_NOFILE must not decrease: before={}, after={}",
            before.rlim_cur,
            after.rlim_cur
        );
        assert_eq!(after.rlim_max, before.rlim_max);
    }
}
