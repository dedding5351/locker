use std::collections::HashSet;
use std::time::Duration;

use tauri::{AppHandle, Runtime};
use url::Url;

use crate::auth::types::{
    display_name_for_url, institution_id_for_url, normalize_institution_url,
    normalized_origin_string, CredentialStore, StoredCookie, StoredCredential, VerifiedAuthResult,
};
pub use crate::auth::webview_login::tauri_cookie_to_stored_cookie;
use crate::auth::webview_login::{
    cookies_matching_origin_for_path, is_non_auth_webview_path, probe_webview_candidate,
    resolve_webview_candidate_origin, run_webview_login, RequiredCookieMode, WebViewLoginConfig,
    WebViewProbeOutcome, DEFAULT_WEBVIEW_LOGIN_HEIGHT, DEFAULT_WEBVIEW_LOGIN_WIDTH,
    DEFAULT_WEBVIEW_POLL_INTERVAL,
};
use crate::canvas::client::{is_http_not_found, CanvasClient, CanvasClientConfig};
use crate::error::{LockerError, LockerResult};
use crate::models::AuthMethod;

pub const SSO_WINDOW_LABEL: &str = "canvas-sso-login";
pub const SSO_WINDOW_TITLE: &str = "Sign in to Canvas";
pub const SSO_WINDOW_WIDTH: f64 = DEFAULT_WEBVIEW_LOGIN_WIDTH;
pub const SSO_WINDOW_HEIGHT: f64 = DEFAULT_WEBVIEW_LOGIN_HEIGHT;

const SSO_POLL_INTERVAL: Duration = DEFAULT_WEBVIEW_POLL_INTERVAL;
const CANVAS_VERIFY_PATH: &str = "/api/v1/users/self";

/// Known Canvas session cookie names emitted upon successful Canvas web/SSO authentication.
pub const CANVAS_SESSION_COOKIE_NAMES: &[&str] = &[
    "canvas_session",
    "_legacy_normandy_session",
    "log_session_id",
];

/// Returns true if the captured cookie jar contains at least one non-empty Canvas session cookie.
pub fn has_canvas_session_cookie(cookies: &[StoredCookie]) -> bool {
    cookies.iter().any(|c| {
        !c.value.trim().is_empty()
            && CANVAS_SESSION_COOKIE_NAMES
                .iter()
                .any(|known| c.name.eq_ignore_ascii_case(known))
    })
}

/// Returns true if the SSO WebView has landed back on the target Canvas origin and is no longer
/// sitting on a `/login`, `/sso`, or identity-provider path.
pub fn is_post_login_canvas_url(current_url: &Url, canvas_origin: &Url) -> bool {
    if current_url.origin() != canvas_origin.origin() {
        return false;
    }
    is_non_auth_webview_path(current_url)
}

/// Resolves a candidate Canvas API origin from an observed SSO WebView URL.
///
/// Many universities host a portal or vanity URL (e.g. `https://canvas.northstate.edu/`) that sends
/// students to their actual Canvas LMS origin (e.g. `https://northstate.instructure.com/`). When
/// `allow_origin_redirect` is `true` (new account sign-in), any valid HTTPS (or allowed localhost
/// HTTP) post-login origin is returned as a candidate so Locker can inspect its Canvas session
/// cookies and verify `GET /api/v1/users/self` against that canonical origin.
///
/// When `allow_origin_redirect` is `false` (targeted reconnect of an existing account), only the
/// original institution origin is accepted.
pub fn resolve_post_login_candidate_origin(
    current_url: &Url,
    initial_origin: &Url,
    allow_origin_redirect: bool,
    allow_localhost_http: bool,
) -> Option<Url> {
    resolve_webview_candidate_origin(
        current_url,
        initial_origin,
        allow_origin_redirect,
        allow_localhost_http,
    )
}

/// Filters a WebView cookie jar down to cookies that legitimately apply to `target_origin`'s
/// Canvas API requests per RFC 6265 domain, scheme, and path matching rules.
///
/// Delegates to `webview_login::cookies_matching_origin_for_path` using Canvas's
/// `/api/v1/users/self` verification path.
pub fn cookies_matching_origin(
    all_cookies: &[StoredCookie],
    target_origin: &Url,
    allow_localhost_http: bool,
) -> Vec<StoredCookie> {
    cookies_matching_origin_for_path(
        all_cookies,
        target_origin,
        CANVAS_VERIFY_PATH,
        allow_localhost_http,
    )
}

