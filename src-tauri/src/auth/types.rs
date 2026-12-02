use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::canvas::models::CanvasUser;
use crate::error::{LockerError, LockerResult};
use crate::models::{AuthMethod, AuthStatus, InstitutionInfo, SessionState};

/// OS Keychain service identifier for Locker credentials.
pub const KEYRING_SERVICE: &str = "io.github.dedding5351.locker";

/// Platform key for Gemini Notebook user Google OAuth tokens in `CredentialStore`.
pub const GEMINI_NOTEBOOK_PLATFORM: &str = "gemini_notebook";

/// Platform key for custom BYO Google Desktop OAuth client credentials in `CredentialStore`.
pub const GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM: &str = "gemini_notebook_oauth_client";

/// Account ID key for the custom BYO Google Desktop OAuth client config.
pub const GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID: &str = "default";

/// Default Gemini Notebook API base URL returned by `StoredCredential::base_url()`.
pub const GEMINI_NOTEBOOK_API_BASE_URL: &str = "https://notebook.googleapis.com";

/// Deterministic keychain entry key for a Canvas institution.
pub fn institution_keyring_key(institution_id: &str) -> String {
    format!("institution:{institution_id}")
}

/// Deterministic keychain entry key for a non-Canvas external platform account
/// (e.g. `"platform:gradescope:<account_id>"`).
pub fn platform_keyring_key(platform: &str, account_id: &str) -> String {
    let normalized_platform = platform.trim().to_ascii_lowercase();
    format!("platform:{normalized_platform}:{account_id}")
}

/// Derives a deterministic 32-character lowercase SHA-256 hex account identifier for an
/// external platform account from `(platform, base_url, external_user_id)`.
pub fn external_account_id(platform: &str, base_url: &str, external_user_id: &str) -> String {
    let canonical_platform = platform.trim().to_ascii_lowercase();
    let canonical_url = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    let canonical_user = external_user_id.trim();
    let digest = Sha256::digest(
        format!("{canonical_platform}\n{canonical_url}\n{canonical_user}").as_bytes(),
    );
    let full_hex = hex::encode(digest);
    full_hex[..32].to_string()
}

/// Serializable representation of a Canvas-origin session cookie captured via SSO WebView.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub secure: bool,
    pub http_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl fmt::Debug for StoredCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredCookie")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .field("secure", &self.secure)
            .field("http_only", &self.http_only)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Stored authentication material kept exclusively in the OS Keychain (or test in-memory store).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoredCredential {
    SessionCookies {
        base_url: String,
        cookies: Vec<StoredCookie>,
    },
    PersonalAccessToken {
        base_url: String,
        token: String,
    },
    #[serde(rename = "google_oauth")]
    GoogleOAuth {
        access_token: String,
        refresh_token: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        expires_at: Option<String>, // RFC 3339 UTC timestamp
        scopes: Vec<String>,
        email: String,
    },
    #[serde(rename = "google_oauth_client_config")]
    GoogleOAuthClientConfig {
        client_id: String,
        client_secret: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        quota_project_id: Option<String>,
    },
}

impl fmt::Debug for StoredCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionCookies { base_url, cookies } => f
                .debug_struct("SessionCookies")
                .field("base_url", base_url)
                .field("cookie_count", &cookies.len())
                .finish(),
            Self::PersonalAccessToken { base_url, .. } => f
                .debug_struct("PersonalAccessToken")
                .field("base_url", base_url)
                .field("token", &"<redacted>")
                .finish(),
            Self::GoogleOAuth {
                expires_at,
                scopes,
                email,
                ..
            } => f
                .debug_struct("GoogleOAuth")
                .field("access_token", &"<redacted>")
                .field("refresh_token", &"<redacted>")
                .field("expires_at", expires_at)
                .field("scopes", scopes)
                .field("email", email)
                .finish(),
            Self::GoogleOAuthClientConfig {
                client_id,
                quota_project_id,
                ..
            } => f
                .debug_struct("GoogleOAuthClientConfig")
                .field("client_id", client_id)
                .field("client_secret", &"<redacted>")
                .field("quota_project_id", quota_project_id)
                .finish(),
        }
    }
}

