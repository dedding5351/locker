//! Pure-Rust document converters, file classifiers, and pre-flight PDF analyzers
//! for Locker's Gemini Notebook Smart Bundler.
//!
//! Zero external binaries or network calls: uses only Locker's existing Cargo crates
//! (`lopdf`, `pdf-extract`, `zip`, `quick-xml`, `serde_json`, `htmd`, `ammonia`, `mime_guess`, `url`).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use regex::Regex;
use url::Url;
use zip::ZipArchive;

use crate::db::strip_yaml_frontmatter;
use crate::error::{LockerError, LockerResult};
use crate::harvester::html_parser::{html_to_markdown, sanitize_html};
use crate::models::SkippedCourseItemReason;
use crate::search::extractor::extract_text_from_file;
use crate::vault::fs_ops::{read_file_capped, sha256_file};

/// Maximum raw `.xlsx` workbook file size read into memory for Markdown conversion (50 MiB).
pub const MAX_XLSX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Maximum decompressed size of a single XML entry inside an `.xlsx` ZIP archive (16 MiB).
pub const MAX_XLSX_XML_ENTRY_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum cumulative decompressed XML bytes read from a single `.xlsx` ZIP archive (64 MiB).
pub const MAX_XLSX_TOTAL_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// Gemini Notebook per-source binary file limit (200 MiB).
pub const MAX_SOURCE_BYTES: u64 = 200 * 1024 * 1024;

/// Gemini Notebook inline `textContent` API byte limit (1,000,000 bytes).
pub const MAX_INLINE_TEXT_BYTES: usize = 1_000_000;

/// Safe byte threshold at which Markdown digests are split into `Part 1`, `Part 2`, ...
pub const DIGEST_SPLIT_BYTES: usize = 850_000;

/// Safe word threshold at which Markdown digests are split into `Part 1`, `Part 2`, ...
pub const DIGEST_SPLIT_WORDS: u64 = 400_000;

/// Minimum image size kept as a standalone visual source (15 KiB).
/// Smaller images are typically Canvas UI icons, spacer gifs, or email badges.
pub const MIN_IMAGE_BYTES: u64 = 15 * 1024;

/// Threshold above which a single `.md` / `.txt` file stays standalone instead of bundling into a digest.
pub const STANDALONE_TEXT_WORD_THRESHOLD: u64 = 80_000;

/// Minimum non-whitespace characters expected in a text-searchable PDF before flagging as scanned.
pub const SCANNED_PDF_MIN_CHARS: usize = 40;

/// Maximum rows emitted per worksheet when converting `.xlsx` to Markdown tables.
pub const MAX_XLSX_ROWS_PER_SHEET: usize = 2_000;

/// Maximum characters emitted per Jupyter code cell output.
pub const MAX_IPYNB_OUTPUT_CHARS: usize = 1_500;

/// Explicit framing banner required at the top of any Markdown digest containing student work.
pub const STUDENT_WORK_FRAMING_BANNER: &str = "> NOTE: The following section contains STUDENT SUBMITTED WORK and INSTRUCTOR FEEDBACK (not canonical lecture notes). Use it to identify mistakes, rubric deductions, and areas for review.";

/// Pre-flight inspection result for a `.pdf` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfPreflightOutcome {
    /// Text-searchable PDF ready for standalone upload or Tier-2 merging.
    Ok {
        page_count: usize,
        extracted_chars: usize,
        estimated_words: u64,
    },
    /// Image-only or scanned PDF: kept in the plan with a transparent `scanned_pdf` warning.
    Scanned {
        page_count: usize,
        extracted_chars: usize,
        estimated_words: u64,
    },
    /// Password-protected / encrypted PDF that cannot be opened with an empty password.
    Encrypted,
    /// Malformed or unreadable PDF that could not be parsed by `lopdf`.
    Corrupted(String),
}

/// Deterministic routing decision for a local file based on extension, MIME type, and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDisposition {
    /// Upload natively as an individual source with its exact IANA MIME type.
    StandaloneNative { mime_type: String },
    /// Convert spreadsheet workbook to Markdown tables.
    ConvertXlsx,
    /// Convert Jupyter notebook JSON to Markdown (stripping base64 image blobs).
    ConvertIpynb,
    /// Convert standalone HTML file to clean Markdown.
    ConvertHtml,
    /// Plain Markdown or text file (bundled into a digest unless huge).
    MarkdownOrText,
    /// Source code file bundled into `Course Code Reference.md` when `include_code` is enabled.
    CodeFile { language: &'static str },
    /// Honestly skipped with a structured reason and user-facing explanation.
    Skip {
        reason: SkippedCourseItemReason,
        message: String,
    },
}

/// Returns the lowercase extension (without leading dot) of a filename or path.
pub fn extension_lower(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// Returns the syntax-highlighting fence language if `ext` is a recognized code file extension.
pub fn code_language_for_ext(ext: &str) -> Option<&'static str> {
    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let lang = match clean.as_str() {
        "py" | "pyw" => "python",
        "ipynb" => "python",
        "rs" => "rust",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "java" => "java",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "go" => "go",
        "sql" => "sql",
        "r" => "r",
        "m" => "matlab",
        "sh" | "bash" | "zsh" => "bash",
        "kt" | "kts" => "kotlin",
        "rb" => "ruby",
        "swift" => "swift",
        "cs" => "csharp",
        "jl" => "julia",
        "tex" | "latex" => "latex",
        _ => return None,
    };
    Some(lang)
}

/// Returns `true` if `ext` belongs in the `Code & Repositories` study bucket.
pub fn is_code_extension(ext: &str) -> bool {
    code_language_for_ext(ext).is_some()
}

/// `.gitignore`-style exclusion filter for noisy build artifacts, dependency trees, and lockfiles.
pub fn is_ignored_code_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();

    const IGNORED_DIRS: &[&str] = &[
        ".git",
        "node_modules",
        "target",
        "dist",
        "build",
        "__pycache__",
        ".venv",
        "venv",
        ".mypy_cache",
        ".pytest_cache",
        ".next",
        ".nuxt",
        "coverage",
    ];

    for seg in &segments {
        if IGNORED_DIRS.contains(seg) {
            return true;
        }
    }

    let filename = segments.last().copied().unwrap_or("");
    if matches!(
        filename,
        "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "cargo.lock"
            | "poetry.lock"
            | "pipfile.lock"
            | "gemfile.lock"
            | ".ds_store"
            | "thumbs.db"
    ) {
        return true;
    }

    filename.ends_with(".min.js")
        || filename.ends_with(".min.css")
        || filename.ends_with(".lock")
        || filename.ends_with(".pyc")
        || filename.ends_with(".pyo")
}

/// Exact IANA MIME type mapping for supported Gemini Notebook file formats.
pub fn mime_type_for_filename(filename: &str, fallback_content_type: Option<&str>) -> String {
    match extension_lower(filename).as_str() {
        "pdf" => "application/pdf".to_string(),
        "pptx" => {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation".to_string()
        }
        "docx" => {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document".to_string()
        }
        "epub" => "application/epub+zip".to_string(),
        "csv" => "text/csv".to_string(),
        "md" | "markdown" => "text/markdown".to_string(),
        "txt" => "text/plain".to_string(),
        "mp3" => "audio/mpeg".to_string(),
        "wav" => "audio/wav".to_string(),
        "m4a" => "audio/mp4".to_string(),
        "aac" => "audio/aac".to_string(),
        "png" => "image/png".to_string(),
        "jpg" | "jpeg" => "image/jpeg".to_string(),
        "webp" => "image/webp".to_string(),
        "gif" => "image/gif".to_string(),
        _ => {
            if let Some(ct) = fallback_content_type {
                let clean = ct.split(';').next().unwrap_or("").trim();
                if !clean.is_empty() && clean != "application/octet-stream" {
                    return clean.to_string();
                }
            }
            mime_guess::from_path(filename)
                .first_or_octet_stream()
                .essence_str()
                .to_string()
        }
    }
}

