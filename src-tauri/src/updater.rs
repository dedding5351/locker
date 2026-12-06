use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{ACCEPT, LOCATION};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::db::Database;
use crate::error::LockerResult;
use crate::models::VaultSettingsPatch;

// ============================================================================
// Constants & Trust Boundaries
// ============================================================================

pub const GITHUB_REPO_OWNER: &str = "dedding5351";
pub const GITHUB_REPO_NAME: &str = "locker";
pub const GITHUB_REPO_PATH_PREFIX: &str = "/dedding5351/locker/";
pub const GITHUB_REPO_PATH_EXACT: &str = "/dedding5351/locker";

pub const RELEASES_URL: &str = "https://github.com/dedding5351/locker/releases";
pub const CHANGELOG_URL: &str = "https://github.com/dedding5351/locker/blob/main/CHANGELOG.md";
pub const SECURITY_POLICY_URL: &str = "https://github.com/dedding5351/locker/blob/main/SECURITY.md";
pub const NOTICES_URL: &str =
    "https://github.com/dedding5351/locker/blob/main/THIRD_PARTY_NOTICES.md";

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/dedding5351/locker/releases/latest/download/latest.json";
pub const DEFAULT_UPDATER_MANIFEST_URL: &str =
    "https://github.com/dedding5351/locker/releases/latest/download/updater.json";
pub const DEFAULT_GITHUB_API_RELEASES_URL: &str =
    "https://api.github.com/repos/dedding5351/locker/releases?per_page=10";

pub const EVENT_UPDATE_PROGRESS: &str = "locker://update-progress";

pub const UPDATE_CHECK_THROTTLE_HOURS: i64 = 24;
const HTTP_TIMEOUT_SECS: u64 = 10;
const MAX_REDIRECT_HOPS: usize = 5;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024; // 1 MiB cap for manifest / API JSON

const TAG_SEGMENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'+');

// ============================================================================
// IPC Response Models (Exact camelCase / snake_case Contract)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppBuildInfo {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub platform_key: String,
    pub platform_label: String,
    pub is_debug: bool,
    pub releases_url: String,
    pub changelog_url: String,
    pub security_policy_url: String,
    pub notices_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCheckStatus {
    UpdateAvailable,
    UpToDate,
    Throttled,
    Disabled,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCheckSource {
    Manifest,
    GithubApi,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAssetOption {
    pub id: String,
    pub label: String,
    pub format: String,
    pub filename: String,
    pub url: String,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub name: String,
    pub published_at: Option<String>,
    pub notes: String,
    pub release_url: String,
    pub checksums_url: Option<String>,
    pub recommended_asset: Option<ReleaseAssetOption>,
    pub alternate_assets: Vec<ReleaseAssetOption>,
    pub is_signed: bool,
    #[serde(default)]
    pub is_prerelease: bool,
    #[serde(default)]
    pub can_auto_install: bool,
    #[serde(default)]
    pub updater_manifest_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstallProgress {
    pub phase: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub status: UpdateCheckStatus,
    pub current_version: String,
    pub checked_at: Option<String>,
    pub source: UpdateCheckSource,
    pub release: Option<ReleaseInfo>,
    pub error: Option<String>,
}

// ============================================================================
// Build / Platform Info
// ============================================================================

/// Maps Rust `std::env::consts::OS` + `ARCH` to Locker's release manifest platform key and
/// user-facing label.
pub fn platform_key_and_label(os: &str, arch: &str) -> (String, String) {
    match (os, arch) {
        ("macos", "aarch64") => (
            "darwin-aarch64".to_string(),
            "macOS (Apple Silicon)".to_string(),
        ),
        ("macos", "x86_64") => ("darwin-x86_64".to_string(), "macOS (Intel)".to_string()),
        ("windows", "x86_64") => ("windows-x86_64".to_string(), "Windows (x64)".to_string()),
        ("windows", "aarch64") => ("windows-aarch64".to_string(), "Windows (ARM64)".to_string()),
        ("linux", "x86_64") => ("linux-x86_64".to_string(), "Linux (x64)".to_string()),
        ("linux", "aarch64") => ("linux-aarch64".to_string(), "Linux (ARM64)".to_string()),
        _ => {
            let os_key = if os == "macos" { "darwin" } else { os };
            let os_label = match os {
                "macos" => "macOS",
                "windows" => "Windows",
                "linux" => "Linux",
                other => other,
            };
            (format!("{os_key}-{arch}"), format!("{os_label} ({arch})"))
        }
    }
}

/// Builds `AppBuildInfo` for an explicit version/platform tuple (used by production and tests).
pub fn build_app_info_for(version: &str, os: &str, arch: &str, is_debug: bool) -> AppBuildInfo {
    let (platform_key, platform_label) = platform_key_and_label(os, arch);
    AppBuildInfo {
        version: version.to_string(),
        os: os.to_string(),
        arch: arch.to_string(),
        platform_key,
        platform_label,
        is_debug,
        releases_url: RELEASES_URL.to_string(),
        changelog_url: CHANGELOG_URL.to_string(),
        security_policy_url: SECURITY_POLICY_URL.to_string(),
        notices_url: NOTICES_URL.to_string(),
    }
}

/// Returns compile-time build & platform metadata for the running Locker binary.
pub fn current_app_build_info() -> AppBuildInfo {
    build_app_info_for(
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(debug_assertions),
    )
}

// ============================================================================
// In-App Auto-Update Capability & Minisign Pubkey Validation
// ============================================================================

fn decode_standard_base64(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }

    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let chunk_count = bytes.len() / 4;
    for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let is_last = idx + 1 == chunk_count;
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        match (chunk[2], chunk[3]) {
            (b'=', b'=') => {
                if !is_last {
                    return None;
                }
                out.push((a << 2) | (b >> 4));
            }
            (c_byte, b'=') => {
                if !is_last {
                    return None;
                }
                let c = val(c_byte)?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
            }
            (b'=', _) => return None,
            (c_byte, d_byte) => {
                let c = val(c_byte)?;
                let d = val(d_byte)?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

fn contains_placeholder_marker(s: &str) -> bool {
    let upper = s.to_ascii_uppercase();
    upper.contains("PLACEHOLDER")
        || upper.contains("REPLACE_ME")
        || upper.contains("REPLACE_WITH")
        || upper.contains("CHANGEME")
        || upper.contains("YOUR_")
        || upper.contains("ED25519_PUBLIC_KEY")
        || upper.contains("TODO")
}

/// Validates a Tauri v2 updater public key (base64-encoded minisign `.pub` payload).
///
/// Mirrors `tauri-plugin-updater` + `minisign-verify` decoding rules:
/// - Outer string must be non-empty standard base64 decoding to UTF-8 text (and not a placeholder).
/// - Line 1 must be a minisign `untrusted comment:` header.
/// - Line 2 must be standard base64 decoding to exactly 42 bytes:
///   2-byte Ed25519 algorithm tag (`Ed` or `ED`), 8-byte key ID, and non-zero 32-byte public key.
pub fn is_valid_updater_pubkey(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('<') || contains_placeholder_marker(trimmed) {
        return false;
    }

    let Some(decoded_bytes) = decode_standard_base64(trimmed) else {
        return false;
    };
    let Ok(decoded_text) = std::str::from_utf8(&decoded_bytes) else {
        return false;
    };
    if contains_placeholder_marker(decoded_text) {
        return false;
    }

    let mut lines = decoded_text.lines();
    let Some(comment_line) = lines.next() else {
        return false;
    };
    if !comment_line.starts_with("untrusted comment:") {
        return false;
    }

    let Some(pubkey_line) = lines.next().map(str::trim) else {
        return false;
    };
    if lines.any(|extra| !extra.trim().is_empty()) {
        return false;
    }

    let Some(key_bytes) = decode_standard_base64(pubkey_line) else {
        return false;
    };
    if key_bytes.len() != 42 {
        return false;
    }

    let alg = (key_bytes[0], key_bytes[1]);
    if !matches!(alg, (0x45, 0x64) | (0x45, 0x44)) {
        return false;
    }

    // Reject degenerate all-zero Ed25519 key material.
    key_bytes[10..42].iter().any(|&b| b != 0)
}

/// Reads the configured `plugins.updater.pubkey` from `src-tauri/tauri.conf.json`.
///
/// To enable signed 1-click in-app updates, run `pnpm tauri signer generate -w ~/.tauri/locker.key`
/// and paste the generated base64 public key into `plugins.updater.pubkey` in
/// `src-tauri/tauri.conf.json`.
pub fn configured_updater_pubkey() -> Option<String> {
    const TAURI_CONF: &str = include_str!("../tauri.conf.json");
    let parsed: serde_json::Value = serde_json::from_str(TAURI_CONF).ok()?;
    parsed
        .get("plugins")?
        .get("updater")?
        .get("pubkey")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Returns `true` when the given OS / package environment supports in-app updates via
/// `tauri-plugin-updater` (macOS, Windows, or Linux running inside an AppImage).
pub fn platform_supports_in_app_update_for(os: &str, has_appimage_env: bool) -> bool {
    match os {
        "macos" | "windows" => true,
        "linux" => has_appimage_env,
        _ => false,
    }
}

/// Returns `true` when the currently running OS / package environment supports in-app updates.
pub fn current_platform_supports_in_app_update() -> bool {
    let has_appimage = std::env::var_os("APPIMAGE")
        .map(|v| !v.is_empty())
        .unwrap_or(false);
    platform_supports_in_app_update_for(std::env::consts::OS, has_appimage)
}

/// Computes whether Locker can perform a signed 1-click in-app update for a release.
///
/// Returns `true` ONLY when:
/// - running a release build (`!is_debug`),
/// - a valid Ed25519 minisign updater public key is configured,
/// - a trusted `updater.json` manifest URL is present for the release, and
/// - the current OS / packaging format supports in-app replacement.
pub fn compute_can_auto_install(
    is_debug: bool,
    updater_pubkey: Option<&str>,
    updater_manifest_url: Option<&str>,
    os: &str,
    has_appimage_env: bool,
) -> bool {
    if is_debug {
        return false;
    }
    if !updater_pubkey.is_some_and(is_valid_updater_pubkey) {
        return false;
    }
    if !updater_manifest_url.is_some_and(is_allowed_updater_manifest_url) {
        return false;
    }
    platform_supports_in_app_update_for(os, has_appimage_env)
}

fn os_from_platform_key(platform_key: &str) -> String {
    if platform_key.starts_with("darwin-") {
        "macos".to_string()
    } else if platform_key.starts_with("windows-") {
        "windows".to_string()
    } else if platform_key.starts_with("linux-") {
        "linux".to_string()
    } else {
        platform_key
            .split('-')
            .next()
            .unwrap_or("unknown")
            .to_string()
    }
}

// ============================================================================
// SemVer Parsing & Comparison
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreIdent {
    Numeric(u64),
    AlphaNumeric(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::AlphaNumeric(a), Self::AlphaNumeric(b)) => a.cmp(b),
            // Per SemVer 2.0.0 §11.4.4, numeric identifiers have lower precedence than non-numeric.
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreIdent>,
}

impl SemVer {
    fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater, // stable > prerelease
                (false, true) => Ordering::Less,    // prerelease < stable
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                        let ord = a.cmp(b);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn normalize_version_str(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
}

fn parse_u64_ascii_digits(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let stripped = normalize_version_str(raw);
    if stripped.is_empty() {
        return None;
    }

    // Build metadata (`+...`) is ignored for version precedence per SemVer 2.0.0 §10.
    let without_build = match stripped.split_once('+') {
        Some((before, build)) => {
            if build.is_empty() {
                return None;
            }
            before
        }
        None => stripped,
    };

    let (core, pre_str) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };

    let mut parts = core.split('.');
    let major = parse_u64_ascii_digits(parts.next()?)?;
    let minor = parse_u64_ascii_digits(parts.next()?)?;
    let patch = parse_u64_ascii_digits(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }

    let mut pre = Vec::new();
    if let Some(p) = pre_str {
        if p.is_empty() {
            return None;
        }
        for ident in p.split('.') {
            if ident.is_empty()
                || !ident
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return None;
            }
            if let Some(n) = parse_u64_ascii_digits(ident) {
                pre.push(PreIdent::Numeric(n));
            } else {
                pre.push(PreIdent::AlphaNumeric(ident.to_string()));
            }
        }
    }

    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

/// Returns `true` if `candidate` represents a strictly newer release than `current`.
///
/// - Accepts optional leading `v`/`V` and trims surrounding whitespace.
/// - Includes prerelease candidates (e.g. `0.2.0-beta.1` is newer than `0.1.1`, while
///   `0.2.0-beta.1` is not newer than `0.2.0` per SemVer 2.0.0 precedence).
/// - Supports prerelease-to-prerelease and prerelease-to-stable upgrades cleanly.
/// - Never panics on malformed strings (returns `false`).
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    let Some(cand) = parse_semver(candidate) else {
        return false;
    };
    cand > cur
}

fn is_prerelease_version(raw: &str) -> bool {
    parse_semver(raw).is_some_and(|v| v.is_prerelease())
}

// ============================================================================
// Strict URL & Redirect Validation
// ============================================================================

fn has_traversal_segment(url: &Url) -> bool {
    if let Some(segments) = url.path_segments() {
        for seg in segments {
            let decoded = percent_decode_str(seg).decode_utf8_lossy();
            if decoded == ".." || decoded == "." || decoded.contains('/') || decoded.contains('\\')
            {
                return true;
            }
        }
    }
    false
}

fn is_github_locker_repo_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower == GITHUB_REPO_PATH_EXACT || lower.starts_with(GITHUB_REPO_PATH_PREFIX)
}

/// Validates a user-openable GitHub release or download asset URL.
///
/// Accepts ONLY `https://` URLs without credentials or non-standard ports on:
/// - `github.com` under `/dedding5351/locker/`
/// - `objects.githubusercontent.com`
/// - `release-assets.githubusercontent.com`
pub fn validate_release_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.chars().any(|c| c.is_control()) {
        return None;
    }

    let url = Url::parse(trimmed).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if !matches!(url.port(), None | Some(443)) {
        return None;
    }
    if has_traversal_segment(&url) {
        return None;
    }

    let host = url.host_str()?.to_ascii_lowercase();
    match host.as_str() {
        "github.com" => {
            if is_github_locker_repo_path(url.path()) {
                Some(url.to_string())
            } else {
                None
            }
        }
        "objects.githubusercontent.com" | "release-assets.githubusercontent.com" => {
            if url.path().len() > 1 && url.path().starts_with('/') {
                Some(url.to_string())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Returns `true` iff `raw` passes Locker's strict GitHub release / asset URL allowlist.
pub fn is_allowed_release_or_download_url(raw: &str) -> bool {
    validate_release_url(raw).is_some()
}

/// Validates redirect targets for the update checker HTTP client.
///
/// Permits ONLY `https://` on `github.com` (under `/dedding5351/locker/`),
/// `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, and `api.github.com`.
pub fn is_allowed_redirect_url(url: &Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if !matches!(url.port(), None | Some(443)) {
        return false;
    }
    if has_traversal_segment(url) {
        return false;
    }

    let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };

    match host.as_str() {
        "github.com" => is_github_locker_repo_path(url.path()),
        "objects.githubusercontent.com"
        | "release-assets.githubusercontent.com"
        | "api.github.com" => true,
        _ => false,
    }
}

fn is_loopback_http_url(url: &Url) -> bool {
    if url.scheme() != "http" {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    matches!(
        url.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
        Some("127.0.0.1") | Some("localhost") | Some("[::1]")
    )
}

fn is_allowed_fetch_url(url: &Url, allow_loopback_http: bool) -> bool {
    is_allowed_redirect_url(url) || (allow_loopback_http && is_loopback_http_url(url))
}

fn canonical_release_tag_url(tag_name: &str) -> String {
    let trimmed = tag_name.trim();
    if trimmed.is_empty() {
        return RELEASES_URL.to_string();
    }
    let encoded_tag = utf8_percent_encode(trimmed, TAG_SEGMENT_ENCODE_SET).to_string();
    let candidate = format!("{RELEASES_URL}/tag/{encoded_tag}");
    validate_release_url(&candidate).unwrap_or_else(|| RELEASES_URL.to_string())
}

/// Strictly validates a Tauri `updater.json` manifest endpoint URL.
///
/// Accepts ONLY `https://github.com/dedding5351/locker/releases/.../updater.json`:
/// - `https://github.com/dedding5351/locker/releases/latest/download/updater.json`
/// - `https://github.com/dedding5351/locker/releases/download/<tag>/updater.json`
///
/// Rejects HTTP, non-443 ports, credentials, traversal segments, query strings, fragments,
/// untrusted hosts/repos, and any filename other than `updater.json`.
pub fn validate_updater_manifest_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.chars().any(|c| c.is_control()) {
        return None;
    }

    let url = Url::parse(trimmed).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if !matches!(url.port(), None | Some(443)) {
        return None;
    }
    if url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    if has_traversal_segment(&url) {
        return None;
    }

    let host = url.host_str()?.to_ascii_lowercase();
    if host != "github.com" {
        return None;
    }

    let segments: Vec<&str> = url.path_segments()?.collect();
    if segments.len() != 6 {
        return None;
    }
    if !segments[0].eq_ignore_ascii_case(GITHUB_REPO_OWNER)
        || !segments[1].eq_ignore_ascii_case(GITHUB_REPO_NAME)
        || segments[2] != "releases"
        || segments[5] != "updater.json"
    {
        return None;
    }

    let valid_release_subpath = (segments[3] == "latest" && segments[4] == "download")
        || (segments[3] == "download" && !segments[4].is_empty());
    if !valid_release_subpath {
        return None;
    }

    Some(url.to_string())
}

/// Returns `true` iff `raw` is a trusted Locker GitHub Releases `updater.json` URL.
pub fn is_allowed_updater_manifest_url(raw: &str) -> bool {
    validate_updater_manifest_url(raw).is_some()
}

/// Constructs the canonical `updater.json` download URL for a specific release tag.
pub fn canonical_updater_manifest_url(tag_name: &str) -> Option<String> {
    let trimmed = tag_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let encoded_tag = utf8_percent_encode(trimmed, TAG_SEGMENT_ENCODE_SET).to_string();
    let candidate = format!("{RELEASES_URL}/download/{encoded_tag}/updater.json");
    validate_updater_manifest_url(&candidate)
}

// ============================================================================
// Upstream Response Schemas (Static Manifest + GitHub Releases API Fallback)
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatestManifest {
    #[serde(default, rename = "schemaVersion", alias = "schema_version")]
    _schema_version: Option<u32>,
    version: String,
    #[serde(default, alias = "tag_name")]
    tag_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(
        default,
        alias = "pub_date",
        alias = "publishedAt",
        alias = "published_at"
    )]
    pub_date: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default, alias = "release_url")]
    release_url: Option<String>,
    #[serde(default, alias = "checksums_url")]
    checksums_url: Option<String>,
    #[serde(
        default,
        alias = "updater_url",
        alias = "updaterManifestUrl",
        alias = "updater_manifest_url"
    )]
    updater_url: Option<String>,
    #[serde(default, alias = "is_signed")]
    is_signed: Option<bool>,
    #[serde(default, alias = "is_prerelease", alias = "prerelease")]
    is_prerelease: Option<bool>,
    #[serde(default)]
    platforms: HashMap<String, ManifestPlatformEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestAssetFields {
    url: String,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default, alias = "size_bytes")]
    size_bytes: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestPlatformEntry {
    #[serde(flatten)]
    asset: ManifestAssetFields,
    #[serde(default)]
    alternates: Vec<ManifestAssetFields>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseResponse {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
}

// ============================================================================
// Manifest & GitHub API Conversion Helpers
// ============================================================================

fn clean_opt_string(opt: Option<String>) -> Option<String> {
    opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn filename_from_url(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut segs| segs.next_back())
                .map(|s| percent_decode_str(s).decode_utf8_lossy().to_string())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Locker-installer".to_string())
}

fn infer_format_and_label(filename: &str) -> (String, String) {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".dmg") {
        ("dmg".to_string(), "macOS Installer (.dmg)".to_string())
    } else if lower.ends_with("-setup.exe") || lower.ends_with(".exe") {
        ("nsis".to_string(), "Windows Installer (.exe)".to_string())
    } else if lower.ends_with(".msi") {
        (
            "msi".to_string(),
            "Windows MSI Installer (.msi)".to_string(),
        )
    } else if lower.ends_with(".appimage") {
        ("appimage".to_string(), "Linux AppImage".to_string())
    } else if lower.ends_with(".deb") {
        ("deb".to_string(), "Debian / Ubuntu (.deb)".to_string())
    } else if lower.ends_with(".rpm") {
        ("rpm".to_string(), "Fedora / RPM (.rpm)".to_string())
    } else {
        let ext = filename
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "file".to_string());
        (ext, "Download Installer".to_string())
    }
}

