use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::OsRng;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::auth::types::{
    GEMINI_NOTEBOOK_API_BASE_URL, GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
    GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM, GEMINI_NOTEBOOK_PLATFORM,
};
use crate::auth::{CredentialStore, StoredCredential};
use crate::db::{gemini_account_id_for_email, Database, GeminiAccountRecord};
use crate::error::{LockerError, LockerResult};
use crate::models::{CustomGoogleOAuthConfigInput, GeminiAuthStatus};

/// Default Google OAuth 2.0 authorization endpoint.
pub const DEFAULT_GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";

/// Default Google OAuth 2.0 token exchange / refresh endpoint.
pub const DEFAULT_GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// Default Google OpenID Connect userinfo endpoint.
pub const DEFAULT_GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";

/// Requested OAuth 2.0 scopes (verified Sensitive, no CASA audit required).
pub const GOOGLE_OAUTH_SCOPES: &str = "https://www.googleapis.com/auth/notebook openid email";

/// Refresh cached access tokens when fewer than 60 seconds remain before expiry.
pub const TOKEN_EXPIRY_SKEW_SECONDS: i64 = 60;

/// Default maximum wait for the user to finish sign-in in their system browser.
pub const DEFAULT_OAUTH_CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);

/// Error detail code when Google rejects a Workspace / `.edu` account on the preview API.
pub const ERR_CODE_WORKSPACE_NOT_SUPPORTED: &str = "WORKSPACE_ACCOUNT_NOT_SUPPORTED";

/// Error detail code when the user's personal Google account has never visited `notebook.google.com`.
pub const ERR_CODE_ACCOUNT_UNINITIALIZED: &str = "NOTEBOOK_ACCOUNT_UNINITIALIZED";

/// Error detail code when OAuth tokens are expired or revoked (`invalid_grant` / `401`).
pub const ERR_CODE_AUTH_EXPIRED: &str = "AUTH_EXPIRED";

const LOOPBACK_READ_TIMEOUT: Duration = Duration::from_secs(5);
const LOOPBACK_MAX_REQUEST_BYTES: usize = 16 * 1024;

/// Configurable OAuth + API endpoints so offline Axum tests can point every call at `127.0.0.1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleOAuthEndpoints {
    pub auth_url: String,
    pub token_url: String,
    pub userinfo_url: String,
    pub notebook_api_base_url: String,
}

impl Default for GoogleOAuthEndpoints {
    fn default() -> Self {
        Self {
            auth_url: DEFAULT_GOOGLE_AUTH_URL.to_string(),
            token_url: DEFAULT_GOOGLE_TOKEN_URL.to_string(),
            userinfo_url: DEFAULT_GOOGLE_USERINFO_URL.to_string(),
            notebook_api_base_url: GEMINI_NOTEBOOK_API_BASE_URL.to_string(),
        }
    }
}

impl GoogleOAuthEndpoints {
    /// Builds endpoints all pointed at an in-process Axum mock server origin (e.g. `http://127.0.0.1:12345`).
    pub fn for_mock_server(base_url: impl Into<String>) -> Self {
        let base = base_url.into().trim_end_matches('/').to_string();
        Self {
            auth_url: format!("{base}/o/oauth2/v2/auth"),
            token_url: format!("{base}/token"),
            userinfo_url: format!("{base}/v1/userinfo"),
            notebook_api_base_url: base,
        }
    }
}

/// Resolved Desktop OAuth client credentials (BYO custom config takes precedence over compile-time env).
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedGoogleOAuthClient {
    pub client_id: String,
    pub client_secret: String,
    pub quota_project_id: Option<String>,
    pub using_custom_client: bool,
}

impl fmt::Debug for ResolvedGoogleOAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedGoogleOAuthClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("quota_project_id", &self.quota_project_id)
            .field("using_custom_client", &self.using_custom_client)
            .finish()
    }
}

/// Fresh or cached OAuth access token ready for `Authorization: Bearer ...` headers.
#[derive(Clone, PartialEq, Eq)]
pub struct ValidAccessToken {
    pub account_id: String,
    pub email: String,
    pub access_token: String,
    /// Explicitly configured BYO quota project ID, or `None` (NEVER send `x-goog-user-project` when `None`).
    pub custom_quota_project_id: Option<String>,
}

impl fmt::Debug for ValidAccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidAccessToken")
            .field("account_id", &self.account_id)
            .field("email", &self.email)
            .field("access_token", &"<redacted>")
            .field("custom_quota_project_id", &self.custom_quota_project_id)
            .finish()
    }
}

/// PKCE (`S256`) state + verifier + challenge generated per sign-in attempt.
#[derive(Clone, PartialEq, Eq)]
pub struct PkceChallenge {
    pub state: String,
    pub code_verifier: String,
    pub code_challenge: String,
}

impl fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("state", &"<redacted>")
            .field("code_verifier", &"<redacted>")
            .field("code_challenge", &self.code_challenge)
            .finish()
    }
}

impl PkceChallenge {
    /// Generates fresh CSPRNG `state` (32 bytes -> 43 base64url chars) and
    /// `code_verifier` (64 bytes -> 86 base64url chars), plus its `S256` challenge.
    pub fn generate() -> Self {
        let mut state_bytes = [0u8; 32];
        let mut verifier_bytes = [0u8; 64];
        OsRng.fill_bytes(&mut state_bytes);
        OsRng.fill_bytes(&mut verifier_bytes);

        let state = base64url_encode_no_pad(&state_bytes);
        let code_verifier = base64url_encode_no_pad(&verifier_bytes);
        let code_challenge = Self::compute_s256_challenge(&code_verifier);

        Self {
            state,
            code_verifier,
            code_challenge,
        }
    }

    /// Computes RFC 7636 `S256` code challenge: `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))`.
    pub fn compute_s256_challenge(code_verifier: &str) -> String {
        let digest = Sha256::digest(code_verifier.as_bytes());
        base64url_encode_no_pad(&digest)
    }
}

/// RFC 4648 §5 URL-safe base64 encoding without trailing `=` padding.
pub fn base64url_encode_no_pad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut chunks = input.chunks_exact(3);

    for chunk in &mut chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }

    let rem = chunks.remainder();
    match rem.len() {
        1 => {
            let n = (rem[0] as u32) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        }
        2 => {
            let n = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        }
        _ => {}
    }

    out
}

