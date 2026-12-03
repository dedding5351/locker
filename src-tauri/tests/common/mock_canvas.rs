#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use axum::extract::{Path, Query, Request, State};
use axum::http::header::{
    AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, ETAG, IF_NONE_MATCH, LINK, LOCATION,
    RETRY_AFTER,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use locker_lib::auth::{StoredCookie, StoredCredential};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// Controls how the Mock Canvas server signals an expired or missing session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpiryMode {
    Unauthorized401,
    SsoRedirect302,
    HtmlLoginPage200,
}

/// Controls which HTTP status the Mock Canvas server uses during a simulated rate-limit burst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitMode {
    TooManyRequests429,
    ForbiddenRateLimit403,
}

/// Controls how the Mock External Web server gates `/journal/locked`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockedJournalMode {
    Forbidden403,
    LoginRedirect302,
}

#[derive(Debug, Clone)]
pub struct MockCanvasConfig {
    pub valid_session_cookie: String,
    pub valid_pat: String,
    pub expire_after_n_requests: Option<usize>,
    pub expiry_mode: ExpiryMode,
    pub rate_limit_burst_count: usize,
    pub rate_limit_mode: RateLimitMode,
    pub rate_limit_remaining: f64,
    pub courses_page_size: usize,
    pub files_page_size: usize,
    pub locked_journal_mode: LockedJournalMode,
    pub pages_list_forbidden_courses: Vec<i64>,
    pub include_course_site_toc_and_iframe: bool,
    pub include_cs4510_course: bool,
    pub enable_etags: bool,
    pub include_auto_sync_test_courses: bool,
}

impl Default for MockCanvasConfig {
    fn default() -> Self {
        Self {
            valid_session_cookie: "valid_session".to_string(),
            valid_pat: "valid_pat".to_string(),
            expire_after_n_requests: None,
            expiry_mode: ExpiryMode::Unauthorized401,
            rate_limit_burst_count: 0,
            rate_limit_mode: RateLimitMode::TooManyRequests429,
            rate_limit_remaining: 640.5,
            courses_page_size: 2,
            files_page_size: 2,
            locked_journal_mode: LockedJournalMode::Forbidden403,
            pages_list_forbidden_courses: Vec::new(),
            include_course_site_toc_and_iframe: false,
            include_cs4510_course: false,
            enable_etags: false,
            include_auto_sync_test_courses: false,
        }
    }
}

#[derive(Debug)]
struct DynamicRuntimeState {
    valid_session_cookie: String,
    valid_pat: String,
    expire_after_n_requests: Option<usize>,
    expiry_mode: ExpiryMode,
    force_expired: bool,
    rate_limit_mode: RateLimitMode,
    rate_limit_remaining: f64,
    locked_journal_mode: LockedJournalMode,
}

#[derive(Debug)]
pub struct MockCanvasState {
    pub canvas_base_url: String,
    pub s3_base_url: String,
    pub external_base_url: String,
    pub courses_page_size: usize,
    pub files_page_size: usize,
    pub pages_list_forbidden_courses: Vec<i64>,
    pub include_course_site_toc_and_iframe: bool,
    pub include_cs4510_course: bool,
    pub enable_etags: bool,
    pub include_auto_sync_test_courses: bool,
    runtime: RwLock<DynamicRuntimeState>,
    remaining_rate_limit_bursts: AtomicUsize,
    canvas_requests: AtomicUsize,
    authenticated_canvas_requests: AtomicUsize,
    s3_requests: AtomicUsize,
    external_requests: AtomicUsize,
    not_modified_304_responses: AtomicUsize,
    discussion_view_requests: AtomicUsize,
    s3_credential_leak_detected: AtomicBool,
    forbidden_read_status_detected: AtomicBool,
    forbidden_write_method_detected: AtomicBool,
    seen_submission_history_include: AtomicBool,
    slides_pdf: Vec<u8>,
    week4_notes_pdf: Vec<u8>,
    ref_sheet_pdf: Vec<u8>,
    linear_algebra_pdf: Vec<u8>,
    hidden_file_9001_pdf: Vec<u8>,
    hidden_file_9002_pdf: Vec<u8>,
    submission_report_pdf: Vec<u8>,
    comment_feedback_pdf: Vec<u8>,
    announcement_att_pdf: Vec<u8>,
    reply_att_pdf: Vec<u8>,
    external_attention_pdf: Vec<u8>,
    cache_notes_pdf: Vec<u8>,
    course_site_l94_pdf: Vec<u8>,
    course_site_hw2_pdf: Vec<u8>,
    course_site_out_of_prefix_pdf: Vec<u8>,
    cache_diagram_png: Vec<u8>,
}

/// Reusable 3-server local test harness (Mock Canvas + Mock S3 + Mock External Web) running on
/// ephemeral `127.0.0.1:0` ports covering end-to-end sync, harvester, auth, and edge-case scenarios.
pub struct MockCanvasHarness {
    pub canvas_base_url: String,
    pub s3_base_url: String,
    pub external_base_url: String,
    pub state: Arc<MockCanvasState>,
    handles: Vec<JoinHandle<()>>,
}

impl Drop for MockCanvasHarness {
    fn drop(&mut self) {
        for handle in &self.handles {
            handle.abort();
        }
    }
}

impl MockCanvasHarness {
    pub async fn start_default() -> Self {
        Self::start(MockCanvasConfig::default()).await
    }

    pub async fn start(config: MockCanvasConfig) -> Self {
        let canvas_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock canvas port");
        let s3_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock s3 port");
        let external_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock external web port");

        let canvas_base_url = format!(
            "http://{}",
            canvas_listener.local_addr().expect("canvas local addr")
        );
        let s3_base_url = format!(
            "http://{}",
            s3_listener.local_addr().expect("s3 local addr")
        );
        let external_base_url = format!(
            "http://{}",
            external_listener.local_addr().expect("external local addr")
        );

        let state = Arc::new(MockCanvasState {
            canvas_base_url: canvas_base_url.clone(),
            s3_base_url: s3_base_url.clone(),
            external_base_url: external_base_url.clone(),
            courses_page_size: config.courses_page_size.max(1),
            files_page_size: config.files_page_size.max(1),
            pages_list_forbidden_courses: config.pages_list_forbidden_courses,
            include_course_site_toc_and_iframe: config.include_course_site_toc_and_iframe,
            include_cs4510_course: config.include_cs4510_course,
            enable_etags: config.enable_etags,
            include_auto_sync_test_courses: config.include_auto_sync_test_courses,
            runtime: RwLock::new(DynamicRuntimeState {
                valid_session_cookie: config.valid_session_cookie,
                valid_pat: config.valid_pat,
                expire_after_n_requests: config.expire_after_n_requests,
                expiry_mode: config.expiry_mode,
                force_expired: false,
                rate_limit_mode: config.rate_limit_mode,
                rate_limit_remaining: config.rate_limit_remaining,
                locked_journal_mode: config.locked_journal_mode,
            }),
            remaining_rate_limit_bursts: AtomicUsize::new(config.rate_limit_burst_count),
            canvas_requests: AtomicUsize::new(0),
            authenticated_canvas_requests: AtomicUsize::new(0),
            s3_requests: AtomicUsize::new(0),
            external_requests: AtomicUsize::new(0),
            not_modified_304_responses: AtomicUsize::new(0),
            discussion_view_requests: AtomicUsize::new(0),
            s3_credential_leak_detected: AtomicBool::new(false),
            forbidden_read_status_detected: AtomicBool::new(false),
            forbidden_write_method_detected: AtomicBool::new(false),
            seen_submission_history_include: AtomicBool::new(false),
            slides_pdf: generate_searchable_pdf(
                "CS 101 Lecture 01 Slides",
                &[
                    "Systems Architecture and Virtual Memory Layout",
                    "Page tables translate virtual addresses to physical frames.",
                ],
            ),
            week4_notes_pdf: generate_searchable_pdf(
                "CS 101 Week 4 Notes",
                &[
                    "Cache lines, spatial locality, and temporal locality.",
                    "Hardware prefetchers accelerate sequential memory traversal.",
                ],
            ),
            ref_sheet_pdf: generate_searchable_pdf(
                "CS 101 Reference Sheet",
                &["x86-64 calling conventions and POSIX syscall numbers."],
            ),
            linear_algebra_pdf: generate_searchable_pdf(
                "MATH 240 Linear Algebra Cheat Sheet",
                &["Eigenvalues, singular value decomposition, and orthogonal projections."],
            ),
            hidden_file_9001_pdf: generate_searchable_pdf(
                "Gettier Problem (1963)",
                &["Is Justified True Belief Knowledge? Classic epistemology counterexamples."],
            ),
            hidden_file_9002_pdf: generate_searchable_pdf(
                "Descartes Meditations",
                &["Meditations on First Philosophy: Method of Doubt and Cogito."],
            ),
            submission_report_pdf: generate_searchable_pdf(
                "HW 01 Allocator Benchmark Report",
                &[
                    "Segregated free list with boundary-tag coalescing.",
                    "Measured throughput and internal fragmentation benchmark results.",
                ],
            ),
            comment_feedback_pdf: generate_searchable_pdf(
                "TA Annotated Allocator Grading Notes",
                &[
                    "Check 16-byte alignment padding inside coalesce helper.",
                    "Excellent Valgrind leak summary and heap trace coverage.",
                ],
            ),
            announcement_att_pdf: generate_searchable_pdf(
                "CS 101 Office Hours Map",
                &["Gates Hall Room 202 basement corridor floorplan and TA desk hours."],
            ),
            reply_att_pdf: generate_searchable_pdf(
                "FUSE Benchmark Tips",
                &["Measure getattr and readdir latency percentiles under concurrent load."],
            ),
            external_attention_pdf: generate_searchable_pdf(
                "Attention Is All You Need",
                &[
                    "Transformer architecture based solely on attention mechanisms.",
                    "We compute scaled dot-product attention across multi-head projections.",
                ],
            ),
            cache_notes_pdf: generate_searchable_pdf(
                "Cache Line Stride Notes",
                &["Hardware stride prefetchers detect constant offset traversal patterns."],
            ),
            course_site_l94_pdf: generate_searchable_pdf(
                "Lecture 94 Scribed Notes",
                &["Pumping lemma proof for non-regular automata languages."],
            ),
            course_site_hw2_pdf: generate_searchable_pdf(
                "Homework 2 Reductions",
                &["Polynomial reduction from 3SAT to Hamiltonian cycle decision problem."],
            ),
            course_site_out_of_prefix_pdf: generate_searchable_pdf(
                "Out of Prefix Document",
                &["Unrelated sibling directory document that must never be downloaded."],
            ),
            cache_diagram_png: minimal_valid_png(),
        });

        let canvas_app = build_canvas_router(Arc::clone(&state));
        let s3_app = build_s3_router(Arc::clone(&state));
        let external_app = build_external_router(Arc::clone(&state));

        let h1 = tokio::spawn(async move {
            let _ = axum::serve(canvas_listener, canvas_app).await;
        });
        let h2 = tokio::spawn(async move {
            let _ = axum::serve(s3_listener, s3_app).await;
        });
        let h3 = tokio::spawn(async move {
            let _ = axum::serve(external_listener, external_app).await;
        });

        Self {
            canvas_base_url,
            s3_base_url,
            external_base_url,
            state,
            handles: vec![h1, h2, h3],
        }
    }

