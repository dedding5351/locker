use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::{Stream, StreamExt};
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_LENGTH,
    CONTENT_TYPE, COOKIE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LINK, LOCATION,
    RETRY_AFTER,
};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use url::Url;

use crate::auth::types::{is_localhost_host, normalize_institution_url, StoredCredential};
use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::{
    is_ip_allowed, validate_parsed_external_url, HarvesterConfig, SsrfRejection,
};
use crate::harvester::downloader::{extract_ssrf_dns_rejection, SsrfGuardingDnsResolver};

const USER_AGENT: &str = "Locker/0.1.0 (Local Academic Archive; Read-Only)";
const X_RATE_LIMIT_REMAINING: &str = "x-rate-limit-remaining";

/// Safety ceiling for buffering a Canvas file download entirely in memory (500 MiB).
pub const MAX_CANVAS_IN_MEMORY_DOWNLOAD_BYTES: u64 = 500 * 1024 * 1024;

/// Configuration knobs for `CanvasClient` (tests can override backoff/jitter timings and
/// enable localhost HTTP for offline mock harnesses).
#[derive(Debug, Clone)]
pub struct CanvasClientConfig {
    pub per_page: u32,
    pub max_pages: usize,
    pub max_redirects: usize,
    pub max_retries: u32,
    pub rate_limit_threshold: f64,
    pub rate_limit_min_jitter_ms: u64,
    pub rate_limit_max_jitter_ms: u64,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub download_timeout: Duration,
    pub allow_localhost_http: bool,
}

impl Default for CanvasClientConfig {
    fn default() -> Self {
        Self {
            per_page: 100,
            max_pages: 500,
            max_redirects: 10,
            max_retries: 5,
            rate_limit_threshold: 150.0,
            rate_limit_min_jitter_ms: 150,
            rate_limit_max_jitter_ms: 500,
            initial_backoff_ms: 1_000,
            max_backoff_ms: 30_000,
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(60),
            download_timeout: Duration::from_secs(300),
            allow_localhost_http: false,
        }
    }
}

/// Cached HTTP conditional request validators (`ETag` / `Last-Modified`) for a Canvas endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HttpValidators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl HttpValidators {
    pub fn is_empty(&self) -> bool {
        self.etag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
            && self
                .last_modified
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
    }
}

/// Outcome of a conditional Canvas API `GET` (`If-None-Match` / `If-Modified-Since`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionalResponse<T> {
    Modified { data: T, validators: HttpValidators },
    NotModified,
}

/// Metadata returned for a `HEAD` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasHeadResponse {
    pub final_url: Url,
    pub status: u16,
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    pub content_disposition: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub redirect_location: Option<String>,
}

/// Metadata returned when downloading a Canvas file into an `AsyncWrite` sink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedCanvasFileMeta {
    pub final_url: Url,
    pub content_type: Option<String>,
    pub content_disposition: Option<String>,
    pub bytes_written: u64,
}

/// In-memory result returned by `CanvasClient::download_canvas_file`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedCanvasFile {
    pub final_url: Url,
    pub content_type: Option<String>,
    pub content_disposition: Option<String>,
    pub bytes: Vec<u8>,
}

/// Streaming download response from Canvas or its redirected external S3/CDN storage host.
pub struct CanvasDownloadStream {
    pub final_url: Url,
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    pub content_disposition: Option<String>,
    response: reqwest::Response,
}

impl CanvasDownloadStream {
    /// Consumes the stream into an async stream of byte chunks.
    pub fn into_bytes_stream(self) -> impl Stream<Item = LockerResult<Vec<u8>>> + Send {
        self.response.bytes_stream().map(|item| {
            item.map(|b| b.to_vec()).map_err(|err| {
                LockerError::network("Failed while streaming file download")
                    .with_details(err.to_string())
            })
        })
    }

    /// Reads the download stream into memory while enforcing
    /// [`MAX_CANVAS_IN_MEMORY_DOWNLOAD_BYTES`] (500 MiB).
    pub async fn bytes(self) -> LockerResult<Vec<u8>> {
        self.bytes_with_limit(MAX_CANVAS_IN_MEMORY_DOWNLOAD_BYTES)
            .await
    }

    /// Reads the download stream into memory while enforcing a hard `max_bytes` ceiling
    /// on both declared `Content-Length` and streamed bytes.
    pub async fn bytes_with_limit(self, max_bytes: u64) -> LockerResult<Vec<u8>> {
        if let Some(len) = self.content_length {
            if len > max_bytes {
                return Err(LockerError::network(format!(
                    "Canvas file download exceeds the {} MiB safety limit ({len} bytes)",
                    max_bytes / (1024 * 1024)
                )));
            }
        }

        let initial_cap = self
            .content_length
            .map(|n| n.min(8 * 1024 * 1024) as usize)
            .unwrap_or(0);
        let mut out = Vec::with_capacity(initial_cap);
        let mut stream = self.response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| {
                LockerError::network("Failed while reading downloaded file bytes")
                    .with_details(err.to_string())
            })?;
            if (out.len() as u64).saturating_add(chunk.len() as u64) > max_bytes {
                return Err(LockerError::network(format!(
                    "Canvas file download exceeded the {} MiB safety limit",
                    max_bytes / (1024 * 1024)
                )));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    /// Streams all chunks into an `AsyncWrite` sink and flushes it.
    pub async fn write_to<W: AsyncWrite + Unpin>(
        self,
        writer: &mut W,
    ) -> LockerResult<DownloadedCanvasFileMeta> {
        let final_url = self.final_url;
        let content_type = self.content_type;
        let content_disposition = self.content_disposition;
        let mut stream = self.response.bytes_stream();
        let mut bytes_written: u64 = 0;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| {
                LockerError::network("Failed while streaming Canvas file chunk")
                    .with_details(err.to_string())
            })?;
            writer.write_all(&chunk).await?;
            bytes_written = bytes_written.saturating_add(chunk.len() as u64);
        }
        writer.flush().await?;

        Ok(DownloadedCanvasFileMeta {
            final_url,
            content_type,
            content_disposition,
            bytes_written,
        })
    }
}

struct CanvasApiResponse {
    final_url: Url,
    headers: HeaderMap,
    body: String,
}

/// Strictly read-only Canvas LMS HTTP client.
///
/// Compile-time invariant: this type ONLY exposes `GET` and `HEAD` operations.
/// No `POST`, `PUT`, `PATCH`, or `DELETE` requests exist anywhere in `crate::canvas`.
///
/// Security invariants:
/// - Built with `redirect::Policy::none()` so every redirect hop is inspected manually.
/// - Canvas `Cookie` and `Authorization` headers are ONLY ever attached to requests targeting
///   `self.base_url`'s exact origin.
/// - Cross-origin file download redirects (e.g. S3/CDN pre-signed URLs) switch permanently to a
///   separate clean HTTP client with zero Canvas credentials.
pub struct CanvasClient {
    base_url: Url,
    credential: StoredCredential,
    canvas_http: reqwest::Client,
    external_download_http: reqwest::Client,
    config: CanvasClientConfig,
    last_rate_limit_remaining: RwLock<Option<f64>>,
    jitter_seq: AtomicU64,
}

