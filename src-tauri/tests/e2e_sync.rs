mod common;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use http::{header, Request, StatusCode};
use locker_lib::auth::{
    verify_and_store_cookies, verify_and_store_pat, CredentialStore, MemoryCredentialStore,
    StoredCookie,
};
use locker_lib::canvas::{CanvasClient, CanvasClientConfig};
use locker_lib::commands::auth_cmds::{
    connect_cookie_account_inner, connect_pat_account_inner, disconnect_account_inner,
    list_accounts_inner, validate_account_inner,
};
use locker_lib::commands::library_cmds::{
    attach_local_file_to_resource_inner, attach_local_submission_inner,
};
use locker_lib::commands::sync_cmds::fetch_remote_courses_for_account_inner;
use locker_lib::db::{Database, UpsertInstitution};
use locker_lib::demo::seed_demo_vault;
use locker_lib::error::LockerError;
use locker_lib::harvester::classifier::HarvesterConfig;
use locker_lib::models::{
    AuthMethod, AutoDiscoverMode, CourseActivityStatus, CourseSyncPolicy, CourseSyncStatus,
    EnrollmentState, ExternalPlatformKind, LayoutPreset, LinkedResourceStatus, LinkedResourceTier,
    MyWorkFilter, SearchEntityKind, SearchFilters, SessionState, SyncOptions, SyncRunStatus,
    SyncStage, VaultSettingsPatch,
};
use locker_lib::search::extractor::create_simple_pdf_bytes;
use locker_lib::search::fts::search_query;
use locker_lib::sync::{
    AutoSyncManager, DatabaseSyncStorage, ExternalSyncManager, FtsSearchIndexer,
    KeychainCredentialProvider, NoopExternalSyncEventSink, RecordingEventSink, SyncOrchestrator,
    VaultLayoutSink,
};
use locker_lib::vault::fs_ops::sha256_file;
use locker_lib::vault::organizer::{execute_reorganize, plan_reorganize};
use locker_lib::vault::protocol::handle_locker_asset_request;
use tempfile::TempDir;

use common::mock_canvas::{ExpiryMode, MockCanvasConfig, MockCanvasHarness, RateLimitMode};

fn fast_test_canvas_config() -> CanvasClientConfig {
    CanvasClientConfig {
        allow_localhost_http: true,
        initial_backoff_ms: 10,
        max_backoff_ms: 50,
        rate_limit_min_jitter_ms: 0,
        rate_limit_max_jitter_ms: 1,
        connect_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(10),
        download_timeout: Duration::from_secs(15),
        ..CanvasClientConfig::default()
    }
}

fn build_test_orchestrator(
    vault_root: &Path,
    db: &Database,
    cred_store: Arc<dyn CredentialStore>,
    events: Arc<RecordingEventSink>,
) -> SyncOrchestrator {
    let provider = Arc::new(KeychainCredentialProvider::with_client_config(
        cred_store,
        db.clone(),
        fast_test_canvas_config(),
    ));
    let storage = Arc::new(DatabaseSyncStorage::new(db.clone()));
    let vault = Arc::new(VaultLayoutSink::new(vault_root.to_path_buf(), db.clone()));
    let indexer = Arc::new(FtsSearchIndexer::new(db.clone(), vault_root.to_path_buf()));
    let harvester_cfg = HarvesterConfig {
        allow_loopback_for_tests: true,
        connect_timeout_secs: 5,
        body_timeout_secs: 15,
        ..HarvesterConfig::default()
    };

    SyncOrchestrator::new(provider, storage, vault, indexer, events, harvester_cfg)
}

fn persist_verified_inst(db: &Database, verified: &locker_lib::auth::VerifiedAuthResult) {
    let info = verified.to_institution_info(chrono::Utc::now().to_rfc3339());
    db.upsert_institution(&UpsertInstitution {
        id: info.id,
        base_url: info.base_url,
        display_name: info.display_name,
        auth_method: info.auth_method,
        canvas_user_id: info.canvas_user_id,
        user_name: info.user_name,
        user_email: info.user_email,
        user_avatar_url: info.user_avatar_url,
        last_verified_at: info.last_verified_at,
    })
    .expect("upsert verified institution");
}

fn make_session_cookie(token: &str) -> Vec<StoredCookie> {
    vec![StoredCookie {
        name: "canvas_session".to_string(),
        value: token.to_string(),
        domain: Some("127.0.0.1".to_string()),
        path: Some("/".to_string()),
        secure: false,
        http_only: true,
        expires_at: None,
    }]
}

#[tokio::test]
async fn e2e_full_sync_cookie_auth_covers_all_core_scenarios() {
    // Scenarios 1–7: Cookie auth (while(1);), pagination, 429 retry recovery, 3 courses across
    // 2 terms (active + concluded), PHIL 204 hidden Files tab 403 recovery (9001 + 9002),
    // cross-origin S3 redirect without cookie leak, 5-link "Week 4 Readings" harvesting + FTS5,
    // assignments + submissions + rubric + comments + manual attachment upgrade.
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        rate_limit_burst_count: 1,
        rate_limit_mode: RateLimitMode::TooManyRequests429,
        courses_page_size: 2,
        files_page_size: 2,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    // Scenario 1: Cookie Auth + while(1); verification
    let verified = verify_and_store_cookies(
        &harness.canvas_base_url,
        make_session_cookie("valid_session"),
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("cookie auth verification should succeed");
    assert_eq!(verified.user.name, "Ada Lovelace");
    persist_verified_inst(&db, &verified);

    // Scenario 2 & 3: Paginated course discovery across 2 terms (active + concluded)
    let client = CanvasClient::with_config(harness.cookie_credential(), fast_test_canvas_config())
        .expect("build canvas client");
    let remote_courses = client.list_courses().await.expect("list paginated courses");
    assert_eq!(remote_courses.len(), 3, "expected 3 courses across 2 pages");
    let cs101 = remote_courses.iter().find(|c| c.id == 101).unwrap();
    let phil204 = remote_courses.iter().find(|c| c.id == 204).unwrap();
    let math240 = remote_courses.iter().find(|c| c.id == 240).unwrap();
    assert_eq!(cs101.term_name(), "2025 Fall");
    assert_eq!(cs101.derived_enrollment_state(), EnrollmentState::Active);
    assert_eq!(phil204.term_name(), "2025 Fall");
    assert_eq!(math240.term_name(), "2025 Spring");
    assert_eq!(
        math240.derived_enrollment_state(),
        EnrollmentState::Completed
    );

    // Execute real SyncOrchestrator across all 3 courses
    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    let started = orchestrator
        .start(vec![101, 204, 240], Some(SyncOptions::default()))
        .await
        .expect("start sync");
    assert!(!started.run_id.is_empty());

    let final_snap = orchestrator.wait_until_settled().await;
    assert!(
        matches!(
            final_snap.status,
            SyncRunStatus::Completed | SyncRunStatus::Partial
        ),
        "unexpected final sync status: {:?} (warnings: {:?})",
        final_snap.status,
        final_snap.warnings
    );
    assert_eq!(
        final_snap.courses_done, 3,
        "expected 3 synced courses, got {} (courses: {:?}, warnings: {:?})",
        final_snap.courses_done, final_snap.courses, final_snap.warnings
    );
    assert_eq!(events.finished_events().len(), 1);

    // Scenario 3: Verify all 3 courses persisted with correct terms & enrollment states
    let courses = db.list_courses().expect("list synced courses");
    assert_eq!(courses.len(), 3);
    assert!(courses
        .iter()
        .any(|c| c.id == 101 && c.term_name == "2025 Fall"));
    assert!(courses
        .iter()
        .any(|c| c.id == 204 && c.term_name == "2025 Fall"));
    assert!(courses.iter().any(|c| {
        c.id == 240
            && c.term_name == "2025 Spring"
            && c.enrollment_state == EnrollmentState::Completed
    }));

    // Scenario 4: PHIL 204 hidden Files tab (403) -> non-fatal sync:warning + files 9001 & 9002 recovered!
    let warnings = events.warning_events();
    assert!(
        warnings
            .iter()
            .any(|w| w.course_id == Some(204) && w.stage == SyncStage::Files),
        "expected non-fatal Files-stage warning for PHIL 204, got: {warnings:?}"
    );
    let phil_files = db.list_course_files(204).expect("list PHIL 204 files");
    let f9001 = phil_files
        .iter()
        .find(|f| f.id == 9001)
        .expect("file 9001 recovered from modules/html");
    let f9002 = phil_files
        .iter()
        .find(|f| f.id == 9002)
        .expect("file 9002 recovered from html verifier link");
    assert_eq!(f9001.download_status, "downloaded");
    assert_eq!(f9002.download_status, "downloaded");
    assert!(vault_dir
        .path()
        .join(f9001.local_path.as_deref().unwrap())
        .is_file());
    assert!(vault_dir
        .path()
        .join(f9002.local_path.as_deref().unwrap())
        .is_file());

    // Scenario 5: Cross-origin S3 download redirect MUST NEVER leak cookies or Authorization!
    assert!(
        harness.s3_request_count() >= 1,
        "expected at least one file download redirected through mock S3"
    );
    assert!(
        !harness.s3_credential_leak_detected(),
        "SECURITY VIOLATION: Canvas credentials leaked to S3 host!"
    );

    // Scenario 6: "Week 4 Readings" 5-link deep harvesting
    let wk4 = db
        .get_page_detail("101:week-4-readings")
        .expect("get week-4-readings")
        .expect("week-4-readings exists");
    let wk4_md_path = wk4.local_md_path.as_deref().expect("wk4 local_md_path");
    let wk4_snap_path = wk4.snapshot_path.as_deref().expect("wk4 snapshot_path");
    assert!(vault_dir.path().join(wk4_md_path).is_file());
    assert!(vault_dir.path().join(wk4_snap_path).is_file());
    let wk4_snap_html = fs::read_to_string(vault_dir.path().join(wk4_snap_path)).unwrap();
    assert!(
        wk4_snap_html.contains("data-locker-kind="),
        "HTML snapshot should annotate links with data-locker-kind"
    );

    // 6.1 Canvas PDF 5002 downloaded & referenced
    assert!(
        wk4.referenced_files.iter().any(|f| f.id == "5002"),
        "expected Canvas file 5002 referenced by Week 4 Readings"
    );
    let f5002 = db.get_file(5002).unwrap().expect("file 5002 exists");
    assert_eq!(f5002.download_status, "downloaded");
    assert!(vault_dir
        .path()
        .join(f5002.local_path.as_deref().unwrap())
        .is_file());

    // 6.2–6.5 Check all 4 external linked resources
    let resources = db.list_course_linked_resources(101).unwrap();
    let attention_res = resources
        .iter()
        .find(|r| r.original_url.ends_with("/papers/attention.pdf"))
        .expect("external attention.pdf harvested");
    assert_eq!(attention_res.tier, LinkedResourceTier::ExternalFile);
    assert_eq!(attention_res.status, LinkedResourceStatus::Downloaded);
    let att_path = attention_res.local_path.as_deref().unwrap();
    assert!(vault_dir.path().join(att_path).is_file());

    let article_res = resources
        .iter()
        .find(|r| r.original_url.ends_with("/articles/memory-hierarchy"))
        .expect("public memory-hierarchy article archived");
    assert_eq!(article_res.tier, LinkedResourceTier::WebArticle);
    assert_eq!(article_res.status, LinkedResourceStatus::Archived);
    let art_md_path = article_res.local_path.as_deref().unwrap();
    assert!(vault_dir.path().join(art_md_path).is_file());
    let art_snap_rel = format!(".locker/snapshots/articles/{}.html", article_res.id);
    assert!(vault_dir.path().join(&art_snap_rel).is_file());
    let art_snap_html = fs::read_to_string(vault_dir.path().join(&art_snap_rel)).unwrap();
    assert!(
        art_snap_html.contains("locker-asset://localhost/.locker/blobs/")
            || art_snap_html.contains("http://locker-asset.localhost/.locker/blobs/"),
        "article offline HTML snapshot should localize inline images into .locker/blobs/"
    );
    let blob_dir = vault_dir.path().join(".locker/blobs").join(&article_res.id);
    assert!(
        blob_dir.is_dir() && fs::read_dir(&blob_dir).unwrap().next().is_some(),
        "expected localized inline image file in {}",
        blob_dir.display()
    );

    let locked_res = resources
        .iter()
        .find(|r| r.original_url.ends_with("/journal/locked"))
        .expect("/journal/locked bookmarked");
    assert_eq!(locked_res.tier, LinkedResourceTier::Bookmark);
    assert_eq!(locked_res.status, LinkedResourceStatus::AuthRequired);

    let panopto_res = resources
        .iter()
        .find(|r| r.original_url.contains("panopto.com"))
        .expect("panopto bookmarked");
    assert_eq!(panopto_res.tier, LinkedResourceTier::Bookmark);
    assert_eq!(panopto_res.status, LinkedResourceStatus::StreamingEmbed);

    // Verify FTS5 search finds phrase ONLY inside harvested external PDF `attention.pdf`!
    let attention_hits = search_query(&db, "\"scaled dot-product attention\"", None)
        .expect("FTS5 search for scaled dot-product attention");
    assert!(
        attention_hits
            .hits
            .iter()
            .any(|h| h.entity_id == attention_res.id),
        "expected external PDF hit for 'scaled dot-product attention', got: {:?}",
        attention_hits.hits
    );

    // Verify FTS5 search finds archived web article prose!
    let article_hits = search_query(
        &db,
        "memory hierarchy",
        Some(&SearchFilters {
            entity_kinds: Some(vec![SearchEntityKind::Article]),
            ..Default::default()
        }),
    )
    .expect("FTS5 search for memory hierarchy article");
    assert!(
        article_hits
            .hits
            .iter()
            .any(|h| h.entity_id == article_res.id),
        "expected archived web article in FTS5 results, got: {:?}",
        article_hits.hits
    );

    // Scenario 7: Assignments + Submissions + Rubrics + Comments + Text Entry + Unsubmitted
    let a1 = db
        .get_assignment_detail(1001)
        .unwrap()
        .expect("assignment 1001 exists");
    assert_eq!(a1.rubric.len(), 2);
    assert_eq!(a1.rubric[0].earned_points, Some(60.0));
    assert_eq!(a1.rubric[1].earned_points, Some(34.0));
    let sub1 = a1.submission.expect("assignment 1001 has submission");
    assert_eq!(sub1.score, Some(94.0));
    assert_eq!(sub1.attachments.len(), 2);
    assert_eq!(sub1.comments.len(), 2);
    assert!(sub1.feedback_md_path.is_some());
    assert!(vault_dir
        .path()
        .join(sub1.feedback_md_path.as_deref().unwrap())
        .is_file());
    for att in &sub1.attachments {
        assert_eq!(att.download_status, "downloaded");
        assert!(vault_dir
            .path()
            .join(att.local_path.as_deref().unwrap())
            .is_file());
    }

    // Verify student's submitted `report.pdf` is FTS5-searchable!
    let report_hits = search_query(&db, "\"segregated free list\"", None)
        .expect("FTS5 search for report.pdf content");
    assert!(
        report_hits
            .hits
            .iter()
            .any(|h| h.entity_kind == SearchEntityKind::Submission && h.local_path.is_some()),
        "expected student's report.pdf to be FTS5-searchable with local_path, got: {:?}",
        report_hits.hits
    );

    // Assignment 2 (online_text_entry)
    let a2 = db
        .get_assignment_detail(1002)
        .unwrap()
        .expect("assignment 1002 exists");
    let sub2 = a2.submission.expect("assignment 1002 has text submission");
    assert_eq!(sub2.submission_type.as_deref(), Some("online_text_entry"));
    assert_eq!(sub2.score, Some(48.0));
    assert!(sub2.body_md.as_deref().unwrap_or("").contains("row-major"));

    // Assignment 3 (unsubmitted)
    let a3 = db
        .get_assignment_detail(1003)
        .unwrap()
        .expect("assignment 1003 exists");
    assert!(a3.local_md_path.is_some());
    assert!(vault_dir
        .path()
        .join(a3.local_md_path.as_deref().unwrap())
        .is_file());

    // Manual local file attachment upgrades `auth_required` bookmark and indexes into FTS5!
    let temp_src_dir = TempDir::new().expect("temp user downloads dir");
    let manual_pdf_src = temp_src_dir.path().join("acm-memory-survey.pdf");
    let manual_pdf_bytes =
        create_simple_pdf_bytes("Zero-copy ring buffers eliminate kernel bounces on NUMA nodes.");
    fs::write(&manual_pdf_src, &manual_pdf_bytes).unwrap();

    let upgraded = attach_local_file_to_resource_inner(
        &db,
        vault_dir.path(),
        &locked_res.id,
        manual_pdf_src.to_str().unwrap(),
    )
    .expect("manual attach should succeed");
    assert_eq!(
        upgraded.resource.status,
        LinkedResourceStatus::ManualAttached
    );
    assert!(vault_dir
        .path()
        .join(upgraded.resource.local_path.as_deref().unwrap())
        .is_file());

    let manual_hits = search_query(&db, "kernel bounces", None).unwrap();
    assert!(
        manual_hits
            .hits
            .iter()
            .any(|h| h.entity_id == locked_res.id),
        "expected manually attached PDF to be immediately searchable in FTS5"
    );
}

#[tokio::test]
async fn e2e_pat_auth_and_403_rate_limit_retry_recovery() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        rate_limit_burst_count: 1,
        rate_limit_mode: RateLimitMode::ForbiddenRateLimit403,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    // Scenario 1 (PAT path) + Scenario 2 (403 Rate Limit Exceeded recovery)
    let verified = verify_and_store_pat(
        &harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("PAT verification should succeed after 403 rate-limit backoff");
    assert_eq!(verified.user.name, "Ada Lovelace");
    persist_verified_inst(&db, &verified);

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start(vec![240], None)
        .await
        .expect("start PAT sync for MATH 240");
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);
    assert!(!harness.s3_credential_leak_detected());

    let f6001 = db.get_file(6001).unwrap().expect("file 6001 synced");
    assert_eq!(f6001.download_status, "downloaded");
    assert!(vault_dir
        .path()
        .join(f6001.local_path.as_deref().unwrap())
        .is_file());

    let hits = search_query(&db, "singular value decomposition", None).unwrap();
    assert!(
        hits.hits.iter().any(|h| h.entity_id == "6001"),
        "expected MATH 240 PDF searchable in FTS5"
    );
}

