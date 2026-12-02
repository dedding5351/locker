mod common;

use common::mock_canvas::{
    ExpiryMode, LockedJournalMode, MockCanvasConfig, MockCanvasHarness, RateLimitMode,
};
use locker_lib::auth::{
    probe_sso_candidate, verify_and_store_cookies, verify_and_store_pat, CredentialStore,
    MemoryCredentialStore, SsoProbeOutcome, StoredCookie, StoredCredential,
};
use locker_lib::canvas::{is_http_not_found, CanvasClient, CanvasClientConfig};
use locker_lib::error::LockerErrorCode;
use locker_lib::models::{AuthMethod, EnrollmentState};

fn fast_test_client_config() -> CanvasClientConfig {
    CanvasClientConfig {
        allow_localhost_http: true,
        initial_backoff_ms: 10,
        max_backoff_ms: 50,
        rate_limit_min_jitter_ms: 5,
        rate_limit_max_jitter_ms: 15,
        ..CanvasClientConfig::default()
    }
}

#[tokio::test]
async fn cookie_auth_strips_xssi_prefix_and_verifies_user() {
    let harness = MockCanvasHarness::start_default().await;
    let store = MemoryCredentialStore::new();

    let cookies = vec![StoredCookie {
        name: "canvas_session".into(),
        value: "valid_session".into(),
        domain: Some("127.0.0.1".into()),
        path: Some("/".into()),
        secure: false,
        http_only: true,
        expires_at: None,
    }];

    let verified = verify_and_store_cookies(&harness.canvas_base_url, cookies, &store, true)
        .await
        .expect("cookie verification should succeed");

    assert_eq!(verified.auth_method, AuthMethod::SsoCookie);
    assert_eq!(verified.base_url, harness.canvas_base_url);
    assert_eq!(verified.user.id, 42);
    assert_eq!(verified.user.name, "Ada Lovelace");
    assert_eq!(verified.user.best_email(), Some("ada@university.edu"));

    let stored = store
        .load(&verified.institution_id)
        .expect("load credential")
        .expect("credential persisted");
    assert_eq!(stored.auth_method(), AuthMethod::SsoCookie);
}

#[tokio::test]
async fn pat_auth_verifies_and_rejects_invalid_tokens() {
    let harness = MockCanvasHarness::start_default().await;
    let store = MemoryCredentialStore::new();

    // Reject empty or newline-bearing PATs before hitting network.
    let err_empty = verify_and_store_pat(&harness.canvas_base_url, "   ", &store, true)
        .await
        .expect_err("empty PAT must fail");
    assert_eq!(err_empty.code(), LockerErrorCode::InvalidInput);

    let err_nl = verify_and_store_pat(&harness.canvas_base_url, "tok\r\nX-Inject: 1", &store, true)
        .await
        .expect_err("newline PAT must fail");
    assert_eq!(err_nl.code(), LockerErrorCode::InvalidInput);

    // Invalid token returns AuthRequired and does NOT persist.
    let err_bad = verify_and_store_pat(&harness.canvas_base_url, "wrong_pat", &store, true)
        .await
        .expect_err("invalid PAT must return AuthRequired");
    assert_eq!(err_bad.code(), LockerErrorCode::AuthRequired);
    assert!(store.is_empty());

    // Valid PAT succeeds and persists to store.
    let verified = verify_and_store_pat(&harness.canvas_base_url, "valid_pat", &store, true)
        .await
        .expect("valid PAT should succeed");
    assert_eq!(verified.auth_method, AuthMethod::Pat);
    assert_eq!(verified.user.id, 42);
    assert_eq!(verified.user.name, "Ada Lovelace");
    assert_eq!(store.len(), 1);
}

