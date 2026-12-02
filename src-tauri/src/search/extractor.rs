use std::fs;
use std::io::{Cursor, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use scraper::{ElementRef, Html, Node};
use zip::ZipArchive;

use crate::db::strip_yaml_frontmatter;
use crate::error::LockerResult;

/// Upper bound on extracted text length per document indexed in FTS5 (2 MiB of UTF-8 text).
const MAX_EXTRACTED_TEXT_BYTES: usize = 2 * 1024 * 1024;

/// Maximum binary file size read into memory for text extraction (150 MiB).
const MAX_EXTRACTABLE_FILE_BYTES: u64 = 150 * 1024 * 1024;

/// Maximum decompressed size permitted for a single XML entry inside a DOCX/PPTX ZIP (16 MiB).
const MAX_XML_ENTRY_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum total decompressed XML bytes permitted across a single DOCX/PPTX archive (64 MiB).
const MAX_ARCHIVE_XML_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

/// Extracts searchable plain text from a file on disk based on its extension.
/// Returns `Ok(None)` cleanly for unsupported binary types (images, videos, archives)
/// or corrupted/unparseable documents — never panics.
pub fn extract_text_from_file(path: &Path) -> LockerResult<Option<String>> {
    let meta = match fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        _ => return Ok(None),
    };
    if meta.len() == 0 || meta.len() > MAX_EXTRACTABLE_FILE_BYTES {
        return Ok(None);
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    if !is_extractable_extension(&ext) {
        return Ok(None);
    }

    let bytes = fs::read(path)?;
    extract_text_from_bytes(&bytes, &ext)
}

/// Extracts searchable plain text from raw bytes given a file extension (e.g., `"pdf"`, `"docx"`)
/// or MIME type (e.g., `"application/pdf"`, `"text/html"`).
pub fn extract_text_from_bytes(
    bytes: &[u8],
    extension_or_mime: &str,
) -> LockerResult<Option<String>> {
    if bytes.is_empty() {
        return Ok(None);
    }

    let kind = normalize_format_hint(extension_or_mime);
    let extracted = match kind {
        FormatKind::Pdf => extract_pdf_text(bytes),
        FormatKind::Docx => extract_docx_text(bytes),
        FormatKind::Pptx => extract_pptx_text(bytes),
        FormatKind::Html => Some(extract_html_text(&String::from_utf8_lossy(bytes))),
        FormatKind::Markdown => {
            let text = String::from_utf8_lossy(bytes);
            Some(strip_yaml_frontmatter(&text).trim().to_string())
        }
        FormatKind::Ipynb => extract_ipynb_text(&String::from_utf8_lossy(bytes)),
        FormatKind::PlainText => Some(String::from_utf8_lossy(bytes).into_owned()),
        FormatKind::Unsupported => None,
    };

    Ok(extracted.and_then(clean_and_cap_text))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormatKind {
    Pdf,
    Docx,
    Pptx,
    Html,
    Markdown,
    Ipynb,
    PlainText,
    Unsupported,
}

fn is_extractable_extension(ext: &str) -> bool {
    normalize_format_hint(ext) != FormatKind::Unsupported
}

fn normalize_format_hint(hint: &str) -> FormatKind {
    let lower = hint.trim().trim_start_matches('.').to_ascii_lowercase();
    let base = lower.split(';').next().unwrap_or("").trim();

    if base == "pdf" || base == "application/pdf" {
        return FormatKind::Pdf;
    }
    if base == "docx"
        || base == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    {
        return FormatKind::Docx;
    }
    if base == "pptx"
        || base == "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    {
        return FormatKind::Pptx;
    }
    if base == "html" || base == "htm" || base == "text/html" || base == "application/xhtml+xml" {
        return FormatKind::Html;
    }
    if base == "md" || base == "markdown" || base == "text/markdown" {
        return FormatKind::Markdown;
    }
    if base == "ipynb" || base == "application/x-ipynb+json" {
        return FormatKind::Ipynb;
    }

    if base.starts_with("text/")
        || matches!(
            base,
            "txt"
                | "csv"
                | "tsv"
                | "json"
                | "xml"
                | "yaml"
                | "yml"
                | "toml"
                | "rs"
                | "py"
                | "c"
                | "h"
                | "cpp"
                | "cc"
                | "cxx"
                | "hpp"
                | "js"
                | "jsx"
                | "mjs"
                | "ts"
                | "tsx"
                | "java"
                | "kt"
                | "go"
                | "rb"
                | "php"
                | "swift"
                | "cs"
                | "sh"
                | "bash"
                | "zsh"
                | "sql"
                | "r"
                | "m"
                | "jl"
                | "tex"
                | "latex"
                | "css"
                | "scss"
                | "log"
                | "application/json"
                | "application/xml"
                | "application/javascript"
        )
    {
        return FormatKind::PlainText;
    }

    FormatKind::Unsupported
}

/// Extracts text from PDF bytes using `pdf-extract` first and falling back to `lopdf`.
/// Both parsers are wrapped in `catch_unwind` so malformed PDFs can never panic Locker.
fn extract_pdf_text(bytes: &[u8]) -> Option<String> {
    let primary = catch_unwind(AssertUnwindSafe(|| {
        pdf_extract::extract_text_from_mem(bytes)
    }));

    if let Ok(Ok(text)) = primary {
        if !text.trim().is_empty() {
            return Some(text);
        }
    }

    // Fallback to lopdf page-by-page extraction
    let fallback = catch_unwind(AssertUnwindSafe(|| {
        let doc = lopdf::Document::load_mem(bytes).ok()?;
        let pages = doc.get_pages();
        let mut combined = String::new();
        for &page_num in pages.keys() {
            if let Ok(page_text) = doc.extract_text(&[page_num]) {
                if !page_text.trim().is_empty() {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(page_text.trim());
                }
            }
        }
        if combined.trim().is_empty() {
            None
        } else {
            Some(combined)
        }
    }));

    match fallback {
        Ok(Some(text)) => Some(text),
        Ok(None) => None,
        Err(_) => {
            tracing::warn!("PDF text extraction panicked on malformed input; skipping");
            None
        }
    }
}

/// Reads a single ZIP XML entry with strict per-entry and cumulative archive decompression caps
/// so malformed or ZIP-bomb Office archives cannot exhaust memory.
fn read_zip_entry_capped<R: Read>(
    entry: R,
    max_entry_bytes: u64,
    remaining_archive_budget: &mut u64,
) -> Option<String> {
    let allowed = max_entry_bytes.min(*remaining_archive_budget);
    if allowed == 0 {
        return None;
    }

    let mut buf = Vec::new();
    if entry
        .take(allowed.saturating_add(1))
        .read_to_end(&mut buf)
        .is_err()
    {
        return None;
    }

    let read_len = buf.len() as u64;
    if read_len > allowed {
        tracing::warn!(
            allowed_bytes = allowed,
            "Skipping oversized Office XML ZIP entry exceeding decompression cap"
        );
        *remaining_archive_budget = remaining_archive_budget.saturating_sub(allowed);
        return None;
    }

    *remaining_archive_budget = remaining_archive_budget.saturating_sub(read_len);
    String::from_utf8(buf).ok()
}

/// Extracts visible text from DOCX (`word/document.xml` plus headers/footers) via `zip` + `quick-xml`.
fn extract_docx_text(bytes: &[u8]) -> Option<String> {
    extract_docx_text_with_caps(bytes, MAX_XML_ENTRY_BYTES, MAX_ARCHIVE_XML_TOTAL_BYTES)
}

fn extract_docx_text_with_caps(
    bytes: &[u8],
    max_entry_bytes: u64,
    max_archive_total_bytes: u64,
) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;

    let mut xml_entries: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(file) = archive.by_index(i) {
            let Ok(name) = file.name() else {
                continue;
            };
            let name = name.into_owned();
            if name == "word/document.xml"
                || (name.starts_with("word/header") && name.ends_with(".xml"))
                || (name.starts_with("word/footer") && name.ends_with(".xml"))
            {
                xml_entries.push(name);
            }
        }
    }
    // Put document.xml first, then headers/footers sorted
    xml_entries.sort_by(|a, b| {
        let a_doc = a == "word/document.xml";
        let b_doc = b == "word/document.xml";
        b_doc.cmp(&a_doc).then_with(|| a.cmp(b))
    });

    let mut out = String::new();
    let mut remaining_budget = max_archive_total_bytes;
    for entry_name in xml_entries {
        if remaining_budget == 0 {
            break;
        }
        let Ok(entry) = archive.by_name(&entry_name) else {
            continue;
        };
        let Some(xml) = read_zip_entry_capped(entry, max_entry_bytes, &mut remaining_budget) else {
            continue;
        };
        let part = extract_ooxml_text(&xml, "t", "p");
        if !part.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&part);
        }
    }

    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Extracts visible text from PPTX (`ppt/slides/slide*.xml` and slide notes) via `zip` + `quick-xml`.
