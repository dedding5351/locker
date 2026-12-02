use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::models::LinkedResourceStatus;

/// Default upper bound on same-prefix documents extracted from an external course website TOC page.
pub const DEFAULT_COURSE_SITE_MAX_LINKS: usize = 50;

/// Configuration for the 4-tier Deep Link Harvester.
///
/// `allow_loopback_for_tests` MUST remain `false` in production so SSRF protections
/// strictly block `127.0.0.0/8`, `::1`, and `localhost`.
#[derive(Debug, Clone)]
pub struct HarvesterConfig {
    pub harvest_external_pdfs: bool,
    pub harvest_web_articles: bool,
    pub harvest_course_site_pdfs: bool,
    pub max_external_file_mb: u32,
    pub save_html_on_disk: bool,
    pub allow_loopback_for_tests: bool,
    pub per_host_concurrency: usize,
    pub global_concurrency: usize,
    pub connect_timeout_secs: u64,
    pub body_timeout_secs: u64,
    pub max_image_bytes: u64,
    pub max_article_images_bytes: u64,
    pub max_redirects: usize,
    pub user_agent: String,
}

impl Default for HarvesterConfig {
    fn default() -> Self {
        Self {
            harvest_external_pdfs: true,
            harvest_web_articles: true,
            harvest_course_site_pdfs: true,
            max_external_file_mb: 100,
            save_html_on_disk: false,
            allow_loopback_for_tests: false,
            per_host_concurrency: 2,
            global_concurrency: 4,
            connect_timeout_secs: 15,
            body_timeout_secs: 60,
            max_image_bytes: 5 * 1024 * 1024,
            max_article_images_bytes: 20 * 1024 * 1024,
            max_redirects: 8,
            user_agent: "Locker/0.1 (Academic Course Archiver)".to_string(),
        }
    }
}

impl HarvesterConfig {
    /// Maximum external file download size in bytes.
    pub fn max_external_file_bytes(&self) -> u64 {
        u64::from(self.max_external_file_mb.max(1)) * 1024 * 1024
    }
}

/// Reason why a URL or resolved network address was rejected by the SSRF guard.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SsrfRejection {
    #[error("Invalid URL: {0}")]
    InvalidUrl(String),
    #[error("Unsupported URL scheme `{0}` (only http and https are allowed)")]
    UnsupportedScheme(String),
    #[error("URL is missing a host")]
    MissingHost,
    #[error("Host `{0}` is blocked by SSRF policy")]
    BlockedHost(String),
    #[error("IP address `{0}` is in a private, loopback, link-local, or reserved range")]
    BlockedIp(IpAddr),
    #[error("DNS resolution failed for `{host}`: {reason}")]
    DnsResolutionFailed { host: String, reason: String },
}

/// Recognized Canvas-internal link targets (Tier 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanvasLinkKind {
    File {
        course_id: Option<i64>,
        file_id: i64,
        verifier: Option<String>,
    },
    Page {
        course_id: i64,
        slug: String,
    },
    Assignment {
        course_id: i64,
        assignment_id: i64,
    },
    Discussion {
        course_id: i64,
        topic_id: i64,
    },
    Other,
}

/// High-level external academic platform / media classification for URLs and Canvas tool labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedPlatformKind {
    Gradescope,
    #[serde(rename = "github")]
    GitHub,
    EdDiscussion,
    Piazza,
    GoogleDrive,
    OneDrive,
    #[serde(rename = "new_quizzes")]
    CanvasNewQuizzes,
    #[serde(rename = "hbsp")]
    HarvardBusinessPublishing,
    VideoStream,
    Courseware,
    Other,
}

impl DetectedPlatformKind {
    /// Canonical snake_case identifier matching Locker's DB (`course_external_tools.platform_kind`)
    /// and frontend `ExternalPlatformKind` DTOs.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gradescope => "gradescope",
            Self::GitHub => "github",
            Self::EdDiscussion => "ed_discussion",
            Self::Piazza => "piazza",
            Self::GoogleDrive => "google_drive",
            Self::OneDrive => "onedrive",
            Self::CanvasNewQuizzes => "new_quizzes",
            Self::HarvardBusinessPublishing => "hbsp",
            Self::VideoStream => "video_stream",
            Self::Courseware => "courseware",
            Self::Other => "other",
        }
    }
}

/// Output of pre-fetch 4-tier URL classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlClassification {
    /// Tier 1: belongs to the configured Canvas institution (or Instructure file path).
    CanvasInternal { canvas_kind: CanvasLinkKind },
    /// Tier 2: direct downloadable external document or canonicalized public cloud/academic file.
    ExternalFile {
        canonical_download_url: Option<String>,
        extension_hint: Option<String>,
    },
    /// Tier 3: candidate public web article (`text/html`).
    WebArticle,
    /// Tier 4: immediately classified bookmark (streaming video embed or external academic platform).
    Bookmark {
        status: LinkedResourceStatus,
        reason: String,
        platform_hint: Option<DetectedPlatformKind>,
        is_external_platform: bool,
    },
}

/// Known video / lecture capture streaming hosts immediately classified as Tier 4 media embeds.
pub const STREAMING_MEDIA_DOMAINS: &[&str] = &[
    "panopto.com",
    "kaltura.com",
    "echo360.org",
    "echo360.com",
    "zoom.us",
    "youtube.com",
    "youtu.be",
    "vimeo.com",
    "instructuremedia.com",
    "mediasite.com",
];

