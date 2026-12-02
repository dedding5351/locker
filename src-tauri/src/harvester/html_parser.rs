use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

use crate::harvester::classifier::{
    extract_domain, is_institution_url, is_same_prefix_course_document_url, normalize_url,
    parse_canvas_link_kind, CanvasLinkKind,
};
use crate::models::{LinkedResourceStatus, LinkedResourceTier};

/// Percent-encoding set for individual POSIX path segments inside Markdown links
/// and `locker-asset://localhost/...` URLs. Keeps standard unreserved filename chars readable.
const PATH_SEGMENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// A Canvas file reference extracted from HTML (`<a>`, `<img>`, `data-api-endpoint`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedCanvasFile {
    pub file_id: i64,
    pub course_id: Option<i64>,
    pub verifier: Option<String>,
    pub raw_url: String,
    pub anchor_text: Option<String>,
    pub is_image: bool,
}

/// A Canvas internal page link extracted from HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedCanvasPage {
    pub course_id: i64,
    pub slug: String,
    pub raw_url: String,
    pub anchor_text: Option<String>,
}

/// An external HTTP(S) link extracted from Canvas HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedExternalLink {
    pub original_url: String,
    pub normalized_url: String,
    pub anchor_text: Option<String>,
}

/// All references extracted from a Canvas HTML body.
#[derive(Debug, Clone, Default)]
pub struct ExtractedHtmlReferences {
    pub canvas_files: Vec<EmbeddedCanvasFile>,
    pub canvas_pages: Vec<EmbeddedCanvasPage>,
    pub external_links: Vec<ExtractedExternalLink>,
    /// Links discovered inside `<iframe>`, `<embed>`, `<object>`, `<video>`, `<audio>`,
    /// `<source>`, or decoded from Canvas `/external_tools/retrieve?url=...` / `media_objects_iframe` embeds.
    pub embedded_links: Vec<ExtractedExternalLink>,
}

/// Alias for [`ExtractedHtmlReferences`].
pub type HtmlReferences = ExtractedHtmlReferences;

/// Resolved local target for a Canvas file or Canvas page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewrittenTarget {
    pub entity_id: String,
    pub local_path: String,
    pub label: Option<String>,
}

/// Resolved target for an external resource (downloaded file, archived article, or Tier 4 bookmark).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewrittenExternalTarget {
    pub resource_id: String,
    pub original_url: String,
    pub domain: Option<String>,
    pub tier: LinkedResourceTier,
    pub status: LinkedResourceStatus,
    pub local_path: Option<String>,
    pub snapshot_path: Option<String>,
    pub title: Option<String>,
}

/// Lookup table passed to HTML snapshot and Markdown rewriters once final local paths are known.
#[derive(Debug, Clone, Default)]
pub struct LinkRewriteMap {
    /// Canvas `file_id` -> local vault target.
    pub canvas_files: HashMap<i64, RewrittenTarget>,
    /// Canvas `(course_id, slug)` -> local vault target (`entity_id = "{course_id}:{slug}"`).
    pub canvas_pages: HashMap<(i64, String), RewrittenTarget>,
    /// External URL (indexed by both normalized URL and original URL) -> harvested target.
    pub external_resources: HashMap<String, RewrittenExternalTarget>,
    /// Optional inline image URL -> `.locker/blobs/...` relative path.
    pub localized_images: HashMap<String, String>,
}

impl LinkRewriteMap {
    pub fn insert_external(&mut self, target: RewrittenExternalTarget) {
        if let Ok(norm) = normalize_url(&target.original_url) {
            self.external_resources
                .insert(norm.to_string(), target.clone());
        }
        self.external_resources
            .insert(target.original_url.clone(), target);
    }

    pub fn lookup_external(&self, url: &str) -> Option<&RewrittenExternalTarget> {
        if let Some(found) = self.external_resources.get(url) {
            return Some(found);
        }
        if let Ok(norm) = normalize_url(url) {
            if let Some(found) = self.external_resources.get(norm.as_str()) {
                return Some(found);
            }
        }
        None
    }
}

/// Builds Locker's `ammonia` HTML sanitizer.
///
/// Allows only safe semantic content tags and attributes, stripping ALL `<script>`,
/// `<iframe>`, `<style>`, `on*` event handlers, and `javascript:` URLs.
pub fn build_ammonia_builder(_allow_relative_urls: bool) -> ammonia::Builder<'static> {
    let tags: HashSet<&'static str> = [
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "p",
        "br",
        "hr",
        "blockquote",
        "pre",
        "code",
        "ul",
        "ol",
        "li",
        "dl",
        "dt",
        "dd",
        "table",
        "thead",
        "tbody",
        "tfoot",
        "tr",
        "th",
        "td",
        "caption",
        "colgroup",
        "col",
        "figure",
        "figcaption",
        "img",
        "a",
        "strong",
        "b",
        "em",
        "i",
        "u",
        "s",
        "del",
        "ins",
        "mark",
        "sub",
        "sup",
        "abbr",
        "cite",
        "q",
        "small",
        "span",
        "div",
        "section",
        "article",
        "details",
        "summary",
        "math",
        "semantics",
        "mrow",
        "mi",
        "mo",
        "mn",
        "msup",
        "msub",
        "mfrac",
        "msqrt",
        "mtext",
    ]
    .into_iter()
    .collect();

    let mut tag_attributes: HashMap<&'static str, HashSet<&'static str>> = HashMap::new();
    tag_attributes.insert(
        "a",
        ["href", "title", "data-locker-kind", "data-locker-id"]
            .into_iter()
            .collect(),
    );
    tag_attributes.insert(
        "img",
        ["src", "alt", "title", "width", "height"]
            .into_iter()
            .collect(),
    );
    tag_attributes.insert("th", ["colspan", "rowspan", "scope"].into_iter().collect());
    tag_attributes.insert("td", ["colspan", "rowspan"].into_iter().collect());
    tag_attributes.insert("code", ["class"].into_iter().collect());
    tag_attributes.insert("pre", ["class"].into_iter().collect());
    tag_attributes.insert("ol", ["start"].into_iter().collect());
    tag_attributes.insert("abbr", ["title"].into_iter().collect());

    let url_schemes: HashSet<&'static str> = ["http", "https", "locker-asset", "mailto"]
        .into_iter()
        .collect();

    let mut builder = ammonia::Builder::empty();
    builder
        .tags(tags)
        .tag_attributes(tag_attributes)
        .url_schemes(url_schemes)
        .strip_comments(true)
        .link_rel(Some("noopener noreferrer"))
        .url_relative(ammonia::UrlRelative::PassThrough);

    builder
}

