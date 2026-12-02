use std::collections::{HashMap, HashSet};

use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

use crate::harvester::classifier::{
    is_cloud_storage_host, is_known_paywall_host, is_login_or_sso_redirect, HarvesterConfig,
};
use crate::harvester::downloader::{extension_from_content_type, sha256_hex, ExternalHttpClient};
use crate::harvester::html_parser::{
    build_ammonia_builder, encode_locker_asset_url, escape_html_attr, escape_html_text,
    html_to_markdown, is_void_element,
};
use crate::models::LinkedResourceStatus;

/// An inline article image downloaded and localized into `.locker/blobs/<resource_id>/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizedBlob {
    pub original_url: String,
    pub relative_path: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

/// Extracted public web article ready for dual vault storage (Markdown + offline HTML snapshot).
#[derive(Debug, Clone)]
pub struct ExtractedArticle {
    pub title: String,
    pub author: Option<String>,
    pub markdown: String,
    pub snapshot_html: String,
    pub plain_text: String,
    pub reading_time_min: i64,
    pub localized_blobs: Vec<LocalizedBlob>,
}

/// Outcome of running readability extraction & gate/bot-wall detection on a fetched HTML page.
#[derive(Debug, Clone)]
pub enum ReadabilityOutcome {
    Archived(ExtractedArticle),
    Downgraded {
        status: LinkedResourceStatus,
        reason: String,
    },
}

/// Tags stripped unconditionally during main-content readability extraction.
const STRIP_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "iframe", "object", "embed", "nav", "header",
    "footer", "aside", "form", "button", "input", "select", "textarea", "dialog", "svg", "canvas",
];

/// Class/id tokens indicating page chrome, ads, cookie banners, or navigation noise.
const NOISE_TOKENS: &[&str] = &[
    "sidebar",
    "navbar",
    "nav",
    "navigation",
    "menu",
    "cookie",
    "cookies",
    "consent",
    "gdpr",
    "banner",
    "advert",
    "advertisement",
    "ads",
    "ad",
    "adslot",
    "promo",
    "newsletter",
    "subscribe",
    "subscription",
    "social",
    "share",
    "related",
    "comments",
    "comment",
    "breadcrumb",
    "breadcrumbs",
    "popup",
    "modal",
    "footer",
    "masthead",
    "topbar",
    "toolbar",
];

/// Class/id tokens indicating primary readable article content.
const POSITIVE_TOKENS: &[&str] = &[
    "article", "content", "post", "entry", "prose", "story", "body", "main", "reading", "markdown",
    "paper", "essay", "chapter",
];

/// Extracts a readable public web article, checking for auth/paywall/bot-wall gates first,
/// sanitizing via `ammonia`, localizing inline images through the safe cookie-free client,
/// and generating both YAML-frontmattered Markdown and a self-contained HTML snapshot.
pub async fn extract_article(
    resource_id: &str,
    final_url: &Url,
    raw_html: &str,
    anchor_text: Option<&str>,
    client: &ExternalHttpClient,
    config: &HarvesterConfig,
) -> ReadabilityOutcome {
    let (title, author, sanitized_fragment) = {
        let document = Html::parse_document(raw_html);
        let title = extract_title(&document, anchor_text, final_url);
        let author = extract_author(&document);

        let extracted_fragment = extract_main_content_html(&document, final_url);
        let plain_text = extract_plain_text(&extracted_fragment);

        if let Some((status, reason)) =
            detect_gate_or_bot_wall(final_url, raw_html, &title, &document, &plain_text)
        {
            return ReadabilityOutcome::Downgraded { status, reason };
        }

        // Sanitize extracted HTML via ammonia before image localization.
        let sanitized = build_ammonia_builder(false)
            .clean(&extracted_fragment)
            .to_string();
        (title, author, sanitized)
    };

    // Localize inline images (capped at max_image_bytes per image and max_article_images_bytes total).
    let (localized_fragment, localized_blobs) =
        localize_inline_images(resource_id, &sanitized_fragment, final_url, client, config).await;

    // Re-sanitize after rewriting image src to locker-asset:// so zero unsafe markup can slip in.
    let final_body_html = build_ammonia_builder(false)
        .clean(&localized_fragment)
        .to_string();

    let final_plain = extract_plain_text(&final_body_html);
    let word_count = final_plain.split_whitespace().count();
    let reading_time_min = ((word_count as f64 / 220.0).ceil() as i64).max(1);

    let body_md = html_to_markdown(&final_body_html);
    let fetched_at = chrono::Utc::now().to_rfc3339();
    let markdown = build_article_markdown(
        resource_id,
        &title,
        author.as_deref(),
        final_url.as_str(),
        reading_time_min,
        &fetched_at,
        &body_md,
    );
    let snapshot_html = build_article_snapshot_html(&title, final_url.as_str(), &final_body_html);

    ReadabilityOutcome::Archived(ExtractedArticle {
        title,
        author,
        markdown,
        snapshot_html,
        plain_text: final_plain,
        reading_time_min,
        localized_blobs,
    })
}

