#![allow(dead_code)]

use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use axum::extract::{Path, State};
use axum::http::header::{
    AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, LOCATION, RETRY_AFTER,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use locker_lib::auth::{StoredCookie, StoredCredential};
use locker_lib::connectors::gradescope::{
    GRADESCOPE_SESSION_COOKIE_NAME, GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME,
};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// Controls how the Mock Gradescope server signals an expired or missing session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradescopeExpiryMode {
    Redirect302ToLogin,
    Unauthorized401,
    HtmlLoginPage200,
}

/// Controls how the Mock Gradescope server simulates a Cloudflare anti-bot challenge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudflareChallengeMode {
    HeaderAndHtml403,
    HtmlOnly403,
    HeaderOnly503,
}

#[derive(Debug, Clone)]
pub struct MockGradescopeConfig {
    pub valid_session_cookie: String,
    pub valid_signed_token: String,
    pub expire_after_n_requests: Option<usize>,
    pub expiry_mode: GradescopeExpiryMode,
    pub rate_limit_burst_count: usize,
    pub cloudflare_challenge_enabled: bool,
    pub cloudflare_mode: CloudflareChallengeMode,
    pub omit_graded_pdf_link_for_hw1: bool,
}

impl Default for MockGradescopeConfig {
    fn default() -> Self {
        Self {
            valid_session_cookie: "gs_valid_session_abc123".to_string(),
            valid_signed_token: "gs_valid_signed_tok_xyz789".to_string(),
            expire_after_n_requests: None,
            expiry_mode: GradescopeExpiryMode::Redirect302ToLogin,
            rate_limit_burst_count: 0,
            cloudflare_challenge_enabled: false,
            cloudflare_mode: CloudflareChallengeMode::HeaderAndHtml403,
            omit_graded_pdf_link_for_hw1: false,
        }
    }
}

#[derive(Debug)]
struct DynamicRuntimeState {
    valid_session_cookie: String,
    valid_signed_token: String,
    expire_after_n_requests: Option<usize>,
    expiry_mode: GradescopeExpiryMode,
    force_expired: bool,
    cloudflare_challenge_enabled: bool,
    cloudflare_mode: CloudflareChallengeMode,
    omit_graded_pdf_link_for_hw1: bool,
}

#[derive(Debug)]
pub struct MockGradescopeState {
    pub gradescope_base_url: String,
    pub s3_base_url: String,
    runtime: RwLock<DynamicRuntimeState>,
    remaining_rate_limit_bursts: AtomicUsize,
    gradescope_requests: AtomicUsize,
    authenticated_gradescope_requests: AtomicUsize,
    s3_requests: AtomicUsize,
    s3_credential_leak_detected: AtomicBool,
    hw1_graded_pdf: Vec<u8>,
    hw1_original_pdf: Vec<u8>,
    project1_zip: Vec<u8>,
}

/// Offline 2-server Gradescope test harness (Mock Gradescope + Mock S3 with strict credential leak
/// detection) bound to ephemeral `127.0.0.1:0` ports with automatic `Drop` cleanup.
pub struct MockGradescopeHarness {
    pub gradescope_base_url: String,
    pub s3_base_url: String,
    pub state: Arc<MockGradescopeState>,
    handles: Vec<JoinHandle<()>>,
}

impl Drop for MockGradescopeHarness {
    fn drop(&mut self) {
        for handle in &self.handles {
            handle.abort();
        }
    }
}

impl MockGradescopeHarness {
    pub async fn start_default() -> Self {
        Self::start(MockGradescopeConfig::default()).await
    }