fn extract_pptx_text(bytes: &[u8]) -> Option<String> {
    extract_pptx_text_with_caps(bytes, MAX_XML_ENTRY_BYTES, MAX_ARCHIVE_XML_TOTAL_BYTES)
}

fn extract_pptx_text_with_caps(
    bytes: &[u8],
    max_entry_bytes: u64,
    max_archive_total_bytes: u64,
) -> Option<String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;

    let mut slide_entries: Vec<(u32, bool, String)> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(file) = archive.by_index(i) {
            let Ok(name) = file.name() else {
                continue;
            };
            let name = name.into_owned();
            if let Some(num) = parse_numbered_xml(&name, "ppt/slides/slide", ".xml") {
                slide_entries.push((num, false, name));
            } else if let Some(num) =
                parse_numbered_xml(&name, "ppt/notesSlides/notesSlide", ".xml")
            {
                slide_entries.push((num, true, name));
            }
        }
    }

    slide_entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = String::new();
    let mut remaining_budget = max_archive_total_bytes;
    for (_, _, entry_name) in slide_entries {
        if remaining_budget == 0 {
            break;
        }
        let Ok(entry) = archive.by_name(&entry_name) else {
            continue;
        };
        let Some(xml) = read_zip_entry_capped(entry, max_entry_bytes, &mut remaining_budget) else {
            continue;
        };
        let part = extract_ooxml_text(&xml, "t", "p");
        if !part.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&part);
        }
    }

    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_numbered_xml(name: &str, prefix: &str, suffix: &str) -> Option<u32> {
    let mid = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
    if mid.is_empty() || !mid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    mid.parse::<u32>().ok()
}