    /// Replaces the valid Canvas session cookie token and clears any active expiry trigger
    /// so paused syncs can resume cleanly.
    pub fn refresh_session_token(&self, new_token: impl Into<String>) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.valid_session_cookie = new_token.into();
        rt.force_expired = false;
        rt.expire_after_n_requests = None;
    }

    pub fn expire_session_now(&self) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.force_expired = true;
    }

    pub fn set_expiry_mode(&self, mode: ExpiryMode) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.expiry_mode = mode;
    }

    pub fn set_rate_limit_burst(&self, count: usize, mode: RateLimitMode) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.rate_limit_mode = mode;
        self.state
            .remaining_rate_limit_bursts
            .store(count, Ordering::SeqCst);
    }

    pub fn set_rate_limit_remaining(&self, remaining: f64) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.rate_limit_remaining = remaining;
    }

    pub fn s3_credential_leak_detected(&self) -> bool {
        self.state
            .s3_credential_leak_detected
            .load(Ordering::SeqCst)
    }

    pub fn forbidden_read_status_detected(&self) -> bool {
        self.state
            .forbidden_read_status_detected
            .load(Ordering::SeqCst)
    }

    pub fn forbidden_write_method_detected(&self) -> bool {
        self.state
            .forbidden_write_method_detected
            .load(Ordering::SeqCst)
    }

    pub fn seen_submission_history_include(&self) -> bool {
        self.state
            .seen_submission_history_include
            .load(Ordering::SeqCst)
    }

    pub fn s3_request_count(&self) -> usize {
        self.state.s3_requests.load(Ordering::SeqCst)
    }

    pub fn canvas_request_count(&self) -> usize {
        self.state.canvas_requests.load(Ordering::SeqCst)
    }

    pub fn external_request_count(&self) -> usize {
        self.state.external_requests.load(Ordering::SeqCst)
    }

    pub fn not_modified_304_count(&self) -> usize {
        self.state.not_modified_304_responses.load(Ordering::SeqCst)
    }

    pub fn discussion_view_request_count(&self) -> usize {
        self.state.discussion_view_requests.load(Ordering::SeqCst)
    }

    /// Builds a `StoredCredential::SessionCookies` matching the harness's current session token.
    pub fn cookie_credential(&self) -> StoredCredential {
        let token = self
            .state
            .runtime
            .read()
            .expect("runtime read lock")
            .valid_session_cookie
            .clone();
        self.cookie_credential_with_token(token)
    }

    pub fn cookie_credential_with_token(&self, token: impl Into<String>) -> StoredCredential {
        StoredCredential::SessionCookies {
            base_url: self.canvas_base_url.clone(),
            cookies: vec![StoredCookie {
                name: "canvas_session".to_string(),
                value: token.into(),
                domain: Some("127.0.0.1".to_string()),
                path: Some("/".to_string()),
                secure: false,
                http_only: true,
                expires_at: None,
            }],
        }
    }

    /// Builds a `StoredCredential::PersonalAccessToken` matching the harness's configured PAT.
    pub fn pat_credential(&self) -> StoredCredential {
        let token = self
            .state
            .runtime
            .read()
            .expect("runtime read lock")
            .valid_pat
            .clone();
        StoredCredential::PersonalAccessToken {
            base_url: self.canvas_base_url.clone(),
            token,
        }
    }
}

// ============================================================================
// PDF & PNG Generators
// ============================================================================

/// Generates a real, standards-compliant PDF document containing searchable WinAnsi text
/// readable by `lopdf`, `pdf-extract`, and `pdf.js`.
pub fn generate_searchable_pdf(title: &str, body_lines: &[&str]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });

    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });

    let mut operations = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 14.into()]),
        Operation::new("Td", vec![50.into(), 730.into()]),
        Operation::new("Tj", vec![Object::string_literal(title)]),
        Operation::new("Tf", vec!["F1".into(), 11.into()]),
    ];

    for line in body_lines {
        operations.push(Operation::new("Td", vec![0.into(), (-20).into()]));
        operations.push(Operation::new("Tj", vec![Object::string_literal(*line)]));
    }
    operations.push(Operation::new("ET", vec![]));

    let content = Content { operations };
    let encoded_stream = content.encode().expect("encode pdf content stream");
    let content_id = doc.add_object(Stream::new(dictionary! {}, encoded_stream));

    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => resources_id,
        "Contents" => content_id,
    });

    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut out = Vec::new();
    doc.save_to(&mut out).expect("serialize generated pdf");
    out
}

/// Returns a valid 1x1 RGB PNG image (69 bytes with verified CRC32 checksums and zlib stream).
pub fn minimal_valid_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG signature
        0x00, 0x00, 0x00, 0x0D, // IHDR length (13)
        0x49, 0x48, 0x44, 0x52, // "IHDR"
        0x00, 0x00, 0x00, 0x01, // width = 1
        0x00, 0x00, 0x00, 0x01, // height = 1
        0x08, 0x02, 0x00, 0x00, 0x00, // 8-bit RGB
        0x90, 0x77, 0x53, 0xDE, // IHDR CRC
        0x00, 0x00, 0x00, 0x0C, // IDAT length (12)
        0x49, 0x44, 0x41, 0x54, // "IDAT"
        0x78, 0x9C, 0x63, 0xB0, 0x6E, 0xFA, 0x06, 0x00, 0x02, 0xAF, 0x01, 0xB4, // zlib stream
        0xB7, 0x4F, 0xAD, 0x79, // IDAT CRC
        0x00, 0x00, 0x00, 0x00, // IEND length (0)
        0x49, 0x45, 0x4E, 0x44, // "IEND"
        0xAE, 0x42, 0x60, 0x82, // IEND CRC
    ]
}

// ============================================================================
// Mock Canvas Server
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthKind {
    Cookie,
    Pat,
}

async fn canvas_readonly_guard(
    State(state): State<Arc<MockCanvasState>>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        state
            .forbidden_write_method_detected
            .store(true, Ordering::SeqCst);
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY VIOLATION: non-read-only HTTP method sent to Canvas",
        )
            .into_response();
    }
    if let Some(query) = req.uri().query() {
        if query.contains("read_status") {
            state
                .forbidden_read_status_detected
                .store(true, Ordering::SeqCst);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "SECURITY VIOLATION: include[]=read_status has write side effects in Canvas",
            )
                .into_response();
        }
        if query.contains("submission_history") {
            state
                .seen_submission_history_include
                .store(true, Ordering::SeqCst);
        }
    }
    next.run(req).await
}

fn build_canvas_router(state: Arc<MockCanvasState>) -> Router {
    let guard_state = Arc::clone(&state);
    Router::new()
        .route("/api/v1/users/self", get(canvas_users_self))
        .route("/api/v1/courses", get(canvas_list_courses))
        .route("/api/v1/courses/{course_id}", get(canvas_get_course))
        .route("/api/v1/courses/{course_id}/tabs", get(canvas_list_tabs))
        .route(
            "/api/v1/courses/{course_id}/external_tools/visible_course_nav_tools",
            get(canvas_list_visible_course_nav_tools),
        )
        .route(
            "/api/v1/courses/{course_id}/assignment_groups",
            get(canvas_list_assignment_groups),
        )
        .route(
            "/api/v1/courses/{course_id}/modules",
            get(canvas_list_modules),
        )
        .route(
            "/api/v1/courses/{course_id}/modules/{module_id}/items",
            get(canvas_list_module_items),
        )
        .route("/api/v1/courses/{course_id}/pages", get(canvas_list_pages))
        .route(
            "/api/v1/courses/{course_id}/front_page",
            get(canvas_get_front_page),
        )
        .route(
            "/api/v1/courses/{course_id}/pages/{slug}",
            get(canvas_get_page),
        )
        .route(
            "/api/v1/courses/{course_id}/folders",
            get(canvas_list_folders),
        )
        .route("/api/v1/courses/{course_id}/files", get(canvas_list_files))
        .route("/api/v1/files/{file_id}", get(canvas_get_file))
        .route(
            "/api/v1/courses/{course_id}/assignments",
            get(canvas_list_assignments),
        )
        .route(
            "/api/v1/courses/{course_id}/assignments/{assignment_id}/submissions/self",
            get(canvas_get_self_submission),
        )
        .route("/api/v1/announcements", get(canvas_list_announcements))
        .route(
            "/api/v1/courses/{course_id}/discussion_topics",
            get(canvas_list_discussion_topics),
        )
        .route(
            "/api/v1/courses/{course_id}/discussion_topics/{topic_id}/view",
            get(canvas_get_discussion_view),
        )
        .route(
            "/api/v1/courses/{course_id}/quizzes",
            get(canvas_list_quizzes),
        )
        .route(
            "/api/v1/courses/{course_id}/quizzes/{quiz_id}/submissions",
            get(canvas_list_quiz_submissions),
        )
        .route(
            "/api/v1/quiz_submissions/{quiz_submission_id}/questions",
            get(canvas_list_quiz_submission_questions),
        )
        .route(
            "/courses/{course_id}/files/{file_id}/download",
            get(canvas_download_course_file),
        )
        .route(
            "/files/{file_id}/download",
            get(canvas_download_direct_file),
        )
        .route(
            "/courses/{course_id}/submissions/attachments/{attachment_id}/download",
            get(canvas_download_submission_attachment),
        )
        .route("/login/saml", get(canvas_login_page))
        .layer(middleware::from_fn_with_state(
            guard_state,
            canvas_readonly_guard,
        ))
        .with_state(state)
}

