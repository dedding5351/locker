use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

use chrono::{Datelike, Utc};
use regex::Regex;

use crate::db::CourseRootOwner;
use crate::error::{LockerError, LockerResult};
use crate::models::{LayoutPreset, LayoutPreviewNode};

/// Supported placeholder tokens in custom vault layout templates.
pub const VALID_TEMPLATE_TOKENS: &[&str] = &[
    "{institution}",
    "{term}",
    "{term_year}",
    "{course_code}",
    "{course_name}",
    "{category}",
    "{module}",
];

/// Maximum characters allowed in a single sanitized path segment (preserving extension).
pub const MAX_SEGMENT_CHARS: usize = 100;

/// Windows reserved device filenames (case-insensitive, matched against the stem before any `.`).
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Course metadata required to render vault layout paths.
#[derive(Debug, Clone, Copy)]
pub struct CoursePathInfo<'a> {
    pub term_name: &'a str,
    pub course_code: &'a str,
    pub course_name: &'a str,
    pub institution_name: Option<&'a str>,
    pub disambiguator: Option<&'a str>,
}

impl<'a> CoursePathInfo<'a> {
    pub fn basic(term_name: &'a str, course_code: &'a str, course_name: &'a str) -> Self {
        Self {
            term_name,
            course_code,
            course_name,
            institution_name: None,
            disambiguator: None,
        }
    }
}

/// Optional module attachment for items that belong to a Canvas module.
#[derive(Debug, Clone, Copy)]
pub struct ModulePathInfo<'a> {
    pub position: i64,
    pub name: &'a str,
}

/// YAML frontmatter metadata written at the top of Locker-generated Markdown files.
#[derive(Debug, Clone, Default)]
pub struct Frontmatter {
    pub locker_type: String,
    pub canvas_id: Option<String>,
    pub course: String,
    pub term: String,
    pub source_url: Option<String>,
    pub synced_at: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub reading_time_min: Option<i64>,
}

/// Builds canonical YAML frontmatter for exported Locker Markdown documents.
pub fn build_frontmatter(meta: &Frontmatter) -> String {
    let mut lines = Vec::with_capacity(11);
    lines.push("---".to_string());
    lines.push(format!("locker_type: {}", meta.locker_type.trim()));
    if let Some(ref cid) = meta.canvas_id {
        lines.push(format!("canvas_id: {}", yaml_quote(cid)));
    }
    if let Some(ref title) = meta.title {
        lines.push(format!("title: {}", yaml_quote(title)));
    }
    if let Some(ref author) = meta.author {
        lines.push(format!("author: {}", yaml_quote(author)));
    }
    lines.push(format!("course: {}", yaml_quote(&meta.course)));
    lines.push(format!("term: {}", yaml_quote(&meta.term)));
    if let Some(ref url) = meta.source_url {
        lines.push(format!("source_url: {}", yaml_quote(url)));
    }
    if let Some(mins) = meta.reading_time_min {
        lines.push(format!("reading_time_min: {mins}"));
    }
    lines.push(format!("synced_at: {}", yaml_quote(&meta.synced_at)));
    lines.push("---".to_string());
    lines.push(String::new());
    lines.join("\n")
}

fn yaml_quote(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len() + 2);
    escaped.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => {}
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

/// Sanitizes a single path segment for cross-platform safety (macOS, Windows, Linux):
/// - Replaces `/ \ : * ? " < > |` and ASCII control characters with spaces
/// - Collapses whitespace and trims leading/trailing whitespace and dots
/// - Prefixes Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`..`LPT9`) with `_`
/// - Caps segment length to 100 characters while preserving the file extension
pub fn sanitize_segment(raw: &str) -> String {
    let replaced: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();

    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");

    let trimmed = collapsed
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_string();

    if trimmed.is_empty() {
        return "Untitled".to_string();
    }

    let stem_trimmed = {
        let (stem, ext) = split_stem_ext(&trimmed);
        if !ext.is_empty() {
            let cleaned_stem = stem.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
            let final_stem = if cleaned_stem.is_empty() {
                "Untitled"
            } else {
                cleaned_stem
            };
            format!("{final_stem}{ext}")
        } else {
            trimmed
        }
    };

    let safe_reserved = guard_windows_reserved(&stem_trimmed);
    truncate_preserving_extension(&safe_reserved, MAX_SEGMENT_CHARS)
}

fn guard_windows_reserved(segment: &str) -> String {
    let first_stem = segment.split('.').next().unwrap_or("");
    let upper = first_stem.trim().to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&upper.as_str()) {
        format!("_{segment}")
    } else {
        segment.to_string()
    }
}

fn split_stem_ext(filename: &str) -> (&str, &str) {
    if let Some(dot_idx) = filename.rfind('.') {
        let stem = &filename[..dot_idx];
        let ext = &filename[dot_idx..];
        if !stem.is_empty() && ext.len() > 1 && ext.chars().count() <= 20 && !ext.contains(' ') {
            return (stem, ext);
        }
    }
    (filename, "")
}

fn truncate_preserving_extension(segment: &str, max_chars: usize) -> String {
    if segment.chars().count() <= max_chars {
        return segment.to_string();
    }

    let (stem, ext) = split_stem_ext(segment);
    let ext_len = ext.chars().count();
    if !ext.is_empty() && ext_len < max_chars {
        let max_stem = max_chars - ext_len;
        let truncated_stem: String = stem.chars().take(max_stem).collect();
        let cleaned_stem = truncated_stem.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
        let final_stem = if cleaned_stem.is_empty() {
            "Untitled"
        } else {
            cleaned_stem
        };
        return format!("{final_stem}{ext}");
    }

    let truncated: String = segment.chars().take(max_chars).collect();
    let cleaned = truncated.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    if cleaned.is_empty() {
        "Untitled".to_string()
    } else {
        cleaned.to_string()
    }
}

/// Appends a deterministic ` (<short_id>)` suffix before the file extension,
/// keeping the resulting filename within `MAX_SEGMENT_CHARS`.
pub fn disambiguate_filename(filename: &str, short_id: &str) -> String {
    let sanitized_file = sanitize_segment(filename);
    let clean_id: String = short_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(12)
        .collect();
    let clean_id = if clean_id.is_empty() {
        "dup".to_string()
    } else {
        clean_id
    };
    let suffix = format!(" ({clean_id})");

    let (stem, ext) = split_stem_ext(&sanitized_file);
    let reserved_len = suffix.chars().count() + ext.chars().count();
    let max_stem = MAX_SEGMENT_CHARS.saturating_sub(reserved_len).max(1);
    let truncated_stem: String = stem.chars().take(max_stem).collect();
    let cleaned_stem = truncated_stem.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    let final_stem = if cleaned_stem.is_empty() {
        "Untitled"
    } else {
        cleaned_stem
    };
    format!("{final_stem}{suffix}{ext}")
}

/// Resolves case-insensitive path collisions deterministically against `used_paths_lower`.
/// Inserts the chosen lowercase path into `used_paths_lower` and returns the final relative path.
pub fn resolve_collision(
    desired_rel_path: &str,
    used_paths_lower: &mut HashSet<String>,
    short_id: &str,
) -> String {
    let normalized = normalize_rel_path(desired_rel_path);
    let lower = normalized.to_ascii_lowercase();
    if !used_paths_lower.contains(&lower) {
        used_paths_lower.insert(lower);
        return normalized;
    }

    let (parent, filename) = match normalized.rsplit_once('/') {
        Some((p, f)) => (Some(p), f),
        None => (None, normalized.as_str()),
    };

    let candidate_name = disambiguate_filename(filename, short_id);
    let candidate = join_parent_file(parent, &candidate_name);
    let candidate_lower = candidate.to_ascii_lowercase();
    if !used_paths_lower.contains(&candidate_lower) {
        used_paths_lower.insert(candidate_lower);
        return candidate;
    }

    let mut counter = 2usize;
    loop {
        let numbered_id = format!("{short_id}-{counter}");
        let next_name = disambiguate_filename(filename, &numbered_id);
        let next = join_parent_file(parent, &next_name);
        let next_lower = next.to_ascii_lowercase();
        if !used_paths_lower.contains(&next_lower) {
            used_paths_lower.insert(next_lower);
            return next;
        }
        counter += 1;
    }
}