fn extract_ooxml_text(xml: &str, text_local_name: &str, para_local_name: &str) -> String {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut in_text_node = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name();
                if local.as_ref() == text_local_name {
                    in_text_node = true;
                }
            }
            Ok(Event::Empty(e)) => {
                let local = e.local_name();
                if local.as_ref() == "br" || local.as_ref() == "cr" {
                    out.push('\n');
                } else if local.as_ref() == "tab" {
                    out.push(' ');
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name();
                if local.as_ref() == text_local_name {
                    in_text_node = false;
                } else if local.as_ref() == para_local_name && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Ok(Event::Text(e)) if in_text_node => {
                let raw: &str = e.as_ref();
                let unescaped = quick_xml::escape::unescape(raw)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw.to_owned());
                out.push_str(&unescaped);
            }
            Ok(Event::GeneralRef(e)) if in_text_node => {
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
            Ok(Event::CData(e)) if in_text_node => {
                let text: &str = e.as_ref();
                out.push_str(text);
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    out.trim().to_string()
}

/// Strips HTML tags cleanly (ignoring `<script>`, `<style>`, `<noscript>`, `<template>`)
/// and collapses whitespace into readable plain text.
pub fn extract_html_text(html: &str) -> String {
    let doc = Html::parse_document(html);
    let mut parts: Vec<String> = Vec::new();
    collect_visible_html_text(doc.root_element(), &mut parts);
    parts.join(" ")
}

fn collect_visible_html_text(el: ElementRef<'_>, out: &mut Vec<String>) {
    if matches!(
        el.value().name(),
        "script" | "style" | "noscript" | "template" | "svg" | "head"
    ) {
        return;
    }
    for child in el.children() {
        match child.value() {
            Node::Text(t) => {
                let trimmed = t.text.split_whitespace().collect::<Vec<_>>().join(" ");
                if !trimmed.is_empty() {
                    out.push(trimmed);
                }
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_visible_html_text(child_el, out);
                }
            }
            _ => {}
        }
    }
}

/// Extracts markdown and code cell sources from a Jupyter Notebook (`.ipynb`) JSON file.
fn extract_ipynb_text(raw_json: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(raw_json).ok()?;
    let cells = val.get("cells")?.as_array()?;
    let mut out = String::new();
    for cell in cells {
        if let Some(source) = cell.get("source") {
            match source {
                serde_json::Value::String(s) => {
                    out.push_str(s);
                    out.push('\n');
                }
                serde_json::Value::Array(lines) => {
                    for line in lines {
                        if let Some(s) = line.as_str() {
                            out.push_str(s);
                        }
                    }
                    out.push('\n');
                }
                _ => {}
            }
        }
    }
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn clean_and_cap_text(raw: String) -> Option<String> {
    let cleaned = raw.replace('\0', " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.len() <= MAX_EXTRACTED_TEXT_BYTES {
        return Some(trimmed.to_string());
    }

    // Truncate cleanly at a UTF-8 char boundary
    let mut end = MAX_EXTRACTED_TEXT_BYTES;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    Some(trimmed[..end].to_string())
}

/// A structured section rendered inside a synthesized US Letter PDF document.
#[derive(Debug, Clone)]
pub struct PdfSection<'a> {
    pub heading: &'a str,
    pub paragraphs: &'a [&'a str],
    pub bullets: &'a [&'a str],
    pub code_block: Option<&'a str>,
}

/// High-level specification for a formatted, publication-grade US Letter PDF generated with `lopdf`.
#[derive(Debug, Clone)]
pub struct FormattedPdfDocument<'a> {
    pub kicker: &'a str,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub sections: &'a [PdfSection<'a>],
}

const PDF_PAGE_WIDTH_PT: f32 = 612.0;
const PDF_PAGE_HEIGHT_PT: f32 = 792.0;
const PDF_MARGIN_X_PT: f32 = 54.0;
const PDF_MARGIN_TOP_PT: f32 = 54.0;
const PDF_MARGIN_BOTTOM_PT: f32 = 62.0;
const PDF_CONTENT_WIDTH_PT: f32 = PDF_PAGE_WIDTH_PT - 2.0 * PDF_MARGIN_X_PT;

