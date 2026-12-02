use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use tokio::net::TcpListener;
use url::Url;

use crate::harvester::classifier::{
    canonicalize_external_download_url, classify_url, compute_resource_id,
    detect_platform_from_label, detect_platform_from_url, is_ip_allowed, is_login_or_sso_redirect,
    validate_external_url, CanvasLinkKind, DetectedPlatformKind, HarvesterConfig, SsrfRejection,
    UrlClassification, DEFAULT_COURSE_SITE_MAX_LINKS,
};
use crate::harvester::downloader::{
    extract_filename, parse_content_disposition_filename, sanitize_filename, sha256_hex,
    ExternalHttpClient, FetchOutcome,
};
use crate::harvester::html_parser::{
    compute_relative_path, encode_locker_asset_url, extract_html_references,
    extract_lti_retrieve_target, extract_plain_text_urls, extract_same_prefix_document_links,
    render_canvas_html_snapshot, render_canvas_markdown, sanitize_html, LinkRewriteMap,
    RewrittenExternalTarget, RewrittenTarget,
};
use crate::harvester::readability::{extract_article_offline, ReadabilityOutcome};
use crate::harvester::{DeepLinkHarvester, HarvestOutcome, HarvestRequest};
use crate::models::{LinkedResourceStatus, LinkedResourceTier};

// Minimal 1x1 transparent PNG bytes.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

const SAMPLE_PDF_BYTES: &[u8] =
    b"%PDF-1.4\n1 0 obj<<>>endobj\n% scaled dot-product attention sample pdf\n%%EOF\n";

