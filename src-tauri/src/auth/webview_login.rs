use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tokio::sync::{mpsc, oneshot};
use url::{Host, Url};

use crate::auth::types::{
    is_localhost_host, normalize_institution_url, normalized_origin_string, StoredCookie,
};
use crate::canvas::client::is_login_or_sso_url;
use crate::error::{LockerError, LockerResult};

pub const DEFAULT_WEBVIEW_LOGIN_WIDTH: f64 = 520.0;
pub const DEFAULT_WEBVIEW_LOGIN_HEIGHT: f64 = 720.0;
pub const DEFAULT_WEBVIEW_POLL_INTERVAL: Duration = Duration::from_millis(650);

const MAX_FAILED_FINGERPRINTS: usize = 128;

/// Matching policy for `WebViewLoginConfig::required_cookie_names`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequiredCookieMode {
    /// Proceed to verification probe when at least one listed cookie is present and non-empty
    /// (e.g. Canvas accepts any of `canvas_session`, `_legacy_normandy_session`, `log_session_id`).
    #[default]
    Any,
    /// Proceed to verification probe only when every listed cookie is present and non-empty
    /// (e.g. Gradescope expects both `_gradescope_session` and `signed_token`).
    All,
}

/// Configuration for launching a reusable isolated Tauri v2 WebView cookie-capture login window.
#[derive(Debug, Clone)]
pub struct WebViewLoginConfig {
    pub window_label: String,
    pub title: String,
    pub initial_url: Url,
    pub width: f64,
    pub height: f64,
    pub allow_origin_redirect: bool,
    pub allow_localhost_http: bool,
    pub incognito: bool,
    pub required_cookie_names: Vec<String>,
    pub required_cookie_mode: RequiredCookieMode,
    /// Request path used for RFC 6265 cookie path filtering on the candidate origin
    /// (e.g. `"/api/v1/users/self"` for Canvas, `"/account"` for Gradescope).
    pub verify_path: String,
    pub poll_interval: Duration,
    /// Human-readable platform name used in cancellation/error messages (e.g. `"Canvas"`).
    pub platform_label: String,
}

impl WebViewLoginConfig {
    /// Creates a new `WebViewLoginConfig` with secure defaults (`incognito = true`,
    /// `allow_origin_redirect = false`, `allow_localhost_http = false`, `520x720`).
    pub fn new(
        window_label: impl Into<String>,
        title: impl Into<String>,
        initial_url: Url,
    ) -> Self {
        Self {
            window_label: window_label.into(),
            title: title.into(),
            initial_url,
            width: DEFAULT_WEBVIEW_LOGIN_WIDTH,
            height: DEFAULT_WEBVIEW_LOGIN_HEIGHT,
            allow_origin_redirect: false,
            allow_localhost_http: false,
            incognito: true,
            required_cookie_names: Vec::new(),
            required_cookie_mode: RequiredCookieMode::Any,
            verify_path: "/".to_string(),
            poll_interval: DEFAULT_WEBVIEW_POLL_INTERVAL,
            platform_label: "Platform".to_string(),
        }
    }

    pub fn with_dimensions(mut self, width: f64, height: f64) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn with_allow_origin_redirect(mut self, allow: bool) -> Self {
        self.allow_origin_redirect = allow;
        self
    }

    pub fn with_allow_localhost_http(mut self, allow: bool) -> Self {
        self.allow_localhost_http = allow;
        self
    }

    pub fn with_incognito(mut self, incognito: bool) -> Self {
        self.incognito = incognito;
        self
    }

    pub fn with_required_cookies(mut self, names: &[&str], mode: RequiredCookieMode) -> Self {
        self.required_cookie_names = names.iter().map(|n| (*n).to_string()).collect();
        self.required_cookie_mode = mode;
        self
    }

    pub fn with_verify_path(mut self, verify_path: impl Into<String>) -> Self {
        self.verify_path = verify_path.into();
        self
    }

    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    pub fn with_platform_label(mut self, label: impl Into<String>) -> Self {
        self.platform_label = label.into();
        self
    }
}

/// Outcome returned by an async verification probe inside `run_webview_login`.
#[derive(Debug)]
pub enum WebViewProbeOutcome<T> {
    /// Cookies are not yet authorized for this origin (e.g. pre-SSO anonymous cookie or
    /// non-target portal host). The `(origin, cookies)` fingerprint is cached so identical
    /// snapshots are not repeatedly probed until cookies change.
    Pending,
    /// Transient failure (e.g. temporary network timeout). Keep waiting without caching
    /// the cookie jar as permanently rejected.
    TransientPending,
    /// Authentication succeeded; closes the login window and yields `T`.
    Verified(T),
}

