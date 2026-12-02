use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use regex::Regex;

use crate::models::{CourseActivityStatus, CourseSyncPolicy, CourseSyncStatus, EnrollmentState};

/// Grace period after an explicit course/term `end_at` during which late grades,
/// regrade responses, or final materials may still arrive.
pub const EXPLICIT_END_GRACE_DAYS: i64 = 21;

/// Lead window before an explicit course/term `start_at` during which instructors
/// commonly publish syllabi and Week 1 materials.
pub const EXPLICIT_START_LEAD_DAYS: i64 = 21;

/// Window for undated/non-academic courses ("Default Term", "Undated", "Ongoing"):
/// if content activity occurred within this window, treat as active today.
pub const UNDATED_RECENT_ACTIVITY_DAYS: i64 = 60;

/// Staleness cutoff for undated courses that have already synced and show no activity.
pub const UNDATED_STALE_ACTIVITY_DAYS: i64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermSeason {
    Winter,
    Spring,
    Summer,
    Fall,
}

impl TermSeason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Winter => "Winter",
            Self::Spring => "Spring",
            Self::Summer => "Summer",
            Self::Fall => "Fall",
        }
    }

    pub fn rank(self) -> i32 {
        match self {
            Self::Winter => 1,
            Self::Spring => 2,
            Self::Summer => 3,
            Self::Fall => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedTermSource {
    Explicit,
    Code,
    Date,
    Numeric,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedTerm {
    pub year: i32,
    pub season: TermSeason,
    pub sort_key: i32,
    pub source: ParsedTermSource,
}

impl ParsedTerm {
    pub fn display_label(self) -> String {
        format!("{} {}", self.season.label(), self.year)
    }

    /// Calendar window `[start, end]` during which a course belonging to this term is
    /// realistically receiving active updates (includes early syllabus publishing and
    /// post-finals grading grace across both semester and quarter calendars).
    pub fn active_window_utc(self) -> (DateTime<Utc>, DateTime<Utc>) {
        let (start_y, start_m, start_d, end_y, end_m, end_d) = match self.season {
            // Winter quarter/term: Jan–Mar (+ late-Dec prep, + mid-Apr grades)
            TermSeason::Winter => (self.year - 1, 12, 15, self.year, 4, 15),
            // Spring semester/quarter: Jan–May or late Mar–mid Jun (+ late-Dec prep, + Jun 15 grades)
            TermSeason::Spring => (self.year - 1, 12, 20, self.year, 6, 15),
            // Summer sessions: May–Aug (+ mid-Sep wrap-up)
            TermSeason::Summer => (self.year, 5, 1, self.year, 9, 15),
            // Fall/Autumn semester/quarter: late Aug/Sep–mid Dec (+ Aug prep, + Jan 15 grades)
            TermSeason::Fall => (self.year, 8, 1, self.year + 1, 1, 15),
        };
        let start = Utc
            .with_ymd_and_hms(start_y, start_m, start_d, 0, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let end = Utc
            .with_ymd_and_hms(end_y, end_m, end_d, 23, 59, 59)
            .single()
            .unwrap_or_else(Utc::now);
        (start, end)
    }
}

#[derive(Debug, Clone, Default)]
pub struct TermDateContext {
    pub term_start_at: Option<String>,
    pub term_end_at: Option<String>,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
}

impl TermDateContext {
    fn merge_missing(&mut self, other: &TermDateContext) {
        if self.term_start_at.is_none() {
            self.term_start_at = other.term_start_at.clone();
        }
        if self.term_end_at.is_none() {
            self.term_end_at = other.term_end_at.clone();
        }
        if self.start_at.is_none() {
            self.start_at = other.start_at.clone();
        }
        if self.end_at.is_none() {
            self.end_at = other.end_at.clone();
        }
    }
}

/// Shared lookup of term dates across sibling courses in the same Canvas account/term
/// so numeric terms (e.g. `2026.04`) still disambiguate cleanly when one shell omits dates.
#[derive(Debug, Default)]
pub struct TermDateLookup {
    by_term_id: HashMap<(String, i64), TermDateContext>,
    by_term_name: HashMap<(String, String), TermDateContext>,
}

impl TermDateLookup {
    pub fn record(
        &mut self,
        institution_id: &str,
        term_id: Option<i64>,
        term_name: &str,
        dates: &TermDateContext,
    ) {
        if let Some(tid) = term_id {
            self.by_term_id
                .entry((institution_id.to_string(), tid))
                .or_default()
                .merge_missing(dates);
        }
        let norm_name = term_name.trim().to_ascii_lowercase();
        if !norm_name.is_empty() {
            self.by_term_name
                .entry((institution_id.to_string(), norm_name))
                .or_default()
                .merge_missing(dates);
        }
    }

    pub fn resolve(
        &self,
        institution_id: &str,
        term_id: Option<i64>,
        term_name: &str,
        own: &TermDateContext,
    ) -> TermDateContext {
        let mut merged = own.clone();
        if let Some(tid) = term_id {
            if let Some(shared) = self.by_term_id.get(&(institution_id.to_string(), tid)) {
                merged.merge_missing(shared);
            }
        }
        let norm_name = term_name.trim().to_ascii_lowercase();
        if let Some(shared) = self
            .by_term_name
            .get(&(institution_id.to_string(), norm_name))
        {
            merged.merge_missing(shared);
        }
        merged
    }
}

#[derive(Debug, Clone)]
pub struct CourseActivityInput<'a> {
    pub institution_id: &'a str,
    pub is_demo: bool,
    pub course_code: &'a str,
    pub name: &'a str,
    pub term_name: &'a str,
    pub enrollment_state: EnrollmentState,
    pub workflow_state: &'a str,
    pub access_restricted: bool,
    pub dates: TermDateContext,
    pub last_synced_at: Option<&'a str>,
    pub latest_activity_at: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseActivityAssessment {
    pub status: CourseActivityStatus,
    pub reason: String,
    pub parsed_term: Option<ParsedTerm>,
}

/// Authoritative classifier determining whether a Canvas course is likely to receive
/// updates **today** (`ActiveToday`), is scheduled for a future term (`Upcoming`), or
/// is a concluded/historical course (`Archived`).
///
/// Accounts for Canvas institutions that leave `enrollment_state = "active"` and
/// `workflow_state = "available"` indefinitely on courses from semesters/quarters ago.
pub fn classify_course_activity(
    input: &CourseActivityInput<'_>,
    now: DateTime<Utc>,
) -> CourseActivityAssessment {
    let parsed_term =
        resolve_course_parsed_term(input.term_name, input.name, input.course_code, &input.dates);

    // 1. Explicitly concluded, non-active enrollment, or date-restricted shell.
    if input.access_restricted {
        return CourseActivityAssessment {
            status: CourseActivityStatus::Archived,
            reason: "Access restricted by school".to_string(),
            parsed_term,
        };
    }

    if input.enrollment_state != EnrollmentState::Active
        || input.workflow_state.eq_ignore_ascii_case("completed")
    {
        return CourseActivityAssessment {
            status: CourseActivityStatus::Archived,
            reason: "Concluded on Canvas".to_string(),
            parsed_term,
        };
    }

    // 2. Demo Vault active courses remain ActiveToday across calendar years.
    if input.is_demo || input.institution_id == "demo-univ" {
        return CourseActivityAssessment {
            status: CourseActivityStatus::ActiveToday,
            reason: "Active demo course".to_string(),
            parsed_term,
        };
    }

    // 3. Explicit Canvas course/term start & end timestamps take priority when present.
    let explicit_end = parse_iso_timestamp(input.dates.end_at.as_deref())
        .or_else(|| parse_iso_timestamp(input.dates.term_end_at.as_deref()));
    let explicit_start = parse_iso_timestamp(input.dates.start_at.as_deref())
        .or_else(|| parse_iso_timestamp(input.dates.term_start_at.as_deref()));

    if let Some(end_dt) = explicit_end {
        if end_dt < now - Duration::days(EXPLICIT_END_GRACE_DAYS) {
            return CourseActivityAssessment {
                status: CourseActivityStatus::Archived,
                reason: format!("Ended {}", end_dt.format("%b %Y")),
                parsed_term,
            };
        }
        if let Some(start_dt) = explicit_start {
            if start_dt > now + Duration::days(EXPLICIT_START_LEAD_DAYS) {
                return CourseActivityAssessment {
                    status: CourseActivityStatus::Upcoming,
                    reason: format!("Starts {}", start_dt.format("%b %Y")),
                    parsed_term,
                };
            }
        }
        return CourseActivityAssessment {
            status: CourseActivityStatus::ActiveToday,
            reason: match parsed_term {
                Some(pt) => format!("Current term ({})", pt.display_label()),
                None => "Within active course dates".to_string(),
            },
            parsed_term,
        };
    }

    if let Some(start_dt) = explicit_start {
        if start_dt > now + Duration::days(EXPLICIT_START_LEAD_DAYS) {
            return CourseActivityAssessment {
                status: CourseActivityStatus::Upcoming,
                reason: format!("Starts {}", start_dt.format("%b %Y")),
                parsed_term,
            };
        }
    }

    // 4. Academic term calendar window check (catches Canvas courses whose enrollment stays
    //    "active" forever despite belonging to a previous semester or quarter).
    if let Some(pt) = parsed_term {
        let (window_start, window_end) = pt.active_window_utc();
        if now < window_start {
            return CourseActivityAssessment {
                status: CourseActivityStatus::Upcoming,
                reason: format!("Upcoming term ({})", pt.display_label()),
                parsed_term,
            };
        }
        if now > window_end {
            return CourseActivityAssessment {
                status: CourseActivityStatus::Archived,
                reason: format!("Past term ({})", pt.display_label()),
                parsed_term,
            };
        }
        return CourseActivityAssessment {
            status: CourseActivityStatus::ActiveToday,
            reason: format!("Current term ({})", pt.display_label()),
            parsed_term,
        };
    }

    // 5. Fallback for undated / non-academic shells ("Default Term", "Undated", "Ongoing").
    //    Use real course content timestamps (assignments, posts, files, pages) when synced.
    let last_synced = parse_iso_timestamp(input.last_synced_at);
    let latest_activity = parse_iso_timestamp(input.latest_activity_at);

    if last_synced.is_none() {
        return CourseActivityAssessment {
            status: CourseActivityStatus::ActiveToday,
            reason: "Not synced yet".to_string(),
            parsed_term: None,
        };
    }

    if let Some(act_dt) = latest_activity {
        if act_dt >= now - Duration::days(UNDATED_RECENT_ACTIVITY_DAYS) {
            return CourseActivityAssessment {
                status: CourseActivityStatus::ActiveToday,
                reason: "Recent course activity".to_string(),
                parsed_term: None,
            };
        }
        if act_dt < now - Duration::days(UNDATED_STALE_ACTIVITY_DAYS) {
            return CourseActivityAssessment {
                status: CourseActivityStatus::Archived,
                reason: "No recent activity".to_string(),
                parsed_term: None,
            };
        }
    } else if let Some(synced_dt) = last_synced {
        if synced_dt < now - Duration::days(30) {
            return CourseActivityAssessment {
                status: CourseActivityStatus::Archived,
                reason: "No recent activity".to_string(),
                parsed_term: None,
            };
        }
    }

    CourseActivityAssessment {
        status: CourseActivityStatus::ActiveToday,
        reason: "Active undated course".to_string(),
        parsed_term: None,
    }
}

/// Determines whether a course should be included in automated sync cadences and default
/// Smart ("Sync Active") runs.
///
/// - `Always` -> always included (user pinned)
/// - `Manual` -> never auto-synced (user paused/muted)
/// - `Auto` -> included if `ActiveToday` OR if initial load has not completed yet (`Pending` / `Error`)
pub fn is_auto_sync_eligible(
    policy: CourseSyncPolicy,
    activity: CourseActivityStatus,
    sync_status: CourseSyncStatus,
) -> bool {
    match policy {
        CourseSyncPolicy::Always => true,
        CourseSyncPolicy::Manual => false,
        CourseSyncPolicy::Auto => {
            activity == CourseActivityStatus::ActiveToday
                || matches!(
                    sync_status,
                    CourseSyncStatus::Pending | CourseSyncStatus::Error
                )
        }
    }
}

// ============================================================================
// Academic Term Parser (parity with `src/lib/term.ts`)
// ============================================================================

const NON_ACADEMIC_TERMS: &[&str] = &[
    "undated",
    "default term",
    "default",
    "ongoing",
    "continuous",
    "sandbox",
    "orientation",
    "training",
    "general",
    "all terms",
    "no term",
    "none",
    "n/a",
    "unassigned",
];

fn normalize_two_digit_year(yy: i32) -> i32 {
    if yy >= 80 {
        1900 + yy
    } else {
        2000 + yy
    }
}

fn make_parsed_term(year: i32, season: TermSeason, source: ParsedTermSource) -> Option<ParsedTerm> {
    if !(1980..=2099).contains(&year) {
        return None;
    }
    Some(ParsedTerm {
        year,
        season,
        sort_key: year * 10 + season.rank(),
        source,
    })
}

pub fn parse_iso_timestamp(raw: Option<&str>) -> Option<DateTime<Utc>> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    // Fallback for `YYYY-MM-DD` date-only strings
    if s.len() >= 10 {
        if let Ok(date) = NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d") {
            return date
                .and_hms_opt(0, 0, 0)
                .map(|ndt| Utc.from_utc_datetime(&ndt));
        }
    }
    None
}

fn infer_term_from_dates(dates: &TermDateContext) -> Option<(i32, TermSeason)> {
    let start = parse_iso_timestamp(dates.term_start_at.as_deref())
        .or_else(|| parse_iso_timestamp(dates.start_at.as_deref()))?;
    let end = parse_iso_timestamp(dates.term_end_at.as_deref())
        .or_else(|| parse_iso_timestamp(dates.end_at.as_deref()));

    let mut duration_days: Option<i64> = None;
    let mut offset_days: i64 = 14;
    if let Some(end_dt) = end {
        if end_dt > start {
            let dur = (end_dt - start).num_days();
            duration_days = Some(dur);
            if dur > 230 {
                return None;
            }
            offset_days = (dur / 4).clamp(0, 14);
        }
    }

    let anchor = start + Duration::days(offset_days);
    let year = anchor.year();
    let month = anchor.month();

    if month == 12 {
        let winter_year = if anchor.day() >= 15 { year + 1 } else { year };
        return Some((winter_year, TermSeason::Winter));
    }
    if month == 1 {
        if let (Some(end_dt), Some(dur)) = (end, duration_days) {
            let ends_by_early_april = end_dt.year() == year
                && (end_dt.month() <= 3 || (end_dt.month() == 4 && end_dt.day() <= 5));
            if dur < 98 || ends_by_early_april {
                return Some((year, TermSeason::Winter));
            }
        }
        return Some((year, TermSeason::Spring));
    }
    if (2..=4).contains(&month) {
        return Some((year, TermSeason::Spring));
    }
    if (5..=7).contains(&month) {
        return Some((year, TermSeason::Summer));
    }
    Some((year, TermSeason::Fall))
}

fn resolve_academic_range_year(y1: i32, y2: i32, season: TermSeason) -> i32 {
    if y2 == y1 + 1 {
        if season == TermSeason::Fall {
            y1
        } else {
            y2
        }
    } else {
        y1
    }
}

fn season_from_word(word: &str) -> Option<TermSeason> {
    match word.to_ascii_lowercase().as_str() {
        "fall" | "autumn" | "aut" => Some(TermSeason::Fall),
        "spring" | "spr" | "spg" => Some(TermSeason::Spring),
        "summer" | "sum" | "smr" => Some(TermSeason::Summer),
        "winter" | "win" | "wtr" | "wint" => Some(TermSeason::Winter),
        _ => None,
    }
}

fn parse_explicit_season_word(raw: &str) -> Option<TermSeason> {
    static RE_SEP: OnceLock<Regex> = OnceLock::new();
    let re_sep = RE_SEP.get_or_init(|| Regex::new(r"[_\-/.(),]+").expect("valid regex"));
    let normalized = re_sep.replace_all(raw, " ");

    static RE_SEASON: OnceLock<Regex> = OnceLock::new();
    let re = RE_SEASON.get_or_init(|| {
        Regex::new(r"(?i)\b(fall|autumn|aut|spring|spr|spg|summer|sum|smr|winter|win|wtr|wint)\b")
            .expect("valid regex")
    });
    re.captures(&normalized)
        .and_then(|c| c.get(1))
        .and_then(|m| season_from_word(m.as_str()))
}

fn extract_year_with_season(raw: &str, season: TermSeason, dates: &TermDateContext) -> Option<i32> {
    static RE_RANGE4: OnceLock<Regex> = OnceLock::new();
    let re_range4 = RE_RANGE4.get_or_init(|| {
        Regex::new(r"\b((?:19|20)\d{2})\s*[-/]\s*((?:19|20)?\d{2})\b").expect("valid regex")
    });
    if let Some(c) = re_range4.captures(raw) {
        let y1: i32 = c[1].parse().ok()?;
        let y2_str = &c[2];
        let y2: i32 = if y2_str.len() == 2 {
            normalize_two_digit_year(y2_str.parse().ok()?)
        } else {
            y2_str.parse().ok()?
        };
        return Some(resolve_academic_range_year(y1, y2, season));
    }

    static RE_YEAR4: OnceLock<Regex> = OnceLock::new();
    let re_year4 = RE_YEAR4.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9])((?:19|20)\d{2})(?:[^0-9]|$)").expect("valid regex")
    });
    if let Some(c) = re_year4.captures(raw) {
        return c[1].parse().ok();
    }

    static RE_RANGE2: OnceLock<Regex> = OnceLock::new();
    let re_range2 = RE_RANGE2.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^0-9])(?:AY\s*)?(\d{2})\s*[-/]\s*(\d{2})(?:[^0-9]|$)")
            .expect("valid regex")
    });
    if let Some(c) = re_range2.captures(raw) {
        let y1 = normalize_two_digit_year(c[1].parse().ok()?);
        let y2 = normalize_two_digit_year(c[2].parse().ok()?);
        if y2 == y1 + 1 {
            return Some(resolve_academic_range_year(y1, y2, season));
        }
    }

    static RE_APOS: OnceLock<Regex> = OnceLock::new();
    let re_apos = RE_APOS.get_or_init(|| Regex::new(r"['’](\d{2})(?:\b|$)").expect("valid regex"));
    if let Some(c) = re_apos.captures(raw) {
        return Some(normalize_two_digit_year(c[1].parse().ok()?));
    }

    static RE_ADJ_AFTER: OnceLock<Regex> = OnceLock::new();
    let re_adj_after = RE_ADJ_AFTER.get_or_init(|| {
        Regex::new(r"(?i)\b(?:fall|autumn|aut|spring|spr|spg|summer|sum|smr|winter|win|wtr|wint)\s*[-._\s]?\s*(\d{2})\b")
            .expect("valid regex")
    });
    if let Some(c) = re_adj_after.captures(raw) {
        return Some(normalize_two_digit_year(c[1].parse().ok()?));
    }

    static RE_ADJ_BEFORE: OnceLock<Regex> = OnceLock::new();
    let re_adj_before = RE_ADJ_BEFORE.get_or_init(|| {
        Regex::new(r"(?i)\b(\d{2})\s*[-._\s]?\s*(?:fall|autumn|aut|spring|spr|spg|summer|sum|smr|winter|win|wtr|wint)\b")
            .expect("valid regex")
    });
    if let Some(c) = re_adj_before.captures(raw) {
        return Some(normalize_two_digit_year(c[1].parse().ok()?));
    }

    infer_term_from_dates(dates).map(|(y, _)| y)
}