/// Sanitizes arbitrary Canvas or web HTML through Locker's `ammonia` allowlist.
pub fn sanitize_html(raw_html: &str) -> String {
    build_ammonia_builder(false).clean(raw_html).to_string()
}

/// Converts sanitized HTML into crisp GitHub-Flavored Markdown via `htmd`.
pub fn html_to_markdown(sanitized_html: &str) -> String {
    let converter = htmd::HtmlToMarkdown::builder()
        .skip_tags(vec!["script", "style", "noscript", "iframe"])
        .build();
    let raw_md = converter
        .convert(sanitized_html)
        .unwrap_or_else(|_| sanitized_html.to_string());
    normalize_markdown_whitespace(&raw_md)
}

fn normalize_markdown_whitespace(md: &str) -> String {
    let normalized = md.replace("\r\n", "\n");
    let multi_blank = Regex::new(r"\n{3,}").expect("valid regex");
    multi_blank
        .replace_all(normalized.trim(), "\n\n")
        .into_owned()
}

/// Computes a POSIX relative path from `from_file_rel` (a vault-relative file path)
/// to `to_file_rel` (a vault-relative target file path), URL-encoding path segments
/// so spaces and parentheses render cleanly inside Markdown links.
pub fn compute_relative_path(from_file_rel: &str, to_file_rel: &str) -> String {
    let from_parts = split_posix_path(from_file_rel);
    let to_parts = split_posix_path(to_file_rel);

    if to_parts.is_empty() {
        return String::new();
    }

    // Directory components of the source file (drop trailing filename).
    let from_dir: &[&str] = if from_parts.len() > 1 {
        &from_parts[..from_parts.len() - 1]
    } else {
        &[]
    };
    let to_dir: &[&str] = if to_parts.len() > 1 {
        &to_parts[..to_parts.len() - 1]
    } else {
        &[]
    };
    let to_file = to_parts[to_parts.len() - 1];

    let mut common = 0usize;
    while common < from_dir.len() && common < to_dir.len() && from_dir[common] == to_dir[common] {
        common += 1;
    }

    let ups = from_dir.len().saturating_sub(common);
    let mut segments: Vec<String> = Vec::new();
    if ups == 0 {
        segments.push(".".to_string());
    } else {
        for _ in 0..ups {
            segments.push("..".to_string());
        }
    }

    for seg in &to_dir[common..] {
        segments.push(encode_path_segment(seg));
    }
    segments.push(encode_path_segment(to_file));

    segments.join("/")
}

/// Returns the platform-appropriate custom protocol origin for `locker-asset` URLs.
/// Tauri v2 WebView2 on Windows maps custom schemes to `http://locker-asset.localhost`,
/// while macOS/Linux use `locker-asset://localhost`.
pub fn locker_asset_origin() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "http://locker-asset.localhost"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "locker-asset://localhost"
    }
}

/// Returns `true` if `url` uses any recognized Locker custom asset protocol prefix
/// (`locker-asset://`, `http://locker-asset.localhost/`, or `https://locker-asset.localhost/`).
pub fn is_locker_asset_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("locker-asset://")
        || lower.starts_with("http://locker-asset.localhost/")
        || lower.starts_with("https://locker-asset.localhost/")
}

/// Encodes a vault-relative POSIX path as a sandboxed Locker asset URL
/// (`locker-asset://localhost/<path>` on macOS/Linux, `http://locker-asset.localhost/<path>` on Windows).
pub fn encode_locker_asset_url(vault_relative_path: &str) -> String {
    let encoded = split_posix_path(vault_relative_path)
        .into_iter()
        .map(encode_path_segment)
        .collect::<Vec<_>>()
        .join("/");
    format!("{}/{encoded}", locker_asset_origin())
}

fn split_posix_path(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect()
}

fn encode_path_segment(segment: &str) -> String {
    utf8_percent_encode(segment, PATH_SEGMENT_ENCODE_SET).to_string()
}

/// Extracts and percent-decodes the target `url=` query parameter from a Canvas LTI retrieve
/// or `media_objects_iframe` URL (e.g. `/courses/101/external_tools/retrieve?display=borderless&url=https%3A%2F%2F...`).
pub fn extract_lti_retrieve_target(url: &Url) -> Option<String> {
    let path_lower = url.path().to_ascii_lowercase();
    if !path_lower.contains("/external_tools/retrieve")
        && !path_lower.contains("/media_objects_iframe")
    {
        return None;
    }

    let raw_target = url
        .query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case("url"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())?;

    let candidate = if raw_target.starts_with("http://") || raw_target.starts_with("https://") {
        raw_target
    } else {
        // Handle double-percent-encoded `url=` query parameters.
        percent_encoding::percent_decode_str(&raw_target)
            .decode_utf8_lossy()
            .trim()
            .to_string()
    };

    let parsed = Url::parse(&candidate).ok()?;
    if matches!(parsed.scheme(), "http" | "https") {
        Some(candidate)
    } else {
        None
    }
}

