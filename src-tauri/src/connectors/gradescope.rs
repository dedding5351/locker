use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, LOCATION,
    RETRY_AFTER,
};
use reqwest::StatusCode;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::Mutex;
use url::Url;

use crate::auth::types::{
    is_localhost_host, normalize_institution_url, StoredCookie, StoredCredential,
};
use crate::error::{LockerError, LockerResult};
use crate::harvester::classifier::{
    is_ip_allowed, validate_parsed_external_url, HarvesterConfig, SsrfRejection,
};
use crate::harvester::downloader::{extract_ssrf_dns_rejection, SsrfGuardingDnsResolver};

/// Default production Gradescope origin.
pub const DEFAULT_GRADESCOPE_BASE_URL: &str = "https://www.gradescope.com";

/// Primary Rails session cookie required for authenticated Gradescope requests.
pub const GRADESCOPE_SESSION_COOKIE_NAME: &str = "_gradescope_session";

/// Signed user token cookie required alongside `_gradescope_session` on Gradescope.
pub const GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME: &str = "signed_token";

const USER_AGENT: &str = "Locker/0.1.0 (Local Academic Archive; Read-Only)";
const CF_MITIGATED_HEADER: &str = "cf-mitigated";
const MAX_DIAGNOSTIC_JSON_DEPTH: usize = 8;

/// Configuration knobs for [`GradescopeClient`].
///
/// Production defaults enforce conservative human-paced throttling (`request_delay_ms = 450` with
/// jitter) and strict HTTPS-only origins. Offline mock tests can use
/// [`GradescopeClientConfig::for_tests`] or set `request_delay_ms: 0` and
/// `allow_localhost_http: true`.
#[derive(Debug, Clone)]
pub struct GradescopeClientConfig {
    /// Minimum polite delay in milliseconds between sequential Gradescope requests.
    /// Defaults to `450` ms in production; setting `0` disables polite throttling (for tests).
    pub request_delay_ms: u64,
    /// Additional bounded pseudo-random jitter in milliseconds added when `request_delay_ms > 0`.
    /// Defaults to `250` ms (yielding 450–700 ms pacing in production). Ignored when
    /// `request_delay_ms == 0`.
    pub request_jitter_ms: u64,
    pub max_redirects: usize,
    pub max_retries: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub max_download_bytes: usize,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub download_timeout: Duration,
    pub allow_localhost_http: bool,
}

impl Default for GradescopeClientConfig {
    fn default() -> Self {
        Self {
            request_delay_ms: 450,
            request_jitter_ms: 250,
            max_redirects: 10,
            max_retries: 4,
            initial_backoff_ms: 1_000,
            max_backoff_ms: 30_000,
            max_download_bytes: 150 * 1024 * 1024,
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(60),
            download_timeout: Duration::from_secs(300),
            allow_localhost_http: false,
        }
    }
}

impl GradescopeClientConfig {
    /// Fast localhost-enabled configuration intended for offline mock integration tests.
    pub fn for_tests() -> Self {
        Self {
            request_delay_ms: 0,
            request_jitter_ms: 0,
            initial_backoff_ms: 10,
            max_backoff_ms: 50,
            allow_localhost_http: true,
            ..Self::default()
        }
    }
}

/// Authenticated Gradescope user summary parsed from `GET /account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeProfile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub course_count: usize,
}

/// Student-enrolled course card parsed from `GET /account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeCourse {
    pub course_id: String,
    pub short_name: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignment_count: Option<usize>,
    pub url: String,
}

/// Student assignment row parsed from `GET /courses/{cid}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeAssignment {
    pub assignment_id: String,
    pub course_id: String,
    pub title: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late_due_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_submission_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission_url: Option<String>,
}

/// Classification of a Gradescope submission page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradescopeSubmissionKind {
    Pdf,
    Programming,
    Online,
    Unknown,
}

/// Single rubric criterion extracted from a graded Gradescope submission.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeRubricItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question_title: Option<String>,
    pub description: String,
    pub weight: f64,
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
}

/// Grader/TA comment extracted from a Gradescope submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeGraderComment {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub body: String,
}

/// Student regrade request and staff response extracted from a Gradescope submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeRegradeRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question_title: Option<String>,
    pub status: String,
    pub student_comment: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staff_response: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

/// Individual autograder test case from Gradescope `results.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeAutograderTest {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
}

/// Programming assignment autograder output (`results.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeAutograderResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    pub tests: Vec<GradescopeAutograderTest>,
}

/// Individual submitted source file reference for a programming assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeCodeFile {
    pub path: String,
    pub download_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

/// Complete structured details parsed from `GET /courses/{cid}/assignments/{aid}/submissions/{sid}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeSubmissionDetail {
    pub course_id: String,
    pub assignment_id: String,
    pub submission_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub submission_type: GradescopeSubmissionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graded_pdf_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_pdf_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_archive_url: Option<String>,
    pub code_files: Vec<GradescopeCodeFile>,
    pub rubric_items: Vec<GradescopeRubricItem>,
    pub grader_comments: Vec<GradescopeGraderComment>,
    pub regrade_requests: Vec<GradescopeRegradeRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autograder: Option<GradescopeAutograderResult>,
    pub page_image_urls: Vec<String>,
}

/// Detailed downloaded file payload returned by [`GradescopeClient::download_submission_file_detailed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedGradescopeFile {
    pub final_url: Url,
    pub content_type: Option<String>,
    pub content_disposition: Option<String>,
    pub filename: Option<String>,
    pub bytes: Vec<u8>,
}

/// Zero-PII structural diagnostic for one `[data-react-props]` component on a submission page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeDomComponentKeys {
    pub component_name: String,
    pub keys: Vec<String>,
    pub key_tree: Value,
}

/// Zero-PII structural key diagnostic emitted by [`inspect_submission_dom_structure`] so live
/// verification against a real Gradescope submission page confirms selector alignment without
/// logging any student PII, feedback text, or tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradescopeDomDiagnostic {
    pub components: Vec<GradescopeDomComponentKeys>,
    pub link_templates: Vec<String>,
    pub has_pdf_link: bool,
    pub has_graded_pdf_link: bool,
    pub has_original_pdf_link: bool,
    pub has_rubric_data: bool,
    pub has_autograder_data: bool,
    pub detected_selectors: Vec<String>,
}

struct GradescopePageResponse {
    headers: HeaderMap,
    body: String,
}

struct ParsedSubmissionHtml {
    detail: GradescopeSubmissionDetail,
    results_url: Option<String>,
    files_index_url: Option<String>,
}

/// Returns `true` when `cookies` contains non-empty values for both `_gradescope_session` and
/// `signed_token`.
pub fn has_gradescope_session_cookies(cookies: &[StoredCookie]) -> bool {
    let has_session = cookies
        .iter()
        .any(|c| c.name == GRADESCOPE_SESSION_COOKIE_NAME && !c.value.trim().is_empty());
    let has_signed = cookies
        .iter()
        .any(|c| c.name == GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME && !c.value.trim().is_empty());
    has_session && has_signed
}

/// Returns `true` when a `LockerError` represents a Cloudflare security challenge response.
pub fn is_cloudflare_error(err: &LockerError) -> bool {
    match err {
        LockerError::Network { message, details } => {
            message.to_ascii_lowercase().contains("cloudflare")
                || details
                    .as_deref()
                    .map(|d| {
                        let lower = d.to_ascii_lowercase();
                        lower.contains("cloudflare") || lower.contains(CF_MITIGATED_HEADER)
                    })
                    .unwrap_or(false)
        }
        _ => false,
    }
}

/// Returns `true` when a `LockerError` represents an HTTP 404 Not Found from Gradescope.
pub fn is_gradescope_not_found(err: &LockerError) -> bool {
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

/// Detects Cloudflare anti-bot challenge responses from HTTP status, headers, or HTML body.
pub fn is_cloudflare_challenge(status: StatusCode, headers: &HeaderMap, body: &str) -> bool {
    if headers.contains_key(CF_MITIGATED_HEADER) {
        return true;
    }

    if matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::SERVICE_UNAVAILABLE | StatusCode::OK
    ) {
        let lower = body.to_ascii_lowercase();
        let has_just_a_moment = lower.contains("<title>just a moment")
            || lower.contains("just a moment...")
            || lower.contains("attention required! | cloudflare");
        let has_cf_markers = lower.contains("cf-browser-verification")
            || lower.contains("/cdn-cgi/challenge-platform")
            || lower.contains("window._cf_chl_opt")
            || lower.contains("cf_chl_opt")
            || (lower.contains("cloudflare")
                && lower.contains("enable javascript and cookies to continue"));

        if has_cf_markers {
            return true;
        }
        if has_just_a_moment && status != StatusCode::OK {
            return true;
        }
    }

    false
}

/// Strictly read-only Gradescope HTTP client.
///
/// Compile-time invariant: this type ONLY issues `GET` requests. Zero `POST`, `PUT`, `PATCH`, or
/// `DELETE` operations exist anywhere in this module.
///
/// Security invariants:
/// - Constructed with `redirect::Policy::none()` and `cookie_store(false)` on two separate
///   `reqwest::Client` instances (`gradescope_http` and `external_download_http`).
/// - The Gradescope `Cookie` header is ONLY ever attached to requests whose origin matches
///   `self.base_url.origin()`.
/// - Following a `302` redirect to an external AWS S3 pre-signed URL permanently switches to
///   `external_download_http` with zero `Cookie` or `Authorization` headers.
pub struct GradescopeClient {
    base_url: Url,
    cookie_header: HeaderValue,
    gradescope_http: reqwest::Client,
    external_download_http: reqwest::Client,
    config: GradescopeClientConfig,
    last_request_at: Mutex<Option<Instant>>,
    jitter_seq: AtomicU64,
}

impl std::fmt::Debug for GradescopeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GradescopeClient")
            .field("base_url", &self.base_url.as_str())
            .field("cookie_header", &"<redacted>")
            .field("config", &self.config)
            .finish()
    }
}

impl GradescopeClient {
    /// Creates a read-only `GradescopeClient` with conservative production defaults.
    pub fn new(credential: StoredCredential) -> LockerResult<Self> {
        Self::with_config(credential, GradescopeClientConfig::default())
    }

