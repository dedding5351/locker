mod common;

use std::sync::Arc;

use common::mock_canvas::{MockCanvasConfig, MockCanvasHarness};
use common::mock_gradescope::MockGradescopeHarness;
use locker_lib::auth::{
    verify_and_store_pat, CredentialStore, MemoryCredentialStore, StoredCookie, VerifiedAuthResult,
};
use locker_lib::commands::connector_cmds::{
    connector_connect_gradescope_cookies_inner, connector_diagnose_gradescope_submission_inner,
    connector_disconnect_inner, connector_fetch_remote_courses_inner, connector_link_course_inner,
    connector_link_submission_inner, connector_list_accounts_inner, connector_remove_account_inner,
    connector_sync_start_inner,
};
use locker_lib::connectors::gradescope::{
    GRADESCOPE_SESSION_COOKIE_NAME, GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME,
};
use locker_lib::db::{Database, UpsertInstitution};
use locker_lib::error::LockerError;
use locker_lib::harvester::classifier::HarvesterConfig;
use locker_lib::models::{ExternalPlatformKind, SearchEntityKind, SyncOptions, SyncRunStatus};
use locker_lib::search::search_query;
use locker_lib::sync::{
    DatabaseSyncStorage, ExternalSyncManager, FtsSearchIndexer, KeychainCredentialProvider,
    RecordingEventSink, RecordingExternalSyncEventSink, SyncOrchestrator, VaultLayoutSink,
};
use tempfile::TempDir;

fn build_canvas_orchestrator(
    vault_root: &std::path::Path,
    db: &Database,
    cred_store: Arc<dyn CredentialStore>,
    events: Arc<RecordingEventSink>,
) -> SyncOrchestrator {
    let creds = Arc::new(KeychainCredentialProvider::new(
        cred_store,
        db.clone(),
        true,
    ));
    let storage = Arc::new(DatabaseSyncStorage::new(db.clone()));
    let vault = Arc::new(VaultLayoutSink::new(vault_root.to_path_buf(), db.clone()));
    let indexer = Arc::new(FtsSearchIndexer::new(db.clone(), vault_root.to_path_buf()));
    let harvester_cfg = HarvesterConfig {
        allow_loopback_for_tests: true,
        ..HarvesterConfig::default()
    };
    SyncOrchestrator::new(creds, storage, vault, indexer, events, harvester_cfg)
}

fn persist_canvas_inst(db: &Database, verified: &VerifiedAuthResult) {
    db.upsert_institution(&UpsertInstitution {
        id: verified.institution_id.clone(),
        base_url: verified.base_url.clone(),
        display_name: verified.display_name.clone(),
        auth_method: verified.auth_method,
        canvas_user_id: Some(verified.user.id),
        user_name: Some(verified.user.name.clone()),
        user_email: verified.user.primary_email.clone(),
        user_avatar_url: verified.user.avatar_url.clone(),
        last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
    })
    .expect("persist institution");
}

fn make_gradescope_cookies(session: &str, signed_token: &str) -> Vec<StoredCookie> {
    vec![
        StoredCookie {
            name: GRADESCOPE_SESSION_COOKIE_NAME.to_string(),
            value: session.to_string(),
            domain: Some("127.0.0.1".to_string()),
            path: Some("/".to_string()),
            secure: false,
            http_only: true,
            expires_at: None,
        },
        StoredCookie {
            name: GRADESCOPE_SIGNED_TOKEN_COOKIE_NAME.to_string(),
            value: signed_token.to_string(),
            domain: Some("127.0.0.1".to_string()),
            path: Some("/".to_string()),
            secure: false,
            http_only: true,
            expires_at: None,
        },
    ]
}

