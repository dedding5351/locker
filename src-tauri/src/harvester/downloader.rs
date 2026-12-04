use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, LOCATION};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use url::Url;

use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::{
    has_attachment_disposition, host_matches_domain, is_cloud_storage_host,
    is_downloadable_content_type, is_html_content_type, is_ip_allowed, is_login_or_sso_redirect,
    validate_external_url, validate_parsed_external_url, HarvesterConfig, SsrfRejection,
};
use crate::models::LinkedResourceStatus;

/// Error returned by [`SsrfGuardingDnsResolver`] when DNS resolution fails or resolves
/// to a private/loopback/link-local/reserved IP address.
#[derive(Debug, Clone)]
pub struct SsrfDnsError(pub SsrfRejection);

impl std::fmt::Display for SsrfDnsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for SsrfDnsError {}

/// Custom `reqwest::dns::Resolve` implementation that resolves hostnames once via
/// `tokio::net::lookup_host` and validates every returned IP against Locker's SSRF policy
/// before handing the pinned `SocketAddr` list directly to hyper's TCP connector.
///
/// Performing validation inside `reqwest`'s DNS hook eliminates the TOCTOU DNS-rebinding
/// window between pre-validation and socket connection.
#[derive(Debug, Clone)]
pub struct SsrfGuardingDnsResolver {
    allow_loopback: bool,
}

impl SsrfGuardingDnsResolver {
    pub fn new(allow_loopback: bool) -> Self {
        Self { allow_loopback }
    }
}

impl reqwest::dns::Resolve for SsrfGuardingDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        let allow_loopback = self.allow_loopback;
        Box::pin(async move {
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> {
                    Box::new(SsrfDnsError(SsrfRejection::DnsResolutionFailed {
                        host: host.clone(),
                        reason: e.to_string(),
                    }))
                })?
                .collect();

            if resolved.is_empty() {
                let err: Box<dyn std::error::Error + Send + Sync> =
                    Box::new(SsrfDnsError(SsrfRejection::DnsResolutionFailed {
                        host,
                        reason: "DNS lookup returned zero addresses".to_string(),
                    }));
                return Err(err);
            }

            for addr in &resolved {
                if !is_ip_allowed(addr.ip(), allow_loopback) {
                    let err: Box<dyn std::error::Error + Send + Sync> =
                        Box::new(SsrfDnsError(SsrfRejection::BlockedIp(addr.ip())));
                    return Err(err);
                }
            }

            let addrs: reqwest::dns::Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

/// Extracts an embedded [`SsrfRejection`] from a `reqwest::Error` source chain if the request
/// was rejected by [`SsrfGuardingDnsResolver`].
pub fn extract_ssrf_dns_rejection(
    err: &(dyn std::error::Error + 'static),
) -> Option<SsrfRejection> {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(src) = current {
        if let Some(ssrf) = src.downcast_ref::<SsrfDnsError>() {
            return Some(ssrf.0.clone());
        }
        current = src.source();
    }
    None
}

/// Outcome of fetching an external URL via the cookie-free SSRF-guarded downloader.
#[derive(Debug, Clone)]
pub enum FetchOutcome {
    Success {
        final_url: Url,
        status_code: u16,
        content_type: Option<String>,
        content_disposition: Option<String>,
        bytes: Vec<u8>,
    },
    Downgraded {
        final_url: Option<Url>,
        status: LinkedResourceStatus,
        http_status: Option<u16>,
        reason: String,
    },
}

/// Strictly cookie-free, Authorization-free HTTP client for harvesting external URLs.
///
/// Enforces:
/// - Zero cookies and zero Canvas credentials.
/// - Per-host concurrency cap (default 2) and global concurrency cap (default 4).
/// - Hop-by-hop redirect validation against SSRF and login/SSO gates.
/// - Connect/header timeout (`15s` default) and body streaming timeout (`60s` default).
/// - Strict maximum download size via both `Content-Length` pre-check and live stream counter.
#[derive(Clone)]
pub struct ExternalHttpClient {
    client: reqwest::Client,
    config: HarvesterConfig,
    global_semaphore: Arc<Semaphore>,
    host_semaphores: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
}

impl std::fmt::Debug for ExternalHttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalHttpClient")
            .field("config", &self.config)
            .finish()
    }
}