async fn spawn_test_server(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local test server");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

fn test_harvester_config() -> HarvesterConfig {
    HarvesterConfig {
        allow_loopback_for_tests: true,
        ..HarvesterConfig::default()
    }
}

// ============================================================================
// 1. SSRF Guard & URL Classification Tests
// ============================================================================

#[test]
fn ssrf_guard_blocks_loopback_private_metadata_cgnat_and_bad_schemes() {
    let prod_cfg = HarvesterConfig::default();
    assert!(!prod_cfg.allow_loopback_for_tests);

    let blocked_urls = [
        "http://127.0.0.1/secret",
        "http://127.0.0.2:8080/internal",
        "http://localhost/admin",
        "http://sub.localhost/api",
        "http://10.0.0.1/internal",
        "http://172.16.0.1/internal",
        "http://192.168.1.1/router",
        "http://169.254.169.254/latest/meta-data/",
        "http://100.64.0.1/cgnat",
        "http://0.0.0.0/zero",
        "http://[::1]/ipv6-loopback",
        "http://[fe80::1]/link-local",
        "http://[fc00::1]/ula",
        "http://[::ffff:127.0.0.1]/mapped-loopback",
        "http://[::ffff:169.254.169.254]/mapped-metadata",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://nas.local/files",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "mailto:professor@school.edu",
        "tel:+15551234567",
        "data:text/html,<h1>hi</h1>",
        "ftp://example.com/file.pdf",
    ];

    for raw in blocked_urls {
        let res = validate_external_url(raw, &prod_cfg);
        assert!(
            res.is_err(),
            "Production SSRF guard MUST reject `{raw}`, got {res:?}"
        );
    }

    // Public global IPs & domains pass syntactic SSRF validation.
    assert!(validate_external_url("https://arxiv.org/abs/1706.03762", &prod_cfg).is_ok());
    assert!(is_ip_allowed(
        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
        false
    ));
    assert!(!is_ip_allowed(
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        false
    ));
    assert!(!is_ip_allowed(
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        false
    ));
    assert!(!is_ip_allowed(
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        false
    ));
    assert!(!is_ip_allowed(IpAddr::V6(Ipv6Addr::LOCALHOST), false));

    // Loopback override ONLY enables loopback while keeping private & metadata IPs blocked!
    let test_cfg = test_harvester_config();
    assert!(validate_external_url("http://127.0.0.1:8080/papers/test.pdf", &test_cfg).is_ok());
    assert!(matches!(
        validate_external_url("http://169.254.169.254/latest/meta-data/", &test_cfg),
        Err(SsrfRejection::BlockedIp(_))
    ));
    assert!(matches!(
        validate_external_url("http://10.0.0.1/private", &test_cfg),
        Err(SsrfRejection::BlockedIp(_))
    ));
}

#[test]
fn classifier_routes_all_four_tiers_and_arxiv_canonicalization() {
    let cfg = HarvesterConfig::default();
    let inst = Some("https://canvas.university.edu");

    // Tier 1: Canvas internal files, pages, assignments
    let t1_file = classify_url(
        "https://canvas.university.edu/courses/101/files/5002/download?verifier=abc",
        inst,
        &cfg,
    )
    .expect("classify canvas file");
    assert_eq!(
        t1_file,
        UrlClassification::CanvasInternal {
            canvas_kind: CanvasLinkKind::File {
                course_id: Some(101),
                file_id: 5002,
                verifier: Some("abc".to_string()),
            }
        }
    );

    let t1_page = classify_url(
        "https://canvas.university.edu/courses/101/pages/week-4-readings",
        inst,
        &cfg,
    )
    .expect("classify canvas page");
    assert_eq!(
        t1_page,
        UrlClassification::CanvasInternal {
            canvas_kind: CanvasLinkKind::Page {
                course_id: 101,
                slug: "week-4-readings".to_string(),
            }
        }
    );

    // Tier 2: Direct file extensions + arXiv abstract -> PDF canonicalization
    let arxiv =
        classify_url("https://arxiv.org/abs/1706.03762", inst, &cfg).expect("classify arxiv");
    assert_eq!(
        arxiv,
        UrlClassification::ExternalFile {
            canonical_download_url: Some("https://arxiv.org/pdf/1706.03762.pdf".to_string()),
            extension_hint: Some("pdf".to_string()),
        }
    );

    for ext in [
        "pdf", "pptx", "docx", "xlsx", "csv", "tsv", "ipynb", "zip", "txt", "md",
    ] {
        let url = format!("https://example.edu/files/lecture.{ext}");
        let res = classify_url(&url, inst, &cfg).expect("classify doc");
        assert!(
            matches!(res, UrlClassification::ExternalFile { .. }),
            "Expected Tier 2 ExternalFile for `.{ext}`, got {res:?}"
        );
    }

    // Tier 3: Public web article candidate
    let article = classify_url(
        "https://plato.stanford.edu/entries/epistemology/",
        inst,
        &cfg,
    )
    .expect("classify web article");
    assert_eq!(article, UrlClassification::WebArticle);

    // Tier 4: Immediate streaming & LTI bookmarks without network calls
    let streaming_urls = [
        "https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "https://youtu.be/abc123",
        "https://vimeo.com/987654",
        "https://university.zoom.us/rec/share/xyz",
        "https://cdn.kaltura.com/watch/1",
        "https://echo360.org/lesson/42",
    ];
    for url in streaming_urls {
        let res = classify_url(url, inst, &cfg).expect("classify streaming");
        assert!(
            matches!(
                res,
                UrlClassification::Bookmark {
                    status: LinkedResourceStatus::StreamingEmbed,
                    ..
                }
            ),
            "Expected immediate StreamingEmbed for `{url}`, got {res:?}"
        );
    }

    let external_platform_urls = [
        "https://www.gradescope.com/courses/12345",
        "https://piazza.com/class/cs101",
        "https://edstem.org/us/courses/999",
        "https://campuswire.com/c/G1234",
        "https://app.perusall.com/courses/demo",
        "https://kahoot.it/challenge/123",
    ];
    for url in external_platform_urls {
        let res = classify_url(url, inst, &cfg).expect("classify external platform");
        assert!(
            matches!(
                res,
                UrlClassification::Bookmark {
                    status: LinkedResourceStatus::ExternalPlatform,
                    is_external_platform: true,
                    ..
                }
            ),
            "Expected immediate ExternalPlatform for `{url}`, got {res:?}"
        );
    }

    // Distinguishes localhost Canvas port vs localhost External port when loopback is enabled.
    let test_cfg = test_harvester_config();
    let local_canvas = Some("http://127.0.0.1:4100");
    assert!(matches!(
        classify_url(
            "http://127.0.0.1:4100/courses/101/files/10",
            local_canvas,
            &test_cfg
        )
        .unwrap(),
        UrlClassification::CanvasInternal { .. }
    ));
    assert!(matches!(
        classify_url(
            "http://127.0.0.1:4200/papers/attention.pdf",
            local_canvas,
            &test_cfg
        )
        .unwrap(),
        UrlClassification::ExternalFile { .. }
    ));
}

// ============================================================================
// 2. Local-HTTP Downloader, Size Guard, Redirect SSRF & Cookie Isolation Tests
// ============================================================================

#[tokio::test]
async fn downloader_enforces_cookie_isolation_size_caps_redirects_and_status_codes() {
    let credential_leaked = Arc::new(AtomicUsize::new(0));
    let leaked_clone = credential_leaked.clone();

    let app = Router::new()
        .route(
            "/papers/attention.pdf",
            get(move |headers: HeaderMap| {
                let leaked = leaked_clone.clone();
                async move {
                    if headers.contains_key(header::COOKIE)
                        || headers.contains_key(header::AUTHORIZATION)
                    {
                        leaked.fetch_add(1, Ordering::SeqCst);
                        return (StatusCode::INTERNAL_SERVER_ERROR, "CREDENTIAL LEAKED")
                            .into_response();
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/pdf")
                        .header(
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=\"Attention Is All You Need.pdf\"",
                        )
                        .body(Body::from(SAMPLE_PDF_BYTES))
                        .unwrap()
                }
            }),
        )
        .route(
            "/promote/no-ext",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/pdf")
                    .header(
                        header::CONTENT_DISPOSITION,
                        "attachment; filename*=UTF-8''Lecture%20Notes%2004.pdf",
                    )
                    .body(Body::from(SAMPLE_PDF_BYTES))
                    .unwrap()
            }),
        )
        .route(
            "/too-large-header",
            get(|| async {
                // Stream body with explicit large Content-Length so client aborts on header check
                // before reading stream chunks.
                let stream = futures::stream::pending::<Result<Vec<u8>, std::io::Error>>();
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/pdf")
                    .header(header::CONTENT_LENGTH, "500000000")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }),
        )
        .route(
            "/too-large-stream",
            get(|| async {
                // Chunked stream without Content-Length exceeding a 2 KB test cap.
                let chunks = vec![
                    Ok::<Vec<u8>, std::io::Error>(vec![b'A'; 1024]),
                    Ok(vec![b'B'; 1024]),
                    Ok(vec![b'C'; 1024]),
                ];
                let stream = futures::stream::iter(chunks);
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/pdf")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }),
        )
        .route(
            "/redirect-ssrf",
            get(|| async { Redirect::temporary("http://169.254.169.254/latest/meta-data/") }),
        )
        .route(
            "/redirect-login",
            get(|| async { Redirect::temporary("/idp/shibboleth/login?return=foo") }),
        )
        .route(
            "/locked-403",
            get(|| async { (StatusCode::FORBIDDEN, "Forbidden") }),
        )
        .route(
            "/missing-404",
            get(|| async { (StatusCode::NOT_FOUND, "Not Found") }),
        );

    let base = spawn_test_server(app).await;
    let client = ExternalHttpClient::new(test_harvester_config()).expect("client");

    // 1. Clean PDF fetch + Content-Disposition filename + zero credentials leaked
    let ok = client
        .fetch_resource(
            &format!("{base}/papers/attention.pdf"),
            None,
            10 * 1024 * 1024,
        )
        .await;
    match ok {
        FetchOutcome::Success {
            final_url,
            content_type,
            content_disposition,
            bytes,
            ..
        } => {
            assert_eq!(bytes, SAMPLE_PDF_BYTES);
            let name = extract_filename(
                content_disposition.as_deref(),
                &final_url,
                Some("Fallback"),
                content_type.as_deref(),
            );
            assert_eq!(name, "Attention Is All You Need.pdf");
            assert_eq!(sha256_hex(&bytes).len(), 64);
        }
        other => panic!("Expected Success, got {other:?}"),
    }
    assert_eq!(credential_leaked.load(Ordering::SeqCst), 0);

    // 2. Promotion from un-extensioned URL via Content-Type + RFC 5987 filename*
    let harvester = DeepLinkHarvester::new(test_harvester_config()).expect("harvester");
    let promoted = harvester
        .harvest_url(HarvestRequest {
            course_id: 101,
            original_url: format!("{base}/promote/no-ext"),
            anchor_text: Some("Week 4 Notes".to_string()),
            institution_base_url: None,
        })
        .await;
    match promoted {
        HarvestOutcome::DownloadedFile {
            filename, bytes, ..
        } => {
            assert_eq!(filename, "Lecture Notes 04.pdf");
            assert_eq!(bytes, SAMPLE_PDF_BYTES);
        }
        other => panic!("Expected promoted DownloadedFile, got {other:?}"),
    }

    // 3. Content-Length early abort -> TooLarge
    let too_big_hdr = client
        .fetch_url_with_limit(&format!("{base}/too-large-header"), 1024 * 1024)
        .await;
    assert!(matches!(
        too_big_hdr,
        FetchOutcome::Downgraded {
            status: LinkedResourceStatus::TooLarge,
            ..
        }
    ));

    // 4. Streamed byte-count abort -> TooLarge
    let too_big_stream = client
        .fetch_url_with_limit(&format!("{base}/too-large-stream"), 2048)
        .await;
    assert!(matches!(
        too_big_stream,
        FetchOutcome::Downgraded {
            status: LinkedResourceStatus::TooLarge,
            ..
        }
    ));

    // 5. Redirect hop targeting AWS metadata IP -> blocked by SSRF guard!
    let ssrf_redirect = client
        .fetch_url_with_limit(&format!("{base}/redirect-ssrf"), 1024 * 1024)
        .await;
    match ssrf_redirect {
        FetchOutcome::Downgraded {
            status: LinkedResourceStatus::Unreachable,
            reason,
            ..
        } => {
            assert!(
                reason.contains("SSRF"),
                "Expected SSRF rejection reason, got `{reason}`"
            );
        }
        other => panic!("Expected SSRF Downgraded, got {other:?}"),
    }

    // 6. Login/SSO redirect -> AuthRequired
    let login_redirect = client
        .fetch_url_with_limit(&format!("{base}/redirect-login"), 1024 * 1024)
        .await;
    assert!(matches!(
        login_redirect,
        FetchOutcome::Downgraded {
            status: LinkedResourceStatus::AuthRequired,
            ..
        }
    ));

    // 7. 403 -> AuthRequired, 404 -> Unreachable
    assert!(matches!(
        client
            .fetch_url_with_limit(&format!("{base}/locked-403"), 1024 * 1024)
            .await,
        FetchOutcome::Downgraded {
            status: LinkedResourceStatus::AuthRequired,
            http_status: Some(403),
            ..
        }
    ));
    assert!(matches!(
        client
            .fetch_url_with_limit(&format!("{base}/missing-404"), 1024 * 1024)
            .await,
        FetchOutcome::Downgraded {
            status: LinkedResourceStatus::Unreachable,
            http_status: Some(404),
            ..
        }
    ));
}

// ============================================================================
// 3. Readability Extraction, Image Localization & Bot-Wall Downgrade Tests
// ============================================================================

#[tokio::test]
async fn readability_extracts_article_strips_xss_and_localizes_inline_images() {
    let article_html = r#"
    <!DOCTYPE html>
    <html>
      <head>
        <title>Understanding Memory Hierarchy — Systems Blog</title>
        <meta name="author" content="Prof. Ada Lovelace">
      </head>
      <body>
        <nav class="navbar"><a href="/home">Home</a><a href="/pricing">Pricing</a></nav>
        <div class="cookie-banner">We use cookies! Accept all cookies.</div>
        <aside class="sidebar">Related Ads and Newsletter Signup</aside>
        <article>
          <h1>Understanding Memory Hierarchy</h1>
          <p>Modern processors rely on multi-level caches to bridge the growing latency gap between CPU registers and main DRAM memory. Temporal locality and spatial locality guide every hardware cache replacement policy.</p>
          <p>When a program traverses contiguous arrays in row-major order, each cache line fetch prefetches neighboring elements, dramatically reducing compulsory and capacity misses across L1, L2, and L3 caches.</p>
          <figure>
            <img src="/assets/cache-diagram.png" alt="Cache Hierarchy Diagram" onerror="alert('xss')" />
            <figcaption>Figure 1: L1/L2/L3 cache latency pyramid.</figcaption>
          </figure>
          <script>alert('evil script')</script>
          <iframe src="https://evil.example/tracker"></iframe>
        </article>
        <div class="ads">Buy textbooks now!</div>
        <footer>Copyright 2026</footer>
      </body>
    </html>
    "#;

    let cf_challenge_html = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Just a moment...</title></head>
      <body>
        <div id="cf-browser-verification">Checking your browser before accessing the site.</div>
      </body>
    </html>
    "#;

    let login_form_html = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Sign In — Academic Journal</title></head>
      <body>
        <main>
          <h1>Sign in to continue</h1>
          <form><input type="text" name="user"><input type="password" name="pass"></form>
        </main>
      </body>
    </html>
    "#;

    let paywall_html = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Exclusive Research Essay</title></head>
      <body>
        <article><p>Subscribe to read the full article. This content is for subscribers only.</p></article>
      </body>
    </html>
    "#;

    let app = Router::new()
        .route(
            "/articles/memory-hierarchy",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Body::from(article_html))
                    .unwrap()
            }),
        )
        .route(
            "/assets/cache-diagram.png",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "image/png")
                    .body(Body::from(TINY_PNG))
                    .unwrap()
            }),
        )
        .route(
            "/bot-wall",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html")
                    .body(Body::from(cf_challenge_html))
                    .unwrap()
            }),
        )
        .route(
            "/login-shell",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html")
                    .body(Body::from(login_form_html))
                    .unwrap()
            }),
        )
        .route(
            "/paywalled-essay",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html")
                    .body(Body::from(paywall_html))
                    .unwrap()
            }),
        );

    let base = spawn_test_server(app).await;
    let harvester = DeepLinkHarvester::new(test_harvester_config()).expect("harvester");

    // 1. Clean public article -> archived with localized inline image and zero XSS/noise!
    let res = harvester
        .harvest_url(HarvestRequest {
            course_id: 101,
            original_url: format!("{base}/articles/memory-hierarchy"),
            anchor_text: Some("Memory Hierarchy Reading".to_string()),
            institution_base_url: None,
        })
        .await;

    match res {
        HarvestOutcome::ArchivedArticle {
            resource_id,
            title,
            author,
            markdown,
            snapshot_html,
            reading_time_min,
            blobs,
            ..
        } => {
            assert_eq!(title, "Understanding Memory Hierarchy");
            assert_eq!(author.as_deref(), Some("Prof. Ada Lovelace"));
            assert!(reading_time_min >= 1);

            // Frontmatter + main prose present in Markdown
            assert!(markdown.starts_with("---\nlocker_type: harvested_article\n"));
            assert!(markdown.contains("Temporal locality and spatial locality"));
            assert!(!markdown.contains("Accept all cookies"));
            assert!(!markdown.contains("Buy textbooks now"));
            assert!(!markdown.contains("evil script"));

            // Sanitized snapshot strips scripts/iframes/onerror and localizes image src
            assert!(!snapshot_html.contains("<script"));
            assert!(!snapshot_html.contains("<iframe"));
            assert!(!snapshot_html.contains("onerror"));
            assert_eq!(blobs.len(), 1);
            assert_eq!(blobs[0].bytes, TINY_PNG);
            assert!(blobs[0]
                .relative_path
                .starts_with(&format!(".locker/blobs/{resource_id}/")));
            assert!(blobs[0].relative_path.ends_with(".png"));

            let expected_asset_url = encode_locker_asset_url(&blobs[0].relative_path);
            assert!(
                snapshot_html.contains(&expected_asset_url),
                "Snapshot must rewrite img src to `{expected_asset_url}`, got:\n{snapshot_html}"
            );
        }
        other => panic!("Expected ArchivedArticle, got {other:?}"),
    }

    // 2. Bot-wall -> downgraded cleanly to Tier 4 AuthRequired
    let bot = harvester
        .harvest_url(HarvestRequest {
            course_id: 101,
            original_url: format!("{base}/bot-wall"),
            anchor_text: None,
            institution_base_url: None,
        })
        .await;
    assert!(matches!(
        bot,
        HarvestOutcome::Bookmark {
            status: LinkedResourceStatus::AuthRequired,
            ..
        }
    ));

    // 3. Login form -> downgraded cleanly to Tier 4 AuthRequired
    let login = harvester
        .harvest_url(HarvestRequest {
            course_id: 101,
            original_url: format!("{base}/login-shell"),
            anchor_text: None,
            institution_base_url: None,
        })
        .await;
    assert!(matches!(
        login,
        HarvestOutcome::Bookmark {
            status: LinkedResourceStatus::AuthRequired,
            ..
        }
    ));

    // 4. Paywall -> downgraded cleanly to Tier 4 Paywalled
    let paywall = harvester
        .harvest_url(HarvestRequest {
            course_id: 101,
            original_url: format!("{base}/paywalled-essay"),
            anchor_text: None,
            institution_base_url: None,
        })
        .await;
    assert!(matches!(
        paywall,
        HarvestOutcome::Bookmark {
            status: LinkedResourceStatus::Paywalled,
            ..
        }
    ));

    // 5. Offline readability unit helper sanity check
    let url = Url::parse("https://example.org/essay").unwrap();
    let offline = extract_article_offline("res1", &url, article_html, None);
    assert!(matches!(offline, ReadabilityOutcome::Archived(_)));
}