/// Classifies a local file into its exact bundling/conversion/skip disposition.
pub fn classify_file(
    filename: &str,
    content_type: Option<&str>,
    size_bytes: u64,
) -> FileDisposition {
    let ext = extension_lower(filename);
    let ct_lower = content_type
        .map(|s| {
            s.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();

    // 1. Archive formats are skipped honestly (never silently dropped).
    if matches!(
        ext.as_str(),
        "zip" | "tar" | "gz" | "tgz" | "7z" | "rar" | "bz2" | "xz"
    ) || matches!(
        ct_lower.as_str(),
        "application/zip"
            | "application/x-zip-compressed"
            | "application/x-tar"
            | "application/gzip"
            | "application/x-7z-compressed"
            | "application/vnd.rar"
    ) {
        return FileDisposition::Skip {
            reason: SkippedCourseItemReason::ArchiveZip,
            message: "Archive file skipped (extract individual study files to include them)."
                .to_string(),
        };
    }

    // 2. Local video files are skipped honestly (Gemini Notebook rejects raw video uploads).
    if matches!(
        ext.as_str(),
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "wmv" | "flv"
    ) || ct_lower.starts_with("video/")
    {
        return FileDisposition::Skip {
            reason: SkippedCourseItemReason::LocalVideo,
            message: "Local video skipped (audio or transcript required for Gemini Notebook)."
                .to_string(),
        };
    }

    // 3. Enforce strict 200 MiB per-source cap.
    if size_bytes > MAX_SOURCE_BYTES {
        let mib = size_bytes as f64 / (1024.0 * 1024.0);
        return FileDisposition::Skip {
            reason: SkippedCourseItemReason::TooLarge,
            message: format!(
                "File exceeds the 200 MiB Gemini Notebook per-source limit ({mib:.1} MiB)."
            ),
        };
    }

    // 4. Native standalone binary/document formats.
    if matches!(ext.as_str(), "pdf" | "pptx" | "docx" | "epub" | "csv")
        || ct_lower == "application/pdf"
    {
        return FileDisposition::StandaloneNative {
            mime_type: mime_type_for_filename(filename, content_type),
        };
    }

    // 5. Native audio formats.
    if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "aac") || ct_lower.starts_with("audio/") {
        return FileDisposition::StandaloneNative {
            mime_type: mime_type_for_filename(filename, content_type),
        };
    }

    // 6. Meaningful images (>= 15 KiB) stay standalone; tiny UI icons are skipped honestly.
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif")
        || ct_lower.starts_with("image/")
    {
        if size_bytes < MIN_IMAGE_BYTES {
            return FileDisposition::Skip {
                reason: SkippedCourseItemReason::TinyImage,
                message: format!(
                    "Tiny image skipped ({size_bytes} bytes; likely a UI icon or spacer graphic)."
                ),
            };
        }
        return FileDisposition::StandaloneNative {
            mime_type: mime_type_for_filename(filename, content_type),
        };
    }

    // 7. Pure-Rust format converters.
    if ext == "xlsx"
        || ct_lower == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    {
        return FileDisposition::ConvertXlsx;
    }

    if ext == "ipynb" || ct_lower == "application/x-ipynb+json" {
        return FileDisposition::ConvertIpynb;
    }

    if matches!(ext.as_str(), "html" | "htm") || ct_lower == "text/html" {
        return FileDisposition::ConvertHtml;
    }

    if matches!(ext.as_str(), "md" | "markdown" | "txt") {
        return FileDisposition::MarkdownOrText;
    }

    if let Some(language) = code_language_for_ext(&ext) {
        return FileDisposition::CodeFile { language };
    }

    // Plain JSON/YAML/TOML/XML/TSV/log text files can be bundled as Markdown/text if small.
    if matches!(
        ext.as_str(),
        "json" | "yaml" | "yml" | "toml" | "xml" | "tsv" | "log"
    ) {
        return FileDisposition::MarkdownOrText;
    }

    FileDisposition::Skip {
        reason: SkippedCourseItemReason::UnsupportedBinary,
        message: format!(
            "Unsupported file format ({}) skipped.",
            if ext.is_empty() {
                "binary".to_string()
            } else {
                format!(".{ext}")
            }
        ),
    }
}

/// Checks whether a URL points to a public YouTube video and returns its canonical watch URL.
pub fn canonicalize_youtube_url(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();

    let video_id = if host == "youtu.be" || host == "www.youtu.be" {
        parsed
            .path_segments()?
            .next()
            .filter(|seg| !seg.is_empty())
            .map(str::to_string)
    } else if matches!(
        host.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "www.youtube-nocookie.com"
    ) {
        let path = parsed.path();
        if path == "/watch" {
            parsed
                .query_pairs()
                .find(|(k, _)| k == "v")
                .map(|(_, v)| v.into_owned())
                .filter(|v| !v.is_empty())
        } else if let Some(rest) = path.strip_prefix("/embed/") {
            rest.split('/')
                .next()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else if let Some(rest) = path.strip_prefix("/shorts/") {
            rest.split('/')
                .next()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        }
    } else {
        None
    }?;

    let valid_id = video_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid_id {
        return None;
    }

    Some(format!("https://www.youtube.com/watch?v={video_id}"))
}

/// Returns `true` if `raw_url` is a public YouTube video link.
pub fn is_youtube_url(raw_url: &str) -> bool {
    canonicalize_youtube_url(raw_url).is_some()
}

/// Counts approximate whitespace-delimited words in a UTF-8 string.
pub fn estimate_word_count(text: &str) -> u64 {
    text.split_whitespace().count() as u64
}

/// Maximum PDF size fully parsed by `lopdf` during interactive pre-flight (12 MiB).
/// Larger PDFs use an O(1) header + trailer scan so planning never stalls or spikes RAM.
pub const PDF_PREFLIGHT_FULL_PARSE_MAX_BYTES: u64 = 12 * 1024 * 1024;

/// Maximum pages sampled per PDF during pre-flight text/scanned detection.
pub const PDF_PREFLIGHT_SAMPLE_PAGES: usize = 5;

/// Maximum per-page content stream size inspected in the fast text-operator fallback (512 KiB).
const PDF_CONTENT_STREAM_INSPECT_MAX_BYTES: usize = 512 * 1024;

/// Maximum non-PDF file size parsed for exact word estimation during planning (8 MiB).
const WORD_ESTIMATE_EXTRACT_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Hard cap on in-memory file metadata cache entries so memory remains strictly bounded.
const FILE_META_CACHE_MAX_ENTRIES: usize = 4_096;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FileMetaCacheKey {
    path: PathBuf,
    size_bytes: u64,
    modified_nanos: u128,
}

fn file_meta_cache_key(path: &Path) -> Option<FileMetaCacheKey> {
    let meta = fs::metadata(path).ok()?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(FileMetaCacheKey {
        path: path.to_path_buf(),
        size_bytes: meta.len(),
        modified_nanos,
    })
}

fn pdf_preflight_cache() -> &'static Mutex<HashMap<FileMetaCacheKey, PdfPreflightOutcome>> {
    static CACHE: OnceLock<Mutex<HashMap<FileMetaCacheKey, PdfPreflightOutcome>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn word_estimate_cache() -> &'static Mutex<HashMap<FileMetaCacheKey, u64>> {
    static CACHE: OnceLock<Mutex<HashMap<FileMetaCacheKey, u64>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sha256_file_cache() -> &'static Mutex<HashMap<FileMetaCacheKey, String>> {
    static CACHE: OnceLock<Mutex<HashMap<FileMetaCacheKey, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn insert_bounded<V>(map: &mut HashMap<FileMetaCacheKey, V>, key: FileMetaCacheKey, val: V) {
    if map.len() >= FILE_META_CACHE_MAX_ENTRIES {
        map.clear();
    }
    map.insert(key, val);
}

/// Computes the SHA-256 hex digest of a file on disk with a `(path, size, mtime)` in-memory cache
/// so repeated planning/append checks never re-hash unchanged files.
pub fn cached_sha256_file(path: &Path) -> LockerResult<String> {
    if let Some(key) = file_meta_cache_key(path) {
        {
            let guard = sha256_file_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.get(&key) {
                return Ok(cached.clone());
            }
        }
        let hash = sha256_file(path)?;
        {
            let mut guard = sha256_file_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            insert_bounded(&mut guard, key, hash.clone());
        }
        return Ok(hash);
    }
    sha256_file(path)
}

/// Fast byte-size word heuristic for binary office/document files when skipping full parsing.
pub fn fast_byte_word_estimate(filename: &str, size_bytes: u64) -> u64 {
    let ext = extension_lower(filename);
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        return 100;
    }
    if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "aac") {
        return (size_bytes / 6_400).clamp(50, 250_000);
    }
    if ext == "pptx" {
        return (size_bytes / 40).clamp(50, 450_000);
    }
    (size_bytes / 12).clamp(1, 450_000)
}