impl ExternalHttpClient {
    /// Builds a new cookie-free external downloader using the given `HarvesterConfig`.
    pub fn new(config: HarvesterConfig) -> LockerResult<Self> {
        let client = reqwest::Client::builder()
            .cookie_store(false)
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Some(Duration::from_secs(10)))
            .dns_resolver(Arc::new(SsrfGuardingDnsResolver::new(
                config.allow_loopback_for_tests,
            )))
            .connect_timeout(Duration::from_secs(config.connect_timeout_secs.max(1)))
            .user_agent(config.user_agent.clone())
            .build()
            .map_err(|e| {
                LockerError::internal("Failed to construct external harvester HTTP client")
                    .with_details(e.to_string())
            })?;

        let global_permits = config.global_concurrency.max(1);
        Ok(Self {
            client,
            config,
            global_semaphore: Arc::new(Semaphore::new(global_permits)),
            host_semaphores: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn config(&self) -> &HarvesterConfig {
        &self.config
    }

    fn host_semaphore(&self, host: &str) -> Arc<Semaphore> {
        let key = host.to_ascii_lowercase();
        let mut map = self
            .host_semaphores
            .lock()
            .expect("host_semaphores mutex poisoned");
        map.entry(key)
            .or_insert_with(|| Arc::new(Semaphore::new(self.config.per_host_concurrency.max(1))))
            .clone()
    }

    /// Fetches a resource, attempting `canonical_download_url` first when provided
    /// (for example, `https://arxiv.org/pdf/<id>.pdf`, Google Docs PDF export, Dropbox `dl=1`,
    /// or `raw.githubusercontent.com`) and falling back gracefully to `original_url` only when
    /// appropriate (never swallowing auth-wall redirects or cloud HTML login shells).
    pub async fn fetch_resource(
        &self,
        original_url: &str,
        canonical_download_url: Option<&str>,
        max_bytes: u64,
    ) -> FetchOutcome {
        if let Some(canonical) = canonical_download_url {
            if canonical != original_url {
                let candidate = self.fetch_url_with_limit(canonical, max_bytes).await;
                let is_cloud = Url::parse(original_url)
                    .map(|u| is_cloud_storage_host(&u))
                    .unwrap_or(false)
                    || Url::parse(canonical)
                        .map(|u| is_cloud_storage_host(&u))
                        .unwrap_or(false);

                match candidate {
                    FetchOutcome::Success {
                        ref content_type,
                        ref content_disposition,
                        ref bytes,
                        ..
                    } => {
                        let looks_like_pdf = bytes.starts_with(b"%PDF-");
                        let ct_is_html = content_type
                            .as_deref()
                            .map(is_html_content_type)
                            .unwrap_or(false);
                        let body_is_html = !looks_like_pdf && looks_like_html_bytes(bytes);
                        let downloadable_ct = content_type
                            .as_deref()
                            .map(is_downloadable_content_type)
                            .unwrap_or(false);
                        let attachment = has_attachment_disposition(content_disposition.as_deref());

                        if looks_like_pdf
                            || (!ct_is_html
                                && !body_is_html
                                && (downloadable_ct || attachment || !bytes.is_empty()))
                        {
                            return candidate;
                        }

                        // Only fall back from a 200 HTML response on a canonical PDF URL when
                        // the original URL is an arXiv abstract page (which has readable HTML).
                        // For cloud/other canonical download URLs, return the HTML candidate so
                        // `finalize_fetch` can inspect and downgrade login/expired shells cleanly.
                        let is_arxiv_abs = Url::parse(original_url)
                            .map(|u| {
                                u.host_str()
                                    .map(|h| host_matches_domain(h, "arxiv.org"))
                                    .unwrap_or(false)
                                    && u.path().starts_with("/abs/")
                            })
                            .unwrap_or(false);
                        if is_cloud || !is_arxiv_abs {
                            return candidate;
                        }
                    }
                    FetchOutcome::Downgraded {
                        status:
                            LinkedResourceStatus::AuthRequired
                            | LinkedResourceStatus::Paywalled
                            | LinkedResourceStatus::TooLarge,
                        ..
                    } => {
                        return candidate;
                    }
                    FetchOutcome::Downgraded { .. } if is_cloud => {
                        return candidate;
                    }
                    FetchOutcome::Downgraded { .. } => {}
                }
            }
        }

        self.fetch_url_with_limit(original_url, max_bytes).await
    }

    /// Fetches an inline image for offline article localization under `max_bytes`.
    pub async fn fetch_image(
        &self,
        url: &str,
        max_bytes: u64,
    ) -> Result<(Vec<u8>, Option<String>, Url), String> {
        match self.fetch_url_with_limit(url, max_bytes).await {
            FetchOutcome::Success {
                final_url,
                content_type,
                bytes,
                ..
            } => {
                if let Some(ref ct) = content_type {
                    let mime = ct
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    // Allow image/* and application/octet-stream (some CDNs omit image MIME).
                    if !mime.starts_with("image/") && mime != "application/octet-stream" {
                        return Err(format!("Non-image Content-Type `{mime}`"));
                    }
                }
                Ok((bytes, content_type, final_url))
            }
            FetchOutcome::Downgraded { reason, .. } => Err(reason),
        }
    }

    /// Fetches a single URL with manual hop-by-hop redirect validation, SSRF checks,
    /// concurrency limits, timeouts, and strict byte ceiling enforcement.
    pub async fn fetch_url_with_limit(&self, raw_url: &str, max_bytes: u64) -> FetchOutcome {
        let mut current_url = match validate_external_url(raw_url, &self.config) {
            Ok(u) => u,
            Err(rej) => return ssrf_downgrade(None, rej),
        };

        let header_timeout = Duration::from_secs(self.config.connect_timeout_secs.max(1));
        let body_timeout = Duration::from_secs(self.config.body_timeout_secs.max(1));

        for _hop in 0..=self.config.max_redirects {
            if let Err(rej) = validate_parsed_external_url(&current_url, &self.config) {
                return ssrf_downgrade(Some(current_url), rej);
            }

            let host_key = current_url
                .host_str()
                .unwrap_or("unknown")
                .to_ascii_lowercase();
            let host_sem = self.host_semaphore(&host_key);

            let _global_permit = match self.global_semaphore.acquire().await {
                Ok(p) => p,
                Err(_) => {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: None,
                        reason: "Harvester concurrency limiter closed".to_string(),
                    };
                }
            };
            let _host_permit = match host_sem.acquire().await {
                Ok(p) => p,
                Err(_) => {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: None,
                        reason: "Per-host concurrency limiter closed".to_string(),
                    };
                }
            };

            let req = self.client.get(current_url.clone()).header(ACCEPT, "*/*");

            let resp = match tokio::time::timeout(header_timeout, req.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    if let Some(rej) = extract_ssrf_dns_rejection(&e) {
                        return ssrf_downgrade(Some(current_url), rej);
                    }
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: None,
                        reason: format!("Network error: {e}"),
                    };
                }
                Err(_) => {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: None,
                        reason: format!(
                            "Connection/header timed out after {}s",
                            header_timeout.as_secs()
                        ),
                    };
                }
            };

            // Defense-in-depth: also validate the actual connected peer IP against SSRF.
            if let Some(peer) = resp.remote_addr() {
                if !is_ip_allowed(peer.ip(), self.config.allow_loopback_for_tests) {
                    return ssrf_downgrade(Some(current_url), SsrfRejection::BlockedIp(peer.ip()));
                }
            }

            let status = resp.status();
            let status_code = status.as_u16();

            if status.is_redirection() {
                let Some(loc_val) = resp.headers().get(LOCATION) else {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: Some(status_code),
                        reason: "Redirect response missing Location header".to_string(),
                    };
                };
                let Ok(loc_str) = loc_val.to_str() else {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: Some(status_code),
                        reason: "Redirect Location header is not valid UTF-8".to_string(),
                    };
                };
                let next_url = match current_url.join(loc_str.trim()) {
                    Ok(u) => u,
                    Err(e) => {
                        return FetchOutcome::Downgraded {
                            final_url: Some(current_url),
                            status: LinkedResourceStatus::Unreachable,
                            http_status: Some(status_code),
                            reason: format!("Invalid redirect Location `{loc_str}`: {e}"),
                        };
                    }
                };

                if let Err(rej) = validate_parsed_external_url(&next_url, &self.config) {
                    return ssrf_downgrade(Some(next_url), rej);
                }

                if is_login_or_sso_redirect(&next_url) {
                    return FetchOutcome::Downgraded {
                        final_url: Some(next_url),
                        status: LinkedResourceStatus::AuthRequired,
                        http_status: Some(status_code),
                        reason: "Redirected to sign-in or institutional SSO gate".to_string(),
                    };
                }

                current_url = next_url;
                continue;
            }

            if status_code == 401 || status_code == 403 || status_code == 429 {
                return FetchOutcome::Downgraded {
                    final_url: Some(current_url),
                    status: LinkedResourceStatus::AuthRequired,
                    http_status: Some(status_code),
                    reason: format!("Remote server returned HTTP {status_code}"),
                };
            }

            if status_code == 402 {
                return FetchOutcome::Downgraded {
                    final_url: Some(current_url),
                    status: LinkedResourceStatus::Paywalled,
                    http_status: Some(status_code),
                    reason: "Remote server returned HTTP 402 Payment Required".to_string(),
                };
            }

            if !status.is_success() {
                return FetchOutcome::Downgraded {
                    final_url: Some(current_url),
                    status: LinkedResourceStatus::Unreachable,
                    http_status: Some(status_code),
                    reason: format!("Remote server returned HTTP {status_code}"),
                };
            }

            let content_type = resp
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let content_disposition = resp
                .headers()
                .get(CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());

            // Early abort on Content-Length header exceeding limit.
            if let Some(cl_val) = resp.headers().get(CONTENT_LENGTH) {
                if let Ok(cl_str) = cl_val.to_str() {
                    if let Ok(cl_num) = cl_str.trim().parse::<u64>() {
                        if cl_num > max_bytes {
                            return FetchOutcome::Downgraded {
                                final_url: Some(current_url),
                                status: LinkedResourceStatus::TooLarge,
                                http_status: Some(status_code),
                                reason: format!(
                                    "File size ({cl_num} bytes) exceeds limit ({max_bytes} bytes)"
                                ),
                            };
                        }
                    }
                }
            }
            if let Some(cl_num) = resp.content_length() {
                if cl_num > max_bytes {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::TooLarge,
                        http_status: Some(status_code),
                        reason: format!(
                            "File size ({cl_num} bytes) exceeds limit ({max_bytes} bytes)"
                        ),
                    };
                }
            }

            // Stream body with cumulative byte counter and body timeout.
            let body_res = tokio::time::timeout(body_timeout, async move {
                let mut stream = resp.bytes_stream();
                let mut buf = Vec::new();
                while let Some(chunk_res) = stream.next().await {
                    let chunk = chunk_res.map_err(|e| {
                        (
                            LinkedResourceStatus::Unreachable,
                            format!("Body stream read error: {e}"),
                        )
                    })?;
                    let next_len = (buf.len() as u64).saturating_add(chunk.len() as u64);
                    if next_len > max_bytes {
                        return Err((
                            LinkedResourceStatus::TooLarge,
                            format!("Streamed body exceeded limit ({max_bytes} bytes)"),
                        ));
                    }
                    buf.extend_from_slice(&chunk);
                }
                Ok(buf)
            })
            .await;

            match body_res {
                Ok(Ok(bytes)) => {
                    return FetchOutcome::Success {
                        final_url: current_url,
                        status_code,
                        content_type,
                        content_disposition,
                        bytes,
                    };
                }
                Ok(Err((downgrade_status, reason))) => {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: downgrade_status,
                        http_status: Some(status_code),
                        reason,
                    };
                }
                Err(_) => {
                    return FetchOutcome::Downgraded {
                        final_url: Some(current_url),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: Some(status_code),
                        reason: format!(
                            "Body download timed out after {}s",
                            body_timeout.as_secs()
                        ),
                    };
                }
            }
        }

        FetchOutcome::Downgraded {
            final_url: Some(current_url),
            status: LinkedResourceStatus::Unreachable,
            http_status: None,
            reason: format!("Exceeded maximum redirects ({})", self.config.max_redirects),
        }
    }
}