    pub async fn start(config: MockGradescopeConfig) -> Self {
        let gs_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock gradescope port");
        let s3_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock gradescope s3 port");

        let gradescope_base_url = format!(
            "http://{}",
            gs_listener.local_addr().expect("gradescope local addr")
        );
        let s3_base_url = format!(
            "http://{}",
            s3_listener.local_addr().expect("s3 local addr")
        );

        let state = Arc::new(MockGradescopeState {
            gradescope_base_url: gradescope_base_url.clone(),
            s3_base_url: s3_base_url.clone(),
            runtime: RwLock::new(DynamicRuntimeState {
                valid_session_cookie: config.valid_session_cookie,
                valid_signed_token: config.valid_signed_token,
                expire_after_n_requests: config.expire_after_n_requests,
                expiry_mode: config.expiry_mode,
                force_expired: false,
                cloudflare_challenge_enabled: config.cloudflare_challenge_enabled,
                cloudflare_mode: config.cloudflare_mode,
                omit_graded_pdf_link_for_hw1: config.omit_graded_pdf_link_for_hw1,
            }),
            remaining_rate_limit_bursts: AtomicUsize::new(config.rate_limit_burst_count),
            gradescope_requests: AtomicUsize::new(0),
            authenticated_gradescope_requests: AtomicUsize::new(0),
            s3_requests: AtomicUsize::new(0),
            s3_credential_leak_detected: AtomicBool::new(false),
            hw1_graded_pdf: generate_searchable_pdf(
                "CS 4510 HW 1 - Graded Copy",
                &[
                    "Score: 92 / 100",
                    "Q1 DFA transition table verified; minor deduction for unreachable state pruning.",
                    "Q2 Pumping lemma proof accepted after regrade review.",
                ],
            ),
            hw1_original_pdf: generate_searchable_pdf(
                "CS 4510 HW 1 - Original Submission",
                &[
                    "Student Solution for DFA Construction and Pumping Lemma.",
                    "Construct a 3-state DFA accepting binary strings divisible by 3.",
                ],
            ),
            project1_zip: build_project1_zip(),
        });

        let gs_app = build_gradescope_router(Arc::clone(&state));
        let s3_app = build_s3_router(Arc::clone(&state));

        let h1 = tokio::spawn(async move {
            let _ = axum::serve(gs_listener, gs_app).await;
        });
        let h2 = tokio::spawn(async move {
            let _ = axum::serve(s3_listener, s3_app).await;
        });

        Self {
            gradescope_base_url,
            s3_base_url,
            state,
            handles: vec![h1, h2],
        }
    }

    pub fn s3_credential_leak_detected(&self) -> bool {
        self.state
            .s3_credential_leak_detected
            .load(Ordering::SeqCst)
    }

    pub fn s3_request_count(&self) -> usize {
        self.state.s3_requests.load(Ordering::SeqCst)
    }

    pub fn gradescope_request_count(&self) -> usize {
        self.state.gradescope_requests.load(Ordering::SeqCst)
    }

    pub fn expire_session_now(&self) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.force_expired = true;
    }

    pub fn set_expiry_mode(&self, mode: GradescopeExpiryMode) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.expiry_mode = mode;
    }

    pub fn refresh_session(
        &self,
        new_session: impl Into<String>,
        new_signed_token: impl Into<String>,
    ) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.valid_session_cookie = new_session.into();
        rt.valid_signed_token = new_signed_token.into();
        rt.force_expired = false;
        rt.expire_after_n_requests = None;
    }

    pub fn set_rate_limit_burst(&self, count: usize) {
        self.state
            .remaining_rate_limit_bursts
            .store(count, Ordering::SeqCst);
    }

    pub fn set_cloudflare_challenge(&self, enabled: bool, mode: CloudflareChallengeMode) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.cloudflare_challenge_enabled = enabled;
        rt.cloudflare_mode = mode;
    }

    pub fn set_omit_graded_pdf_link_for_hw1(&self, omit: bool) {
        let mut rt = self.state.runtime.write().expect("runtime write lock");
        rt.omit_graded_pdf_link_for_hw1 = omit;
    }

    pub fn cookie_credential(&self) -> StoredCredential {
        let rt = self.state.runtime.read().expect("runtime read lock");
        self.cookie_credential_with_tokens(
            rt.valid_session_cookie.clone(),
            rt.valid_signed_token.clone(),
        )
    }

    pub fn cookie_credential_with_tokens(
        &self,
        session: impl Into<String>,
        signed_token: impl Into<String>,
    ) -> StoredCredential {
        StoredCredential::SessionCookies {
            base_url: self.gradescope_base_url.clone(),
            cookies: vec![
                StoredCookie {
                    name: GRADESCOPE_SESSION_COOKIE_NAME.to_string(),
                    value: session.into(),
                    domain: Some("127.0.0.1".to_string()),
                    path: Some("/".to_string()),
                    secure: false,
                    http_only: true,
                    expires_at: None,
                },
                StoredCookie {
                    name: GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME.to_string(),
                    value: signed_token.into(),
                    domain: Some("127.0.0.1".to_string()),
                    path: Some("/".to_string()),
                    secure: false,
                    http_only: true,
                    expires_at: None,
                },
            ],
        }
    }
}

