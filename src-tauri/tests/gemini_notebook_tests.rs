//! Offline Axum end-to-end integration test suite for Locker's Gemini Notebook
//! Smart Bundler, Google Desktop OAuth 2.0 PKCE client, `notebook.googleapis.com/v1`
//! REST API engine, and Local Notebook Pack exporter.
//!
//! Zero external network calls: every OAuth, OpenID Connect, and Gemini Notebook API
//! endpoint is served by an in-process Axum mock server bound to `127.0.0.1:0`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use locker_lib::auth::types::{
    GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID, GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
    GEMINI_NOTEBOOK_PLATFORM,
};
use locker_lib::auth::{CredentialStore, MemoryCredentialStore, StoredCredential};
use locker_lib::db::{
    deterministic_linked_resource_id, gemini_account_id_for_email, Database, GeminiAccountRecord,
    UpsertCourse, UpsertFile, UpsertInstitution, UpsertLinkedResource, UpsertModule,
    UpsertModuleItem, UpsertPage, UpsertPost, UpsertPostReply,
};
use locker_lib::models::{
    AuthMethod, CourseNotebookStatus, CourseSyncStatus, CustomGoogleOAuthConfigInput,
    EnrollmentState, GeminiPlanTier, LinkedResourceStatus, LinkedResourceTier,
    NotebookAppendStartRequest, NotebookClassQaMode, NotebookContentRecipe, NotebookDeliveryMode,
    NotebookExportPlanRequest, NotebookExportRunStatus, NotebookExportStartRequest,
    NotebookOverflowStrategy, NotebookScopeKind, NotebookScopeSelection, PostType,
};
use locker_lib::notebook::client::{
    classify_error_code, NotebookClientConfig, ERR_CODE_RATE_LIMITED,
};
use locker_lib::notebook::oauth::{
    GoogleOAuthClient, GoogleOAuthEndpoints, ERR_CODE_ACCOUNT_UNINITIALIZED,
    ERR_CODE_WORKSPACE_NOT_SUPPORTED,
};
use locker_lib::notebook::{
    NotebookExportManager, RecordingNotebookEventSink, SmartNotebookBundler,
};
use locker_lib::search::extractor::create_simple_pdf_bytes;
use locker_lib::vault::fs_ops::{atomic_write_bytes, atomic_write_str};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use url::Url;

// ============================================================================
// In-Process Axum Mock Google OAuth + Gemini Notebook API Server
// ============================================================================

#[derive(Debug, Clone)]
struct RecordedApiRequest {
    method: String,
    path: String,
    authorization: Option<String>,
    user_project_header: Option<String>,
    content_type: Option<String>,
    upload_protocol: Option<String>,
    upload_file_name: Option<String>,
    body: Vec<u8>,
}

#[derive(Debug, Clone)]
enum MockFailureMode {
    None,
    WorkspaceForbidden,
    AccountUninitialized404,
}

#[derive(Debug)]
struct MockGoogleState {
    /// Expected bearer token(s) accepted by notebook/userinfo endpoints.
    valid_access_tokens: Mutex<Vec<String>>,
    /// Sequence of tokens issued by `/token`.
    issued_access_token: Mutex<String>,
    issued_refresh_token: Mutex<Option<String>>,
    /// Returned by `/v1/userinfo`.
    userinfo_email: Mutex<String>,
    userinfo_name: Mutex<String>,
    /// Failure mode for `GET /v1/notebooks` probe.
    probe_failure: Mutex<MockFailureMode>,
    /// Failure mode for `POST /v1/notebooks`.
    create_notebook_failure: Mutex<MockFailureMode>,
    /// HTTP status returned by `PATCH /v1/notebooks/{notebook_id}` (default 200 OK).
    patch_notebook_status: Mutex<StatusCode>,
    /// Created remote notebooks (`nb_uuid -> displayName`).
    notebooks_by_id: Mutex<HashMap<String, String>>,
    /// Number of initial upload calls that return HTTP 429 with RetryInfo `"1s"`.
    remaining_429_uploads: AtomicUsize,
    /// Number of initial `POST /v1/notebooks` calls that return HTTP 401 before accepting refreshed token.
    remaining_401_creates: AtomicUsize,
    /// If set, pause source uploads after `pause_after_uploads` succeeded until `release_pause` fires.
    pause_after_uploads: Mutex<Option<usize>>,
    uploads_completed: AtomicUsize,
    pause_reached_notify: Arc<Notify>,
    release_pause_notify: Arc<Notify>,
    /// Track GET `/v1/notebooks/{nb}/sources/{src}` poll counts so first poll returns PROCESSING, second ACTIVE.
    source_poll_counts: Mutex<HashMap<String, usize>>,
    /// Counters for generated notebook and source IDs.
    next_notebook_num: AtomicUsize,
    next_source_num: AtomicUsize,
    /// Recorded token form exchanges.
    token_requests: Mutex<Vec<HashMap<String, String>>>,
    /// Recorded notebook API calls (for strict header & payload assertions).
    api_requests: Mutex<Vec<RecordedApiRequest>>,
}

impl Default for MockGoogleState {
    fn default() -> Self {
        Self {
            valid_access_tokens: Mutex::new(vec!["fresh-access-token-1".into()]),
            issued_access_token: Mutex::new("fresh-access-token-1".into()),
            issued_refresh_token: Mutex::new(Some("refresh-token-1".into())),
            userinfo_email: Mutex::new("Student.Test@Gmail.com".into()),
            userinfo_name: Mutex::new("Test Student".into()),
            probe_failure: Mutex::new(MockFailureMode::None),
            create_notebook_failure: Mutex::new(MockFailureMode::None),
            patch_notebook_status: Mutex::new(StatusCode::OK),
            notebooks_by_id: Mutex::new(HashMap::new()),
            remaining_429_uploads: AtomicUsize::new(0),
            remaining_401_creates: AtomicUsize::new(0),
            pause_after_uploads: Mutex::new(None),
            uploads_completed: AtomicUsize::new(0),
            pause_reached_notify: Arc::new(Notify::new()),
            release_pause_notify: Arc::new(Notify::new()),
            source_poll_counts: Mutex::new(HashMap::new()),
            next_notebook_num: AtomicUsize::new(1),
            next_source_num: AtomicUsize::new(1),
            token_requests: Mutex::new(Vec::new()),
            api_requests: Mutex::new(Vec::new()),
        }
    }
}

struct MockGoogleServer {
    base_url: String,
    _shutdown_tx: tokio::sync::oneshot::Sender<()>,
}

impl MockGoogleServer {
    async fn start(state: Arc<MockGoogleState>) -> Self {
        let app = Router::new()
            .route("/token", post(handle_token))
            .route("/v1/userinfo", get(handle_userinfo))
            .route(
                "/v1/notebooks",
                get(handle_list_notebooks).post(handle_create_notebook),
            )
            .route("/v1/notebooks/{notebook_id}", patch(handle_patch_notebook))
            .route(
                "/v1/notebooks/{notebook_id}/sources",
                post(handle_create_source),
            )
            .route(
                "/upload/v1/notebooks/{notebook_id}/{tail}",
                post(handle_upload_source_binary),
            )
            .route(
                "/v1/notebooks/{notebook_id}/sources/{source_id}",
                get(handle_get_source),
            )
            .with_state(Arc::clone(&state));

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock google server");
        let addr = listener.local_addr().expect("mock local addr");
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        Self {
            base_url: format!("http://{addr}"),
            _shutdown_tx: shutdown_tx,
        }
    }
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

fn record_api_request(
    state: &MockGoogleState,
    method: &str,
    path: String,
    headers: &HeaderMap,
    body: &[u8],
) {
    state.api_requests.lock().unwrap().push(RecordedApiRequest {
        method: method.to_string(),
        path,
        authorization: header_str(headers, "authorization"),
        user_project_header: header_str(headers, "x-goog-user-project"),
        content_type: header_str(headers, "content-type"),
        upload_protocol: header_str(headers, "x-goog-upload-protocol"),
        upload_file_name: header_str(headers, "x-goog-upload-file-name"),
        body: body.to_vec(),
    });
}

fn check_bearer(state: &MockGoogleState, headers: &HeaderMap) -> bool {
    let Some(auth) = header_str(headers, "authorization") else {
        return false;
    };
    let Some(token) = auth.strip_prefix("Bearer ") else {
        return false;
    };
    state
        .valid_access_tokens
        .lock()
        .unwrap()
        .iter()
        .any(|valid| valid == token)
}

fn error_response_for_mode(mode: &MockFailureMode) -> Option<Response> {
    match mode {
        MockFailureMode::None => None,
        MockFailureMode::WorkspaceForbidden => Some(
            (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": {
                        "code": 403,
                        "status": "PERMISSION_DENIED",
                        "message": "Google Workspace accounts are not supported on the Public Preview API",
                        "details": [
                            {
                                "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                                "reason": "WORKSPACE_ACCOUNT_NOT_SUPPORTED"
                            }
                        ]
                    }
                })),
            )
                .into_response(),
        ),
        MockFailureMode::AccountUninitialized404 => Some(
            (
                StatusCode::NOT_FOUND,
                Json(json!({
                    "error": {
                        "code": 404,
                        "status": "NOT_FOUND",
                        "message": "Notebook account not initialized for this user"
                    }
                })),
            )
                .into_response(),
        ),
    }
}

async fn handle_token(State(state): State<Arc<MockGoogleState>>, body: Bytes) -> Response {
    let params: HashMap<String, String> = url::form_urlencoded::parse(&body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    state.token_requests.lock().unwrap().push(params.clone());

    let access_token = state.issued_access_token.lock().unwrap().clone();
    {
        let mut valid = state.valid_access_tokens.lock().unwrap();
        if !valid.contains(&access_token) {
            valid.push(access_token.clone());
        }
    }

    let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");
    let refresh_token = if grant_type == "authorization_code" {
        state.issued_refresh_token.lock().unwrap().clone()
    } else {
        // Mimic Google OAuth refresh responses which normally omit refresh_token
        None
    };

    let mut payload = json!({
        "access_token": access_token,
        "expires_in": 3600,
        "scope": "https://www.googleapis.com/auth/notebook openid email",
        "token_type": "Bearer"
    });
    if let Some(rt) = refresh_token {
        payload["refresh_token"] = json!(rt);
    }

    (StatusCode::OK, Json(payload)).into_response()
}

async fn handle_userinfo(
    State(state): State<Arc<MockGoogleState>>,
    headers: HeaderMap,
) -> Response {
    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_token" })),
        )
            .into_response();
    }
    let email = state.userinfo_email.lock().unwrap().clone();
    let name = state.userinfo_name.lock().unwrap().clone();
    (
        StatusCode::OK,
        Json(json!({
            "email": email,
            "name": name,
            "picture": "https://example.invalid/avatar.png"
        })),
    )
        .into_response()
}

async fn handle_list_notebooks(
    State(state): State<Arc<MockGoogleState>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let path = if let Some(ps) = query.get("pageSize") {
        format!("/v1/notebooks?pageSize={ps}")
    } else {
        "/v1/notebooks".to_string()
    };
    record_api_request(&state, "GET", path, &headers, &[]);

    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "message": "UNAUTHENTICATED" } })),
        )
            .into_response();
    }

    let mode = state.probe_failure.lock().unwrap().clone();
    if let Some(resp) = error_response_for_mode(&mode) {
        return resp;
    }

    let notebooks: Vec<Value> = state
        .notebooks_by_id
        .lock()
        .unwrap()
        .iter()
        .map(|(nb_id, title)| {
            json!({
                "name": format!("notebooks/{nb_id}"),
                "displayName": title
            })
        })
        .collect();

    (StatusCode::OK, Json(json!({ "notebooks": notebooks }))).into_response()
}

async fn handle_patch_notebook(
    State(state): State<Arc<MockGoogleState>>,
    AxumPath(notebook_id): AxumPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = if let Some(mask) = query.get("updateMask") {
        format!("/v1/notebooks/{notebook_id}?updateMask={mask}")
    } else {
        format!("/v1/notebooks/{notebook_id}")
    };
    record_api_request(&state, "PATCH", path, &headers, &body);

    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "message": "UNAUTHENTICATED" } })),
        )
            .into_response();
    }

    let status = *state.patch_notebook_status.lock().unwrap();
    if status != StatusCode::OK {
        return (
            status,
            Json(json!({
                "error": {
                    "code": status.as_u16(),
                    "message": "PATCH not supported on mock server"
                }
            })),
        )
            .into_response();
    }

    let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let display_name = parsed
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or("Untitled")
        .to_string();
    state
        .notebooks_by_id
        .lock()
        .unwrap()
        .insert(notebook_id.clone(), display_name.clone());

    (
        StatusCode::OK,
        Json(json!({
            "name": format!("notebooks/{notebook_id}"),
            "displayName": display_name,
            "updateTime": "2026-12-02T00:00:00Z"
        })),
    )
        .into_response()
}

async fn handle_create_notebook(
    State(state): State<Arc<MockGoogleState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record_api_request(&state, "POST", "/v1/notebooks".to_string(), &headers, &body);

    if state
        .remaining_401_creates
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
            if v > 0 {
                Some(v - 1)
            } else {
                None
            }
        })
        .is_ok()
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "status": "UNAUTHENTICATED", "message": "Token expired" } })),
        )
            .into_response();
    }

    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "message": "UNAUTHENTICATED" } })),
        )
            .into_response();
    }

    let mode = state.create_notebook_failure.lock().unwrap().clone();
    if let Some(resp) = error_response_for_mode(&mode) {
        return resp;
    }

    let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let display_name = parsed
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or("Untitled");
    let idx = state.next_notebook_num.fetch_add(1, Ordering::SeqCst);
    let nb_uuid = format!("nb-mock-uuid-{idx}");
    state
        .notebooks_by_id
        .lock()
        .unwrap()
        .insert(nb_uuid.clone(), display_name.to_string());
    (
        StatusCode::OK,
        Json(json!({
            "name": format!("notebooks/{nb_uuid}"),
            "displayName": display_name,
            "createTime": "2026-12-01T00:00:00Z",
            "updateTime": "2026-12-01T00:00:00Z"
        })),
    )
        .into_response()
}

async fn maybe_trigger_429_or_pause(state: &MockGoogleState) -> Option<Response> {
    if state
        .remaining_429_uploads
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
            if v > 0 {
                Some(v - 1)
            } else {
                None
            }
        })
        .is_ok()
    {
        return Some(
            (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({
                    "error": {
                        "code": 429,
                        "status": "RESOURCE_EXHAUSTED",
                        "message": "Per-user write rate limit exceeded",
                        "details": [
                            {
                                "@type": "type.googleapis.com/google.rpc.RetryInfo",
                                "retryDelay": "1s"
                            }
                        ]
                    }
                })),
            )
                .into_response(),
        );
    }

    let pause_limit = *state.pause_after_uploads.lock().unwrap();
    if let Some(limit) = pause_limit {
        let done = state.uploads_completed.load(Ordering::SeqCst);
        if done >= limit {
            state.pause_reached_notify.notify_waiters();
            state.release_pause_notify.notified().await;
        }
    }

    None
}