#[tokio::test]
async fn e2e_gradescope_connector_with_canvas_vault_fts5_and_zero_leaks() {
    let canvas_harness = MockCanvasHarness::start_default().await;
    let gs_harness = MockGradescopeHarness::start_default().await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    // ------------------------------------------------------------------------
    // 0. Sync Canvas Course 101 first (populates courses, assignments, vault)
    // ------------------------------------------------------------------------
    let verified = verify_and_store_pat(
        &canvas_harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("Canvas PAT auth");
    persist_canvas_inst(&db, &verified);

    let orchestrator =
        build_canvas_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start(vec![101], Some(SyncOptions::default()))
        .await
        .expect("start Canvas sync for CS 101");
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);

    // ------------------------------------------------------------------------
    // 1. Gradescope: connect -> discover -> link -> sync -> AssignmentDetail + FTS5 + diagnostic
    // ------------------------------------------------------------------------
    let gs_account = connector_connect_gradescope_cookies_inner(
        &db,
        cred_store.as_ref(),
        Some(&gs_harness.gradescope_base_url),
        make_gradescope_cookies("gs_valid_session_abc123", "gs_valid_signed_tok_xyz789"),
        true,
    )
    .await
    .expect("connect Gradescope");
    assert_eq!(gs_account.platform, "gradescope");
    assert!(!gs_account.is_disconnected);
    assert!(!gs_account.session_expired);

    let gs_links =
        connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), &gs_account.id, true)
            .await
            .expect("fetch Gradescope courses");
    let gs_course_link = gs_links
        .iter()
        .find(|l| l.external_course_id == "701001")
        .expect("expected Gradescope student course 701001");
    assert!(
        !gs_links.iter().any(|l| l.external_course_id == "799999"),
        "instructor courses must never be returned as student course links"
    );

    let linked_gs = connector_link_course_inner(&db, &gs_course_link.id, Some(101), true)
        .expect("link Gradescope course 701001 -> Canvas 101");
    assert_eq!(linked_gs.course_id, Some(101));
    assert!(linked_gs.sync_enabled);

    let gs_sync = connector_sync_start_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        Some(gs_account.id.clone()),
        None,
        true,
    )
    .await
    .expect("sync Gradescope");
    assert_eq!(gs_sync.accounts_synced, 1);
    assert_eq!(gs_sync.courses_synced, 1);
    assert!(
        gs_sync.submissions_synced >= 2,
        "expected HW 1 + Project 1 synced, got: {gs_sync:?}"
    );
    assert!(
        gs_sync.files_downloaded >= 3,
        "expected Graded PDF + Original PDF + code archive/files, got: {gs_sync:?}"
    );

    // HW 1 auto-matched Canvas assignment 1001 ("HW 01 - Memory Allocator")!
    let hw1_detail = db
        .get_assignment_detail(1001)
        .unwrap()
        .expect("HW 01 detail");
    let gs_hw1 = hw1_detail
        .external_submissions
        .iter()
        .find(|s| s.platform == "gradescope")
        .expect("Gradescope HW 1 should auto-match Canvas assignment 1001");
    assert_eq!(gs_hw1.score, Some(92.0));
    assert_eq!(gs_hw1.max_score, Some(100.0));
    assert!(
        gs_hw1
            .rubric_json
            .as_deref()
            .unwrap_or("")
            .contains("unreachable state"),
        "expected rubric items/comments in rubric_json: {:?}",
        gs_hw1.rubric_json
    );
    assert!(
        gs_hw1
            .regrades_json
            .as_deref()
            .unwrap_or("")
            .contains("Pumping Lemma"),
        "expected regrade request in regrades_json: {:?}",
        gs_hw1.regrades_json
    );
    let feedback_rel = gs_hw1
        .feedback_md_path
        .as_deref()
        .expect("Gradescope Feedback.md path");
    assert!(vault_dir.path().join(feedback_rel).is_file());

    let graded_pdf = gs_hw1
        .files
        .iter()
        .find(|f| f.file_role == "graded_pdf")
        .expect("Graded Copy PDF stored");
    let original_pdf = gs_hw1
        .files
        .iter()
        .find(|f| f.file_role == "original_pdf")
        .expect("Original PDF stored");
    let expected_origin = format!("{}/", locker_lib::db::LOCKER_ASSET_ORIGIN);
    assert!(graded_pdf
        .asset_url
        .as_deref()
        .unwrap_or("")
        .starts_with(&expected_origin));
    assert!(original_pdf
        .asset_url
        .as_deref()
        .unwrap_or("")
        .starts_with(&expected_origin));
    let graded_path = graded_pdf.local_path.as_deref().unwrap();
    let original_path = original_pdf.local_path.as_deref().unwrap();
    assert!(graded_path.contains("My Submission/Gradescope/"));
    assert!(original_path.contains("My Submission/Gradescope/"));
    assert!(vault_dir.path().join(graded_path).is_file());
    assert!(vault_dir.path().join(original_path).is_file());

    // Programming submission (Project 1) synced to External/Gradescope/ + autograder JSON,
    // and manual relinking via `connector_link_submission_inner` attaches it to Assignment 1002!
    let all_cs101_ext = db.list_external_submissions_for_course(101).unwrap();
    let gs_proj1 = all_cs101_ext
        .iter()
        .find(|s| s.platform == "gradescope" && s.title.contains("Project 1"))
        .expect("expected Gradescope Project 1 submission");
    assert!(
        gs_proj1
            .autograder_json
            .as_deref()
            .unwrap_or("")
            .contains("test_minimization_edge_case"),
        "expected autograder test cases in autograder_json: {:?}",
        gs_proj1.autograder_json
    );
    assert!(
        gs_proj1
            .files
            .iter()
            .any(|f| f.file_role == "code_archive" || f.file_role == "code_file"),
        "expected programming code files/zip stored: {:?}",
        gs_proj1.files
    );

    connector_link_submission_inner(&db, &gs_proj1.id, Some(1002))
        .expect("relink Project 1 to Canvas assignment 1002");
    let a1002_detail = db
        .get_assignment_detail(1002)
        .unwrap()
        .expect("assignment 1002");
    assert!(a1002_detail
        .external_submissions
        .iter()
        .any(|s| s.id == gs_proj1.id));

    // Zero-PII Gradescope DOM diagnostic
    let diag = connector_diagnose_gradescope_submission_inner(
        &db,
        cred_store.as_ref(),
        &gs_account.id,
        "701001",
        "801001",
        "901001",
        true,
    )
    .await
    .expect("diagnose Gradescope submission DOM");
    assert!(diag.has_graded_pdf_link);
    assert!(diag.has_original_pdf_link);
    assert!(diag.has_rubric_data);

    // FTS5 finds text inside Gradescope Graded Copy PDF with hydrated local_path & asset_url!
    let gs_pdf_hits = search_query(&db, "\"unreachable state pruning\"", None).unwrap();
    let gs_hit = gs_pdf_hits
        .hits
        .iter()
        .find(|h| h.entity_kind == SearchEntityKind::Submission && h.course_id == 101)
        .expect("Gradescope Graded Copy PDF must be searchable in FTS5");
    assert!(gs_hit.local_path.is_some());
    assert!(gs_hit.asset_url.is_some());

    // Connected account listing check (Gradescope = 1)
    let listed_accounts = connector_list_accounts_inner(&db).unwrap();
    assert_eq!(listed_accounts.len(), 1);
    assert_eq!(listed_accounts[0].platform, "gradescope");

    // ------------------------------------------------------------------------
    // 2. Security invariants across mock harnesses: ZERO credential leaks & strictly read-only!
    // ------------------------------------------------------------------------
    assert!(!canvas_harness.s3_credential_leak_detected());
    assert!(!canvas_harness.forbidden_read_status_detected());
    assert!(!canvas_harness.forbidden_write_method_detected());
    assert!(!gs_harness.s3_credential_leak_detected());
}