fn join_parent_file(parent: Option<&str>, file: &str) -> String {
    match parent {
        Some(p) if !p.is_empty() => format!("{p}/{file}"),
        _ => file.to_string(),
    }
}

/// Normalizes a relative path to forward slashes with no leading or trailing slashes.
pub fn normalize_rel_path(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// Extracts a 4-digit year from a term string (e.g., `"2025 Fall"` -> `"2025"`),
/// falling back to `"Undated"`.
pub fn extract_term_year(term_name: &str) -> String {
    static YEAR_RE: OnceLock<Regex> = OnceLock::new();
    let re = YEAR_RE.get_or_init(|| Regex::new(r"\b((?:19|20)\d{2})\b").expect("valid year regex"));
    re.captures(term_name)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "Undated".to_string())
}

/// Formats a numbered module directory name (e.g., `01 - Memory & Pointers`).
pub fn format_module_folder(position: i64, name: &str) -> String {
    static NUMBERED_RE: OnceLock<Regex> = OnceLock::new();
    let re = NUMBERED_RE
        .get_or_init(|| Regex::new(r"^\d{2}\s*-\s+").expect("valid module prefix regex"));
    let trimmed = name.trim();
    if re.is_match(trimmed) {
        sanitize_segment(trimmed)
    } else {
        let pos = position.max(1);
        sanitize_segment(&format!("{pos:02} - {trimmed}"))
    }
}

/// Validates a custom vault layout template string, rejecting traversal segments (`..`, `.`),
/// absolute roots or Windows drive letters, internal `.locker` targeting, illegal filename
/// characters, unbalanced braces, and unrecognized `{token}` placeholders.
pub fn validate_custom_template(template: &str) -> LockerResult<()> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err(LockerError::invalid_input(
            "Custom layout template cannot be empty",
        ));
    }
    if trimmed.contains('\0') || trimmed.chars().any(char::is_control) {
        return Err(LockerError::invalid_input(
            "Custom layout template contains invalid control characters",
        ));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(LockerError::invalid_input(
            "Custom layout template must be a relative vault path (cannot start with '/' or '\\')",
        ));
    }
    let mut chars = trimmed.chars();
    if let (Some(first), Some(':')) = (chars.next(), chars.next()) {
        if first.is_ascii_alphabetic() {
            return Err(LockerError::invalid_input(
                "Custom layout template cannot start with a Windows drive letter",
            ));
        }
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err(LockerError::invalid_input(
            "Custom layout template contains characters not allowed in folder names (< > : \" | ? *)",
        ));
    }

    let mut non_empty_segments = 0usize;
    for raw_seg in trimmed.split(['/', '\\']) {
        let seg = raw_seg.trim();
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err(LockerError::invalid_input(
                "Custom layout template cannot contain path traversal segments ('.' or '..')",
            ));
        }
        if non_empty_segments == 0 && seg.eq_ignore_ascii_case(".locker") {
            return Err(LockerError::invalid_input(
                "Custom layout template cannot target Locker's internal '.locker' directory",
            ));
        }
        non_empty_segments += 1;
    }

    if non_empty_segments == 0 {
        return Err(LockerError::invalid_input(
            "Custom layout template must contain at least one folder segment",
        ));
    }

    // Validate all `{token}` placeholders and ensure braces are balanced.
    let valid_list = VALID_TEMPLATE_TOKENS.join(", ");
    let mut open_idx: Option<usize> = None;
    for (idx, ch) in trimmed.char_indices() {
        match ch {
            '{' => {
                if open_idx.is_some() {
                    return Err(LockerError::invalid_input(format!(
                        "Custom layout template has nested '{{' braces. Valid tokens: {valid_list}"
                    )));
                }
                open_idx = Some(idx);
            }
            '}' => {
                let Some(start) = open_idx.take() else {
                    return Err(LockerError::invalid_input(format!(
                        "Custom layout template has an unmatched '}}' brace. Valid tokens: {valid_list}"
                    )));
                };
                let token = &trimmed[start..=idx];
                if !VALID_TEMPLATE_TOKENS.contains(&token) {
                    return Err(LockerError::invalid_input(format!(
                        "Unknown layout template token `{token}`. Valid tokens: {valid_list}"
                    )));
                }
            }
            _ => {}
        }
    }
    if open_idx.is_some() {
        return Err(LockerError::invalid_input(format!(
            "Custom layout template has an unclosed '{{' brace. Valid tokens: {valid_list}"
        )));
    }

    Ok(())
}

/// Validates the layout preset and optional custom template.
/// Non-custom presets ignore `custom_template`; `LayoutPreset::Custom` validates any
/// non-empty `custom_template` (and falls back to its built-in default when omitted/empty).
pub fn validate_layout_template(
    preset: LayoutPreset,
    custom_template: Option<&str>,
) -> LockerResult<()> {
    if preset == LayoutPreset::Custom {
        if let Some(raw) = custom_template {
            if !raw.trim().is_empty() {
                validate_custom_template(raw)?;
            }
        }
    }
    Ok(())
}

/// Returns the active template string for a given preset and optional custom template.
pub fn effective_template(preset: LayoutPreset, custom_template: Option<&str>) -> &str {
    match preset {
        LayoutPreset::Custom => custom_template
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| preset.default_template()),
        other => other.default_template(),
    }
}

fn render_template_segments(
    template: &str,
    course: CoursePathInfo<'_>,
    category: Option<&str>,
    module_folder: Option<&str>,
) -> Vec<String> {
    let term_raw = if course.term_name.trim().is_empty() {
        "Undated"
    } else {
        course.term_name.trim()
    };
    let term_year = extract_term_year(term_raw);
    let course_code = if course.course_code.trim().is_empty() {
        "Course"
    } else {
        course.course_code.trim()
    };
    let course_name = if course.course_name.trim().is_empty() {
        course_code
    } else {
        course.course_name.trim()
    };

    let institution_raw = course
        .institution_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Canvas");
    let disambiguator = course
        .disambiguator
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let template_has_category = template.contains("{category}");
    let category_str = category.unwrap_or("").trim();
    let module_str = match module_folder {
        Some(m) if !m.trim().is_empty() => m.trim(),
        _ => {
            if !template_has_category && !category_str.is_empty() {
                category_str
            } else {
                "General"
            }
        }
    };

    let mut segments = Vec::new();
    let mut disambiguator_applied = false;
    for raw_seg in template.replace('\\', "/").split('/') {
        let raw_seg = raw_seg.trim();
        if raw_seg.is_empty() {
            continue;
        }

        // If a segment is purely `{category}` and category is empty (e.g. syllabus), skip it.
        if raw_seg == "{category}" && category_str.is_empty() {
            continue;
        }

        let is_course_seg = raw_seg.contains("{course_code}") || raw_seg.contains("{course_name}");

        // Handle multi-segment categories like "Posts/Announcements"
        let expanded = raw_seg
            .replace("{institution}", institution_raw)
            .replace("{term}", term_raw)
            .replace("{term_year}", &term_year)
            .replace("{course_code}", course_code)
            .replace("{course_name}", course_name)
            .replace("{category}", category_str)
            .replace("{module}", module_str);

        for piece in expanded.split('/') {
            let trimmed = piece.trim();
            if trimmed.is_empty() {
                continue;
            }
            // Collapse accidental dangling " - " when one side was empty
            let cleaned = trimmed
                .trim_matches(|c: char| c == '-' || c.is_whitespace())
                .trim();
            if cleaned.is_empty() {
                continue;
            }
            if is_course_seg && !disambiguator_applied {
                if let Some(suffix) = disambiguator {
                    disambiguator_applied = true;
                    segments.push(append_folder_disambiguator(cleaned, suffix));
                    continue;
                }
            }
            segments.push(sanitize_segment(cleaned));
        }
    }

    if !disambiguator_applied {
        if let Some(suffix) = disambiguator {
            if let Some(last) = segments.last_mut() {
                *last = append_folder_disambiguator(last, suffix);
            } else {
                segments.push(sanitize_segment(suffix));
            }
        }
    }

    segments
}