/// Converts UTF-8 text into WinAnsi (Windows-1252) bytes for PDF Type1 standard fonts,
/// preventing mojibake for common academic punctuation and math notation.
fn encode_winansi_text(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{0020}'..='\u{007E}' => out.push(ch as u8),
            '\u{2014}' => out.push(0x97), // em dash
            '\u{2013}' => out.push(0x96), // en dash
            '\u{2022}' => out.push(0x95), // bullet
            '\u{00B7}' => out.push(0xB7), // middle dot
            '\u{2018}' => out.push(0x91), // left single quote
            '\u{2019}' => out.push(0x92), // right single quote
            '\u{201C}' => out.push(0x93), // left double quote
            '\u{201D}' => out.push(0x94), // right double quote
            '\u{2026}' => out.push(0x85), // ellipsis
            '\u{00D7}' => out.push(0xD7), // multiplication sign
            '\u{00E9}' => out.push(0xE9), // é
            '\u{00E8}' => out.push(0xE8), // è
            '\u{00E0}' => out.push(0xE0), // à
            '\u{00F6}' => out.push(0xF6), // ö
            '\u{00FC}' => out.push(0xFC), // ü
            '\u{00B0}' => out.push(0xB0), // degree
            '\u{2265}' => out.extend_from_slice(b">="),
            '\u{2264}' => out.extend_from_slice(b"<="),
            '\u{2260}' => out.extend_from_slice(b"!="),
            '\u{2248}' => out.push(b'~'),
            '\u{2192}' => out.extend_from_slice(b"->"),
            '\u{03BB}' => out.extend_from_slice(b"lambda"),
            '\u{039B}' => out.extend_from_slice(b"Lambda"),
            '\u{03A3}' => out.extend_from_slice(b"Sigma"),
            '\t' => out.extend_from_slice(b"    "),
            '\r' | '\n' => {}
            _ => out.push(b' '),
        }
    }
    out
}

fn pdf_winansi_literal(text: &str) -> lopdf::Object {
    lopdf::Object::String(encode_winansi_text(text), lopdf::StringFormat::Literal)
}

/// Conservative character-width estimator (in PDF points) for Standard Type1 Helvetica / Courier
/// so wrapped lines stay comfortably inside the 54pt right margin without clipping.
fn estimate_text_width_pt(text: &str, font_size: f32, bold: bool, mono: bool) -> f32 {
    if mono {
        return text.chars().count() as f32 * font_size * 0.605;
    }
    let mut units = 0.0f32;
    for ch in text.chars() {
        let w = match ch {
            ' ' => 0.29,
            'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' => 0.29,
            'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' | '/' | '\\' => 0.36,
            'm' | 'w' | 'M' | 'W' | '@' | '%' | '\u{2014}' => 0.85,
            'A'..='Z' | '&' | '#' | '$' | '+' | '=' | '<' | '>' => 0.70,
            _ => 0.56,
        };
        units += w;
    }
    let scale = if bold { 1.07 } else { 1.02 };
    units * font_size * scale
}

/// Wraps text into lines that fit within `max_width_pt` while preserving explicit line breaks.
fn wrap_text_to_width(
    text: &str,
    max_width_pt: f32,
    font_size: f32,
    bold: bool,
    mono: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        if mono {
            // Preserve leading indentation for code/formula lines while wrapping overly long lines.
            if raw_line.is_empty() {
                lines.push(String::new());
                continue;
            }
            if estimate_text_width_pt(raw_line, font_size, bold, true) <= max_width_pt {
                lines.push(raw_line.to_string());
                continue;
            }
            let max_chars = ((max_width_pt / (font_size * 0.605)).floor() as usize).max(12);
            let mut rest = raw_line;
            while !rest.is_empty() {
                let take_chars = rest.chars().count().min(max_chars);
                let byte_idx = rest
                    .char_indices()
                    .nth(take_chars)
                    .map(|(i, _)| i)
                    .unwrap_or(rest.len());
                lines.push(rest[..byte_idx].to_string());
                rest = &rest[byte_idx..];
            }
            continue;
        }

        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            lines.push(String::new());
            continue;
        }

        let mut current = String::new();
        for word in trimmed.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if estimate_text_width_pt(&candidate, font_size, bold, false) <= max_width_pt {
                current = candidate;
            } else {
                if !current.is_empty() {
                    lines.push(current);
                }
                if estimate_text_width_pt(word, font_size, bold, false) <= max_width_pt {
                    current = word.to_string();
                } else {
                    // Break unusually long tokens cleanly so nothing overflows the right margin.
                    let mut chunk = String::new();
                    for ch in word.chars() {
                        chunk.push(ch);
                        if estimate_text_width_pt(&chunk, font_size, bold, false) >= max_width_pt {
                            let popped = chunk.pop();
                            if !chunk.is_empty() {
                                lines.push(chunk);
                            }
                            chunk = popped.map(|c| c.to_string()).unwrap_or_default();
                        }
                    }
                    current = chunk;
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn push_text_op(
    ops: &mut Vec<lopdf::content::Operation>,
    font: &str,
    size: f32,
    x: f32,
    y: f32,
    rgb: (f32, f32, f32),
    text: &str,
) {
    use lopdf::content::Operation;
    ops.push(Operation::new(
        "rg",
        vec![rgb.0.into(), rgb.1.into(), rgb.2.into()],
    ));
    ops.push(Operation::new("BT", vec![]));
    ops.push(Operation::new("Tf", vec![font.into(), size.into()]));
    ops.push(Operation::new(
        "Tm",
        vec![1.into(), 0.into(), 0.into(), 1.into(), x.into(), y.into()],
    ));
    ops.push(Operation::new("Tj", vec![pdf_winansi_literal(text)]));
    ops.push(Operation::new("ET", vec![]));
}

fn push_filled_rect(
    ops: &mut Vec<lopdf::content::Operation>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rgb: (f32, f32, f32),
) {
    use lopdf::content::Operation;
    ops.push(Operation::new(
        "rg",
        vec![rgb.0.into(), rgb.1.into(), rgb.2.into()],
    ));
    ops.push(Operation::new(
        "re",
        vec![x.into(), y.into(), w.into(), h.into()],
    ));
    ops.push(Operation::new("f", vec![]));
}

fn push_hrule(
    ops: &mut Vec<lopdf::content::Operation>,
    x1: f32,
    x2: f32,
    y: f32,
    width: f32,
    rgb: (f32, f32, f32),
) {
    use lopdf::content::Operation;
    ops.push(Operation::new(
        "RG",
        vec![rgb.0.into(), rgb.1.into(), rgb.2.into()],
    ));
    ops.push(Operation::new("w", vec![width.into()]));
    ops.push(Operation::new("m", vec![x1.into(), y.into()]));
    ops.push(Operation::new("l", vec![x2.into(), y.into()]));
    ops.push(Operation::new("S", vec![]));
}

fn assemble_pdf_from_pages(page_streams: Vec<Vec<lopdf::content::Operation>>) -> Vec<u8> {
    use lopdf::content::Content;
    use lopdf::{dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let f1_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });
    let f2_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica-Bold",
        "Encoding" => "WinAnsiEncoding",
    });
    let f3_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Courier",
        "Encoding" => "WinAnsiEncoding",
    });

    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => f1_id,
            "F2" => f2_id,
            "F3" => f3_id,
        },
    });

    let mut page_ids = Vec::with_capacity(page_streams.len().max(1));
    let streams = if page_streams.is_empty() {
        vec![Vec::new()]
    } else {
        page_streams
    };

    for operations in streams {
        let content = Content { operations };
        let content_bytes = content.encode().expect("encode PDF content stream");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![
                0.into(),
                0.into(),
                (PDF_PAGE_WIDTH_PT as i64).into(),
                (PDF_PAGE_HEIGHT_PT as i64).into(),
            ],
        });
        page_ids.push(page_id.into());
    }

    let page_count = page_ids.len() as i64;
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => page_ids,
        "Count" => page_count,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.compress();

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("serialize PDF");
    buf
}

