use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::OsRng;
use reqwest::header::{HeaderMap, CONTENT_TYPE, RETRY_AFTER};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

use crate::auth::types::GEMINI_NOTEBOOK_API_BASE_URL;
use crate::auth::CredentialStore;
use crate::db::Database;
use crate::error::{LockerError, LockerResult};
use crate::notebook::gemini_notebook_web_url;
use crate::notebook::oauth::{
    GoogleOAuthClient, ValidAccessToken, ERR_CODE_ACCOUNT_UNINITIALIZED, ERR_CODE_AUTH_EXPIRED,
    ERR_CODE_WORKSPACE_NOT_SUPPORTED,
};

/// Inline `textContent.content` byte cap enforced by `notebook.googleapis.com/v1`.
/// Payloads exceeding this threshold automatically fall back to raw binary upload.
pub const INLINE_TEXT_BYTE_CAP: usize = 1_000_000;

/// Maximum binary upload payload size (200 MiB).
pub const MAX_BINARY_UPLOAD_BYTES: usize = 200 * 1024 * 1024;

/// Maximum length for a Gemini Notebook `displayName`.
pub const MAX_NOTEBOOK_TITLE_CHARS: usize = 500;

/// Minimum spacing between successive source write calls (`<= 19.3` writes/min, safely under 20 RPM).
pub const DEFAULT_WRITE_SPACING: Duration = Duration::from_millis(3_100);

/// Maximum retries on HTTP `429 RESOURCE_EXHAUSTED` per source upload.
pub const DEFAULT_MAX_429_RETRIES: usize = 5;

/// Fallback exponential backoff schedule when Google omits `RetryInfo` / `Retry-After`.
pub const DEFAULT_BACKOFF_SCHEDULE_SECS: [u64; 5] = [5, 10, 20, 40, 60];

/// Upper bound on server-requested `RetryInfo` / `Retry-After` wait per attempt.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(120);

/// Error detail code when `429 RESOURCE_EXHAUSTED` retries are exhausted.
pub const ERR_CODE_RATE_LIMITED: &str = "RATE_LIMITED";

/// Callback invoked whenever the client enters a `429` retry sleep (seconds rounded up).
pub type RateLimitCallback = dyn Fn(u64) + Send + Sync;

/// Per-request bearer token & optional BYO quota project override.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestAuth {
    pub access_token: String,
    /// When `None` (the default), `x-goog-user-project` is strictly omitted.
    pub custom_quota_project_id: Option<String>,
}

impl fmt::Debug for RequestAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestAuth")
            .field("access_token", &"<redacted>")
            .field("custom_quota_project_id", &self.custom_quota_project_id)
            .finish()
    }
}

impl From<&ValidAccessToken> for RequestAuth {
    fn from(value: &ValidAccessToken) -> Self {
        Self {
            access_token: value.access_token.clone(),
            custom_quota_project_id: value.custom_quota_project_id.clone(),
        }
    }
}

/// Configuration for `GeminiNotebookClient` (all timing parameters are overridable for fast offline tests).
#[derive(Debug, Clone)]
pub struct NotebookClientConfig {
    pub base_url: String,
    pub write_spacing: Duration,
    pub max_429_retries: usize,
    pub backoff_schedule: Vec<Duration>,
    pub enable_jitter: bool,
    pub poll_interval: Duration,
    pub poll_timeout: Duration,
    pub request_timeout: Duration,
}

impl Default for NotebookClientConfig {
    fn default() -> Self {
        Self {
            base_url: GEMINI_NOTEBOOK_API_BASE_URL.to_string(),
            write_spacing: DEFAULT_WRITE_SPACING,
            max_429_retries: DEFAULT_MAX_429_RETRIES,
            backoff_schedule: DEFAULT_BACKOFF_SCHEDULE_SECS
                .iter()
                .map(|&s| Duration::from_secs(s))
                .collect(),
            enable_jitter: true,
            poll_interval: Duration::from_secs(1),
            poll_timeout: Duration::from_secs(20),
            request_timeout: Duration::from_secs(180),
        }
    }
}

impl NotebookClientConfig {
    /// Fast deterministic configuration pointing at a local Axum mock server for tests.
    pub fn fast_for_tests(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            write_spacing: Duration::ZERO,
            max_429_retries: 3,
            backoff_schedule: vec![
                Duration::from_millis(15),
                Duration::from_millis(30),
                Duration::from_millis(60),
            ],
            enable_jitter: false,
            poll_interval: Duration::from_millis(10),
            poll_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(10),
        }
    }
}

/// Remote notebook resource returned by `notebook.googleapis.com/v1/notebooks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteNotebook {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub create_time: Option<String>,
    #[serde(default)]
    pub update_time: Option<String>,
}

impl RemoteNotebook {
    /// Extracts the UUID suffix from `"notebooks/<uuid>"`.
    pub fn notebook_id(&self) -> String {
        self.name
            .trim()
            .trim_start_matches("notebooks/")
            .trim_matches('/')
            .to_string()
    }

    /// Returns the canonical browser URL `https://notebook.google.com/notebook/<uuid>`.
    pub fn web_url(&self) -> String {
        gemini_notebook_web_url(&self.name)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListNotebooksResponse {
    #[serde(default)]
    notebooks: Vec<RemoteNotebook>,
}

/// Processing state of a remote Gemini Notebook source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RemoteSourceState {
    Processing,
    Active,
    Failed,
    Deleting,
    #[default]
    #[serde(other)]
    Unknown,
}

/// Error details attached to a failed remote source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSourceError {
    #[serde(default)]
    pub code: Option<i32>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Remote source resource returned by `CreateSource`, `UploadSource`, and `GetSource`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSource {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub state: RemoteSourceState,
    #[serde(default)]
    pub error: Option<RemoteSourceError>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateNotebookBody<'a> {
    display_name: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateSourceTextBody<'a> {
    display_name: &'a str,
    mime_type: &'a str,
    text_content: TextContentBody<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextContentBody<'a> {
    content: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateSourceWebBody<'a> {
    display_name: &'a str,
    web_content: WebContentBody<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebContentBody<'a> {
    url: &'a str,
}

/// Sanitizes an arbitrary filename into printable ASCII (`0x20..=0x7E`, max 200 chars)
/// suitable for the `X-Goog-Upload-File-Name` HTTP header.
pub fn sanitize_upload_file_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(200));
    let mut prev_space = false;

    for ch in raw.chars() {
        if out.len() >= 200 {
            break;
        }
        if ch.is_ascii() {
            let b = ch as u8;
            if (0x21..=0x7E).contains(&b) {
                out.push(ch);
                prev_space = false;
            } else if b == 0x20 && !out.is_empty() && !prev_space {
                out.push(' ');
                prev_space = true;
            }
            // Strip ASCII control characters (\r, \n, \t, NUL, DEL) completely.
        } else {
            // Map common typographic dashes to ASCII '-', other non-ASCII to '_'
            let replacement = match ch {
                '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
                '\u{00A0}' => ' ',
                _ => '_',
            };
            if replacement == ' ' {
                if !out.is_empty() && !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
            } else {
                out.push(replacement);
                prev_space = false;
            }
        }
    }

    let trimmed = out.trim();
    if trimmed.is_empty() {
        "source.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Extracts a well-known Gemini Notebook error code from a `LockerError` for UI/event reporting.
pub fn classify_error_code(err: &LockerError) -> Option<String> {
    let payload = err.to_payload();
    let details = payload.details.as_deref()?;
    for known in [
        ERR_CODE_WORKSPACE_NOT_SUPPORTED,
        ERR_CODE_ACCOUNT_UNINITIALIZED,
        ERR_CODE_RATE_LIMITED,
        ERR_CODE_AUTH_EXPIRED,
    ] {
        if details.contains(known) {
            return Some(known.to_string());
        }
    }
    None
}

/// Returns `true` when the error represents an HTTP 401 / expired-token condition that should
/// trigger a single transparent OAuth refresh + retry.
pub fn is_auth_expired_error(err: &LockerError) -> bool {
    classify_error_code(err).as_deref() == Some(ERR_CODE_AUTH_EXPIRED)
}

/// Verified REST client for `notebook.googleapis.com/v1` with proactive rate pacing,
/// `429 RetryInfo` exponential backoff, and strict `x-goog-user-project` omission by default.
#[derive(Clone)]
pub struct GeminiNotebookClient {
    http: reqwest::Client,
    config: NotebookClientConfig,
    last_write_at: Arc<AsyncMutex<Option<Instant>>>,
}

impl fmt::Debug for GeminiNotebookClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeminiNotebookClient")
            .field("config", &self.config)
            .finish()
    }
}

impl GeminiNotebookClient {
    /// Creates a client configured for production `https://notebook.googleapis.com`.
    pub fn new() -> LockerResult<Self> {
        Self::with_config(NotebookClientConfig::default())
    }