impl StoredCredential {
    pub fn base_url(&self) -> &str {
        match self {
            Self::SessionCookies { base_url, .. } | Self::PersonalAccessToken { base_url, .. } => {
                base_url
            }
            Self::GoogleOAuth { .. } | Self::GoogleOAuthClientConfig { .. } => {
                GEMINI_NOTEBOOK_API_BASE_URL
            }
        }
    }

    pub fn auth_method(&self) -> AuthMethod {
        match self {
            Self::SessionCookies { .. } => AuthMethod::SsoCookie,
            Self::PersonalAccessToken { .. }
            | Self::GoogleOAuth { .. }
            | Self::GoogleOAuthClientConfig { .. } => AuthMethod::Pat,
        }
    }

    /// Returns `true` if this credential stores personal Google OAuth tokens.
    pub fn is_google_oauth(&self) -> bool {
        matches!(self, Self::GoogleOAuth { .. })
    }

    /// Returns `true` if this credential stores custom BYO Google OAuth client configuration.
    pub fn is_google_oauth_client_config(&self) -> bool {
        matches!(self, Self::GoogleOAuthClientConfig { .. })
    }

    /// Formats cookies as an HTTP `Cookie` header value when using SSO session cookies.
    pub fn cookie_header_value(&self) -> Option<String> {
        match self {
            Self::SessionCookies { cookies, .. } if !cookies.is_empty() => Some(
                cookies
                    .iter()
                    .map(|c| format!("{}={}", c.name, c.value))
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            _ => None,
        }
    }

    /// Returns the bearer token when using Personal Access Token or Google OAuth authentication.
    pub fn bearer_token(&self) -> Option<&str> {
        match self {
            Self::PersonalAccessToken { token, .. } => Some(token.as_str()),
            Self::GoogleOAuth { access_token, .. } => Some(access_token.as_str()),
            Self::SessionCookies { .. } | Self::GoogleOAuthClientConfig { .. } => None,
        }
    }
}

/// Object-safe credential storage boundary shared between `auth`, `sync`, and `connectors`.
/// Production uses OS Keychain + AEAD-encrypted `credentials.enc`; tests inject an in-memory store.
pub trait CredentialStore: Send + Sync {
    fn save(&self, institution_id: &str, credential: &StoredCredential) -> LockerResult<()>;
    fn load(&self, institution_id: &str) -> LockerResult<Option<StoredCredential>>;
    fn delete(&self, institution_id: &str) -> LockerResult<()>;

    /// Saves a credential for an external platform account under `platform_keyring_key`
    /// (e.g. `"platform:gradescope:<account_id>"`) without the Canvas `institution:` prefix.
    fn save_platform(
        &self,
        platform: &str,
        account_id: &str,
        credential: &StoredCredential,
    ) -> LockerResult<()> {
        self.save(&platform_keyring_key(platform, account_id), credential)
    }

    /// Loads a stored credential for an external platform account.
    fn load_platform(
        &self,
        platform: &str,
        account_id: &str,
    ) -> LockerResult<Option<StoredCredential>> {
        self.load(&platform_keyring_key(platform, account_id))
    }

    /// Deletes a stored credential for an external platform account (idempotent).
    fn delete_platform(&self, platform: &str, account_id: &str) -> LockerResult<()> {
        self.delete(&platform_keyring_key(platform, account_id))
    }
}

/// Result returned once either SSO cookie capture or PAT verification succeeds against
/// Canvas `/api/v1/users/self` and the credential has been persisted to `CredentialStore`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedAuthResult {
    pub institution_id: String,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: AuthMethod,
    pub user: CanvasUser,
}