// ============================================================================
// 4. HTML Parser, Embedded Canvas Files, Sanitization & Link Rewriting Tests
// ============================================================================

#[test]
fn html_parser_sanitizes_xss_extracts_canvas_files_and_rewrites_five_link_page() {
    let malicious = r#"<p onclick="evil()">Hello</p><script>steal()</script><img src="https://example.com/a.png" onerror="alert(1)"><a href="javascript:alert(2)">Bad</a><iframe src="https://evil.com"></iframe>"#;
    let clean = sanitize_html(malicious);
    assert!(!clean.contains("<script"));
    assert!(!clean.contains("<iframe"));
    assert!(!clean.contains("onclick"));
    assert!(!clean.contains("onerror"));
    assert!(!clean.contains("javascript:"));
    assert!(clean.contains("Hello"));

    // Embedded Canvas file discovery across all Canvas link patterns
    let page_html = r#"
    <h2>Week 4 Readings</h2>
    <ul>
      <li><a href="https://canvas.school.edu/courses/101/files/5002">Lecture 04 Slides</a></li>
      <li><a href="/files/9002/download?verifier=secret_tok" data-api-endpoint="https://canvas.school.edu/api/v1/files/9002">Hidden Syllabus Addendum</a></li>
      <li><a href="/courses/101/pages/week-5-preview">Week 5 Preview</a></li>
      <li><a href="https://arxiv.org/abs/1706.03762">Attention Is All You Need</a></li>
      <li><a href="https://example.org/articles/memory-hierarchy">Memory Hierarchy Article</a></li>
      <li><a href="https://journal.example.org/locked">Paywalled Paper</a></li>
      <li><a href="https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123">Recorded Lecture</a></li>
    </ul>
    <img src="/courses/101/files/5003/preview" alt="Pipeline Diagram" />
    "#;

    let refs = extract_html_references(page_html, Some("https://canvas.school.edu"), 101);
    let file_ids: Vec<i64> = refs.canvas_files.iter().map(|f| f.file_id).collect();
    assert_eq!(file_ids, vec![5002, 9002, 5003]);
    assert_eq!(refs.canvas_files[1].verifier.as_deref(), Some("secret_tok"));
    assert!(refs.canvas_files[2].is_image);
    assert_eq!(refs.canvas_pages.len(), 1);
    assert_eq!(refs.canvas_pages[0].slug, "week-5-preview");
    assert_eq!(refs.external_links.len(), 4);

    // Relative path computation & percent-encoding
    assert_eq!(
        compute_relative_path(
            "2025 Fall/CS 101/Modules/01 - Foundations/Week 4 Readings.md",
            "2025 Fall/CS 101/Files/Lecture 04 Slides.pdf"
        ),
        "../../Files/Lecture%2004%20Slides.pdf"
    );
    assert_eq!(
        compute_relative_path(
            "2025 Fall/CS 101/Modules/01 - Foundations/Week 4 Readings.md",
            "2025 Fall/CS 101/Modules/01 - Foundations/Readings/attention.pdf"
        ),
        "./Readings/attention.pdf"
    );

    // Build rewrite map & test BOTH Markdown rewriting AND HTML snapshot annotation!
    let mut map = LinkRewriteMap::default();
    map.canvas_files.insert(
        5002,
        RewrittenTarget {
            entity_id: "5002".to_string(),
            local_path: "2025 Fall/CS 101/Files/Lecture 04 Slides.pdf".to_string(),
            label: Some("Lecture 04 Slides".to_string()),
        },
    );
    map.canvas_files.insert(
        5003,
        RewrittenTarget {
            entity_id: "5003".to_string(),
            local_path: "2025 Fall/CS 101/Files/pipeline.png".to_string(),
            label: Some("pipeline.png".to_string()),
        },
    );
    map.canvas_pages.insert(
        (101, "week-5-preview".to_string()),
        RewrittenTarget {
            entity_id: "101:week-5-preview".to_string(),
            local_path: "2025 Fall/CS 101/Modules/01 - Foundations/Week 5 Preview.md".to_string(),
            label: Some("Week 5 Preview".to_string()),
        },
    );
    map.insert_external(RewrittenExternalTarget {
        resource_id: compute_resource_id(101, "https://arxiv.org/abs/1706.03762"),
        original_url: "https://arxiv.org/abs/1706.03762".to_string(),
        domain: Some("arxiv.org".to_string()),
        tier: LinkedResourceTier::ExternalFile,
        status: LinkedResourceStatus::Downloaded,
        local_path: Some(
            "2025 Fall/CS 101/Modules/01 - Foundations/Readings/attention.pdf".to_string(),
        ),
        snapshot_path: None,
        title: Some("Attention Is All You Need".to_string()),
    });
    map.insert_external(RewrittenExternalTarget {
        resource_id: compute_resource_id(101, "https://example.org/articles/memory-hierarchy"),
        original_url: "https://example.org/articles/memory-hierarchy".to_string(),
        domain: Some("example.org".to_string()),
        tier: LinkedResourceTier::WebArticle,
        status: LinkedResourceStatus::Archived,
        local_path: Some(
            "2025 Fall/CS 101/Modules/01 - Foundations/Readings/memory-hierarchy.md".to_string(),
        ),
        snapshot_path: Some(".locker/snapshots/articles/mem.html".to_string()),
        title: Some("Memory Hierarchy Article".to_string()),
    });
    map.insert_external(RewrittenExternalTarget {
        resource_id: compute_resource_id(101, "https://journal.example.org/locked"),
        original_url: "https://journal.example.org/locked".to_string(),
        domain: Some("journal.example.org".to_string()),
        tier: LinkedResourceTier::Bookmark,
        status: LinkedResourceStatus::AuthRequired,
        local_path: None,
        snapshot_path: None,
        title: Some("Paywalled Paper".to_string()),
    });
    map.insert_external(RewrittenExternalTarget {
        resource_id: compute_resource_id(
            101,
            "https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123",
        ),
        original_url: "https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123"
            .to_string(),
        domain: Some("school.hosted.panopto.com".to_string()),
        tier: LinkedResourceTier::Bookmark,
        status: LinkedResourceStatus::StreamingEmbed,
        local_path: None,
        snapshot_path: None,
        title: Some("Recorded Lecture".to_string()),
    });

    let from_md = "2025 Fall/CS 101/Modules/01 - Foundations/Week 4 Readings.md";
    let md = render_canvas_markdown(page_html, from_md, Some("https://canvas.school.edu"), &map);
    assert!(md.contains("[Lecture 04 Slides](../../Files/Lecture%2004%20Slides.pdf)"));
    assert!(md.contains("[Week 5 Preview](./Week%205%20Preview.md)"));
    assert!(md.contains("[Attention Is All You Need](./Readings/attention.pdf)"));
    assert!(md.contains("archived from arxiv.org"));
    assert!(md.contains("[Memory Hierarchy Article](./Readings/memory-hierarchy.md)"));
    assert!(md.contains("archived from example.org"));
    assert!(md.contains("https://journal.example.org/locked"));
    assert!(md.contains("External link — sign-in required"));
    assert!(md.contains("External link — streaming/interactive"));
    assert!(md.contains("![Pipeline Diagram](../../Files/pipeline.png)"));

    let snap = render_canvas_html_snapshot(page_html, Some("https://canvas.school.edu"), &map);
    assert!(snap.contains("data-locker-kind=\"file\""));
    assert!(snap.contains("data-locker-id=\"5002\""));
    assert!(snap.contains("data-locker-kind=\"page\""));
    assert!(snap.contains("data-locker-id=\"101:week-5-preview\""));
    assert!(snap.contains("data-locker-kind=\"article\""));
    assert!(snap.contains("data-locker-kind=\"bookmark\""));
    assert!(snap.contains(&encode_locker_asset_url(
        "2025 Fall/CS 101/Files/pipeline.png"
    )));
}