fn season_from_compact_code(code: &str, dates: &TermDateContext) -> Option<TermSeason> {
    match code.to_ascii_uppercase().as_str() {
        "FA" | "FL" | "AU" | "F" => Some(TermSeason::Fall),
        "SP" => Some(TermSeason::Spring),
        "SU" | "SM" => Some(TermSeason::Summer),
        "WI" | "WN" | "W" => Some(TermSeason::Winter),
        "S" => match infer_term_from_dates(dates) {
            Some((_, TermSeason::Summer)) => Some(TermSeason::Summer),
            _ => Some(TermSeason::Spring),
        },
        _ => None,
    }
}

fn parse_compact_season_code(raw: &str, dates: &TermDateContext) -> Option<ParsedTerm> {
    let trimmed = raw.trim();

    static RE_RANGE_CODE: OnceLock<Regex> = OnceLock::new();
    let re_range_code = RE_RANGE_CODE.get_or_init(|| {
        Regex::new(r"(?i)^(?:AY\s*)?((?:19|20)?\d{2})\s*[-/]\s*((?:19|20)?\d{2})\s*[-._\s]*(FA|FL|AU|SP|SU|SM|WI|WN)\b")
            .expect("valid regex")
    });
    if let Some(c) = re_range_code.captures(trimmed) {
        let y1: i32 = if c[1].len() == 2 {
            normalize_two_digit_year(c[1].parse().ok()?)
        } else {
            c[1].parse().ok()?
        };
        let y2: i32 = if c[2].len() == 2 {
            normalize_two_digit_year(c[2].parse().ok()?)
        } else {
            c[2].parse().ok()?
        };
        let season = season_from_compact_code(&c[3], dates)?;
        return make_parsed_term(
            resolve_academic_range_year(y1, y2, season),
            season,
            ParsedTermSource::Code,
        );
    }

    static RE_PREFIX: OnceLock<Regex> = OnceLock::new();
    let re_prefix = RE_PREFIX.get_or_init(|| {
        Regex::new(
            r"(?i)^(FA|FL|AU|SP|SU|SM|WI|WN|F|W|S)[\s._'’-]*((?:19|20)\d{2}|\d{2})(?:$|[\s\-_/(.])",
        )
        .expect("valid regex")
    });
    if let Some(c) = re_prefix.captures(trimmed) {
        let season = season_from_compact_code(&c[1], dates)?;
        let year: i32 = if c[2].len() == 2 {
            normalize_two_digit_year(c[2].parse().ok()?)
        } else {
            c[2].parse().ok()?
        };
        return make_parsed_term(year, season, ParsedTermSource::Code);
    }

    static RE_SUFFIX: OnceLock<Regex> = OnceLock::new();
    let re_suffix = RE_SUFFIX.get_or_init(|| {
        Regex::new(
            r"(?i)^((?:19|20)\d{2}|\d{2})[\s._-]*(FA|FL|AU|SP|SU|SM|WI|WN|F|W|S)(?:$|[\s\-_/(.])",
        )
        .expect("valid regex")
    });
    if let Some(c) = re_suffix.captures(trimmed) {
        let year: i32 = if c[1].len() == 2 {
            normalize_two_digit_year(c[1].parse().ok()?)
        } else {
            c[1].parse().ok()?
        };
        let season = season_from_compact_code(&c[2], dates)?;
        return make_parsed_term(year, season, ParsedTermSource::Code);
    }

    None
}