#[tokio::test]
async fn pagination_follows_link_next_across_multiple_pages() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        courses_page_size: 2,
        files_page_size: 2,
        ..MockCanvasConfig::default()
    })
    .await;

    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build canvas client");

    // 3 courses across 2 terms with page_size=2 -> 2 pages.
    let courses = client.list_courses().await.expect("list paginated courses");
    assert_eq!(courses.len(), 3);
    assert_eq!(courses[0].id, 101);
    assert_eq!(courses[0].display_code(), "CS 101");
    assert_eq!(courses[0].term_name(), "2025 Fall");
    assert_eq!(
        courses[0].derived_enrollment_state(),
        EnrollmentState::Active
    );
    assert_eq!(courses[0].instructor_names(), vec!["Prof. Grace Hopper"]);

    assert_eq!(courses[1].id, 204);
    assert_eq!(courses[1].display_code(), "PHIL 204");
    assert_eq!(
        courses[1].derived_enrollment_state(),
        EnrollmentState::Active
    );

    assert_eq!(courses[2].id, 240);
    assert_eq!(courses[2].display_code(), "MATH 240");
    assert_eq!(courses[2].term_name(), "2025 Spring");
    assert_eq!(
        courses[2].derived_enrollment_state(),
        EnrollmentState::Completed
    );

    // 3 files in CS 101 with page_size=2 -> 2 pages.
    let files = client.list_files(101).await.expect("list paginated files");
    assert_eq!(files.len(), 3);
    let ids: Vec<i64> = files.iter().map(|f| f.id).collect();
    assert_eq!(ids, vec![5001, 5002, 5003]);
}

#[tokio::test]
async fn rate_limit_429_and_403_bursts_recover_with_backoff() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        rate_limit_burst_count: 2,
        rate_limit_mode: RateLimitMode::TooManyRequests429,
        rate_limit_remaining: 110.0,
        ..MockCanvasConfig::default()
    })
    .await;

    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build canvas client");

    let user = client
        .get_current_user()
        .await
        .expect("should recover after 2x 429 responses");
    assert_eq!(user.id, 42);
    assert_eq!(client.last_rate_limit_remaining(), Some(110.0));
    assert!(harness.canvas_request_count() >= 3);

    // Now test Canvas's quirky `403 Forbidden (Rate Limit Exceeded)` burst.
    harness.set_rate_limit_burst(2, RateLimitMode::ForbiddenRateLimit403);
    let courses = client
        .list_courses()
        .await
        .expect("should recover after 2x 403 Rate Limit Exceeded responses");
    assert_eq!(courses.len(), 3);
}

#[tokio::test]
async fn hidden_files_tab_returns_non_retryable_forbidden_while_direct_file_api_succeeds() {
    let harness = MockCanvasHarness::start_default().await;
    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build canvas client");

    let before_count = harness.canvas_request_count();
    let files_err = client
        .list_files(204)
        .await
        .expect_err("PHIL 204 /files must return 403 Forbidden");
    assert_eq!(files_err.code(), LockerErrorCode::CanvasForbidden);
    // Non-retryable 403 must NOT retry 5 times.
    assert_eq!(harness.canvas_request_count() - before_count, 1);

    let folders_err = client
        .list_folders(204)
        .await
        .expect_err("PHIL 204 /folders must return 403 Forbidden");
    assert_eq!(folders_err.code(), LockerErrorCode::CanvasForbidden);

    // Embedded files discovered in page HTML / modules still resolve cleanly via /api/v1/files/:id.
    let page = client
        .get_page(204, "week-1-primary-texts")
        .await
        .expect("fetch PHIL 204 page");
    let body = page.body.as_deref().unwrap_or("");
    assert!(body.contains("/courses/204/files/9001"));
    assert!(body.contains("/files/9002/download?verifier=abc"));

    let f9001 = client.get_file(9001).await.expect("get hidden file 9001");
    let f9002 = client.get_file(9002).await.expect("get hidden file 9002");
    assert_eq!(f9001.display_name, "Gettier Problem.pdf");
    assert_eq!(f9002.display_name, "Descartes Meditations.pdf");

    let dl1 = client
        .download_canvas_file(f9001.url.as_deref().unwrap())
        .await
        .expect("download hidden file 9001");
    let dl2 = client
        .download_canvas_file(f9002.url.as_deref().unwrap())
        .await
        .expect("download hidden file 9002");

    let text1 = pdf_extract::extract_text_from_mem(&dl1.bytes).expect("extract 9001 pdf text");
    let text2 = pdf_extract::extract_text_from_mem(&dl2.bytes).expect("extract 9002 pdf text");
    assert!(text1.contains("Justified True Belief"));
    assert!(text2.contains("Method of Doubt"));
}