/// Result of probing a single observed WebView URL + cookie snapshot during Canvas SSO login.
#[derive(Debug)]
pub enum SsoProbeOutcome {
    /// No verified Canvas session yet (non-Canvas page, pre-SSO cookie, or cached failure).
    Pending,
    /// Authenticated successfully against the canonical Canvas origin.
    Verified(Box<(VerifiedAuthResult, StoredCredential)>),
}

fn build_canvas_webview_config(
    origin_url: Url,
    allow_localhost_http: bool,
    incognito: bool,
    allow_origin_redirect: bool,
) -> WebViewLoginConfig {
    WebViewLoginConfig::new(SSO_WINDOW_LABEL, SSO_WINDOW_TITLE, origin_url)
        .with_dimensions(SSO_WINDOW_WIDTH, SSO_WINDOW_HEIGHT)
        .with_allow_origin_redirect(allow_origin_redirect)
        .with_allow_localhost_http(allow_localhost_http)
        .with_incognito(incognito)
        .with_required_cookies(CANVAS_SESSION_COOKIE_NAMES, RequiredCookieMode::Any)
        .with_verify_path(CANVAS_VERIFY_PATH)
        .with_poll_interval(SSO_POLL_INTERVAL)
        .with_platform_label("Canvas")
}

async fn verify_canvas_origin_cookies(
    candidate_origin: &Url,
    stored_cookies: Vec<StoredCookie>,
    allow_localhost_http: bool,
) -> LockerResult<WebViewProbeOutcome<(VerifiedAuthResult, StoredCredential)>> {
    let normalized_origin = normalized_origin_string(candidate_origin);

    let credential = StoredCredential::SessionCookies {
        base_url: normalized_origin.clone(),
        cookies: stored_cookies,
    };

    let client = CanvasClient::with_config(
        credential.clone(),
        CanvasClientConfig {
            allow_localhost_http,
            ..CanvasClientConfig::default()
        },
    )?;

    match client.get_current_user().await {
        Ok(user) => {
            let institution_id = institution_id_for_url(&normalized_origin);
            let display_name = display_name_for_url(candidate_origin);
            let verified = VerifiedAuthResult {
                institution_id,
                base_url: normalized_origin,
                display_name,
                auth_method: AuthMethod::SsoCookie,
                user,
            };
            Ok(WebViewProbeOutcome::Verified((verified, credential)))
        }
        Err(err)
            if matches!(
                err,
                LockerError::AuthRequired { .. }
                    | LockerError::CanvasForbidden { .. }
                    | LockerError::Internal { .. }
            ) || is_http_not_found(&err) =>
        {
            // Session cookie isn't authorized yet (e.g. pre-SSO anonymous cookie) or this origin
            // is a non-Canvas portal/IdP host without `/api/v1/users/self`; let `webview_login`
            // cache the `(origin, cookies)` fingerprint so we don't spam requests until cookies change.
            Ok(WebViewProbeOutcome::Pending)
        }
        Err(err) => {
            tracing::warn!(
                code = ?err.code(),
                origin = %normalized_origin,
                "Transient verification failure during Canvas SSO login; continuing to wait"
            );
            Ok(WebViewProbeOutcome::TransientPending)
        }
    }
}

/// Probes an observed SSO WebView URL and full WebView cookie jar against Canvas
/// `GET /api/v1/users/self` using the resolved canonical origin.
pub async fn probe_sso_candidate(
    observed_url: &Url,
    initial_origin: &Url,
    all_cookies: &[StoredCookie],
    allow_origin_redirect: bool,
    allow_localhost_http: bool,
    failed_fingerprints: &mut HashSet<String>,
) -> LockerResult<SsoProbeOutcome> {
    let config = build_canvas_webview_config(
        initial_origin.clone(),
        allow_localhost_http,
        true,
        allow_origin_redirect,
    );

    match probe_webview_candidate(
        observed_url,
        &config,
        all_cookies,
        failed_fingerprints,
        |candidate_origin, stored_cookies| async move {
            verify_canvas_origin_cookies(&candidate_origin, stored_cookies, allow_localhost_http)
                .await
        },
    )
    .await?
    {
        WebViewProbeOutcome::Verified(result) => Ok(SsoProbeOutcome::Verified(Box::new(result))),
        WebViewProbeOutcome::Pending | WebViewProbeOutcome::TransientPending => {
            Ok(SsoProbeOutcome::Pending)
        }
    }
}