fn check_canvas_auth_and_limits(
    state: &MockCanvasState,
    headers: &HeaderMap,
) -> Result<(AuthKind, f64), Box<Response>> {
    state.canvas_requests.fetch_add(1, Ordering::SeqCst);

    let rt = state.runtime.read().expect("runtime read lock");
    let expected_cookie = rt.valid_session_cookie.clone();
    let expected_pat = rt.valid_pat.clone();
    let expiry_mode = rt.expiry_mode;
    let expire_after = rt.expire_after_n_requests;
    let force_expired = rt.force_expired;
    let rate_limit_mode = rt.rate_limit_mode;
    let remaining = rt.rate_limit_remaining;
    drop(rt);

    let auth_kind = detect_auth_kind(headers, &expected_cookie, &expected_pat);

    let expired_by_counter = if let Some(limit) = expire_after {
        state.authenticated_canvas_requests.load(Ordering::SeqCst) >= limit
    } else {
        false
    };

    if auth_kind.is_none() || force_expired || expired_by_counter {
        return Err(Box::new(build_expiry_response(expiry_mode, remaining)));
    }

    // Simulate transient rate-limit burst if configured.
    if decrement_if_nonzero(&state.remaining_rate_limit_bursts) {
        return Err(Box::new(build_rate_limit_response(
            rate_limit_mode,
            remaining,
        )));
    }

    state
        .authenticated_canvas_requests
        .fetch_add(1, Ordering::SeqCst);
    Ok((auth_kind.unwrap(), remaining))
}

fn decrement_if_nonzero(counter: &AtomicUsize) -> bool {
    let mut curr = counter.load(Ordering::SeqCst);
    loop {
        if curr == 0 {
            return false;
        }
        match counter.compare_exchange_weak(curr, curr - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(next) => curr = next,
        }
    }
}

fn detect_auth_kind(
    headers: &HeaderMap,
    expected_cookie: &str,
    expected_pat: &str,
) -> Option<AuthKind> {
    if let Some(auth_val) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(bearer) = auth_val.strip_prefix("Bearer ") {
            if bearer.trim() == expected_pat {
                return Some(AuthKind::Pat);
            }
        }
    }
    if let Some(cookie_val) = headers.get(COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_val.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k.trim() == "canvas_session" && v.trim() == expected_cookie {
                    return Some(AuthKind::Cookie);
                }
            }
        }
    }
    None
}

fn build_expiry_response(mode: ExpiryMode, remaining: f64) -> Response {
    let mut resp = match mode {
        ExpiryMode::Unauthorized401 => (
            StatusCode::UNAUTHORIZED,
            [(CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"errors":[{"message":"Invalid access token."}]}"#,
        )
            .into_response(),
        ExpiryMode::SsoRedirect302 => (
            StatusCode::FOUND,
            [(LOCATION, "/login/saml")],
            "Redirecting to university SSO",
        )
            .into_response(),
        ExpiryMode::HtmlLoginPage200 => (
            StatusCode::OK,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            "<!doctype html><html><head><title>University SSO Login</title></head><body><form action=\"/login/saml\">Please sign in</form></body></html>",
        )
            .into_response(),
    };
    attach_rate_limit_header(&mut resp, remaining);
    resp
}

fn build_rate_limit_response(mode: RateLimitMode, remaining: f64) -> Response {
    let mut resp = match mode {
        RateLimitMode::TooManyRequests429 => (
            StatusCode::TOO_MANY_REQUESTS,
            [(RETRY_AFTER, "0"), (CONTENT_TYPE, "application/json")],
            r#"{"errors":[{"message":"Rate Limit Exceeded"}]}"#,
        )
            .into_response(),
        RateLimitMode::ForbiddenRateLimit403 => (
            StatusCode::FORBIDDEN,
            [(CONTENT_TYPE, "text/plain; charset=utf-8")],
            "403 Forbidden (Rate Limit Exceeded)",
        )
            .into_response(),
    };
    attach_rate_limit_header(&mut resp, remaining);
    resp
}

fn canvas_json_response(
    auth_kind: AuthKind,
    remaining: f64,
    payload: &Value,
    link_header: Option<String>,
) -> Response {
    let serialized = serde_json::to_string(payload).expect("serialize mock json");
    let body = match auth_kind {
        AuthKind::Cookie => format!("while(1);{serialized}"),
        AuthKind::Pat => serialized,
    };

    let mut resp = (
        StatusCode::OK,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        body,
    )
        .into_response();
    attach_rate_limit_header(&mut resp, remaining);
    if let Some(link) = link_header {
        if let Ok(hv) = HeaderValue::from_str(&link) {
            resp.headers_mut().insert(LINK, hv);
        }
    }
    resp
}

fn canvas_conditional_json_response(
    state: &MockCanvasState,
    headers: &HeaderMap,
    auth_kind: AuthKind,
    remaining: f64,
    etag_tag: &str,
    payload: &Value,
    link_header: Option<String>,
) -> Response {
    if state.enable_etags {
        let etag = format!("\"mock-{etag_tag}\"");
        if headers
            .get(IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == etag)
        {
            state
                .not_modified_304_responses
                .fetch_add(1, Ordering::SeqCst);
            let mut resp = StatusCode::NOT_MODIFIED.into_response();
            attach_rate_limit_header(&mut resp, remaining);
            if let Ok(hv) = HeaderValue::from_str(&etag) {
                resp.headers_mut().insert(ETAG, hv);
            }
            return resp;
        }
        let mut resp = canvas_json_response(auth_kind, remaining, payload, link_header);
        if let Ok(hv) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(ETAG, hv);
        }
        return resp;
    }
    canvas_json_response(auth_kind, remaining, payload, link_header)
}

fn attach_rate_limit_header(resp: &mut Response, remaining: f64) {
    if let Ok(hv) = HeaderValue::from_str(&format!("{remaining:.2}")) {
        resp.headers_mut().insert("x-rate-limit-remaining", hv);
    }
}

fn paginate_slice<T: Clone>(
    items: &[T],
    page: usize,
    page_size: usize,
    base_url: &str,
    path: &str,
) -> (Vec<T>, Option<String>) {
    let page = page.max(1);
    let total_pages = items.len().div_ceil(page_size).max(1);
    let start = (page - 1) * page_size;
    let slice = if start < items.len() {
        items[start..(start + page_size).min(items.len())].to_vec()
    } else {
        Vec::new()
    };

    let mut links = vec![format!(
        "<{base_url}{path}?page={page}&per_page={page_size}>; rel=\"current\""
    )];
    if page < total_pages {
        links.push(format!(
            "<{base_url}{path}?page={}&per_page={page_size}>; rel=\"next\"",
            page + 1
        ));
    }
    links.push(format!(
        "<{base_url}{path}?page={total_pages}&per_page={page_size}>; rel=\"last\""
    ));

    (slice, Some(links.join(", ")))
}

async fn canvas_login_page() -> Response {
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        "<html><body><h1>Mock SAML SSO Login</h1></body></html>",
    )
        .into_response()
}

async fn canvas_users_self(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let payload = json!({
        "id": 42,
        "name": "Ada Lovelace",
        "short_name": "Ada",
        "sortable_name": "Lovelace, Ada",
        "login_id": "alovelace",
        "primary_email": "ada@university.edu",
        "avatar_url": format!("{}/images/avatars/ada.png", state.canvas_base_url)
    });
    canvas_json_response(auth_kind, remaining, &payload, None)
}

fn fixture_courses(state: &MockCanvasState) -> Vec<Value> {
    let mut courses = vec![
        json!({
            "id": 101,
            "name": "Intro to Systems",
            "course_code": "CS 101",
            "workflow_state": "available",
            "enrollment_term_id": 20251,
            "start_at": "2025-09-02T00:00:00Z",
            "end_at": "2025-12-18T00:00:00Z",
            "term": {
                "id": 20251,
                "name": "2025 Fall",
                "start_at": "2025-09-01T00:00:00Z",
                "end_at": "2025-12-20T00:00:00Z"
            },
            "teachers": [
                { "id": 10, "display_name": "Prof. Grace Hopper" }
            ],
            "enrollments": [
                { "type": "student", "enrollment_state": "active", "computed_current_score": 95.5, "computed_current_grade": "A" }
            ],
            "syllabus_body": format!(
                "<h2>CS 101 Syllabus</h2><p>Welcome to Intro to Systems. Download the <a href=\"{}/courses/101/files/5003\">Reference Sheet</a> before Lab 1.</p>",
                state.canvas_base_url
            )
        }),
        json!({
            "id": 204,
            "name": "Epistemology & Mind",
            "course_code": "PHIL 204",
            "workflow_state": "available",
            "enrollment_term_id": 20251,
            "start_at": "2025-09-02T00:00:00Z",
            "end_at": "2025-12-18T00:00:00Z",
            "term": {
                "id": 20251,
                "name": "2025 Fall",
                "start_at": "2025-09-01T00:00:00Z",
                "end_at": "2025-12-20T00:00:00Z"
            },
            "teachers": [
                { "id": 11, "display_name": "Prof. Hannah Arendt" }
            ],
            "enrollments": [
                { "type": "student", "enrollment_state": "active", "computed_current_score": 92.0, "computed_current_grade": "A-" }
            ],
            "syllabus_body": "<h2>PHIL 204 Syllabus</h2><p>Readings are linked directly in Modules and Pages (the Files tab is disabled for this seminar).</p>"
        }),
        json!({
            "id": 240,
            "name": "Linear Algebra",
            "course_code": "MATH 240",
            "workflow_state": "completed",
            "enrollment_term_id": 20250,
            "start_at": "2025-01-15T00:00:00Z",
            "end_at": "2025-05-10T00:00:00Z",
            "term": {
                "id": 20250,
                "name": "2025 Spring",
                "start_at": "2025-01-10T00:00:00Z",
                "end_at": "2025-05-15T00:00:00Z"
            },
            "teachers": [
                { "id": 12, "display_name": "Prof. Emmy Noether" }
            ],
            "enrollments": [
                { "type": "student", "enrollment_state": "completed", "computed_final_score": 97.0, "computed_final_grade": "A" }
            ],
            "syllabus_body": if state.include_course_site_toc_and_iframe {
                format!(
                    "<h2>MATH 240 Syllabus</h2><p>Vector spaces, linear transformations, eigenvalues, and inner product spaces. Full lecture notes live on the <a href=\"{ext}/2019CS4510/toc.html\">External Course Notes TOC</a>.</p><iframe src=\"{canvas}/courses/240/external_tools/retrieve?display=borderless&amp;url=https%3A%2F%2Fcdn.kaltura.com%2Fembed%2Flecture-1\" title=\"Kaltura Lecture Recording\"></iframe><iframe src=\"https://piazza.com/class/math240\" title=\"Piazza Q&amp;A\"></iframe>",
                    ext = state.external_base_url,
                    canvas = state.canvas_base_url
                )
            } else {
                "<h2>MATH 240 Syllabus</h2><p>Vector spaces, linear transformations, eigenvalues, and inner product spaces.</p>".to_string()
            }
        }),
    ];

    if state.include_cs4510_course {
        courses.push(json!({
            "id": 4510,
            "name": "Automata and Complexity",
            "course_code": "CS-4510-A",
            "workflow_state": "available",
            "enrollment_term_id": 20251,
            "start_at": "2025-09-02T00:00:00Z",
            "end_at": "2025-12-18T00:00:00Z",
            "term": {
                "id": 20251,
                "name": "2025 Fall",
                "start_at": "2025-09-01T00:00:00Z",
                "end_at": "2025-12-20T00:00:00Z"
            },
            "teachers": [
                { "id": 15, "display_name": "Prof. Alan Turing" }
            ],
            "enrollments": [
                { "type": "student", "enrollment_state": "active", "computed_current_score": 94.0, "computed_current_grade": "A" }
            ],
            "syllabus_body": "<h2>CS 4510 Syllabus</h2><p>Finite automata, regular languages, context-free grammars, Turing machines, and NP-completeness. Homeworks are submitted on Gradescope.</p>"
        }));
    }

    if state.include_auto_sync_test_courses {
        let now = chrono::Utc::now();
        let active_start = (now - chrono::Duration::days(14)).to_rfc3339();
        let active_end = (now + chrono::Duration::days(60)).to_rfc3339();
        courses.push(json!({
            "id": 701,
            "name": "Operating Systems Studio",
            "course_code": "CS 320",
            "workflow_state": "available",
            "enrollment_term_id": 20269,
            "start_at": active_start,
            "end_at": active_end,
            "term": {
                "id": 20269,
                "name": "Current Term",
                "start_at": active_start,
                "end_at": active_end
            },
            "teachers": [
                { "id": 19, "display_name": "Prof. Barbara Liskov" }
            ],
            "enrollments": [
                { "type": "student", "enrollment_state": "active" }
            ],
            "syllabus_body": "<h2>CS 320 Syllabus</h2><p>Kernel scheduling, virtual memory, and crash consistency.</p>"
        }));
        courses.push(json!({
            "id": 702,
            "name": "World History Seminar",
            "course_code": "HIST 110",
            "workflow_state": "available",
            "enrollment_term_id": 20213,
            "start_at": null,
            "end_at": null,
            "term": {
                "id": 20213,
                "name": "Fall 2021",
                "start_at": null,
                "end_at": null
            },
            "teachers": [
                { "id": 20, "display_name": "Prof. Mary Beard" }
            ],
            "enrollments": [
                { "type": "student", "enrollment_state": "active" }
            ],
            "syllabus_body": "<h2>HIST 110 Syllabus</h2><p>Legacy sticky-active course from Fall 2021.</p>"
        }));
    }

    courses
}