#[tokio::test]
async fn s3_download_redirect_strips_cookie_and_authorization_headers() {
    let harness = MockCanvasHarness::start_default().await;

    // 1) Cookie-authenticated Canvas download redirecting to Mock S3.
    let cookie_client =
        CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
            .expect("build cookie client");

    let downloaded = cookie_client
        .download_canvas_file("/courses/101/files/5001/download")
        .await
        .expect("S3 redirected download with cookie auth must succeed");

    assert!(downloaded
        .final_url
        .as_str()
        .starts_with(&harness.s3_base_url));
    assert_eq!(downloaded.content_type.as_deref(), Some("application/pdf"));
    assert!(!harness.s3_credential_leak_detected());
    assert_eq!(harness.s3_request_count(), 1);

    let extracted =
        pdf_extract::extract_text_from_mem(&downloaded.bytes).expect("extract slides.pdf text");
    assert!(
        extracted.contains("Systems Architecture"),
        "unexpected extracted PDF text: {extracted}"
    );

    // 2) PAT-authenticated Canvas download streaming via download_canvas_file_to_writer.
    let pat_client = CanvasClient::with_config(harness.pat_credential(), fast_test_client_config())
        .expect("build pat client");

    let mut sink = Vec::new();
    let meta = pat_client
        .download_canvas_file_to_writer("/courses/101/files/5001/download", &mut sink)
        .await
        .expect("S3 redirected streaming download with PAT must succeed");

    assert_eq!(meta.bytes_written as usize, downloaded.bytes.len());
    assert_eq!(sink, downloaded.bytes);
    assert!(!harness.s3_credential_leak_detected());
    assert_eq!(harness.s3_request_count(), 2);

    // 3) Sanity check: verify the Mock S3 leak detector actually trips if a naive client leaks Cookie.
    let leaky_http = reqwest::Client::new();
    let leak_resp = leaky_http
        .get(format!("{}/bucket/slides.pdf", harness.s3_base_url))
        .header("Cookie", "canvas_session=leaked")
        .send()
        .await
        .expect("raw leak probe");
    assert_eq!(
        leak_resp.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(harness.s3_credential_leak_detected());
}

#[tokio::test]
async fn detects_session_expiry_across_401_302_and_html_and_recovers_after_refresh() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        expire_after_n_requests: Some(2),
        expiry_mode: ExpiryMode::Unauthorized401,
        ..MockCanvasConfig::default()
    })
    .await;

    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build client");

    // First 2 requests succeed.
    assert_eq!(client.get_current_user().await.unwrap().id, 42);
    assert_eq!(client.get_course_with_syllabus(101).await.unwrap().id, 101);

    // 3rd request triggers 401 -> AuthRequired.
    let err_401 = client
        .get_current_user()
        .await
        .expect_err("3rd request must expire with 401");
    assert_eq!(err_401.code(), LockerErrorCode::AuthRequired);

    // Switch to 302 -> /login/saml -> AuthRequired.
    harness.set_expiry_mode(ExpiryMode::SsoRedirect302);
    let err_302 = client
        .get_current_user()
        .await
        .expect_err("302 /login/saml must map to AuthRequired");
    assert_eq!(err_302.code(), LockerErrorCode::AuthRequired);

    // Switch to 200 text/html SSO page -> AuthRequired.
    harness.set_expiry_mode(ExpiryMode::HtmlLoginPage200);
    let err_html = client
        .get_current_user()
        .await
        .expect_err("200 text/html on /api/v1 must map to AuthRequired");
    assert_eq!(err_html.code(), LockerErrorCode::AuthRequired);

    // Refresh session on mock server and build a client with the refreshed token -> recovers!
    harness.refresh_session_token("fresh_session_v2");
    let refreshed_client = CanvasClient::with_config(
        harness.cookie_credential_with_token("fresh_session_v2"),
        fast_test_client_config(),
    )
    .expect("build refreshed client");
    assert_eq!(refreshed_client.get_current_user().await.unwrap().id, 42);
}