// ============================================================================
// PDF & ZIP Fixture Generators
// ============================================================================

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

const PROJECT1_MAIN_PY: &str = r#"from dfa import simulate_dfa

def main():
    transitions = {
        (0, "0"): 0, (0, "1"): 1,
        (1, "0"): 2, (1, "1"): 0,
        (2, "0"): 1, (2, "1"): 2,
    }
    assert simulate_dfa(transitions, 0, {0}, "110") is True

if __name__ == "__main__":
    main()
"#;

const PROJECT1_DFA_PY: &str = r#"def simulate_dfa(transitions, start_state, accept_states, text):
    state = start_state
    for ch in text:
        state = transitions[(state, ch)]
    return state in accept_states
"#;

fn build_project1_zip() -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        writer
            .start_file("main.py", SimpleFileOptions::default())
            .expect("start main.py");
        writer
            .write_all(PROJECT1_MAIN_PY.as_bytes())
            .expect("write main.py");
        writer
            .start_file("dfa.py", SimpleFileOptions::default())
            .expect("start dfa.py");
        writer
            .write_all(PROJECT1_DFA_PY.as_bytes())
            .expect("write dfa.py");
        writer.finish().expect("finish project1 zip");
    }
    cursor.into_inner()
}

// ============================================================================
// Mock Gradescope Router
// ============================================================================

fn build_gradescope_router(state: Arc<MockGradescopeState>) -> Router {
    Router::new()
        .route("/account", get(gs_account))
        .route("/login", get(gs_login_page))
        .route("/courses/{course_id}", get(gs_course_page))
        .route(
            "/courses/{course_id}/assignments/{assignment_id}/submissions/{submission_id}",
            get(gs_submission_page),
        )
        .route(
            "/courses/{course_id}/assignments/{assignment_id}/submissions/{submission_id}/original.pdf",
            get(gs_download_original_pdf),
        )
        .route(
            "/courses/{course_id}/assignments/{assignment_id}/submissions/{submission_id}/download",
            get(gs_download_code_zip),
        )
        .route(
            "/courses/{course_id}/assignments/{assignment_id}/submissions/{submission_id}/results.json",
            get(gs_results_json),
        )
        .route(
            "/courses/{course_id}/assignments/{assignment_id}/submissions/{submission_id}/files/{filename}",
            get(gs_download_individual_file),
        )
        .with_state(state)
}

fn check_gradescope_auth_and_limits(
    state: &MockGradescopeState,
    headers: &HeaderMap,
) -> Result<(), Box<Response>> {
    state.gradescope_requests.fetch_add(1, Ordering::SeqCst);

    let rt = state.runtime.read().expect("runtime read lock");
    let expected_session = rt.valid_session_cookie.clone();
    let expected_signed = rt.valid_signed_token.clone();
    let expiry_mode = rt.expiry_mode;
    let expire_after = rt.expire_after_n_requests;
    let force_expired = rt.force_expired;
    let cf_enabled = rt.cloudflare_challenge_enabled;
    let cf_mode = rt.cloudflare_mode;
    drop(rt);

    if cf_enabled {
        return Err(Box::new(build_cloudflare_response(cf_mode)));
    }

    let authed = has_valid_cookies(headers, &expected_session, &expected_signed);
    let expired_by_counter = if let Some(limit) = expire_after {
        state
            .authenticated_gradescope_requests
            .load(Ordering::SeqCst)
            >= limit
    } else {
        false
    };

    if !authed || force_expired || expired_by_counter {
        return Err(Box::new(build_expiry_response(expiry_mode)));
    }

    if decrement_if_nonzero(&state.remaining_rate_limit_bursts) {
        return Err(Box::new(
            (
                StatusCode::TOO_MANY_REQUESTS,
                [
                    (RETRY_AFTER, "0"),
                    (CONTENT_TYPE, "text/plain; charset=utf-8"),
                ],
                "429 Too Many Requests",
            )
                .into_response(),
        ));
    }

    state
        .authenticated_gradescope_requests
        .fetch_add(1, Ordering::SeqCst);
    Ok(())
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

fn has_valid_cookies(headers: &HeaderMap, expected_session: &str, expected_signed: &str) -> bool {
    let Some(raw) = headers.get(COOKIE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let mut session_ok = false;
    let mut signed_ok = false;
    for pair in raw.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            let k = k.trim();
            let v = v.trim();
            if k == GRADESCOPE_SESSION_COOKIE_NAME && v == expected_session {
                session_ok = true;
            } else if k == GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME && v == expected_signed {
                signed_ok = true;
            }
        }
    }
    session_ok && signed_ok
}