/// Returns true if the URL path is not a login, logout, or SSO/SAML bounce path.
pub fn is_non_auth_webview_path(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    if path.starts_with("/logout") || path.starts_with("/auth/saml") {
        return false;
    }
    !is_login_or_sso_url(url)
}

/// Resolves a candidate post-login origin from an observed WebView URL.
///
/// When `allow_origin_redirect` is `true`, any valid HTTPS (or permitted localhost HTTP)
/// non-auth origin is accepted as a candidate. When `false`, only `initial_origin` matches.
pub fn resolve_webview_candidate_origin(
    current_url: &Url,
    initial_origin: &Url,
    allow_origin_redirect: bool,
    allow_localhost_http: bool,
) -> Option<Url> {
    if !is_non_auth_webview_path(current_url) {
        return None;
    }

    let candidate_origin =
        normalize_institution_url(current_url.as_str(), allow_localhost_http).ok()?;

    if candidate_origin.origin() == initial_origin.origin() || allow_origin_redirect {
        Some(candidate_origin)
    } else {
        None
    }
}

/// Checks whether `cookies` satisfies `required_cookie_names` under `mode`.
///
/// When `required_cookie_names` is empty, returns `!cookies.is_empty()`.
pub fn has_required_cookies(
    cookies: &[StoredCookie],
    required_cookie_names: &[String],
    mode: RequiredCookieMode,
) -> bool {
    if required_cookie_names.is_empty() {
        return cookies.iter().any(|c| !c.value.trim().is_empty());
    }

    let has_cookie = |expected: &str| {
        cookies
            .iter()
            .any(|c| !c.value.trim().is_empty() && c.name.eq_ignore_ascii_case(expected))
    };

    match mode {
        RequiredCookieMode::Any => required_cookie_names.iter().any(|name| has_cookie(name)),
        RequiredCookieMode::All => required_cookie_names.iter().all(|name| has_cookie(name)),
    }
}