async fn canvas_list_courses(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let page = params
        .get("page")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);
    let courses = fixture_courses(&state);
    let (slice, link) = paginate_slice(
        &courses,
        page,
        state.courses_page_size,
        &state.canvas_base_url,
        "/api/v1/courses",
    );
    canvas_json_response(auth_kind, remaining, &Value::Array(slice), link)
}

async fn canvas_get_course(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if let Some(course) = fixture_courses(&state)
        .into_iter()
        .find(|c| c["id"].as_i64() == Some(course_id))
    {
        canvas_json_response(auth_kind, remaining, &course, None)
    } else {
        (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"not found"}]}"#,
        )
            .into_response()
    }
}

fn fixture_modules(state: &MockCanvasState, course_id: i64) -> Vec<Value> {
    match course_id {
        101 => vec![
            json!({
                "id": 10101,
                "name": "01 - Foundations & Memory",
                "position": 1,
                "published": true,
                "items_count": 5,
                "items": [
                    {
                        "id": 101001,
                        "module_id": 10101,
                        "position": 1,
                        "title": "Core Readings",
                        "indent": 0,
                        "type": "SubHeader"
                    },
                    {
                        "id": 101002,
                        "module_id": 10101,
                        "position": 2,
                        "title": "Week 4 Readings",
                        "indent": 1,
                        "type": "Page",
                        "page_url": "week-4-readings",
                        "html_url": format!("{}/courses/101/pages/week-4-readings", state.canvas_base_url)
                    },
                    {
                        "id": 101003,
                        "module_id": 10101,
                        "position": 3,
                        "title": "Lecture 01 Slides.pdf",
                        "indent": 1,
                        "type": "File",
                        "content_id": 5001,
                        "html_url": format!("{}/courses/101/files/5001", state.canvas_base_url)
                    },
                    {
                        "id": 101004,
                        "module_id": 10101,
                        "position": 4,
                        "title": "HW 01 - Custom Memory Allocator",
                        "indent": 1,
                        "type": "Assignment",
                        "content_id": 1001
                    },
                    {
                        "id": 101005,
                        "module_id": 10101,
                        "position": 5,
                        "title": "Understanding the Memory Hierarchy",
                        "indent": 1,
                        "type": "ExternalUrl",
                        "external_url": format!("{}/articles/memory-hierarchy", state.external_base_url)
                    }
                ]
            }),
            json!({
                "id": 10102,
                "name": "02 - Concurrency & Projects",
                "position": 2,
                "published": true,
                "items_count": 5,
                "items": [
                    {
                        "id": 101006,
                        "module_id": 10102,
                        "position": 1,
                        "title": "Concurrency Notes",
                        "indent": 0,
                        "type": "Page",
                        "page_url": "concurrency-notes"
                    },
                    {
                        "id": 101007,
                        "module_id": 10102,
                        "position": 2,
                        "title": "Final Project Ideas",
                        "indent": 0,
                        "type": "Discussion",
                        "content_id": 3001
                    },
                    {
                        "id": 101008,
                        "module_id": 10102,
                        "position": 3,
                        "title": "Midterm 1 Review Quiz",
                        "indent": 0,
                        "type": "Quiz",
                        "content_id": 7001
                    },
                    {
                        "id": 101009,
                        "module_id": 10102,
                        "position": 4,
                        "title": "HBSP Case 1 - Grupo Coppel",
                        "indent": 1,
                        "type": "ExternalTool",
                        "external_url": "https://services.hbsp.harvard.edu/lti/links/content-launch",
                        "html_url": format!("{}/courses/101/modules/items/101009", state.canvas_base_url),
                        "url": format!("{}/api/v1/courses/101/external_tools/sessionless_launch?module_item_id=101009", state.canvas_base_url)
                    },
                    {
                        "id": 101010,
                        "module_id": 10102,
                        "position": 5,
                        "title": "HBSP Case 2 - Eataly",
                        "indent": 1,
                        "type": "ExternalTool",
                        "external_url": "https://services.hbsp.harvard.edu/lti/links/content-launch",
                        "html_url": format!("{}/courses/101/modules/items/101010", state.canvas_base_url),
                        "url": format!("{}/api/v1/courses/101/external_tools/sessionless_launch?module_item_id=101010", state.canvas_base_url)
                    }
                ]
            }),
        ],
        204 => vec![json!({
            "id": 20401,
            "name": "01 - Knowledge & Justification",
            "position": 1,
            "published": true,
            "items_count": 2,
            "items": [
                {
                    "id": 204001,
                    "module_id": 20401,
                    "position": 1,
                    "title": "Week 1 Primary Texts",
                    "indent": 0,
                    "type": "Page",
                    "page_url": "week-1-primary-texts"
                },
                {
                    "id": 204002,
                    "module_id": 20401,
                    "position": 2,
                    "title": "Gettier Problem.pdf",
                    "indent": 1,
                    "type": "File",
                    "content_id": 9001,
                    "html_url": format!("{}/courses/204/files/9001", state.canvas_base_url)
                }
            ]
        })],
        240 => vec![json!({
            "id": 24001,
            "name": "01 - Vector Spaces",
            "position": 1,
            "published": true,
            "items_count": 2,
            "items": [
                {
                    "id": 240001,
                    "module_id": 24001,
                    "position": 1,
                    "title": "Eigenvalues Review",
                    "indent": 0,
                    "type": "Page",
                    "page_url": "eigenvalues-review"
                },
                {
                    "id": 240002,
                    "module_id": 24001,
                    "position": 2,
                    "title": "Linear Algebra Cheat Sheet.pdf",
                    "indent": 0,
                    "type": "File",
                    "content_id": 6001
                }
            ]
        })],
        _ => Vec::new(),
    }
}

async fn canvas_list_modules(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let modules = fixture_modules(&state, course_id);
    canvas_conditional_json_response(
        &state,
        &headers,
        auth_kind,
        remaining,
        &format!("modules-{course_id}"),
        &Value::Array(modules),
        None,
    )
}

async fn canvas_list_module_items(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((course_id, module_id)): Path<(i64, i64)>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let items = fixture_modules(&state, course_id)
        .into_iter()
        .find(|m| m["id"].as_i64() == Some(module_id))
        .and_then(|m| m["items"].as_array().cloned())
        .unwrap_or_default();
    canvas_json_response(auth_kind, remaining, &Value::Array(items), None)
}

fn fixture_pages(state: &MockCanvasState, course_id: i64) -> Vec<Value> {
    match course_id {
        101 => vec![
            json!({
                "page_id": 4001,
                "url": "week-4-readings",
                "title": "Week 4 Readings",
                "html_url": format!("{}/courses/101/pages/week-4-readings", state.canvas_base_url),
                "created_at": "2025-09-20T10:00:00Z",
                "updated_at": "2025-09-22T14:30:00Z",
                "published": true,
                "front_page": true,
                "body": format!(
                    concat!(
                        "<h1>Week 4 Readings</h1>",
                        "<p>Please complete all readings before Thursday seminar:</p>",
                        "<ul>",
                        "<li><a href=\"{canvas}/courses/101/files/5002\" data-api-endpoint=\"{canvas}/api/v1/courses/101/files/5002\">Lecture 04 Notes PDF</a> (Canvas PDF)</li>",
                        "<li><a href=\"{ext}/papers/attention.pdf\">Attention Is All You Need</a> (External PDF)</li>",
                        "<li><a href=\"{ext}/articles/memory-hierarchy\">Understanding the Memory Hierarchy</a> (Public Web Article)</li>",
                        "<li><a href=\"{ext}/journal/locked\">ACM Digital Library: Memory Systems Survey</a> (Paywalled / Campus Login)</li>",
                        "<li><a href=\"https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123\">Week 4 Recorded Lecture (Panopto)</a></li>",
                        "</ul>"
                    ),
                    canvas = state.canvas_base_url,
                    ext = state.external_base_url
                )
            }),
            json!({
                "page_id": 4002,
                "url": "concurrency-notes",
                "title": "Concurrency Notes",
                "html_url": format!("{}/courses/101/pages/concurrency-notes", state.canvas_base_url),
                "created_at": "2025-10-01T09:00:00Z",
                "updated_at": "2025-10-02T11:00:00Z",
                "published": true,
                "front_page": false,
                "body": "<h2>Mutexes, Condition Variables, and Deadlocks</h2><p>Always establish a strict global lock ordering to prevent circular wait.</p>"
            }),
        ],
        204 => vec![json!({
            "page_id": 4101,
            "url": "week-1-primary-texts",
            "title": "Week 1 Primary Texts",
            "html_url": format!("{}/courses/204/pages/week-1-primary-texts", state.canvas_base_url),
            "created_at": "2025-09-03T10:00:00Z",
            "updated_at": "2025-09-04T12:00:00Z",
            "published": true,
            "front_page": true,
            "body": format!(
                "<h2>Primary Seminar Readings</h2><p>Read <a href=\"{canvas}/courses/204/files/9001\">Gettier (1963)</a> and <a href=\"{canvas}/files/9002/download?verifier=abc\">Descartes Meditations</a>.</p>",
                canvas = state.canvas_base_url
            )
        })],
        240 => vec![json!({
            "page_id": 4201,
            "url": "eigenvalues-review",
            "title": "Eigenvalues Review",
            "html_url": format!("{}/courses/240/pages/eigenvalues-review", state.canvas_base_url),
            "created_at": "2025-03-10T10:00:00Z",
            "updated_at": "2025-03-12T10:00:00Z",
            "published": true,
            "front_page": false,
            "body": "<h2>Spectral Theorem</h2><p>Every real symmetric matrix is orthogonally diagonalizable.</p>"
        })],
        _ => Vec::new(),
    }
}