    /// Creates a client with explicit base URL, pacing, and retry parameters.
    pub fn with_config(config: NotebookClientConfig) -> LockerResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(config.request_timeout)
            .build()
            .map_err(|err| {
                LockerError::internal("Failed to build Gemini Notebook HTTP client")
                    .with_details(err.to_string())
            })?;
        Ok(Self {
            http,
            config,
            last_write_at: Arc::new(AsyncMutex::new(None)),
        })
    }

    pub fn config(&self) -> &NotebookClientConfig {
        &self.config
    }

    fn base_url(&self) -> &str {
        self.config.base_url.trim_end_matches('/')
    }

    fn apply_auth(req: reqwest::RequestBuilder, auth: &RequestAuth) -> reqwest::RequestBuilder {
        let req = req.bearer_auth(&auth.access_token);
        if let Some(proj) = auth
            .custom_quota_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            req.header("x-goog-user-project", proj)
        } else {
            req
        }
    }

    /// Lists notebooks for the authenticated personal Google account.
    pub async fn list_notebooks(
        &self,
        auth: &RequestAuth,
        page_size: Option<u32>,
    ) -> LockerResult<Vec<RemoteNotebook>> {
        let mut url = format!("{}/v1/notebooks", self.base_url());
        if let Some(ps) = page_size {
            url.push_str(&format!("?pageSize={ps}"));
        }

        let response = Self::apply_auth(self.http.get(&url), auth)
            .send()
            .await
            .map_err(|err| {
                LockerError::network("Failed to list Gemini Notebooks")
                    .with_details(err.to_string())
            })?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_http_error(status, &body, true));
        }

        let parsed: ListNotebooksResponse = serde_json::from_str(&body).map_err(|err| {
            parse_error_with_snippet("Failed to parse list_notebooks response", err, &body)
        })?;
        Ok(parsed.notebooks)
    }

    /// Creates a new Gemini Notebook via `POST /v1/notebooks`.
    pub async fn create_notebook(
        &self,
        auth: &RequestAuth,
        display_name: &str,
        cancel: &CancellationToken,
        on_rate_limited: Option<&RateLimitCallback>,
    ) -> LockerResult<RemoteNotebook> {
        let trimmed = display_name.trim();
        if trimmed.is_empty() {
            return Err(LockerError::invalid_input("Notebook title cannot be empty"));
        }
        let capped_title = truncate_chars(trimmed, MAX_NOTEBOOK_TITLE_CHARS);
        let url = format!("{}/v1/notebooks", self.base_url());

        self.execute_with_429_retry(false, true, cancel, on_rate_limited, || {
            let req = Self::apply_auth(self.http.post(&url), auth).json(&CreateNotebookBody {
                display_name: &capped_title,
            });
            async move { req.send().await }
        })
        .await
    }

    /// Updates a Gemini Notebook's `displayName` via `PATCH /v1/{parent}?updateMask=displayName`.
    ///
    /// Returns:
    /// - `Ok(Some(remote))` when Google responds with `200 OK`
    /// - `Ok(None)` when Google responds with `404`, `405`, or `501` (graceful fallback if the
    ///   Public Preview endpoint does not support `PATCH`, allowing Locker to persist the local
    ///   SQLite rename without failing)
    /// - `Err(...)` for `401` (triggering transparent OAuth refresh upstream), `403`, `429`
    ///   (after bounded exponential backoff retries), cancellation, or transport errors.
    pub async fn update_notebook_display_name(
        &self,
        auth: &RequestAuth,
        notebook_name: &str,
        display_name: &str,
        cancel: &CancellationToken,
    ) -> LockerResult<Option<RemoteNotebook>> {
        let trimmed = display_name.trim();
        if trimmed.is_empty() {
            return Err(LockerError::invalid_input("Notebook title cannot be empty"));
        }
        let capped_title = truncate_chars(trimmed, MAX_NOTEBOOK_TITLE_CHARS);
        let parent = normalize_notebook_parent(notebook_name)?;
        let url = format!("{}/v1/{parent}?updateMask=displayName", self.base_url());

        let mut attempt = 0usize;
        loop {
            if cancel.is_cancelled() {
                return Err(LockerError::cancelled("Notebook rename was cancelled"));
            }

            let req = Self::apply_auth(self.http.patch(&url), auth).json(&CreateNotebookBody {
                display_name: &capped_title,
            });

            let response = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    return Err(LockerError::cancelled("Notebook rename was cancelled"));
                }
                res = req.send() => {
                    res.map_err(|err| {
                        LockerError::network("Gemini Notebook API rename request failed")
                            .with_details(err.to_string())
                    })?
                }
            };

            let status = response.status();
            let headers = response.headers().clone();
            let body = response.text().await.unwrap_or_default();

            if status.is_success() {
                let parsed = serde_json::from_str::<RemoteNotebook>(&body).map_err(|err| {
                    parse_error_with_snippet(
                        "Failed to parse Gemini Notebook rename response",
                        err,
                        &body,
                    )
                })?;
                return Ok(Some(parsed));
            }

            if matches!(
                status,
                StatusCode::NOT_FOUND
                    | StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::NOT_IMPLEMENTED
            ) {
                return Ok(None);
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempt >= self.config.max_429_retries {
                    return Err(LockerError::network(
                        "Gemini Notebook is temporarily busy (rate limit exceeded). Retry shortly.",
                    )
                    .with_details(ERR_CODE_RATE_LIMITED));
                }

                let delay = self.compute_429_delay(attempt, &headers, &body);
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Err(LockerError::cancelled("Notebook rename was cancelled"));
                    }
                    _ = tokio::time::sleep(delay) => {}
                }

                attempt += 1;
                continue;
            }

            return Err(map_http_error(status, &body, false));
        }
    }

    /// Uploads an inline text/Markdown source via `POST /v1/{parent}/sources`.
    /// Automatically falls back to `upload_source_binary` if `content.len() > 1_000_000` bytes.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_source_text(
        &self,
        auth: &RequestAuth,
        notebook_name: &str,
        display_name: &str,
        mime_type: &str,
        content: &str,
        cancel: &CancellationToken,
        on_rate_limited: Option<&RateLimitCallback>,
    ) -> LockerResult<RemoteSource> {
        if content.len() > INLINE_TEXT_BYTE_CAP {
            return self
                .upload_source_binary(
                    auth,
                    notebook_name,
                    display_name,
                    mime_type,
                    content.as_bytes().to_vec(),
                    cancel,
                    on_rate_limited,
                )
                .await;
        }

        let parent = normalize_notebook_parent(notebook_name)?;
        let url = format!("{}/v1/{parent}/sources", self.base_url());
        let clean_name = display_name.trim();
        let effective_name = if clean_name.is_empty() {
            "Untitled.md"
        } else {
            clean_name
        };
        let effective_mime = if mime_type.trim().is_empty() {
            "text/markdown"
        } else {
            mime_type.trim()
        };

        let body = self
            .execute_raw_with_429_retry(true, false, cancel, on_rate_limited, || {
                let req =
                    Self::apply_auth(self.http.post(&url), auth).json(&CreateSourceTextBody {
                        display_name: effective_name,
                        mime_type: effective_mime,
                        text_content: TextContentBody { content },
                    });
                async move { req.send().await }
            })
            .await?;

        parse_remote_source_response(
            Some(&parent),
            None,
            Some(effective_name),
            Some(effective_mime),
            &body,
            "Failed to parse Gemini Notebook API response",
        )
    }

    /// Adds a public YouTube or web URL source via `POST /v1/{parent}/sources`.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_source_web(
        &self,
        auth: &RequestAuth,
        notebook_name: &str,
        display_name: &str,
        source_url: &str,
        cancel: &CancellationToken,
        on_rate_limited: Option<&RateLimitCallback>,
    ) -> LockerResult<RemoteSource> {
        let parent = normalize_notebook_parent(notebook_name)?;
        let url = format!("{}/v1/{parent}/sources", self.base_url());
        let clean_url = source_url.trim();
        if clean_url.is_empty() {
            return Err(LockerError::invalid_input("Source URL cannot be empty"));
        }
        let clean_name = display_name.trim();
        let effective_name = if clean_name.is_empty() {
            clean_url
        } else {
            clean_name
        };

        let body = self
            .execute_raw_with_429_retry(true, false, cancel, on_rate_limited, || {
                let req = Self::apply_auth(self.http.post(&url), auth).json(&CreateSourceWebBody {
                    display_name: effective_name,
                    web_content: WebContentBody { url: clean_url },
                });
                async move { req.send().await }
            })
            .await?;

        parse_remote_source_response(
            Some(&parent),
            None,
            Some(effective_name),
            None,
            &body,
            "Failed to parse Gemini Notebook API response",
        )
    }

    /// Uploads raw binary bytes via `POST /upload/v1/{parent}/sources:upload` using
    /// `X-Goog-Upload-Protocol: raw`, sanitized printable ASCII `X-Goog-Upload-File-Name`,
    /// and the exact `Content-Type` header.
    #[allow(clippy::too_many_arguments)]
    pub async fn upload_source_binary(
        &self,
        auth: &RequestAuth,
        notebook_name: &str,
        display_name: &str,
        mime_type: &str,
        bytes: Vec<u8>,
        cancel: &CancellationToken,
        on_rate_limited: Option<&RateLimitCallback>,
    ) -> LockerResult<RemoteSource> {
        if bytes.len() > MAX_BINARY_UPLOAD_BYTES {
            return Err(LockerError::invalid_input(format!(
                "Source \"{display_name}\" exceeds Gemini Notebook's 200 MiB file limit"
            )));
        }

        let parent = normalize_notebook_parent(notebook_name)?;
        let url = format!("{}/upload/v1/{parent}/sources:upload", self.base_url());
        let safe_filename = sanitize_upload_file_name(display_name);
        let effective_mime = if mime_type.trim().is_empty() {
            "application/octet-stream"
        } else {
            mime_type.trim()
        };
        let payload = Arc::new(bytes);

        let body = self
            .execute_raw_with_429_retry(true, false, cancel, on_rate_limited, || {
                let body_bytes = (*payload).clone();
                let req = Self::apply_auth(self.http.post(&url), auth)
                    .header(CONTENT_TYPE, effective_mime)
                    .header("X-Goog-Upload-Protocol", "raw")
                    .header("X-Goog-Upload-File-Name", &safe_filename)
                    .body(body_bytes);
                async move { req.send().await }
            })
            .await?;

        parse_upload_source_response(&parent, display_name, effective_mime, &body)
    }

    /// Fetches the current processing state of a remote source via `GET /v1/{source_name}`.
    pub async fn get_source(
        &self,
        auth: &RequestAuth,
        source_name: &str,
    ) -> LockerResult<RemoteSource> {
        let clean_name = source_name.trim().trim_start_matches('/');
        if clean_name.is_empty() {
            return Err(LockerError::invalid_input("Source resource name is empty"));
        }
        let url = format!("{}/v1/{clean_name}", self.base_url());

        let response = Self::apply_auth(self.http.get(&url), auth)
            .send()
            .await
            .map_err(|err| {
                LockerError::network("Failed to poll Gemini Notebook source status")
                    .with_details(err.to_string())
            })?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_http_error(status, &body, false));
        }

        let parent_hint = clean_name.split_once("/sources/").map(|(parent, _)| parent);
        parse_remote_source_response(
            parent_hint,
            Some(clean_name),
            None,
            None,
            &body,
            "Failed to parse get_source response",
        )
    }

    /// Polls `get_source` until the source leaves `PROCESSING` (`ACTIVE`, `FAILED`, or `DELETING`),
    /// or until `config.poll_timeout` / `cancel` fires.
    pub async fn poll_source_until_settled(
        &self,
        auth: &RequestAuth,
        source_name: &str,
        cancel: &CancellationToken,
    ) -> LockerResult<RemoteSource> {
        let deadline = Instant::now() + self.config.poll_timeout;
        loop {
            if cancel.is_cancelled() {
                return Err(LockerError::cancelled("Notebook export was cancelled"));
            }

            let source = self.get_source(auth, source_name).await?;
            if source.state != RemoteSourceState::Processing {
                return Ok(source);
            }

            let now = Instant::now();
            if now >= deadline {
                return Ok(source);
            }

            let sleep_for = self.config.poll_interval.min(deadline - now);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    return Err(LockerError::cancelled("Notebook export was cancelled"));
                }
                _ = tokio::time::sleep(sleep_for) => {}
            }
        }
    }

    /// Executes an API operation with transparent single-retry OAuth refresh on HTTP 401.
    pub async fn execute_with_auto_refresh<T, F, Fut>(
        oauth: &GoogleOAuthClient,
        db: &Database,
        credential_store: &dyn CredentialStore,
        cached_auth: &mut RequestAuth,
        mut op: F,
    ) -> LockerResult<T>
    where
        F: FnMut(RequestAuth) -> Fut,
        Fut: Future<Output = LockerResult<T>>,
    {
        match op(cached_auth.clone()).await {
            Ok(val) => Ok(val),
            Err(err) if is_auth_expired_error(&err) => {
                let refreshed = oauth
                    .get_valid_access_token(db, credential_store, true)
                    .await?;
                *cached_auth = RequestAuth::from(&refreshed);
                op(cached_auth.clone()).await
            }
            Err(err) => Err(err),
        }
    }

    async fn pace_write(&self, cancel: &CancellationToken) -> LockerResult<()> {
        if self.config.write_spacing.is_zero() {
            return Ok(());
        }

        let mut last_guard = self.last_write_at.lock().await;
        if let Some(prev) = *last_guard {
            let elapsed = prev.elapsed();
            if elapsed < self.config.write_spacing {
                let wait = self.config.write_spacing - elapsed;
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Err(LockerError::cancelled("Notebook export was cancelled"));
                    }
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        }
        *last_guard = Some(Instant::now());
        Ok(())
    }

    async fn execute_raw_with_429_retry<F, Fut>(
        &self,
        is_source_write: bool,
        is_account_level_call: bool,
        cancel: &CancellationToken,
        on_rate_limited: Option<&RateLimitCallback>,
        mut send_fn: F,
    ) -> LockerResult<String>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
    {
        let mut attempt = 0usize;
        loop {
            if cancel.is_cancelled() {
                return Err(LockerError::cancelled("Notebook export was cancelled"));
            }
            if is_source_write {
                self.pace_write(cancel).await?;
            }

            let response = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    return Err(LockerError::cancelled("Notebook export was cancelled"));
                }
                res = send_fn() => {
                    res.map_err(|err| {
                        LockerError::network("Gemini Notebook API request failed")
                            .with_details(err.to_string())
                    })?
                }
            };

            let status = response.status();
            let headers = response.headers().clone();
            let body = response.text().await.unwrap_or_default();

            if status.is_success() {
                return Ok(body);
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempt >= self.config.max_429_retries {
                    return Err(LockerError::network(
                        "Gemini Notebook is temporarily busy (rate limit exceeded). Retry shortly or save a Notebook Pack locally.",
                    )
                    .with_details(ERR_CODE_RATE_LIMITED));
                }

                let delay = self.compute_429_delay(attempt, &headers, &body);
                let wait_secs = delay.as_secs().max(1);
                if let Some(cb) = on_rate_limited {
                    cb(wait_secs);
                }

                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Err(LockerError::cancelled("Notebook export was cancelled"));
                    }
                    _ = tokio::time::sleep(delay) => {}
                }

                attempt += 1;
                continue;
            }

            return Err(map_http_error(status, &body, is_account_level_call));
        }
    }

    async fn execute_with_429_retry<T, F, Fut>(
        &self,
        is_source_write: bool,
        is_account_level_call: bool,
        cancel: &CancellationToken,
        on_rate_limited: Option<&RateLimitCallback>,
        send_fn: F,
    ) -> LockerResult<T>
    where
        T: for<'de> Deserialize<'de>,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
    {
        let body = self
            .execute_raw_with_429_retry(
                is_source_write,
                is_account_level_call,
                cancel,
                on_rate_limited,
                send_fn,
            )
            .await?;

        serde_json::from_str::<T>(&body).map_err(|err| {
            parse_error_with_snippet("Failed to parse Gemini Notebook API response", err, &body)
        })
    }

    fn compute_429_delay(&self, attempt: usize, headers: &HeaderMap, body: &str) -> Duration {
        if let Some(server_delay) = parse_retry_delay(headers, body) {
            return server_delay.min(MAX_RETRY_DELAY);
        }

        let base = self
            .config
            .backoff_schedule
            .get(attempt)
            .or_else(|| self.config.backoff_schedule.last())
            .copied()
            .unwrap_or(Duration::from_secs(5));

        if !self.config.enable_jitter || base.is_zero() {
            return base.min(MAX_RETRY_DELAY);
        }

        // Add up to 15% positive jitter using OS CSPRNG
        let mut rand_byte = [0u8; 1];
        OsRng.fill_bytes(&mut rand_byte);
        let jitter_fraction = (rand_byte[0] as f64) / 255.0 * 0.15;
        let jitter_ms = (base.as_millis() as f64 * jitter_fraction) as u64;
        (base + Duration::from_millis(jitter_ms)).min(MAX_RETRY_DELAY)
    }
}