#[tokio::test]
async fn e2e_mid_sync_session_expiry_and_resume_without_duplicate_downloads() {
    // Scenario 8: Expire session cookie mid-sync -> paused_auth + sync:auth_required ->
    // refresh session cookie -> resume() -> completes cleanly with zero duplicate downloads
    // and zero corrupted files!
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        expire_after_n_requests: Some(8),
        expiry_mode: ExpiryMode::SsoRedirect302,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_cookies(
        &harness.canvas_base_url,
        make_session_cookie("valid_session"),
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("initial cookie auth");
    persist_verified_inst(&db, &verified);

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());

    orchestrator
        .start(vec![101, 204], None)
        .await
        .expect("start sync before expiry");

    let paused = orchestrator.wait_until_settled().await;
    assert_eq!(
        paused.status,
        SyncRunStatus::PausedAuth,
        "expected sync to pause with PausedAuth upon mid-sync expiry, got: {paused:?}"
    );
    assert!(
        !events.auth_required_events().is_empty(),
        "expected sync:auth_required event to be emitted"
    );

    // Record any files already written before pause so we verify zero corruption/duplication
    let pre_resume_hashes: HashMap<i64, String> = db
        .list_course_files(101)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| {
            let p = f.local_path?;
            let abs = vault_dir.path().join(p);
            if abs.is_file() {
                sha256_file(&abs).ok().map(|h| (f.id, h))
            } else {
                None
            }
        })
        .collect();

    // Refresh session cookie on mock server + re-store fresh cookie in CredentialStore
    harness.refresh_session_token("refreshed_session_v2");
    let refreshed = verify_and_store_cookies(
        &harness.canvas_base_url,
        make_session_cookie("refreshed_session_v2"),
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("re-auth with refreshed cookie");
    persist_verified_inst(&db, &refreshed);

    // Resume from checkpoint!
    orchestrator
        .resume()
        .await
        .expect("resume paused_auth sync");
    let finished = orchestrator.wait_until_settled().await;
    assert!(
        matches!(
            finished.status,
            SyncRunStatus::Completed | SyncRunStatus::Partial
        ),
        "expected resumed sync to finish cleanly, got: {finished:?}"
    );
    assert_eq!(
        finished.courses_done, 2,
        "expected 2 synced courses after resume, got {} (courses: {:?}, warnings: {:?})",
        finished.courses_done, finished.courses, finished.warnings
    );
    assert!(!harness.s3_credential_leak_detected());

    // Verify all CS 101 & PHIL 204 files exist on disk, non-empty, intact SHA-256, no duplicates
    for cid in [101, 204] {
        let course = db.get_course_record(cid).unwrap().expect("course synced");
        assert!(matches!(
            course.sync_status,
            CourseSyncStatus::Synced | CourseSyncStatus::Partial
        ));
        let files = db.list_course_files(cid).unwrap();
        assert!(
            !files.is_empty(),
            "expected downloaded files for course {cid}"
        );
        for f in files {
            assert_eq!(f.download_status, "downloaded");
            let abs = vault_dir.path().join(f.local_path.as_deref().unwrap());
            assert!(abs.is_file());
            let disk_sha = sha256_file(&abs).unwrap();
            assert_eq!(Some(disk_sha.as_str()), f.sha256.as_deref());
            if let Some(prev_sha) = pre_resume_hashes.get(&f.id) {
                assert_eq!(prev_sha, &disk_sha);
            }
        }
    }

    // Verify zero leftover temp files in `.locker/tmp`
    let tmp_dir = vault_dir.path().join(".locker/tmp");
    if tmp_dir.is_dir() {
        let leftover: Vec<_> = fs::read_dir(&tmp_dir).unwrap().collect();
        assert!(
            leftover.is_empty(),
            "expected zero leftover temp files after resume, found {leftover:?}"
        );
    }
}