async fn canvas_list_tabs(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let tabs = match course_id {
        101 => json!([
            {
                "id": "home",
                "label": "Home",
                "type": "internal",
                "html_url": "/courses/101",
                "position": 1,
                "hidden": false
            },
            {
                "id": "context_external_tool_9901",
                "label": "Gradescope",
                "type": "external",
                "full_url": "https://www.gradescope.com/courses/555111",
                "html_url": "/courses/101/external_tools/9901",
                "position": 8,
                "hidden": false
            },
            {
                "id": "context_external_tool_9902",
                "label": "Ed Discussion",
                "type": "external",
                "full_url": "https://us.edstem.org/courses/777111/discussion",
                "html_url": "/courses/101/external_tools/9902",
                "position": 9,
                "hidden": false
            }
        ]),
        _ => json!([
            {
                "id": "home",
                "label": "Home",
                "type": "internal",
                "html_url": format!("/courses/{course_id}"),
                "position": 1,
                "hidden": false
            }
        ]),
    };
    canvas_json_response(auth_kind, remaining, &tabs, None)
}

async fn canvas_list_visible_course_nav_tools(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let tools = match course_id {
        101 => json!([
            {
                "id": 9901,
                "name": "Gradescope",
                "domain": "gradescope.com",
                "url": "https://www.gradescope.com/auth/lti/callback"
            },
            {
                "id": 9903,
                "name": "Course Website",
                "domain": "redirect.canvascloud.com",
                "url": "https://www.edu-apps.org/redirect",
                "custom_fields": {
                    "url": "https://cs101.university.edu/fall2025"
                }
            }
        ]),
        _ => json!([]),
    };
    canvas_json_response(auth_kind, remaining, &tools, None)
}

async fn canvas_list_assignment_groups(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let groups = match course_id {
        101 => json!([
            { "id": 301, "name": "Homework", "position": 1, "group_weight": 60.0 },
            { "id": 302, "name": "Labs", "position": 2, "group_weight": 40.0 }
        ]),
        240 => json!([
            { "id": 341, "name": "Problem Sets", "position": 1, "group_weight": 50.0 },
            { "id": 342, "name": "Quizzes", "position": 2, "group_weight": 50.0 }
        ]),
        _ => json!([]),
    };
    canvas_json_response(auth_kind, remaining, &groups, None)
}

async fn canvas_list_pages(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if state.pages_list_forbidden_courses.contains(&course_id) {
        let mut resp = (
            StatusCode::FORBIDDEN,
            [(CONTENT_TYPE, "application/json")],
            r#"{"errors":[{"message":"pages tab disabled"}]}"#,
        )
            .into_response();
        attach_rate_limit_header(&mut resp, remaining);
        return resp;
    }

    let summaries: Vec<Value> = fixture_pages(&state, course_id)
        .into_iter()
        .map(|mut page| {
            if let Some(obj) = page.as_object_mut() {
                obj.remove("body");
            }
            page
        })
        .collect();
    canvas_conditional_json_response(
        &state,
        &headers,
        auth_kind,
        remaining,
        &format!("pages-{course_id}"),
        &Value::Array(summaries),
        None,
    )
}

async fn canvas_get_front_page(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if let Some(page) = fixture_pages(&state, course_id)
        .into_iter()
        .find(|p| p["front_page"].as_bool() == Some(true))
    {
        canvas_json_response(auth_kind, remaining, &page, None)
    } else {
        (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"front page not set"}]}"#,
        )
            .into_response()
    }
}

async fn canvas_get_page(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((course_id, slug)): Path<(i64, String)>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if let Some(page) = fixture_pages(&state, course_id)
        .into_iter()
        .find(|p| p["url"].as_str() == Some(slug.as_str()))
    {
        canvas_json_response(auth_kind, remaining, &page, None)
    } else {
        (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"page not found"}]}"#,
        )
            .into_response()
    }
}

async fn canvas_list_folders(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if course_id == 204 {
        let mut resp = (
            StatusCode::FORBIDDEN,
            [(CONTENT_TYPE, "application/json")],
            r#"{"errors":[{"message":"unauthorized"}]}"#,
        )
            .into_response();
        attach_rate_limit_header(&mut resp, remaining);
        return resp;
    }

    let folders = json!([
        {
            "id": course_id * 10 + 1,
            "name": "course files",
            "full_name": "course files",
            "parent_folder_id": null,
            "files_count": 1,
            "folders_count": 1
        },
        {
            "id": course_id * 10 + 2,
            "name": "Lectures",
            "full_name": "course files/Lectures",
            "parent_folder_id": course_id * 10 + 1,
            "files_count": 2,
            "folders_count": 0
        }
    ]);
    canvas_json_response(auth_kind, remaining, &folders, None)
}

fn fixture_file_by_id(state: &MockCanvasState, file_id: i64) -> Option<Value> {
    let base = &state.canvas_base_url;
    match file_id {
        5001 => Some(json!({
            "id": 5001,
            "folder_id": 1012,
            "display_name": "Lecture 01 Slides.pdf",
            "filename": "Lecture_01_Slides.pdf",
            "content-type": "application/pdf",
            "size": state.slides_pdf.len(),
            "url": format!("{base}/courses/101/files/5001/download"),
            "updated_at": "2025-09-05T12:00:00Z",
            "mime_class": "pdf"
        })),
        5002 => Some(json!({
            "id": 5002,
            "folder_id": 1012,
            "display_name": "Week 4 Notes.pdf",
            "filename": "Week_4_Notes.pdf",
            "content-type": "application/pdf",
            "size": state.week4_notes_pdf.len(),
            "url": format!("{base}/courses/101/files/5002/download"),
            "updated_at": "2025-09-21T12:00:00Z",
            "mime_class": "pdf"
        })),
        5003 => Some(json!({
            "id": 5003,
            "folder_id": 1011,
            "display_name": "Reference Sheet.pdf",
            "filename": "Reference_Sheet.pdf",
            "content-type": "application/pdf",
            "size": state.ref_sheet_pdf.len(),
            "url": format!("{base}/courses/101/files/5003/download"),
            "updated_at": "2025-09-02T12:00:00Z",
            "mime_class": "pdf"
        })),
        6001 => Some(json!({
            "id": 6001,
            "folder_id": 2401,
            "display_name": "Linear Algebra Cheat Sheet.pdf",
            "filename": "Linear_Algebra_Cheat_Sheet.pdf",
            "content-type": "application/pdf",
            "size": state.linear_algebra_pdf.len(),
            "url": format!("{base}/courses/240/files/6001/download"),
            "updated_at": "2025-02-10T12:00:00Z",
            "mime_class": "pdf"
        })),
        9001 => Some(json!({
            "id": 9001,
            "folder_id": 2041,
            "display_name": "Gettier Problem.pdf",
            "filename": "Gettier_Problem.pdf",
            "content-type": "application/pdf",
            "size": state.hidden_file_9001_pdf.len(),
            "url": format!("{base}/courses/204/files/9001/download"),
            "updated_at": "2025-09-03T12:00:00Z",
            "mime_class": "pdf"
        })),
        9002 => Some(json!({
            "id": 9002,
            "folder_id": 2041,
            "display_name": "Descartes Meditations.pdf",
            "filename": "Descartes_Meditations.pdf",
            "content-type": "application/pdf",
            "size": state.hidden_file_9002_pdf.len(),
            "url": format!("{base}/files/9002/download?verifier=abc"),
            "updated_at": "2025-09-04T12:00:00Z",
            "mime_class": "pdf"
        })),
        _ => None,
    }
}

async fn canvas_list_files(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    // Scenario 4: PHIL 204 disables the Files tab (403 Forbidden).
    if course_id == 204 {
        let mut resp = (
            StatusCode::FORBIDDEN,
            [(CONTENT_TYPE, "application/json")],
            r#"{"errors":[{"message":"unauthorized"}]}"#,
        )
            .into_response();
        attach_rate_limit_header(&mut resp, remaining);
        return resp;
    }

    let file_ids: Vec<i64> = match course_id {
        101 => vec![5001, 5002, 5003],
        240 => vec![6001],
        _ => Vec::new(),
    };
    let files: Vec<Value> = file_ids
        .into_iter()
        .filter_map(|id| fixture_file_by_id(&state, id))
        .collect();

    let page = params
        .get("page")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);
    let path = format!("/api/v1/courses/{course_id}/files");
    let (slice, link) = paginate_slice(
        &files,
        page,
        state.files_page_size,
        &state.canvas_base_url,
        &path,
    );
    canvas_conditional_json_response(
        &state,
        &headers,
        auth_kind,
        remaining,
        &format!("files-{course_id}-p{page}"),
        &Value::Array(slice),
        link,
    )
}

async fn canvas_get_file(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(file_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if let Some(file) = fixture_file_by_id(&state, file_id) {
        canvas_json_response(auth_kind, remaining, &file, None)
    } else {
        (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"file not found"}]}"#,
        )
            .into_response()
    }
}