fn build_expiry_response(mode: GradescopeExpiryMode) -> Response {
    match mode {
        GradescopeExpiryMode::Redirect302ToLogin => (
            StatusCode::FOUND,
            [(LOCATION, "/login")],
            "Redirecting to Gradescope login",
        )
            .into_response(),
        GradescopeExpiryMode::Unauthorized401 => (
            StatusCode::UNAUTHORIZED,
            [(CONTENT_TYPE, "text/plain; charset=utf-8")],
            "Unauthorized",
        )
            .into_response(),
        GradescopeExpiryMode::HtmlLoginPage200 => (
            StatusCode::OK,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            LOGIN_HTML,
        )
            .into_response(),
    }
}

fn build_cloudflare_response(mode: CloudflareChallengeMode) -> Response {
    let cf_html = r#"<!doctype html><html><head><title>Just a moment...</title></head><body><div id="cf-browser-verification">Checking your browser before accessing gradescope.com.<script src="/cdn-cgi/challenge-platform/scripts/jsd/main.js"></script></div></body></html>"#;

    match mode {
        CloudflareChallengeMode::HeaderAndHtml403 => {
            let mut resp = (
                StatusCode::FORBIDDEN,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                cf_html,
            )
                .into_response();
            resp.headers_mut().insert(
                HeaderName::from_static("cf-mitigated"),
                HeaderValue::from_static("challenge"),
            );
            resp
        }
        CloudflareChallengeMode::HtmlOnly403 => (
            StatusCode::FORBIDDEN,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            cf_html,
        )
            .into_response(),
        CloudflareChallengeMode::HeaderOnly503 => {
            let mut resp = (
                StatusCode::SERVICE_UNAVAILABLE,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                "<html><body>Service temporarily gated</body></html>",
            )
                .into_response();
            resp.headers_mut().insert(
                HeaderName::from_static("cf-mitigated"),
                HeaderValue::from_static("challenge"),
            );
            resp
        }
    }
}

const LOGIN_HTML: &str = r#"<!doctype html>
<html>
<head><title>Log In | Gradescope</title></head>
<body>
  <form action="/login" method="post">
    <input type="email" name="session[email]" />
    <input type="password" name="session[password]" />
  </form>
</body>
</html>"#;

async fn gs_login_page() -> Response {
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        LOGIN_HTML,
    )
        .into_response()
}

fn html_escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn gs_account(State(state): State<Arc<MockGradescopeState>>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }

    let profile_props = html_escape_attr(
        &json!({
            "current_user": {
                "id": 424242,
                "name": "Ada Lovelace",
                "email": "ada@northstate.edu"
            }
        })
        .to_string(),
    );

    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <title>Your Courses | Gradescope</title>
</head>
<body>
  <div data-react-class="SidebarProfile" data-react-props="{profile_props}"></div>
  <nav class="sidebar">
    <a href="/account/edit">Account</a>
    <a href="/logout">Log Out</a>
  </nav>
  <main>
    <h1 class="pageHeading">Instructor Courses</h1>
    <div class="courseList">
      <div class="courseList--term">Fall 2025</div>
      <div class="courseList--coursesForTerm">
        <a class="courseBox" href="/courses/999001">
          <h3 class="courseBox--shortname">CS 1332 TA</h3>
          <div class="courseBox--name">Data Structures &amp; Algorithms (Teaching Staff)</div>
          <div class="courseBox--assignments">14 assignments</div>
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
          <div class="courseBox--assignments">4 assignments</div>
        </a>
        <a class="courseBox" href="/courses/701002">
          <h3 class="courseBox--shortname">CS 6250</h3>
          <div class="courseBox--name">Computer Networks</div>
          <div class="courseBox--assignments">2 assignments</div>
        </a>
      </div>
      <div class="courseList--term">Spring 2025</div>
      <div class="courseList--coursesForTerm">
        <a class="courseBox" href="/courses/601003">
          <h3 class="courseBox--shortname">MATH 3012</h3>
          <div class="courseBox--name">Applied Combinatorics</div>
          <div class="courseBox--assignments">10 assignments</div>
        </a>
      </div>
    </div>
  </main>
