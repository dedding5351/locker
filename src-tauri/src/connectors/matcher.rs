use std::cmp::Ordering;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use url::Url;

/// Confidence level assigned when automatically linking a remote external course or assignment
/// to a local Canvas record. Matches `external_course_links.match_confidence` in SQLite v3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchConfidence {
    Exact,
    Fuzzy,
    UrlDiscovered,
    Manual,
    Unmatched,
}

impl MatchConfidence {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Fuzzy => "fuzzy",
            Self::UrlDiscovered => "url_discovered",
            Self::Manual => "manual",
            Self::Unmatched => "unmatched",
        }
    }
}

/// Canonical academic term season.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermSeason {
    Winter,
    Spring,
    Summer,
    Fall,
}

/// Normalized `(year, season)` academic term tuple.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedTerm {
    pub year: u16,
    pub season: TermSeason,
}

/// Normalized `(department, number)` course code tuple (e.g. `("cs", "4510")`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedCourseCode {
    pub department: String,
    pub number: String,
}

/// Minimal Canvas course metadata required for deterministic course auto-matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasCourseCandidate {
    pub id: i64,
    pub course_code: String,
    pub name: String,
    pub term_name: String,
    /// Optional external tool launch URLs discovered on this Canvas course
    /// (e.g. from `course_external_tools` or assignment LTI attributes).
    pub external_tool_urls: Vec<String>,
}

/// Minimal Canvas assignment metadata required for deterministic assignment auto-matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasAssignmentCandidate {
    pub id: i64,
    pub name: String,
    pub external_tool_url: Option<String>,
    pub external_assignment_id: Option<String>,
}

/// Structured canonical representation of an assignment title used by `match_assignment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedAssignmentTitle {
    pub canonical: String,
    pub tokens: Vec<String>,
    pub primary_key: Option<(String, Option<u32>)>,
    pub sub_key: Option<(String, u32)>,
    pub part_letter: Option<char>,
    pub numbers: Vec<u32>,
}

// ============================================================================
// Course Code Normalization
// ============================================================================

const NON_DEPARTMENT_WORDS: &[&str] = &[
    "fall", "autumn", "spring", "summer", "winter", "term", "semester", "quarter", "year", "yr",
    "sec", "section", "crn", "hw", "homework", "exam", "midterm", "final", "quiz", "lab", "week",
    "wk", "module", "mod", "lecture", "lec", "unit", "part", "problem", "set", "pset", "project",
    "session", "cohort", "group", "room",
];

const SHORT_TERM_PREFIXES: &[&str] = &[
    "fa", "fl", "fal", "au", "aut", "sp", "spr", "su", "sum", "sm", "wi", "win",
];

#[derive(Debug, Clone)]
enum RawPiece {
    Alpha(String),
    Digits(String),
    Sep(char),
}

fn split_code_pieces(raw: &str) -> Vec<RawPiece> {
    let mut pieces = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word: String = chars[start..i]
                .iter()
                .map(char::to_ascii_lowercase)
                .collect();
            pieces.push(RawPiece::Alpha(word));
        } else if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = chars[start..i].iter().collect();
            pieces.push(RawPiece::Digits(digits));
        } else {
            pieces.push(RawPiece::Sep(ch));
            i += 1;
        }
    }

    pieces
}

fn is_valid_department(word: &str, digits: &str) -> bool {
    let len = word.len();
    if !(2..=6).contains(&len) {
        return false;
    }
    if NON_DEPARTMENT_WORDS.contains(&word) {
        return false;
    }
    if SHORT_TERM_PREFIXES.contains(&word) && is_likely_year_token(digits) {
        return false;
    }
    true
}

fn is_likely_year_token(digits: &str) -> bool {
    if digits.len() == 2 {
        return true;
    }
    if digits.len() == 4 {
        if let Ok(year) = digits.parse::<u16>() {
            return (1980..=2099).contains(&year);
        }
    }
    false
}

fn is_course_code_connector(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '-' | '_' | ':' | '.')
}

fn extract_course_codes_and_masked_indices(
    pieces: &[RawPiece],
) -> (Vec<NormalizedCourseCode>, Vec<bool>) {
    let mut results: Vec<NormalizedCourseCode> = Vec::new();
    let mut masked = vec![false; pieces.len()];
    let mut i = 0;

    while i < pieces.len() {
        let RawPiece::Alpha(ref first_dept) = pieces[i] else {
            i += 1;
            continue;
        };

        // Support cross-listed prefixes like `CS/MATH 4510` or `CS / CX 4510`.
        let mut depts = vec![first_dept.clone()];
        let mut cursor = i + 1;

        loop {
            let mut look = cursor;
            while look < pieces.len() && matches!(pieces[look], RawPiece::Sep(' ' | '\t')) {
                look += 1;
            }
            if look < pieces.len() && matches!(pieces[look], RawPiece::Sep('/')) {
                look += 1;
                while look < pieces.len() && matches!(pieces[look], RawPiece::Sep(' ' | '\t')) {
                    look += 1;
                }
                if let Some(RawPiece::Alpha(next_dept)) = pieces.get(look) {
                    depts.push(next_dept.clone());
                    cursor = look + 1;
                    continue;
                }
            }
            break;
        }

        // Skip connector characters (` `, `-`, `_`, `:`, `.`) between department and digits.
        let mut sep_count = 0usize;
        let mut num_idx = cursor;
        while num_idx < pieces.len() {
            if let RawPiece::Sep(c) = pieces[num_idx] {
                if is_course_code_connector(c) {
                    sep_count += 1;
                    num_idx += 1;
                    continue;
                }
            }
            break;
        }

        if sep_count <= 2 {
            if let Some(RawPiece::Digits(digits)) = pieces.get(num_idx) {
                if (2..=5).contains(&digits.len()) {
                    // Check for a directly attached single-letter course suffix (e.g. `CS 61A`,
                    // `EE 16B`, `CS 106B`). For 4+ digit numbers (`CS4510A`), a trailing letter
                    // is usually a section code and is stripped.
                    let mut number = digits.clone();
                    let mut consumed_suffix = false;
                    let mut mask_end = num_idx + 1;
                    if digits.len() <= 3 {
                        if let Some(RawPiece::Alpha(suffix)) = pieces.get(num_idx + 1) {
                            if suffix.len() == 1 {
                                let followed_by_alnum = matches!(
                                    pieces.get(num_idx + 2),
                                    Some(RawPiece::Alpha(_) | RawPiece::Digits(_))
                                );
                                if !followed_by_alnum {
                                    number.push_str(suffix);
                                    consumed_suffix = true;
                                    mask_end = num_idx + 2;
                                }
                            }
                        }
                    } else if let Some(RawPiece::Alpha(suffix)) = pieces.get(num_idx + 1) {
                        // Also mask a directly attached trailing section letter on 4+ digit codes (`CS4510A`).
                        if suffix.len() == 1 {
                            mask_end = num_idx + 2;
                        }
                    }

                    let mut any_valid = false;
                    for dept in &depts {
                        if is_valid_department(dept, digits) {
                            let code = NormalizedCourseCode {
                                department: dept.clone(),
                                number: number.clone(),
                            };
                            if !results.contains(&code) {
                                results.push(code);
                            }
                            any_valid = true;
                        }
                    }

                    if any_valid {
                        // Also mask an immediately following section token (`-01`, `-S01`, `-F01`,
                        // `-W02`, `-O01`, `-A`, ` 01`) so section suffixes are never misparsed as
                        // Banner months or single-letter term codes.
                        let mut sec_idx = mask_end;
                        if let Some(RawPiece::Sep(c)) = pieces.get(sec_idx) {
                            if matches!(c, '-' | '_' | ' ' | '\t' | ':') {
                                let after_sep = sec_idx + 1;
                                match (pieces.get(after_sep), pieces.get(after_sep + 1)) {
                                    // Numeric section `-01`, `-02`, ` 01` (1..=3 digits, not a 4-digit year).
                                    (Some(RawPiece::Digits(sec_d)), _)
                                        if (1..=3).contains(&sec_d.len()) =>
                                    {
                                        sec_idx = after_sep + 1;
                                    }
                                    // Single-letter + 1..=3 digits section (`-S01`, `-F01`, `-W02`, `-O01`).
                                    (
                                        Some(RawPiece::Alpha(sec_a)),
                                        Some(RawPiece::Digits(sec_d)),
                                    ) if sec_a.len() == 1 && (1..=3).contains(&sec_d.len()) => {
                                        sec_idx = after_sep + 2;
                                    }
                                    // Bare single-letter section (`-A`, `-K`) not followed by alnum.
                                    (Some(RawPiece::Alpha(sec_a)), next_after)
                                        if sec_a.len() == 1
                                            && !matches!(
                                                next_after,
                                                Some(RawPiece::Alpha(_) | RawPiece::Digits(_))
                                            ) =>
                                    {
                                        sec_idx = after_sep + 1;
                                    }
                                    _ => {}
                                }
                            }
                        }

                        for flag in &mut masked[i..sec_idx] {
                            *flag = true;
                        }

                        i = num_idx + if consumed_suffix { 2 } else { 1 };
                        continue;
                    }
                }
            }
        }

        i += 1;
    }

    (results, masked)
}