/// Known external academic platforms, Q&A boards, courseware, and LTI tools immediately classified
/// as Tier 4 external-platform bookmarks (distinct from video/streaming embeds).
pub const EXTERNAL_PLATFORM_DOMAINS: &[&str] = &[
    "gradescope.com",
    "piazza.com",
    "edstem.org",
    "campuswire.com",
    "perusall.com",
    "kahoot.it",
    "services.hbsp.harvard.edu",
    "pollev.com",
    "slack.com",
    "qualtrics.com",
    "honorlock.com",
    "vocareum.com",
    "prairielearn.com",
    "webassign.net",
    "pearson.com",
    "mheducation.com",
    "zybooks.com",
    "turnitin.com",
    "voicethread.com",
    "catme.org",
];

/// Direct document extensions classified as Tier 2 (`ExternalFile`).
pub const EXTERNAL_FILE_EXTENSIONS: &[&str] = &[
    "pdf", "pptx", "ppt", "docx", "doc", "xlsx", "xls", "csv", "tsv", "ipynb", "zip", "txt", "md",
    "rtf", "epub",
];

/// Document extensions eligible for bounded 2-hop same-prefix extraction from external course sites.
pub const COURSE_SITE_DOCUMENT_EXTENSIONS: &[&str] = &[
    "pdf", "pptx", "ppt", "docx", "xlsx", "ipynb", "zip", "csv", "txt", "md",
];

/// Additional common source-code / config / academic doc extensions eligible for
/// public GitHub `/blob/{ref}/{path}` -> `raw.githubusercontent.com` canonicalization.
const GITHUB_RAW_EXTRA_EXTENSIONS: &[&str] = &[
    "rs", "py", "js", "ts", "tsx", "jsx", "java", "c", "cc", "cpp", "h", "hpp", "go", "rb", "sh",
    "bash", "zsh", "sql", "json", "yaml", "yml", "toml", "xml", "html", "htm", "css", "scss",
    "tex", "bib", "r", "m", "jl", "scala", "kt", "swift", "cs", "php", "pl", "lua", "cfg", "ini",
    "conf", "rst", "org",
];

/// Cloud storage / document hosts whose HTML responses on download/share URLs are error/login shells
/// rather than archival web articles.
pub const CLOUD_STORAGE_DOMAINS: &[&str] = &[
    "sharepoint.com",
    "onedrive.live.com",
    "1drv.ms",
    "box.com",
    "box.net",
    "dropbox.com",
    "drive.google.com",
    "docs.google.com",
    "drive.usercontent.google.com",
];

/// Known academic/news paywall domains used as a secondary signal alongside low extracted text.
const KNOWN_PAYWALL_DOMAINS: &[&str] = &[
    "nytimes.com",
    "wsj.com",
    "ft.com",
    "economist.com",
    "bloomberg.com",
    "washingtonpost.com",
    "jstor.org",
    "sciencedirect.com",
    "link.springer.com",
    "springer.com",
    "ieeexplore.ieee.org",
    "dl.acm.org",
    "nature.com",
    "tandfonline.com",
    "onlinelibrary.wiley.com",
    "proquest.com",
    "academic.oup.com",
    "cambridge.org",
];

/// Normalizes a URL by stripping its fragment, lowercasing scheme/host, and dropping default ports.
pub fn normalize_url(raw: &str) -> Result<Url, SsrfRejection> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SsrfRejection::InvalidUrl("empty URL".to_string()));
    }
    let mut parsed = Url::parse(trimmed).map_err(|e| SsrfRejection::InvalidUrl(e.to_string()))?;
    parsed.set_fragment(None);

    // Strip redundant explicit default ports so http://a.com:80/x == http://a.com/x
    match (parsed.scheme(), parsed.port()) {
        ("http", Some(80)) | ("https", Some(443)) => {
            let _ = parsed.set_port(None);
        }
        _ => {}
    }

    Ok(parsed)
}

/// Computes the deterministic SQLite primary key for a `linked_resources` row:
/// SHA-256 hex digest of `"{course_id}:{normalized_url}"`.
pub fn compute_resource_id(course_id: i64, normalized_url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{course_id}:{normalized_url}").as_bytes());
    hex::encode(hasher.finalize())
}