fn fixture_assignments(state: &MockCanvasState, course_id: i64) -> Vec<Value> {
    let base = &state.canvas_base_url;
    match course_id {
        101 => {
            let hw1_comments = json!([
                {
                    "id": 7101,
                    "author_id": 19,
                    "author_name": "Samir Patel (TA)",
                    "comment": "Clean boundary-tag implementation! Very readable helper macros.",
                    "created_at": "2025-10-09T18:20:00Z"
                },
                {
                    "id": 7102,
                    "author_id": 10,
                    "author_name": "Prof. Grace Hopper",
                    "comment": "Strong engineering writeup on fragmentation tradeoffs. See attached grading notes.",
                    "created_at": "2025-10-10T16:30:00Z",
                    "attachments": [
                        {
                            "id": 8101,
                            "display_name": "graded_rubric_notes.pdf",
                            "filename": "graded_rubric_notes.pdf",
                            "content-type": "application/pdf",
                            "size": state.comment_feedback_pdf.len(),
                            "url": format!("{base}/courses/101/submissions/attachments/8101/download"),
                            "updated_at": "2025-10-10T16:30:00Z"
                        }
                    ]
                }
            ]);
            let hw1_submission = json!({
                "id": 91001,
                "assignment_id": 1001,
                "user_id": 42,
                "attempt": 1,
                "workflow_state": "graded",
                "submission_type": "online_upload",
                "submitted_at": "2025-10-05T21:14:00Z",
                "graded_at": "2025-10-10T16:30:00Z",
                "score": 94.0,
                "grade": "A",
                "late": false,
                "missing": false,
                "rubric_assessment": {
                    "crit_correctness": {
                        "rating_id": "r_full",
                        "points": 60.0,
                        "comments": "Zero leaks under Valgrind and all coalescing traces pass."
                    },
                    "crit_report": {
                        "rating_id": "r_rep_good",
                        "points": 34.0,
                        "comments": "Great throughput chart; include median latency next time."
                    }
                },
                "attachments": [
                    {
                        "id": 8001,
                        "display_name": "allocator.c",
                        "filename": "allocator.c",
                        "content-type": "text/x-c",
                        "size": MOCK_ALLOCATOR_C.len(),
                        "url": format!("{base}/courses/101/submissions/attachments/8001/download"),
                        "preview_url": format!("{base}/courses/101/files/8001/file_preview"),
                        "updated_at": "2025-10-05T21:14:00Z"
                    },
                    {
                        "id": 8002,
                        "display_name": "report.pdf",
                        "filename": "report.pdf",
                        "content-type": "application/pdf",
                        "size": state.submission_report_pdf.len(),
                        "url": format!("{base}/courses/101/submissions/attachments/8002/download"),
                        "preview_url": format!("{base}/courses/101/files/8002/file_preview"),
                        "updated_at": "2025-10-05T21:14:00Z"
                    }
                ],
                "submission_comments": hw1_comments,
                "submission_history": [
                    {
                        "id": 91001,
                        "assignment_id": 1001,
                        "user_id": 42,
                        "attempt": 1,
                        "workflow_state": "graded",
                        "submission_type": "online_upload",
                        "score": 94.0,
                        "grade": "A"
                    }
                ]
            });
            vec![
                // Assignment 1: online_upload with 2 submitted files (allocator.c + report.pdf), rubric + earned scores, 2 comments + comment attachment
                json!({
                    "id": 1001,
                    "course_id": 101,
                    "name": "HW 01 - Custom Memory Allocator",
                    "description": "<p>Implement <code>malloc</code>, <code>free</code>, and <code>realloc</code> with explicit coalescing.</p>",
                    "html_url": format!("{base}/courses/101/assignments/1001"),
                    "due_at": "2025-10-05T23:59:00Z",
                    "updated_at": "2025-09-25T15:00:00Z",
                    "points_possible": 100.0,
                    "submission_types": ["online_upload"],
                    "assignment_group_id": 301,
                    "published": true,
                    "rubric": [
                        {
                            "id": "crit_correctness",
                            "description": "Correctness & Coalescing",
                            "points": 60.0,
                            "ratings": [
                                { "id": "r_full", "description": "Passes all stress traces", "points": 60.0 },
                                { "id": "r_partial", "description": "Minor boundary edge cases", "points": 45.0 }
                            ]
                        },
                        {
                            "id": "crit_report",
                            "description": "Performance & Report",
                            "points": 40.0,
                            "ratings": [
                                { "id": "r_rep_full", "description": "Thorough benchmark analysis", "points": 40.0 },
                                { "id": "r_rep_good", "description": "Clear writeup, minor omissions", "points": 34.0 }
                            ]
                        }
                    ],
                    "submission": hw1_submission
                }),
                // Assignment 2: online_text_entry HTML essay + grade + external link in comment
                json!({
                    "id": 1002,
                    "course_id": 101,
                    "name": "Lab 02 - Cache Locality Essay",
                    "description": "<p>Explain why row-major traversal outperforms column-major traversal in C.</p>",
                    "html_url": format!("{base}/courses/101/assignments/1002"),
                    "due_at": "2025-10-19T23:59:00Z",
                    "updated_at": "2025-10-08T10:00:00Z",
                    "points_possible": 50.0,
                    "submission_types": ["online_text_entry"],
                    "assignment_group_id": 302,
                    "published": true,
                    "submission": {
                        "id": 91002,
                        "assignment_id": 1002,
                        "user_id": 42,
                        "attempt": 1,
                        "workflow_state": "graded",
                        "submission_type": "online_text_entry",
                        "submitted_at": "2025-10-18T19:00:00Z",
                        "graded_at": "2025-10-21T14:00:00Z",
                        "score": 48.0,
                        "grade": "96%",
                        "late": false,
                        "missing": false,
                        "body": "<p>In C, 2D arrays are laid out in row-major order. Iterating across columns within each row maximizes spatial locality and L1 cache-line utilization.</p>",
                        "submission_comments": [
                            {
                                "id": 7103,
                                "author_id": 19,
                                "author_name": "Samir Patel (TA)",
                                "comment": format!(
                                    "Concise and accurate explanation of cache-line hits. Bonus reading: {}/papers/cache-notes.pdf",
                                    state.external_base_url
                                ),
                                "created_at": "2025-10-21T14:00:00Z"
                            }
                        ]
                    }
                }),
                // Assignment 3: unsubmitted upcoming Gradescope external_tool assignment
                json!({
                    "id": 1003,
                    "course_id": 101,
                    "name": "HW 03 - Virtual Memory Simulator",
                    "description": "<p>Simulate a 2-level page table and LRU TLB replacement policy.</p>",
                    "html_url": format!("{base}/courses/101/assignments/1003"),
                    "due_at": "2025-11-20T23:59:00Z",
                    "updated_at": "2025-11-01T10:00:00Z",
                    "points_possible": 100.0,
                    "submission_types": ["external_tool"],
                    "assignment_group_id": 301,
                    "external_tool_tag_attributes": {
                        "url": "https://www.gradescope.com/courses/555111/assignments/888111",
                        "new_tab": true,
                        "content_id": 9901
                    },
                    "published": true,
                    "submission": {
                        "id": 91003,
                        "assignment_id": 1003,
                        "user_id": 42,
                        "workflow_state": "unsubmitted",
                        "submission_type": null,
                        "late": false,
                        "missing": false,
                        "attachments": [],
                        "submission_comments": []
                    }
                }),
            ]
        }
        204 => vec![json!({
            "id": 2001,
            "course_id": 204,
            "name": "Short Paper 1 - Gettier Cases",
            "description": "<p>Analyze whether reliabilism solves Gettier counterexamples.</p>",
            "html_url": format!("{base}/courses/204/assignments/2001"),
            "due_at": "2025-10-12T23:59:00Z",
            "points_possible": 100.0,
            "submission_types": ["online_text_entry"],
            "published": true,
            "submission": {
                "id": 92001,
                "assignment_id": 2001,
                "user_id": 42,
                "workflow_state": "submitted",
                "submission_type": "online_text_entry",
                "submitted_at": "2025-10-12T20:00:00Z",
                "body": "<p>Reliabilism reframes justification around truth-conducive cognitive processes.</p>"
            }
        })],
        240 => vec![
            json!({
                "id": 2401,
                "course_id": 240,
                "name": "Problem Set 5 - SVD",
                "description": "<p>Compute the singular value decomposition of a rank-2 matrix.</p>",
                "html_url": format!("{base}/courses/240/assignments/2401"),
                "due_at": "2025-04-20T23:59:00Z",
                "points_possible": 50.0,
                "submission_types": ["online_upload"],
                "assignment_group_id": 341,
                "published": true
            }),
            json!({
                "id": 2402,
                "course_id": 240,
                "name": "Eigenvalues Practice Quiz",
                "description": "<p>Short conceptual check on eigenvalues and orthogonal matrices.</p>",
                "html_url": format!("{base}/courses/240/assignments/2402"),
                "due_at": "2025-03-16T23:59:00Z",
                "points_possible": 20.0,
                "submission_types": ["online_quiz"],
                "quiz_id": 7240,
                "assignment_group_id": 342,
                "published": true,
                "submission": {
                    "id": 92402,
                    "assignment_id": 2402,
                    "user_id": 42,
                    "attempt": 1,
                    "workflow_state": "graded",
                    "submission_type": "online_quiz",
                    "submitted_at": "2025-03-15T12:00:00Z",
                    "graded_at": "2025-03-15T12:00:01Z",
                    "score": 18.0,
                    "grade": "18",
                    "late": false,
                    "missing": false,
                    "body": "user: 42, quiz: 7240, score: 18.0, time: 2025-03-15 12:00:00 +0000"
                }
            }),
        ],
        4510 if state.include_cs4510_course => vec![
            json!({
                "id": 45101,
                "course_id": 4510,
                "name": "HW 1",
                "description": "<p>DFA construction and Pumping Lemma proofs. Submit via Gradescope.</p>",
                "html_url": format!("{base}/courses/4510/assignments/45101"),
                "due_at": "2025-09-15T23:59:00Z",
                "points_possible": 100.0,
                "submission_types": ["external_tool"],
                "external_tool_tag_attributes": {
                    "url": "https://www.gradescope.com/courses/701001/assignments/801001"
                },
                "published": true,
                "submission": {
                    "id": 945101,
                    "assignment_id": 45101,
                    "user_id": 42,
                    "attempt": 1,
                    "workflow_state": "graded",
                    "submission_type": "external_tool",
                    "submitted_at": "2025-09-15T20:00:00Z",
                    "graded_at": "2025-09-18T12:00:00Z",
                    "score": 92.0,
                    "grade": "92",
                    "late": false,
                    "missing": false
                }
            }),
            json!({
                "id": 45102,
                "course_id": 4510,
                "name": "HW 2",
                "description": "<p>Context-free grammars and pushdown automata.</p>",
                "html_url": format!("{base}/courses/4510/assignments/45102"),
                "due_at": "2025-10-15T23:59:00Z",
                "points_possible": 100.0,
                "submission_types": ["external_tool"],
                "published": true
            }),
        ],
        _ => Vec::new(),
    }
}