fn looks_like_numeric_or_opaque_code(raw: &str) -> bool {
    let trimmed = raw.trim();
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:(?:19|20)\d{2}[._/-]\d{1,2}|(?:19|20)\d{2}\d{2}|[12]\d{3}|Q[1-4]\s*[-/]?\s*(?:(?:19|20)\d{2}|'?\d{2})|(?:19|20)\d{2}\s*[-._/\s]?Q[1-4]|(?:AY\s*)?(?:19|20)?\d{2}\s*[-/]\s*(?:19|20)?\d{2}\s*(?:T|S|Q)[1-4]|(?:19|20)\d{2}\s*(?:T|S)[1-4])(?:$|[\s\-_/(])",
        )
        .expect("valid regex")
    });
    if re.is_match(trimmed) {
        return true;
    }
    static RE_WORD: OnceLock<Regex> = OnceLock::new();
    let re_word = RE_WORD.get_or_init(|| {
        Regex::new(r"(?i)\b(?:term|trimester|semester|session|quarter|block|period|mod|module)\s*#?\s*[1-6I]{1,3}\b")
            .expect("valid regex")
    });
    re_word.is_match(trimmed)
}

fn season_from_month_number(mm: u32) -> Option<TermSeason> {
    match mm {
        12 | 1 => Some(TermSeason::Winter),
        2..=4 => Some(TermSeason::Spring),
        5..=7 => Some(TermSeason::Summer),
        8..=11 => Some(TermSeason::Fall),
        _ => None,
    }
}