    /// Creates a read-only `GradescopeClient` with explicit configuration.
    pub fn with_config(
        credential: StoredCredential,
        config: GradescopeClientConfig,
    ) -> LockerResult<Self> {
        let (raw_base_url, cookies) = match &credential {
            StoredCredential::SessionCookies { base_url, cookies } => (base_url, cookies),
            _ => {
                return Err(LockerError::invalid_input(
                    "Gradescope connector requires session cookies authentication",
                ));
            }
        };

        if !has_gradescope_session_cookies(cookies) {
            return Err(LockerError::auth_required(
                "Gradescope session cookies are missing required `_gradescope_session` or `signed_token`",
            ));
        }

        let base_url = normalize_institution_url(raw_base_url, config.allow_localhost_http)?;
        let raw_cookie_header = credential.cookie_header_value().ok_or_else(|| {
            LockerError::auth_required("No Gradescope session cookies were provided")
        })?;
        let cookie_header = HeaderValue::from_str(&raw_cookie_header).map_err(|_| {
            LockerError::auth_required(
                "Stored Gradescope session cookies contain invalid header bytes",
            )
        })?;

        let gradescope_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .cookie_store(false)
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Some(Duration::from_secs(30)))
            .user_agent(USER_AGENT)
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .build()
            .map_err(|err| {
                LockerError::internal("Failed to construct Gradescope HTTP client")
                    .with_details(err.to_string())
            })?;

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
                LockerError::internal("Failed to construct cookie-free S3 download HTTP client")
                    .with_details(err.to_string())
            })?;

        Ok(Self {
            base_url,
            cookie_header,
            gradescope_http,
            external_download_http,
            config,
            last_request_at: Mutex::new(None),
            jitter_seq: AtomicU64::new(0),
        })
    }

    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    pub fn config(&self) -> &GradescopeClientConfig {
        &self.config
    }

    /// Verifies that the stored Gradescope session cookies are still active via `GET /account`.
    pub async fn verify_session(&self) -> LockerResult<GradescopeProfile> {
        let resp = self.send_authenticated_get("/account", false).await?;
        parse_account_profile_html(&resp.body, self.base_url.as_str())
    }

    /// Lists student-enrolled courses from `GET /account`, excluding Instructor/Staff courses.
    pub async fn list_student_courses(&self) -> LockerResult<Vec<GradescopeCourse>> {
        let resp = self.send_authenticated_get("/account", false).await?;
        let _profile = parse_account_profile_html(&resp.body, self.base_url.as_str())?;
        Ok(parse_student_courses_html(
            &resp.body,
            self.base_url.as_str(),
        ))
    }

    /// Lists assignments for a student course via `GET /courses/{course_id}`.
    pub async fn list_course_assignments(
        &self,
        course_id: &str,
    ) -> LockerResult<Vec<GradescopeAssignment>> {
        let cid = validate_path_segment(course_id, "course_id")?;
        let path = format!("/courses/{cid}");
        let resp = self.send_authenticated_get(&path, false).await?;
        Ok(parse_course_assignments_html(
            &resp.body,
            cid,
            self.base_url.as_str(),
        ))
    }

    /// Fetches and extracts full submission details (PDF links, rubric, grader comments, regrade
    /// history, programming code files, and autograder `results.json`) via
    /// `GET /courses/{course_id}/assignments/{assignment_id}/submissions/{submission_id}`.
    pub async fn fetch_submission_detail(
        &self,
        course_id: &str,
        assignment_id: &str,
        submission_id: &str,
    ) -> LockerResult<GradescopeSubmissionDetail> {
        let cid = validate_path_segment(course_id, "course_id")?;
        let aid = validate_path_segment(assignment_id, "assignment_id")?;
        let sid = validate_path_segment(submission_id, "submission_id")?;

        let path = format!("/courses/{cid}/assignments/{aid}/submissions/{sid}");
        let resp = self.send_authenticated_get(&path, false).await?;
        let mut parsed =
            parse_submission_detail_html(&resp.body, cid, aid, sid, self.base_url.as_str());

        // 1. Optional results.json fetch for programming assignments when not inlined in props.
        if parsed.detail.autograder.is_none()
            && (parsed.results_url.is_some()
                || parsed.detail.submission_type == GradescopeSubmissionKind::Programming)
        {
            let probe_target = parsed.results_url.clone().unwrap_or_else(|| {
                format!("/courses/{cid}/assignments/{aid}/submissions/{sid}/results.json")
            });
            match self.fetch_optional_json(&probe_target).await {
                Ok(Some(json_val)) => {
                    if let Some(autograder) = parse_autograder_value(&json_val) {
                        if parsed.detail.score.is_none() {
                            parsed.detail.score = autograder.score;
                        }
                        if parsed.detail.max_score.is_none() {
                            parsed.detail.max_score = autograder.max_score;
                        }
                        parsed.detail.autograder = Some(autograder);
                        parsed.detail.submission_type = GradescopeSubmissionKind::Programming;
                    }
                }
                Ok(None) => {}
                Err(err) if is_auth_or_cloudflare_error(&err) => return Err(err),
                Err(_) => {}
            }
        }

        // 2. Optional individual code file listing fetch if linked and not already populated.
        if parsed.detail.code_files.is_empty() {
            if let Some(files_url) = parsed.files_index_url.clone() {
                match self.send_authenticated_get(&files_url, false).await {
                    Ok(files_resp) => {
                        let extracted = parse_submission_files_response(
                            &files_resp.body,
                            header_str(&files_resp.headers, CONTENT_TYPE),
                            self.base_url.as_str(),
                        );
                        if !extracted.is_empty() {
                            parsed.detail.code_files = extracted;
                            if parsed.detail.submission_type == GradescopeSubmissionKind::Unknown {
                                parsed.detail.submission_type =
                                    GradescopeSubmissionKind::Programming;
                            }
                        }
                    }
                    Err(err) if is_auth_or_cloudflare_error(&err) => return Err(err),
                    Err(_) => {}
                }
            }
        }

        // 3. Fallback probe for graded PDF route `GET .../submissions/{sid}.pdf` when no explicit
        //    graded PDF link was found in the DOM/props (checking Content-Type: application/pdf
        //    while strictly preserving S3 cookie isolation).
        if parsed.detail.graded_pdf_url.is_none()
            && parsed.detail.submission_type != GradescopeSubmissionKind::Programming
        {
            let pdf_probe_path = format!("/courses/{cid}/assignments/{aid}/submissions/{sid}.pdf");
            match self.probe_pdf_route(&pdf_probe_path).await {
                Ok(true) => {
                    let resolved = resolve_against_base(self.base_url.as_str(), &pdf_probe_path);
                    parsed.detail.graded_pdf_url = Some(resolved);
                    if parsed.detail.submission_type == GradescopeSubmissionKind::Unknown {
                        parsed.detail.submission_type = GradescopeSubmissionKind::Pdf;
                    }
                }
                Ok(false) => {}
                Err(err) if is_auth_or_cloudflare_error(&err) => return Err(err),
                Err(_) => {}
            }
        }

        Ok(parsed.detail)
    }

    /// Fetches a real submission page and returns a strictly zero-PII structural DOM diagnostic.
    pub async fn diagnose_submission_dom(
        &self,
        course_id: &str,
        assignment_id: &str,
        submission_id: &str,
    ) -> LockerResult<GradescopeDomDiagnostic> {
        let cid = validate_path_segment(course_id, "course_id")?;
        let aid = validate_path_segment(assignment_id, "assignment_id")?;
        let sid = validate_path_segment(submission_id, "submission_id")?;

        let path = format!("/courses/{cid}/assignments/{aid}/submissions/{sid}");
        let resp = self.send_authenticated_get(&path, false).await?;
        Ok(inspect_submission_dom_structure(&resp.body))
    }

    /// Downloads a Gradescope submission artifact (graded PDF, original PDF, programming zip, or
    /// source file), safely following cross-origin `302` redirects to AWS S3 with a cookie-free
    /// HTTP client so Gradescope cookies NEVER leak to S3.
    ///
    /// Returns `(bytes, content_type)`.
    pub async fn download_submission_file(
        &self,
        url: &str,
    ) -> LockerResult<(Vec<u8>, Option<String>)> {
        let downloaded = self.download_submission_file_detailed(url).await?;
        Ok((downloaded.bytes, downloaded.content_type))
    }

    /// Downloads a Gradescope submission artifact with full response metadata (`final_url`,
    /// `content_type`, `content_disposition`, parsed `filename`, and `bytes`).
    pub async fn download_submission_file_detailed(
        &self,
        path_or_url: &str,
    ) -> LockerResult<DownloadedGradescopeFile> {
        let initial_url = self.resolve_url(path_or_url)?;
        let (final_url, headers, response) = self.open_download_response(initial_url).await?;

        let content_type = header_str(&headers, CONTENT_TYPE).map(ToOwned::to_owned);
        let content_disposition = header_str(&headers, CONTENT_DISPOSITION).map(ToOwned::to_owned);
        let filename = content_disposition
            .as_deref()
            .and_then(parse_content_disposition_filename)
            .or_else(|| filename_from_url(&final_url));

        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|err| {
                LockerError::network("Failed while streaming Gradescope file download")
                    .with_details(err.to_string())
            })?;
            if bytes.len().saturating_add(chunk.len()) > self.config.max_download_bytes {
                return Err(LockerError::network(format!(
                    "Gradescope download exceeded safety cap of {} bytes",
                    self.config.max_download_bytes
                )));
            }
            bytes.extend_from_slice(&chunk);
        }

        // Guard against silently saving a Gradescope HTML login shell as a PDF/ZIP.
        if is_html_content_type(content_type.as_deref()) {
            let snippet = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]);
            if is_cloudflare_challenge(StatusCode::OK, &headers, &snippet) {
                return Err(cloudflare_challenge_error(StatusCode::OK, &headers));
            }
            if is_gradescope_login_html(&snippet) {
                return Err(LockerError::auth_required(
                    "Gradescope returned a login page instead of the requested file (session expired)",
                ));
            }
        }

        Ok(DownloadedGradescopeFile {
            final_url,
            content_type,
            content_disposition,
            filename,
            bytes,
        })
    }

    async fn probe_pdf_route(&self, path: &str) -> LockerResult<bool> {
        let initial_url = self.resolve_url(path)?;
        let (_final_url, headers, response) = match self.open_download_response(initial_url).await {
            Ok(v) => v,
            Err(err) if is_gradescope_not_found(&err) => return Ok(false),
            Err(err) => return Err(err),
        };

        let content_type = header_str(&headers, CONTENT_TYPE);
        if is_pdf_content_type(content_type) {
            return Ok(true);
        }

        // Some S3 objects serve `application/octet-stream`; peek the first chunk for `%PDF-`.
        if content_type
            .map(|ct| {
                ct.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/octet-stream")
            })
            .unwrap_or(false)
        {
            let mut stream = response.bytes_stream();
            if let Some(Ok(first_chunk)) = stream.next().await {
                return Ok(first_chunk.starts_with(b"%PDF-"));
            }
        }

        Ok(false)
    }

    async fn fetch_optional_json(&self, path_or_url: &str) -> LockerResult<Option<Value>> {
        let resp = match self.send_authenticated_get(path_or_url, true).await {
            Ok(resp) => resp,
            Err(err) if is_gradescope_not_found(&err) => return Ok(None),
            Err(err) => return Err(err),
        };
        let ct = header_str(&resp.headers, CONTENT_TYPE);
        if is_html_content_type(ct) {
            if is_gradescope_login_html(&resp.body) {
                return Err(LockerError::auth_required(
                    "Gradescope returned a login page instead of JSON (session expired)",
                ));
            }
            return Ok(None);
        }
        match serde_json::from_str::<Value>(&resp.body) {
            Ok(val) => Ok(Some(val)),
            Err(_) => Ok(None),
        }
    }

    async fn wait_polite_delay(&self) {
        if self.config.request_delay_ms == 0 {
            return;
        }
        let mut last_guard = self.last_request_at.lock().await;
        if let Some(last) = *last_guard {
            let jitter = if self.config.request_jitter_ms > 0 {
                let seq = self.jitter_seq.fetch_add(1, Ordering::Relaxed);
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.subsec_nanos() as u64)
                    .unwrap_or(0);
                let mixed = nanos ^ seq.wrapping_mul(6364136223846793005);
                mixed % (self.config.request_jitter_ms + 1)
            } else {
                0
            };
            let target = Duration::from_millis(self.config.request_delay_ms.saturating_add(jitter));
            let elapsed = last.elapsed();
            if elapsed < target {
                tokio::time::sleep(target - elapsed).await;
            }
        }
        *last_guard = Some(Instant::now());
    }

    async fn send_authenticated_get(
        &self,
        path_or_url: &str,
        prefer_json: bool,
    ) -> LockerResult<GradescopePageResponse> {
        let initial_url = self.resolve_url(path_or_url)?;
        self.ensure_same_origin(&initial_url)?;

        let mut attempt = 0u32;
        loop {
            let mut current_url = initial_url.clone();
            let mut redirects = 0usize;

            let retry_delay: Option<Duration> = loop {
                self.ensure_same_origin(&current_url)?;
                self.wait_polite_delay().await;

                let accept = if prefer_json {
                    HeaderValue::from_static("application/json, text/plain, */*")
                } else {
                    HeaderValue::from_static(
                        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                    )
                };

                let response = self
                    .gradescope_http
                    .get(current_url.clone())
                    .header(COOKIE, self.cookie_header.clone())
                    .header(ACCEPT, accept)
                    .send()
                    .await
                    .map_err(|err| {
                        LockerError::network("Gradescope HTTP request failed")
                            .with_details(err.to_string())
                    })?;

                let status = response.status();
                let headers = response.headers().clone();

                if status == StatusCode::UNAUTHORIZED {
                    let body = response.text().await.unwrap_or_default();
                    return Err(LockerError::auth_required(
                        "Gradescope session expired or unauthorized",
                    )
                    .with_details(format!(
                        "HTTP 401 Unauthorized: {}",
                        truncate_snippet(&body, 160)
                    )));
                }

                if status.is_redirection() {
                    let location = header_str(&headers, LOCATION).ok_or_else(|| {
                        LockerError::network("Gradescope returned redirect without Location header")
                    })?;
                    let next_url = current_url.join(location).map_err(|err| {
                        LockerError::network("Gradescope returned invalid redirect Location")
                            .with_details(err.to_string())
                    })?;

                    if is_gradescope_login_url(&next_url)
                        || next_url.origin() != self.base_url.origin()
                    {
                        return Err(LockerError::auth_required(
                            "Gradescope session expired (redirected to login or external auth)",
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
                        return Err(LockerError::network("Too many redirects from Gradescope"));
                    }
                    current_url = next_url;
                    continue;
                }

                if status == StatusCode::TOO_MANY_REQUESTS {
                    if attempt < self.config.max_retries {
                        break Some(self.retry_delay_for_headers(&headers, attempt));
                    }
                    return Err(LockerError::network(
                        "Gradescope rate limit exceeded (HTTP 429) after maximum retries",
                    )
                    .with_details("HTTP 429 Too Many Requests"));
                }

                if status == StatusCode::FORBIDDEN {
                    let body = response.text().await.unwrap_or_default();
                    if is_cloudflare_challenge(status, &headers, &body) {
                        return Err(cloudflare_challenge_error(status, &headers));
                    }
                    return Err(LockerError::network(format!(
                        "Gradescope denied access to {} (HTTP 403 Forbidden)",
                        current_url.path()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                if status == StatusCode::SERVICE_UNAVAILABLE {
                    let body = response.text().await.unwrap_or_default();
                    if is_cloudflare_challenge(status, &headers, &body) {
                        return Err(cloudflare_challenge_error(status, &headers));
                    }
                    if attempt < self.config.max_retries {
                        break Some(self.retry_delay_for_headers(&headers, attempt));
                    }
                    return Err(LockerError::network(format!(
                        "Gradescope temporarily unavailable for {} (HTTP 503)",
                        current_url.path()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                if status == StatusCode::NOT_FOUND {
                    let body = response.text().await.unwrap_or_default();
                    return Err(LockerError::network(format!(
                        "Gradescope resource not found: {} (HTTP 404)",
                        current_url.path()
                    ))
                    .with_details(format!("HTTP 404: {}", truncate_snippet(&body, 160))));
                }

                if !status.is_success() {
                    let body = response.text().await.unwrap_or_default();
                    return Err(LockerError::network(format!(
                        "Gradescope returned HTTP {} for {}",
                        status.as_u16(),
                        current_url.path()
                    ))
                    .with_details(truncate_snippet(&body, 200)));
                }

                let body = response.text().await.map_err(|err| {
                    LockerError::network("Failed to read Gradescope response body")
                        .with_details(err.to_string())
                })?;

                if is_cloudflare_challenge(status, &headers, &body) {
                    return Err(cloudflare_challenge_error(status, &headers));
                }

                if is_gradescope_login_html(&body) {
                    return Err(LockerError::auth_required(
                        "Gradescope returned a login page (session expired)",
                    )
                    .with_details(format!("Login form detected at {}", current_url.path())));
                }

                return Ok(GradescopePageResponse { headers, body });
            };

            if let Some(delay) = retry_delay {
                attempt += 1;
                tracing::debug!(
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    path = initial_url.path(),
                    "Gradescope rate limit encountered; backing off before retry"
                );
                tokio::time::sleep(delay).await;
            }
        }
    }

    async fn open_download_response(
        &self,
        initial_url: Url,
    ) -> LockerResult<(Url, HeaderMap, reqwest::Response)> {
        let mut current_url = initial_url;
        let mut allow_gradescope_auth = current_url.origin() == self.base_url.origin();
        let mut redirects = 0usize;
        let mut attempt = 0u32;

        loop {
            let sending_to_gradescope =
                allow_gradescope_auth && current_url.origin() == self.base_url.origin();

            if !sending_to_gradescope {
                self.validate_external_download_url(&current_url)?;
            }

            if sending_to_gradescope {
                self.wait_polite_delay().await;
            }

            let response = if sending_to_gradescope {
                self.gradescope_http
                    .get(current_url.clone())
                    .header(COOKIE, self.cookie_header.clone())
                    .send()
                    .await
                    .map_err(|err| {
                        LockerError::network("Gradescope file download request failed")
                            .with_details(err.to_string())
                    })?
            } else {
                // Separate cookie-free HTTP client: guaranteed ZERO Cookie and ZERO Authorization headers!
                let resp = self
                    .external_download_http
                    .get(current_url.clone())
                    .send()
                    .await
                    .map_err(|err| {
                        if let Some(rej) = extract_ssrf_dns_rejection(&err) {
                            return match rej {
                                SsrfRejection::DnsResolutionFailed { host, reason } => {
                                    LockerError::network(format!(
                                        "External S3 file download DNS resolution failed for `{host}`: {reason}"
                                    ))
                                }
                                other => LockerError::network(format!(
                                    "External S3 file download blocked by SSRF guard: {other}"
                                )),
                            };
                        }
                        LockerError::network("External S3 file download request failed")
                            .with_details(err.to_string())
                    })?;
                if let Some(peer) = resp.remote_addr() {
                    if !is_ip_allowed(peer.ip(), self.config.allow_localhost_http) {
                        return Err(LockerError::network(format!(
                            "External S3 file download connected to blocked IP {}",
                            peer.ip()
                        )));
                    }
                }
                resp
            };

            let status = response.status();
            let headers = response.headers().clone();

            if status == StatusCode::UNAUTHORIZED && sending_to_gradescope {
                return Err(LockerError::auth_required(
                    "Gradescope session expired while downloading submission file",
                )
                .with_details("HTTP 401 Unauthorized"));
            }

            if status.is_redirection() {
                let location = header_str(&headers, LOCATION).ok_or_else(|| {
                    LockerError::network(
                        "Gradescope download returned redirect without Location header",
                    )
                })?;
                let next_url = current_url.join(location).map_err(|err| {
                    LockerError::network("Gradescope download returned invalid redirect Location")
                        .with_details(err.to_string())
                })?;

                if is_gradescope_login_url(&next_url) {
                    return Err(LockerError::auth_required(
                        "Gradescope download redirected to login (session expired)",
                    )
                    .with_details(format!(
                        "HTTP {} redirect to {}{}",
                        status.as_u16(),
                        next_url.origin().ascii_serialization(),
                        next_url.path()
                    )));
                }

                // Once we cross to any external host (e.g. AWS S3 pre-signed URL), permanently
                // disable Gradescope cookie attachment for all subsequent hops.
                if next_url.origin() != self.base_url.origin() {
                    allow_gradescope_auth = false;
                }

                redirects += 1;
                if redirects > self.config.max_redirects {
                    return Err(LockerError::network(
                        "Too many redirects while downloading Gradescope submission file",
                    ));
                }
                current_url = next_url;
                continue;
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempt < self.config.max_retries {
                    let delay = self.retry_delay_for_headers(&headers, attempt);
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(LockerError::network(
                    "Rate limit exceeded while downloading Gradescope file",
                )
                .with_details("HTTP 429 Too Many Requests"));
            }

            if status == StatusCode::FORBIDDEN && sending_to_gradescope {
                let body = response.text().await.unwrap_or_default();
                if is_cloudflare_challenge(status, &headers, &body) {
                    return Err(cloudflare_challenge_error(status, &headers));
                }
                return Err(LockerError::network(format!(
                    "Gradescope denied access to download {} (HTTP 403 Forbidden)",
                    current_url.path()
                ))
                .with_details(truncate_snippet(&body, 200)));
            }

            if status == StatusCode::NOT_FOUND {
                let body = response.text().await.unwrap_or_default();
                return Err(LockerError::network(format!(
                    "Gradescope download resource not found: {} (HTTP 404)",
                    current_url.path()
                ))
                .with_details(format!("HTTP 404: {}", truncate_snippet(&body, 160))));
            }

            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(LockerError::network(format!(
                    "Gradescope file download returned HTTP {} from {}",
                    status.as_u16(),
                    current_url.origin().ascii_serialization()
                ))
                .with_details(truncate_snippet(&body, 200)));
            }

            return Ok((current_url, headers, response));
        }
    }

    fn resolve_url(&self, path_or_url: &str) -> LockerResult<Url> {
        let trimmed = path_or_url.trim();
        if trimmed.is_empty() {
            return Err(LockerError::invalid_input(
                "Gradescope request URL cannot be empty",
            ));
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            Url::parse(trimmed).map_err(|err| {
                LockerError::invalid_input("Invalid Gradescope request URL")
                    .with_details(err.to_string())
            })
        } else {
            self.base_url.join(trimmed).map_err(|err| {
                LockerError::invalid_input("Invalid relative Gradescope path")
                    .with_details(err.to_string())
            })
        }
    }

    fn ensure_same_origin(&self, url: &Url) -> LockerResult<()> {
        if url.origin() != self.base_url.origin() {
            return Err(LockerError::auth_required(
                "Refused to send Gradescope session cookies to a different origin",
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

    fn retry_delay_for_headers(&self, headers: &HeaderMap, attempt: u32) -> Duration {
        if let Some(raw) = header_str(headers, RETRY_AFTER) {
            if let Some(ms) = parse_retry_after_ms(raw, self.config.max_backoff_ms) {
                return Duration::from_millis(ms);
            }
        }
        let factor = 1u64.checked_shl(attempt.min(10)).unwrap_or(u64::MAX);
        let backoff_ms = self
            .config
            .initial_backoff_ms
            .saturating_mul(factor)
            .min(self.config.max_backoff_ms);
        Duration::from_millis(backoff_ms)
    }
}

// ============================================================================
// Pure HTML / React-Props Parsers
// ============================================================================

/// Parses user identity metadata from an authenticated Gradescope `/account` HTML page.
pub fn parse_account_profile_html(html: &str, base_url: &str) -> LockerResult<GradescopeProfile> {
    if is_gradescope_login_html(html) {
        return Err(LockerError::auth_required(
            "Gradescope returned a login page (session expired)",
        ));
    }

    let document = Html::parse_document(html);
    let mut user_id: Option<String> = None;
    let mut name: Option<String> = None;
    let mut email: Option<String> = None;

    // 1. Inspect `[data-react-props]` blobs for user/account objects.
    for (_, props) in extract_react_props(&document) {
        for candidate in [
            props.get("current_user"),
            props.get("currentUser"),
            props.get("user"),
            props.get("account"),
            Some(&props),
        ]
        .into_iter()
        .flatten()
        {
            if user_id.is_none() {
                user_id = json_id_string(candidate, &["id", "user_id", "userId"]);
            }
            if name.is_none() {
                name = json_non_empty_str(candidate, &["name", "full_name", "fullName"]);
            }
            if email.is_none() {
                email = json_non_empty_str(candidate, &["email", "primary_email"]);
            }
        }
    }

    // 2. Inspect <meta> tags and sidebar/profile selectors.
    if user_id.is_none() {
        user_id = meta_content(&document, "user-id")
            .or_else(|| attr_from_first(&document, "[data-user-id]", "data-user-id"));
    }
    if email.is_none() {
        email = meta_content(&document, "user-email")
            .or_else(|| attr_from_first(&document, "[data-user-email]", "data-user-email"))
            .or_else(|| text_from_first(&document, ".sidebar--userEmail, .account--email"));
    }
    if name.is_none() {
        name = meta_content(&document, "user-name")
            .or_else(|| attr_from_first(&document, "[data-user-name]", "data-user-name"))
            .or_else(|| {
                text_from_first(
                    &document,
                    ".sidebar--userName, .sidebar--userProfileName, .accountMenu--name",
                )
            });
    }

    let courses = parse_student_courses_html(html, base_url);

    // Confirm the page resembles an authenticated Gradescope page (not an error shell).
    let has_authenticated_markers = !courses.is_empty()
        || document.select(sel_course_list()).next().is_some()
        || document.select(sel_page_heading()).next().is_some()
        || document.select(sel_account_markers()).next().is_some()
        || user_id.is_some()
        || email.is_some()
        || name.is_some();

    if !has_authenticated_markers {
        return Err(LockerError::auth_required(
            "Gradescope /account response did not look like an authenticated dashboard",
        ));
    }

    Ok(GradescopeProfile {
        user_id,
        name,
        email,
        course_count: courses.len(),
    })
}

/// Parses Student Courses from a Gradescope `/account` page while strictly separating/ignoring
/// Instructor Courses.
pub fn parse_student_courses_html(html: &str, base_url: &str) -> Vec<GradescopeCourse> {
    let document = Html::parse_document(html);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SectionKind {
        Unknown,
        Student,
        Instructor,
    }

    let mut current_section = SectionKind::Unknown;
    let mut saw_any_course_list = false;
    let mut saw_instructor_section = false;
    let mut instructor_course_ids: HashSet<String> = HashSet::new();
    let mut seen_student_ids: HashSet<String> = HashSet::new();
    let mut student_courses: Vec<GradescopeCourse> = Vec::new();

    for node in document.select(sel_heading_or_course_list()) {
        let tag_name = node.value().name();
        let is_course_list =
            has_class(&node, "courseList") || has_class(&node, "courseList--inactiveCourses");

        if !is_course_list
            && (tag_name.eq_ignore_ascii_case("h1") || tag_name.eq_ignore_ascii_case("h2"))
        {
            // Ignore headings nested inside a `.courseList`.
            if has_ancestor_class(&node, "courseList")
                || has_ancestor_class(&node, "courseList--inactiveCourses")
            {
                continue;
            }
            let heading = clean_whitespace(&collect_text(&node)).to_ascii_lowercase();
            if heading.contains("instructor")
                || heading.contains("teaching")
                || heading.contains("staff courses")
            {
                current_section = SectionKind::Instructor;
                saw_instructor_section = true;
            } else if heading.contains("student")
                || heading.contains("your courses")
                || heading.contains("enrolled")
                || heading == "courses"
            {
                current_section = SectionKind::Student;
            }
            continue;
        }

        if is_course_list {
            // Skip `.courseList--inactiveCourses` when nested inside a `.courseList` that already
            // traverses all active and inactive terms in document order.
            if has_ancestor_class(&node, "courseList") {
                continue;
            }
            saw_any_course_list = true;
            if current_section == SectionKind::Instructor {
                for box_el in node.select(sel_course_box()) {
                    if let Some(href) = box_el.value().attr("href") {
                        if let Some(cid) = extract_course_id_from_href(href) {
                            instructor_course_ids.insert(cid);
                        }
                    }
                }
                continue;
            }

            let mut current_term: Option<String> = None;
            for item in node.select(sel_term_or_course_box()) {
                if has_class(&item, "courseList--term") {
                    let term_text = clean_whitespace(&collect_text(&item));
                    if !term_text.is_empty() {
                        current_term = Some(term_text);
                    }
                } else if item.value().name().eq_ignore_ascii_case("a")
                    && has_class(&item, "courseBox")
                {
                    if let Some(course) = parse_course_box(&item, current_term.as_deref(), base_url)
                    {
                        if seen_student_ids.insert(course.course_id.clone()) {
                            student_courses.push(course);
                        }
                    }
                }
            }
        }
    }

    // Resilient fallback selector `a[href^="/courses/"]` ONLY when `.courseList` / `a.courseBox`
    // markup was absent (never scoop Instructor courses when an Instructor-only page rendered).
    if student_courses.is_empty() && !saw_any_course_list && !saw_instructor_section {
        for link in document.select(sel_course_link_fallback()) {
            let Some(href) = link.value().attr("href") else {
                continue;
            };
            let Some(course_id) = extract_exact_course_id_from_href(href) else {
                continue;
            };
            if instructor_course_ids.contains(&course_id)
                || !seen_student_ids.insert(course_id.clone())
            {
                continue;
            }
            let text = clean_whitespace(&collect_text(&link));
            if text.is_empty() {
                continue;
            }
            let short_name = text_from_descendant(&link, ".courseBox--shortname, h3, strong")
                .unwrap_or_else(|| text.clone());
            let name = text_from_descendant(&link, ".courseBox--name, .courseName")
                .unwrap_or_else(|| text.clone());
            student_courses.push(GradescopeCourse {
                course_id,
                short_name,
                name,
                term: None,
                assignment_count: None,
                url: resolve_against_base(base_url, href),
            });
        }
    }

    student_courses
}

fn parse_course_box(
    el: &ElementRef<'_>,
    term: Option<&str>,
    base_url: &str,
) -> Option<GradescopeCourse> {
    let href = el.value().attr("href")?;
    let course_id = extract_course_id_from_href(href)?;

    let short_name = text_from_descendant(el, ".courseBox--shortname")
        .or_else(|| text_from_descendant(el, "h3"))
        .unwrap_or_default();
    let name = text_from_descendant(el, ".courseBox--name")
        .or_else(|| text_from_descendant(el, "h4, div"))
        .unwrap_or_default();

    let (short_name, name) = match (short_name.is_empty(), name.is_empty()) {
        (false, false) => (short_name, name),
        (false, true) => (short_name.clone(), short_name),
        (true, false) => (name.clone(), name),
        (true, true) => {
            let fallback = clean_whitespace(&collect_text(el));
            if fallback.is_empty() {
                return None;
            }
            (fallback.clone(), fallback)
        }
    };

    let assignment_count =
        text_from_descendant(el, ".courseBox--assignments").and_then(|s| parse_leading_usize(&s));

    Some(GradescopeCourse {
        course_id,
        short_name,
        name,
        term: term.map(ToOwned::to_owned),
        assignment_count,
        url: resolve_against_base(base_url, href),
    })
}

/// Parses assignments from a Gradescope course page (`GET /courses/{course_id}`), combining
/// `table#assignments-student-table tbody tr` with any `[data-react-props]` JSON blobs.
pub fn parse_course_assignments_html(
    html: &str,
    course_id: &str,
    base_url: &str,
) -> Vec<GradescopeAssignment> {
    let document = Html::parse_document(html);
    let mut assignments: Vec<GradescopeAssignment> = Vec::new();
    let mut index_by_id: HashMap<String, usize> = HashMap::new();
    let mut index_by_title: HashMap<String, usize> = HashMap::new();

    // 1. Primary DOM extraction from `table#assignments-student-table tbody tr`.
    let mut rows: Vec<ElementRef<'_>> = document.select(sel_student_assignment_rows()).collect();
    if rows.is_empty() {
        rows = document.select(sel_fallback_table_rows()).collect();
    }

    for row in rows {
        if let Some(item) = parse_assignment_table_row(&row, course_id, base_url) {
            let idx = assignments.len();
            if !item.assignment_id.is_empty() {
                index_by_id.insert(item.assignment_id.clone(), idx);
            }
            index_by_title.insert(item.title.to_ascii_lowercase(), idx);
            assignments.push(item);
        }
    }

    // 2. Parse `[data-react-props]` JSON (enrich existing rows OR populate if React-rendered).
    for (_, props) in extract_react_props(&document) {
        let react_items = parse_assignments_from_react_props(&props, course_id, base_url);
        for item in react_items {
            let existing_idx = index_by_id.get(&item.assignment_id).copied().or_else(|| {
                index_by_title
                    .get(&item.title.to_ascii_lowercase())
                    .copied()
            });

            if let Some(idx) = existing_idx {
                let target = &mut assignments[idx];
                if target.assignment_id.is_empty() && !item.assignment_id.is_empty() {
                    target.assignment_id = item.assignment_id.clone();
                    index_by_id.insert(item.assignment_id, idx);
                }
                if target.score.is_none() {
                    target.score = item.score;
                }
                if target.max_score.is_none() {
                    target.max_score = item.max_score;
                }
                if target.due_at.is_none() {
                    target.due_at = item.due_at;
                }
                if target.late_due_at.is_none() {
                    target.late_due_at = item.late_due_at;
                }
                if target.active_submission_id.is_none() {
                    target.active_submission_id = item.active_submission_id;
                }
                if target.submission_url.is_none() {
                    target.submission_url = item.submission_url;
                }
                if target.status == "unknown" && item.status != "unknown" {
                    target.status = item.status;
                }
            } else {
                let idx = assignments.len();
                if !item.assignment_id.is_empty() {
                    index_by_id.insert(item.assignment_id.clone(), idx);
                }
                index_by_title.insert(item.title.to_ascii_lowercase(), idx);
                assignments.push(item);
            }
        }
    }

    assignments
}

fn parse_assignment_table_row(
    row: &ElementRef<'_>,
    course_id: &str,
    base_url: &str,
) -> Option<GradescopeAssignment> {
    let primary_cell = row
        .select(sel_primary_link_cell())
        .next()
        .or_else(|| row.select(sel_th_or_td()).next())?;

    let link_el = primary_cell.select(sel_anchor()).next();
    let button_el = primary_cell.select(sel_button()).next();

    let title = link_el
        .as_ref()
        .map(|el| clean_whitespace(&collect_text(el)))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            button_el
                .as_ref()
                .map(|el| clean_whitespace(&collect_text(el)))
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| clean_whitespace(&collect_text(&primary_cell)));

    if title.is_empty() {
        return None;
    }

    let mut assignment_id: Option<String> = row
        .value()
        .attr("data-assignment-id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let mut active_submission_id: Option<String> = row
        .value()
        .attr("data-submission-id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let mut submission_url: Option<String> = None;

    if let Some(a) = link_el {
        if let Some(href) = a.value().attr("href") {
            let (aid, sid) = extract_assignment_and_submission_ids(href);
            if assignment_id.is_none() {
                assignment_id = aid;
            }
            if let Some(sub_id) = sid {
                active_submission_id = Some(sub_id);
                submission_url = Some(resolve_against_base(base_url, href));
            }
        }
    }

    if let Some(btn) = button_el {
        if assignment_id.is_none() {
            assignment_id = btn
                .value()
                .attr("data-assignment-id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| {
                    btn.value()
                        .attr("data-post-url")
                        .and_then(|u| extract_assignment_and_submission_ids(u).0)
                });
        }
    }

    // Also scan any other anchor in the row for a submission URL.
    if submission_url.is_none() {
        for a in row.select(sel_anchor()) {
            if let Some(href) = a.value().attr("href") {
                let (aid, sid) = extract_assignment_and_submission_ids(href);
                if assignment_id.is_none() {
                    assignment_id = aid;
                }
                if let Some(sub_id) = sid {
                    active_submission_id = Some(sub_id);
                    submission_url = Some(resolve_against_base(base_url, href));
                    break;
                }
            }
        }
    }

    // Status and score extraction.
    let mut score: Option<f64> = None;
    let mut max_score: Option<f64> = None;
    let mut status = String::new();

    if let Some(score_text) = text_from_descendant(row, ".submissionStatus--score") {
        if let Some((s, m)) = parse_score_pair(&score_text) {
            score = Some(s);
            max_score = Some(m);
            status = "graded".to_string();
        }
    }

    if let Some(status_text) = text_from_descendant(row, ".submissionStatus--text") {
        if status.is_empty() {
            status = normalize_assignment_status(&status_text);
        }
    }

    if status.is_empty() {
        if let Some(status_cell) = row
            .select(sel_submission_status_cell())
            .next()
            .or_else(|| row.select(sel_td()).next())
        {
            let cell_text = clean_whitespace(&collect_text(&status_cell));
            if let Some((s, m)) = parse_score_pair(&cell_text) {
                score = Some(s);
                max_score = Some(m);
                status = "graded".to_string();
            } else if !cell_text.is_empty() {
                status = normalize_assignment_status(&cell_text);
            }
        }
    }

    if status.is_empty() {
        status = if score.is_some() {
            "graded".to_string()
        } else if active_submission_id.is_some() {
            "submitted".to_string()
        } else {
            "unsubmitted".to_string()
        };
    }

    // Due date and optional late due date extraction.
    let mut due_at: Option<String> = None;
    let mut late_due_at: Option<String> = None;
    let time_nodes: Vec<ElementRef<'_>> = row.select(sel_due_date_times()).collect();
    for time_el in &time_nodes {
        let val = time_el
            .value()
            .attr("datetime")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                let t = clean_whitespace(&collect_text(time_el));
                if t.is_empty() {
                    None
                } else {
                    Some(t)
                }
            });
        let Some(val) = val else {
            continue;
        };
        let is_late = has_class(time_el, "submissionTimeChart--lateDueDate")
            || time_el
                .value()
                .attr("aria-label")
                .map(|l| l.to_ascii_lowercase().contains("late"))
                .unwrap_or(false);
        if is_late {
            if late_due_at.is_none() {
                late_due_at = Some(val);
            }
        } else if due_at.is_none() {
            due_at = Some(val);
        } else if late_due_at.is_none() {
            late_due_at = Some(val);
        }
    }

    if due_at.is_none() {
        if let Some(time_el) = row.select(sel_any_time()).next() {
            due_at = time_el
                .value()
                .attr("datetime")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| {
                    let t = clean_whitespace(&collect_text(&time_el));
                    if t.is_empty() {
                        None
                    } else {
                        Some(t)
                    }
                });
        }
    }

    Some(GradescopeAssignment {
        assignment_id: assignment_id.unwrap_or_default(),
        course_id: course_id.to_string(),
        title,
        status,
        score,
        max_score,
        due_at,
        late_due_at,
        active_submission_id,
        submission_url,
    })
}

fn parse_assignments_from_react_props(
    props: &Value,
    course_id: &str,
    base_url: &str,
) -> Vec<GradescopeAssignment> {
    let mut out = Vec::new();
    let arrays = [
        props.get("table_data").and_then(Value::as_array),
        props.get("assignments").and_then(Value::as_array),
    ];

    for arr in arrays.into_iter().flatten() {
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            // Skip non-assignment rows (e.g. parent folders/categories if marked).
            if obj
                .get("type")
                .and_then(Value::as_str)
                .map(|t| t.eq_ignore_ascii_case("folder"))
                .unwrap_or(false)
            {
                continue;
            }

            let title = json_non_empty_str(entry, &["title", "name"]);
            let Some(title) = title else {
                continue;
            };

            let raw_url = json_non_empty_str(entry, &["submission_url", "submissionUrl", "url"]);
            let (url_aid, url_sid) = raw_url
                .as_deref()
                .map(extract_assignment_and_submission_ids)
                .unwrap_or((None, None));

            let assignment_id = json_id_string(entry, &["assignment_id", "assignmentId", "id"])
                .map(|id| id.strip_prefix("assignment_").unwrap_or(&id).to_string())
                .or(url_aid)
                .unwrap_or_default();

            let active_submission_id = json_id_string(
                entry,
                &[
                    "active_submission_id",
                    "activeSubmissionId",
                    "submission_id",
                    "submissionId",
                ],
            )
            .or(url_sid);

            let submission_url = raw_url
                .as_deref()
                .filter(|u| u.contains("/submissions/"))
                .map(|u| resolve_against_base(base_url, u))
                .or_else(|| {
                    if !assignment_id.is_empty() {
                        active_submission_id.as_ref().map(|sid| {
                            resolve_against_base(
                                base_url,
                                &format!(
                                    "/courses/{course_id}/assignments/{assignment_id}/submissions/{sid}"
                                ),
                            )
                        })
                    } else {
                        None
                    }
                });

            let score = json_f64(entry, &["score", "grade"]);
            let max_score = json_f64(
                entry,
                &["max_score", "maxScore", "total_points", "totalPoints"],
            );

            let raw_status = json_non_empty_str(entry, &["status", "submission_status", "state"]);
            let status = if let Some(s) = raw_status {
                normalize_assignment_status(&s)
            } else if score.is_some() {
                "graded".to_string()
            } else if active_submission_id.is_some() {
                "submitted".to_string()
            } else {
                "unsubmitted".to_string()
            };

            let window = entry.get("submission_window");
            let due_at = json_non_empty_str(entry, &["due_at", "dueAt", "due_date", "dueDate"])
                .or_else(|| {
                    window.and_then(|w| json_non_empty_str(w, &["due_date", "dueDate", "due_at"]))
                });
            let late_due_at = json_non_empty_str(
                entry,
                &["late_due_at", "lateDueAt", "hard_due_date", "late_due_date"],
            )
            .or_else(|| {
                window.and_then(|w| {
                    json_non_empty_str(w, &["hard_due_date", "late_due_date", "hardDueDate"])
                })
            });

            out.push(GradescopeAssignment {
                assignment_id,
                course_id: course_id.to_string(),
                title,
                status,
                score,
                max_score,
                due_at,
                late_due_at,
                active_submission_id,
                submission_url,
            });
        }
    }

    out
}

/// Pure DOM + `[data-react-props]` parser for a Gradescope submission page.
pub fn parse_submission_detail(
    html: &str,
    course_id: &str,
    assignment_id: &str,
    submission_id: &str,
    base_url: &str,
) -> GradescopeSubmissionDetail {
    parse_submission_detail_html(html, course_id, assignment_id, submission_id, base_url).detail
}

fn parse_submission_detail_html(
    html: &str,
    course_id: &str,
    assignment_id: &str,
    submission_id: &str,
    base_url: &str,
) -> ParsedSubmissionHtml {
    let document = Html::parse_document(html);

    let mut title = text_from_first(
        &document,
        ".submissionOutlineHeader--assignmentTitle, h1.pageHeading, h1",
    );
    let mut score: Option<f64> = None;
    let mut max_score: Option<f64> = None;
    let mut submitted_at: Option<String> = None;
    let mut graded_pdf_url: Option<String> = None;
    let mut original_pdf_url: Option<String> = None;
    let mut code_archive_url: Option<String> = None;
    let mut results_url: Option<String> = None;
    let mut files_index_url: Option<String> = None;
    let mut code_files: Vec<GradescopeCodeFile> = Vec::new();
    let mut seen_code_paths: HashSet<String> = HashSet::new();
    let mut rubric_items: Vec<GradescopeRubricItem> = Vec::new();
    let mut seen_rubric_keys: HashSet<String> = HashSet::new();
    let mut grader_comments: Vec<GradescopeGraderComment> = Vec::new();
    let mut seen_comments: HashSet<(Option<String>, Option<String>, String)> = HashSet::new();
    let mut regrade_requests: Vec<GradescopeRegradeRequest> = Vec::new();
    let mut seen_regrades: HashSet<(Option<String>, String, String)> = HashSet::new();
    let mut autograder: Option<GradescopeAutograderResult> = None;
    let mut page_image_urls: Vec<String> = Vec::new();
    let mut seen_pages: HashSet<String> = HashSet::new();
    let mut component_hint = GradescopeSubmissionKind::Unknown;

    // 1. Inspect DOM `<a href>` download links first.
    for anchor in document.select(sel_anchor()) {
        let Some(href) = anchor.value().attr("href") else {
            continue;
        };
        let trimmed_href = href.trim();
        if trimmed_href.is_empty()
            || trimmed_href.starts_with('#')
            || trimmed_href.starts_with("javascript:")
        {
            continue;
        }
        let link_text = clean_whitespace(&collect_text(&anchor)).to_ascii_lowercase();
        let lower_href = trimmed_href.to_ascii_lowercase();
        let resolved = resolve_against_base(base_url, trimmed_href);

        if link_text.contains("download graded")
            || link_text.contains("graded copy")
            || (lower_href.ends_with(&format!("/submissions/{submission_id}.pdf"))
                && !link_text.contains("original"))
        {
            if graded_pdf_url.is_none() {
                graded_pdf_url = Some(resolved);
            }
            continue;
        }

        if link_text.contains("download original")
            || link_text.contains("original submission")
            || link_text.contains("original pdf")
            || ((lower_href.contains("original") || lower_href.contains("pdf_attachment"))
                && lower_href.contains(".pdf"))
        {
            if original_pdf_url.is_none() {
                original_pdf_url = Some(resolved);
            }
            continue;
        }

        if link_text.contains("download submission")
            || link_text.contains("download code")
            || link_text.contains("download zip")
            || link_text.contains("download files")
            || lower_href.ends_with(&format!("/submissions/{submission_id}/download"))
            || lower_href.ends_with("/download")
            || lower_href.ends_with(".zip")
        {
            if code_archive_url.is_none() {
                code_archive_url = Some(resolved);
            }
            continue;
        }

        if lower_href.ends_with("/results.json") || lower_href.ends_with("results.json") {
            if results_url.is_none() {
                results_url = Some(resolved);
            }
            continue;
        }

        if lower_href.ends_with(&format!("/submissions/{submission_id}/files")) {
            if files_index_url.is_none() {
                files_index_url = Some(resolved);
            }
            continue;
        }

        if let Some(rel_file_path) = extract_submission_code_file_path(trimmed_href, submission_id)
            .or_else(|| {
                anchor
                    .value()
                    .attr("data-file-path")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
        {
            if seen_code_paths.insert(rel_file_path.clone()) {
                code_files.push(GradescopeCodeFile {
                    path: rel_file_path,
                    download_url: resolved,
                    content: None,
                    size_bytes: None,
                });
            }
        }
    }

    // 2. Inspect DOM score fallback (e.g. `.submissionOutlineHeader--totalPoints`).
    if let Some(score_text) = text_from_first(
        &document,
        ".submissionOutlineHeader--totalPoints, .submissionHeader--score",
    ) {
        if let Some((s, m)) = parse_score_pair(&score_text) {
            score = Some(s);
            max_score = Some(m);
        }
    }

    // 3. Parse all `[data-react-props]` JSON blobs.
    for (component_name, props) in extract_react_props(&document) {
        if let Some(ref cname) = component_name {
            let lower = cname.to_ascii_lowercase();
            if lower.contains("programming") {
                component_hint = GradescopeSubmissionKind::Programming;
            } else if lower.contains("online")
                && component_hint == GradescopeSubmissionKind::Unknown
            {
                component_hint = GradescopeSubmissionKind::Online;
            } else if (lower.contains("pdf")
                || lower.contains("submissiongraded")
                || lower.contains("assignmentsubmissionviewer"))
                && component_hint == GradescopeSubmissionKind::Unknown
            {
                component_hint = GradescopeSubmissionKind::Pdf;
            }
        }

        if title.is_none() {
            title = props
                .get("assignment")
                .and_then(|a| json_non_empty_str(a, &["title", "name"]))
                .or_else(|| json_non_empty_str(&props, &["assignment_title", "title"]));
        }

        if score.is_none() {
            score = props
                .get("assignment_submission")
                .and_then(|s| json_f64(s, &["score"]))
                .or_else(|| {
                    props
                        .get("submission")
                        .and_then(|s| json_f64(s, &["score"]))
                })
                .or_else(|| json_f64(&props, &["score", "total_score"]));
        }
        if max_score.is_none() {
            max_score = props
                .get("assignment")
                .and_then(|a| json_f64(a, &["total_points", "max_score", "totalPoints"]))
                .or_else(|| {
                    props
                        .get("assignment_submission")
                        .and_then(|s| json_f64(s, &["max_score", "total_points"]))
                })
                .or_else(|| {
                    props
                        .get("submission")
                        .and_then(|s| json_f64(s, &["max_score", "total_points"]))
                })
                .or_else(|| json_f64(&props, &["max_score", "total_points", "totalPoints"]));
        }
        if submitted_at.is_none() {
            submitted_at = props
                .get("assignment_submission")
                .and_then(|s| json_non_empty_str(s, &["created_at", "submitted_at", "createdAt"]))
                .or_else(|| {
                    props.get("submission").and_then(|s| {
                        json_non_empty_str(s, &["created_at", "submitted_at", "createdAt"])
                    })
                })
                .or_else(|| json_non_empty_str(&props, &["submitted_at", "created_at"]));
        }

        // PDF URLs from props.
        if graded_pdf_url.is_none() {
            let candidate = props
                .get("paths")
                .and_then(|p| {
                    json_non_empty_str(
                        p,
                        &[
                            "graded_pdf_path",
                            "graded_pdf_url",
                            "graded_copy_path",
                            "graded_copy_url",
                        ],
                    )
                })
                .or_else(|| {
                    json_non_empty_str(
                        &props,
                        &[
                            "graded_pdf_url",
                            "graded_pdf_path",
                            "graded_copy_url",
                            "download_graded_url",
                            "gradedPdfUrl",
                        ],
                    )
                })
                .or_else(|| {
                    props.get("assignment_submission").and_then(|s| {
                        json_non_empty_str(
                            s,
                            &[
                                "graded_pdf_url",
                                "graded_pdf_path",
                                "pdf_url",
                                "download_graded_url",
                            ],
                        )
                    })
                })
                .or_else(|| {
                    props.get("submission").and_then(|s| {
                        json_non_empty_str(
                            s,
                            &[
                                "graded_pdf_url",
                                "graded_pdf_path",
                                "pdf_url",
                                "download_graded_url",
                            ],
                        )
                    })
                });
            if let Some(u) = candidate {
                graded_pdf_url = Some(resolve_against_base(base_url, &u));
            }
        }

        if original_pdf_url.is_none() {
            let candidate = props
                .get("paths")
                .and_then(|p| {
                    json_non_empty_str(
                        p,
                        &[
                            "original_file_path",
                            "original_pdf_path",
                            "original_pdf_url",
                            "original_file_url",
                        ],
                    )
                })
                .or_else(|| {
                    props
                        .get("pdf_attachment")
                        .and_then(|p| json_non_empty_str(p, &["url", "download_url", "href"]))
                })
                .or_else(|| {
                    props
                        .get("assignment_submission")
                        .and_then(|s| s.get("pdf_attachment"))
                        .and_then(|p| json_non_empty_str(p, &["url", "download_url", "href"]))
                })
                .or_else(|| {
                    props.get("assignment_submission").and_then(|s| {
                        json_non_empty_str(
                            s,
                            &[
                                "original_file_path",
                                "original_pdf_path",
                                "original_pdf_url",
                                "pdf_attachment_url",
                            ],
                        )
                    })
                })
                .or_else(|| {
                    props
                        .get("submission")
                        .and_then(|s| s.get("pdf_attachment"))
                        .and_then(|p| json_non_empty_str(p, &["url", "download_url", "href"]))
                })
                .or_else(|| {
                    props.get("submission").and_then(|s| {
                        json_non_empty_str(
                            s,
                            &[
                                "original_file_path",
                                "original_pdf_path",
                                "original_pdf_url",
                                "pdf_attachment_url",
                            ],
                        )
                    })
                })
                .or_else(|| {
                    json_non_empty_str(
                        &props,
                        &[
                            "original_pdf_url",
                            "original_file_path",
                            "original_pdf_path",
                            "pdf_attachment_url",
                            "originalPdfUrl",
                        ],
                    )
                });
            if let Some(u) = candidate {
                original_pdf_url = Some(resolve_against_base(base_url, &u));
            }
        }

        // Page image URLs (scanned exams / PDF pages).
        for pages in [
            props.get("pdf_attachment").and_then(|p| p.get("pages")),
            props.get("pages"),
            props
                .get("assignment_submission")
                .and_then(|s| s.get("pages")),
            props
                .get("assignment_submission")
                .and_then(|s| s.get("pdf_attachment"))
                .and_then(|p| p.get("pages")),
            props.get("submission").and_then(|s| s.get("pages")),
            props
                .get("submission")
                .and_then(|s| s.get("pdf_attachment"))
                .and_then(|p| p.get("pages")),
        ]
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        {
            for page in pages {
                if let Some(u) = page
                    .as_str()
                    .map(ToOwned::to_owned)
                    .or_else(|| json_non_empty_str(page, &["url", "image_url", "src"]))
                {
                    let resolved = resolve_against_base(base_url, &u);
                    if seen_pages.insert(resolved.clone()) {
                        page_image_urls.push(resolved);
                    }
                }
            }
        }

        // Programming download & results URLs.
        if code_archive_url.is_none() {
            let candidate = json_non_empty_str(
                &props,
                &[
                    "code_archive_url",
                    "download_url",
                    "submission_zip_url",
                    "files_zip_url",
                ],
            )
            .or_else(|| {
                props
                    .get("assignment_submission")
                    .and_then(|s| json_non_empty_str(s, &["download_url", "zip_url"]))
            })
            .or_else(|| {
                props
                    .get("submission")
                    .and_then(|s| json_non_empty_str(s, &["download_url", "zip_url"]))
            });
            if let Some(u) = candidate {
                code_archive_url = Some(resolve_against_base(base_url, &u));
            }
        }
        if results_url.is_none() {
            if let Some(u) = json_non_empty_str(
                &props,
                &["results_url", "autograder_results_url", "resultsUrl"],
            ) {
                results_url = Some(resolve_against_base(base_url, &u));
            }
        }
        if files_index_url.is_none() {
            if let Some(u) = json_non_empty_str(&props, &["files_url", "filesUrl"]) {
                files_index_url = Some(resolve_against_base(base_url, &u));
            }
        }

        // Individual code files in props.
        for key in ["files", "submitted_files", "submission_files"] {
            if let Some(arr) = props
                .get(key)
                .or_else(|| props.get("assignment_submission").and_then(|s| s.get(key)))
                .or_else(|| props.get("submission").and_then(|s| s.get(key)))
                .and_then(Value::as_array)
            {
                for file_val in arr {
                    if let Some(cf) = parse_code_file_value(file_val, base_url) {
                        if seen_code_paths.insert(cf.path.clone()) {
                            code_files.push(cf);
                        }
                    }
                }
            }
        }

        // Question ID -> title lookup map, rubric group ID -> name map, + applied rubric item ID set.
        let mut question_titles: HashMap<String, String> = HashMap::new();
        for key in ["outline", "questions"] {
            if let Some(arr) = props.get(key).and_then(Value::as_array) {
                collect_question_titles(arr, &mut question_titles);
            }
        }

        let mut group_names: HashMap<String, String> = HashMap::new();
        collect_rubric_group_names(&props, &mut group_names);

        let mut applied_ids: HashSet<String> = HashSet::new();
        collect_applied_rubric_ids(&props, &mut applied_ids);

        // Rubric items from top-level, outline/questions, and evaluations/question_submissions.
        if let Some(arr) = props.get("rubric_items").and_then(Value::as_array) {
            for item_val in arr {
                if let Some(item) = parse_rubric_item_value(
                    item_val,
                    None,
                    &question_titles,
                    &group_names,
                    &applied_ids,
                ) {
                    push_unique_rubric_item(&mut rubric_items, &mut seen_rubric_keys, item);
                }
            }
        }
        for key in [
            "outline",
            "questions",
            "evaluations",
            "question_submissions",
        ] {
            if let Some(arr) = props.get(key).and_then(Value::as_array) {
                collect_nested_rubrics_and_comments(
                    arr,
                    None,
                    &question_titles,
                    &group_names,
                    &applied_ids,
                    &mut rubric_items,
                    &mut seen_rubric_keys,
                    &mut grader_comments,
                    &mut seen_comments,
                    &mut regrade_requests,
                    &mut seen_regrades,
                );
            }
        }

        // Top-level grader comments.
        for key in ["grader_comments", "comments"] {
            if let Some(val) = props.get(key) {
                collect_comments_from_value(
                    val,
                    None,
                    &question_titles,
                    &mut grader_comments,
                    &mut seen_comments,
                );
            }
        }

        // Top-level regrade requests.
        if let Some(arr) = props
            .get("regrade_requests")
            .or_else(|| props.get("regrades"))
            .and_then(Value::as_array)
        {
            for req_val in arr {
                if let Some(req) = parse_regrade_request_value(req_val, None, &question_titles) {
                    push_unique_regrade(&mut regrade_requests, &mut seen_regrades, req);
                }
            }
        }

        // Inline autograder output (`results` / `autograder_results` / `results_json`).
        if autograder.is_none() {
            let candidate = props
                .get("results")
                .or_else(|| props.get("autograder_results"))
                .or_else(|| props.get("autograder"))
                .or_else(|| props.get("results_json"))
                .or_else(|| {
                    props
                        .get("assignment_submission")
                        .and_then(|s| s.get("results"))
                })
                .or_else(|| props.get("submission").and_then(|s| s.get("results")))
                .or_else(|| {
                    if props.get("tests").and_then(Value::as_array).is_some() {
                        Some(&props)
                    } else {
                        None
                    }
                });
            if let Some(val) = candidate {
                if let Some(parsed_ag) = parse_autograder_value(val) {
                    if score.is_none() {
                        score = parsed_ag.score;
                    }
                    if max_score.is_none() {
                        max_score = parsed_ag.max_score;
                    }
                    autograder = Some(parsed_ag);
                }
            }
        }
    }

    let submission_type = if autograder.is_some()
        || code_archive_url.is_some()
        || !code_files.is_empty()
        || component_hint == GradescopeSubmissionKind::Programming
    {
        GradescopeSubmissionKind::Programming
    } else if graded_pdf_url.is_some()
        || original_pdf_url.is_some()
        || !page_image_urls.is_empty()
        || component_hint == GradescopeSubmissionKind::Pdf
    {
        GradescopeSubmissionKind::Pdf
    } else if component_hint == GradescopeSubmissionKind::Online {
        GradescopeSubmissionKind::Online
    } else {
        GradescopeSubmissionKind::Unknown
    };

    ParsedSubmissionHtml {
        detail: GradescopeSubmissionDetail {
            course_id: course_id.to_string(),
            assignment_id: assignment_id.to_string(),
            submission_id: submission_id.to_string(),
            title,
            submission_type,
            score,
            max_score,
            submitted_at,
            graded_pdf_url,
            original_pdf_url,
            code_archive_url,
            code_files,
            rubric_items,
            grader_comments,
            regrade_requests,
            autograder,
            page_image_urls,
        },
        results_url,
        files_index_url,
    }
}

fn collect_question_titles(arr: &[Value], out: &mut HashMap<String, String>) {
    for q in arr {
        if let (Some(id), Some(title)) = (
            json_id_string(q, &["id", "question_id"]),
            json_non_empty_str(q, &["numbered_title", "title", "name"]),
        ) {
            out.insert(id, title);
        }
        if let Some(children) = q.get("children").and_then(Value::as_array) {
            collect_question_titles(children, out);
        }
    }
}

fn collect_rubric_group_names(props: &Value, out: &mut HashMap<String, String>) {
    if let Some(val) = props.get("rubric_item_groups") {
        collect_rubric_group_names_from_value(val, out);
    }
    for key in ["outline", "questions"] {
        if let Some(arr) = props.get(key).and_then(Value::as_array) {
            collect_nested_rubric_group_names(arr, out);
        }
    }
}

fn collect_rubric_group_names_from_value(val: &Value, out: &mut HashMap<String, String>) {
    match val {
        Value::Array(arr) => {
            for group in arr {
                if let (Some(id), Some(name)) = (
                    json_id_string(group, &["id", "group_id"]),
                    json_non_empty_str(group, &["description", "title", "name"]),
                ) {
                    out.insert(id, name);
                }
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let name = v
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| json_non_empty_str(v, &["description", "title", "name"]));
                if let Some(name) = name {
                    out.insert(k.clone(), name);
                }
            }
        }
        _ => {}
    }
}

fn collect_nested_rubric_group_names(arr: &[Value], out: &mut HashMap<String, String>) {
    for entry in arr {
        if let Some(val) = entry.get("rubric_item_groups") {
            collect_rubric_group_names_from_value(val, out);
        }
        if let Some(children) = entry.get("children").and_then(Value::as_array) {
            collect_nested_rubric_group_names(children, out);
        }
    }
}

fn collect_applied_rubric_ids(props: &Value, applied: &mut HashSet<String>) {
    for key in ["applied_rubric_item_ids", "rubric_item_ids"] {
        if let Some(arr) = props.get(key).and_then(Value::as_array) {
            for v in arr {
                if let Some(id) = value_to_id_string(v) {
                    applied.insert(id);
                }
            }
        }
    }

    if let Some(map) = props
        .get("rubric_item_evaluations")
        .or_else(|| props.get("evaluations_by_rubric_item_id"))
        .and_then(Value::as_object)
    {
        for (k, v) in map {
            let is_applied = v.as_bool().unwrap_or_else(|| {
                ["applied", "selected", "checked", "present"]
                    .into_iter()
                    .find_map(|key| v.get(key).and_then(Value::as_bool))
                    .unwrap_or(false)
            });
            if is_applied {
                applied.insert(k.clone());
            }
        }
    }

    for key in ["evaluations", "question_submissions"] {
        if let Some(arr) = props.get(key).and_then(Value::as_array) {
            for ev in arr {
                if let Some(ids) = ev
                    .get("rubric_item_ids")
                    .or_else(|| ev.get("applied_rubric_item_ids"))
                    .and_then(Value::as_array)
                {
                    for v in ids {
                        if let Some(id) = value_to_id_string(v) {
                            applied.insert(id);
                        }
                    }
                }
                if let Some(nested_evals) = ev.get("evaluations").and_then(Value::as_array) {
                    for nested in nested_evals {
                        if let Some(ids) = nested
                            .get("rubric_item_ids")
                            .or_else(|| nested.get("applied_rubric_item_ids"))
                            .and_then(Value::as_array)
                        {
                            for v in ids {
                                if let Some(id) = value_to_id_string(v) {
                                    applied.insert(id);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_nested_rubrics_and_comments(
    arr: &[Value],
    inherited_question: Option<&str>,
    question_titles: &HashMap<String, String>,
    group_names: &HashMap<String, String>,
    applied_ids: &HashSet<String>,
    rubric_items: &mut Vec<GradescopeRubricItem>,
    seen_rubric_keys: &mut HashSet<String>,
    grader_comments: &mut Vec<GradescopeGraderComment>,
    seen_comments: &mut HashSet<(Option<String>, Option<String>, String)>,
    regrade_requests: &mut Vec<GradescopeRegradeRequest>,
    seen_regrades: &mut HashSet<(Option<String>, String, String)>,
) {
    for entry in arr {
        let q_title = json_non_empty_str(entry, &["question_title", "numbered_title", "title"])
            .or_else(|| {
                json_id_string(entry, &["question_id", "questionId"])
                    .and_then(|id| question_titles.get(&id).cloned())
            })
            .or_else(|| inherited_question.map(ToOwned::to_owned))
            .or_else(|| json_non_empty_str(entry, &["name"]))
            .or_else(|| {
                json_id_string(entry, &["id"]).and_then(|id| question_titles.get(&id).cloned())
            });

        if let Some(items) = entry.get("rubric_items").and_then(Value::as_array) {
            for item_val in items {
                if let Some(item) = parse_rubric_item_value(
                    item_val,
                    q_title.as_deref(),
                    question_titles,
                    group_names,
                    applied_ids,
                ) {
                    push_unique_rubric_item(rubric_items, seen_rubric_keys, item);
                }
            }
        }

        for comment_key in ["comments", "comment", "grader_comments"] {
            if let Some(val) = entry.get(comment_key) {
                collect_comments_from_value(
                    val,
                    q_title.as_deref(),
                    question_titles,
                    grader_comments,
                    seen_comments,
                );
            }
        }

        if let Some(annotations) = entry.get("annotations").and_then(Value::as_array) {
            collect_annotations_from_array(
                annotations,
                q_title.as_deref(),
                question_titles,
                grader_comments,
                seen_comments,
            );
        }

        if let Some(evals) = entry.get("evaluations").and_then(Value::as_array) {
            collect_nested_rubrics_and_comments(
                evals,
                q_title.as_deref(),
                question_titles,
                group_names,
                applied_ids,
                rubric_items,
                seen_rubric_keys,
                grader_comments,
                seen_comments,
                regrade_requests,
                seen_regrades,
            );
        } else if let Some(eval_obj) = entry.get("evaluation").filter(|v| v.is_object()) {
            collect_nested_rubrics_and_comments(
                std::slice::from_ref(eval_obj),
                q_title.as_deref(),
                question_titles,
                group_names,
                applied_ids,
                rubric_items,
                seen_rubric_keys,
                grader_comments,
                seen_comments,
                regrade_requests,
                seen_regrades,
            );
        }

        if let Some(req_arr) = entry.get("regrade_requests").and_then(Value::as_array) {
            for req_val in req_arr {
                if let Some(req) =
                    parse_regrade_request_value(req_val, q_title.as_deref(), question_titles)
                {
                    push_unique_regrade(regrade_requests, seen_regrades, req);
                }
            }
        } else if let Some(req_val) = entry.get("regrade_request") {
            if let Some(req) =
                parse_regrade_request_value(req_val, q_title.as_deref(), question_titles)
            {
                push_unique_regrade(regrade_requests, seen_regrades, req);
            }
        }

        if let Some(children) = entry.get("children").and_then(Value::as_array) {
            collect_nested_rubrics_and_comments(
                children,
                None,
                question_titles,
                group_names,
                applied_ids,
                rubric_items,
                seen_rubric_keys,
                grader_comments,
                seen_comments,
                regrade_requests,
                seen_regrades,
            );
        }
    }
}

fn collect_annotations_from_array(
    annotations: &[Value],
    default_question: Option<&str>,
    question_titles: &HashMap<String, String>,
    out: &mut Vec<GradescopeGraderComment>,
    seen: &mut HashSet<(Option<String>, Option<String>, String)>,
) {
    for ann in annotations {
        let Some(raw_content) = json_non_empty_str(ann, &["content", "text", "body"]) else {
            continue;
        };
        let body = if let Some(page) = json_positive_page_number(ann) {
            if raw_content
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[page"))
            {
                raw_content
            } else {
                format!("[Page {page}] {raw_content}")
            }
        } else {
            raw_content
        };
        let question_title = json_non_empty_str(ann, &["question_title", "questionTitle"])
            .or_else(|| {
                json_id_string(ann, &["question_id", "questionId"])
                    .and_then(|qid| question_titles.get(&qid).cloned())
            })
            .or_else(|| default_question.map(ToOwned::to_owned));
        let author = json_non_empty_str(ann, &["author", "grader", "grader_name", "user_name"]);
        let key = (question_title.clone(), author.clone(), body.clone());
        if seen.insert(key) {
            out.push(GradescopeGraderComment {
                question_title,
                author,
                body,
            });
        }
    }
}

fn json_positive_page_number(val: &Value) -> Option<u64> {
    for key in ["page_number", "pageNumber", "page"] {
        if let Some(v) = val.get(key) {
            if let Some(n) = v.as_u64() {
                if n > 0 {
                    return Some(n);
                }
            } else if let Some(f) = v.as_f64() {
                if f.is_finite() && f >= 1.0 && (f - f.round()).abs() < 1e-9 {
                    return Some(f.round() as u64);
                }
            } else if let Some(s) = v.as_str() {
                if let Ok(n) = s.trim().parse::<u64>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

fn parse_rubric_item_value(
    val: &Value,
    default_question: Option<&str>,
    question_titles: &HashMap<String, String>,
    group_names: &HashMap<String, String>,
    applied_ids: &HashSet<String>,
) -> Option<GradescopeRubricItem> {
    let description = json_non_empty_str(val, &["description", "text", "label", "name"])?;
    let id = json_id_string(val, &["id", "rubric_item_id"]);
    let question_title = json_non_empty_str(val, &["question_title", "questionTitle"])
        .or_else(|| {
            json_id_string(val, &["question_id", "questionId"])
                .and_then(|qid| question_titles.get(&qid).cloned())
        })
        .or_else(|| default_question.map(ToOwned::to_owned));
    let weight = json_f64(val, &["weight", "points", "value"]).unwrap_or(0.0);
    let applied = ["applied", "selected", "checked", "present"]
        .into_iter()
        .find_map(|key| val.get(key).and_then(Value::as_bool))
        .unwrap_or_else(|| id.as_ref().is_some_and(|i| applied_ids.contains(i)));
    let group_name =
        json_non_empty_str(val, &["group_name", "groupName", "rubric_group"]).or_else(|| {
            json_id_string(val, &["group_id", "groupId", "rubric_item_group_id"])
                .and_then(|gid| group_names.get(&gid).cloned())
        });

    Some(GradescopeRubricItem {
        id,
        question_title,
        description,
        weight,
        applied,
        group_name,
    })
}

fn push_unique_rubric_item(
    out: &mut Vec<GradescopeRubricItem>,
    seen: &mut HashSet<String>,
    item: GradescopeRubricItem,
) {
    let key = match &item.id {
        Some(id) => format!("id:{id}"),
        None => format!(
            "desc:{}:{}",
            item.question_title.as_deref().unwrap_or(""),
            item.description
        ),
    };
    if seen.insert(key) {
        out.push(item);
    }
}

fn collect_comments_from_value(
    val: &Value,
    default_question: Option<&str>,
    question_titles: &HashMap<String, String>,
    out: &mut Vec<GradescopeGraderComment>,
    seen: &mut HashSet<(Option<String>, Option<String>, String)>,
) {
    match val {
        Value::String(s) => {
            let body = s.trim();
            if !body.is_empty() {
                let q = default_question.map(ToOwned::to_owned);
                let key = (q.clone(), None, body.to_string());
                if seen.insert(key) {
                    out.push(GradescopeGraderComment {
                        question_title: q,
                        author: None,
                        body: body.to_string(),
                    });
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_comments_from_value(item, default_question, question_titles, out, seen);
            }
        }
        Value::Object(_) => {
            let Some(body) = json_non_empty_str(
                val,
                &["body", "text", "comment", "comments", "content", "message"],
            ) else {
                return;
            };
            let question_title = json_non_empty_str(val, &["question_title", "questionTitle"])
                .or_else(|| {
                    json_id_string(val, &["question_id", "questionId"])
                        .and_then(|qid| question_titles.get(&qid).cloned())
                })
                .or_else(|| default_question.map(ToOwned::to_owned));
            let author = json_non_empty_str(val, &["author", "grader", "grader_name", "user_name"]);
            let key = (question_title.clone(), author.clone(), body.clone());
            if seen.insert(key) {
                out.push(GradescopeGraderComment {
                    question_title,
                    author,
                    body,
                });
            }
        }
        _ => {}
    }
}

fn parse_regrade_request_value(
    val: &Value,
    default_question: Option<&str>,
    question_titles: &HashMap<String, String>,
) -> Option<GradescopeRegradeRequest> {
    if !val.is_object() {
        return None;
    }
    let student_comment = json_non_empty_str(
        val,
        &[
            "student_comment",
            "studentComment",
            "explanation",
            "request_comment",
            "comment",
        ],
    )?;
    let staff_response = json_non_empty_str(
        val,
        &[
            "staff_response",
            "staffResponse",
            "staff_comment",
            "response",
            "grader_response",
        ],
    );
    let status = json_non_empty_str(val, &["status", "state"]).unwrap_or_else(|| {
        if staff_response.is_some() {
            "completed".to_string()
        } else {
            "open".to_string()
        }
    });
    let question_title = json_non_empty_str(val, &["question_title", "questionTitle"])
        .or_else(|| {
            json_id_string(val, &["question_id", "questionId"])
                .and_then(|qid| question_titles.get(&qid).cloned())
        })
        .or_else(|| default_question.map(ToOwned::to_owned));
    let created_at = json_non_empty_str(val, &["created_at", "createdAt"]);

    Some(GradescopeRegradeRequest {
        question_title,
        status: status.to_ascii_lowercase(),
        student_comment,
        staff_response,
        created_at,
    })
}

fn push_unique_regrade(
    out: &mut Vec<GradescopeRegradeRequest>,
    seen: &mut HashSet<(Option<String>, String, String)>,
    req: GradescopeRegradeRequest,
) {
    let key = (
        req.question_title.clone(),
        req.status.clone(),
        req.student_comment.clone(),
    );
    if seen.insert(key) {
        out.push(req);
    }
}

fn parse_code_file_value(val: &Value, base_url: &str) -> Option<GradescopeCodeFile> {
    let path = json_non_empty_str(val, &["path", "filename", "name"])?;
    let download_url = json_non_empty_str(val, &["download_url", "downloadUrl", "url"])
        .map(|u| resolve_against_base(base_url, &u))
        .unwrap_or_default();
    let content = val
        .get("content")
        .or_else(|| val.get("contents"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let size_bytes = val
        .get("size_bytes")
        .or_else(|| val.get("size"))
        .and_then(Value::as_u64);

    Some(GradescopeCodeFile {
        path,
        download_url,
        content,
        size_bytes,
    })
}

fn parse_submission_files_response(
    body: &str,
    content_type: Option<&str>,
    base_url: &str,
) -> Vec<GradescopeCodeFile> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if content_type
        .map(|ct| ct.to_ascii_lowercase().contains("json"))
        .unwrap_or(false)
        || body.trim_start().starts_with('{')
        || body.trim_start().starts_with('[')
    {
        if let Ok(val) = serde_json::from_str::<Value>(body) {
            let arr = val
                .as_array()
                .or_else(|| val.get("files").and_then(Value::as_array));
            if let Some(items) = arr {
                for item in items {
                    if let Some(cf) = parse_code_file_value(item, base_url) {
                        if seen.insert(cf.path.clone()) {
                            out.push(cf);
                        }
                    }
                }
            }
            return out;
        }
    }

    let document = Html::parse_document(body);
    for anchor in document.select(sel_anchor()) {
        let Some(href) = anchor.value().attr("href") else {
            continue;
        };
        if let Some(path) = anchor
            .value()
            .attr("data-file-path")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                let text = clean_whitespace(&collect_text(&anchor));
                if !text.is_empty() && href.contains("/files/") {
                    Some(text)
                } else {
                    None
                }
            })
        {
            if seen.insert(path.clone()) {
                out.push(GradescopeCodeFile {
                    path,
                    download_url: resolve_against_base(base_url, href),
                    content: None,
                    size_bytes: None,
                });
            }
        }
    }

    out
}

/// Parses a Gradescope autograder `results.json` value into [`GradescopeAutograderResult`].
pub fn parse_autograder_value(val: &Value) -> Option<GradescopeAutograderResult> {
    if !val.is_object() {
        return None;
    }

    let score = json_f64(val, &["score"]);
    let max_score = json_f64(val, &["max_score", "maxScore"]);
    let execution_time = json_f64(val, &["execution_time", "executionTime"]);
    let output = json_non_empty_str(val, &["output"]);

    let mut tests = Vec::new();
    if let Some(arr) = val.get("tests").and_then(Value::as_array) {
        for t in arr {
            let Some(name) = json_non_empty_str(t, &["name", "title"]) else {
                continue;
            };
            let t_score = json_f64(t, &["score"]);
            let t_max = json_f64(t, &["max_score", "maxScore"]);
            let t_status = json_non_empty_str(t, &["status"]).or_else(|| match (t_score, t_max) {
                (Some(s), Some(m)) if m > 0.0 => {
                    if (s - m).abs() < 1e-9 || s > m {
                        Some("passed".to_string())
                    } else {
                        Some("failed".to_string())
                    }
                }
                _ => None,
            });
            let t_output = json_non_empty_str(t, &["output"]);
            let visibility = json_non_empty_str(t, &["visibility"]);

            tests.push(GradescopeAutograderTest {
                name,
                score: t_score,
                max_score: t_max,
                status: t_status.map(|s| s.to_ascii_lowercase()),
                output: t_output,
                visibility,
            });
        }
    }

    if score.is_none() && max_score.is_none() && output.is_none() && tests.is_empty() {
        return None;
    }

    let computed_max = max_score.or_else(|| {
        let sum: f64 = tests.iter().filter_map(|t| t.max_score).sum();
        if sum > 0.0 {
            Some(sum)
        } else {
            None
        }
    });

    Some(GradescopeAutograderResult {
        score,
        max_score: computed_max,
        execution_time,
        output,
        tests,
    })
}

// ============================================================================
// Live DOM Structural Key Diagnostic Helper (Zero PII / Zero Content / Zero Tokens)
// ============================================================================

/// Inspects a Gradescope submission HTML page and returns ONLY sanitized structural key trees of
/// `[data-react-props]` components and sanitized URL path templates — guaranteed to contain ZERO
/// student PII, ZERO rubric/comment/regrade content, ZERO cookie/signature secrets, and ZERO
/// numeric course/assignment/submission IDs.
pub fn inspect_submission_dom_structure(html: &str) -> GradescopeDomDiagnostic {
    let document = Html::parse_document(html);

    let mut components = Vec::new();
    let mut has_rubric_data = false;
    let mut has_autograder_data = false;
    let mut has_original_pdf_link = false;
    let mut has_graded_pdf_link = false;

    for (component_name, props) in extract_react_props(&document) {
        let safe_component_name = component_name
            .map(|c| sanitize_component_name(&c))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "UnknownComponent".to_string());
        let key_tree = sanitize_json_structure(&props, 0);
        let keys: Vec<String> = key_tree
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();

        if json_tree_has_any_key(
            &key_tree,
            &[
                "rubric_items",
                "rubric_item_evaluations",
                "evaluations",
                "question_submissions",
            ],
        ) {
            has_rubric_data = true;
        }
        if json_tree_has_any_key(
            &key_tree,
            &["results", "autograder_results", "results_url", "tests"],
        ) {
            has_autograder_data = true;
        }
        if json_tree_has_any_key(
            &key_tree,
            &[
                "pdf_attachment",
                "original_pdf_url",
                "original_file_path",
                "original_pdf_path",
                "pdf_attachment_url",
            ],
        ) {
            has_original_pdf_link = true;
        }
        if json_tree_has_any_key(
            &key_tree,
            &[
                "graded_pdf_path",
                "graded_pdf_url",
                "graded_copy_url",
                "download_graded_url",
            ],
        ) {
            has_graded_pdf_link = true;
        }

        components.push(GradescopeDomComponentKeys {
            component_name: safe_component_name,
            keys,
            key_tree,
        });
    }

    let mut link_set: BTreeSet<String> = BTreeSet::new();
    for anchor in document.select(sel_anchor()) {
        let Some(href) = anchor.value().attr("href") else {
            continue;
        };
        let trimmed = href.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("javascript:")
            || trimmed.starts_with("mailto:")
        {
            continue;
        }
        let link_text_lower = clean_whitespace(&collect_text(&anchor)).to_ascii_lowercase();
        let role = classify_diagnostic_link_role(trimmed, &link_text_lower);
        match role {
            "graded_pdf" => has_graded_pdf_link = true,
            "original_pdf" => has_original_pdf_link = true,
            "results_json" => has_autograder_data = true,
            _ => {}
        }
        if let Some((host_kind, path_template, query_keys)) = sanitize_url_template(trimmed) {
            let prefix = match host_kind.as_str() {
                "same_origin" => String::new(),
                other => format!("{other}:"),
            };
            let query_suffix = if query_keys.is_empty() {
                String::new()
            } else {
                format!("?{}", query_keys.join("&"))
            };
            link_set.insert(format!("{prefix}{path_template}{query_suffix}"));
        }
    }

    let known_selectors = [
        "[data-react-props]",
        "table#assignments-student-table",
        ".courseList",
        "a.courseBox",
        ".actionBar",
        ".submissionOutline",
        ".submissionOutlineHeader",
        ".rubricEntry",
        ".regradeRequest",
        ".programmingSubmission",
    ];
    let mut detected_selectors = Vec::new();
    for sel_str in known_selectors {
        if let Ok(sel) = Selector::parse(sel_str) {
            if document.select(&sel).next().is_some() {
                detected_selectors.push(sel_str.to_string());
            }
        }
    }

    let has_pdf_link = has_graded_pdf_link || has_original_pdf_link;

    GradescopeDomDiagnostic {
        components,
        link_templates: link_set.into_iter().collect(),
        has_pdf_link,
        has_graded_pdf_link,
        has_original_pdf_link,
        has_rubric_data,
        has_autograder_data,
        detected_selectors,
    }
}

fn json_tree_has_any_key(val: &Value, targets: &[&str]) -> bool {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if targets.iter().any(|t| k == t) || json_tree_has_any_key(v, targets) {
                    return true;
                }
            }
            false
        }
        Value::Array(items) => items
            .iter()
            .any(|item| json_tree_has_any_key(item, targets)),
        _ => false,
    }
}

fn sanitize_component_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= 64
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
    {
        trimmed.to_string()
    } else {
        "Component".to_string()
    }
}

fn sanitize_json_structure(val: &Value, depth: usize) -> Value {
    if depth >= MAX_DIAGNOSTIC_JSON_DEPTH {
        return Value::String("max_depth".to_string());
    }

    match val {
        Value::Null => Value::String("null".to_string()),
        Value::Bool(_) => Value::String("bool".to_string()),
        Value::Number(_) => Value::String("number".to_string()),
        Value::String(_) => Value::String("string".to_string()),
        Value::Array(items) => {
            if items.is_empty() {
                return Value::String("array(empty)".to_string());
            }
            let mut merged: Option<Value> = None;
            for item in items.iter().take(20) {
                let item_schema = sanitize_json_structure(item, depth + 1);
                merged = Some(match merged {
                    None => item_schema,
                    Some(acc) => merge_schema_values(acc, item_schema),
                });
            }
            Value::Array(merged.into_iter().collect())
        }
        Value::Object(map) => {
            let mut sanitized: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                let safe_key = sanitize_schema_key(k);
                let child_schema = sanitize_json_structure(v, depth + 1);
                sanitized
                    .entry(safe_key)
                    .and_modify(|existing| {
                        let prev = std::mem::replace(existing, Value::Null);
                        *existing = merge_schema_values(prev, child_schema.clone());
                    })
                    .or_insert(child_schema);
            }
            let mut out = Map::new();
            for (k, v) in sanitized {
                out.insert(k, v);
            }
            Value::Object(out)
        }
    }
}

fn merge_schema_values(a: Value, b: Value) -> Value {
    match (a, b) {
        (Value::Object(mut left), Value::Object(right)) => {
            for (k, v) in right {
                left.entry(k)
                    .and_modify(|existing| {
                        let prev = std::mem::replace(existing, Value::Null);
                        *existing = merge_schema_values(prev, v.clone());
                    })
                    .or_insert(v);
            }
            Value::Object(left)
        }
        (Value::Array(left), Value::Array(right)) => {
            match (left.into_iter().next(), right.into_iter().next()) {
                (Some(l), Some(r)) => Value::Array(vec![merge_schema_values(l, r)]),
                (Some(l), None) => Value::Array(vec![l]),
                (None, Some(r)) => Value::Array(vec![r]),
                (None, None) => Value::String("array(empty)".to_string()),
            }
        }
        (left, right) if left == right => left,
        (Value::String(ref s), other) if s == "null" => other,
        (other, Value::String(ref s)) if s == "null" => other,
        (left, _) => left,
    }
}

fn sanitize_schema_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return "{empty}".to_string();
    }
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        return "{id}".to_string();
    }
    if trimmed.contains('@') {
        return "{email}".to_string();
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('.') {
        return "{path}".to_string();
    }
    if trimmed.chars().any(char::is_whitespace) {
        return "{label}".to_string();
    }
    if is_likely_opaque_token(trimmed) {
        return "{token}".to_string();
    }
    // Only preserve clean schema-style identifier keys (alphanumeric + `_` + `-`, <= 48 chars).
    if trimmed.len() <= 48
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        trimmed.to_string()
    } else {
        "{key}".to_string()
    }
}

fn classify_diagnostic_link_role(href: &str, text_lower: &str) -> &'static str {
    let lower_href = href.to_ascii_lowercase();
    if text_lower.contains("graded copy") || text_lower.contains("download graded") {
        "graded_pdf"
    } else if text_lower.contains("download original")
        || text_lower.contains("original pdf")
        || lower_href.contains("original")
    {
        "original_pdf"
    } else if lower_href.ends_with(".pdf") {
        "graded_pdf"
    } else if text_lower.contains("download submission")
        || text_lower.contains("download code")
        || lower_href.ends_with("/download")
        || lower_href.ends_with(".zip")
    {
        "code_archive"
    } else if lower_href.ends_with("results.json") {
        "results_json"
    } else if lower_href.contains("/files/") || lower_href.ends_with("/files") {
        "code_file"
    } else if lower_href.contains("/submissions/") {
        "submission"
    } else if lower_href.contains("/assignments/") {
        "assignment"
    } else if lower_href.contains("/courses/") {
        "course"
    } else {
        "other"
    }
}

fn sanitize_url_template(raw_href: &str) -> Option<(String, String, Vec<String>)> {
    let (host_kind, parsed) = if raw_href.starts_with("http://") || raw_href.starts_with("https://")
    {
        let u = Url::parse(raw_href).ok()?;
        let host = u.host_str().unwrap_or("").to_ascii_lowercase();
        let kind = if host.contains("gradescope.com") {
            "same_origin"
        } else if host.contains("amazonaws.com") || host.contains("s3") {
            "s3"
        } else {
            "external"
        };
        (kind.to_string(), u)
    } else {
        let dummy = Url::parse("https://gradescope.invalid").ok()?;
        let u = dummy.join(raw_href).ok()?;
        ("same_origin".to_string(), u)
    };

    let mut template_segments = Vec::new();
    for seg in parsed.path().split('/').filter(|s| !s.is_empty()) {
        template_segments.push(sanitize_path_segment(seg));
    }
    let path_template = format!("/{}", template_segments.join("/"));

    let mut query_keys: Vec<String> = parsed
        .query_pairs()
        .map(|(k, _)| sanitize_schema_key(&k))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    query_keys.truncate(20);

    Some((host_kind, path_template, query_keys))
}

fn sanitize_path_segment(seg: &str) -> String {
    const SAFE_ROUTE_KEYWORDS: &[&str] = &[
        "account",
        "courses",
        "assignments",
        "submissions",
        "download",
        "files",
        "results",
        "results.json",
        "original",
        "original.pdf",
        "graded",
        "graded.pdf",
        "pdf",
        "pdf_attachment",
        "regrade_requests",
        "regrades",
        "outline",
        "bucket",
        "uploads",
        "login",
        "logout",
    ];

    let lower = seg.to_ascii_lowercase();
    if SAFE_ROUTE_KEYWORDS.contains(&lower.as_str()) {
        return lower;
    }
    if seg.chars().all(|c| c.is_ascii_digit()) {
        return "{id}".to_string();
    }
    if let Some((stem, ext)) = seg.rsplit_once('.') {
        let safe_ext = ext.to_ascii_lowercase();
        if matches!(
            safe_ext.as_str(),
            "pdf" | "zip" | "json" | "py" | "c" | "cpp" | "h" | "java" | "rs" | "txt" | "md"
        ) {
            if stem.chars().all(|c| c.is_ascii_digit()) {
                return format!("{{id}}.{safe_ext}");
            }
            return format!("{{file}}.{safe_ext}");
        }
    }
    if is_likely_opaque_token(seg) {
        return "{token}".to_string();
    }
    "{segment}".to_string()
}

fn is_likely_opaque_token(s: &str) -> bool {
    if s.len() >= 16 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return true;
    }
    if s.len() >= 24 && !s.contains('_') && s.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    false
}

// ============================================================================
// Feedback Markdown Renderer
// ============================================================================

/// Renders a clean, human-readable, FTS5-searchable Markdown feedback report combining assignment
/// summary, structured rubric breakdown, grader comments, regrade history, and programming
/// autograder test results.
pub fn render_gradescope_feedback_markdown(
    assignment: &GradescopeAssignment,
    detail: &GradescopeSubmissionDetail,
) -> String {
    let mut md = String::new();
    let title = detail
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(&assignment.title);

    let _ = writeln!(md, "# {title} — Gradescope Feedback");
    let _ = writeln!(md);

    // Score & Metadata Summary
    let score = detail.score.or(assignment.score);
    let max_score = detail.max_score.or(assignment.max_score);
    let _ = writeln!(md, "## Summary");
    let _ = writeln!(md);
    if let (Some(s), Some(m)) = (score, max_score) {
        if m > 0.0 {
            let pct = (s / m) * 100.0;
            let _ = writeln!(
                md,
                "- **Score:** {} / {} ({:.1}%)",
                format_points(s),
                format_points(m),
                pct
            );
        } else {
            let _ = writeln!(
                md,
                "- **Score:** {} / {}",
                format_points(s),
                format_points(m)
            );
        }
    } else if let Some(s) = score {
        let _ = writeln!(md, "- **Score:** {}", format_points(s));
    }
    let _ = writeln!(md, "- **Status:** {}", assignment.status);
    if let Some(ref submitted) = detail.submitted_at {
        let _ = writeln!(md, "- **Submitted:** {submitted}");
    }
    if let Some(ref due) = assignment.due_at {
        let _ = writeln!(md, "- **Due:** {due}");
    }
    let _ = writeln!(
        md,
        "- **Submission ID:** `{}` (Course `{}`, Assignment `{}`)",
        detail.submission_id, detail.course_id, detail.assignment_id
    );
    let _ = writeln!(md);

    // Structured Rubric Table
    if !detail.rubric_items.is_empty() {
        let _ = writeln!(md, "## Rubric Breakdown");
        let _ = writeln!(md);
        let _ = writeln!(md, "| Question | Criterion | Points | Applied |");
        let _ = writeln!(md, "| --- | --- | ---: | :---: |");
        for item in &detail.rubric_items {
            let q = escape_md_cell(item.question_title.as_deref().unwrap_or("General"));
            let desc = match item
                .group_name
                .as_deref()
                .map(str::trim)
                .filter(|g| !g.is_empty())
            {
                Some(group) => format!(
                    "**{}:** {}",
                    escape_md_cell(group),
                    escape_md_cell(&item.description)
                ),
                None => escape_md_cell(&item.description),
            };
            let pts = format_signed_points(item.weight);
            let applied = if item.applied { "Yes" } else { "No" };
            let _ = writeln!(md, "| {q} | {desc} | {pts} | {applied} |");
        }
        let _ = writeln!(md);
    }

    // Grader Comments
    if !detail.grader_comments.is_empty() {
        let _ = writeln!(md, "## Grader Comments");
        let _ = writeln!(md);
        for comment in &detail.grader_comments {
            match (&comment.question_title, &comment.author) {
                (Some(q), Some(author)) => {
                    let _ = writeln!(md, "- **{q}** (*{author}*): {}", comment.body);
                }
                (Some(q), None) => {
                    let _ = writeln!(md, "- **{q}:** {}", comment.body);
                }
                (None, Some(author)) => {
                    let _ = writeln!(md, "- *{author}:* {}", comment.body);
                }
                (None, None) => {
                    let _ = writeln!(md, "- {}", comment.body);
                }
            }
        }
        let _ = writeln!(md);
    }

    // Regrade Requests
    if !detail.regrade_requests.is_empty() {
        let _ = writeln!(md, "## Regrade Requests");
        let _ = writeln!(md);
        for req in &detail.regrade_requests {
            let heading = req
                .question_title
                .as_deref()
                .unwrap_or("General Regrade Request");
            let _ = writeln!(md, "### {heading} ({})", req.status);
            let _ = writeln!(md);
            if let Some(ref created) = req.created_at {
                let _ = writeln!(md, "- **Requested:** {created}");
            }
            let _ = writeln!(md, "- **Student Request:** {}", req.student_comment);
            if let Some(ref staff) = req.staff_response {
                let _ = writeln!(md, "- **Staff Response:** {staff}");
            }
            let _ = writeln!(md);
        }
    }

    // Autograder Output & Test Table
    if let Some(ref ag) = detail.autograder {
        let _ = writeln!(md, "## Autograder Results");
        let _ = writeln!(md);
        if let (Some(s), Some(m)) = (ag.score, ag.max_score) {
            let _ = writeln!(
                md,
                "- **Autograder Score:** {} / {}",
                format_points(s),
                format_points(m)
            );
        } else if let Some(s) = ag.score {
            let _ = writeln!(md, "- **Autograder Score:** {}", format_points(s));
        }
        if let Some(secs) = ag.execution_time {
            let _ = writeln!(md, "- **Execution Time:** {:.2}s", secs);
        }
        let _ = writeln!(md);

        if let Some(ref out) = ag.output {
            let _ = writeln!(md, "```text");
            let _ = writeln!(md, "{}", out.trim());
            let _ = writeln!(md, "```");
            let _ = writeln!(md);
        }

        if !ag.tests.is_empty() {
            let _ = writeln!(md, "| Test | Status | Score | Visibility |");
            let _ = writeln!(md, "| --- | :---: | ---: | --- |");
            for test in &ag.tests {
                let name = escape_md_cell(&test.name);
                let status = escape_md_cell(test.status.as_deref().unwrap_or("—"));
                let score_str = match (test.score, test.max_score) {
                    (Some(s), Some(m)) => format!("{} / {}", format_points(s), format_points(m)),
                    (Some(s), None) => format_points(s),
                    _ => "—".to_string(),
                };
                let vis = escape_md_cell(test.visibility.as_deref().unwrap_or("visible"));
                let _ = writeln!(md, "| {name} | {status} | {score_str} | {vis} |");
            }
            let _ = writeln!(md);

            let tests_with_output: Vec<&GradescopeAutograderTest> = ag
                .tests
                .iter()
                .filter(|t| t.output.as_deref().is_some_and(|o| !o.trim().is_empty()))
                .collect();
            if !tests_with_output.is_empty() {
                let _ = writeln!(md, "### Test Output Details");
                let _ = writeln!(md);
                for test in tests_with_output {
                    let _ = writeln!(md, "#### {}", test.name);
                    let _ = writeln!(md);
                    let _ = writeln!(md, "```text");
                    let _ = writeln!(md, "{}", test.output.as_deref().unwrap_or("").trim());
                    let _ = writeln!(md, "```");
                    let _ = writeln!(md);
                }
            }
        }
    }

    md.trim_end().to_string() + "\n"
}

// ============================================================================
// Internal Helpers & Selectors
// ============================================================================

fn extract_react_props(document: &Html) -> Vec<(Option<String>, Value)> {
    let mut out = Vec::new();
    for el in document.select(sel_react_props()) {
        let Some(raw) = el.value().attr("data-react-props") else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let component_name = el
            .value()
            .attr("data-react-class")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        out.push((component_name, val));
    }
    out
}

fn validate_path_segment<'a>(segment: &'a str, field_name: &str) -> LockerResult<&'a str> {
    let trimmed = segment.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(LockerError::invalid_input(format!(
            "Invalid Gradescope {field_name}: '{segment}'"
        )));
    }
    Ok(trimmed)
}

fn is_auth_or_cloudflare_error(err: &LockerError) -> bool {
    matches!(err, LockerError::AuthRequired { .. }) || is_cloudflare_error(err)
}

fn cloudflare_challenge_error(status: StatusCode, headers: &HeaderMap) -> LockerError {
    let cf_hdr = header_str(
        headers,
        reqwest::header::HeaderName::from_static(CF_MITIGATED_HEADER),
    )
    .unwrap_or("none");
    LockerError::network(
        "Gradescope paused by Cloudflare security challenge. Wait a few minutes or reconnect Gradescope in Settings to refresh your browser session.",
    )
    .with_details(format!(
        "Cloudflare challenge detected (HTTP {}, cf-mitigated: {cf_hdr})",
        status.as_u16()
    ))
}

fn is_gradescope_login_url(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    let prefixes = [
        "/login",
        "/users/sign_in",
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
        "/auth/",
    ];
    prefixes.iter().any(|p| path.starts_with(p))
        || path.contains("/saml2/")
        || path.contains("/idp/profile/")
}

fn is_gradescope_login_html(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let has_login_form = lower.contains("name=\"session[email]\"")
        || lower.contains("name='session[email]'")
        || lower.contains("name=\"session[password]\"")
        || (lower.contains("<form") && lower.contains("action=\"/login\""))
        || (lower.contains("<title>log in") && lower.contains("gradescope"));

    if !has_login_form {
        return false;
    }

    // Authenticated pages never render the login form alongside authenticated dashboard views.
    !(lower.contains("courselist--term")
        || lower.contains("assignments-student-table")
        || lower.contains("submissionoutline")
        || lower.contains("programmingsubmission")
        || lower.contains("submissiongraded")
        || lower.contains("assignmentsubmissionviewer")
        || lower.contains("href=\"/logout\""))
}

fn is_html_content_type(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return false;
    };
    let mime = ct.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("text/html") || mime.eq_ignore_ascii_case("application/xhtml+xml")
}

fn is_pdf_content_type(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return false;
    };
    let mime = ct.split(';').next().unwrap_or("").trim();
    mime.eq_ignore_ascii_case("application/pdf") || mime.eq_ignore_ascii_case("application/x-pdf")
}

fn extract_course_id_from_href(href: &str) -> Option<String> {
    let path = href.split(['?', '#']).next().unwrap_or(href);
    let rest = path.strip_prefix("/courses/")?;
    let id = rest.split('/').next()?;
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_string())
    } else {
        None
    }
}

fn extract_exact_course_id_from_href(href: &str) -> Option<String> {
    let path = href
        .split(['?', '#'])
        .next()
        .unwrap_or(href)
        .trim_end_matches('/');
    let id = path.strip_prefix("/courses/")?;
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_string())
    } else {
        None
    }
}

fn extract_assignment_and_submission_ids(href: &str) -> (Option<String>, Option<String>) {
    let path = href.split(['?', '#']).next().unwrap_or(href);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut aid = None;
    let mut sid = None;

    for window in segments.windows(2) {
        if window[0] == "assignments" && window[1].chars().all(|c| c.is_ascii_digit()) {
            aid = Some(window[1].to_string());
        } else if window[0] == "submissions" {
            let clean = window[1].split('.').next().unwrap_or(window[1]);
            if !clean.is_empty() && clean.chars().all(|c| c.is_ascii_digit()) {
                sid = Some(clean.to_string());
            }
        }
    }

    (aid, sid)
}

fn extract_submission_code_file_path(href: &str, submission_id: &str) -> Option<String> {
    let path = href.split(['?', '#']).next().unwrap_or(href);
    let marker = format!("/submissions/{submission_id}/files/");
    if let Some((_, rest)) = path.split_once(&marker) {
        let cleaned = rest.trim_matches('/');
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn parse_score_pair(text: &str) -> Option<(f64, f64)> {
    let (left, right) = text.split_once('/')?;
    // Reject date-like strings such as `09/15/2025`.
    if right.contains('/') {
        return None;
    }
    let score_str: String = left
        .trim()
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let max_str: String = right
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();

    let score = score_str.parse::<f64>().ok()?;
    let max = max_str.parse::<f64>().ok()?;
    Some((score, max))
}

fn normalize_assignment_status(raw: &str) -> String {
    let lower = clean_whitespace(raw).to_ascii_lowercase();
    if lower.contains("no submission") || lower.contains("unsubmitted") {
        "unsubmitted".to_string()
    } else if lower.contains("ungraded") || lower == "submitted" || lower.contains("submitted") {
        "submitted".to_string()
    } else if lower.contains("graded") {
        "graded".to_string()
    } else if lower.is_empty() {
        "unknown".to_string()
    } else {
        lower
    }
}

fn parse_leading_usize(text: &str) -> Option<usize> {
    let digits: String = text
        .trim()
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<usize>().ok()
    }
}

fn resolve_against_base(base_url: &str, href: &str) -> String {
    let trimmed = href.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    if let Ok(base) = Url::parse(base_url) {
        if let Ok(joined) = base.join(trimmed) {
            return joined.to_string();
        }
    }
    format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        trimmed.trim_start_matches('/')
    )
}

fn parse_content_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';').skip(1) {
        let trimmed = part.trim();
        if let Some(val) = trimmed
            .strip_prefix("filename*=")
            .or_else(|| trimmed.strip_prefix("FILENAME*="))
        {
            let cleaned = val
                .trim()
                .trim_matches('"')
                .split("''")
                .last()
                .unwrap_or("")
                .trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        } else if let Some(val) = trimmed
            .strip_prefix("filename=")
            .or_else(|| trimmed.strip_prefix("FILENAME="))
        {
            let cleaned = val.trim().trim_matches('"').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn filename_from_url(url: &Url) -> Option<String> {
    url.path_segments()
        .and_then(|mut segs| segs.next_back())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn parse_retry_after_ms(header_val: &str, max_backoff_ms: u64) -> Option<u64> {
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

fn format_points(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

fn format_signed_points(v: f64) -> String {
    if v > 0.0 {
        format!("+{}", format_points(v))
    } else {
        format_points(v)
    }
}

fn escape_md_cell(s: &str) -> String {
    clean_whitespace(s).replace('|', "\\|")
}

fn collect_text(el: &ElementRef<'_>) -> String {
    el.text().collect::<Vec<_>>().join(" ")
}

fn clean_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_class(el: &ElementRef<'_>, class_name: &str) -> bool {
    el.value()
        .attr("class")
        .map(|cls| cls.split_whitespace().any(|c| c == class_name))
        .unwrap_or(false)
}

fn has_ancestor_class(el: &ElementRef<'_>, class_name: &str) -> bool {
    let mut cur = el.parent();
    while let Some(parent) = cur {
        if let Some(parent_el) = ElementRef::wrap(parent) {
            if has_class(&parent_el, class_name) {
                return true;
            }
        }
        cur = parent.parent();
    }
    false
}

fn text_from_first(doc: &Html, selector_str: &str) -> Option<String> {
    let sel = Selector::parse(selector_str).ok()?;
    let el = doc.select(&sel).next()?;
    let cleaned = clean_whitespace(&collect_text(&el));
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn attr_from_first(doc: &Html, selector_str: &str, attr_name: &str) -> Option<String> {
    let sel = Selector::parse(selector_str).ok()?;
    let el = doc.select(&sel).next()?;
    el.value()
        .attr(attr_name)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn meta_content(doc: &Html, meta_name: &str) -> Option<String> {
    let sel = Selector::parse("meta[name]").ok()?;
    for el in doc.select(&sel) {
        if el
            .value()
            .attr("name")
            .map(|n| n.eq_ignore_ascii_case(meta_name))
            .unwrap_or(false)
        {
            if let Some(val) = el
                .value()
                .attr("content")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn text_from_descendant(el: &ElementRef<'_>, selector_str: &str) -> Option<String> {
    let sel = Selector::parse(selector_str).ok()?;
    let found = el.select(&sel).next()?;
    let cleaned = clean_whitespace(&collect_text(&found));
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn json_non_empty_str(val: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(s) = val.get(*key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn json_id_string(val: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(v) = val.get(*key) {
            if let Some(s) = value_to_id_string(v) {
                return Some(s);
            }
        }
    }
    None
}

fn value_to_id_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn json_f64(val: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(v) = val.get(*key) {
            if let Some(n) = v.as_f64() {
                return Some(n);
            }
            if let Some(s) = v.as_str() {
                if let Ok(parsed) = s.trim().parse::<f64>() {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

// Cached static CSS selectors.
fn sel_react_props() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("[data-react-props]").expect("valid selector"))
}

fn sel_course_list() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse(".courseList").expect("valid selector"))
}

fn sel_page_heading() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("h1.pageHeading, h2.pageHeading").expect("valid selector"))
}

fn sel_account_markers() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| {
        Selector::parse(r#"a[href="/account/edit"], a[href="/logout"], .sidebar--userProfile"#)
            .expect("valid selector")
    })
}

fn sel_heading_or_course_list() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| {
        Selector::parse("h1, h2, .courseList, .courseList--inactiveCourses")
            .expect("valid selector")
    })
}

fn sel_course_box() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("a.courseBox").expect("valid selector"))
}

fn sel_term_or_course_box() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse(".courseList--term, a.courseBox").expect("valid selector"))
}

fn sel_course_link_fallback() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse(r#"a[href^="/courses/"]"#).expect("valid selector"))
}

fn sel_student_assignment_rows() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| {
        Selector::parse("table#assignments-student-table tbody tr").expect("valid selector")
    })
}

fn sel_fallback_table_rows() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("table.table tbody tr").expect("valid selector"))
}

fn sel_primary_link_cell() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("th.table--primaryLink, th").expect("valid selector"))
}

