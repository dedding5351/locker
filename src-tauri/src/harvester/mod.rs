pub mod classifier;
pub mod downloader;
pub mod html_parser;
pub mod readability;

#[cfg(test)]
mod tests;

use url::Url;

use crate::error::LockerResult;
use crate::harvester::classifier::{
    classify_url, compute_resource_id, detect_platform_from_url, extract_domain,
    has_attachment_disposition, host_matches_domain, is_cloud_storage_host,
    is_downloadable_content_type, is_external_platform_url, is_html_content_type, normalize_url,
    url_path_extension, CanvasLinkKind, DetectedPlatformKind, HarvesterConfig, SsrfRejection,
    UrlClassification,
};
use crate::harvester::downloader::{
    extract_filename, looks_like_html_bytes, sha256_hex, ExternalHttpClient, FetchOutcome,
};
use crate::harvester::readability::{
    detect_expired_cloud_link_shell, extract_article, LocalizedBlob, ReadabilityOutcome,
};
use crate::models::{LinkedResourceStatus, LinkedResourceTier};

/// Input describing a single depth-1 URL discovered in Canvas course content.
#[derive(Debug, Clone)]
pub struct HarvestRequest {
    pub course_id: i64,
    pub original_url: String,
    pub anchor_text: Option<String>,
    pub institution_base_url: Option<String>,
}

/// Complete outcome of harvesting one URL through Locker's 4-tier pipeline.
#[derive(Debug, Clone)]
pub enum HarvestOutcome {
    /// Non-HTTP(S) scheme (`mailto:`, `javascript:`, `tel:`, `file:`, `data:`) — ignored cleanly.
    IgnoredScheme { reason: String },
    /// Tier 1: belongs to Canvas (handled by Canvas crawler, not external harvester).
    CanvasInternal { kind: CanvasLinkKind },
    /// Tier 2: downloaded external binary document (PDF, DOCX, PPTX, CSV, ZIP, etc.).
    DownloadedFile {
        resource_id: String,
        original_url: String,
        final_url: String,
        title: String,
        filename: String,
        content_type: String,
        size_bytes: i64,
        sha256: String,
        http_status: i64,
        bytes: Vec<u8>,
    },
    /// Tier 3: public web article extracted via readability into Markdown + offline HTML snapshot.
    ArchivedArticle {
        resource_id: String,
        original_url: String,
        final_url: String,
        title: String,
        author: Option<String>,
        markdown: String,
        snapshot_html: String,
        plain_text: String,
        reading_time_min: i64,
        http_status: i64,
        blobs: Vec<LocalizedBlob>,
    },
    /// Tier 4: preserved external bookmark (streaming/LTI, auth-required, paywalled, too-large, unreachable).
    Bookmark {
        resource_id: String,
        original_url: String,
        final_url: Option<String>,
        title: String,
        status: LinkedResourceStatus,
        http_status: Option<i64>,
        error_message: Option<String>,
    },
}

/// Enriched harvest outcome carrying external-platform metadata alongside [`HarvestOutcome`],
/// allowing callers (such as `sync`) to distinguish `ExternalPlatform` vs `StreamingEmbed`
/// cleanly without changing `HarvestOutcome::Bookmark`'s existing fields.
#[derive(Debug, Clone)]
pub struct DetailedHarvestOutcome {
    pub outcome: HarvestOutcome,
    pub platform_hint: Option<DetectedPlatformKind>,
    pub is_external_platform: bool,
}

impl HarvestOutcome {
    /// Detects the external academic or media platform from this outcome's final or original URL.
    pub fn platform_hint(&self) -> Option<DetectedPlatformKind> {
        let (final_url, original_url) = match self {
            Self::DownloadedFile {
                final_url,
                original_url,
                ..
            }
            | Self::ArchivedArticle {
                final_url,
                original_url,
                ..
            } => (Some(final_url.as_str()), original_url.as_str()),
            Self::Bookmark {
                final_url,
                original_url,
                ..
            } => (final_url.as_deref(), original_url.as_str()),
            Self::IgnoredScheme { .. } | Self::CanvasInternal { .. } => return None,
        };

        final_url
            .and_then(|u| Url::parse(u).ok())
            .and_then(|u| detect_platform_from_url(&u))
            .or_else(|| {
                Url::parse(original_url)
                    .ok()
                    .and_then(|u| detect_platform_from_url(&u))
            })
    }