fn season_from_banner_code(code: u32) -> Option<TermSeason> {
    match code {
        20 | 50 | 60 => Some(TermSeason::Summer),
        30 | 80 | 90 => Some(TermSeason::Fall),
        40 => Some(TermSeason::Winter),
        _ => None,
    }
}

fn parse_pure_numeric_term(raw: &str) -> Option<ParsedTerm> {
    let trimmed = raw.trim();
    const QUARTERS: [TermSeason; 4] = [
        TermSeason::Winter,
        TermSeason::Spring,
        TermSeason::Summer,
        TermSeason::Fall,
    ];

    static RE_Q_FIRST: OnceLock<Regex> = OnceLock::new();
    let re_q_first = RE_Q_FIRST.get_or_init(|| {
        Regex::new(r"(?i)^Q([1-4])\s*[-._/\s]*'?((?:19|20)\d{2}|\d{2})(?:$|[\s\-_/(])")
            .expect("valid regex")
    });
    if let Some(c) = re_q_first.captures(trimmed) {
        let q: usize = c[1].parse().ok()?;
        let year: i32 = if c[2].len() == 2 {
            normalize_two_digit_year(c[2].parse().ok()?)
        } else {
            c[2].parse().ok()?
        };
        return make_parsed_term(year, QUARTERS[q - 1], ParsedTermSource::Numeric);
    }

    static RE_Q_LAST: OnceLock<Regex> = OnceLock::new();
    let re_q_last = RE_Q_LAST.get_or_init(|| {
        Regex::new(r"(?i)^((?:19|20)\d{2})\s*[-._/\s]*Q([1-4])(?:$|[\s\-_/(])")
            .expect("valid regex")
    });
    if let Some(c) = re_q_last.captures(trimmed) {
        let year: i32 = c[1].parse().ok()?;
        let q: usize = c[2].parse().ok()?;
        return make_parsed_term(year, QUARTERS[q - 1], ParsedTermSource::Numeric);
    }

    static RE_DELIM: OnceLock<Regex> = OnceLock::new();
    let re_delim = RE_DELIM.get_or_init(|| {
        Regex::new(r"^((?:19|20)\d{2})[._/-](\d{1,2})(?:$|[\s\-_/(])").expect("valid regex")
    });
    if let Some(c) = re_delim.captures(trimmed) {
        let year: i32 = c[1].parse().ok()?;
        let num: u32 = c[2].parse().ok()?;
        let season = if (1..=12).contains(&num) {
            season_from_month_number(num)
        } else {
            season_from_banner_code(num)
        }?;
        return make_parsed_term(year, season, ParsedTermSource::Numeric);
    }

    static RE_COMPACT6: OnceLock<Regex> = OnceLock::new();
    let re_compact6 = RE_COMPACT6.get_or_init(|| {
        Regex::new(r"^((?:19|20)\d{2})(\d{2})(?:$|[\s\-_/(])").expect("valid regex")
    });
    if let Some(c) = re_compact6.captures(trimmed) {
        let year: i32 = c[1].parse().ok()?;
        let code: u32 = c[2].parse().ok()?;
        let season = if (1..=12).contains(&code) {
            season_from_month_number(code)
        } else {
            season_from_banner_code(code)
        }?;
        return make_parsed_term(year, season, ParsedTermSource::Numeric);
    }

    static RE_PS: OnceLock<Regex> = OnceLock::new();
    let re_ps = RE_PS.get_or_init(|| Regex::new(r"^2(\d{2})([0-9])$").expect("valid regex"));
    if let Some(c) = re_ps.captures(trimmed) {
        let yy: i32 = c[1].parse().ok()?;
        if yy <= 50 {
            let digit: u32 = c[2].parse().ok()?;
            let season = match digit {
                0 => TermSeason::Winter,
                1..=3 => TermSeason::Spring,
                4..=6 => TermSeason::Summer,
                _ => TermSeason::Fall,
            };
            return make_parsed_term(2000 + yy, season, ParsedTermSource::Numeric);
        }
    }

    None
}