/// Extracts plain-text `http://` / `https://` URLs from arbitrary text while cleanly stripping
/// surrounding sentence punctuation (preserving balanced parentheses such as Wikipedia URLs).
pub fn extract_plain_text_urls(text: &str) -> Vec<String> {
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let re = URL_RE.get_or_init(|| {
        Regex::new(r#"https?://[^\s<>"'`\x00-\x1f]+"#).expect("valid plain-text URL regex")
    });

    let mut urls = Vec::new();
    for m in re.find_iter(text) {
        let cleaned = trim_trailing_url_punctuation(m.as_str());
        if !cleaned.is_empty() {
            if let Ok(parsed) = Url::parse(cleaned) {
                if matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some() {
                    urls.push(cleaned.to_string());
                }
            }
        }
    }
    urls
}

fn trim_trailing_url_punctuation(mut candidate: &str) -> &str {
    loop {
        let prev = candidate;
        candidate = candidate.trim_end_matches(|c: char| {
            matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '>')
        });

        for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
            while candidate.ends_with(close) {
                let opens = candidate.chars().filter(|&c| c == open).count();
                let closes = candidate.chars().filter(|&c| c == close).count();
                if closes > opens {
                    candidate = &candidate[..candidate.len() - close.len_utf8()];
                } else {
                    break;
                }
            }
        }

        if candidate == prev {
            break;
        }
    }
    candidate
}