#[test]
fn e2e_demo_vault_search_reorganize_and_asset_protocol_security() {
    let vault_dir = TempDir::new().expect("temp demo vault");
    let db = Database::open(vault_dir.path()).expect("open db");

    // Seed Demo Vault twice to verify strict idempotency
    let seed1 = seed_demo_vault(vault_dir.path(), &db).expect("first demo seed");
    assert_eq!(seed1.courses_count, 3);
    let seed2 = seed_demo_vault(vault_dir.path(), &db).expect("idempotent second demo seed");
    assert_eq!(seed2.courses_count, 3);

    let courses = db.list_courses().unwrap();
    assert_eq!(courses.len(), 3);
    let cs101_course = courses
        .iter()
        .find(|c| c.id == 101)
        .expect("CS 101 demo course");
    let phil204_course = courses
        .iter()
        .find(|c| c.id == 204)
        .expect("PHIL 204 demo course");
    let math240_course = courses
        .iter()
        .find(|c| c.id == 240)
        .expect("MATH 240 demo course");
    let active_term_dir = cs101_course.term_name.clone();
    let past_term_name = math240_course.term_name.clone();
    assert_eq!(
        cs101_course.activity_status,
        locker_lib::models::CourseActivityStatus::ActiveToday
    );
    assert_eq!(
        phil204_course.activity_status,
        locker_lib::models::CourseActivityStatus::ActiveToday
    );
    assert_eq!(
        math240_course.activity_status,
        locker_lib::models::CourseActivityStatus::Archived
    );

    // Verify CS 101 Demo parity seeds (external tools, Gradescope submission, CSV file, notebook)
    let cs101_overview = db
        .get_course_overview(101)
        .unwrap()
        .expect("CS 101 overview");
    assert!(
        cs101_overview
            .external_tools
            .iter()
            .any(|t| t.platform_kind == locker_lib::models::ExternalPlatformKind::Gradescope),
        "expected Gradescope external tool on CS 101"
    );
    let cs101_ext_subs = db.list_external_submissions_for_course(101).unwrap();
    assert!(
        cs101_ext_subs.iter().any(|s| s.platform == "gradescope"
            && s.rubric_json.is_some()
            && s.autograder_json.is_some()),
        "expected rich Gradescope submission on CS 101"
    );
    let cs101_library = db.list_course_library(101, None).unwrap();
    assert!(
        cs101_library
            .iter()
            .any(|item| item.filename.as_deref() == Some("dataset_benchmarks.csv")),
        "expected dataset_benchmarks.csv on CS 101"
    );
    let cs101_notebooks = db.list_course_gemini_notebooks(101).unwrap();
    assert!(
        !cs101_notebooks.is_empty(),
        "expected seeded Local Pack study notebook on CS 101"
    );

    // Verify MATH 240 Spectral Theorem page renders clean Unicode without raw LaTeX delimiters
    let spec_page = db
        .get_page_detail("240:spectral-theorem-notes")
        .unwrap()
        .expect("MATH 240 spectral theorem page");
    assert!(!spec_page.body_markdown.contains("$A ="));

    // Verify "Week 4 Readings" references all 5 reading tiers
    let wk4 = db
        .get_page_detail("101:week-4-readings")
        .unwrap()
        .expect("Week 4 Readings page");
    assert_eq!(wk4.referenced_files.len(), 1);
    assert_eq!(wk4.referenced_resources.len(), 4);
    assert!(wk4
        .referenced_resources
        .iter()
        .any(|r| r.status == LinkedResourceStatus::Downloaded));
    assert!(wk4
        .referenced_resources
        .iter()
        .any(|r| r.status == LinkedResourceStatus::Archived && r.reading_time_min == Some(7)));
    assert!(wk4
        .referenced_resources
        .iter()
        .any(|r| r.status == LinkedResourceStatus::AuthRequired));
    assert!(wk4
        .referenced_resources
        .iter()
        .any(|r| r.status == LinkedResourceStatus::StreamingEmbed));

    // Verify Global My Work spans multiple courses & terms
    let all_work = db.get_global_my_work(None).unwrap();
    assert!(all_work.len() >= 3);
    let spring_work = db
        .get_global_my_work(Some(&MyWorkFilter {
            term_name: Some(past_term_name),
            ..Default::default()
        }))
        .unwrap();
    assert_eq!(spring_work.len(), 1);
    assert_eq!(spring_work[0].course_code, "MATH 240");

    // Verify FTS5 finds phrase that exists ONLY inside the Demo Vault PDF!
    let att_hits = search_query(&db, "\"scaled dot-product attention\"", None).unwrap();
    assert_eq!(
        att_hits.total_hits, 1,
        "expected 'scaled dot-product attention' to exist strictly inside attention-is-all-you-need.pdf, got: {:?}",
        att_hits.hits
    );
    assert_eq!(att_hits.hits[0].entity_kind, SearchEntityKind::File);
    assert!(att_hits.hits[0].snippet.contains("<mark>"));
    let att_rel_before = att_hits.hits[0].local_path.clone().unwrap();
    assert!(vault_dir.path().join(&att_rel_before).is_file());

    let slab_hits = search_query(&db, "\"slab allocator\"", None).unwrap();
    assert!(
        slab_hits
            .hits
            .iter()
            .any(|h| h.entity_kind == SearchEntityKind::Submission),
        "expected FTS5 match for 'slab allocator' inside student submission report.pdf"
    );

    // Plan & Execute Vault Reorganization from TermCourseCategory -> CourseModule!
    let plan = plan_reorganize(&db, vault_dir.path(), LayoutPreset::CourseModule, None)
        .expect("plan reorganize");
    assert!(
        !plan.moves.is_empty(),
        "expected real demo files to move when switching to CourseModule preset"
    );
    assert!(
        plan.warnings.is_empty(),
        "expected zero warnings in demo reorganize plan, got: {:?}",
        plan.warnings
    );

    let reorg = execute_reorganize(&db, vault_dir.path(), LayoutPreset::CourseModule, None)
        .expect("execute reorganize");
    assert_eq!(reorg.moved_files, plan.moves.len());
    assert!(reorg.pruned_dirs > 0);
    assert!(reorg.rewritten_markdown_files > 0);
    assert!(
        !vault_dir.path().join(&active_term_dir).exists(),
        "expected empty old term directory '{active_term_dir}' to be pruned"
    );

    // Verify moved PDF is accessible via Locker's custom asset protocol with 200 OK and 206 Partial Content!
    let att_hits_after = search_query(&db, "\"scaled dot-product attention\"", None).unwrap();
    let att_asset_url = att_hits_after.hits[0].asset_url.clone().unwrap();
    let expected_origin_prefix = format!("{}/", locker_lib::db::LOCKER_ASSET_ORIGIN);
    assert!(
        att_asset_url.starts_with(&expected_origin_prefix),
        "expected asset URL to start with {expected_origin_prefix}, got {att_asset_url}"
    );

    let ok_req = Request::builder()
        .method("GET")
        .uri(&att_asset_url)
        .body(Vec::new())
        .unwrap();
    let ok_resp = handle_locker_asset_request(vault_dir.path(), ok_req);
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(
        ok_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/pdf"
    );
    assert!(ok_resp.body().starts_with(b"%PDF-"));

    let range_req = Request::builder()
        .method("GET")
        .uri(&att_asset_url)
        .header(header::RANGE, "bytes=0-15")
        .body(Vec::new())
        .unwrap();
    let range_resp = handle_locker_asset_request(vault_dir.path(), range_req);
    assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(range_resp.body().len(), 16);

    // Security Sanity Check: path traversal MUST return 403 Forbidden!
    for bad_uri in [
        "locker-asset://localhost/../../etc/passwd",
        "locker-asset://localhost/%2e%2e/%2e%2e/etc/passwd",
        "locker-asset://localhost/CS%20101/../../../etc/passwd",
    ] {
        let bad_req = Request::builder()
            .method("GET")
            .uri(bad_uri)
            .body(Vec::new())
            .unwrap();
        let bad_resp = handle_locker_asset_request(vault_dir.path(), bad_req);
        assert_eq!(
            bad_resp.status(),
            StatusCode::FORBIDDEN,
            "expected 403 Forbidden for `{bad_uri}`, got {}",
            bad_resp.status()
        );
    }
}

#[tokio::test]
async fn e2e_incremental_add_courses_without_touching_existing_courses() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        valid_pat: "pat_incremental_a".to_string(),
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let auth = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness.canvas_base_url,
        "pat_incremental_a",
        None,
        true,
    )
    .await
    .expect("connect PAT account");
    assert!(auth.authenticated);
    let account_id = auth.institution.expect("institution returned").id;

    let validated = validate_account_inner(&db, cred_store.as_ref(), &account_id, true, None)
        .await
        .expect("validate account");
    assert_eq!(validated.session_state, SessionState::Connected);
    assert_eq!(validated.synced_courses_count, 0);

    // Before syncing: all 3 remote courses appear unsynced/unadded
    let remote_before =
        fetch_remote_courses_for_account_inner(&db, cred_store.clone(), Some(&account_id), true)
            .await
            .expect("fetch remote courses before sync");
    assert_eq!(remote_before.len(), 3);
    assert!(remote_before
        .iter()
        .all(|c| c.account_id == account_id && !c.already_added && !c.already_synced));

    // Step 1: Initial sync of ONLY CS 101
    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start_for_account(account_id.clone(), vec![101], None)
        .await
        .expect("start initial sync for CS 101");
    let snap1 = orchestrator.wait_until_settled().await;
    assert!(matches!(
        snap1.status,
        SyncRunStatus::Completed | SyncRunStatus::Partial
    ));
    assert_eq!(snap1.courses_done, 1);
    assert_eq!(db.list_courses().unwrap().len(), 1);

    let cs101_before = db.get_course_record(101).unwrap().expect("CS 101 exists");
    let cs101_syl_sha = sha256_file(
        &vault_dir
            .path()
            .join(cs101_before.syllabus_md_path.as_deref().unwrap()),
    )
    .unwrap();
    let f5001_before = db.get_file(5001).unwrap().expect("file 5001 exists");
    let f5001_sha = sha256_file(
        &vault_dir
            .path()
            .join(f5001_before.local_path.as_deref().unwrap()),
    )
    .unwrap();

    // Remote catalog now marks 101 as already_added + already_synced, and 204/240 as available
    let remote_mid =
        fetch_remote_courses_for_account_inner(&db, cred_store.clone(), Some(&account_id), true)
            .await
            .expect("fetch remote courses after initial sync");
    let r101 = remote_mid.iter().find(|c| c.id == 101).unwrap();
    let r240 = remote_mid.iter().find(|c| c.id == 240).unwrap();
    assert!(r101.already_added);
    assert!(r101.already_synced);
    assert_eq!(r101.local_course_id, Some(101));
    assert!(matches!(
        r101.sync_status,
        Some(CourseSyncStatus::Synced | CourseSyncStatus::Partial)
    ));
    assert!(!r240.already_added);
    assert!(!r240.already_synced);
    assert_eq!(r240.local_course_id, None);

    // Step 2: Incrementally add ONLY MATH 240 without wiping or re-syncing CS 101
    orchestrator
        .start_for_account(account_id.clone(), vec![240], None)
        .await
        .expect("incrementally add MATH 240");
    let snap2 = orchestrator.wait_until_settled().await;
    assert_eq!(snap2.status, SyncRunStatus::Completed);
    assert_eq!(snap2.courses_done, 1);

    let courses = db.list_courses().unwrap();
    assert_eq!(courses.len(), 2);
    assert!(courses
        .iter()
        .any(|c| c.id == 101 && c.course_code == "CS 101"));
    assert!(courses
        .iter()
        .any(|c| c.id == 240 && c.course_code == "MATH 240"));

    // Verify CS 101 was completely untouched (same timestamp & exact file hashes)
    let cs101_after = db.get_course_record(101).unwrap().unwrap();
    assert_eq!(cs101_before.last_synced_at, cs101_after.last_synced_at);
    assert_eq!(
        cs101_syl_sha,
        sha256_file(
            &vault_dir
                .path()
                .join(cs101_after.syllabus_md_path.as_deref().unwrap()),
        )
        .unwrap()
    );
    assert_eq!(
        f5001_sha,
        sha256_file(
            &vault_dir
                .path()
                .join(f5001_before.local_path.as_deref().unwrap()),
        )
        .unwrap()
    );

    // Newly added MATH 240 is indexed in FTS5 & account counts updated
    let svd_hits = search_query(&db, "singular value decomposition", None).unwrap();
    assert!(svd_hits.hits.iter().any(|h| h.course_id == 240));
    let accounts = list_accounts_inner(&db, cred_store.as_ref(), None).unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].synced_courses_count, 2);
    assert!(accounts[0].last_synced_at.is_some());
}