#[test]
fn filename_sanitization_and_content_disposition_edge_cases() {
    assert_eq!(
        parse_content_disposition_filename("attachment; filename=\"HW:01?Final*.pdf\""),
        Some("HW:01?Final*.pdf".to_string())
    );
    assert_eq!(
        parse_content_disposition_filename("attachment; filename*=UTF-8''Paper%20%231.pdf"),
        Some("Paper #1.pdf".to_string())
    );
    assert_eq!(sanitize_filename("HW:01?Final*.pdf"), "HW-01-Final-.pdf");
    assert_eq!(sanitize_filename("CON.pdf"), "CON_.pdf");
    assert_eq!(sanitize_filename("NUL"), "NUL_");

    let long_name = format!("{}.pdf", "a".repeat(140));
    let sanitized = sanitize_filename(&long_name);
    assert!(sanitized.chars().count() <= 100);
    assert!(sanitized.ends_with(".pdf"));
}

#[tokio::test]
async fn canonical_pdf_fallback_and_depth_one_non_crawling() {
    let second_hop_hits = Arc::new(AtomicUsize::new(0));
    let second_hop_clone = second_hop_hits.clone();

    let app = Router::new()
        .route("/pdf/ok.pdf", get(|| async {
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/pdf")
                .body(Body::from(SAMPLE_PDF_BYTES))
                .unwrap()
        }))
        .route("/pdf/missing.pdf", get(|| async { (StatusCode::NOT_FOUND, "missing") }))
        .route("/abs/fallback", get(|| async {
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/html")
                .body(Body::from(
                    "<html><body><article><h1>Fallback Abstract</h1><p>This is a public abstract page with sufficient explanatory prose to pass readability checks cleanly when the canonical PDF link returns 404 from an upstream mirror.</p><a href=\"/second-hop\">Do not crawl me</a></article></body></html>",
                ))
                .unwrap()
        }))
        .route(
            "/second-hop",
            get(move || {
                let hits = second_hop_clone.clone();
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (StatusCode::OK, "second hop should never be fetched")
                }
            }),
        );

    let base = spawn_test_server(app).await;
    let client = ExternalHttpClient::new(test_harvester_config()).expect("client");

    // 1. Canonical PDF succeeds -> returns PDF bytes
    let ok = client
        .fetch_resource(
            &format!("{base}/abs/fallback"),
            Some(&format!("{base}/pdf/ok.pdf")),
            1024 * 1024,
        )
        .await;
    match ok {
        FetchOutcome::Success { bytes, .. } => assert_eq!(bytes, SAMPLE_PDF_BYTES),
        other => panic!("Expected canonical PDF success, got {other:?}"),
    }

    // 2. Canonical PDF 404 -> gracefully falls back to original abstract URL
    let fallback = client
        .fetch_resource(
            &format!("{base}/abs/fallback"),
            Some(&format!("{base}/pdf/missing.pdf")),
            1024 * 1024,
        )
        .await;
    match fallback {
        FetchOutcome::Success { final_url, .. } => {
            assert!(final_url.as_str().ends_with("/abs/fallback"));
        }
        other => panic!("Expected graceful fallback Success, got {other:?}"),
    }

    // 3. Depth = 1 strictly: harvesting `/abs/fallback` MUST NOT crawl `/second-hop`!
    let harvester = DeepLinkHarvester::new(test_harvester_config()).expect("harvester");
    let res = harvester
        .harvest_url(HarvestRequest {
            course_id: 101,
            original_url: format!("{base}/abs/fallback"),
            anchor_text: None,
            institution_base_url: None,
        })
        .await;
    assert!(matches!(res, HarvestOutcome::ArchivedArticle { .. }));
    assert_eq!(
        second_hop_hits.load(Ordering::SeqCst),
        0,
        "DeepLinkHarvester MUST enforce depth = 1 and never crawl links inside external articles"
    );
}

// ============================================================================
// 5. Iframe/LTI Embeds, Plain-Text URLs, Platform Split,
//    Cloud Canonicalization, Expired Cloud Shell Rejection, & 2-Hop Extractor
// ============================================================================