fn build_manifest_asset(
    platform_key: &str,
    index: usize,
    asset: &ManifestAssetFields,
    recommended: bool,
) -> Option<ReleaseAssetOption> {
    let validated_url = validate_release_url(&asset.url)?;
    let filename = clean_opt_string(asset.filename.clone())
        .unwrap_or_else(|| filename_from_url(&validated_url));
    let (inferred_format, inferred_label) = infer_format_and_label(&filename);
    let format = clean_opt_string(asset.format.clone()).unwrap_or(inferred_format);
    let label = clean_opt_string(asset.label.clone()).unwrap_or(inferred_label);
    let id = if index == 0 {
        format!("{platform_key}-{format}")
    } else {
        format!("{platform_key}-{format}-{index}")
    };

    Some(ReleaseAssetOption {
        id,
        label,
        format,
        filename,
        url: validated_url,
        sha256: clean_opt_string(asset.sha256.clone()).map(|h| h.to_ascii_lowercase()),
        size_bytes: asset.size_bytes,
        recommended,
    })
}

fn parse_manifest_release_with_meta(
    bytes: &[u8],
    platform_key: &str,
) -> Result<(ReleaseInfo, bool), String> {
    let manifest: LatestManifest = serde_json::from_slice(bytes)
        .map_err(|_| "Release manifest could not be parsed.".to_string())?;

    let normalized_version = normalize_version_str(&manifest.version).to_string();
    if parse_semver(&normalized_version).is_none() {
        return Err("Release manifest contained an invalid version number.".to_string());
    }

    let tag_name =
        clean_opt_string(manifest.tag_name).unwrap_or_else(|| format!("v{normalized_version}"));
    let name =
        clean_opt_string(manifest.name).unwrap_or_else(|| format!("Locker v{normalized_version}"));
    let published_at = clean_opt_string(manifest.pub_date);
    let notes = manifest.notes.unwrap_or_default().trim().to_string();
    let release_url = clean_opt_string(manifest.release_url)
        .and_then(|u| validate_release_url(&u))
        .unwrap_or_else(|| canonical_release_tag_url(&tag_name));
    let checksums_url =
        clean_opt_string(manifest.checksums_url).and_then(|u| validate_release_url(&u));
    let raw_updater_url = clean_opt_string(manifest.updater_url);
    let had_explicit_updater_url = raw_updater_url.is_some();
    let updater_manifest_url = raw_updater_url.and_then(|u| validate_updater_manifest_url(&u));
    let is_signed = manifest.is_signed.unwrap_or(false);
    let is_prerelease =
        manifest.is_prerelease.unwrap_or(false) || is_prerelease_version(&normalized_version);

    let (recommended_asset, alternate_assets) =
        if let Some(entry) = manifest.platforms.get(platform_key) {
            let mut valid_assets = Vec::new();
            if let Some(primary) = build_manifest_asset(platform_key, 0, &entry.asset, true) {
                valid_assets.push(primary);
            }
            for (idx, alt) in entry.alternates.iter().enumerate() {
                if let Some(asset) = build_manifest_asset(platform_key, idx + 1, alt, false) {
                    valid_assets.push(asset);
                }
            }
            // If primary was dropped (e.g. invalid URL), promote the first valid alternate.
            if let Some(first) = valid_assets.first_mut() {
                first.recommended = true;
            }
            let mut iter = valid_assets.into_iter();
            let recommended = iter.next();
            let alternates: Vec<ReleaseAssetOption> = iter
                .map(|mut a| {
                    a.recommended = false;
                    a
                })
                .collect();
            (recommended, alternates)
        } else {
            (None, Vec::new())
        };

    Ok((
        ReleaseInfo {
            version: normalized_version,
            tag_name,
            name,
            published_at,
            notes,
            release_url,
            checksums_url,
            recommended_asset,
            alternate_assets,
            is_signed,
            is_prerelease,
            can_auto_install: false,
            updater_manifest_url,
        },
        had_explicit_updater_url,
    ))
}