/// Filters a WebView cookie jar down to cookies that legitimately apply to `target_origin`
/// and `verify_path` per RFC 6265 domain, scheme, and path matching rules.
///
/// Using this over `window.cookies()` works around macOS WKWebView / `wry`'s exact-string
/// `cookies_for_url` comparison, which otherwise misses leading-dot (`.school.instructure.com`,
/// `.gradescope.com`) and parent-domain cookies, while guaranteeing cookies from unrelated
/// domains (portals, IdPs, MFA providers) are never attached to platform API requests.
pub fn cookies_matching_origin_for_path(
    all_cookies: &[StoredCookie],
    target_origin: &Url,
    verify_path: &str,
    allow_localhost_http: bool,
) -> Vec<StoredCookie> {
    let Some(target_host) = target_origin.host() else {
        return Vec::new();
    };
    let Some(target_host_raw) = target_origin.host_str() else {
        return Vec::new();
    };
    let target_host_norm = normalize_host_for_cookie_match(target_host_raw);
    let target_is_domain = matches!(target_host, Host::Domain(_));
    let target_allows_secure = target_origin.scheme() == "https"
        || (allow_localhost_http
            && target_origin.scheme() == "http"
            && is_localhost_host(&target_host));

    let mut matched: Vec<StoredCookie> = all_cookies
        .iter()
        .filter(|cookie| {
            if !is_valid_cookie_header_pair(&cookie.name, &cookie.value) {
                return false;
            }
            if cookie.secure && !target_allows_secure {
                return false;
            }
            if !cookie_domain_matches(
                cookie.domain.as_deref(),
                &target_host_norm,
                target_is_domain,
            ) {
                return false;
            }
            cookie_path_matches_target(cookie.path.as_deref(), verify_path)
        })
        .cloned()
        .collect();

    // RFC 6265 §5.4: send more-specific path and domain cookies first.
    matched.sort_by(|a, b| {
        let path_len_a = a.path.as_deref().unwrap_or("/").len();
        let path_len_b = b.path.as_deref().unwrap_or("/").len();
        let dom_len_a = a
            .domain
            .as_deref()
            .map(|d| d.trim().trim_start_matches('.').len())
            .unwrap_or(0);
        let dom_len_b = b
            .domain
            .as_deref()
            .map(|d| d.trim().trim_start_matches('.').len())
            .unwrap_or(0);
        path_len_b
            .cmp(&path_len_a)
            .then_with(|| dom_len_b.cmp(&dom_len_a))
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut seen_keys: HashSet<(String, Option<String>, Option<String>)> = HashSet::new();
    matched.retain(|c| {
        seen_keys.insert((
            c.name.clone(),
            c.domain.as_deref().map(|d| d.to_ascii_lowercase()),
            c.path.clone(),
        ))
    });

    matched
}

fn normalize_host_for_cookie_match(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

fn cookie_domain_matches(
    raw_cookie_domain: Option<&str>,
    target_host_norm: &str,
    target_is_domain: bool,
) -> bool {
    let Some(raw) = raw_cookie_domain else {
        return false;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.ends_with('.') || trimmed.contains("..") {
        return false;
    }
    let stripped = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if stripped.is_empty() || stripped.starts_with('.') {
        return false;
    }
    let cookie_domain = normalize_host_for_cookie_match(stripped);
    if target_host_norm == cookie_domain {
        return true;
    }
    if !target_is_domain || !cookie_domain.contains('.') {
        return false;
    }
    target_host_norm.len() > cookie_domain.len()
        && target_host_norm.ends_with(&cookie_domain)
        && target_host_norm.as_bytes()[target_host_norm.len() - cookie_domain.len() - 1] == b'.'
}

fn cookie_path_matches_target(raw_cookie_path: Option<&str>, target_path: &str) -> bool {
    let Some(path) = raw_cookie_path.map(str::trim).filter(|p| !p.is_empty()) else {
        return true;
    };
    if path == "/" {
        return true;
    }
    let normalized_cookie_path = path.trim_end_matches('/');
    if normalized_cookie_path.is_empty() {
        return true;
    }
    let normalized_target = {
        let trimmed = target_path.trim();
        if trimmed.is_empty() {
            "/"
        } else {
            trimmed
        }
    };
    normalized_target == normalized_cookie_path
        || normalized_target
            .strip_prefix(normalized_cookie_path)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(crate) fn is_valid_cookie_header_pair(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| (0x21..=0x7E).contains(&b) && b != b'=' && b != b';')
        && value
            .bytes()
            .all(|b| (0x20..=0x7E).contains(&b) && b != b';')
}

/// Converts a Tauri v2 WebView cookie into Locker's serializable `StoredCookie`.
pub fn tauri_cookie_to_stored_cookie(cookie: &tauri::webview::Cookie<'_>) -> StoredCookie {
    StoredCookie {
        name: cookie.name().to_string(),
        value: cookie.value().to_string(),
        domain: cookie.domain().map(ToOwned::to_owned),
        path: cookie.path().map(ToOwned::to_owned),
        secure: cookie.secure().unwrap_or(false),
        http_only: cookie.http_only().unwrap_or(false),
        expires_at: cookie.expires_datetime().map(|dt| dt.to_string()),
    }
}

/// Deterministic SHA-256 fingerprint of an `(origin, cookies)` snapshot used to avoid
/// repeatedly probing identical unauthorized cookie jars on every poll tick.
pub fn cookie_jar_fingerprint(origin: &str, cookies: &[StoredCookie]) -> String {
    let mut pairs: Vec<(&str, &str)> = cookies
        .iter()
        .map(|c| (c.name.as_str(), c.value.as_str()))
        .collect();
    pairs.sort_unstable();
    let mut hasher = Sha256::new();
    hasher.update(origin.as_bytes());
    hasher.update(b"\n");
    for (name, value) in pairs {
        hasher.update(name.as_bytes());
        hasher.update(b"=");
        hasher.update(value.as_bytes());
        hasher.update(b";");
    }
    hex::encode(hasher.finalize())
}

fn record_failed_fingerprint(failed_fingerprints: &mut HashSet<String>, fingerprint: String) {
    if failed_fingerprints.len() >= MAX_FAILED_FINGERPRINTS {
        failed_fingerprints.clear();
    }
    failed_fingerprints.insert(fingerprint);
}

/// Evaluates a single `(observed_url, all_cookies)` WebView snapshot against `config`,
/// enforcing candidate origin rules, RFC 6265 cookie isolation, required cookie checks,
/// and failed-jar fingerprint deduplication before invoking `probe`.
///
/// Exposed for deterministic headless unit and integration tests without spawning a GUI window.
pub async fn probe_webview_candidate<F, Fut, T>(
    observed_url: &Url,
    config: &WebViewLoginConfig,
    all_cookies: &[StoredCookie],
    failed_fingerprints: &mut HashSet<String>,
    mut probe: F,
) -> LockerResult<WebViewProbeOutcome<T>>
where
    F: FnMut(Url, Vec<StoredCookie>) -> Fut,
    Fut: Future<Output = LockerResult<WebViewProbeOutcome<T>>>,
{
    let initial_origin =
        normalize_institution_url(config.initial_url.as_str(), config.allow_localhost_http)?;

    let Some(candidate_origin) = resolve_webview_candidate_origin(
        observed_url,
        &initial_origin,
        config.allow_origin_redirect,
        config.allow_localhost_http,
    ) else {
        return Ok(WebViewProbeOutcome::Pending);
    };

    let origin_cookies = cookies_matching_origin_for_path(
        all_cookies,
        &candidate_origin,
        &config.verify_path,
        config.allow_localhost_http,
    );

    probe_origin_cookies_with_dedup(
        candidate_origin,
        origin_cookies,
        config,
        failed_fingerprints,
        &mut probe,
    )
    .await
}

async fn probe_origin_cookies_with_dedup<F, Fut, T>(
    candidate_origin: Url,
    stored_cookies: Vec<StoredCookie>,
    config: &WebViewLoginConfig,
    failed_fingerprints: &mut HashSet<String>,
    probe: &mut F,
) -> LockerResult<WebViewProbeOutcome<T>>
where
    F: FnMut(Url, Vec<StoredCookie>) -> Fut,
    Fut: Future<Output = LockerResult<WebViewProbeOutcome<T>>>,
{
    if !has_required_cookies(
        &stored_cookies,
        &config.required_cookie_names,
        config.required_cookie_mode,
    ) {
        return Ok(WebViewProbeOutcome::Pending);
    }

    let normalized_origin = normalized_origin_string(&candidate_origin);
    let fingerprint = cookie_jar_fingerprint(&normalized_origin, &stored_cookies);
    if failed_fingerprints.contains(&fingerprint) {
        return Ok(WebViewProbeOutcome::Pending);
    }

    match probe(candidate_origin, stored_cookies).await? {
        WebViewProbeOutcome::Verified(result) => Ok(WebViewProbeOutcome::Verified(result)),
        WebViewProbeOutcome::Pending => {
            record_failed_fingerprint(failed_fingerprints, fingerprint);
            Ok(WebViewProbeOutcome::Pending)
        }
        WebViewProbeOutcome::TransientPending => Ok(WebViewProbeOutcome::TransientPending),
    }
}

pub(crate) fn is_allowed_login_navigation_url(
    target_url: &Url,
    allow_localhost_http: bool,
) -> bool {
    match target_url.scheme() {
        "https" | "about" => true,
        "http" => {
            allow_localhost_http
                && target_url
                    .host()
                    .is_some_and(|host| is_localhost_host(&host))
        }
        _ => false,
    }
}

pub(crate) fn is_allowed_popup_url(target_url: &Url, allow_localhost_http: bool) -> bool {
    is_allowed_login_navigation_url(target_url, allow_localhost_http)
}

pub(crate) fn verify_cookie_query_url(candidate_origin: &Url, verify_path: &str) -> Url {
    let trimmed = verify_path.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return candidate_origin.clone();
    }
    let rel_path = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    if rel_path.starts_with("//") {
        return candidate_origin.clone();
    }
    match candidate_origin.join(&rel_path) {
        Ok(joined) if joined.origin() == candidate_origin.origin() => joined,
        _ => candidate_origin.clone(),
    }
}

fn read_origin_cookies<R: Runtime>(
    window: &WebviewWindow<R>,
    candidate_origin: &Url,
    config: &WebViewLoginConfig,
) -> Result<Vec<StoredCookie>, tauri::Error> {
    let cookie_query_url = verify_cookie_query_url(candidate_origin, &config.verify_path);
    match window.cookies() {
        Ok(all_raw) => {
            let all_stored: Vec<StoredCookie> =
                all_raw.iter().map(tauri_cookie_to_stored_cookie).collect();
            let matched = cookies_matching_origin_for_path(
                &all_stored,
                candidate_origin,
                &config.verify_path,
                config.allow_localhost_http,
            );
            if !has_required_cookies(
                &matched,
                &config.required_cookie_names,
                config.required_cookie_mode,
            ) && all_stored.iter().any(|c| c.domain.is_none())
            {
                if let Ok(scoped) = window.cookies_for_url(cookie_query_url) {
                    return Ok(scoped
                        .iter()
                        .map(tauri_cookie_to_stored_cookie)
                        .filter(|c| is_valid_cookie_header_pair(&c.name, &c.value))
                        .collect());
                }
            }
            Ok(matched)
        }
        Err(_) => {
            let scoped = window.cookies_for_url(cookie_query_url)?;
            Ok(scoped
                .iter()
                .map(tauri_cookie_to_stored_cookie)
                .filter(|c| is_valid_cookie_header_pair(&c.name, &c.value))
                .collect())
        }
    }
}

/// Launches a dedicated Tauri v2 WebView window configured by `config` (supporting isolated
/// `incognito` cookie jars, SSO/MFA cross-domain navigation, `target="_blank"` portal links,
/// and RFC 6265 cookie capture), polls navigation/cookie state, and invokes `probe` until
/// `WebViewProbeOutcome::Verified(T)` is returned or the user closes the window.
///
/// Used by both Canvas (`"canvas-sso-login"`) and external connectors such as Gradescope
/// (`"gradescope-sso-login"`).
pub async fn run_webview_login<R, F, Fut, T>(
    app: &AppHandle<R>,
    config: WebViewLoginConfig,
    mut probe: F,
) -> LockerResult<T>
where
    R: Runtime,
    F: FnMut(Url, Vec<StoredCookie>) -> Fut,
    Fut: Future<Output = LockerResult<WebViewProbeOutcome<T>>>,
{
    let initial_origin =
        normalize_institution_url(config.initial_url.as_str(), config.allow_localhost_http)?;

    // If an older login window with the same label is still open, close it cleanly first.
    if let Some(existing) = app.get_webview_window(&config.window_label) {
        let _ = existing.close();
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    let (nav_tx, mut nav_rx) = mpsc::unbounded_channel::<Url>();
    let (closed_tx, mut closed_rx) = oneshot::channel::<()>();
    let closed_tx_slot = Arc::new(Mutex::new(Some(closed_tx)));
    let latest_url: Arc<Mutex<Option<Url>>> =
        Arc::new(Mutex::new(Some(config.initial_url.clone())));
    let latest_url_for_nav = Arc::clone(&latest_url);
    let app_for_new_window = app.clone();
    let label_for_new_window = config.window_label.clone();
    let allow_localhost_http = config.allow_localhost_http;

    let mut builder = WebviewWindowBuilder::new(
        app,
        &config.window_label,
        WebviewUrl::External(config.initial_url.clone()),
    )
    .title(&config.title)
    .inner_size(config.width, config.height)
    .resizable(true)
    .center()
    .on_navigation(move |nav_url| {
        if !is_allowed_login_navigation_url(nav_url, allow_localhost_http) {
            tracing::warn!(
                scheme = nav_url.scheme(),
                host = nav_url.host_str().unwrap_or(""),
                "Blocked disallowed navigation in SSO login WebView"
            );
            return false;
        }
        if let Ok(mut guard) = latest_url_for_nav.lock() {
            *guard = Some(nav_url.clone());
        }
        let _ = nav_tx.send(nav_url.clone());
        true
    })
    .on_new_window(move |target_url, features| {
        // Handle `target="_blank"` links on university portal pages by navigating the tracked
        // login window in place instead of silently dropping the click.
        if features.size().is_none()
            && normalize_institution_url(target_url.as_str(), allow_localhost_http).is_ok()
        {
            let app_handle = app_for_new_window.clone();
            let nav_target = target_url.clone();
            let window_label = label_for_new_window.clone();
            tauri::async_runtime::spawn(async move {
                if let Some(w) = app_handle.get_webview_window(&window_label) {
                    let _ = w.navigate(nav_target);
                }
            });
            return NewWindowResponse::Deny;
        }

        // Permit genuine sized IdP/MFA popups and `about:blank` popups that expect `window.opener`,
        // while strictly rejecting non-localhost `http://` even when `allow_localhost_http` is set.
        if is_allowed_popup_url(&target_url, allow_localhost_http) {
            NewWindowResponse::Allow
        } else {
            NewWindowResponse::Deny
        }
    });

    if config.incognito {
        builder = builder.incognito(true);
    }

    let window = builder.build().map_err(|err| {
        LockerError::internal(format!(
            "Failed to open {} sign-in window",
            config.platform_label
        ))
        .with_details(err.to_string())
    })?;

    let closed_tx_for_event = Arc::clone(&closed_tx_slot);
    window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }
        ) {
            if let Ok(mut guard) = closed_tx_for_event.lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(());
                }
            }
        }
    });

    // Guard ensures the login window is closed if this future is cancelled or returns early.
    struct WindowCloseGuard<R: Runtime> {
        window: Option<WebviewWindow<R>>,
    }
    impl<R: Runtime> Drop for WindowCloseGuard<R> {
        fn drop(&mut self) {
            if let Some(w) = self.window.take() {
                let _ = w.close();
            }
        }
    }

    let mut close_guard = WindowCloseGuard {
        window: Some(window.clone()),
    };

    let mut poll = tokio::time::interval(config.poll_interval);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut failed_fingerprints: HashSet<String> = HashSet::new();
    let mut nav_open = true;

    loop {
        let candidate_origin = tokio::select! {
            _ = &mut closed_rx => {
                // User manually closed the login window before authentication finished.
                close_guard.window.take();
                return Err(LockerError::cancelled(format!(
                    "{} sign-in was cancelled before authentication completed",
                    config.platform_label
                )));
            }
            maybe_url = nav_rx.recv(), if nav_open => {
                match maybe_url {
                    Some(url) => resolve_webview_candidate_origin(
                        &url,
                        &initial_origin,
                        config.allow_origin_redirect,
                        config.allow_localhost_http,
                    ),
                    None => {
                        nav_open = false;
                        None
                    }
                }
            }
            _ = poll.tick() => {
                if app.get_webview_window(&config.window_label).is_none() {
                    close_guard.window.take();
                    return Err(LockerError::cancelled(format!(
                        "{} sign-in window was closed before authentication completed",
                        config.platform_label
                    )));
                }
                let observed = window
                    .url()
                    .ok()
                    .or_else(|| latest_url.lock().ok().and_then(|g| g.clone()));
                observed.as_ref().and_then(|u| {
                    resolve_webview_candidate_origin(
                        u,
                        &initial_origin,
                        config.allow_origin_redirect,
                        config.allow_localhost_http,
                    )
                })
            }
        };

        let Some(candidate_origin) = candidate_origin else {
            continue;
        };

        let stored_cookies = match read_origin_cookies(&window, &candidate_origin, &config) {
            Ok(list) => list,
            Err(err) => {
                tracing::debug!(
                    platform = %config.platform_label,
                    "Unable to read WebView login cookies yet: {err}"
                );
                continue;
            }
        };

        match probe_origin_cookies_with_dedup(
            candidate_origin,
            stored_cookies,
            &config,
            &mut failed_fingerprints,
            &mut probe,
        )
        .await?
        {
            WebViewProbeOutcome::Verified(result) => {
                if let Some(w) = close_guard.window.take() {
                    let _ = w.close();
                }
                return Ok(result);
            }
            WebViewProbeOutcome::Pending | WebViewProbeOutcome::TransientPending => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn mk_cookie(
        name: &str,
        value: &str,
        domain: Option<&str>,
        path: Option<&str>,
        secure: bool,
    ) -> StoredCookie {
        StoredCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: domain.map(ToOwned::to_owned),
            path: path.map(ToOwned::to_owned),
            secure,
            http_only: true,
            expires_at: None,
        }
    }

    #[test]
    fn required_cookie_modes_handle_any_all_and_empty() {
        let gs_only_session = vec![mk_cookie(
            "_gradescope_session",
            "sess123",
            Some("www.gradescope.com"),
            Some("/"),
            true,
        )];
        let gs_both = vec![
            mk_cookie(
                "_gradescope_session",
                "sess123",
                Some("www.gradescope.com"),
                Some("/"),
                true,
            ),
            mk_cookie(
                "signed_token",
                "tok456",
                Some(".gradescope.com"),
                Some("/"),
                true,
            ),
        ];
        let required = vec![
            "_gradescope_session".to_string(),
            "signed_token".to_string(),
        ];

        assert!(has_required_cookies(
            &gs_only_session,
            &required,
            RequiredCookieMode::Any
        ));
        assert!(!has_required_cookies(
            &gs_only_session,
            &required,
            RequiredCookieMode::All
        ));
        assert!(has_required_cookies(
            &gs_both,
            &required,
            RequiredCookieMode::All
        ));
        assert!(!has_required_cookies(&[], &[], RequiredCookieMode::Any));
        assert!(has_required_cookies(
            &gs_only_session,
            &[],
            RequiredCookieMode::Any
        ));
    }

    #[test]
    fn gradescope_path_and_domain_cookie_isolation_works() {
        let jar = vec![
            mk_cookie(
                "_gradescope_session",
                "gs_sess",
                Some("www.gradescope.com"),
                Some("/"),
                true,
            ),
            mk_cookie(
                "signed_token",
                "gs_tok",
                Some(".gradescope.com"),
                Some("/"),
                true,
            ),
            mk_cookie(
                "acct_flag",
                "1",
                Some("www.gradescope.com"),
                Some("/account"),
                true,
            ),
            mk_cookie(
                "login_only",
                "x",
                Some("www.gradescope.com"),
                Some("/login"),
                true,
            ),
            mk_cookie(
                "TGC",
                "idp_sso_secret",
                Some("sso.northstate.edu"),
                Some("/"),
                true,
            ),
        ];

        let target = Url::parse("https://www.gradescope.com").unwrap();
        let matched = cookies_matching_origin_for_path(&jar, &target, "/account", false);
        let names: Vec<&str> = matched.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["acct_flag", "_gradescope_session", "signed_token"]
        );
    }

    #[tokio::test]
    async fn probe_webview_candidate_handles_gradescope_login_flow_and_dedup() {
        let config = WebViewLoginConfig::new(
            "gradescope-sso-login",
            "Sign in to Gradescope",
            Url::parse("https://www.gradescope.com/login").unwrap(),
        )
        .with_required_cookies(
            &["_gradescope_session", "signed_token"],
            RequiredCookieMode::All,
        )
        .with_verify_path("/account")
        .with_platform_label("Gradescope");

        let mut failed_fingerprints = HashSet::new();
        let probe_calls = Arc::new(AtomicUsize::new(0));

        // 1. Still on /login -> skipped without probing.
        let jar_partial = vec![mk_cookie(
            "_gradescope_session",
            "anon",
            Some("www.gradescope.com"),
            Some("/"),
            true,
        )];
        let res = probe_webview_candidate(
            &Url::parse("https://www.gradescope.com/login").unwrap(),
            &config,
            &jar_partial,
            &mut failed_fingerprints,
            |_origin, _cookies| {
                let calls = Arc::clone(&probe_calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(WebViewProbeOutcome::<String>::Pending)
                }
            },
        )
        .await
        .unwrap();
        assert!(matches!(res, WebViewProbeOutcome::Pending));
        assert_eq!(probe_calls.load(Ordering::SeqCst), 0);

        // 2. Redirected to IdP (sso.northstate.edu) -> rejected because allow_origin_redirect = false.
        let res = probe_webview_candidate(
            &Url::parse("https://sso.northstate.edu/cas/login").unwrap(),
            &config,
            &jar_partial,
            &mut failed_fingerprints,
            |_origin, _cookies| {
                let calls = Arc::clone(&probe_calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(WebViewProbeOutcome::<String>::Pending)
                }
            },
        )
        .await
        .unwrap();
        assert!(matches!(res, WebViewProbeOutcome::Pending));
        assert_eq!(probe_calls.load(Ordering::SeqCst), 0);

        // 3. Landed on /account with only 1 of 2 required cookies -> skipped.
        let res = probe_webview_candidate(
            &Url::parse("https://www.gradescope.com/account").unwrap(),
            &config,
            &jar_partial,
            &mut failed_fingerprints,
            |_origin, _cookies| {
                let calls = Arc::clone(&probe_calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(WebViewProbeOutcome::<String>::Pending)
                }
            },
        )
        .await
        .unwrap();
        assert!(matches!(res, WebViewProbeOutcome::Pending));
        assert_eq!(probe_calls.load(Ordering::SeqCst), 0);

        // 4. Both cookies present, but probe returns Pending -> probed ONCE, cached on repeat.
        let jar_unauth = vec![
            mk_cookie(
                "_gradescope_session",
                "pre_auth",
                Some("www.gradescope.com"),
                Some("/"),
                true,
            ),
            mk_cookie(
                "signed_token",
                "stale_tok",
                Some(".gradescope.com"),
                Some("/"),
                true,
            ),
            mk_cookie(
                "TGC",
                "idp_secret",
                Some("sso.northstate.edu"),
                Some("/"),
                true,
            ),
        ];
        for _ in 0..3 {
            let res = probe_webview_candidate(
                &Url::parse("https://www.gradescope.com/account").unwrap(),
                &config,
                &jar_unauth,
                &mut failed_fingerprints,
                |_origin, cookies| {
                    let calls = Arc::clone(&probe_calls);
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        // Verify IdP cookie was stripped before reaching probe!
                        assert!(cookies.iter().all(|c| c.name != "TGC"));
                        Ok(WebViewProbeOutcome::<String>::Pending)
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(res, WebViewProbeOutcome::Pending));
        }
        assert_eq!(probe_calls.load(Ordering::SeqCst), 1);

        // 5. Fresh authenticated cookies arrive -> probed again and returns Verified!
        let jar_auth = vec![
            mk_cookie(
                "_gradescope_session",
                "valid_session",
                Some("www.gradescope.com"),
                Some("/"),
                true,
            ),
            mk_cookie(
                "signed_token",
                "valid_signed_token",
                Some(".gradescope.com"),
                Some("/"),
                true,
            ),
        ];
        let res = probe_webview_candidate(
            &Url::parse("https://www.gradescope.com/account").unwrap(),
            &config,
            &jar_auth,
            &mut failed_fingerprints,
            |origin, cookies| {
                let calls = Arc::clone(&probe_calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(
                        normalized_origin_string(&origin),
                        "https://www.gradescope.com"
                    );
                    assert_eq!(cookies.len(), 2);
                    Ok(WebViewProbeOutcome::Verified(
                        "student@northstate.edu".to_string(),
                    ))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(probe_calls.load(Ordering::SeqCst), 2);
        match res {
            WebViewProbeOutcome::Verified(email) => assert_eq!(email, "student@northstate.edu"),
            other => panic!("expected Verified, got {other:?}"),
        }
    }

    #[test]
    fn popup_url_policy_rejects_non_localhost_http_and_non_web_schemes() {
        assert!(is_allowed_popup_url(
            &Url::parse("https://sso.northstate.edu/cas/login").unwrap(),
            false
        ));
        assert!(is_allowed_popup_url(
            &Url::parse("about:blank").unwrap(),
            false
        ));
        assert!(!is_allowed_popup_url(
            &Url::parse("http://127.0.0.1:4567/login").unwrap(),
            false
        ));
        assert!(is_allowed_popup_url(
            &Url::parse("http://127.0.0.1:4567/login").unwrap(),
            true
        ));
        assert!(is_allowed_popup_url(
            &Url::parse("http://localhost:8080/login").unwrap(),
            true
        ));
        // Non-localhost HTTP must be rejected even when allow_localhost_http is enabled.
        assert!(!is_allowed_popup_url(
            &Url::parse("http://evil.example.com/phish").unwrap(),
            true
        ));
        assert!(!is_allowed_popup_url(
            &Url::parse("file:///etc/passwd").unwrap(),
            true
        ));
        assert!(!is_allowed_popup_url(
            &Url::parse("javascript:alert(1)").unwrap(),
            true
        ));
        assert!(!is_allowed_login_navigation_url(
            &Url::parse("locker-asset://localhost/.locker/locker.db").unwrap(),
            true
        ));
        assert!(!is_allowed_login_navigation_url(
            &Url::parse("http://locker-asset.localhost/.locker/locker.db").unwrap(),
            true
        ));
        assert!(!is_allowed_login_navigation_url(
            &Url::parse("tauri://localhost/index.html").unwrap(),
            true
        ));
    }

    #[test]
    fn verify_cookie_query_url_preserves_verify_path_and_origin_boundary() {
        let origin = Url::parse("https://www.gradescope.com").unwrap();
        assert_eq!(
            verify_cookie_query_url(&origin, "/account").as_str(),
            "https://www.gradescope.com/account"
        );
        assert_eq!(
            verify_cookie_query_url(&origin, "api/v1/users/self").as_str(),
            "https://www.gradescope.com/api/v1/users/self"
        );
        assert_eq!(
            verify_cookie_query_url(&origin, "/").as_str(),
            "https://www.gradescope.com/"
        );
        // Protocol-relative path must never redirect cookie lookup cross-origin.
        assert_eq!(
            verify_cookie_query_url(&origin, "//evil.example.com/steal").as_str(),
            "https://www.gradescope.com/"
        );
    }
}