/// Returns the lowercase host domain for display (stripping leading `www.`).
pub fn extract_domain(raw_url: &str) -> Option<String> {
    let url = Url::parse(raw_url.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

/// Checks whether `host` equals `domain` or is a subdomain of `domain` (case-insensitive).
pub fn host_matches_domain(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    if host == domain {
        return true;
    }
    host.ends_with(&format!(".{domain}"))
}

/// Checks whether an IPv4 address is globally routable / allowed under Locker's SSRF policy.
fn is_ipv4_allowed(ip: Ipv4Addr, allow_loopback_for_tests: bool) -> bool {
    if ip.is_loopback() {
        return allow_loopback_for_tests;
    }

    let [a, b, _, _] = ip.octets();

    // Unspecified / "this network" (0.0.0.0/8)
    if a == 0 || ip.is_unspecified() {
        return false;
    }
    // RFC 1918 private ranges (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16)
    if ip.is_private() {
        return false;
    }
    // Link-local / cloud metadata (169.254.0.0/16)
    if ip.is_link_local() {
        return false;
    }
    // Carrier-Grade NAT / Shared Address Space (100.64.0.0/10)
    if a == 100 && (64..=127).contains(&b) {
        return false;
    }
    // Multicast (224.0.0.0/4) and Broadcast (255.255.255.255)
    if ip.is_multicast() || ip.is_broadcast() {
        return false;
    }
    // Documentation ranges (192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24)
    if ip.is_documentation() {
        return false;
    }
    // IETF Protocol Assignments (192.0.0.0/24) & Benchmarking (198.18.0.0/15) & Reserved (240.0.0.0/4)
    if (a == 192 && b == 0) || (a == 198 && (b == 18 || b == 19)) || a >= 240 {
        return false;
    }

    true
}

/// Checks whether an IPv6 address is globally routable / allowed under Locker's SSRF policy.
fn is_ipv6_allowed(ip: Ipv6Addr, allow_loopback_for_tests: bool) -> bool {
    if ip.is_loopback() {
        return allow_loopback_for_tests;
    }
    if ip.is_unspecified() || ip.is_multicast() {
        return false;
    }

    // Handle IPv4-mapped IPv6 addresses (e.g. ::ffff:127.0.0.1, ::ffff:169.254.169.254)
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_ipv4_allowed(v4, allow_loopback_for_tests);
    }

    // Handle deprecated IPv4-compatible IPv6 addresses (::a.b.c.d)
    let segments = ip.segments();
    if segments[0..6] == [0, 0, 0, 0, 0, 0] {
        if let Some(v4) = ip.to_ipv4() {
            return is_ipv4_allowed(v4, allow_loopback_for_tests);
        }
    }

    let first = segments[0];
    // Unique Local Addresses (fc00::/7)
    if (first & 0xfe00) == 0xfc00 {
        return false;
    }
    // Link-Local Unicast (fe80::/10)
    if (first & 0xffc0) == 0xfe80 {
        return false;
    }
    // Deprecated Site-Local (fec0::/10)
    if (first & 0xffc0) == 0xfec0 {
        return false;
    }
    // Documentation (2001:db8::/32)
    if first == 0x2001 && segments[1] == 0x0db8 {
        return false;
    }

    true
}

/// Returns `true` if `ip` is permitted as an outbound destination by the SSRF guard.
pub fn is_ip_allowed(ip: IpAddr, allow_loopback_for_tests: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_ipv4_allowed(v4, allow_loopback_for_tests),
        IpAddr::V6(v6) => is_ipv6_allowed(v6, allow_loopback_for_tests),
    }
}

/// Validates a parsed URL syntactically against SSRF rules (scheme, host, literal IP).
pub fn validate_parsed_external_url(
    url: &Url,
    config: &HarvesterConfig,
) -> Result<(), SsrfRejection> {
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(SsrfRejection::UnsupportedScheme(other.to_string())),
    }

    let host = url.host().ok_or(SsrfRejection::MissingHost)?;
    match host {
        Host::Ipv4(v4) => {
            if !is_ipv4_allowed(v4, config.allow_loopback_for_tests) {
                return Err(SsrfRejection::BlockedIp(IpAddr::V4(v4)));
            }
        }
        Host::Ipv6(v6) => {
            if !is_ipv6_allowed(v6, config.allow_loopback_for_tests) {
                return Err(SsrfRejection::BlockedIp(IpAddr::V6(v6)));
            }
        }
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty() {
                return Err(SsrfRejection::MissingHost);
            }
            if lower == "localhost" || lower.ends_with(".localhost") {
                if !config.allow_loopback_for_tests {
                    return Err(SsrfRejection::BlockedHost(domain.to_string()));
                }
            } else if lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower == "metadata.google.internal"
                || lower == "instance-data"
            {
                return Err(SsrfRejection::BlockedHost(domain.to_string()));
            }
        }
    }

    Ok(())
}

/// Parses, normalizes, and syntactically validates an external URL against SSRF rules.
pub fn validate_external_url(raw: &str, config: &HarvesterConfig) -> Result<Url, SsrfRejection> {
    let url = normalize_url(raw)?;
    validate_parsed_external_url(&url, config)?;
    Ok(url)
}

/// Validates a list of resolved socket addresses against SSRF rules.
pub fn validate_socket_addrs(
    addrs: &[SocketAddr],
    config: &HarvesterConfig,
) -> Result<(), SsrfRejection> {
    if addrs.is_empty() {
        return Err(SsrfRejection::DnsResolutionFailed {
            host: "<unknown>".to_string(),
            reason: "no addresses returned".to_string(),
        });
    }
    for addr in addrs {
        if !is_ip_allowed(addr.ip(), config.allow_loopback_for_tests) {
            return Err(SsrfRejection::BlockedIp(addr.ip()));
        }
    }
    Ok(())
}

/// Resolves DNS for `url` and validates EVERY returned `SocketAddr` against the SSRF policy.
pub async fn resolve_and_validate_host(
    url: &Url,
    config: &HarvesterConfig,
) -> Result<Vec<SocketAddr>, SsrfRejection> {
    validate_parsed_external_url(url, config)?;

    let port = url.port_or_known_default().unwrap_or(80);
    let host_str = url.host_str().ok_or(SsrfRejection::MissingHost)?;

    // Fast path for literal IP addresses so no OS DNS lookup is required.
    if let Some(Host::Ipv4(v4)) = url.host() {
        let addr = SocketAddr::new(IpAddr::V4(v4), port);
        validate_socket_addrs(&[addr], config)?;
        return Ok(vec![addr]);
    }
    if let Some(Host::Ipv6(v6)) = url.host() {
        let addr = SocketAddr::new(IpAddr::V6(v6), port);
        validate_socket_addrs(&[addr], config)?;
        return Ok(vec![addr]);
    }

    let lookup_target = format!("{host_str}:{port}");
    let resolved: Vec<SocketAddr> = tokio::net::lookup_host(lookup_target.as_str())
        .await
        .map_err(|e| SsrfRejection::DnsResolutionFailed {
            host: host_str.to_string(),
            reason: e.to_string(),
        })?
        .collect();

    if resolved.is_empty() {
        return Err(SsrfRejection::DnsResolutionFailed {
            host: host_str.to_string(),
            reason: "DNS lookup returned zero addresses".to_string(),
        });
    }

    validate_socket_addrs(&resolved, config)?;
    Ok(resolved)
}