fn append_folder_disambiguator(folder: &str, suffix: &str) -> String {
    let clean_suffix: String = sanitize_segment(suffix)
        .chars()
        .take(32)
        .collect::<String>()
        .trim()
        .to_string();
    if clean_suffix.is_empty() {
        return sanitize_segment(folder);
    }
    let tag = format!(" ({clean_suffix})");
    let max_base = MAX_SEGMENT_CHARS.saturating_sub(tag.chars().count()).max(1);
    let base: String = sanitize_segment(folder)
        .chars()
        .take(max_base)
        .collect::<String>()
        .trim_end_matches(|c: char| c.is_whitespace() || c == '.')
        .to_string();
    let final_base = if base.is_empty() {
        "Course".to_string()
    } else {
        base
    };
    sanitize_segment(&format!("{final_base}{tag}"))
}

/// Computes deterministic per-course folder disambiguators whenever two distinct courses
/// (typically across different Canvas accounts) map to the same vault course-root directory.
///
/// When `preserve_existing_roots` is `true` (used during incremental sync), courses that already
/// have files on disk claim their existing root folder first so newly added colliding courses
/// from another account never steal an existing course's folder name.
pub fn compute_course_disambiguators(
    owners: &[CourseRootOwner],
    preset: LayoutPreset,
    custom_template: Option<&str>,
    preserve_existing_roots: bool,
) -> HashMap<i64, String> {
    let mut ordered: Vec<&CourseRootOwner> = owners.iter().collect();
    if preserve_existing_roots {
        ordered.sort_by_key(|o| (o.existing_root_hint.is_none(), o.course_id));
    } else {
        ordered.sort_by_key(|o| o.course_id);
    }

    let mut used_roots_lower: HashSet<String> = HashSet::new();
    let mut disambiguators: HashMap<i64, String> = HashMap::new();

    for owner in ordered {
        let base_info = CoursePathInfo {
            term_name: &owner.term_name,
            course_code: &owner.course_code,
            course_name: &owner.course_name,
            institution_name: Some(&owner.institution_name),
            disambiguator: None,
        };
        let base_root = course_root_path_for_info(preset, custom_template, base_info);
        let base_lower = base_root.to_ascii_lowercase();

        // If preserving existing roots and this course already has a non-base disambiguated root
        // on disk, honor its existing folder suffix so incremental sync stays in the same folder.
        if preserve_existing_roots {
            if let Some(ref hint) = owner.existing_root_hint {
                let norm_hint = normalize_rel_path(hint);
                let hint_lower = norm_hint.to_ascii_lowercase();
                if hint_lower != base_lower && !hint_lower.is_empty() {
                    if let Some(extracted) = extract_trailing_paren_suffix(&norm_hint) {
                        let candidate_root = course_root_path_for_info(
                            preset,
                            custom_template,
                            CoursePathInfo {
                                disambiguator: Some(&extracted),
                                ..base_info
                            },
                        );
                        let cand_lower = candidate_root.to_ascii_lowercase();
                        if !used_roots_lower.contains(&cand_lower) {
                            used_roots_lower.insert(cand_lower);
                            disambiguators.insert(owner.course_id, extracted);
                            continue;
                        }
                    }
                }
            }
        }

        if !used_roots_lower.contains(&base_lower) {
            used_roots_lower.insert(base_lower);
            continue;
        }

        let inst_tag = if owner.institution_name.trim().is_empty() {
            format!(
                "account-{}",
                &owner.institution_id.chars().take(6).collect::<String>()
            )
        } else {
            owner.institution_name.trim().to_string()
        };
        let short_cid = format!("{}", owner.course_id.unsigned_abs() % 100_000);

        let candidates = [inst_tag.clone(), format!("{inst_tag} - {short_cid}")];

        let mut resolved = None;
        for cand in &candidates {
            let cand_root = course_root_path_for_info(
                preset,
                custom_template,
                CoursePathInfo {
                    disambiguator: Some(cand),
                    ..base_info
                },
            );
            let cand_lower = cand_root.to_ascii_lowercase();
            if !used_roots_lower.contains(&cand_lower) {
                used_roots_lower.insert(cand_lower);
                resolved = Some(cand.clone());
                break;
            }
        }

        if let Some(chosen) = resolved {
            disambiguators.insert(owner.course_id, chosen);
        } else {
            let mut n = 2usize;
            loop {
                let cand = format!("{inst_tag} - {short_cid}-{n}");
                let cand_root = course_root_path_for_info(
                    preset,
                    custom_template,
                    CoursePathInfo {
                        disambiguator: Some(&cand),
                        ..base_info
                    },
                );
                let cand_lower = cand_root.to_ascii_lowercase();
                if !used_roots_lower.contains(&cand_lower) {
                    used_roots_lower.insert(cand_lower);
                    disambiguators.insert(owner.course_id, cand);
                    break;
                }
                n += 1;
            }
        }
    }

    disambiguators
}

fn extract_trailing_paren_suffix(path: &str) -> Option<String> {
    let last_seg = path.rsplit('/').next()?;
    let open = last_seg.rfind(" (")?;
    if !last_seg.ends_with(')') {
        return None;
    }
    let inner = last_seg[open + 2..last_seg.len() - 1].trim();
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_string())
    }
}

/// Computes the vault-relative root folder for a course using full `CoursePathInfo`
/// (including optional `{institution}` and cross-account collision `disambiguator`).
pub fn course_root_path_for_info(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
) -> String {
    let tpl = effective_template(preset, custom_template);
    let normalized_tpl = tpl.replace('\\', "/");
    let prefix_parts: Vec<&str> = normalized_tpl
        .split('/')
        .take_while(|seg| !seg.contains("{category}") && !seg.contains("{module}"))
        .collect();
    let prefix_tpl = if prefix_parts.is_empty() {
        "{course_code} - {course_name}".to_string()
    } else {
        prefix_parts.join("/")
    };

    render_template_segments(&prefix_tpl, course, None, None).join("/")
}

/// Computes the vault-relative path for a course syllabus (`<course_root>/Syllabus.md`).
pub fn syllabus_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
) -> String {
    let root = course_root_path_for_info(preset, custom_template, course);
    format!("{root}/Syllabus.md")
}

/// Computes the vault-relative path for a Canvas page `.md` file.
pub fn page_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    page_title: &str,
) -> String {
    let tpl = effective_template(preset, custom_template);
    let mod_folder = module.map(|m| format_module_folder(m.position, m.name));
    let category = if mod_folder.is_some() {
        "Modules"
    } else {
        "Pages"
    };

    let mut segs = render_template_segments(tpl, course, Some(category), mod_folder.as_deref());
    if !tpl.contains("{module}") && preset != LayoutPreset::TermCourseFlat {
        if let Some(ref mf) = mod_folder {
            segs.push(mf.clone());
        }
    }

    segs.push(sanitize_with_extension(page_title, "md"));
    segs.join("/")
}