/// Opens a dedicated native Tauri v2 SSO WebView window (`"canvas-sso-login"`, `520x720`),
/// lets the student sign in through their university's IdP, captures Canvas-origin cookies
/// natively from the WebView cookie store, and verifies them immediately against
/// `GET /api/v1/users/self` WITHOUT writing to `CredentialStore` yet (allowing the caller
/// to resolve the canonical multi-account `account_id` first).
///
/// When `incognito` is `true`, uses an isolated WebView data store so adding a second Canvas
/// account does not silently capture stale cookies from an earlier account.
///
/// When `allow_origin_redirect` is `true`, if the entered school URL is a portal/vanity domain
/// (e.g. `https://canvas.northstate.edu/`) that sends the user to the canonical Canvas host
/// (e.g. `https://northstate.instructure.com/`), Locker detects and verifies against that canonical
/// Canvas origin automatically.
pub async fn verify_sso_login<R: Runtime>(
    app: &AppHandle<R>,
    base_url: &str,
    allow_localhost_http: bool,
    incognito: bool,
    allow_origin_redirect: bool,
) -> LockerResult<(VerifiedAuthResult, StoredCredential)> {
    let origin_url = normalize_institution_url(base_url, allow_localhost_http)?;
    let config = build_canvas_webview_config(
        origin_url,
        allow_localhost_http,
        incognito,
        allow_origin_redirect,
    );

    run_webview_login(
        app,
        config,
        move |candidate_origin, stored_cookies| async move {
            verify_canvas_origin_cookies(&candidate_origin, stored_cookies, allow_localhost_http)
                .await
        },
    )
    .await
}

/// Opens a dedicated native Tauri v2 SSO WebView window (`"canvas-sso-login"`, `520x720`),
/// verifies captured Canvas-origin cookies against `/api/v1/users/self`, stores them in
/// `CredentialStore` under the default institution ID, and closes the login window.
pub async fn start_sso_login<R: Runtime>(
    app: &AppHandle<R>,
    base_url: &str,
    store: &dyn CredentialStore,
    allow_localhost_http: bool,
) -> LockerResult<VerifiedAuthResult> {
    let (verified, credential) =
        verify_sso_login(app, base_url, allow_localhost_http, true, true).await?;
    store.save(&verified.institution_id, &credential)?;
    Ok(verified)
}

/// Verifies a Personal Access Token (PAT) against `GET /api/v1/users/self` without writing to
/// `CredentialStore` yet so callers can resolve multi-account IDs before persisting credentials.
pub async fn verify_pat(
    base_url: &str,
    token: &str,
    allow_localhost_http: bool,
) -> LockerResult<(VerifiedAuthResult, StoredCredential)> {
    let trimmed_token = token.trim();
    if trimmed_token.is_empty() {
        return Err(LockerError::invalid_input(
            "Personal Access Token cannot be empty",
        ));
    }
    if trimmed_token.contains(['\r', '\n']) {
        return Err(LockerError::invalid_input(
            "Personal Access Token must not contain newline characters",
        ));
    }

    let origin_url = normalize_institution_url(base_url, allow_localhost_http)?;
    let normalized_origin = normalized_origin_string(&origin_url);
    let institution_id = institution_id_for_url(&normalized_origin);
    let display_name = display_name_for_url(&origin_url);

    let credential = StoredCredential::PersonalAccessToken {
        base_url: normalized_origin.clone(),
        token: trimmed_token.to_string(),
    };

    let client = CanvasClient::with_config(
        credential.clone(),
        CanvasClientConfig {
            allow_localhost_http,
            ..CanvasClientConfig::default()
        },
    )?;

    let user = client.get_current_user().await?;
    let verified = VerifiedAuthResult {
        institution_id,
        base_url: normalized_origin,
        display_name,
        auth_method: AuthMethod::Pat,
        user,
    };
    Ok((verified, credential))
}

/// Verifies a Personal Access Token (PAT) against `GET /api/v1/users/self`, stores it securely
/// in `CredentialStore`, and returns the verified institution & user metadata.
pub async fn verify_and_store_pat(
    base_url: &str,
    token: &str,
    store: &dyn CredentialStore,
    allow_localhost_http: bool,
) -> LockerResult<VerifiedAuthResult> {
    let (verified, credential) = verify_pat(base_url, token, allow_localhost_http).await?;
    store.save(&verified.institution_id, &credential)?;
    Ok(verified)
}