pub fn parse_term(raw_term_name: &str, dates: &TermDateContext) -> Option<ParsedTerm> {
    let trimmed = raw_term_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if NON_ACADEMIC_TERMS.contains(&lower.as_str()) {
        return None;
    }

    // Tier 1: Explicit season word + year
    if let Some(season) = parse_explicit_season_word(trimmed) {
        if let Some(year) = extract_year_with_season(trimmed, season, dates) {
            return make_parsed_term(year, season, ParsedTermSource::Explicit);
        }
    }

    // Tier 2: Compact season + year code
    if let Some(compact) = parse_compact_season_code(trimmed, dates) {
        return Some(compact);
    }

    // Tier 3: Date-assisted disambiguation for numeric/opaque SIS codes
    if looks_like_numeric_or_opaque_code(trimmed) {
        if let Some((year, season)) = infer_term_from_dates(dates) {
            return make_parsed_term(year, season, ParsedTermSource::Date);
        }
    }

    // Tier 4: Pure numeric fallback
    parse_pure_numeric_term(trimmed)
}

fn extract_embedded_term_from_segment(segment: &str) -> Option<ParsedTerm> {
    static RE_RANGE: OnceLock<Regex> = OnceLock::new();
    let re_range = RE_RANGE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^0-9])((?:19|20)\d{2})\s*[-/]\s*((?:19|20)?\d{2})\s*[-._/\s]\s*(Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?:$|[^A-Za-z])")
            .expect("valid regex")
    });
    if let Some(c) = re_range.captures(segment) {
        let y1: i32 = c[1].parse().ok()?;
        let y2: i32 = if c[2].len() == 2 {
            normalize_two_digit_year(c[2].parse().ok()?)
        } else {
            c[2].parse().ok()?
        };
        let season = season_from_word(&c[3])?;
        return make_parsed_term(
            resolve_academic_range_year(y1, y2, season),
            season,
            ParsedTermSource::Explicit,
        );
    }

    static RE_SEASON_FIRST: OnceLock<Regex> = OnceLock::new();
    let re_season_first = RE_SEASON_FIRST.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])(Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?:\s+(?:Quarter|Semester|Term|Session))?(?:[\s._/-]+|\s*['’])(?:((?:19|20)\d{2})|(\d{2}))(?:$|[^0-9])")
            .expect("valid regex")
    });
    if let Some(c) = re_season_first.captures(segment) {
        let season = season_from_word(&c[1])?;
        let year = if let Some(y4) = c.get(2) {
            y4.as_str().parse::<i32>().ok()?
        } else if let Some(y2) = c.get(3) {
            // Require explicit apostrophe or 4-digit year unless separated; guard against course numbers
            let full = c.get(0)?.as_str();
            if full.contains('\'') || full.contains('’') {
                normalize_two_digit_year(y2.as_str().parse::<i32>().ok()?)
            } else {
                return None;
            }
        } else {
            return None;
        };
        return make_parsed_term(year, season, ParsedTermSource::Explicit);
    }

    static RE_YEAR_FIRST: OnceLock<Regex> = OnceLock::new();
    let re_year_first = RE_YEAR_FIRST.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^0-9])((?:19|20)\d{2})[\s._/-]*(Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?:$|[^A-Za-z])")
            .expect("valid regex")
    });
    if let Some(c) = re_year_first.captures(segment) {
        let year: i32 = c[1].parse().ok()?;
        let season = season_from_word(&c[2])?;
        return make_parsed_term(year, season, ParsedTermSource::Explicit);
    }

    None
}