#[tokio::test]
async fn e2e_external_session_expiry_disconnect_and_remove_preserve_or_clean_vault() {
    let canvas_harness = MockCanvasHarness::start_default().await;
    let gs_harness = MockGradescopeHarness::start_default().await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_pat(
        &canvas_harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("Canvas PAT auth");
    persist_canvas_inst(&db, &verified);

    let orchestrator =
        build_canvas_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator.start(vec![101], None).await.unwrap();
    assert_eq!(
        orchestrator.wait_until_settled().await.status,
        SyncRunStatus::Completed
    );

    // Connect, link, and sync Gradescope
    let gs_account = connector_connect_gradescope_cookies_inner(
        &db,
        cred_store.as_ref(),
        Some(&gs_harness.gradescope_base_url),
        make_gradescope_cookies("gs_valid_session_abc123", "gs_valid_signed_tok_xyz789"),
        true,
    )
    .await
    .unwrap();
    let links =
        connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), &gs_account.id, true)
            .await
            .unwrap();
    let link = links
        .iter()
        .find(|l| l.external_course_id == "701001")
        .unwrap();
    connector_link_course_inner(&db, &link.id, Some(101), true).unwrap();
    connector_sync_start_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        Some(gs_account.id.clone()),
        None,
        true,
    )
    .await
    .unwrap();

    let hw1_before = db.get_assignment_detail(1001).unwrap().unwrap();
    assert_eq!(hw1_before.external_submissions.len(), 1);
    let graded_path = hw1_before.external_submissions[0]
        .files
        .iter()
        .find(|f| f.file_role == "graded_pdf")
        .unwrap()
        .local_path
        .clone()
        .unwrap();
    assert!(vault_dir.path().join(&graded_path).is_file());

    // 1. Mid-lifecycle session expiry -> marks `session_expired = true` cleanly!
    gs_harness.expire_session_now();
    let err = connector_sync_start_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        Some(gs_account.id.clone()),
        None,
        true,
    )
    .await
    .expect_err("expired Gradescope session must fail with AuthRequired");
    assert!(matches!(err, LockerError::AuthRequired { .. }));
    let expired_acct = db.get_external_account(&gs_account.id).unwrap().unwrap();
    assert!(expired_acct.session_expired);

    // 2. Refresh session -> reconnect clears `session_expired`!
    gs_harness.refresh_session("gs_refreshed_session_v2", "gs_refreshed_signed_v2");
    let refreshed = connector_connect_gradescope_cookies_inner(
        &db,
        cred_store.as_ref(),
        Some(&gs_harness.gradescope_base_url),
        make_gradescope_cookies("gs_refreshed_session_v2", "gs_refreshed_signed_v2"),
        true,
    )
    .await
    .unwrap();
    assert_eq!(refreshed.id, gs_account.id);
    assert!(!refreshed.session_expired);
    assert!(!refreshed.is_disconnected);

    // 3. Disconnect wipes credential, marks `is_disconnected = true`, leaves local files intact!
    connector_disconnect_inner(&db, cred_store.as_ref(), &gs_account.id).unwrap();
    assert!(cred_store
        .load_platform("gradescope", &gs_account.id)
        .unwrap()
        .is_none());
    let disc = db.get_external_account(&gs_account.id).unwrap().unwrap();
    assert!(disc.is_disconnected);
    assert!(vault_dir.path().join(&graded_path).is_file());

    // 4. Remove account with `delete_local_data = false` preserves archived submissions & files!
    connector_remove_account_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        &gs_account.id,
        false,
    )
    .unwrap();
    assert!(connector_list_accounts_inner(&db).unwrap().is_empty());
    assert!(vault_dir.path().join(&graded_path).is_file());
    assert_eq!(
        db.get_assignment_detail(1001)
            .unwrap()
            .unwrap()
            .external_submissions
            .len(),
        1
    );

    // 5. Reconnect, re-sync, and remove with `delete_local_data = true` cleans files & DB!
    let gs_again = connector_connect_gradescope_cookies_inner(
        &db,
        cred_store.as_ref(),
        Some(&gs_harness.gradescope_base_url),
        make_gradescope_cookies("gs_refreshed_session_v2", "gs_refreshed_signed_v2"),
        true,
    )
    .await
    .unwrap();
    let links2 = connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), &gs_again.id, true)
        .await
        .unwrap();
    let link2 = links2
        .iter()
        .find(|l| l.external_course_id == "701001")
        .unwrap();
    connector_link_course_inner(&db, &link2.id, Some(101), true).unwrap();
    connector_sync_start_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        Some(gs_again.id.clone()),
        None,
        true,
    )
    .await
    .unwrap();

    connector_remove_account_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        &gs_again.id,
        true,
    )
    .unwrap();
    assert!(connector_list_accounts_inner(&db).unwrap().is_empty());
    assert!(
        !vault_dir.path().join(&graded_path).exists(),
        "delete_local_data=true must delete downloaded external files from disk"
    );
    assert!(db
        .get_assignment_detail(1001)
        .unwrap()
        .unwrap()
        .external_submissions
        .is_empty());
    assert!(!gs_harness.s3_credential_leak_detected());
}