</body>
</html>"#
    );

    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

async fn gs_course_page(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path(course_id): Path<String>,
) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }

    match course_id.as_str() {
        "701001" => {
            let html = r#"<!doctype html>
<html>
<head><title>CS 4510 | Gradescope</title></head>
<body>
  <h1 class="pageHeading">CS 4510</h1>
  <table id="assignments-student-table" class="table">
    <thead>
      <tr><th>Name</th><th>Status</th><th>Due Date</th></tr>
    </thead>
    <tbody>
      <tr>
        <th class="table--primaryLink">
          <a href="/courses/701001/assignments/801001/submissions/901001">HW 1</a>
        </th>
        <td class="submissionStatus">
          <div class="submissionStatus--score">92.0 / 100.0</div>
        </td>
        <td>
          <time class="submissionTimeChart--dueDate" datetime="2025-09-15T23:59:00-04:00">Sep 15 at 11:59PM</time>
          <time class="submissionTimeChart--lateDueDate" datetime="2025-09-17T23:59:00-04:00">Sep 17 at 11:59PM</time>
        </td>
      </tr>
      <tr>
        <th class="table--primaryLink">
          <a href="/courses/701001/assignments/801002/submissions/901002">Project 1</a>
        </th>
        <td class="submissionStatus">
          <div class="submissionStatus--score">88.5 / 100.0</div>
        </td>
        <td>
          <time class="submissionTimeChart--dueDate" datetime="2025-10-01T23:59:00-04:00">Oct 01 at 11:59PM</time>
        </td>
      </tr>
      <tr>
        <th class="table--primaryLink">
          <a href="/courses/701001/assignments/801003/submissions/901003">HW 2</a>
        </th>
        <td class="submissionStatus">
          <div class="submissionStatus--text">Submitted</div>
        </td>
        <td>
          <time class="submissionTimeChart--dueDate" datetime="2025-10-15T23:59:00-04:00">Oct 15 at 11:59PM</time>
        </td>
      </tr>
      <tr>
        <th class="table--primaryLink">
          <button data-assignment-id="801004" data-post-url="/courses/701001/assignments/801004/submissions">HW 3</button>
        </th>
        <td class="submissionStatus">
          <div class="submissionStatus--text">No Submission</div>
        </td>
        <td>
          <time class="submissionTimeChart--dueDate" datetime="2025-11-01T23:59:00-04:00">Nov 01 at 11:59PM</time>
        </td>
      </tr>
    </tbody>
  </table>
</body>
</html>"#;
            (
                StatusCode::OK,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                html,
            )
                .into_response()
        }
        "701002" => {
            // React-rendered assignment table (tests `[data-react-props]` course parsing fallback).
            let table_props = html_escape_attr(
                &json!({
                    "table_data": [
                        {
                            "id": "assignment_802001",
                            "title": "Spanning Tree Protocol Lab",
                            "status": "Graded",
                            "score": 96.0,
                            "max_score": 100.0,
                            "active_submission_id": 902001,
                            "submission_url": "/courses/701002/assignments/802001/submissions/902001",
                            "submission_window": {
                                "due_date": "2025-09-22T23:59:00Z",
                                "hard_due_date": "2025-09-24T23:59:00Z"
                            }
                        },
                        {
                            "id": "assignment_802002",
                            "title": "BGP Hijacking Lab",
                            "status": "No Submission",
                            "max_score": 100.0,
                            "due_date": "2025-10-20T23:59:00Z"
                        }
                    ]
                })
                .to_string(),
            );
            let html = format!(
                r#"<!doctype html><html><body>
                <h1 class="pageHeading">CS 6250</h1>
                <div data-react-class="AssignmentsTable" data-react-props="{table_props}"></div>
                </body></html>"#
            );
            (
                StatusCode::OK,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                html,
            )
                .into_response()
        }
        _ => (StatusCode::NOT_FOUND, "Course not found").into_response(),
    }
}