#[test]
fn html_parser_extracts_iframe_lti_retrieve_media_objects_and_plain_text_urls() {
    let html = r#"
    <div>
      <p>Case reading embedded via Canvas LTI retrieve:</p>
      <iframe
        src="/courses/101/external_tools/retrieve?display=borderless&amp;url=https%3A%2F%2Fservices.hbsp.harvard.edu%2Flti%2Flinks%2Fcontent-launch%3Fid%3Dcase-42"
        title="Grupo Coppel Case Study"
      ></iframe>
      <iframe
        src="https://northstate.instructure.com/courses/101/external_tools/retrieve?display=borderless&amp;url=https%253A%252F%252Fcdn.kaltura.com%252Fwatch%252Flec03"
        aria-label="Lecture 03 Recording"
      ></iframe>
      <iframe
        src="/media_objects_iframe/m-abc123?type=video"
        title="Canvas Media Intro"
      ></iframe>
      <iframe src="/courses/101/files/5099/preview" title="Inline Syllabus PDF"></iframe>
      <embed src="https://cdn.example.edu/diagrams/fsm.pdf" title="FSM Diagram" />
      <object data="https://cdn.example.edu/slides/week2.pdf" title="Week 2 Slides"></object>
      <video src="https://media.example.edu/demo.mp4" title="Demo Clip"></video>
      <audio title="Office Hours Podcast">
        <source src="https://media.example.edu/podcast.mp3" type="audio/mpeg" />
      </audio>
      <p>
        Autograder output: https://s3.amazonaws.com/cs6250-logs/run-42.txt.
        Also see team archive (https://drive.google.com/open?id=1Team26OVA) and
        demo https://youtu.be/demo123! Reference:
        https://en.wikipedia.org/wiki/Function_(mathematics).
      </p>
      <p>
        Already linked: <a href="https://example.org/already">https://example.org/already</a>
      </p>
      <script>var ignored = "https://evil.example/from-script.js";</script>
    </div>
    "#;

    let refs = extract_html_references(html, Some("https://northstate.instructure.com"), 101);

    // 1. Embedded links contain decoded LTI targets, media_objects_iframe, and media/object embeds.
    let embedded_urls: Vec<&str> = refs
        .embedded_links
        .iter()
        .map(|l| l.normalized_url.as_str())
        .collect();
    assert!(
        embedded_urls
            .contains(&"https://services.hbsp.harvard.edu/lti/links/content-launch?id=case-42"),
        "Expected decoded HBSP LTI URL in embedded_links, got: {embedded_urls:?}"
    );
    assert!(
        embedded_urls.contains(&"https://cdn.kaltura.com/watch/lec03"),
        "Expected double-decoded Kaltura URL in embedded_links, got: {embedded_urls:?}"
    );
    assert!(
        embedded_urls.contains(
            &"https://northstate.instructure.com/media_objects_iframe/m-abc123?type=video"
        ),
        "Expected media_objects_iframe in embedded_links, got: {embedded_urls:?}"
    );
    assert!(embedded_urls.contains(&"https://cdn.example.edu/diagrams/fsm.pdf"));
    assert!(embedded_urls.contains(&"https://cdn.example.edu/slides/week2.pdf"));
    assert!(embedded_urls.contains(&"https://media.example.edu/demo.mp4"));
    assert!(embedded_urls.contains(&"https://media.example.edu/podcast.mp3"));

    // Label propagation for embeds & <source> inheriting parent <audio title>.
    let hbsp_embed = refs
        .embedded_links
        .iter()
        .find(|l| l.normalized_url.contains("hbsp.harvard.edu"))
        .unwrap();
    assert_eq!(
        hbsp_embed.anchor_text.as_deref(),
        Some("Grupo Coppel Case Study")
    );
    let audio_embed = refs
        .embedded_links
        .iter()
        .find(|l| l.normalized_url.ends_with("podcast.mp3"))
        .unwrap();
    assert_eq!(
        audio_embed.anchor_text.as_deref(),
        Some("Office Hours Podcast")
    );

    // Embedded Canvas file inside <iframe> discovered too.
    assert!(refs.canvas_files.iter().any(|f| f.file_id == 5099));

    // 2. External links include decoded external LTI targets, external embeds, AND plain-text URLs,
    //    while excluding institution-internal media_objects_iframe and <script> text.
    let external_urls: Vec<&str> = refs
        .external_links
        .iter()
        .map(|l| l.normalized_url.as_str())
        .collect();
    assert!(external_urls
        .contains(&"https://services.hbsp.harvard.edu/lti/links/content-launch?id=case-42"));
    assert!(external_urls.contains(&"https://cdn.kaltura.com/watch/lec03"));
    assert!(external_urls.contains(&"https://s3.amazonaws.com/cs6250-logs/run-42.txt"));
    assert!(external_urls.contains(&"https://drive.google.com/open?id=1Team26OVA"));
    assert!(external_urls.contains(&"https://youtu.be/demo123"));
    assert!(external_urls.contains(&"https://en.wikipedia.org/wiki/Function_(mathematics)"));
    assert!(!external_urls
        .iter()
        .any(|u| u.contains("media_objects_iframe")));
    assert!(!external_urls.iter().any(|u| u.contains("evil.example")));

    // `https://example.org/already` inside <a> appears only once (not duplicated by plain-text pass).
    assert_eq!(
        external_urls
            .iter()
            .filter(|&&u| u == "https://example.org/already")
            .count(),
        1
    );

    // 3. Snapshot HTML remains strictly safe: ALL iframe/embed/object/video/audio/script stripped.
    let snap = render_canvas_html_snapshot(
        html,
        Some("https://northstate.instructure.com"),
        &LinkRewriteMap::default(),
    );
    for forbidden in [
        "<iframe", "<embed", "<object", "<video", "<audio", "<script",
    ] {
        assert!(
            !snap.contains(forbidden),
            "Snapshot HTML must strip `{forbidden}`, got:\n{snap}"
        );
    }

    // 4. Direct helper unit checks.
    let lti_u = Url::parse(
        "https://canvas.westbridge.edu/courses/55/external_tools/retrieve?url=https%3A%2F%2Fgradescope.com%2Fcourses%2F1",
    )
    .unwrap();
    assert_eq!(
        extract_lti_retrieve_target(&lti_u).as_deref(),
        Some("https://gradescope.com/courses/1")
    );
    let plain = extract_plain_text_urls(
        "Submission comment: https://s3.amazonaws.com/bucket/a.txt, and (https://drive.google.com/file/d/abc/view).",
    );
    assert_eq!(
        plain,
        vec![
            "https://s3.amazonaws.com/bucket/a.txt".to_string(),
            "https://drive.google.com/file/d/abc/view".to_string(),
        ]
    );
}

#[tokio::test]
async fn platform_classification_splits_streaming_media_from_external_platforms() {
    let cfg = HarvesterConfig::default();
    let inst = Some("https://northstate.instructure.com");

    // 1. Streaming video / media domains -> platform_hint = VideoStream, is_external_platform = false.
    let streaming_urls = [
        "https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123",
        "https://cdn.kaltura.com/watch/1",
        "https://echo360.org/lesson/42",
        "https://echo360.com/lesson/42",
        "https://university.zoom.us/rec/share/xyz",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "https://youtu.be/abc123",
        "https://vimeo.com/987654",
        "https://school.instructuremedia.com/embed/123",
        "https://school.mediasite.com/Mediasite/Play/abc",
        "https://mediaspace.northstate.edu/media/lecture1/1_abc",
    ];
    for raw in streaming_urls {
        let cls = classify_url(raw, inst, &cfg).expect("classify streaming");
        assert!(
            matches!(
                cls,
                UrlClassification::Bookmark {
                    status: LinkedResourceStatus::StreamingEmbed,
                    platform_hint: Some(DetectedPlatformKind::VideoStream),
                    is_external_platform: false,
                    ..
                }
            ),
            "Expected VideoStream non-external-platform bookmark for `{raw}`, got {cls:?}"
        );
    }

    // 2. External academic platforms -> is_external_platform = true + exact platform_hint.
    let external_cases: &[(&str, DetectedPlatformKind)] = &[
        (
            "https://www.gradescope.com/courses/12345",
            DetectedPlatformKind::Gradescope,
        ),
        (
            "https://piazza.com/class/jqfot9pfjce2oz",
            DetectedPlatformKind::Piazza,
        ),
        (
            "https://edstem.org/us/courses/999",
            DetectedPlatformKind::EdDiscussion,
        ),
        (
            "https://services.hbsp.harvard.edu/lti/links/content-launch",
            DetectedPlatformKind::HarvardBusinessPublishing,
        ),
        (
            "https://westbridge.quiz-lti-iad-prod.instructure.com/lti/launch?id=1",
            DetectedPlatformKind::CanvasNewQuizzes,
        ),
        (
            "https://campuswire.com/c/G1234",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://app.perusall.com/courses/demo",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://kahoot.it/challenge/123",
            DetectedPlatformKind::Courseware,
        ),
        ("https://pollev.com/prof", DetectedPlatformKind::Courseware),
        (
            "https://labs.vocareum.com/main/main.php",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://us.prairielearn.com/pl/course_instance/1",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://www.webassign.net/wa-auth/login",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://mlm.pearson.com/northamerica/",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://connect.mheducation.com/class/1",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://learn.zybooks.com/zybook/GTCS1301",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://api.turnitin.com/api/lti/1p0/assignment",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://voicethread.com/myvoice/thread/1",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://www.catme.org/login/index",
            DetectedPlatformKind::Courseware,
        ),
        (
            "https://westbridge-ai.slack.com/archives/C01",
            DetectedPlatformKind::Other,
        ),
        (
            "https://northstate.co1.qualtrics.com/jfe/form/SV_123",
            DetectedPlatformKind::Other,
        ),
        (
            "https://app.honorlock.com/install/extension",
            DetectedPlatformKind::Other,
        ),
    ];

    for (raw, expected_kind) in external_cases {
        let cls = classify_url(raw, inst, &cfg).expect("classify external platform");
        assert!(
            matches!(
                cls,
                UrlClassification::Bookmark {
                    status: LinkedResourceStatus::ExternalPlatform,
                    platform_hint: Some(kind),
                    is_external_platform: true,
                    ..
                } if kind == *expected_kind
            ),
            "Expected external platform `{expected_kind:?}` for `{raw}`, got {cls:?}"
        );
    }

    // 3. URL & Label platform detectors + canonical snake_case identifiers.
    assert_eq!(
        detect_platform_from_url(&Url::parse("https://github.northstate.edu/ns-cs/proj").unwrap()),
        Some(DetectedPlatformKind::GitHub)
    );
    assert_eq!(
        detect_platform_from_url(
            &Url::parse("https://drive.google.com/drive/folders/abc").unwrap()
        ),
        Some(DetectedPlatformKind::GoogleDrive)
    );
    assert_eq!(
        detect_platform_from_url(
            &Url::parse("https://gtvault-my.sharepoint.com/personal/abc").unwrap()
        ),
        Some(DetectedPlatformKind::OneDrive)
    );
    assert_eq!(
        detect_platform_from_url(
            &Url::parse("https://plato.stanford.edu/entries/epistemology/").unwrap()
        ),
        None
    );

    assert_eq!(
        detect_platform_from_label("Gradescope"),
        Some(DetectedPlatformKind::Gradescope)
    );
    assert_eq!(
        detect_platform_from_label("Ed Discussion"),
        Some(DetectedPlatformKind::EdDiscussion)
    );
    assert_eq!(
        detect_platform_from_label("Piazza"),
        Some(DetectedPlatformKind::Piazza)
    );
    assert_eq!(
        detect_platform_from_label("Harvard Business Publishing Coursepack"),
        Some(DetectedPlatformKind::HarvardBusinessPublishing)
    );
    assert_eq!(
        detect_platform_from_label("Kaltura Media Gallery"),
        Some(DetectedPlatformKind::VideoStream)
    );
    assert_eq!(
        detect_platform_from_label("Microsoft OneDrive"),
        Some(DetectedPlatformKind::OneDrive)
    );
    assert_eq!(
        detect_platform_from_label("Google Drive"),
        Some(DetectedPlatformKind::GoogleDrive)
    );
    assert_eq!(
        detect_platform_from_label("New Quizzes"),
        Some(DetectedPlatformKind::CanvasNewQuizzes)
    );
    assert_eq!(detect_platform_from_label("Syllabus"), None);
    assert_eq!(detect_platform_from_label("Modules"), None);

    assert_eq!(DetectedPlatformKind::Gradescope.as_str(), "gradescope");
    assert_eq!(DetectedPlatformKind::GitHub.as_str(), "github");
    assert_eq!(DetectedPlatformKind::EdDiscussion.as_str(), "ed_discussion");
    assert_eq!(
        DetectedPlatformKind::CanvasNewQuizzes.as_str(),
        "new_quizzes"
    );
    assert_eq!(
        DetectedPlatformKind::HarvardBusinessPublishing.as_str(),
        "hbsp"
    );

    // 4. DeepLinkHarvester exposes platform_hint & is_external_platform on outcomes without network calls.
    let harvester = DeepLinkHarvester::new(cfg).expect("harvester");
    let gs = harvester
        .harvest_url_detailed(HarvestRequest {
            course_id: 101,
            original_url: "https://www.gradescope.com/courses/12345".to_string(),
            anchor_text: Some("Gradescope".to_string()),
            institution_base_url: Some("https://northstate.instructure.com".to_string()),
        })
        .await;
    assert!(gs.is_external_platform);
    assert_eq!(gs.platform_hint, Some(DetectedPlatformKind::Gradescope));
    assert!(gs.outcome.is_external_platform());

    let yt = harvester
        .harvest_url_detailed(HarvestRequest {
            course_id: 101,
            original_url: "https://www.youtube.com/watch?v=abc".to_string(),
            anchor_text: Some("Lecture".to_string()),
            institution_base_url: Some("https://northstate.instructure.com".to_string()),
        })
        .await;
    assert!(!yt.is_external_platform);
    assert_eq!(yt.platform_hint, Some(DetectedPlatformKind::VideoStream));
    assert!(!yt.outcome.is_external_platform());
}

#[test]
fn cloud_url_canonicalization_covers_arxiv_google_dropbox_and_github_blobs() {
    let cfg = HarvesterConfig::default();

    // 1. arXiv
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://arxiv.org/abs/2301.07041").unwrap(),
    )
    .expect("arxiv abs");
    assert_eq!(u, "https://arxiv.org/pdf/2301.07041.pdf");
    assert_eq!(ext.as_deref(), Some("pdf"));

    // 2. Google Docs (with and without resourcekey; published `/d/e/` skipped)
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://docs.google.com/document/d/1AbC_123/edit?usp=sharing").unwrap(),
    )
    .expect("google doc");
    assert_eq!(
        u,
        "https://docs.google.com/document/d/1AbC_123/export?format=pdf"
    );
    assert_eq!(ext.as_deref(), Some("pdf"));

    let (u, _) = canonicalize_external_download_url(
        &Url::parse(
            "https://docs.google.com/document/d/1AbC_123/edit?usp=sharing&resourcekey=0-XYZ_99",
        )
        .unwrap(),
    )
    .expect("google doc with resourcekey");
    assert_eq!(
        u,
        "https://docs.google.com/document/d/1AbC_123/export?format=pdf&resourcekey=0-XYZ_99"
    );
    assert_eq!(
        canonicalize_external_download_url(
            &Url::parse("https://docs.google.com/document/d/e/2PACX-1vTest/pub").unwrap()
        ),
        None
    );

    // 3. Google Slides
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://docs.google.com/presentation/d/1SlideId/edit?resourcekey=0-SL")
            .unwrap(),
    )
    .expect("google slides");
    assert_eq!(
        u,
        "https://docs.google.com/presentation/d/1SlideId/export/pdf?resourcekey=0-SL"
    );
    assert_eq!(ext.as_deref(), Some("pdf"));

    // 4. Google Sheets
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://docs.google.com/spreadsheets/d/1SheetId/edit#gid=0").unwrap(),
    )
    .expect("google sheets");
    assert_eq!(
        u,
        "https://docs.google.com/spreadsheets/d/1SheetId/export?format=xlsx"
    );
    assert_eq!(ext.as_deref(), Some("xlsx"));

    // 5. Google Drive files (`/file/d/` and `/open?id=`), NOT folders
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://drive.google.com/file/d/1DriveFile/view?usp=sharing").unwrap(),
    )
    .expect("drive file");
    assert_eq!(
        u,
        "https://drive.usercontent.google.com/download?id=1DriveFile&export=download&confirm=t"
    );
    assert_eq!(ext, None);

    let (u, _) = canonicalize_external_download_url(
        &Url::parse("https://drive.google.com/open?id=1Team26OVA&resourcekey=0-RK").unwrap(),
    )
    .expect("drive open");
    assert_eq!(
        u,
        "https://drive.usercontent.google.com/download?id=1Team26OVA&export=download&confirm=t&resourcekey=0-RK"
    );

    assert_eq!(
        canonicalize_external_download_url(
            &Url::parse("https://drive.google.com/drive/folders/1FolderId").unwrap()
        ),
        None
    );

    // 6. Dropbox (`dl=0` and missing `dl` -> `dl=1`, preserving `rlkey`)
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://www.dropbox.com/s/abcdef123/notes.pdf?dl=0").unwrap(),
    )
    .expect("dropbox dl=0");
    assert_eq!(u, "https://www.dropbox.com/s/abcdef123/notes.pdf?dl=1");
    assert_eq!(ext.as_deref(), Some("pdf"));

    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://www.dropbox.com/scl/fi/xyz/hw.docx?rlkey=secret123&st=abc").unwrap(),
    )
    .expect("dropbox missing dl");
    assert_eq!(
        u,
        "https://www.dropbox.com/scl/fi/xyz/hw.docx?rlkey=secret123&st=abc&dl=1"
    );
    assert_eq!(ext.as_deref(), Some("docx"));
    assert_eq!(
        canonicalize_external_download_url(&Url::parse("https://www.dropbox.com/home").unwrap()),
        None
    );

    // 7. Public GitHub blob -> raw.githubusercontent.com (code & docs only, never GHES or repo root)
    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://github.com/org/cs6250/blob/main/firewall/rules.py").unwrap(),
    )
    .expect("github py blob");
    assert_eq!(
        u,
        "https://raw.githubusercontent.com/org/cs6250/main/firewall/rules.py"
    );
    assert_eq!(ext.as_deref(), Some("py"));

    let (u, ext) = canonicalize_external_download_url(
        &Url::parse("https://github.com/org/course/blob/fall-2026/slides/Week%201.pdf").unwrap(),
    )
    .expect("github pdf blob");
    assert_eq!(
        u,
        "https://raw.githubusercontent.com/org/course/fall-2026/slides/Week%201.pdf"
    );
    assert_eq!(ext.as_deref(), Some("pdf"));

    assert_eq!(
        canonicalize_external_download_url(
            &Url::parse("https://github.com/org/cs6250/blob/main/installer.dmg").unwrap()
        ),
        None
    );
    assert_eq!(
        canonicalize_external_download_url(&Url::parse("https://github.com/org/cs6250").unwrap()),
        None
    );
    assert_eq!(
        canonicalize_external_download_url(
            &Url::parse("https://github.northstate.edu/ns/proj/blob/main/main.py").unwrap()
        ),
        None
    );

    // 8. `classify_url` routes canonicalized cloud links into Tier 2 ExternalFile.
    let doc_cls = classify_url(
        "https://docs.google.com/document/d/1AbC_123/edit",
        None,
        &cfg,
    )
    .unwrap();
    assert_eq!(
        doc_cls,
        UrlClassification::ExternalFile {
            canonical_download_url: Some(
                "https://docs.google.com/document/d/1AbC_123/export?format=pdf".to_string()
            ),
            extension_hint: Some("pdf".to_string()),
        }
    );

    // 9. Login wall redirect detection includes Google & Microsoft cloud sign-in hosts.
    assert!(is_login_or_sso_redirect(
        &Url::parse("https://accounts.google.com/ServiceLogin?continue=https://docs.google.com/")
            .unwrap()
    ));
    assert!(is_login_or_sso_redirect(
        &Url::parse("https://login.microsoftonline.com/common/oauth2/authorize").unwrap()
    ));

    // 10. Clean fallback filename for `/export` and `/export/pdf` cloud URLs.
    let slides_export =
        Url::parse("https://docs.google.com/presentation/d/1SlideId/export/pdf").unwrap();
    assert_eq!(
        extract_filename(
            None,
            &slides_export,
            Some("Lecture 3 Slides"),
            Some("application/pdf")
        ),
        "Lecture 3 Slides.pdf"
    );
}