/// Extracts all Canvas file references, Canvas page links, external URLs, embedded iframe/LTI/media
/// links, and plain-text URLs from a Canvas HTML body.
pub fn extract_html_references(
    html: &str,
    institution_base_url: Option<&str>,
    default_course_id: i64,
) -> ExtractedHtmlReferences {
    let frag = Html::parse_fragment(html);
    let base_url = institution_base_url.and_then(|b| Url::parse(b.trim()).ok());

    let mut refs = ExtractedHtmlReferences::default();
    let mut seen_file_ids: HashSet<i64> = HashSet::new();
    let mut seen_pages: HashSet<(i64, String)> = HashSet::new();
    let mut seen_external: HashSet<String> = HashSet::new();
    let mut seen_embedded: HashSet<String> = HashSet::new();

    // 1. Inspect `<a href>` (plus Canvas `data-api-endpoint` attributes and LTI retrieve links).
    if let Ok(a_sel) = Selector::parse("a") {
        for el in frag.select(&a_sel) {
            let anchor_text = extract_anchor_label(el);

            let href = el.value().attr("href").map(str::trim).unwrap_or("");
            let api_endpoint = el
                .value()
                .attr("data-api-endpoint")
                .map(str::trim)
                .unwrap_or("");

            // Check `data-api-endpoint` first for embedded Canvas file references.
            if !api_endpoint.is_empty() {
                if let Some(CanvasLinkKind::File {
                    course_id,
                    file_id,
                    verifier,
                }) = resolve_canvas_kind(api_endpoint, base_url.as_ref(), institution_base_url)
                {
                    let href_verifier = resolve_url_candidate(href, base_url.as_ref())
                        .and_then(|u| parse_canvas_link_kind(&u))
                        .and_then(|k| match k {
                            CanvasLinkKind::File { verifier: v, .. } => v,
                            _ => None,
                        });
                    if seen_file_ids.insert(file_id) {
                        refs.canvas_files.push(EmbeddedCanvasFile {
                            file_id,
                            course_id: course_id.or(Some(default_course_id)),
                            verifier: href_verifier.or(verifier),
                            raw_url: if !href.is_empty() {
                                href.to_string()
                            } else {
                                api_endpoint.to_string()
                            },
                            anchor_text: anchor_text.clone(),
                            is_image: false,
                        });
                    }
                    continue;
                }
            }

            if href.is_empty() || href.starts_with('#') {
                continue;
            }

            // Unwrap Canvas LTI retrieve anchor links (`/courses/:cid/external_tools/retrieve?...&url=...`).
            if let Some((resolved_href, _)) = resolve_embed_url(href, base_url.as_ref()) {
                if let Some(target_url) = extract_lti_retrieve_target(&resolved_href) {
                    record_embedded_target(
                        &target_url,
                        anchor_text,
                        institution_base_url,
                        &mut refs,
                        &mut seen_embedded,
                        &mut seen_external,
                    );
                    continue;
                }
            }

            if let Some(kind) = resolve_canvas_kind(href, base_url.as_ref(), institution_base_url) {
                match kind {
                    CanvasLinkKind::File {
                        course_id,
                        file_id,
                        verifier,
                    } => {
                        if seen_file_ids.insert(file_id) {
                            refs.canvas_files.push(EmbeddedCanvasFile {
                                file_id,
                                course_id: course_id.or(Some(default_course_id)),
                                verifier,
                                raw_url: href.to_string(),
                                anchor_text,
                                is_image: false,
                            });
                        }
                    }
                    CanvasLinkKind::Page { course_id, slug } => {
                        if seen_pages.insert((course_id, slug.clone())) {
                            refs.canvas_pages.push(EmbeddedCanvasPage {
                                course_id,
                                slug,
                                raw_url: href.to_string(),
                                anchor_text,
                            });
                        }
                    }
                    _ => {}
                }
                continue;
            }

            // Otherwise treat absolute http(s) non-institution URLs as external links.
            if let Ok(norm) = normalize_url(href) {
                if matches!(norm.scheme(), "http" | "https")
                    && !is_institution_url(&norm, institution_base_url)
                {
                    let norm_str = norm.to_string();
                    if seen_external.insert(norm_str.clone()) {
                        refs.external_links.push(ExtractedExternalLink {
                            original_url: href.to_string(),
                            normalized_url: norm_str,
                            anchor_text,
                        });
                    }
                }
            }
        }
    }

    // 2. Inspect `<img src>` and `[data-api-endpoint]` elements for embedded Canvas images/files.
    if let Ok(img_sel) = Selector::parse("img") {
        for el in frag.select(&img_sel) {
            let alt = el
                .value()
                .attr("alt")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let src = el.value().attr("src").map(str::trim).unwrap_or("");
            let api_endpoint = el
                .value()
                .attr("data-api-endpoint")
                .map(str::trim)
                .unwrap_or("");

            for candidate in [src, api_endpoint] {
                if candidate.is_empty() {
                    continue;
                }
                if let Some(CanvasLinkKind::File {
                    course_id,
                    file_id,
                    verifier,
                }) = resolve_canvas_kind(candidate, base_url.as_ref(), institution_base_url)
                {
                    if seen_file_ids.insert(file_id) {
                        refs.canvas_files.push(EmbeddedCanvasFile {
                            file_id,
                            course_id: course_id.or(Some(default_course_id)),
                            verifier,
                            raw_url: if !src.is_empty() {
                                src.to_string()
                            } else {
                                candidate.to_string()
                            },
                            anchor_text: alt.clone(),
                            is_image: true,
                        });
                    }
                    break;
                }
            }
        }
    }

    // 3. Inspect `<iframe>`, `<embed>`, `<object>`, `<video>`, `<audio>`, and `<source>` BEFORE stripping.
    if let Ok(embed_sel) = Selector::parse("iframe, embed, object, video, audio, source") {
        for el in frag.select(&embed_sel) {
            let tag = el.value().name().to_ascii_lowercase();
            let raw_attr = if tag == "object" {
                el.value()
                    .attr("data")
                    .or_else(|| el.value().attr("src"))
                    .map(str::trim)
                    .unwrap_or("")
            } else {
                el.value()
                    .attr("src")
                    .or_else(|| el.value().attr("data-src"))
                    .map(str::trim)
                    .unwrap_or("")
            };

            if raw_attr.is_empty() || raw_attr.starts_with('#') {
                continue;
            }

            let label = extract_embed_label(el);
            let Some((resolved, used_dummy_origin)) =
                resolve_embed_url(raw_attr, base_url.as_ref())
            else {
                continue;
            };

            // 3a. Canvas LTI retrieve / media_objects_iframe with `url=` query target.
            if let Some(decoded_target) = extract_lti_retrieve_target(&resolved) {
                record_embedded_target(
                    &decoded_target,
                    label,
                    institution_base_url,
                    &mut refs,
                    &mut seen_embedded,
                    &mut seen_external,
                );
                continue;
            }

            // 3b. Embedded Canvas file inside iframe/object/video/audio.
            if let Some(CanvasLinkKind::File {
                course_id,
                file_id,
                verifier,
            }) = resolve_canvas_kind(raw_attr, base_url.as_ref(), institution_base_url)
            {
                if seen_file_ids.insert(file_id) {
                    refs.canvas_files.push(EmbeddedCanvasFile {
                        file_id,
                        course_id: course_id.or(Some(default_course_id)),
                        verifier,
                        raw_url: raw_attr.to_string(),
                        anchor_text: label,
                        is_image: false,
                    });
                }
                continue;
            }

            // 3c. Canvas `media_objects_iframe` (without external `url=` param).
            if is_canvas_media_iframe(&resolved, used_dummy_origin, institution_base_url) {
                let norm_str = if used_dummy_origin {
                    raw_attr.to_string()
                } else {
                    normalize_url(resolved.as_str())
                        .map(|u| u.to_string())
                        .unwrap_or_else(|_| resolved.to_string())
                };
                if seen_embedded.insert(norm_str.clone()) {
                    refs.embedded_links.push(ExtractedExternalLink {
                        original_url: raw_attr.to_string(),
                        normalized_url: norm_str,
                        anchor_text: label,
                    });
                }
                continue;
            }

            // 3d. Direct external iframe/embed/object/video/audio URL.
            if !used_dummy_origin
                && matches!(resolved.scheme(), "http" | "https")
                && !is_institution_url(&resolved, institution_base_url)
            {
                if let Ok(norm) = normalize_url(resolved.as_str()) {
                    let norm_str = norm.to_string();
                    if seen_embedded.insert(norm_str.clone()) {
                        refs.embedded_links.push(ExtractedExternalLink {
                            original_url: raw_attr.to_string(),
                            normalized_url: norm_str.clone(),
                            anchor_text: label.clone(),
                        });
                    }
                    if seen_external.insert(norm_str.clone()) {
                        refs.external_links.push(ExtractedExternalLink {
                            original_url: raw_attr.to_string(),
                            normalized_url: norm_str,
                            anchor_text: label,
                        });
                    }
                }
            }
        }
    }

    // 4. Extract plain-text `http(s)://...` URLs from text nodes not inside `<a>`, `<script>`, `<style>`.
    collect_plain_text_links(
        frag.root_element(),
        base_url.as_ref(),
        institution_base_url,
        default_course_id,
        &mut refs,
        &mut seen_file_ids,
        &mut seen_pages,
        &mut seen_embedded,
        &mut seen_external,
    );

    refs
}