/// Checks if a URL belongs to the configured Canvas institution (matching host AND port so
/// localhost Canvas mock servers on port A are separated from localhost external servers on port B).
pub fn is_institution_url(url: &Url, institution_base_url: Option<&str>) -> bool {
    let Some(base_raw) = institution_base_url else {
        return false;
    };
    let Ok(base) = Url::parse(base_raw.trim()) else {
        return false;
    };
    let Some(host_a) = url.host_str() else {
        return false;
    };
    let Some(host_b) = base.host_str() else {
        return false;
    };
    if !host_a.eq_ignore_ascii_case(host_b) {
        return false;
    }
    url.port_or_known_default() == base.port_or_known_default()
}

/// Parses a Canvas internal path (e.g. `/courses/101/files/5002`, `/files/9002/download?verifier=abc`,
/// `/courses/101/pages/week-4-readings`, `/courses/101/assignments/42`).
pub fn parse_canvas_link_kind(url: &Url) -> Option<CanvasLinkKind> {
    let path = url.path();
    let verifier = url
        .query_pairs()
        .find(|(k, _)| k == "verifier")
        .map(|(_, v)| v.into_owned());

    // /courses/:cid/files/:fid (or /api/v1/courses/:cid/files/:fid)
    let course_file_re =
        Regex::new(r"^/(?:api/v1/)?courses/(\d+)/files/(\d+)(?:/|$)").expect("valid regex");
    if let Some(caps) = course_file_re.captures(path) {
        let course_id = caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok());
        if let Some(file_id) = caps.get(2).and_then(|m| m.as_str().parse::<i64>().ok()) {
            return Some(CanvasLinkKind::File {
                course_id,
                file_id,
                verifier,
            });
        }
    }

    // /files/:fid (or /api/v1/files/:fid)
    let direct_file_re = Regex::new(r"^/(?:api/v1/)?files/(\d+)(?:/|$)").expect("valid regex");
    if let Some(caps) = direct_file_re.captures(path) {
        if let Some(file_id) = caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            return Some(CanvasLinkKind::File {
                course_id: None,
                file_id,
                verifier,
            });
        }
    }

    // /courses/:cid/pages/:slug
    let page_re = Regex::new(r"^/courses/(\d+)/pages/([^/?#]+)").expect("valid regex");
    if let Some(caps) = page_re.captures(path) {
        if let (Some(course_id), Some(slug)) = (
            caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()),
            caps.get(2).map(|m| m.as_str().to_string()),
        ) {
            let decoded_slug = percent_encoding::percent_decode_str(&slug)
                .decode_utf8_lossy()
                .into_owned();
            return Some(CanvasLinkKind::Page {
                course_id,
                slug: decoded_slug,
            });
        }
    }

    // /courses/:cid/assignments/:aid
    let assignment_re =
        Regex::new(r"^/courses/(\d+)/assignments/(\d+)(?:/|$)").expect("valid regex");
    if let Some(caps) = assignment_re.captures(path) {
        if let (Some(course_id), Some(assignment_id)) = (
            caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()),
            caps.get(2).and_then(|m| m.as_str().parse::<i64>().ok()),
        ) {
            return Some(CanvasLinkKind::Assignment {
                course_id,
                assignment_id,
            });
        }
    }

    // /courses/:cid/discussion_topics/:tid
    let discussion_re =
        Regex::new(r"^/courses/(\d+)/discussion_topics/(\d+)(?:/|$)").expect("valid regex");
    if let Some(caps) = discussion_re.captures(path) {
        if let (Some(course_id), Some(topic_id)) = (
            caps.get(1).and_then(|m| m.as_str().parse::<i64>().ok()),
            caps.get(2).and_then(|m| m.as_str().parse::<i64>().ok()),
        ) {
            return Some(CanvasLinkKind::Discussion {
                course_id,
                topic_id,
            });
        }
    }

    None
}