/// Parses Google's `RetryInfo.retryDelay` from JSON error `details[]`, falling back to the
/// HTTP `Retry-After` header.
pub fn parse_retry_delay(headers: &HeaderMap, body: &str) -> Option<Duration> {
    if let Ok(json) = serde_json::from_str::<Value>(body) {
        if let Some(details) = json
            .get("error")
            .and_then(|e| e.get("details"))
            .and_then(Value::as_array)
        {
            for item in details {
                let type_url = item.get("@type").and_then(Value::as_str).unwrap_or("");
                if type_url.ends_with("RetryInfo") || item.get("retryDelay").is_some() {
                    if let Some(delay_str) = item.get("retryDelay").and_then(Value::as_str) {
                        if let Some(dur) = parse_protobuf_duration_str(delay_str) {
                            return Some(dur);
                        }
                    }
                }
            }
        }
    }

    if let Some(retry_after) = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        if let Ok(secs) = retry_after.parse::<u64>() {
            return Some(Duration::from_secs(secs));
        }
    }

    None
}

/// Parses a protobuf JSON duration string such as `"1s"`, `"15s"`, or `"0.25s"`.
pub fn parse_protobuf_duration_str(raw: &str) -> Option<Duration> {
    let trimmed = raw.trim();
    let num_str = trimmed.strip_suffix('s')?;
    let secs: f64 = num_str.parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    Some(Duration::from_secs_f64(secs))
}