#[tokio::test]
async fn canonicalized_cloud_download_downgrades_login_redirects_and_html_shells_to_auth_required()
{
    let google_login_html = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Sign in - Google Accounts</title></head>
      <body>
        <main>
          <h1>You need access</h1>
          <p>Ask for access, or switch to an account with access. Learn more about Google Docs permissions and enterprise workspace sharing controls before retrying this document link.</p>
          <p>Request access from the document owner to view or export this course handout.</p>
        </main>
      </body>
    </html>
    "#;

    let expired_cloud_html = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Sorry, the link has expired.</title></head>
      <body>
        <main>
          <h1>Sorry, the link has expired.</h1>
          <p>This item might not exist or is no longer available. Contact the owner for a fresh link.</p>
        </main>
      </body>
    </html>
    "#;

    let app = Router::new()
        .route(
            "/cloud/public-export",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/pdf")
                    .header(
                        header::CONTENT_DISPOSITION,
                        "attachment; filename=\"Midterm Review.pdf\"",
                    )
                    .body(Body::from(SAMPLE_PDF_BYTES))
                    .unwrap()
            }),
        )
        .route(
            "/cloud/redirect-google-login",
            get(|| async {
                Redirect::temporary(
                    "https://accounts.google.com/ServiceLogin?continue=https://docs.google.com/document/d/123",
                )
            }),
        )
        .route(
            "/cloud/redirect-ms-login",
            get(|| async {
                Redirect::temporary(
                    "https://login.microsoftonline.com/common/oauth2/authorize?client_id=abc",
                )
            }),
        )
        .route(
            "/cloud/html-login-shell",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Body::from(google_login_html))
                    .unwrap()
            }),
        )
        .route(
            "/cloud/html-expired-shell",
            get(move || async move {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Body::from(expired_cloud_html))
                    .unwrap()
            }),
        )
        .route(
            "/cloud/original-viewer",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html")
                    .body(Body::from(
                        "<html><body><article><p>Fallback viewer shell with lots of filler text that should never be archived when canonical cloud export fails authentication.</p></article></body></html>",
                    ))
                    .unwrap()
            }),
        );

    let base = spawn_test_server(app).await;
    let harvester = DeepLinkHarvester::new(test_harvester_config()).expect("harvester");

    // 1. Public canonical export succeeds -> DownloadedFile
    let ok = harvester
        .harvest_with_canonical_override(
            HarvestRequest {
                course_id: 101,
                original_url: format!("{base}/cloud/original-viewer"),
                anchor_text: Some("Midterm Review".to_string()),
                institution_base_url: None,
            },
            &format!("{base}/cloud/public-export"),
        )
        .await;
    assert!(matches!(
        ok,
        HarvestOutcome::DownloadedFile { ref filename, .. } if filename == "Midterm Review.pdf"
    ));

    // 2. Canonical export redirecting to accounts.google.com -> Bookmark(AuthRequired)
    let g_redir = harvester
        .harvest_with_canonical_override(
            HarvestRequest {
                course_id: 101,
                original_url: format!("{base}/cloud/original-viewer"),
                anchor_text: Some("Private Google Doc".to_string()),
                institution_base_url: None,
            },
            &format!("{base}/cloud/redirect-google-login"),
        )
        .await;
    assert!(
        matches!(
            g_redir,
            HarvestOutcome::Bookmark {
                status: LinkedResourceStatus::AuthRequired,
                ..
            }
        ),
        "Expected AuthRequired for accounts.google.com redirect, got {g_redir:?}"
    );

    // 3. Canonical export redirecting to login.microsoftonline.com -> Bookmark(AuthRequired)
    let ms_redir = harvester
        .harvest_with_canonical_override(
            HarvestRequest {
                course_id: 101,
                original_url: format!("{base}/cloud/original-viewer"),
                anchor_text: Some("Private OneDrive Doc".to_string()),
                institution_base_url: None,
            },
            &format!("{base}/cloud/redirect-ms-login"),
        )
        .await;
    assert!(
        matches!(
            ms_redir,
            HarvestOutcome::Bookmark {
                status: LinkedResourceStatus::AuthRequired,
                ..
            }
        ),
        "Expected AuthRequired for login.microsoftonline.com redirect, got {ms_redir:?}"
    );

    // 4. Canonical export returning 200 HTML login/permission shell -> Bookmark(AuthRequired), NOT ArchivedArticle!
    let html_shell = harvester
        .harvest_with_canonical_override(
            HarvestRequest {
                course_id: 101,
                original_url: format!("{base}/cloud/original-viewer"),
                anchor_text: Some("Gated Doc".to_string()),
                institution_base_url: None,
            },
            &format!("{base}/cloud/html-login-shell"),
        )
        .await;
    assert!(
        matches!(
            html_shell,
            HarvestOutcome::Bookmark {
                status: LinkedResourceStatus::AuthRequired,
                ..
            }
        ),
        "Expected AuthRequired for HTML login shell on canonical cloud export, got {html_shell:?}"
    );

    // 5. Canonical export returning 200 HTML expired shell -> Bookmark(Unreachable)!
    let expired_shell = harvester
        .harvest_with_canonical_override(
            HarvestRequest {
                course_id: 101,
                original_url: format!("{base}/cloud/original-viewer"),
                anchor_text: Some("Expired Share".to_string()),
                institution_base_url: None,
            },
            &format!("{base}/cloud/html-expired-shell"),
        )
        .await;
    assert!(
        matches!(
            expired_shell,
            HarvestOutcome::Bookmark {
                status: LinkedResourceStatus::Unreachable,
                ..
            }
        ),
        "Expected Unreachable for expired cloud shell, got {expired_shell:?}"
    );
}