fn ssrf_downgrade(final_url: Option<Url>, rej: SsrfRejection) -> FetchOutcome {
    let reason = match &rej {
        SsrfRejection::DnsResolutionFailed { .. } => rej.to_string(),
        _ => format!("Blocked by SSRF guard: {rej}"),
    };
    FetchOutcome::Downgraded {
        final_url,
        status: LinkedResourceStatus::Unreachable,
        http_status: None,
        reason,
    }
}

/// Sniffs whether a response body starts with HTML markup (e.g. a cloud login or error shell
/// served with a missing or generic `Content-Type`).
pub fn looks_like_html_bytes(bytes: &[u8]) -> bool {
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let prefix_len = slice.len().min(512);
    let head = String::from_utf8_lossy(&slice[..prefix_len]);
    let trimmed = head.trim_start().to_ascii_lowercase();
    trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<head")
        || (trimmed.starts_with("<!--") && trimmed.contains("<html"))
}

/// Computes lowercase SHA-256 hex digest for a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Extracts a safe local filename from `Content-Disposition`, URL path, or anchor text,
/// appending an extension inferred from `Content-Type` when needed.
pub fn extract_filename(
    content_disposition: Option<&str>,
    final_url: &Url,
    anchor_text: Option<&str>,
    content_type: Option<&str>,
) -> String {
    let from_cd = content_disposition.and_then(parse_content_disposition_filename);
    let from_url = final_url
        .path_segments()
        .and_then(|mut segs| segs.rfind(|s| !s.is_empty()))
        .map(|seg| {
            percent_encoding::percent_decode_str(seg)
                .decode_utf8_lossy()
                .into_owned()
        })
        .filter(|s| {
            let trimmed = s.trim();
            !trimmed.is_empty()
                && !matches!(
                    trimmed.to_ascii_lowercase().as_str(),
                    "download" | "export" | "pdf"
                )
        });
    let from_anchor = anchor_text
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let raw_name = from_cd
        .or(from_url)
        .or(from_anchor)
        .unwrap_or_else(|| "downloaded-resource".to_string());

    let mut clean = sanitize_filename(&raw_name);
    let inferred_ext = content_type.and_then(extension_from_content_type);

    if let Some(ext) = inferred_ext {
        let has_ext = clean
            .rsplit_once('.')
            .map(|(stem, e)| {
                !stem.is_empty()
                    && !e.is_empty()
                    && e.len() <= 10
                    && e.chars().all(|c| c.is_ascii_alphanumeric())
            })
            .unwrap_or(false);
        if !has_ext {
            clean = sanitize_filename(&format!("{clean}.{ext}"));
        }
    }

    clean
}