async fn handle_create_source(
    State(state): State<Arc<MockGoogleState>>,
    AxumPath(notebook_id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record_api_request(
        &state,
        "POST",
        format!("/v1/notebooks/{notebook_id}/sources"),
        &headers,
        &body,
    );

    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "message": "UNAUTHENTICATED" } })),
        )
            .into_response();
    }

    if let Some(resp) = maybe_trigger_429_or_pause(&state).await {
        return resp;
    }

    let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let display_name = parsed
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or("source");
    let mime_type = parsed
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("text/markdown");

    let src_num = state.next_source_num.fetch_add(1, Ordering::SeqCst);
    let src_name = format!("notebooks/{notebook_id}/sources/src-{src_num}");
    state.uploads_completed.fetch_add(1, Ordering::SeqCst);

    (
        StatusCode::OK,
        Json(json!({
            "name": src_name,
            "displayName": display_name,
            "mimeType": mime_type,
            "state": "PROCESSING"
        })),
    )
        .into_response()
}

async fn handle_upload_source_binary(
    State(state): State<Arc<MockGoogleState>>,
    AxumPath((notebook_id, tail)): AxumPath<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record_api_request(
        &state,
        "POST",
        format!("/upload/v1/notebooks/{notebook_id}/{tail}"),
        &headers,
        &body,
    );

    if tail != "sources:upload" {
        return (StatusCode::NOT_FOUND, "unexpected upload route").into_response();
    }
    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "message": "UNAUTHENTICATED" } })),
        )
            .into_response();
    }

    if let Some(resp) = maybe_trigger_429_or_pause(&state).await {
        return resp;
    }

    let display_name = header_str(&headers, "x-goog-upload-file-name").unwrap_or_default();
    let mime_type = header_str(&headers, "content-type").unwrap_or_default();
    let src_num = state.next_source_num.fetch_add(1, Ordering::SeqCst);
    let src_name = format!("notebooks/{notebook_id}/sources/src-{src_num}");
    state.uploads_completed.fetch_add(1, Ordering::SeqCst);

    (
        StatusCode::OK,
        Json(json!({
            "name": src_name,
            "displayName": display_name,
            "mimeType": mime_type,
            "state": "PROCESSING"
        })),
    )
        .into_response()
}

async fn handle_get_source(
    State(state): State<Arc<MockGoogleState>>,
    AxumPath((notebook_id, source_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let full_name = format!("notebooks/{notebook_id}/sources/{source_id}");
    record_api_request(&state, "GET", format!("/v1/{full_name}"), &headers, &[]);

    if !check_bearer(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": 401, "message": "UNAUTHENTICATED" } })),
        )
            .into_response();
    }

    let mut counts = state.source_poll_counts.lock().unwrap();
    let count = counts.entry(full_name.clone()).or_insert(0);
    *count += 1;
    let state_str = if *count == 1 { "PROCESSING" } else { "ACTIVE" };

    (
        StatusCode::OK,
        Json(json!({
            "name": full_name,
            "state": state_str
        })),
    )
        .into_response()
}

// ============================================================================
// Fixture Helpers
// ============================================================================

struct TestHarness {
    _vault_dir: TempDir,
    vault_root: std::path::PathBuf,
    db: Database,
    cred_store: Arc<MemoryCredentialStore>,
    events: Arc<RecordingNotebookEventSink>,
    manager: NotebookExportManager,
    _mock: MockGoogleServer,
}

impl TestHarness {
    async fn new(mock_state: Arc<MockGoogleState>) -> Self {
        let vault_dir = TempDir::new().expect("temp vault");
        let vault_root = vault_dir.path().to_path_buf();
        let db = Database::open(&vault_root).expect("open db");
        let cred_store = Arc::new(MemoryCredentialStore::default());
        let events = Arc::new(RecordingNotebookEventSink::new());
        let mock = MockGoogleServer::start(mock_state).await;

        let oauth = GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(
            &mock.base_url,
        ))
        .expect("build oauth client")
        .with_callback_timeout(Duration::from_secs(5));

        let bundler = Arc::new(SmartNotebookBundler::new(db.clone(), &vault_root));
        let client_cfg = NotebookClientConfig::fast_for_tests(&mock.base_url);
        let manager = NotebookExportManager::with_config(
            db.clone(),
            Arc::clone(&cred_store) as Arc<dyn CredentialStore>,
            bundler,
            Arc::clone(&events) as Arc<dyn locker_lib::notebook::NotebookEventSink>,
            oauth,
            client_cfg,
        );

        Self {
            _vault_dir: vault_dir,
            vault_root,
            db,
            cred_store,
            events,
            manager,
            _mock: mock,
        }
    }

    fn configure_oauth_client(&self, quota_project_id: Option<&str>) {
        self.cred_store
            .save_platform(
                GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
                GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
                &StoredCredential::GoogleOAuthClientConfig {
                    client_id: "test-desktop-client-id-1234567890".into(),
                    client_secret: "test-desktop-client-secret-placeholder".into(),
                    quota_project_id: quota_project_id.map(str::to_string),
                },
            )
            .expect("save oauth client config");
    }

    fn seed_connected_google_account(
        &self,
        email: &str,
        access_token: &str,
        refresh_token: &str,
        expires_in_secs: i64,
    ) -> String {
        let normalized = email.trim().to_ascii_lowercase();
        let account_id = gemini_account_id_for_email(&normalized);
        let now = Utc::now();
        let expires_at = (now + chrono::Duration::seconds(expires_in_secs)).to_rfc3339();

        self.cred_store
            .save_platform(
                GEMINI_NOTEBOOK_PLATFORM,
                &account_id,
                &StoredCredential::GoogleOAuth {
                    access_token: access_token.to_string(),
                    refresh_token: refresh_token.to_string(),
                    expires_at: Some(expires_at),
                    scopes: vec![
                        "https://www.googleapis.com/auth/notebook".into(),
                        "openid".into(),
                        "email".into(),
                    ],
                    email: normalized.clone(),
                },
            )
            .expect("save google oauth token");

        self.db
            .upsert_gemini_account(&GeminiAccountRecord {
                id: account_id.clone(),
                email: normalized,
                display_name: Some("Test Student".into()),
                avatar_url: None,
                plan_tier: GeminiPlanTier::Free,
                is_disconnected: false,
                session_expired: false,
                last_verified_at: Some(now.to_rfc3339()),
                created_at: now.to_rfc3339(),
            })
            .expect("upsert gemini account");

        account_id
    }
}

fn seed_base_course(db: &Database, vault_root: &Path, course_id: i64, code: &str, name: &str) {
    db.upsert_institution(&UpsertInstitution {
        id: "inst_e2e".into(),
        base_url: "https://canvas.e2e.invalid".into(),
        display_name: "E2E Univ".into(),
        auth_method: AuthMethod::Pat,
        canvas_user_id: Some(1),
        user_name: Some("Alex Rivera".into()),
        user_email: Some("alex.rivera@e2e.invalid".into()),
        user_avatar_url: None,
        last_verified_at: None,
    })
    .expect("upsert institution");

    let syl_rel = format!("{code}/Syllabus.md");
    atomic_write_str(
        &vault_root.join(&syl_rel),
        &format!("# {code} {name} Syllabus\n\nWelcome to {name}. Office hours: Mon 2-4 PM.\n"),
    )
    .expect("write syllabus");

    db.upsert_course(&UpsertCourse {
        id: course_id,
        institution_id: "inst_e2e".into(),
        course_code: code.into(),
        name: name.into(),
        term_id: Some(1),
        term_name: "2026 Fall".into(),
        enrollment_state: EnrollmentState::Active,
        workflow_state: "available".into(),
        start_at: None,
        end_at: None,
        instructor_names: vec!["Prof. Ada Lovelace".into()],
        syllabus_html: None,
        syllabus_md_path: Some(syl_rel),
        accent_hue: Some(210),
        selected_for_sync: true,
        sync_status: CourseSyncStatus::Synced,
        last_synced_at: Some(Utc::now().to_rfc3339()),
        raw_json: None,
    })
    .expect("upsert course");
}

fn seed_pdf_file(
    db: &Database,
    vault_root: &Path,
    course_id: i64,
    file_id: i64,
    display_name: &str,
    rel_path: &str,
    pdf_text: &str,
) {
    let bytes = create_simple_pdf_bytes(pdf_text);
    let sha = atomic_write_bytes(&vault_root.join(rel_path), &bytes).expect("write pdf");
    db.upsert_file(&UpsertFile {
        id: file_id,
        course_id,
        folder_path: None,
        display_name: display_name.into(),
        filename: display_name.into(),
        content_type: "application/pdf".into(),
        size_bytes: bytes.len() as i64,
        source_url: None,
        canvas_updated_at: None,
        discovered_via: "module".into(),
        local_path: Some(rel_path.into()),
        sha256: Some(sha),
        download_status: "downloaded".into(),
        error_message: None,
    })
    .expect("upsert file");
}

fn seed_page(
    db: &Database,
    vault_root: &Path,
    course_id: i64,
    slug: &str,
    title: &str,
    body_md: &str,
) -> String {
    let page_id = format!("{course_id}:{slug}");
    let rel_path = format!("course-{course_id}/Pages/{slug}.md");
    atomic_write_str(&vault_root.join(&rel_path), body_md).expect("write page");
    db.upsert_page(&UpsertPage {
        id: page_id.clone(),
        course_id,
        canvas_page_id: None,
        slug: slug.into(),
        title: title.into(),
        html_url: None,
        updated_at: Some(Utc::now().to_rfc3339()),
        local_md_path: Some(rel_path),
        snapshot_path: None,
        body_markdown: Some(body_md.into()),
        is_front_page: false,
    })
    .expect("upsert page");
    page_id
}

fn seed_youtube_link(db: &Database, course_id: i64, url: &str, title: &str) -> String {
    let id = deterministic_linked_resource_id(course_id, url);
    db.upsert_linked_resource(&UpsertLinkedResource {
        id: id.clone(),
        course_id,
        original_url: url.into(),
        final_url: Some(url.into()),
        title: Some(title.into()),
        anchor_text: Some(title.into()),
        tier: LinkedResourceTier::Bookmark,
        status: LinkedResourceStatus::StreamingEmbed,
        content_type: Some("text/html".into()),
        size_bytes: None,
        local_path: None,
        snapshot_path: None,
        reading_time_min: None,
        http_status: Some(200),
        error_message: None,
        fetched_at: None,
    })
    .expect("upsert youtube link");
    id
}

fn count_staging_dirs(vault_root: &Path) -> usize {
    let tmp = vault_root.join(".locker/tmp");
    if !tmp.is_dir() {
        return 0;
    }
    fs::read_dir(tmp)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("notebook-stage-")
        })
        .count()
}

// ============================================================================
// 1. Full OAuth PKCE Loopback Exchange & 60s-Skew + 401 Refresh Flow
// ============================================================================

#[tokio::test]
async fn e2e_oauth_pkce_loopback_exchange_and_60s_skew_plus_401_refresh() {
    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);

    // 1. Full Desktop OAuth 2.0 + PKCE (S256) loopback exchange
    let auth_status = harness
        .manager
        .connect_google(|auth_url| {
            let parsed = Url::parse(auth_url).expect("parse auth url");
            let params: HashMap<String, String> = parsed
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();

            assert_eq!(
                params.get("client_id").map(String::as_str),
                Some("test-desktop-client-id-1234567890")
            );
            assert_eq!(
                params.get("response_type").map(String::as_str),
                Some("code")
            );
            assert_eq!(
                params.get("code_challenge_method").map(String::as_str),
                Some("S256")
            );
            assert_eq!(
                params.get("access_type").map(String::as_str),
                Some("offline")
            );
            assert_eq!(
                params.get("prompt").map(String::as_str),
                Some("consent select_account")
            );
            assert!(params
                .get("scope")
                .is_some_and(|s| s.contains("https://www.googleapis.com/auth/notebook")));

            let redirect_uri = params.get("redirect_uri").expect("redirect_uri").clone();
            let state = params.get("state").expect("state").clone();
            assert!(redirect_uri.starts_with("http://127.0.0.1:"));

            tokio::spawn(async move {
                let callback = format!("{redirect_uri}/?code=mock-auth-code-42&state={state}");
                let resp = reqwest::get(callback).await.expect("hit loopback callback");
                assert_eq!(resp.status(), reqwest::StatusCode::OK);
                let html = resp.text().await.unwrap();
                assert!(html.contains("Signed in to Locker"));
            });
            Ok(())
        })
        .await
        .expect("complete oauth connect");

    assert!(auth_status.connected);
    let acct = auth_status.account.expect("account info");
    assert_eq!(acct.email, "student.test@gmail.com");
    assert_eq!(acct.display_name.as_deref(), Some("Test Student"));

    // Verify token exchange form sent PKCE code_verifier and grant_type=authorization_code
    {
        let reqs = mock_state.token_requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0].get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            reqs[0].get("code").map(String::as_str),
            Some("mock-auth-code-42")
        );
        assert!(reqs[0].get("code_verifier").is_some_and(|v| v.len() >= 43));
    }

    // Verify probe omitted x-goog-user-project by default
    {
        let api_reqs = mock_state.api_requests.lock().unwrap();
        assert_eq!(api_reqs.len(), 1);
        assert_eq!(api_reqs[0].method, "GET");
        assert_eq!(api_reqs[0].path, "/v1/notebooks?pageSize=1");
        assert!(
            api_reqs[0].user_project_header.is_none(),
            "probe MUST NOT send x-goog-user-project when no custom quota project is set"
        );
    }

    // 2. 60s-skew refresh flow: overwrite token with one expiring in 25s (< 60s skew)
    *mock_state.issued_access_token.lock().unwrap() = "refreshed-access-token-2".into();
    harness.seed_connected_google_account(
        "student.test@gmail.com",
        "soon-expiring-token",
        "refresh-token-1",
        25, // inside 60s skew window -> must trigger transparent refresh
    );

    seed_base_course(&harness.db, &harness.vault_root, 101, "CS 101", "Systems");

    let start_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 101,
            title: "CS 101 Skew Refresh".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("start export");
    assert_eq!(start_res.notebook_record_ids.len(), 1);
    harness.manager.wait_for_idle().await;

    let snap = harness.manager.get_export_status();
    assert_eq!(snap.status, NotebookExportRunStatus::Completed);

    // Confirm refresh token exchange occurred and preserved original refresh_token in store
    {
        let reqs = mock_state.token_requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[1].get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            reqs[1].get("refresh_token").map(String::as_str),
            Some("refresh-token-1")
        );
    }
    let stored = harness
        .cred_store
        .load_platform(
            GEMINI_NOTEBOOK_PLATFORM,
            &gemini_account_id_for_email("student.test@gmail.com"),
        )
        .unwrap()
        .expect("stored oauth cred");
    match stored {
        StoredCredential::GoogleOAuth {
            access_token,
            refresh_token,
            ..
        } => {
            assert_eq!(access_token, "refreshed-access-token-2");
            assert_eq!(
                refresh_token, "refresh-token-1",
                "refresh_token must be preserved when Google omits it on refresh"
            );
        }
        other => panic!("unexpected stored cred: {other:?}"),
    }

    // 3. Reactive 401 auto-refresh on POST /v1/notebooks even when cached token looks fresh
    *mock_state.issued_access_token.lock().unwrap() = "refreshed-after-401-token-3".into();
    mock_state.remaining_401_creates.store(1, Ordering::SeqCst);

    harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 101,
            title: "CS 101 401 Auto Refresh".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("start export with 401 retry");
    harness.manager.wait_for_idle().await;
    assert_eq!(
        harness.manager.get_export_status().status,
        NotebookExportRunStatus::Completed
    );
    assert_eq!(mock_state.token_requests.lock().unwrap().len(), 3);
}