async fn canvas_list_assignments(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let assignments = fixture_assignments(&state, course_id);
    canvas_conditional_json_response(
        &state,
        &headers,
        auth_kind,
        remaining,
        &format!("assignments-{course_id}"),
        &Value::Array(assignments),
        None,
    )
}

async fn canvas_get_self_submission(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((course_id, assignment_id)): Path<(i64, i64)>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    if let Some(sub) = fixture_assignments(&state, course_id)
        .into_iter()
        .find(|a| a["id"].as_i64() == Some(assignment_id))
        .and_then(|a| a.get("submission").cloned())
        .filter(|s| !s.is_null())
    {
        canvas_json_response(auth_kind, remaining, &sub, None)
    } else {
        (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"submission not found"}]}"#,
        )
            .into_response()
    }
}

async fn canvas_list_announcements(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let ctx = params
        .get("context_codes[]")
        .map(String::as_str)
        .unwrap_or("");
    let announcements = match ctx {
        "course_101" => vec![json!({
            "id": 3101,
            "title": "Welcome to CS 101",
            "message": "<p>Office hours start Wednesday in Gates Hall 202. Bring your laptop for GDB setup.</p>",
            "html_url": format!("{}/courses/101/discussion_topics/3101", state.canvas_base_url),
            "posted_at": "2025-09-02T15:00:00Z",
            "user_name": "Prof. Grace Hopper",
            "is_announcement": true,
            "context_code": "course_101",
            "discussion_subentry_count": 0,
            "attachments": [
                {
                    "id": 5091,
                    "display_name": "Office Hours Map.pdf",
                    "filename": "Office_Hours_Map.pdf",
                    "content-type": "application/pdf",
                    "size": state.announcement_att_pdf.len(),
                    "url": format!("{}/courses/101/files/5091/download", state.canvas_base_url)
                }
            ]
        })],
        "course_204" => vec![json!({
            "id": 3201,
            "title": "Seminar Reading Logistics",
            "message": "<p>All primary texts are linked directly inside Modules.</p>",
            "html_url": format!("{}/courses/204/discussion_topics/3201", state.canvas_base_url),
            "posted_at": "2025-09-03T11:00:00Z",
            "user_name": "Prof. Hannah Arendt",
            "is_announcement": true,
            "context_code": "course_204",
            "discussion_subentry_count": 0
        })],
        _ => Vec::new(),
    };
    canvas_conditional_json_response(
        &state,
        &headers,
        auth_kind,
        remaining,
        &format!("announcements-{ctx}"),
        &Value::Array(announcements),
        None,
    )
}

async fn canvas_list_discussion_topics(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let topics = match course_id {
        101 => vec![json!({
            "id": 3001,
            "title": "Final Project Ideas",
            "message": "<p>Share your systems project proposals and find teammates here.</p>",
            "html_url": format!("{}/courses/101/discussion_topics/3001", state.canvas_base_url),
            "posted_at": "2025-10-15T14:00:00Z",
            "user_name": "Prof. Grace Hopper",
            "is_announcement": false,
            "discussion_subentry_count": 2
        })],
        _ => Vec::new(),
    };
    canvas_conditional_json_response(
        &state,
        &headers,
        auth_kind,
        remaining,
        &format!("discussions-{course_id}"),
        &Value::Array(topics),
        None,
    )
}

async fn canvas_get_discussion_view(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((course_id, topic_id)): Path<(i64, i64)>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    state
        .discussion_view_requests
        .fetch_add(1, Ordering::SeqCst);

    if course_id == 101 && topic_id == 3001 {
        let view = json!({
            "participants": [
                { "id": 42, "display_name": "Ada Lovelace" },
                { "id": 10, "display_name": "Prof. Grace Hopper" }
            ],
            "view": [
                {
                    "id": 60001,
                    "user_id": 42,
                    "user_name": "Ada Lovelace",
                    "parent_id": null,
                    "created_at": "2025-10-16T10:15:00Z",
                    "message": "<p>I am proposing a user-space FUSE filesystem with content-addressed deduplication.</p>",
                    "replies": [
                        {
                            "id": 60002,
                            "user_id": 10,
                            "user_name": "Prof. Grace Hopper",
                            "parent_id": 60001,
                            "created_at": "2025-10-16T13:40:00Z",
                            "message": "<p>Great scope! Be sure to benchmark metadata lookup overhead as well.</p>",
                            "attachment": {
                                "id": 5092,
                                "display_name": "Benchmark Tips.pdf",
                                "filename": "Benchmark_Tips.pdf",
                                "content-type": "application/pdf",
                                "size": state.reply_att_pdf.len(),
                                "url": format!("{}/courses/101/files/5092/download", state.canvas_base_url)
                            },
                            "replies": []
                        }
                    ]
                }
            ]
        });
        canvas_json_response(auth_kind, remaining, &view, None)
    } else {
        let empty = json!({ "participants": [], "view": [] });
        canvas_json_response(auth_kind, remaining, &empty, None)
    }
}

async fn canvas_list_quizzes(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(course_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    match course_id {
        101 => {
            let quizzes = json!([
                {
                    "id": 7001,
                    "title": "Midterm 1 Review Quiz",
                    "description": "<p>Practice problems covering pointers, virtual memory, and caches.</p>",
                    "html_url": format!("{}/courses/101/quizzes/7001", state.canvas_base_url),
                    "quiz_type": "practice_quiz",
                    "points_possible": 20.0,
                    "due_at": "2025-10-24T23:59:00Z",
                    "time_limit": 30,
                    "question_count": 10,
                    "published": true
                }
            ]);
            canvas_json_response(auth_kind, remaining, &quizzes, None)
        }
        204 => (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"quizzes disabled"}]}"#,
        )
            .into_response(),
        240 => {
            let quizzes = json!([
                {
                    "id": 7240,
                    "title": "Eigenvalues Practice Quiz",
                    "description": "<p>Verify spectral properties of symmetric matrices.</p>",
                    "html_url": format!("{}/courses/240/quizzes/7240", state.canvas_base_url),
                    "quiz_type": "assignment",
                    "assignment_id": 2402,
                    "points_possible": 20.0,
                    "due_at": "2025-03-16T23:59:00Z",
                    "time_limit": 20,
                    "question_count": 2,
                    "published": true
                },
                {
                    "id": 7241,
                    "title": "Restricted Midterm Exam",
                    "description": "<p>Results hidden by instructor.</p>",
                    "html_url": format!("{}/courses/240/quizzes/7241", state.canvas_base_url),
                    "quiz_type": "assignment",
                    "points_possible": 100.0,
                    "published": true
                }
            ]);
            canvas_json_response(auth_kind, remaining, &quizzes, None)
        }
        _ => canvas_json_response(auth_kind, remaining, &json!([]), None),
    }
}

async fn canvas_list_quiz_submissions(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((course_id, quiz_id)): Path<(i64, i64)>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    match (course_id, quiz_id) {
        (101, 7001) => {
            let payload = json!({
                "quiz_submissions": [
                    {
                        "id": 97001,
                        "quiz_id": 7001,
                        "user_id": 42,
                        "attempt": 1,
                        "score": 19.0,
                        "kept_score": 19.0,
                        "quiz_points_possible": 20.0,
                        "workflow_state": "complete",
                        "finished_at": "2025-10-23T21:00:00Z"
                    }
                ]
            });
            canvas_json_response(auth_kind, remaining, &payload, None)
        }
        (240, 7240) => {
            let payload = json!({
                "quiz_submissions": [
                    {
                        "id": 97240,
                        "quiz_id": 7240,
                        "user_id": 42,
                        "attempt": 1,
                        "score": 18.0,
                        "kept_score": 18.0,
                        "quiz_points_possible": 20.0,
                        "workflow_state": "complete",
                        "finished_at": "2025-03-15T12:00:00Z"
                    }
                ]
            });
            canvas_json_response(auth_kind, remaining, &payload, None)
        }
        (240, 7241) => {
            // Simulate instructor hiding quiz results (`hide_results`) returning 401 unauthorized!
            let mut resp = (
                StatusCode::UNAUTHORIZED,
                [(CONTENT_TYPE, "application/json")],
                r#"{"status":"unauthorized","errors":[{"message":"user not authorized to perform that action"}]}"#,
            )
                .into_response();
            attach_rate_limit_header(&mut resp, remaining);
            resp
        }
        _ => (
            StatusCode::NOT_FOUND,
            r#"{"errors":[{"message":"quiz submissions not found"}]}"#,
        )
            .into_response(),
    }
}

async fn canvas_list_quiz_submission_questions(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(quiz_submission_id): Path<i64>,
) -> Response {
    let (auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let payload = match quiz_submission_id {
        97001 => json!({
            "quiz_submission_questions": [
                {
                    "id": 1,
                    "position": 1,
                    "question_name": "Page Table Offset",
                    "question_type": "multiple_choice_question",
                    "question_text": "<p>With 4 KB pages, how many bits form the page offset?</p>",
                    "answers": [
                        { "id": 101, "text": "10 bits" },
                        { "id": 102, "text": "12 bits" }
                    ],
                    "answer": 102,
                    "correct": true,
                    "neutral_comments": "2^12 = 4096 bytes per page."
                }
            ]
        }),
        97240 => json!({
            "quiz_submission_questions": [
                {
                    "id": 10,
                    "position": 1,
                    "question_name": "Symmetric Eigenvalues",
                    "question_type": "multiple_choice_question",
                    "question_text": "<p>All eigenvalues of a real symmetric matrix are guaranteed to be what?</p>",
                    "answers": [
                        { "id": 201, "text": "Real numbers" },
                        { "id": 202, "text": "Purely imaginary" }
                    ],
                    "answer": 201,
                    "correct": true,
                    "neutral_comments": "Follows directly from the Spectral Theorem."
                },
                {
                    "id": 11,
                    "position": 2,
                    "question_name": "Trace Identity",
                    "question_type": "short_answer_question",
                    "question_text": "<p>What equals the sum of the eigenvalues of an n x n matrix?</p>",
                    "answer": "The trace of the matrix",
                    "correct": true
                }
            ]
        }),
        _ => json!({ "quiz_submission_questions": [] }),
    };
    canvas_json_response(auth_kind, remaining, &payload, None)
}

async fn canvas_download_course_file(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((_course_id, file_id)): Path<(i64, i64)>,
) -> Response {
    serve_canvas_file_download(&state, &headers, file_id)
}

async fn canvas_download_direct_file(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(file_id): Path<i64>,
) -> Response {
    serve_canvas_file_download(&state, &headers, file_id)
}

fn serve_canvas_file_download(
    state: &MockCanvasState,
    headers: &HeaderMap,
    file_id: i64,
) -> Response {
    let (_auth_kind, remaining) = match check_canvas_auth_and_limits(state, headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    // Scenario 5: `/courses/101/files/5001/download` redirects 302 to Mock S3 server!
    if file_id == 5001 {
        let location = format!(
            "{}/bucket/slides.pdf?X-Amz-Signature=mock_presigned_sig",
            state.s3_base_url
        );
        let mut resp = (StatusCode::FOUND, [(LOCATION, location)]).into_response();
        attach_rate_limit_header(&mut resp, remaining);
        return resp;
    }

    let payload: Option<(&str, &[u8])> = match file_id {
        5002 => Some(("Week 4 Notes.pdf", &state.week4_notes_pdf)),
        5003 => Some(("Reference Sheet.pdf", &state.ref_sheet_pdf)),
        5091 => Some(("Office Hours Map.pdf", &state.announcement_att_pdf)),
        5092 => Some(("Benchmark Tips.pdf", &state.reply_att_pdf)),
        6001 => Some(("Linear Algebra Cheat Sheet.pdf", &state.linear_algebra_pdf)),
        9001 => Some(("Gettier Problem.pdf", &state.hidden_file_9001_pdf)),
        9002 => Some(("Descartes Meditations.pdf", &state.hidden_file_9002_pdf)),
        _ => None,
    };

    if let Some((filename, bytes)) = payload {
        let mut resp = (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/pdf".to_string()),
                (
                    CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{filename}\""),
                ),
            ],
            bytes.to_vec(),
        )
            .into_response();
        attach_rate_limit_header(&mut resp, remaining);
        resp
    } else {
        (StatusCode::NOT_FOUND, "file not found").into_response()
    }
}