/// Pure synchronous readability extraction helper (no image network fetches) useful for
/// unit testing DOM extraction, sanitization, and gate/bot-wall heuristics.
pub fn extract_article_offline(
    resource_id: &str,
    final_url: &Url,
    raw_html: &str,
    anchor_text: Option<&str>,
) -> ReadabilityOutcome {
    let document = Html::parse_document(raw_html);
    let title = extract_title(&document, anchor_text, final_url);
    let author = extract_author(&document);

    let extracted_fragment = extract_main_content_html(&document, final_url);
    let plain_text = extract_plain_text(&extracted_fragment);

    if let Some((status, reason)) =
        detect_gate_or_bot_wall(final_url, raw_html, &title, &document, &plain_text)
    {
        return ReadabilityOutcome::Downgraded { status, reason };
    }

    let final_body_html = build_ammonia_builder(false)
        .clean(&extracted_fragment)
        .to_string();
    let final_plain = extract_plain_text(&final_body_html);
    let word_count = final_plain.split_whitespace().count();
    let reading_time_min = ((word_count as f64 / 220.0).ceil() as i64).max(1);

    let body_md = html_to_markdown(&final_body_html);
    let fetched_at = chrono::Utc::now().to_rfc3339();
    let markdown = build_article_markdown(
        resource_id,
        &title,
        author.as_deref(),
        final_url.as_str(),
        reading_time_min,
        &fetched_at,
        &body_md,
    );
    let snapshot_html = build_article_snapshot_html(&title, final_url.as_str(), &final_body_html);

    ReadabilityOutcome::Archived(ExtractedArticle {
        title,
        author,
        markdown,
        snapshot_html,
        plain_text: final_plain,
        reading_time_min,
        localized_blobs: Vec::new(),
    })
}