impl std::fmt::Debug for CanvasClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanvasClient")
            .field("base_url", &self.base_url.as_str())
            .field("credential", &self.credential)
            .field("config", &self.config)
            .finish()
    }
}

impl CanvasClient {
    /// Creates a read-only `CanvasClient` with default production configuration.
    pub fn new(credential: StoredCredential) -> LockerResult<Self> {
        Self::with_config(credential, CanvasClientConfig::default())
    }

    /// Creates a read-only `CanvasClient` with explicit configuration.
    pub fn with_config(
        credential: StoredCredential,
        config: CanvasClientConfig,
    ) -> LockerResult<Self> {
        let base_url =
            normalize_institution_url(credential.base_url(), config.allow_localhost_http)?;

        let canvas_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .cookie_store(false)
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Some(Duration::from_secs(30)))
            .user_agent(USER_AGENT)
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .build()
            .map_err(|err| {
                LockerError::internal("Failed to construct Canvas HTTP client")
                    .with_details(err.to_string())
            })?;

        // Canvas redirects each file download to a unique per-file CDN subdomain, so pooling
        // idle connections yields 0% reuse and can exhaust file descriptors (EMFILE) on macOS.
        let external_download_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .cookie_store(false)
            .pool_max_idle_per_host(0)
            .dns_resolver(Arc::new(SsrfGuardingDnsResolver::new(
                config.allow_localhost_http,
            )))
            .user_agent(USER_AGENT)
            .connect_timeout(config.connect_timeout)
            .timeout(config.download_timeout)
            .build()
            .map_err(|err| {
                LockerError::internal("Failed to construct external download HTTP client")
                    .with_details(err.to_string())
            })?;