const MOCK_ALLOCATOR_C: &str = r#"#include <stddef.h>
#include <stdint.h>

/* CS 101 HW 01: Boundary-tag coalescing allocator */
typedef struct block_header {
    size_t size_and_flags;
    struct block_header *next_free;
} block_header_t;

void *locker_malloc(size_t size) {
    (void)size;
    return NULL;
}
"#;

async fn canvas_download_submission_attachment(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path((_course_id, attachment_id)): Path<(i64, i64)>,
) -> Response {
    let (_auth_kind, remaining) = match check_canvas_auth_and_limits(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    match attachment_id {
        8001 => {
            let mut resp = (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, "text/x-c; charset=utf-8"),
                    (CONTENT_DISPOSITION, "attachment; filename=\"allocator.c\""),
                ],
                MOCK_ALLOCATOR_C.as_bytes().to_vec(),
            )
                .into_response();
            attach_rate_limit_header(&mut resp, remaining);
            resp
        }
        8002 => {
            // Also redirect submission PDF via Mock S3 to verify submission downloads strip creds too!
            let location = format!(
                "{}/bucket/report.pdf?X-Amz-Signature=mock_submission_sig",
                state.s3_base_url
            );
            let mut resp = (StatusCode::FOUND, [(LOCATION, location)]).into_response();
            attach_rate_limit_header(&mut resp, remaining);
            resp
        }
        8101 => {
            // Redirect comment feedback PDF via Mock S3 to verify comment attachment downloads strip creds too!
            let location = format!(
                "{}/bucket/graded_rubric_notes.pdf?X-Amz-Signature=mock_comment_sig",
                state.s3_base_url
            );
            let mut resp = (StatusCode::FOUND, [(LOCATION, location)]).into_response();
            attach_rate_limit_header(&mut resp, remaining);
            resp
        }
        _ => (StatusCode::NOT_FOUND, "attachment not found").into_response(),
    }
}

// ============================================================================
// Mock S3 Server (Strict Credential Leak Detector!)
// ============================================================================

fn build_s3_router(state: Arc<MockCanvasState>) -> Router {
    Router::new()
        .route("/bucket/{object_name}", get(s3_get_object))
        .with_state(state)
}

async fn s3_get_object(
    State(state): State<Arc<MockCanvasState>>,
    headers: HeaderMap,
    Path(object_name): Path<String>,
) -> Response {
    state.s3_requests.fetch_add(1, Ordering::SeqCst);

    // STRICT SECURITY INVARIANT: S3 must NEVER receive Canvas Cookie or Authorization headers!
    if headers.contains_key(COOKIE) || headers.contains_key(AUTHORIZATION) {
        state
            .s3_credential_leak_detected
            .store(true, Ordering::SeqCst);
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY VIOLATION: Canvas credentials leaked to external S3 storage host",
        )
            .into_response();
    }

    match object_name.as_str() {
        "slides.pdf" => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/pdf"),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"Lecture 01 Slides.pdf\"",
                ),
            ],
            state.slides_pdf.clone(),
        )
            .into_response(),
        "report.pdf" => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/pdf"),
                (CONTENT_DISPOSITION, "attachment; filename=\"report.pdf\""),
            ],
            state.submission_report_pdf.clone(),
        )
            .into_response(),
        "graded_rubric_notes.pdf" => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/pdf"),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"graded_rubric_notes.pdf\"",
                ),
            ],
            state.comment_feedback_pdf.clone(),
        )
            .into_response(),
        _ => (StatusCode::NOT_FOUND, "S3 object not found").into_response(),
    }
}

// ============================================================================
// Mock External Web Server (PDF, Readable Article + Image, Locked Journal)
// ============================================================================

fn build_external_router(state: Arc<MockCanvasState>) -> Router {
    Router::new()
        .route("/papers/attention.pdf", get(ext_attention_pdf))
        .route("/papers/cache-notes.pdf", get(ext_cache_notes_pdf))
        .route("/2019CS4510/toc.html", get(ext_course_site_toc))
        .route("/2019CS4510/L94_scribed.pdf", get(ext_course_site_l94_pdf))
        .route("/2019CS4510/HW2.pdf", get(ext_course_site_hw2_pdf))
        .route(
            "/other/unrelated.pdf",
            get(ext_course_site_out_of_prefix_pdf),
        )
        .route("/articles/memory-hierarchy", get(ext_memory_article))
        .route("/images/cache-diagram.png", get(ext_cache_diagram))
        .route("/journal/locked", get(ext_locked_journal))
        .route("/login", get(ext_login_gate))
        .with_state(state)
}

async fn ext_course_site_toc(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    let html = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8" /><title>CS 4510 Automata &amp; Complexity Course Notes</title></head>
<body>
  <main>
    <article>
      <h1>CS 4510 Course Notes &amp; Problem Sets</h1>
      <p>This course archive collects scribed lecture notes, weekly problem sets, and supplementary handouts covering regular languages, pushdown automata, Turing machines, and NP-completeness reductions.</p>
      <ul>
        <li><a href="L94_scribed.pdf">Lecture 94 Scribed Notes</a></li>
        <li><a href="./HW2.pdf">Homework 2: NP-Completeness Reductions</a></li>
        <li><a href="/other/unrelated.pdf">Unrelated Department Flyer (Different Prefix)</a></li>
        <li><a href="subpage.html">Nested HTML Page (Should Not Be Crawled)</a></li>
      </ul>
    </article>
  </main>
</body>
</html>"#;
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

async fn ext_course_site_l94_pdf(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/pdf"),
            (CONTENT_DISPOSITION, "inline; filename=\"L94_scribed.pdf\""),
        ],
        state.course_site_l94_pdf.clone(),
    )
        .into_response()
}

async fn ext_course_site_hw2_pdf(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/pdf"),
            (CONTENT_DISPOSITION, "inline; filename=\"HW2.pdf\""),
        ],
        state.course_site_hw2_pdf.clone(),
    )
        .into_response()
}

async fn ext_course_site_out_of_prefix_pdf(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/pdf"),
            (CONTENT_DISPOSITION, "inline; filename=\"unrelated.pdf\""),
        ],
        state.course_site_out_of_prefix_pdf.clone(),
    )
        .into_response()
}

async fn ext_attention_pdf(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/pdf"),
            (CONTENT_DISPOSITION, "inline; filename=\"attention.pdf\""),
        ],
        state.external_attention_pdf.clone(),
    )
        .into_response()
}

async fn ext_cache_notes_pdf(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/pdf"),
            (CONTENT_DISPOSITION, "inline; filename=\"cache-notes.pdf\""),
        ],
        state.cache_notes_pdf.clone(),
    )
        .into_response()
}

async fn ext_memory_article(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    let html = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <title>Understanding the Memory Hierarchy</title>
  <script>window.__tracker = true; console.log("analytics");</script>
</head>
<body>
  <nav class="site-nav">
    <a href="/">Home</a>
    <a href="/subscribe">Subscribe</a>
    <a href="/about">About</a>
  </nav>
  <aside class="ad-banner">
    <p>Sponsored advertisement banner: buy cloud credits today!</p>
  </aside>
  <main>
    <article>
      <h1>Understanding the Memory Hierarchy</h1>
      <p>Modern computer systems organize storage into a hierarchy of levels, trading capacity against latency. At the top sit processor registers and multi-level SRAM caches (L1, L2, and L3) capable of delivering data in a handful of clock cycles.</p>
      <figure>
        <img src="/images/cache-diagram.png" alt="Memory Hierarchy Cache Diagram" />
        <figcaption>Figure 1: Latency and capacity across L1/L2/L3 caches, DRAM, and NVMe storage.</figcaption>
      </figure>
      <p>When a program exhibits strong spatial and temporal locality, working sets remain resident in fast caches rather than stalling on main DRAM. Designing cache-oblivious data structures and contiguous arrays dramatically reduces cache misses and improves throughput across workloads.</p>
    </article>
  </main>
  <footer>Copyright Example Systems Journal</footer>
</body>
</html>"#;

    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

async fn ext_cache_diagram(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "image/png")],
        state.cache_diagram_png.clone(),
    )
        .into_response()
}

async fn ext_locked_journal(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    let mode = state
        .runtime
        .read()
        .expect("runtime read lock")
        .locked_journal_mode;

    match mode {
        LockedJournalMode::Forbidden403 => (
            StatusCode::FORBIDDEN,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            "<html><body><h1>403 Institutional Subscription Required</h1></body></html>",
        )
            .into_response(),
        LockedJournalMode::LoginRedirect302 => {
            (StatusCode::FOUND, [(LOCATION, "/login")]).into_response()
        }
    }
}

async fn ext_login_gate(State(state): State<Arc<MockCanvasState>>) -> Response {
    state.external_requests.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        "<html><head><title>Sign in</title></head><body><h1>Sign in with your institution</h1></body></html>",
    )
        .into_response()
}