/// Parses `filename*=` (RFC 5987) or `filename=` from an HTTP `Content-Disposition` header.
pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';').skip(1) {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("filename*=") {
            let val = trimmed["filename*=".len()..].trim().trim_matches('"');
            // Format: charset'lang'encoded-value (e.g. UTF-8''paper%20v2.pdf)
            let encoded = val.rsplit('\'').next().unwrap_or(val);
            let decoded = percent_encoding::percent_decode_str(encoded)
                .decode_utf8_lossy()
                .trim()
                .to_string();
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }

    for part in header.split(';').skip(1) {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("filename=") {
            let val = trimmed["filename=".len()..]
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }

    None
}

/// Maps common document/media MIME types to canonical file extensions.
pub fn extension_from_content_type(content_type: &str) -> Option<&'static str> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    match mime.as_str() {
        "application/pdf" => Some("pdf"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
        "application/msword" => Some("doc"),
        "application/vnd.ms-powerpoint" => Some("ppt"),
        "application/vnd.ms-excel" => Some("xls"),
        "text/csv" => Some("csv"),
        "text/tab-separated-values" => Some("tsv"),
        "application/x-ipynb+json" => Some("ipynb"),
        "application/zip" | "application/x-zip-compressed" => Some("zip"),
        "text/markdown" => Some("md"),
        "text/plain" => Some("txt"),
        "application/rtf" => Some("rtf"),
        "application/epub+zip" => Some("epub"),
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/svg+xml" => Some("svg"),
        "image/avif" => Some("avif"),
        _ => mime_guess::get_mime_extensions_str(&mime).and_then(|exts| exts.first().copied()),
    }
}