/// Detects a known external academic or media platform from a parsed URL.
pub fn detect_platform_from_url(url: &Url) -> Option<DetectedPlatformKind> {
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }

    if host_matches_domain(&host, "gradescope.com") {
        return Some(DetectedPlatformKind::Gradescope);
    }
    if host_matches_domain(&host, "github.com")
        || host_matches_domain(&host, "raw.githubusercontent.com")
        || host.starts_with("github.")
    {
        return Some(DetectedPlatformKind::GitHub);
    }
    if host_matches_domain(&host, "edstem.org") || host_matches_domain(&host, "eddiscussion.org") {
        return Some(DetectedPlatformKind::EdDiscussion);
    }
    if host_matches_domain(&host, "piazza.com") {
        return Some(DetectedPlatformKind::Piazza);
    }
    if host_matches_domain(&host, "drive.google.com")
        || host_matches_domain(&host, "docs.google.com")
        || host_matches_domain(&host, "drive.usercontent.google.com")
        || host_matches_domain(&host, "colab.research.google.com")
        || host_matches_domain(&host, "assignments.google.com")
    {
        return Some(DetectedPlatformKind::GoogleDrive);
    }
    if host_matches_domain(&host, "onedrive.live.com")
        || host_matches_domain(&host, "1drv.ms")
        || host_matches_domain(&host, "sharepoint.com")
        || host_matches_domain(&host, "office.com")
    {
        return Some(DetectedPlatformKind::OneDrive);
    }
    if host.contains("quiz-lti") && host_matches_domain(&host, "instructure.com") {
        return Some(DetectedPlatformKind::CanvasNewQuizzes);
    }
    if host_matches_domain(&host, "hbsp.harvard.edu") {
        return Some(DetectedPlatformKind::HarvardBusinessPublishing);
    }
    if STREAMING_MEDIA_DOMAINS
        .iter()
        .any(|d| host_matches_domain(&host, d))
        || host.starts_with("mediaspace.")
        || host_matches_domain(&host, "loom.com")
    {
        return Some(DetectedPlatformKind::VideoStream);
    }

    const COURSEWARE_DOMAINS: &[&str] = &[
        "campuswire.com",
        "perusall.com",
        "kahoot.it",
        "pollev.com",
        "vocareum.com",
        "prairielearn.com",
        "webassign.net",
        "pearson.com",
        "mheducation.com",
        "zybooks.com",
        "turnitin.com",
        "voicethread.com",
        "catme.org",
        "overleaf.com",
        "posit.cloud",
        "wileyplus.com",
        "macmillanlearning.com",
        "tophat.com",
        "iclicker.com",
        "peerceptiv.com",
        "crowdmark.com",
        "udacity.com",
    ];
    if COURSEWARE_DOMAINS
        .iter()
        .any(|d| host_matches_domain(&host, d))
        || host.contains("webwork")
    {
        return Some(DetectedPlatformKind::Courseware);
    }

    if EXTERNAL_PLATFORM_DOMAINS
        .iter()
        .any(|d| host_matches_domain(&host, d))
    {
        return Some(DetectedPlatformKind::Other);
    }

    None
}

/// Detects a known external academic or media platform from a human-readable Canvas tab,
/// LTI tool, assignment group, or anchor label.
pub fn detect_platform_from_label(label: &str) -> Option<DetectedPlatformKind> {
    let lower = label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    if lower.contains("gradescope") {
        return Some(DetectedPlatformKind::Gradescope);
    }
    if lower.contains("github") {
        return Some(DetectedPlatformKind::GitHub);
    }
    if lower.contains("ed discussion")
        || lower.contains("edstem")
        || lower.contains("ed stem")
        || lower == "ed"
    {
        return Some(DetectedPlatformKind::EdDiscussion);
    }
    if lower.contains("piazza") {
        return Some(DetectedPlatformKind::Piazza);
    }
    if lower.contains("google drive")
        || lower.contains("google docs")
        || lower.contains("google slides")
        || lower.contains("google sheets")
        || lower.contains("google assignments")
        || lower.contains("google colab")
    {
        return Some(DetectedPlatformKind::GoogleDrive);
    }
    if lower.contains("onedrive")
        || lower.contains("one drive")
        || lower.contains("sharepoint")
        || lower.contains("office 365")
        || lower.contains("microsoft 365")
        || lower.contains("microsoft education")
    {
        return Some(DetectedPlatformKind::OneDrive);
    }
    if lower.contains("new quiz") || lower.contains("quiz-lti") {
        return Some(DetectedPlatformKind::CanvasNewQuizzes);
    }
    if lower.contains("harvard business")
        || lower.contains("hbsp")
        || lower.contains("hbp coursepack")
    {
        return Some(DetectedPlatformKind::HarvardBusinessPublishing);
    }
    if [
        "kaltura",
        "panopto",
        "echo360",
        "echo 360",
        "zoom",
        "youtube",
        "vimeo",
        "canvas studio",
        "mediaspace",
        "mediasite",
        "media gallery",
        "my media",
        "lecture capture",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Some(DetectedPlatformKind::VideoStream);
    }
    if [
        "perusall",
        "webassign",
        "pearson",
        "mylab",
        "mastering",
        "mcgraw",
        "zybooks",
        "vocareum",
        "prairielearn",
        "turnitin",
        "voicethread",
        "campuswire",
        "kahoot",
        "poll everywhere",
        "pollev",
        "catme",
        "webwork",
        "wileyplus",
        "top hat",
        "iclicker",
        "crowdmark",
        "peerceptiv",
        "posit cloud",
        "udacity",
        "labflow",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Some(DetectedPlatformKind::Courseware);
    }
    if ["slack", "qualtrics", "honorlock", "proctortrack"]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return Some(DetectedPlatformKind::Other);
    }

    None
}

/// Returns `true` if `url` belongs to a known streaming video / lecture capture host.
pub fn is_streaming_media_url(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    STREAMING_MEDIA_DOMAINS
        .iter()
        .any(|d| host_matches_domain(&lower, d))
        || lower.starts_with("mediaspace.")
}

/// Returns `true` if `url` belongs to a known non-video external academic platform
/// (Gradescope, Piazza, Ed Discussion, HBSP, Canvas New Quizzes, courseware, etc.).
pub fn is_external_platform_url(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if EXTERNAL_PLATFORM_DOMAINS
        .iter()
        .any(|d| host_matches_domain(&lower, d))
    {
        return true;
    }
    lower.contains("quiz-lti") && host_matches_domain(&lower, "instructure.com")
}

/// Returns `true` if `url` points to a cloud storage or cloud office suite host
/// (SharePoint, OneDrive, Box, Dropbox, Google Drive/Docs).
pub fn is_cloud_storage_host(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    CLOUD_STORAGE_DOMAINS
        .iter()
        .any(|d| host_matches_domain(host, d))
}