/// Estimates words in a local non-PDF file using a metadata-cached bounded text extractor
/// with a fast byte heuristic fallback for large files.
pub fn estimate_file_words(path: &Path, filename: &str, size_bytes: u64) -> u64 {
    let ext = extension_lower(filename);
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        return 100;
    }
    if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "aac") {
        // Rough heuristic: ~150 words/min at ~128 kbps (~960 KB/min).
        return (size_bytes / 6_400).clamp(50, 250_000);
    }

    let cache_key = file_meta_cache_key(path);
    if let Some(ref key) = cache_key {
        let guard = word_estimate_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(&cached) = guard.get(key) {
            return cached;
        }
    }

    let effective_size = cache_key
        .as_ref()
        .map(|k| k.size_bytes)
        .unwrap_or(size_bytes);

    let estimated = if effective_size <= WORD_ESTIMATE_EXTRACT_MAX_BYTES && ext != "pdf" {
        match extract_text_from_file(path) {
            Ok(Some(text)) => {
                let words = estimate_word_count(&text);
                if words > 0 {
                    words
                } else {
                    fast_byte_word_estimate(filename, effective_size)
                }
            }
            _ => fast_byte_word_estimate(filename, effective_size),
        }
    } else {
        fast_byte_word_estimate(filename, effective_size)
    };

    if let Some(key) = cache_key {
        let mut guard = word_estimate_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        insert_bounded(&mut guard, key, estimated);
    }

    estimated
}

/// Runs fast, bounded, metadata-cached pre-flight inspection on a PDF file on disk
/// without panicking or stalling on large or malformed documents.
pub fn preflight_pdf_file(path: &Path) -> PdfPreflightOutcome {
    let cache_key = file_meta_cache_key(path);
    if let Some(ref key) = cache_key {
        let guard = pdf_preflight_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.get(key) {
            return cached.clone();
        }
    }

    let file_size = cache_key
        .as_ref()
        .map(|k| k.size_bytes)
        .or_else(|| fs::metadata(path).ok().map(|m| m.len()));

    let outcome = match file_size {
        Some(0) => PdfPreflightOutcome::Corrupted("Empty PDF file".to_string()),
        Some(sz) if sz > PDF_PREFLIGHT_FULL_PARSE_MAX_BYTES => preflight_large_pdf_file(path, sz),
        _ => match fs::read(path) {
            Ok(bytes) => preflight_pdf_bytes(&bytes),
            Err(err) => PdfPreflightOutcome::Corrupted(format!("Failed to read PDF file: {err}")),
        },
    };

    if let Some(key) = cache_key {
        let mut guard = pdf_preflight_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        insert_bounded(&mut guard, key, outcome.clone());
    }

    outcome
}

fn preflight_large_pdf_file(path: &Path, file_size: u64) -> PdfPreflightOutcome {
    const WINDOW_BYTES: usize = 64 * 1024;
    let Ok(mut file) = File::open(path) else {
        return PdfPreflightOutcome::Corrupted("Failed to open PDF file".to_string());
    };

    let mut head = vec![0u8; WINDOW_BYTES.min(file_size as usize)];
    if file.read_exact(&mut head).is_err() {
        return PdfPreflightOutcome::Corrupted("Failed to read PDF header".to_string());
    }
    if !has_pdf_magic_header(&head) {
        return PdfPreflightOutcome::Corrupted("Missing %PDF header".to_string());
    }

    let tail_len = WINDOW_BYTES.min(file_size as usize);
    let mut tail = vec![0u8; tail_len];
    if file.seek(SeekFrom::End(-(tail_len as i64))).is_ok()
        && file.read_exact(&mut tail).is_ok()
        && bytes_have_encrypt_dict(&tail)
    {
        return PdfPreflightOutcome::Encrypted;
    }

    estimate_large_pdf_outcome(file_size)
}

fn estimate_large_pdf_outcome(file_size: u64) -> PdfPreflightOutcome {
    let page_count = ((file_size / 120_000) as usize).clamp(1, 2_000);
    let estimated_words = (file_size / 18).clamp(100, 450_000);
    PdfPreflightOutcome::Ok {
        page_count,
        extracted_chars: SCANNED_PDF_MIN_CHARS,
        estimated_words,
    }
}

fn has_pdf_magic_header(bytes: &[u8]) -> bool {
    let prefix = &bytes[..bytes.len().min(1024)];
    prefix.windows(b"%PDF-".len()).any(|w| w == b"%PDF-")
}

/// Runs fast, strictly-bounded pre-flight inspection on PDF bytes using `lopdf` (`catch_unwind`-guarded).
///
/// Samples at most `PDF_PREFLIGHT_SAMPLE_PAGES` pages (first 3 + middle + last) and avoids
/// full-document `pdf-extract` font/glyph layout passes so live planning never hangs on complex
/// lecture slide decks or large textbooks.
pub fn preflight_pdf_bytes(bytes: &[u8]) -> PdfPreflightOutcome {
    if bytes.is_empty() {
        return PdfPreflightOutcome::Corrupted("Empty PDF file".to_string());
    }
    if !has_pdf_magic_header(bytes) {
        return PdfPreflightOutcome::Corrupted("Missing %PDF header".to_string());
    }
    if bytes.len() as u64 > PDF_PREFLIGHT_FULL_PARSE_MAX_BYTES {
        let tail_start = bytes.len().saturating_sub(64 * 1024);
        if bytes_have_encrypt_dict(&bytes[tail_start..]) {
            return PdfPreflightOutcome::Encrypted;
        }
        return estimate_large_pdf_outcome(bytes.len() as u64);
    }

    let load_res = catch_unwind(AssertUnwindSafe(|| lopdf::Document::load_mem(bytes)));
    let mut doc = match load_res {
        Ok(Ok(doc)) => doc,
        Ok(Err(err)) => {
            let err_str = err.to_string();
            let lower = err_str.to_ascii_lowercase();
            if lower.contains("encrypt")
                || lower.contains("decrypt")
                || lower.contains("password")
                || bytes_have_encrypt_dict(bytes)
            {
                return PdfPreflightOutcome::Encrypted;
            }
            return PdfPreflightOutcome::Corrupted(err_str);
        }
        Err(_) => {
            return PdfPreflightOutcome::Corrupted(
                "PDF parser panicked while inspecting document".to_string(),
            );
        }
    };

    if doc.is_encrypted() {
        let decrypted = catch_unwind(AssertUnwindSafe(|| doc.decrypt("")));
        match decrypted {
            Ok(Ok(())) => {}
            _ => return PdfPreflightOutcome::Encrypted,
        }
    }

    let pages = doc.get_pages();
    let page_count = pages.len();
    if page_count == 0 {
        return PdfPreflightOutcome::Corrupted("PDF contains zero pages".to_string());
    }

    let sampled = select_sample_pages(&pages, PDF_PREFLIGHT_SAMPLE_PAGES);
    let sampled_count = sampled.len().max(1);
    let extracted = extract_sampled_pdf_text_safely(&doc, &sampled);
    let non_ws_chars = extracted.chars().filter(|c| !c.is_whitespace()).count();

    if non_ws_chars >= SCANNED_PDF_MIN_CHARS {
        let sampled_words = estimate_word_count(&extracted);
        let extrapolated = if sampled_count >= page_count {
            sampled_words
        } else {
            sampled_words
                .saturating_mul(page_count as u64)
                .saturating_div(sampled_count as u64)
        };
        let words = extrapolated.max(page_count as u64 * 20).min(450_000);
        return PdfPreflightOutcome::Ok {
            page_count,
            extracted_chars: non_ws_chars,
            estimated_words: words,
        };
    }

    // Fast fallback for text PDFs whose custom font/ToUnicode encoding `lopdf::extract_text`
    // could not decode: inspect text-showing operators (`Tj`/`TJ`/`'`/`"`) on the sampled pages.
    let op_chars = count_text_operator_chars_on_sampled_pages(&doc, &sampled);
    if op_chars >= SCANNED_PDF_MIN_CHARS {
        let sampled_words = (op_chars as u64 / 6).max(1);
        let extrapolated = sampled_words
            .saturating_mul(page_count as u64)
            .saturating_div(sampled_count as u64);
        let words = extrapolated.max(page_count as u64 * 20).min(450_000);
        return PdfPreflightOutcome::Ok {
            page_count,
            extracted_chars: op_chars,
            estimated_words: words,
        };
    }

    let best_chars = non_ws_chars.max(op_chars);
    PdfPreflightOutcome::Scanned {
        page_count,
        extracted_chars: best_chars,
        estimated_words: (page_count as u64 * 120).max(1),
    }
}