/// Detects expired, deleted, or access-denied SharePoint / OneDrive / Box / Dropbox / Google Drive
/// HTML shells so they are downgraded cleanly to `Unreachable` or `AuthRequired` instead of being
/// archived as web articles.
pub fn detect_expired_cloud_link_shell(
    final_url: &Url,
    raw_html: &str,
    title: &str,
    extracted_text: &str,
) -> Option<(LinkedResourceStatus, String)> {
    let is_cloud = is_cloud_storage_host(final_url);
    let html_lower = raw_html.to_ascii_lowercase();
    let title_lower = title.to_ascii_lowercase();
    let text_lower = extracted_text.to_ascii_lowercase();
    let char_count = extracted_text.trim().chars().count();

    // High-confidence expired / missing file shell phrases (SharePoint, OneDrive, Box, Dropbox, Drive).
    let strong_expired_cues = [
        "sorry, the link has expired",
        "this link has expired",
        "this shared link has expired",
        "this item might not exist or is no longer available",
        "this item might have been deleted",
        "404 file not found",
        "this shared file or folder link has been removed",
        "the file you're looking for has been moved or deleted",
        "that file isn't here anymore",
        "sorry, the file you have requested does not exist",
        "this file has been deleted",
    ];
    if char_count < 2500
        && strong_expired_cues
            .iter()
            .any(|c| title_lower.contains(c) || text_lower.contains(c) || html_lower.contains(c))
    {
        return Some((
            LinkedResourceStatus::Unreachable,
            "Cloud link has expired or the target item is no longer available".to_string(),
        ));
    }

    if is_cloud && char_count < 2500 {
        let cloud_not_found_cues = [
            "link has expired",
            "file not found",
            "item not found",
            "page not found",
            "no longer available",
            "does not exist",
            "doesn't exist",
            "has been removed",
            "was deleted",
        ];
        if cloud_not_found_cues
            .iter()
            .any(|c| title_lower.contains(c) || text_lower.contains(c))
        {
            return Some((
                LinkedResourceStatus::Unreachable,
                "Cloud storage page indicates an expired or missing item".to_string(),
            ));
        }

        let cloud_auth_cues = [
            "access denied",
            "you need access",
            "request access",
            "you don't have access",
            "you do not have access",
            "you need permission",
            "you do not have permission",
            "sign in - google accounts",
            "sign in to your account",
            "sign in to view",
            "sign in to access",
            "verify your identity",
        ];
        if cloud_auth_cues
            .iter()
            .any(|c| title_lower.contains(c) || text_lower.contains(c) || html_lower.contains(c))
        {
            return Some((
                LinkedResourceStatus::AuthRequired,
                "Cloud storage link requires sign-in or access permission".to_string(),
            ));
        }
    }

    // Specific Google/Microsoft cloud permission/sign-in shell cues even on proxied/test origins.
    let strong_cloud_auth_cues = [
        "sign in - google accounts",
        "you need access",
        "sign in to your microsoft account",
    ];
    if char_count < 1500
        && strong_cloud_auth_cues
            .iter()
            .any(|c| title_lower.contains(c) || text_lower.contains(c) || html_lower.contains(c))
    {
        return Some((
            LinkedResourceStatus::AuthRequired,
            "Cloud resource requires account sign-in or access permission".to_string(),
        ));
    }

    None
}