/// Checks if a URL is an arXiv abstract or PDF URL and returns its canonical direct PDF URL.
pub fn canonicalize_academic_pdf_url(url: &Url) -> Option<String> {
    canonicalize_arxiv_pdf_url(url).map(|(canonical, _)| canonical)
}

fn canonicalize_arxiv_pdf_url(url: &Url) -> Option<(String, Option<String>)> {
    let host = url.host_str()?;
    if !host_matches_domain(host, "arxiv.org") {
        return None;
    }

    let path = url.path().trim_end_matches('/');
    if let Some(id) = path.strip_prefix("/abs/") {
        let id = id.trim_matches('/');
        if !id.is_empty() {
            return Some((
                format!("https://arxiv.org/pdf/{id}.pdf"),
                Some("pdf".into()),
            ));
        }
    } else if let Some(id) = path.strip_prefix("/pdf/") {
        let id = id.trim_matches('/');
        if !id.is_empty() {
            let pdf_url = if id.ends_with(".pdf") {
                format!("https://arxiv.org/pdf/{id}")
            } else {
                format!("https://arxiv.org/pdf/{id}.pdf")
            };
            return Some((pdf_url, Some("pdf".into())));
        }
    }

    None
}

/// Extracts `{id}` from a Google Docs/Slides/Sheets/Drive path matching
/// `/{kind}/d/{id}...`, `/{kind}/u/{n}/d/{id}...`, or `/a/{domain}/{kind}/d/{id}...`.
fn extract_google_d_id<'a>(segments: &'a [&'a str], kind: &str) -> Option<&'a str> {
    let kind_pos = segments.iter().position(|s| *s == kind)?;
    let rest = &segments[kind_pos + 1..];
    let id = match rest {
        ["d", id, ..] => *id,
        ["u", _, "d", id, ..] => *id,
        _ => return None,
    };
    if id.is_empty() || id == "e" || id == "edit" || id == "view" {
        return None;
    }
    Some(id)
}

fn query_param_ci(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.into_owned())
        .filter(|v| !v.trim().is_empty())
}

/// Canonicalizes zero-auth public academic & cloud file URLs into direct download/export URLs.
///
/// Returns `Some((canonical_url, extension_hint))` for:
/// - `arxiv.org/abs/<id>` & `/pdf/<id>` -> PDF
/// - Public Google Docs (`docs.google.com/document/d/{id}/...`) -> PDF export (preserving `resourcekey`)
/// - Public Google Slides (`docs.google.com/presentation/d/{id}/...`) -> PDF export (preserving `resourcekey`)
/// - Public Google Sheets (`docs.google.com/spreadsheets/d/{id}/...`) -> XLSX export (preserving `resourcekey`)
/// - Public Google Drive files (`drive.google.com/file/d/{id}/...` or `/open?id={id}`) -> direct download
/// - Public Dropbox share links (`dropbox.com/...`) -> `dl=1`
/// - Public GitHub file blobs (`github.com/{owner}/{repo}/blob/{ref}/{path}`) -> `raw.githubusercontent.com`
///   when the file extension is a known document or source-code format.
pub fn canonicalize_external_download_url(url: &Url) -> Option<(String, Option<String>)> {
    if let Some(arxiv) = canonicalize_arxiv_pdf_url(url) {
        return Some(arxiv);
    }

    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let segments: Vec<&str> = url
        .path_segments()
        .map(|segs| segs.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    // Public Google Docs / Slides / Sheets
    if host == "docs.google.com" {
        let resource_key = query_param_ci(url, "resourcekey");

        if let Some(id) = extract_google_d_id(&segments, "document") {
            let mut out = Url::parse(&format!(
                "https://docs.google.com/document/d/{id}/export?format=pdf"
            ))
            .ok()?;
            if let Some(rk) = resource_key {
                out.query_pairs_mut().append_pair("resourcekey", &rk);
            }
            return Some((out.to_string(), Some("pdf".to_string())));
        }

        if let Some(id) = extract_google_d_id(&segments, "presentation") {
            let mut out = Url::parse(&format!(
                "https://docs.google.com/presentation/d/{id}/export/pdf"
            ))
            .ok()?;
            if let Some(rk) = resource_key {
                out.query_pairs_mut().append_pair("resourcekey", &rk);
            }
            return Some((out.to_string(), Some("pdf".to_string())));
        }

        if let Some(id) = extract_google_d_id(&segments, "spreadsheets") {
            let mut out = Url::parse(&format!(
                "https://docs.google.com/spreadsheets/d/{id}/export?format=xlsx"
            ))
            .ok()?;
            if let Some(rk) = resource_key {
                out.query_pairs_mut().append_pair("resourcekey", &rk);
            }
            return Some((out.to_string(), Some("xlsx".to_string())));
        }

        return None;
    }

    // Public Google Drive files (never folders)
    if host == "drive.google.com" {
        let resource_key = query_param_ci(url, "resourcekey");
        let file_id = extract_google_d_id(&segments, "file")
            .map(ToOwned::to_owned)
            .or_else(|| {
                if matches!(segments.as_slice(), ["open"] | ["uc"]) {
                    query_param_ci(url, "id")
                } else {
                    None
                }
            });

        if let Some(id) = file_id {
            let mut out = Url::parse("https://drive.usercontent.google.com/download").ok()?;
            {
                let mut qp = out.query_pairs_mut();
                qp.append_pair("id", &id);
                qp.append_pair("export", "download");
                qp.append_pair("confirm", "t");
                if let Some(rk) = resource_key {
                    qp.append_pair("resourcekey", &rk);
                }
            }
            return Some((out.to_string(), None));
        }

        return None;
    }

    // Public Dropbox share links (`dl=0` or missing `dl` -> `dl=1`)
    if host_matches_domain(&host, "dropbox.com") && !host.starts_with("dl.") {
        let path_l = url.path().to_ascii_lowercase();
        let has_share_prefix =
            path_l.starts_with("/s/") || path_l.starts_with("/sh/") || path_l.starts_with("/scl/");
        let has_dl_zero = url
            .query_pairs()
            .any(|(k, v)| k.eq_ignore_ascii_case("dl") && v == "0");

        if has_share_prefix || has_dl_zero {
            let mut out = url.clone();
            let preserved: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(k, _)| !k.eq_ignore_ascii_case("dl"))
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            {
                let mut qp = out.query_pairs_mut();
                qp.clear();
                for (k, v) in preserved {
                    qp.append_pair(&k, &v);
                }
                qp.append_pair("dl", "1");
            }
            return Some((out.to_string(), url_path_extension(url)));
        }

        return None;
    }

    // Public GitHub blob -> raw.githubusercontent.com
    if host == "github.com" || host == "www.github.com" {
        if segments.len() >= 5 && segments[2] == "blob" {
            if let Some(ext) = url_path_extension(url) {
                let allowed = EXTERNAL_FILE_EXTENSIONS.contains(&ext.as_str())
                    || GITHUB_RAW_EXTRA_EXTENSIONS.contains(&ext.as_str());
                if allowed {
                    let owner = segments[0];
                    let repo = segments[1];
                    let ref_and_path = segments[3..].join("/");
                    return Some((
                        format!("https://raw.githubusercontent.com/{owner}/{repo}/{ref_and_path}"),
                        Some(ext),
                    ));
                }
            }
        }
        return None;
    }

    None
}