fn parse_manifest_release(bytes: &[u8], platform_key: &str) -> Result<ReleaseInfo, String> {
    parse_manifest_release_with_meta(bytes, platform_key).map(|(release, _)| release)
}

struct SuffixRule {
    suffixes: &'static [&'static str],
    format: &'static str,
    label: &'static str,
}

fn github_asset_rules_for_platform(platform_key: &str) -> &'static [SuffixRule] {
    match platform_key {
        "darwin-aarch64" => &[SuffixRule {
            suffixes: &["_aarch64.dmg", "_arm64.dmg"],
            format: "dmg",
            label: "macOS Installer (.dmg)",
        }],
        "darwin-x86_64" => &[SuffixRule {
            suffixes: &["_x64.dmg", "_x86_64.dmg"],
            format: "dmg",
            label: "macOS Installer (.dmg)",
        }],
        "windows-x86_64" => &[
            SuffixRule {
                suffixes: &["_x64-setup.exe"],
                format: "nsis",
                label: "Windows Installer (.exe)",
            },
            SuffixRule {
                suffixes: &["_x64_en-us.msi", "_x64.msi"],
                format: "msi",
                label: "Windows MSI Installer (.msi)",
            },
        ],
        "linux-x86_64" => &[
            SuffixRule {
                suffixes: &["_amd64.appimage"],
                format: "appimage",
                label: "Linux AppImage",
            },
            SuffixRule {
                suffixes: &["_amd64.deb"],
                format: "deb",
                label: "Debian / Ubuntu (.deb)",
            },
            SuffixRule {
                suffixes: &[".x86_64.rpm"],
                format: "rpm",
                label: "Fedora / RPM (.rpm)",
            },
        ],
        _ => &[],
    }
}

struct ParsedGithubRelease {
    release: ReleaseInfo,
    semver: SemVer,
    prerelease: bool,
    manifest_asset_url: Option<String>,
}

fn parse_github_release_entry(
    gh: GithubReleaseResponse,
    platform_key: &str,
    allow_loopback_http: bool,
) -> Result<ParsedGithubRelease, String> {
    let tag_name = gh.tag_name.trim().to_string();
    let normalized_version = normalize_version_str(&tag_name).to_string();
    let Some(semver) = parse_semver(&normalized_version) else {
        return Err("GitHub release contained an invalid version tag.".to_string());
    };

    let name = clean_opt_string(gh.name).unwrap_or_else(|| format!("Locker v{normalized_version}"));
    let published_at = clean_opt_string(gh.published_at);
    let notes = gh.body.unwrap_or_default().trim().to_string();
    let release_url = clean_opt_string(gh.html_url)
        .and_then(|u| validate_release_url(&u))
        .unwrap_or_else(|| canonical_release_tag_url(&tag_name));

    let checksums_url = gh
        .assets
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case("SHA256SUMS.txt"))
        .and_then(|a| validate_release_url(&a.browser_download_url));

    let updater_manifest_url = gh
        .assets
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case("updater.json"))
        .and_then(|a| {
            validate_updater_manifest_url(&a.browser_download_url).or_else(|| {
                if is_allowed_release_or_download_url(&a.browser_download_url) {
                    canonical_updater_manifest_url(&tag_name)
                } else {
                    None
                }
            })
        });

    let manifest_asset_url = gh
        .assets
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case("latest.json"))
        .and_then(|a| {
            let trimmed = a.browser_download_url.trim();
            let parsed_url = Url::parse(trimmed).ok()?;
            if is_allowed_fetch_url(&parsed_url, allow_loopback_http) {
                Some(parsed_url.to_string())
            } else {
                None
            }
        });

    let rules = github_asset_rules_for_platform(platform_key);
    let mut matched_assets = Vec::new();

    for rule in rules {
        let matched = rule.suffixes.iter().find_map(|suffix| {
            gh.assets.iter().find(|asset| {
                asset.name.trim().to_ascii_lowercase().ends_with(suffix)
                    && is_allowed_release_or_download_url(&asset.browser_download_url)
            })
        });

        if let Some(asset) = matched {
            if let Some(valid_url) = validate_release_url(&asset.browser_download_url) {
                let is_first = matched_assets.is_empty();
                matched_assets.push(ReleaseAssetOption {
                    id: format!("{platform_key}-{}", rule.format),
                    label: rule.label.to_string(),
                    format: rule.format.to_string(),
                    filename: asset.name.trim().to_string(),
                    url: valid_url,
                    sha256: None,
                    size_bytes: asset.size,
                    recommended: is_first,
                });
            }
        }
    }

    let mut iter = matched_assets.into_iter();
    let recommended_asset = iter.next();
    let alternate_assets: Vec<ReleaseAssetOption> = iter.collect();
    let is_prerelease = gh.prerelease || semver.is_prerelease();

    Ok(ParsedGithubRelease {
        release: ReleaseInfo {
            version: normalized_version,
            tag_name,
            name,
            published_at,
            notes,
            release_url,
            checksums_url,
            recommended_asset,
            alternate_assets,
            is_signed: false,
            is_prerelease,
            can_auto_install: false,
            updater_manifest_url,
        },
        semver,
        prerelease: gh.prerelease,
        manifest_asset_url,
    })
}

#[cfg(test)]
fn parse_github_api_release(
    bytes: &[u8],
    platform_key: &str,
) -> Result<ParsedGithubRelease, String> {
    let gh: GithubReleaseResponse = serde_json::from_slice(bytes)
        .map_err(|_| "GitHub release metadata could not be parsed.".to_string())?;
    parse_github_release_entry(gh, platform_key, false)
}

/// Parses either a GitHub Releases list (`/repos/{owner}/{repo}/releases`, including prereleases)
/// or a single GitHub Release object, filtering out drafts and selecting the highest valid SemVer.
fn parse_github_api_releases_payload(
    bytes: &[u8],
    platform_key: &str,
    allow_loopback_http: bool,
) -> Result<Option<ParsedGithubRelease>, String> {
    if let Ok(list) = serde_json::from_slice::<Vec<GithubReleaseResponse>>(bytes) {
        let mut best: Option<ParsedGithubRelease> = None;
        for entry in list {
            if entry.draft {
                continue;
            }
            let Ok(parsed) = parse_github_release_entry(entry, platform_key, allow_loopback_http)
            else {
                continue;
            };
            let is_better = match best.as_ref() {
                None => true,
                Some(current_best) => parsed.semver > current_best.semver,
            };
            if is_better {
                best = Some(parsed);
            }
        }
        return Ok(best);
    }

    let single: GithubReleaseResponse = serde_json::from_slice(bytes)
        .map_err(|_| "GitHub release metadata could not be parsed.".to_string())?;
    if single.draft {
        return Ok(None);
    }
    parse_github_release_entry(single, platform_key, allow_loopback_http).map(Some)
}

// ============================================================================
// Dedicated Cookie-less HTTP Fetcher with Validated Redirects
// ============================================================================

fn build_updater_http_client(
    current_version: &str,
    allow_loopback_http: bool,
) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .cookie_store(false)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .user_agent(format!("Locker/{current_version}"))
        .https_only(!allow_loopback_http)
        .build()
        .map_err(|_| "Could not initialize the update check network client.".to_string())
}

enum FetchOutcome {
    Ok(Vec<u8>),
    NotFound,
    UntrustedRedirect(String),
    Error(String),
}