fn bytes_have_encrypt_dict(bytes: &[u8]) -> bool {
    bytes.windows(b"/Encrypt".len()).any(|w| w == b"/Encrypt")
}

fn select_sample_pages(
    pages: &std::collections::BTreeMap<u32, lopdf::ObjectId>,
    max_samples: usize,
) -> Vec<(u32, lopdf::ObjectId)> {
    let all: Vec<(u32, lopdf::ObjectId)> = pages.iter().map(|(&n, &id)| (n, id)).collect();
    if all.len() <= max_samples {
        return all;
    }

    // Sample first 3 pages (skips cover-only title slides), middle page, and last page.
    let len = all.len();
    let candidate_indices = [0usize, 1, 2, len / 2, len - 1];
    let mut picked = Vec::with_capacity(max_samples);
    for idx in candidate_indices {
        if idx < len && !picked.iter().any(|&(n, _)| n == all[idx].0) {
            picked.push(all[idx]);
            if picked.len() >= max_samples {
                break;
            }
        }
    }
    picked
}

fn extract_sampled_pdf_text_safely(
    doc: &lopdf::Document,
    sampled: &[(u32, lopdf::ObjectId)],
) -> String {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let mut combined = String::new();
        for &(page_num, _) in sampled {
            if let Ok(page_text) = doc.extract_text(&[page_num]) {
                let trimmed = page_text.trim();
                if !trimmed.is_empty() {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(trimmed);
                }
            }
        }
        combined
    }));

    res.unwrap_or_default()
}

fn count_text_operator_chars_on_sampled_pages(
    doc: &lopdf::Document,
    sampled: &[(u32, lopdf::ObjectId)],
) -> usize {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let mut total = 0usize;
        for &(_, page_id) in sampled {
            let Ok(raw_stream) = doc.get_page_content(page_id) else {
                continue;
            };
            if raw_stream.is_empty() || raw_stream.len() > PDF_CONTENT_STREAM_INSPECT_MAX_BYTES {
                continue;
            }
            let Ok(content) = lopdf::content::Content::decode(&raw_stream) else {
                continue;
            };
            for op in &content.operations {
                match op.operator.as_str() {
                    "Tj" | "'" | "\"" => {
                        for operand in &op.operands {
                            total = total.saturating_add(count_pdf_string_operand_chars(operand));
                        }
                    }
                    "TJ" => {
                        for operand in &op.operands {
                            if let lopdf::Object::Array(arr) = operand {
                                for item in arr {
                                    total =
                                        total.saturating_add(count_pdf_string_operand_chars(item));
                                }
                            }
                        }
                    }
                    _ => {}
                }
                if total >= 16_000 {
                    return total;
                }
            }
        }
        total
    }));

    res.unwrap_or(0)
}

fn count_pdf_string_operand_chars(obj: &lopdf::Object) -> usize {
    match obj {
        lopdf::Object::String(bytes, lopdf::StringFormat::Literal) => {
            bytes.iter().filter(|&&b| b > 0x20 && b != 0x7f).count()
        }
        lopdf::Object::String(bytes, lopdf::StringFormat::Hexadecimal) => {
            // CID/Identity-H hex strings encode 2 bytes per glyph on average.
            bytes.len().div_ceil(2)
        }
        _ => 0,
    }
}

/// Cleans Markdown text by stripping YAML frontmatter and normalizing newlines.
pub fn clean_markdown_body(raw_md: &str) -> String {
    let stripped = strip_yaml_frontmatter(raw_md);
    normalize_whitespace(&strip_base64_data_uris(stripped))
}

/// Converts raw HTML into clean GitHub-Flavored Markdown (stripping scripts, styles, and base64 blobs).
pub fn convert_html_to_clean_markdown(html: &str) -> String {
    let sanitized = sanitize_html(html);
    let md = html_to_markdown(&sanitized);
    normalize_whitespace(&strip_base64_data_uris(&md))
}

/// Removes inline `data:image/...;base64,...` strings from Markdown/HTML text so massive image blobs
/// never bloat Gemini Notebook text sources.
pub fn strip_base64_data_uris(input: &str) -> String {
    static DATA_URI_RE: OnceLock<Regex> = OnceLock::new();
    let re = DATA_URI_RE.get_or_init(|| {
        Regex::new(r"data:image/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/=\s]+")
            .expect("valid base64 data URI regex")
    });
    re.replace_all(input, "[embedded image omitted]")
        .into_owned()
}

fn normalize_whitespace(raw: &str) -> String {
    static MULTI_BLANK_RE: OnceLock<Regex> = OnceLock::new();
    let re = MULTI_BLANK_RE.get_or_init(|| Regex::new(r"\n{3,}").expect("valid regex"));
    let unix = raw.replace("\r\n", "\n").replace('\r', "\n");
    re.replace_all(unix.trim(), "\n\n").into_owned()
}

/// Converts an `.xlsx` spreadsheet file on disk into clean Markdown tables.
pub fn convert_xlsx_file_to_markdown(path: &Path, title: &str) -> LockerResult<String> {
    let bytes = read_file_capped(path, MAX_XLSX_FILE_BYTES, "Spreadsheet (.xlsx)")?;
    convert_xlsx_bytes_to_markdown(&bytes, title)
}

/// Converts `.xlsx` workbook bytes into Markdown tables using `zip` + `quick-xml`.
/// Caps each worksheet at `MAX_XLSX_ROWS_PER_SHEET` rows with a clear truncation notice,
/// and enforces strict per-entry and per-archive ZIP decompression caps to prevent OOM.
pub fn convert_xlsx_bytes_to_markdown(bytes: &[u8], title: &str) -> LockerResult<String> {
    convert_xlsx_bytes_to_markdown_with_limits(
        bytes,
        title,
        MAX_XLSX_FILE_BYTES,
        MAX_XLSX_XML_ENTRY_BYTES,
        MAX_XLSX_TOTAL_DECOMPRESSED_BYTES,
    )
}