/// Synthesizes a publication-grade, multi-section US Letter PDF (612×792pt, 54pt margins)
/// with clean typography, word-wrapped paragraphs, section headings, bullet lists, optional
/// shaded monospace callouts, automatic pagination, and page footers.
///
/// All text uses standard PDF Type1 fonts with WinAnsi encoding so `PdfReader` (PDF.js),
/// `pdf-extract`, and `lopdf` all render and extract searchable text cleanly.
pub fn create_formatted_pdf_bytes(spec: &FormattedPdfDocument<'_>) -> Vec<u8> {
    let accent = (0.231, 0.357, 0.859); // Cobalt Ink (#3B5BDB)
    let ink = (0.075, 0.102, 0.161); // Deep Ink (#131A29)
    let body = (0.165, 0.208, 0.282); // Charcoal Slate
    let muted = (0.400, 0.455, 0.545); // Muted Metadata Slate
    let rule = (0.855, 0.882, 0.929); // Hairline Divider
    let code_bg = (0.953, 0.965, 0.984); // Soft Tinted Callout Surface
    let code_ink = (0.118, 0.161, 0.243);

    let mut pages: Vec<Vec<lopdf::content::Operation>> = vec![Vec::new()];
    let mut y = PDF_PAGE_HEIGHT_PT - PDF_MARGIN_TOP_PT;

    let new_page = |pages: &mut Vec<Vec<lopdf::content::Operation>>, y: &mut f32| {
        pages.push(Vec::new());
        *y = PDF_PAGE_HEIGHT_PT - PDF_MARGIN_TOP_PT - 6.0;
    };

    // Header band on page 1
    {
        let ops = pages.last_mut().expect("page 1");
        push_filled_rect(ops, PDF_MARGIN_X_PT, y, PDF_CONTENT_WIDTH_PT, 3.0, accent);
        y -= 18.0;

        if !spec.kicker.trim().is_empty() {
            push_text_op(
                ops,
                "F2",
                8.5,
                PDF_MARGIN_X_PT,
                y,
                accent,
                spec.kicker.trim(),
            );
            y -= 22.0;
        } else {
            y -= 6.0;
        }

        let title_lines = wrap_text_to_width(spec.title, PDF_CONTENT_WIDTH_PT, 18.5, true, false);
        for line in title_lines {
            push_text_op(ops, "F2", 18.5, PDF_MARGIN_X_PT, y, ink, &line);
            y -= 23.0;
        }

        if !spec.subtitle.trim().is_empty() {
            let sub_lines =
                wrap_text_to_width(spec.subtitle, PDF_CONTENT_WIDTH_PT, 10.0, false, false);
            for line in sub_lines {
                push_text_op(ops, "F1", 10.0, PDF_MARGIN_X_PT, y, muted, &line);
                y -= 14.0;
            }
        }

        y -= 4.0;
        push_hrule(
            ops,
            PDF_MARGIN_X_PT,
            PDF_PAGE_WIDTH_PT - PDF_MARGIN_X_PT,
            y,
            0.75,
            rule,
        );
        y -= 20.0;
    }

    for section in spec.sections {
        // Avoid orphaned headings near the bottom of a page.
        if y < PDF_MARGIN_BOTTOM_PT + 68.0 {
            new_page(&mut pages, &mut y);
        }

        // Section heading
        if !section.heading.trim().is_empty() {
            let heading_lines =
                wrap_text_to_width(section.heading, PDF_CONTENT_WIDTH_PT, 12.5, true, false);
            for line in heading_lines {
                if y < PDF_MARGIN_BOTTOM_PT + 18.0 {
                    new_page(&mut pages, &mut y);
                }
                let ops = pages.last_mut().expect("current page");
                push_text_op(ops, "F2", 12.5, PDF_MARGIN_X_PT, y, ink, &line);
                y -= 17.0;
            }
            y -= 3.0;
        }

        // Paragraphs
        for para in section.paragraphs {
            let wrapped = wrap_text_to_width(para, PDF_CONTENT_WIDTH_PT, 10.5, false, false);
            for line in wrapped {
                if y < PDF_MARGIN_BOTTOM_PT + 14.0 {
                    new_page(&mut pages, &mut y);
                }
                if !line.is_empty() {
                    let ops = pages.last_mut().expect("current page");
                    push_text_op(ops, "F1", 10.5, PDF_MARGIN_X_PT, y, body, &line);
                }
                y -= 15.0;
            }
            y -= 6.0;
        }

        // Bulleted items with hanging indent
        if !section.bullets.is_empty() {
            let bullet_x = PDF_MARGIN_X_PT + 10.0;
            let text_x = PDF_MARGIN_X_PT + 22.0;
            let text_w = PDF_CONTENT_WIDTH_PT - 22.0;
            for bullet in section.bullets {
                let wrapped = wrap_text_to_width(bullet, text_w, 10.2, false, false);
                for (idx, line) in wrapped.into_iter().enumerate() {
                    if y < PDF_MARGIN_BOTTOM_PT + 14.0 {
                        new_page(&mut pages, &mut y);
                    }
                    let ops = pages.last_mut().expect("current page");
                    if idx == 0 {
                        push_text_op(ops, "F2", 10.5, bullet_x, y, accent, "\u{2022}");
                    }
                    if !line.is_empty() {
                        push_text_op(ops, "F1", 10.2, text_x, y, body, &line);
                    }
                    y -= 14.5;
                }
                y -= 3.5;
            }
            y -= 4.0;
        }

        // Optional shaded monospace callout / code block
        if let Some(code) = section.code_block {
            let code_lines =
                wrap_text_to_width(code, PDF_CONTENT_WIDTH_PT - 26.0, 9.0, false, true);
            let line_h = 12.8f32;
            let pad_v = 10.0f32;
            let box_h = code_lines.len() as f32 * line_h + pad_v * 2.0;

            if y - box_h < PDF_MARGIN_BOTTOM_PT && box_h < (PDF_PAGE_HEIGHT_PT - 160.0) {
                new_page(&mut pages, &mut y);
            }

            let box_bottom = (y - box_h).max(PDF_MARGIN_BOTTOM_PT);
            let actual_h = y - box_bottom;
            {
                let ops = pages.last_mut().expect("current page");
                push_filled_rect(
                    ops,
                    PDF_MARGIN_X_PT,
                    box_bottom,
                    PDF_CONTENT_WIDTH_PT,
                    actual_h,
                    code_bg,
                );
                push_filled_rect(ops, PDF_MARGIN_X_PT, box_bottom, 2.5, actual_h, accent);
            }

            let mut cy = y - pad_v - 8.5;
            for line in code_lines {
                if cy < PDF_MARGIN_BOTTOM_PT + 6.0 {
                    break;
                }
                if !line.is_empty() {
                    let ops = pages.last_mut().expect("current page");
                    push_text_op(ops, "F3", 9.0, PDF_MARGIN_X_PT + 12.0, cy, code_ink, &line);
                }
                cy -= line_h;
            }
            y = box_bottom - 12.0;
        }

        y -= 6.0;
    }

    // Add consistent footer with page numbers to every page
    let total_pages = pages.len();
    let footer_title: String = if spec.title.chars().count() > 64 {
        let truncated: String = spec.title.chars().take(61).collect();
        format!("{truncated}...")
    } else {
        spec.title.to_string()
    };

    for (idx, ops) in pages.iter_mut().enumerate() {
        push_hrule(
            ops,
            PDF_MARGIN_X_PT,
            PDF_PAGE_WIDTH_PT - PDF_MARGIN_X_PT,
            46.0,
            0.5,
            rule,
        );
        push_text_op(ops, "F1", 8.5, PDF_MARGIN_X_PT, 33.0, muted, &footer_title);
        let page_label = format!("Page {} of {}", idx + 1, total_pages);
        let label_w = estimate_text_width_pt(&page_label, 8.5, false, false);
        push_text_op(
            ops,
            "F1",
            8.5,
            PDF_PAGE_WIDTH_PT - PDF_MARGIN_X_PT - label_w,
            33.0,
            muted,
            &page_label,
        );
    }

    assemble_pdf_from_pages(pages)
}