    /// Returns `true` when this outcome is a Tier 4 bookmark for a non-video external academic
    /// platform (Gradescope, Piazza, Ed Discussion, HBSP, Canvas New Quizzes, courseware, etc.)
    /// rather than a video streaming embed, auth wall, paywall, or error.
    pub fn is_external_platform(&self) -> bool {
        let Self::Bookmark {
            status,
            final_url,
            original_url,
            ..
        } = self
        else {
            return false;
        };

        if *status == LinkedResourceStatus::ExternalPlatform {
            return true;
        }
        if *status != LinkedResourceStatus::StreamingEmbed {
            return false;
        }

        final_url
            .as_deref()
            .and_then(|u| Url::parse(u).ok())
            .map(|u| is_external_platform_url(&u))
            .unwrap_or(false)
            || Url::parse(original_url)
                .ok()
                .map(|u| is_external_platform_url(&u))
                .unwrap_or(false)
    }
}

/// High-level 4-tier Deep Link Harvester facade (depth = 1 strictly, cookie-free, SSRF-guarded).
#[derive(Debug, Clone)]
pub struct DeepLinkHarvester {
    client: ExternalHttpClient,
}

impl DeepLinkHarvester {
    pub fn new(config: HarvesterConfig) -> LockerResult<Self> {
        Ok(Self {
            client: ExternalHttpClient::new(config)?,
        })
    }

    pub fn config(&self) -> &HarvesterConfig {
        self.client.config()
    }

    pub fn client(&self) -> &ExternalHttpClient {
        &self.client
    }

    /// Executes the 4-tier classification + fetch + extraction pipeline for a single depth-1 URL,
    /// returning enriched platform metadata alongside [`HarvestOutcome`].
    pub async fn harvest_url_detailed(&self, req: HarvestRequest) -> DetailedHarvestOutcome {
        let outcome = self.harvest_url(req).await;
        let platform_hint = outcome.platform_hint();
        let is_external_platform = outcome.is_external_platform();
        DetailedHarvestOutcome {
            outcome,
            platform_hint,
            is_external_platform,
        }
    }