async fn gs_submission_page(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path((course_id, assignment_id, submission_segment)): Path<(String, String, String)>,
) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }

    // Handle `.pdf` route: `GET /courses/{cid}/assignments/{aid}/submissions/{sid}.pdf`
    // Redirects 302 to Mock S3 pre-signed URL so we verify cookie-free S3 redirect!
    if let Some(sid) = submission_segment.strip_suffix(".pdf") {
        if course_id == "701001" && assignment_id == "801001" && sid == "901001" {
            let location = format!(
                "{}/bucket/hw1_graded.pdf?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=secret_sig_graded_901001",
                state.s3_base_url
            );
            return (StatusCode::FOUND, [(LOCATION, location)]).into_response();
        }
        return (StatusCode::NOT_FOUND, "Graded PDF not available").into_response();
    }

    match (
        course_id.as_str(),
        assignment_id.as_str(),
        submission_segment.as_str(),
    ) {
        ("701001", "801001", "901001") => {
            let omit_graded = state
                .runtime
                .read()
                .expect("runtime read lock")
                .omit_graded_pdf_link_for_hw1;

            let props = html_escape_attr(
                &json!({
                    "assignment": {
                        "id": 801001,
                        "title": "HW 1",
                        "total_points": 100.0
                    },
                    "submission": {
                        "id": 901001,
                        "score": 92.0,
                        "created_at": "2025-09-15T21:14:00Z",
                        "student_name": "Ada Lovelace",
                        "student_email": "ada@northstate.edu"
                    },
                    "pdf_attachment": {
                        "url": "/courses/701001/assignments/801001/submissions/901001/original.pdf"
                    },
                    "outline": [
                        { "id": 11, "title": "Q1: DFA Construction", "weight": 50.0 },
                        { "id": 12, "title": "Q2: Pumping Lemma", "weight": 50.0 }
                    ],
                    "rubric_item_evaluations": {
                        "501": true,
                        "502": true,
                        "503": false,
                        "504": true
                    },
                    "rubric_items": [
                        {
                            "id": 501,
                            "question_id": 11,
                            "description": "Correct DFA transition table",
                            "weight": 50.0,
                            "applied": true
                        },
                        {
                            "id": 502,
                            "question_id": 11,
                            "description": "Missing unreachable state pruning",
                            "weight": -5.0,
                            "applied": true
                        },
                        {
                            "id": 503,
                            "question_id": 12,
                            "description": "Wrong string chosen for pumping lemma",
                            "weight": -20.0,
                            "applied": false
                        },
                        {
                            "id": 504,
                            "question_id": 12,
                            "description": "Incomplete base case justification",
                            "weight": -3.0
                        }
                    ],
                    "evaluations": [
                        {
                            "question_id": 12,
                            "comments": [
                                {
                                    "author": "TA Alice",
                                    "body": "Nice reduction proof on Q2(b), just clarify the pumping length p."
                                }
                            ]
                        }
                    ],
                    "regrade_requests": [
                        {
                            "question_id": 12,
                            "status": "completed",
                            "created_at": "2025-09-20T14:30:00Z",
                            "student_comment": "I stated p = n + 1 on page 3 line 4.",
                            "staff_response": "Good catch, restored 2 points on Q2."
                        }
                    ]
                })
                .to_string(),
            );

            let graded_link_html = if omit_graded {
                ""
            } else {
                r#"<a class="actionBar--action" href="/courses/701001/assignments/801001/submissions/901001.pdf?download=1">Download Graded Copy</a>"#
            };

            let html = format!(
                r#"<!doctype html>
<html>
<head><title>HW 1 | Gradescope</title></head>
<body>
  <div class="submissionOutlineHeader">
    <h1 class="submissionOutlineHeader--assignmentTitle">HW 1</h1>
    <div class="submissionOutlineHeader--totalPoints">92.0 / 100.0</div>
  </div>
  <div class="actionBar">
    {graded_link_html}
    <a class="actionBar--action" href="/courses/701001/assignments/801001/submissions/901001/original.pdf">Download Original</a>
  </div>
  <div class="submissionOutline" data-react-class="SubmissionGraded" data-react-props="{props}"></div>
</body>
</html>"#
            );

            (
                StatusCode::OK,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                html,
            )
                .into_response()
        }
        ("701001", "801002", "901002") => {
            let props = html_escape_attr(
                &json!({
                    "assignment": {
                        "id": 801002,
                        "title": "Project 1",
                        "total_points": 100.0
                    },
                    "submission": {
                        "id": 901002,
                        "score": 88.5,
                        "created_at": "2025-10-01T19:45:00Z",
                        "student_name": "Ada Lovelace",
                        "student_email": "ada@northstate.edu"
                    },
                    "download_url": "/courses/701001/assignments/801002/submissions/901002/download",
                    "results_url": "/courses/701001/assignments/801002/submissions/901002/results.json",
                    "files": [
                        {
                            "path": "main.py",
                            "download_url": "/courses/701001/assignments/801002/submissions/901002/files/main.py",
                            "size_bytes": PROJECT1_MAIN_PY.len()
                        },
                        {
                            "path": "dfa.py",
                            "download_url": "/courses/701001/assignments/801002/submissions/901002/files/dfa.py",
                            "size_bytes": PROJECT1_DFA_PY.len()
                        }
                    ]
                })
                .to_string(),
            );

            let html = format!(
                r#"<!doctype html>
<html>
<head><title>Project 1 | Gradescope</title></head>
<body>
  <div class="programmingSubmission">
    <h1 class="submissionOutlineHeader--assignmentTitle">Project 1</h1>
    <div class="actionBar">
      <a class="actionBar--action" href="/courses/701001/assignments/801002/submissions/901002/download">Download Submission</a>
      <a href="/courses/701001/assignments/801002/submissions/901002/results.json">Autograder JSON</a>
      <a href="/courses/701001/assignments/801002/submissions/901002/files/main.py">main.py</a>
    </div>
    <div data-react-class="ProgrammingAssignmentSubmissionViewer" data-react-props="{props}"></div>
  </div>
</body>
</html>"#
            );

            (
                StatusCode::OK,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                html,
            )
                .into_response()
        }
        ("701002", "802001", "902001") => {
            // Programming submission with inline `results` directly in `data-react-props`.
            let props = html_escape_attr(
                &json!({
                    "assignment": {
                        "id": 802001,
                        "title": "Spanning Tree Protocol Lab",
                        "total_points": 100.0
                    },
                    "submission": {
                        "id": 902001,
                        "score": 96.0,
                        "created_at": "2025-09-22T20:10:00Z"
                    },
                    "results": {
                        "score": 96.0,
                        "max_score": 100.0,
                        "execution_time": 0.85,
                        "output": "All spanning tree topologies converged.",
                        "tests": [
                            {
                                "name": "test_simple_loop_topology",
                                "score": 50.0,
                                "max_score": 50.0,
                                "status": "passed",
                                "visibility": "visible"
                            },
                            {
                                "name": "test_tie_breaking_switch_id",
                                "score": 46.0,
                                "max_score": 50.0,
                                "status": "failed",
                                "output": "Tie-break failed on equal distance path.",
                                "visibility": "after_published"
                            }
                        ]
                    }
                })
                .to_string(),
            );
            let html = format!(
                r#"<!doctype html><html><body>
                <div data-react-class="ProgrammingAssignmentSubmissionViewer" data-react-props="{props}"></div>
                </body></html>"#
            );
            (
                StatusCode::OK,
                [(CONTENT_TYPE, "text/html; charset=utf-8")],
                html,
            )
                .into_response()
        }
        _ => (StatusCode::NOT_FOUND, "Submission not found").into_response(),
    }
}