pub fn extract_embedded_term_from_title(text: &str) -> Option<ParsedTerm> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    static RE_BRACKET: OnceLock<Regex> = OnceLock::new();
    let re_bracket =
        RE_BRACKET.get_or_init(|| Regex::new(r"[(\[]([^)\]]+)[)\]]").expect("valid regex"));
    for cap in re_bracket.captures_iter(trimmed) {
        if let Some(inside) = cap.get(1).map(|m| m.as_str().trim()) {
            if let Some(pt) = extract_embedded_term_from_segment(inside) {
                return Some(pt);
            }
        }
    }
    extract_embedded_term_from_segment(trimmed)
}

pub fn resolve_course_parsed_term(
    term_name: &str,
    course_name: &str,
    course_code: &str,
    dates: &TermDateContext,
) -> Option<ParsedTerm> {
    let parsed = parse_term(term_name, dates);
    if parsed.is_none() || parsed.is_some_and(|p| p.source == ParsedTermSource::Numeric) {
        let from_title = extract_embedded_term_from_title(course_name)
            .or_else(|| extract_embedded_term_from_title(course_code));
        if let Some(ft) = from_title {
            if parsed.is_none() || parsed.is_some_and(|p| (ft.year - p.year).abs() <= 1) {
                return Some(ft);
            }
        }
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).single().unwrap()
    }

    #[test]
    fn sticky_active_past_semester_courses_are_classified_archived_today() {
        let dec_2026 = utc(2026, 12, 2);

        // Common Canvas institution quirk: Spring 2025 course still marked enrollment_state=active with no end_at
        let past_spring = CourseActivityInput {
            institution_id: "northstate",
            is_demo: false,
            course_code: "CS-3250",
            name: "Computer Networks",
            term_name: "Spring 2025",
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available",
            access_restricted: false,
            dates: TermDateContext::default(),
            last_synced_at: Some("2025-05-10T00:00:00Z"),
            latest_activity_at: None,
        };
        let res = classify_course_activity(&past_spring, dec_2026);
        assert_eq!(res.status, CourseActivityStatus::Archived);
        assert!(res.reason.contains("Spring 2025"));

        // Summer 2026 should ALSO be Archived on Dec 2, 2026 (ended months ago, no daily updates!)
        let past_summer = CourseActivityInput {
            term_name: "Summer 2026",
            ..past_spring.clone()
        };
        assert_eq!(
            classify_course_activity(&past_summer, dec_2026).status,
            CourseActivityStatus::Archived
        );

        // Current Westbridge Autumn 2026 numeric SIS code (`2026.04`) with embedded title tag -> ActiveToday!
        let current_westbridge = CourseActivityInput {
            institution_id: "westbridge",
            is_demo: false,
            course_code: "BUSN 30100",
            name: "BUSN 30100 85,02 (Autumn 2026) Managing in Organizations",
            term_name: "2026.04",
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available",
            access_restricted: false,
            dates: TermDateContext::default(),
            last_synced_at: Some("2026-11-30T10:00:00Z"),
            latest_activity_at: None,
        };
        let res = classify_course_activity(&current_westbridge, dec_2026);
        assert_eq!(res.status, CourseActivityStatus::ActiveToday);
        assert!(res.reason.contains("Fall 2026"));

        // Future term (Spring 2027) on Dec 2, 2026 -> Upcoming (not yet in Dec 20 lead window)
        let upcoming_spring = CourseActivityInput {
            term_name: "Spring 2027",
            ..past_spring.clone()
        };
        assert_eq!(
            classify_course_activity(&upcoming_spring, dec_2026).status,
            CourseActivityStatus::Upcoming
        );

        // On Dec 22, 2026 -> Spring 2027 enters the early syllabus window -> ActiveToday!
        let late_dec = utc(2026, 12, 22);
        assert_eq!(
            classify_course_activity(&upcoming_spring, late_dec).status,
            CourseActivityStatus::ActiveToday
        );
    }

    #[test]
    fn explicit_end_dates_and_undated_activity_fallback_work() {
        let dec_2026 = utc(2026, 12, 2);

        // Explicit end_at within 21-day grace window -> ActiveToday
        let just_ended = CourseActivityInput {
            institution_id: "inst",
            is_demo: false,
            course_code: "CS 101",
            name: "Systems",
            term_name: "Fall 2026",
            enrollment_state: EnrollmentState::Active,
            workflow_state: "available",
            access_restricted: false,
            dates: TermDateContext {
                end_at: Some("2026-11-20T00:00:00Z".to_string()),
                ..Default::default()
            },
            last_synced_at: Some("2026-11-25T00:00:00Z"),
            latest_activity_at: None,
        };
        assert_eq!(
            classify_course_activity(&just_ended, dec_2026).status,
            CourseActivityStatus::ActiveToday
        );

        // Explicit end_at 40 days ago -> Archived
        let ended_40d = CourseActivityInput {
            dates: TermDateContext {
                end_at: Some("2026-10-20T00:00:00Z".to_string()),
                ..Default::default()
            },
            ..just_ended.clone()
        };
        assert_eq!(
            classify_course_activity(&ended_40d, dec_2026).status,
            CourseActivityStatus::Archived
        );

        // Undated course with stale activity (>90d) and already synced -> Archived
        let stale_undated = CourseActivityInput {
            term_name: "Default Term",
            dates: TermDateContext::default(),
            last_synced_at: Some("2026-09-01T00:00:00Z"),
            latest_activity_at: Some("2025-08-15T00:00:00Z"),
            ..just_ended.clone()
        };
        assert_eq!(
            classify_course_activity(&stale_undated, dec_2026).status,
            CourseActivityStatus::Archived
        );

        // Undated course with recent activity (10 days ago) -> ActiveToday
        let active_undated = CourseActivityInput {
            latest_activity_at: Some("2026-11-22T00:00:00Z"),
            ..stale_undated
        };
        assert_eq!(
            classify_course_activity(&active_undated, dec_2026).status,
            CourseActivityStatus::ActiveToday
        );
    }

    #[test]
    fn auto_sync_eligibility_respects_user_policy_and_initial_sync_state() {
        // Automatic policy: ActiveToday synced -> eligible
        assert!(is_auto_sync_eligible(
            CourseSyncPolicy::Auto,
            CourseActivityStatus::ActiveToday,
            CourseSyncStatus::Synced
        ));
        // Automatic policy: Archived & already Synced -> NOT eligible
        assert!(!is_auto_sync_eligible(
            CourseSyncPolicy::Auto,
            CourseActivityStatus::Archived,
            CourseSyncStatus::Synced
        ));
        // Automatic policy: Archived & Partial (already loaded with benign notes) -> NOT eligible
        assert!(!is_auto_sync_eligible(
            CourseSyncPolicy::Auto,
            CourseActivityStatus::Archived,
            CourseSyncStatus::Partial
        ));
        // Automatic policy: Archived & Pending (never finished first load!) -> eligible
        assert!(is_auto_sync_eligible(
            CourseSyncPolicy::Auto,
            CourseActivityStatus::Archived,
            CourseSyncStatus::Pending
        ));
        // Pinned Always -> always eligible even if Archived
        assert!(is_auto_sync_eligible(
            CourseSyncPolicy::Always,
            CourseActivityStatus::Archived,
            CourseSyncStatus::Synced
        ));
        // Manual -> never auto-synced even if ActiveToday
        assert!(!is_auto_sync_eligible(
            CourseSyncPolicy::Manual,
            CourseActivityStatus::ActiveToday,
            CourseSyncStatus::Synced
        ));
    }
}