/// Extracts direct downloadable document links (`.pdf`, `.pptx`, `.ppt`, `.docx`, `.xlsx`,
/// `.ipynb`, `.zip`, `.csv`, `.txt`, `.md`) from an external course website HTML page,
/// strictly restricted to the **exact same host and parent directory path prefix** as `page_url`,
/// deduplicated in document order and capped at `max_links` (default 50).
pub fn extract_same_prefix_document_links(
    html: &str,
    page_url: &Url,
    max_links: usize,
) -> Vec<ExtractedExternalLink> {
    if max_links == 0 {
        return Vec::new();
    }

    let document = Html::parse_document(html);
    let Ok(a_sel) = Selector::parse("a[href]") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for el in document.select(&a_sel) {
        if out.len() >= max_links {
            break;
        }
        let href = el.value().attr("href").map(str::trim).unwrap_or("");
        if href.is_empty() || href.starts_with('#') {
            continue;
        }
        let Ok(resolved) = page_url.join(href) else {
            continue;
        };
        let Ok(norm) = normalize_url(resolved.as_str()) else {
            continue;
        };
        if !is_same_prefix_course_document_url(&norm, page_url) {
            continue;
        }
        let norm_str = norm.to_string();
        if seen.insert(norm_str.clone()) {
            out.push(ExtractedExternalLink {
                original_url: norm_str.clone(),
                normalized_url: norm_str,
                anchor_text: extract_anchor_label(el),
            });
        }
    }

    out
}