#[tokio::test]
async fn e2e_gradescope_first_then_canvas_automatic_reconciliation() {
    let gs_harness = MockGradescopeHarness::start_default().await;
    let canvas_harness = MockCanvasHarness::start(MockCanvasConfig {
        include_cs4510_course: true,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let canvas_events = Arc::new(RecordingEventSink::new());

    // ------------------------------------------------------------------------
    // 1. Sync Gradescope CS 4510 BEFORE ANY Canvas course exists (standalone!)
    // ------------------------------------------------------------------------
    assert!(db.list_courses().unwrap().is_empty());

    let gs_account = connector_connect_gradescope_cookies_inner(
        &db,
        cred_store.as_ref(),
        Some(&gs_harness.gradescope_base_url),
        make_gradescope_cookies("gs_valid_session_abc123", "gs_valid_signed_tok_xyz789"),
        true,
    )
    .await
    .expect("connect Gradescope");

    let gs_links =
        connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), &gs_account.id, true)
            .await
            .expect("fetch Gradescope courses");
    let cs4510_link = gs_links
        .iter()
        .find(|l| l.external_course_id == "701001")
        .expect("expected Gradescope CS 4510 course 701001");
    assert_eq!(cs4510_link.course_id, None);
    assert_eq!(cs4510_link.match_confidence, "unmatched");

    // User enables standalone sync (`course_id = None, sync_enabled = true`)
    let enabled_standalone = connector_link_course_inner(&db, &cs4510_link.id, None, true)
        .expect("enable standalone sync");
    assert_eq!(enabled_standalone.course_id, None);
    assert!(enabled_standalone.sync_enabled);
    assert_eq!(enabled_standalone.match_confidence, "unmatched");

    let gs_sync = connector_sync_start_inner(
        &db,
        vault_dir.path(),
        cred_store.as_ref(),
        Some(gs_account.id.clone()),
        None,
        true,
    )
    .await
    .expect("standalone Gradescope sync");
    assert_eq!(gs_sync.accounts_synced, 1);
    assert_eq!(gs_sync.courses_synced, 1);
    assert!(gs_sync.submissions_synced >= 2);
    assert!(gs_sync.files_downloaded >= 3);

    // Assert standalone files exist under `External/Gradescope/...`
    let standalone_hw1_dir = "External/Gradescope/Fall 2025/CS 4510 - Automata and Complexity/HW 1";
    let standalone_graded_pdf = format!("{standalone_hw1_dir}/Graded Copy.pdf");
    let standalone_orig_pdf = format!("{standalone_hw1_dir}/Original.pdf");
    let standalone_feedback_md = format!("{standalone_hw1_dir}/Gradescope Feedback.md");
    assert!(
        vault_dir.path().join(&standalone_graded_pdf).is_file(),
        "expected standalone Graded Copy.pdf at {standalone_graded_pdf}"
    );
    assert!(
        vault_dir.path().join(&standalone_orig_pdf).is_file(),
        "expected standalone Original.pdf at {standalone_orig_pdf}"
    );
    assert!(
        vault_dir.path().join(&standalone_feedback_md).is_file(),
        "expected standalone Gradescope Feedback.md at {standalone_feedback_md}"
    );

    // Assert standalone PDF is immediately searchable in FTS5 under course_id = 0!
    let pre_hits = search_query(&db, "\"unreachable state pruning\"", None).unwrap();
    let pre_hit = pre_hits
        .hits
        .iter()
        .find(|h| h.entity_kind == SearchEntityKind::Submission && h.course_id == 0)
        .expect("standalone Gradescope PDF must be searchable in FTS5 with course_id = 0");
    assert_eq!(pre_hit.course_label, "Fall 2025 · CS 4510 (Gradescope)");
    assert_eq!(
        pre_hit.local_path.as_deref(),
        Some(standalone_graded_pdf.as_str())
    );

    // Assert standalone Gradescope submissions appear cleanly in `library_get_global_my_work`!
    let pre_my_work = db.get_global_my_work(None).unwrap();
    let standalone_hw1_work = pre_my_work
        .iter()
        .find(|e| e.is_standalone_external && e.assignment_name == "HW 1")
        .expect("standalone Gradescope HW 1 must appear in global My Work");
    assert_eq!(standalone_hw1_work.course_id, 0);
    assert!(standalone_hw1_work.assignment_id < 0);
    assert!(standalone_hw1_work.submission_id < 0);
    assert_eq!(standalone_hw1_work.course_code, "CS 4510");
    assert_eq!(standalone_hw1_work.course_name, "Automata and Complexity");
    assert_eq!(standalone_hw1_work.term_name, "Fall 2025");
    assert_eq!(
        standalone_hw1_work.external_platform,
        Some(ExternalPlatformKind::Gradescope)
    );
    assert_eq!(standalone_hw1_work.external_submission_count, 1);
    assert!(standalone_hw1_work.attachments.len() >= 2);
    assert!(standalone_hw1_work.external_submission_id.is_some());
    assert_eq!(
        standalone_hw1_work.external_course_link_id.as_deref(),
        Some(cs4510_link.id.as_str())
    );

    // ------------------------------------------------------------------------
    // 2. Now add & sync Canvas CS-4510-A from MockCanvasHarness (NO Gradescope re-sync!)
    // ------------------------------------------------------------------------
    let verified = verify_and_store_pat(
        &canvas_harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("Canvas PAT auth");
    persist_canvas_inst(&db, &verified);

    let orchestrator = build_canvas_orchestrator(
        vault_dir.path(),
        &db,
        cred_store.clone(),
        canvas_events.clone(),
    );
    orchestrator
        .start(vec![4510], Some(SyncOptions::default()))
        .await
        .expect("start Canvas sync for CS-4510-A");
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);

    // ------------------------------------------------------------------------
    // 3. Assert automatic two-way reconciliation WITHOUT re-syncing Gradescope!
    // ------------------------------------------------------------------------
    let reconciled_link = db
        .get_external_course_link(&cs4510_link.id)
        .unwrap()
        .expect("Gradescope link still exists");
    assert_eq!(
        reconciled_link.course_id,
        Some(4510),
        "external_course_links.course_id must flip automatically to Canvas course 4510"
    );
    assert_eq!(reconciled_link.match_confidence, "exact");

    // AssignmentDetail for Canvas HW 1 (45101) now includes the reconciled Gradescope submission!
    let hw1_detail = db
        .get_assignment_detail(45101)
        .unwrap()
        .expect("Canvas HW 1 assignment detail");
    let gs_hw1 = hw1_detail
        .external_submissions
        .iter()
        .find(|s| s.platform == "gradescope")
        .expect("reconciled Gradescope HW 1 must attach to Canvas assignment 45101");
    assert_eq!(gs_hw1.course_id, Some(4510));
    assert_eq!(gs_hw1.assignment_id, Some(45101));
    assert_eq!(gs_hw1.score, Some(92.0));
    assert!(
        gs_hw1
            .rubric_json
            .as_deref()
            .unwrap_or("")
            .contains("unreachable state"),
        "expected rubric items preserved after reconciliation: {:?}",
        gs_hw1.rubric_json
    );

    // Files relocated cleanly into `.../Assignments/HW 1/My Submission/Gradescope/`!
    let relocated_graded = gs_hw1
        .files
        .iter()
        .find(|f| f.file_role == "graded_pdf")
        .expect("relocated Graded Copy PDF")
        .local_path
        .as_deref()
        .expect("graded PDF local_path");
    let relocated_orig = gs_hw1
        .files
        .iter()
        .find(|f| f.file_role == "original_pdf")
        .expect("relocated Original PDF")
        .local_path
        .as_deref()
        .expect("original PDF local_path");
    let relocated_fb = gs_hw1
        .feedback_md_path
        .as_deref()
        .expect("relocated Gradescope Feedback.md");

    assert!(
        relocated_graded.contains("Assignments/HW 1/My Submission/Gradescope/Graded Copy.pdf"),
        "unexpected relocated graded PDF path: {relocated_graded}"
    );
    assert!(
        relocated_orig.contains("Assignments/HW 1/My Submission/Gradescope/Original.pdf"),
        "unexpected relocated original PDF path: {relocated_orig}"
    );
    assert!(
        relocated_fb.contains("Assignments/HW 1/My Submission/Gradescope Feedback.md"),
        "unexpected relocated feedback path: {relocated_fb}"
    );
    assert!(vault_dir.path().join(relocated_graded).is_file());
    assert!(vault_dir.path().join(relocated_orig).is_file());
    assert!(vault_dir.path().join(relocated_fb).is_file());

    // Old standalone HW 1 files were moved (not duplicated) and old HW 1 directory pruned!
    assert!(!vault_dir.path().join(&standalone_graded_pdf).exists());
    assert!(!vault_dir.path().join(&standalone_orig_pdf).exists());
    assert!(!vault_dir.path().join(&standalone_feedback_md).exists());
    assert!(!vault_dir.path().join(standalone_hw1_dir).exists());

    // FTS5 search now points directly to Canvas course 4510 & relocated file!
    let post_hits = search_query(&db, "\"unreachable state pruning\"", None).unwrap();
    assert!(
        !post_hits.hits.iter().any(|h| h.course_id == 0),
        "stale course_id = 0 FTS5 row must be replaced: {:?}",
        post_hits.hits
    );
    let post_hit = post_hits
        .hits
        .iter()
        .find(|h| h.entity_kind == SearchEntityKind::Submission && h.course_id == 4510)
        .expect("FTS5 search must now point to Canvas course 4510");
    assert_eq!(post_hit.course_label, "2025 Fall · CS-4510-A");
    assert_eq!(post_hit.local_path.as_deref(), Some(relocated_graded));

    assert!(!gs_harness.s3_credential_leak_detected());
    assert!(!canvas_harness.s3_credential_leak_detected());
    assert!(!canvas_harness.forbidden_write_method_detected());
}