// ============================================================================
// 2. Happy Path Direct Create + Strict Zero x-goog-user-project + Custom Quota Header
// ============================================================================

#[tokio::test]
async fn e2e_direct_upload_headers_zero_user_project_by_default_and_present_when_configured() {
    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "student.test@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );

    seed_base_course(
        &harness.db,
        &harness.vault_root,
        102,
        "CS 102",
        "Algorithms",
    );
    // Non-ASCII filename with em-dash & accented chars to test ASCII header sanitization
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        102,
        5001,
        "Lecture 01 — Résumé & Graphs.pdf",
        "CS 102/Lecture_01.pdf",
        "Lecture 01: Graph traversal, BFS, DFS, and topological ordering.",
    );
    seed_youtube_link(
        &harness.db,
        102,
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "Graph Traversal Visualized",
    );

    // Run A: Default (no custom quota project) -> STRICTLY ZERO x-goog-user-project
    let start_a = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 102,
            title: "CS 102 Algorithms".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("start export A");
    harness.manager.wait_for_idle().await;

    let snap_a = harness.manager.get_export_status();
    assert_eq!(snap_a.status, NotebookExportRunStatus::Completed);
    assert_eq!(snap_a.sources_done, 3); // Syllabus.md + Lecture PDF + YouTube webContent
    assert_eq!(snap_a.sources_total, 3);
    assert_eq!(
        snap_a.web_urls,
        vec!["https://notebook.google.com/notebook/nb-mock-uuid-1"]
    );

    // Inspect every recorded HTTP request in Run A
    {
        let reqs = mock_state.api_requests.lock().unwrap();
        assert!(reqs.len() >= 5); // create notebook + 3 sources + get_source polls
        for req in reqs.iter() {
            assert_eq!(
                req.authorization.as_deref(),
                Some("Bearer fresh-access-token-1")
            );
            assert!(
                req.user_project_header.is_none(),
                "CRITICAL: x-goog-user-project MUST be omitted by default, saw {:?} on {} {}",
                req.user_project_header,
                req.method,
                req.path
            );
        }

        // Verify binary PDF upload headers & printable ASCII sanitization
        let binary_upload = reqs
            .iter()
            .find(|r| r.path.contains("/upload/v1/") && r.path.ends_with("/sources:upload"))
            .expect("binary PDF upload call");
        assert_eq!(binary_upload.upload_protocol.as_deref(), Some("raw"));
        assert_eq!(
            binary_upload.content_type.as_deref(),
            Some("application/pdf")
        );
        let fname = binary_upload
            .upload_file_name
            .as_deref()
            .expect("X-Goog-Upload-File-Name header");
        assert!(
            fname.bytes().all(|b| (0x20..=0x7E).contains(&b)),
            "X-Goog-Upload-File-Name must be strictly printable ASCII, got: {fname:?}"
        );
        assert!(fname.contains("Lecture 01"));

        // Verify inline text and YouTube webContent calls both hit /v1/notebooks/.../sources
        let json_sources: Vec<Value> = reqs
            .iter()
            .filter(|r| r.method == "POST" && r.path.ends_with("/sources"))
            .map(|r| serde_json::from_slice(&r.body).expect("json source body"))
            .collect();
        assert!(
            json_sources.iter().any(|v| v.get("textContent").is_some()),
            "expected inline textContent source"
        );
        assert!(
            json_sources.iter().any(|v| {
                v.get("webContent")
                    .and_then(|w| w.get("url"))
                    .and_then(Value::as_str)
                    == Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
            }),
            "expected YouTube webContent source"
        );

        // Verify get_source polling ran
        assert!(
            reqs.iter()
                .any(|r| r.method == "GET" && r.path.contains("/sources/src-")),
            "expected get_source polling"
        );
    }

    // Verify SQLite persistence and RecordingNotebookEventSink events
    let nb_rec = harness
        .db
        .get_gemini_notebook(&start_a.notebook_record_ids[0])
        .unwrap()
        .expect("saved notebook record");
    assert_eq!(nb_rec.status, CourseNotebookStatus::Synced.as_str());
    assert_eq!(
        nb_rec.web_url.as_deref(),
        Some("https://notebook.google.com/notebook/nb-mock-uuid-1")
    );
    assert_eq!(nb_rec.source_count, 3);
    let tracked = harness.db.list_gemini_notebook_items(&nb_rec.id).unwrap();
    assert_eq!(tracked.len(), 3);
    assert!(!harness.events.progress_events().is_empty());
    let finished = harness.events.finished_events();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].status, NotebookExportRunStatus::Completed);

    // Run B: Configure custom quota project -> x-goog-user-project MUST be sent
    mock_state.api_requests.lock().unwrap().clear();
    let updated_auth = harness
        .manager
        .save_custom_oauth_config(&CustomGoogleOAuthConfigInput {
            client_id: "987654321-customclient.apps.googleusercontent.com".into(),
            client_secret: "custom-client-secret-placeholder".into(),
            quota_project_id: Some("my-custom-quota-proj".into()),
        })
        .expect("save custom quota project");
    assert!(updated_auth.using_custom_oauth_client);
    assert_eq!(
        updated_auth.custom_quota_project_id.as_deref(),
        Some("my-custom-quota-proj")
    );

    harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 102,
            title: "CS 102 Custom Quota Project".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("start export B");
    harness.manager.wait_for_idle().await;
    assert_eq!(
        harness.manager.get_export_status().status,
        NotebookExportRunStatus::Completed
    );

    let reqs_b = mock_state.api_requests.lock().unwrap();
    assert!(!reqs_b.is_empty());
    for req in reqs_b.iter() {
        assert_eq!(
            req.user_project_header.as_deref(),
            Some("my-custom-quota-proj"),
            "x-goog-user-project must be sent when custom quota project is configured"
        );
    }
}

// ============================================================================
// 3. HTTP 429 RetryInfo Backoff & Automatic Recovery
// ============================================================================

#[tokio::test]
async fn e2e_429_retry_info_emits_rate_limited_and_recovers() {
    let mock_state = Arc::new(MockGoogleState::default());
    mock_state.remaining_429_uploads.store(1, Ordering::SeqCst);

    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "student.test@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );
    seed_base_course(&harness.db, &harness.vault_root, 103, "CS 103", "OS");
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        103,
        6001,
        "Scheduling.pdf",
        "CS 103/Scheduling.pdf",
        "CPU scheduling algorithms: CFS, lottery scheduling, MLFQ.",
    );

    harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 103,
            title: "CS 103 OS".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("start export");
    harness.manager.wait_for_idle().await;

    let snap = harness.manager.get_export_status();
    assert_eq!(snap.status, NotebookExportRunStatus::Completed);
    assert_eq!(snap.sources_done, 2);

    let rate_limited_events: Vec<_> = harness
        .events
        .progress_events()
        .into_iter()
        .filter(|e| e.status == NotebookExportRunStatus::RateLimited)
        .collect();
    assert!(
        !rate_limited_events.is_empty(),
        "expected RateLimited progress snapshot during 429 RetryInfo backoff"
    );
    assert_eq!(rate_limited_events[0].retry_wait_seconds, Some(1));
    assert_eq!(
        rate_limited_events[0].error_code.as_deref(),
        Some(ERR_CODE_RATE_LIMITED)
    );
}

// ============================================================================
// 4. 403 WORKSPACE_ACCOUNT_NOT_SUPPORTED & 404 Account-Not-Initialized Mapping
// ============================================================================

#[tokio::test]
async fn e2e_403_workspace_and_404_uninitialized_error_mapping() {
    // 4a. During OAuth connect probe: 403 WORKSPACE_ACCOUNT_NOT_SUPPORTED must NOT save account
    let mock_state = Arc::new(MockGoogleState::default());
    *mock_state.probe_failure.lock().unwrap() = MockFailureMode::WorkspaceForbidden;
    *mock_state.userinfo_email.lock().unwrap() = "student@university.edu".into();

    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);

    let err_403 = harness
        .manager
        .connect_google(|auth_url| {
            let parsed = Url::parse(auth_url).unwrap();
            let params: HashMap<String, String> = parsed
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let redirect_uri = params["redirect_uri"].clone();
            let state = params["state"].clone();
            tokio::spawn(async move {
                let _ = reqwest::get(format!("{redirect_uri}/?code=edu-code&state={state}")).await;
            });
            Ok(())
        })
        .await
        .expect_err("workspace account must fail");
    assert_eq!(
        classify_error_code(&err_403).as_deref(),
        Some(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
    );
    assert!(
        !harness.manager.get_auth_status().unwrap().connected,
        "broken workspace account must not be persisted as connected"
    );

    // 4b. During OAuth connect probe: 404 returns NOTEBOOK_ACCOUNT_UNINITIALIZED while saving token
    *mock_state.probe_failure.lock().unwrap() = MockFailureMode::AccountUninitialized404;
    *mock_state.userinfo_email.lock().unwrap() = "brandnew@gmail.com".into();

    let err_404 = harness
        .manager
        .connect_google(|auth_url| {
            let parsed = Url::parse(auth_url).unwrap();
            let params: HashMap<String, String> = parsed
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            let redirect_uri = params["redirect_uri"].clone();
            let state = params["state"].clone();
            tokio::spawn(async move {
                let _ = reqwest::get(format!("{redirect_uri}/?code=new-code&state={state}")).await;
            });
            Ok(())
        })
        .await
        .expect_err("uninitialized account must surface guidance");
    assert_eq!(
        classify_error_code(&err_404).as_deref(),
        Some(ERR_CODE_ACCOUNT_UNINITIALIZED)
    );
    assert!(
        harness.manager.get_auth_status().unwrap().connected,
        "OAuth token should remain persisted so user can visit notebook.google.com and retry"
    );

    // 4c. During start_export POST /v1/notebooks: 403 and 404 map cleanly on finished event
    seed_base_course(&harness.db, &harness.vault_root, 104, "CS 104", "Security");
    *mock_state.create_notebook_failure.lock().unwrap() = MockFailureMode::WorkspaceForbidden;
    harness.events.clear();
    harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 104,
            title: "CS 104 Security".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("spawn export");
    harness.manager.wait_for_idle().await;
    let fin_403 = harness
        .events
        .finished_events()
        .pop()
        .expect("finished 403");
    assert_eq!(fin_403.status, NotebookExportRunStatus::Failed);
    assert_eq!(
        fin_403.error_code.as_deref(),
        Some(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
    );

    *mock_state.create_notebook_failure.lock().unwrap() = MockFailureMode::AccountUninitialized404;
    harness.events.clear();
    harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 104,
            title: "CS 104 Security 404".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("spawn export");
    harness.manager.wait_for_idle().await;
    let fin_404 = harness
        .events
        .finished_events()
        .pop()
        .expect("finished 404");
    assert_eq!(fin_404.status, NotebookExportRunStatus::Failed);
    assert_eq!(
        fin_404.error_code.as_deref(),
        Some(ERR_CODE_ACCOUNT_UNINITIALIZED)
    );
}

// ============================================================================
// 5. 50-Source Escalation (Tier 0 -> Tier 1 -> Tier 2 lopdf Merge + Split-into-2)
// ============================================================================

#[tokio::test]
async fn e2e_50_source_escalation_tier0_tier1_tier2_lopdf_merge_and_split_two() {
    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "student.test@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );

    // --- Tier 0 course: 8 PDFs + 8 pages across 4 modules (well under 50) ---
    seed_base_course(&harness.db, &harness.vault_root, 200, "CS 200", "Small");
    {
        let mut mods = Vec::new();
        let mut items = Vec::new();
        let mut mid_item = 1i64;
        let mut fid = 2000i64;
        for m in 1..=4i64 {
            mods.push(UpsertModule {
                id: 2000 + m,
                course_id: 200,
                name: format!("Week {m}"),
                position: m,
                published: true,
            });
            for k in 1..=2i64 {
                fid += 1;
                mid_item += 1;
                seed_pdf_file(
                    &harness.db,
                    &harness.vault_root,
                    200,
                    fid,
                    &format!("W{m}-L{k}.pdf"),
                    &format!("CS 200/w{m}_l{k}.pdf"),
                    &format!("Tier 0 Week {m} Lecture {k}"),
                );
                items.push(UpsertModuleItem {
                    id: mid_item,
                    module_id: 2000 + m,
                    course_id: 200,
                    title: format!("W{m}-L{k}.pdf"),
                    item_type: "File".into(),
                    position: k,
                    indent: 0,
                    content_id: Some(fid),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                });

                mid_item += 1;
                let slug = format!("w{m}-p{k}");
                seed_page(
                    &harness.db,
                    &harness.vault_root,
                    200,
                    &slug,
                    &format!("Week {m} Notes {k}"),
                    &format!("# Week {m} Notes {k}\nSubstantive study notes for topic {k}.\n"),
                );
                items.push(UpsertModuleItem {
                    id: mid_item,
                    module_id: 2000 + m,
                    course_id: 200,
                    title: format!("Week {m} Notes {k}"),
                    item_type: "Page".into(),
                    position: 10 + k,
                    indent: 0,
                    content_id: None,
                    page_url: Some(slug),
                    external_url: None,
                    linked_resource_id: None,
                });
            }
        }
        harness
            .db
            .replace_course_modules(200, &mods, &items)
            .expect("modules 200");
    }

    let tier0 = harness
        .manager
        .plan_export(&NotebookExportPlanRequest {
            course_id: 200,
            title: None,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
        })
        .expect("plan tier 0");
    assert_eq!(tier0.escalation_tier, 0);
    assert!(!tier0.overflow_choice_required);
    assert!(tier0.planned_source_count <= 50);

    // --- Tier 1 course: 42 PDFs + 15 module digests (57 > 50, fits when pages compact to 1 digest) ---
    seed_base_course(&harness.db, &harness.vault_root, 201, "CS 201", "Medium");
    {
        let mut mods = Vec::new();
        let mut items = Vec::new();
        let mut mid_item = 10_000i64;
        let mut fid = 3000i64;
        for m in 1..=15i64 {
            mods.push(UpsertModule {
                id: 3000 + m,
                course_id: 201,
                name: format!("Module {m:02}"),
                position: m,
                published: true,
            });
            mid_item += 1;
            let slug = format!("mod-{m}-notes");
            seed_page(
                &harness.db,
                &harness.vault_root,
                201,
                &slug,
                &format!("Module {m} Summary"),
                &format!("# Module {m}\nCompactable lecture outline.\n"),
            );
            items.push(UpsertModuleItem {
                id: mid_item,
                module_id: 3000 + m,
                course_id: 201,
                title: format!("Module {m} Summary"),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: None,
                page_url: Some(slug),
                external_url: None,
                linked_resource_id: None,
            });
        }
        for i in 1..=42i64 {
            fid += 1;
            mid_item += 1;
            let mod_idx = ((i - 1) % 15) + 1;
            seed_pdf_file(
                &harness.db,
                &harness.vault_root,
                201,
                fid,
                &format!("Lecture-{i:02}.pdf"),
                &format!("CS 201/lec_{i:02}.pdf"),
                &format!("Tier 1 Lecture {i} content"),
            );
            items.push(UpsertModuleItem {
                id: mid_item,
                module_id: 3000 + mod_idx,
                course_id: 201,
                title: format!("Lecture-{i:02}.pdf"),
                item_type: "File".into(),
                position: 10 + i,
                indent: 0,
                content_id: Some(fid),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            });
        }
        harness
            .db
            .replace_course_modules(201, &mods, &items)
            .expect("modules 201");
    }

    let tier1 = harness
        .manager
        .plan_export(&NotebookExportPlanRequest {
            course_id: 201,
            title: None,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
        })
        .expect("plan tier 1");
    assert_eq!(tier1.escalation_tier, 1);
    assert!(!tier1.overflow_choice_required);
    assert!(tier1.planned_source_count <= 50);

    // --- Tier 2 course: 64 PDFs across 8 modules (8 PDFs per module) on Free 50 cap ---
    seed_base_course(&harness.db, &harness.vault_root, 202, "CS 202", "Heavy");
    {
        let mut mods = Vec::new();
        let mut items = Vec::new();
        let mut mid_item = 20_000i64;
        let mut fid = 4000i64;
        for m in 1..=8i64 {
            mods.push(UpsertModule {
                id: 4000 + m,
                course_id: 202,
                name: format!("Unit {m:02}"),
                position: m,
                published: true,
            });
            for p in 1..=8i64 {
                fid += 1;
                mid_item += 1;
                seed_pdf_file(
                    &harness.db,
                    &harness.vault_root,
                    202,
                    fid,
                    &format!("Unit{m:02}-Slide{p:02}.pdf"),
                    &format!("CS 202/u{m}_s{p}.pdf"),
                    &format!("Heavy course Unit {m} Slide {p} unique marker"),
                );
                items.push(UpsertModuleItem {
                    id: mid_item,
                    module_id: 4000 + m,
                    course_id: 202,
                    title: format!("Unit{m:02}-Slide{p:02}.pdf"),
                    item_type: "File".into(),
                    position: p,
                    indent: 0,
                    content_id: Some(fid),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                });
            }
        }
        harness
            .db
            .replace_course_modules(202, &mods, &items)
            .expect("modules 202");
    }

    let tier2_plan = harness
        .manager
        .plan_export(&NotebookExportPlanRequest {
            course_id: 202,
            title: None,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: Some(NotebookOverflowStrategy::Auto),
        })
        .expect("plan tier 2");
    assert_eq!(tier2_plan.escalation_tier, 2);
    assert!(tier2_plan.overflow_choice_required);
    assert!(tier2_plan.planned_source_count <= 50);
    let split_preview = tier2_plan.split_preview.expect("split preview");
    assert!(split_preview.part1_source_count <= 50);
    assert!(split_preview.part2_source_count <= 50);

    // 5a. Tier 2 MergePdfsByModule end-to-end upload via lopdf + staging cleanup
    mock_state.api_requests.lock().unwrap().clear();
    let merge_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 202,
            title: "CS 202 Heavy Merged".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: Some(NotebookOverflowStrategy::MergePdfsByModule),
            local_target_dir: None,
        })
        .await
        .expect("start tier 2 merge");
    assert_eq!(merge_res.notebook_record_ids.len(), 1);
    harness.manager.wait_for_idle().await;
    assert_eq!(
        harness.manager.get_export_status().status,
        NotebookExportRunStatus::Completed
    );

    // Verify uploaded merged PDFs reload via lopdf and total page count == 64!
    {
        let reqs = mock_state.api_requests.lock().unwrap();
        let uploaded_pdfs: Vec<&RecordedApiRequest> = reqs
            .iter()
            .filter(|r| {
                r.path.contains("/upload/v1/")
                    && r.content_type.as_deref() == Some("application/pdf")
            })
            .collect();
        assert_eq!(
            uploaded_pdfs.len(),
            8,
            "8 modules should produce 8 merged PDFs"
        );
        let mut total_pages = 0usize;
        for pdf_req in uploaded_pdfs {
            let doc = lopdf::Document::load_mem(&pdf_req.body)
                .expect("merged PDF bytes must reload cleanly via lopdf");
            assert_eq!(doc.get_pages().len(), 8);
            total_pages += doc.get_pages().len();
        }
        assert_eq!(total_pages, 64);
    }
    assert_eq!(
        count_staging_dirs(&harness.vault_root),
        0,
        "temporary staging directory must be cleaned up after Tier-2 merge export"
    );

    // 5b. Tier 2 SplitTwoNotebooks end-to-end upload -> 2 remote notebooks, every PDF standalone
    mock_state.api_requests.lock().unwrap().clear();
    let split_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 202,
            title: "CS 202 Heavy Split".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: Some(NotebookOverflowStrategy::SplitTwoNotebooks),
            local_target_dir: None,
        })
        .await
        .expect("start tier 2 split");
    assert_eq!(split_res.notebook_record_ids.len(), 2);
    harness.manager.wait_for_idle().await;

    let split_snap = harness.manager.get_export_status();
    assert_eq!(split_snap.status, NotebookExportRunStatus::Completed);
    assert_eq!(split_snap.web_urls.len(), 2);

    {
        let reqs = mock_state.api_requests.lock().unwrap();
        let created_notebooks: Vec<_> = reqs
            .iter()
            .filter(|r| r.method == "POST" && r.path == "/v1/notebooks")
            .collect();
        assert_eq!(created_notebooks.len(), 2);

        let uploaded_pdfs: Vec<_> = reqs
            .iter()
            .filter(|r| {
                r.path.contains("/upload/v1/")
                    && r.content_type.as_deref() == Some("application/pdf")
            })
            .collect();
        assert_eq!(
            uploaded_pdfs.len(),
            64,
            "Split-into-2 must keep all 64 PDFs standalone across the 2 notebooks"
        );
    }
    let nb1 = harness
        .db
        .get_gemini_notebook(&split_res.notebook_record_ids[0])
        .unwrap()
        .unwrap();
    let nb2 = harness
        .db
        .get_gemini_notebook(&split_res.notebook_record_ids[1])
        .unwrap()
        .unwrap();
    assert!(nb1.source_count <= 50);
    assert!(nb2.source_count <= 50);
    assert_eq!(nb1.status, CourseNotebookStatus::Synced.as_str());
    assert_eq!(nb2.status, CourseNotebookStatus::Synced.as_str());
}