fn extract_anchor_label(el: ElementRef<'_>) -> Option<String> {
    let text = el.text().collect::<Vec<_>>().join(" ");
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !collapsed.is_empty() {
        Some(collapsed)
    } else {
        el.value()
            .attr("title")
            .or_else(|| el.value().attr("aria-label"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }
}

fn extract_embed_label(el: ElementRef<'_>) -> Option<String> {
    for attr in ["title", "aria-label", "alt"] {
        if let Some(val) = el
            .value()
            .attr(attr)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(val.to_string());
        }
    }
    if el.value().name().eq_ignore_ascii_case("source") {
        if let Some(parent_el) = el.parent().and_then(ElementRef::wrap) {
            for attr in ["title", "aria-label"] {
                if let Some(val) = parent_el
                    .value()
                    .attr(attr)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

/// Resolves an embed attribute (`src`/`data`) into `(Url, used_dummy_origin)`.
fn resolve_embed_url(raw: &str, base_url: Option<&Url>) -> Option<(Url, bool)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("//") {
        let scheme = base_url.map(Url::scheme).unwrap_or("https");
        let parsed = Url::parse(&format!("{scheme}:{trimmed}")).ok()?;
        return Some((parsed, false));
    }
    if trimmed.starts_with('/') {
        return match base_url {
            Some(base) => base.join(trimmed).ok().map(|u| (u, false)),
            None => Url::parse(&format!("https://canvas.local{trimmed}"))
                .ok()
                .map(|u| (u, true)),
        };
    }
    if let Ok(parsed) = Url::parse(trimmed) {
        return Some((parsed, false));
    }
    base_url.and_then(|base| base.join(trimmed).ok().map(|u| (u, false)))
}

fn is_canvas_media_iframe(
    url: &Url,
    used_dummy_origin: bool,
    institution_base_url: Option<&str>,
) -> bool {
    if !url
        .path()
        .to_ascii_lowercase()
        .contains("/media_objects_iframe")
    {
        return false;
    }
    if used_dummy_origin || is_institution_url(url, institution_base_url) {
        return true;
    }
    url.host_str()
        .map(|h| {
            let lower = h.to_ascii_lowercase();
            lower == "instructure.com" || lower.ends_with(".instructure.com")
        })
        .unwrap_or(false)
}

fn record_embedded_target(
    target_url: &str,
    label: Option<String>,
    institution_base_url: Option<&str>,
    refs: &mut ExtractedHtmlReferences,
    seen_embedded: &mut HashSet<String>,
    seen_external: &mut HashSet<String>,
) {
    let Ok(norm) = normalize_url(target_url) else {
        return;
    };
    if !matches!(norm.scheme(), "http" | "https") {
        return;
    }
    let norm_str = norm.to_string();
    if seen_embedded.insert(norm_str.clone()) {
        refs.embedded_links.push(ExtractedExternalLink {
            original_url: target_url.to_string(),
            normalized_url: norm_str.clone(),
            anchor_text: label.clone(),
        });
    }
    if !is_institution_url(&norm, institution_base_url) && seen_external.insert(norm_str.clone()) {
        refs.external_links.push(ExtractedExternalLink {
            original_url: target_url.to_string(),
            normalized_url: norm_str,
            anchor_text: label,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_plain_text_links(
    el_ref: ElementRef<'_>,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    default_course_id: i64,
    refs: &mut ExtractedHtmlReferences,
    seen_file_ids: &mut HashSet<i64>,
    seen_pages: &mut HashSet<(i64, String)>,
    seen_embedded: &mut HashSet<String>,
    seen_external: &mut HashSet<String>,
) {
    for child in el_ref.children() {
        match child.value() {
            Node::Text(t) => {
                for raw_url in extract_plain_text_urls(&t.text) {
                    if let Ok(parsed) = Url::parse(&raw_url) {
                        if let Some(decoded_target) = extract_lti_retrieve_target(&parsed) {
                            record_embedded_target(
                                &decoded_target,
                                None,
                                institution_base_url,
                                refs,
                                seen_embedded,
                                seen_external,
                            );
                            continue;
                        }
                    }

                    if let Some(kind) =
                        resolve_canvas_kind(&raw_url, base_url, institution_base_url)
                    {
                        match kind {
                            CanvasLinkKind::File {
                                course_id,
                                file_id,
                                verifier,
                            } => {
                                if seen_file_ids.insert(file_id) {
                                    refs.canvas_files.push(EmbeddedCanvasFile {
                                        file_id,
                                        course_id: course_id.or(Some(default_course_id)),
                                        verifier,
                                        raw_url,
                                        anchor_text: None,
                                        is_image: false,
                                    });
                                }
                            }
                            CanvasLinkKind::Page { course_id, slug } => {
                                if seen_pages.insert((course_id, slug.clone())) {
                                    refs.canvas_pages.push(EmbeddedCanvasPage {
                                        course_id,
                                        slug,
                                        raw_url,
                                        anchor_text: None,
                                    });
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }

                    if let Ok(norm) = normalize_url(&raw_url) {
                        if matches!(norm.scheme(), "http" | "https")
                            && !is_institution_url(&norm, institution_base_url)
                        {
                            let norm_str = norm.to_string();
                            if seen_external.insert(norm_str.clone()) {
                                refs.external_links.push(ExtractedExternalLink {
                                    original_url: raw_url,
                                    normalized_url: norm_str,
                                    anchor_text: None,
                                });
                            }
                        }
                    }
                }
            }
            Node::Element(el) => {
                let tag = el.name().to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "a" | "script" | "style" | "noscript" | "template"
                ) {
                    continue;
                }
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_plain_text_links(
                        child_el,
                        base_url,
                        institution_base_url,
                        default_course_id,
                        refs,
                        seen_file_ids,
                        seen_pages,
                        seen_embedded,
                        seen_external,
                    );
                }
            }
            _ => {}
        }
    }
}

/// Resolves a raw `href`/`src`/`data-api-endpoint` string into a `CanvasLinkKind`
/// if it is a relative Canvas path or belongs to the institution / Instructure host.
fn resolve_canvas_kind(
    raw: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
) -> Option<CanvasLinkKind> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Relative path (starts with `/`): parse using a dummy origin if no base_url is configured.
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        let joined = match base_url {
            Some(base) => base.join(trimmed).ok()?,
            None => Url::parse(&format!("https://canvas.local{trimmed}")).ok()?,
        };
        return parse_canvas_link_kind(&joined);
    }

    let parsed = Url::parse(trimmed).ok()?;
    let is_canvas_host = is_institution_url(&parsed, institution_base_url)
        || parsed
            .host_str()
            .map(|h| {
                let lower = h.to_ascii_lowercase();
                lower == "instructure.com" || lower.ends_with(".instructure.com")
            })
            .unwrap_or(false);

    if is_canvas_host {
        return parse_canvas_link_kind(&parsed);
    }

    None
}

fn resolve_url_candidate(raw: &str, base_url: Option<&Url>) -> Option<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(u) = Url::parse(trimmed) {
        return Some(u);
    }
    base_url.and_then(|b| b.join(trimmed).ok())
}

/// Sanitizes Canvas HTML via `ammonia` and rewrites snapshot links with
/// `data-locker-kind="file|page|article|bookmark"` + `data-locker-id="..."`,
/// rewriting image `src` attributes to `locker-asset://localhost/...`.
pub fn render_canvas_html_snapshot(
    raw_html: &str,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
) -> String {
    let frag = Html::parse_fragment(raw_html);
    let base_url = institution_base_url.and_then(|b| Url::parse(b.trim()).ok());
    let mut rewritten = String::with_capacity(raw_html.len() + 256);

    serialize_snapshot_children(
        frag.root_element(),
        base_url.as_ref(),
        institution_base_url,
        rewrite_map,
        &mut rewritten,
    );

    build_ammonia_builder(false).clean(&rewritten).to_string()
}

fn serialize_snapshot_children(
    parent: ElementRef<'_>,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
    out: &mut String,
) {
    for child in parent.children() {
        match child.value() {
            Node::Text(t) => out.push_str(&escape_html_text(&t.text)),
            Node::Element(_) => {
                if let Some(el_ref) = ElementRef::wrap(child) {
                    serialize_snapshot_element(
                        el_ref,
                        base_url,
                        institution_base_url,
                        rewrite_map,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
}

fn serialize_snapshot_element(
    el_ref: ElementRef<'_>,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
    out: &mut String,
) {
    let el = el_ref.value();
    let tag = el.name().to_ascii_lowercase();
    if matches!(
        tag.as_str(),
        "script" | "style" | "iframe" | "object" | "embed"
    ) {
        return;
    }

    if tag == "a" {
        let href = el.attr("href").map(str::trim).unwrap_or("");
        let api_ep = el.attr("data-api-endpoint").map(str::trim).unwrap_or("");
        let (new_href, locker_kind, locker_id) =
            resolve_snapshot_anchor(href, api_ep, base_url, institution_base_url, rewrite_map);

        out.push_str("<a");
        if let Some(h) = new_href {
            out.push_str(" href=\"");
            out.push_str(&escape_html_attr(&h));
            out.push('"');
        }
        if let Some(title) = el.attr("title") {
            out.push_str(" title=\"");
            out.push_str(&escape_html_attr(title));
            out.push('"');
        }
        if let (Some(kind), Some(id)) = (locker_kind, locker_id) {
            out.push_str(" data-locker-kind=\"");
            out.push_str(kind);
            out.push_str("\" data-locker-id=\"");
            out.push_str(&escape_html_attr(&id));
            out.push('"');
        }
        out.push('>');
        serialize_snapshot_children(el_ref, base_url, institution_base_url, rewrite_map, out);
        out.push_str("</a>");
        return;
    }

    if tag == "img" {
        let src = el.attr("src").map(str::trim).unwrap_or("");
        let api_ep = el.attr("data-api-endpoint").map(str::trim).unwrap_or("");
        let new_src =
            resolve_snapshot_img_src(src, api_ep, base_url, institution_base_url, rewrite_map);

        out.push_str("<img");
        if let Some(s) = new_src {
            out.push_str(" src=\"");
            out.push_str(&escape_html_attr(&s));
            out.push('"');
        }
        for attr_name in ["alt", "title", "width", "height"] {
            if let Some(v) = el.attr(attr_name) {
                out.push(' ');
                out.push_str(attr_name);
                out.push_str("=\"");
                out.push_str(&escape_html_attr(v));
                out.push('"');
            }
        }
        out.push('>');
        return;
    }

    out.push('<');
    out.push_str(&tag);
    for (name, val) in el.attrs() {
        let attr_l = name.to_ascii_lowercase();
        if attr_l.starts_with("on") {
            continue;
        }
        out.push(' ');
        out.push_str(&attr_l);
        out.push_str("=\"");
        out.push_str(&escape_html_attr(val));
        out.push('"');
    }
    out.push('>');
    if is_void_element(&tag) {
        return;
    }
    serialize_snapshot_children(el_ref, base_url, institution_base_url, rewrite_map, out);
    out.push_str("</");
    out.push_str(&tag);
    out.push('>');
}

fn resolve_snapshot_anchor(
    href: &str,
    api_endpoint: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
) -> (Option<String>, Option<&'static str>, Option<String>) {
    // 1. Canvas file / page via data-api-endpoint or href.
    for candidate in [api_endpoint, href] {
        if candidate.is_empty() {
            continue;
        }
        if let Some(kind) = resolve_canvas_kind(candidate, base_url, institution_base_url) {
            match kind {
                CanvasLinkKind::File { file_id, .. } => {
                    if let Some(target) = rewrite_map.canvas_files.get(&file_id) {
                        return (
                            Some(encode_locker_asset_url(&target.local_path)),
                            Some("file"),
                            Some(target.entity_id.clone()),
                        );
                    }
                }
                CanvasLinkKind::Page { course_id, slug } => {
                    if let Some(target) = rewrite_map.canvas_pages.get(&(course_id, slug)) {
                        return (
                            Some(encode_locker_asset_url(&target.local_path)),
                            Some("page"),
                            Some(target.entity_id.clone()),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // 2. Harvested external resource / bookmark.
    if !href.is_empty() {
        if let Some(ext) = rewrite_map.lookup_external(href) {
            match (ext.tier, ext.status) {
                (
                    LinkedResourceTier::ExternalFile,
                    LinkedResourceStatus::Downloaded | LinkedResourceStatus::ManualAttached,
                ) => {
                    if let Some(ref lp) = ext.local_path {
                        return (
                            Some(encode_locker_asset_url(lp)),
                            Some("file"),
                            Some(ext.resource_id.clone()),
                        );
                    }
                }
                (LinkedResourceTier::WebArticle, LinkedResourceStatus::Archived) => {
                    let target_path = ext.snapshot_path.as_deref().or(ext.local_path.as_deref());
                    let new_href = target_path
                        .map(encode_locker_asset_url)
                        .unwrap_or_else(|| ext.original_url.clone());
                    return (
                        Some(new_href),
                        Some("article"),
                        Some(ext.resource_id.clone()),
                    );
                }
                _ => {
                    return (
                        Some(ext.original_url.clone()),
                        Some("bookmark"),
                        Some(ext.resource_id.clone()),
                    );
                }
            }
        }
    }

    if href.is_empty() {
        (None, None, None)
    } else {
        (Some(href.to_string()), None, None)
    }
}

fn resolve_snapshot_img_src(
    src: &str,
    api_endpoint: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
) -> Option<String> {
    for candidate in [src, api_endpoint] {
        if candidate.is_empty() {
            continue;
        }
        if let Some(CanvasLinkKind::File { file_id, .. }) =
            resolve_canvas_kind(candidate, base_url, institution_base_url)
        {
            if let Some(target) = rewrite_map.canvas_files.get(&file_id) {
                return Some(encode_locker_asset_url(&target.local_path));
            }
        }
    }

    if let Some(blob_path) = rewrite_map.localized_images.get(src) {
        return Some(encode_locker_asset_url(blob_path));
    }

    if src.is_empty() {
        None
    } else {
        Some(src.to_string())
    }
}

/// Converts Canvas HTML into clean GitHub-Flavored Markdown while rewriting all links
/// to local relative paths and appending concise archive/status annotations.
pub fn render_canvas_markdown(
    raw_html: &str,
    from_file_rel: &str,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
) -> String {
    let frag = Html::parse_fragment(raw_html);
    let base_url = institution_base_url.and_then(|b| Url::parse(b.trim()).ok());
    let mut rewritten = String::with_capacity(raw_html.len() + 256);

    serialize_markdown_prep_children(
        frag.root_element(),
        from_file_rel,
        base_url.as_ref(),
        institution_base_url,
        rewrite_map,
        &mut rewritten,
    );

    let sanitized = build_ammonia_builder(true).clean(&rewritten).to_string();
    html_to_markdown(&sanitized)
}

fn serialize_markdown_prep_children(
    parent: ElementRef<'_>,
    from_file_rel: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
    out: &mut String,
) {
    for child in parent.children() {
        match child.value() {
            Node::Text(t) => out.push_str(&escape_html_text(&t.text)),
            Node::Element(_) => {
                if let Some(el_ref) = ElementRef::wrap(child) {
                    serialize_markdown_prep_element(
                        el_ref,
                        from_file_rel,
                        base_url,
                        institution_base_url,
                        rewrite_map,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
}

fn serialize_markdown_prep_element(
    el_ref: ElementRef<'_>,
    from_file_rel: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
    out: &mut String,
) {
    let el = el_ref.value();
    let tag = el.name().to_ascii_lowercase();
    if matches!(
        tag.as_str(),
        "script" | "style" | "iframe" | "object" | "embed"
    ) {
        return;
    }

    if tag == "a" {
        let href = el.attr("href").map(str::trim).unwrap_or("");
        let api_ep = el.attr("data-api-endpoint").map(str::trim).unwrap_or("");
        let (new_href, suffix_note) = resolve_markdown_anchor(
            href,
            api_ep,
            from_file_rel,
            base_url,
            institution_base_url,
            rewrite_map,
        );

        out.push_str("<a");
        if let Some(h) = new_href {
            out.push_str(" href=\"");
            out.push_str(&escape_html_attr(&h));
            out.push('"');
        }
        if let Some(title) = el.attr("title") {
            out.push_str(" title=\"");
            out.push_str(&escape_html_attr(title));
            out.push('"');
        }
        out.push('>');
        serialize_markdown_prep_children(
            el_ref,
            from_file_rel,
            base_url,
            institution_base_url,
            rewrite_map,
            out,
        );
        out.push_str("</a>");
        if let Some(note) = suffix_note {
            out.push_str(" <em>(");
            out.push_str(&escape_html_text(&note));
            out.push_str(")</em>");
        }
        return;
    }

    if tag == "img" {
        let src = el.attr("src").map(str::trim).unwrap_or("");
        let api_ep = el.attr("data-api-endpoint").map(str::trim).unwrap_or("");
        let new_src = resolve_markdown_img_src(
            src,
            api_ep,
            from_file_rel,
            base_url,
            institution_base_url,
            rewrite_map,
        );

        out.push_str("<img");
        if let Some(s) = new_src {
            out.push_str(" src=\"");
            out.push_str(&escape_html_attr(&s));
            out.push('"');
        }
        if let Some(alt) = el.attr("alt") {
            out.push_str(" alt=\"");
            out.push_str(&escape_html_attr(alt));
            out.push('"');
        }
        out.push('>');
        return;
    }

    out.push('<');
    out.push_str(&tag);
    for (name, val) in el.attrs() {
        let attr_l = name.to_ascii_lowercase();
        if attr_l.starts_with("on") {
            continue;
        }
        out.push(' ');
        out.push_str(&attr_l);
        out.push_str("=\"");
        out.push_str(&escape_html_attr(val));
        out.push('"');
    }
    out.push('>');
    if is_void_element(&tag) {
        return;
    }
    serialize_markdown_prep_children(
        el_ref,
        from_file_rel,
        base_url,
        institution_base_url,
        rewrite_map,
        out,
    );
    out.push_str("</");
    out.push_str(&tag);
    out.push('>');
}

fn resolve_markdown_anchor(
    href: &str,
    api_endpoint: &str,
    from_file_rel: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
) -> (Option<String>, Option<String>) {
    // 1. Canvas internal file or page.
    for candidate in [api_endpoint, href] {
        if candidate.is_empty() {
            continue;
        }
        if let Some(kind) = resolve_canvas_kind(candidate, base_url, institution_base_url) {
            match kind {
                CanvasLinkKind::File { file_id, .. } => {
                    if let Some(target) = rewrite_map.canvas_files.get(&file_id) {
                        return (
                            Some(compute_relative_path(from_file_rel, &target.local_path)),
                            None,
                        );
                    }
                }
                CanvasLinkKind::Page { course_id, slug } => {
                    if let Some(target) = rewrite_map.canvas_pages.get(&(course_id, slug)) {
                        return (
                            Some(compute_relative_path(from_file_rel, &target.local_path)),
                            None,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // 2. Harvested external PDF / archived article / Tier 4 bookmark.
    if !href.is_empty() {
        if let Some(ext) = rewrite_map.lookup_external(href) {
            let domain = ext
                .domain
                .clone()
                .or_else(|| extract_domain(&ext.original_url));
            match (ext.tier, ext.status) {
                (
                    LinkedResourceTier::ExternalFile,
                    LinkedResourceStatus::Downloaded | LinkedResourceStatus::ManualAttached,
                )
                | (LinkedResourceTier::WebArticle, LinkedResourceStatus::Archived) => {
                    if let Some(ref lp) = ext.local_path {
                        let note = domain
                            .map(|d| format!("archived from {d}"))
                            .unwrap_or_else(|| "archived locally".to_string());
                        return (Some(compute_relative_path(from_file_rel, lp)), Some(note));
                    }
                }
                _ => {
                    let note = bookmark_status_note(ext.status).to_string();
                    return (Some(ext.original_url.clone()), Some(note));
                }
            }
        }
    }

    if href.is_empty() {
        (None, None)
    } else {
        (Some(href.to_string()), None)
    }
}

fn resolve_markdown_img_src(
    src: &str,
    api_endpoint: &str,
    from_file_rel: &str,
    base_url: Option<&Url>,
    institution_base_url: Option<&str>,
    rewrite_map: &LinkRewriteMap,
) -> Option<String> {
    for candidate in [src, api_endpoint] {
        if candidate.is_empty() {
            continue;
        }
        if let Some(CanvasLinkKind::File { file_id, .. }) =
            resolve_canvas_kind(candidate, base_url, institution_base_url)
        {
            if let Some(target) = rewrite_map.canvas_files.get(&file_id) {
                return Some(compute_relative_path(from_file_rel, &target.local_path));
            }
        }
    }

    if let Some(blob_path) = rewrite_map.localized_images.get(src) {
        return Some(compute_relative_path(from_file_rel, blob_path));
    }

    if src.is_empty() {
        None
    } else {
        Some(src.to_string())
    }
}

/// Concise human-readable status note appended next to Tier 4 bookmarks in generated Markdown.
pub fn bookmark_status_note(status: LinkedResourceStatus) -> &'static str {
    match status {
        LinkedResourceStatus::AuthRequired => "External link — sign-in required",
        LinkedResourceStatus::Paywalled => "External link — paywalled",
        LinkedResourceStatus::StreamingEmbed => "External link — streaming/interactive",
        LinkedResourceStatus::ExternalPlatform => "External platform",
        LinkedResourceStatus::TooLarge => "External link — exceeded size limit",
        LinkedResourceStatus::Unreachable => "External link — unreachable",
        LinkedResourceStatus::Pending => "External link",
        LinkedResourceStatus::Downloaded
        | LinkedResourceStatus::Archived
        | LinkedResourceStatus::ManualAttached => "Archived locally",
    }
}

pub(crate) fn is_void_element(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

pub(crate) fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn escape_html_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}