/// Synthesizes a valid minimal PDF containing cleanly word-wrapped searchable text using `lopdf`
/// across US Letter margins (612×792pt, 54pt margins).
/// Useful for unit/integration tests and lightweight generated PDFs.
pub fn create_simple_pdf_bytes(text: &str) -> Vec<u8> {
    let wrapped = wrap_text_to_width(text, PDF_CONTENT_WIDTH_PT, 11.0, false, false);
    let mut pages: Vec<Vec<lopdf::content::Operation>> = vec![Vec::new()];
    let mut y = PDF_PAGE_HEIGHT_PT - PDF_MARGIN_TOP_PT - 12.0;
    let body = (0.12, 0.15, 0.21);

    for line in wrapped {
        if y < PDF_MARGIN_BOTTOM_PT {
            pages.push(Vec::new());
            y = PDF_PAGE_HEIGHT_PT - PDF_MARGIN_TOP_PT - 12.0;
        }
        if !line.is_empty() {
            let ops = pages.last_mut().expect("current page");
            push_text_op(ops, "F1", 11.0, PDF_MARGIN_X_PT, y, body, &line);
        }
        y -= 15.5;
    }

    assemble_pdf_from_pages(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_test_zip(entries: &[(&str, &str)]) -> Vec<u8> {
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

    #[test]
    fn extracts_text_from_synthesized_pdf_and_handles_corrupted_pdf() {
        let pdf_bytes = create_simple_pdf_bytes(
            "Attention Is All You Need\nWe compute scaled dot-product attention across queries and keys.",
        );
        let extracted = extract_text_from_bytes(&pdf_bytes, "pdf")
            .expect("extract pdf")
            .expect("non-empty text");
        assert!(
            extracted
                .to_ascii_lowercase()
                .contains("scaled dot-product attention"),
            "unexpected PDF text: {extracted}"
        );

        // Corrupted PDF must not panic and should return Ok(None)
        let corrupt = b"%PDF-1.7 this is definitely corrupted binary garbage \x00\xff\xfe";
        let res = extract_text_from_bytes(corrupt, "application/pdf").expect("no error");
        assert!(res.is_none());
    }

    #[test]
    fn extracts_text_from_docx_and_pptx_zip_xml() {
        let docx = build_test_zip(&[(
            "word/document.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
              <w:body>
                <w:p><w:r><w:t>Virtual Memory &amp; Page Tables</w:t></w:r></w:p>
                <w:p><w:r><w:t>TLB shootdowns reduce throughput.</w:t></w:r></w:p>
              </w:body>
            </w:document>"#,
        )]);
        let docx_text = extract_text_from_bytes(&docx, "docx")
            .expect("extract docx")
            .expect("docx text");
        assert!(docx_text.contains("Virtual Memory & Page Tables"));
        assert!(docx_text.contains("TLB shootdowns reduce throughput."));

        let pptx = build_test_zip(&[
            (
                "ppt/slides/slide10.xml",
                r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:t>Slide Ten Summary</a:t></a:p></p:sld>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:t>Slide One Eigenvalues</a:t></a:p></p:sld>"#,
            ),
            (
                "ppt/slides/slide2.xml",
                r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:t>Slide Two Singular Values</a:t></a:p></p:sld>"#,
            ),
        ]);
        let pptx_text = extract_text_from_bytes(&pptx, "pptx")
            .expect("extract pptx")
            .expect("pptx text");
        let idx1 = pptx_text.find("Slide One Eigenvalues").unwrap();
        let idx2 = pptx_text.find("Slide Two Singular Values").unwrap();
        let idx10 = pptx_text.find("Slide Ten Summary").unwrap();
        assert!(idx1 < idx2 && idx2 < idx10);
    }

    #[test]
    fn extracts_html_markdown_and_ipynb() {
        let html = r#"
        <html><head><title>Ignored</title><style>body{color:red}</style></head>
        <body><script>alert('xss')</script><h1>Memory Hierarchy</h1><p>L1 cache latency is 4 cycles.</p></body></html>
        "#;
        let html_text = extract_text_from_bytes(html.as_bytes(), "text/html")
            .unwrap()
            .unwrap();
        assert!(html_text.contains("Memory Hierarchy"));
        assert!(html_text.contains("L1 cache latency"));
        assert!(!html_text.contains("alert"));
        assert!(!html_text.contains("color:red"));

        let md = "---\nlocker_type: canvas_page\n---\n# Real Heading\nMarkdown body text.\n";
        let md_text = extract_text_from_bytes(md.as_bytes(), "md")
            .unwrap()
            .unwrap();
        assert!(!md_text.contains("locker_type"));
        assert!(md_text.contains("Real Heading"));

        let ipynb = r##"{"cells":[{"cell_type":"markdown","source":["# Notebook\n","Gradient descent"]},{"cell_type":"code","source":"print('converged')"}]}"##;
        let nb_text = extract_text_from_bytes(ipynb.as_bytes(), "ipynb")
            .unwrap()
            .unwrap();
        assert!(nb_text.contains("Gradient descent"));
        assert!(nb_text.contains("converged"));
    }

    #[test]
    fn formatted_pdf_wraps_cleanly_and_extracts_all_sections() {
        let pdf_bytes = create_formatted_pdf_bytes(&FormattedPdfDocument {
            kicker: "CS 101 · LECTURE SLIDES",
            title: "Lecture 01 — Virtual Memory & Hardware Page Tables",
            subtitle: "Prof. Elena Vance · Pacific Tech University",
            sections: &[
                PdfSection {
                    heading: "1. Address Translation Overview",
                    paragraphs: &[
                        "Modern operating systems isolate every process inside its own virtual address space, mapping virtual page numbers to physical frames through multi-level hardware page tables.",
                    ],
                    bullets: &[
                        "Translation Lookaside Buffer (TLB) caches recent virtual-to-physical mappings.",
                        "Hardware protection rings isolate kernel memory from user-space accesses.",
                    ],
                    code_block: Some(
                        "va = (pml4_idx << 39) | (pdpt_idx << 30) | (pd_idx << 21) | (pt_idx << 12) | offset;",
                    ),
                },
                PdfSection {
                    heading: "2. Scaling Attention & Bandwidth",
                    paragraphs: &[
                        "We compute scaled dot-product attention across query, key, and value matrices while respecting L1 and L2 cache line boundaries.",
                    ],
                    bullets: &[],
                    code_block: None,
                },
            ],
        });

        assert!(pdf_bytes.starts_with(b"%PDF-"));
        let doc = lopdf::Document::load_mem(&pdf_bytes).expect("valid lopdf document");
        assert!(!doc.get_pages().is_empty());

        let extracted = extract_text_from_bytes(&pdf_bytes, "pdf")
            .expect("extract formatted pdf")
            .expect("non-empty formatted pdf text");
        let lower = extracted.to_ascii_lowercase();
        assert!(
            lower.contains("virtual memory"),
            "missing title text: {extracted}"
        );
        assert!(
            lower.contains("translation lookaside buffer"),
            "missing bullet text: {extracted}"
        );
        assert!(
            lower.contains("scaled dot-product attention"),
            "missing paragraph phrase: {extracted}"
        );
        assert!(
            lower.contains("pml4_idx"),
            "missing code block text: {extracted}"
        );
    }

    #[test]
    fn docx_and_pptx_enforce_per_entry_and_per_archive_zip_decompression_caps() {
        // 1. Single-entry ZIP bomb exceeding MAX_XML_ENTRY_BYTES (16 MiB) is rejected safely.
        let mut bomb_xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>"#,
        );
        bomb_xml.push_str(&"A".repeat((MAX_XML_ENTRY_BYTES as usize) + 4096));
        bomb_xml.push_str("</w:t></w:r></w:p></w:body></w:document>");

        let mut buf = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            writer
                .start_file("word/document.xml", opts)
                .expect("start bomb entry");
            writer.write_all(bomb_xml.as_bytes()).expect("write bomb");
            writer
                .start_file("word/header1.xml", opts)
                .expect("start small header");
            writer
                .write_all(
                    br#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Safe Header</w:t></w:r></w:p></w:hdr>"#,
                )
                .expect("write small header");
            writer.finish().expect("finish bomb zip");
        }
        let bomb_docx = buf.into_inner();
        let extracted = extract_text_from_bytes(&bomb_docx, "docx")
            .expect("capped docx extraction must not error");
        let text = extracted.expect("safe smaller entry should still be extracted");
        assert!(text.contains("Safe Header"));
        assert!(!text.contains("AAAAAAAAAA"));

        // 2. Cumulative per-archive cap across multiple PPTX slides stops cleanly once budget is spent.
        let slide_body = |label: &str| {
            format!(
                r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:t>{label} {}</a:t></a:p></p:sld>"#,
                "X".repeat(900)
            )
        };
        let s1 = slide_body("SlideOneMarker");
        let s2 = slide_body("SlideTwoMarker");
        let s3 = slide_body("SlideThreeMarker");
        let pptx = build_test_zip(&[
            ("ppt/slides/slide1.xml", s1.as_str()),
            ("ppt/slides/slide2.xml", s2.as_str()),
            ("ppt/slides/slide3.xml", s3.as_str()),
        ]);

        // Allow each entry up to 2 KiB, but cap the whole archive at 2.5 KiB so slide 3 cannot fit.
        let capped = extract_pptx_text_with_caps(&pptx, 2048, 2500).expect("partial pptx text");
        assert!(capped.contains("SlideOneMarker"));
        assert!(capped.contains("SlideTwoMarker"));
        assert!(
            !capped.contains("SlideThreeMarker"),
            "expected third slide to be blocked by cumulative archive cap"
        );
    }
}