        Ok(Self {
            base_url,
            credential,
            canvas_http,
            external_download_http,
            config,
            last_rate_limit_remaining: RwLock::new(None),
            jitter_seq: AtomicU64::new(0),
        })
    }

    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    pub fn config(&self) -> &CanvasClientConfig {
        &self.config
    }

    /// Returns the most recently observed `X-Rate-Limit-Remaining` header value, if any.
    pub fn last_rate_limit_remaining(&self) -> Option<f64> {
        self.last_rate_limit_remaining
            .read()
            .ok()
            .and_then(|guard| *guard)
    }

    /// Performs a read-only `GET` against a Canvas JSON API endpoint, automatically stripping
    /// Canvas's `while(1);` XSSI prefix and detecting session expiry / rate limits.
    pub async fn get_json<T: DeserializeOwned>(&self, path_or_url: &str) -> LockerResult<T> {
        let url = self.resolve_url(path_or_url)?;
        let resp = self.send_canvas_api_get(url).await?;
        decode_canvas_json(&resp.body, &resp.final_url)
    }

    /// Performs a read-only `GET` against a Canvas JSON API endpoint with query parameters.
    pub async fn get_json_with_query<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> LockerResult<T> {
        let mut url = self.resolve_url(path)?;
        append_query_pairs(&mut url, query);
        let resp = self.send_canvas_api_get(url).await?;
        decode_canvas_json(&resp.body, &resp.final_url)
    }

    /// Performs a read-only paginated `GET` following RFC 5988 `Link: <...>; rel="next"` headers
    /// with `per_page=100` (configurable) and a hard safety cap of 500 pages.
    pub async fn get_paginated<T: DeserializeOwned>(
        &self,
        path_or_url: &str,
    ) -> LockerResult<Vec<T>> {
        self.get_paginated_with_query(path_or_url, &[]).await
    }

    /// Performs a read-only paginated `GET` with query parameters.
    pub async fn get_paginated_with_query<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> LockerResult<Vec<T>> {
        match self
            .get_paginated_with_query_conditional(path, query, None)
            .await?
        {
            ConditionalResponse::Modified { data, .. } => Ok(data),
            ConditionalResponse::NotModified => Ok(Vec::new()),
        }
    }

    /// Performs a conditional read-only paginated `GET` sending `If-None-Match` / `If-Modified-Since`
    /// on page 1 when `validators` are provided.
    ///
    /// - If Canvas responds `304 Not Modified`, returns `ConditionalResponse::NotModified` immediately
    ///   without downloading or parsing the JSON body.
    /// - Only returns cacheable response validators when the entire collection fits on a single page
    ///   (no `Link: rel="next"`), guaranteeing multi-page collections are never falsely skipped.
    pub async fn get_paginated_with_query_conditional<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<T>>> {
        let mut current_url = self.resolve_url(path)?;
        append_query_pairs(&mut current_url, query);
        ensure_per_page(&mut current_url, self.config.per_page);

        let mut all_items = Vec::new();
        let mut seen_urls = HashSet::new();

        for page_idx in 0..self.config.max_pages {
            if !seen_urls.insert(current_url.as_str().to_string()) {
                return Err(LockerError::network(
                    "Canvas pagination loop detected (duplicate next URL)",
                ));
            }

            let page_validators = if page_idx == 0 { validators } else { None };
            let Some(resp) = self
                .send_canvas_api_get_conditional(current_url, page_validators)
                .await?
            else {
                return Ok(ConditionalResponse::NotModified);
            };
            let page_items: Vec<T> = decode_canvas_json(&resp.body, &resp.final_url)?;
            all_items.extend(page_items);

            let next_link = resp
                .headers
                .get_all(LINK)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .find_map(parse_next_link);

            let Some(next_raw) = next_link else {
                let response_validators = if page_idx == 0 {
                    HttpValidators {
                        etag: header_str(&resp.headers, ETAG).map(ToOwned::to_owned),
                        last_modified: header_str(&resp.headers, LAST_MODIFIED)
                            .map(ToOwned::to_owned),
                    }
                } else {
                    HttpValidators::default()
                };
                return Ok(ConditionalResponse::Modified {
                    data: all_items,
                    validators: response_validators,
                });
            };

            if page_idx + 1 >= self.config.max_pages {
                return Err(LockerError::network(format!(
                    "Canvas pagination exceeded safety cap of {} pages",
                    self.config.max_pages
                )));
            }

            let next_url = resp.final_url.join(&next_raw).map_err(|err| {
                LockerError::network("Canvas returned invalid pagination Link URL")
                    .with_details(err.to_string())
            })?;
            self.ensure_same_origin(&next_url)?;
            current_url = next_url;
        }

        Ok(ConditionalResponse::Modified {
            data: all_items,
            validators: HttpValidators::default(),
        })
    }

    /// Initiates a read-only binary file download stream from Canvas.
    ///
    /// Same-origin redirects keep Canvas credentials; any redirect to an external host (such as
    /// S3 or Instructure's CDN) permanently strips ALL `Cookie` and `Authorization` headers by
    /// switching to a separate clean HTTP client.
    pub async fn get_bytes_stream(&self, path_or_url: &str) -> LockerResult<CanvasDownloadStream> {
        let initial_url = self.resolve_url(path_or_url)?;
        self.send_file_download_get(initial_url).await
    }

    /// Downloads a Canvas file completely into memory, enforcing cross-origin credential isolation.
    pub async fn download_canvas_file(
        &self,
        path_or_url: &str,
    ) -> LockerResult<DownloadedCanvasFile> {
        let stream = self.get_bytes_stream(path_or_url).await?;
        let final_url = stream.final_url.clone();
        let content_type = stream.content_type.clone();
        let content_disposition = stream.content_disposition.clone();
        let bytes = stream.bytes().await?;
        Ok(DownloadedCanvasFile {
            final_url,
            content_type,
            content_disposition,
            bytes,
        })
    }

    /// Streams a Canvas file directly into an `AsyncWrite` writer, enforcing cross-origin
    /// credential isolation.
    pub async fn download_canvas_file_to_writer<W: AsyncWrite + Unpin>(
        &self,
        path_or_url: &str,
        writer: &mut W,
    ) -> LockerResult<DownloadedCanvasFileMeta> {
        let stream = self.get_bytes_stream(path_or_url).await?;
        stream.write_to(writer).await
    }

    /// Performs a read-only `HEAD` request against a Canvas URL (or external URL without Canvas
    /// credentials), respecting rate-limit retries and session expiry checks.
    pub async fn head(&self, path_or_url: &str) -> LockerResult<CanvasHeadResponse> {
        let url = self.resolve_url(path_or_url)?;
        let same_origin = url.origin() == self.base_url.origin();
        if !same_origin {
            self.validate_external_download_url(&url)?;
        }

        let mut attempt = 0u32;
        loop {
            let response = if same_origin {
                let req = self.attach_canvas_auth(self.canvas_http.head(url.clone()))?;
                req.send().await.map_err(|err| {
                    LockerError::network("Canvas HEAD request failed").with_details(err.to_string())
                })?
            } else {
                let resp = self
                    .external_download_http
                    .head(url.clone())
                    .send()
                    .await
                    .map_err(|err| {
                        if let Some(rej) = extract_ssrf_dns_rejection(&err) {
                            return format_external_ssrf_or_dns_error(
                                "External HEAD request",
                                "External HEAD",
                                &rej,
                            );
                        }
                        LockerError::network("External HEAD request failed")
                            .with_details(err.to_string())
                    })?;
                if let Some(peer) = resp.remote_addr() {
                    if !is_ip_allowed(peer.ip(), self.config.allow_localhost_http) {
                        return Err(LockerError::network(format!(
                            "External HEAD request connected to blocked IP {}",
                            peer.ip()
                        )));
                    }
                }
                resp
            };

            let status = response.status();
            let headers = response.headers().clone();

            if same_origin {
                if let Some(delay) = self.record_rate_limit_and_delay(&headers) {
                    tokio::time::sleep(delay).await;
                }
            }

            if status == StatusCode::UNAUTHORIZED && same_origin {
                return Err(
                    LockerError::auth_required("Canvas session expired or unauthorized")
                        .with_details("HTTP 401 on HEAD"),
                );
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempt < self.config.max_retries {
                    let delay = self.retry_delay_for_headers(&headers, attempt);
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(
                    LockerError::network("Canvas rate limit persisted after retries")
                        .with_details("HTTP 429 on HEAD"),
                );
            }

            if status == StatusCode::FORBIDDEN && same_origin {
                return Err(
                    LockerError::canvas_forbidden("Canvas denied HEAD access to resource")
                        .with_details("HTTP 403 on HEAD"),
                );
            }

            if status.is_redirection() && same_origin {
                if let Some(loc) = header_str(&headers, LOCATION) {
                    if let Ok(next_url) = url.join(loc) {
                        if next_url.origin() != self.base_url.origin()
                            && is_login_or_sso_url(&next_url)
                            || (next_url.origin() == self.base_url.origin()
                                && is_login_or_sso_url(&next_url))
                        {
                            return Err(LockerError::auth_required(
                                "Canvas HEAD request redirected to login/SSO",
                            ));
                        }
                    }
                }
            }

            return Ok(CanvasHeadResponse {
                final_url: url,
                status: status.as_u16(),
                content_type: header_str(&headers, CONTENT_TYPE).map(ToOwned::to_owned),
                content_length: header_str(&headers, CONTENT_LENGTH)
                    .and_then(|s| s.parse::<u64>().ok()),
                content_disposition: header_str(&headers, CONTENT_DISPOSITION)
                    .map(ToOwned::to_owned),
                etag: header_str(&headers, ETAG).map(ToOwned::to_owned),
                last_modified: header_str(&headers, LAST_MODIFIED).map(ToOwned::to_owned),
                redirect_location: header_str(&headers, LOCATION).map(ToOwned::to_owned),
            });
        }
    }

    async fn send_canvas_api_get(&self, initial_url: Url) -> LockerResult<CanvasApiResponse> {
        self.send_canvas_api_get_conditional(initial_url, None)
            .await?
            .ok_or_else(|| {
                LockerError::network(
                    "Canvas API returned unexpected 304 Not Modified without validators",
                )
            })
    }

    async fn send_canvas_api_get_conditional(
        &self,
        initial_url: Url,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<Option<CanvasApiResponse>> {
        self.ensure_same_origin(&initial_url)?;
        let mut attempt = 0u32;

        loop {
            let mut current_url = initial_url.clone();
            let mut redirects = 0usize;

            let retry_delay: Option<Duration> = loop {
                self.ensure_same_origin(&current_url)?;
                let mut req = self
                    .attach_canvas_auth(self.canvas_http.get(current_url.clone()))?
                    .header(ACCEPT, HeaderValue::from_static("application/json"));

                if let Some(v) = validators {
                    if let Some(etag) = v.etag.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        if let Ok(hv) = HeaderValue::from_str(etag) {
                            req = req.header(IF_NONE_MATCH, hv);
                        }
                    }
                    if let Some(lm) = v
                        .last_modified
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if let Ok(hv) = HeaderValue::from_str(lm) {
                            req = req.header(IF_MODIFIED_SINCE, hv);
                        }
                    }
                }

                let response = req.send().await.map_err(|err| {
                    LockerError::network("Canvas API request failed").with_details(err.to_string())
                })?;

                let status = response.status();
                let headers = response.headers().clone();

                if let Some(jitter) = self.record_rate_limit_and_delay(&headers) {
                    tokio::time::sleep(jitter).await;
                }

                if status == StatusCode::NOT_MODIFIED {
                    return Ok(None);
                }

                if status == StatusCode::UNAUTHORIZED {
                    let body = response.text().await.unwrap_or_default();
                    if !current_url.path().ends_with("/users/self")
                        && is_canvas_permission_denied_401_body(&body)
                    {
                        return Err(LockerError::canvas_forbidden(format!(
                            "Canvas denied access to {} (HTTP 401 Unauthorized for resource)",
                            current_url.path()
                        ))
                        .with_details(truncate_snippet(&body, 200)));
                    }
                    let details = if body.trim().is_empty() {
                        "HTTP 401 Unauthorized".to_string()
                    } else {
                        format!("HTTP 401 Unauthorized: {}", truncate_snippet(&body, 200))
                    };
                    return Err(LockerError::auth_required(
                        "Canvas session expired or credentials were rejected",
                    )
                    .with_details(details));
                }

                if status.is_redirection() {
                    let location = header_str(&headers, LOCATION).ok_or_else(|| {
                        LockerError::network("Canvas returned redirect without Location header")
                    })?;
                    let next_url = current_url.join(location).map_err(|err| {
                        LockerError::network("Canvas returned invalid redirect Location")
                            .with_details(err.to_string())
                    })?;

                    if next_url.origin() != self.base_url.origin() || is_login_or_sso_url(&next_url)
                    {
                        return Err(LockerError::auth_required(
                            "Canvas redirected API request to login or SSO",
                        )
                        .with_details(format!(
                            "HTTP {} redirect to {}{}",
                            status.as_u16(),
                            next_url.origin().ascii_serialization(),
                            next_url.path()
                        )));
                    }

                    redirects += 1;
                    if redirects > self.config.max_redirects {
                        return Err(LockerError::network("Too many redirects from Canvas API"));
                    }
                    current_url = next_url;
                    continue;
                }

                if status == StatusCode::TOO_MANY_REQUESTS {
                    if attempt < self.config.max_retries {
                        break Some(self.retry_delay_for_headers(&headers, attempt));
                    }
                    return Err(LockerError::network(
                        "Canvas API rate limit exceeded after maximum retries",
                    )
                    .with_details("HTTP 429 Too Many Requests"));
                }

                if status == StatusCode::FORBIDDEN {
                    let body = response.text().await.unwrap_or_default();
                    if is_rate_limit_forbidden_body(&body) {
                        if attempt < self.config.max_retries {
                            break Some(self.retry_delay_for_headers(&headers, attempt));
                        }
                        return Err(LockerError::network(
                            "Canvas API rate limit exceeded (403) after maximum retries",
                        )
                        .with_details("HTTP 403 Rate Limit Exceeded"));
                    }
                    return Err(LockerError::canvas_forbidden(format!(
                        "Canvas denied access to {} (HTTP 403 Forbidden)",
                        current_url.path()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                if status == StatusCode::SERVICE_UNAVAILABLE && attempt < self.config.max_retries {
                    break Some(self.retry_delay_for_headers(&headers, attempt));
                }

                if status == StatusCode::NOT_FOUND {
                    let body = response.text().await.unwrap_or_default();
                    return Err(LockerError::network(format!(
                        "Canvas resource not found: {} (HTTP 404)",
                        current_url.path()
                    ))
                    .with_details(format!("HTTP 404: {}", truncate_snippet(&body, 200))));
                }

                if !status.is_success() {
                    let body = response.text().await.unwrap_or_default();
                    return Err(LockerError::network(format!(
                        "Canvas API returned HTTP {} for {}",
                        status.as_u16(),
                        current_url.path()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                let content_type = header_str(&headers, CONTENT_TYPE);
                if is_html_content_type(content_type) {
                    return Err(LockerError::auth_required(
                        "Canvas returned an HTML page instead of JSON (session likely expired)",
                    )
                    .with_details(format!(
                        "HTTP {} with Content-Type {}",
                        status.as_u16(),
                        content_type.unwrap_or("text/html")
                    )));
                }

                let body = response.text().await.map_err(|err| {
                    LockerError::network("Failed to read Canvas API response body")
                        .with_details(err.to_string())
                })?;

                return Ok(Some(CanvasApiResponse {
                    final_url: current_url,
                    headers,
                    body,
                }));
            };

            if let Some(delay) = retry_delay {
                attempt += 1;
                tracing::debug!(
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    path = initial_url.path(),
                    "Canvas rate limit encountered; backing off before retry"
                );
                tokio::time::sleep(delay).await;
            }
        }
    }

    async fn send_file_download_get(&self, initial_url: Url) -> LockerResult<CanvasDownloadStream> {
        let mut attempt = 0u32;
        let max_transport_retries = self.config.max_retries.min(3);

        loop {
            let mut current_url = initial_url.clone();
            let mut allow_canvas_auth = current_url.origin() == self.base_url.origin();
            let mut redirects = 0usize;

            let retry_delay: Option<Duration> = loop {
                let sending_to_canvas =
                    allow_canvas_auth && current_url.origin() == self.base_url.origin();

                if !sending_to_canvas {
                    self.validate_external_download_url(&current_url)?;
                }

                let response = if sending_to_canvas {
                    let req = self.attach_canvas_auth(self.canvas_http.get(current_url.clone()))?;
                    match req.send().await {
                        Ok(resp) => resp,
                        Err(err) => {
                            if is_retryable_transport_error(&err) && attempt < max_transport_retries
                            {
                                break Some(self.backoff_delay(attempt));
                            }
                            return Err(LockerError::network(
                                "Canvas file download request failed",
                            )
                            .with_details(err.to_string()));
                        }
                    }
                } else {
                    // Separate clean client: guaranteed zero Cookie and zero Authorization headers.
                    let resp = match self
                        .external_download_http
                        .get(current_url.clone())
                        .send()
                        .await
                    {
                        Ok(resp) => resp,
                        Err(err) => {
                            if let Some(rej) = extract_ssrf_dns_rejection(&err) {
                                // Only transient DNS resolution failures may be retried; actual
                                // SSRF policy blocks (BlockedIp/BlockedHost/etc.) fail immediately.
                                if matches!(rej, SsrfRejection::DnsResolutionFailed { .. })
                                    && attempt < max_transport_retries
                                {
                                    break Some(self.backoff_delay(attempt));
                                }
                                return Err(format_external_ssrf_or_dns_error(
                                    "External download",
                                    "External download",
                                    &rej,
                                ));
                            }
                            if is_retryable_transport_error(&err) && attempt < max_transport_retries
                            {
                                break Some(self.backoff_delay(attempt));
                            }
                            return Err(LockerError::network(
                                "External storage download request failed",
                            )
                            .with_details(err.to_string()));
                        }
                    };
                    if let Some(peer) = resp.remote_addr() {
                        if !is_ip_allowed(peer.ip(), self.config.allow_localhost_http) {
                            return Err(LockerError::network(format!(
                                "External download connected to blocked IP {}",
                                peer.ip()
                            )));
                        }
                    }
                    resp
                };

                let status = response.status();
                let headers = response.headers().clone();

                if sending_to_canvas {
                    if let Some(jitter) = self.record_rate_limit_and_delay(&headers) {
                        tokio::time::sleep(jitter).await;
                    }
                }

                if status == StatusCode::UNAUTHORIZED && sending_to_canvas {
                    let body = response.text().await.unwrap_or_default();
                    if is_canvas_permission_denied_401_body(&body) {
                        return Err(LockerError::canvas_forbidden(format!(
                            "Canvas denied access to download {} (HTTP 401 Unauthorized for resource)",
                            current_url.path()
                        ))
                        .with_details(truncate_snippet(&body, 200)));
                    }
                    return Err(LockerError::auth_required(
                        "Canvas session expired while downloading file",
                    )
                    .with_details("HTTP 401 Unauthorized"));
                }

                if status.is_redirection() {
                    let location = header_str(&headers, LOCATION).ok_or_else(|| {
                        LockerError::network(
                            "File download returned redirect without Location header",
                        )
                    })?;
                    let next_url = current_url.join(location).map_err(|err| {
                        LockerError::network("File download returned invalid redirect Location")
                            .with_details(err.to_string())
                    })?;

                    if is_login_or_sso_url(&next_url) {
                        return Err(LockerError::auth_required(
                            "Canvas file download redirected to login/SSO",
                        )
                        .with_details(format!(
                            "HTTP {} redirect to {}{}",
                            status.as_u16(),
                            next_url.origin().ascii_serialization(),
                            next_url.path()
                        )));
                    }

                    // Once we cross to an external storage host (e.g. S3/CDN), permanently disable
                    // Canvas credential attachment for all subsequent hops.
                    if next_url.origin() != self.base_url.origin() {
                        allow_canvas_auth = false;
                    }

                    redirects += 1;
                    if redirects > self.config.max_redirects {
                        return Err(LockerError::network(
                            "Too many redirects while downloading Canvas file",
                        ));
                    }
                    current_url = next_url;
                    continue;
                }

                if status == StatusCode::TOO_MANY_REQUESTS {
                    if attempt < self.config.max_retries {
                        break Some(self.retry_delay_for_headers(&headers, attempt));
                    }
                    return Err(LockerError::network(
                        "Rate limit exceeded while downloading Canvas file",
                    )
                    .with_details("HTTP 429 Too Many Requests"));
                }

                if status == StatusCode::FORBIDDEN && sending_to_canvas {
                    let body = response.text().await.unwrap_or_default();
                    if is_rate_limit_forbidden_body(&body) {
                        if attempt < self.config.max_retries {
                            break Some(self.retry_delay_for_headers(&headers, attempt));
                        }
                        return Err(LockerError::network(
                            "Canvas rate limit exceeded (403) while downloading file",
                        )
                        .with_details("HTTP 403 Rate Limit Exceeded"));
                    }
                    return Err(LockerError::canvas_forbidden(format!(
                        "Canvas denied access to download {} (HTTP 403 Forbidden)",
                        current_url.path()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                if matches!(
                    status,
                    StatusCode::BAD_GATEWAY
                        | StatusCode::SERVICE_UNAVAILABLE
                        | StatusCode::GATEWAY_TIMEOUT
                ) && attempt < self.config.max_retries
                {
                    break Some(self.retry_delay_for_headers(&headers, attempt));
                }

                if !status.is_success() {
                    let body = response.text().await.unwrap_or_default();
                    return Err(LockerError::network(format!(
                        "File download returned HTTP {} from {}",
                        status.as_u16(),
                        current_url.origin().ascii_serialization()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                return Ok(CanvasDownloadStream {
                    final_url: current_url,
                    content_type: header_str(&headers, CONTENT_TYPE).map(ToOwned::to_owned),
                    content_length: header_str(&headers, CONTENT_LENGTH)
                        .and_then(|s| s.parse::<u64>().ok()),
                    content_disposition: header_str(&headers, CONTENT_DISPOSITION)
                        .map(ToOwned::to_owned),
                    response,
                });
            };

            if let Some(delay) = retry_delay {
                attempt += 1;
                tracing::debug!(
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    path = initial_url.path(),
                    "Canvas file download encountered transient error; backing off before retry"
                );
                tokio::time::sleep(delay).await;
            }
        }
    }

    fn resolve_url(&self, path_or_url: &str) -> LockerResult<Url> {
        let trimmed = path_or_url.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            Url::parse(trimmed).map_err(|err| {
                LockerError::invalid_input("Invalid Canvas request URL")
                    .with_details(err.to_string())
            })
        } else {
            self.base_url.join(trimmed).map_err(|err| {
                LockerError::invalid_input("Invalid relative Canvas endpoint path")
                    .with_details(err.to_string())
            })
        }
    }

    fn ensure_same_origin(&self, url: &Url) -> LockerResult<()> {
        if url.origin() != self.base_url.origin() {
            return Err(LockerError::auth_required(
                "Refused to send Canvas credentials to a different origin",
            )
            .with_details(format!(
                "expected {}, got {}",
                self.base_url.origin().ascii_serialization(),
                url.origin().ascii_serialization()
            )));
        }
        Ok(())
    }

    fn validate_external_download_url(&self, url: &Url) -> LockerResult<()> {
        match url.scheme() {
            "https" => {}
            "http"
                if self.config.allow_localhost_http
                    && url.host().is_some_and(|h| is_localhost_host(&h)) => {}
            other => {
                return Err(LockerError::network(format!(
                    "Refused external download with unsupported scheme '{other}'"
                )));
            }
        }
        let ssrf_cfg = HarvesterConfig {
            allow_loopback_for_tests: self.config.allow_localhost_http,
            ..HarvesterConfig::default()
        };
        validate_parsed_external_url(url, &ssrf_cfg).map_err(|rej| {
            LockerError::network(format!(
                "Refused external download blocked by SSRF guard: {rej}"
            ))
        })
    }

    fn attach_canvas_auth(
        &self,
        req: reqwest::RequestBuilder,
    ) -> LockerResult<reqwest::RequestBuilder> {
        match &self.credential {
            StoredCredential::SessionCookies { .. } => {
                let cookie_header = self.credential.cookie_header_value().ok_or_else(|| {
                    LockerError::auth_required("No Canvas session cookies stored")
                })?;
                let value = HeaderValue::from_str(&cookie_header).map_err(|_| {
                    LockerError::auth_required("Stored Canvas session cookie header is invalid")
                })?;
                Ok(req.header(COOKIE, value))
            }
            StoredCredential::PersonalAccessToken { .. } => {
                let token = self
                    .credential
                    .bearer_token()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| LockerError::auth_required("No Canvas access token stored"))?;
                let value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                    LockerError::auth_required("Stored Canvas access token contains invalid bytes")
                })?;
                Ok(req.header(AUTHORIZATION, value))
            }
            _ => Err(LockerError::auth_required(
                "Unsupported credential type for Canvas API",
            )),
        }
    }

    fn record_rate_limit_and_delay(&self, headers: &HeaderMap) -> Option<Duration> {
        let remaining = headers
            .get(X_RATE_LIMIT_REMAINING)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<f64>().ok())?;

        if let Ok(mut guard) = self.last_rate_limit_remaining.write() {
            *guard = Some(remaining);
        }

        if remaining < self.config.rate_limit_threshold && self.config.rate_limit_max_jitter_ms > 0
        {
            let min_ms = self
                .config
                .rate_limit_min_jitter_ms
                .min(self.config.rate_limit_max_jitter_ms);
            let max_ms = self.config.rate_limit_max_jitter_ms;
            let span = max_ms.saturating_sub(min_ms);
            let delay_ms = if span == 0 {
                min_ms
            } else {
                let seq = self.jitter_seq.fetch_add(1, Ordering::Relaxed);
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.subsec_nanos() as u64)
                    .unwrap_or(0);
                let mixed = nanos ^ seq.wrapping_mul(6364136223846793005);
                min_ms + (mixed % (span + 1))
            };
            if delay_ms > 0 {
                return Some(Duration::from_millis(delay_ms));
            }
        }

        None
    }

    fn backoff_delay(&self, attempt: u32) -> Duration {
        let factor = 1u64.checked_shl(attempt.min(10)).unwrap_or(u64::MAX);
        let backoff_ms = self
            .config
            .initial_backoff_ms
            .saturating_mul(factor)
            .min(self.config.max_backoff_ms);
        Duration::from_millis(backoff_ms)
    }

    fn retry_delay_for_headers(&self, headers: &HeaderMap, attempt: u32) -> Duration {
        if let Some(raw) = header_str(headers, RETRY_AFTER) {
            if let Some(ms) = parse_retry_after_ms(raw, self.config.max_backoff_ms) {
                return Duration::from_millis(ms);
            }
        }
        self.backoff_delay(attempt)
    }
}

fn is_retryable_transport_error(err: &reqwest::Error) -> bool {
    !err.is_builder() && (err.is_connect() || err.is_timeout() || err.is_request())
}

fn format_external_ssrf_or_dns_error(
    ssrf_prefix: &str,
    dns_prefix: &str,
    rej: &SsrfRejection,
) -> LockerError {
    match rej {
        SsrfRejection::DnsResolutionFailed { host, reason } => LockerError::network(format!(
            "{dns_prefix} DNS resolution failed for `{host}`: {reason}"
        )),
        _ => LockerError::network(format!("{ssrf_prefix} blocked by SSRF guard: {rej}")),
    }
}

/// Strips UTF-8 BOM, leading whitespace, and Canvas's `while(1);` XSSI guard prefix.
pub fn strip_xssi_prefix(body: &str) -> &str {
    let trimmed = body.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
    match trimmed.strip_prefix("while(1);") {
        Some(rest) => rest.trim_start(),
        None => trimmed,
    }
}

/// Parses an RFC 5988 `Link` HTTP header and returns the URL for `rel="next"`, if present.
///
/// Properly handles URLs containing commas or semicolons inside `<...>` angle brackets and both
/// quoted (`rel="next"`) and unquoted (`rel=next`) parameter syntax.
pub fn parse_next_link(link_header: &str) -> Option<String> {
    let bytes = link_header.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Advance to next '<'
        while i < bytes.len() && bytes[i] != b'<' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let url_start = i + 1;
        let Some(rel_end) = link_header[url_start..].find('>') else {
            break;
        };
        let url_end = url_start + rel_end;
        let url_candidate = link_header[url_start..url_end].trim();

        i = url_end + 1;

        // Scan parameters until top-level ',' outside quotes.
        let params_start = i;
        let mut in_quotes = false;
        let mut escaped = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_quotes {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_quotes = false;
                }
            } else if b == b'"' {
                in_quotes = true;
            } else if b == b',' {
                break;
            }
            i += 1;
        }
        let params_str = &link_header[params_start..i];
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
        }

        if link_params_have_rel_next(params_str) && !url_candidate.is_empty() {
            return Some(url_candidate.to_string());
        }
    }

    None
}

fn link_params_have_rel_next(params: &str) -> bool {
    for part in params.split(';') {
        let trimmed = part.trim();
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("rel") {
            continue;
        }
        let unquoted = val.trim().trim_matches('"');
        if unquoted
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("next"))
        {
            return true;
        }
    }
    false
}

/// Returns true if a response `Content-Type` header indicates HTML rather than API JSON.
pub fn is_html_content_type(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return false;
    };
    let mime = ct.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("text/html") || mime.eq_ignore_ascii_case("application/xhtml+xml")
}

/// Returns true if a `403 Forbidden` response body indicates Canvas rate-limit throttling
/// rather than a permanent permission error on a disabled tab.
pub fn is_rate_limit_forbidden_body(body: &str) -> bool {
    body.to_ascii_lowercase().contains("rate limit exceeded")
}

/// Returns true if a `401 Unauthorized` response body from Canvas indicates a per-resource
/// permission denial for an already-authenticated user (Canvas LMS commonly returns HTTP 401
/// with `{"status":"unauthorized","errors":[{"message":"user not authorized to perform that action"}]}`
/// when a course tab or file is restricted, rather than HTTP 403).
pub fn is_canvas_permission_denied_401_body(body: &str) -> bool {
    body.to_ascii_lowercase()
        .contains("user not authorized to perform that action")
}

/// Returns true if a URL path clearly belongs to a Canvas login or institutional SSO gate.
pub fn is_login_or_sso_url(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    let login_prefixes = [
        "/login",
        "/signin",
        "/sign-in",
        "/sso",
        "/saml",
        "/shibboleth",
        "/idp/",
        "/cas/login",
        "/adfs/",
        "/oauth2/authorize",
        "/oauth/authorize",
    ];
    if login_prefixes.iter().any(|p| path.starts_with(p)) {
        return true;
    }
    path.contains("/login/saml")
        || path.contains("/login/canvas")
        || path.contains("/login/ldap")
        || path.contains("/idp/profile/")
        || path.contains("/saml2/")
}

/// Parses an HTTP `Retry-After` delta-seconds header clamped to `max_backoff_ms`.
pub fn parse_retry_after_ms(header_val: &str, max_backoff_ms: u64) -> Option<u64> {
    let trimmed = header_val.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs.saturating_mul(1_000).min(max_backoff_ms));
    }
    if let Ok(secs_f) = trimmed.parse::<f64>() {
        if secs_f.is_finite() && secs_f >= 0.0 {
            let ms = (secs_f * 1_000.0) as u64;
            return Some(ms.min(max_backoff_ms));
        }
    }
    None
}

/// Returns true if a `LockerError` represents an HTTP 404 Not Found from Canvas.
pub fn is_http_not_found(err: &LockerError) -> bool {
    match err {
        LockerError::Network { message, details } => {
            message.contains("HTTP 404")
                || details
                    .as_deref()
                    .map(|d| d.contains("HTTP 404"))
                    .unwrap_or(false)
        }
        _ => false,
    }
}

fn decode_canvas_json<T: DeserializeOwned>(body: &str, url: &Url) -> LockerResult<T> {
    let clean = strip_xssi_prefix(body);
    serde_json::from_str(clean).map_err(|err| {
        LockerError::internal(format!(
            "Failed to parse Canvas JSON response from {}",
            url.path()
        ))
        .with_details(format!(
            "{err}; body snippet: {}",
            truncate_snippet(clean, 160)
        ))
    })
}

fn append_query_pairs(url: &mut Url, query: &[(&str, &str)]) {
    if query.is_empty() {
        return;
    }
    let mut pairs = url.query_pairs_mut();
    for (k, v) in query {
        pairs.append_pair(k, v);
    }
}

fn ensure_per_page(url: &mut Url, per_page: u32) {
    let has_per_page = url.query_pairs().any(|(k, _)| k == "per_page");
    if !has_per_page {
        url.query_pairs_mut()
            .append_pair("per_page", &per_page.to_string());
    }
}

fn header_str(headers: &HeaderMap, name: reqwest::header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn truncate_snippet(input: &str, max_chars: usize) -> String {
    let mut out: String = input.chars().take(max_chars).collect();
    if input.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_xssi_prefix_with_bom_and_whitespace() {
        assert_eq!(strip_xssi_prefix(r#"while(1);{"id":42}"#), r#"{"id":42}"#);
        assert_eq!(
            strip_xssi_prefix("\u{feff}  \n\twhile(1);  [1, 2, 3]"),
            "[1, 2, 3]"
        );
        assert_eq!(
            strip_xssi_prefix("  \u{feff}{\"ok\":true}"),
            "{\"ok\":true}"
        );
        assert_eq!(strip_xssi_prefix(r#"{"plain":1}"#), r#"{"plain":1}"#);
    }

    #[test]
    fn parses_rfc5988_next_links() {
        let header = r#"<https://canvas.edu/api/v1/courses?page=1&per_page=100>; rel="current", <https://canvas.edu/api/v1/courses?page=2&per_page=100&include=a,b>; rel="next", <https://canvas.edu/api/v1/courses?page=5&per_page=100>; rel="last""#;
        assert_eq!(
            parse_next_link(header).as_deref(),
            Some("https://canvas.edu/api/v1/courses?page=2&per_page=100&include=a,b")
        );

        let unquoted = "<https://canvas.edu/api/v1/files?page=3>; rel=next";
        assert_eq!(
            parse_next_link(unquoted).as_deref(),
            Some("https://canvas.edu/api/v1/files?page=3")
        );

        let no_next = r#"<https://canvas.edu/api/v1/courses?page=2>; rel="current", <https://canvas.edu/api/v1/courses?page=1>; rel="prev""#;
        assert_eq!(parse_next_link(no_next), None);
    }

    #[test]
    fn distinguishes_rate_limit_403_from_forbidden_403() {
        assert!(is_rate_limit_forbidden_body(
            "403 Forbidden (Rate Limit Exceeded)"
        ));
        assert!(is_rate_limit_forbidden_body(
            r#"{"errors":[{"message":"Rate limit exceeded"}]}"#
        ));
        assert!(!is_rate_limit_forbidden_body(
            r#"{"errors":[{"message":"unauthorized"}]}"#
        ));
        assert!(!is_rate_limit_forbidden_body(
            "user not authorized to perform that action"
        ));
    }

    #[test]
    fn distinguishes_canvas_permission_denied_401_from_session_expiry() {
        assert!(is_canvas_permission_denied_401_body(
            r#"{"status":"unauthorized","errors":[{"message":"user not authorized to perform that action"}]}"#
        ));
        assert!(!is_canvas_permission_denied_401_body(
            r#"{"errors":[{"message":"Invalid access token."}]}"#
        ));
        assert!(!is_canvas_permission_denied_401_body(
            r#"{"status":"unauthenticated","errors":[{"message":"user authorisation required"}]}"#
        ));
    }

    #[test]
    fn detects_http_not_found_without_matching_numeric_ids() {
        let not_found = LockerError::network(
            "Canvas resource not found: /api/v1/courses/72952/pages (HTTP 404)",
        )
        .with_details("HTTP 404: {\"status\":\"not_found\"}");
        assert!(is_http_not_found(&not_found));

        let server_err_with_404_id =
            LockerError::network("Canvas API returned HTTP 500 for /api/v1/courses/40412/pages")
                .with_details("internal error");
        assert!(!is_http_not_found(&server_err_with_404_id));
    }

    #[test]
    fn detects_html_content_types_and_login_urls() {
        assert!(is_html_content_type(Some("text/html; charset=utf-8")));
        assert!(is_html_content_type(Some("TEXT/HTML")));
        assert!(is_html_content_type(Some("application/xhtml+xml")));
        assert!(!is_html_content_type(Some(
            "application/json; charset=utf-8"
        )));
        assert!(!is_html_content_type(None));

        assert!(is_login_or_sso_url(
            &Url::parse("https://canvas.edu/login/saml").unwrap()
        ));
        assert!(is_login_or_sso_url(
            &Url::parse("https://idp.edu/idp/profile/SAML2/Redirect/SSO").unwrap()
        ));
        assert!(!is_login_or_sso_url(
            &Url::parse("https://instructure-uploads.s3.amazonaws.com/bucket/slides.pdf").unwrap()
        ));
        assert!(!is_login_or_sso_url(
            &Url::parse("https://canvas.edu/courses/101/files/5001/download").unwrap()
        ));
    }

    #[test]
    fn external_download_url_validation_blocks_ssrf_targets() {
        let prod_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.northstate.edu".into(),
            token: "test-token".into(),
        };
        let prod_client = CanvasClient::new(prod_cred).unwrap();

        assert!(prod_client
            .validate_external_download_url(
                &Url::parse("https://instructure-uploads.s3.amazonaws.com/slides.pdf").unwrap()
            )
            .is_ok());

        for blocked in [
            "https://127.0.0.1/secret",
            "https://[::1]/secret",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/internal",
            "https://metadata.google.internal/computeMetadata/v1/",
            "http://instructure-uploads.s3.amazonaws.com/slides.pdf",
        ] {
            assert!(
                prod_client
                    .validate_external_download_url(&Url::parse(blocked).unwrap())
                    .is_err(),
                "expected SSRF rejection for {blocked}"
            );
        }

        let test_cred = StoredCredential::PersonalAccessToken {
            base_url: "http://127.0.0.1:4100".into(),
            token: "test-token".into(),
        };
        let test_client = CanvasClient::with_config(
            test_cred,
            CanvasClientConfig {
                allow_localhost_http: true,
                ..CanvasClientConfig::default()
            },
        )
        .unwrap();
        assert!(test_client
            .validate_external_download_url(&Url::parse("http://127.0.0.1:4101/s3/f.pdf").unwrap())
            .is_ok());
        assert!(test_client
            .validate_external_download_url(
                &Url::parse("https://169.254.169.254/latest/meta-data/").unwrap()
            )
            .is_err());
    }

    #[test]
    fn formats_dns_resolution_failures_distinctly_from_ssrf_blocks() {
        let dns_rej = SsrfRejection::DnsResolutionFailed {
            host: "a1-42.cluster1.canvas-user-content.com".into(),
            reason: "failed to lookup address information: nodename nor servname provided".into(),
        };

        let dl_err =
            format_external_ssrf_or_dns_error("External download", "External download", &dns_rej);
        let dl_msg = dl_err.to_string();
        assert!(
            dl_msg.contains("External download DNS resolution failed"),
            "unexpected DNS error message: {dl_msg}"
        );
        assert!(
            !dl_msg.contains("blocked by SSRF guard") && !dl_msg.contains("SSRF"),
            "DNS failure must NOT claim SSRF block: {dl_msg}"
        );

        let head_err =
            format_external_ssrf_or_dns_error("External HEAD request", "External HEAD", &dns_rej);
        let head_msg = head_err.to_string();
        assert!(
            head_msg.contains("External HEAD DNS resolution failed"),
            "unexpected HEAD DNS error message: {head_msg}"
        );
        assert!(
            !head_msg.contains("blocked by SSRF guard") && !head_msg.contains("SSRF"),
            "HEAD DNS failure must NOT claim SSRF block: {head_msg}"
        );

        let ip_rej = SsrfRejection::BlockedIp(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        let ip_err =
            format_external_ssrf_or_dns_error("External download", "External download", &ip_rej);
        assert!(
            ip_err.to_string().contains("blocked by SSRF guard"),
            "BlockedIp must report SSRF block: {ip_err}"
        );

        let host_rej = SsrfRejection::BlockedHost("metadata.google.internal".into());
        let host_err = format_external_ssrf_or_dns_error(
            "External HEAD request",
            "External HEAD",
            &host_rej,
        );
        assert!(
            host_err.to_string().contains("blocked by SSRF guard"),
            "BlockedHost must report SSRF block: {host_err}"
        );
    }

    fn test_canvas_client(base_url: String, max_retries: u32) -> CanvasClient {
        CanvasClient::with_config(
            StoredCredential::PersonalAccessToken {
                base_url,
                token: "test-token".into(),
            },
            CanvasClientConfig {
                allow_localhost_http: true,
                max_retries,
                initial_backoff_ms: 5,
                max_backoff_ms: 20,
                rate_limit_min_jitter_ms: 0,
                rate_limit_max_jitter_ms: 0,
                ..CanvasClientConfig::default()
            },
        )
        .unwrap()
    }

    #[tokio::test]
    async fn download_retries_transient_503_across_external_redirect_and_succeeds() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let cdn_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cdn_addr = cdn_listener.local_addr().unwrap();
        let cdn_hits = Arc::new(AtomicUsize::new(0));
        let cdn_hits_task = cdn_hits.clone();

        let cdn_task = tokio::spawn(async move {
            for attempt_idx in 0..3 {
                let (mut stream, _) = cdn_listener.accept().await.unwrap();
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&req_buf[..n]).to_ascii_lowercase();
                assert!(
                    !req_text.contains("authorization:") && !req_text.contains("cookie:"),
                    "External CDN hop must never receive Canvas credentials"
                );
                cdn_hits_task.fetch_add(1, Ordering::SeqCst);

                let resp = match attempt_idx {
                    0 => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 11\r\nConnection: close\r\n\r\nunavailable",
                    1 => "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 11\r\nConnection: close\r\n\r\nbad gateway",
                    _ => "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: 13\r\nConnection: close\r\n\r\n%PDF-1.7 test",
                };
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let canvas_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let canvas_addr = canvas_listener.local_addr().unwrap();
        let canvas_hits = Arc::new(AtomicUsize::new(0));
        let canvas_hits_task = canvas_hits.clone();
        let redirect_target = format!("http://{cdn_addr}/file.pdf");

        let canvas_task = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = canvas_listener.accept().await.unwrap();
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf).await.unwrap();
                canvas_hits_task.fetch_add(1, Ordering::SeqCst);
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {redirect_target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let client = test_canvas_client(format!("http://{canvas_addr}"), 3);
        let downloaded = client
            .download_canvas_file("/courses/1/files/42/download")
            .await
            .expect("download should succeed after transient 503/502 retries");

        assert_eq!(downloaded.bytes, b"%PDF-1.7 test");
        assert_eq!(cdn_hits.load(Ordering::SeqCst), 3);
        assert_eq!(canvas_hits.load(Ordering::SeqCst), 3);

        cdn_task.await.unwrap();
        canvas_task.await.unwrap();
    }

    #[tokio::test]
    async fn download_retries_transient_transport_error_and_succeeds() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = hits.clone();

        let server = tokio::spawn(async move {
            for attempt_idx in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                hits_task.fetch_add(1, Ordering::SeqCst);
                if attempt_idx < 2 {
                    // Drop the TCP connection immediately before responding to trigger a transport error.
                    drop(stream);
                    continue;
                }
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf).await.unwrap();
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello world";
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let client = test_canvas_client(format!("http://{addr}"), 3);
        let downloaded = client
            .download_canvas_file("/courses/1/files/77/download")
            .await
            .expect("download should recover from transient dropped connections");

        assert_eq!(downloaded.bytes, b"hello world");
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn download_exhausts_transport_retries_cleanly() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = hits.clone();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (stream, _) = listener.accept().await.unwrap();
                hits_task.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });

        let client = test_canvas_client(format!("http://{addr}"), 2);
        let err = client
            .download_canvas_file("/courses/1/files/78/download")
            .await
            .expect_err("persistent transport failures should fail after exhausting retries");

        assert!(matches!(err, LockerError::Network { .. }));
        assert_eq!(hits.load(Ordering::SeqCst), 3); // 1 initial attempt + 2 retries
        server.await.unwrap();
    }

    #[tokio::test]
    async fn download_fails_immediately_without_retry_on_ssrf_block_and_non_retryable_statuses() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. SSRF policy block via redirect to link-local metadata IP must not retry.
        let ssrf_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ssrf_addr = ssrf_listener.local_addr().unwrap();
        let ssrf_hits = Arc::new(AtomicUsize::new(0));
        let ssrf_hits_task = ssrf_hits.clone();

        let ssrf_server = tokio::spawn(async move {
            while let Ok((mut stream, _)) = ssrf_listener.accept().await {
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf).await;
                ssrf_hits_task.fetch_add(1, Ordering::SeqCst);
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let ssrf_client = test_canvas_client(format!("http://{ssrf_addr}"), 3);
        let ssrf_err = ssrf_client
            .download_canvas_file("/courses/1/files/99/download")
            .await
            .expect_err("SSRF redirect must fail");
        assert!(
            ssrf_err.to_string().contains("blocked by SSRF guard"),
            "Expected SSRF block error, got: {ssrf_err}"
        );
        assert_eq!(
            ssrf_hits.load(Ordering::SeqCst),
            1,
            "SSRF policy block must NOT retry"
        );
        ssrf_server.abort();

        // 2. Non-retryable HTTP 404 and non-rate-limit 403 must fail immediately without retry.
        let status_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let status_addr = status_listener.local_addr().unwrap();
        let status_hits = Arc::new(AtomicUsize::new(0));
        let status_hits_task = status_hits.clone();

        let status_server = tokio::spawn(async move {
            while let Ok((mut stream, _)) = status_listener.accept().await {
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                status_hits_task.fetch_add(1, Ordering::SeqCst);
                let resp = if req.contains("/404") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
                } else {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\nConnection: close\r\n\r\nforbidden"
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let status_client = test_canvas_client(format!("http://{status_addr}"), 3);
        let err_404 = status_client
            .download_canvas_file("/404")
            .await
            .expect_err("404 must fail");
        assert!(err_404.to_string().contains("HTTP 404"));
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);

        let err_403 = status_client
            .download_canvas_file("/403")
            .await
            .expect_err("403 forbidden must fail");
        assert!(matches!(err_403, LockerError::CanvasForbidden { .. }));
        assert_eq!(status_hits.load(Ordering::SeqCst), 2);
        status_server.abort();
    }
}