    /// Executes the 4-tier classification + fetch + extraction pipeline for a single depth-1 URL.
    pub async fn harvest_url(&self, req: HarvestRequest) -> HarvestOutcome {
        let config = self.client.config();

        let normalized = match normalize_url(&req.original_url) {
            Ok(u) => u,
            Err(SsrfRejection::UnsupportedScheme(scheme)) => {
                return HarvestOutcome::IgnoredScheme {
                    reason: format!("Unsupported scheme `{scheme}`"),
                };
            }
            Err(rej) => {
                let resource_id = compute_resource_id(req.course_id, req.original_url.trim());
                return HarvestOutcome::Bookmark {
                    resource_id,
                    original_url: req.original_url.clone(),
                    final_url: None,
                    title: default_title(&req.original_url, req.anchor_text.as_deref()),
                    status: LinkedResourceStatus::Unreachable,
                    http_status: None,
                    error_message: Some(rej.to_string()),
                };
            }
        };

        let normalized_str = normalized.to_string();
        let resource_id = compute_resource_id(req.course_id, &normalized_str);

        let classification =
            match classify_url(&normalized_str, req.institution_base_url.as_deref(), config) {
                Ok(c) => c,
                Err(SsrfRejection::UnsupportedScheme(scheme)) => {
                    return HarvestOutcome::IgnoredScheme {
                        reason: format!("Unsupported scheme `{scheme}`"),
                    };
                }
                Err(rej) => {
                    return HarvestOutcome::Bookmark {
                        resource_id,
                        original_url: req.original_url,
                        final_url: Some(normalized_str),
                        title: default_title(normalized.as_str(), req.anchor_text.as_deref()),
                        status: LinkedResourceStatus::Unreachable,
                        http_status: None,
                        error_message: Some(rej.to_string()),
                    };
                }
            };

        match classification {
            UrlClassification::CanvasInternal { canvas_kind } => {
                HarvestOutcome::CanvasInternal { kind: canvas_kind }
            }
            UrlClassification::Bookmark { status, reason, .. } => HarvestOutcome::Bookmark {
                resource_id,
                original_url: req.original_url,
                final_url: Some(normalized_str),
                title: default_title(normalized.as_str(), req.anchor_text.as_deref()),
                status,
                http_status: None,
                error_message: Some(reason),
            },
            UrlClassification::ExternalFile {
                canonical_download_url,
                ..
            } => {
                if !config.harvest_external_pdfs {
                    return HarvestOutcome::Bookmark {
                        resource_id,
                        original_url: req.original_url,
                        final_url: Some(normalized_str),
                        title: default_title(normalized.as_str(), req.anchor_text.as_deref()),
                        status: LinkedResourceStatus::Pending,
                        http_status: None,
                        error_message: Some("External file harvesting disabled in settings".into()),
                    };
                }

                let used_canonical = canonical_download_url.is_some();
                let outcome = self
                    .client
                    .fetch_resource(
                        &normalized_str,
                        canonical_download_url.as_deref(),
                        config.max_external_file_bytes(),
                    )
                    .await;
                self.finalize_fetch(
                    resource_id,
                    req,
                    normalized,
                    LinkedResourceTier::ExternalFile,
                    used_canonical,
                    outcome,
                )
                .await
            }
            UrlClassification::WebArticle => {
                if !config.harvest_web_articles && !config.harvest_external_pdfs {
                    return HarvestOutcome::Bookmark {
                        resource_id,
                        original_url: req.original_url,
                        final_url: Some(normalized_str),
                        title: default_title(normalized.as_str(), req.anchor_text.as_deref()),
                        status: LinkedResourceStatus::Pending,
                        http_status: None,
                        error_message: Some("External harvesting disabled in settings".into()),
                    };
                }

                let outcome = self
                    .client
                    .fetch_resource(&normalized_str, None, config.max_external_file_bytes())
                    .await;
                self.finalize_fetch(
                    resource_id,
                    req,
                    normalized,
                    LinkedResourceTier::WebArticle,
                    false,
                    outcome,
                )
                .await
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn harvest_with_canonical_override(
        &self,
        req: HarvestRequest,
        canonical_download_url: &str,
    ) -> HarvestOutcome {
        let normalized = normalize_url(&req.original_url).expect("valid test URL");
        let normalized_str = normalized.to_string();
        let resource_id = compute_resource_id(req.course_id, &normalized_str);
        let outcome = self
            .client
            .fetch_resource(
                &normalized_str,
                Some(canonical_download_url),
                self.client.config().max_external_file_bytes(),
            )
            .await;
        self.finalize_fetch(
            resource_id,
            req,
            normalized,
            LinkedResourceTier::ExternalFile,
            true,
            outcome,
        )
        .await
    }

    async fn finalize_fetch(
        &self,
        resource_id: String,
        req: HarvestRequest,
        initial_url: Url,
        initial_tier: LinkedResourceTier,
        used_canonical_download: bool,
        outcome: FetchOutcome,
    ) -> HarvestOutcome {
        let config = self.client.config();

        let (final_url, status_code, content_type, content_disposition, bytes) = match outcome {
            FetchOutcome::Success {
                final_url,
                status_code,
                content_type,
                content_disposition,
                bytes,
            } => (
                final_url,
                status_code,
                content_type,
                content_disposition,
                bytes,
            ),
            FetchOutcome::Downgraded {
                final_url,
                status,
                http_status,
                reason,
            } => {
                return HarvestOutcome::Bookmark {
                    resource_id,
                    original_url: req.original_url,
                    final_url: final_url.map(|u| u.to_string()),
                    title: default_title(initial_url.as_str(), req.anchor_text.as_deref()),
                    status,
                    http_status: http_status.map(i64::from),
                    error_message: Some(reason),
                };
            }
        };

        let ct_ref = content_type.as_deref().unwrap_or("");
        let looks_like_pdf = bytes.starts_with(b"%PDF-");
        let is_attachment = has_attachment_disposition(content_disposition.as_deref());
        let is_html_source_file = initial_tier == LinkedResourceTier::ExternalFile
            && matches!(
                url_path_extension(&initial_url).as_deref(),
                Some("html" | "htm")
            );
        let body_looks_like_html =
            !looks_like_pdf && !is_html_source_file && looks_like_html_bytes(&bytes);
        let is_html = !looks_like_pdf
            && !is_html_source_file
            && (is_html_content_type(ct_ref) || body_looks_like_html);
        let is_doc = looks_like_pdf
            || is_attachment
            || (is_downloadable_content_type(ct_ref) && !body_looks_like_html)
            || (initial_tier == LinkedResourceTier::ExternalFile && !is_html);

        // Route to Tier 2: External downloadable file.
        if is_doc {
            if !config.harvest_external_pdfs {
                return HarvestOutcome::Bookmark {
                    resource_id,
                    original_url: req.original_url,
                    final_url: Some(final_url.to_string()),
                    title: default_title(final_url.as_str(), req.anchor_text.as_deref()),
                    status: LinkedResourceStatus::Pending,
                    http_status: Some(i64::from(status_code)),
                    error_message: Some("External file harvesting disabled in settings".into()),
                };
            }

            let effective_ct = if looks_like_pdf {
                "application/pdf".to_string()
            } else if !ct_ref.is_empty() {
                ct_ref
                    .split(';')
                    .next()
                    .unwrap_or("application/octet-stream")
                    .trim()
                    .to_string()
            } else {
                "application/octet-stream".to_string()
            };

            let filename = extract_filename(
                content_disposition.as_deref(),
                &final_url,
                req.anchor_text.as_deref(),
                Some(&effective_ct),
            );
            let title = req
                .anchor_text
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| filename.clone());
            let sha256 = sha256_hex(&bytes);
            let size_bytes = bytes.len() as i64;

            return HarvestOutcome::DownloadedFile {
                resource_id,
                original_url: req.original_url,
                final_url: final_url.to_string(),
                title,
                filename,
                content_type: effective_ct,
                size_bytes,
                sha256,
                http_status: i64::from(status_code),
                bytes,
            };
        }

        // Route to Tier 3: Public web article (`text/html`).
        if is_html {
            let raw_html = String::from_utf8_lossy(&bytes);

            // Guard: When a canonicalized cloud download URL (Google Docs/Slides/Sheets/Drive,
            // Dropbox, etc.) returns an HTML page instead of a binary file, NEVER archive HTML
            // login/viewer junk — cleanly downgrade to `Unreachable` (if expired) or `AuthRequired`.
            let is_non_arxiv_canonical_cloud = initial_tier == LinkedResourceTier::ExternalFile
                && (is_cloud_storage_host(&initial_url)
                    || is_cloud_storage_host(&final_url)
                    || (used_canonical_download && !is_arxiv_url(&initial_url)));
            if is_non_arxiv_canonical_cloud {
                let doc = scraper::Html::parse_document(&raw_html);
                let html_title = scraper::Selector::parse("title")
                    .ok()
                    .and_then(|sel| doc.select(&sel).next())
                    .map(|el| el.text().collect::<Vec<_>>().join(" "))
                    .unwrap_or_default();
                let plain_text = doc.root_element().text().collect::<Vec<_>>().join(" ");
                let (status, reason) = detect_expired_cloud_link_shell(
                    &final_url,
                    &raw_html,
                    &html_title,
                    &plain_text,
                )
                .unwrap_or_else(|| {
                    (
                        LinkedResourceStatus::AuthRequired,
                        "Cloud file download returned an HTML login or permission page instead of a file"
                            .to_string(),
                    )
                });
                return HarvestOutcome::Bookmark {
                    resource_id,
                    original_url: req.original_url,
                    final_url: Some(final_url.to_string()),
                    title: default_title(initial_url.as_str(), req.anchor_text.as_deref()),
                    status,
                    http_status: Some(i64::from(status_code)),
                    error_message: Some(reason),
                };
            }

            if !config.harvest_web_articles {
                return HarvestOutcome::Bookmark {
                    resource_id,
                    original_url: req.original_url,
                    final_url: Some(final_url.to_string()),
                    title: default_title(final_url.as_str(), req.anchor_text.as_deref()),
                    status: LinkedResourceStatus::Pending,
                    http_status: Some(i64::from(status_code)),
                    error_message: Some("Web article archiving disabled in settings".into()),
                };
            }

            match extract_article(
                &resource_id,
                &final_url,
                &raw_html,
                req.anchor_text.as_deref(),
                &self.client,
                config,
            )
            .await
            {
                ReadabilityOutcome::Archived(article) => HarvestOutcome::ArchivedArticle {
                    resource_id,
                    original_url: req.original_url,
                    final_url: final_url.to_string(),
                    title: article.title,
                    author: article.author,
                    markdown: article.markdown,
                    snapshot_html: article.snapshot_html,
                    plain_text: article.plain_text,
                    reading_time_min: article.reading_time_min,
                    http_status: i64::from(status_code),
                    blobs: article.localized_blobs,
                },
                ReadabilityOutcome::Downgraded { status, reason } => HarvestOutcome::Bookmark {
                    resource_id,
                    original_url: req.original_url,
                    final_url: Some(final_url.to_string()),
                    title: default_title(final_url.as_str(), req.anchor_text.as_deref()),
                    status,
                    http_status: Some(i64::from(status_code)),
                    error_message: Some(reason),
                },
            }
        } else {
            // Non-HTML, non-document payload (e.g. JSON API or media stream) -> clean bookmark.
            HarvestOutcome::Bookmark {
                resource_id,
                original_url: req.original_url,
                final_url: Some(final_url.to_string()),
                title: default_title(final_url.as_str(), req.anchor_text.as_deref()),
                status: LinkedResourceStatus::Unreachable,
                http_status: Some(i64::from(status_code)),
                error_message: Some(format!("Unsupported external Content-Type `{ct_ref}`")),
            }
        }
    }
}

fn is_arxiv_url(url: &Url) -> bool {
    url.host_str()
        .map(|h| host_matches_domain(h, "arxiv.org"))
        .unwrap_or(false)
}

fn default_title(url_str: &str, anchor_text: Option<&str>) -> String {
    if let Some(anchor) = anchor_text.map(str::trim).filter(|s| !s.is_empty()) {
        return anchor.to_string();
    }
    extract_domain(url_str).unwrap_or_else(|| url_str.to_string())
}