fn map_http_error(status: StatusCode, body: &str, is_account_level_call: bool) -> LockerError {
    if status == StatusCode::UNAUTHORIZED {
        return LockerError::auth_required(
            "Your Google session expired. Please reconnect your @gmail.com account.",
        )
        .with_details(ERR_CODE_AUTH_EXPIRED);
    }

    if status == StatusCode::FORBIDDEN {
        let upper = body.to_ascii_uppercase();
        if upper.contains(ERR_CODE_WORKSPACE_NOT_SUPPORTED) || upper.contains("WORKSPACE_ACCOUNT") {
            return LockerError::auth_required(
                "Google Workspace and .edu accounts are not supported by the Gemini Notebook preview API. Please sign in with a personal @gmail.com account.",
            )
            .with_details(ERR_CODE_WORKSPACE_NOT_SUPPORTED);
        }
        return LockerError::auth_required(
            "Access to Gemini Notebook was denied (HTTP 403). Verify you are signed in with a personal @gmail.com account.",
        )
        .with_details(extract_google_error_message(body));
    }

    if status == StatusCode::NOT_FOUND && is_account_level_call {
        return LockerError::auth_required(
            "Your Google account has not been initialized for Gemini Notebook yet. Visit https://notebook.google.com once in your browser, then try again.",
        )
        .with_details(ERR_CODE_ACCOUNT_UNINITIALIZED);
    }

    let detail = extract_google_error_message(body);
    LockerError::network(format!(
        "Gemini Notebook API returned HTTP {}: {}",
        status.as_u16(),
        detail
    ))
    .with_details(format!("HTTP {}", status.as_u16()))
}