#[tokio::test]
async fn e2e_multi_account_overlapping_ids_and_folders_isolated() {
    // Two independent Canvas servers BOTH serving Canvas course 101 ("2025 Fall / CS 101 - Intro to Systems"),
    // file 5001/5002, assignment 1001, page week-4-readings, submissions, and posts!
    let harness_a = MockCanvasHarness::start(MockCanvasConfig {
        valid_pat: "pat_school_a".to_string(),
        ..MockCanvasConfig::default()
    })
    .await;
    let harness_b = MockCanvasHarness::start(MockCanvasConfig {
        valid_pat: "pat_school_b".to_string(),
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    // Connect School A and sync course 101
    let auth_a = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_a.canvas_base_url,
        "pat_school_a",
        None,
        true,
    )
    .await
    .expect("connect School A");
    let account_a = auth_a.institution.expect("School A institution").id;

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start_for_account(account_a.clone(), vec![101], None)
        .await
        .expect("sync School A course 101");
    let snap_a = orchestrator.wait_until_settled().await;
    assert!(matches!(
        snap_a.status,
        SyncRunStatus::Completed | SyncRunStatus::Partial
    ));

    let course_a_before = db
        .get_course_by_institution_and_canvas_id(&account_a, 101)
        .unwrap()
        .expect("School A course 101");
    let local_a = course_a_before.id;
    let syl_a_before = db
        .get_course_record(local_a)
        .unwrap()
        .unwrap()
        .syllabus_md_path
        .unwrap();
    let syl_a_sha = sha256_file(&vault_dir.path().join(&syl_a_before)).unwrap();
    let files_a_before = db.list_course_files(local_a).unwrap();
    assert!(!files_a_before.is_empty());
    let file_a_hashes: HashMap<i64, String> = files_a_before
        .iter()
        .map(|f| {
            let p = vault_dir.path().join(f.local_path.as_deref().unwrap());
            (f.id, sha256_file(&p).unwrap())
        })
        .collect();

    // Connect School B while School A remains connected
    let auth_b = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_b.canvas_base_url,
        "pat_school_b",
        None,
        true,
    )
    .await
    .expect("connect School B");
    let account_b = auth_b.institution.expect("School B institution").id;
    assert_ne!(account_a, account_b);

    // School B's remote course 101 MUST NOT be marked already_added just because School A synced 101
    let remote_b =
        fetch_remote_courses_for_account_inner(&db, cred_store.clone(), Some(&account_b), true)
            .await
            .expect("fetch School B remote courses");
    let b101_remote = remote_b.iter().find(|c| c.id == 101).unwrap();
    assert_eq!(b101_remote.account_id, account_b);
    assert!(!b101_remote.already_added);
    assert!(!b101_remote.already_synced);

    // Sync overlapping Canvas course 101 from School B!
    orchestrator
        .start_for_account(account_b.clone(), vec![101], None)
        .await
        .expect("sync School B course 101");
    let snap_b = orchestrator.wait_until_settled().await;
    assert!(matches!(
        snap_b.status,
        SyncRunStatus::Completed | SyncRunStatus::Partial
    ));
    assert_eq!(snap_b.courses_done, 1);

    // Both courses coexist with distinct JS-safe local IDs, distinct institutions, and distinct folders!
    let all_courses = db.list_courses().unwrap();
    assert_eq!(all_courses.len(), 2);

    let course_a = all_courses
        .iter()
        .find(|c| c.institution_id == account_a)
        .expect("School A course present");
    let course_b = all_courses
        .iter()
        .find(|c| c.institution_id == account_b)
        .expect("School B course present");
    let local_b = course_b.id;

    assert_ne!(local_a, local_b);
    assert!(local_b > 0 && local_b < (1i64 << 52));
    assert_eq!(course_a.canvas_course_id, 101);
    assert_eq!(course_b.canvas_course_id, 101);
    assert_eq!(course_a.institution_base_url, harness_a.canvas_base_url);
    assert_eq!(course_b.institution_base_url, harness_b.canvas_base_url);

    // Distinct vault roots & School A files untouched on disk!
    let ov_a = db
        .get_course_overview_with_vault(local_a, Some(vault_dir.path()))
        .unwrap()
        .expect("overview A");
    let ov_b = db
        .get_course_overview_with_vault(local_b, Some(vault_dir.path()))
        .unwrap()
        .expect("overview B");
    assert_ne!(ov_a.syllabus_md_path, ov_b.syllabus_md_path);
    assert_ne!(
        ov_a.vault_course_relative_path,
        ov_b.vault_course_relative_path
    );
    assert_eq!(
        ov_a.syllabus_md_path.as_deref(),
        Some(syl_a_before.as_str())
    );
    assert_eq!(
        syl_a_sha,
        sha256_file(
            &vault_dir
                .path()
                .join(ov_a.syllabus_md_path.as_deref().unwrap())
        )
        .unwrap()
    );
    assert!(vault_dir
        .path()
        .join(ov_b.syllabus_md_path.as_deref().unwrap())
        .is_file());

    // School A's downloaded files were NEVER overwritten; School B's files have distinct local IDs & paths
    let files_a_after = db.list_course_files(local_a).unwrap();
    let files_b_after = db.list_course_files(local_b).unwrap();
    assert_eq!(files_a_after.len(), files_a_before.len());
    assert!(!files_b_after.is_empty());
    for fa in &files_a_after {
        let abs = vault_dir.path().join(fa.local_path.as_deref().unwrap());
        assert_eq!(
            file_a_hashes.get(&fa.id).unwrap(),
            &sha256_file(&abs).unwrap()
        );
    }
    let paths_a: std::collections::HashSet<&str> = files_a_after
        .iter()
        .filter_map(|f| f.local_path.as_deref())
        .collect();
    for fb in &files_b_after {
        let rel = fb.local_path.as_deref().expect("School B file local_path");
        assert!(
            !paths_a.contains(rel),
            "School B file path `{rel}` collided with School A!"
        );
        assert!(vault_dir.path().join(rel).is_file());
    }

    // Independent pages, assignments, and FTS5 hits scoped per course
    assert!(db
        .get_page_detail(&format!("{local_a}:week-4-readings"))
        .unwrap()
        .is_some());
    assert!(db
        .get_page_detail(&format!("{local_b}:week-4-readings"))
        .unwrap()
        .is_some());
    let hits_a = search_query(
        &db,
        "attention",
        Some(&SearchFilters {
            course_id: Some(local_a),
            ..Default::default()
        }),
    )
    .unwrap();
    let hits_b = search_query(
        &db,
        "attention",
        Some(&SearchFilters {
            course_id: Some(local_b),
            ..Default::default()
        }),
    )
    .unwrap();
    assert!(!hits_a.hits.is_empty());
    assert!(!hits_b.hits.is_empty());
    assert!(hits_a.hits.iter().all(|h| h.course_id == local_a));
    assert!(hits_b.hits.iter().all(|h| h.course_id == local_b));

    // Security invariant: zero S3 credential leaks on either server
    assert!(!harness_a.s3_credential_leak_detected());
    assert!(!harness_b.s3_credential_leak_detected());
}

#[tokio::test]
async fn e2e_multi_account_sync_all_routing_and_disconnected_account_handling() {
    let harness_a = MockCanvasHarness::start(MockCanvasConfig {
        valid_pat: "pat_route_a".to_string(),
        ..MockCanvasConfig::default()
    })
    .await;
    let harness_b = MockCanvasHarness::start(MockCanvasConfig {
        valid_pat: "pat_route_b".to_string(),
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let account_a = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_a.canvas_base_url,
        "pat_route_a",
        None,
        true,
    )
    .await
    .unwrap()
    .institution
    .unwrap()
    .id;
    let account_b = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_b.canvas_base_url,
        "pat_route_b",
        None,
        true,
    )
    .await
    .unwrap()
    .institution
    .unwrap()
    .id;

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());

    orchestrator
        .start_for_account(account_a.clone(), vec![240], None)
        .await
        .expect("sync 240 on A");
    assert_eq!(
        orchestrator.wait_until_settled().await.status,
        SyncRunStatus::Completed
    );
    orchestrator
        .start_for_account(account_b.clone(), vec![240], None)
        .await
        .expect("sync 240 on B");
    assert_eq!(
        orchestrator.wait_until_settled().await.status,
        SyncRunStatus::Completed
    );

    let local_a_240 = db
        .get_course_by_institution_and_canvas_id(&account_a, 240)
        .unwrap()
        .unwrap()
        .id;
    let local_b_240 = db
        .get_course_by_institution_and_canvas_id(&account_b, 240)
        .unwrap()
        .unwrap()
        .id;
    assert_ne!(local_a_240, local_b_240);

    // Cross-account "Sync All" (no explicit account_id) routes each local course to its owning server
    let reqs_a_before = harness_a.canvas_request_count();
    let reqs_b_before = harness_b.canvas_request_count();
    orchestrator
        .start(vec![local_a_240, local_b_240], None)
        .await
        .expect("start cross-account Sync All");
    let sync_all_snap = orchestrator.wait_until_settled().await;
    assert_eq!(sync_all_snap.status, SyncRunStatus::Completed);
    assert_eq!(sync_all_snap.courses_done, 2);
    assert!(harness_a.canvas_request_count() > reqs_a_before);
    assert!(harness_b.canvas_request_count() > reqs_b_before);
    assert!(sync_all_snap
        .courses
        .iter()
        .any(|c| c.course_id == local_a_240 && c.institution_id.as_deref() == Some(&account_a)));
    assert!(sync_all_snap
        .courses
        .iter()
        .any(|c| c.course_id == local_b_240 && c.institution_id.as_deref() == Some(&account_b)));

    // Disconnect ONLY School B: courses stay intact, single-course sync raises AuthRequired,
    // while multi-course Sync All skips School B with warning and still syncs School A!
    disconnect_account_inner(&db, cred_store.as_ref(), Some(&account_b))
        .expect("disconnect School B");
    let listed = list_accounts_inner(&db, cred_store.as_ref(), None).unwrap();
    assert_eq!(
        listed
            .iter()
            .find(|a| a.id == account_a)
            .unwrap()
            .session_state,
        SessionState::Connected
    );
    assert_eq!(
        listed
            .iter()
            .find(|a| a.id == account_b)
            .unwrap()
            .session_state,
        SessionState::Disconnected
    );
    assert_eq!(db.list_courses().unwrap().len(), 2);

    let single_err = orchestrator
        .start(vec![local_b_240], None)
        .await
        .expect_err("syncing single disconnected course must require auth");
    assert!(matches!(single_err, LockerError::AuthRequired { .. }));

    let reqs_a_mid = harness_a.canvas_request_count();
    let reqs_b_mid = harness_b.canvas_request_count();
    orchestrator
        .start(vec![local_a_240, local_b_240], None)
        .await
        .expect("Sync All should proceed for remaining connected accounts");
    let partial_all_snap = orchestrator.wait_until_settled().await;
    assert_eq!(partial_all_snap.status, SyncRunStatus::Completed);
    assert_eq!(partial_all_snap.courses_done, 1);
    assert!(harness_a.canvas_request_count() > reqs_a_mid);
    assert_eq!(
        harness_b.canvas_request_count(),
        reqs_b_mid,
        "disconnected School B should not be contacted"
    );
    assert!(
        partial_all_snap.warnings.iter().any(
            |w| w.account_id.as_deref() == Some(&account_b) && w.course_id == Some(local_b_240)
        ),
        "expected warning noting skipped disconnected account B, got: {:?}",
        partial_all_snap.warnings
    );

    // Live account validation detects server-side token expiry cleanly
    harness_a.expire_session_now();
    let expired_a = validate_account_inner(&db, cred_store.as_ref(), &account_a, true, None)
        .await
        .expect("validate expired School A");
    assert_eq!(expired_a.session_state, SessionState::Expired);
}