/// Computes the vault-relative path for a Canvas file.
pub fn file_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    canvas_folder_path: Option<&str>,
    filename: &str,
) -> String {
    let tpl = effective_template(preset, custom_template);
    let mod_folder = module.map(|m| format_module_folder(m.position, m.name));
    let category = if mod_folder.is_some() {
        "Modules"
    } else {
        "Files"
    };

    let mut segs = render_template_segments(tpl, course, Some(category), mod_folder.as_deref());

    if !tpl.contains("{module}") && preset != LayoutPreset::TermCourseFlat {
        if let Some(ref mf) = mod_folder {
            segs.push(mf.clone());
        } else if let Some(folder) = canvas_folder_path {
            for sub in clean_canvas_folder_subpath(folder) {
                segs.push(sub);
            }
        }
    }

    segs.push(sanitize_segment(filename));
    segs.join("/")
}

/// Computes the vault-relative path for a deep-harvested external reading (PDF/doc or archived `.md`).
pub fn external_reading_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    filename: &str,
) -> String {
    let tpl = effective_template(preset, custom_template);
    let mod_folder = module.map(|m| format_module_folder(m.position, m.name));

    let category = match (&mod_folder, preset) {
        (Some(_), LayoutPreset::TermCourseCategory) => "Modules",
        _ => "Readings",
    };

    let mut segs = render_template_segments(tpl, course, Some(category), mod_folder.as_deref());

    match preset {
        LayoutPreset::TermCourseCategory => {
            if let Some(ref mf) = mod_folder {
                segs.push(mf.clone());
                segs.push("Readings".to_string());
            }
        }
        LayoutPreset::CourseModule => {
            if mod_folder.is_some() {
                segs.push("Readings".to_string());
            }
        }
        LayoutPreset::TermCourseFlat => {
            segs.push("Readings".to_string());
        }
        LayoutPreset::Custom => {
            if !tpl.contains("{category}") && mod_folder.is_some() {
                segs.push("Readings".to_string());
            }
        }
    }

    segs.push(sanitize_segment(filename));
    segs.join("/")
}

fn assignment_dir_segments(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: &str,
) -> Vec<String> {
    let tpl = effective_template(preset, custom_template);
    let mod_folder = module.map(|m| format_module_folder(m.position, m.name));
    let mut segs =
        render_template_segments(tpl, course, Some("Assignments"), mod_folder.as_deref());
    segs.push(sanitize_segment(assignment_name));
    segs
}

/// Computes the vault-relative path for an assignment prompt (`.../Assignment.md`).
pub fn assignment_prompt_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: &str,
) -> String {
    let mut segs =
        assignment_dir_segments(preset, custom_template, course, module, assignment_name);
    segs.push("Assignment.md".to_string());
    segs.join("/")
}

/// Computes the vault-relative path for a student submission attachment (`.../My Submission/<file>`).
pub fn submission_attachment_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: &str,
    filename: &str,
) -> String {
    let mut segs =
        assignment_dir_segments(preset, custom_template, course, module, assignment_name);
    segs.push("My Submission".to_string());
    segs.push(sanitize_segment(filename));
    segs.join("/")
}

/// Computes the vault-relative path for instructor/TA feedback (`.../My Submission/Feedback.md`).
pub fn submission_feedback_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: &str,
) -> String {
    let mut segs =
        assignment_dir_segments(preset, custom_template, course, module, assignment_name);
    segs.push("My Submission".to_string());
    segs.push("Feedback.md".to_string());
    segs.join("/")
}

/// Computes the vault-relative path for a Canvas submission comment attachment
/// (`.../Assignments/<name>/My Submission/Feedback Attachments/<file>`).
pub fn submission_comment_attachment_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: &str,
    filename: &str,
) -> String {
    let mut segs =
        assignment_dir_segments(preset, custom_template, course, module, assignment_name);
    segs.push("My Submission".to_string());
    segs.push("Feedback Attachments".to_string());
    segs.push(sanitize_segment(filename));
    segs.join("/")
}

/// Maps a platform slug (`"gradescope"`, `"github"`, `"ed_discussion"`, `"google_drive"`, etc.)
/// to a clean human-readable vault directory name.
pub fn platform_display_folder(platform: &str) -> String {
    match platform.trim().to_ascii_lowercase().as_str() {
        "gradescope" => "Gradescope".to_string(),
        "github" => "GitHub".to_string(),
        "ed_discussion" | "ed" | "edstem" => "Ed Discussion".to_string(),
        "piazza" => "Piazza".to_string(),
        "google_drive" | "drive" => "Google Drive".to_string(),
        "onedrive" => "OneDrive".to_string(),
        "hbsp" => "HBSP".to_string(),
        "manual_local" => "Local".to_string(),
        other if !other.is_empty() => sanitize_segment(platform.trim()),
        _ => "External".to_string(),
    }
}

/// Computes the vault-relative path for an external submission file:
/// - When linked to a Canvas assignment:
///   - `platform == "manual_local"`: `.../Assignments/<name>/My Submission/<file>`
///   - other platforms: `.../Assignments/<name>/My Submission/<Platform>/<file>`
/// - When standalone (`assignment_name` is `None`):
///   - `<course_root>/External/<Platform>/<standalone_folder>/<file>` (or `<course_root>/External/<Platform>/<file>`).
#[allow(clippy::too_many_arguments)]
pub fn external_submission_file_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: Option<&str>,
    standalone_folder: Option<&str>,
    platform: &str,
    filename: &str,
) -> String {
    let plat_lower = platform.trim().to_ascii_lowercase();
    if let Some(aname) = assignment_name.map(str::trim).filter(|s| !s.is_empty()) {
        let mut segs = assignment_dir_segments(preset, custom_template, course, module, aname);
        segs.push("My Submission".to_string());
        if plat_lower != "manual_local" && !plat_lower.is_empty() {
            segs.push(platform_display_folder(platform));
        }
        segs.push(sanitize_segment(filename));
        return segs.join("/");
    }

    let root = course_root_path_for_info(preset, custom_template, course);
    let mut segs = vec![
        root,
        "External".to_string(),
        platform_display_folder(platform),
    ];
    if let Some(folder) = standalone_folder.map(str::trim).filter(|s| !s.is_empty()) {
        segs.push(sanitize_segment(folder));
    }
    segs.push(sanitize_segment(filename));
    segs.join("/")
}

/// Computes the vault-relative path for an external platform feedback Markdown summary:
/// - Linked to Canvas assignment: `.../Assignments/<name>/My Submission/<Platform> Feedback.md`
/// - Standalone: `<course_root>/External/<Platform>/<standalone_folder>/<Platform> Feedback.md`
pub fn external_submission_feedback_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    assignment_name: Option<&str>,
    standalone_folder: Option<&str>,
    platform: &str,
) -> String {
    let plat_label = platform_display_folder(platform);
    let fb_name = sanitize_segment(&format!("{plat_label} Feedback.md"));
    if let Some(aname) = assignment_name.map(str::trim).filter(|s| !s.is_empty()) {
        let mut segs = assignment_dir_segments(preset, custom_template, course, module, aname);
        segs.push("My Submission".to_string());
        segs.push(fb_name);
        return segs.join("/");
    }

    let root = course_root_path_for_info(preset, custom_template, course);
    let mut segs = vec![root, "External".to_string(), plat_label];
    if let Some(folder) = standalone_folder.map(str::trim).filter(|s| !s.is_empty()) {
        segs.push(sanitize_segment(folder));
    }
    segs.push(fb_name);
    segs.join("/")
}