// ============================================================================
// 6. Incremental Append Zero-Duplication (New File + New Module + Q&A Delta + Modified)
// ============================================================================

#[tokio::test]
async fn e2e_incremental_append_zero_duplication_and_modified_handling() {
    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "student.test@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );

    seed_base_course(&harness.db, &harness.vault_root, 300, "CS 300", "Databases");
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        300,
        7001,
        "Lecture 01 - Storage.pdf",
        "CS 300/lec01.pdf",
        "Slotted pages and buffer pools.",
    );
    seed_page(
        &harness.db,
        &harness.vault_root,
        300,
        "m1-notes",
        "Week 1 Notes",
        "# Week 1 Notes\nB+ trees overview.\n",
    );
    harness
        .db
        .replace_course_modules(
            300,
            &[UpsertModule {
                id: 3001,
                course_id: 300,
                name: "Module 1 - Storage".into(),
                position: 1,
                published: true,
            }],
            &[
                UpsertModuleItem {
                    id: 30001,
                    module_id: 3001,
                    course_id: 300,
                    title: "Lecture 01 - Storage.pdf".into(),
                    item_type: "File".into(),
                    position: 1,
                    indent: 0,
                    content_id: Some(7001),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 30002,
                    module_id: 3001,
                    course_id: 300,
                    title: "Week 1 Notes".into(),
                    item_type: "Page".into(),
                    position: 2,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m1-notes".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
            ],
        )
        .unwrap();

    harness
        .db
        .upsert_post(&UpsertPost {
            id: 8001,
            course_id: 300,
            post_type: PostType::Announcement,
            title: "Welcome to CS 300".into(),
            author_name: Some("Prof. Ada Lovelace".into()),
            posted_at: Some("2026-09-01T12:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Welcome! Read Chapter 1 before Friday.".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();

    // Initial full export
    let create_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 300,
            title: "CS 300 Databases".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe {
                include_course_materials: true,
                include_assignments: true,
                class_qa_mode: NotebookClassQaMode::HighSignal,
                include_my_work: false,
                include_code: false,
            },
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("initial export");
    harness.manager.wait_for_idle().await;
    let nb_id = create_res.notebook_record_ids[0].clone();

    // Zero changes -> pendingNew == 0, pendingModified == 0
    let summaries = harness.manager.list_course_notebooks(300).unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].pending_new_count, 0);
    assert_eq!(summaries[0].pending_modified_count, 0);

    let empty_append = harness.manager.plan_append(&nb_id, None, None).unwrap();
    assert!(empty_append.new_sources.is_empty());
    assert!(empty_append.modified_items.is_empty());

    // Now add:
    // (a) 1 new standalone PDF
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        300,
        7002,
        "Lecture 02 - Concurrency.pdf",
        "CS 300/lec02.pdf",
        "Two-phase locking and MVCC.",
    );
    // (b) 1 brand-new Module with 3 Canvas pages
    for k in 1..=3 {
        seed_page(
            &harness.db,
            &harness.vault_root,
            300,
            &format!("m2-page-{k}"),
            &format!("Module 2 Page {k}"),
            &format!("# Module 2 Page {k}\nTransaction isolation level notes {k}.\n"),
        );
    }
    harness
        .db
        .replace_course_modules(
            300,
            &[
                UpsertModule {
                    id: 3001,
                    course_id: 300,
                    name: "Module 1 - Storage".into(),
                    position: 1,
                    published: true,
                },
                UpsertModule {
                    id: 3002,
                    course_id: 300,
                    name: "Module 2 - Transactions".into(),
                    position: 2,
                    published: true,
                },
            ],
            &[
                UpsertModuleItem {
                    id: 30001,
                    module_id: 3001,
                    course_id: 300,
                    title: "Lecture 01 - Storage.pdf".into(),
                    item_type: "File".into(),
                    position: 1,
                    indent: 0,
                    content_id: Some(7001),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 30002,
                    module_id: 3001,
                    course_id: 300,
                    title: "Week 1 Notes".into(),
                    item_type: "Page".into(),
                    position: 2,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m1-notes".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 30003,
                    module_id: 3002,
                    course_id: 300,
                    title: "Lecture 02 - Concurrency.pdf".into(),
                    item_type: "File".into(),
                    position: 1,
                    indent: 0,
                    content_id: Some(7002),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 30004,
                    module_id: 3002,
                    course_id: 300,
                    title: "Module 2 Page 1".into(),
                    item_type: "Page".into(),
                    position: 2,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m2-page-1".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 30005,
                    module_id: 3002,
                    course_id: 300,
                    title: "Module 2 Page 2".into(),
                    item_type: "Page".into(),
                    position: 3,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m2-page-2".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 30006,
                    module_id: 3002,
                    course_id: 300,
                    title: "Module 2 Page 3".into(),
                    item_type: "Page".into(),
                    position: 4,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m2-page-3".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
            ],
        )
        .unwrap();

    // (c) 2 new high-signal Q&A posts (1 announcement + 1 instructor-answered discussion)
    harness
        .db
        .upsert_post(&UpsertPost {
            id: 8002,
            course_id: 300,
            post_type: PostType::Announcement,
            title: "Midterm Practice Exam Posted".into(),
            author_name: Some("Prof. Ada Lovelace".into()),
            posted_at: Some("2026-10-01T12:00:00Z".into()),
            html_url: None,
            body_markdown: Some("Practice exam solutions are now available.".into()),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 0,
        })
        .unwrap();
    harness
        .db
        .upsert_post(&UpsertPost {
            id: 8003,
            course_id: 300,
            post_type: PostType::Discussion,
            title: "Question about Serializable Snapshot Isolation".into(),
            author_name: Some("Student Bob".into()),
            posted_at: Some("2026-10-02T14:00:00Z".into()),
            html_url: None,
            body_markdown: Some(
                "How does SSI detect dangerous rw-antidependency cycles in PostgreSQL?".into(),
            ),
            local_md_path: None,
            snapshot_path: None,
            reply_count: 1,
        })
        .unwrap();
    harness
        .db
        .replace_post_replies(
            8003,
            &[UpsertPostReply {
                id: 9001,
                post_id: 8003,
                parent_reply_id: None,
                author_name: Some("Prof. Ada Lovelace".into()),
                created_at: Some("2026-10-02T15:00:00Z".into()),
                message_md:
                    "SSI tracks SIREAD predicate locks to identify consecutive rw-antidependencies."
                        .into(),
            }],
        )
        .unwrap();

    // (d) Modify existing Syllabus.md
    atomic_write_str(
        &harness.vault_root.join("CS 300/Syllabus.md"),
        "# CS 300 Databases Syllabus (Revised)\n\nOffice hours updated to Tue/Thu 3-5 PM.\n",
    )
    .unwrap();

    let append_plan = harness
        .manager
        .plan_append(&nb_id, None, None)
        .expect("plan append");
    // Expect exactly 3 new sources:
    // 1. Lecture 02 - Concurrency.pdf (standalone)
    // 2. Module 02 - Module 2 - Transactions (Pages & Notes).md (3 pages)
    // 3. Dated Q&A update digest (2 posts, zero duplication of post 8001!)
    assert_eq!(
        append_plan.new_sources.len(),
        3,
        "expected 3 new sources, got: {:?}",
        append_plan
            .new_sources
            .iter()
            .map(|s| &s.display_name)
            .collect::<Vec<_>>()
    );
    assert!(append_plan
        .new_sources
        .iter()
        .any(|s| s.display_name == "Lecture 02 - Concurrency.pdf"));
    assert!(append_plan
        .new_sources
        .iter()
        .any(|s| s.display_name.contains("Module 2") && s.constituent_count == 3));
    assert!(append_plan
        .new_sources
        .iter()
        .any(|s| s.display_name.contains("Update") && s.constituent_count == 2));

    // Zero previously exported item keys may reappear in new_sources!
    for src in &append_plan.new_sources {
        assert!(!src.constituent_item_keys.contains(&"file:7001".to_string()));
        assert!(!src
            .constituent_item_keys
            .contains(&"page:300:m1-notes".to_string()));
        assert!(!src.constituent_item_keys.contains(&"post:8001".to_string()));
        assert!(!src
            .constituent_item_keys
            .contains(&"syllabus:300".to_string()));
    }

    // Modified syllabus surfaced explicitly for opt-in
    assert_eq!(append_plan.modified_items.len(), 1);
    assert_eq!(append_plan.modified_items[0].item_key, "syllabus:300");
    assert!(append_plan.modified_items[0]
        .suggested_append_name
        .contains("Updated"));

    // Execute Append including the modified syllabus
    mock_state.api_requests.lock().unwrap().clear();
    harness
        .manager
        .start_append(NotebookAppendStartRequest {
            notebook_record_id: nb_id.clone(),
            include_modified_item_keys: Some(vec!["syllabus:300".into()]),
            scope_override: None,
            recipe_override: None,
            delivery_mode_override: None,
            local_target_dir: None,
        })
        .await
        .expect("start append");
    harness.manager.wait_for_idle().await;
    assert_eq!(
        harness.manager.get_export_status().status,
        NotebookExportRunStatus::Completed
    );

    // Must NOT create a new notebook; must upload exactly 4 sources to existing remote notebook
    {
        let reqs = mock_state.api_requests.lock().unwrap();
        assert!(
            !reqs
                .iter()
                .any(|r| r.method == "POST" && r.path == "/v1/notebooks"),
            "append must target the existing remote notebook, never create a new one"
        );
        let source_uploads: Vec<_> = reqs
            .iter()
            .filter(|r| {
                r.method == "POST"
                    && (r.path == "/v1/notebooks/nb-mock-uuid-1/sources"
                        || r.path == "/upload/v1/notebooks/nb-mock-uuid-1/sources:upload")
            })
            .collect();
        assert_eq!(source_uploads.len(), 4);
    }

    // Re-checking delta after append -> 0 new, 0 modified
    let after = harness.manager.plan_append(&nb_id, None, None).unwrap();
    assert!(after.new_sources.is_empty());
    assert!(after.modified_items.is_empty());
}

// ============================================================================
// 7. Local Notebook Pack Atomic Export & Path-Traversal Protection
// ============================================================================

#[tokio::test]
async fn e2e_local_notebook_pack_atomic_export_and_path_traversal_protection() {
    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;

    seed_base_course(&harness.db, &harness.vault_root, 400, "CS 400", "Compilers");
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        400,
        8001,
        "SSA Form.pdf",
        "CS 400/ssa.pdf",
        "Static single assignment form and dominance frontiers.",
    );
    seed_youtube_link(
        &harness.db,
        400,
        "https://youtu.be/abc123XYZ00",
        "LLVM IR Crash Course",
    );

    // 7a. Path traversal in custom target dir MUST be rejected
    let traversal_err = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 400,
            title: "CS 400 Traversal Attempt".into(),
            delivery_mode: NotebookDeliveryMode::LocalPack,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: Some(
                harness
                    .vault_root
                    .join("../escaped-pack")
                    .to_string_lossy()
                    .to_string(),
            ),
        })
        .await
        .expect_err("path traversal must be rejected");
    assert!(
        traversal_err
            .to_string()
            .to_lowercase()
            .contains("traversal")
            || traversal_err.to_string().contains(".."),
        "unexpected error: {traversal_err}"
    );

    // 7b. Valid Local Pack export produces flat directory + README-UPLOAD.txt + YouTube links
    let res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 400,
            title: "CS 400 Compilers".into(),
            delivery_mode: NotebookDeliveryMode::LocalPack,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("local pack export");
    assert_eq!(res.delivery_mode, NotebookDeliveryMode::LocalPack);
    assert_eq!(res.notebook_record_ids.len(), 1);

    let snap = harness.manager.get_export_status();
    assert_eq!(snap.status, NotebookExportRunStatus::Completed);
    assert_eq!(snap.local_pack_paths.len(), 1);

    let pack_dir = Path::new(&snap.local_pack_paths[0]);
    assert!(pack_dir.is_dir());
    assert!(pack_dir.join("README-UPLOAD.txt").is_file());
    assert!(pack_dir.join("YouTube & Web Links.md").is_file());

    // Flat directory invariant: zero subdirectories and every file readable/valid
    let mut file_count = 0usize;
    let mut found_pdf = false;
    for entry in fs::read_dir(pack_dir).unwrap() {
        let entry = entry.unwrap();
        assert!(
            entry.file_type().unwrap().is_file(),
            "Local pack must be strictly flat, found non-file: {:?}",
            entry.path()
        );
        file_count += 1;
        if entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            let doc = lopdf::Document::load(entry.path()).expect("valid PDF in local pack");
            assert_eq!(doc.get_pages().len(), 1);
            found_pdf = true;
        }
    }
    assert!(found_pdf);
    assert!(file_count <= 51); // <= 50 sources + README-UPLOAD.txt

    let readme = fs::read_to_string(pack_dir.join("README-UPLOAD.txt")).unwrap();
    assert!(readme.contains("https://www.youtube.com/watch?v=abc123XYZ00"));

    let nb_rec = harness
        .db
        .get_gemini_notebook(&res.notebook_record_ids[0])
        .unwrap()
        .expect("local pack db row");
    assert_eq!(nb_rec.delivery_mode, NotebookDeliveryMode::LocalPack);
    assert_eq!(nb_rec.status, CourseNotebookStatus::Synced.as_str());
    assert!(
        mock_state.api_requests.lock().unwrap().is_empty(),
        "Local pack must make zero remote API calls"
    );
}