#[tokio::test]
async fn e2e_multi_account_mid_sync_expiry_pauses_and_resumes_only_expired_account() {
    let harness_a = MockCanvasHarness::start(MockCanvasConfig {
        valid_session_cookie: "school_a_cookie".to_string(),
        ..MockCanvasConfig::default()
    })
    .await;
    let harness_b = MockCanvasHarness::start(MockCanvasConfig {
        valid_session_cookie: "school_b_cookie_v1".to_string(),
        expire_after_n_requests: Some(6),
        expiry_mode: ExpiryMode::SsoRedirect302,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let account_a = connect_cookie_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_a.canvas_base_url,
        make_session_cookie("school_a_cookie"),
        None,
        true,
    )
    .await
    .expect("connect School A cookie")
    .institution
    .unwrap()
    .id;
    let account_b = connect_cookie_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_b.canvas_base_url,
        make_session_cookie("school_b_cookie_v1"),
        None,
        true,
    )
    .await
    .expect("connect School B cookie")
    .institution
    .unwrap()
    .id;

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());

    // Sync School A first -> succeeds and stays connected throughout
    orchestrator
        .start_for_account(account_a.clone(), vec![240], None)
        .await
        .expect("sync School A course 240");
    assert_eq!(
        orchestrator.wait_until_settled().await.status,
        SyncRunStatus::Completed
    );

    // Start syncing School B course 101 -> hits mid-sync expiry on School B only
    orchestrator
        .start_for_account(account_b.clone(), vec![101], None)
        .await
        .expect("start School B sync before expiry");
    let paused = orchestrator.wait_until_settled().await;
    assert_eq!(paused.status, SyncRunStatus::PausedAuth);
    assert_eq!(
        paused.auth_required_account_id.as_deref(),
        Some(account_b.as_str())
    );
    assert_eq!(
        paused.auth_required_institution_url.as_deref(),
        Some(harness_b.canvas_base_url.as_str())
    );
    assert_eq!(
        paused.auth_required_auth_method,
        Some(AuthMethod::SsoCookie)
    );

    let auth_events = events.auth_required_events();
    assert!(auth_events.iter().any(|ev| {
        ev.account_id.as_deref() == Some(account_b.as_str())
            && ev.institution_url == harness_b.canvas_base_url
            && ev.auth_method == Some(AuthMethod::SsoCookie)
    }));

    // While paused, School A remains Connected and ONLY School B shows Expired!
    let accounts_paused = list_accounts_inner(&db, cred_store.as_ref(), Some(&paused)).unwrap();
    assert_eq!(
        accounts_paused
            .iter()
            .find(|a| a.id == account_a)
            .unwrap()
            .session_state,
        SessionState::Connected
    );
    assert_eq!(
        accounts_paused
            .iter()
            .find(|a| a.id == account_b)
            .unwrap()
            .session_state,
        SessionState::Expired
    );

    // Refresh ONLY School B's credential with targeted reconnect (`account_id = Some(&account_b)`)
    harness_b.refresh_session_token("school_b_cookie_v2");
    let reconnected = connect_cookie_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_b.canvas_base_url,
        make_session_cookie("school_b_cookie_v2"),
        Some(&account_b),
        true,
    )
    .await
    .expect("targeted reconnect for School B");
    assert_eq!(reconnected.institution.unwrap().id, account_b);

    // Even before resume completes, School B immediately shows Connected again!
    let accounts_refreshed = list_accounts_inner(&db, cred_store.as_ref(), Some(&paused)).unwrap();
    assert_eq!(
        accounts_refreshed
            .iter()
            .find(|a| a.id == account_b)
            .unwrap()
            .session_state,
        SessionState::Connected
    );

    // Resume from checkpoint -> completes School B while leaving School A intact
    orchestrator.resume().await.expect("resume School B sync");
    let finished = orchestrator.wait_until_settled().await;
    assert!(
        matches!(
            finished.status,
            SyncRunStatus::Completed | SyncRunStatus::Partial
        ),
        "expected resumed School B sync to complete, got: {finished:?}"
    );
    assert_eq!(finished.courses_done, 1);

    let courses = db.list_courses().unwrap();
    assert_eq!(courses.len(), 2);
    assert!(courses
        .iter()
        .any(|c| c.institution_id == account_a && c.canvas_course_id == 240));
    let b101 = courses
        .iter()
        .find(|c| c.institution_id == account_b && c.canvas_course_id == 101)
        .expect("School B course 101 synced");
    assert!(!db.list_course_files(b101.id).unwrap().is_empty());
    assert!(!harness_a.s3_credential_leak_detected());
    assert!(!harness_b.s3_credential_leak_detected());
}