async fn gs_download_original_pdf(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path((course_id, assignment_id, submission_id)): Path<(String, String, String)>,
) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }
    if course_id == "701001" && assignment_id == "801001" && submission_id == "901001" {
        let location = format!(
            "{}/bucket/hw1_original.pdf?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=secret_sig_orig_901001",
            state.s3_base_url
        );
        return (StatusCode::FOUND, [(LOCATION, location)]).into_response();
    }
    (StatusCode::NOT_FOUND, "Original PDF not found").into_response()
}

async fn gs_download_code_zip(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path((course_id, assignment_id, submission_id)): Path<(String, String, String)>,
) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }
    if course_id == "701001" && assignment_id == "801002" && submission_id == "901002" {
        let location = format!(
            "{}/bucket/project1_code.zip?X-Amz-Signature=secret_sig_zip_901002",
            state.s3_base_url
        );
        return (StatusCode::FOUND, [(LOCATION, location)]).into_response();
    }
    (StatusCode::NOT_FOUND, "Code archive not found").into_response()
}

async fn gs_results_json(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path((course_id, assignment_id, submission_id)): Path<(String, String, String)>,
) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }
    if course_id == "701001" && assignment_id == "801002" && submission_id == "901002" {
        let payload = json!({
            "score": 88.5,
            "max_score": 100.0,
            "execution_time": 1.42,
            "output": "Compiled cleanly with Python 3.11",
            "tests": [
                {
                    "name": "test_dfa_accepts",
                    "score": 40.0,
                    "max_score": 40.0,
                    "status": "passed",
                    "visibility": "visible"
                },
                {
                    "name": "test_nfa_to_dfa",
                    "score": 38.5,
                    "max_score": 40.0,
                    "status": "failed",
                    "output": "Epsilon closure missed nested transition on test 4.",
                    "visibility": "visible"
                },
                {
                    "name": "test_minimization_edge_case",
                    "score": 10.0,
                    "max_score": 20.0,
                    "status": "failed",
                    "output": "Expected 2 equivalence classes, got 3.",
                    "visibility": "after_due_date"
                }
            ]
        });
        return (
            StatusCode::OK,
            [(CONTENT_TYPE, "application/json; charset=utf-8")],
            payload.to_string(),
        )
            .into_response();
    }
    (StatusCode::NOT_FOUND, "results.json not found").into_response()
}