/// Resolves Desktop OAuth client credentials using the `rclone` open-source pattern:
/// 1. User-supplied BYO credentials in `CredentialStore` (`GoogleOAuthClientConfig`), if set.
/// 2. Compile-time `option_env!("LOCKER_GOOGLE_OAUTH_CLIENT_ID")` + `option_env!("LOCKER_GOOGLE_OAUTH_CLIENT_SECRET")`.
/// 3. `None` when running an unconfigured source build (Local Pack still works 100%).
pub fn resolve_oauth_client(
    credential_store: &dyn CredentialStore,
) -> LockerResult<Option<ResolvedGoogleOAuthClient>> {
    if let Some(StoredCredential::GoogleOAuthClientConfig {
        client_id,
        client_secret,
        quota_project_id,
    }) = credential_store.load_platform(
        GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
        GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
    )? {
        let client_id = client_id.trim().to_string();
        let client_secret = client_secret.trim().to_string();
        if !client_id.is_empty() && !client_secret.is_empty() {
            return Ok(Some(ResolvedGoogleOAuthClient {
                client_id,
                client_secret,
                quota_project_id: normalize_optional_nonempty(quota_project_id),
                using_custom_client: true,
            }));
        }
    }

    let build_id = option_env!("LOCKER_GOOGLE_OAUTH_CLIENT_ID")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let build_secret = option_env!("LOCKER_GOOGLE_OAUTH_CLIENT_SECRET")
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let (Some(client_id), Some(client_secret)) = (build_id, build_secret) {
        return Ok(Some(ResolvedGoogleOAuthClient {
            client_id: client_id.to_string(),
            client_secret: client_secret.to_string(),
            quota_project_id: None,
            using_custom_client: false,
        }));
    }

    Ok(None)
}

/// Masks a custom OAuth client ID for safe display in Settings (never exposes the client secret).
pub fn mask_client_id_preview(client_id: &str) -> String {
    let trimmed = client_id.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 10 {
        let prefix: String = chars.iter().take(3).collect();
        return format!("{prefix}...");
    }
    let prefix: String = chars.iter().take(8).collect();
    let suffix: String = chars
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}...{suffix}")
}

/// Builds the Google Desktop OAuth 2.0 + PKCE (`S256`) authorization URL.
pub fn build_authorization_url(
    auth_url: &str,
    client_id: &str,
    redirect_uri: &str,
    pkce: &PkceChallenge,
) -> LockerResult<String> {
    let mut parsed = Url::parse(auth_url).map_err(|err| {
        LockerError::invalid_input("Invalid Google OAuth authorization URL")
            .with_details(err.to_string())
    })?;
    {
        let mut query = parsed.query_pairs_mut();
        query.append_pair("client_id", client_id);
        query.append_pair("redirect_uri", redirect_uri);
        query.append_pair("response_type", "code");
        query.append_pair("scope", GOOGLE_OAUTH_SCOPES);
        query.append_pair("state", &pkce.state);
        query.append_pair("code_challenge", &pkce.code_challenge);
        query.append_pair("code_challenge_method", "S256");
        query.append_pair("access_type", "offline");
        query.append_pair("prompt", "consent select_account");
    }
    Ok(parsed.into())
}

/// OAuth token endpoint JSON response.
#[derive(Clone, Deserialize)]
pub struct GoogleTokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
}

impl fmt::Debug for GoogleTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleTokenResponse")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_in", &self.expires_in)
            .field("scope", &self.scope)
            .field("token_type", &self.token_type)
            .finish()
    }
}

/// OpenID Connect `/v1/userinfo` response.
#[derive(Debug, Clone, Deserialize)]
pub struct GoogleUserInfo {
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub picture: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GoogleOAuthErrorResponse {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

/// Desktop OAuth 2.0 + PKCE (`S256`) loopback client for personal Google accounts.
#[derive(Clone)]
pub struct GoogleOAuthClient {
    http: reqwest::Client,
    endpoints: GoogleOAuthEndpoints,
    callback_timeout: Duration,
}

impl fmt::Debug for GoogleOAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleOAuthClient")
            .field("endpoints", &self.endpoints)
            .field("callback_timeout", &self.callback_timeout)
            .finish()
    }
}

impl GoogleOAuthClient {
    /// Creates a client pointed at Google's production OAuth & Notebook endpoints.
    pub fn new() -> LockerResult<Self> {
        Self::with_endpoints(GoogleOAuthEndpoints::default())
    }

