pub mod keychain;
pub mod sso_window;
pub mod types;
pub mod webview_login;

#[cfg(any(debug_assertions, test))]
pub use keychain::{
    DevFileMasterKeyBackend, DEV_ENCRYPTED_CREDENTIALS_FILENAME, DEV_MASTER_KEY_FILENAME,
};
pub use keychain::{
    EncryptedCredentialStore, MasterKeyBackend, MemoryCredentialStore, OsKeyringBackend,
    ENCRYPTED_CREDENTIALS_FILENAME, MASTER_KEY_ENTRY,
};
pub use sso_window::{
    cookies_matching_origin, has_canvas_session_cookie, is_post_login_canvas_url,
    probe_sso_candidate, resolve_post_login_candidate_origin, start_sso_login,
    tauri_cookie_to_stored_cookie, verify_and_store_cookies, verify_and_store_pat, verify_cookies,
    verify_pat, verify_sso_login, SsoProbeOutcome, CANVAS_SESSION_COOKIE_NAMES, SSO_WINDOW_HEIGHT,
    SSO_WINDOW_LABEL, SSO_WINDOW_TITLE, SSO_WINDOW_WIDTH,
};
pub use types::{
    account_id_for_url_and_user, display_name_for_url, external_account_id, institution_id_for_url,
    institution_keyring_key, is_localhost_host, normalize_institution_url,
    normalized_origin_string, platform_keyring_key, CredentialStore, StoredCookie,
    StoredCredential, VerifiedAuthResult, KEYRING_SERVICE,
};
pub use webview_login::{
    cookie_jar_fingerprint, cookies_matching_origin_for_path, has_required_cookies,
    is_non_auth_webview_path, probe_webview_candidate, resolve_webview_candidate_origin,
    run_webview_login, RequiredCookieMode, WebViewLoginConfig, WebViewProbeOutcome,
    DEFAULT_WEBVIEW_LOGIN_HEIGHT, DEFAULT_WEBVIEW_LOGIN_WIDTH, DEFAULT_WEBVIEW_POLL_INTERVAL,
};