async fn read_bounded_body(mut response: reqwest::Response) -> Result<Vec<u8>, String> {
    if let Some(len) = response.content_length() {
        if len > MAX_RESPONSE_BYTES as u64 {
            return Err("Release metadata response exceeded the maximum allowed size.".to_string());
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Connection interrupted while reading release metadata.".to_string())?
    {
        if buf.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("Release metadata response exceeded the maximum allowed size.".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn friendly_reqwest_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "Update check timed out. Check your internet connection and try again.".to_string()
    } else if err.is_connect() {
        "Could not reach GitHub Releases. Check your internet connection and try again.".to_string()
    } else {
        "Could not check for updates right now. Please try again later.".to_string()
    }
}

async fn fetch_with_validated_redirects(
    client: &reqwest::Client,
    initial_url: &str,
    accept_header: &str,
    allow_loopback_http: bool,
) -> FetchOutcome {
    let mut current_url = match Url::parse(initial_url) {
        Ok(u) => u,
        Err(_) => return FetchOutcome::Error("Update endpoint URL is invalid.".to_string()),
    };

    if !is_allowed_fetch_url(&current_url, allow_loopback_http) {
        return FetchOutcome::Error("Update endpoint URL is not on an allowed host.".to_string());
    }

    for _hop in 0..=MAX_REDIRECT_HOPS {
        let mut req = client.get(current_url.clone());
        let host_is_api = current_url
            .host_str()
            .map(|h| h.eq_ignore_ascii_case("api.github.com"))
            .unwrap_or(false);
        let effective_accept = if host_is_api || allow_loopback_http {
            accept_header
        } else {
            "application/json"
        };
        req = req.header(ACCEPT, effective_accept);

        let response = match req.send().await {
            Ok(resp) => resp,
            Err(err) => return FetchOutcome::Error(friendly_reqwest_error(&err)),
        };

        let status = response.status();
        if matches!(
            status,
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            let Some(loc_raw) = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return FetchOutcome::Error(
                    "Release server returned an incomplete redirect response.".to_string(),
                );
            };
            let Ok(next_url) = current_url.join(loc_raw.trim()) else {
                return FetchOutcome::Error(
                    "Release server returned an invalid redirect URL.".to_string(),
                );
            };
            if !is_allowed_fetch_url(&next_url, allow_loopback_http) {
                tracing::warn!(
                    host = next_url.host_str().unwrap_or(""),
                    scheme = next_url.scheme(),
                    "Blocked untrusted redirect during update check"
                );
                return FetchOutcome::UntrustedRedirect(
                    "Update check blocked a redirect to an untrusted host.".to_string(),
                );
            }
            current_url = next_url;
            continue;
        }

        if status == StatusCode::NOT_FOUND {
            return FetchOutcome::NotFound;
        }

        if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
            return FetchOutcome::Error(
                "GitHub rate limit reached. Please try again later or open GitHub Releases directly."
                    .to_string(),
            );
        }

        if !status.is_success() {
            return FetchOutcome::Error(format!(
                "Update server returned HTTP {}. Please try again later.",
                status.as_u16()
            ));
        }

        return match read_bounded_body(response).await {
            Ok(bytes) => FetchOutcome::Ok(bytes),
            Err(msg) => FetchOutcome::Error(msg),
        };
    }

    FetchOutcome::Error("Update check encountered too many redirects.".to_string())
}

// ============================================================================
// Update Check Orchestration & 24-Hour Throttle
// ============================================================================

#[derive(Debug, Clone)]
pub struct UpdaterConfig {
    pub current_version: String,
    pub platform_key: String,
    pub manifest_url: String,
    pub github_api_url: String,
    pub now: DateTime<Utc>,
    pub is_debug: bool,
    pub os: String,
    pub has_appimage_env: bool,
    pub updater_pubkey: Option<String>,
    allow_loopback_http: bool,
}

impl UpdaterConfig {
    /// Production configuration pointing exclusively to Locker's GitHub Releases HTTPS endpoints.
    pub fn production() -> Self {
        Self::production_with_pubkey(configured_updater_pubkey())
    }

    /// Production configuration using an explicitly resolved updater public key (e.g. from Tauri's
    /// active runtime plugin config).
    pub fn production_with_pubkey(updater_pubkey: Option<String>) -> Self {
        let info = current_app_build_info();
        let has_appimage_env = std::env::var_os("APPIMAGE")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        Self {
            current_version: info.version,
            platform_key: info.platform_key,
            manifest_url: DEFAULT_MANIFEST_URL.to_string(),
            github_api_url: DEFAULT_GITHUB_API_RELEASES_URL.to_string(),
            now: Utc::now(),
            is_debug: info.is_debug,
            os: info.os,
            has_appimage_env,
            updater_pubkey,
            allow_loopback_http: false,
        }
    }

    /// Test-only configuration that permits hitting a local loopback `http://127.0.0.1:<port>`
    /// mock server while still strictly validating all returned download/release URLs and
    /// blocking any redirects to untrusted external hosts.
    pub fn for_loopback_test(
        current_version: impl Into<String>,
        platform_key: impl Into<String>,
        manifest_url: impl Into<String>,
        github_api_url: impl Into<String>,
        now: DateTime<Utc>,
    ) -> Self {
        let platform_key = platform_key.into();
        let os = os_from_platform_key(&platform_key);
        Self {
            current_version: current_version.into(),
            platform_key,
            manifest_url: manifest_url.into(),
            github_api_url: github_api_url.into(),
            now,
            is_debug: cfg!(debug_assertions),
            os,
            has_appimage_env: false,
            updater_pubkey: None,
            allow_loopback_http: true,
        }
    }
}

fn is_within_throttle_window(last_checked_iso: &str, now: DateTime<Utc>) -> bool {
    let Ok(parsed) = DateTime::parse_from_rfc3339(last_checked_iso.trim()) else {
        return false;
    };
    let elapsed = now.signed_duration_since(parsed.with_timezone(&Utc));
    elapsed >= chrono::Duration::zero()
        && elapsed < chrono::Duration::hours(UPDATE_CHECK_THROTTLE_HOURS)
}

fn error_result(
    current_version: &str,
    previous_checked_at: Option<String>,
    message: String,
) -> UpdateCheckResult {
    UpdateCheckResult {
        status: UpdateCheckStatus::Error,
        current_version: current_version.to_string(),
        checked_at: previous_checked_at,
        source: UpdateCheckSource::None,
        release: None,
        error: Some(message),
    }
}

enum ManifestFallback {
    Ok(Box<ReleaseInfo>),
    NotFound,
    UntrustedRedirect(String),
    Error(String),
}

async fn fetch_manifest_fallback(
    client: &reqwest::Client,
    manifest_url: &str,
    platform_key: &str,
    allow_loopback_http: bool,
) -> ManifestFallback {
    match fetch_with_validated_redirects(
        client,
        manifest_url,
        "application/json",
        allow_loopback_http,
    )
    .await
    {
        FetchOutcome::Ok(bytes) => match parse_manifest_release(&bytes, platform_key) {
            Ok(release) => ManifestFallback::Ok(Box::new(release)),
            Err(msg) => ManifestFallback::Error(msg),
        },
        FetchOutcome::NotFound => ManifestFallback::NotFound,
        FetchOutcome::UntrustedRedirect(msg) => ManifestFallback::UntrustedRedirect(msg),
        FetchOutcome::Error(msg) => ManifestFallback::Error(msg),
    }
}

/// Checks for Locker updates with zero telemetry, strict URL validation, 24-hour throttling,
/// GitHub Releases discovery (including pre-releases) with per-release `latest.json` manifest
/// enrichment, and static `/releases/latest/download/latest.json` fallback on API errors.
pub async fn check_for_updates(
    db: &Database,
    force: bool,
    config: &UpdaterConfig,
) -> LockerResult<UpdateCheckResult> {
    let settings = db.get_vault_settings()?;

    if !force {
        if !settings.auto_check_updates {
            return Ok(UpdateCheckResult {
                status: UpdateCheckStatus::Disabled,
                current_version: config.current_version.clone(),
                checked_at: settings.last_update_check_at,
                source: UpdateCheckSource::None,
                release: None,
                error: None,
            });
        }

        if let Some(ref last_checked) = settings.last_update_check_at {
            if is_within_throttle_window(last_checked, config.now) {
                return Ok(UpdateCheckResult {
                    status: UpdateCheckStatus::Throttled,
                    current_version: config.current_version.clone(),
                    checked_at: Some(last_checked.clone()),
                    source: UpdateCheckSource::None,
                    release: None,
                    error: None,
                });
            }
        }
    }

    let client =
        match build_updater_http_client(&config.current_version, config.allow_loopback_http) {
            Ok(c) => c,
            Err(msg) => {
                return Ok(error_result(
                    &config.current_version,
                    settings.last_update_check_at,
                    msg,
                ))
            }
        };

    let (source, release) = match fetch_with_validated_redirects(
        &client,
        &config.github_api_url,
        "application/vnd.github+json",
        config.allow_loopback_http,
    )
    .await
    {
        FetchOutcome::Ok(bytes) => {
            match parse_github_api_releases_payload(
                &bytes,
                &config.platform_key,
                config.allow_loopback_http,
            ) {
                Ok(Some(parsed)) => {
                    let mut resolved = None;
                    if is_newer_version(&config.current_version, &parsed.release.version) {
                        if let Some(ref asset_manifest_url) = parsed.manifest_asset_url {
                            match fetch_with_validated_redirects(
                                &client,
                                asset_manifest_url,
                                "application/json",
                                config.allow_loopback_http,
                            )
                            .await
                            {
                                FetchOutcome::Ok(manifest_bytes) => {
                                    if let Ok((mut manifest_release, had_explicit_updater_url)) =
                                        parse_manifest_release_with_meta(
                                            &manifest_bytes,
                                            &config.platform_key,
                                        )
                                    {
                                        manifest_release.is_prerelease = manifest_release
                                            .is_prerelease
                                            || parsed.prerelease
                                            || parsed.release.is_prerelease;
                                        if !had_explicit_updater_url
                                            && manifest_release.updater_manifest_url.is_none()
                                        {
                                            manifest_release.updater_manifest_url =
                                                parsed.release.updater_manifest_url.clone();
                                        }
                                        resolved =
                                            Some((UpdateCheckSource::Manifest, manifest_release));
                                    }
                                }
                                FetchOutcome::UntrustedRedirect(msg) => {
                                    return Ok(error_result(
                                        &config.current_version,
                                        settings.last_update_check_at,
                                        msg,
                                    ));
                                }
                                FetchOutcome::NotFound | FetchOutcome::Error(_) => {}
                            }
                        }
                    }
                    resolved.unwrap_or((UpdateCheckSource::GithubApi, parsed.release))
                }
                Ok(None) => {
                    match fetch_manifest_fallback(
                        &client,
                        &config.manifest_url,
                        &config.platform_key,
                        config.allow_loopback_http,
                    )
                    .await
                    {
                        ManifestFallback::Ok(manifest_release) => {
                            (UpdateCheckSource::Manifest, *manifest_release)
                        }
                        ManifestFallback::NotFound => {
                            return Ok(error_result(
                                &config.current_version,
                                settings.last_update_check_at,
                                "No published Locker releases were found on GitHub yet."
                                    .to_string(),
                            ));
                        }
                        ManifestFallback::UntrustedRedirect(msg) | ManifestFallback::Error(msg) => {
                            return Ok(error_result(
                                &config.current_version,
                                settings.last_update_check_at,
                                msg,
                            ));
                        }
                    }
                }
                Err(api_parse_err) => {
                    match fetch_manifest_fallback(
                        &client,
                        &config.manifest_url,
                        &config.platform_key,
                        config.allow_loopback_http,
                    )
                    .await
                    {
                        ManifestFallback::Ok(manifest_release) => {
                            (UpdateCheckSource::Manifest, *manifest_release)
                        }
                        ManifestFallback::UntrustedRedirect(msg) => {
                            return Ok(error_result(
                                &config.current_version,
                                settings.last_update_check_at,
                                msg,
                            ));
                        }
                        ManifestFallback::NotFound | ManifestFallback::Error(_) => {
                            return Ok(error_result(
                                &config.current_version,
                                settings.last_update_check_at,
                                api_parse_err,
                            ));
                        }
                    }
                }
            }
        }
        FetchOutcome::NotFound => {
            match fetch_manifest_fallback(
                &client,
                &config.manifest_url,
                &config.platform_key,
                config.allow_loopback_http,
            )
            .await
            {
                ManifestFallback::Ok(manifest_release) => {
                    (UpdateCheckSource::Manifest, *manifest_release)
                }
                ManifestFallback::NotFound => {
                    return Ok(error_result(
                        &config.current_version,
                        settings.last_update_check_at,
                        "No published Locker releases were found on GitHub yet.".to_string(),
                    ));
                }
                ManifestFallback::UntrustedRedirect(msg) | ManifestFallback::Error(msg) => {
                    return Ok(error_result(
                        &config.current_version,
                        settings.last_update_check_at,
                        msg,
                    ));
                }
            }
        }
        FetchOutcome::UntrustedRedirect(msg) => {
            return Ok(error_result(
                &config.current_version,
                settings.last_update_check_at,
                msg,
            ));
        }
        FetchOutcome::Error(api_err) => {
            // If api.github.com is rate-limited (e.g. shared campus NAT) or unreachable,
            // fall back to the static `/releases/latest/download/latest.json` endpoint.
            match fetch_manifest_fallback(
                &client,
                &config.manifest_url,
                &config.platform_key,
                config.allow_loopback_http,
            )
            .await
            {
                ManifestFallback::Ok(manifest_release) => {
                    (UpdateCheckSource::Manifest, *manifest_release)
                }
                ManifestFallback::UntrustedRedirect(msg) => {
                    return Ok(error_result(
                        &config.current_version,
                        settings.last_update_check_at,
                        msg,
                    ));
                }
                ManifestFallback::NotFound | ManifestFallback::Error(_) => {
                    return Ok(error_result(
                        &config.current_version,
                        settings.last_update_check_at,
                        api_err,
                    ));
                }
            }
        }
    };

    let checked_at = config
        .now
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    if let Err(err) = db.update_vault_settings(&VaultSettingsPatch {
        last_update_check_at: Some(Some(checked_at.clone())),
        ..Default::default()
    }) {
        tracing::warn!(error = %err, "Failed to persist last_update_check_at timestamp");
    }

    let mut release = release;
    let has_newer = is_newer_version(&config.current_version, &release.version);
    if has_newer {
        release.can_auto_install = compute_can_auto_install(
            config.is_debug,
            config.updater_pubkey.as_deref(),
            release.updater_manifest_url.as_deref(),
            &config.os,
            config.has_appimage_env,
        );
        Ok(UpdateCheckResult {
            status: UpdateCheckStatus::UpdateAvailable,
            current_version: config.current_version.clone(),
            checked_at: Some(checked_at),
            source,
            release: Some(release),
            error: None,
        })
    } else {
        Ok(UpdateCheckResult {
            status: UpdateCheckStatus::UpToDate,
            current_version: config.current_version.clone(),
            checked_at: Some(checked_at),
            source,
            release: None,
            error: None,
        })
    }
}

// ============================================================================
// Unit & Offline Axum Mock-Server Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::sync::{Arc, Mutex};

    use axum::extract::State as AxumState;
    use axum::http::header::{
        ACCEPT as AXUM_ACCEPT, AUTHORIZATION, COOKIE, SET_COOKIE, USER_AGENT,
    };
    use axum::http::{HeaderMap, HeaderValue, StatusCode as AxumStatus};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;
    use chrono::TimeZone;
    use serde_json::json;
    use tokio::net::TcpListener;

    #[test]
    fn build_info_maps_known_and_fallback_platforms_and_urls() {
        let mac_arm = build_app_info_for("0.1.0", "macos", "aarch64", false);
        assert_eq!(mac_arm.platform_key, "darwin-aarch64");
        assert_eq!(mac_arm.platform_label, "macOS (Apple Silicon)");
        assert_eq!(mac_arm.releases_url, RELEASES_URL);
        assert_eq!(mac_arm.changelog_url, CHANGELOG_URL);
        assert_eq!(mac_arm.security_policy_url, SECURITY_POLICY_URL);
        assert_eq!(mac_arm.notices_url, NOTICES_URL);
        assert!(!mac_arm.is_debug);

        let mac_intel = build_app_info_for("0.1.0", "macos", "x86_64", true);
        assert_eq!(mac_intel.platform_key, "darwin-x86_64");
        assert_eq!(mac_intel.platform_label, "macOS (Intel)");
        assert!(mac_intel.is_debug);

        let win = build_app_info_for("0.1.0", "windows", "x86_64", false);
        assert_eq!(win.platform_key, "windows-x86_64");
        assert_eq!(win.platform_label, "Windows (x64)");

        let linux = build_app_info_for("0.1.0", "linux", "x86_64", false);
        assert_eq!(linux.platform_key, "linux-x86_64");
        assert_eq!(linux.platform_label, "Linux (x64)");

        let fallback = build_app_info_for("0.1.0", "freebsd", "riscv64", false);
        assert_eq!(fallback.platform_key, "freebsd-riscv64");
        assert_eq!(fallback.platform_label, "freebsd (riscv64)");

        // Verify camelCase JSON contract
        let val = serde_json::to_value(&mac_arm).expect("serialize AppBuildInfo");
        assert_eq!(val["version"], "0.1.0");
        assert_eq!(val["platformKey"], "darwin-aarch64");
        assert_eq!(val["platformLabel"], "macOS (Apple Silicon)");
        assert_eq!(val["isDebug"], false);
        assert_eq!(val["releasesUrl"], RELEASES_URL);
        assert_eq!(val["changelogUrl"], CHANGELOG_URL);
        assert_eq!(val["securityPolicyUrl"], SECURITY_POLICY_URL);
        assert_eq!(val["noticesUrl"], NOTICES_URL);
    }

    #[test]
    fn semver_comparison_handles_prefixes_prereleases_and_malformed_inputs() {
        // Basic stable upgrades
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("v0.1.0", "V0.1.1"));
        assert!(is_newer_version("0.1.9", "0.1.10"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("0.1.0", "0.2.0+build.42"));

        // Same or older versions
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.1.0", "0.1.0+build.99"));

        // Prerelease candidates are included when strictly newer per SemVer 2.0.0
        assert!(is_newer_version("0.1.0", "0.2.0-beta.1"));
        assert!(is_newer_version("0.1.0", "1.0.0-rc.1"));
        assert!(is_newer_version("0.1.0", "v0.1.1-alpha"));
        assert!(!is_newer_version("0.2.0", "0.2.0-beta.1"));
        assert!(!is_newer_version("1.0.0", "1.0.0-rc.1"));

        // Prerelease current upgrades cleanly
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0-beta.2"));
        assert!(is_newer_version("0.2.0-beta.2", "0.2.0-beta.10"));
        assert!(is_newer_version("0.2.0-alpha.1", "0.2.0-beta.1"));
        assert!(is_newer_version("0.2.0-beta", "0.2.0-beta.1"));
        assert!(is_newer_version("0.2.0-1", "0.2.0-alpha"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.1-alpha.1"));
        assert!(!is_newer_version("0.2.0-beta.2", "0.2.0-beta.1"));
        assert!(!is_newer_version("0.2.0-beta.1", "0.2.0-beta.1"));
        assert!(!is_newer_version("0.2.0-beta.1", "0.1.9"));

        // Malformed inputs never panic and return false
        for bad in [
            "",
            "v",
            "abc",
            "0.1",
            "0.1.0.0",
            "0.-1.0",
            "0.1.0-",
            "0.1.0-beta..1",
            "0.1.0+",
            "9999999999999999999999999999.0.0",
        ] {
            assert!(!is_newer_version("0.1.0", bad), "candidate `{bad}`");
            assert!(!is_newer_version(bad, "0.2.0"), "current `{bad}`");
        }
    }

    #[test]
    fn strict_url_validator_enforces_https_and_trusted_github_hosts() {
        // Allowed URLs
        for allowed in [
            "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_aarch64.dmg",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
            "https://objects.githubusercontent.com/github-production-release-asset/asset-123?sig=ok",
            "https://release-assets.githubusercontent.com/github-production-release-asset/asset-456",
        ] {
            assert!(
                is_allowed_release_or_download_url(allowed),
                "expected allowed: {allowed}"
            );
        }

        // Rejected URLs
        for blocked in [
            "http://github.com/dedding5351/locker/releases/tag/v0.2.0",
            "https://github.com/other-owner/locker/releases/tag/v0.2.0",
            "https://github.com/dedding5351/locker-evil/releases/tag/v0.2.0",
            "https://github.com/dedding5351/locker/../../other/repo/releases/tag/v0.2.0",
            "https://github.com/dedding5351/locker/%2e%2e/%2e%2e/other/repo",
            "https://evil.example.com/dedding5351/locker/releases/download/v0.2.0/Locker.dmg",
            "https://github.com.evil.example/dedding5351/locker/releases/tag/v0.2.0",
            "https://user:pass@github.com/dedding5351/locker/releases/tag/v0.2.0",
            "https://github.com:8443/dedding5351/locker/releases/tag/v0.2.0",
            "https://api.github.com/repos/dedding5351/locker/releases/latest",
            "https://raw.githubusercontent.com/dedding5351/locker/main/latest.json",
            "https://objects.githubusercontent.com/",
            "javascript:alert(1)",
            "file:///Applications/Locker.app",
            "",
        ] {
            assert!(
                !is_allowed_release_or_download_url(blocked),
                "expected blocked: {blocked}"
            );
        }

        // Redirect allowlist additionally permits api.github.com over HTTPS
        assert!(is_allowed_redirect_url(
            &Url::parse("https://api.github.com/repos/dedding5351/locker/releases/latest").unwrap()
        ));
        assert!(is_allowed_redirect_url(
            &Url::parse("https://release-assets.githubusercontent.com/abc/latest.json").unwrap()
        ));
        assert!(!is_allowed_redirect_url(
            &Url::parse("http://api.github.com/repos/dedding5351/locker/releases/latest").unwrap()
        ));
        assert!(!is_allowed_redirect_url(
            &Url::parse("https://evil.example.com/latest.json").unwrap()
        ));
        assert!(!is_allowed_redirect_url(
            &Url::parse("https://github.com/other/repo/releases/latest/download/latest.json")
                .unwrap()
        ));
    }

    #[derive(Clone)]
    struct RecordedRequest {
        path: String,
        user_agent: Option<String>,
        accept: Option<String>,
        cookie: Option<String>,
        authorization: Option<String>,
    }

    struct MockReleaseServerState {
        manifest_status: AxumStatus,
        manifest_body: String,
        manifest_redirect: Option<String>,
        github_api_status: AxumStatus,
        github_api_body: String,
        requests: Mutex<Vec<RecordedRequest>>,
        hit_count: AtomicUsize,
        send_set_cookie: bool,
    }

    async fn spawn_mock_server(state: Arc<MockReleaseServerState>) -> String {
        let app =
            Router::new()
                .route(
                    "/latest.json",
                    get(
                        |AxumState(st): AxumState<Arc<MockReleaseServerState>>,
                         headers: HeaderMap| async move {
                            record_req(&st, "/latest.json", &headers);
                            if let Some(ref target) = st.manifest_redirect {
                                return Response::builder()
                                    .status(AxumStatus::FOUND)
                                    .header(LOCATION, target)
                                    .body(axum::body::Body::empty())
                                    .unwrap();
                            }
                            let mut builder = Response::builder()
                                .status(st.manifest_status)
                                .header("content-type", "application/json");
                            if st.send_set_cookie {
                                builder = builder.header(
                                    SET_COOKIE,
                                    HeaderValue::from_static(
                                        "tracker=should_never_be_stored; Path=/",
                                    ),
                                );
                            }
                            builder
                                .body(axum::body::Body::from(st.manifest_body.clone()))
                                .unwrap()
                        },
                    ),
                )
                .route(
                    "/redirected/latest.json",
                    get(
                        |AxumState(st): AxumState<Arc<MockReleaseServerState>>,
                         headers: HeaderMap| async move {
                            record_req(&st, "/redirected/latest.json", &headers);
                            (
                                st.manifest_status,
                                [("content-type", "application/json")],
                                st.manifest_body.clone(),
                            )
                                .into_response()
                        },
                    ),
                )
                .route(
                    "/api/releases/latest",
                    get(
                        |AxumState(st): AxumState<Arc<MockReleaseServerState>>,
                         headers: HeaderMap| async move {
                            record_req(&st, "/api/releases/latest", &headers);
                            (
                                st.github_api_status,
                                [("content-type", "application/json")],
                                st.github_api_body.clone(),
                            )
                                .into_response()
                        },
                    ),
                )
                .route(
                    "/api/releases",
                    get(
                        |AxumState(st): AxumState<Arc<MockReleaseServerState>>,
                         headers: HeaderMap| async move {
                            record_req(&st, "/api/releases", &headers);
                            (
                                st.github_api_status,
                                [("content-type", "application/json")],
                                st.github_api_body.clone(),
                            )
                                .into_response()
                        },
                    ),
                )
                .with_state(state);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback port");
        let addr = listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve mock");
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    fn record_req(st: &MockReleaseServerState, path: &str, headers: &HeaderMap) {
        st.hit_count.fetch_add(1, AtomicOrdering::SeqCst);
        let get_str = |name| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(ToString::to_string)
        };
        st.requests.lock().unwrap().push(RecordedRequest {
            path: path.to_string(),
            user_agent: get_str(USER_AGENT),
            accept: get_str(AXUM_ACCEPT),
            cookie: get_str(COOKIE),
            authorization: get_str(AUTHORIZATION),
        });
    }

    #[tokio::test]
    async fn manifest_update_available_resolves_platform_assets_and_persists_checked_at() {
        let manifest = json!({
            "schemaVersion": 1,
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "name": "Locker v0.2.0",
            "pubDate": "2026-12-03T18:00:00Z",
            "notes": "## Added\n- In-app update notifications",
            "releaseUrl": "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
            "checksumsUrl": "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
            "isSigned": false,
            "platforms": {
                "windows-x86_64": {
                    "url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_x64-setup.exe",
                    "filename": "Locker_0.2.0_x64-setup.exe",
                    "label": "Windows Installer (.exe)",
                    "format": "nsis",
                    "sha256": "ABCDEF1234",
                    "sizeBytes": 42000000,
                    "alternates": [
                        {
                            "url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_x64_en-US.msi",
                            "filename": "Locker_0.2.0_x64_en-US.msi",
                            "label": "Windows MSI Installer (.msi)",
                            "format": "msi",
                            "sha256": "9999aaaa",
                            "sizeBytes": 45000000
                        }
                    ]
                }
            }
        });

        let server_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: manifest.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: true,
        });
        let base = spawn_mock_server(Arc::clone(&server_state)).await;

        let db = Database::open_in_memory().expect("db");
        let now = Utc.with_ymd_and_hms(2026, 12, 3, 21, 0, 0).unwrap();
        let cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "windows-x86_64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases/latest"),
            now,
        );

        let result = check_for_updates(&db, false, &cfg).await.expect("check");
        assert_eq!(result.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(result.source, UpdateCheckSource::Manifest);
        assert_eq!(result.current_version, "0.1.0");
        assert_eq!(result.checked_at.as_deref(), Some("2026-12-03T21:00:00Z"));
        assert!(result.error.is_none());

        let rel = result.release.expect("release payload");
        assert_eq!(rel.version, "0.2.0");
        assert_eq!(rel.tag_name, "v0.2.0");
        assert_eq!(rel.name, "Locker v0.2.0");
        assert_eq!(rel.published_at.as_deref(), Some("2026-12-03T18:00:00Z"));
        assert!(!rel.is_signed);
        assert_eq!(
            rel.checksums_url.as_deref(),
            Some("https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt")
        );

        let rec = rel.recommended_asset.expect("recommended asset");
        assert_eq!(rec.filename, "Locker_0.2.0_x64-setup.exe");
        assert_eq!(rec.format, "nsis");
        assert_eq!(rec.sha256.as_deref(), Some("abcdef1234"));
        assert_eq!(rec.size_bytes, Some(42000000));
        assert!(rec.recommended);

        assert_eq!(rel.alternate_assets.len(), 1);
        assert_eq!(
            rel.alternate_assets[0].filename,
            "Locker_0.2.0_x64_en-US.msi"
        );
        assert!(!rel.alternate_assets[0].recommended);

        // Persisted last_update_check_at in SQLite
        let persisted = db.get_vault_settings().expect("settings");
        assert_eq!(
            persisted.last_update_check_at.as_deref(),
            Some("2026-12-03T21:00:00Z")
        );

        // Verify zero-telemetry headers and cookie-less behavior on a forced re-check
        let _ = check_for_updates(&db, true, &cfg)
            .await
            .expect("force check");
        let reqs = server_state.requests.lock().unwrap();
        assert_eq!(reqs.len(), 4);
        for req in reqs.iter() {
            assert_eq!(req.user_agent.as_deref(), Some("Locker/0.1.0"));
            assert!(req.cookie.is_none(), "cookie must never be sent");
            assert!(req.authorization.is_none(), "auth must never be sent");
        }
    }

    #[tokio::test]
    async fn github_api_maps_assets_by_suffix_when_manifest_asset_is_absent() {
        let gh_body = json!([
            {
                "tag_name": "v0.3.0",
                "name": "Locker v0.3.0",
                "body": "Release notes from GitHub API",
                "html_url": "https://github.com/dedding5351/locker/releases/tag/v0.3.0",
                "published_at": "2026-12-04T10:00:00Z",
                "draft": false,
                "prerelease": false,
                "assets": [
                    {
                        "name": "Locker_0.3.0_amd64.deb",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.3.0/Locker_0.3.0_amd64.deb",
                        "size": 21000000
                    },
                    {
                        "name": "Locker_0.3.0_amd64.AppImage",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.3.0/Locker_0.3.0_amd64.AppImage",
                        "size": 25000000
                    },
                    {
                        "name": "Locker-0.3.0-1.x86_64.rpm",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.3.0/Locker-0.3.0-1.x86_64.rpm",
                        "size": 22000000
                    },
                    {
                        "name": "SHA256SUMS.txt",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.3.0/SHA256SUMS.txt",
                        "size": 512
                    }
                ]
            }
        ]);

        let server_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::NOT_FOUND,
            manifest_body: "Not Found".into(),
            manifest_redirect: None,
            github_api_status: AxumStatus::OK,
            github_api_body: gh_body.to_string(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let base = spawn_mock_server(Arc::clone(&server_state)).await;

        let db = Database::open_in_memory().expect("db");
        let now = Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap();
        let cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "linux-x86_64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases"),
            now,
        );

        let result = check_for_updates(&db, false, &cfg).await.expect("check");
        assert_eq!(result.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(result.source, UpdateCheckSource::GithubApi);
        let rel = result.release.expect("release");
        assert_eq!(rel.version, "0.3.0");
        assert!(!rel.is_prerelease);
        assert_eq!(
            rel.checksums_url.as_deref(),
            Some("https://github.com/dedding5351/locker/releases/download/v0.3.0/SHA256SUMS.txt")
        );
        // AppImage is prioritized first for linux-x86_64, with .deb and .rpm as alternates
        let rec = rel.recommended_asset.expect("recommended");
        assert_eq!(rec.format, "appimage");
        assert_eq!(rec.filename, "Locker_0.3.0_amd64.AppImage");
        assert!(rec.recommended);
        assert_eq!(rel.alternate_assets.len(), 2);
        assert_eq!(rel.alternate_assets[0].format, "deb");
        assert_eq!(rel.alternate_assets[1].format, "rpm");

        // Verify Accept header on GitHub API request
        let reqs = server_state.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].path, "/api/releases");
        assert_eq!(
            reqs[0].accept.as_deref(),
            Some("application/vnd.github+json")
        );
    }

    #[tokio::test]
    async fn github_releases_list_discovers_prereleases_ignores_drafts_and_loads_release_manifest()
    {
        let manifest_body = json!({
            "schemaVersion": 1,
            "version": "0.1.2",
            "tagName": "v0.1.2",
            "name": "Locker v0.1.2",
            "pubDate": "2026-12-04T11:20:00Z",
            "notes": "### Fixed\n- Sync FD resilience",
            "releaseUrl": "https://github.com/dedding5351/locker/releases/tag/v0.1.2",
            "checksumsUrl": "https://github.com/dedding5351/locker/releases/download/v0.1.2/SHA256SUMS.txt",
            "isSigned": false,
            "platforms": {
                "darwin-aarch64": {
                    "url": "https://github.com/dedding5351/locker/releases/download/v0.1.2/Locker_0.1.2_aarch64.dmg",
                    "filename": "Locker_0.1.2_aarch64.dmg",
                    "label": "macOS Installer (.dmg)",
                    "format": "dmg",
                    "sha256": "deadbeef1234",
                    "sizeBytes": 13000000,
                    "alternates": []
                }
            }
        });

        let server_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: manifest_body.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::OK,
            github_api_body: "[]".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let base = spawn_mock_server(Arc::clone(&server_state)).await;

        let releases_json = json!([
            {
                "tag_name": "v0.9.0",
                "name": "Draft Future Release",
                "draft": true,
                "prerelease": false,
                "assets": []
            },
            {
                "tag_name": "v0.1.2",
                "name": "Locker v0.1.2",
                "body": "API notes",
                "html_url": "https://github.com/dedding5351/locker/releases/tag/v0.1.2",
                "published_at": "2026-12-04T11:16:12Z",
                "draft": false,
                "prerelease": true,
                "assets": [
                    {
                        "name": "latest.json",
                        "browser_download_url": format!("{base}/latest.json"),
                        "size": 1024
                    },
                    {
                        "name": "Locker_0.1.2_aarch64.dmg",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.1.2/Locker_0.1.2_aarch64.dmg",
                        "size": 13000000
                    }
                ]
            },
            {
                "tag_name": "v0.1.1",
                "name": "Locker v0.1.1",
                "draft": false,
                "prerelease": true,
                "assets": []
            }
        ]);

        // Update mock server state with the releases payload referencing the loopback manifest URL
        let live_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: manifest_body.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::OK,
            github_api_body: releases_json.to_string(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let live_base = spawn_mock_server(Arc::clone(&live_state)).await;
        // Re-point the latest.json asset URL to live_base so it hits live_state's /latest.json
        let live_releases = releases_json.to_string().replace(&base, &live_base);
        let final_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: manifest_body.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::OK,
            github_api_body: live_releases,
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let final_base = spawn_mock_server(Arc::clone(&final_state)).await;
        // Note: final_state's github_api_body points to live_base/latest.json which serves manifest_body.

        let db = Database::open_in_memory().expect("db");
        let now = Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap();
        let cfg = UpdaterConfig::for_loopback_test(
            "0.1.1",
            "darwin-aarch64",
            format!("{final_base}/latest.json"),
            format!("{final_base}/api/releases"),
            now,
        );

        let result = check_for_updates(&db, true, &cfg).await.expect("check");
        assert_eq!(result.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(result.source, UpdateCheckSource::Manifest);
        let rel = result.release.expect("release");
        assert_eq!(rel.version, "0.1.2");
        assert!(
            rel.is_prerelease,
            "GitHub prerelease flag must propagate onto manifest-enriched release"
        );
        assert_eq!(rel.notes, "### Fixed\n- Sync FD resilience");
        let rec = rel.recommended_asset.expect("recommended");
        assert_eq!(rec.filename, "Locker_0.1.2_aarch64.dmg");
        assert_eq!(rec.sha256.as_deref(), Some("deadbeef1234"));
    }

    #[tokio::test]
    async fn github_api_rate_limit_falls_back_to_static_manifest_when_available() {
        let manifest = json!({
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "platforms": {}
        });
        let server_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: manifest.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::TOO_MANY_REQUESTS,
            github_api_body: r#"{"message":"API rate limit exceeded"}"#.into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let base = spawn_mock_server(Arc::clone(&server_state)).await;
        let db = Database::open_in_memory().expect("db");
        let cfg = UpdaterConfig::for_loopback_test(
            "0.1.1",
            "darwin-aarch64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases"),
            Utc::now(),
        );

        let res = check_for_updates(&db, true, &cfg).await.expect("check");
        assert_eq!(res.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(res.source, UpdateCheckSource::Manifest);
        assert_eq!(res.release.unwrap().version, "0.2.0");
    }

    #[tokio::test]
    async fn throttle_and_auto_check_disabled_make_zero_network_requests() {
        let server_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::NOT_FOUND,
            manifest_body: "Not Found".into(),
            manifest_redirect: None,
            github_api_status: AxumStatus::OK,
            github_api_body: json!([{
                "tag_name": "v0.2.0",
                "draft": false,
                "prerelease": false,
                "assets": []
            }])
            .to_string(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let base = spawn_mock_server(Arc::clone(&server_state)).await;
        let db = Database::open_in_memory().expect("db");

        // 1. auto_check_updates = false -> Disabled, ZERO HTTP hits when force == false
        db.update_vault_settings(&VaultSettingsPatch {
            auto_check_updates: Some(false),
            ..Default::default()
        })
        .expect("disable auto check");

        let t0 = Utc.with_ymd_and_hms(2026, 12, 3, 12, 0, 0).unwrap();
        let cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases/latest"),
            t0,
        );
        let disabled = check_for_updates(&db, false, &cfg).await.expect("check");
        assert_eq!(disabled.status, UpdateCheckStatus::Disabled);
        assert_eq!(disabled.source, UpdateCheckSource::None);
        assert_eq!(server_state.hit_count.load(AtomicOrdering::SeqCst), 0);

        // 2. Manual force == true bypasses disabled setting and records last_update_check_at
        let forced = check_for_updates(&db, true, &cfg).await.expect("force");
        assert_eq!(forced.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(server_state.hit_count.load(AtomicOrdering::SeqCst), 1);

        // 3. Re-enable auto_check_updates; 6 hours later -> Throttled, ZERO new HTTP hits
        db.update_vault_settings(&VaultSettingsPatch {
            auto_check_updates: Some(true),
            ..Default::default()
        })
        .expect("re-enable");

        let t_plus_6h = t0 + chrono::Duration::hours(6);
        let cfg_6h = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases/latest"),
            t_plus_6h,
        );
        let throttled = check_for_updates(&db, false, &cfg_6h)
            .await
            .expect("throttled");
        assert_eq!(throttled.status, UpdateCheckStatus::Throttled);
        assert_eq!(throttled.source, UpdateCheckSource::None);
        assert_eq!(
            throttled.checked_at.as_deref(),
            Some("2026-12-03T12:00:00Z")
        );
        assert_eq!(server_state.hit_count.load(AtomicOrdering::SeqCst), 1);

        // 4. 25 hours later -> Throttle expired, performs live check
        let t_plus_25h = t0 + chrono::Duration::hours(25);
        let cfg_25h = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases/latest"),
            t_plus_25h,
        );
        let live = check_for_updates(&db, false, &cfg_25h)
            .await
            .expect("live after 25h");
        assert_eq!(live.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(live.checked_at.as_deref(), Some("2026-12-04T13:00:00Z"));
        assert_eq!(server_state.hit_count.load(AtomicOrdering::SeqCst), 2);
    }

    #[tokio::test]
    async fn invalid_asset_and_release_urls_are_dropped_or_sanitized() {
        let manifest = json!({
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "releaseUrl": "https://evil.example.com/phish",
            "checksumsUrl": "http://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
            "platforms": {
                "darwin-aarch64": {
                    "url": "https://evil.example.com/Locker.dmg",
                    "filename": "Locker_0.2.0_aarch64.dmg",
                    "alternates": [
                        {
                            "url": "https://release-assets.githubusercontent.com/github-production-release-asset/safe-dmg",
                            "filename": "Locker_0.2.0_aarch64.dmg",
                            "label": "macOS Installer (.dmg)",
                            "format": "dmg"
                        },
                        {
                            "url": "https://github.com/otheruser/locker/releases/download/v0.2.0/bad.dmg",
                            "filename": "bad.dmg"
                        }
                    ]
                }
            }
        });

        let server_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: manifest.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let base = spawn_mock_server(Arc::clone(&server_state)).await;
        let db = Database::open_in_memory().expect("db");
        let cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{base}/latest.json"),
            format!("{base}/api/releases/latest"),
            Utc::now(),
        );

        let result = check_for_updates(&db, true, &cfg).await.expect("check");
        assert_eq!(result.status, UpdateCheckStatus::UpdateAvailable);
        let rel = result.release.expect("release");
        // Untrusted releaseUrl replaced with canonical GitHub tag URL; HTTP checksumsUrl dropped
        assert_eq!(
            rel.release_url,
            "https://github.com/dedding5351/locker/releases/tag/v0.2.0"
        );
        assert!(rel.checksums_url.is_none());
        // Malicious primary dropped; valid CDN alternate promoted to recommended; wrong-owner alternate dropped
        let rec = rel.recommended_asset.expect("promoted valid alternate");
        assert_eq!(
            rec.url,
            "https://release-assets.githubusercontent.com/github-production-release-asset/safe-dmg"
        );
        assert!(rec.recommended);
        assert!(rel.alternate_assets.is_empty());
    }

    #[tokio::test]
    async fn untrusted_redirects_are_blocked_while_allowed_redirects_succeed() {
        let db = Database::open_in_memory().expect("db");

        // 1. Redirect to untrusted external host -> Error (does NOT overwrite last_update_check_at)
        let evil_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: "{}".into(),
            manifest_redirect: Some("https://evil.example.com/latest.json".into()),
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let evil_base = spawn_mock_server(evil_state).await;
        let evil_cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{evil_base}/latest.json"),
            format!("{evil_base}/api/releases/latest"),
            Utc::now(),
        );
        let evil_res = check_for_updates(&db, true, &evil_cfg)
            .await
            .expect("error result, not panic");
        assert_eq!(evil_res.status, UpdateCheckStatus::Error);
        assert!(evil_res
            .error
            .as_deref()
            .unwrap_or("")
            .contains("untrusted host"));
        assert!(db
            .get_vault_settings()
            .unwrap()
            .last_update_check_at
            .is_none());

        // 2. Valid redirect -> UpToDate when candidate matches current version
        let ok_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: json!({ "version": "0.1.0", "platforms": {} }).to_string(),
            manifest_redirect: Some("/redirected/latest.json".into()),
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let ok_base = spawn_mock_server(ok_state).await;
        let ok_cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{ok_base}/latest.json"),
            format!("{ok_base}/api/releases/latest"),
            Utc::now(),
        );
        let ok_res = check_for_updates(&db, true, &ok_cfg).await.expect("ok");
        assert_eq!(ok_res.status, UpdateCheckStatus::UpToDate);
        assert_eq!(ok_res.source, UpdateCheckSource::Manifest);
        assert!(ok_res.release.is_none());
        assert!(ok_res.checked_at.is_some());
    }

    #[tokio::test]
    async fn prerelease_supported_and_error_states_do_not_overwrite_checked_at() {
        let db = Database::open_in_memory().expect("db");
        let t0 = Utc.with_ymd_and_hms(2026, 12, 3, 21, 0, 0).unwrap();

        // 1. Prerelease candidate in latest.json with snake_case `pub_date` -> UpdateAvailable with is_prerelease = true
        let pre_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: json!({
                "version": "0.2.0-beta.1",
                "pub_date": "2026-12-03T19:00:00Z",
                "platforms": {}
            })
            .to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let pre_base = spawn_mock_server(pre_state).await;
        let pre_cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{pre_base}/latest.json"),
            format!("{pre_base}/api/releases"),
            t0,
        );
        let pre_res = check_for_updates(&db, true, &pre_cfg).await.expect("pre");
        assert_eq!(pre_res.status, UpdateCheckStatus::UpdateAvailable);
        assert_eq!(pre_res.source, UpdateCheckSource::Manifest);
        let pre_rel = pre_res.release.expect("prerelease payload");
        assert_eq!(pre_rel.version, "0.2.0-beta.1");
        assert!(pre_rel.is_prerelease);
        assert_eq!(pre_res.checked_at.as_deref(), Some("2026-12-03T21:00:00Z"));

        // 1b. Same prerelease candidate is NOT offered to stable 0.2.0 (SemVer 2.0.0: 0.2.0 > 0.2.0-beta.1)
        let stable_cfg = UpdaterConfig::for_loopback_test(
            "0.2.0",
            "darwin-aarch64",
            format!("{pre_base}/latest.json"),
            format!("{pre_base}/api/releases"),
            t0,
        );
        let stable_res = check_for_updates(&db, true, &stable_cfg)
            .await
            .expect("stable");
        assert_eq!(stable_res.status, UpdateCheckStatus::UpToDate);
        assert!(stable_res.release.is_none());

        // 2. Malformed JSON -> Error, preserves previous checkedAt (does NOT overwrite it)
        let bad_json_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: "{not valid json".into(),
            manifest_redirect: None,
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let bad_base = spawn_mock_server(bad_json_state).await;
        let bad_cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{bad_base}/latest.json"),
            format!("{bad_base}/api/releases"),
            t0 + chrono::Duration::hours(2),
        );
        let bad_res = check_for_updates(&db, true, &bad_cfg).await.expect("err");
        assert_eq!(bad_res.status, UpdateCheckStatus::Error);
        assert_eq!(bad_res.source, UpdateCheckSource::None);
        assert!(bad_res.error.is_some());
        assert_eq!(bad_res.checked_at.as_deref(), Some("2026-12-03T21:00:00Z"));

        // 3. GitHub API rate limit (429) with manifest 404 -> clean rate-limit error message
        let rl_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::NOT_FOUND,
            manifest_body: "Not Found".into(),
            manifest_redirect: None,
            github_api_status: AxumStatus::TOO_MANY_REQUESTS,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let rl_base = spawn_mock_server(rl_state).await;
        let rl_cfg = UpdaterConfig::for_loopback_test(
            "0.1.0",
            "darwin-aarch64",
            format!("{rl_base}/latest.json"),
            format!("{rl_base}/api/releases"),
            t0 + chrono::Duration::hours(3),
        );
        let rl_res = check_for_updates(&db, true, &rl_cfg).await.expect("rl");
        assert_eq!(rl_res.status, UpdateCheckStatus::Error);
        assert!(rl_res
            .error
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("rate limit"));
    }

    #[test]
    fn github_api_parser_maps_macos_and_windows_suffixes_and_serializes_exact_contract() {
        let gh_payload = json!({
            "tag_name": "v0.2.0",
            "name": "Locker v0.2.0",
            "body": "Notes",
            "html_url": "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
            "published_at": "2026-12-03T20:00:00Z",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "Locker_0.2.0_aarch64.dmg",
                    "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_aarch64.dmg",
                    "size": 15000000
                },
                {
                    "name": "Locker_0.2.0_x64.dmg",
                    "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_x64.dmg",
                    "size": 16000000
                },
                {
                    "name": "Locker_0.2.0_x64-setup.exe",
                    "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_x64-setup.exe",
                    "size": 17000000
                },
                {
                    "name": "Locker_0.2.0_x64_en-US.msi",
                    "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_x64_en-US.msi",
                    "size": 18000000
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
                    "size": 400
                }
            ]
        })
        .to_string();

        let mac_arm = parse_github_api_release(gh_payload.as_bytes(), "darwin-aarch64")
            .expect("mac arm")
            .release;
        assert_eq!(
            mac_arm.recommended_asset.as_ref().unwrap().filename,
            "Locker_0.2.0_aarch64.dmg"
        );
        assert!(mac_arm.alternate_assets.is_empty());

        let mac_x64 = parse_github_api_release(gh_payload.as_bytes(), "darwin-x86_64")
            .expect("mac x64")
            .release;
        assert_eq!(
            mac_x64.recommended_asset.as_ref().unwrap().filename,
            "Locker_0.2.0_x64.dmg"
        );

        let win = parse_github_api_release(gh_payload.as_bytes(), "windows-x86_64")
            .expect("win")
            .release;
        assert_eq!(
            win.recommended_asset.as_ref().unwrap().filename,
            "Locker_0.2.0_x64-setup.exe"
        );
        assert_eq!(win.alternate_assets.len(), 1);
        assert_eq!(
            win.alternate_assets[0].filename,
            "Locker_0.2.0_x64_en-US.msi"
        );

        // Verify exact camelCase IPC JSON contract for UpdateCheckResult
        let result = UpdateCheckResult {
            status: UpdateCheckStatus::UpdateAvailable,
            current_version: "0.1.0".into(),
            checked_at: Some("2026-12-03T21:00:00Z".into()),
            source: UpdateCheckSource::GithubApi,
            release: Some(win),
            error: None,
        };
        let v = serde_json::to_value(&result).expect("serialize UpdateCheckResult");
        assert_eq!(v["status"], "update_available");
        assert_eq!(v["currentVersion"], "0.1.0");
        assert_eq!(v["checkedAt"], "2026-12-03T21:00:00Z");
        assert_eq!(v["source"], "github_api");
        assert!(v["error"].is_null());
        assert_eq!(v["release"]["version"], "0.2.0");
        assert_eq!(v["release"]["tagName"], "v0.2.0");
        assert_eq!(v["release"]["name"], "Locker v0.2.0");
        assert_eq!(v["release"]["publishedAt"], "2026-12-03T20:00:00Z");
        assert_eq!(v["release"]["notes"], "Notes");
        assert_eq!(
            v["release"]["releaseUrl"],
            "https://github.com/dedding5351/locker/releases/tag/v0.2.0"
        );
        assert_eq!(
            v["release"]["checksumsUrl"],
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt"
        );
        assert_eq!(v["release"]["isSigned"], false);
        assert_eq!(v["release"]["isPrerelease"], false);
        assert_eq!(v["release"]["canAutoInstall"], false);
        assert!(v["release"]["updaterManifestUrl"].is_null());
        assert_eq!(
            v["release"]["recommendedAsset"]["filename"],
            "Locker_0.2.0_x64-setup.exe"
        );
        assert_eq!(v["release"]["recommendedAsset"]["sizeBytes"], 17000000);
        assert_eq!(v["release"]["recommendedAsset"]["recommended"], true);
        assert_eq!(
            v["release"]["alternateAssets"][0]["filename"],
            "Locker_0.2.0_x64_en-US.msi"
        );
        assert_eq!(v["release"]["alternateAssets"][0]["recommended"], false);
    }

    fn encode_test_base64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = chunk[0];
            let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
            let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(b2 & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    fn sample_valid_minisign_pubkey() -> String {
        let pub_file = concat!(
            "untrusted comment: minisign public key: F9B4A1C2D3E4F506\n",
            "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n"
        );
        encode_test_base64(pub_file.as_bytes())
    }

    #[test]
    fn updater_manifest_url_allowlist_validates_strict_github_release_paths() {
        for allowed in [
            "https://github.com/dedding5351/locker/releases/latest/download/updater.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0-beta.1/updater.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0%2Bbuild.1/updater.json",
            "https://GitHub.com/Dedding5351/Locker/releases/download/v0.2.0/updater.json",
        ] {
            assert!(
                is_allowed_updater_manifest_url(allowed),
                "expected allowed updater manifest URL: {allowed}"
            );
        }

        for blocked in [
            "http://github.com/dedding5351/locker/releases/latest/download/updater.json",
            "http://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "https://evil.example.com/dedding5351/locker/releases/latest/download/updater.json",
            "https://github.com.evil.example/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "https://objects.githubusercontent.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "https://release-assets.githubusercontent.com/github-production-release-asset/updater.json",
            "https://api.github.com/repos/dedding5351/locker/releases/latest/download/updater.json",
            "https://raw.githubusercontent.com/dedding5351/locker/main/updater.json",
            "https://github.com/other/locker/releases/download/v0.2.0/updater.json",
            "https://github.com/dedding5351/locker-evil/releases/download/v0.2.0/updater.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/latest.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json.exe",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/UPDATER.JSON",
            "https://github.com/dedding5351/locker/releases/tag/v0.2.0/updater.json",
            "https://github.com/dedding5351/locker/releases/download//updater.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/sub/updater.json",
            "https://github.com/dedding5351/locker/releases/updater.json",
            "https://github.com/dedding5351/locker/releases/download/%2e%2e/updater.json",
            "https://github.com/dedding5351/locker/releases/download/../updater.json",
            "https://github.com/dedding5351/locker/releases/download/./updater.json",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json?foo=bar",
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json#frag",
            "https://user:pass@github.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "https://github.com:8443/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "javascript:alert(1)",
            "file:///tmp/updater.json",
            "",
            "   ",
        ] {
            assert!(
                !is_allowed_updater_manifest_url(blocked),
                "expected blocked updater manifest URL: {blocked}"
            );
        }

        assert_eq!(
            canonical_updater_manifest_url("v0.2.0").as_deref(),
            Some("https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json")
        );
        assert_eq!(
            canonical_updater_manifest_url("v0.2.0-beta.1").as_deref(),
            Some(
                "https://github.com/dedding5351/locker/releases/download/v0.2.0-beta.1/updater.json"
            )
        );
        assert!(canonical_updater_manifest_url("").is_none());
        assert!(canonical_updater_manifest_url("   ").is_none());
        assert!(canonical_updater_manifest_url("..").is_none());
    }

    #[test]
    fn updater_pubkey_validator_accepts_valid_minisign_and_rejects_placeholders_and_malformed() {
        let valid_ed = sample_valid_minisign_pubkey();
        assert!(is_valid_updater_pubkey(&valid_ed));

        // Prehashed algorithm tag ("ED" = 0x45, 0x44) with non-zero 32-byte key
        let mut raw_prehashed = vec![0x45u8, 0x44];
        raw_prehashed.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        raw_prehashed.extend_from_slice(&[0xAB; 32]);
        let valid_prehashed = encode_test_base64(
            format!(
                "untrusted comment: minisign public key: 0102030405060708\n{}\n",
                encode_test_base64(&raw_prehashed)
            )
            .as_bytes(),
        );
        assert!(is_valid_updater_pubkey(&valid_prehashed));

        // All-zero 32-byte Ed25519 key must be rejected
        let mut raw_zero_key = vec![0x45u8, 0x64];
        raw_zero_key.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        raw_zero_key.extend_from_slice(&[0u8; 32]);
        let zero_key_pub = encode_test_base64(
            format!(
                "untrusted comment: minisign public key: 0102030405060708\n{}\n",
                encode_test_base64(&raw_zero_key)
            )
            .as_bytes(),
        );
        assert!(!is_valid_updater_pubkey(&zero_key_pub));

        // Wrong algorithm tag
        let mut raw_bad_alg = vec![0x00u8, 0x00];
        raw_bad_alg.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        raw_bad_alg.extend_from_slice(&[0xCD; 32]);
        let bad_alg_pub = encode_test_base64(
            format!(
                "untrusted comment: minisign public key: 0102030405060708\n{}\n",
                encode_test_base64(&raw_bad_alg)
            )
            .as_bytes(),
        );
        assert!(!is_valid_updater_pubkey(&bad_alg_pub));

        // Wrong raw key length (41 bytes instead of 42)
        let mut raw_short = vec![0x45u8, 0x64];
        raw_short.extend_from_slice(&[0x11; 39]);
        let short_pub = encode_test_base64(
            format!(
                "untrusted comment: minisign public key: short\n{}\n",
                encode_test_base64(&raw_short)
            )
            .as_bytes(),
        );
        assert!(!is_valid_updater_pubkey(&short_pub));

        // Placeholder marker inside decoded comment
        let placeholder_comment = encode_test_base64(
            b"untrusted comment: PLACEHOLDER key\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n",
        );
        assert!(!is_valid_updater_pubkey(&placeholder_comment));

        // Missing untrusted comment header
        let no_comment = encode_test_base64(
            b"not a comment\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n",
        );
        assert!(!is_valid_updater_pubkey(&no_comment));

        // Extra unexpected third line
        let extra_line = encode_test_base64(
            b"untrusted comment: minisign public key: test\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\nextra\n",
        );
        assert!(!is_valid_updater_pubkey(&extra_line));

        // Non-UTF8 base64 payload
        let non_utf8 = encode_test_base64(&[0xFF, 0xFE, 0xFD, 0xFC]);
        assert!(!is_valid_updater_pubkey(&non_utf8));

        for bad in [
            "",
            "   ",
            "<ED25519_PUBLIC_KEY>",
            "REPLACE_WITH_ED25519_PUBLIC_KEY",
            "PLACEHOLDER",
            "not-valid-base64!!!",
            "untrusted comment: raw non-base64\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
        ] {
            assert!(!is_valid_updater_pubkey(bad), "expected invalid pubkey: {bad}");
        }

        // Checked-in tauri.conf.json must parse cleanly without panicking.
        let _ = configured_updater_pubkey();
    }

    #[test]
    fn can_auto_install_enforces_release_build_pubkey_manifest_url_and_platform_matrix() {
        let valid_pubkey = sample_valid_minisign_pubkey();
        let valid_url =
            "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json";

        // Release + valid pubkey + valid updater.json + supported platforms -> true
        assert!(compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some(valid_url),
            "macos",
            false,
        ));
        assert!(compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some(valid_url),
            "windows",
            false,
        ));
        assert!(compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some(valid_url),
            "linux",
            true,
        ));

        // Linux without APPIMAGE (e.g. .deb / .rpm) -> false
        assert!(!compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some(valid_url),
            "linux",
            false,
        ));

        // Unsupported OS -> false
        assert!(!compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some(valid_url),
            "freebsd",
            true,
        ));

        // Debug build -> always false even when everything else is valid
        assert!(!compute_can_auto_install(
            true,
            Some(&valid_pubkey),
            Some(valid_url),
            "macos",
            false,
        ));

        // Missing or invalid/placeholder pubkey -> false
        assert!(!compute_can_auto_install(
            false,
            None,
            Some(valid_url),
            "macos",
            false,
        ));
        assert!(!compute_can_auto_install(
            false,
            Some(""),
            Some(valid_url),
            "macos",
            false,
        ));
        assert!(!compute_can_auto_install(
            false,
            Some("<ED25519_PUBLIC_KEY>"),
            Some(valid_url),
            "macos",
            false,
        ));

        // Missing or untrusted updater_manifest_url -> false
        assert!(!compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            None,
            "macos",
            false,
        ));
        assert!(!compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some("https://evil.example.com/updater.json"),
            "macos",
            false,
        ));
        assert!(!compute_can_auto_install(
            false,
            Some(&valid_pubkey),
            Some("https://github.com/dedding5351/locker/releases/download/v0.2.0/latest.json"),
            "macos",
            false,
        ));
    }

    #[tokio::test]
    async fn backward_compatible_latest_json_and_updater_url_resolution() {
        let valid_pubkey = sample_valid_minisign_pubkey();
        let db = Database::open_in_memory().expect("db");
        let now = Utc.with_ymd_and_hms(2026, 12, 5, 18, 0, 0).unwrap();

        // 1. Legacy v0.1.3 latest.json WITHOUT updaterUrl -> parses cleanly, canAutoInstall = false
        let legacy_manifest = json!({
            "schemaVersion": 1,
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "name": "Locker v0.2.0",
            "pubDate": "2026-12-05T10:00:00Z",
            "notes": "Legacy manifest notes",
            "releaseUrl": "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
            "checksumsUrl": "https://github.com/dedding5351/locker/releases/download/v0.2.0/SHA256SUMS.txt",
            "isSigned": false,
            "platforms": {
                "darwin-aarch64": {
                    "url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_aarch64.dmg",
                    "filename": "Locker_0.2.0_aarch64.dmg"
                }
            }
        });
        let legacy_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: legacy_manifest.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let legacy_base = spawn_mock_server(legacy_state).await;
        let mut legacy_cfg = UpdaterConfig::for_loopback_test(
            "0.1.3",
            "darwin-aarch64",
            format!("{legacy_base}/latest.json"),
            format!("{legacy_base}/api/releases"),
            now,
        );
        legacy_cfg.is_debug = false;
        legacy_cfg.updater_pubkey = Some(valid_pubkey.clone());

        let legacy_res = check_for_updates(&db, true, &legacy_cfg)
            .await
            .expect("legacy check");
        let legacy_rel = legacy_res.release.expect("legacy release");
        assert!(legacy_rel.updater_manifest_url.is_none());
        assert!(!legacy_rel.can_auto_install);

        // 2. Modern latest.json WITH trusted updaterUrl -> canAutoInstall = true on release macOS
        let modern_manifest = json!({
            "schemaVersion": 1,
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "updaterUrl": "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "platforms": {
                "darwin-aarch64": {
                    "url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_aarch64.dmg",
                    "filename": "Locker_0.2.0_aarch64.dmg"
                }
            }
        });
        let modern_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::OK,
            manifest_body: modern_manifest.to_string(),
            manifest_redirect: None,
            github_api_status: AxumStatus::NOT_FOUND,
            github_api_body: "{}".into(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let modern_base = spawn_mock_server(modern_state).await;
        let mut modern_cfg = UpdaterConfig::for_loopback_test(
            "0.1.3",
            "darwin-aarch64",
            format!("{modern_base}/latest.json"),
            format!("{modern_base}/api/releases"),
            now,
        );
        modern_cfg.is_debug = false;
        modern_cfg.updater_pubkey = Some(valid_pubkey.clone());

        let modern_res = check_for_updates(&db, true, &modern_cfg)
            .await
            .expect("modern check");
        let modern_rel = modern_res.release.expect("modern release");
        assert_eq!(
            modern_rel.updater_manifest_url.as_deref(),
            Some("https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json")
        );
        assert!(modern_rel.can_auto_install);

        // Same manifest in debug build -> updater_manifest_url still populated, but canAutoInstall = false
        modern_cfg.is_debug = true;
        let debug_res = check_for_updates(&db, true, &modern_cfg)
            .await
            .expect("debug check");
        let debug_rel = debug_res.release.expect("debug release");
        assert_eq!(
            debug_rel.updater_manifest_url.as_deref(),
            Some("https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json")
        );
        assert!(!debug_rel.can_auto_install);

        // 3. Manifest with untrusted updaterUrl -> dropped to None and canAutoInstall = false
        let evil_manifest = json!({
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "updaterUrl": "https://evil.example.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
            "platforms": {}
        });
        let evil_parsed =
            parse_manifest_release(evil_manifest.to_string().as_bytes(), "darwin-aarch64")
                .expect("parse evil manifest");
        assert!(evil_parsed.updater_manifest_url.is_none());
        assert!(!evil_parsed.can_auto_install);

        // 4. GitHub Releases API release WITH updater.json asset -> populates updaterManifestUrl
        //    and propagates it even when latest.json enrichment omits updaterUrl
        let gh_with_updater = json!([
            {
                "tag_name": "v0.2.0",
                "name": "Locker v0.2.0",
                "draft": false,
                "prerelease": false,
                "assets": [
                    {
                        "name": "latest.json",
                        "browser_download_url": format!("{legacy_base}/latest.json"),
                        "size": 512
                    },
                    {
                        "name": "updater.json",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json",
                        "size": 1024
                    },
                    {
                        "name": "Locker_0.2.0_amd64.AppImage",
                        "browser_download_url": "https://github.com/dedding5351/locker/releases/download/v0.2.0/Locker_0.2.0_amd64.AppImage",
                        "size": 25000000
                    }
                ]
            }
        ]);
        let gh_state = Arc::new(MockReleaseServerState {
            manifest_status: AxumStatus::NOT_FOUND,
            manifest_body: "Not Found".into(),
            manifest_redirect: None,
            github_api_status: AxumStatus::OK,
            github_api_body: gh_with_updater.to_string(),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
            send_set_cookie: false,
        });
        let gh_base = spawn_mock_server(gh_state).await;
        let mut linux_appimage_cfg = UpdaterConfig::for_loopback_test(
            "0.1.3",
            "linux-x86_64",
            format!("{gh_base}/latest.json"),
            format!("{gh_base}/api/releases"),
            now,
        );
        linux_appimage_cfg.is_debug = false;
        linux_appimage_cfg.has_appimage_env = true;
        linux_appimage_cfg.updater_pubkey = Some(valid_pubkey.clone());

        let linux_res = check_for_updates(&db, true, &linux_appimage_cfg)
            .await
            .expect("linux appimage check");
        assert_eq!(linux_res.source, UpdateCheckSource::Manifest);
        let linux_rel = linux_res.release.expect("linux release");
        assert_eq!(
            linux_rel.updater_manifest_url.as_deref(),
            Some("https://github.com/dedding5351/locker/releases/download/v0.2.0/updater.json")
        );
        assert!(linux_rel.can_auto_install);

        // Without APPIMAGE env on Linux -> canAutoInstall = false
        linux_appimage_cfg.has_appimage_env = false;
        let linux_deb_res = check_for_updates(&db, true, &linux_appimage_cfg)
            .await
            .expect("linux deb check");
        assert!(!linux_deb_res.release.unwrap().can_auto_install);

        // 5. Verify serde backward compatibility + UpdateInstallProgress camelCase contract
        let legacy_release_json = json!({
            "version": "0.2.0",
            "tagName": "v0.2.0",
            "name": "Locker v0.2.0",
            "publishedAt": null,
            "notes": "",
            "releaseUrl": "https://github.com/dedding5351/locker/releases/tag/v0.2.0",
            "checksumsUrl": null,
            "recommendedAsset": null,
            "alternateAssets": [],
            "isSigned": false
        });
        let decoded_legacy: ReleaseInfo =
            serde_json::from_value(legacy_release_json).expect("deserialize legacy ReleaseInfo");
        assert!(!decoded_legacy.can_auto_install);
        assert!(decoded_legacy.updater_manifest_url.is_none());

        let progress = UpdateInstallProgress {
            phase: "downloading".to_string(),
            downloaded_bytes: 1_048_576,
            total_bytes: Some(14_680_064),
        };
        let progress_json =
            serde_json::to_value(&progress).expect("serialize UpdateInstallProgress");
        assert_eq!(EVENT_UPDATE_PROGRESS, "locker://update-progress");
        assert_eq!(progress_json["phase"], "downloading");
        assert_eq!(progress_json["downloadedBytes"], 1_048_576);
        assert_eq!(progress_json["totalBytes"], 14_680_064);
    }
}