#[tokio::test]
async fn exercises_all_typed_endpoints_and_mock_fixtures() {
    let harness = MockCanvasHarness::start_default().await;
    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build client");

    // Course + Syllabus
    let course = client
        .get_course_with_syllabus(101)
        .await
        .expect("get course 101");
    assert!(course
        .syllabus_body
        .as_deref()
        .unwrap_or("")
        .contains("/courses/101/files/5003"));

    // Modules + Module Items
    let modules = client.list_modules(101).await.expect("list modules");
    assert_eq!(modules.len(), 2);
    assert_eq!(modules[0].items.len(), 5);
    let fallback_items = client
        .list_module_items(101, 10101)
        .await
        .expect("list module items");
    assert_eq!(fallback_items.len(), 5);

    // Pages + 5-link Deep Reading Page
    let pages = client.list_pages(101).await.expect("list pages");
    assert_eq!(pages.len(), 2);
    let week4 = client
        .get_page(101, "week-4-readings")
        .await
        .expect("get week-4-readings");
    let week4_body = week4.body.as_deref().unwrap_or("");
    assert!(week4_body.contains(&format!(
        "{}/courses/101/files/5002",
        harness.canvas_base_url
    )));
    assert!(week4_body.contains(&format!(
        "{}/papers/attention.pdf",
        harness.external_base_url
    )));
    assert!(week4_body.contains(&format!(
        "{}/articles/memory-hierarchy",
        harness.external_base_url
    )));
    assert!(week4_body.contains(&format!("{}/journal/locked", harness.external_base_url)));
    assert!(
        week4_body.contains("https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123")
    );

    // Folders & HEAD
    let folders = client.list_folders(101).await.expect("list folders");
    assert_eq!(folders.len(), 2);
    let head = client
        .head("/courses/101/files/5002/download")
        .await
        .expect("head file 5002");
    assert_eq!(head.status, 200);
    assert_eq!(head.content_type.as_deref(), Some("application/pdf"));

    // Assignments + Student Submissions + Rubrics + Comments + Attachment Downloads
    let assignments = client
        .list_assignments_with_submissions(101)
        .await
        .expect("list assignments");
    assert_eq!(assignments.len(), 3);

    let hw1 = &assignments[0];
    assert_eq!(hw1.rubric.len(), 2);
    let sub1 = hw1.submission.as_ref().expect("hw1 submission");
    assert_eq!(sub1.score, Some(94.0));
    assert_eq!(sub1.attachments.len(), 2);
    assert_eq!(sub1.submission_comments.len(), 2);
    assert!(sub1
        .rubric_assessment
        .as_ref()
        .unwrap()
        .contains_key("crit_correctness"));

    let self_sub = client
        .get_self_submission(101, 1001)
        .await
        .expect("get self submission");
    assert_eq!(self_sub.id, sub1.id);

    // Download student's submitted allocator.c and S3-redirected report.pdf
    let allocator_dl = client
        .download_canvas_file(sub1.attachments[0].url.as_deref().unwrap())
        .await
        .expect("download allocator.c");
    assert!(String::from_utf8_lossy(&allocator_dl.bytes).contains("locker_malloc"));

    let report_dl = client
        .download_canvas_file(sub1.attachments[1].url.as_deref().unwrap())
        .await
        .expect("download report.pdf via S3");
    assert!(!harness.s3_credential_leak_detected());
    let report_text =
        pdf_extract::extract_text_from_mem(&report_dl.bytes).expect("extract report.pdf text");
    assert!(report_text.contains("boundary-tag coalescing"));

    let hw2 = &assignments[1];
    assert_eq!(
        hw2.submission.as_ref().unwrap().submission_type.as_deref(),
        Some("online_text_entry")
    );
    assert!(hw2
        .submission
        .as_ref()
        .unwrap()
        .body
        .as_deref()
        .unwrap()
        .contains("row-major"));

    let hw3 = &assignments[2];
    assert_eq!(
        hw3.submission.as_ref().unwrap().workflow_state.as_deref(),
        Some("unsubmitted")
    );

    // Announcements, Discussions (nested view), Quizzes
    let announcements = client
        .list_announcements(101)
        .await
        .expect("list announcements");
    assert_eq!(announcements.len(), 1);
    assert!(announcements[0].is_announcement);

    let topics = client
        .list_discussion_topics(101)
        .await
        .expect("list discussions");
    assert_eq!(topics.len(), 1);
    let view = client
        .get_discussion_view(101, 3001)
        .await
        .expect("get discussion view");
    assert_eq!(view.participants.len(), 2);
    assert_eq!(view.view.len(), 1);
    assert_eq!(view.view[0].replies.len(), 1);

    let quizzes = client.list_quizzes(101).await.expect("list quizzes");
    assert_eq!(quizzes.len(), 1);
    let quiz_404 = client
        .list_quizzes(204)
        .await
        .expect_err("PHIL 204 quizzes disabled");
    assert!(is_http_not_found(&quiz_404));
}