fn convert_xlsx_bytes_to_markdown_with_limits(
    bytes: &[u8],
    title: &str,
    max_file_bytes: u64,
    max_entry_bytes: u64,
    max_total_bytes: u64,
) -> LockerResult<String> {
    if bytes.len() as u64 > max_file_bytes {
        return Err(LockerError::invalid_input(format!(
            "Spreadsheet (.xlsx) exceeds maximum file size limit ({} bytes)",
            bytes.len()
        )));
    }

    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| LockerError::invalid_input(format!("Invalid .xlsx archive: {e}")))?;

    let mut remaining_budget = max_total_bytes;

    let shared_strings = read_zip_string_capped(
        &mut archive,
        "xl/sharedStrings.xml",
        max_entry_bytes,
        &mut remaining_budget,
    )?
    .map(|xml| parse_xlsx_shared_strings(&xml))
    .unwrap_or_default();

    let sheets = resolve_xlsx_sheet_entries(&mut archive, max_entry_bytes, &mut remaining_budget)?;
    if sheets.is_empty() {
        return Err(LockerError::invalid_input(
            "Workbook contains no readable worksheets",
        ));
    }

    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", title.trim()));

    let mut emitted_any = false;
    for (sheet_name, entry_path) in sheets {
        let Some(sheet_xml) = read_zip_string_capped(
            &mut archive,
            &entry_path,
            max_entry_bytes,
            &mut remaining_budget,
        )?
        else {
            continue;
        };
        let (rows, truncated) = parse_xlsx_sheet_rows(&sheet_xml, &shared_strings);
        if rows.is_empty() {
            continue;
        }
        emitted_any = true;

        out.push_str(&format!("## {}\n\n", sheet_name.trim()));
        let col_count = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);

        // Emit header row
        emit_markdown_table_row(&mut out, &rows[0], col_count);
        out.push('|');
        for _ in 0..col_count {
            out.push_str(" --- |");
        }
        out.push('\n');

        // Emit body rows
        for row in rows.iter().skip(1) {
            emit_markdown_table_row(&mut out, row, col_count);
        }

        if truncated {
            out.push_str(&format!(
                "\n_Note: Sheet truncated after {MAX_XLSX_ROWS_PER_SHEET} rows to stay within source limits._\n"
            ));
        }
        out.push('\n');
    }

    if !emitted_any {
        out.push_str("_Workbook has no populated cells._\n");
    }

    Ok(normalize_whitespace(&out))
}

fn read_zip_string_capped(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    max_entry_bytes: u64,
    remaining_budget: &mut u64,
) -> LockerResult<Option<String>> {
    let entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(err) => {
            return Err(LockerError::invalid_input(format!(
                "Failed to read .xlsx entry `{name}`: {err}"
            )));
        }
    };

    let limit = max_entry_bytes.min(*remaining_budget);
    if entry.size() > limit {
        return Err(LockerError::invalid_input(format!(
            "Spreadsheet XML entry `{name}` exceeds maximum allowed decompressed size ({limit} bytes)"
        )));
    }

    let mut buf = Vec::with_capacity(entry.size().min(limit).min(1024 * 1024) as usize);
    let read_cap = limit.saturating_add(1);
    entry.take(read_cap).read_to_end(&mut buf).map_err(|err| {
        LockerError::invalid_input(format!("Failed to decompress .xlsx entry `{name}`: {err}"))
    })?;

    if buf.len() as u64 > limit {
        return Err(LockerError::invalid_input(format!(
            "Spreadsheet XML entry `{name}` exceeded maximum allowed decompressed size ({limit} bytes)"
        )));
    }

    *remaining_budget = remaining_budget.saturating_sub(buf.len() as u64);

    let xml = String::from_utf8(buf).map_err(|_| {
        LockerError::invalid_input(format!("Spreadsheet XML entry `{name}` is not valid UTF-8"))
    })?;
    Ok(Some(xml))
}

fn resolve_xlsx_sheet_entries(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    max_entry_bytes: u64,
    remaining_budget: &mut u64,
) -> LockerResult<Vec<(String, String)>> {
    // Parse xl/_rels/workbook.xml.rels to map r:id -> target path
    let mut rels: HashMap<String, String> = HashMap::new();
    if let Some(rels_xml) = read_zip_string_capped(
        archive,
        "xl/_rels/workbook.xml.rels",
        max_entry_bytes,
        remaining_budget,
    )? {
        let mut reader = Reader::from_str(&rels_xml);
        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) | Ok(Event::Empty(e))
                    if e.local_name().as_ref() == "Relationship" =>
                {
                    let mut id = None;
                    let mut target = None;
                    for attr in e.attributes().flatten() {
                        let key = attr.key.local_name();
                        let val = attr
                            .normalized_value(XmlVersion::Implicit1_0)
                            .ok()
                            .map(|v| v.into_owned());
                        match key.as_ref() {
                            "Id" => id = val,
                            "Target" => target = val,
                            _ => {}
                        }
                    }
                    if let (Some(id), Some(target)) = (id, target) {
                        let clean_target = target.trim_start_matches('/');
                        let full = if clean_target.starts_with("xl/") {
                            clean_target.to_string()
                        } else {
                            format!("xl/{clean_target}")
                        };
                        rels.insert(id, full);
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }

    // Parse xl/workbook.xml for ordered sheet names + relationship IDs
    let mut ordered_sheets: Vec<(String, String)> = Vec::new();
    if let Some(wb_xml) = read_zip_string_capped(
        archive,
        "xl/workbook.xml",
        max_entry_bytes,
        remaining_budget,
    )? {
        let mut reader = Reader::from_str(&wb_xml);
        let mut sheet_idx = 0usize;
        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "sheet" => {
                    sheet_idx += 1;
                    let mut name = None;
                    let mut rel_id = None;
                    for attr in e.attributes().flatten() {
                        let key = attr.key.local_name();
                        let val = attr
                            .normalized_value(XmlVersion::Implicit1_0)
                            .ok()
                            .map(|v| v.into_owned());
                        match key.as_ref() {
                            "name" => name = val,
                            "id" => rel_id = val,
                            _ => {}
                        }
                    }
                    let sheet_name = name.unwrap_or_else(|| format!("Sheet {sheet_idx}"));
                    let path = rel_id
                        .and_then(|rid| rels.get(&rid).cloned())
                        .unwrap_or_else(|| format!("xl/worksheets/sheet{sheet_idx}.xml"));
                    ordered_sheets.push((sheet_name, path));
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }

    if !ordered_sheets.is_empty() {
        return Ok(ordered_sheets);
    }

    // Fallback: enumerate xl/worksheets/sheet*.xml sorted numerically
    let mut fallback: Vec<(u32, String)> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(file) = archive.by_index(i) {
            let Ok(name) = file.name() else {
                continue;
            };
            let name = name.into_owned();
            if let Some(mid) = name
                .strip_prefix("xl/worksheets/sheet")
                .and_then(|s| s.strip_suffix(".xml"))
            {
                if let Ok(num) = mid.parse::<u32>() {
                    fallback.push((num, name));
                }
            }
        }
    }
    fallback.sort_by_key(|(n, _)| *n);
    Ok(fallback
        .into_iter()
        .map(|(n, path)| (format!("Sheet {n}"), path))
        .collect())
}

fn parse_xlsx_shared_strings(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut current = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "si" => {
                    in_si = true;
                    current.clear();
                }
                "t" if in_si => {
                    in_t = true;
                }
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "t" => in_t = false,
                "si" => {
                    in_si = false;
                    in_t = false;
                    strings.push(std::mem::take(&mut current));
                }
                _ => {}
            },
            Ok(Event::Text(e)) if in_si && in_t => {
                let raw: &str = e.as_ref();
                let unescaped = quick_xml::escape::unescape(raw)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw.to_owned());
                current.push_str(&unescaped);
            }
            Ok(Event::GeneralRef(e)) if in_si && in_t => {
                append_xml_general_ref(&e, &mut current);
            }
            Ok(Event::CData(e)) if in_si && in_t => {
                let text: &str = e.as_ref();
                current.push_str(text);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    strings
}