/// Formats the sanitized `<Code - Name>` course segment for standalone external folders.
fn standalone_course_folder_segment(code: Option<&str>, name: &str) -> String {
    let clean_code = code.map(str::trim).filter(|s| !s.is_empty());
    let clean_name = name.trim();
    let combined = match (clean_code, clean_name.is_empty()) {
        (Some(c), false) if !clean_name.eq_ignore_ascii_case(c) => format!("{c} - {clean_name}"),
        (Some(c), _) => c.to_string(),
        (None, false) => clean_name.to_string(),
        (None, true) => "Course".to_string(),
    };
    sanitize_segment(&combined)
}

/// Formats the sanitized `<Term>` segment for standalone external folders (defaults to `"Standalone"`).
fn standalone_term_segment(term: Option<&str>) -> String {
    let raw = term
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Standalone");
    sanitize_segment(raw)
}

/// Computes the vault-relative root folder for a standalone (unlinked) external course:
/// `External/<Platform>/<Term>/<Code - Name>`.
pub fn standalone_external_course_root_path(
    platform: &str,
    term: Option<&str>,
    code: Option<&str>,
    name: &str,
) -> String {
    let plat = platform_display_folder(platform);
    let term_seg = standalone_term_segment(term);
    let course_seg = standalone_course_folder_segment(code, name);
    format!("External/{plat}/{term_seg}/{course_seg}")
}

/// Computes the vault-relative path for a standalone (unlinked) external submission file:
/// `External/<Platform>/<Term>/<Code - Name>/<Assignment>/<filename>`.
pub fn standalone_external_submission_file_path(
    platform: &str,
    term: Option<&str>,
    code: Option<&str>,
    name: &str,
    assignment_title: &str,
    filename: &str,
) -> String {
    let root = standalone_external_course_root_path(platform, term, code, name);
    let assign_raw = assignment_title.trim();
    let assign_seg = if assign_raw.is_empty() {
        "Submission".to_string()
    } else {
        sanitize_segment(assign_raw)
    };
    let file_seg = sanitize_segment(filename);
    format!("{root}/{assign_seg}/{file_seg}")
}

/// Computes the vault-relative path for a standalone (unlinked) external submission feedback Markdown:
/// `External/<Platform>/<Term>/<Code - Name>/<Assignment>/<Platform> Feedback.md`.
pub fn standalone_external_submission_feedback_path(
    platform: &str,
    term: Option<&str>,
    code: Option<&str>,
    name: &str,
    assignment_title: &str,
) -> String {
    let plat_label = platform_display_folder(platform);
    let fb_name = sanitize_segment(&format!("{plat_label} Feedback.md"));
    standalone_external_submission_file_path(platform, term, code, name, assignment_title, &fb_name)
}

/// Computes the vault-relative path for a standalone (unlinked) external resource file:
/// `External/<Platform>/<Term>/<Code - Name>/<subpath...>/<filename>`.
pub fn standalone_external_resource_path(
    platform: &str,
    term: Option<&str>,
    code: Option<&str>,
    name: &str,
    subpath: Option<&str>,
    filename: &str,
) -> String {
    let root = standalone_external_course_root_path(platform, term, code, name);
    let mut segs = vec![root];
    if let Some(sub) = subpath {
        for piece in sub.replace('\\', "/").split('/') {
            let trimmed = piece.trim();
            if !trimmed.is_empty() && trimmed != "." && trimmed != ".." {
                segs.push(sanitize_segment(trimmed));
            }
        }
    }
    segs.push(sanitize_segment(filename));
    segs.join("/")
}

/// Computes the vault-relative path for a course-level external resource file
/// (`<course_root>/External/<Platform>/<subpath...>/<file>`).
pub fn external_resource_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    platform: &str,
    subpath: Option<&str>,
    filename: &str,
) -> String {
    let root = course_root_path_for_info(preset, custom_template, course);
    let mut segs = vec![
        root,
        "External".to_string(),
        platform_display_folder(platform),
    ];
    if let Some(sub) = subpath {
        for piece in sub.replace('\\', "/").split('/') {
            let trimmed = piece.trim();
            if !trimmed.is_empty() && trimmed != "." && trimmed != ".." {
                segs.push(sanitize_segment(trimmed));
            }
        }
    }
    segs.push(sanitize_segment(filename));
    segs.join("/")
}

/// Computes the vault-relative path for a course announcement `.md` file.
pub fn announcement_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    posted_at: Option<&str>,
    title: &str,
) -> String {
    let tpl = effective_template(preset, custom_template);
    let mut segs = render_template_segments(tpl, course, Some("Posts/Announcements"), None);
    let base_name = if let Some(date) = extract_iso_date(posted_at) {
        format!("{date} - {title}")
    } else {
        title.to_string()
    };
    segs.push(sanitize_with_extension(&base_name, "md"));
    segs.join("/")
}

/// Computes the vault-relative path for a course discussion `.md` file.
pub fn discussion_path(
    preset: LayoutPreset,
    custom_template: Option<&str>,
    course: CoursePathInfo<'_>,
    module: Option<ModulePathInfo<'_>>,
    title: &str,
) -> String {
    let tpl = effective_template(preset, custom_template);
    let mod_folder = module.map(|m| format_module_folder(m.position, m.name));
    let mut segs = render_template_segments(
        tpl,
        course,
        Some("Posts/Discussions"),
        mod_folder.as_deref(),
    );
    segs.push(sanitize_with_extension(title, "md"));
    segs.join("/")
}

// ============================================================================
// Internal `.locker/snapshots/` & `.locker/blobs/` Path Helpers
// ============================================================================

pub fn page_snapshot_path(course_id: i64, page_slug: &str) -> String {
    format!(
        ".locker/snapshots/pages/{course_id}/{}.html",
        sanitize_segment(page_slug)
    )
}

pub fn syllabus_snapshot_path(course_id: i64) -> String {
    format!(".locker/snapshots/pages/{course_id}/syllabus.html")
}

pub fn assignment_snapshot_path(course_id: i64, assignment_id: i64) -> String {
    format!(".locker/snapshots/assignments/{course_id}/{assignment_id}.html")
}

pub fn post_snapshot_path(course_id: i64, post_id: i64) -> String {
    format!(".locker/snapshots/posts/{course_id}/{post_id}.html")
}

pub fn article_snapshot_path(resource_id: &str) -> String {
    format!(
        ".locker/snapshots/articles/{}.html",
        sanitize_segment(resource_id)
    )
}

// ============================================================================
// Live UI Layout Tree Preview
// ============================================================================

/// Computes the current academic term label (e.g. `"2026 Fall"`) and a matching sample
/// announcement ISO timestamp (e.g. `"2026-09-02T14:00:00Z"`) dynamically from `Utc::now()`.
fn current_academic_term_and_sample_date() -> (String, String) {
    let now = Utc::now();
    let year = now.year();
    match now.month() {
        1..=4 => (format!("{year} Spring"), format!("{year}-01-20T14:00:00Z")),
        5..=7 => (format!("{year} Summer"), format!("{year}-06-02T14:00:00Z")),
        _ => (format!("{year} Fall"), format!("{year}-09-02T14:00:00Z")),
    }
}