/// Verifies a captured Canvas session cookie set against `GET /api/v1/users/self` without saving
/// to `CredentialStore` yet.
pub async fn verify_cookies(
    base_url: &str,
    cookies: Vec<StoredCookie>,
    allow_localhost_http: bool,
) -> LockerResult<(VerifiedAuthResult, StoredCredential)> {
    if !has_canvas_session_cookie(&cookies) {
        return Err(LockerError::auth_required(
            "No Canvas session cookie found in captured cookies",
        ));
    }

    let origin_url = normalize_institution_url(base_url, allow_localhost_http)?;
    let normalized_origin = normalized_origin_string(&origin_url);
    let institution_id = institution_id_for_url(&normalized_origin);
    let display_name = display_name_for_url(&origin_url);

    let credential = StoredCredential::SessionCookies {
        base_url: normalized_origin.clone(),
        cookies,
    };

    let client = CanvasClient::with_config(
        credential.clone(),
        CanvasClientConfig {
            allow_localhost_http,
            ..CanvasClientConfig::default()
        },
    )?;

    let user = client.get_current_user().await?;
    let verified = VerifiedAuthResult {
        institution_id,
        base_url: normalized_origin,
        display_name,
        auth_method: AuthMethod::SsoCookie,
        user,
    };
    Ok((verified, credential))
}