/// Extracts a lowercased file extension from the last path segment of a URL if present.
pub fn url_path_extension(url: &Url) -> Option<String> {
    let segment = url
        .path_segments()
        .and_then(|mut segs| segs.rfind(|s| !s.is_empty()))?;
    let (_, ext) = segment.rsplit_once('.')?;
    let clean = ext.to_ascii_lowercase();
    if clean.is_empty() || clean.len() > 10 || !clean.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(clean)
}

/// Returns the parent directory path prefix of `url` (always starting and ending with `'/'`),
/// e.g. `https://course-notes.github.io/2025CS340/toc.html` -> `"/2025CS340/"`.
pub fn parent_dir_prefix(url: &Url) -> &str {
    let path = url.path();
    match path.rfind('/') {
        Some(idx) => &path[..=idx],
        None => "/",
    }
}

/// Returns `true` if `candidate` is a direct downloadable document link on the exact same host
/// and parent directory path prefix as `page_url` (used for bounded 2-hop course-site harvesting).
pub fn is_same_prefix_course_document_url(candidate: &Url, page_url: &Url) -> bool {
    if !matches!(candidate.scheme(), "http" | "https") {
        return false;
    }
    let (Some(cand_host), Some(page_host)) = (candidate.host_str(), page_url.host_str()) else {
        return false;
    };
    if !cand_host.eq_ignore_ascii_case(page_host) {
        return false;
    }
    // Preserve port isolation (e.g. localhost mock ports) while permitting normalized default ports.
    let cand_norm_port = match (candidate.scheme(), candidate.port()) {
        ("http", Some(80)) | ("https", Some(443)) => None,
        (_, p) => p,
    };
    let page_norm_port = match (page_url.scheme(), page_url.port()) {
        ("http", Some(80)) | ("https", Some(443)) => None,
        (_, p) => p,
    };
    if cand_norm_port != page_norm_port {
        return false;
    }

    // Reject percent-encoded traversal segments (`%2e%2e`) as defense-in-depth.
    if let Some(segs) = candidate.path_segments() {
        for seg in segs {
            let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
            if decoded == ".." {
                return false;
            }
        }
    }

    let prefix = parent_dir_prefix(page_url);
    if !candidate.path().starts_with(prefix) {
        return false;
    }

    // Ignore links pointing back to the exact same page path.
    if candidate.path() == page_url.path() && candidate.query() == page_url.query() {
        return false;
    }

    let Some(ext) = url_path_extension(candidate) else {
        return false;
    };
    COURSE_SITE_DOCUMENT_EXTENSIONS.contains(&ext.as_str())
}