// ============================================================================
// 8. Mid-Upload Cancellation Preserves Checkpoint & Cleans Up Staging Dir
// ============================================================================

#[tokio::test]
async fn e2e_mid_upload_cancellation_preserves_checkpoint_and_cleans_staging() {
    let mock_state = Arc::new(MockGoogleState::default());
    // Pause right after 2 source uploads succeed so cancellation is 100% deterministic
    *mock_state.pause_after_uploads.lock().unwrap() = Some(2);

    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "student.test@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );

    seed_base_course(&harness.db, &harness.vault_root, 500, "CS 500", "Networks");
    for i in 1..=4i64 {
        seed_pdf_file(
            &harness.db,
            &harness.vault_root,
            500,
            9000 + i,
            &format!("Lecture {i:02}.pdf"),
            &format!("CS 500/lec{i:02}.pdf"),
            &format!("Networking Lecture {i} packet switching and TCP congestion control."),
        );
    }

    // Total sources = 5 (Syllabus.md + 4 PDFs)
    let start_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id: 500,
            title: "CS 500 Networks".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("start cancellable export");
    let nb_id = start_res.notebook_record_ids[0].clone();

    // Wait until exactly 2 sources have uploaded and source #3 is paused in the mock server
    tokio::time::timeout(
        Duration::from_secs(5),
        mock_state.pause_reached_notify.notified(),
    )
    .await
    .expect("mock server reached pause after 2 uploads");

    // Trigger cooperative cancellation and release mock handler
    harness
        .manager
        .cancel_export()
        .await
        .expect("cancel export");
    mock_state.release_pause_notify.notify_waiters();

    harness.manager.wait_for_idle().await;

    let snap = harness.manager.get_export_status();
    assert_eq!(snap.status, NotebookExportRunStatus::Cancelled);
    assert_eq!(snap.sources_done, 2);

    // Checkpoint preserved: exactly 2 uploaded items saved in gemini_notebook_items
    let saved_items = harness.db.list_gemini_notebook_items(&nb_id).unwrap();
    assert_eq!(
        saved_items.len(),
        2,
        "2 already-uploaded items must remain checkpointed after cancel"
    );

    // Staging directory cleaned up
    assert_eq!(count_staging_dirs(&harness.vault_root), 0);

    // Subsequent plan_append queues ONLY the remaining 3 items (zero re-upload of first 2!)
    let resume_plan = harness
        .manager
        .plan_append(&nb_id, None, None)
        .expect("plan resume");
    assert_eq!(
        resume_plan.new_sources.len(),
        3,
        "subsequent plan_append must queue only the remaining 3 items"
    );
    let saved_keys: std::collections::HashSet<String> = saved_items
        .iter()
        .map(|i| format!("{}:{}", i.item_kind, i.item_id))
        .collect();
    for src in &resume_plan.new_sources {
        for key in &src.constituent_item_keys {
            assert!(
                !saved_keys.contains(key),
                "already-checkpointed item {key} must not be duplicated in resume append plan"
            );
        }
    }
}

#[tokio::test]
async fn concurrent_plan_export_burst_never_exhausts_db_pool_and_stays_fast() {
    use locker_lib::commands::notebook_cmds::notebook_plan_export_inner;
    use locker_lib::models::NotebookScopeKind;
    use std::time::Instant;

    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(mock_state).await;

    // Seed a realistic heavy course (BUSN 43100 · AI Essentials):
    // 8 modules * 7 PDFs = 56 valid PDFs + corrupted PDF + scanned PDF + pages + posts + disabled MyWork/Code files
    seed_base_course(
        &harness.db,
        &harness.vault_root,
        43100,
        "BUSN 43100",
        "AI Essentials",
    );

    let mut mods = Vec::new();
    let mut mod_items = Vec::new();
    let mut file_id = 43_000i64;
    let mut mi_id = 90_000i64;

    for m in 1..=8i64 {
        mods.push(UpsertModule {
            id: m,
            course_id: 43100,
            name: format!("Week {m}"),
            position: m,
            published: true,
        });

        for p in 1..=7i64 {
            file_id += 1;
            mi_id += 1;
            seed_pdf_file(
                &harness.db,
                &harness.vault_root,
                43100,
                file_id,
                &format!("Week {m} Reading {p}.pdf"),
                &format!("BUSN 43100/w{m}_r{p}.pdf"),
                &format!(
                    "BUSN 43100 Week {m} Reading {p}: Enterprise AI adoption, LLM evaluation frameworks, and transformer scaling laws."
                ),
            );
            mod_items.push(UpsertModuleItem {
                id: mi_id,
                module_id: m,
                course_id: 43100,
                title: format!("Week {m} Reading {p}.pdf"),
                item_type: "File".into(),
                position: p,
                indent: 0,
                content_id: Some(file_id),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            });
        }

        mi_id += 1;
        let slug = format!("week-{m}-overview");
        seed_page(
            &harness.db,
            &harness.vault_root,
            43100,
            &slug,
            &format!("Week {m} Overview"),
            &format!("# Week {m}\nCore AI concepts and case studies for week {m}."),
        );
        mod_items.push(UpsertModuleItem {
            id: mi_id,
            module_id: m,
            course_id: 43100,
            title: format!("Week {m} Overview"),
            item_type: "Page".into(),
            position: 8,
            indent: 0,
            content_id: None,
            page_url: Some(slug),
            external_url: None,
            linked_resource_id: None,
        });
    }

    // Add a corrupted PDF in Week 1 to verify panic-free skipping
    file_id += 1;
    mi_id += 1;
    let corrupt_rel = "BUSN 43100/corrupt_slides.pdf";
    atomic_write_bytes(
        &harness.vault_root.join(corrupt_rel),
        b"%PDF-1.7 broken binary stream \x00\xff\xfe",
    )
    .unwrap();
    harness
        .db
        .upsert_file(&UpsertFile {
            id: file_id,
            course_id: 43100,
            folder_path: None,
            display_name: "Corrupt Slides.pdf".into(),
            filename: "corrupt_slides.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 36,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "module".into(),
            local_path: Some(corrupt_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();
    mod_items.push(UpsertModuleItem {
        id: mi_id,
        module_id: 1,
        course_id: 43100,
        title: "Corrupt Slides.pdf".into(),
        item_type: "File".into(),
        position: 9,
        indent: 0,
        content_id: Some(file_id),
        page_url: None,
        external_url: None,
        linked_resource_id: None,
    });

    // Add a code file (disabled in default recipe, still counted in `bucket_counts`)
    file_id += 1;
    mi_id += 1;
    let py_rel = "BUSN 43100/demo.py";
    atomic_write_str(&harness.vault_root.join(py_rel), "print('hello ai')\n").unwrap();
    harness
        .db
        .upsert_file(&UpsertFile {
            id: file_id,
            course_id: 43100,
            folder_path: None,
            display_name: "demo.py".into(),
            filename: "demo.py".into(),
            content_type: "text/x-python".into(),
            size_bytes: 18,
            source_url: None,
            canvas_updated_at: None,
            discovered_via: "module".into(),
            local_path: Some(py_rel.into()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        })
        .unwrap();
    mod_items.push(UpsertModuleItem {
        id: mi_id,
        module_id: 1,
        course_id: 43100,
        title: "demo.py".into(),
        item_type: "File".into(),
        position: 10,
        indent: 0,
        content_id: Some(file_id),
        page_url: None,
        external_url: None,
        linked_resource_id: None,
    });

    harness
        .db
        .replace_course_modules(43100, &mods, &mod_items)
        .unwrap();

    let manager = Arc::new(harness.manager);
    let db_ref = harness.db.clone();

    // Fire 24 concurrent `notebook_plan_export_inner` calls (3x the old pool size!)
    // alongside concurrent SQLite reads to simulate rapid modal interactions.
    let burst_started = Instant::now();
    let mut plan_futs = Vec::with_capacity(24);
    for i in 0..24usize {
        let mgr = Arc::clone(&manager);
        let scope = if i % 3 == 0 {
            NotebookScopeSelection::default()
        } else if i % 3 == 1 {
            NotebookScopeSelection {
                kind: NotebookScopeKind::Modules,
                module_ids: Some((1..=8).collect()),
                included_item_keys: None,
                excluded_item_keys: None,
            }
        } else {
            NotebookScopeSelection {
                kind: NotebookScopeKind::Modules,
                module_ids: Some(vec![1, 2]),
                included_item_keys: None,
                excluded_item_keys: None,
            }
        };
        let tier = if i % 2 == 0 {
            GeminiPlanTier::Plus
        } else {
            GeminiPlanTier::Free
        };
        plan_futs.push(notebook_plan_export_inner(
            mgr,
            NotebookExportPlanRequest {
                course_id: 43100,
                title: None,
                scope,
                recipe: NotebookContentRecipe::default(),
                plan_tier: Some(tier),
                overflow_strategy: None,
            },
        ));
    }

    let db_fut = tokio::task::spawn_blocking(move || {
        for _ in 0..16 {
            let courses = db_ref.list_courses().expect("concurrent list_courses");
            assert!(!courses.is_empty());
        }
    });

    let (results, db_res) = tokio::join!(futures::future::join_all(plan_futs), db_fut);
    db_res.expect("concurrent db task did not panic");

    for (idx, res) in results.into_iter().enumerate() {
        let plan = res.unwrap_or_else(|e| panic!("concurrent plan #{idx} failed: {e:?}"));
        assert!(plan.planned_source_count > 0);
        if idx % 3 == 2 {
            // Modules 1 & 2 only: 14 valid PDFs + 2 module digests = 16 sources, 1 code file counted
            assert_eq!(plan.bucket_counts.course_materials_files, 14);
            assert_eq!(plan.bucket_counts.code_files_count, 1);
            assert_eq!(plan.planned_source_count, 16);
        } else {
            // All 8 modules: 56 valid PDFs, 1 corrupted PDF honestly skipped
            assert_eq!(plan.bucket_counts.course_materials_files, 56);
            assert_eq!(plan.bucket_counts.code_files_count, 1);
            assert!(plan
                .skipped_items
                .iter()
                .any(|s| s.title == "Corrupt Slides.pdf"));
        }
    }

    assert!(
        burst_started.elapsed().as_millis() < 3_000,
        "24 concurrent plan_export calls took too long: {:?}",
        burst_started.elapsed()
    );

    // Warm single interactive toggle (`By module` subset) must stay well under 300ms
    let warm_started = Instant::now();
    let warm_plan = notebook_plan_export_inner(
        Arc::clone(&manager),
        NotebookExportPlanRequest {
            course_id: 43100,
            title: None,
            scope: NotebookScopeSelection {
                kind: NotebookScopeKind::Modules,
                module_ids: Some(vec![7, 8]),
                included_item_keys: None,
                excluded_item_keys: None,
            },
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Plus),
            overflow_strategy: None,
        },
    )
    .await
    .expect("warm plan_export");
    assert_eq!(warm_plan.planned_source_count, 16);
    assert!(
        warm_started.elapsed().as_millis() < 300,
        "warm plan_export exceeded 300ms budget: {:?}",
        warm_started.elapsed()
    );
}

// ============================================================================
// Live End-to-End Smoke Test (Opt-In against live notebook.googleapis.com/v1)
// ============================================================================
//
// Run explicitly with:
//   LOCKER_GOOGLE_OAUTH_CLIENT_ID=... \
//   LOCKER_GOOGLE_OAUTH_CLIENT_SECRET=... \
//   cargo test --test gemini_notebook_tests live_smoke_test_gemini_notebook_end_to_end -- --ignored --nocapture
//
// Optional: set `LOCKER_LIVE_SAVE_DEV_CRED_DIR` (e.g. `~/Library/Application Support/io.github.dedding5351.locker`)
// to also persist the custom OAuth client config and refreshed `StoredCredential::GoogleOAuth`
// into Locker's local dev encrypted credential store (`credentials.dev.enc`).
// Set `LOCKER_LIVE_REUSE_DEV_TOKEN=1` alongside `LOCKER_LIVE_SAVE_DEV_CRED_DIR` to reuse an
// existing `StoredCredential::GoogleOAuth` from `credentials.dev.enc` without repeating browser OAuth.

#[cfg(debug_assertions)]
const LIVE_SMOKE_DEV_TOKEN_ACCOUNT_ID: &str = "live_smoke_default";

fn expand_tilde_path(raw: &str) -> std::path::PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return std::path::PathBuf::from(home).join(rest);
        }
    }
    std::path::PathBuf::from(raw)
}