fn extract_google_error_message(body: &str) -> String {
    if let Ok(json) = serde_json::from_str::<Value>(body) {
        if let Some(msg) = json
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
        {
            return msg.trim().to_string();
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "Empty error response".to_string()
    } else {
        truncate_chars(trimmed, 240)
    }
}

const MAX_ERROR_BODY_SNIPPET_CHARS: usize = 300;

/// Tolerantly parses Google's `POST /upload/v1/{parent}/sources:upload` (`UploadSourceResponse`)
/// across all known API shapes:
/// - `{ "sourceId": { "id": "<uuid>" } }`
/// - `{ "sourceId": "<uuid>" }`
/// - `{ "source": { "name": "...", ... } }`
/// - `{ "sources": [ { "name": "...", ... } ] }`
/// - `{ "name": "notebooks/.../sources/...", ... }` (direct `RemoteSource`)
/// - `{ "id": "<uuid>", ... }`
///
/// Reconstructs `name = format!("{parent}/sources/{id}")` when only `sourceId` / `id` is returned.
pub fn parse_upload_source_response(
    parent: &str,
    display_name: &str,
    mime_type: &str,
    body: &str,
) -> LockerResult<RemoteSource> {
    let normalized_parent = normalize_notebook_parent(parent)?;
    parse_remote_source_response(
        Some(&normalized_parent),
        None,
        non_empty_trimmed(display_name),
        non_empty_trimmed(mime_type),
        body,
        "Failed to parse Gemini Notebook upload source response",
    )
}

fn parse_remote_source_response(
    parent: Option<&str>,
    fallback_name: Option<&str>,
    fallback_display_name: Option<&str>,
    fallback_mime_type: Option<&str>,
    body: &str,
    context: &str,
) -> LockerResult<RemoteSource> {
    let value: Value =
        serde_json::from_str(body).map_err(|err| parse_error_with_snippet(context, err, body))?;

    let Some(root_obj) = value.as_object() else {
        return Err(parse_error_with_snippet(
            context,
            "expected JSON object in response body",
            body,
        ));
    };

    let (target, outer) = if let Some(source_val) = root_obj.get("source") {
        let Some(inner) = source_val.as_object() else {
            return Err(parse_error_with_snippet(
                context,
                "`source` field was not a JSON object",
                body,
            ));
        };
        (inner, Some(root_obj))
    } else if let Some(sources_val) = root_obj.get("sources") {
        let Some(arr) = sources_val.as_array() else {
            return Err(parse_error_with_snippet(
                context,
                "`sources` field was not a JSON array",
                body,
            ));
        };
        let Some(first) = arr.first() else {
            return Err(parse_error_with_snippet(
                context,
                "`sources` array was empty",
                body,
            ));
        };
        let Some(inner) = first.as_object() else {
            return Err(parse_error_with_snippet(
                context,
                "first element of `sources` array was not a JSON object",
                body,
            ));
        };
        (inner, Some(root_obj))
    } else {
        (root_obj, None)
    };

    let explicit_name = extract_source_name(target, parent)
        .or_else(|| outer.and_then(|o| extract_source_name(o, parent)));
    let state_opt = extract_source_state(target).or_else(|| outer.and_then(extract_source_state));
    let error = extract_source_error(target).or_else(|| outer.and_then(extract_source_error));

    let name = match explicit_name {
        Some(n) => n,
        None => match fallback_name {
            Some(fb) if state_opt.is_some() || error.is_some() => fb.to_string(),
            _ => {
                return Err(parse_error_with_snippet(
                    context,
                    "missing source `name`, `sourceId`, or `id` field",
                    body,
                ));
            }
        },
    };

    let display_name = extract_str_field(target, &["displayName", "display_name", "title"])
        .or_else(|| {
            outer.and_then(|o| extract_str_field(o, &["displayName", "display_name", "title"]))
        })
        .or_else(|| fallback_display_name.map(str::to_string));

    let mime_type = extract_str_field(target, &["mimeType", "mime_type"])
        .or_else(|| outer.and_then(|o| extract_str_field(o, &["mimeType", "mime_type"])))
        .or_else(|| fallback_mime_type.map(str::to_string));

    Ok(RemoteSource {
        name,
        display_name,
        mime_type,
        state: state_opt.unwrap_or(RemoteSourceState::Unknown),
        error,
    })
}

fn extract_source_name(
    obj: &serde_json::Map<String, Value>,
    parent: Option<&str>,
) -> Option<String> {
    if let Some(raw_name) = obj.get("name").and_then(Value::as_str) {
        if let Some(normalized) = normalize_source_resource_name(parent, raw_name) {
            return Some(normalized);
        }
    }

    for key in ["sourceId", "source_id", "id"] {
        if let Some(val) = obj.get(key) {
            if let Some(raw_id) = extract_id_or_name_value(val) {
                if let Some(normalized) = normalize_source_resource_name(parent, raw_id) {
                    return Some(normalized);
                }
            }
        }
    }

    None
}

fn extract_id_or_name_value(val: &Value) -> Option<&str> {
    match val {
        Value::String(s) => non_empty_trimmed(s),
        Value::Object(map) => map
            .get("name")
            .and_then(Value::as_str)
            .and_then(non_empty_trimmed)
            .or_else(|| {
                map.get("id")
                    .and_then(Value::as_str)
                    .and_then(non_empty_trimmed)
            }),
        _ => None,
    }
}

fn normalize_source_resource_name(parent: Option<&str>, raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("/sources/") {
        return Some(trimmed.to_string());
    }
    let clean_id = trimmed
        .strip_prefix("sources/")
        .unwrap_or(trimmed)
        .trim_matches('/');
    if clean_id.is_empty() {
        return None;
    }
    if let Some(p) = parent.and_then(non_empty_trimmed) {
        let normalized_parent = p.trim_matches('/');
        Some(format!("{normalized_parent}/sources/{clean_id}"))
    } else if trimmed.starts_with("sources/") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn extract_source_state(obj: &serde_json::Map<String, Value>) -> Option<RemoteSourceState> {
    if let Some(raw) = obj.get("state").and_then(Value::as_str) {
        return Some(parse_remote_source_state_str(raw));
    }
    if let Some(raw) = obj.get("status").and_then(Value::as_str) {
        return Some(parse_remote_source_state_str(raw));
    }
    if let Some(raw) = obj
        .get("settings")
        .and_then(Value::as_object)
        .and_then(|s| s.get("status"))
        .and_then(Value::as_str)
    {
        return Some(parse_remote_source_state_str(raw));
    }
    None
}

fn parse_remote_source_state_str(raw: &str) -> RemoteSourceState {
    match raw.trim().to_ascii_uppercase().as_str() {
        "PROCESSING" | "SOURCE_STATUS_PROCESSING" | "IN_PROGRESS" | "PENDING" => {
            RemoteSourceState::Processing
        }
        "ACTIVE"
        | "COMPLETE"
        | "COMPLETED"
        | "READY"
        | "SOURCE_STATUS_COMPLETE"
        | "SOURCE_STATUS_READY" => RemoteSourceState::Active,
        "FAILED" | "ERROR" | "SOURCE_STATUS_ERROR" | "SOURCE_STATUS_FAILED" => {
            RemoteSourceState::Failed
        }
        "DELETING" | "DELETED" => RemoteSourceState::Deleting,
        _ => RemoteSourceState::Unknown,
    }
}

fn extract_source_error(obj: &serde_json::Map<String, Value>) -> Option<RemoteSourceError> {
    if let Some(err_val) = obj.get("error").filter(|v| !v.is_null()) {
        if let Ok(parsed) = serde_json::from_value::<RemoteSourceError>(err_val.clone()) {
            if parsed.code.is_some() || parsed.message.is_some() {
                return Some(parsed);
            }
        } else if let Some(msg) = err_val.as_str().and_then(non_empty_trimmed) {
            return Some(RemoteSourceError {
                code: None,
                message: Some(msg.to_string()),
            });
        }
    }

    if let Some(reason) = obj
        .get("settings")
        .and_then(Value::as_object)
        .and_then(|s| s.get("failureReason"))
        .and_then(Value::as_str)
        .and_then(non_empty_trimmed)
    {
        return Some(RemoteSourceError {
            code: None,
            message: Some(reason.to_string()),
        });
    }

    None
}

fn extract_str_field(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(val) = obj
            .get(*key)
            .and_then(Value::as_str)
            .and_then(non_empty_trimmed)
        {
            return Some(val.to_string());
        }
    }
    None
}

fn non_empty_trimmed(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn safe_response_snippet(body: &str, max_chars: usize) -> String {
    let sanitized: String = body
        .trim()
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(max_chars)
        .collect();
    if sanitized.is_empty() {
        "<empty>".to_string()
    } else {
        sanitized
    }
}

fn parse_error_with_snippet(context: &str, err_msg: impl fmt::Display, body: &str) -> LockerError {
    let snippet = safe_response_snippet(body, MAX_ERROR_BODY_SNIPPET_CHARS);
    let details = format!("{err_msg}; response snippet: {snippet}");
    LockerError::internal(format!("{context}: {details}")).with_details(details)
}

fn normalize_notebook_parent(notebook_name: &str) -> LockerResult<String> {
    let trimmed = notebook_name.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(LockerError::invalid_input(
            "Remote notebook name cannot be empty",
        ));
    }
    if trimmed.starts_with("notebooks/") || trimmed.contains("/notebooks/") {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("notebooks/{trimmed}"))
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::HeaderMap as AxumHeaderMap;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use chrono::Utc;
    use serde_json::json;
    use tokio::net::TcpListener;

    use crate::auth::types::{
        GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID, GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
        GEMINI_NOTEBOOK_PLATFORM,
    };
    use crate::auth::{MemoryCredentialStore, StoredCredential};
    use crate::db::{gemini_account_id_for_email, GeminiAccountRecord};
    use crate::error::LockerErrorCode;
    use crate::models::GeminiPlanTier;
    use crate::notebook::oauth::GoogleOAuthEndpoints;

    type RecordedRequestHeaders = Vec<(String, Vec<(String, String)>)>;

    #[derive(Clone, Default)]
    struct MockApiState {
        recorded_headers: Arc<Mutex<RecordedRequestHeaders>>,
        upload_attempts: Arc<AtomicUsize>,
        fail_429_count: Arc<AtomicUsize>,
        retry_delay_str: Arc<Mutex<Option<String>>>,
        poll_count: Arc<AtomicUsize>,
        fail_first_401: Arc<AtomicUsize>,
        notebook_create_error: Arc<Mutex<Option<(StatusCode, Value)>>>,
        binary_uploads_seen: Arc<AtomicUsize>,
        last_upload_filename: Arc<Mutex<Option<String>>>,
        last_upload_content_type: Arc<Mutex<Option<String>>>,
    }

    fn capture_headers(headers: &AxumHeaderMap) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().unwrap_or("").to_string(),
                )
            })
            .collect()
    }

    async fn spawn_mock_notebook_server(state: MockApiState) -> String {
        let app = Router::new()
            .route(
                "/v1/notebooks",
                get(|State(st): State<MockApiState>, headers: AxumHeaderMap| async move {
                    st.recorded_headers
                        .lock()
                        .unwrap()
                        .push(("GET /v1/notebooks".into(), capture_headers(&headers)));
                    (
                        StatusCode::OK,
                        Json(json!({
                            "notebooks": [{
                                "name": "notebooks/nb-existing-1",
                                "displayName": "Existing Notebook"
                            }]
                        })),
                    )
                })
                .post(
                    |State(st): State<MockApiState>,
                     headers: AxumHeaderMap,
                     Json(body): Json<Value>| async move {
                        st.recorded_headers
                            .lock()
                            .unwrap()
                            .push(("POST /v1/notebooks".into(), capture_headers(&headers)));
                        if st.fail_first_401.load(Ordering::SeqCst) > 0 {
                            let prev = st.fail_first_401.fetch_sub(1, Ordering::SeqCst);
                            if prev > 0 {
                                return (
                                    StatusCode::UNAUTHORIZED,
                                    Json(json!({ "error": { "code": 401, "message": "Token expired" } })),
                                );
                            }
                        }
                        if let Some((code, err_body)) =
                            st.notebook_create_error.lock().unwrap().clone()
                        {
                            return (code, Json(err_body));
                        }
                        let title = body
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("Untitled");
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": "notebooks/550e8400-e29b-41d4-a716-446655440000",
                                "displayName": title
                            })),
                        )
                    },
                ),
            )
            .route(
                "/v1/notebooks/{nb_id}/sources",
                post(
                    |State(st): State<MockApiState>,
                     Path(nb_id): Path<String>,
                     headers: AxumHeaderMap,
                     Json(body): Json<Value>| async move {
                        st.recorded_headers.lock().unwrap().push((
                            format!("POST /v1/notebooks/{nb_id}/sources"),
                            capture_headers(&headers),
                        ));
                        let attempt = st.upload_attempts.fetch_add(1, Ordering::SeqCst);
                        let fail_limit = st.fail_429_count.load(Ordering::SeqCst);
                        if attempt < fail_limit {
                            let retry_delay = st.retry_delay_str.lock().unwrap().clone();
                            let details = match retry_delay {
                                Some(d) => json!([{
                                    "@type": "type.googleapis.com/google.rpc.RetryInfo",
                                    "retryDelay": d
                                }]),
                                None => json!([]),
                            };
                            return (
                                StatusCode::TOO_MANY_REQUESTS,
                                Json(json!({
                                    "error": {
                                        "code": 429,
                                        "message": "Quota exceeded",
                                        "status": "RESOURCE_EXHAUSTED",
                                        "details": details
                                    }
                                })),
                            );
                        }
                        let title = body
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("Source");
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}/sources/src-text-1"),
                                "displayName": title,
                                "state": "ACTIVE"
                            })),
                        )
                    },
                ),
            )
            .route(
                "/upload/v1/notebooks/{nb_id}/sources:upload",
                post(
                    |State(st): State<MockApiState>,
                     Path(nb_id): Path<String>,
                     headers: AxumHeaderMap,
                     _body: Bytes| async move {
                        st.recorded_headers.lock().unwrap().push((
                            format!("POST /upload/v1/notebooks/{nb_id}/sources:upload"),
                            capture_headers(&headers),
                        ));
                        st.binary_uploads_seen.fetch_add(1, Ordering::SeqCst);
                        *st.last_upload_filename.lock().unwrap() = headers
                            .get("x-goog-upload-file-name")
                            .and_then(|v| v.to_str().ok())
                            .map(ToOwned::to_owned);
                        *st.last_upload_content_type.lock().unwrap() = headers
                            .get("content-type")
                            .and_then(|v| v.to_str().ok())
                            .map(ToOwned::to_owned);
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}/sources/src-bin-1"),
                                "state": "PROCESSING"
                            })),
                        )
                    },
                ),
            )
            .route(
                "/v1/notebooks/{nb_id}/sources/{src_id}",
                get(
                    |State(st): State<MockApiState>,
                     Path((nb_id, src_id)): Path<(String, String)>,
                     headers: AxumHeaderMap| async move {
                        st.recorded_headers.lock().unwrap().push((
                            format!("GET /v1/notebooks/{nb_id}/sources/{src_id}"),
                            capture_headers(&headers),
                        ));
                        let count = st.poll_count.fetch_add(1, Ordering::SeqCst);
                        let state_str = if count == 0 { "PROCESSING" } else { "ACTIVE" };
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}/sources/{src_id}"),
                                "state": state_str
                            })),
                        )
                    },
                ),
            )
            .route(
                "/token",
                post(|| async {
                    (
                        StatusCode::OK,
                        Json(json!({
                            "access_token": "fresh-after-401-token",
                            "expires_in": 3600,
                            "token_type": "Bearer"
                        })),
                    )
                }),
            )
            .with_state(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[test]
    fn upload_filename_sanitizes_to_printable_ascii_within_200_chars() {
        assert_eq!(
            sanitize_upload_file_name("Module 01 — Intro\r\nSlides (é).pdf"),
            "Module 01 - IntroSlides (_).pdf"
        );
        assert_eq!(sanitize_upload_file_name("\r\n\t   "), "source.bin");
        let long_name = "a".repeat(260);
        let sanitized = sanitize_upload_file_name(&long_name);
        assert_eq!(sanitized.len(), 200);
        assert!(sanitized.bytes().all(|b| (0x20..=0x7E).contains(&b)));
    }

    #[test]
    fn retry_delay_parses_google_retry_info_and_retry_after() {
        let empty = HeaderMap::new();
        let body = r#"{"error":{"code":429,"details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"1.5s"}]}}"#;
        assert_eq!(
            parse_retry_delay(&empty, body),
            Some(Duration::from_millis(1500))
        );

        let mut hdrs = HeaderMap::new();
        hdrs.insert(RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(parse_retry_delay(&hdrs, "{}"), Some(Duration::from_secs(7)));
    }

    #[tokio::test]
    async fn client_omits_quota_project_header_by_default_and_sends_when_set() {
        let state = MockApiState::default();
        let base_url = spawn_mock_notebook_server(state.clone()).await;
        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let cancel = CancellationToken::new();

        // 1. Default auth (custom_quota_project_id = None): ZERO x-goog-user-project headers
        let default_auth = RequestAuth {
            access_token: "tok-default".into(),
            custom_quota_project_id: None,
        };
        let list = client.list_notebooks(&default_auth, None).await.unwrap();
        assert_eq!(list.len(), 1);
        let nb = client
            .create_notebook(&default_auth, "CS 101", &cancel, None)
            .await
            .unwrap();
        assert_eq!(
            nb.web_url(),
            "https://notebook.google.com/notebook/550e8400-e29b-41d4-a716-446655440000"
        );
        let _text = client
            .create_source_text(
                &default_auth,
                &nb.name,
                "Syllabus.md",
                "text/markdown",
                "# Syllabus",
                &cancel,
                None,
            )
            .await
            .unwrap();
        let _web = client
            .create_source_web(
                &default_auth,
                &nb.name,
                "Lecture Video",
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                &cancel,
                None,
            )
            .await
            .unwrap();
        let bin = client
            .upload_source_binary(
                &default_auth,
                &nb.name,
                "Lecture 01 — Notes\r\n.pdf",
                "application/pdf",
                b"%PDF-1.4".to_vec(),
                &cancel,
                None,
            )
            .await
            .unwrap();
        assert_eq!(bin.state, RemoteSourceState::Processing);

        let settled = client
            .poll_source_until_settled(&default_auth, &bin.name, &cancel)
            .await
            .unwrap();
        assert_eq!(settled.state, RemoteSourceState::Active);

        // Verify raw upload headers
        assert_eq!(
            state.last_upload_filename.lock().unwrap().as_deref(),
            Some("Lecture 01 - Notes.pdf")
        );
        assert_eq!(
            state.last_upload_content_type.lock().unwrap().as_deref(),
            Some("application/pdf")
        );

        let recorded = state.recorded_headers.lock().unwrap().clone();
        assert!(recorded.len() >= 6);
        for (endpoint, hdrs) in &recorded {
            assert!(
                !hdrs.iter().any(|(k, _)| k == "x-goog-user-project"),
                "Endpoint {endpoint} unexpectedly sent x-goog-user-project: {hdrs:?}"
            );
            assert!(
                hdrs.iter()
                    .any(|(k, v)| k == "authorization" && v == "Bearer tok-default"),
                "Endpoint {endpoint} missing Bearer auth"
            );
        }

        // 2. Explicit custom_quota_project_id: header MUST be present
        state.recorded_headers.lock().unwrap().clear();
        let custom_auth = RequestAuth {
            access_token: "tok-custom".into(),
            custom_quota_project_id: Some("user-byo-proj".into()),
        };
        let _ = client.list_notebooks(&custom_auth, Some(1)).await.unwrap();
        let custom_recorded = state.recorded_headers.lock().unwrap().clone();
        assert!(custom_recorded[0]
            .1
            .iter()
            .any(|(k, v)| k == "x-goog-user-project" && v == "user-byo-proj"));
    }

    #[tokio::test]
    async fn create_source_text_auto_falls_back_to_binary_upload_over_1mb() {
        let state = MockApiState::default();
        let base_url = spawn_mock_notebook_server(state.clone()).await;
        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let auth = RequestAuth {
            access_token: "tok".into(),
            custom_quota_project_id: None,
        };

        let huge_markdown = "x".repeat(INLINE_TEXT_BYTE_CAP + 10);
        let src = client
            .create_source_text(
                &auth,
                "notebooks/nb-1",
                "Huge Digest.md",
                "text/markdown",
                &huge_markdown,
                &CancellationToken::new(),
                None,
            )
            .await
            .unwrap();

        assert_eq!(state.binary_uploads_seen.load(Ordering::SeqCst), 1);
        assert_eq!(
            state.last_upload_content_type.lock().unwrap().as_deref(),
            Some("text/markdown")
        );
        assert!(src.name.ends_with("/sources/src-bin-1"));
    }

    #[tokio::test]
    async fn retries_429_with_retry_info_and_notifies_callback() {
        let state = MockApiState::default();
        state.fail_429_count.store(1, Ordering::SeqCst);
        *state.retry_delay_str.lock().unwrap() = Some("0.05s".into());
        let base_url = spawn_mock_notebook_server(state.clone()).await;
        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let auth = RequestAuth {
            access_token: "tok".into(),
            custom_quota_project_id: None,
        };

        let waits = Arc::new(Mutex::new(Vec::<u64>::new()));
        let waits_cb = Arc::clone(&waits);
        let cb = move |secs: u64| {
            waits_cb.lock().unwrap().push(secs);
        };

        let src = client
            .create_source_text(
                &auth,
                "notebooks/nb-1",
                "Notes.md",
                "text/markdown",
                "# Notes",
                &CancellationToken::new(),
                Some(&cb),
            )
            .await
            .unwrap();

        assert_eq!(src.state, RemoteSourceState::Active);
        assert_eq!(state.upload_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(*waits.lock().unwrap(), vec![1]);
    }

    #[tokio::test]
    async fn maps_403_workspace_404_uninitialized_and_auto_refreshes_401() {
        let state = MockApiState::default();
        let base_url = spawn_mock_notebook_server(state.clone()).await;
        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let cancel = CancellationToken::new();
        let auth = RequestAuth {
            access_token: "tok".into(),
            custom_quota_project_id: None,
        };

        // 403 WORKSPACE_ACCOUNT_NOT_SUPPORTED
        *state.notebook_create_error.lock().unwrap() = Some((
            StatusCode::FORBIDDEN,
            json!({ "error": { "code": 403, "message": "WORKSPACE_ACCOUNT_NOT_SUPPORTED" } }),
        ));
        let err403 = client
            .create_notebook(&auth, "CS 101", &cancel, None)
            .await
            .unwrap_err();
        assert_eq!(err403.code(), LockerErrorCode::AuthRequired);
        assert_eq!(
            classify_error_code(&err403).as_deref(),
            Some(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
        );

        // 404 Account not initialized
        *state.notebook_create_error.lock().unwrap() = Some((
            StatusCode::NOT_FOUND,
            json!({ "error": { "code": 404, "message": "User not provisioned" } }),
        ));
        let err404 = client
            .create_notebook(&auth, "CS 101", &cancel, None)
            .await
            .unwrap_err();
        assert_eq!(err404.code(), LockerErrorCode::AuthRequired);
        assert_eq!(
            classify_error_code(&err404).as_deref(),
            Some(ERR_CODE_ACCOUNT_UNINITIALIZED)
        );

        // 401 -> transparent single refresh + retry
        *state.notebook_create_error.lock().unwrap() = None;
        state.fail_first_401.store(1, Ordering::SeqCst);

        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        store
            .save_platform(
                GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
                GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
                &StoredCredential::GoogleOAuthClientConfig {
                    client_id: "test-client-id-1".into(),
                    client_secret: "test-client-secret-1".into(),
                    quota_project_id: None,
                },
            )
            .unwrap();
        let acct_id = gemini_account_id_for_email("bob@gmail.com");
        db.upsert_gemini_account(&GeminiAccountRecord {
            id: acct_id.clone(),
            email: "bob@gmail.com".into(),
            display_name: Some("Bob".into()),
            avatar_url: None,
            plan_tier: GeminiPlanTier::Free,
            is_disconnected: false,
            session_expired: false,
            last_verified_at: Some(Utc::now().to_rfc3339()),
            created_at: Utc::now().to_rfc3339(),
        })
        .unwrap();
        store
            .save_platform(
                GEMINI_NOTEBOOK_PLATFORM,
                &acct_id,
                &StoredCredential::GoogleOAuth {
                    access_token: "stale-token".into(),
                    refresh_token: "valid-refresh".into(),
                    expires_at: Some((Utc::now() + chrono::Duration::seconds(600)).to_rfc3339()),
                    scopes: vec!["openid".into()],
                    email: "bob@gmail.com".into(),
                },
            )
            .unwrap();

        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();
        let mut req_auth = RequestAuth {
            access_token: "stale-token".into(),
            custom_quota_project_id: None,
        };

        let nb = GeminiNotebookClient::execute_with_auto_refresh(
            &oauth,
            &db,
            &store,
            &mut req_auth,
            |a| {
                let c = client.clone();
                let tok = cancel.clone();
                async move {
                    c.create_notebook(&a, "Refreshed Notebook", &tok, None)
                        .await
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(nb.display_name.as_deref(), Some("Refreshed Notebook"));
        assert_eq!(req_auth.access_token, "fresh-after-401-token");
    }

    #[tokio::test]
    async fn cancellation_aborts_429_sleep_cooperatively() {
        let state = MockApiState::default();
        state.fail_429_count.store(5, Ordering::SeqCst);
        *state.retry_delay_str.lock().unwrap() = Some("30s".into());
        let base_url = spawn_mock_notebook_server(state).await;
        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let auth = RequestAuth {
            access_token: "tok".into(),
            custom_quota_project_id: None,
        };

        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            cancel_clone.cancel();
        });

        let started = Instant::now();
        let err = client
            .create_source_text(
                &auth,
                "notebooks/nb-1",
                "Slow.md",
                "text/markdown",
                "# Slow",
                &cancel,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn parse_upload_source_response_handles_all_google_api_shapes() {
        // 1. Nested `{ "sourceId": { "id": "src-1" } }` (Google Notebook v1 UploadSourceResponse)
        let s1 = parse_upload_source_response(
            "notebooks/nb-1",
            "Lecture 01 - Foundations.pdf",
            "application/pdf",
            r#"{"sourceId":{"id":"src-1"}}"#,
        )
        .unwrap();
        assert_eq!(s1.name, "notebooks/nb-1/sources/src-1");
        assert_eq!(
            s1.display_name.as_deref(),
            Some("Lecture 01 - Foundations.pdf")
        );
        assert_eq!(s1.mime_type.as_deref(), Some("application/pdf"));
        assert_eq!(s1.state, RemoteSourceState::Unknown);
        assert_eq!(s1.error, None);

        // 2. Flat `{ "sourceId": "src-2" }` (also bare parent normalization)
        let s2 = parse_upload_source_response(
            "nb-1",
            "Notes.pdf",
            "application/pdf",
            r#"{"sourceId":"src-2","state":"PROCESSING"}"#,
        )
        .unwrap();
        assert_eq!(s2.name, "notebooks/nb-1/sources/src-2");
        assert_eq!(s2.display_name.as_deref(), Some("Notes.pdf"));
        assert_eq!(s2.state, RemoteSourceState::Processing);

        // 3. Wrapped `{ "source": { "name": "...", ... } }`
        let s3 = parse_upload_source_response(
            "notebooks/nb-1",
            "Fallback.pdf",
            "application/pdf",
            r#"{"source":{"name":"notebooks/nb-1/sources/src-3","displayName":"Slides.pdf","mimeType":"application/pdf","state":"PROCESSING"}}"#,
        )
        .unwrap();
        assert_eq!(s3.name, "notebooks/nb-1/sources/src-3");
        assert_eq!(s3.display_name.as_deref(), Some("Slides.pdf"));
        assert_eq!(s3.mime_type.as_deref(), Some("application/pdf"));
        assert_eq!(s3.state, RemoteSourceState::Processing);

        // 4. Batch wrapper `{ "sources": [ { "name": "...", ... } ] }`
        let s4 = parse_upload_source_response(
            "notebooks/nb-1",
            "Fallback.pdf",
            "application/pdf",
            r#"{"sources":[{"name":"notebooks/nb-1/sources/src-4","displayName":"Batch.pdf","state":"ACTIVE"}]}"#,
        )
        .unwrap();
        assert_eq!(s4.name, "notebooks/nb-1/sources/src-4");
        assert_eq!(s4.display_name.as_deref(), Some("Batch.pdf"));
        assert_eq!(s4.mime_type.as_deref(), Some("application/pdf"));
        assert_eq!(s4.state, RemoteSourceState::Active);

        // 5. Direct `RemoteSource` `{ "name": "notebooks/.../sources/...", ... }`
        let s5 = parse_upload_source_response(
            "notebooks/nb-1",
            "Fallback.pdf",
            "application/pdf",
            r#"{"name":"notebooks/nb-1/sources/src-5","displayName":"Direct.pdf","mimeType":"application/pdf","state":"FAILED","error":{"code":3,"message":"Corrupt PDF"}}"#,
        )
        .unwrap();
        assert_eq!(s5.name, "notebooks/nb-1/sources/src-5");
        assert_eq!(s5.display_name.as_deref(), Some("Direct.pdf"));
        assert_eq!(s5.state, RemoteSourceState::Failed);
        assert_eq!(
            s5.error,
            Some(RemoteSourceError {
                code: Some(3),
                message: Some("Corrupt PDF".into()),
            })
        );

        // 6. Bare `{ "id": "<uuid>", ... }`
        let s6 = parse_upload_source_response(
            "notebooks/nb-1",
            "Fallback.pdf",
            "application/pdf",
            r#"{"id":"src-6","displayName":"IdOnly.pdf","state":"ACTIVE"}"#,
        )
        .unwrap();
        assert_eq!(s6.name, "notebooks/nb-1/sources/src-6");
        assert_eq!(s6.display_name.as_deref(), Some("IdOnly.pdf"));
        assert_eq!(s6.state, RemoteSourceState::Active);

        // 7. Nested `{ "source": { "sourceId": { "id": "..." }, "title": "...", "settings": { "status": "SOURCE_STATUS_COMPLETE" } } }`
        let s7 = parse_upload_source_response(
            "notebooks/nb-1",
            "Fallback.pdf",
            "application/pdf",
            r#"{"source":{"sourceId":{"id":"notebooks/nb-1/sources/src-7"},"title":"Nested.pdf","settings":{"status":"SOURCE_STATUS_COMPLETE"}}}"#,
        )
        .unwrap();
        assert_eq!(s7.name, "notebooks/nb-1/sources/src-7");
        assert_eq!(s7.display_name.as_deref(), Some("Nested.pdf"));
        assert_eq!(s7.state, RemoteSourceState::Active);
    }

    #[test]
    fn parse_upload_source_response_errors_include_reason_and_truncated_snippet() {
        let long_garbage = format!("<html>\n\t{}</html>", "X".repeat(500));
        let err = parse_upload_source_response(
            "notebooks/nb-1",
            "Lecture.pdf",
            "application/pdf",
            &long_garbage,
        )
        .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::Internal);
        let details = err.to_payload().details.expect("error details present");
        assert!(
            details.contains("expected value"),
            "details should include serde error: {details}"
        );
        assert!(
            details.contains("<html>"),
            "details should include response snippet: {details}"
        );
        let (_, snippet) = details
            .split_once("response snippet: ")
            .expect("details should contain response snippet marker");
        assert!(
            snippet.chars().count() <= MAX_ERROR_BODY_SNIPPET_CHARS,
            "snippet exceeded 300 chars: {}",
            snippet.chars().count()
        );
        assert!(
            !snippet.chars().any(char::is_control),
            "snippet must sanitize control characters: {snippet:?}"
        );

        let missing_err = parse_upload_source_response(
            "notebooks/nb-1",
            "Lecture.pdf",
            "application/pdf",
            r#"{"sources":[]}"#,
        )
        .unwrap_err();
        let missing_details = missing_err.to_payload().details.expect("details");
        assert!(missing_details.contains("empty"));
        assert!(missing_details.contains(r#"{"sources":[]}"#));
    }

    #[tokio::test]
    async fn client_handles_upload_source_id_wrapper_and_diagnoses_malformed_json() {
        let app = Router::new()
            .route(
                "/upload/v1/notebooks/{nb_id}/sources:upload",
                post(|| async {
                    (
                        StatusCode::OK,
                        Json(json!({
                            "sourceId": { "id": "src-enterprise-42" }
                        })),
                    )
                }),
            )
            .route(
                "/v1/notebooks/{nb_id}/sources/{src_id}",
                get(
                    |Path((_nb_id, src_id)): Path<(String, String)>| async move {
                        (
                            StatusCode::OK,
                            Json(json!({
                                "source": {
                                    "sourceId": { "id": src_id },
                                    "settings": { "status": "SOURCE_STATUS_COMPLETE" }
                                }
                            })),
                        )
                    },
                ),
            )
            .route(
                "/v1/notebooks",
                post(|| async { (StatusCode::OK, "not-valid-json-response-body") }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base_url = format!("http://{addr}");

        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let auth = RequestAuth {
            access_token: "tok".into(),
            custom_quota_project_id: None,
        };
        let cancel = CancellationToken::new();

        let uploaded = client
            .upload_source_binary(
                &auth,
                "notebooks/nb-live",
                "Lecture 01 - Foundations.pdf",
                "application/pdf",
                b"%PDF-1.4".to_vec(),
                &cancel,
                None,
            )
            .await
            .unwrap();
        assert_eq!(uploaded.name, "notebooks/nb-live/sources/src-enterprise-42");
        assert_eq!(
            uploaded.display_name.as_deref(),
            Some("Lecture 01 - Foundations.pdf")
        );
        assert_eq!(uploaded.mime_type.as_deref(), Some("application/pdf"));

        let polled = client.get_source(&auth, &uploaded.name).await.unwrap();
        assert_eq!(polled.name, "notebooks/nb-live/sources/src-enterprise-42");
        assert_eq!(polled.state, RemoteSourceState::Active);

        let bad_nb_err = client
            .create_notebook(&auth, "Broken JSON Test", &cancel, None)
            .await
            .unwrap_err();
        let payload = bad_nb_err.to_payload();
        let details = payload.details.expect("parse error details");
        assert!(
            details.contains("not-valid-json-response-body"),
            "execute_with_429_retry error details should include response snippet: {details}"
        );
    }

    #[tokio::test]
    async fn update_notebook_display_name_handles_200_405_fallback_429_and_omits_user_project() {
        use axum::extract::Query;
        use axum::routing::patch;
        use std::collections::HashMap;

        type RecordedHeaderSets = Vec<Vec<(String, String)>>;

        #[derive(Clone)]
        struct PatchState {
            mode: Arc<Mutex<StatusCode>>,
            fail_429_once: Arc<AtomicUsize>,
            recorded_headers: Arc<Mutex<RecordedHeaderSets>>,
            recorded_masks: Arc<Mutex<Vec<Option<String>>>>,
            recorded_names: Arc<Mutex<Vec<String>>>,
        }

        let st = PatchState {
            mode: Arc::new(Mutex::new(StatusCode::OK)),
            fail_429_once: Arc::new(AtomicUsize::new(0)),
            recorded_headers: Arc::new(Mutex::new(Vec::new())),
            recorded_masks: Arc::new(Mutex::new(Vec::new())),
            recorded_names: Arc::new(Mutex::new(Vec::new())),
        };

        let app = Router::new()
            .route(
                "/v1/notebooks/{nb_id}",
                patch(
                    |State(ps): State<PatchState>,
                     Path(nb_id): Path<String>,
                     Query(q): Query<HashMap<String, String>>,
                     headers: AxumHeaderMap,
                     Json(body): Json<Value>| async move {
                        ps.recorded_headers
                            .lock()
                            .unwrap()
                            .push(capture_headers(&headers));
                        ps.recorded_masks
                            .lock()
                            .unwrap()
                            .push(q.get("updateMask").cloned());

                        if ps.fail_429_once.load(Ordering::SeqCst) > 0 {
                            let prev = ps.fail_429_once.fetch_sub(1, Ordering::SeqCst);
                            if prev > 0 {
                                return (
                                    StatusCode::TOO_MANY_REQUESTS,
                                    Json(json!({
                                        "error": {
                                            "code": 429,
                                            "message": "Rate limited",
                                            "details": [{
                                                "@type": "type.googleapis.com/google.rpc.RetryInfo",
                                                "retryDelay": "0.01s"
                                            }]
                                        }
                                    })),
                                );
                            }
                        }

                        let mode = *ps.mode.lock().unwrap();
                        if mode != StatusCode::OK {
                            return (
                                mode,
                                Json(json!({
                                    "error": {
                                        "code": mode.as_u16(),
                                        "message": "Simulated PATCH error"
                                    }
                                })),
                            );
                        }

                        let title = body
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        ps.recorded_names.lock().unwrap().push(title.clone());
                        (
                            StatusCode::OK,
                            Json(json!({
                                "name": format!("notebooks/{nb_id}"),
                                "displayName": title
                            })),
                        )
                    },
                ),
            )
            .with_state(st.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base_url = format!("http://{addr}");

        let client =
            GeminiNotebookClient::with_config(NotebookClientConfig::fast_for_tests(&base_url))
                .unwrap();
        let auth = RequestAuth {
            access_token: "rename-tok".into(),
            custom_quota_project_id: None,
        };
        let cancel = CancellationToken::new();

        // 1. Empty title rejected before hitting network
        assert_eq!(
            client
                .update_notebook_display_name(&auth, "notebooks/nb-1", "   ", &cancel)
                .await
                .unwrap_err()
                .code(),
            LockerErrorCode::InvalidInput
        );

        // 2. 200 OK returns Some(RemoteNotebook), sends updateMask=displayName, trims & omits x-goog-user-project
        let updated = client
            .update_notebook_display_name(&auth, "notebooks/nb-1", "  CS 101 Final Prep  ", &cancel)
            .await
            .expect("200 OK rename")
            .expect("expected Some(RemoteNotebook)");
        assert_eq!(updated.name, "notebooks/nb-1");
        assert_eq!(updated.display_name.as_deref(), Some("CS 101 Final Prep"));
        assert_eq!(
            st.recorded_masks
                .lock()
                .unwrap()
                .last()
                .cloned()
                .flatten()
                .as_deref(),
            Some("displayName")
        );
        assert_eq!(
            st.recorded_names.lock().unwrap().last().map(String::as_str),
            Some("CS 101 Final Prep")
        );

        // 3. 405 Method Not Allowed (as well as 404 & 501) gracefully return Ok(None)
        for fallback_code in [
            StatusCode::METHOD_NOT_ALLOWED,
            StatusCode::NOT_FOUND,
            StatusCode::NOT_IMPLEMENTED,
        ] {
            *st.mode.lock().unwrap() = fallback_code;
            let res = client
                .update_notebook_display_name(&auth, "notebooks/nb-1", "Fallback Name", &cancel)
                .await
                .expect("graceful fallback must not error");
            assert!(
                res.is_none(),
                "expected Ok(None) for HTTP {fallback_code}, got {res:?}"
            );
        }

        // 4. 401 returns AUTH_EXPIRED error code
        *st.mode.lock().unwrap() = StatusCode::UNAUTHORIZED;
        let auth_err = client
            .update_notebook_display_name(&auth, "notebooks/nb-1", "Unauthorized", &cancel)
            .await
            .unwrap_err();
        assert!(is_auth_expired_error(&auth_err));

        // 5. 429 retries and succeeds on next attempt
        *st.mode.lock().unwrap() = StatusCode::OK;
        st.fail_429_once.store(1, Ordering::SeqCst);
        let retried = client
            .update_notebook_display_name(&auth, "nb-1", "After 429", &cancel)
            .await
            .expect("429 retry succeeds")
            .expect("Some(RemoteNotebook)");
        assert_eq!(retried.display_name.as_deref(), Some("After 429"));

        // 6. Strict zero x-goog-user-project assertion across every request when custom_quota_project_id is None
        for hdrs in st.recorded_headers.lock().unwrap().iter() {
            assert!(
                !hdrs.iter().any(|(k, _)| k == "x-goog-user-project"),
                "x-goog-user-project must be strictly omitted by default: {hdrs:?}"
            );
            assert!(
                hdrs.iter()
                    .any(|(k, v)| k == "authorization" && v == "Bearer rename-tok"),
                "Authorization bearer token missing: {hdrs:?}"
            );
        }
    }
}