#[tokio::test]
async fn e2e_phase1_external_tools_hbsp_comment_attachments_quizzes_and_local_attach() {
    let harness = MockCanvasHarness::start_default().await;
    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_cookies(
        &harness.canvas_base_url,
        make_session_cookie("valid_session"),
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("cookie auth");
    persist_verified_inst(&db, &verified);

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start(vec![101, 240], Some(SyncOptions::default()))
        .await
        .expect("start phase 1 sync");
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(
        snap.status,
        SyncRunStatus::Completed,
        "expected clean completion (including silent 401 quiz skip), got: {snap:?}"
    );
    assert_eq!(snap.courses_done, 2);

    // 0. Strict read-only & security invariants
    assert!(!harness.s3_credential_leak_detected());
    assert!(!harness.forbidden_read_status_detected());
    assert!(!harness.forbidden_write_method_detected());
    assert!(harness.seen_submission_history_include());

    // 1. Course external tools discovered from /tabs, /visible_course_nav_tools, assignments, modules
    let overview = db
        .get_course_overview_with_vault(101, Some(vault_dir.path()))
        .unwrap()
        .expect("CS 101 overview");
    assert!(
        overview
            .external_tools
            .iter()
            .any(|t| t.platform_kind == ExternalPlatformKind::Gradescope),
        "expected Gradescope tool in CourseOverview.external_tools: {:?}",
        overview.external_tools
    );
    assert!(
        overview
            .external_tools
            .iter()
            .any(|t| t.platform_kind == ExternalPlatformKind::EdDiscussion),
        "expected Ed Discussion tool in CourseOverview.external_tools: {:?}",
        overview.external_tools
    );
    assert!(
        overview.external_tools.iter().any(|t| {
            t.label == "Course Website"
                && t.launch_url.as_deref() == Some("https://cs101.university.edu/fall2025")
        }),
        "expected Redirect Tool URL extracted from custom_fields.url: {:?}",
        overview.external_tools
    );
    assert!(
        overview
            .external_tools
            .iter()
            .any(|t| t.platform_kind == ExternalPlatformKind::Hbsp),
        "expected HBSP external tool recorded from module items: {:?}",
        overview.external_tools
    );

    // 2. External tool assignment metadata exposed in AssignmentWithSubmissionSummary + AssignmentDetail
    let cs_assignments = db.get_course_assignments(101).unwrap();
    let hw3_summary = cs_assignments
        .iter()
        .find(|a| a.id == 1003)
        .expect("HW 03 summary");
    assert_eq!(
        hw3_summary.external_platform,
        Some(ExternalPlatformKind::Gradescope)
    );
    assert_eq!(
        hw3_summary.external_tool_url.as_deref(),
        Some("https://www.gradescope.com/courses/555111/assignments/888111")
    );
    assert!(!hw3_summary.is_quiz_lti);
    assert_eq!(hw3_summary.external_submission_count, 0);

    // 3. Submission comment attachments downloaded via S3 without credential leak & FTS5-indexed
    let hw1_detail = db
        .get_assignment_detail(1001)
        .unwrap()
        .expect("HW 01 detail");
    assert_eq!(hw1_detail.comment_attachments.len(), 1);
    let catt = &hw1_detail.comment_attachments[0];
    assert_eq!(catt.display_name, "graded_rubric_notes.pdf");
    assert_eq!(catt.download_status, "downloaded");
    let catt_rel = catt
        .local_path
        .as_deref()
        .expect("comment attachment local_path");
    assert!(
        catt_rel.contains("Feedback Attachments"),
        "expected comment attachment under Feedback Attachments/, got {catt_rel}"
    );
    assert!(vault_dir.path().join(catt_rel).is_file());

    let sub1 = hw1_detail.submission.as_ref().expect("HW 01 submission");
    let prof_comment = sub1
        .comments
        .iter()
        .find(|c| c.id == 7102)
        .expect("comment 7102");
    assert_eq!(prof_comment.attachments.len(), 1);
    assert_eq!(prof_comment.attachments[0].id, catt.id);

    let comment_att_hits = search_query(&db, "\"16-byte alignment padding\"", None).unwrap();
    assert!(
        comment_att_hits
            .hits
            .iter()
            .any(|h| h.entity_kind == SearchEntityKind::Submission),
        "expected comment attachment PDF to be FTS5-searchable, got: {:?}",
        comment_att_hits.hits
    );

    // 4. Stage 11 preserved grade/score summary inside rewritten HW 01 Assignment.md!
    let hw1_md = fs::read_to_string(
        vault_dir
            .path()
            .join(hw1_detail.local_md_path.as_deref().unwrap()),
    )
    .unwrap();
    assert!(
        hw1_md.contains("94") && hw1_md.contains("Grade"),
        "Stage 11 must preserve submission grade/score in Assignment.md, got:\n{hw1_md}"
    );

    // 5. Duplicate HBSP ExternalTool module URLs NEVER collapse into a single linked_resources row!
    let modules = db.get_course_modules(101).unwrap();
    let mod2 = modules
        .iter()
        .find(|m| m.id == 10102)
        .expect("module 10102");
    let hbsp1 = mod2
        .items
        .iter()
        .find(|i| i.id == 101009)
        .expect("HBSP Case 1");
    let hbsp2 = mod2
        .items
        .iter()
        .find(|i| i.id == 101010)
        .expect("HBSP Case 2");
    assert!(hbsp1
        .html_url
        .as_deref()
        .unwrap_or("")
        .ends_with("/modules/items/101009"));
    assert!(hbsp2
        .html_url
        .as_deref()
        .unwrap_or("")
        .ends_with("/modules/items/101010"));
    assert!(hbsp1
        .sessionless_launch_url
        .as_deref()
        .unwrap_or("")
        .contains("module_item_id=101009"));
    assert!(hbsp2
        .sessionless_launch_url
        .as_deref()
        .unwrap_or("")
        .contains("module_item_id=101010"));
    let rid1 = hbsp1
        .linked_resource_id
        .as_deref()
        .expect("HBSP 1 linked_resource_id");
    let rid2 = hbsp2
        .linked_resource_id
        .as_deref()
        .expect("HBSP 2 linked_resource_id");
    assert_ne!(
        rid1, rid2,
        "two HBSP items with identical external_url must produce distinct linked_resources rows"
    );

    let linked_101 = db.list_course_linked_resources(101).unwrap();
    let lr1 = linked_101
        .iter()
        .find(|r| r.id == rid1)
        .expect("HBSP 1 linked_resource");
    let lr2 = linked_101
        .iter()
        .find(|r| r.id == rid2)
        .expect("HBSP 2 linked_resource");
    assert_eq!(lr1.status, LinkedResourceStatus::ExternalPlatform);
    assert_eq!(lr2.status, LinkedResourceStatus::ExternalPlatform);
    assert_eq!(lr1.title.as_deref(), Some("HBSP Case 1 - Grupo Coppel"));
    assert_eq!(lr2.title.as_deref(), Some("HBSP Case 2 - Eataly"));

    // 6. Announcement & discussion reply attachments downloaded as course files + FTS5-indexed!
    let cs_files = db.list_course_files(101).unwrap();
    for expected_fid in [5091, 5092] {
        let f = cs_files
            .iter()
            .find(|f| f.id == expected_fid)
            .unwrap_or_else(|| {
                panic!("expected discussion/announcement attachment {expected_fid}")
            });
        assert_eq!(f.download_status, "downloaded");
        assert!(vault_dir
            .path()
            .join(f.local_path.as_deref().unwrap())
            .is_file());
    }
    assert!(
        !search_query(&db, "\"basement corridor floorplan\"", None)
            .unwrap()
            .hits
            .is_empty(),
        "announcement attachment PDF must be FTS5-searchable"
    );
    assert!(
        !search_query(&db, "\"readdir latency percentiles\"", None)
            .unwrap()
            .hits
            .is_empty(),
        "discussion reply attachment PDF must be FTS5-searchable"
    );

    // 7. External PDF link inside submission comment harvested in Stage 10 + FTS5-indexed!
    assert!(
        linked_101.iter().any(|r| {
            r.original_url.ends_with("/papers/cache-notes.pdf")
                && r.status == LinkedResourceStatus::Downloaded
        }),
        "external PDF linked inside submission_comments must be harvested in Stage 10"
    );
    assert!(
        !search_query(&db, "\"constant offset traversal patterns\"", None)
            .unwrap()
            .hits
            .is_empty(),
        "external PDF linked from submission comment must be FTS5-searchable"
    );

    // 8. Classic Quiz Q&A Markdown written & replaces Canvas debug string on assignment 2402!
    let quiz_assign = db
        .get_assignment_detail(2402)
        .unwrap()
        .expect("MATH 240 quiz assignment 2402");
    let quiz_sub = quiz_assign
        .submission
        .expect("MATH 240 quiz assignment submission");
    let quiz_body = quiz_sub
        .body_md
        .as_deref()
        .expect("quiz submission body_md populated with Q&A");
    assert!(
        !quiz_body.contains("user: 42, quiz: 7240"),
        "Canvas debug string must be replaced with clean Quiz Q&A Markdown, got:\n{quiz_body}"
    );
    assert!(
        quiz_body.contains("Real numbers") && quiz_body.contains("The trace of the matrix"),
        "Quiz Q&A Markdown must include resolved answers, got:\n{quiz_body}"
    );
    assert!(
        quiz_body.contains("Spectral Theorem"),
        "Quiz Q&A Markdown must include neutral_comments, got:\n{quiz_body}"
    );

    // Verify Quiz .md file on disk also has Q&A
    let quiz_md_path = vault_dir
        .path()
        .join("2025 Spring/MATH 240 - Linear Algebra/Quizzes/Eigenvalues Practice Quiz.md");
    assert!(
        quiz_md_path.is_file(),
        "expected quiz markdown at {}",
        quiz_md_path.display()
    );
    let quiz_md_text = fs::read_to_string(&quiz_md_path).unwrap();
    assert!(quiz_md_text.contains("The trace of the matrix"));

    // 9. Manual local submission attach (`library_attach_local_submission` inner) + FTS5 + DTOs!
    let src_dir = TempDir::new().expect("temp user submissions dir");
    let local_pdf = src_dir.path().join("hw03_vm_simulator_report.pdf");
    let pdf_bytes = create_simple_pdf_bytes(
        "Two-level page table simulation reduced TLB shootdown latency by 42 percent.",
    );
    fs::write(&local_pdf, &pdf_bytes).unwrap();

    let updated_hw3 = attach_local_submission_inner(
        &db,
        vault_dir.path(),
        1003,
        &[local_pdf.to_string_lossy().to_string()],
    )
    .expect("attach_local_submission_inner should succeed");

    assert_eq!(updated_hw3.external_submissions.len(), 1);
    let manual_sub = &updated_hw3.external_submissions[0];
    assert_eq!(manual_sub.platform, "manual_local");
    assert_eq!(manual_sub.files.len(), 1);
    assert_eq!(manual_sub.files[0].download_status, "downloaded");
    let attached_rel = manual_sub.files[0]
        .local_path
        .as_deref()
        .expect("attached local_path");
    assert!(
        attached_rel.contains("My Submission/hw03_vm_simulator_report.pdf"),
        "expected attached submission inside My Submission/, got {attached_rel}"
    );
    assert!(vault_dir.path().join(attached_rel).is_file());

    // Immediately searchable in FTS5!
    let local_sub_hits = search_query(&db, "\"TLB shootdown latency\"", None).unwrap();
    assert!(
        local_sub_hits
            .hits
            .iter()
            .any(|h| h.entity_kind == SearchEntityKind::Submission && h.course_id == 101),
        "attached local submission PDF must be immediately searchable in FTS5, got: {:?}",
        local_sub_hits.hits
    );

    // Reflected in Course Assignments summary and Global My Work!
    let cs_assignments_after = db.get_course_assignments(101).unwrap();
    let hw3_after = cs_assignments_after.iter().find(|a| a.id == 1003).unwrap();
    assert_eq!(hw3_after.external_submission_count, 1);

    let global_work = db.get_global_my_work(None).unwrap();
    let hw3_work = global_work
        .iter()
        .find(|e| e.assignment_id == 1003)
        .expect("HW 03 appears in Global My Work once local submission is attached");
    assert_eq!(
        hw3_work.external_platform,
        Some(ExternalPlatformKind::Gradescope)
    );
    assert_eq!(hw3_work.external_submission_count, 1);
    assert_eq!(hw3_work.submission_types, vec!["external_tool".to_string()]);
}

#[tokio::test]
async fn e2e_phase1_front_page_fallback_when_pages_list_is_forbidden() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        pages_list_forbidden_courses: vec![204],
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_pat(
        &harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("PAT auth");
    persist_verified_inst(&db, &verified);

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start(vec![204], None)
        .await
        .expect("start PHIL 204 sync with /pages 403");
    let snap = orchestrator.wait_until_settled().await;
    assert!(matches!(
        snap.status,
        SyncRunStatus::Completed | SyncRunStatus::Partial
    ));

    // Front page was recovered via GET /api/v1/courses/204/front_page despite /pages returning 403!
    let front_page = db
        .get_page_detail("204:week-1-primary-texts")
        .unwrap()
        .expect("front page recovered when /pages returned 403");
    assert!(front_page.is_front_page);
    assert!(vault_dir
        .path()
        .join(front_page.local_md_path.as_deref().unwrap())
        .is_file());

    // Hidden files embedded in front page were STILL discovered & downloaded!
    let phil_files = db.list_course_files(204).unwrap();
    assert!(phil_files
        .iter()
        .any(|f| f.id == 9001 && f.download_status == "downloaded"));
    assert!(phil_files
        .iter()
        .any(|f| f.id == 9002 && f.download_status == "downloaded"));
    assert!(!harness.forbidden_read_status_detected());
}

#[tokio::test]
async fn e2e_phase1_two_hop_course_site_pdfs_and_iframe_embeds_indexed_in_fts5() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        include_course_site_toc_and_iframe: true,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_pat(
        &harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("PAT auth");
    persist_verified_inst(&db, &verified);

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());
    orchestrator
        .start(
            vec![240],
            Some(SyncOptions {
                harvest_course_site_pdfs: Some(true),
                ..SyncOptions::default()
            }),
        )
        .await
        .expect("start MATH 240 sync with 2-hop course site TOC");
    let snap = orchestrator.wait_until_settled().await;
    assert_eq!(snap.status, SyncRunStatus::Completed);

    // 1. TOC page archived AND both same-prefix PDFs (L94_scribed.pdf + HW2.pdf) downloaded!
    let linked = db.list_course_linked_resources(240).unwrap();
    assert!(
        linked.iter().any(|r| {
            r.original_url.ends_with("/2019CS4510/toc.html")
                && r.status == LinkedResourceStatus::Archived
        }),
        "expected TOC page archived, got: {linked:?}"
    );
    let l94 = linked
        .iter()
        .find(|r| r.original_url.ends_with("/2019CS4510/L94_scribed.pdf"))
        .expect("expected 2-hop L94_scribed.pdf harvested");
    let hw2 = linked
        .iter()
        .find(|r| r.original_url.ends_with("/2019CS4510/HW2.pdf"))
        .expect("expected 2-hop HW2.pdf harvested");
    assert_eq!(l94.status, LinkedResourceStatus::Downloaded);
    assert_eq!(hw2.status, LinkedResourceStatus::Downloaded);
    let l94_rel = l94.local_path.as_deref().expect("L94 local_path");
    let hw2_rel = hw2.local_path.as_deref().expect("HW2 local_path");
    assert!(
        l94_rel.contains("Readings/"),
        "expected 2-hop PDF in Readings/, got {l94_rel}"
    );
    assert!(
        hw2_rel.contains("Readings/"),
        "expected 2-hop PDF in Readings/, got {hw2_rel}"
    );
    assert!(vault_dir.path().join(l94_rel).is_file());
    assert!(vault_dir.path().join(hw2_rel).is_file());

    // Out-of-prefix PDF and nested HTML link must NEVER be harvested!
    assert!(
        !linked
            .iter()
            .any(|r| r.original_url.contains("/other/unrelated.pdf")),
        "out-of-prefix PDF must never be harvested by 2-hop crawler"
    );
    assert!(
        !linked
            .iter()
            .any(|r| r.original_url.contains("subpage.html")),
        "2-hop crawler must never crawl nested HTML pages"
    );

    // 2. Both 2-hop PDFs are full-text searchable via FTS5!
    let l94_hits = search_query(&db, "\"Pumping lemma proof\"", None).unwrap();
    assert!(
        l94_hits.hits.iter().any(|h| h.course_id == 240),
        "L94_scribed.pdf must be FTS5-searchable, got: {:?}",
        l94_hits.hits
    );
    let hw2_hits = search_query(&db, "\"Hamiltonian cycle decision\"", None).unwrap();
    assert!(
        hw2_hits.hits.iter().any(|h| h.course_id == 240),
        "HW2.pdf must be FTS5-searchable, got: {:?}",
        hw2_hits.hits
    );

    // 3. Embedded <iframe> links captured in linked_resources AND course_external_tools (source = "iframe_embed")!
    assert!(
        linked.iter().any(|r| {
            r.original_url.contains("cdn.kaltura.com")
                && r.status == LinkedResourceStatus::StreamingEmbed
        }),
        "expected LTI-retrieved Kaltura iframe link bookmarked as StreamingEmbed, got: {linked:?}"
    );
    assert!(
        linked.iter().any(|r| {
            r.original_url.contains("piazza.com/class/math240")
                && r.status == LinkedResourceStatus::ExternalPlatform
        }),
        "expected Piazza iframe link bookmarked as ExternalPlatform, got: {linked:?}"
    );
    let overview = db
        .get_course_overview_with_vault(240, Some(vault_dir.path()))
        .unwrap()
        .expect("MATH 240 overview");
    assert!(
        overview
            .external_tools
            .iter()
            .any(|t| t.platform_kind == ExternalPlatformKind::VideoStream
                && t.source == "iframe_embed"),
        "expected Kaltura iframe recorded in course_external_tools with source='iframe_embed': {:?}",
        overview.external_tools
    );
    assert!(
        overview
            .external_tools
            .iter()
            .any(|t| t.platform_kind == ExternalPlatformKind::Piazza && t.source == "iframe_embed"),
        "expected Piazza iframe recorded in course_external_tools with source='iframe_embed': {:?}",
        overview.external_tools
    );

    assert!(!harness.s3_credential_leak_detected());
    assert!(!harness.forbidden_read_status_detected());
    assert!(!harness.forbidden_write_method_detected());
}