impl VerifiedAuthResult {
    /// Converts a verified auth result into the canonical `InstitutionInfo` DTO.
    pub fn to_institution_info(&self, now_iso: String) -> InstitutionInfo {
        InstitutionInfo {
            id: self.institution_id.clone(),
            base_url: self.base_url.clone(),
            display_name: self.display_name.clone(),
            auth_method: self.auth_method,
            canvas_user_id: Some(self.user.id),
            user_name: if self.user.name.is_empty() {
                self.user.short_name.clone()
            } else {
                Some(self.user.name.clone())
            },
            user_email: self.user.best_email().map(ToOwned::to_owned),
            user_avatar_url: self.user.avatar_url.clone(),
            last_verified_at: Some(now_iso.clone()),
            created_at: now_iso,
        }
    }

    /// Converts a verified auth result into a connected `AuthStatus` payload.
    pub fn to_auth_status(&self, now_iso: String) -> AuthStatus {
        AuthStatus {
            authenticated: true,
            session_state: SessionState::Connected,
            institution: Some(self.to_institution_info(now_iso)),
        }
    }
}

/// Normalizes a user-provided Canvas institution URL down to its origin (`https://<host>` or
/// `http://127.0.0.1:<port>` / `http://localhost:<port>` when `allow_localhost_http` is true).
///
/// Accepts inputs such as:
/// - `canvas.school.edu`
/// - `https://school.instructure.com/`
/// - `school.instructure.com/courses/123`
///
/// Rejects non-HTTP(S) schemes, embedded credentials (`user:pass@host`), non-localhost `http://`,
/// and malformed/empty hosts.
pub fn normalize_institution_url(raw: &str, allow_localhost_http: bool) -> LockerResult<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LockerError::invalid_input(
            "Canvas institution URL cannot be empty",
        ));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(LockerError::invalid_input(
            "Canvas institution URL must not contain whitespace",
        ));
    }

    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        // Reject explicit non-HTTP(S) schemes without `://` such as `mailto:a@b`,
        // `javascript:alert(1)`, `file:/etc/passwd`, or `data:text/html,...`, while still
        // allowing `host:port` forms such as `localhost:8080` or `canvas.edu:8443/courses`.
        if has_non_authority_scheme(trimmed) {
            return Err(LockerError::invalid_input(
                "Canvas institution URL must use https://",
            ));
        }
        format!("https://{trimmed}")
    };

    let parsed = Url::parse(&candidate).map_err(|err| {
        LockerError::invalid_input("Invalid Canvas institution URL").with_details(err.to_string())
    })?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LockerError::invalid_input(
            "Canvas institution URL must not contain embedded credentials",
        ));
    }

    let host = parsed.host().ok_or_else(|| {
        LockerError::invalid_input("Canvas institution URL is missing a valid hostname")
    })?;

    let is_localhost = is_localhost_host(&host);
    match parsed.scheme() {
        "https" => {}
        "http" if allow_localhost_http && is_localhost => {}
        "http" => {
            return Err(LockerError::invalid_input(
                "Canvas institution URL must use HTTPS (HTTP is only allowed for localhost testing)",
            ));
        }
        other => {
            return Err(LockerError::invalid_input(format!(
                "Unsupported URL scheme '{other}': Canvas institution URL must use https://"
            )));
        }
    }

    if let Host::Domain(domain) = &host {
        if domain.is_empty()
            || domain.starts_with('.')
            || domain.ends_with('.')
            || domain.contains("..")
            || (!is_localhost && !domain.contains('.'))
        {
            return Err(LockerError::invalid_input(format!(
                "Invalid Canvas institution hostname '{domain}'"
            )));
        }
    }

    let origin = parsed.origin().ascii_serialization();
    Url::parse(&origin).map_err(|err| {
        LockerError::invalid_input("Failed to normalize Canvas institution origin")
            .with_details(err.to_string())
    })
}