#[cfg(debug_assertions)]
fn env_flag_enabled(var: &str) -> bool {
    std::env::var(var)
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

fn format_locker_error(err: &locker_lib::error::LockerError) -> String {
    let payload = err.to_payload();
    match payload.details {
        Some(details) => format!(
            "{:?}: {} (error_details: {})",
            payload.code, payload.message, details
        ),
        None => format!("{:?}: {}", payload.code, payload.message),
    }
}

fn format_finished_failure(
    phase: &str,
    finished: &locker_lib::models::NotebookExportFinishedEvent,
    db: &Database,
    notebook_record_id: &str,
) -> String {
    let web_url = finished.web_urls.first().cloned().or_else(|| {
        db.get_gemini_notebook(notebook_record_id)
            .ok()
            .flatten()
            .and_then(|rec| rec.web_url)
    });
    if let Some(ref url) = web_url {
        println!("LIVE_NOTEBOOK_URL={url}");
    }
    let failed_list = if finished.failed_sources.is_empty() {
        "none".to_string()
    } else {
        finished
            .failed_sources
            .iter()
            .map(|src| format!("  - {}: {}", src.display_name, src.reason))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "{phase} failed:\n  status: {:?}\n  web_url: {}\n  error_code: {:?}\n  error_details/message: {:?}\n  uploaded: {}, failed: {}\n  failed_sources:\n{}",
        finished.status,
        web_url.as_deref().unwrap_or("<none>"),
        finished.error_code,
        finished.error_message,
        finished.sources_uploaded,
        finished.sources_failed,
        failed_list
    )
}

#[cfg(debug_assertions)]
fn load_google_oauth_from_dev_store(
    dev_cred_path: &Path,
    dev_key_path: &Path,
    dev_store: &locker_lib::auth::keychain::EncryptedCredentialStore,
) -> Option<StoredCredential> {
    if let Some(email) = std::env::var("LOCKER_LIVE_GOOGLE_EMAIL")
        .ok()
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty())
    {
        let account_id = gemini_account_id_for_email(&email);
        if let Ok(Some(cred @ StoredCredential::GoogleOAuth { .. })) =
            dev_store.load_platform(GEMINI_NOTEBOOK_PLATFORM, &account_id)
        {
            return Some(cred);
        }
    }

    if let Ok(Some(cred @ StoredCredential::GoogleOAuth { .. })) =
        dev_store.load_platform(GEMINI_NOTEBOOK_PLATFORM, LIVE_SMOKE_DEV_TOKEN_ACCOUNT_ID)
    {
        return Some(cred);
    }

    scan_dev_enc_for_google_oauth(dev_cred_path, dev_key_path)
}

/// Scans an existing local `credentials.dev.enc` file for any stored `StoredCredential::GoogleOAuth`
/// entry (for example, one saved by a previous dev run under a hashed `gemini_<sha256>` key).
#[cfg(debug_assertions)]
fn scan_dev_enc_for_google_oauth(
    dev_cred_path: &Path,
    dev_key_path: &Path,
) -> Option<StoredCredential> {
    use std::collections::BTreeMap;

    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct DevVaultPayload {
        version: u8,
        entries: BTreeMap<String, StoredCredential>,
    }

    const ENVELOPE_HEADER: &[u8; 5] = b"LCKR\x01";
    const NONCE_LEN: usize = 24;

    let key_hex = fs::read_to_string(dev_key_path).ok()?;
    let key_bytes = hex::decode(key_hex.trim()).ok()?;
    if key_bytes.len() != 32 {
        return None;
    }

    let envelope = fs::read(dev_cred_path).ok()?;
    if envelope.len() < ENVELOPE_HEADER.len() + NONCE_LEN + 16
        || &envelope[..ENVELOPE_HEADER.len()] != ENVELOPE_HEADER
    {
        return None;
    }

    let nonce =
        XNonce::from_slice(&envelope[ENVELOPE_HEADER.len()..ENVELOPE_HEADER.len() + NONCE_LEN]);
    let ciphertext = &envelope[ENVELOPE_HEADER.len() + NONCE_LEN..];
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    let plaintext = cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: ENVELOPE_HEADER,
            },
        )
        .ok()?;
    let payload: DevVaultPayload = serde_json::from_slice(&plaintext).ok()?;
    if payload.version != 1 {
        return None;
    }

    payload
        .entries
        .into_values()
        .find(|cred| matches!(cred, StoredCredential::GoogleOAuth { email, .. } if !email.trim().is_empty()))
}

#[cfg(debug_assertions)]
fn persist_google_oauth_to_dev_store(
    dev_dir: &Path,
    cred_store: &dyn CredentialStore,
    email: &str,
) {
    use locker_lib::auth::keychain::{
        EncryptedCredentialStore, DEV_ENCRYPTED_CREDENTIALS_FILENAME, DEV_MASTER_KEY_FILENAME,
    };

    let normalized = email.trim().to_ascii_lowercase();
    let account_id = gemini_account_id_for_email(&normalized);
    let Ok(Some(oauth_cred @ StoredCredential::GoogleOAuth { .. })) =
        cred_store.load_platform(GEMINI_NOTEBOOK_PLATFORM, &account_id)
    else {
        return;
    };

    let dev_cred_path = dev_dir.join(DEV_ENCRYPTED_CREDENTIALS_FILENAME);
    let dev_key_path = dev_dir.join(DEV_MASTER_KEY_FILENAME);
    let dev_store = EncryptedCredentialStore::new_dev_file(dev_cred_path.clone(), dev_key_path);
    dev_store
        .save_platform(GEMINI_NOTEBOOK_PLATFORM, &account_id, &oauth_cred)
        .expect(
            "save StoredCredential::GoogleOAuth by account_id into dev EncryptedCredentialStore",
        );
    dev_store
        .save_platform(
            GEMINI_NOTEBOOK_PLATFORM,
            LIVE_SMOKE_DEV_TOKEN_ACCOUNT_ID,
            &oauth_cred,
        )
        .expect("save StoredCredential::GoogleOAuth alias into dev EncryptedCredentialStore");
    println!(
        "Saved Google OAuth token for {normalized} to dev credential store: {}",
        dev_cred_path.display()
    );
}

#[cfg(debug_assertions)]
#[test]
fn dev_store_google_oauth_token_persistence_and_reuse_round_trip() {
    use locker_lib::auth::keychain::{
        EncryptedCredentialStore, DEV_ENCRYPTED_CREDENTIALS_FILENAME, DEV_MASTER_KEY_FILENAME,
    };

    let dir = TempDir::new().expect("temp dev dir");
    let dev_cred_path = dir.path().join(DEV_ENCRYPTED_CREDENTIALS_FILENAME);
    let dev_key_path = dir.path().join(DEV_MASTER_KEY_FILENAME);

    let mem_store = MemoryCredentialStore::default();
    let email = "Reuse.Test@Gmail.com";
    let normalized = email.to_ascii_lowercase();
    let acct_id = gemini_account_id_for_email(&normalized);
    let sample_cred = StoredCredential::GoogleOAuth {
        access_token: "test-access-token".into(),
        refresh_token: "test-refresh-token".into(),
        expires_at: Some((Utc::now() + chrono::Duration::seconds(3600)).to_rfc3339()),
        scopes: vec!["https://www.googleapis.com/auth/notebook".into()],
        email: normalized.clone(),
    };
    mem_store
        .save_platform(GEMINI_NOTEBOOK_PLATFORM, &acct_id, &sample_cred)
        .unwrap();

    // Persist into credentials.dev.enc and verify both direct alias lookup and full-vault scan.
    persist_google_oauth_to_dev_store(dir.path(), &mem_store, email);

    let dev_store =
        EncryptedCredentialStore::new_dev_file(dev_cred_path.clone(), dev_key_path.clone());
    let loaded = load_google_oauth_from_dev_store(&dev_cred_path, &dev_key_path, &dev_store)
        .expect("should load saved GoogleOAuth from dev store");
    assert_eq!(loaded, sample_cred);

    // Also verify scan fallback finds a token stored ONLY under its hashed account_id key.
    dev_store
        .delete_platform(GEMINI_NOTEBOOK_PLATFORM, LIVE_SMOKE_DEV_TOKEN_ACCOUNT_ID)
        .unwrap();
    let scanned = load_google_oauth_from_dev_store(&dev_cred_path, &dev_key_path, &dev_store)
        .expect("fallback scan should find hashed GoogleOAuth entry");
    assert_eq!(scanned, sample_cred);
}

// ============================================================================
// Offline E2E: Remote Notebook Rename (200 OK & 405 Graceful Fallback)
// ============================================================================

#[tokio::test]
async fn remote_notebook_rename_200_ok_and_405_fallback_e2e() {
    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "rename-e2e@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );

    let course_id = 501i64;
    seed_base_course(
        &harness.db,
        &harness.vault_root,
        course_id,
        "CS 501",
        "Compilers",
    );
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        course_id,
        50101,
        "Lecture 01 - Lexing.pdf",
        "CS 501/lec01.pdf",
        "Finite automata and regular expressions.",
    );

    let start_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id,
            title: "CS 501 · Initial Title".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: NotebookScopeSelection::default(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("initial export");
    let nb_id = start_res.notebook_record_ids[0].clone();
    harness.manager.wait_for_idle().await;

    // 1. Remote rename with 200 OK -> remote_updated == true, PATCH sent with updateMask=displayName & zero x-goog-user-project
    mock_state.api_requests.lock().unwrap().clear();
    let renamed = harness
        .manager
        .rename_course_notebook(&nb_id, "  CS 501 · Midterm Compilers  ")
        .await
        .expect("200 OK rename");
    assert!(renamed.remote_updated);
    assert_eq!(renamed.notebook.title, "CS 501 · Midterm Compilers");

    let db_after_ok = harness.db.get_gemini_notebook(&nb_id).unwrap().unwrap();
    assert_eq!(db_after_ok.title, "CS 501 · Midterm Compilers");

    let patch_reqs: Vec<RecordedApiRequest> = mock_state
        .api_requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "PATCH")
        .cloned()
        .collect();
    assert_eq!(patch_reqs.len(), 1);
    assert!(patch_reqs[0].path.ends_with("?updateMask=displayName"));
    assert_eq!(patch_reqs[0].user_project_header, None);
    let patch_body: Value = serde_json::from_slice(&patch_reqs[0].body).unwrap();
    assert_eq!(patch_body["displayName"], "CS 501 · Midterm Compilers");

    // 2. Remote rename when API returns 405 Method Not Allowed -> remote_updated == false, SQLite still updated
    *mock_state.patch_notebook_status.lock().unwrap() = StatusCode::METHOD_NOT_ALLOWED;
    let fallback = harness
        .manager
        .rename_course_notebook(&nb_id, "CS 501 · Local Fallback Name")
        .await
        .expect("405 fallback rename must not fail");
    assert!(!fallback.remote_updated);
    assert_eq!(fallback.notebook.title, "CS 501 · Local Fallback Name");

    let db_after_405 = harness.db.get_gemini_notebook(&nb_id).unwrap().unwrap();
    assert_eq!(db_after_405.title, "CS 501 · Local Fallback Name");

    // 3. Empty title rejected
    assert!(harness
        .manager
        .rename_course_notebook(&nb_id, "   ")
        .await
        .is_err());
}

// ============================================================================
// Offline E2E: Scope Expansion ("Add sources…") Zero Duplication & Future Delta
// ============================================================================