#[test]
fn readability_rejects_expired_and_access_denied_cloud_shells() {
    // 1. Real GT SharePoint expired link page (even when body text > 200 chars!)
    let sharepoint_expired = r#"
    <!DOCTYPE html>
    <html>
      <head><title>Sorry, the link has expired.</title></head>
      <body>
        <main>
          <h1>Sorry, the link has expired.</h1>
          <p>This item might not exist or is no longer available. This item might have been deleted, expired, or you might not have permission to view it. Contact the owner of this item for more information about obtaining a new link.</p>
        </main>
      </body>
    </html>
    "#;
    let sp_url = Url::parse("https://gtvault-my.sharepoint.com/:b:/g/personal/abc/EfG").unwrap();
    let res = extract_article_offline("sp-exp", &sp_url, sharepoint_expired, None);
    assert!(
        matches!(
            res,
            ReadabilityOutcome::Downgraded {
                status: LinkedResourceStatus::Unreachable,
                ..
            }
        ),
        "SharePoint expired link MUST be Unreachable, got {res:?}"
    );

    // 2. OneDrive missing item page
    let onedrive_missing = r#"
    <html>
      <head><title>OneDrive</title></head>
      <body>
        <main>
          <p>This item might not exist or is no longer available. Please check with the person who shared this folder or document to confirm whether the link is still active in their organization.</p>
        </main>
      </body>
    </html>
    "#;
    let od_url = Url::parse("https://onedrive.live.com/?id=123&cid=456").unwrap();
    let res = extract_article_offline("od-miss", &od_url, onedrive_missing, None);
    assert!(matches!(
        res,
        ReadabilityOutcome::Downgraded {
            status: LinkedResourceStatus::Unreachable,
            ..
        }
    ));

    // 3. SharePoint 404 FILE NOT FOUND
    let sp_404 = r#"
    <html>
      <head><title>Error</title></head>
      <body>
        <main><p>404 FILE NOT FOUND — The requested SharePoint document could not be located on the server. Verify the URL or contact your course administrator for assistance.</p></main>
      </body>
    </html>
    "#;
    let res = extract_article_offline("sp-404", &sp_url, sp_404, None);
    assert!(matches!(
        res,
        ReadabilityOutcome::Downgraded {
            status: LinkedResourceStatus::Unreachable,
            ..
        }
    ));

    // 4. Box / SharePoint / OneDrive Access Denied (even with >400 chars of corporate boilerplate)
    let box_denied = r#"
    <html>
      <head><title>Box — Restricted Folder</title></head>
      <body>
        <main>
          <h1>Access Denied</h1>
          <p>You do not have permission to view this shared file in Box. Please sign in with your institutional enterprise credentials or contact the owner of the course workspace to request access to this folder and its associated materials.</p>
          <p>Error reference code: BOX-403-ENT-9921. If you believe this is an error, contact your university IT helpdesk with your student email address.</p>
        </main>
      </body>
    </html>
    "#;
    let box_url = Url::parse("https://northstate.app.box.com/s/abcdef123456").unwrap();
    let res = extract_article_offline("box-403", &box_url, box_denied, None);
    assert!(
        matches!(
            res,
            ReadabilityOutcome::Downgraded {
                status: LinkedResourceStatus::AuthRequired,
                ..
            }
        ),
        "Box Access Denied MUST be AuthRequired, got {res:?}"
    );

    // 5. Dropbox deleted file shell
    let dropbox_deleted = r#"
    <html>
      <head><title>Dropbox - File Deleted</title></head>
      <body>
        <main>
          <p>The file you're looking for has been moved or deleted. Ask the sender to share an updated link so you can download the document.</p>
        </main>
      </body>
    </html>
    "#;
    let dbx_url = Url::parse("https://www.dropbox.com/s/old123/slides.pdf?dl=0").unwrap();
    let res = extract_article_offline("dbx-del", &dbx_url, dropbox_deleted, None);
    assert!(matches!(
        res,
        ReadabilityOutcome::Downgraded {
            status: LinkedResourceStatus::Unreachable,
            ..
        }
    ));
}