#[tokio::test]
async fn mock_external_web_server_serves_valid_pdf_article_png_and_locked_journal() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        locked_journal_mode: LockedJournalMode::Forbidden403,
        ..MockCanvasConfig::default()
    })
    .await;

    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1) /papers/attention.pdf -> valid searchable PDF containing "scaled dot-product attention"
    let pdf_resp = http
        .get(format!(
            "{}/papers/attention.pdf",
            harness.external_base_url
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(pdf_resp.status(), reqwest::StatusCode::OK);
    let pdf_bytes = pdf_resp.bytes().await.unwrap();
    let pdf_text = pdf_extract::extract_text_from_mem(&pdf_bytes).expect("extract attention.pdf");
    assert!(
        pdf_text.contains("scaled dot-product attention"),
        "expected searchable phrase in attention.pdf, got: {pdf_text}"
    );

    // 2) /articles/memory-hierarchy -> rich HTML with nav, aside, script, article prose & inline image
    let html_resp = http
        .get(format!(
            "{}/articles/memory-hierarchy",
            harness.external_base_url
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(html_resp.status(), reqwest::StatusCode::OK);
    let html = html_resp.text().await.unwrap();
    assert!(html.contains("<nav"));
    assert!(html.contains("<aside"));
    assert!(html.contains("<script>"));
    assert!(html.contains("<article>"));
    assert!(html.contains(r#"src="/images/cache-diagram.png""#));
    assert!(html.len() > 500);

    // 3) /images/cache-diagram.png -> valid PNG signature
    let png_resp = http
        .get(format!(
            "{}/images/cache-diagram.png",
            harness.external_base_url
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(png_resp.status(), reqwest::StatusCode::OK);
    let png_bytes = png_resp.bytes().await.unwrap();
    assert_eq!(
        &png_bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    );

    // 4) /journal/locked -> 403 Forbidden
    let locked_resp = http
        .get(format!("{}/journal/locked", harness.external_base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(locked_resp.status(), reqwest::StatusCode::FORBIDDEN);

    // 5) Login redirect variant
    let redirect_harness = MockCanvasHarness::start(MockCanvasConfig {
        locked_journal_mode: LockedJournalMode::LoginRedirect302,
        ..MockCanvasConfig::default()
    })
    .await;
    let redir_resp = http
        .get(format!(
            "{}/journal/locked",
            redirect_harness.external_base_url
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(redir_resp.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        redir_resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/login")
    );
}

#[test]
fn canvas_client_rejects_non_localhost_http_credentials() {
    let cred = StoredCredential::PersonalAccessToken {
        base_url: "http://canvas.school.edu".into(),
        token: "secret".into(),
    };
    let err = CanvasClient::new(cred).expect_err("non-localhost http must be rejected");
    assert_eq!(err.code(), LockerErrorCode::InvalidInput);
}

#[tokio::test]
async fn get_bytes_stream_streams_chunks_across_s3_redirect_without_leaking_credentials() {
    use futures::StreamExt;

    let harness = MockCanvasHarness::start_default().await;
    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build canvas client");

    let download = client
        .get_bytes_stream("/courses/101/files/5001/download")
        .await
        .expect("start streaming download");
    assert!(download
        .final_url
        .as_str()
        .starts_with(&harness.s3_base_url));

    let mut collected = Vec::new();
    let mut stream = download.into_bytes_stream();
    while let Some(chunk) = stream.next().await {
        collected.extend_from_slice(&chunk.expect("read stream chunk"));
    }

    assert!(!collected.is_empty());
    assert!(!harness.s3_credential_leak_detected());
    let text = pdf_extract::extract_text_from_mem(&collected).expect("extract streamed pdf");
    assert!(text.contains("Systems Architecture"));
}

#[tokio::test]
async fn sso_probe_adopts_redirected_canvas_origin_from_university_portal() {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use axum::http::StatusCode;
    use axum::response::Html;
    use axum::routing::get;
    use axum::Router;
    use url::Url;

    // 1. Start a simulated university portal (like `https://canvas.northstate.edu/`):
    //    serves HTML on `/` and 404 HTML on `/api/v1/users/self`.
    let portal_api_hits = Arc::new(AtomicUsize::new(0));
    let portal_hits_for_route = Arc::clone(&portal_api_hits);
    let portal_app = Router::new()
        .route(
            "/",
            get(|| async { Html("<h1>University Canvas Portal</h1>") }),
        )
        .route(
            "/api/v1/users/self",
            get(move || {
                let hits = Arc::clone(&portal_hits_for_route);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (StatusCode::NOT_FOUND, Html("<h1>404 Not Found</h1>"))
                }
            }),
        );
    let portal_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind portal listener");
    let portal_port = portal_listener.local_addr().unwrap().port();
    let portal_origin = Url::parse(&format!("http://127.0.0.1:{portal_port}")).unwrap();
    let portal_task = tokio::spawn(async move {
        axum::serve(portal_listener, portal_app).await.unwrap();
    });

    // 2. Start the real Canvas LMS host on a DIFFERENT origin (like `https://northstate.instructure.com/`).
    //    Bind on `localhost` while portal uses `127.0.0.1` so both origins AND hostnames differ!
    let harness = MockCanvasHarness::start_default().await;
    let canvas_port = Url::parse(&harness.canvas_base_url)
        .unwrap()
        .port()
        .unwrap();
    let canvas_origin_str = format!("http://localhost:{canvas_port}");
    let canvas_courses_url = Url::parse(&format!("{canvas_origin_str}/courses")).unwrap();
    let canvas_login_url = Url::parse(&format!("{canvas_origin_str}/login/saml")).unwrap();

    let mut failed_fingerprints = HashSet::new();

    // Step A: Still on portal with a stray `log_session_id` cookie -> portal returns 404 -> Pending,
    // and repeating the poll does NOT spam the portal again because `(origin, cookies)` is cached.
    let portal_cookies = vec![StoredCookie {
        name: "log_session_id".into(),
        value: "portal_cookie".into(),
        domain: Some("127.0.0.1".into()),
        path: Some("/".into()),
        secure: false,
        http_only: true,
        expires_at: None,
    }];
    let first_portal = probe_sso_candidate(
        &portal_origin,
        &portal_origin,
        &portal_cookies,
        true,
        true,
        &mut failed_fingerprints,
    )
    .await
    .expect("portal probe should not error");
    assert!(matches!(first_portal, SsoProbeOutcome::Pending));
    assert_eq!(portal_api_hits.load(Ordering::SeqCst), 1);

    let second_portal = probe_sso_candidate(
        &portal_origin,
        &portal_origin,
        &portal_cookies,
        true,
        true,
        &mut failed_fingerprints,
    )
    .await
    .expect("cached portal probe should not error");
    assert!(matches!(second_portal, SsoProbeOutcome::Pending));
    assert_eq!(
        portal_api_hits.load(Ordering::SeqCst),
        1,
        "failed portal origin+cookie fingerprint must not be re-probed"
    );

    // Step B: Navigating through Canvas `/login/saml` stays Pending even with cookies.
    let pre_sso_jar = vec![
        portal_cookies[0].clone(),
        StoredCookie {
            name: "canvas_session".into(),
            value: "anonymous_pre_sso".into(),
            domain: Some("localhost".into()),
            path: Some("/".into()),
            secure: false,
            http_only: true,
            expires_at: None,
        },
    ];
    let on_login = probe_sso_candidate(
        &canvas_login_url,
        &portal_origin,
        &pre_sso_jar,
        true,
        true,
        &mut failed_fingerprints,
    )
    .await
    .expect("login path probe");
    assert!(matches!(on_login, SsoProbeOutcome::Pending));

    // Step C: Landed on Canvas `/courses` with pre-SSO anonymous cookie -> 401 -> Pending.
    let pre_sso_courses = probe_sso_candidate(
        &canvas_courses_url,
        &portal_origin,
        &pre_sso_jar,
        true,
        true,
        &mut failed_fingerprints,
    )
    .await
    .expect("pre-sso courses probe");
    assert!(matches!(pre_sso_courses, SsoProbeOutcome::Pending));

    // Step D: Post-SSO authenticated cookie appears alongside portal + IdP cookies in the WebView jar.
    let post_sso_jar = vec![
        portal_cookies[0].clone(),
        StoredCookie {
            name: "idp_token".into(),
            value: "sso_secret".into(),
            domain: Some("sso.northstate.edu".into()),
            path: Some("/".into()),
            secure: true,
            http_only: true,
            expires_at: None,
        },
        StoredCookie {
            name: "canvas_session".into(),
            value: "valid_session".into(),
            domain: Some(".localhost".into()),
            path: Some("/".into()),
            secure: false,
            http_only: true,
            expires_at: None,
        },
    ];

    // Strict reconnect (`allow_origin_redirect = false`) still rejects mismatched origin.
    let strict_probe = probe_sso_candidate(
        &canvas_courses_url,
        &portal_origin,
        &post_sso_jar,
        false,
        true,
        &mut failed_fingerprints,
    )
    .await
    .expect("strict reconnect probe");
    assert!(matches!(strict_probe, SsoProbeOutcome::Pending));

    // New account sign-in (`allow_origin_redirect = true`) verifies and adopts the canonical Canvas origin!
    let verified_probe = probe_sso_candidate(
        &canvas_courses_url,
        &portal_origin,
        &post_sso_jar,
        true,
        true,
        &mut failed_fingerprints,
    )
    .await
    .expect("redirected SSO probe should succeed");

    match verified_probe {
        SsoProbeOutcome::Verified(result) => {
            let (verified, credential) = *result;
            assert_eq!(verified.base_url, canvas_origin_str);
            assert_eq!(verified.display_name, format!("localhost:{canvas_port}"));
            assert_eq!(verified.auth_method, AuthMethod::SsoCookie);
            assert_eq!(verified.user.id, 42);
            assert_eq!(verified.user.name, "Ada Lovelace");

            assert_eq!(credential.base_url(), canvas_origin_str);
            match credential {
                StoredCredential::SessionCookies { cookies, .. } => {
                    assert_eq!(cookies.len(), 1);
                    assert_eq!(cookies[0].name, "canvas_session");
                    assert_eq!(cookies[0].value, "valid_session");
                }
                other => panic!("expected SessionCookies credential, got {other:?}"),
            }
        }
        SsoProbeOutcome::Pending => {
            panic!("expected SSO probe to verify against redirected Canvas origin")
        }
    }

    portal_task.abort();
}

#[tokio::test]
async fn phase1_read_only_endpoints_and_expanded_fields_never_send_read_status() {
    let harness = MockCanvasHarness::start_default().await;
    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_client_config())
        .expect("build canvas client");

    // 1. /tabs & /visible_course_nav_tools (including Redirect Tool custom_fields.url)
    let tabs = client
        .list_course_tabs(101)
        .await
        .expect("list course tabs");
    assert!(tabs.iter().any(|t| {
        t.id == "context_external_tool_9901"
            && t.tab_type.as_deref() == Some("external")
            && t.full_url.as_deref() == Some("https://www.gradescope.com/courses/555111")
    }));
    assert!(tabs
        .iter()
        .any(|t| t.label == "Ed Discussion" && t.tab_type.as_deref() == Some("external")));

    let nav_tools = client
        .list_visible_course_nav_tools(101)
        .await
        .expect("list visible course nav tools");
    assert_eq!(nav_tools.len(), 2);
    let redirect_tool = nav_tools
        .iter()
        .find(|t| t.id == 9903)
        .expect("redirect tool 9903");
    assert_eq!(
        redirect_tool.resolved_launch_url().as_deref(),
        Some("https://cs101.university.edu/fall2025")
    );

    // 2. /assignment_groups
    let groups = client
        .list_assignment_groups(101)
        .await
        .expect("list assignment groups");
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].name, "Homework");
    assert_eq!(groups[1].name, "Labs");

    // 3. /front_page
    let front_page = client
        .get_front_page(204)
        .await
        .expect("get PHIL 204 front page");
    assert_eq!(front_page.url, "week-1-primary-texts");
    assert!(front_page.front_page);
    assert!(front_page
        .body
        .as_deref()
        .unwrap_or("")
        .contains("/courses/204/files/9001"));

    // 4. Assignments with submission_history, external_tool_tag_attributes, preview_url, comment attachments
    let assignments = client
        .list_assignments_with_submissions(101)
        .await
        .expect("list assignments");
    assert!(
        harness.seen_submission_history_include(),
        "assignments/submissions calls must request include[]=submission_history"
    );
    let hw1 = &assignments[0];
    assert_eq!(hw1.assignment_group_id, Some(301));
    let sub1 = hw1.submission.as_ref().expect("hw1 submission");
    assert_eq!(sub1.submission_history.len(), 1);
    assert!(sub1.attachments[0].preview_url.is_some());
    assert_eq!(sub1.submission_comments[1].attachments.len(), 1);
    assert_eq!(
        sub1.submission_comments[1].attachments[0].display_name,
        "graded_rubric_notes.pdf"
    );

    let hw3 = &assignments[2];
    let ext_attrs = hw3
        .external_tool_tag_attributes
        .as_ref()
        .expect("hw3 external_tool_tag_attributes");
    assert_eq!(
        ext_attrs.url.as_deref(),
        Some("https://www.gradescope.com/courses/555111/assignments/888111")
    );
    assert_eq!(ext_attrs.content_id, Some(9901));

    // 5. Discussion topic & entry attachments
    let anns = client
        .list_announcements(101)
        .await
        .expect("list announcements");
    assert_eq!(anns[0].attachments.len(), 1);
    assert_eq!(anns[0].attachments[0].id, Some(5091));

    let view = client
        .get_discussion_view(101, 3001)
        .await
        .expect("get discussion view");
    let reply_att = view.view[0].replies[0]
        .attachment
        .as_ref()
        .expect("reply 60002 attachment");
    assert_eq!(reply_att.id, Some(5092));
    assert_eq!(reply_att.display_name, "Benchmark Tips.pdf");

    // 6. Classic Quiz submissions + questions + 401 permission handling
    let qsubs = client
        .list_quiz_submissions(240, 7240)
        .await
        .expect("list quiz submissions");
    assert_eq!(qsubs.len(), 1);
    assert_eq!(qsubs[0].id, 97240);
    let questions = client
        .list_quiz_submission_questions(97240)
        .await
        .expect("list quiz submission questions");
    assert_eq!(questions.len(), 2);
    assert_eq!(
        questions[0].question_name.as_deref(),
        Some("Symmetric Eigenvalues")
    );

    let restricted_err = client
        .list_quiz_submissions(240, 7241)
        .await
        .expect_err("restricted quiz 7241 must return permission error");
    assert_eq!(restricted_err.code(), LockerErrorCode::CanvasForbidden);

    // Strict read-only runtime invariants across all calls
    assert!(!harness.forbidden_write_method_detected());
    assert!(!harness.forbidden_read_status_detected());
}

#[test]
fn canvas_module_contains_zero_write_http_methods() {
    let canvas_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/canvas");
    for entry in std::fs::read_dir(&canvas_dir).expect("read src/canvas") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("read canvas source file");
        for forbidden in [
            ".post(",
            ".put(",
            ".patch(",
            ".delete(",
            "Method::POST",
            "Method::PUT",
            "Method::PATCH",
            "Method::DELETE",
            "\"read_status\"",
        ] {
            assert!(
                !source.contains(forbidden),
                "Read-only violation: found `{forbidden}` in {}",
                path.display()
            );
        }
    }
}