/// Generates a realistic sample directory tree for the Settings / Onboarding live preview.
/// Validates custom templates before rendering so invalid tokens or traversal paths are rejected.
pub fn preview_layout(
    preset: LayoutPreset,
    custom_template: Option<&str>,
) -> LockerResult<Vec<LayoutPreviewNode>> {
    validate_layout_template(preset, custom_template)?;

    let (term_name, sample_announcement_date) = current_academic_term_and_sample_date();
    let cs101 = CoursePathInfo {
        term_name: &term_name,
        course_code: "CS 101",
        course_name: "Intro to Systems",
        institution_name: Some("Pacific Tech"),
        disambiguator: None,
    };
    let mod1 = Some(ModulePathInfo {
        position: 1,
        name: "Memory & Pointers",
    });

    let sample_paths = vec![
        syllabus_path(preset, custom_template, cs101),
        page_path(preset, custom_template, cs101, mod1, "Week 1 Overview"),
        file_path(
            preset,
            custom_template,
            cs101,
            mod1,
            None,
            "Lecture 01 Slides.pdf",
        ),
        external_reading_path(
            preset,
            custom_template,
            cs101,
            mod1,
            "what-every-programmer-should-know-about-memory.pdf",
        ),
        external_reading_path(
            preset,
            custom_template,
            cs101,
            mod1,
            "pointers-explained.md",
        ),
        file_path(
            preset,
            custom_template,
            cs101,
            None,
            None,
            "Reference Sheet.pdf",
        ),
        assignment_prompt_path(
            preset,
            custom_template,
            cs101,
            None,
            "HW 01 - Custom Allocator",
        ),
        submission_attachment_path(
            preset,
            custom_template,
            cs101,
            None,
            "HW 01 - Custom Allocator",
            "allocator.c",
        ),
        submission_attachment_path(
            preset,
            custom_template,
            cs101,
            None,
            "HW 01 - Custom Allocator",
            "writeup.pdf",
        ),
        submission_feedback_path(
            preset,
            custom_template,
            cs101,
            None,
            "HW 01 - Custom Allocator",
        ),
        announcement_path(
            preset,
            custom_template,
            cs101,
            Some(&sample_announcement_date),
            "Welcome to CS 101",
        ),
        discussion_path(preset, custom_template, cs101, None, "Final Project Ideas"),
    ];

    Ok(build_preview_tree(&sample_paths))
}

#[derive(Default)]
struct TrieNode {
    is_dir: bool,
    relative_path: String,
    children: BTreeMap<String, TrieNode>,
}

fn build_preview_tree(paths: &[String]) -> Vec<LayoutPreviewNode> {
    let mut root = TrieNode {
        is_dir: true,
        relative_path: String::new(),
        children: BTreeMap::new(),
    };

    for path in paths {
        let norm = normalize_rel_path(path);
        let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
        let mut cursor = &mut root;
        let mut accum = String::new();
        for (idx, part) in parts.iter().enumerate() {
            if !accum.is_empty() {
                accum.push('/');
            }
            accum.push_str(part);
            let is_dir = idx + 1 < parts.len();
            cursor = cursor
                .children
                .entry((*part).to_string())
                .or_insert_with(|| TrieNode {
                    is_dir,
                    relative_path: accum.clone(),
                    children: BTreeMap::new(),
                });
            if is_dir {
                cursor.is_dir = true;
            }
        }
    }

    trie_to_nodes(&root)
}

fn trie_to_nodes(node: &TrieNode) -> Vec<LayoutPreviewNode> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for (name, child) in &node.children {
        let dto = LayoutPreviewNode {
            name: name.clone(),
            relative_path: child.relative_path.clone(),
            is_dir: child.is_dir,
            children: trie_to_nodes(child),
        };
        if dto.is_dir {
            dirs.push(dto);
        } else {
            files.push(dto);
        }
    }
    dirs.extend(files);
    dirs
}

fn sanitize_with_extension(name: &str, ext: &str) -> String {
    let dot_ext = format!(".{ext}");
    let stem_raw = if name.to_ascii_lowercase().ends_with(&dot_ext) {
        &name[..name.len() - dot_ext.len()]
    } else {
        name
    };
    let clean_stem = sanitize_segment(stem_raw);
    sanitize_segment(&format!("{clean_stem}{dot_ext}"))
}

fn extract_iso_date(ts: Option<&str>) -> Option<String> {
    let raw = ts?.trim();
    if raw.len() >= 10 {
        let prefix = &raw[..10];
        let bytes = prefix.as_bytes();
        if bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes[0..4].iter().all(u8::is_ascii_digit)
            && bytes[5..7].iter().all(u8::is_ascii_digit)
            && bytes[8..10].iter().all(u8::is_ascii_digit)
        {
            return Some(prefix.to_string());
        }
    }
    None
}