async fn gs_download_individual_file(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path((course_id, assignment_id, submission_id, filename)): Path<(
        String,
        String,
        String,
        String,
    )>,
) -> Response {
    if let Err(resp) = check_gradescope_auth_and_limits(&state, &headers) {
        return *resp;
    }
    if course_id == "701001" && assignment_id == "801002" && submission_id == "901002" {
        return match filename.as_str() {
            "main.py" => (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, "text/x-python; charset=utf-8"),
                    (CONTENT_DISPOSITION, "attachment; filename=\"main.py\""),
                ],
                PROJECT1_MAIN_PY.as_bytes().to_vec(),
            )
                .into_response(),
            "dfa.py" => (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, "text/x-python; charset=utf-8"),
                    (CONTENT_DISPOSITION, "attachment; filename=\"dfa.py\""),
                ],
                PROJECT1_DFA_PY.as_bytes().to_vec(),
            )
                .into_response(),
            _ => (StatusCode::NOT_FOUND, "Source file not found").into_response(),
        };
    }
    (StatusCode::NOT_FOUND, "Source file not found").into_response()
}

// ============================================================================
// Mock S3 Server (Strict Credential Leak Detector!)
// ============================================================================

fn build_s3_router(state: Arc<MockGradescopeState>) -> Router {
    Router::new()
        .route("/bucket/{object_name}", get(s3_get_object))
        .with_state(state)
}

async fn s3_get_object(
    State(state): State<Arc<MockGradescopeState>>,
    headers: HeaderMap,
    Path(object_name): Path<String>,
) -> Response {
    state.s3_requests.fetch_add(1, Ordering::SeqCst);

    // STRICT SECURITY INVARIANT: External S3 must NEVER receive Cookie or Authorization headers!
    if headers.contains_key(COOKIE) || headers.contains_key(AUTHORIZATION) {
        state
            .s3_credential_leak_detected
            .store(true, Ordering::SeqCst);
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "SECURITY VIOLATION: Gradescope credentials leaked to external S3 storage host",
        )
            .into_response();
    }

    match object_name.as_str() {
        "hw1_graded.pdf" => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/pdf"),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"HW_1_Graded_Copy.pdf\"",
                ),
            ],
            state.hw1_graded_pdf.clone(),
        )
            .into_response(),
        "hw1_original.pdf" => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/pdf"),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"HW_1_Original.pdf\"",
                ),
            ],
            state.hw1_original_pdf.clone(),
        )
            .into_response(),
        "project1_code.zip" => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "application/zip"),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"project1_submission.zip\"",
                ),
            ],
            state.project1_zip.clone(),
        )
            .into_response(),
        _ => (StatusCode::NOT_FOUND, "S3 object not found").into_response(),
    }
}