    /// Creates a client with explicit endpoints (for offline Axum tests).
    pub fn with_endpoints(endpoints: GoogleOAuthEndpoints) -> LockerResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| {
                LockerError::internal("Failed to construct Google OAuth HTTP client")
                    .with_details(err.to_string())
            })?;
        Ok(Self {
            http,
            endpoints,
            callback_timeout: DEFAULT_OAUTH_CALLBACK_TIMEOUT,
        })
    }

    /// Overrides the loopback callback wait timeout (useful for fast timeout tests).
    pub fn with_callback_timeout(mut self, timeout: Duration) -> Self {
        self.callback_timeout = timeout;
        self
    }

    pub fn endpoints(&self) -> &GoogleOAuthEndpoints {
        &self.endpoints
    }

    /// Builds the current `GeminiAuthStatus` snapshot from SQLite and `CredentialStore`.
    pub fn get_auth_status(
        &self,
        db: &Database,
        credential_store: &dyn CredentialStore,
    ) -> LockerResult<GeminiAuthStatus> {
        let plan_tier = db.get_gemini_plan_tier()?;
        let resolved_client = resolve_oauth_client(credential_store)?;

        let active_account = db.get_active_gemini_account()?;
        let (connected, account_info) = match active_account {
            Some(acct) => {
                let has_token = matches!(
                    credential_store.load_platform(GEMINI_NOTEBOOK_PLATFORM, &acct.id)?,
                    Some(StoredCredential::GoogleOAuth { .. })
                );
                if has_token {
                    (true, Some(acct.to_account_info()))
                } else {
                    (false, None)
                }
            }
            None => (false, None),
        };

        let using_custom_oauth_client = resolved_client
            .as_ref()
            .is_some_and(|c| c.using_custom_client);
        let custom_client_id_preview = resolved_client
            .as_ref()
            .filter(|c| c.using_custom_client)
            .map(|c| mask_client_id_preview(&c.client_id));
        let custom_quota_project_id = resolved_client
            .as_ref()
            .and_then(|c| c.quota_project_id.clone());

        Ok(GeminiAuthStatus {
            connected,
            account: account_info,
            plan_tier,
            source_cap: plan_tier.source_cap(),
            oauth_configured: resolved_client.is_some(),
            using_custom_oauth_client,
            custom_client_id_preview,
            custom_quota_project_id,
        })
    }

    /// Saves BYO custom Google Desktop OAuth credentials in `CredentialStore`.
    pub fn save_custom_oauth_config(
        &self,
        db: &Database,
        credential_store: &dyn CredentialStore,
        input: &CustomGoogleOAuthConfigInput,
    ) -> LockerResult<GeminiAuthStatus> {
        const GOOGLE_CLIENT_ID_SUFFIX: &str = ".apps.googleusercontent.com";
        const MIN_CLIENT_SECRET_LEN: usize = 8;

        let client_id = input.client_id.trim().to_string();
        let client_secret = input.client_secret.trim().to_string();
        if client_id.is_empty() {
            return Err(LockerError::invalid_input(
                "Google OAuth Client ID cannot be empty",
            ));
        }
        if client_id.chars().any(char::is_whitespace) {
            return Err(LockerError::invalid_input(
                "Google OAuth Client ID cannot contain whitespace",
            ));
        }
        if !client_id
            .to_ascii_lowercase()
            .ends_with(GOOGLE_CLIENT_ID_SUFFIX)
            || client_id.len() <= GOOGLE_CLIENT_ID_SUFFIX.len()
        {
            return Err(LockerError::invalid_input(format!(
                "Google OAuth Client ID must end with `{GOOGLE_CLIENT_ID_SUFFIX}`"
            )));
        }
        if client_secret.is_empty() {
            return Err(LockerError::invalid_input(
                "Google OAuth Client Secret cannot be empty",
            ));
        }
        if client_secret.chars().any(char::is_whitespace) {
            return Err(LockerError::invalid_input(
                "Google OAuth Client Secret cannot contain whitespace",
            ));
        }
        if client_secret.chars().count() < MIN_CLIENT_SECRET_LEN {
            return Err(LockerError::invalid_input(format!(
                "Google OAuth Client Secret must be at least {MIN_CLIENT_SECRET_LEN} characters"
            )));
        }
        let quota_project_id = normalize_optional_nonempty(input.quota_project_id.clone());

        credential_store.save_platform(
            GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
            GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
            &StoredCredential::GoogleOAuthClientConfig {
                client_id,
                client_secret,
                quota_project_id,
            },
        )?;

        self.get_auth_status(db, credential_store)
    }

    /// Removes any user-supplied BYO Google OAuth client configuration from `CredentialStore`.
    pub fn clear_custom_oauth_config(
        &self,
        db: &Database,
        credential_store: &dyn CredentialStore,
    ) -> LockerResult<GeminiAuthStatus> {
        credential_store.delete_platform(
            GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
            GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
        )?;
        self.get_auth_status(db, credential_store)
    }

    /// Disconnects the currently active personal Google account, deleting stored OAuth tokens
    /// while preserving local notebook history in SQLite.
    pub fn disconnect_google_account(
        &self,
        db: &Database,
        credential_store: &dyn CredentialStore,
    ) -> LockerResult<()> {
        if let Some(acct) = db.get_active_gemini_account()? {
            credential_store.delete_platform(GEMINI_NOTEBOOK_PLATFORM, &acct.id)?;
            db.mark_gemini_account_disconnected(&acct.id)?;
        }
        Ok(())
    }

    /// Executes the full Desktop OAuth 2.0 + PKCE (`S256`) loopback flow:
    /// 1. Resolves Desktop OAuth client credentials (BYO override or compile-time env).
    /// 2. Binds `127.0.0.1:0` and launches the system browser via `open_browser`.
    /// 3. Awaits the single callback, verifies `state`, and exchanges the code + PKCE verifier.
    /// 4. Fetches OpenID userinfo (`email`, `name`, `picture`).
    /// 5. Probes `GET /v1/notebooks?pageSize=1` (omitting `x-goog-user-project` unless custom quota project is set)
    ///    to reject Workspace `.edu` accounts (`403 WORKSPACE_ACCOUNT_NOT_SUPPORTED`) and guide uninitialized
    ///    accounts (`404 NOTEBOOK_ACCOUNT_UNINITIALIZED`).
    pub async fn connect_google_account<F>(
        &self,
        db: &Database,
        credential_store: &dyn CredentialStore,
        cancel_token: CancellationToken,
        open_browser: F,
    ) -> LockerResult<GeminiAuthStatus>
    where
        F: FnOnce(&str) -> LockerResult<()>,
    {
        let client_cfg = resolve_oauth_client(credential_store)?.ok_or_else(|| {
            LockerError::invalid_input(
                "Google OAuth credentials are not configured in this build. Add custom credentials in Settings or use Save Pack to Folder.",
            )
        })?;

        let pkce = PkceChallenge::generate();
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|err| {
            LockerError::internal("Failed to bind local OAuth loopback listener")
                .with_details(err.to_string())
        })?;
        let port = listener
            .local_addr()
            .map_err(|err| {
                LockerError::internal("Failed to inspect OAuth loopback port")
                    .with_details(err.to_string())
            })?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}");
        let auth_url = build_authorization_url(
            &self.endpoints.auth_url,
            &client_cfg.client_id,
            &redirect_uri,
            &pkce,
        )?;

        open_browser(&auth_url)?;

        let code =
            await_loopback_callback(listener, &pkce.state, self.callback_timeout, cancel_token)
                .await?;

        let token_resp = self
            .exchange_authorization_code(&client_cfg, &code, &pkce.code_verifier, &redirect_uri)
            .await?;

        let userinfo = self.fetch_userinfo(&token_resp.access_token).await?;
        let normalized_email = userinfo.email.trim().to_ascii_lowercase();
        if normalized_email.is_empty() {
            return Err(LockerError::auth_required(
                "Google did not return an email address for this account",
            ));
        }

        let probe_outcome = self
            .probe_notebook_api(
                &token_resp.access_token,
                client_cfg.quota_project_id.as_deref(),
            )
            .await?;

        let account_id = gemini_account_id_for_email(&normalized_email);
        let now = Utc::now();
        let now_rfc3339 = now.to_rfc3339();
        let expires_at = token_resp
            .expires_in
            .map(|secs| (now + chrono::Duration::seconds(secs)).to_rfc3339());
        let scopes = parse_scopes(token_resp.scope.as_deref());

        let existing_refresh =
            match credential_store.load_platform(GEMINI_NOTEBOOK_PLATFORM, &account_id)? {
                Some(StoredCredential::GoogleOAuth { refresh_token, .. })
                    if !refresh_token.is_empty() =>
                {
                    Some(refresh_token)
                }
                _ => None,
            };
        let refresh_token = token_resp
            .refresh_token
            .filter(|s| !s.trim().is_empty())
            .or(existing_refresh)
            .unwrap_or_default();

        let credential = StoredCredential::GoogleOAuth {
            access_token: token_resp.access_token,
            refresh_token,
            expires_at,
            scopes,
            email: normalized_email.clone(),
        };

        let plan_tier = db.get_gemini_plan_tier()?;
        let account_record = GeminiAccountRecord {
            id: account_id.clone(),
            email: normalized_email,
            display_name: normalize_optional_nonempty(userinfo.name),
            avatar_url: normalize_optional_nonempty(userinfo.picture),
            plan_tier,
            is_disconnected: false,
            session_expired: false,
            last_verified_at: match probe_outcome {
                ProbeOutcome::Verified => Some(now_rfc3339.clone()),
                ProbeOutcome::AccountUninitialized => None,
            },
            created_at: now_rfc3339,
        };

        credential_store.save_platform(GEMINI_NOTEBOOK_PLATFORM, &account_id, &credential)?;
        db.upsert_gemini_account(&account_record)?;

        match probe_outcome {
            ProbeOutcome::Verified => self.get_auth_status(db, credential_store),
            ProbeOutcome::AccountUninitialized => Err(LockerError::auth_required(
                "Your Google account is signed in, but Gemini Notebook has not been opened yet. Visit https://notebook.google.com once in your browser, then retry.",
            )
            .with_details(ERR_CODE_ACCOUNT_UNINITIALIZED)),
        }
    }

    /// Exchanges an authorization code + PKCE `code_verifier` for access & refresh tokens.
    pub async fn exchange_authorization_code(
        &self,
        client: &ResolvedGoogleOAuthClient,
        code: &str,
        code_verifier: &str,
        redirect_uri: &str,
    ) -> LockerResult<GoogleTokenResponse> {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", code_verifier),
            ("redirect_uri", redirect_uri),
            ("client_id", client.client_id.as_str()),
            ("client_secret", client.client_secret.as_str()),
        ];

        let response = self
            .http
            .post(&self.endpoints.token_url)
            .form(&form)
            .send()
            .await
            .map_err(|err| {
                LockerError::network("Failed to contact Google OAuth token endpoint")
                    .with_details(err.to_string())
            })?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let parsed_err = serde_json::from_str::<GoogleOAuthErrorResponse>(&body).ok();
            let detail = parsed_err
                .as_ref()
                .and_then(|e| e.error.as_deref())
                .unwrap_or("token_exchange_failed");
            let desc = parsed_err
                .as_ref()
                .and_then(|e| e.error_description.as_deref())
                .unwrap_or("Google rejected the authorization code exchange");
            return Err(
                LockerError::auth_required(format!("Google sign-in failed: {desc}"))
                    .with_details(format!("HTTP {}: {detail}", status.as_u16())),
            );
        }

        serde_json::from_str::<GoogleTokenResponse>(&body).map_err(|err| {
            LockerError::internal("Failed to parse Google OAuth token response")
                .with_details(err.to_string())
        })
    }

    /// Fetches the signed-in Google user's `email`, `name`, and `picture` via OpenID Connect userinfo.
    pub async fn fetch_userinfo(&self, access_token: &str) -> LockerResult<GoogleUserInfo> {
        let response = self
            .http
            .get(&self.endpoints.userinfo_url)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|err| {
                LockerError::network("Failed to fetch Google account profile")
                    .with_details(err.to_string())
            })?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(
                LockerError::auth_required("Failed to verify Google account profile")
                    .with_details(format!("HTTP {}", status.as_u16())),
            );
        }

        serde_json::from_str::<GoogleUserInfo>(&body).map_err(|err| {
            LockerError::internal("Failed to parse Google userinfo response")
                .with_details(err.to_string())
        })
    }

    /// Returns a valid Bearer access token for the active personal Google account, transparently
    /// refreshing via `refresh_token` if expired, within the 60-second skew buffer, or when
    /// `force_refresh` is `true` (e.g. after an HTTP 401 response).
    pub async fn get_valid_access_token(
        &self,
        db: &Database,
        credential_store: &dyn CredentialStore,
        force_refresh: bool,
    ) -> LockerResult<ValidAccessToken> {
        let account = db.get_active_gemini_account()?.ok_or_else(|| {
            LockerError::auth_required(
                "Sign in with a personal @gmail.com account to export to Gemini Notebook",
            )
        })?;

        let Some(StoredCredential::GoogleOAuth {
            access_token,
            refresh_token,
            expires_at,
            scopes,
            email,
        }) = credential_store.load_platform(GEMINI_NOTEBOOK_PLATFORM, &account.id)?
        else {
            return Err(LockerError::auth_required(
                "Google OAuth session was not found. Please sign in again.",
            )
            .with_details(ERR_CODE_AUTH_EXPIRED));
        };

        let resolved_client = resolve_oauth_client(credential_store)?;
        let custom_quota_project_id = resolved_client
            .as_ref()
            .and_then(|c| c.quota_project_id.clone());

        if !force_refresh && !access_token.is_empty() && token_is_fresh(expires_at.as_deref()) {
            return Ok(ValidAccessToken {
                account_id: account.id,
                email,
                access_token,
                custom_quota_project_id,
            });
        }

        if refresh_token.trim().is_empty() {
            let _ = db.mark_gemini_account_session_expired(&account.id, true);
            return Err(LockerError::auth_required(
                "Your Google session has expired and cannot be refreshed automatically. Please reconnect your @gmail.com account.",
            )
            .with_details(ERR_CODE_AUTH_EXPIRED));
        }

        let client_cfg = resolved_client.ok_or_else(|| {
            LockerError::auth_required(
                "Google OAuth client credentials are missing; cannot refresh access token",
            )
            .with_details(ERR_CODE_AUTH_EXPIRED)
        })?;

        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", client_cfg.client_id.as_str()),
            ("client_secret", client_cfg.client_secret.as_str()),
        ];

        let response = self
            .http
            .post(&self.endpoints.token_url)
            .form(&form)
            .send()
            .await
            .map_err(|err| {
                LockerError::network(
                    "Failed to contact Google OAuth token endpoint to refresh session",
                )
                .with_details(err.to_string())
            })?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let parsed_err = serde_json::from_str::<GoogleOAuthErrorResponse>(&body).ok();
            let err_code = parsed_err
                .as_ref()
                .and_then(|e| e.error.as_deref())
                .unwrap_or("");
            if err_code.eq_ignore_ascii_case("invalid_grant")
                || status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::BAD_REQUEST
            {
                let _ = db.mark_gemini_account_session_expired(&account.id, true);
                return Err(LockerError::auth_required(
                    "Your Google session expired or was revoked. Please reconnect your @gmail.com account in Settings.",
                )
                .with_details(ERR_CODE_AUTH_EXPIRED));
            }

            return Err(LockerError::network(format!(
                "Google token refresh failed with HTTP {}",
                status.as_u16()
            )));
        }

        let refreshed: GoogleTokenResponse = serde_json::from_str(&body).map_err(|err| {
            LockerError::internal("Failed to parse Google OAuth refresh response")
                .with_details(err.to_string())
        })?;

        let new_expires_at = refreshed
            .expires_in
            .map(|secs| (Utc::now() + chrono::Duration::seconds(secs)).to_rfc3339());
        let preserved_refresh = refreshed
            .refresh_token
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(refresh_token);
        let new_scopes = refreshed
            .scope
            .as_deref()
            .map(|s| parse_scopes(Some(s)))
            .filter(|v| !v.is_empty())
            .unwrap_or(scopes);

        credential_store.save_platform(
            GEMINI_NOTEBOOK_PLATFORM,
            &account.id,
            &StoredCredential::GoogleOAuth {
                access_token: refreshed.access_token.clone(),
                refresh_token: preserved_refresh,
                expires_at: new_expires_at,
                scopes: new_scopes,
                email: email.clone(),
            },
        )?;
        let _ = db.mark_gemini_account_session_expired(&account.id, false);

        Ok(ValidAccessToken {
            account_id: account.id,
            email,
            access_token: refreshed.access_token,
            custom_quota_project_id,
        })
    }

    async fn probe_notebook_api(
        &self,
        access_token: &str,
        custom_quota_project_id: Option<&str>,
    ) -> LockerResult<ProbeOutcome> {
        let base = self.endpoints.notebook_api_base_url.trim_end_matches('/');
        let url = format!("{base}/v1/notebooks?pageSize=1");

        let mut req = self.http.get(&url).bearer_auth(access_token);
        if let Some(proj) = custom_quota_project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            req = req.header("x-goog-user-project", proj);
        }

        let response = req.send().await.map_err(|err| {
            LockerError::network("Failed to verify Gemini Notebook API access")
                .with_details(err.to_string())
        })?;

        let status = response.status();
        if status.is_success() {
            return Ok(ProbeOutcome::Verified);
        }

        let body = response.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::FORBIDDEN
            && body
                .to_ascii_uppercase()
                .contains(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
        {
            return Err(LockerError::auth_required(
                "Google Workspace and .edu accounts are not yet supported by the Gemini Notebook preview API. Please sign in with a personal @gmail.com account.",
            )
            .with_details(ERR_CODE_WORKSPACE_NOT_SUPPORTED));
        }

        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(ProbeOutcome::AccountUninitialized);
        }

        Err(LockerError::auth_required(format!(
            "Gemini Notebook verification failed with HTTP {}",
            status.as_u16()
        ))
        .with_details(truncate_error_snippet(&body)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeOutcome {
    Verified,
    AccountUninitialized,
}

fn token_is_fresh(expires_at: Option<&str>) -> bool {
    let Some(raw) = expires_at else {
        return false;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    parsed.with_timezone(&Utc) > Utc::now() + chrono::Duration::seconds(TOKEN_EXPIRY_SKEW_SECONDS)
}

fn parse_scopes(raw: Option<&str>) -> Vec<String> {
    match raw {
        Some(s) if !s.trim().is_empty() => s.split_whitespace().map(ToOwned::to_owned).collect(),
        _ => GOOGLE_OAUTH_SCOPES
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect(),
    }
}

fn normalize_optional_nonempty(input: Option<String>) -> Option<String> {
    input
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn truncate_error_snippet(body: &str) -> String {
    const MAX_LEN: usize = 300;
    let trimmed = body.trim();
    if trimmed.len() <= MAX_LEN {
        trimmed.to_string()
    } else {
        let mut end = MAX_LEN;
        while !trimmed.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}...", &trimmed[..end])
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn await_loopback_callback(
    listener: TcpListener,
    expected_state: &str,
    timeout: Duration,
    cancel_token: CancellationToken,
) -> LockerResult<String> {
    let deadline = tokio::time::Instant::now() + timeout;

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(LockerError::auth_required(
                "Google sign-in timed out before the browser completed authorization. Please try again.",
            ));
        }

        let accept_res = tokio::select! {
            biased;
            _ = cancel_token.cancelled() => {
                return Err(LockerError::cancelled("Google sign-in was cancelled"));
            }
            _ = tokio::time::sleep(remaining) => {
                return Err(LockerError::auth_required(
                    "Google sign-in timed out before the browser completed authorization. Please try again.",
                ));
            }
            accepted = listener.accept() => accepted,
        };

        let (mut stream, _peer) = accept_res.map_err(|err| {
            LockerError::internal("Failed to accept OAuth loopback callback")
                .with_details(err.to_string())
        })?;

        let Some(request_target) = read_http_request_target(&mut stream).await else {
            let _ = write_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/plain; charset=utf-8",
                "Invalid OAuth callback request",
            )
            .await;
            continue;
        };

        // Ignore browser favicon/health probes and keep waiting for the actual OAuth redirect.
        let path_only = request_target
            .split('?')
            .next()
            .unwrap_or(request_target.as_str());
        if path_only == "/favicon.ico" {
            let _ = write_http_response(
                &mut stream,
                404,
                "Not Found",
                "text/plain; charset=utf-8",
                "",
            )
            .await;
            continue;
        }

        let fake_url = format!("http://127.0.0.1{request_target}");
        let parsed = match Url::parse(&fake_url) {
            Ok(u) => u,
            Err(_) => {
                let _ = write_http_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    "text/html; charset=utf-8",
                    &render_callback_html(
                        "Sign-in failed",
                        "Received a malformed OAuth callback. You can close this tab and try again in Locker.",
                        false,
                    ),
                )
                .await;
                continue;
            }
        };

        let params: HashMap<String, String> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();

        if let Some(oauth_err) = params.get("error") {
            let err_desc = params
                .get("error_description")
                .map(String::as_str)
                .unwrap_or("Authorization was not completed.");
            let _ = write_http_response(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                &render_callback_html("Google sign-in was not completed", err_desc, false),
            )
            .await;
            if oauth_err == "access_denied" {
                return Err(LockerError::cancelled(
                    "Google sign-in was cancelled in the browser",
                ));
            }
            return Err(
                LockerError::auth_required(format!("Google sign-in failed: {err_desc}"))
                    .with_details(oauth_err.clone()),
            );
        }

        let Some(state) = params.get("state") else {
            let _ = write_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/html; charset=utf-8",
                &render_callback_html(
                    "Sign-in verification failed",
                    "Missing OAuth state parameter. Please close this tab and retry in Locker.",
                    false,
                ),
            )
            .await;
            return Err(LockerError::auth_required(
                "OAuth callback was missing the state parameter",
            ));
        };

        if !constant_time_eq(state.as_bytes(), expected_state.as_bytes()) {
            let _ = write_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/html; charset=utf-8",
                &render_callback_html(
                    "Sign-in verification failed",
                    "OAuth state mismatch detected. Please close this tab and retry in Locker.",
                    false,
                ),
            )
            .await;
            return Err(LockerError::auth_required(
                "OAuth state mismatch detected. Please try signing in again.",
            ));
        }

        let Some(code) = params
            .get("code")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            let _ = write_http_response(
                &mut stream,
                400,
                "Bad Request",
                "text/html; charset=utf-8",
                &render_callback_html(
                    "Sign-in failed",
                    "Google did not return an authorization code. Please close this tab and retry in Locker.",
                    false,
                ),
            )
            .await;
            return Err(LockerError::auth_required(
                "OAuth callback did not include an authorization code",
            ));
        };

        let _ = write_http_response(
            &mut stream,
            200,
            "OK",
            "text/html; charset=utf-8",
            &render_callback_html(
                "Signed in to Locker",
                "You can close this browser tab and return to Locker.",
                true,
            ),
        )
        .await;

        return Ok(code.to_string());
    }
}