#[tokio::test]
async fn scope_expansion_add_sources_zero_duplication_and_future_delta_e2e() {
    use std::collections::HashSet;

    let mock_state = Arc::new(MockGoogleState::default());
    let harness = TestHarness::new(Arc::clone(&mock_state)).await;
    harness.configure_oauth_client(None);
    harness.seed_connected_google_account(
        "expand-e2e@gmail.com",
        "fresh-access-token-1",
        "refresh-token-1",
        3600,
    );

    let course_id = 502i64;
    let mod1_id = 5021i64;
    let mod2_id = 5022i64;
    seed_base_course(
        &harness.db,
        &harness.vault_root,
        course_id,
        "CS 502",
        "Operating Systems",
    );
    seed_page(
        &harness.db,
        &harness.vault_root,
        course_id,
        "m1-processes",
        "Module 1 Processes",
        "# Module 1 Processes\n\nScheduling, context switches, and syscalls.\n",
    );
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        course_id,
        50201,
        "Lecture 01 - Processes.pdf",
        "CS 502/m1_lec01.pdf",
        "OS Module 1 Lecture 1: Processes and Threads.",
    );
    seed_page(
        &harness.db,
        &harness.vault_root,
        course_id,
        "m2-memory",
        "Module 2 Virtual Memory",
        "# Module 2 Virtual Memory\n\nPage tables, TLBs, and copy-on-write.\n",
    );
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        course_id,
        50202,
        "Lecture 02 - Virtual Memory.pdf",
        "CS 502/m2_lec02.pdf",
        "OS Module 2 Lecture 2: Virtual Memory and Paging.",
    );

    harness
        .db
        .replace_course_modules(
            course_id,
            &[
                UpsertModule {
                    id: mod1_id,
                    course_id,
                    name: "Module 1 - Processes".into(),
                    position: 1,
                    published: true,
                },
                UpsertModule {
                    id: mod2_id,
                    course_id,
                    name: "Module 2 - Virtual Memory".into(),
                    position: 2,
                    published: true,
                },
            ],
            &[
                UpsertModuleItem {
                    id: 50211,
                    module_id: mod1_id,
                    course_id,
                    title: "Module 1 Processes".into(),
                    item_type: "Page".into(),
                    position: 1,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m1-processes".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 50212,
                    module_id: mod1_id,
                    course_id,
                    title: "Lecture 01 - Processes.pdf".into(),
                    item_type: "File".into(),
                    position: 2,
                    indent: 0,
                    content_id: Some(50201),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 50221,
                    module_id: mod2_id,
                    course_id,
                    title: "Module 2 Virtual Memory".into(),
                    item_type: "Page".into(),
                    position: 1,
                    indent: 0,
                    content_id: None,
                    page_url: Some("m2-memory".into()),
                    external_url: None,
                    linked_resource_id: None,
                },
                UpsertModuleItem {
                    id: 50222,
                    module_id: mod2_id,
                    course_id,
                    title: "Lecture 02 - Virtual Memory.pdf".into(),
                    item_type: "File".into(),
                    position: 2,
                    indent: 0,
                    content_id: Some(50202),
                    page_url: None,
                    external_url: None,
                    linked_resource_id: None,
                },
            ],
        )
        .expect("seed 2 modules");

    // 1. Create notebook scoped to Module 1 ONLY
    let mod1_scope = NotebookScopeSelection {
        kind: NotebookScopeKind::Modules,
        module_ids: Some(vec![mod1_id]),
        included_item_keys: None,
        excluded_item_keys: None,
    };
    let start_res = harness
        .manager
        .start_export(NotebookExportStartRequest {
            course_id,
            title: "CS 502 · Module 1".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: mod1_scope.clone(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .expect("create Module 1 notebook");
    let nb_id = start_res.notebook_record_ids[0].clone();
    harness.manager.wait_for_idle().await;

    let initial_summaries = harness.manager.list_course_notebooks(course_id).unwrap();
    assert_eq!(initial_summaries.len(), 1);
    assert_eq!(initial_summaries[0].scope_label, "1 module");
    assert_eq!(initial_summaries[0].source_count, 2);
    assert_eq!(initial_summaries[0].pending_new_count, 0);

    // Baseline append plan without overrides has 0 new sources & scope_changed == false
    let baseline_plan = harness.manager.plan_append(&nb_id, None, None).unwrap();
    assert!(!baseline_plan.scope_changed);
    assert!(baseline_plan.new_sources.is_empty());
    assert_eq!(baseline_plan.current_scope.module_ids, Some(vec![mod1_id]));
    let mod1_exported: HashSet<String> = baseline_plan.exported_item_keys.iter().cloned().collect();
    assert!(mod1_exported.contains("file:50201"));
    assert!(mod1_exported.contains("page:502:m1-processes"));
    assert!(!mod1_exported.contains("file:50202"));

    // 2. Expand scope to Modules 1 & 2 via plan_append with scope_override
    let expanded_scope = NotebookScopeSelection {
        kind: NotebookScopeKind::Modules,
        module_ids: Some(vec![mod1_id, mod2_id]),
        included_item_keys: None,
        excluded_item_keys: None,
    };
    let expand_plan = harness
        .manager
        .plan_append(&nb_id, Some(&expanded_scope), None)
        .expect("plan scope expansion");
    assert!(expand_plan.scope_changed);
    assert_eq!(expand_plan.current_scope.module_ids, Some(vec![mod1_id]));
    assert_eq!(
        expand_plan.effective_scope.module_ids,
        Some(vec![mod1_id, mod2_id])
    );
    assert_eq!(expand_plan.new_sources.len(), 2);
    for src in &expand_plan.new_sources {
        for key in &src.constituent_item_keys {
            assert!(
                !mod1_exported.contains(key),
                "Module 1 item {key} must not be duplicated during scope expansion"
            );
        }
    }

    // 3. Execute start_append with scope_override -> uploads ONLY Module 2 sources & persists expanded scope_json
    mock_state.api_requests.lock().unwrap().clear();
    harness
        .manager
        .start_append(NotebookAppendStartRequest {
            notebook_record_id: nb_id.clone(),
            include_modified_item_keys: None,
            scope_override: Some(expanded_scope.clone()),
            recipe_override: None,
            delivery_mode_override: None,
            local_target_dir: None,
        })
        .await
        .expect("start scope expansion append");
    harness.manager.wait_for_idle().await;

    let upload_reqs: Vec<RecordedApiRequest> = mock_state
        .api_requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST" && r.path.contains("/sources"))
        .cloned()
        .collect();
    assert_eq!(
        upload_reqs.len(),
        2,
        "must upload ONLY Module 2's 2 sources (zero duplication of Module 1)"
    );

    let after_expand_summaries = harness.manager.list_course_notebooks(course_id).unwrap();
    assert_eq!(after_expand_summaries[0].scope_label, "2 modules");
    assert_eq!(after_expand_summaries[0].source_count, 4);
    assert_eq!(after_expand_summaries[0].pending_new_count, 0);

    // 4. Add a brand-new lecture PDF to Module 2 -> automatically detected WITHOUT any overrides!
    seed_pdf_file(
        &harness.db,
        &harness.vault_root,
        course_id,
        50203,
        "Lecture 02b - Page Replacement.pdf",
        "CS 502/m2_lec02b.pdf",
        "OS Module 2 Lecture 2b: LRU and Clock page replacement algorithms.",
    );
    harness
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO module_items (id, module_id, course_id, title, item_type, position, indent, content_id, canvas_item_id)
                 VALUES (50223, ?1, ?2, 'Lecture 02b - Page Replacement.pdf', 'File', 3, 0, 50203, 50223)",
                rusqlite::params![mod2_id, course_id],
            )?;
            Ok(())
        })
        .expect("insert new module 2 lecture item");

    let post_add_summaries = harness.manager.list_course_notebooks(course_id).unwrap();
    assert_eq!(
        post_add_summaries[0].pending_new_count, 1,
        "expanded scope persisted in SQLite must automatically detect new Module 2 lecture"
    );

    let auto_plan = harness.manager.plan_append(&nb_id, None, None).unwrap();
    assert!(!auto_plan.scope_changed);
    assert_eq!(auto_plan.new_sources.len(), 1);
    assert_eq!(
        auto_plan.new_sources[0].display_name,
        "Lecture 02b - Page Replacement.pdf"
    );
    assert_eq!(
        auto_plan.new_sources[0].constituent_item_keys,
        vec!["file:50203".to_string()]
    );
}