fn parse_xlsx_sheet_rows(xml: &str, shared_strings: &[String]) -> (Vec<Vec<String>>, bool) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;

    let mut in_row = false;
    let mut current_row: Vec<String> = Vec::new();

    let mut in_cell = false;
    let mut cell_type = String::new();
    let mut cell_col_idx: Option<usize> = None;
    let mut in_val = false;
    let mut in_inline_t = false;
    let mut cell_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "row" => {
                    if rows.len() >= MAX_XLSX_ROWS_PER_SHEET {
                        truncated = true;
                        break;
                    }
                    in_row = true;
                    current_row.clear();
                }
                "c" if in_row => {
                    in_cell = true;
                    cell_type.clear();
                    cell_col_idx = None;
                    cell_buf.clear();
                    for attr in e.attributes().flatten() {
                        let key = attr.key.local_name();
                        let val = attr
                            .normalized_value(XmlVersion::Implicit1_0)
                            .ok()
                            .map(|v| v.into_owned());
                        match (key.as_ref(), val) {
                            ("t", Some(t)) => cell_type = t,
                            ("r", Some(r)) => cell_col_idx = parse_excel_column_index(&r),
                            _ => {}
                        }
                    }
                }
                "v" if in_cell => {
                    in_val = true;
                }
                "t" if in_cell => {
                    in_inline_t = true;
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => {
                if in_row && e.local_name().as_ref() == "c" {
                    // Empty cell: advance sparse column if needed
                    let mut col_idx = None;
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == "r" {
                            if let Ok(r) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                col_idx = parse_excel_column_index(&r);
                            }
                        }
                    }
                    push_cell_at(&mut current_row, col_idx, String::new());
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "v" => in_val = false,
                "t" => in_inline_t = false,
                "c" if in_cell => {
                    in_cell = false;
                    in_val = false;
                    in_inline_t = false;

                    let resolved = match cell_type.as_str() {
                        "s" => cell_buf
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|idx| shared_strings.get(idx))
                            .cloned()
                            .unwrap_or_default(),
                        "b" => {
                            if cell_buf.trim() == "1" {
                                "TRUE".to_string()
                            } else {
                                "FALSE".to_string()
                            }
                        }
                        _ => cell_buf.clone(),
                    };
                    push_cell_at(&mut current_row, cell_col_idx, resolved);
                    cell_buf.clear();
                }
                "row" if in_row => {
                    in_row = false;
                    // Trim trailing empty cells and skip completely blank rows
                    while current_row.last().is_some_and(|c| c.trim().is_empty()) {
                        current_row.pop();
                    }
                    if !current_row.is_empty() {
                        rows.push(std::mem::take(&mut current_row));
                    }
                }
                _ => {}
            },
            Ok(Event::Text(e)) if in_cell && (in_val || in_inline_t) => {
                let raw: &str = e.as_ref();
                let unescaped = quick_xml::escape::unescape(raw)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw.to_owned());
                cell_buf.push_str(&unescaped);
            }
            Ok(Event::GeneralRef(e)) if in_cell && (in_val || in_inline_t) => {
                append_xml_general_ref(&e, &mut cell_buf);
            }
            Ok(Event::CData(e)) if in_cell && (in_val || in_inline_t) => {
                let text: &str = e.as_ref();
                cell_buf.push_str(text);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    (rows, truncated)
}

fn append_xml_general_ref(e: &quick_xml::events::BytesRef<'_>, out: &mut String) {
    if let Ok(Some(ch)) = e.resolve_char_ref() {
        out.push(ch);
    } else {
        let name: &str = e.as_ref();
        match name {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            other => {
                out.push('&');
                out.push_str(other);
                out.push(';');
            }
        }
    }
}

fn parse_excel_column_index(cell_ref: &str) -> Option<usize> {
    let mut col: usize = 0;
    let mut saw_letter = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw_letter = true;
            let val = (b.to_ascii_uppercase() - b'A') as usize + 1;
            col = col.checked_mul(26)?.checked_add(val)?;
        } else {
            break;
        }
    }
    if saw_letter && col > 0 && col <= 256 {
        Some(col - 1)
    } else {
        None
    }
}

fn push_cell_at(row: &mut Vec<String>, col_idx: Option<usize>, val: String) {
    match col_idx {
        Some(idx) => {
            if row.len() <= idx {
                row.resize(idx + 1, String::new());
            }
            row[idx] = val;
        }
        None => row.push(val),
    }
}

fn emit_markdown_table_row(out: &mut String, cells: &[String], col_count: usize) {
    out.push('|');
    for i in 0..col_count {
        let raw = cells.get(i).map(String::as_str).unwrap_or("");
        let cleaned = raw
            .replace('\r', "")
            .replace('\n', " ")
            .replace('|', "\\|")
            .trim()
            .to_string();
        out.push(' ');
        out.push_str(&cleaned);
        out.push_str(" |");
    }
    out.push('\n');
}

/// Converts a Jupyter Notebook (`.ipynb`) file on disk to clean Markdown, stripping base64 images.
pub fn convert_ipynb_file_to_markdown(path: &Path, title: &str) -> LockerResult<String> {
    let raw = fs::read_to_string(path)?;
    convert_ipynb_str_to_markdown(&raw, title)
}