#[tokio::test]
async fn e2e_background_external_sync_manager_progress_and_cancel() {
    let gs_harness = MockGradescopeHarness::start_default().await;
    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());

    let gs_account = connector_connect_gradescope_cookies_inner(
        &db,
        cred_store.as_ref(),
        Some(&gs_harness.gradescope_base_url),
        make_gradescope_cookies("gs_valid_session_abc123", "gs_valid_signed_tok_xyz789"),
        true,
    )
    .await
    .expect("connect Gradescope");

    let links =
        connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), &gs_account.id, true)
            .await
            .expect("fetch Gradescope courses");
    let cs6250_link = links
        .iter()
        .find(|l| l.external_course_id == "701002")
        .expect("Gradescope CS 6250 link");
    let cs4510_link = links
        .iter()
        .find(|l| l.external_course_id == "701001")
        .expect("Gradescope CS 4510 link");
    // Enable clean zero-warning course `701002` first to test `Completed`
    connector_link_course_inner(&db, &cs6250_link.id, None, true)
        .expect("enable standalone sync for 701002");

    // ------------------------------------------------------------------------
    // Part A: Non-blocking start returns immediately, emits progress & finished, settles Completed
    // ------------------------------------------------------------------------
    let events = Arc::new(RecordingExternalSyncEventSink::new());
    let manager = ExternalSyncManager::new(
        db.clone(),
        vault_dir.path().to_path_buf(),
        cred_store.clone(),
        events.clone(),
        true,
    );
    assert_eq!(manager.get_status().status, SyncRunStatus::Idle);

    let initial_snap = manager
        .start(Some(gs_account.id.clone()), None)
        .await
        .expect("non-blocking external sync start");
    assert_eq!(initial_snap.status, SyncRunStatus::Running);
    let run_id = initial_snap.run_id.clone().expect("run_id populated");
    assert_eq!(initial_snap.platform.as_deref(), Some("gradescope"));
    assert_eq!(initial_snap.courses_total, 1);

    let settled = manager.wait_until_settled().await;
    assert_eq!(settled.status, SyncRunStatus::Completed);
    assert_eq!(settled.run_id.as_deref(), Some(run_id.as_str()));
    assert!(settled.finished_at.is_some());
    assert!(settled.active_course_name.is_none());
    assert!(settled.active_item_label.is_none());
    assert_eq!(settled.courses_done, 1);
    assert_eq!(settled.submissions_synced, 1);
    assert!(settled.warnings.is_empty());
    assert!(settled.summary.is_some());

    let progress_evs = events.progress_events();
    assert!(
        progress_evs.len() >= 3,
        "expected multiple live external_sync:progress events, got {}",
        progress_evs.len()
    );
    assert!(progress_evs
        .iter()
        .all(|e| e.run_id == run_id && e.status == SyncRunStatus::Running));
    assert!(progress_evs
        .iter()
        .any(|e| e.active_item_label.as_deref() == Some("Spanning Tree Protocol Lab")));

    let finished_evs = events.finished_events();
    assert_eq!(finished_evs.len(), 1);
    assert_eq!(finished_evs[0].run_id, run_id);
    assert_eq!(finished_evs[0].status, SyncRunStatus::Completed);
    assert!(finished_evs[0].error_message.is_none());

    // ------------------------------------------------------------------------
    // Part B: Single-flight rejection & instant cooperative cancellation -> Cancelled
    // ------------------------------------------------------------------------
    connector_link_course_inner(&db, &cs4510_link.id, None, true)
        .expect("enable standalone sync for 701001");
    let slow_events = Arc::new(RecordingExternalSyncEventSink::new());
    let slow_manager = ExternalSyncManager::new(
        db.clone(),
        vault_dir.path().to_path_buf(),
        cred_store.clone(),
        slow_events.clone(),
        true,
    )
    .with_gradescope_request_delay_ms(Some(200));

    let running_snap = slow_manager
        .start(Some(gs_account.id.clone()), None)
        .await
        .expect("start slow background external sync");
    assert_eq!(running_snap.status, SyncRunStatus::Running);

    // Single-flight check: second concurrent start rejects cleanly!
    let dup_err = slow_manager
        .start(Some(gs_account.id.clone()), None)
        .await
        .expect_err("concurrent external sync must be rejected");
    assert!(matches!(dup_err, LockerError::InvalidInput { .. }));

    // Trigger CancellationToken immediately
    let _cancelling = slow_manager.cancel().await.expect("cancel external sync");
    let cancelled_snap = slow_manager.wait_until_settled().await;
    assert_eq!(cancelled_snap.status, SyncRunStatus::Cancelled);
    assert!(cancelled_snap.finished_at.is_some());
    assert!(cancelled_snap.summary.is_some());

    let slow_finished = slow_events.finished_events();
    assert_eq!(slow_finished.len(), 1);
    assert_eq!(slow_finished[0].status, SyncRunStatus::Cancelled);

    // ------------------------------------------------------------------------
    // Part C: Expired session cleanly transitions background manager to PausedAuth
    // ------------------------------------------------------------------------
    gs_harness.expire_session_now();
    let auth_events = Arc::new(RecordingExternalSyncEventSink::new());
    let auth_manager = ExternalSyncManager::new(
        db.clone(),
        vault_dir.path().to_path_buf(),
        cred_store.clone(),
        auth_events.clone(),
        true,
    );
    let _ = auth_manager
        .start(Some(gs_account.id.clone()), None)
        .await
        .expect("start external sync with expired session");
    let auth_settled = auth_manager.wait_until_settled().await;
    assert_eq!(auth_settled.status, SyncRunStatus::PausedAuth);
    assert!(auth_settled.error_message.is_some());
    assert_eq!(auth_events.finished_events().len(), 1);
    assert_eq!(
        auth_events.finished_events()[0].status,
        SyncRunStatus::PausedAuth
    );

    assert!(!gs_harness.s3_credential_leak_detected());
}