/// Extracts all canonical `(department, number)` course codes from `raw` in appearance order,
/// handling formats like `"CS-4510-A"`, `"CS 4510"`, `"CS4510"`, `"CS-6250-O01, OCY"`,
/// `"MATH-3012-K"`, `"BUSN 43100 01"`, `"CS/MATH 4510"`, and `"CS 61A"`.
pub fn extract_course_codes(raw: &str) -> Vec<NormalizedCourseCode> {
    let pieces = split_code_pieces(raw);
    extract_course_codes_and_masked_indices(&pieces).0
}

/// Extracts the primary canonical `(department, number)` course code from `raw`.
pub fn normalize_course_code(raw: &str) -> Option<NormalizedCourseCode> {
    extract_course_codes(raw).into_iter().next()
}

// ============================================================================
// Term Normalization
// ============================================================================

fn parse_season_word(word: &str) -> Option<TermSeason> {
    match word {
        "fall" | "autumn" | "fal" | "aut" | "fa" | "fl" | "au" => Some(TermSeason::Fall),
        "spring" | "spr" | "sp" => Some(TermSeason::Spring),
        "summer" | "sum" | "su" | "sm" => Some(TermSeason::Summer),
        "winter" | "win" | "wi" => Some(TermSeason::Winter),
        _ => None,
    }
}

fn parse_single_letter_season(word: &str) -> Option<TermSeason> {
    match word {
        "f" => Some(TermSeason::Fall),
        "w" => Some(TermSeason::Winter),
        "s" => Some(TermSeason::Spring),
        _ => None,
    }
}

fn expand_two_digit_year(yy: u16) -> u16 {
    if yy <= 69 {
        2000 + yy
    } else {
        1900 + yy
    }
}

fn parse_year_digits(digits: &str, allow_two_digit: bool) -> Option<u16> {
    if digits.len() == 4 {
        let y = digits.parse::<u16>().ok()?;
        if (1980..=2099).contains(&y) {
            return Some(y);
        }
    } else if allow_two_digit && digits.len() == 2 {
        let yy = digits.parse::<u16>().ok()?;
        return Some(expand_two_digit_year(yy));
    }
    None
}

fn season_from_banner_month(month: u8) -> Option<TermSeason> {
    match month {
        1 => Some(TermSeason::Winter),
        2..=4 => Some(TermSeason::Spring),
        5..=7 => Some(TermSeason::Summer),
        8..=12 => Some(TermSeason::Fall),
        _ => None,
    }
}

/// Normalizes diverse academic term strings into `(year, season)`.
///
/// Supports:
/// - `"Fall 2019"`, `"2019 Fall"`, `"Autumn 2024"`, `"Fall Semester 2019"`
/// - Short codes: `"FA19"`, `"FA 19"`, `"FA2019"`, `"Fall '19"`, `"SP20"`, `"SU21"`, `"WI25"`, `"F19"`
/// - Banner / numeric month codes: `"2019.08"`, `"2019-08"`, `"201908"` -> `(2019, Fall)`
/// - Academic year spans: `"2024-2025 Fall"` -> `(2024, Fall)`, `"2024-2025 Spring"` -> `(2025, Spring)`
///
/// Recognized course-code + section tokens (e.g. `"CS 2050-01"`, `"ECE 2020-02"`, `"CS-4510-S01"`)
/// are masked out so they are never misparsed as Banner dates or single-letter term codes.
pub fn normalize_term(raw: &str) -> Option<NormalizedTerm> {
    normalize_term_inner(raw, true)
}

/// Extracts an embedded academic term from a free-form course code or course title when an
/// explicit term field is missing (e.g. `"Default Term"`). Uses stricter heuristics than
/// `normalize_term` (disables ambiguous single-letter `F`/`S`/`W` and hyphen/slash `YYYY-MM`
/// forms) so section codes like `"S01"`, `"F01"`, `"W02"`, or numeric suffixes are never
/// misclassified as terms.
fn extract_embedded_term(raw: &str) -> Option<NormalizedTerm> {
    normalize_term_inner(raw, false)
}