async fn read_http_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    let read_fut = async {
        loop {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= LOOPBACK_MAX_REQUEST_BYTES {
                break;
            }
        }
        Some(())
    };

    if tokio::time::timeout(LOOPBACK_READ_TIMEOUT, read_fut)
        .await
        .is_err()
    {
        return None;
    }

    let text = String::from_utf8_lossy(&buf);
    let first_line = text.lines().next()?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next()?;
    if !method.eq_ignore_ascii_case("GET") {
        return None;
    }
    let target = parts.next()?;
    if !target.starts_with('/') {
        return None;
    }
    Some(target.to_string())
}

async fn write_http_response(
    stream: &mut TcpStream,
    status_code: u16,
    reason: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status_code} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Connection: close\r\n\
         \r\n\
         {body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn render_callback_html(heading: &str, body: &str, success: bool) -> String {
    let accent = if success { "#1f6f54" } else { "#a94442" };
    let h = escape_html(heading);
    let b = escape_html(body);
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>{h} - Locker</title>\
         <style>\
           body {{ font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; \
             background: #f7f5f0; color: #1c1b18; display: flex; align-items: center; \
             justify-content: center; min-height: 100vh; margin: 0; }}\
           .card {{ background: #fff; border: 1px solid #e4dfd5; border-radius: 12px; \
             padding: 28px 32px; max-width: 420px; box-shadow: 0 8px 24px rgba(0,0,0,0.06); }}\
           h1 {{ font-size: 18px; margin: 0 0 10px; color: {accent}; }}\
           p {{ font-size: 14px; line-height: 1.5; margin: 0; color: #4a473f; }}\
         </style></head>\
         <body><div class=\"card\"><h1>{h}</h1><p>{b}</p></div></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use axum::extract::{Form, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};

    use crate::auth::MemoryCredentialStore;
    use crate::error::LockerErrorCode;

    #[derive(Clone, Default)]
    struct MockOAuthServerState {
        probe_status: Arc<Mutex<StatusCode>>,
        probe_body: Arc<Mutex<Value>>,
        probe_headers: Arc<Mutex<Vec<(String, String)>>>,
        refresh_should_fail_invalid_grant: Arc<Mutex<bool>>,
        refresh_call_count: Arc<Mutex<usize>>,
        last_token_form: Arc<Mutex<HashMap<String, String>>>,
    }

    impl MockOAuthServerState {
        fn ok() -> Self {
            Self {
                probe_status: Arc::new(Mutex::new(StatusCode::OK)),
                probe_body: Arc::new(Mutex::new(json!({ "notebooks": [] }))),
                probe_headers: Arc::new(Mutex::new(Vec::new())),
                refresh_should_fail_invalid_grant: Arc::new(Mutex::new(false)),
                refresh_call_count: Arc::new(Mutex::new(0)),
                last_token_form: Arc::new(Mutex::new(HashMap::new())),
            }
        }
    }

    async fn spawn_mock_oauth_server(state: MockOAuthServerState) -> String {
        let app = Router::new()
            .route(
                "/token",
                post(
                    |State(st): State<MockOAuthServerState>,
                     Form(form): Form<HashMap<String, String>>| async move {
                        *st.last_token_form.lock().unwrap() = form.clone();
                        match form.get("grant_type").map(String::as_str) {
                            Some("authorization_code") => (
                                StatusCode::OK,
                                Json(json!({
                                    "access_token": "mock-access-token-1",
                                    "refresh_token": "mock-refresh-token-1",
                                    "expires_in": 3600,
                                    "scope": GOOGLE_OAUTH_SCOPES,
                                    "token_type": "Bearer"
                                })),
                            ),
                            Some("refresh_token") => {
                                *st.refresh_call_count.lock().unwrap() += 1;
                                if *st.refresh_should_fail_invalid_grant.lock().unwrap() {
                                    (
                                        StatusCode::BAD_REQUEST,
                                        Json(json!({
                                            "error": "invalid_grant",
                                            "error_description": "Token has been expired or revoked."
                                        })),
                                    )
                                } else {
                                    // Omit refresh_token on refresh (matching Google's real behavior)
                                    (
                                        StatusCode::OK,
                                        Json(json!({
                                            "access_token": "mock-refreshed-access-token",
                                            "expires_in": 3600,
                                            "token_type": "Bearer"
                                        })),
                                    )
                                }
                            }
                            _ => (
                                StatusCode::BAD_REQUEST,
                                Json(json!({ "error": "unsupported_grant_type" })),
                            ),
                        }
                    },
                ),
            )
            .route(
                "/v1/userinfo",
                get(|headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth == "Bearer mock-access-token-1" {
                        (
                            StatusCode::OK,
                            Json(json!({
                                "email": "Student.Demo@gmail.com",
                                "name": "Demo Student",
                                "picture": "https://example.com/avatar.png"
                            })),
                        )
                    } else {
                        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "unauth" })))
                    }
                }),
            )
            .route(
                "/v1/notebooks",
                get(|State(st): State<MockOAuthServerState>, headers: HeaderMap| async move {
                    let captured: Vec<(String, String)> = headers
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.as_str().to_ascii_lowercase(),
                                v.to_str().unwrap_or("").to_string(),
                            )
                        })
                        .collect();
                    *st.probe_headers.lock().unwrap() = captured;
                    let status = *st.probe_status.lock().unwrap();
                    let body = st.probe_body.lock().unwrap().clone();
                    (status, Json(body))
                }),
            )
            .with_state(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    fn seed_custom_oauth_client(store: &MemoryCredentialStore, quota_project: Option<&str>) {
        store
            .save_platform(
                GEMINI_NOTEBOOK_OAUTH_CLIENT_PLATFORM,
                GEMINI_NOTEBOOK_OAUTH_CLIENT_ACCOUNT_ID,
                &StoredCredential::GoogleOAuthClientConfig {
                    client_id: "test-desktop-client-id-987654321".into(),
                    client_secret: "test-desktop-client-secret-value".into(),
                    quota_project_id: quota_project.map(ToOwned::to_owned),
                },
            )
            .unwrap();
    }

    #[test]
    fn pkce_s256_matches_rfc7636_test_vector() {
        // RFC 7636 Appendix B test vector
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected_challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(
            PkceChallenge::compute_s256_challenge(verifier),
            expected_challenge
        );

        let generated = PkceChallenge::generate();
        assert_eq!(generated.state.len(), 43);
        assert_eq!(generated.code_verifier.len(), 86);
        assert_eq!(
            generated.code_challenge,
            PkceChallenge::compute_s256_challenge(&generated.code_verifier)
        );
        assert!(!generated.state.contains('='));
        assert!(!generated.code_verifier.contains('='));
        assert!(!generated.code_challenge.contains('='));
    }

    #[test]
    fn custom_oauth_config_crud_and_masking() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        let client = GoogleOAuthClient::new().unwrap();

        let status = client
            .save_custom_oauth_config(
                &db,
                &store,
                &CustomGoogleOAuthConfigInput {
                    client_id: "1234567890-testclient.apps.googleusercontent.com".into(),
                    client_secret: "super-secret-do-not-expose".into(),
                    quota_project_id: Some("  custom-quota-42 ".into()),
                },
            )
            .unwrap();

        assert!(status.oauth_configured);
        assert!(status.using_custom_oauth_client);
        assert_eq!(
            status.custom_quota_project_id.as_deref(),
            Some("custom-quota-42")
        );
        let preview = status.custom_client_id_preview.as_deref().unwrap();
        assert!(preview.contains("..."));
        assert!(!preview.contains("super-secret"));

        let cleared = client.clear_custom_oauth_config(&db, &store).unwrap();
        assert!(!cleared.using_custom_oauth_client);
        assert_eq!(cleared.custom_client_id_preview, None);
        assert_eq!(cleared.custom_quota_project_id, None);
    }

    #[tokio::test]
    async fn connect_google_pkce_loopback_happy_path_omits_quota_header_by_default() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        seed_custom_oauth_client(&store, None);

        let mock_state = MockOAuthServerState::ok();
        let base_url = spawn_mock_oauth_server(mock_state.clone()).await;
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();

        let status = oauth
            .connect_google_account(&db, &store, CancellationToken::new(), |auth_url| {
                let parsed = Url::parse(auth_url).unwrap();
                let params: HashMap<String, String> = parsed
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                assert_eq!(params.get("code_challenge_method").unwrap(), "S256");
                assert_eq!(params.get("access_type").unwrap(), "offline");
                assert_eq!(params.get("prompt").unwrap(), "consent select_account");
                let redirect_uri = params.get("redirect_uri").unwrap().clone();
                let state = params.get("state").unwrap().clone();

                tokio::spawn(async move {
                    let http = reqwest::Client::new();
                    // First simulate browser requesting /favicon.ico (must be ignored)
                    let _ = http.get(format!("{redirect_uri}/favicon.ico")).send().await;
                    // Then send the real OAuth redirect
                    let resp = http
                        .get(format!("{redirect_uri}/?code=auth-code-xyz&state={state}"))
                        .send()
                        .await
                        .unwrap();
                    assert_eq!(resp.status(), reqwest::StatusCode::OK);
                    let body = resp.text().await.unwrap();
                    assert!(body.contains("Signed in to Locker"));
                });
                Ok(())
            })
            .await
            .unwrap();

        assert!(status.connected);
        let acct = status.account.expect("account should be connected");
        assert_eq!(acct.email, "student.demo@gmail.com");
        assert_eq!(acct.display_name.as_deref(), Some("Demo Student"));
        assert!(!acct.session_expired);

        // Verify PKCE code_verifier was sent to /token
        let form = mock_state.last_token_form.lock().unwrap().clone();
        assert_eq!(form.get("code").map(String::as_str), Some("auth-code-xyz"));
        assert!(form.get("code_verifier").is_some_and(|v| v.len() == 86));

        // CRITICAL: x-goog-user-project MUST NOT be present when quota_project_id is None
        let probe_headers = mock_state.probe_headers.lock().unwrap().clone();
        assert!(
            !probe_headers
                .iter()
                .any(|(k, _)| k == "x-goog-user-project"),
            "x-goog-user-project must be omitted by default, got headers: {probe_headers:?}"
        );

        // Disconnect clears tokens and active account
        oauth.disconnect_google_account(&db, &store).unwrap();
        let after_disconnect = oauth.get_auth_status(&db, &store).unwrap();
        assert!(!after_disconnect.connected);
        assert!(after_disconnect.account.is_none());
    }

    #[tokio::test]
    async fn connect_google_sends_quota_project_header_when_explicitly_configured() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        seed_custom_oauth_client(&store, Some("my-custom-quota-project"));

        let mock_state = MockOAuthServerState::ok();
        let base_url = spawn_mock_oauth_server(mock_state.clone()).await;
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();

        let _status = oauth
            .connect_google_account(&db, &store, CancellationToken::new(), |auth_url| {
                let parsed = Url::parse(auth_url).unwrap();
                let params: HashMap<String, String> = parsed
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let redirect_uri = params.get("redirect_uri").unwrap().clone();
                let state = params.get("state").unwrap().clone();
                tokio::spawn(async move {
                    let _ = reqwest::Client::new()
                        .get(format!("{redirect_uri}/?code=abc&state={state}"))
                        .send()
                        .await;
                });
                Ok(())
            })
            .await
            .unwrap();

        let probe_headers = mock_state.probe_headers.lock().unwrap().clone();
        assert!(probe_headers
            .iter()
            .any(|(k, v)| k == "x-goog-user-project" && v == "my-custom-quota-project"));
    }

    #[tokio::test]
    async fn connect_google_rejects_workspace_403_without_saving_account() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        seed_custom_oauth_client(&store, None);

        let mock_state = MockOAuthServerState::ok();
        *mock_state.probe_status.lock().unwrap() = StatusCode::FORBIDDEN;
        *mock_state.probe_body.lock().unwrap() = json!({
            "error": {
                "code": 403,
                "message": "WORKSPACE_ACCOUNT_NOT_SUPPORTED: Workspace accounts cannot use preview API"
            }
        });
        let base_url = spawn_mock_oauth_server(mock_state).await;
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();

        let err = oauth
            .connect_google_account(&db, &store, CancellationToken::new(), |auth_url| {
                let parsed = Url::parse(auth_url).unwrap();
                let params: HashMap<String, String> = parsed
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let redirect_uri = params.get("redirect_uri").unwrap().clone();
                let state = params.get("state").unwrap().clone();
                tokio::spawn(async move {
                    let _ = reqwest::Client::new()
                        .get(format!("{redirect_uri}/?code=abc&state={state}"))
                        .send()
                        .await;
                });
                Ok(())
            })
            .await
            .unwrap_err();

        assert_eq!(err.code(), LockerErrorCode::AuthRequired);
        assert_eq!(
            err.to_payload().details.as_deref(),
            Some(ERR_CODE_WORKSPACE_NOT_SUPPORTED)
        );
        // Must NOT persist broken workspace account
        assert!(db.get_active_gemini_account().unwrap().is_none());
    }

    #[tokio::test]
    async fn connect_google_handles_404_uninitialized_by_saving_token_and_guiding_user() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        seed_custom_oauth_client(&store, None);

        let mock_state = MockOAuthServerState::ok();
        *mock_state.probe_status.lock().unwrap() = StatusCode::NOT_FOUND;
        *mock_state.probe_body.lock().unwrap() = json!({
            "error": { "code": 404, "message": "Account not initialized" }
        });
        let base_url = spawn_mock_oauth_server(mock_state).await;
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();

        let err = oauth
            .connect_google_account(&db, &store, CancellationToken::new(), |auth_url| {
                let parsed = Url::parse(auth_url).unwrap();
                let params: HashMap<String, String> = parsed
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let redirect_uri = params.get("redirect_uri").unwrap().clone();
                let state = params.get("state").unwrap().clone();
                tokio::spawn(async move {
                    let _ = reqwest::Client::new()
                        .get(format!("{redirect_uri}/?code=abc&state={state}"))
                        .send()
                        .await;
                });
                Ok(())
            })
            .await
            .unwrap_err();

        assert_eq!(err.code(), LockerErrorCode::AuthRequired);
        assert_eq!(
            err.to_payload().details.as_deref(),
            Some(ERR_CODE_ACCOUNT_UNINITIALIZED)
        );
        // Credentials ARE saved so user doesn't have to re-do OAuth after visiting notebook.google.com
        assert!(db.get_active_gemini_account().unwrap().is_some());
    }

    #[tokio::test]
    async fn token_refresh_respects_60s_skew_buffer_and_marks_invalid_grant_expired() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        seed_custom_oauth_client(&store, None);

        let acct_id = gemini_account_id_for_email("alice@gmail.com");
        db.upsert_gemini_account(&GeminiAccountRecord {
            id: acct_id.clone(),
            email: "alice@gmail.com".into(),
            display_name: Some("Alice".into()),
            avatar_url: None,
            plan_tier: crate::models::GeminiPlanTier::Free,
            is_disconnected: false,
            session_expired: false,
            last_verified_at: Some(Utc::now().to_rfc3339()),
            created_at: Utc::now().to_rfc3339(),
        })
        .unwrap();

        let mock_state = MockOAuthServerState::ok();
        let base_url = spawn_mock_oauth_server(mock_state.clone()).await;
        let oauth =
            GoogleOAuthClient::with_endpoints(GoogleOAuthEndpoints::for_mock_server(&base_url))
                .unwrap();

        // 1. Token valid for 10 minutes -> returned from cache without calling /token
        store
            .save_platform(
                GEMINI_NOTEBOOK_PLATFORM,
                &acct_id,
                &StoredCredential::GoogleOAuth {
                    access_token: "fresh-cached-token".into(),
                    refresh_token: "keep-my-refresh-token".into(),
                    expires_at: Some((Utc::now() + chrono::Duration::seconds(600)).to_rfc3339()),
                    scopes: vec!["openid".into()],
                    email: "alice@gmail.com".into(),
                },
            )
            .unwrap();

        let tok1 = oauth
            .get_valid_access_token(&db, &store, false)
            .await
            .unwrap();
        assert_eq!(tok1.access_token, "fresh-cached-token");
        assert_eq!(*mock_state.refresh_call_count.lock().unwrap(), 0);

        // 2. Token expiring in 30 seconds (< 60s skew buffer) -> triggers automatic refresh
        store
            .save_platform(
                GEMINI_NOTEBOOK_PLATFORM,
                &acct_id,
                &StoredCredential::GoogleOAuth {
                    access_token: "expiring-soon-token".into(),
                    refresh_token: "keep-my-refresh-token".into(),
                    expires_at: Some((Utc::now() + chrono::Duration::seconds(30)).to_rfc3339()),
                    scopes: vec!["openid".into()],
                    email: "alice@gmail.com".into(),
                },
            )
            .unwrap();

        let tok2 = oauth
            .get_valid_access_token(&db, &store, false)
            .await
            .unwrap();
        assert_eq!(tok2.access_token, "mock-refreshed-access-token");
        assert_eq!(*mock_state.refresh_call_count.lock().unwrap(), 1);

        // Verify original refresh_token was preserved when Google omitted it on refresh
        match store
            .load_platform(GEMINI_NOTEBOOK_PLATFORM, &acct_id)
            .unwrap()
        {
            Some(StoredCredential::GoogleOAuth {
                access_token,
                refresh_token,
                ..
            }) => {
                assert_eq!(access_token, "mock-refreshed-access-token");
                assert_eq!(refresh_token, "keep-my-refresh-token");
            }
            other => panic!("unexpected stored cred: {other:?}"),
        }

        // 3. Force refresh when server returns invalid_grant -> marks session_expired = true
        *mock_state.refresh_should_fail_invalid_grant.lock().unwrap() = true;
        let err = oauth
            .get_valid_access_token(&db, &store, true)
            .await
            .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::AuthRequired);
        assert_eq!(
            err.to_payload().details.as_deref(),
            Some(ERR_CODE_AUTH_EXPIRED)
        );
        assert!(
            db.get_active_gemini_account()
                .unwrap()
                .unwrap()
                .session_expired
        );
    }

    #[tokio::test]
    async fn loopback_rejects_state_mismatch_and_handles_cancellation() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        seed_custom_oauth_client(&store, None);

        let oauth = GoogleOAuthClient::new()
            .unwrap()
            .with_callback_timeout(Duration::from_secs(5));

        let err = oauth
            .connect_google_account(&db, &store, CancellationToken::new(), |auth_url| {
                let parsed = Url::parse(auth_url).unwrap();
                let redirect_uri = parsed
                    .query_pairs()
                    .find(|(k, _)| k == "redirect_uri")
                    .unwrap()
                    .1
                    .into_owned();
                tokio::spawn(async move {
                    let _ = reqwest::Client::new()
                        .get(format!("{redirect_uri}/?code=abc&state=wrong-state"))
                        .send()
                        .await;
                });
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(err.code(), LockerErrorCode::AuthRequired);

        // Cancellation
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        let err2 = oauth
            .connect_google_account(&db, &store, cancel, |_auth_url| {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    cancel_clone.cancel();
                });
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(err2.code(), LockerErrorCode::Cancelled);
    }

    #[test]
    fn save_custom_oauth_config_rejects_malformed_client_ids_and_secrets() {
        let db = Database::open_in_memory().unwrap();
        let store = MemoryCredentialStore::new();
        let client = GoogleOAuthClient::new().unwrap();

        let bad_cases = [
            ("", "valid-secret-1234"),
            ("   ", "valid-secret-1234"),
            ("not-a-google-client-id", "valid-secret-1234"),
            (".apps.googleusercontent.com", "valid-secret-1234"),
            ("12345 bad.apps.googleusercontent.com", "valid-secret-1234"),
            ("12345-ok.apps.googleusercontent.com", ""),
            ("12345-ok.apps.googleusercontent.com", "short77"),
            ("12345-ok.apps.googleusercontent.com", "secret with space"),
        ];

        for (cid, secret) in bad_cases {
            let err = client
                .save_custom_oauth_config(
                    &db,
                    &store,
                    &CustomGoogleOAuthConfigInput {
                        client_id: cid.into(),
                        client_secret: secret.into(),
                        quota_project_id: None,
                    },
                )
                .expect_err(&format!(
                    "expected invalid OAuth config ({cid:?}, {secret:?}) to be rejected"
                ));
            assert_eq!(err.code(), LockerErrorCode::InvalidInput);
        }

        // Valid credentials with surrounding whitespace trim cleanly and succeed
        let ok = client
            .save_custom_oauth_config(
                &db,
                &store,
                &CustomGoogleOAuthConfigInput {
                    client_id: "  1234567890-ok.apps.googleusercontent.com  ".into(),
                    client_secret: "  GOCSPX-valid-secret-123  ".into(),
                    quota_project_id: None,
                },
            )
            .expect("valid BYO OAuth credentials should save cleanly");
        assert!(ok.using_custom_oauth_client);
        assert!(ok.oauth_configured);
    }
}
