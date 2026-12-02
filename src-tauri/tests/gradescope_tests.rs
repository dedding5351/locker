mod common;

use std::io::{Cursor, Read};

use common::mock_gradescope::{
    CloudflareChallengeMode, GradescopeExpiryMode, MockGradescopeConfig, MockGradescopeHarness,
};
use locker_lib::auth::{StoredCookie, StoredCredential};
use locker_lib::connectors::gradescope::{
    has_gradescope_session_cookies, inspect_submission_dom_structure, is_cloudflare_error,
    parse_account_profile_html, parse_course_assignments_html, parse_student_courses_html,
    parse_submission_detail, render_gradescope_feedback_markdown, GradescopeClient,
    GradescopeClientConfig, GradescopeSubmissionKind, DEFAULT_GRADESCOPE_BASE_URL,
    GRADESCOPE_SESSION_COOKIE_NAME, GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME,
};
use locker_lib::error::LockerErrorCode;
use serde_json::json;
use zip::ZipArchive;

#[tokio::test]
async fn verify_session_and_student_vs_instructor_course_separation() {
    let harness = MockGradescopeHarness::start_default().await;
    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build gradescope client");

    let profile = client
        .verify_session()
        .await
        .expect("verify authenticated gradescope session");
    assert_eq!(profile.user_id.as_deref(), Some("424242"));
    assert_eq!(profile.name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(profile.email.as_deref(), Some("ada@northstate.edu"));
    assert_eq!(profile.course_count, 3);

    let courses = client
        .list_student_courses()
        .await
        .expect("list student courses");
    assert_eq!(courses.len(), 3);

    // Instructor course `999001` (CS 1332 TA) MUST be ignored/excluded.
    assert!(
        courses.iter().all(|c| c.course_id != "999001"),
        "instructor course leaked into student courses: {courses:?}"
    );

    assert_eq!(courses[0].course_id, "701001");
    assert_eq!(courses[0].short_name, "CS 4510");
    assert_eq!(courses[0].name, "Automata and Complexity");
    assert_eq!(courses[0].term.as_deref(), Some("Fall 2025"));
    assert_eq!(courses[0].assignment_count, Some(4));
    assert_eq!(
        courses[0].url,
        format!("{}/courses/701001", harness.gradescope_base_url)
    );

    assert_eq!(courses[1].course_id, "701002");
    assert_eq!(courses[1].short_name, "CS 6250");
    assert_eq!(courses[1].term.as_deref(), Some("Fall 2025"));

    assert_eq!(courses[2].course_id, "601003");
    assert_eq!(courses[2].short_name, "MATH 3012");
    assert_eq!(courses[2].term.as_deref(), Some("Spring 2025"));
}

#[tokio::test]
async fn lists_assignments_from_dom_table_and_react_props() {
    let harness = MockGradescopeHarness::start_default().await;
    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build gradescope client");

    // 1. Standard HTML `table#assignments-student-table`
    let cs4510 = client
        .list_course_assignments("701001")
        .await
        .expect("list CS 4510 assignments");
    assert_eq!(cs4510.len(), 4);

    assert_eq!(cs4510[0].assignment_id, "801001");
    assert_eq!(cs4510[0].title, "HW 1");
    assert_eq!(cs4510[0].status, "graded");
    assert_eq!(cs4510[0].score, Some(92.0));
    assert_eq!(cs4510[0].max_score, Some(100.0));
    assert_eq!(
        cs4510[0].due_at.as_deref(),
        Some("2025-09-15T23:59:00-04:00")
    );
    assert_eq!(
        cs4510[0].late_due_at.as_deref(),
        Some("2025-09-17T23:59:00-04:00")
    );
    assert_eq!(cs4510[0].active_submission_id.as_deref(), Some("901001"));
    assert_eq!(
        cs4510[0].submission_url.as_deref(),
        Some(
            format!(
                "{}/courses/701001/assignments/801001/submissions/901001",
                harness.gradescope_base_url
            )
            .as_str()
        )
    );

    assert_eq!(cs4510[1].assignment_id, "801002");
    assert_eq!(cs4510[1].title, "Project 1");
    assert_eq!(cs4510[1].score, Some(88.5));
    assert_eq!(cs4510[1].active_submission_id.as_deref(), Some("901002"));

    assert_eq!(cs4510[2].assignment_id, "801003");
    assert_eq!(cs4510[2].title, "HW 2");
    assert_eq!(cs4510[2].status, "submitted");
    assert_eq!(cs4510[2].score, None);
    assert_eq!(cs4510[2].active_submission_id.as_deref(), Some("901003"));

    assert_eq!(cs4510[3].assignment_id, "801004");
    assert_eq!(cs4510[3].title, "HW 3");
    assert_eq!(cs4510[3].status, "unsubmitted");
    assert_eq!(cs4510[3].active_submission_id, None);

    // 2. React-rendered `[data-react-props]` course table
    let cs6250 = client
        .list_course_assignments("701002")
        .await
        .expect("list CS 6250 react assignments");
    assert_eq!(cs6250.len(), 2);
    assert_eq!(cs6250[0].assignment_id, "802001");
    assert_eq!(cs6250[0].title, "Spanning Tree Protocol Lab");
    assert_eq!(cs6250[0].score, Some(96.0));
    assert_eq!(cs6250[0].max_score, Some(100.0));
    assert_eq!(cs6250[0].active_submission_id.as_deref(), Some("902001"));
    assert_eq!(cs6250[0].due_at.as_deref(), Some("2025-09-22T23:59:00Z"));
    assert_eq!(
        cs6250[0].late_due_at.as_deref(),
        Some("2025-09-24T23:59:00Z")
    );
    assert_eq!(cs6250[1].assignment_id, "802002");
    assert_eq!(cs6250[1].status, "unsubmitted");
}

#[tokio::test]
async fn pdf_homework_downloads_graded_and_original_via_s3_without_cookie_leak() {
    let harness = MockGradescopeHarness::start_default().await;
    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build gradescope client");

    let assignments = client
        .list_course_assignments("701001")
        .await
        .expect("list assignments");
    let hw1 = &assignments[0];

    let detail = client
        .fetch_submission_detail("701001", "801001", "901001")
        .await
        .expect("fetch HW 1 submission detail");

    assert_eq!(detail.submission_type, GradescopeSubmissionKind::Pdf);
    assert_eq!(detail.title.as_deref(), Some("HW 1"));
    assert_eq!(detail.score, Some(92.0));
    assert_eq!(detail.max_score, Some(100.0));
    assert_eq!(detail.submitted_at.as_deref(), Some("2025-09-15T21:14:00Z"));

    // Verify structured rubric (including applied flag inferred from `rubric_item_evaluations`).
    assert_eq!(detail.rubric_items.len(), 4);
    assert_eq!(
        detail.rubric_items[0].question_title.as_deref(),
        Some("Q1: DFA Construction")
    );
    assert!(detail.rubric_items[0].applied);
    assert_eq!(detail.rubric_items[1].weight, -5.0);
    assert!(detail.rubric_items[1].applied);
    assert!(!detail.rubric_items[2].applied);
    assert_eq!(detail.rubric_items[3].weight, -3.0);
    assert!(
        detail.rubric_items[3].applied,
        "item 504 should be marked applied via rubric_item_evaluations map"
    );

    // Verify grader comments & regrade history.
    assert_eq!(detail.grader_comments.len(), 1);
    assert_eq!(
        detail.grader_comments[0].author.as_deref(),
        Some("TA Alice")
    );
    assert_eq!(
        detail.grader_comments[0].question_title.as_deref(),
        Some("Q2: Pumping Lemma")
    );
    assert!(detail.grader_comments[0].body.contains("pumping length"));

    assert_eq!(detail.regrade_requests.len(), 1);
    assert_eq!(detail.regrade_requests[0].status, "completed");
    assert_eq!(
        detail.regrade_requests[0].question_title.as_deref(),
        Some("Q2: Pumping Lemma")
    );
    assert!(detail.regrade_requests[0]
        .student_comment
        .contains("page 3 line 4"));
    assert_eq!(
        detail.regrade_requests[0].staff_response.as_deref(),
        Some("Good catch, restored 2 points on Q2.")
    );

    // Download Graded Copy PDF across 302 -> Mock S3 redirect without leaking cookies.
    let graded_url = detail
        .graded_pdf_url
        .as_deref()
        .expect("graded_pdf_url discovered");
    let (graded_bytes, graded_ct) = client
        .download_submission_file(graded_url)
        .await
        .expect("download graded copy PDF via S3");
    assert_eq!(graded_ct.as_deref(), Some("application/pdf"));
    assert!(!harness.s3_credential_leak_detected());
    let graded_text =
        pdf_extract::extract_text_from_mem(&graded_bytes).expect("extract graded PDF text");
    assert!(
        graded_text.contains("Score: 92 / 100"),
        "unexpected graded PDF text: {graded_text}"
    );
    assert!(graded_text.contains("Pumping lemma proof accepted after regrade review"));

    // Download Original PDF across 302 -> Mock S3 redirect without leaking cookies.
    let original_url = detail
        .original_pdf_url
        .as_deref()
        .expect("original_pdf_url discovered");
    let original_detailed = client
        .download_submission_file_detailed(original_url)
        .await
        .expect("download original PDF via S3");
    assert!(original_detailed
        .final_url
        .as_str()
        .starts_with(&harness.s3_base_url));
    assert_eq!(
        original_detailed.filename.as_deref(),
        Some("HW_1_Original.pdf")
    );
    assert!(!harness.s3_credential_leak_detected());
    assert_eq!(harness.s3_request_count(), 2);

    let orig_text = pdf_extract::extract_text_from_mem(&original_detailed.bytes)
        .expect("extract original PDF text");
    assert!(orig_text.contains("3-state DFA"));

    // Direct pre-signed S3 URL (without Gradescope 302 hop) must ALSO stay strictly cookie-free.
    let direct_s3_url = format!(
        "{}/bucket/hw1_graded.pdf?X-Amz-Signature=direct_sig",
        harness.s3_base_url
    );
    let (direct_bytes, direct_ct) = client
        .download_submission_file(&direct_s3_url)
        .await
        .expect("direct pre-signed S3 download must succeed without leaking cookies");
    assert_eq!(direct_ct.as_deref(), Some("application/pdf"));
    assert!(direct_bytes.starts_with(b"%PDF-"));
    assert!(!harness.s3_credential_leak_detected());
    assert_eq!(harness.s3_request_count(), 3);

    // Render feedback Markdown and verify all sections.
    let feedback_md = render_gradescope_feedback_markdown(hw1, &detail);
    assert!(feedback_md.contains("# HW 1 — Gradescope Feedback"));
    assert!(feedback_md.contains("92 / 100 (92.0%)"));
    assert!(feedback_md.contains("## Rubric Breakdown"));
    assert!(feedback_md.contains("Missing unreachable state pruning"));
    assert!(feedback_md.contains("## Grader Comments"));
    assert!(feedback_md.contains("TA Alice"));
    assert!(feedback_md.contains("## Regrade Requests"));
    assert!(feedback_md.contains("Good catch, restored 2 points on Q2."));

    // Sanity check: confirm Mock S3 leak detector actually trips if a naive client sends Cookie!
    let leaky = reqwest::Client::new();
    let leak_resp = leaky
        .get(format!("{}/bucket/hw1_graded.pdf", harness.s3_base_url))
        .header("Cookie", "_gradescope_session=leaked; signed_token=leaked")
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
async fn pdf_fallback_probe_discovers_graded_pdf_without_cookie_leak() {
    let harness = MockGradescopeHarness::start(MockGradescopeConfig {
        omit_graded_pdf_link_for_hw1: true,
        ..MockGradescopeConfig::default()
    })
    .await;

    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build gradescope client");

    let detail = client
        .fetch_submission_detail("701001", "801001", "901001")
        .await
        .expect("fetch HW 1 with fallback PDF probe");

    let probed_url = detail
        .graded_pdf_url
        .as_deref()
        .expect("fallback probe should discover .pdf route");
    assert!(probed_url.ends_with("/courses/701001/assignments/801001/submissions/901001.pdf"));
    assert!(!harness.s3_credential_leak_detected());
    assert_eq!(harness.s3_request_count(), 1);

    let (pdf_bytes, ct) = client
        .download_submission_file(probed_url)
        .await
        .expect("download probed graded PDF");
    assert_eq!(ct.as_deref(), Some("application/pdf"));
    assert!(pdf_bytes.starts_with(b"%PDF-"));
    assert!(!harness.s3_credential_leak_detected());
}

#[tokio::test]
async fn programming_assignment_extracts_code_zip_files_and_autograder_results() {
    let harness = MockGradescopeHarness::start_default().await;
    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build gradescope client");

    let assignments = client
        .list_course_assignments("701001")
        .await
        .expect("list assignments");
    let project1 = &assignments[1];

    // 1. Project 1: fetches external `results.json` + S3 ZIP archive + individual source files.
    let detail = client
        .fetch_submission_detail("701001", "801002", "901002")
        .await
        .expect("fetch Project 1 submission detail");

    assert_eq!(
        detail.submission_type,
        GradescopeSubmissionKind::Programming
    );
    assert_eq!(detail.score, Some(88.5));
    assert_eq!(detail.max_score, Some(100.0));
    assert!(detail.code_archive_url.is_some());
    assert_eq!(detail.code_files.len(), 2);
    assert_eq!(detail.code_files[0].path, "main.py");
    assert_eq!(detail.code_files[1].path, "dfa.py");

    let ag = detail
        .autograder
        .as_ref()
        .expect("autograder results.json parsed");
    assert_eq!(ag.score, Some(88.5));
    assert_eq!(ag.max_score, Some(100.0));
    assert_eq!(ag.execution_time, Some(1.42));
    assert_eq!(
        ag.output.as_deref(),
        Some("Compiled cleanly with Python 3.11")
    );
    assert_eq!(ag.tests.len(), 3);
    assert_eq!(ag.tests[0].name, "test_dfa_accepts");
    assert_eq!(ag.tests[0].status.as_deref(), Some("passed"));
    assert_eq!(ag.tests[2].name, "test_minimization_edge_case");
    assert_eq!(ag.tests[2].status.as_deref(), Some("failed"));
    assert!(ag.tests[2]
        .output
        .as_deref()
        .unwrap_or("")
        .contains("equivalence classes"));

    // Download ZIP via S3 302 redirect without leaking cookies.
    let zip_url = detail.code_archive_url.as_deref().unwrap();
    let (zip_bytes, zip_ct) = client
        .download_submission_file(zip_url)
        .await
        .expect("download Project 1 ZIP via S3");
    assert_eq!(zip_ct.as_deref(), Some("application/zip"));
    assert!(!harness.s3_credential_leak_detected());

    let mut archive = ZipArchive::new(Cursor::new(zip_bytes)).expect("open project1 zip");
    assert_eq!(archive.len(), 2);
    let mut main_src = String::new();
    archive
        .by_name("main.py")
        .expect("main.py in zip")
        .read_to_string(&mut main_src)
        .expect("read main.py");
    assert!(main_src.contains("simulate_dfa"));

    // Download individual source file directly from Gradescope origin.
    let (py_bytes, _) = client
        .download_submission_file(&detail.code_files[0].download_url)
        .await
        .expect("download main.py");
    assert!(String::from_utf8_lossy(&py_bytes).contains("def main():"));

    // Render feedback Markdown for programming assignment.
    let md = render_gradescope_feedback_markdown(project1, &detail);
    assert!(md.contains("## Autograder Results"));
    assert!(md.contains("Compiled cleanly with Python 3.11"));
    assert!(md.contains("test_dfa_accepts"));
    assert!(md.contains("test_minimization_edge_case"));
    assert!(md.contains("Expected 2 equivalence classes, got 3."));

    // 2. CS 6250 submission 902001: autograder results inlined in `[data-react-props]`.
    let inline_detail = client
        .fetch_submission_detail("701002", "802001", "902001")
        .await
        .expect("fetch inline programming detail");
    assert_eq!(
        inline_detail.submission_type,
        GradescopeSubmissionKind::Programming
    );
    let inline_ag = inline_detail
        .autograder
        .as_ref()
        .expect("inline autograder parsed");
    assert_eq!(inline_ag.tests.len(), 2);
    assert_eq!(inline_ag.score, Some(96.0));
}

#[tokio::test]
async fn session_expiry_returns_auth_required_and_recovers_after_refresh() {
    let harness = MockGradescopeHarness::start(MockGradescopeConfig {
        expire_after_n_requests: Some(1),
        expiry_mode: GradescopeExpiryMode::Redirect302ToLogin,
        ..MockGradescopeConfig::default()
    })
    .await;

    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build client");

    // 1st request succeeds.
    assert!(client.verify_session().await.is_ok());

    // 2nd request triggers `302 -> /login` -> `AuthRequired`.
    let err_302 = client
        .list_student_courses()
        .await
        .expect_err("302 /login must map to AuthRequired");
    assert_eq!(err_302.code(), LockerErrorCode::AuthRequired);

    // `401 Unauthorized` -> `AuthRequired`.
    harness.set_expiry_mode(GradescopeExpiryMode::Unauthorized401);
    let err_401 = client
        .verify_session()
        .await
        .expect_err("401 must map to AuthRequired");
    assert_eq!(err_401.code(), LockerErrorCode::AuthRequired);

    // `200 OK` HTML login form -> `AuthRequired`.
    harness.set_expiry_mode(GradescopeExpiryMode::HtmlLoginPage200);
    let err_html = client
        .verify_session()
        .await
        .expect_err("200 login HTML must map to AuthRequired");
    assert_eq!(err_html.code(), LockerErrorCode::AuthRequired);

    // Refresh session on mock server and reconnect client -> recovers cleanly.
    harness.refresh_session("gs_session_v2", "gs_signed_v2");
    let refreshed_client = GradescopeClient::with_config(
        harness.cookie_credential_with_tokens("gs_session_v2", "gs_signed_v2"),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build refreshed client");

    let courses = refreshed_client
        .list_student_courses()
        .await
        .expect("refreshed session should succeed");
    assert_eq!(courses.len(), 3);
}

#[tokio::test]
async fn rate_limit_429_burst_recovers_with_backoff() {
    let harness = MockGradescopeHarness::start(MockGradescopeConfig {
        rate_limit_burst_count: 2,
        ..MockGradescopeConfig::default()
    })
    .await;

    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build client");

    let courses = client
        .list_student_courses()
        .await
        .expect("should recover after 2x HTTP 429 responses");
    assert_eq!(courses.len(), 3);
    assert!(
        harness.gradescope_request_count() >= 3,
        "expected >= 3 requests (2x 429 + 1x 200), got {}",
        harness.gradescope_request_count()
    );
}

#[tokio::test]
async fn cloudflare_challenge_returns_actionable_error_without_retry_loop() {
    let harness = MockGradescopeHarness::start(MockGradescopeConfig {
        cloudflare_challenge_enabled: true,
        cloudflare_mode: CloudflareChallengeMode::HeaderAndHtml403,
        ..MockGradescopeConfig::default()
    })
    .await;

    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build client");

    // 1. `403` with `cf-mitigated: challenge` + `"Just a moment..."`
    let before = harness.gradescope_request_count();
    let err = client
        .verify_session()
        .await
        .expect_err("Cloudflare 403 challenge must error");
    assert!(is_cloudflare_error(&err), "unexpected error: {err:?}");
    assert!(err.to_string().contains("Cloudflare"));
    assert_eq!(
        harness.gradescope_request_count() - before,
        1,
        "Cloudflare challenge must NOT loop retries"
    );

    // 2. `403` with `"Just a moment..."` body only (no `cf-mitigated` header)
    harness.set_cloudflare_challenge(true, CloudflareChallengeMode::HtmlOnly403);
    let before = harness.gradescope_request_count();
    let err_html = client
        .list_student_courses()
        .await
        .expect_err("Cloudflare HTML-only 403 challenge must error");
    assert!(is_cloudflare_error(&err_html));
    assert_eq!(harness.gradescope_request_count() - before, 1);

    // 3. `503` with `cf-mitigated: challenge` header
    harness.set_cloudflare_challenge(true, CloudflareChallengeMode::HeaderOnly503);
    let before = harness.gradescope_request_count();
    let err_503 = client
        .list_course_assignments("701001")
        .await
        .expect_err("Cloudflare 503 challenge must error");
    assert!(is_cloudflare_error(&err_503));
    assert_eq!(harness.gradescope_request_count() - before, 1);
}

#[tokio::test]
async fn inspect_submission_dom_structure_returns_sanitized_keys_with_zero_pii() {
    let harness = MockGradescopeHarness::start_default().await;
    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build client");

    // 1. PDF Homework submission diagnostic
    let hw1_diag = client
        .diagnose_submission_dom("701001", "801001", "901001")
        .await
        .expect("diagnose HW 1 submission DOM");

    assert_eq!(hw1_diag.components.len(), 1);
    assert_eq!(hw1_diag.components[0].component_name, "SubmissionGraded");
    assert!(hw1_diag.components[0]
        .keys
        .contains(&"rubric_items".to_string()));
    assert!(hw1_diag.has_pdf_link);
    assert!(hw1_diag.has_graded_pdf_link);
    assert!(hw1_diag.has_original_pdf_link);
    assert!(hw1_diag.has_rubric_data);
    assert!(!hw1_diag.has_autograder_data);
    assert!(hw1_diag
        .detected_selectors
        .contains(&"[data-react-props]".to_string()));
    assert!(hw1_diag
        .detected_selectors
        .contains(&".actionBar".to_string()));

    let hw1_json = serde_json::to_string(&hw1_diag).expect("serialize hw1 diagnostic");
    for expected_key in [
        "rubric_items",
        "regrade_requests",
        "pdf_attachment",
        "outline",
        "evaluations",
        "rubric_item_evaluations",
        "/courses/{id}/assignments/{id}/submissions/{id}.pdf",
        "/courses/{id}/assignments/{id}/submissions/{id}/original.pdf",
    ] {
        assert!(
            hw1_json.contains(expected_key),
            "expected structural key/template `{expected_key}` in: {hw1_json}"
        );
    }

    for forbidden_pii_or_secret in [
        "Ada Lovelace",
        "ada@northstate.edu",
        "Missing unreachable state pruning",
        "Correct DFA transition table",
        "TA Alice",
        "pumping length",
        "page 3 line 4",
        "restored 2 points",
        "701001",
        "801001",
        "901001",
        "501",
        "502",
        "gs_valid_session_abc123",
        "gs_valid_signed_tok_xyz789",
        "secret_sig_graded_901001",
    ] {
        assert!(
            !hw1_json.contains(forbidden_pii_or_secret),
            "diagnostic leaked forbidden value `{forbidden_pii_or_secret}` in: {hw1_json}"
        );
    }

    // 2. Programming Assignment submission diagnostic
    let proj_diag = client
        .diagnose_submission_dom("701001", "801002", "901002")
        .await
        .expect("diagnose Project 1 submission DOM");
    assert!(proj_diag.has_autograder_data);
    assert!(!proj_diag.has_pdf_link);
    let proj_json = serde_json::to_string(&proj_diag).expect("serialize project1 diagnostic");
    assert!(proj_json.contains("ProgrammingAssignmentSubmissionViewer"));
    assert!(proj_json.contains("/courses/{id}/assignments/{id}/submissions/{id}/download"));
    assert!(proj_json.contains("/courses/{id}/assignments/{id}/submissions/{id}/results.json"));
    assert!(!proj_json.contains("Ada Lovelace"));
    assert!(!proj_json.contains("901002"));

    // Direct pure-function check on arbitrary HTML with email keys & pre-signed query values.
    let raw_html = r#"<div data-react-class="CustomViewer" data-react-props="{&quot;users&quot;:{&quot;student@school.edu&quot;:&quot;Secret Name&quot;}}"></div><a href="https://production-gradescope-uploads.s3.amazonaws.com/uploads/SecretStudent.pdf?X-Amz-Signature=TOPSECRET999">Download Graded Copy</a>"#;
    let pure_diag = inspect_submission_dom_structure(raw_html);
    let pure_json = serde_json::to_string(&pure_diag).expect("serialize pure diag");
    assert!(!pure_json.contains("student@school.edu"));
    assert!(!pure_json.contains("Secret Name"));
    assert!(!pure_json.contains("SecretStudent"));
    assert!(!pure_json.contains("TOPSECRET999"));
    assert!(pure_json.contains("{email}"));
    assert!(pure_json.contains("X-Amz-Signature"));
}

#[tokio::test]
async fn client_enforces_cookie_https_and_path_validation_invariants() {
    // Default production config uses polite 450ms delay.
    assert_eq!(GradescopeClientConfig::default().request_delay_ms, 450);

    // Rejects PersonalAccessToken credential.
    let pat_err = GradescopeClient::new(StoredCredential::PersonalAccessToken {
        base_url: "https://www.gradescope.com".into(),
        token: "not-for-gradescope".into(),
    })
    .expect_err("PAT must be rejected for Gradescope");
    assert_eq!(pat_err.code(), LockerErrorCode::InvalidInput);

    // Rejects missing required cookies.
    let missing_cookie_cred = StoredCredential::SessionCookies {
        base_url: "https://www.gradescope.com".into(),
        cookies: vec![StoredCookie {
            name: GRADESCOPE_SESSION_COOKIE_NAME.into(),
            value: "only_session".into(),
            domain: Some(".gradescope.com".into()),
            path: Some("/".into()),
            secure: true,
            http_only: true,
            expires_at: None,
        }],
    };
    assert!(!has_gradescope_session_cookies(&[StoredCookie {
        name: GRADESCOPE_SESSION_COOKIE_NAME.into(),
        value: "only_session".into(),
        domain: None,
        path: None,
        secure: true,
        http_only: true,
        expires_at: None,
    }]));
    let missing_err =
        GradescopeClient::new(missing_cookie_cred).expect_err("missing signed_token must fail");
    assert_eq!(missing_err.code(), LockerErrorCode::AuthRequired);

    // Rejects non-localhost HTTP base URL.
    let http_err = GradescopeClient::new(StoredCredential::SessionCookies {
        base_url: "http://www.gradescope.com".into(),
        cookies: vec![
            StoredCookie {
                name: GRADESCOPE_SESSION_COOKIE_NAME.into(),
                value: "s".into(),
                domain: None,
                path: None,
                secure: false,
                http_only: true,
                expires_at: None,
            },
            StoredCookie {
                name: GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME.into(),
                value: "t".into(),
                domain: None,
                path: None,
                secure: false,
                http_only: true,
                expires_at: None,
            },
        ],
    })
    .expect_err("non-localhost http must be rejected");
    assert_eq!(http_err.code(), LockerErrorCode::InvalidInput);

    // Rejects path traversal in `course_id`.
    let harness = MockGradescopeHarness::start_default().await;
    let client = GradescopeClient::with_config(
        harness.cookie_credential(),
        GradescopeClientConfig::for_tests(),
    )
    .expect("build client");
    let bad_id = client
        .list_course_assignments("../account")
        .await
        .expect_err("path traversal course_id must be rejected");
    assert_eq!(bad_id.code(), LockerErrorCode::InvalidInput);
}

#[test]
fn gradescope_module_contains_zero_write_http_methods() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/connectors/gradescope.rs");
    let source = std::fs::read_to_string(&path).expect("read gradescope.rs");
    for forbidden in [
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
        "Method::POST",
        "Method::PUT",
        "Method::PATCH",
        "Method::DELETE",
    ] {
        assert!(
            !source.contains(forbidden),
            "Read-only violation: found `{forbidden}` in {}",
            path.display()
        );
    }
}

#[test]
fn live_gradescope_dom_schema_parity_account_course_and_submission_viewer() {
    fn escape_attr(raw: &str) -> String {
        raw.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    // 1. Live `/account` schema: single `h1.pageHeading` "Course Dashboard", active term +
    // `.courseList--inactiveCourses` containing older terms (`Fall 2019`, `Fall 2018`).
    let account_html = r#"<!doctype html>
<html lang="en">
<head><title>Your Courses | Gradescope</title></head>
<body>
  <nav class="sidebar">
    <a href="/account/edit">Account</a>
    <a href="/logout">Log Out</a>
  </nav>
  <main>
    <h1 class="pageHeading">Course Dashboard</h1>
    <div class="courseList">
      <div class="courseList--term">Spring 2026</div>
      <div class="courseList--coursesForTerm">
        <a class="courseBox" href="/courses/950100">
          <h3 class="courseBox--shortname">CS-4510-A</h3>
          <div class="courseBox--name">Automata and Complexity</div>
          <div class="courseBox--assignments">11 assignments</div>
        </a>
      </div>
      <div class="courseList--inactiveCourses">
        <div class="courseList--term">Fall 2019</div>
        <div class="courseList--coursesForTerm">
          <a class="courseBox" href="/courses/119450">
            <h3 class="courseBox--shortname">CS-2050</h3>
            <div class="courseBox--name">Introduction to Discrete Mathematics</div>
            <div class="courseBox--assignments">12 assignments</div>
          </a>
        </div>
        <div class="courseList--term">Fall 2018</div>
        <div class="courseList--coursesForTerm">
          <a class="courseBox" href="/courses/118331">
            <h3 class="courseBox--shortname">CS-1331</h3>
            <div class="courseBox--name">Introduction to Object-Oriented Programming</div>
            <div class="courseBox--assignments">10 assignments</div>
          </a>
        </div>
      </div>
    </div>
  </main>
</body>
</html>"#;

    let profile = parse_account_profile_html(account_html, DEFAULT_GRADESCOPE_BASE_URL)
        .expect("parse live /account");
    assert_eq!(profile.course_count, 3);

    let courses = parse_student_courses_html(account_html, DEFAULT_GRADESCOPE_BASE_URL);
    assert_eq!(courses.len(), 3);
    assert_eq!(courses[0].course_id, "950100");
    assert_eq!(courses[0].short_name, "CS-4510-A");
    assert_eq!(courses[0].name, "Automata and Complexity");
    assert_eq!(courses[0].term.as_deref(), Some("Spring 2026"));
    assert_eq!(courses[0].assignment_count, Some(11));
    assert_eq!(courses[0].url, "https://www.gradescope.com/courses/950100");

    assert_eq!(courses[1].course_id, "119450");
    assert_eq!(courses[1].short_name, "CS-2050");
    assert_eq!(courses[1].term.as_deref(), Some("Fall 2019"));
    assert_eq!(courses[1].assignment_count, Some(12));

    assert_eq!(courses[2].course_id, "118331");
    assert_eq!(courses[2].short_name, "CS-1331");
    assert_eq!(courses[2].term.as_deref(), Some("Fall 2018"));
    assert_eq!(courses[2].assignment_count, Some(10));

    // 2. Live `/courses/{id}` schema: `table#assignments-student-table tbody tr` with
    // `<th class="table--primaryLink"><a href="/courses/{id}/assignments/{id}/submissions/{id}">`
    // and `<td class="submissionStatus">`.
    let course_html = r#"<!doctype html>
<html>
<head><title>CS-4510-A | Gradescope</title></head>
<body>
  <h1 class="pageHeading">CS-4510-A</h1>
  <table id="assignments-student-table" class="table">
    <thead>
      <tr><th>Name</th><th>Status</th><th>Released / Due</th></tr>
    </thead>
    <tbody>
      <tr>
        <th class="table--primaryLink">
          <a href="/courses/950100/assignments/5402001/submissions/310987654">HW 1: Finite Automata</a>
        </th>
        <td class="submissionStatus">
          <div class="submissionStatus--score">95.0 / 100.0</div>
        </td>
        <td>
          <time class="submissionTimeChart--dueDate" datetime="2026-01-23T23:59:00-05:00">Jan 23 at 11:59PM</time>
        </td>
      </tr>
      <tr>
        <th class="table--primaryLink">
          <a href="/courses/950100/assignments/5402002/submissions/310987999">HW 2: Regular Expressions</a>
        </th>
        <td class="submissionStatus">
          <div class="submissionStatus--text">Submitted</div>
        </td>
        <td>
          <time class="submissionTimeChart--dueDate" datetime="2026-02-06T23:59:00-05:00">Feb 06 at 11:59PM</time>
        </td>
      </tr>
    </tbody>
  </table>
</body>
</html>"#;

    let assignments =
        parse_course_assignments_html(course_html, "950100", DEFAULT_GRADESCOPE_BASE_URL);
    assert_eq!(assignments.len(), 2);
    let hw1 = &assignments[0];
    assert_eq!(hw1.assignment_id, "5402001");
    assert_eq!(hw1.course_id, "950100");
    assert_eq!(hw1.title, "HW 1: Finite Automata");
    assert_eq!(hw1.status, "graded");
    assert_eq!(hw1.score, Some(95.0));
    assert_eq!(hw1.max_score, Some(100.0));
    assert_eq!(hw1.due_at.as_deref(), Some("2026-01-23T23:59:00-05:00"));
    assert_eq!(hw1.active_submission_id.as_deref(), Some("310987654"));
    assert_eq!(
        hw1.submission_url.as_deref(),
        Some("https://www.gradescope.com/courses/950100/assignments/5402001/submissions/310987654")
    );
    assert_eq!(assignments[1].assignment_id, "5402002");
    assert_eq!(assignments[1].status, "submitted");
    assert_eq!(
        assignments[1].active_submission_id.as_deref(),
        Some("310987999")
    );

    // 3. Live `/courses/{id}/assignments/{id}/submissions/{id}` schema with
    // `data-react-class="AssignmentSubmissionViewer"`.
    let original_s3_url = "https://production-gradescope-uploads.s3.us-west-2.amazonaws.com/uploads/pdf_attachment/file/887766/hw1.pdf?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=live_sig_001";
    let page1_url = "https://production-gradescope-uploads.s3.us-west-2.amazonaws.com/uploads/pdf_attachment/page/1/page_1.jpg?X-Amz-Signature=page1_sig";
    let page2_url = "https://production-gradescope-uploads.s3.us-west-2.amazonaws.com/uploads/pdf_attachment/page/2/page_2.jpg?X-Amz-Signature=page2_sig";

    let viewer_props = json!({
        "assignment": {
            "id": 5402001,
            "title": "HW 1: Finite Automata",
            "total_points": "100.0"
        },
        "assignment_submission": {
            "id": 310987654,
            "score": "95.0",
            "created_at": "2026-01-23T21:42:18-05:00",
            "status": "graded"
        },
        "paths": {
            "graded_pdf_path": "/courses/950100/assignments/5402001/submissions/310987654.pdf",
            "original_file_path": original_s3_url
        },
        "pdf_attachment": {
            "url": original_s3_url,
            "pages": [
                {
                    "number": 1,
                    "url": page1_url,
                    "thumb_url": "https://production-gradescope-uploads.s3.us-west-2.amazonaws.com/uploads/pdf_attachment/page/1/thumb_1.jpg"
                },
                {
                    "number": 2,
                    "url": page2_url,
                    "thumb_url": "https://production-gradescope-uploads.s3.us-west-2.amazonaws.com/uploads/pdf_attachment/page/2/thumb_2.jpg"
                }
            ]
        },
        "questions": [
            {
                "id": 440101,
                "title": "DFA Construction",
                "numbered_title": "1.1 DFA Construction",
                "weight": "50.0"
            },
            {
                "id": 440102,
                "title": "NFA to DFA Subset Construction",
                "numbered_title": "1.2 NFA to DFA Subset Construction",
                "weight": "50.0"
            }
        ],
        "rubric_item_groups": [
            {
                "id": 77001,
                "question_id": 440101,
                "description": "DFA Correctness"
            },
            {
                "id": 77002,
                "question_id": 440102,
                "description": "Subset Construction"
            }
        ],
        "rubric_items": [
            {
                "id": 88001,
                "question_id": 440101,
                "group_id": 77001,
                "description": "Missing self-loop on dead state",
                "weight": "-2.0",
                "present": true
            },
            {
                "id": 88002,
                "question_id": 440101,
                "group_id": 77001,
                "description": "Incorrect accept state set",
                "weight": "-10.0",
                "present": false
            },
            {
                "id": 88003,
                "question_id": 440102,
                "group_id": 77002,
                "description": "Omitted epsilon-closure step on q2",
                "weight": "-3.0",
                "present": true
            }
        ],
        "question_submissions": [
            {
                "id": 990001,
                "question_id": 440101,
                "evaluations": [
                    {
                        "id": 660001,
                        "comments": "Clean state diagram; remember to make delta total on the dead state.",
                        "points": null
                    }
                ],
                "annotations": [
                    {
                        "id": 550001,
                        "page_number": 1,
                        "content": "Add transitions for 0 and 1 looping back to q_dead here.",
                        "question_submission_id": 990001
                    }
                ]
            },
            {
                "id": 990002,
                "question_id": 440102,
                "evaluations": [
                    {
                        "id": 660002,
                        "comments": "Subset table is accurate except for the missing epsilon closure.",
                        "points": -3.0
                    }
                ],
                "annotations": [
                    {
                        "id": 550002,
                        "page_number": 2,
                        "content": "Include q4 via epsilon transition from q2.",
                        "question_submission_id": 990002
                    }
                ]
            }
        ]
    });

    let submission_html = format!(
        r#"<!doctype html>
<html>
<head><title>HW 1: Finite Automata | Gradescope</title></head>
<body>
  <div data-react-class="AssignmentSubmissionViewer" data-react-props="{}"></div>
</body>
</html>"#,
        escape_attr(&viewer_props.to_string())
    );

    let detail = parse_submission_detail(
        &submission_html,
        "950100",
        "5402001",
        "310987654",
        DEFAULT_GRADESCOPE_BASE_URL,
    );

    // Assert EVERY extracted field!
    assert_eq!(detail.course_id, "950100");
    assert_eq!(detail.assignment_id, "5402001");
    assert_eq!(detail.submission_id, "310987654");
    assert_eq!(detail.title.as_deref(), Some("HW 1: Finite Automata"));
    assert_eq!(detail.submission_type, GradescopeSubmissionKind::Pdf);
    assert_eq!(detail.score, Some(95.0));
    assert_eq!(detail.max_score, Some(100.0));
    assert_eq!(
        detail.submitted_at.as_deref(),
        Some("2026-01-23T21:42:18-05:00")
    );
    assert_eq!(
        detail.graded_pdf_url.as_deref(),
        Some("https://www.gradescope.com/courses/950100/assignments/5402001/submissions/310987654.pdf")
    );
    assert_eq!(detail.original_pdf_url.as_deref(), Some(original_s3_url));
    assert_eq!(
        detail.page_image_urls,
        vec![page1_url.to_string(), page2_url.to_string()]
    );

    // Applied and unapplied rubric items with group name + numbered question title.
    assert_eq!(detail.rubric_items.len(), 3);
    assert_eq!(detail.rubric_items[0].id.as_deref(), Some("88001"));
    assert_eq!(
        detail.rubric_items[0].question_title.as_deref(),
        Some("1.1 DFA Construction")
    );
    assert_eq!(
        detail.rubric_items[0].group_name.as_deref(),
        Some("DFA Correctness")
    );
    assert_eq!(
        detail.rubric_items[0].description,
        "Missing self-loop on dead state"
    );
    assert_eq!(detail.rubric_items[0].weight, -2.0);
    assert!(detail.rubric_items[0].applied);

    assert_eq!(detail.rubric_items[1].id.as_deref(), Some("88002"));
    assert_eq!(
        detail.rubric_items[1].question_title.as_deref(),
        Some("1.1 DFA Construction")
    );
    assert_eq!(
        detail.rubric_items[1].group_name.as_deref(),
        Some("DFA Correctness")
    );
    assert_eq!(detail.rubric_items[1].weight, -10.0);
    assert!(!detail.rubric_items[1].applied);

    assert_eq!(detail.rubric_items[2].id.as_deref(), Some("88003"));
    assert_eq!(
        detail.rubric_items[2].question_title.as_deref(),
        Some("1.2 NFA to DFA Subset Construction")
    );
    assert_eq!(
        detail.rubric_items[2].group_name.as_deref(),
        Some("Subset Construction")
    );
    assert_eq!(detail.rubric_items[2].weight, -3.0);
    assert!(detail.rubric_items[2].applied);

    // Both question-level evaluation comments AND on-page sticky annotation comments.
    assert_eq!(detail.grader_comments.len(), 4);
    assert!(detail.grader_comments.iter().any(|c| {
        c.question_title.as_deref() == Some("1.1 DFA Construction")
            && c.body == "Clean state diagram; remember to make delta total on the dead state."
    }));
    assert!(detail.grader_comments.iter().any(|c| {
        c.question_title.as_deref() == Some("1.1 DFA Construction")
            && c.body == "[Page 1] Add transitions for 0 and 1 looping back to q_dead here."
    }));
    assert!(detail.grader_comments.iter().any(|c| {
        c.question_title.as_deref() == Some("1.2 NFA to DFA Subset Construction")
            && c.body == "Subset table is accurate except for the missing epsilon closure."
    }));
    assert!(detail.grader_comments.iter().any(|c| {
        c.question_title.as_deref() == Some("1.2 NFA to DFA Subset Construction")
            && c.body == "[Page 2] Include q4 via epsilon transition from q2."
    }));

    // Verify zero-PII DOM diagnostic also recognizes live `AssignmentSubmissionViewer` schema.
    let diag = inspect_submission_dom_structure(&submission_html);
    assert_eq!(diag.components.len(), 1);
    assert_eq!(
        diag.components[0].component_name,
        "AssignmentSubmissionViewer"
    );
    assert!(diag.has_pdf_link);
    assert!(diag.has_graded_pdf_link);
    assert!(diag.has_original_pdf_link);
    assert!(diag.has_rubric_data);
    let diag_json = serde_json::to_string(&diag).expect("serialize live diagnostic");
    for secret in [
        "Missing self-loop on dead state",
        "Clean state diagram",
        "live_sig_001",
        "page1_sig",
        "310987654",
    ] {
        assert!(
            !diag_json.contains(secret),
            "diagnostic leaked `{secret}` in: {diag_json}"
        );
    }

    // Verify `render_gradescope_feedback_markdown` renders all live fields cleanly.
    let md = render_gradescope_feedback_markdown(hw1, &detail);
    assert!(md.contains("# HW 1: Finite Automata — Gradescope Feedback"));
    assert!(md.contains("95 / 100 (95.0%)"));
    assert!(md.contains("2026-01-23T21:42:18-05:00"));
    assert!(md.contains("## Rubric Breakdown"));
    assert!(md.contains("| 1.1 DFA Construction | **DFA Correctness:** Missing self-loop on dead state | -2 | Yes |"));
    assert!(md.contains(
        "| 1.1 DFA Construction | **DFA Correctness:** Incorrect accept state set | -10 | No |"
    ));
    assert!(md.contains("| 1.2 NFA to DFA Subset Construction | **Subset Construction:** Omitted epsilon-closure step on q2 | -3 | Yes |"));
    assert!(md.contains("## Grader Comments"));
    assert!(md.contains(
        "- **1.1 DFA Construction:** Clean state diagram; remember to make delta total on the dead state."
    ));
    assert!(md.contains(
        "- **1.1 DFA Construction:** [Page 1] Add transitions for 0 and 1 looping back to q_dead here."
    ));
    assert!(md.contains(
        "- **1.2 NFA to DFA Subset Construction:** Subset table is accurate except for the missing epsilon closure."
    ));
    assert!(md.contains(
        "- **1.2 NFA to DFA Subset Construction:** [Page 2] Include q4 via epsilon transition from q2."
    ));
}