/// Returns the canonical origin string without a trailing slash (e.g. `https://canvas.school.edu`
/// or `http://127.0.0.1:45678`).
pub fn normalized_origin_string(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// Derives a deterministic 32-character lowercase SHA-256 hex identifier from a normalized
/// institution origin string.
pub fn institution_id_for_url(normalized_origin: &str) -> String {
    let canonical = normalized_origin
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let digest = Sha256::digest(canonical.as_bytes());
    let full_hex = hex::encode(digest);
    full_hex[..32].to_string()
}

/// Derives a deterministic 32-character lowercase SHA-256 hex account identifier for a
/// specific `(normalized_origin, canvas_user_id)` pair when multiple users share the same
/// Canvas institution URL.
pub fn account_id_for_url_and_user(normalized_origin: &str, canvas_user_id: i64) -> String {
    let canonical = normalized_origin
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let digest = Sha256::digest(format!("{canonical}\nuser:{canvas_user_id}").as_bytes());
    let full_hex = hex::encode(digest);
    full_hex[..32].to_string()
}

/// Derives a clean human-readable display name from a normalized Canvas origin URL.
pub fn display_name_for_url(url: &Url) -> String {
    let host = url.host_str().unwrap_or("Canvas");
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// Returns true if the URL host refers to local loopback (`localhost`, `127.0.0.1`, or `::1`).
pub fn is_localhost_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

fn has_non_authority_scheme(raw: &str) -> bool {
    // Bracketed IPv6 literal like `[::1]:8080/path` is a host, never a scheme.
    if raw.starts_with('[') {
        return false;
    }

    let authority_end = raw.find(['/', '?', '#']).unwrap_or(raw.len());
    let prefix = &raw[..authority_end];
    let Some(colon_idx) = prefix.find(':') else {
        return false;
    };

    let before_colon = &prefix[..colon_idx];
    let after_colon = &prefix[colon_idx + 1..];

    // If `after_colon` is a valid numeric port (e.g. `localhost:8080` or `canvas.edu:8443`),
    // treat `before_colon` as a hostname rather than a URI scheme.
    if !after_colon.is_empty() && after_colon.parse::<u16>().is_ok() {
        return false;
    }

    // RFC 3986 scheme syntax: ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )
    let mut chars = before_colon.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {
            chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_standard_canvas_urls() {
        let u1 = normalize_institution_url("canvas.school.edu", false).unwrap();
        assert_eq!(normalized_origin_string(&u1), "https://canvas.school.edu");

        let u2 = normalize_institution_url("  https://School.Instructure.COM/  ", false).unwrap();
        assert_eq!(
            normalized_origin_string(&u2),
            "https://school.instructure.com"
        );

        let u3 = normalize_institution_url(
            "school.instructure.com/courses/123/pages/week-1?foo=bar#sec",
            false,
        )
        .unwrap();
        assert_eq!(
            normalized_origin_string(&u3),
            "https://school.instructure.com"
        );

        let u4 = normalize_institution_url("https://canvas.school.edu:443/courses", false).unwrap();
        assert_eq!(normalized_origin_string(&u4), "https://canvas.school.edu");

        let u5 =
            normalize_institution_url("https://canvas.school.edu:8443/courses", false).unwrap();
        assert_eq!(
            normalized_origin_string(&u5),
            "https://canvas.school.edu:8443"
        );
    }

    #[test]
    fn localhost_http_respects_flag() {
        assert!(normalize_institution_url("http://127.0.0.1:4567", false).is_err());
        assert!(normalize_institution_url("http://localhost:8080", false).is_err());

        let local_ip = normalize_institution_url("http://127.0.0.1:4567/api/v1", true).unwrap();
        assert_eq!(normalized_origin_string(&local_ip), "http://127.0.0.1:4567");

        let local_host = normalize_institution_url("http://localhost:8080/courses", true).unwrap();
        assert_eq!(
            normalized_origin_string(&local_host),
            "http://localhost:8080"
        );

        // Non-localhost HTTP must still be rejected even when allow_localhost_http = true.
        assert!(normalize_institution_url("http://canvas.school.edu", true).is_err());
    }

    #[test]
    fn rejects_invalid_schemes_credentials_and_bad_hosts() {
        for bad in [
            "",
            "   ",
            "ftp://canvas.school.edu",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:student@school.edu",
            "data:text/html,<h1>hi</h1>",
            "https://user:pass@canvas.school.edu",
            "https://user@canvas.school.edu",
            "canvas school.edu",
            "myschool",
            "https://.school.edu",
        ] {
            let err = normalize_institution_url(bad, true)
                .expect_err(&format!("expected '{bad}' to be rejected"));
            assert_eq!(err.code(), crate::error::LockerErrorCode::InvalidInput);
        }
    }

    #[test]
    fn institution_id_is_deterministic_and_hex() {
        let id1 = institution_id_for_url("https://canvas.school.edu");
        let id2 = institution_id_for_url("HTTPS://CANVAS.SCHOOL.EDU/");
        let id3 = institution_id_for_url("https://other.school.edu");

        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
        assert_eq!(id1.len(), 32);
        assert!(id1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn platform_keyring_key_and_external_account_id_are_deterministic() {
        assert_eq!(
            platform_keyring_key("gradescope", "acct_123"),
            "platform:gradescope:acct_123"
        );
        assert_eq!(
            platform_keyring_key("  GitHub ", "acct_456"),
            "platform:github:acct_456"
        );
        assert_eq!(
            platform_keyring_key("ed_discussion", "acct_789"),
            "platform:ed_discussion:acct_789"
        );

        let a = external_account_id("gradescope", "https://www.gradescope.com", "user-42");
        let b = external_account_id("GRADESCOPE", "  HTTPS://WWW.GRADESCOPE.COM/  ", " user-42 ");
        let c = external_account_id("gradescope", "https://www.gradescope.com", "user-99");
        let d = external_account_id("github", "https://www.gradescope.com", "user-42");
        let e = external_account_id("github", "https://github.northstate.edu", "user-42");

        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_ne!(d, e);
        assert_eq!(a.len(), 32);
        assert!(a
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
    }

    #[test]
    fn google_oauth_credentials_redact_secrets_and_roundtrip_serde() {
        let oauth = StoredCredential::GoogleOAuth {
            access_token: "ya29.super-secret-access-token".into(),
            refresh_token: "1//super-secret-refresh-token".into(),
            expires_at: Some("2026-12-01T23:59:59Z".into()),
            scopes: vec![
                "https://www.googleapis.com/auth/notebook".into(),
                "openid".into(),
                "email".into(),
            ],
            email: "student@gmail.com".into(),
        };

        let oauth_debug = format!("{oauth:?}");
        assert!(!oauth_debug.contains("ya29.super-secret-access-token"));
        assert!(!oauth_debug.contains("1//super-secret-refresh-token"));
        assert!(oauth_debug.contains("<redacted>"));
        assert!(oauth_debug.contains("student@gmail.com"));
        assert_eq!(oauth.base_url(), GEMINI_NOTEBOOK_API_BASE_URL);
        assert_eq!(oauth.bearer_token(), Some("ya29.super-secret-access-token"));
        assert!(oauth.is_google_oauth());
        assert!(!oauth.is_google_oauth_client_config());

        let oauth_json = serde_json::to_value(&oauth).unwrap();
        assert_eq!(oauth_json["kind"], "google_oauth");
        let oauth_decoded: StoredCredential = serde_json::from_value(oauth_json).unwrap();
        assert_eq!(oauth_decoded, oauth);

        let cfg = StoredCredential::GoogleOAuthClientConfig {
            client_id: "test-oauth-client-id-001".into(),
            client_secret: "test-secret-value-never-log-me".into(),
            quota_project_id: Some("custom-quota-proj-42".into()),
        };

        let cfg_debug = format!("{cfg:?}");
        assert!(!cfg_debug.contains("test-secret-value-never-log-me"));
        assert!(cfg_debug.contains("<redacted>"));
        assert!(cfg_debug.contains("test-oauth-client-id-001"));
        assert_eq!(cfg.base_url(), GEMINI_NOTEBOOK_API_BASE_URL);
        assert_eq!(cfg.bearer_token(), None);
        assert!(!cfg.is_google_oauth());
        assert!(cfg.is_google_oauth_client_config());

        let cfg_json = serde_json::to_value(&cfg).unwrap();
        assert_eq!(cfg_json["kind"], "google_oauth_client_config");
        let cfg_decoded: StoredCredential = serde_json::from_value(cfg_json).unwrap();
        assert_eq!(cfg_decoded, cfg);
    }
}