fn clean_canvas_folder_subpath(folder_path: &str) -> Vec<String> {
    let normalized = folder_path.replace('\\', "/");
    let mut segs: Vec<String> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .map(sanitize_segment)
        .collect();

    if let Some(first) = segs.first() {
        if first.eq_ignore_ascii_case("course files") {
            segs.remove(0);
        }
    }
    segs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_segment_strips_os_invalid_chars_and_handles_reserved_names() {
        assert_eq!(
            sanitize_segment("CS 101: Intro/Systems?*\"<>|\\"),
            "CS 101 Intro Systems"
        );
        assert_eq!(sanitize_segment("  trailing dots...  "), "trailing dots");
        assert_eq!(sanitize_segment("..."), "Untitled");
        assert_eq!(sanitize_segment("CON"), "_CON");
        assert_eq!(sanitize_segment("nul"), "_nul");
        assert_eq!(sanitize_segment("NUL.pdf"), "_NUL.pdf");
        assert_eq!(sanitize_segment("COM1.txt"), "_COM1.txt");
        assert_eq!(sanitize_segment("lpt9.docx"), "_lpt9.docx");
        assert_eq!(sanitize_segment("PRN"), "_PRN");
        assert_eq!(sanitize_segment("AUX.md"), "_AUX.md");
        // Non-reserved names starting with reserved prefix stay untouched
        assert_eq!(sanitize_segment("Console Notes.pdf"), "Console Notes.pdf");
    }

    #[test]
    fn sanitize_segment_truncates_over_100_chars_preserving_extension() {
        let long_name = format!("{}.pdf", "a".repeat(140));
        let sanitized = sanitize_segment(&long_name);
        assert_eq!(sanitized.chars().count(), 100);
        assert!(sanitized.ends_with(".pdf"));

        let long_no_ext = "b".repeat(130);
        let sanitized_no_ext = sanitize_segment(&long_no_ext);
        assert_eq!(sanitized_no_ext.chars().count(), 100);
    }

    #[test]
    fn deterministic_collision_resolver_preserves_extension_and_case_insensitivity() {
        let mut used = HashSet::new();
        let p1 = resolve_collision("2025 Fall/CS 101/Files/Slides.pdf", &mut used, "5001");
        let p2 = resolve_collision("2025 Fall/CS 101/Files/slides.pdf", &mut used, "5002");
        let p3 = resolve_collision("2025 Fall/CS 101/Files/Slides.pdf", &mut used, "5002");

        assert_eq!(p1, "2025 Fall/CS 101/Files/Slides.pdf");
        assert_eq!(p2, "2025 Fall/CS 101/Files/slides (5002).pdf");
        assert_eq!(p3, "2025 Fall/CS 101/Files/Slides (5002-2).pdf");

        // Long filename collision stays <= 100 chars
        let long_path = format!("dir/{}.pdf", "x".repeat(98));
        let _ = resolve_collision(&long_path, &mut used, "1");
        let collided = resolve_collision(&long_path, &mut used, "9001");
        let fname = collided.rsplit('/').next().unwrap();
        assert!(fname.chars().count() <= MAX_SEGMENT_CHARS);
        assert!(fname.ends_with(" (9001).pdf"));
    }

    #[test]
    fn all_four_presets_and_custom_templates_generate_expected_paths() {
        let cs101 = CoursePathInfo {
            term_name: "2025 Fall",
            course_code: "CS 101",
            course_name: "Intro to Systems",
            institution_name: Some("Pacific Tech"),
            disambiguator: None,
        };
        let mod1 = Some(ModulePathInfo {
            position: 1,
            name: "Memory & Pointers",
        });

        // 1. TermCourseCategory
        assert_eq!(
            syllabus_path(LayoutPreset::TermCourseCategory, None, cs101),
            "2025 Fall/CS 101 - Intro to Systems/Syllabus.md"
        );
        assert_eq!(
            page_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs101,
                mod1,
                "Week 1 Overview"
            ),
            "2025 Fall/CS 101 - Intro to Systems/Modules/01 - Memory & Pointers/Week 1 Overview.md"
        );
        assert_eq!(
            external_reading_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs101,
                mod1,
                "attention.pdf"
            ),
            "2025 Fall/CS 101 - Intro to Systems/Modules/01 - Memory & Pointers/Readings/attention.pdf"
        );
        assert_eq!(
            submission_attachment_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs101,
                None,
                "HW 01 - Custom Allocator",
                "allocator.c"
            ),
            "2025 Fall/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/My Submission/allocator.c"
        );

        // 2. CourseModule
        assert_eq!(
            page_path(
                LayoutPreset::CourseModule,
                None,
                cs101,
                mod1,
                "Week 1 Overview"
            ),
            "CS 101 - Intro to Systems/01 - Memory & Pointers/Week 1 Overview.md"
        );
        assert_eq!(
            assignment_prompt_path(
                LayoutPreset::CourseModule,
                None,
                cs101,
                None,
                "HW 01 - Custom Allocator"
            ),
            "CS 101 - Intro to Systems/Assignments/HW 01 - Custom Allocator/Assignment.md"
        );

        // 3. TermCourseFlat
        assert_eq!(
            file_path(
                LayoutPreset::TermCourseFlat,
                None,
                cs101,
                mod1,
                None,
                "Lecture 01.pdf"
            ),
            "2025 Fall/CS 101 - Intro to Systems/Lecture 01.pdf"
        );

        // 4. Custom template with {term_year}, {course_code}, {module}, {category}
        let custom = "{term_year}/{course_code}/{module}/{category}";
        assert_eq!(
            page_path(
                LayoutPreset::Custom,
                Some(custom),
                cs101,
                mod1,
                "Week 1 Overview"
            ),
            "2025/CS 101/01 - Memory & Pointers/Modules/Week 1 Overview.md"
        );
        assert_eq!(
            file_path(
                LayoutPreset::Custom,
                Some(custom),
                cs101,
                None,
                None,
                "Ref.pdf"
            ),
            "2025/CS 101/General/Files/Ref.pdf"
        );

        // Preview layout produces non-empty trees for every preset
        for preset in [
            LayoutPreset::TermCourseCategory,
            LayoutPreset::CourseModule,
            LayoutPreset::TermCourseFlat,
            LayoutPreset::Custom,
        ] {
            let tree = preview_layout(preset, Some("{term_year}/{course_code}/{category}"))
                .expect("valid layout preview");
            assert!(
                !tree.is_empty(),
                "preview tree should not be empty for {preset:?}"
            );
        }
    }

    #[test]
    fn frontmatter_builder_escapes_yaml_cleanly() {
        let fm = build_frontmatter(&Frontmatter {
            locker_type: "canvas_page".into(),
            canvas_id: Some("12345".into()),
            course: "CS 101 - \"Systems\"".into(),
            term: "2025 Fall".into(),
            source_url: Some("https://canvas.university.edu/courses/101/pages/week-4".into()),
            synced_at: "2026-11-28T23:00:00Z".into(),
            ..Default::default()
        });
        assert!(fm.starts_with("---\nlocker_type: canvas_page\n"));
        assert!(fm.contains("course: \"CS 101 - \\\"Systems\\\"\""));
        assert!(fm.ends_with("---\n"));
    }

    #[test]
    fn institution_template_token_and_cross_account_disambiguation_prevent_collisions() {
        let owners = vec![
            CourseRootOwner {
                course_id: 101,
                institution_id: "inst_a".into(),
                institution_name: "Pacific Tech".into(),
                term_name: "2025 Fall".into(),
                course_code: "CS 101".into(),
                course_name: "Intro to Systems".into(),
                existing_root_hint: Some("2025 Fall/CS 101 - Intro to Systems".into()),
            },
            CourseRootOwner {
                course_id: 2_000_000_000_000_101,
                institution_id: "inst_b".into(),
                institution_name: "State Extension".into(),
                term_name: "2025 Fall".into(),
                course_code: "CS 101".into(),
                course_name: "Intro to Systems".into(),
                existing_root_hint: None,
            },
        ];

        let disamb =
            compute_course_disambiguators(&owners, LayoutPreset::TermCourseCategory, None, true);
        assert!(
            !disamb.contains_key(&101),
            "existing course should keep its unsuffixed root folder"
        );
        assert_eq!(
            disamb.get(&2_000_000_000_000_101).map(String::as_str),
            Some("State Extension")
        );

        let root_a = course_root_path_for_info(
            LayoutPreset::TermCourseCategory,
            None,
            CoursePathInfo {
                term_name: "2025 Fall",
                course_code: "CS 101",
                course_name: "Intro to Systems",
                institution_name: Some("Pacific Tech"),
                disambiguator: disamb.get(&101).map(String::as_str),
            },
        );
        let root_b = course_root_path_for_info(
            LayoutPreset::TermCourseCategory,
            None,
            CoursePathInfo {
                term_name: "2025 Fall",
                course_code: "CS 101",
                course_name: "Intro to Systems",
                institution_name: Some("State Extension"),
                disambiguator: disamb.get(&2_000_000_000_000_101).map(String::as_str),
            },
        );
        assert_eq!(root_a, "2025 Fall/CS 101 - Intro to Systems");
        assert_eq!(
            root_b,
            "2025 Fall/CS 101 - Intro to Systems (State Extension)"
        );

        // Subsequent incremental sync honors existing disambiguated folder hint!
        let owners_after_sync = vec![
            owners[0].clone(),
            CourseRootOwner {
                existing_root_hint: Some(root_b.clone()),
                ..owners[1].clone()
            },
        ];
        let disamb_again = compute_course_disambiguators(
            &owners_after_sync,
            LayoutPreset::TermCourseCategory,
            None,
            true,
        );
        assert_eq!(
            disamb_again.get(&2_000_000_000_000_101).map(String::as_str),
            Some("State Extension")
        );

        // Custom `{institution}` token separates accounts natively without needing suffix!
        let custom_tpl = "{institution}/{term}/{course_code} - {course_name}/{category}";
        let custom_disamb =
            compute_course_disambiguators(&owners, LayoutPreset::Custom, Some(custom_tpl), false);
        assert!(custom_disamb.is_empty());
        assert_eq!(
            syllabus_path(
                LayoutPreset::Custom,
                Some(custom_tpl),
                CoursePathInfo {
                    term_name: "2025 Fall",
                    course_code: "CS 101",
                    course_name: "Intro to Systems",
                    institution_name: Some("State Extension"),
                    disambiguator: None,
                },
            ),
            "State Extension/2025 Fall/CS 101 - Intro to Systems/Syllabus.md"
        );
    }

    #[test]
    fn external_platform_path_helpers_generate_clean_cross_platform_paths() {
        let cs4510 = CoursePathInfo::basic("Fall 2019", "CS-4510-A", "Automata & Complexity");

        assert_eq!(
            external_submission_file_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs4510,
                None,
                Some("HW 1"),
                None,
                "gradescope",
                "Graded Copy.pdf",
            ),
            "Fall 2019/CS-4510-A - Automata & Complexity/Assignments/HW 1/My Submission/Gradescope/Graded Copy.pdf"
        );
        assert_eq!(
            external_submission_file_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs4510,
                None,
                Some("HW 1"),
                None,
                "manual_local",
                "my_scan.pdf",
            ),
            "Fall 2019/CS-4510-A - Automata & Complexity/Assignments/HW 1/My Submission/my_scan.pdf"
        );
        assert_eq!(
            external_submission_file_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs4510,
                None,
                None,
                Some("Midterm Exam 1"),
                "gradescope",
                "Original.pdf",
            ),
            "Fall 2019/CS-4510-A - Automata & Complexity/External/Gradescope/Midterm Exam 1/Original.pdf"
        );
        assert_eq!(
            external_submission_feedback_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs4510,
                None,
                Some("HW 1"),
                None,
                "gradescope",
            ),
            "Fall 2019/CS-4510-A - Automata & Complexity/Assignments/HW 1/My Submission/Gradescope Feedback.md"
        );
        assert_eq!(
            external_resource_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs4510,
                "gradescope",
                Some("hw1/src"),
                "main.rs",
            ),
            "Fall 2019/CS-4510-A - Automata & Complexity/External/Gradescope/hw1/src/main.rs"
        );
        assert_eq!(
            submission_comment_attachment_path(
                LayoutPreset::TermCourseCategory,
                None,
                cs4510,
                None,
                "HW 1",
                "TA_rubric.pdf",
            ),
            "Fall 2019/CS-4510-A - Automata & Complexity/Assignments/HW 1/My Submission/Feedback Attachments/TA_rubric.pdf"
        );
    }

    #[test]
    fn standalone_external_path_helpers_sanitize_and_default_cleanly() {
        assert_eq!(
            standalone_external_submission_file_path(
                "gradescope",
                Some("Fall 2025"),
                Some("CS 4510"),
                "Automata and Complexity",
                "HW 1: DFA/NFA?",
                "Graded Copy.pdf",
            ),
            "External/Gradescope/Fall 2025/CS 4510 - Automata and Complexity/HW 1 DFA NFA/Graded Copy.pdf"
        );
        assert_eq!(
            standalone_external_submission_feedback_path(
                "gradescope",
                Some("Fall 2025"),
                Some("CS 4510"),
                "Automata and Complexity",
                "HW 1",
            ),
            "External/Gradescope/Fall 2025/CS 4510 - Automata and Complexity/HW 1/Gradescope Feedback.md"
        );
        assert_eq!(
            standalone_external_submission_file_path(
                "gradescope",
                None,
                None,
                "CS 4510",
                "HW 1",
                "CON.pdf",
            ),
            "External/Gradescope/Standalone/CS 4510/HW 1/_CON.pdf"
        );
        assert_eq!(
            standalone_external_resource_path(
                "gradescope",
                None,
                Some("cs6250"),
                "Computer Networks",
                Some("hw1/src"),
                "main.rs",
            ),
            "External/Gradescope/Standalone/cs6250 - Computer Networks/hw1/src/main.rs"
        );
    }

    #[test]
    fn preview_layout_uses_current_academic_term_and_year_not_hardcoded_2025() {
        let current_year = Utc::now().year().to_string();
        let tree = preview_layout(LayoutPreset::TermCourseCategory, None)
            .expect("default preview should succeed");
        assert_eq!(tree.len(), 1);
        assert!(
            tree[0].name.starts_with(&current_year),
            "expected preview root term to start with current year `{current_year}`, got `{}`",
            tree[0].name
        );

        fn collect_all_paths(nodes: &[LayoutPreviewNode], out: &mut Vec<String>) {
            for n in nodes {
                out.push(n.relative_path.clone());
                collect_all_paths(&n.children, out);
            }
        }
        let mut all_paths = Vec::new();
        collect_all_paths(&tree, &mut all_paths);
        assert!(
            all_paths
                .iter()
                .any(|p| p.contains(&format!("{current_year}-"))
                    && p.contains("Welcome to CS 101.md")),
            "expected sample announcement dated in `{current_year}`, got: {all_paths:?}"
        );
        assert!(
            !all_paths.iter().any(|p| p.contains("2025")),
            "preview must not hardcode stale 2025 dates: {all_paths:?}"
        );
    }

    #[test]
    fn custom_template_validation_rejects_traversal_roots_illegal_chars_and_unknown_tokens() {
        for valid in [
            "{term}/{course_code} - {course_name}/{category}",
            "{institution}/{term_year}/{course_code}/{module}",
            "Archive/{term_year}/{course_code}",
        ] {
            assert!(
                validate_custom_template(valid).is_ok(),
                "expected valid template `{valid}` to pass"
            );
            assert!(
                preview_layout(LayoutPreset::Custom, Some(valid)).is_ok(),
                "expected preview_layout to accept valid template `{valid}`"
            );
        }

        let invalid_cases = [
            "",
            "   ",
            "../../etc/{course_code}",
            "{term}/../{course_code}",
            "./{course_code}",
            "/etc/{course_code}",
            "\\server\\share\\{course_code}",
            "C:/Users/{course_code}",
            ".locker/{course_code}",
            "{course_code}/{unknown}",
            "{course_code}/unclosed{",
            "{course_code}/stray}",
            "{course_code}/{}",
            "bad:<>|?*/{course_code}",
        ];
        for bad in invalid_cases {
            let err = validate_custom_template(bad)
                .expect_err(&format!("expected invalid template `{bad}` to fail"));
            assert_eq!(
                err.code(),
                crate::error::LockerErrorCode::InvalidInput,
                "expected InvalidInput for `{bad}`, got {err:?}"
            );
        }

        let unknown_err = preview_layout(
            LayoutPreset::Custom,
            Some("{course_code}/{unknown_placeholder}"),
        )
        .expect_err("unknown token must fail preview_layout");
        let msg = unknown_err.to_string();
        assert!(
            msg.contains("{term}") && msg.contains("{course_code}") && msg.contains("{module}"),
            "expected error message to list valid tokens, got: {msg}"
        );
    }

    #[test]
    fn punctuation_ending_titles_never_leave_trailing_space_before_extension() {
        let cs101 = CoursePathInfo::basic("2026 Fall", "PHIL 204", "Epistemology & Logic");

        let disc = discussion_path(
            LayoutPreset::TermCourseCategory,
            None,
            cs101,
            None,
            "Is the Evil Demon Hypothesis Refutable?",
        );
        assert!(
            disc.ends_with("/Is the Evil Demon Hypothesis Refutable.md"),
            "expected zero trailing space before .md, got `{disc}`"
        );

        let page = page_path(
            LayoutPreset::TermCourseCategory,
            None,
            cs101,
            None,
            "What Is Memory Safety: A Primer?",
        );
        assert!(
            page.ends_with("/What Is Memory Safety A Primer.md"),
            "unexpected page path: `{page}`"
        );

        let ann = announcement_path(
            LayoutPreset::TermCourseCategory,
            None,
            cs101,
            Some("2026-09-02T14:00:00Z"),
            "Exam Q&A: Ready?",
        );
        assert!(
            ann.ends_with("/2026-09-02 - Exam Q&A Ready.md"),
            "unexpected announcement path: `{ann}`"
        );

        let punct_only = page_path(LayoutPreset::TermCourseCategory, None, cs101, None, "???");
        assert!(
            punct_only.ends_with("/Untitled.md"),
            "punctuation-only title should become Untitled.md, got `{punct_only}`"
        );

        assert_eq!(sanitize_segment("Draft Notes?.pdf"), "Draft Notes.pdf");
        assert_eq!(sanitize_segment("Notes... .pdf"), "Notes.pdf");
    }
}