#[test]
fn extract_same_prefix_document_links_enforces_host_prefix_extensions_and_cap() {
    // Config default verification
    let cfg = HarvesterConfig::default();
    assert!(cfg.harvest_course_site_pdfs);
    assert_eq!(DEFAULT_COURSE_SITE_MAX_LINKS, 50);

    let page_url = Url::parse("https://course-notes.github.io/2025CS340/toc.html").unwrap();
    let toc_html = r#"
    <!DOCTYPE html>
    <html>
      <body>
        <h1>CS 340: Automata and Complexity</h1>
        <ul>
          <li><a href="L94_scribed.pdf">Lecture 94 Scribed Notes</a></li>
          <li><a href="./HW2.pdf">Homework 2</a></li>
          <li><a href="HW2.pdf#page=2">Homework 2 (Duplicate Fragment)</a></li>
          <li><a href="lectures/Week01.pptx">Week 1 Slides</a></li>
          <li><a href="lectures/legacy.ppt">Legacy Slides</a></li>
          <li><a href="handouts/guide.docx">Study Guide</a></li>
          <li><a href="data/grades.xlsx">Grade Sheet</a></li>
          <li><a href="notebooks/dfa.ipynb">DFA Notebook</a></li>
          <li><a href="code/starter.zip">Starter Code</a></li>
          <li><a href="data/sample.csv">Sample CSV</a></li>
          <li><a href="notes/errata.txt">Errata</a></li>
          <li><a href="notes/README.md">Course Readme</a></li>
          <li><a href="https://course-notes.github.io/2025CS340/Exam1.PDF">Exam 1 Uppercase PDF</a></li>

          <!-- Must be REJECTED -->
          <li><a href="../2024CS340/old_hw.pdf">Previous Year (parent escape)</a></li>
          <li><a href="/2025CS340-evil/spoof.pdf">Sibling Prefix Spoof</a></li>
          <li><a href="/root_file.pdf">Site Root File</a></li>
          <li><a href="/2025CS340/%2e%2e/secret.pdf">Percent-encoded Traversal</a></li>
          <li><a href="https://other.github.io/2025CS340/HW3.pdf">Different Host</a></li>
          <li><a href="https://course-notes.github.io:8443/2025CS340/HW4.pdf">Different Port</a></li>
          <li><a href="lecture1.html">HTML Page (not document)</a></li>
          <li><a href="toc.html">Self Link</a></li>
          <li><a href="diagram.png">Image (not document)</a></li>
          <li><a href="mailto:prof@northstate.edu">Email</a></li>
          <li><a href="javascript:void(0)">JS</a></li>
        </ul>
      </body>
    </html>
    "#;

    let links =
        extract_same_prefix_document_links(toc_html, &page_url, DEFAULT_COURSE_SITE_MAX_LINKS);
    let urls: Vec<&str> = links.iter().map(|l| l.normalized_url.as_str()).collect();

    assert_eq!(
        urls,
        vec![
            "https://course-notes.github.io/2025CS340/L94_scribed.pdf",
            "https://course-notes.github.io/2025CS340/HW2.pdf",
            "https://course-notes.github.io/2025CS340/lectures/Week01.pptx",
            "https://course-notes.github.io/2025CS340/lectures/legacy.ppt",
            "https://course-notes.github.io/2025CS340/handouts/guide.docx",
            "https://course-notes.github.io/2025CS340/data/grades.xlsx",
            "https://course-notes.github.io/2025CS340/notebooks/dfa.ipynb",
            "https://course-notes.github.io/2025CS340/code/starter.zip",
            "https://course-notes.github.io/2025CS340/data/sample.csv",
            "https://course-notes.github.io/2025CS340/notes/errata.txt",
            "https://course-notes.github.io/2025CS340/notes/README.md",
            "https://course-notes.github.io/2025CS340/Exam1.PDF",
        ]
    );
    assert_eq!(
        links[0].anchor_text.as_deref(),
        Some("Lecture 94 Scribed Notes")
    );
    assert_eq!(links[1].anchor_text.as_deref(), Some("Homework 2"));

    // Verify strict max_links cap enforcement (65 links -> capped at 50, 3, and 0).
    let mut many_html = String::from("<html><body><ul>");
    for i in 1..=65 {
        many_html.push_str(&format!(
            r#"<li><a href="lec{i:02}.pdf">Lecture {i}</a></li>"#
        ));
    }
    many_html.push_str("</ul></body></html>");

    let capped_50 =
        extract_same_prefix_document_links(&many_html, &page_url, DEFAULT_COURSE_SITE_MAX_LINKS);
    assert_eq!(capped_50.len(), 50);
    assert_eq!(
        capped_50.last().unwrap().normalized_url,
        "https://course-notes.github.io/2025CS340/lec50.pdf"
    );

    let capped_3 = extract_same_prefix_document_links(&many_html, &page_url, 3);
    assert_eq!(capped_3.len(), 3);

    let capped_0 = extract_same_prefix_document_links(&many_html, &page_url, 0);
    assert!(capped_0.is_empty());
}