#[tokio::test]
async fn e2e_fast_incremental_resync_etag_304_skips_unchanged_and_hard_sync_bypasses_cache() {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        enable_etags: true,
        files_page_size: 100,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_pat(
        &harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("PAT auth");
    persist_verified_inst(&db, &verified);

    let orchestrator =
        build_test_orchestrator(vault_dir.path(), &db, cred_store.clone(), events.clone());

    // Run 1: initial full sync populates ETag cache, downloads S3 binaries, harvests external links.
    orchestrator.start(vec![101], None).await.expect("run 1");
    let snap1 = orchestrator.wait_until_settled().await;
    assert_eq!(snap1.status, SyncRunStatus::Completed);
    let r1_s3 = harness.s3_request_count();
    let r1_ext = harness.external_request_count();
    let r1_views = harness.discussion_view_request_count();
    assert!(r1_s3 > 0, "run 1 should download files from S3");
    assert!(r1_ext > 0, "run 1 should harvest external links");
    assert!(
        db.get_endpoint_cache(101, "modules").unwrap().is_some(),
        "modules ETag should be cached after run 1"
    );
    assert!(
        db.get_endpoint_cache(101, "assignments").unwrap().is_some(),
        "assignments ETag should be cached after run 1"
    );

    // Run 2: fast incremental re-sync should receive HTTP 304 Not Modified on unchanged collections,
    // make zero S3/external/discussion-view requests, and report "Up to date".
    orchestrator
        .start(
            vec![101],
            Some(SyncOptions {
                force_full_resync: Some(false),
                ..Default::default()
            }),
        )
        .await
        .expect("run 2");
    let snap2 = orchestrator.wait_until_settled().await;
    assert_eq!(snap2.status, SyncRunStatus::Completed);
    let r2_304s = harness.not_modified_304_count();
    assert!(
        r2_304s >= 5,
        "expected >= 5 HTTP 304 Not Modified responses on unchanged re-sync, got {r2_304s}"
    );
    assert_eq!(
        harness.s3_request_count(),
        r1_s3,
        "unchanged incremental re-sync must perform 0 S3 downloads"
    );
    assert_eq!(
        harness.external_request_count(),
        r1_ext,
        "unchanged incremental re-sync must perform 0 external URL re-probes"
    );
    assert_eq!(
        harness.discussion_view_request_count(),
        r1_views,
        "unchanged incremental re-sync must perform 0 discussion /view calls"
    );
    assert_eq!(
        snap2.courses[0].message.as_deref(),
        Some("Up to date"),
        "unchanged course row should report Up to date"
    );

    // Run 3: Fresh Sync (Hard Sync) clears ETag cache & binary index flags and performs full reload.
    orchestrator
        .start(
            vec![101],
            Some(SyncOptions {
                force_full_resync: Some(true),
                ..Default::default()
            }),
        )
        .await
        .expect("run 3 hard sync");
    let snap3 = orchestrator.wait_until_settled().await;
    assert_eq!(snap3.status, SyncRunStatus::Completed);
    assert_eq!(
        harness.not_modified_304_count(),
        r2_304s,
        "Hard Sync must bypass ETag cache and receive 0 additional 304 responses"
    );
    assert!(
        harness.s3_request_count() > r1_s3,
        "Hard Sync should re-download course files"
    );
    assert!(
        harness.external_request_count() > r1_ext,
        "Hard Sync should re-harvest external links"
    );
}

#[tokio::test]
async fn e2e_auto_sync_discovery_filters_sticky_active_past_courses_persists_dismissals_and_policies(
) {
    let harness = MockCanvasHarness::start(MockCanvasConfig {
        include_auto_sync_test_courses: true,
        courses_page_size: 20,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let verified = verify_and_store_pat(
        &harness.canvas_base_url,
        "valid_pat",
        cred_store.as_ref(),
        true,
    )
    .await
    .expect("PAT auth");
    persist_verified_inst(&db, &verified);

    let orchestrator = Arc::new(build_test_orchestrator(
        vault_dir.path(),
        &db,
        cred_store.clone(),
        events.clone(),
    ));
    let ext_manager = Arc::new(ExternalSyncManager::new(
        db.clone(),
        vault_dir.path().to_path_buf(),
        cred_store.clone(),
        Arc::new(NoopExternalSyncEventSink),
        true,
    ));
    let auto_manager = Arc::new(AutoSyncManager::new(
        db.clone(),
        cred_store.clone(),
        orchestrator.clone(),
        ext_manager,
        events.clone(),
        true,
    ));

    // Pre-sync sticky-active historical course 702 (Fall 2021, active in Canvas) and concluded 240.
    orchestrator
        .start(vec![702, 240], None)
        .await
        .expect("pre-sync 702 & 240");
    let pre_snap = orchestrator.wait_until_settled().await;
    assert_eq!(pre_snap.status, SyncRunStatus::Completed);

    // Verify 702 is classified as Archived (auto_sync_eligible = false) despite Canvas claiming active!
    let courses_before = db.list_courses().unwrap();
    let hist_course = courses_before
        .iter()
        .find(|c| c.canvas_course_id == 702)
        .expect("HIST 110 local");
    assert_eq!(hist_course.activity_status, CourseActivityStatus::Archived);
    assert!(!hist_course.auto_sync_eligible);

    // Discovery should find ONLY 701 (Active Today) and ignore sticky-active 702 & concluded/past courses!
    let disc = auto_manager
        .check_for_new_courses()
        .await
        .expect("discovery scan");
    assert_eq!(
        disc.discovered_courses
            .iter()
            .map(|c| c.canvas_course_id)
            .collect::<Vec<_>>(),
        vec![701],
        "only truly Active Today remote course 701 should be discovered"
    );

    // Dismissing 701 persists across subsequent discovery scans!
    let after_dismiss = auto_manager
        .dismiss_discovered_course(&verified.institution_id, 701)
        .expect("dismiss 701");
    assert!(after_dismiss.discovered_courses.is_empty());
    let rescan = auto_manager
        .check_for_new_courses()
        .await
        .expect("rescan after dismiss");
    assert!(
        rescan.discovered_courses.is_empty(),
        "dismissed course 701 must stay suppressed"
    );

    // Pinning historical course 702 to `Always` overrides archived status and includes it in auto-sync!
    let pinned = db
        .set_course_sync_policy(hist_course.id, CourseSyncPolicy::Always)
        .unwrap()
        .expect("updated HIST 110");
    assert!(pinned.auto_sync_eligible);

    // Disable discovery during this cycle so we verify strictly local policy scoping.
    db.update_vault_settings(&VaultSettingsPatch {
        auto_discover_courses: Some(AutoDiscoverMode::Off),
        auto_sync_include_external: Some(false),
        ..Default::default()
    })
    .unwrap();

    let cycle_status = auto_manager
        .run_auto_sync_cycle()
        .await
        .expect("auto sync cycle");
    assert_eq!(cycle_status.active_courses_count, 1);
    assert_eq!(cycle_status.archived_courses_count, 1);
    let last_snap = orchestrator.get_status();
    assert_eq!(
        last_snap
            .courses
            .iter()
            .map(|c| c.course_id)
            .collect::<Vec<_>>(),
        vec![hist_course.id],
        "auto-sync should sync pinned course 702 and skip archived course 240"
    );

    // Setting policy to `Manual` excludes it again.
    let unpinned = db
        .set_course_sync_policy(hist_course.id, CourseSyncPolicy::Manual)
        .unwrap()
        .expect("manual HIST 110");
    assert!(!unpinned.auto_sync_eligible);
}

#[tokio::test]
async fn e2e_auto_sync_silent_auth_skip_never_emits_auth_modal_hijack() {
    let harness_expired = MockCanvasHarness::start(MockCanvasConfig {
        include_auto_sync_test_courses: true,
        ..MockCanvasConfig::default()
    })
    .await;
    let harness_healthy = MockCanvasHarness::start(MockCanvasConfig {
        include_auto_sync_test_courses: true,
        ..MockCanvasConfig::default()
    })
    .await;

    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    let acct_a = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_expired.canvas_base_url,
        "valid_pat",
        None,
        true,
    )
    .await
    .expect("connect A");
    let acct_a_id = acct_a.institution.as_ref().unwrap().id.clone();

    let acct_b = connect_pat_account_inner(
        &db,
        cred_store.as_ref(),
        &harness_healthy.canvas_base_url,
        "valid_pat",
        None,
        true,
    )
    .await
    .expect("connect B");
    let acct_b_id = acct_b.institution.as_ref().unwrap().id.clone();

    let orchestrator = Arc::new(build_test_orchestrator(
        vault_dir.path(),
        &db,
        cred_store.clone(),
        events.clone(),
    ));
    let ext_manager = Arc::new(ExternalSyncManager::new(
        db.clone(),
        vault_dir.path().to_path_buf(),
        cred_store.clone(),
        Arc::new(NoopExternalSyncEventSink),
        true,
    ));
    let auto_manager = Arc::new(AutoSyncManager::new(
        db.clone(),
        cred_store.clone(),
        orchestrator.clone(),
        ext_manager,
        events.clone(),
        true,
    ));

    // Sync active course 701 on BOTH accounts initially.
    orchestrator
        .start_for_account(acct_a_id.clone(), vec![701], None)
        .await
        .expect("seed A 701");
    assert_eq!(
        orchestrator.wait_until_settled().await.status,
        SyncRunStatus::Completed
    );
    orchestrator
        .start_for_account(acct_b_id.clone(), vec![701], None)
        .await
        .expect("seed B 701");
    assert_eq!(
        orchestrator.wait_until_settled().await.status,
        SyncRunStatus::Completed
    );

    // Expire Account A's session before running a background auto-sync cycle!
    harness_expired.expire_session_now();
    events.clear();
    db.update_vault_settings(&VaultSettingsPatch {
        auto_discover_courses: Some(AutoDiscoverMode::Off),
        auto_sync_include_external: Some(false),
        ..Default::default()
    })
    .unwrap();

    auto_manager
        .run_auto_sync_cycle()
        .await
        .expect("auto-sync cycle should complete quietly despite expired A");

    // Must NOT emit sync:auth_required modal hijack, MUST mark Account A expired,
    // and MUST still complete syncing healthy Account B!
    assert!(
        events.auth_required_events().is_empty(),
        "background auto-sync must never emit sync:auth_required modal hijack"
    );
    let inst_a = db.get_institution(&acct_a_id).unwrap().unwrap();
    assert!(
        inst_a.session_expired,
        "expired Account A should be marked session_expired in SQLite"
    );
    let inst_b = db.get_institution(&acct_b_id).unwrap().unwrap();
    assert!(
        !inst_b.session_expired,
        "healthy Account B should remain connected"
    );
    assert_ne!(
        orchestrator.get_status().status,
        SyncRunStatus::PausedAuth,
        "auto-sync must not park orchestrator in PausedAuth"
    );
}

#[tokio::test]
async fn e2e_demo_orchestrator_hydrates_recovery_note_and_refreshes_cleanly() {
    let vault_dir = TempDir::new().expect("temp demo vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    let cred_store = Arc::new(MemoryCredentialStore::new());
    let events = Arc::new(RecordingEventSink::new());

    // Construct orchestrator BEFORE seeding (mirrors first-run "Explore Demo Vault" lifecycle)
    let orchestrator = build_test_orchestrator(vault_dir.path(), &db, cred_store, events.clone());
    assert_eq!(orchestrator.get_status().status, SyncRunStatus::Idle);

    seed_demo_vault(vault_dir.path(), &db).expect("seed demo vault");

    // 1. Orchestrator hydrates seeded `demo-seed-run-v1` with PHIL 204 HTTP 403 recovery note
    let hydrated = orchestrator.get_status();
    assert_eq!(hydrated.run_id.as_deref(), Some("demo-seed-run-v1"));
    assert_eq!(hydrated.status, SyncRunStatus::Partial);
    assert_eq!(hydrated.courses_total, 3);
    assert_eq!(hydrated.courses_done, 3);
    assert!(hydrated.files_downloaded >= 8);
    assert!(
        hydrated
            .warnings
            .iter()
            .any(|w| w.message.contains("PHIL 204") && w.message.contains("403")),
        "expected PHIL 204 HTTP 403 recovery warning in hydrated snapshot, got: {:?}",
        hydrated.warnings
    );

    // 2. Triggering Sync on active Demo courses succeeds smoothly (preserving PHIL 204 note)
    let refresh_active = orchestrator
        .start(vec![101, 204], None)
        .await
        .expect("demo active refresh should succeed without error toast");
    assert!(!refresh_active.run_id.is_empty());
    let after_active = orchestrator.get_status();
    assert_eq!(after_active.status, SyncRunStatus::Partial);
    assert_eq!(after_active.courses_done, 2);
    assert!(
        after_active
            .warnings
            .iter()
            .any(|w| w.message.contains("PHIL 204") && w.message.contains("403")),
        "expected PHIL 204 recovery note preserved after demo refresh, got: {:?}",
        after_active.warnings
    );

    // 3. Triggering per-course Sync on CS 101 completes cleanly with zero warnings
    let refresh_cs101 = orchestrator
        .start(vec![101], None)
        .await
        .expect("demo single-course refresh should succeed");
    assert!(!refresh_cs101.run_id.is_empty());
    let after_cs101 = orchestrator.get_status();
    assert_eq!(after_cs101.status, SyncRunStatus::Completed);
    assert!(after_cs101.warnings.is_empty());
}

#[test]
fn e2e_reorganize_moves_external_and_manual_submissions_comment_attachments_rewrites_snapshots_and_syncs_db_markdown(
) {
    let vault_dir = TempDir::new().expect("temp vault");
    let db = Database::open(vault_dir.path()).expect("open db");
    seed_demo_vault(vault_dir.path(), &db).expect("seed demo vault");

    let cs101 = db.get_course_record(101).unwrap().unwrap();
    let old_active_term = cs101.term_name.clone();
    let math240 = db.get_course_record(240).unwrap().unwrap();
    let old_past_term = math240.term_name.clone();

    // 0. Verify seeded Gradescope submission on CS 101 HW 01 uses linked assignment layout path
    let gs_before = db.list_external_submissions_for_course(101).unwrap();
    let gs_hw1_before = gs_before
        .iter()
        .find(|s| s.id == "demo-gs-sub-cs101-hw1")
        .expect("seeded CS 101 Gradescope submission");
    let gs_fb_before = gs_hw1_before
        .feedback_md_path
        .as_deref()
        .expect("Gradescope Feedback.md path");
    assert!(
        gs_fb_before.starts_with(&old_active_term)
            && gs_fb_before.contains("My Submission/Gradescope Feedback.md"),
        "expected linked layout path for CS 101 Gradescope feedback, got `{gs_fb_before}`"
    );
    assert!(gs_hw1_before.files.iter().all(|f| {
        let lp = f.local_path.as_deref().unwrap_or("");
        lp.starts_with(&old_active_term) && lp.contains("My Submission/Gradescope/")
    }));

    // 1. Attach a local manual submission file on HW 02 (assignment 1002)
    let src_dir = TempDir::new().expect("source dir");
    let local_c_src = src_dir.path().join("sample-vm-walker.c");
    fs::write(
        &local_c_src,
        "/* virtual memory walker */\nint main(void) { return 0; }\n",
    )
    .unwrap();
    attach_local_submission_inner(
        &db,
        vault_dir.path(),
        1002,
        &[local_c_src.to_string_lossy().to_string()],
    )
    .expect("attach local submission");

    // 2. Add a Canvas submission comment attachment on HW 01 (submission 8001, comment 8201)
    let comment_id: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM submission_comments WHERE submission_id = 8001 ORDER BY id ASC LIMIT 1",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("seeded HW 01 comment");
    let comment_att_rel = locker_lib::vault::layout::submission_comment_attachment_path(
        LayoutPreset::TermCourseCategory,
        None,
        locker_lib::vault::layout::CoursePathInfo {
            term_name: &old_active_term,
            course_code: "CS 101",
            course_name: "Intro to Systems",
            institution_name: Some("Pacific Tech University (Demo)"),
            disambiguator: None,
        },
        None,
        "HW 01 - Custom Allocator",
        "ta-rubric-notes.pdf",
    );
    let comment_pdf_bytes = create_simple_pdf_bytes("TA Rubric Notes — Boundary tags verified.");
    locker_lib::vault::fs_ops::atomic_write_bytes(
        &vault_dir.path().join(&comment_att_rel),
        &comment_pdf_bytes,
    )
    .unwrap();
    db.upsert_submission_comment_attachment_with_canvas_id(
        &locker_lib::db::UpsertSubmissionCommentAttachment {
            id: 99_801,
            comment_id,
            submission_id: 8001,
            assignment_id: 1001,
            course_id: 101,
            display_name: "ta-rubric-notes.pdf".into(),
            filename: "ta-rubric-notes.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: comment_pdf_bytes.len() as i64,
            source_url: None,
            local_path: Some(comment_att_rel.clone()),
            sha256: None,
            download_status: "downloaded".into(),
            error_message: None,
        },
        99_801,
    )
    .unwrap();

    // 3. Reorganize Demo Vault to CourseModule
    let res = execute_reorganize(&db, vault_dir.path(), LayoutPreset::CourseModule, None)
        .expect("execute reorganize to CourseModule");
    assert!(res.moved_files > 0);
    assert!(res.pruned_dirs > 0);

    // 4. Old term directories must be completely pruned (zero stranded files!)
    assert!(
        !vault_dir.path().join(&old_active_term).exists(),
        "old active term directory `{old_active_term}` should be completely pruned"
    );
    assert!(
        !vault_dir.path().join(&old_past_term).exists(),
        "old past term directory `{old_past_term}` should be completely pruned"
    );

    // 5. Local manual submission, Gradescope submission files/feedback, and comment attachment all relocated cleanly
    let gs_after = db.list_external_submissions_for_course(101).unwrap();
    let manual_after = gs_after
        .iter()
        .find(|s| s.platform == "manual_local")
        .expect("manual_local submission after reorganize");
    let manual_file_path = manual_after.files[0]
        .local_path
        .as_deref()
        .expect("manual_local file path");
    assert!(
        !manual_file_path.starts_with(&old_active_term),
        "manual_local file must have relocated out of `{old_active_term}`: {manual_file_path}"
    );
    assert!(vault_dir.path().join(manual_file_path).is_file());

    let gs_hw1_after = gs_after
        .iter()
        .find(|s| s.id == "demo-gs-sub-cs101-hw1")
        .expect("Gradescope HW 01 after reorganize");
    let gs_fb_after = gs_hw1_after
        .feedback_md_path
        .as_deref()
        .expect("Gradescope feedback path after reorganize");
    assert!(!gs_fb_after.starts_with(&old_active_term));
    assert!(vault_dir.path().join(gs_fb_after).is_file());
    assert_eq!(gs_hw1_after.files.len(), 2);
    for f in &gs_hw1_after.files {
        let lp = f.local_path.as_deref().unwrap();
        assert!(!lp.starts_with(&old_active_term));
        assert!(vault_dir.path().join(lp).is_file());
    }

    let moved_comment_att: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT local_path FROM submission_comment_attachments WHERE id = 99801",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!moved_comment_att.starts_with(&old_active_term));
    assert!(vault_dir.path().join(&moved_comment_att).is_file());

    // 6. Every `locker-asset://` URL inside `.locker/snapshots/**/*.html` returns HTTP 200 OK!
    let asset_re = regex::Regex::new(
        r#"(?i)(?:locker-asset://localhost/|https?://locker-asset\.localhost/)[^"'<>()\s?#]+"#,
    )
    .expect("valid regex");
    let mut snapshot_urls_checked = 0usize;
    let mut stack = vec![vault_dir.path().join(".locker/snapshots")];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("html") {
                let html = fs::read_to_string(&p).unwrap();
                for m in asset_re.find_iter(&html) {
                    let url = m.as_str();
                    let req = Request::builder()
                        .method("GET")
                        .uri(url)
                        .header(header::ORIGIN, "tauri://localhost")
                        .body(Vec::new())
                        .unwrap();
                    let resp = handle_locker_asset_request(vault_dir.path(), req);
                    assert_eq!(
                        resp.status(),
                        StatusCode::OK,
                        "snapshot `{}` has broken asset URL `{url}` (status {:?})",
                        p.display(),
                        resp.status()
                    );
                    snapshot_urls_checked += 1;
                }
            }
        }
    }
    assert!(
        snapshot_urls_checked >= 5,
        "expected >= 5 rewritten snapshot asset URLs checked, got {snapshot_urls_checked}"
    );

    // 7. SQLite `pages.body_markdown` matches the rewritten relative links on disk (and has no frontmatter).
    let link_re = regex::Regex::new(r"\[[^\]]+\]\(([^)\r\n]+)\)").unwrap();
    for page_id in ["101:week-1-overview", "101:week-4-readings"] {
        let page = db.get_page_by_id(page_id).unwrap().unwrap();
        let disk_md = fs::read_to_string(
            vault_dir
                .path()
                .join(page.local_md_path.as_deref().unwrap()),
        )
        .unwrap();
        let db_md = page.body_markdown.as_deref().unwrap();
        assert!(
            !db_md.starts_with("---\n"),
            "pages.body_markdown must not leak YAML frontmatter"
        );
        assert!(
            !db_md.contains(&old_active_term.replace(' ', "%20")),
            "pages.body_markdown for `{page_id}` still references old term folder:\n{db_md}"
        );
        // Every Markdown link in db_md must appear verbatim in the rewritten disk .md file!
        for caps in link_re.captures_iter(db_md) {
            let link = &caps[0];
            assert!(
                disk_md.contains(link),
                "expected DB link `{link}` for `{page_id}` to match disk file:\n{disk_md}"
            );
        }
    }
}