/// Verifies a captured Canvas session cookie set against `GET /api/v1/users/self` and persists
/// it in `CredentialStore`. Useful for session refresh flows and headless integration tests.
pub async fn verify_and_store_cookies(
    base_url: &str,
    cookies: Vec<StoredCookie>,
    store: &dyn CredentialStore,
    allow_localhost_http: bool,
) -> LockerResult<VerifiedAuthResult> {
    let (verified, credential) = verify_cookies(base_url, cookies, allow_localhost_http).await?;
    store.save(&verified.institution_id, &credential)?;
    Ok(verified)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_cookie(name: &str, value: &str) -> StoredCookie {
        StoredCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: Some("canvas.school.edu".to_string()),
            path: Some("/".to_string()),
            secure: true,
            http_only: true,
            expires_at: None,
        }
    }

    #[test]
    fn detects_canvas_session_cookies() {
        assert!(!has_canvas_session_cookie(&[]));
        assert!(!has_canvas_session_cookie(&[mk_cookie(
            "_csrf_token",
            "abc"
        )]));
        assert!(!has_canvas_session_cookie(&[mk_cookie(
            "canvas_session",
            "   "
        )]));
        assert!(has_canvas_session_cookie(&[mk_cookie(
            "canvas_session",
            "tok123"
        )]));
        assert!(has_canvas_session_cookie(&[mk_cookie(
            "_legacy_normandy_session",
            "legacy123"
        )]));
        assert!(has_canvas_session_cookie(&[mk_cookie(
            "log_session_id",
            "log123"
        )]));
    }

    #[test]
    fn post_login_url_detection_filters_login_and_external_idp() {
        let origin = Url::parse("https://canvas.school.edu").unwrap();

        assert!(is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/").unwrap(),
            &origin
        ));
        assert!(is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/courses").unwrap(),
            &origin
        ));
        assert!(is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/?login_success=1").unwrap(),
            &origin
        ));

        assert!(!is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/login/canvas").unwrap(),
            &origin
        ));
        assert!(!is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/login/saml").unwrap(),
            &origin
        ));
        assert!(!is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/sso/callback").unwrap(),
            &origin
        ));
        assert!(!is_post_login_canvas_url(
            &Url::parse("https://canvas.school.edu/logout").unwrap(),
            &origin
        ));
        assert!(!is_post_login_canvas_url(
            &Url::parse("https://school.okta.com/app/canvas").unwrap(),
            &origin
        ));
    }

    #[test]
    fn resolves_redirected_canvas_origin_for_new_account_but_not_strict_reconnect() {
        let portal = Url::parse("https://canvas.northstate.edu").unwrap();
        let canvas_courses = Url::parse("https://northstate.instructure.com/courses").unwrap();
        let canvas_login = Url::parse("https://northstate.instructure.com/login/saml").unwrap();
        let canvas_logout = Url::parse("https://northstate.instructure.com/logout").unwrap();
        let idp = Url::parse("https://sso.northstate.edu/cas/login").unwrap();
        let insecure = Url::parse("http://northstate.instructure.com/courses").unwrap();
        let blank = Url::parse("about:blank").unwrap();

        // New account (`allow_origin_redirect = true`) adopts redirected Canvas origin.
        let resolved = resolve_post_login_candidate_origin(&canvas_courses, &portal, true, false)
            .expect("redirected Canvas origin should be accepted");
        assert_eq!(
            normalized_origin_string(&resolved),
            "https://northstate.instructure.com"
        );

        // Login, logout, IdP, insecure HTTP, and non-HTTP schemes are always filtered out.
        assert!(resolve_post_login_candidate_origin(&canvas_login, &portal, true, false).is_none());
        assert!(
            resolve_post_login_candidate_origin(&canvas_logout, &portal, true, false).is_none()
        );
        assert!(resolve_post_login_candidate_origin(&idp, &portal, true, false).is_none());
        assert!(resolve_post_login_candidate_origin(&insecure, &portal, true, false).is_none());
        assert!(resolve_post_login_candidate_origin(&blank, &portal, true, false).is_none());

        // Targeted reconnect (`allow_origin_redirect = false`) stays pinned to initial origin.
        assert!(
            resolve_post_login_candidate_origin(&canvas_courses, &portal, false, false).is_none()
        );
        let same_origin = resolve_post_login_candidate_origin(
            &Url::parse("https://northstate.instructure.com/courses").unwrap(),
            &Url::parse("https://northstate.instructure.com").unwrap(),
            false,
            false,
        )
        .expect("same-origin reconnect should succeed");
        assert_eq!(
            normalized_origin_string(&same_origin),
            "https://northstate.instructure.com"
        );
    }

    #[test]
    fn cookies_matching_origin_enforces_rfc6265_domain_scheme_and_path_isolation() {
        let mk =
            |name: &str, value: &str, domain: Option<&str>, path: Option<&str>, secure: bool| {
                StoredCookie {
                    name: name.to_string(),
                    value: value.to_string(),
                    domain: domain.map(ToOwned::to_owned),
                    path: path.map(ToOwned::to_owned),
                    secure,
                    http_only: true,
                    expires_at: None,
                }
            };

        let jar = vec![
            // Exact host match
            mk(
                "canvas_session",
                "host_tok",
                Some("northstate.instructure.com"),
                Some("/"),
                true,
            ),
            // Leading-dot domain cookie (missed by macOS wry cookies_for_url exact check)
            mk(
                "log_session_id",
                "dot_tok",
                Some(".northstate.instructure.com"),
                Some("/"),
                true,
            ),
            // Parent domain cookie
            mk(
                "_csrf_token",
                "parent_tok",
                Some(".instructure.com"),
                Some("/"),
                true,
            ),
            // API-scoped path cookie (more specific path should sort before "/")
            mk(
                "api_flag",
                "1",
                Some("northstate.instructure.com"),
                Some("/api"),
                true,
            ),
            // Login-path-only cookie must NOT apply to /api/v1/users/self
            mk(
                "login_nonce",
                "abc",
                Some("northstate.instructure.com"),
                Some("/login"),
                true,
            ),
            // Portal & IdP cookies must NEVER leak into Canvas requests
            mk(
                "wordpress_logged_in",
                "wp_secret",
                Some("canvas.northstate.edu"),
                Some("/"),
                true,
            ),
            mk(
                "TGC",
                "sso_secret",
                Some("sso.northstate.edu"),
                Some("/"),
                true,
            ),
            // Lookalike suffix domain must NOT match
            mk(
                "evil_cookie",
                "nope",
                Some("evilnorthstate.instructure.com"),
                Some("/"),
                true,
            ),
            // Bare TLD cookie must NEVER match
            mk("tld_cookie", "nope", Some(".com"), Some("/"), true),
            // Missing domain must be ignored
            mk("orphan", "nope", None, Some("/"), true),
            // Invalid header value characters must be filtered out
            mk(
                "bad_header",
                "line1\r\nX-Injected: 1",
                Some("northstate.instructure.com"),
                Some("/"),
                true,
            ),
        ];

        let target = Url::parse("https://northstate.instructure.com").unwrap();
        let matched = cookies_matching_origin(&jar, &target, false);
        let names: Vec<&str> = matched.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "api_flag",
                "canvas_session",
                "log_session_id",
                "_csrf_token"
            ]
        );

        // Secure cookies must not match non-localhost HTTP, and IP literals require exact match.
        let local_target = Url::parse("http://127.0.0.1:4567").unwrap();
        let ip_jar = vec![
            mk(
                "canvas_session",
                "local_tok",
                Some("127.0.0.1"),
                Some("/"),
                true,
            ),
            mk("other_ip", "nope", Some("127.0.0.2"), Some("/"), false),
        ];
        assert_eq!(
            cookies_matching_origin(&ip_jar, &local_target, true).len(),
            1
        );
        assert!(cookies_matching_origin(&ip_jar, &local_target, false).is_empty());
    }
}