/// Detects auth walls, login forms, bot challenges, expired cloud shells, and paywalled/JS-only
/// gated shells BEFORE archiving so Locker never archives useless "Please log in" or error pages.
pub fn detect_gate_or_bot_wall(
    final_url: &Url,
    raw_html: &str,
    title: &str,
    document: &Html,
    extracted_text: &str,
) -> Option<(LinkedResourceStatus, String)> {
    if is_login_or_sso_redirect(final_url) {
        return Some((
            LinkedResourceStatus::AuthRequired,
            "Destination URL is a login or SSO gate".to_string(),
        ));
    }

    if let Some(cloud_rejection) =
        detect_expired_cloud_link_shell(final_url, raw_html, title, extracted_text)
    {
        return Some(cloud_rejection);
    }

    let html_lower = raw_html.to_ascii_lowercase();
    let title_lower = title.to_ascii_lowercase();
    let text_lower = extracted_text.to_ascii_lowercase();
    let char_count = extracted_text.trim().chars().count();

    // 1. Bot-challenge / anti-bot gates (never attempt to bypass).
    let strong_bot_markers = [
        "cf-browser-verification",
        "cf-challenge",
        "__cf_chl_",
        "challenge-platform",
        "just a moment...",
        "checking your browser",
        "attention required! | cloudflare",
        "verify you are human",
        "px-captcha",
        "arkoselabs",
        "datadome",
    ];
    if strong_bot_markers.iter().any(|m| html_lower.contains(m)) && char_count < 1200 {
        return Some((
            LinkedResourceStatus::AuthRequired,
            "Page is gated behind a bot-verification challenge".to_string(),
        ));
    }

    let captcha_markers = ["g-recaptcha", "h-captcha", "hcaptcha", "turnstile"];
    if captcha_markers.iter().any(|m| html_lower.contains(m)) && char_count < 600 {
        return Some((
            LinkedResourceStatus::AuthRequired,
            "Page requires CAPTCHA verification".to_string(),
        ));
    }

    // 2. Login form shells (<input type="password"> with short readable content).
    if let Ok(pw_sel) = Selector::parse("input[type='password']") {
        if document.select(&pw_sel).next().is_some() && char_count < 600 {
            return Some((
                LinkedResourceStatus::AuthRequired,
                "Page presents a sign-in form".to_string(),
            ));
        }
    }

    let login_title_cues = [
        "sign in",
        "log in",
        "login",
        "authentication required",
        "access denied",
        "unauthorized",
        "institutional login",
    ];
    if login_title_cues.iter().any(|c| title_lower.contains(c)) && char_count < 400 {
        return Some((
            LinkedResourceStatus::AuthRequired,
            "Page title indicates an authentication gate".to_string(),
        ));
    }

    // 3. Paywall markers / institutional subscription shells.
    let paywall_cues = [
        "subscribe to read",
        "subscription required",
        "purchase this article",
        "get full access",
        "sign in to read the full article",
        "this content is for subscribers",
        "institutional access required",
        "already a subscriber",
        "unlock this article",
    ];
    if paywall_cues
        .iter()
        .any(|c| text_lower.contains(c) || html_lower.contains(c))
        && char_count < 600
    {
        return Some((
            LinkedResourceStatus::Paywalled,
            "Page appears to be behind a subscription paywall".to_string(),
        ));
    }

    // 4. Short / minimal readable text (< 150 chars) on gated or JS-only shells.
    if char_count < 150 {
        if is_known_paywall_host(final_url) {
            return Some((
                LinkedResourceStatus::Paywalled,
                "Minimal readable text on a paywalled publication".to_string(),
            ));
        }
        let gated_cues = [
            "please log in",
            "please sign in",
            "sign in to continue",
            "log in to continue",
            "enable javascript",
            "javascript is required",
            "cookies must be enabled",
            "access restricted",
            "forbidden",
            "unauthorized",
            "subscribe",
        ];
        if gated_cues
            .iter()
            .any(|c| html_lower.contains(c) || text_lower.contains(c))
        {
            let status = if html_lower.contains("subscribe") || html_lower.contains("paywall") {
                LinkedResourceStatus::Paywalled
            } else {
                LinkedResourceStatus::AuthRequired
            };
            return Some((
                status,
                "Minimal readable text on a gated or JavaScript-only page".to_string(),
            ));
        }
        // Even without explicit login wording, < 150 chars is not a meaningful archived article.
        return Some((
            LinkedResourceStatus::AuthRequired,
            format!("Insufficient readable article text extracted ({char_count} chars)"),
        ));
    }

    None
}