/// Sanitizes a single path filename segment according to Locker's disk safety rules:
/// strips OS-reserved chars, collapses whitespace, avoids Windows reserved device names,
/// and caps segment length at 100 chars while preserving the extension.
pub fn sanitize_filename(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(
            ch,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
        ) || ch.is_control()
        {
            out.push('-');
        } else {
            out.push(ch);
        }
    }

    // Collapse consecutive whitespace into single spaces and trim edges/trailing dots.
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut trimmed = collapsed
        .trim_matches(|c: char| c == '.' || c == ' ' || c == '-')
        .to_string();

    if trimmed.is_empty() {
        return "untitled".to_string();
    }

    // Avoid Windows reserved names (CON, PRN, AUX, NUL, COM1..COM9, LPT1..LPT9).
    let (stem, ext_opt) = match trimmed.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 10 => (s, Some(e)),
        _ => (trimmed.as_str(), None),
    };
    let upper_stem = stem.to_ascii_uppercase();
    let is_windows_reserved = matches!(
        upper_stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_windows_reserved {
        trimmed = match ext_opt {
            Some(ext) => format!("{stem}_.{ext}"),
            None => format!("{stem}_"),
        };
    }

    // Cap single segment to 100 characters preserving file extension.
    if trimmed.chars().count() > 100 {
        if let Some((s, e)) = trimmed.rsplit_once('.') {
            if !s.is_empty() && e.len() <= 10 {
                let max_stem_chars = 100usize.saturating_sub(e.chars().count() + 1);
                let trunc_stem: String = s.chars().take(max_stem_chars).collect();
                let trunc_stem = trunc_stem.trim_end_matches([' ', '.']);
                return format!("{trunc_stem}.{e}");
            }
        }
        return trimmed
            .chars()
            .take(100)
            .collect::<String>()
            .trim_end_matches([' ', '.'])
            .to_string();
    }

    trimmed
}