/// Converts a Jupyter Notebook (`.ipynb`) JSON string to Markdown.
/// Emits markdown cells verbatim, code cells in fenced code blocks with short text outputs
/// (`<= 1,500` chars), and strictly strips all base64 image payloads.
pub fn convert_ipynb_str_to_markdown(raw_json: &str, title: &str) -> LockerResult<String> {
    let val: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| LockerError::invalid_input(format!("Invalid .ipynb JSON: {e}")))?;

    let lang = val
        .get("metadata")
        .and_then(|m| {
            m.get("kernelspec")
                .and_then(|k| k.get("language"))
                .and_then(|v| v.as_str())
                .or_else(|| {
                    m.get("language_info")
                        .and_then(|l| l.get("name"))
                        .and_then(|v| v.as_str())
                })
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("python");

    let cells = val
        .get("cells")
        .and_then(|c| c.as_array())
        .ok_or_else(|| LockerError::invalid_input("Notebook JSON missing `cells` array"))?;

    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", title.trim()));

    for cell in cells {
        let cell_type = cell
            .get("cell_type")
            .and_then(|v| v.as_str())
            .unwrap_or("code");
        let source = extract_ipynb_text_field(cell.get("source"));
        if source.trim().is_empty() {
            continue;
        }

        match cell_type {
            "markdown" => {
                out.push_str(&strip_base64_data_uris(source.trim()));
                out.push_str("\n\n");
            }
            "raw" => {
                out.push_str(&fenced_code_block("text", source.trim_end()));
                out.push_str("\n\n");
            }
            _ => {
                out.push_str(&fenced_code_block(lang, source.trim_end()));
                out.push_str("\n\n");

                if let Some(outputs) = cell.get("outputs").and_then(|o| o.as_array()) {
                    let text_out = extract_ipynb_cell_outputs(outputs);
                    if !text_out.is_empty() {
                        out.push_str("**Output:**\n");
                        out.push_str(&fenced_code_block("text", &text_out));
                        out.push_str("\n\n");
                    }
                }
            }
        }
    }

    Ok(normalize_whitespace(&out))
}

fn extract_ipynb_text_field(field: Option<&serde_json::Value>) -> String {
    match field {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(lines)) => lines
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn extract_ipynb_cell_outputs(outputs: &[serde_json::Value]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut total_chars = 0usize;

    for output in outputs {
        if total_chars >= MAX_IPYNB_OUTPUT_CHARS {
            break;
        }
        let out_type = output
            .get("output_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let raw_chunk = match out_type {
            "stream" => extract_ipynb_text_field(output.get("text")),
            "execute_result" | "display_data" => {
                // Deliberately read ONLY `text/plain`, completely ignoring `image/png`,
                // `image/jpeg`, `image/svg+xml`, `text/html` base64 blobs.
                output
                    .get("data")
                    .and_then(|d| d.get("text/plain"))
                    .map(|v| extract_ipynb_text_field(Some(v)))
                    .unwrap_or_default()
            }
            "error" => {
                let ename = output
                    .get("ename")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Error");
                let evalue = output.get("evalue").and_then(|v| v.as_str()).unwrap_or("");
                format!("{ename}: {evalue}")
            }
            _ => String::new(),
        };

        let cleaned = strip_base64_data_uris(raw_chunk.trim());
        if cleaned.is_empty() {
            continue;
        }

        let remaining = MAX_IPYNB_OUTPUT_CHARS.saturating_sub(total_chars);
        if cleaned.chars().count() <= remaining {
            total_chars += cleaned.chars().count();
            parts.push(cleaned);
        } else {
            let truncated: String = cleaned.chars().take(remaining).collect();
            parts.push(format!("{truncated}\n... [output truncated]"));
            break;
        }
    }

    parts.join("\n")
}

/// Renders a source code file as a Markdown subsection with safe backtick fencing.
pub fn format_code_file_as_markdown(rel_path: &str, content: &str, language: &str) -> String {
    let clean_path = rel_path.trim();
    let body = content.replace("\r\n", "\n");
    format!(
        "## {clean_path}\n\n{}\n",
        fenced_code_block(language, body.trim_end())
    )
}

/// Wraps `body` in a fenced code block using a fence longer than any backtick run in `body`.
pub fn fenced_code_block(language: &str, body: &str) -> String {
    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for ch in body.chars() {
        if ch == '`' {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }
    let fence_len = (max_run + 1).max(3);
    let fence = "`".repeat(fence_len);
    format!("{fence}{language}\n{body}\n{fence}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::extractor::create_simple_pdf_bytes;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut buf);
            for (name, content) in entries {
                writer
                    .start_file(*name, SimpleFileOptions::default())
                    .expect("start zip entry");
                writer.write_all(content.as_bytes()).expect("write entry");
            }
            writer.finish().expect("finish zip");
        }
        buf.into_inner()
    }

    fn create_blank_image_only_pdf() -> Vec<u8> {
        use lopdf::{dictionary, Document, Object, Stream};
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        // Page with empty content stream (simulates a scanned image page with no text layer)
        let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut out = Vec::new();
        doc.save_to(&mut out).expect("save scanned pdf");
        out
    }

    fn create_encrypted_pdf_bytes() -> Vec<u8> {
        use lopdf::{dictionary, Document, Object};
        let base = create_simple_pdf_bytes("Secret exam solutions");
        let mut doc = Document::load_mem(&base).expect("load base pdf");
        let encrypt_id = doc.add_object(dictionary! {
            "Filter" => "Standard",
            "V" => 2,
            "R" => 3,
            "Length" => 128,
            "P" => -3904,
            "O" => Object::string_literal("01234567890123456789012345678901"),
            "U" => Object::string_literal("01234567890123456789012345678901"),
        });
        doc.trailer.set("Encrypt", encrypt_id);
        let mut out = Vec::new();
        doc.save_to(&mut out).expect("save encrypted pdf");
        out
    }

    #[test]
    fn converts_xlsx_workbook_to_markdown_tables() {
        let xlsx = build_zip(&[
            (
                "xl/sharedStrings.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?>
                <sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                  <si><t>Topic</t></si>
                  <si><t>Weight</t></si>
                  <si><t>Virtual Memory &amp; Paging</t></si>
                  <si><t>Cache Coherence | MESI</t></si>
                </sst>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?>
                <workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
                          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                  <sheets>
                    <sheet name="Grading Schedule" sheetId="1" r:id="rId1"/>
                  </sheets>
                </workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?>
                <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                  <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
                </Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?>
                <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                  <sheetData>
                    <row r="1">
                      <c r="A1" t="s"><v>0</v></c>
                      <c r="B1" t="s"><v>1</v></c>
                    </row>
                    <row r="2">
                      <c r="A2" t="s"><v>2</v></c>
                      <c r="B2"><v>35</v></c>
                    </row>
                    <row r="3">
                      <c r="A3" t="s"><v>3</v></c>
                      <c r="B3"><v>40</v></c>
                    </row>
                  </sheetData>
                </worksheet>"#,
            ),
        ]);

        let md = convert_xlsx_bytes_to_markdown(&xlsx, "Exam Weights").expect("convert xlsx");
        assert!(md.contains("# Exam Weights"));
        assert!(md.contains("## Grading Schedule"));
        assert!(md.contains("| Topic | Weight |"));
        assert!(md.contains("| Virtual Memory & Paging | 35 |"));
        assert!(md.contains("| Cache Coherence \\| MESI | 40 |"));
    }

    #[test]
    fn converts_ipynb_to_markdown_and_strips_base64_images() {
        let nb = r##"{
            "metadata": { "kernelspec": { "language": "python" } },
            "cells": [
                {
                    "cell_type": "markdown",
                    "source": ["# Lab 2\n", "Plot below: ![chart](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAUA)"]
                },
                {
                    "cell_type": "code",
                    "source": ["import numpy as np\n", "print('mean =', np.mean([1, 2, 3]))"],
                    "outputs": [
                        { "output_type": "stream", "text": ["mean = 2.0\n"] },
                        {
                            "output_type": "display_data",
                            "data": {
                                "image/png": "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9h",
                                "text/plain": "<Figure size 640x480>"
                            }
                        }
                    ]
                }
            ]
        }"##;

        let md = convert_ipynb_str_to_markdown(nb, "Lab 2 Analysis").expect("convert ipynb");
        assert!(md.contains("# Lab 2 Analysis"));
        assert!(md.contains("```python\nimport numpy as np"));
        assert!(md.contains("mean = 2.0"));
        assert!(md.contains("<Figure size 640x480>"));
        assert!(!md.contains("data:image/png;base64"));
        assert!(!md.contains("iVBORw0KGgo"));
    }

    #[test]
    fn pdf_preflight_detects_searchable_scanned_encrypted_and_corrupted() {
        let good = create_simple_pdf_bytes(
            "Operating Systems Lecture 1: Virtual memory, paging tables, and TLB shootdown analysis.",
        );
        match preflight_pdf_bytes(&good) {
            PdfPreflightOutcome::Ok {
                page_count,
                extracted_chars,
                estimated_words,
            } => {
                assert_eq!(page_count, 1);
                assert!(extracted_chars >= SCANNED_PDF_MIN_CHARS);
                assert!(estimated_words >= 10);
            }
            other => panic!("expected searchable Ok PDF, got {other:?}"),
        }

        let scanned = create_blank_image_only_pdf();
        match preflight_pdf_bytes(&scanned) {
            PdfPreflightOutcome::Scanned { page_count, .. } => assert_eq!(page_count, 1),
            other => panic!("expected Scanned PDF, got {other:?}"),
        }

        let encrypted = create_encrypted_pdf_bytes();
        assert_eq!(
            preflight_pdf_bytes(&encrypted),
            PdfPreflightOutcome::Encrypted
        );

        let corrupt = b"%PDF-1.7 totally broken bytes \x00\xff";
        assert!(matches!(
            preflight_pdf_bytes(corrupt),
            PdfPreflightOutcome::Corrupted(_)
        ));
    }

    #[test]
    fn classifies_archives_videos_tiny_images_oversized_and_code_honestly() {
        assert!(matches!(
            classify_file("starter.zip", Some("application/zip"), 4096),
            FileDisposition::Skip {
                reason: SkippedCourseItemReason::ArchiveZip,
                ..
            }
        ));
        assert!(matches!(
            classify_file("lecture01.mp4", Some("video/mp4"), 50_000_000),
            FileDisposition::Skip {
                reason: SkippedCourseItemReason::LocalVideo,
                ..
            }
        ));
        assert!(matches!(
            classify_file("icon.png", Some("image/png"), 2048),
            FileDisposition::Skip {
                reason: SkippedCourseItemReason::TinyImage,
                ..
            }
        ));
        assert!(matches!(
            classify_file("diagram.png", Some("image/png"), 40_000),
            FileDisposition::StandaloneNative { ref mime_type } if mime_type == "image/png"
        ));
        assert!(matches!(
            classify_file("huge.pdf", Some("application/pdf"), MAX_SOURCE_BYTES + 1),
            FileDisposition::Skip {
                reason: SkippedCourseItemReason::TooLarge,
                ..
            }
        ));
        assert!(matches!(
            classify_file("main.rs", None, 1024),
            FileDisposition::CodeFile { language: "rust" }
        ));

        assert!(is_ignored_code_path("repo/node_modules/lodash/index.js"));
        assert!(is_ignored_code_path("project/target/debug/main.rs"));
        assert!(is_ignored_code_path(".git/hooks/pre-commit.sh"));
        assert!(is_ignored_code_path("Cargo.lock"));
        assert!(is_ignored_code_path("bundle.min.js"));
        assert!(!is_ignored_code_path("src/allocator.c"));
    }

    #[test]
    fn canonicalizes_youtube_urls() {
        assert_eq!(
            canonicalize_youtube_url("https://youtu.be/dQw4w9WgXcQ?t=42").as_deref(),
            Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
        );
        assert_eq!(
            canonicalize_youtube_url("https://www.youtube.com/watch?v=abc_123-XYZ&list=PL1")
                .as_deref(),
            Some("https://www.youtube.com/watch?v=abc_123-XYZ")
        );
        assert_eq!(canonicalize_youtube_url("https://vimeo.com/123456"), None);
    }

    #[test]
    fn preflight_pdf_handles_multi_page_large_and_pathological_pdfs_within_strict_bounds() {
        use lopdf::content::{Content, Operation};
        use lopdf::{dictionary, Document, Object, Stream};
        use std::time::Instant;
        use tempfile::TempDir;

        // 1. 40-page slide deck where slide 1 is image-only/blank and slides 2..40 have text:
        //    bounded sampling (first 3 + middle + last) must detect text on slide 2+ and NOT
        //    falsely flag as scanned, while finishing well under 250ms.
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });

        let mut kids: Vec<Object> = Vec::new();
        for page_idx in 1..=40usize {
            let content_bytes = if page_idx == 1 {
                // Blank title/cover slide
                Vec::new()
            } else {
                let text = format!(
                    "BUSN 43100 AI Essentials Slide {page_idx}: Foundation models, retrieval augmented generation, and enterprise deployment economics."
                );
                let content = Content {
                    operations: vec![
                        Operation::new("BT", vec![]),
                        Operation::new("Tf", vec!["F1".into(), 12.into()]),
                        Operation::new("Td", vec![50.into(), 720.into()]),
                        Operation::new("Tj", vec![Object::string_literal(text)]),
                        Operation::new("ET", vec![]),
                    ],
                };
                content.encode().expect("encode slide content")
            };
            let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "Resources" => resources_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            });
            kids.push(page_id.into());
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => 40,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut deck_bytes = Vec::new();
        doc.save_to(&mut deck_bytes).expect("save 40-page pdf");

        let started = Instant::now();
        match preflight_pdf_bytes(&deck_bytes) {
            PdfPreflightOutcome::Ok {
                page_count,
                estimated_words,
                ..
            } => {
                assert_eq!(page_count, 40);
                assert!(
                    estimated_words >= 400,
                    "unexpected word estimate: {estimated_words}"
                );
            }
            other => panic!("expected Ok for 40-page slide deck, got {other:?}"),
        }
        assert!(
            started.elapsed().as_millis() < 250,
            "40-page PDF preflight took too long: {:?}",
            started.elapsed()
        );

        // 2. Oversized (> 12 MiB) PDF file uses O(1) header + trailer scan without full parse
        let tmp = TempDir::new().unwrap();
        let huge_path = tmp.path().join("textbook-13mb.pdf");
        {
            let mut file = File::create(&huge_path).unwrap();
            file.write_all(b"%PDF-1.7\n% synthetic textbook\n").unwrap();
            file.set_len(PDF_PREFLIGHT_FULL_PARSE_MAX_BYTES + 1024 * 1024)
                .unwrap();
        }
        let t_huge = Instant::now();
        match preflight_pdf_file(&huge_path) {
            PdfPreflightOutcome::Ok {
                page_count,
                estimated_words,
                ..
            } => {
                assert!(page_count >= 1);
                assert!(estimated_words >= 100);
            }
            other => panic!("expected fast Ok for oversized PDF, got {other:?}"),
        }
        assert!(
            t_huge.elapsed().as_millis() < 100,
            "oversized PDF preflight should be O(1), took {:?}",
            t_huge.elapsed()
        );

        // 3. Oversized encrypted PDF detects `/Encrypt` in trailer cleanly
        let huge_enc_path = tmp.path().join("encrypted-13mb.pdf");
        {
            let mut file = File::create(&huge_enc_path).unwrap();
            file.write_all(b"%PDF-1.7\n").unwrap();
            let target_len = PDF_PREFLIGHT_FULL_PARSE_MAX_BYTES + 256 * 1024;
            file.set_len(target_len).unwrap();
            file.seek(SeekFrom::End(-64)).unwrap();
            file.write_all(b"trailer << /Encrypt 4 0 R >>\n%%EOF\n")
                .unwrap();
        }
        assert_eq!(
            preflight_pdf_file(&huge_enc_path),
            PdfPreflightOutcome::Encrypted
        );

        // 4. Missing header / garbage fails fast without invoking lopdf
        assert!(matches!(
            preflight_pdf_bytes(b"not a pdf at all"),
            PdfPreflightOutcome::Corrupted(_)
        ));

        // 5. Cache invalidates automatically when file changes on disk
        let mutable_path = tmp.path().join("mutable.pdf");
        fs::write(&mutable_path, create_blank_image_only_pdf()).unwrap();
        assert!(matches!(
            preflight_pdf_file(&mutable_path),
            PdfPreflightOutcome::Scanned { .. }
        ));
        // Overwrite with a different-sized searchable PDF -> cache key changes immediately
        fs::write(
            &mutable_path,
            create_simple_pdf_bytes(
                "Updated searchable lecture slides with full text layer for Gemini Notebook.",
            ),
        )
        .unwrap();
        assert!(matches!(
            preflight_pdf_file(&mutable_path),
            PdfPreflightOutcome::Ok { .. }
        ));
    }

    #[test]
    fn xlsx_converter_enforces_raw_size_and_zip_decompression_caps() {
        use std::io::Write as _;
        use zip::write::SimpleFileOptions;
        use zip::CompressionMethod;

        // Build a tiny highly-compressible ZIP (~1 KiB compressed) whose sheet1.xml expands to >128 KiB.
        let mut cursor = Cursor::new(Vec::<u8>::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("xl/workbook.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><workbook><sheets><sheet name="Bomb" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )
            .unwrap();
            zw.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
            )
            .unwrap();
            zw.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            let mut big_sheet = String::from(
                r#"<?xml version="1.0"?><worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>"#,
            );
            big_sheet.push_str(&"A".repeat(160 * 1024));
            big_sheet.push_str(r#"</t></is></c></row></sheetData></worksheet>"#);
            zw.write_all(big_sheet.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = cursor.into_inner();
        assert!(
            zip_bytes.len() < 8 * 1024,
            "test zip should stay tiny on disk"
        );

        // 1. Per-entry decompression cap rejects the expanded XML entry
        let entry_err = convert_xlsx_bytes_to_markdown_with_limits(
            &zip_bytes,
            "Compressed Bomb",
            1024 * 1024,
            32 * 1024,
            256 * 1024,
        )
        .unwrap_err();
        assert_eq!(
            entry_err.code(),
            crate::error::LockerErrorCode::InvalidInput
        );

        // 2. Per-archive cumulative budget cap rejects when total budget is smaller than entries
        let archive_err = convert_xlsx_bytes_to_markdown_with_limits(
            &zip_bytes,
            "Archive Cap",
            1024 * 1024,
            256 * 1024,
            64 * 1024,
        )
        .unwrap_err();
        assert_eq!(
            archive_err.code(),
            crate::error::LockerErrorCode::InvalidInput
        );

        // 3. Raw .xlsx byte size cap rejects oversized input upfront
        let raw_err = convert_xlsx_bytes_to_markdown_with_limits(
            &zip_bytes,
            "Raw Cap",
            64,
            256 * 1024,
            512 * 1024,
        )
        .unwrap_err();
        assert_eq!(raw_err.code(), crate::error::LockerErrorCode::InvalidInput);
    }
}