fn extract_title(document: &Html, anchor_text: Option<&str>, final_url: &Url) -> String {
    let meta_selectors = [
        "meta[property='og:title']",
        "meta[name='twitter:title']",
        "meta[name='citation_title']",
    ];
    for sel_str in meta_selectors {
        if let Ok(sel) = Selector::parse(sel_str) {
            if let Some(el) = document.select(&sel).next() {
                if let Some(content) = el.value().attr("content") {
                    let trimmed = content.trim();
                    if !trimmed.is_empty() {
                        return trimmed.to_string();
                    }
                }
            }
        }
    }

    if let Ok(sel) = Selector::parse("article h1, main h1, [role='main'] h1, h1") {
        if let Some(el) = document.select(&sel).next() {
            let text = el.text().collect::<Vec<_>>().join(" ");
            let cleaned = collapse_ws(&text);
            if !cleaned.is_empty() && cleaned.len() <= 240 {
                return cleaned;
            }
        }
    }

    if let Ok(sel) = Selector::parse("title") {
        if let Some(el) = document.select(&sel).next() {
            let text = el.text().collect::<Vec<_>>().join(" ");
            let cleaned = collapse_ws(&text);
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }

    if let Some(anchor) = anchor_text.map(str::trim).filter(|s| !s.is_empty()) {
        return anchor.to_string();
    }

    final_url
        .host_str()
        .unwrap_or("Archived Article")
        .to_string()
}

fn extract_author(document: &Html) -> Option<String> {
    let meta_selectors = [
        "meta[name='author']",
        "meta[property='article:author']",
        "meta[name='citation_author']",
    ];
    for sel_str in meta_selectors {
        if let Ok(sel) = Selector::parse(sel_str) {
            if let Some(el) = document.select(&sel).next() {
                if let Some(content) = el.value().attr("content") {
                    let trimmed = content.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }

    if let Ok(sel) = Selector::parse("[rel='author'], .author, .byline") {
        if let Some(el) = document.select(&sel).next() {
            let text = collapse_ws(&el.text().collect::<Vec<_>>().join(" "));
            if !text.is_empty() && text.len() <= 120 {
                return Some(text);
            }
        }
    }

    None
}

/// Selects the highest-scoring readable container (`<article>`, `<main>`, `[role="main"]`,
/// or highest text-density block container) and renders it to cleaned HTML with resolved URLs.
pub fn extract_main_content_html(document: &Html, base_url: &Url) -> String {
    // 1. Prefer semantic primary containers if they contain substantial readable text.
    if let Ok(primary_sel) = Selector::parse("article, main, [role='main']") {
        let mut best_primary: Option<(f64, ElementRef<'_>)> = None;
        for el in document.select(&primary_sel) {
            let score = score_candidate_element(el);
            let text_len = cleaned_text_length(el);
            if text_len >= 120 {
                match best_primary {
                    Some((best_score, _)) if score <= best_score => {}
                    _ => best_primary = Some((score, el)),
                }
            }
        }
        if let Some((_, best)) = best_primary {
            return serialize_cleaned_subtree(best, base_url, true);
        }
    }

    // 2. Fall back to scoring candidate block containers by text density.
    if let Ok(block_sel) = Selector::parse("section, div") {
        let mut best_block: Option<(f64, ElementRef<'_>)> = None;
        for el in document.select(&block_sel) {
            if is_noise_element(el) {
                continue;
            }
            let text_len = cleaned_text_length(el);
            if text_len < 100 {
                continue;
            }
            let score = score_candidate_element(el);
            match best_block {
                Some((best_score, _)) if score <= best_score => {}
                _ => best_block = Some((score, el)),
            }
        }
        if let Some((_, best)) = best_block {
            return serialize_cleaned_subtree(best, base_url, true);
        }
    }

    // 3. Final fallback: body element with noise subtrees stripped.
    if let Ok(body_sel) = Selector::parse("body") {
        if let Some(body) = document.select(&body_sel).next() {
            return serialize_cleaned_subtree(body, base_url, true);
        }
    }

    serialize_cleaned_subtree(document.root_element(), base_url, true)
}

fn score_candidate_element(el: ElementRef<'_>) -> f64 {
    let mut text_len = 0usize;
    let mut link_text_len = 0usize;
    let mut paragraph_count = 0usize;
    let mut comma_count = 0usize;

    collect_metrics(
        el,
        false,
        true,
        &mut text_len,
        &mut link_text_len,
        &mut paragraph_count,
        &mut comma_count,
    );

    let mut score =
        (text_len as f64) + (paragraph_count as f64 * 40.0) + (comma_count as f64 * 12.0)
            - (link_text_len as f64 * 0.65);

    let tag = el.value().name().to_ascii_lowercase();
    if tag == "article" {
        score += 180.0;
    } else if tag == "main" {
        score += 140.0;
    }

    let tokens = class_and_id_tokens(el);
    if tokens.iter().any(|t| POSITIVE_TOKENS.contains(&t.as_str())) {
        score += 120.0;
    }
    if tokens.iter().any(|t| NOISE_TOKENS.contains(&t.as_str())) {
        score -= 200.0;
    }

    // Penalize ultra-high link density (navigation menus).
    if text_len > 0 {
        let link_ratio = (link_text_len as f64) / (text_len as f64);
        if link_ratio > 0.5 {
            score *= 0.25;
        }
    }

    score
}

fn collect_metrics(
    el: ElementRef<'_>,
    in_link: bool,
    is_root: bool,
    text_len: &mut usize,
    link_text_len: &mut usize,
    paragraph_count: &mut usize,
    comma_count: &mut usize,
) {
    let tag = el.value().name().to_ascii_lowercase();
    if STRIP_TAGS.contains(&tag.as_str()) {
        return;
    }
    if !is_root
        && !matches!(tag.as_str(), "html" | "body" | "main" | "article")
        && is_noise_element(el)
    {
        return;
    }
    if tag == "p" {
        *paragraph_count += 1;
    }
    let child_in_link = in_link || tag == "a";
    for child in el.children() {
        match child.value() {
            Node::Text(t) => {
                let trimmed = t.text.trim();
                if !trimmed.is_empty() {
                    let len = trimmed.chars().count();
                    *text_len += len;
                    if child_in_link {
                        *link_text_len += len;
                    }
                    *comma_count += trimmed.matches(',').count();
                }
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_metrics(
                        child_el,
                        child_in_link,
                        false,
                        text_len,
                        link_text_len,
                        paragraph_count,
                        comma_count,
                    );
                }
            }
            _ => {}
        }
    }
}

fn cleaned_text_length(el: ElementRef<'_>) -> usize {
    let mut text_len = 0;
    let mut link_len = 0;
    let mut p_count = 0;
    let mut comma_count = 0;
    collect_metrics(
        el,
        false,
        true,
        &mut text_len,
        &mut link_len,
        &mut p_count,
        &mut comma_count,
    );
    text_len
}

fn is_noise_element(el: ElementRef<'_>) -> bool {
    let tag = el.value().name().to_ascii_lowercase();
    if STRIP_TAGS.contains(&tag.as_str()) {
        return true;
    }

    if let Some(role) = el.value().attr("role") {
        let role_l = role.trim().to_ascii_lowercase();
        if matches!(
            role_l.as_str(),
            "navigation" | "banner" | "contentinfo" | "complementary" | "search" | "dialog"
        ) {
            return true;
        }
    }

    if el.value().attr("hidden").is_some()
        || el
            .value()
            .attr("aria-hidden")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    {
        return true;
    }

    // Never strip top-level semantic containers solely on a noisy body/main class (e.g. `has-sidebar`).
    if matches!(tag.as_str(), "html" | "body" | "main" | "article") {
        return false;
    }

    let tokens = class_and_id_tokens(el);
    let has_noise = tokens.iter().any(|t| NOISE_TOKENS.contains(&t.as_str()));
    let has_positive = tokens.iter().any(|t| POSITIVE_TOKENS.contains(&t.as_str()));
    has_noise && !has_positive
}

fn class_and_id_tokens(el: ElementRef<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for attr_name in ["class", "id"] {
        if let Some(val) = el.value().attr(attr_name) {
            for part in val.split(|c: char| !c.is_ascii_alphanumeric()) {
                let lower = part.trim().to_ascii_lowercase();
                if !lower.is_empty() {
                    out.push(lower);
                }
            }
        }
    }
    out
}

fn serialize_cleaned_subtree(el: ElementRef<'_>, base_url: &Url, is_root: bool) -> String {
    let mut out = String::new();
    serialize_cleaned_element(el, base_url, is_root, &mut out);
    out
}

fn serialize_cleaned_element(
    el_ref: ElementRef<'_>,
    base_url: &Url,
    is_root: bool,
    out: &mut String,
) {
    let el = el_ref.value();
    let tag = el.name().to_ascii_lowercase();
    if STRIP_TAGS.contains(&tag.as_str()) {
        return;
    }
    if !is_root && is_noise_element(el_ref) {
        return;
    }

    // Unwrap outer `body` / `html` wrapper so we produce a clean fragment.
    if matches!(tag.as_str(), "html" | "body") {
        for child in el_ref.children() {
            match child.value() {
                Node::Text(t) => out.push_str(&escape_html_text(&t.text)),
                Node::Element(_) => {
                    if let Some(child_el) = ElementRef::wrap(child) {
                        serialize_cleaned_element(child_el, base_url, false, out);
                    }
                }
                _ => {}
            }
        }
        return;
    }

    out.push('<');
    out.push_str(&tag);
    for (name, val) in el.attrs() {
        let attr_l = name.to_ascii_lowercase();
        let resolved_val = if (tag == "a" && attr_l == "href") || (tag == "img" && attr_l == "src")
        {
            let trimmed = val.trim();
            if let Ok(joined) = base_url.join(trimmed) {
                joined.to_string()
            } else {
                trimmed.to_string()
            }
        } else {
            val.to_string()
        };
        out.push(' ');
        out.push_str(&attr_l);
        out.push_str("=\"");
        out.push_str(&escape_html_attr(&resolved_val));
        out.push('"');
    }
    out.push('>');

    if is_void_element(&tag) {
        return;
    }

    for child in el_ref.children() {
        match child.value() {
            Node::Text(t) => out.push_str(&escape_html_text(&t.text)),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    serialize_cleaned_element(child_el, base_url, false, out);
                }
            }
            _ => {}
        }
    }

    out.push_str("</");
    out.push_str(&tag);
    out.push('>');
}

async fn localize_inline_images(
    resource_id: &str,
    sanitized_html: &str,
    base_url: &Url,
    client: &ExternalHttpClient,
    config: &HarvesterConfig,
) -> (String, Vec<LocalizedBlob>) {
    // Collect unique candidate image URLs in document order.
    let image_urls: Vec<String> = {
        let frag = Html::parse_fragment(sanitized_html);
        let mut seen = HashSet::new();
        let mut urls = Vec::new();
        if let Ok(img_sel) = Selector::parse("img[src]") {
            for img in frag.select(&img_sel) {
                if let Some(src) = img.value().attr("src") {
                    let trimmed = src.trim();
                    if trimmed.is_empty()
                        || crate::harvester::html_parser::is_locker_asset_url(trimmed)
                    {
                        continue;
                    }
                    let abs = base_url
                        .join(trimmed)
                        .map(|u| u.to_string())
                        .unwrap_or_else(|_| trimmed.to_string());
                    if (abs.starts_with("http://") || abs.starts_with("https://"))
                        && seen.insert(abs.clone())
                    {
                        urls.push(abs);
                    }
                }
            }
        }
        urls
    };

    let mut url_to_asset: HashMap<String, String> = HashMap::new();
    let mut blobs: Vec<LocalizedBlob> = Vec::new();
    let mut total_bytes: u64 = 0;

    for img_url in image_urls {
        let remaining = config.max_article_images_bytes.saturating_sub(total_bytes);
        if remaining == 0 {
            break;
        }
        let cap = config.max_image_bytes.min(remaining);
        if let Ok((bytes, content_type, final_img_url)) = client.fetch_image(&img_url, cap).await {
            if bytes.is_empty() {
                continue;
            }
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            let hash_prefix = &sha256_hex(&bytes)[..12];
            let ext = content_type
                .as_deref()
                .and_then(extension_from_content_type)
                .or_else(|| {
                    final_img_url
                        .path_segments()
                        .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                        .and_then(|seg| seg.rsplit_once('.').map(|(_, e)| e))
                        .and_then(|e| match e.to_ascii_lowercase().as_str() {
                            "png" => Some("png"),
                            "jpg" | "jpeg" => Some("jpg"),
                            "gif" => Some("gif"),
                            "webp" => Some("webp"),
                            "svg" => Some("svg"),
                            "avif" => Some("avif"),
                            _ => None,
                        })
                })
                .unwrap_or("png");

            let rel_path = format!(".locker/blobs/{resource_id}/{hash_prefix}.{ext}");
            let asset_url = encode_locker_asset_url(&rel_path);
            url_to_asset.insert(img_url.clone(), asset_url);
            blobs.push(LocalizedBlob {
                original_url: img_url,
                relative_path: rel_path,
                content_type,
                bytes,
            });
        }
    }

    if url_to_asset.is_empty() {
        return (sanitized_html.to_string(), blobs);
    }

    let rewritten = rewrite_img_srcs(sanitized_html, base_url, &url_to_asset);
    (rewritten, blobs)
}

fn rewrite_img_srcs(html: &str, base_url: &Url, url_to_asset: &HashMap<String, String>) -> String {
    let frag = Html::parse_fragment(html);
    let mut out = String::with_capacity(html.len() + 128);
    serialize_children_with_img_rewrite(frag.root_element(), base_url, url_to_asset, &mut out);
    out
}

fn serialize_children_with_img_rewrite(
    parent: ElementRef<'_>,
    base_url: &Url,
    url_to_asset: &HashMap<String, String>,
    out: &mut String,
) {
    for child in parent.children() {
        match child.value() {
            Node::Text(t) => out.push_str(&escape_html_text(&t.text)),
            Node::Element(_) => {
                if let Some(el_ref) = ElementRef::wrap(child) {
                    let el = el_ref.value();
                    let tag = el.name().to_ascii_lowercase();
                    out.push('<');
                    out.push_str(&tag);
                    for (name, val) in el.attrs() {
                        let attr_l = name.to_ascii_lowercase();
                        let final_val = if tag == "img" && attr_l == "src" {
                            let abs = base_url
                                .join(val.trim())
                                .map(|u| u.to_string())
                                .unwrap_or_else(|_| val.trim().to_string());
                            url_to_asset
                                .get(&abs)
                                .or_else(|| url_to_asset.get(val.trim()))
                                .cloned()
                                .unwrap_or_else(|| val.to_string())
                        } else {
                            val.to_string()
                        };
                        out.push(' ');
                        out.push_str(&attr_l);
                        out.push_str("=\"");
                        out.push_str(&escape_html_attr(&final_val));
                        out.push('"');
                    }
                    out.push('>');
                    if !is_void_element(&tag) {
                        serialize_children_with_img_rewrite(el_ref, base_url, url_to_asset, out);
                        out.push_str("</");
                        out.push_str(&tag);
                        out.push('>');
                    }
                }
            }
            _ => {}
        }
    }
}

fn extract_plain_text(html_fragment: &str) -> String {
    let frag = Html::parse_fragment(html_fragment);
    let raw = frag.root_element().text().collect::<Vec<_>>().join(" ");
    collapse_ws(&raw)
}

fn collapse_ws(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn yaml_quote(s: &str) -> String {
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
        .replace('\r', "");
    format!("\"{escaped}\"")
}

fn build_article_markdown(
    resource_id: &str,
    title: &str,
    author: Option<&str>,
    source_url: &str,
    reading_time_min: i64,
    fetched_at: &str,
    body_md: &str,
) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str("locker_type: harvested_article\n");
    out.push_str(&format!("resource_id: {}\n", yaml_quote(resource_id)));
    out.push_str(&format!("title: {}\n", yaml_quote(title)));
    if let Some(a) = author {
        out.push_str(&format!("author: {}\n", yaml_quote(a)));
    }
    out.push_str(&format!("source_url: {}\n", yaml_quote(source_url)));
    out.push_str(&format!("reading_time_min: {reading_time_min}\n"));
    out.push_str(&format!("fetched_at: {}\n", yaml_quote(fetched_at)));
    out.push_str("---\n\n");
    if !body_md.trim_start().starts_with("# ") {
        out.push_str(&format!("# {title}\n\n"));
    }
    out.push_str(body_md.trim());
    out.push('\n');
    out
}

fn build_article_snapshot_html(title: &str, source_url: &str, body_html: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<meta name=\"locker-source-url\" content=\"{}\">\n</head>\n<body>\n<article>\n{}\n</article>\n</body>\n</html>\n",
        escape_html_text(title),
        escape_html_attr(source_url),
        body_html
    )
}