fn normalize_term_inner(raw: &str, allow_ambiguous_short_forms: bool) -> Option<NormalizedTerm> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let pieces = split_code_pieces(trimmed);
    let (_, masked) = extract_course_codes_and_masked_indices(&pieces);

    // 1. Check explicit season + year or year + season tokens (including compact forms like `FA19`,
    //    `Fall '19`, `Fall Semester 2019`, and `2024-2025 Spring`).
    let mut found_season: Option<(usize, TermSeason)> = None;
    let mut years: Vec<(usize, u16)> = Vec::new();

    for (idx, piece) in pieces.iter().enumerate() {
        if masked[idx] {
            continue;
        }
        match piece {
            RawPiece::Alpha(word) => {
                if let Some(season) = parse_season_word(word) {
                    // Check immediately attached compact year (`FA19`, `FA2019`, `Fall2019`).
                    if !masked.get(idx + 1).copied().unwrap_or(false) {
                        if let Some(RawPiece::Digits(d)) = pieces.get(idx + 1) {
                            if let Some(y) = parse_year_digits(d, true) {
                                return Some(NormalizedTerm { year: y, season });
                            }
                        }
                    }
                    // Check `Fall '19` / `FA '19` / `FA 19` / `Fall 2019`.
                    let mut next = idx + 1;
                    while next < pieces.len()
                        && !masked[next]
                        && matches!(
                            pieces[next],
                            RawPiece::Sep(' ' | '\t' | '-' | '_' | '\'' | '’')
                        )
                    {
                        next += 1;
                    }
                    if !masked.get(next).copied().unwrap_or(false) {
                        if let Some(RawPiece::Digits(d)) = pieces.get(next) {
                            // Guard against academic year span `Fall 2024-2025` before returning.
                            let span_second = check_academic_span_second_year(&pieces, next);
                            if let Some(first_y) = parse_year_digits(d, true) {
                                let resolved_y = match (span_second, season) {
                                    (Some(_), TermSeason::Fall) | (None, _) => first_y,
                                    (Some(second_y), _) => second_y,
                                };
                                return Some(NormalizedTerm {
                                    year: resolved_y,
                                    season,
                                });
                            }
                        }
                    }
                    if found_season.is_none() {
                        found_season = Some((idx, season));
                    }
                } else if allow_ambiguous_short_forms {
                    if let Some(season) = parse_single_letter_season(word) {
                        // Single-letter season (`F19`, `W25`, `S2020`) ONLY in dedicated term
                        // strings, when directly followed by a 2- or 4-digit year and NOT
                        // preceded by letters/digits.
                        let preceded_by_alnum = idx > 0
                            && matches!(pieces[idx - 1], RawPiece::Alpha(_) | RawPiece::Digits(_));
                        if !preceded_by_alnum && !masked.get(idx + 1).copied().unwrap_or(false) {
                            if let Some(RawPiece::Digits(d)) = pieces.get(idx + 1) {
                                let followed_by_alnum = matches!(
                                    pieces.get(idx + 2),
                                    Some(RawPiece::Alpha(_) | RawPiece::Digits(_))
                                );
                                if !followed_by_alnum {
                                    if let Some(y) = parse_year_digits(d, true) {
                                        return Some(NormalizedTerm { year: y, season });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            RawPiece::Digits(d) => {
                if let Some(y) = parse_year_digits(d, false) {
                    years.push((idx, y));
                }
            }
            RawPiece::Sep(_) => {}
        }
    }

    if let Some((season_idx, season)) = found_season {
        // Handle academic year span like `2024-2025 Fall` / `2024-25 Spring`.
        if years.len() >= 2 {
            let (first_idx, first_y) = years[0];
            if let Some(second_y) = check_academic_span_second_year(&pieces, first_idx) {
                let resolved_y = if season == TermSeason::Fall {
                    first_y
                } else {
                    second_y
                };
                return Some(NormalizedTerm {
                    year: resolved_y,
                    season,
                });
            }
        }
        if years.len() == 1 {
            let (first_idx, first_y) = years[0];
            if let Some(second_y) = check_academic_span_second_year(&pieces, first_idx) {
                let resolved_y = if season == TermSeason::Fall {
                    first_y
                } else {
                    second_y
                };
                return Some(NormalizedTerm {
                    year: resolved_y,
                    season,
                });
            }
            return Some(NormalizedTerm {
                year: first_y,
                season,
            });
        }
        if let Some((_, closest_y)) = years
            .into_iter()
            .min_by_key(|(y_idx, _)| y_idx.abs_diff(season_idx))
        {
            // Pick the year closest to the season word.
            return Some(NormalizedTerm {
                year: closest_y,
                season,
            });
        }
    }

    // 2. Numeric Banner / YYYY.MM / YYYY-MM / YYYYMM forms (e.g. `2019.08`, `201908`, `2020-02`).
    for (idx, piece) in pieces.iter().enumerate() {
        if masked[idx] {
            continue;
        }
        let RawPiece::Digits(d) = piece else {
            continue;
        };

        // 6-digit Banner code: `201908` -> (2019, Fall).
        if d.len() == 6 {
            if let (Some(y), Ok(m)) = (parse_year_digits(&d[..4], false), d[4..6].parse::<u8>()) {
                if let Some(season) = season_from_banner_month(m) {
                    return Some(NormalizedTerm { year: y, season });
                }
            }
        }

        // Separated `YYYY.MM` (or `YYYY-MM` / `YYYY/MM` in dedicated term strings): `2019.08` -> (2019, Fall).
        if d.len() == 4 {
            if let Some(y) = parse_year_digits(d, false) {
                if !masked.get(idx + 2).copied().unwrap_or(false) {
                    if let (Some(RawPiece::Sep(sep)), Some(RawPiece::Digits(m_str))) =
                        (pieces.get(idx + 1), pieces.get(idx + 2))
                    {
                        let sep_allowed = *sep == '.'
                            || (allow_ambiguous_short_forms && matches!(sep, '-' | '/'));
                        if sep_allowed && (1..=2).contains(&m_str.len()) {
                            if let Ok(m) = m_str.parse::<u8>() {
                                if let Some(season) = season_from_banner_month(m) {
                                    return Some(NormalizedTerm { year: y, season });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

fn check_academic_span_second_year(pieces: &[RawPiece], first_year_idx: usize) -> Option<u16> {
    let RawPiece::Digits(ref first_str) = pieces.get(first_year_idx)? else {
        return None;
    };
    let first_y = parse_year_digits(first_str, false)?;
    let RawPiece::Sep(sep) = pieces.get(first_year_idx + 1)? else {
        return None;
    };
    if !matches!(sep, '-' | '/') {
        return None;
    }
    let RawPiece::Digits(ref second_str) = pieces.get(first_year_idx + 2)? else {
        return None;
    };
    let second_y = parse_year_digits(second_str, true)?;
    if second_y == first_y.saturating_add(1) {
        Some(second_y)
    } else {
        None
    }
}

// ============================================================================
// Course Matching
// ============================================================================

const COURSE_NAME_STOPWORDS: &[&str] = &[
    "a",
    "an",
    "and",
    "at",
    "by",
    "for",
    "from",
    "in",
    "intro",
    "introduction",
    "lab",
    "lec",
    "lecture",
    "of",
    "on",
    "sec",
    "section",
    "the",
    "to",
    "with",
    "fall",
    "autumn",
    "spring",
    "summer",
    "winter",
    "term",
    "quarter",
    "semester",
];

fn tokenize_course_name(name: &str, exclude_codes: &[NormalizedCourseCode]) -> HashSet<String> {
    let mut excluded_terms: HashSet<String> = HashSet::new();
    for c in exclude_codes {
        excluded_terms.insert(c.department.clone());
        excluded_terms.insert(c.number.clone());
        excluded_terms.insert(format!("{}{}", c.department, c.number));
    }

    let mut tokens = HashSet::new();
    for raw_tok in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        let tok = raw_tok.to_ascii_lowercase();
        if tok.len() <= 1 {
            continue;
        }
        if COURSE_NAME_STOPWORDS.contains(&tok.as_str()) {
            continue;
        }
        if excluded_terms.contains(&tok) {
            continue;
        }
        if tok.len() == 4 && tok.parse::<u16>().is_ok_and(|y| (1980..=2099).contains(&y)) {
            continue;
        }
        tokens.insert(tok);
    }
    tokens
}

fn token_jaccard(a: &HashSet<String>, b: &HashSet<String>) -> (f64, usize) {
    if a.is_empty() || b.is_empty() {
        return (0.0, 0);
    }
    let intersection = a.intersection(b).count();
    if intersection == 0 {
        return (0.0, 0);
    }
    let union = a.union(b).count();
    (intersection as f64 / union as f64, intersection)
}

fn url_contains_path_segment_id(url_str: &str, segment_prefix: &str, id: &str) -> bool {
    let id_trimmed = id.trim();
    if id_trimmed.is_empty() {
        return false;
    }
    let needle = format!("{segment_prefix}{id_trimmed}");
    let lower_url = url_str.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();

    let mut start = 0;
    while let Some(pos) = lower_url[start..].find(&lower_needle) {
        let end = start + pos + lower_needle.len();
        let next_char = lower_url[end..].chars().next();
        if matches!(next_char, None | Some('/' | '?' | '#' | '&')) {
            return true;
        }
        start = end;
    }
    false
}

fn url_matches_external_course_id(url_str: &str, ext_id: &str) -> bool {
    let id_trimmed = ext_id.trim();
    if id_trimmed.is_empty() {
        return false;
    }
    let needle = format!("/courses/{id_trimmed}");
    let lower_url = url_str.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();

    let mut start = 0;
    while let Some(pos) = lower_url[start..].find(&lower_needle) {
        let end = start + pos + lower_needle.len();
        let rest = &lower_url[end..];
        // Ignore Canvas's own `/courses/{canvas_cid}/external_tools...` launcher paths so a
        // Canvas course ID can never falsely UrlDiscovered-match an external platform course ID.
        if rest.starts_with("/external_tools")
            && matches!(
                rest.as_bytes().get("/external_tools".len()),
                None | Some(b'/' | b'?' | b'#' | b'&')
            )
        {
            start = end;
            continue;
        }
        let next_char = rest.chars().next();
        if matches!(next_char, None | Some('/' | '?' | '#' | '&')) {
            return true;
        }
        start = end;
    }
    false
}

/// Deterministically matches a remote external course (e.g. Gradescope)
/// to the best candidate Canvas course.
///
/// Ranking:
/// 1. `Exact` when canonical course code AND normalized term match.
/// 2. `Fuzzy` when canonical course code matches (with missing or within-1-year term)
///    OR when course numbers do not conflict and token-Jaccard name similarity is high
///    alongside a matching (or missing) term.
pub fn match_course(
    remote_code: Option<&str>,
    remote_name: &str,
    remote_term: Option<&str>,
    canvas_courses: &[CanvasCourseCandidate],
) -> Option<(i64, MatchConfidence)> {
    match_course_with_external_id(None, remote_code, remote_name, remote_term, canvas_courses)
}

/// Variant of `match_course` that additionally checks Canvas `external_tool_urls` for a direct
/// remote course ID match (`MatchConfidence::UrlDiscovered`) before falling back to code/term/name
/// matching.
pub fn match_course_with_external_id(
    remote_external_course_id: Option<&str>,
    remote_code: Option<&str>,
    remote_name: &str,
    remote_term: Option<&str>,
    canvas_courses: &[CanvasCourseCandidate],
) -> Option<(i64, MatchConfidence)> {
    if canvas_courses.is_empty() {
        return None;
    }

    // 1. Direct URL-discovered course ID match (e.g. Gradescope LTI URL containing `/courses/{id}`).
    if let Some(ext_id) = remote_external_course_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut url_matches: Vec<i64> = canvas_courses
            .iter()
            .filter(|c| {
                c.external_tool_urls
                    .iter()
                    .any(|u| url_matches_external_course_id(u, ext_id))
            })
            .map(|c| c.id)
            .collect();
        url_matches.sort_unstable();
        if let Some(best_id) = url_matches.first().copied() {
            return Some((best_id, MatchConfidence::UrlDiscovered));
        }
    }

    let mut remote_codes = remote_code.map(extract_course_codes).unwrap_or_default();
    if remote_codes.is_empty() {
        remote_codes = extract_course_codes(remote_name);
    }

    let remote_norm_term = remote_term
        .and_then(normalize_term)
        .or_else(|| extract_embedded_term(remote_name))
        .or_else(|| remote_code.and_then(extract_embedded_term));

    let remote_name_tokens = tokenize_course_name(remote_name, &remote_codes);

    #[derive(Debug, Clone)]
    struct ScoredCourse {
        id: i64,
        confidence: MatchConfidence,
        tier: u8,
        jaccard_scaled: u32,
        shared_tokens: usize,
    }

    let mut best: Option<ScoredCourse> = None;

    for cand in canvas_courses {
        let mut cand_codes = extract_course_codes(&cand.course_code);
        if cand_codes.is_empty() {
            cand_codes = extract_course_codes(&cand.name);
        } else {
            // Also include any cross-listed codes mentioned in the Canvas course name.
            for extra in extract_course_codes(&cand.name) {
                if !cand_codes.contains(&extra) {
                    cand_codes.push(extra);
                }
            }
        }

        let cand_term = normalize_term(&cand.term_name)
            .or_else(|| extract_embedded_term(&cand.course_code))
            .or_else(|| extract_embedded_term(&cand.name));

        let code_matched = !remote_codes.is_empty()
            && remote_codes
                .iter()
                .any(|rc| cand_codes.iter().any(|cc| cc == rc));

        let number_conflict = !remote_codes.is_empty()
            && !cand_codes.is_empty()
            && !remote_codes
                .iter()
                .any(|rc| cand_codes.iter().any(|cc| cc.number == rc.number));

        let cand_name_tokens = tokenize_course_name(&cand.name, &cand_codes);
        let (jaccard, shared_tokens) = token_jaccard(&remote_name_tokens, &cand_name_tokens);
        let jaccard_scaled = (jaccard * 10_000.0).round() as u32;

        let candidate_score = if code_matched {
            match (remote_norm_term, cand_term) {
                (Some(rt), Some(ct)) if rt == ct => Some(ScoredCourse {
                    id: cand.id,
                    confidence: MatchConfidence::Exact,
                    tier: 60,
                    jaccard_scaled,
                    shared_tokens,
                }),
                (None, _) | (_, None) => Some(ScoredCourse {
                    id: cand.id,
                    confidence: MatchConfidence::Fuzzy,
                    tier: 45,
                    jaccard_scaled,
                    shared_tokens,
                }),
                (Some(rt), Some(ct)) if rt.year == ct.year => Some(ScoredCourse {
                    id: cand.id,
                    confidence: MatchConfidence::Fuzzy,
                    tier: 40,
                    jaccard_scaled,
                    shared_tokens,
                }),
                (Some(rt), Some(ct)) if rt.year.abs_diff(ct.year) <= 1 => Some(ScoredCourse {
                    id: cand.id,
                    confidence: MatchConfidence::Fuzzy,
                    tier: 35,
                    jaccard_scaled,
                    shared_tokens,
                }),
                // Explicitly different years (> 1 year apart): avoid false-linking across distant terms.
                (Some(_), Some(_)) => None,
            }
        } else if !number_conflict {
            let high_name_sim =
                (shared_tokens >= 2 && jaccard >= 0.50) || (shared_tokens == 1 && jaccard >= 0.65);
            match (remote_norm_term, cand_term) {
                (Some(rt), Some(ct)) if rt == ct && high_name_sim => Some(ScoredCourse {
                    id: cand.id,
                    confidence: MatchConfidence::Fuzzy,
                    tier: 30,
                    jaccard_scaled,
                    shared_tokens,
                }),
                (None, _) | (_, None) if shared_tokens >= 2 && jaccard >= 0.75 => {
                    Some(ScoredCourse {
                        id: cand.id,
                        confidence: MatchConfidence::Fuzzy,
                        tier: 20,
                        jaccard_scaled,
                        shared_tokens,
                    })
                }
                _ => None,
            }
        } else {
            None
        };

        if let Some(scored) = candidate_score {
            let is_better = match &best {
                None => true,
                Some(curr) => {
                    scored
                        .tier
                        .cmp(&curr.tier)
                        .then_with(|| scored.jaccard_scaled.cmp(&curr.jaccard_scaled))
                        .then_with(|| scored.shared_tokens.cmp(&curr.shared_tokens))
                        .then_with(|| curr.id.cmp(&scored.id))
                        == Ordering::Greater
                }
            };
            if is_better {
                best = Some(scored);
            }
        }
    }

    best.map(|b| (b.id, b.confidence))
}

// ============================================================================
// Assignment Normalization & Matching
// ============================================================================

const PRIMARY_ASSESSMENT_CATEGORIES: &[&str] = &[
    "homework",
    "problem_set",
    "exam",
    "final_exam",
    "assignment",
    "programming_assignment",
    "project",
    "mp",
    "lab",
    "quiz",
    "worksheet",
    "discussion",
];

const SUB_KEY_CATEGORIES: &[&str] = &["problem", "part", "question", "section"];

const ASSIGNMENT_STOPWORDS: &[&str] = &[
    "a", "an", "and", "at", "by", "for", "from", "in", "of", "on", "the", "to", "with",
];

fn roman_numeral_to_u32(tok: &str) -> Option<u32> {
    match tok {
        "i" => Some(1),
        "ii" => Some(2),
        "iii" => Some(3),
        "iv" => Some(4),
        "v" => Some(5),
        "vi" => Some(6),
        "vii" => Some(7),
        "viii" => Some(8),
        "ix" => Some(9),
        "x" => Some(10),
        _ => None,
    }
}

fn split_assignment_raw_tokens(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word: String = chars[start..i]
                .iter()
                .map(char::to_ascii_lowercase)
                .collect();
            out.push(word);
        } else if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = chars[start..i].iter().collect();
            if let Ok(num) = digits.parse::<u32>() {
                out.push(num.to_string());
            } else {
                out.push(digits);
            }
        } else {
            i += 1;
        }
    }

    out
}

fn is_numeric_token(tok: &str) -> bool {
    !tok.is_empty() && tok.chars().all(|c| c.is_ascii_digit())
}

/// Normalizes an assignment title into canonical tokens, primary assessment key,
/// sub-item key, and extracted numbers.
///
/// Examples:
/// - `"HW 1"`, `"HW1"`, `"Homework 1"`, `"Homework 01"`, `"HW #1"` -> `"homework 1"`
/// - `"PS 2"`, `"PSet02"`, `"Problem Set 2"` -> `"problem_set 2"`
/// - `"Midterm 1"`, `"Midterm Exam 1"`, `"Exam 1"`, `"Exam I"` -> `"exam 1"`
/// - `"Final"`, `"Final Exam"`, `"Final Examination"` -> `"final_exam"`
/// - `"Final Project"` -> `"final project"` (kept distinct from `"final_exam"`)
pub fn normalize_assignment_title(raw: &str) -> NormalizedAssignmentTitle {
    let raw_tokens = split_assignment_raw_tokens(raw);
    let mut tokens: Vec<String> = Vec::with_capacity(raw_tokens.len());
    let mut i = 0;

    while i < raw_tokens.len() {
        let cur = raw_tokens[i].as_str();
        let next = raw_tokens.get(i + 1).map(String::as_str);
        let next2 = raw_tokens.get(i + 2).map(String::as_str);

        // Drop filler markers (`no`, `num`, `number`) directly preceding a number.
        if matches!(cur, "no" | "num" | "number") && next.is_some_and(is_numeric_token) {
            i += 1;
            continue;
        }

        // Multi-word canonical phrases.
        if cur == "problem" && matches!(next, Some("set" | "sets")) {
            tokens.push("problem_set".to_string());
            i += 2;
            continue;
        }
        if cur == "midterm" && matches!(next, Some("exam" | "examination" | "test")) {
            tokens.push("exam".to_string());
            i += 2;
            continue;
        }
        if cur == "take" && next == Some("home") && matches!(next2, Some("exam" | "examination")) {
            tokens.push("exam".to_string());
            i += 3;
            continue;
        }
        if cur == "final" && matches!(next, Some("exam" | "examination")) {
            tokens.push("final_exam".to_string());
            i += 2;
            continue;
        }
        if cur == "machine" && next == Some("problem") {
            tokens.push("mp".to_string());
            i += 2;
            continue;
        }
        if cur == "programming" && next == Some("assignment") {
            tokens.push("programming_assignment".to_string());
            i += 2;
            continue;
        }

        // Standalone `"final"` -> `"final_exam"`, unless modifying a non-exam noun like
        // `"Final Project"`, `"Final Paper"`, `"Final Report"`, `"Final Presentation"`.
        if cur == "final" {
            let modifies_non_exam = matches!(
                next,
                Some(
                    "project"
                        | "paper"
                        | "report"
                        | "presentation"
                        | "draft"
                        | "submission"
                        | "proposal"
                        | "code"
                        | "version"
                        | "deliverable"
                )
            );
            if modifies_non_exam {
                tokens.push("final".to_string());
            } else {
                tokens.push("final_exam".to_string());
            }
            i += 1;
            continue;
        }

        // Single-letter abbreviations at start of title immediately followed by a number (`A1`, `P2`, `Q3`).
        if tokens.is_empty() && next.is_some_and(is_numeric_token) {
            match cur {
                "a" => {
                    tokens.push("assignment".to_string());
                    i += 1;
                    continue;
                }
                "p" => {
                    tokens.push("project".to_string());
                    i += 1;
                    continue;
                }
                "q" => {
                    tokens.push("quiz".to_string());
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }

        // Single-word synonym normalization.
        let mapped = match cur {
            "hw" | "hmwk" | "hmk" | "homework" | "homeworks" => "homework",
            "ps" | "pset" | "psets" => "problem_set",
            "midterm" | "midterms" | "exam" | "exams" | "examination" | "test" => "exam",
            "asgn" | "assn" | "assign" | "assignment" | "assignments" => "assignment",
            "pa" => "programming_assignment",
            "proj" | "project" | "projects" => "project",
            "lab" | "labs" | "laboratory" => "lab",
            "quiz" | "quizzes" => "quiz",
            "ws" | "worksheet" | "worksheets" => "worksheet",
            "disc" | "discussion" => "discussion",
            "prob" | "problem" | "problems" => "problem",
            "pt" | "part" | "parts" => "part",
            "qst" | "question" | "questions" => "question",
            "sec" | "section" => "section",
            "ch" | "chap" | "chapter" => "chapter",
            other => other,
        };

        // Convert Roman numerals when directly following an assessment or sub-item keyword.
        if let Some(prev) = tokens.last() {
            if PRIMARY_ASSESSMENT_CATEGORIES.contains(&prev.as_str())
                || SUB_KEY_CATEGORIES.contains(&prev.as_str())
            {
                if let Some(num) = roman_numeral_to_u32(mapped) {
                    tokens.push(num.to_string());
                    i += 1;
                    continue;
                }
            }
        }

        tokens.push(mapped.to_string());
        i += 1;
    }

    // Extract numbers, primary assessment key, optional single-letter part suffix (e.g. `HW 1a`),
    // and sub-item key (e.g. `Problem 1`, `Part 2`).
    let numbers: Vec<u32> = tokens
        .iter()
        .filter_map(|t| t.parse::<u32>().ok())
        .collect();

    let mut primary_key: Option<(String, Option<u32>)> = None;
    let mut part_letter: Option<char> = None;
    let mut sub_key: Option<(String, u32)> = None;

    for idx in 0..tokens.len() {
        let tok = tokens[idx].as_str();
        if primary_key.is_none() && PRIMARY_ASSESSMENT_CATEGORIES.contains(&tok) {
            let num = tokens
                .get(idx + 1)
                .and_then(|next| next.parse::<u32>().ok());
            if num.is_some() {
                if let Some(after) = tokens.get(idx + 2) {
                    if after.len() == 1 && after.chars().all(|c| c.is_ascii_alphabetic()) {
                        part_letter = after.chars().next();
                    }
                }
            }
            primary_key = Some((tok.to_string(), num));
        } else if sub_key.is_none() && SUB_KEY_CATEGORIES.contains(&tok) {
            if let Some(num) = tokens
                .get(idx + 1)
                .and_then(|next| next.parse::<u32>().ok())
            {
                sub_key = Some((tok.to_string(), num));
            }
        }
    }

    let canonical = tokens.join(" ");

    NormalizedAssignmentTitle {
        canonical,
        tokens,
        primary_key,
        sub_key,
        part_letter,
        numbers,
    }
}

fn normalize_url_for_equality(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw.trim()).ok()?;
    let origin = parsed.origin().ascii_serialization().to_ascii_lowercase();
    let path = parsed.path().trim_end_matches('/').to_ascii_lowercase();
    Some(format!("{origin}{path}"))
}

fn extract_assignment_id_from_url(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let marker = "/assignments/";
    let idx = lower.find(marker)?;
    let rest = &raw[idx + marker.len()..];
    let id: String = rest
        .chars()
        .take_while(|c| !matches!(c, '/' | '?' | '#' | '&'))
        .collect();
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

fn assignment_meaningful_tokens(norm: &NormalizedAssignmentTitle) -> HashSet<String> {
    norm.tokens
        .iter()
        .filter(|t| !ASSIGNMENT_STOPWORDS.contains(&t.as_str()))
        .cloned()
        .collect()
}

/// Deterministically matches a remote external assignment title (e.g. Gradescope `"HW 1"`,
/// `"Exam 2 - Problem 1"`) to the best candidate Canvas assignment.
///
/// Ranking:
/// 1. Direct external assignment ID / `external_tool_url` match (`UrlDiscovered`) when provided
///    via `match_assignment_with_external_id`.
/// 2. Exact canonical normalized title match (`Exact`).
/// 3. Matching canonical primary key (`("exam", Some(2))` for `"Exam 2"` <-> `"Exam 2 - Problem 1"`)
///    without conflicting sub-keys or extra numbers (`Fuzzy`).
/// 4. Safe token-overlap match (`Fuzzy`) with strict numeric conflict guards so `HW 1` NEVER
///    matches `HW 10`.
pub fn match_assignment(
    remote_title: &str,
    canvas_assignments: &[CanvasAssignmentCandidate],
) -> Option<(i64, MatchConfidence)> {
    match_assignment_with_external_id(None, None, remote_title, canvas_assignments)
}

/// Variant of `match_assignment` that checks `remote_external_id` and `remote_url` against
/// each Canvas assignment's `external_assignment_id` / `external_tool_url` first.
pub fn match_assignment_with_external_id(
    remote_external_id: Option<&str>,
    remote_url: Option<&str>,
    remote_title: &str,
    canvas_assignments: &[CanvasAssignmentCandidate],
) -> Option<(i64, MatchConfidence)> {
    if canvas_assignments.is_empty() {
        return None;
    }

    // 1. Direct external assignment ID / external_tool_url match.
    let inferred_ext_id = remote_external_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| remote_url.and_then(extract_assignment_id_from_url));

    let norm_remote_url = remote_url.and_then(normalize_url_for_equality);

    let mut direct_matches: Vec<i64> = Vec::new();
    for cand in canvas_assignments {
        let id_match = inferred_ext_id.as_deref().is_some_and(|ext_id| {
            cand.external_assignment_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|cid| cid.eq_ignore_ascii_case(ext_id))
                || cand
                    .external_tool_url
                    .as_deref()
                    .is_some_and(|u| url_contains_path_segment_id(u, "/assignments/", ext_id))
        });

        let url_match = norm_remote_url.as_deref().is_some_and(|r_url| {
            cand.external_tool_url
                .as_deref()
                .and_then(normalize_url_for_equality)
                .is_some_and(|c_url| c_url == r_url)
        });

        if id_match || url_match {
            direct_matches.push(cand.id);
        }
    }
    direct_matches.sort_unstable();
    if let Some(best_id) = direct_matches.first().copied() {
        return Some((best_id, MatchConfidence::UrlDiscovered));
    }

    let remote_norm = normalize_assignment_title(remote_title);
    if remote_norm.canonical.is_empty() {
        return None;
    }
    let remote_tokens = assignment_meaningful_tokens(&remote_norm);

    #[derive(Debug, Clone)]
    struct ScoredAssignment {
        id: i64,
        confidence: MatchConfidence,
        tier: u8,
        jaccard_scaled: u32,
        shared_tokens: usize,
    }

    let mut best: Option<ScoredAssignment> = None;

    for cand in canvas_assignments {
        let cand_norm = normalize_assignment_title(&cand.name);
        if cand_norm.canonical.is_empty() {
            continue;
        }

        // 2. Exact normalized canonical title match.
        if remote_norm.canonical == cand_norm.canonical {
            let scored = ScoredAssignment {
                id: cand.id,
                confidence: MatchConfidence::Exact,
                tier: 100,
                jaccard_scaled: 10_000,
                shared_tokens: remote_tokens.len(),
            };
            let is_better = match &best {
                None => true,
                Some(curr) => {
                    scored
                        .tier
                        .cmp(&curr.tier)
                        .then_with(|| curr.id.cmp(&scored.id))
                        == Ordering::Greater
                }
            };
            if is_better {
                best = Some(scored);
            }
            continue;
        }

        let cand_tokens = assignment_meaningful_tokens(&cand_norm);
        let (jaccard, shared_tokens) = token_jaccard(&remote_tokens, &cand_tokens);
        let jaccard_scaled = (jaccard * 10_000.0).round() as u32;

        // 3. Structured primary-key comparison with strict numeric & sub-key conflict guards.
        match (&remote_norm.primary_key, &cand_norm.primary_key) {
            (Some((r_cat, r_num)), Some((c_cat, c_num))) => {
                // Different category (e.g. `HW 1` vs `Quiz 1`, `Final Exam` vs `Exam 1`) or
                // different primary number (`HW 1` vs `HW 10`, `Exam 1` vs `Exam 2`): NEVER match.
                if r_cat != c_cat || r_num != c_num {
                    continue;
                }

                // Conflicting single-letter part suffixes (`HW 1a` vs `HW 1b`): NEVER match.
                if let (Some(rl), Some(cl)) = (remote_norm.part_letter, cand_norm.part_letter) {
                    if rl != cl {
                        continue;
                    }
                }

                // Conflicting sub-keys (`Exam 2 - Problem 1` vs `Exam 2 - Problem 2`): NEVER match.
                if let (Some((rs_kind, rs_num)), Some((cs_kind, cs_num))) =
                    (&remote_norm.sub_key, &cand_norm.sub_key)
                {
                    if rs_kind == cs_kind && rs_num != cs_num {
                        continue;
                    }
                }

                // Conflicting secondary numbers (`HW 1.1` vs `HW 1.2`): NEVER match.
                if remote_norm.numbers.len() > 1
                    && cand_norm.numbers.len() > 1
                    && remote_norm.numbers[1..] != cand_norm.numbers[1..]
                {
                    continue;
                }

                // Same canonical primary key (`Exam 2` <-> `Exam 2 - Problem 1`, `HW 1` <-> `HW 1: Automata`).
                let scored = ScoredAssignment {
                    id: cand.id,
                    confidence: MatchConfidence::Fuzzy,
                    tier: 60,
                    jaccard_scaled,
                    shared_tokens,
                };
                let is_better = match &best {
                    None => true,
                    Some(curr) => {
                        scored
                            .tier
                            .cmp(&curr.tier)
                            .then_with(|| scored.jaccard_scaled.cmp(&curr.jaccard_scaled))
                            .then_with(|| scored.shared_tokens.cmp(&curr.shared_tokens))
                            .then_with(|| curr.id.cmp(&scored.id))
                            == Ordering::Greater
                    }
                };
                if is_better {
                    best = Some(scored);
                }
                continue;
            }
            (Some((_, Some(_))), None) | (None, Some((_, Some(_)))) => {
                // One side is a numbered standard assessment (`HW 1`) and the other isn't;
                // require exact matching numbers if the other side has numbers at all.
                if !remote_norm.numbers.is_empty()
                    && !cand_norm.numbers.is_empty()
                    && remote_norm.numbers != cand_norm.numbers
                {
                    continue;
                }
            }
            _ => {
                // Free-form titles: reject if both contain numbers and they disagree
                // (e.g. `Sprint 1 Demo` vs `Sprint 2 Demo`, `Week 1 Reflection` vs `Week 10 Reflection`).
                if !remote_norm.numbers.is_empty()
                    && !cand_norm.numbers.is_empty()
                    && remote_norm.numbers != cand_norm.numbers
                {
                    continue;
                }
            }
        }

        // 4. Safe token-overlap match for descriptive assignment titles.
        let passes_threshold =
            (shared_tokens >= 2 && jaccard >= 0.60) || (shared_tokens == 1 && jaccard >= 0.75);
        if passes_threshold {
            let scored = ScoredAssignment {
                id: cand.id,
                confidence: MatchConfidence::Fuzzy,
                tier: 30,
                jaccard_scaled,
                shared_tokens,
            };
            let is_better = match &best {
                None => true,
                Some(curr) => {
                    scored
                        .tier
                        .cmp(&curr.tier)
                        .then_with(|| scored.jaccard_scaled.cmp(&curr.jaccard_scaled))
                        .then_with(|| scored.shared_tokens.cmp(&curr.shared_tokens))
                        .then_with(|| curr.id.cmp(&scored.id))
                        == Ordering::Greater
                }
            };
            if is_better {
                best = Some(scored);
            }
        }
    }

    best.map(|b| (b.id, b.confidence))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn course(id: i64, code: &str, name: &str, term: &str) -> CanvasCourseCandidate {
        CanvasCourseCandidate {
            id,
            course_code: code.to_string(),
            name: name.to_string(),
            term_name: term.to_string(),
            external_tool_urls: Vec::new(),
        }
    }

    fn assignment(id: i64, name: &str) -> CanvasAssignmentCandidate {
        CanvasAssignmentCandidate {
            id,
            name: name.to_string(),
            external_tool_url: None,
            external_assignment_id: None,
        }
    }

    #[test]
    fn normalizes_multi_university_and_general_course_codes() {
        let cs4510 = Some(NormalizedCourseCode {
            department: "cs".to_string(),
            number: "4510".to_string(),
        });
        assert_eq!(normalize_course_code("CS-4510-A"), cs4510);
        assert_eq!(normalize_course_code("CS 4510"), cs4510);
        assert_eq!(normalize_course_code("CS4510"), cs4510);
        assert_eq!(normalize_course_code("CS4510A"), cs4510);
        assert_eq!(normalize_course_code("Fall 2019 CS 4510"), cs4510);
        assert_eq!(normalize_course_code("2019CS4510"), cs4510);

        assert_eq!(
            normalize_course_code("CS-6250-O01, OCY"),
            Some(NormalizedCourseCode {
                department: "cs".to_string(),
                number: "6250".to_string(),
            })
        );
        assert_eq!(
            normalize_course_code("MATH-3012-K"),
            Some(NormalizedCourseCode {
                department: "math".to_string(),
                number: "3012".to_string(),
            })
        );
        assert_eq!(
            normalize_course_code("BUSN 43100 01"),
            Some(NormalizedCourseCode {
                department: "busn".to_string(),
                number: "43100".to_string(),
            })
        );
        assert_eq!(
            normalize_course_code("CS 2050"),
            Some(NormalizedCourseCode {
                department: "cs".to_string(),
                number: "2050".to_string(),
            })
        );
        // 2-3 digit course numbers preserve directly attached letter suffixes (`CS 61A` != `CS 61B`).
        assert_ne!(
            normalize_course_code("CS 61A"),
            normalize_course_code("CS 61B")
        );
        // Cross-listed course extraction.
        let cross = extract_course_codes("CS/MATH 4510");
        assert_eq!(cross.len(), 2);
        assert_eq!(cross[0].department, "cs");
        assert_eq!(cross[1].department, "math");
        assert_eq!(cross[1].number, "4510");
    }

    #[test]
    fn normalizes_academic_terms_across_formats() {
        let fall_2019 = Some(NormalizedTerm {
            year: 2019,
            season: TermSeason::Fall,
        });
        assert_eq!(normalize_term("Fall 2019"), fall_2019);
        assert_eq!(normalize_term("2019 Fall"), fall_2019);
        assert_eq!(normalize_term("FA19"), fall_2019);
        assert_eq!(normalize_term("FA 19"), fall_2019);
        assert_eq!(normalize_term("Fall '19"), fall_2019);
        assert_eq!(normalize_term("F19"), fall_2019);
        assert_eq!(normalize_term("2019.08"), fall_2019);
        assert_eq!(normalize_term("201908"), fall_2019);
        assert_eq!(normalize_term("Fall Semester 2019"), fall_2019);

        let autumn_2024 = Some(NormalizedTerm {
            year: 2024,
            season: TermSeason::Fall,
        });
        assert_eq!(normalize_term("Autumn 2024"), autumn_2024);
        assert_eq!(normalize_term("2024 Autumn"), autumn_2024);
        assert_eq!(normalize_term("AU24"), autumn_2024);
        assert_eq!(normalize_term("2024-2025 Fall"), autumn_2024);

        assert_eq!(
            normalize_term("2024-2025 Spring"),
            Some(NormalizedTerm {
                year: 2025,
                season: TermSeason::Spring,
            })
        );
        assert_eq!(
            normalize_term("2020.02"),
            Some(NormalizedTerm {
                year: 2020,
                season: TermSeason::Spring,
            })
        );
        assert_eq!(
            normalize_term("SU21"),
            Some(NormalizedTerm {
                year: 2021,
                season: TermSeason::Summer,
            })
        );
        assert_eq!(
            normalize_term("Winter 2025"),
            Some(NormalizedTerm {
                year: 2025,
                season: TermSeason::Winter,
            })
        );
        assert_eq!(normalize_term("Default Term"), None);
        assert_eq!(normalize_term(""), None);
    }

    #[test]
    fn matches_multi_university_courses_accurately() {
        let canvas_courses = vec![
            course(101, "CS-4510-A", "Automata and Complexity", "2019.08"),
            course(102, "MATH-3012-K", "Applied Combinatorics", "Fall 2019"),
            course(103, "CS-6250-O01, OCY", "Computer Networks", "2020 Spring"),
            course(104, "BUSN 43100 01", "Financial Accounting", "Autumn 2024"),
            course(105, "CS-4510-B", "Automata and Complexity", "Spring 2020"),
            course(106, "CS-6515-O01", "Graduate Algorithms", "Fall 2019"),
        ];

        // Exact code + term matches across registrar formatting differences.
        assert_eq!(
            match_course(
                Some("CS 4510"),
                "Automata and Complexity",
                Some("Fall 2019"),
                &canvas_courses
            ),
            Some((101, MatchConfidence::Exact))
        );
        assert_eq!(
            match_course(
                Some("MATH 3012"),
                "Applied Combinatorics",
                Some("FA19"),
                &canvas_courses
            ),
            Some((102, MatchConfidence::Exact))
        );
        assert_eq!(
            match_course(
                Some("CS6250"),
                "Computer Networks",
                Some("SP20"),
                &canvas_courses
            ),
            Some((103, MatchConfidence::Exact))
        );
        assert_eq!(
            match_course(
                Some("BUSN 43100"),
                "Financial Accounting",
                Some("Fall 2024"),
                &canvas_courses
            ),
            Some((104, MatchConfidence::Exact))
        );

        // Term disambiguation: CS 4510 in Spring 2020 selects course 105, not 101!
        assert_eq!(
            match_course(
                Some("CS 4510"),
                "Automata and Complexity",
                Some("2020.02"),
                &canvas_courses
            ),
            Some((105, MatchConfidence::Exact))
        );

        // Fuzzy code match when remote term is omitted.
        assert_eq!(
            match_course(Some("MATH 3012"), "Combinatorics", None, &canvas_courses),
            Some((102, MatchConfidence::Fuzzy))
        );

        // Fuzzy name + term match when remote code is missing.
        assert_eq!(
            match_course(
                None,
                "Applied Combinatorics",
                Some("2019 Fall"),
                &canvas_courses
            ),
            Some((102, MatchConfidence::Fuzzy))
        );

        // Never false-match different course numbers even with overlapping titles & same term.
        assert_eq!(
            match_course(
                Some("CS 3510"),
                "Graduate Algorithms",
                Some("Fall 2019"),
                &canvas_courses
            ),
            None
        );

        // Never false-match identical course code across distant years (> 1 year apart).
        assert_eq!(
            match_course(
                Some("MATH 3012"),
                "Applied Combinatorics",
                Some("Fall 2025"),
                &canvas_courses
            ),
            None
        );
    }

    #[test]
    fn course_matching_prefers_url_discovered_id() {
        let mut c1 = course(101, "CS-4510-A", "Automata and Complexity", "Fall 2019");
        c1.external_tool_urls
            .push("https://www.gradescope.com/courses/555123".to_string());
        let c2 = course(102, "CS-4510-B", "Automata and Complexity", "Fall 2019");

        assert_eq!(
            match_course_with_external_id(
                Some("555123"),
                Some("CS 4510"),
                "Automata",
                Some("Fall 2019"),
                &[c2, c1]
            ),
            Some((101, MatchConfidence::UrlDiscovered))
        );
    }

    #[test]
    fn course_code_and_section_suffixes_are_never_misparsed_as_terms() {
        // 2000-level numeric sections and single-letter section suffixes must not parse as terms.
        assert_eq!(normalize_term("CS 2050-01"), None);
        assert_eq!(normalize_term("ECE 2020-02"), None);
        assert_eq!(normalize_term("MATH 2012-03"), None);
        assert_eq!(normalize_term("CS-4510-S01"), None);
        assert_eq!(normalize_term("CS-4510-F01"), None);
        assert_eq!(normalize_term("CS-4510-W02"), None);

        // Explicit terms embedded alongside course codes still parse cleanly.
        assert_eq!(
            normalize_term("CS-4510-A (Fall 2019)"),
            Some(NormalizedTerm {
                year: 2019,
                season: TermSeason::Fall,
            })
        );
        assert_eq!(
            normalize_term("CS-4510-FA19"),
            Some(NormalizedTerm {
                year: 2019,
                season: TermSeason::Fall,
            })
        );

        // Regression: courses under "Default Term" with 2000-level numeric sections or S01/F01/W02
        // sections must still Fuzzy-match by course code instead of failing on bogus parsed years.
        let canvas_courses = vec![
            course(
                201,
                "CS 2050-01",
                "Intro to Discrete Mathematics",
                "Default Term",
            ),
            course(202, "ECE 2020-02", "Digital System Design", "Default Term"),
            course(203, "MATH 2012-03", "Linear Algebra", "Default Term"),
            course(
                204,
                "CS-4510-S01",
                "Automata and Complexity",
                "Default Term",
            ),
            course(205, "CS-4510-F01", "Automata Section F01", "Default Term"),
            course(206, "CS-3251-W02", "Computer Networking I", "Default Term"),
        ];

        assert_eq!(
            match_course(
                Some("CS 2050"),
                "Intro to Discrete Mathematics",
                Some("Fall 2019"),
                &canvas_courses
            ),
            Some((201, MatchConfidence::Fuzzy))
        );
        assert_eq!(
            match_course(
                Some("ECE 2020"),
                "Digital System Design",
                Some("Fall 2024"),
                &canvas_courses
            ),
            Some((202, MatchConfidence::Fuzzy))
        );
        assert_eq!(
            match_course(
                Some("MATH 2012"),
                "Linear Algebra",
                Some("Spring 2025"),
                &canvas_courses
            ),
            Some((203, MatchConfidence::Fuzzy))
        );
        assert_eq!(
            match_course(
                Some("CS 4510"),
                "Automata and Complexity",
                Some("Fall 2019"),
                &canvas_courses
            ),
            Some((204, MatchConfidence::Fuzzy))
        );
        assert_eq!(
            match_course(
                Some("CS 3251"),
                "Computer Networking I",
                Some("Fall 2024"),
                &canvas_courses
            ),
            Some((206, MatchConfidence::Fuzzy))
        );
    }

    #[test]
    fn canvas_external_tools_launch_url_does_not_collide_with_remote_course_id() {
        let mut wrong_course = course(301, "HIST-1001-A", "World History", "Fall 2024");
        // Canvas's own LTI launch path happens to share numeric course ID `555123` with a remote
        // Gradescope course ID — must NOT trigger `UrlDiscovered` on the wrong course!
        wrong_course.external_tool_urls.push(
            "https://northstate.instructure.com/courses/555123/external_tools/42".to_string(),
        );
        let right_course = course(302, "CS-4510-A", "Automata and Complexity", "Fall 2024");

        assert_eq!(
            match_course_with_external_id(
                Some("555123"),
                Some("CS 4510"),
                "Automata and Complexity",
                Some("Fall 2024"),
                &[wrong_course, right_course]
            ),
            Some((302, MatchConfidence::Exact))
        );
    }

    #[test]
    fn normalizes_assignment_titles_canonically() {
        let hw1 = normalize_assignment_title("HW 1");
        assert_eq!(hw1.canonical, "homework 1");
        assert_eq!(normalize_assignment_title("HW1").canonical, "homework 1");
        assert_eq!(
            normalize_assignment_title("Homework 1").canonical,
            "homework 1"
        );
        assert_eq!(
            normalize_assignment_title("Homework 01").canonical,
            "homework 1"
        );
        assert_eq!(normalize_assignment_title("HW #01").canonical, "homework 1");
        assert_eq!(
            normalize_assignment_title("Homework No. 1").canonical,
            "homework 1"
        );

        assert_eq!(
            normalize_assignment_title("PS 2").canonical,
            normalize_assignment_title("Problem Set 2").canonical
        );
        assert_eq!(
            normalize_assignment_title("PSet02").canonical,
            "problem_set 2"
        );

        assert_eq!(normalize_assignment_title("Midterm 1").canonical, "exam 1");
        assert_eq!(normalize_assignment_title("Exam 1").canonical, "exam 1");
        assert_eq!(
            normalize_assignment_title("Midterm Exam I").canonical,
            "exam 1"
        );

        assert_eq!(normalize_assignment_title("Final").canonical, "final_exam");
        assert_eq!(
            normalize_assignment_title("Final Exam").canonical,
            "final_exam"
        );
        // Final Project must stay distinct from Final Exam!
        assert_ne!(
            normalize_assignment_title("Final Project").canonical,
            normalize_assignment_title("Final Exam").canonical
        );
    }

    #[test]
    fn matches_assignments_safely_without_numeric_false_positives() {
        let canvas_assignments = vec![
            assignment(1, "Homework 01"),
            assignment(2, "Homework 10"),
            assignment(3, "Problem Set 2"),
            assignment(4, "Exam 1"),
            assignment(5, "Exam 2"),
            assignment(6, "Final Exam"),
            assignment(7, "Final Project"),
            assignment(8, "Case Study: Enron Accounting Analysis"),
            assignment(9, "Sprint 1 Demo"),
            assignment(10, "Sprint 2 Demo"),
        ];

        // Exact normalized matches.
        assert_eq!(
            match_assignment("HW 1", &canvas_assignments),
            Some((1, MatchConfidence::Exact))
        );
        assert_eq!(
            match_assignment("HW1", &canvas_assignments),
            Some((1, MatchConfidence::Exact))
        );
        assert_eq!(
            match_assignment("Homework 1", &canvas_assignments),
            Some((1, MatchConfidence::Exact))
        );
        assert_eq!(
            match_assignment("HW 10", &canvas_assignments),
            Some((2, MatchConfidence::Exact))
        );
        assert_eq!(
            match_assignment("PS 2", &canvas_assignments),
            Some((3, MatchConfidence::Exact))
        );
        assert_eq!(
            match_assignment("Midterm 1", &canvas_assignments),
            Some((4, MatchConfidence::Exact))
        );
        assert_eq!(
            match_assignment("Final", &canvas_assignments),
            Some((6, MatchConfidence::Exact))
        );

        // CRITICAL: HW 1 must NEVER false-match HW 10!
        let only_hw10 = vec![assignment(2, "Homework 10")];
        assert_eq!(match_assignment("HW 1", &only_hw10), None);
        assert_eq!(match_assignment("HW1", &only_hw10), None);
        assert_eq!(match_assignment("Homework 01", &only_hw10), None);

        // Exam 2 <-> Exam 2 - Problem 1 (both directions) via Fuzzy primary key match!
        assert_eq!(
            match_assignment("Exam 2 - Problem 1", &canvas_assignments),
            Some((5, MatchConfidence::Fuzzy))
        );
        let exam2_parts = vec![assignment(50, "Exam 2 - Problem 1")];
        assert_eq!(
            match_assignment("Exam 2", &exam2_parts),
            Some((50, MatchConfidence::Fuzzy))
        );
        // Sub-problem conflict: Exam 2 - Problem 2 must NOT match Exam 2 - Problem 1!
        assert_eq!(match_assignment("Exam 2 - Problem 2", &exam2_parts), None);

        // Descriptive token-overlap fuzzy match.
        assert_eq!(
            match_assignment("Enron Accounting Analysis Case Study", &canvas_assignments),
            Some((8, MatchConfidence::Fuzzy))
        );

        // Free-form numbered titles must not cross-match across numbers.
        let only_sprint2 = vec![assignment(10, "Sprint 2 Demo")];
        assert_eq!(match_assignment("Sprint 1 Demo", &only_sprint2), None);

        // Final Exam must NOT match Final Project when Final Exam is absent.
        let only_project = vec![assignment(7, "Final Project")];
        assert_eq!(match_assignment("Final Exam", &only_project), None);
    }

    #[test]
    fn assignment_matcher_prefers_direct_external_tool_url_or_id() {
        let candidates = vec![
            CanvasAssignmentCandidate {
                id: 10,
                name: "HW 1".to_string(),
                external_tool_url: None,
                external_assignment_id: None,
            },
            CanvasAssignmentCandidate {
                id: 20,
                name: "Written Problem Set Alpha".to_string(),
                external_tool_url: Some(
                    "https://www.gradescope.com/courses/100/assignments/998877".to_string(),
                ),
                external_assignment_id: Some("998877".to_string()),
            },
        ];

        assert_eq!(
            match_assignment_with_external_id(Some("998877"), None, "HW 1", &candidates),
            Some((20, MatchConfidence::UrlDiscovered))
        );

        assert_eq!(
            match_assignment_with_external_id(
                None,
                Some("https://www.gradescope.com/courses/100/assignments/998877/submissions/42"),
                "Completely Different Title",
                &candidates
            ),
            Some((20, MatchConfidence::UrlDiscovered))
        );
    }
}