fn sel_th_or_td() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("th, td").expect("valid selector"))
}

fn sel_td() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("td").expect("valid selector"))
}

fn sel_anchor() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("a[href]").expect("valid selector"))
}

fn sel_button() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("button").expect("valid selector"))
}

fn sel_submission_status_cell() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("td.submissionStatus").expect("valid selector"))
}

fn sel_due_date_times() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| {
        Selector::parse("time.submissionTimeChart--dueDate, time.submissionTimeChart--lateDueDate")
            .expect("valid selector")
    })
}

fn sel_any_time() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("time").expect("valid selector"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cookie(name: &str, value: &str) -> StoredCookie {
        StoredCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: Some(".gradescope.com".to_string()),
            path: Some("/".to_string()),
            secure: true,
            http_only: true,
            expires_at: None,
        }
    }

    #[test]
    fn validates_required_gradescope_session_cookies() {
        assert!(!has_gradescope_session_cookies(&[]));
        assert!(!has_gradescope_session_cookies(&[sample_cookie(
            "_gradescope_session",
            "abc"
        )]));
        assert!(!has_gradescope_session_cookies(&[sample_cookie(
            "signed_token",
            "xyz"
        )]));
        assert!(!has_gradescope_session_cookies(&[
            sample_cookie("_gradescope_session", "   "),
            sample_cookie("signed_token", "xyz"),
        ]));
        assert!(has_gradescope_session_cookies(&[
            sample_cookie("_gradescope_session", "abc"),
            sample_cookie("signed_token", "xyz"),
        ]));
    }

    #[test]
    fn separates_instructor_and_student_courses_and_supports_fallback() {
        let html = r#"<!doctype html><html><body>
            <h1 class="pageHeading">Instructor Courses</h1>
            <div class="courseList">
                <div class="courseList--term">Fall 2025</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/999001">
                        <h3 class="courseBox--shortname">CS 1332</h3>
                        <div class="courseBox--name">Data Structures (Staff)</div>
                    </a>
                </div>
            </div>
            <h1 class="pageHeading">Student Courses</h1>
            <div class="courseList">
                <div class="courseList--term">Fall 2025</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/701001">
                        <h3 class="courseBox--shortname">CS 4510</h3>
                        <div class="courseBox--name">Automata and Complexity</div>
                        <div class="courseBox--assignments">8 assignments</div>
                    </a>
                </div>
                <div class="courseList--term">Spring 2025</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/601003">
                        <h3 class="courseBox--shortname">MATH 3012</h3>
                        <div class="courseBox--name">Applied Combinatorics</div>
                    </a>
                </div>
            </div>
        </body></html>"#;

        let courses = parse_student_courses_html(html, DEFAULT_GRADESCOPE_BASE_URL);
        assert_eq!(courses.len(), 2);
        assert_eq!(courses[0].course_id, "701001");
        assert_eq!(courses[0].short_name, "CS 4510");
        assert_eq!(courses[0].term.as_deref(), Some("Fall 2025"));
        assert_eq!(courses[0].assignment_count, Some(8));
        assert_eq!(courses[1].course_id, "601003");
        assert_eq!(courses[1].term.as_deref(), Some("Spring 2025"));

        // Fallback selector works when Gradescope markup lacks `.courseList`.
        let fallback_html = r#"<html><body><main><a href="/courses/12345">CS 6515 Graduate Algorithms</a></main></body></html>"#;
        let fallback = parse_student_courses_html(fallback_html, DEFAULT_GRADESCOPE_BASE_URL);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].course_id, "12345");

        // Instructor-only account must return zero student courses (never fall back to instructor boxes).
        let instructor_only_html = r#"<html><body>
            <h1 class="pageHeading">Instructor Courses</h1>
            <div class="courseList">
                <div class="courseList--term">Fall 2025</div>
                <a class="courseBox" href="/courses/999002"><h3 class="courseBox--shortname">CS 1332</h3></a>
            </div>
        </body></html>"#;
        assert!(
            parse_student_courses_html(instructor_only_html, DEFAULT_GRADESCOPE_BASE_URL)
                .is_empty()
        );
    }

    #[test]
    fn diagnostic_sanitizes_all_pii_and_tokens() {
        let html = r#"<!doctype html><html><body>
            <div data-react-class="SubmissionGraded" data-react-props="{&quot;submission&quot;:{&quot;id&quot;:901001,&quot;score&quot;:92.5,&quot;student_name&quot;:&quot;Ada Lovelace&quot;,&quot;student_email&quot;:&quot;ada@northstate.edu&quot;},&quot;rubric_item_evaluations&quot;:{&quot;55112&quot;:true},&quot;rubric_items&quot;:[{&quot;id&quot;:55112,&quot;description&quot;:&quot;Missing induction step&quot;,&quot;weight&quot;:-5.0,&quot;applied&quot;:true}]}"></div>
            <a href="/courses/701001/assignments/801001/submissions/901001.pdf?token=super_secret_token_999">Download Graded Copy</a>
            <a href="https://production-gradescope-uploads.s3.amazonaws.com/uploads/Ada_Lovelace_HW1.pdf?X-Amz-Signature=deadbeef1234567890">Download Original</a>
        </body></html>"#;

        let diag = inspect_submission_dom_structure(html);
        assert_eq!(diag.components.len(), 1);
        assert_eq!(diag.components[0].component_name, "SubmissionGraded");
        assert!(diag.components[0]
            .keys
            .contains(&"rubric_items".to_string()));
        assert!(diag.has_pdf_link);
        assert!(diag.has_graded_pdf_link);
        assert!(diag.has_original_pdf_link);
        assert!(diag.has_rubric_data);

        let serialized = serde_json::to_string(&diag).expect("serialize diagnostic");
        for forbidden in [
            "Ada Lovelace",
            "ada@northstate.edu",
            "Missing induction step",
            "901001",
            "701001",
            "801001",
            "55112",
            "super_secret_token_999",
            "deadbeef1234567890",
            "Ada_Lovelace_HW1",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "diagnostic leaked forbidden value `{forbidden}` in: {serialized}"
            );
        }
        assert!(serialized.contains("rubric_items"));
        assert!(serialized.contains("/courses/{id}/assignments/{id}/submissions/{id}.pdf"));
        assert!(serialized.contains("X-Amz-Signature"));
    }

    #[test]
    fn renders_clean_feedback_markdown() {
        let assignment = GradescopeAssignment {
            assignment_id: "801001".into(),
            course_id: "701001".into(),
            title: "HW 1".into(),
            status: "graded".into(),
            score: Some(92.0),
            max_score: Some(100.0),
            due_at: Some("2025-09-15T23:59:00-04:00".into()),
            late_due_at: None,
            active_submission_id: Some("901001".into()),
            submission_url: None,
        };
        let detail = GradescopeSubmissionDetail {
            course_id: "701001".into(),
            assignment_id: "801001".into(),
            submission_id: "901001".into(),
            title: Some("HW 1".into()),
            submission_type: GradescopeSubmissionKind::Pdf,
            score: Some(92.0),
            max_score: Some(100.0),
            submitted_at: Some("2025-09-15T21:14:00Z".into()),
            graded_pdf_url: None,
            original_pdf_url: None,
            code_archive_url: None,
            code_files: vec![],
            rubric_items: vec![GradescopeRubricItem {
                id: Some("1".into()),
                question_title: Some("Q1 | DFA".into()),
                description: "Missing unreachable state pruning".into(),
                weight: -5.0,
                applied: true,
                group_name: None,
            }],
            grader_comments: vec![GradescopeGraderComment {
                question_title: Some("Q2".into()),
                author: Some("TA".into()),
                body: "Clear proof!".into(),
            }],
            regrade_requests: vec![GradescopeRegradeRequest {
                question_title: Some("Q2".into()),
                status: "completed".into(),
                student_comment: "Check page 3.".into(),
                staff_response: Some("Restored 2 pts.".into()),
                created_at: None,
            }],
            autograder: None,
            page_image_urls: vec![],
        };

        let md = render_gradescope_feedback_markdown(&assignment, &detail);
        assert!(md.contains("# HW 1 — Gradescope Feedback"));
        assert!(md.contains("92 / 100 (92.0%)"));
        assert!(md.contains("Q1 \\| DFA"));
        assert!(md.contains("-5"));
        assert!(md.contains("Clear proof!"));
        assert!(md.contains("Restored 2 pts."));
    }

    fn escape_html_attr(raw: &str) -> String {
        raw.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    #[test]
    fn parses_live_assignment_submission_viewer_edge_cases() {
        // Exercises:
        // - `AssignmentSubmissionViewer` component hint even without PDF URLs
        // - `questions[].numbered_title` preferred when non-empty, fallback to `title` when blank
        // - `rubric_items[].present` (true/false) + `rubric_item_groups` lookup + inline override
        // - `question_submissions[].evaluations[].comments` inheriting parent question even when
        //   evaluation `id` collides with another question's `id`
        // - `question_submissions[].annotations[]` with page_number, existing `[Page` prefix,
        //   missing page_number, empty/null drawing annotations skipped, and deduplication
        // - `collect_comments_from_value` supporting `"comments"` and `"content"` keys on objects
        let props = serde_json::json!({
            "assignment": {
                "id": 2001,
                "title": "HW 2: Regular Languages",
                "total_points": "50.0"
            },
            "assignment_submission": {
                "id": 3001,
                "score": "46.5",
                "created_at": "2026-02-10T22:15:00-05:00",
                "status": "graded"
            },
            "paths": {
                "graded_pdf_path": null,
                "original_file_path": null
            },
            "pdf_attachment": {
                "url": "https://production-gradescope-uploads.s3.amazonaws.com/uploads/original_fallback.pdf?X-Amz-Signature=sig_fallback",
                "pages": [
                    { "number": 1, "url": "https://s3.amazonaws.com/pages/p1.jpg", "thumb_url": "https://s3.amazonaws.com/pages/p1_thumb.jpg" }
                ]
            },
            "questions": [
                { "id": 10, "numbered_title": "1.1 DFA Construction", "title": "DFA Construction" },
                { "id": 20, "numbered_title": "   ", "title": "2. Pumping Lemma" }
            ],
            "rubric_item_groups": [
                { "id": 401, "description": "Transition Table" },
                { "id": 402, "title": "Proof Rigor" }
            ],
            "rubric_items": [
                {
                    "id": 701,
                    "question_id": 10,
                    "group_id": 401,
                    "description": "Missing trap state",
                    "weight": "-2.5",
                    "present": true
                },
                {
                    "id": 702,
                    "question_id": 10,
                    "group_id": 401,
                    "group_name": "Inline Override Group",
                    "description": "Wrong start state",
                    "weight": "-5.0",
                    "present": false
                },
                {
                    "id": 703,
                    "question_id": 20,
                    "group_id": 402,
                    "description": "Did not check |xy| <= p",
                    "weight": "-1.0",
                    "present": true
                }
            ],
            "question_submissions": [
                {
                    "id": 8001,
                    "question_id": 20,
                    "evaluations": [
                        {
                            "id": 10,
                            "comments": "Evaluation comment must stay on Q2 despite id==10 collision.",
                            "points": null
                        },
                        {
                            "id": 11,
                            "comments": "   ",
                            "points": null
                        }
                    ],
                    "annotations": [
                        {
                            "id": 9001,
                            "page_number": 2,
                            "content": "Clarify choice of string s = 0^p 1^p.",
                            "question_submission_id": 8001
                        },
                        {
                            "id": 9002,
                            "page_number": 2,
                            "content": "Clarify choice of string s = 0^p 1^p.",
                            "question_submission_id": 8001
                        },
                        {
                            "id": 9003,
                            "page_number": 3,
                            "content": "[Page 3] Already prefixed sticky note.",
                            "question_submission_id": 8001
                        },
                        {
                            "id": 9004,
                            "page_number": 3,
                            "content": null,
                            "type": "FreeformAnnotation",
                            "question_submission_id": 8001
                        },
                        {
                            "id": 9005,
                            "content": "General annotation without page number.",
                            "question_submission_id": 8001
                        }
                    ]
                }
            ],
            "grader_comments": [
                { "question_id": 10, "comments": "Object comment via `comments` key." },
                { "question_id": 10, "content": "Object comment via `content` key." }
            ]
        });

        let html = format!(
            r#"<!doctype html><html><body><div data-react-class="AssignmentSubmissionViewer" data-react-props="{}"></div></body></html>"#,
            escape_html_attr(&props.to_string())
        );

        let detail =
            parse_submission_detail(&html, "1001", "2001", "3001", DEFAULT_GRADESCOPE_BASE_URL);

        assert_eq!(detail.submission_type, GradescopeSubmissionKind::Pdf);
        assert_eq!(detail.title.as_deref(), Some("HW 2: Regular Languages"));
        assert_eq!(detail.score, Some(46.5));
        assert_eq!(detail.max_score, Some(50.0));
        assert_eq!(
            detail.submitted_at.as_deref(),
            Some("2026-02-10T22:15:00-05:00")
        );
        assert_eq!(detail.graded_pdf_url, None);
        assert_eq!(
            detail.original_pdf_url.as_deref(),
            Some("https://production-gradescope-uploads.s3.amazonaws.com/uploads/original_fallback.pdf?X-Amz-Signature=sig_fallback")
        );
        assert_eq!(
            detail.page_image_urls,
            vec!["https://s3.amazonaws.com/pages/p1.jpg".to_string()]
        );

        // Rubric items: `present`, `numbered_title` vs blank fallback, `rubric_item_groups` & override.
        assert_eq!(detail.rubric_items.len(), 3);
        assert_eq!(
            detail.rubric_items[0].question_title.as_deref(),
            Some("1.1 DFA Construction")
        );
        assert_eq!(
            detail.rubric_items[0].group_name.as_deref(),
            Some("Transition Table")
        );
        assert!(detail.rubric_items[0].applied);
        assert_eq!(detail.rubric_items[0].weight, -2.5);

        assert_eq!(
            detail.rubric_items[1].group_name.as_deref(),
            Some("Inline Override Group")
        );
        assert!(!detail.rubric_items[1].applied);

        assert_eq!(
            detail.rubric_items[2].question_title.as_deref(),
            Some("2. Pumping Lemma")
        );
        assert_eq!(
            detail.rubric_items[2].group_name.as_deref(),
            Some("Proof Rigor")
        );
        assert!(detail.rubric_items[2].applied);

        // Grader comments: evaluation inherited Q2 despite id==10, deduplicated annotations,
        // no double `[Page` prefix, empty/null skipped, and object `comments`/`content` keys.
        assert_eq!(detail.grader_comments.len(), 6);
        assert!(detail.grader_comments.iter().any(|c| {
            c.question_title.as_deref() == Some("2. Pumping Lemma")
                && c.body == "Evaluation comment must stay on Q2 despite id==10 collision."
        }));
        assert!(detail.grader_comments.iter().any(|c| {
            c.question_title.as_deref() == Some("2. Pumping Lemma")
                && c.body == "[Page 2] Clarify choice of string s = 0^p 1^p."
        }));
        assert!(detail.grader_comments.iter().any(|c| {
            c.question_title.as_deref() == Some("2. Pumping Lemma")
                && c.body == "[Page 3] Already prefixed sticky note."
        }));
        assert!(detail.grader_comments.iter().any(|c| {
            c.question_title.as_deref() == Some("2. Pumping Lemma")
                && c.body == "General annotation without page number."
        }));
        assert!(detail.grader_comments.iter().any(|c| {
            c.question_title.as_deref() == Some("1.1 DFA Construction")
                && c.body == "Object comment via `comments` key."
        }));
        assert!(detail.grader_comments.iter().any(|c| {
            c.question_title.as_deref() == Some("1.1 DFA Construction")
                && c.body == "Object comment via `content` key."
        }));

        // Component hint alone classifies bare `AssignmentSubmissionViewer` as Pdf, while
        // `ProgrammingAssignmentSubmissionViewer` remains Programming.
        let bare_pdf_html =
            r#"<div data-react-class="AssignmentSubmissionViewer" data-react-props="{}"></div>"#;
        let bare_pdf = parse_submission_detail(
            bare_pdf_html,
            "1001",
            "2001",
            "3001",
            DEFAULT_GRADESCOPE_BASE_URL,
        );
        assert_eq!(bare_pdf.submission_type, GradescopeSubmissionKind::Pdf);

        let bare_prog_html = r#"<div data-react-class="ProgrammingAssignmentSubmissionViewer" data-react-props="{}"></div>"#;
        let bare_prog = parse_submission_detail(
            bare_prog_html,
            "1001",
            "2001",
            "3001",
            DEFAULT_GRADESCOPE_BASE_URL,
        );
        assert_eq!(
            bare_prog.submission_type,
            GradescopeSubmissionKind::Programming
        );
    }

    #[test]
    fn parses_live_course_dashboard_with_inactive_courses_nested_and_sibling() {
        let nested_html = r#"<!doctype html><html><body>
            <h1 class="pageHeading">Course Dashboard</h1>
            <div class="courseList">
                <div class="courseList--term">Spring 2026</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/810001">
                        <h3 class="courseBox--shortname">CS-4510-A</h3>
                        <div class="courseBox--name">Automata and Complexity</div>
                        <div class="courseBox--assignments">9 assignments</div>
                    </a>
                </div>
                <div class="courseList--inactiveCourses">
                    <h2 class="courseList--term">Fall 2019</h2>
                    <div class="courseList--coursesForTerm">
                        <a class="courseBox" href="/courses/119001">
                            <h3 class="courseBox--shortname">CS-2050</h3>
                            <div class="courseBox--name">Discrete Mathematics</div>
                        </a>
                    </div>
                    <h2 class="courseList--term">Fall 2018</h2>
                    <div class="courseList--coursesForTerm">
                        <a class="courseBox" href="/courses/118001">
                            <h3 class="courseBox--shortname">CS-1331</h3>
                            <div class="courseBox--name">Intro to OOP</div>
                        </a>
                    </div>
                </div>
            </div>
        </body></html>"#;

        let nested_courses = parse_student_courses_html(nested_html, DEFAULT_GRADESCOPE_BASE_URL);
        assert_eq!(nested_courses.len(), 3);
        assert_eq!(nested_courses[0].short_name, "CS-4510-A");
        assert_eq!(nested_courses[0].term.as_deref(), Some("Spring 2026"));
        assert_eq!(nested_courses[1].course_id, "119001");
        assert_eq!(nested_courses[1].term.as_deref(), Some("Fall 2019"));
        assert_eq!(nested_courses[2].course_id, "118001");
        assert_eq!(nested_courses[2].term.as_deref(), Some("Fall 2018"));

        // Sibling `.courseList--inactiveCourses` layout also parses cleanly.
        let sibling_html = r#"<!doctype html><html><body>
            <h1 class="pageHeading">Course Dashboard</h1>
            <div class="courseList">
                <div class="courseList--term">Spring 2026</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/810001">
                        <h3 class="courseBox--shortname">CS-4510-A</h3>
                        <div class="courseBox--name">Automata and Complexity</div>
                    </a>
                </div>
            </div>
            <div class="courseList--inactiveCourses">
                <div class="courseList--term">Fall 2019</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/119001">
                        <h3 class="courseBox--shortname">CS-2050</h3>
                        <div class="courseBox--name">Discrete Mathematics</div>
                    </a>
                </div>
                <div class="courseList--term">Fall 2018</div>
                <div class="courseList--coursesForTerm">
                    <a class="courseBox" href="/courses/118001">
                        <h3 class="courseBox--shortname">CS-1331</h3>
                        <div class="courseBox--name">Intro to OOP</div>
                    </a>
                </div>
            </div>
        </body></html>"#;

        let sibling_courses = parse_student_courses_html(sibling_html, DEFAULT_GRADESCOPE_BASE_URL);
        assert_eq!(sibling_courses.len(), 3);
        assert_eq!(sibling_courses[1].term.as_deref(), Some("Fall 2019"));
        assert_eq!(sibling_courses[2].term.as_deref(), Some("Fall 2018"));
    }

    #[test]
    fn gradescope_external_download_url_blocks_ssrf_targets() {
        let cookies = vec![
            StoredCookie {
                name: GRADESCOPE_SESSION_COOKIE_NAME.into(),
                value: "sess-123".into(),
                domain: Some("www.gradescope.com".into()),
                path: Some("/".into()),
                secure: true,
                http_only: true,
                expires_at: None,
            },
            StoredCookie {
                name: GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME.into(),
                value: "tok-456".into(),
                domain: Some("www.gradescope.com".into()),
                path: Some("/".into()),
                secure: true,
                http_only: true,
                expires_at: None,
            },
        ];
        let prod_cred = StoredCredential::SessionCookies {
            base_url: DEFAULT_GRADESCOPE_BASE_URL.into(),
            cookies: cookies.clone(),
        };
        let prod_client = GradescopeClient::new(prod_cred).unwrap();

        assert!(prod_client
            .validate_external_download_url(
                &Url::parse("https://gradescope-uploads.s3.amazonaws.com/graded.pdf").unwrap()
            )
            .is_ok());

        for blocked in [
            "https://127.0.0.1/secret",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/internal",
            "https://metadata.google.internal/",
            "http://gradescope-uploads.s3.amazonaws.com/graded.pdf",
        ] {
            assert!(
                prod_client
                    .validate_external_download_url(&Url::parse(blocked).unwrap())
                    .is_err(),
                "expected Gradescope SSRF rejection for {blocked}"
            );
        }

        let test_cred = StoredCredential::SessionCookies {
            base_url: "http://127.0.0.1:4200".into(),
            cookies,
        };
        let test_client = GradescopeClient::with_config(
            test_cred,
            GradescopeClientConfig {
                allow_localhost_http: true,
                ..GradescopeClientConfig::default()
            },
        )
        .unwrap();
        assert!(test_client
            .validate_external_download_url(&Url::parse("http://127.0.0.1:4201/s3/f.pdf").unwrap())
            .is_ok());
        assert!(test_client
            .validate_external_download_url(
                &Url::parse("https://169.254.169.254/latest/meta-data/").unwrap()
            )
            .is_err());
    }
}