/// Performs pre-fetch 4-tier URL classification with external platform detection
/// and cloud-storage canonicalization.
pub fn classify_url(
    raw_url: &str,
    institution_base_url: Option<&str>,
    config: &HarvesterConfig,
) -> Result<UrlClassification, SsrfRejection> {
    let url = normalize_url(raw_url)?;

    // Reject non-HTTP(S) schemes before any tier routing.
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(SsrfRejection::UnsupportedScheme(other.to_string())),
    }

    // Tier 1: Canvas internal URL (configured institution host OR Instructure file/page/assignment URL).
    if is_institution_url(&url, institution_base_url) {
        let kind = parse_canvas_link_kind(&url).unwrap_or(CanvasLinkKind::Other);
        return Ok(UrlClassification::CanvasInternal { canvas_kind: kind });
    }
    if let Some(host) = url.host_str() {
        if host_matches_domain(host, "instructure.com") {
            if let Some(kind) = parse_canvas_link_kind(&url) {
                return Ok(UrlClassification::CanvasInternal { canvas_kind: kind });
            }
        }
    }

    // Syntactic SSRF check for all external URLs.
    validate_parsed_external_url(&url, config)?;

    let host = url.host_str().ok_or(SsrfRejection::MissingHost)?;
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();

    // Tier 4a (immediate): Known video / lecture capture streaming platforms.
    for domain in STREAMING_MEDIA_DOMAINS {
        if host_matches_domain(&host_lower, domain) {
            return Ok(UrlClassification::Bookmark {
                status: LinkedResourceStatus::StreamingEmbed,
                reason: format!("Streaming media platform ({domain})"),
                platform_hint: Some(DetectedPlatformKind::VideoStream),
                is_external_platform: false,
            });
        }
    }
    if host_lower.starts_with("mediaspace.") {
        return Ok(UrlClassification::Bookmark {
            status: LinkedResourceStatus::StreamingEmbed,
            reason: format!("Streaming media platform ({host_lower})"),
            platform_hint: Some(DetectedPlatformKind::VideoStream),
            is_external_platform: false,
        });
    }

    // Tier 4b (immediate): External academic platforms, Q&A boards, courseware, and LTI tools.
    for domain in EXTERNAL_PLATFORM_DOMAINS {
        if host_matches_domain(&host_lower, domain) {
            return Ok(UrlClassification::Bookmark {
                status: LinkedResourceStatus::ExternalPlatform,
                reason: format!("External academic platform ({domain})"),
                platform_hint: detect_platform_from_url(&url).or(Some(DetectedPlatformKind::Other)),
                is_external_platform: true,
            });
        }
    }
    if host_lower.contains("quiz-lti") && host_matches_domain(&host_lower, "instructure.com") {
        return Ok(UrlClassification::Bookmark {
            status: LinkedResourceStatus::ExternalPlatform,
            reason: "External academic platform (Canvas New Quizzes)".to_string(),
            platform_hint: Some(DetectedPlatformKind::CanvasNewQuizzes),
            is_external_platform: true,
        });
    }

    // Tier 2a: Zero-auth academic & cloud file canonicalization (arXiv, Google Docs/Slides/Sheets/Drive, Dropbox, GitHub blob).
    if let Some((canonical_url, ext_hint)) = canonicalize_external_download_url(&url) {
        return Ok(UrlClassification::ExternalFile {
            canonical_download_url: Some(canonical_url),
            extension_hint: ext_hint,
        });
    }

    // Tier 2b: Direct document file extensions.
    if let Some(ext) = url_path_extension(&url) {
        if EXTERNAL_FILE_EXTENSIONS.contains(&ext.as_str()) {
            return Ok(UrlClassification::ExternalFile {
                canonical_download_url: None,
                extension_hint: Some(ext),
            });
        }
    }

    // Tier 3: Public web article candidate (may be promoted to Tier 2 or downgraded to Tier 4 on fetch).
    Ok(UrlClassification::WebArticle)
}

/// Returns `true` if a response `Content-Type` header indicates a downloadable document/archive
/// suitable for Tier 2 promotion.
pub fn is_downloadable_content_type(content_type: &str) -> bool {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    matches!(
        mime.as_str(),
        "application/pdf"
            | "application/msword"
            | "application/vnd.ms-excel"
            | "application/vnd.ms-powerpoint"
            | "application/rtf"
            | "application/epub+zip"
            | "application/zip"
            | "application/x-zip-compressed"
            | "application/x-ipynb+json"
            | "text/csv"
            | "text/tab-separated-values"
            | "text/markdown"
            | "text/plain"
    ) || mime.starts_with("application/vnd.openxmlformats-")
        || mime.starts_with("application/vnd.ms-")
}

/// Returns `true` if a response `Content-Type` header represents an HTML document.
pub fn is_html_content_type(content_type: &str) -> bool {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    mime == "text/html" || mime == "application/xhtml+xml"
}

/// Returns `true` if `Content-Disposition` explicitly marks an attachment download.
pub fn has_attachment_disposition(content_disposition: Option<&str>) -> bool {
    let Some(cd) = content_disposition else {
        return false;
    };
    cd.to_ascii_lowercase().contains("attachment")
}

/// Detects whether a final or redirected URL matches common SSO/login/proxy authentication gates.
pub fn is_login_or_sso_redirect(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let path = url.path().to_ascii_lowercase();
    let query = url.query().unwrap_or("").to_ascii_lowercase();

    let sso_hosts = [
        "accounts.google.com",
        "okta.com",
        "oktapreview.com",
        "duosecurity.com",
        "login.microsoftonline.com",
        "login.microsoft.com",
        "login.live.com",
        "account.box.com",
        "auth0.com",
    ];
    if sso_hosts.iter().any(|d| host_matches_domain(&host, d)) {
        return true;
    }

    if host.contains("ezproxy") || host.contains("shibboleth") || host.starts_with("sso.") {
        return true;
    }

    let login_path_patterns = [
        "/login",
        "/signin",
        "/sign-in",
        "/sign_in",
        "/log-in",
        "/log_in",
        "/sso",
        "/idp/",
        "/shibboleth",
        "/cas/login",
        "/saml",
        "/oauth/authorize",
        "/auth/login",
        "/accounts/login",
        "/v3/signin",
        "/servicelogin",
    ];
    if login_path_patterns.iter().any(|p| path.contains(p)) {
        return true;
    }

    if path.contains("ezproxy") || query.contains("samlrequest=") || query.contains("shibboleth") {
        return true;
    }

    false
}

/// Checks if a host is a well-known academic or news paywall site.
pub fn is_known_paywall_host(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    KNOWN_PAYWALL_DOMAINS
        .iter()
        .any(|d| host_matches_domain(host, d))
}