#[tokio::test]
async fn e2e_demo_gradescope_skipped_by_auto_sync_and_succeeds_map_courses_and_sync_without_expiring(
) {
    let vault_dir = TempDir::new().expect("temp vault");
    let cred_store = Arc::new(MemoryCredentialStore::default());
    let state =
        locker_lib::new_test_app_state(vault_dir.path().to_path_buf(), cred_store.clone(), true)
            .expect("init test AppState");

    let db = state.database();
    locker_lib::demo::seed_demo_vault(vault_dir.path(), &db).expect("seed demo vault");

    // Verify seeded demo Gradescope account starts healthy and has zero stored credentials.
    let before = db
        .get_external_account("demo-ext-gradescope")
        .expect("load demo gradescope account")
        .expect("demo-ext-gradescope should exist");
    assert_eq!(before.auth_method, "demo");
    assert!(!before.is_disconnected);
    assert!(!before.session_expired);
    assert!(cred_store
        .load_platform("gradescope", "demo-ext-gradescope")
        .expect("read cred store")
        .is_none());

    // 1. AutoSyncManager must skip `auth_method == "demo"` external accounts and never expire them.
    let _auto_status = state
        .auto_sync_manager()
        .run_auto_sync_cycle()
        .await
        .expect("auto-sync cycle should complete cleanly on Demo Vault");
    let _ = state.external_sync_manager().wait_until_settled().await;
    assert_eq!(
        state.external_sync_manager().get_status().status,
        SyncRunStatus::Idle,
        "AutoSyncManager must not launch an external sync run for demo-only Gradescope accounts"
    );
    let after_auto = db
        .get_external_account("demo-ext-gradescope")
        .unwrap()
        .unwrap();
    assert!(
        !after_auto.session_expired,
        "demo-ext-gradescope must never flip to session_expired after AutoSyncManager runs"
    );

    // 2. Map Courses (`connector_fetch_remote_courses_inner`) returns seeded course links cleanly.
    let links =
        connector_fetch_remote_courses_inner(&db, cred_store.as_ref(), "demo-ext-gradescope", true)
            .await
            .expect("connector_fetch_remote_courses must succeed for demo Gradescope account");
    assert!(
        links.iter().any(|l| l.course_id == Some(101)),
        "expected seeded CS 101 link, got: {links:?}"
    );
    let after_map = db
        .get_external_account("demo-ext-gradescope")
        .unwrap()
        .unwrap();
    assert!(!after_map.session_expired);

    // 3. Explicit external sync via ExternalSyncManager succeeds cleanly with zero warnings & never expires.
    let _running = state
        .external_sync_manager()
        .start(Some("demo-ext-gradescope".into()), None)
        .await
        .expect("start demo Gradescope sync");
    let settled = state.external_sync_manager().wait_until_settled().await;
    assert_eq!(settled.status, SyncRunStatus::Completed);
    assert!(
        settled.warnings.is_empty(),
        "warnings: {:?}",
        settled.warnings
    );
    assert!(settled.error_message.is_none());
    let summary = settled.summary.expect("sync summary");
    assert_eq!(summary.accounts_synced, 1);
    assert!(summary.courses_synced >= 1);

    let after_sync = db
        .get_external_account("demo-ext-gradescope")
        .unwrap()
        .unwrap();
    assert!(!after_sync.session_expired);

    // 4. Multi-account blocking external sync (`account_id = None`) also succeeds without expiring demo account.
    let blocking_res =
        connector_sync_start_inner(&db, vault_dir.path(), cred_store.as_ref(), None, None, true)
            .await
            .expect("blocking external sync should succeed cleanly for demo account");
    assert_eq!(blocking_res.accounts_synced, 1);
    assert!(blocking_res.warnings.is_empty());
    let after_blocking = db
        .get_external_account("demo-ext-gradescope")
        .unwrap()
        .unwrap();
    assert!(!after_blocking.session_expired);
}