#[tokio::test]
#[ignore = "Live end-to-end smoke test against notebook.googleapis.com/v1; run with --ignored --nocapture"]
async fn live_smoke_test_gemini_notebook_end_to_end() {
    use std::collections::HashSet;

    use locker_lib::notebook::{build_notebook_export_manager, NotebookEventSink};

    // 1. Read OAuth Desktop credentials strictly from runtime environment variables (never hardcoded).
    let client_id = std::env::var("LOCKER_GOOGLE_OAUTH_CLIENT_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .expect(
            "Missing required env var LOCKER_GOOGLE_OAUTH_CLIENT_ID for live Gemini Notebook smoke test",
        );
    let client_secret = std::env::var("LOCKER_GOOGLE_OAUTH_CLIENT_SECRET")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .expect(
            "Missing required env var LOCKER_GOOGLE_OAUTH_CLIENT_SECRET for live Gemini Notebook smoke test",
        );
    let oauth_input = CustomGoogleOAuthConfigInput {
        client_id,
        client_secret,
        quota_project_id: None,
    };

    // 2. Create isolated temp vault + temp SQLite DB + in-memory CredentialStore (never touches user's real vault DB).
    let vault_dir = TempDir::new().expect("create isolated temp vault");
    let vault_root = vault_dir.path().to_path_buf();
    let db = Database::open(&vault_root).expect("open isolated temp database");
    let cred_store = Arc::new(MemoryCredentialStore::default());
    let events = Arc::new(RecordingNotebookEventSink::new());

    let dev_cred_dir = std::env::var("LOCKER_LIVE_SAVE_DEV_CRED_DIR")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(|raw| expand_tilde_path(&raw));

    #[allow(unused_mut)]
    let mut reused_oauth_email: Option<String> = None;

    if let Some(ref dev_dir) = dev_cred_dir {
        #[cfg(debug_assertions)]
        {
            use locker_lib::auth::keychain::{
                EncryptedCredentialStore, DEV_ENCRYPTED_CREDENTIALS_FILENAME,
                DEV_MASTER_KEY_FILENAME,
            };

            let dev_cred_path = dev_dir.join(DEV_ENCRYPTED_CREDENTIALS_FILENAME);
            let dev_key_path = dev_dir.join(DEV_MASTER_KEY_FILENAME);
            let dev_store =
                EncryptedCredentialStore::new_dev_file(dev_cred_path.clone(), dev_key_path.clone());
            GoogleOAuthClient::new()
                .expect("build GoogleOAuthClient for dev credential save")
                .save_custom_oauth_config(&db, &dev_store, &oauth_input)
                .expect("save CustomGoogleOAuthConfigInput into dev EncryptedCredentialStore");
            println!(
                "Saved custom OAuth client config to dev credential store: {}",
                dev_cred_path.display()
            );

            if env_flag_enabled("LOCKER_LIVE_REUSE_DEV_TOKEN") {
                if let Some(reused_cred) =
                    load_google_oauth_from_dev_store(&dev_cred_path, &dev_key_path, &dev_store)
                {
                    if let StoredCredential::GoogleOAuth { ref email, .. } = reused_cred {
                        let normalized = email.trim().to_ascii_lowercase();
                        let account_id = gemini_account_id_for_email(&normalized);
                        let now_rfc3339 = Utc::now().to_rfc3339();
                        cred_store
                            .save_platform(GEMINI_NOTEBOOK_PLATFORM, &account_id, &reused_cred)
                            .expect("seed reused GoogleOAuth token into test credential store");
                        db.upsert_gemini_account(&GeminiAccountRecord {
                            id: account_id,
                            email: normalized.clone(),
                            display_name: None,
                            avatar_url: None,
                            plan_tier: GeminiPlanTier::Free,
                            is_disconnected: false,
                            session_expired: false,
                            last_verified_at: Some(now_rfc3339.clone()),
                            created_at: now_rfc3339,
                        })
                        .expect("seed reused GeminiAccountRecord into isolated temp database");
                        println!(
                            "Reused Google OAuth token for {normalized} from {} (skipping interactive browser OAuth)",
                            dev_cred_path.display()
                        );
                        reused_oauth_email = Some(normalized);
                    }
                } else {
                    println!(
                        "LOCKER_LIVE_REUSE_DEV_TOKEN=1 set, but no StoredCredential::GoogleOAuth found in {}; running interactive browser OAuth",
                        dev_cred_path.display()
                    );
                }
            }
        }
        #[cfg(not(debug_assertions))]
        {
            panic!(
                "LOCKER_LIVE_SAVE_DEV_CRED_DIR ({}) is only supported in debug builds",
                dev_dir.display()
            );
        }
    }

    // Seed a tiny disposable course: Syllabus + Module 1 (1 page + 1 PDF) + Module 2 (1 page + 1 PDF).
    let course_id = 99_001i64;
    let mod1_id = 99_201i64;
    let mod2_id = 99_202i64;
    seed_base_course(&db, &vault_root, course_id, "SMOKE 101", "Live Smoke Test");
    seed_page(
        &db,
        &vault_root,
        course_id,
        "week-1-foundations",
        "Week 1 Foundations",
        "# Week 1 Foundations\n\nShort Canvas study note verifying Locker inline Markdown upload to Gemini Notebook.\n",
    );
    seed_pdf_file(
        &db,
        &vault_root,
        course_id,
        99_101,
        "Lecture 01 - Foundations.pdf",
        "SMOKE 101/lecture_01.pdf",
        "Locker Live Smoke Test\nLecture 01: Foundations of Distributed Systems\nConsistent hashing, quorum replication, and consensus.",
    );
    seed_page(
        &db,
        &vault_root,
        course_id,
        "week-2-consensus",
        "Week 2 Consensus",
        "# Week 2 Consensus\n\nRaft leader election, log replication, and safety invariants.\n",
    );
    seed_pdf_file(
        &db,
        &vault_root,
        course_id,
        99_102,
        "Lecture 02 - Consensus.pdf",
        "SMOKE 101/lecture_02.pdf",
        "Locker Live Smoke Test\nLecture 02: Consensus Protocols\nPaxos, Raft, and state machine replication.",
    );
    db.replace_course_modules(
        course_id,
        &[
            UpsertModule {
                id: mod1_id,
                course_id,
                name: "Module 1 - Foundations".into(),
                position: 1,
                published: true,
            },
            UpsertModule {
                id: mod2_id,
                course_id,
                name: "Module 2 - Consensus".into(),
                position: 2,
                published: true,
            },
        ],
        &[
            UpsertModuleItem {
                id: 99_301,
                module_id: mod1_id,
                course_id,
                title: "Week 1 Foundations".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: None,
                page_url: Some("week-1-foundations".into()),
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 99_302,
                module_id: mod1_id,
                course_id,
                title: "Lecture 01 - Foundations.pdf".into(),
                item_type: "File".into(),
                position: 2,
                indent: 0,
                content_id: Some(99_101),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 99_303,
                module_id: mod2_id,
                course_id,
                title: "Week 2 Consensus".into(),
                item_type: "Page".into(),
                position: 1,
                indent: 0,
                content_id: None,
                page_url: Some("week-2-consensus".into()),
                external_url: None,
                linked_resource_id: None,
            },
            UpsertModuleItem {
                id: 99_304,
                module_id: mod2_id,
                course_id,
                title: "Lecture 02 - Consensus.pdf".into(),
                item_type: "File".into(),
                position: 2,
                indent: 0,
                content_id: Some(99_102),
                page_url: None,
                external_url: None,
                linked_resource_id: None,
            },
        ],
    )
    .expect("seed smoke test modules");

    // 3. Build production NotebookExportManager (live OAuth + live notebook.googleapis.com/v1) and save OAuth client config.
    let manager = build_notebook_export_manager(
        db.clone(),
        &vault_root,
        Arc::clone(&cred_store) as Arc<dyn CredentialStore>,
        Arc::clone(&events) as Arc<dyn NotebookEventSink>,
    )
    .expect("build live NotebookExportManager");

    let cfg_status = manager
        .save_custom_oauth_config(&oauth_input)
        .expect("save custom OAuth config into test credential store");
    assert!(
        cfg_status.oauth_configured && cfg_status.using_custom_oauth_client,
        "expected custom OAuth client to be configured: {cfg_status:?}"
    );

    // 4. Interactive real Google Desktop OAuth 2.0 + PKCE loopback flow (or reuse seeded dev token).
    let auth_status = if reused_oauth_email.is_some() {
        manager.get_auth_status().unwrap_or_else(|err| {
            panic!(
                "get_auth_status failed for reused dev OAuth token: {}",
                format_locker_error(&err)
            )
        })
    } else {
        let fresh_status = manager
            .connect_google(|auth_url| {
                println!("LIVE_OAUTH_URL={auth_url}");
                #[cfg(target_os = "macos")]
                {
                    if let Err(err) = std::process::Command::new("open").arg(auth_url).spawn() {
                        eprintln!("Warning: failed to open browser via macOS `open`: {err}");
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    if let Err(err) = std::process::Command::new("xdg-open").arg(auth_url).spawn() {
                        eprintln!("Warning: failed to open browser via `xdg-open`: {err}");
                    }
                }
                #[cfg(target_os = "windows")]
                {
                    if let Err(err) = std::process::Command::new("cmd")
                        .args(["/C", "start", "", auth_url])
                        .spawn()
                    {
                        eprintln!("Warning: failed to open browser via `cmd /C start`: {err}");
                    }
                }
                Ok(())
            })
            .await
            .unwrap_or_else(|err| {
                panic!(
                    "live Google OAuth connect failed: {}",
                    format_locker_error(&err)
                )
            });

        if let Some(ref acct) = fresh_status.account {
            #[cfg(debug_assertions)]
            if let Some(ref dev_dir) = dev_cred_dir {
                persist_google_oauth_to_dev_store(dev_dir, cred_store.as_ref(), &acct.email);
            }
            #[cfg(not(debug_assertions))]
            let _ = (&dev_cred_dir, acct);
        }

        fresh_status
    };

    // 5. Verify connected status and print connected email.
    assert!(
        auth_status.connected,
        "expected auth_status.connected == true, got: {auth_status:?}"
    );
    let connected_email = auth_status
        .account
        .as_ref()
        .map(|acct| acct.email.clone())
        .expect("connected auth_status must contain account info");
    println!("LIVE_CONNECTED_EMAIL={connected_email}");

    // =========================================================================
    // CUJ 1: Create notebook scoped to Module 1 only (Module 1 PDF + page)
    // =========================================================================
    let mod1_scope = NotebookScopeSelection {
        kind: NotebookScopeKind::Modules,
        module_ids: Some(vec![mod1_id]),
        included_item_keys: None,
        excluded_item_keys: None,
    };
    let export_plan = manager
        .plan_export(&NotebookExportPlanRequest {
            course_id,
            title: Some("Locker Live Smoke Test (Safe to Delete)".into()),
            scope: mod1_scope.clone(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
        })
        .unwrap_or_else(|err| panic!("plan_export failed: {}", format_locker_error(&err)));
    assert_eq!(
        export_plan.planned_source_count,
        2,
        "expected exactly 2 sources for Module 1 only (page digest + PDF), got {} (sources: {:?})",
        export_plan.planned_source_count,
        export_plan
            .sources
            .iter()
            .map(|s| &s.display_name)
            .collect::<Vec<_>>()
    );
    println!(
        "CUJ 1 — Planned Module 1 export: {} sources ({} words, {} bytes)",
        export_plan.planned_source_count,
        export_plan.total_estimated_words,
        export_plan.total_estimated_bytes
    );

    let start_res = manager
        .start_export(NotebookExportStartRequest {
            course_id,
            title: "Locker Live Smoke Test (Safe to Delete)".into(),
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            scope: mod1_scope.clone(),
            recipe: NotebookContentRecipe::default(),
            plan_tier: Some(GeminiPlanTier::Free),
            overflow_strategy: None,
            local_target_dir: None,
        })
        .await
        .unwrap_or_else(|err| panic!("start_export failed: {}", format_locker_error(&err)));
    assert_eq!(
        start_res.notebook_record_ids.len(),
        1,
        "expected exactly 1 notebook record ID for smoke test"
    );
    let notebook_record_id = start_res.notebook_record_ids[0].clone();
    manager.wait_for_idle().await;

    let initial_finished = events
        .finished_events()
        .into_iter()
        .last()
        .expect("expected NotebookExportFinishedEvent after initial export");
    if initial_finished.status != NotebookExportRunStatus::Completed
        || initial_finished.sources_failed > 0
    {
        panic!(
            "{}",
            format_finished_failure(
                "CUJ 1 initial live export",
                &initial_finished,
                &db,
                &notebook_record_id
            )
        );
    }
    assert_eq!(
        initial_finished.sources_uploaded, export_plan.planned_source_count,
        "initial uploaded source count must match planned_source_count (web_urls={:?}, failed_sources={:?})",
        initial_finished.web_urls,
        initial_finished.failed_sources
    );

    let web_url = initial_finished
        .web_urls
        .first()
        .cloned()
        .expect("finished event must include live notebook web_url");
    assert!(
        web_url.starts_with("https://notebook.google.com/notebook/"),
        "unexpected live notebook web_url: {web_url}"
    );
    println!("CUJ 1 — Initial Module 1 live export completed: {web_url}");

    let initial_items = db
        .list_gemini_notebook_items(&notebook_record_id)
        .expect("list initial gemini_notebook_items");
    assert_eq!(
        initial_items.len(),
        2,
        "expected 2 tracked Module 1 items, got {}",
        initial_items.len()
    );
    assert!(
        initial_items
            .iter()
            .all(|item| item.remote_source_name.is_some()),
        "every uploaded item must record remote_source_name: {initial_items:?}"
    );
    let initial_item_keys: HashSet<String> = initial_items
        .iter()
        .map(|item| format!("{}:{}", item.item_kind, item.item_id))
        .collect();
    assert!(
        !initial_item_keys.contains("file:99102"),
        "Module 2 PDF must not be exported during CUJ 1 Module 1-only creation"
    );

    // =========================================================================
    // CUJ 2: Rename the linked notebook (remote PATCH + SQLite persistence)
    // =========================================================================
    let renamed_title = "Locker Live Smoke Test — Renamed (Safe to Delete)";
    let rename_res = manager
        .rename_course_notebook(&notebook_record_id, renamed_title)
        .await
        .unwrap_or_else(|err| {
            panic!(
                "CUJ 2 rename_course_notebook failed: {}",
                format_locker_error(&err)
            )
        });
    println!("LIVE_RENAME_REMOTE_UPDATED={}", rename_res.remote_updated);
    assert_eq!(rename_res.notebook.title, renamed_title);
    let db_after_rename = db
        .get_gemini_notebook(&notebook_record_id)
        .expect("read renamed notebook from sqlite")
        .expect("notebook record exists");
    assert_eq!(db_after_rename.title, renamed_title);

    if rename_res.remote_updated {
        use locker_lib::notebook::client::{GeminiNotebookClient, RequestAuth};
        let remote_name = db_after_rename
            .remote_notebook_name
            .clone()
            .expect("remote_notebook_name set");
        let live_oauth = GoogleOAuthClient::new().expect("build live GoogleOAuthClient");
        let valid_tok = live_oauth
            .get_valid_access_token(&db, cred_store.as_ref(), false)
            .await
            .expect("get valid access token for list_notebooks verify");
        let live_client = GeminiNotebookClient::new().expect("build live GeminiNotebookClient");
        let remote_list = live_client
            .list_notebooks(&RequestAuth::from(&valid_tok), Some(50))
            .await
            .expect("list_notebooks after remote rename");
        if let Some(found_remote) = remote_list.iter().find(|n| n.name == remote_name) {
            assert_eq!(
                found_remote.display_name.as_deref(),
                Some(renamed_title),
                "list_notebooks should reflect the updated remote displayName"
            );
        }
    }

    // =========================================================================
    // CUJ 3: Add new lecture PDF to Module 1 -> Sync +1 new with zero duplication
    // =========================================================================
    seed_pdf_file(
        &db,
        &vault_root,
        course_id,
        99_103,
        "Lecture 01b - Quorum Reads.pdf",
        "SMOKE 101/lecture_01b.pdf",
        "Locker Live Smoke Test\nLecture 01b: Quorum Reads & Writes\nR + W > N overlap invariant and sloppy quorums.",
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO module_items (id, module_id, course_id, title, item_type, position, indent, content_id, canvas_item_id)
             VALUES (99305, ?1, ?2, 'Lecture 01b - Quorum Reads.pdf', 'File', 3, 0, 99103, 99305)",
            rusqlite::params![mod1_id, course_id],
        )?;
        Ok(())
    })
    .expect("insert new Module 1 lecture PDF");

    let summaries_cuj3 = manager
        .list_course_notebooks(course_id)
        .expect("list_course_notebooks CUJ 3");
    assert_eq!(summaries_cuj3.len(), 1);
    assert!(
        summaries_cuj3[0].pending_new_count >= 1,
        "expected list_course_notebooks pending_new_count >= 1 after adding Module 1 PDF, got {}",
        summaries_cuj3[0].pending_new_count
    );

    let append_plan = manager
        .plan_append(&notebook_record_id, None, None)
        .expect("CUJ 3 plan_append failed");
    assert_eq!(
        append_plan.new_sources.len(),
        1,
        "expected exactly 1 new source in CUJ 3 append plan, got: {:?}",
        append_plan
            .new_sources
            .iter()
            .map(|s| &s.display_name)
            .collect::<Vec<_>>()
    );
    assert!(
        append_plan.modified_items.is_empty(),
        "expected zero modified items, got: {:?}",
        append_plan.modified_items
    );
    for key in &append_plan.new_sources[0].constituent_item_keys {
        assert!(
            !initial_item_keys.contains(key),
            "previously exported item {key} must not be duplicated in CUJ 3 append plan"
        );
    }

    manager
        .start_append(NotebookAppendStartRequest {
            notebook_record_id: notebook_record_id.clone(),
            include_modified_item_keys: None,
            scope_override: None,
            recipe_override: None,
            delivery_mode_override: None,
            local_target_dir: None,
        })
        .await
        .unwrap_or_else(|err| panic!("CUJ 3 start_append failed: {}", format_locker_error(&err)));
    manager.wait_for_idle().await;

    let finished_after_cuj3 = events.finished_events();
    assert_eq!(finished_after_cuj3.len(), 2);
    let cuj3_finished = finished_after_cuj3.last().expect("CUJ 3 finished event");
    if cuj3_finished.status != NotebookExportRunStatus::Completed
        || cuj3_finished.sources_failed > 0
    {
        panic!(
            "{}",
            format_finished_failure(
                "CUJ 3 incremental Module 1 append",
                cuj3_finished,
                &db,
                &notebook_record_id
            )
        );
    }
    assert_eq!(
        cuj3_finished.sources_uploaded, 1,
        "CUJ 3 append must upload exactly 1 new Module 1 PDF"
    );

    let post_cuj3_items = db
        .list_gemini_notebook_items(&notebook_record_id)
        .expect("list post-CUJ3 gemini_notebook_items");
    assert_eq!(
        post_cuj3_items.len(),
        3,
        "expected 3 tracked items after CUJ 3 (zero duplication)"
    );
    let post_cuj3_keys: HashSet<String> = post_cuj3_items
        .iter()
        .map(|item| format!("{}:{}", item.item_kind, item.item_id))
        .collect();

    // =========================================================================
    // CUJ 4: Scope expansion ("Add sources…") to Modules 1 & 2 + auto-delta check
    // =========================================================================
    let expanded_scope = NotebookScopeSelection {
        kind: NotebookScopeKind::Modules,
        module_ids: Some(vec![mod1_id, mod2_id]),
        included_item_keys: None,
        excluded_item_keys: None,
    };
    let expand_plan = manager
        .plan_append(&notebook_record_id, Some(&expanded_scope), None)
        .expect("CUJ 4 plan_append with scope_override failed");
    assert!(
        expand_plan.scope_changed,
        "expected scope_changed == true when expanding from Module 1 to Modules 1 & 2"
    );
    assert_eq!(
        expand_plan.new_sources.len(),
        2,
        "expected ONLY Module 2's 2 sources during scope expansion, got: {:?}",
        expand_plan
            .new_sources
            .iter()
            .map(|s| &s.display_name)
            .collect::<Vec<_>>()
    );
    for src in &expand_plan.new_sources {
        for key in &src.constituent_item_keys {
            assert!(
                !post_cuj3_keys.contains(key),
                "previously exported Module 1 item {key} must not be duplicated in CUJ 4"
            );
        }
    }

    manager
        .start_append(NotebookAppendStartRequest {
            notebook_record_id: notebook_record_id.clone(),
            include_modified_item_keys: None,
            scope_override: Some(expanded_scope),
            recipe_override: None,
            delivery_mode_override: None,
            local_target_dir: None,
        })
        .await
        .unwrap_or_else(|err| panic!("CUJ 4 start_append failed: {}", format_locker_error(&err)));
    manager.wait_for_idle().await;

    let finished_after_cuj4 = events.finished_events();
    assert_eq!(finished_after_cuj4.len(), 3);
    let cuj4_finished = finished_after_cuj4.last().expect("CUJ 4 finished event");
    if cuj4_finished.status != NotebookExportRunStatus::Completed
        || cuj4_finished.sources_failed > 0
    {
        panic!(
            "{}",
            format_finished_failure(
                "CUJ 4 scope expansion append",
                cuj4_finished,
                &db,
                &notebook_record_id
            )
        );
    }
    assert_eq!(
        cuj4_finished.sources_uploaded, 2,
        "CUJ 4 scope expansion must upload ONLY Module 2's 2 sources"
    );

    // If a token refresh occurred during the live run, persist the latest token back to dev store.
    #[cfg(debug_assertions)]
    if let Some(ref dev_dir) = dev_cred_dir {
        persist_google_oauth_to_dev_store(dev_dir, cred_store.as_ref(), &connected_email);
    }

    let post_cuj4_items = db
        .list_gemini_notebook_items(&notebook_record_id)
        .expect("list post-CUJ4 gemini_notebook_items");
    assert_eq!(
        post_cuj4_items.len(),
        5,
        "expected 5 tracked items total after CUJ 4 (3 from Module 1 + 2 from Module 2)"
    );
    assert!(
        post_cuj4_items
            .iter()
            .all(|item| item.remote_source_name.is_some()),
        "every post-CUJ4 item must record remote_source_name"
    );

    // Verify persisted scope_json automatically monitors newly added Module 2 lectures without overrides
    let summaries_after_expand = manager
        .list_course_notebooks(course_id)
        .expect("list_course_notebooks after CUJ 4 expand");
    assert_eq!(summaries_after_expand[0].scope_label, "2 modules");
    assert_eq!(summaries_after_expand[0].pending_new_count, 0);

    seed_pdf_file(
        &db,
        &vault_root,
        course_id,
        99_104,
        "Lecture 02b - Raft Safety.pdf",
        "SMOKE 101/lecture_02b.pdf",
        "Locker Live Smoke Test\nLecture 02b: Raft Leader Completeness and Log Matching.",
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO module_items (id, module_id, course_id, title, item_type, position, indent, content_id, canvas_item_id)
             VALUES (99306, ?1, ?2, 'Lecture 02b - Raft Safety.pdf', 'File', 3, 0, 99104, 99306)",
            rusqlite::params![mod2_id, course_id],
        )?;
        Ok(())
    })
    .expect("insert follow-up Module 2 lecture PDF");

    let follow_up_plan = manager
        .plan_append(&notebook_record_id, None, None)
        .expect("post-CUJ4 follow-up plan_append failed");
    assert!(
        !follow_up_plan.scope_changed,
        "follow-up plan_append without overrides must have scope_changed == false"
    );
    assert_eq!(
        follow_up_plan.new_sources.len(),
        1,
        "expanded scope persisted in SQLite must auto-detect the new Module 2 lecture PDF"
    );
    assert_eq!(
        follow_up_plan.new_sources[0].display_name,
        "Lecture 02b - Raft Safety.pdf"
    );

    // Concise summary with machine-readable markers.
    println!(
        "Live smoke summary: email={connected_email}, initial_sources={}, cuj3_appended={}, cuj4_expanded={}, total_tracked_items={}, remote_renamed={}",
        initial_finished.sources_uploaded,
        cuj3_finished.sources_uploaded,
        cuj4_finished.sources_uploaded,
        post_cuj4_items.len(),
        rename_res.remote_updated
    );
    println!("LIVE_NOTEBOOK_URL={web_url}");
    println!("LIVE_SMOKE_TEST_PASSED=true");
}
