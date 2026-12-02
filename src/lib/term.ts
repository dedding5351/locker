import type { TermDisplayStyle } from "./types";

export type TermSeason = "winter" | "spring" | "summer" | "fall";

export interface TermDateContext {
  termStartAt?: string | null;
  termEndAt?: string | null;
  startAt?: string | null;
  endAt?: string | null;
}

export interface TermLikeCourse extends TermDateContext {
  institutionId?: string | null;
  accountId?: string | null;
  termId?: number | null;
  termName: string;
  name?: string | null;
  courseCode?: string | null;
}

export interface ParsedTerm {
  year: number;
  season: TermSeason;
  /** 1 = Winter, 2 = Spring, 3 = Summer, 4 = Fall */
  seasonRank: number;
  /** Chronological sort key (higher = newer). */
  sortKey: number;
  /** Which parsing tier resolved this term. */
  source: "explicit" | "code" | "date" | "numeric";
}

export interface TermGroup<T> {
  /** Standardized display label for the section header / dropdown option. */
  label: string;
  /** Distinct raw Canvas `termName` strings that map to this group. */
  rawNames: string[];
  /** Courses belonging to this group. */
  courses: T[];
  /** Chronological sort key (`null` for unparsed/undated terms). */
  sortKey: number | null;
  /** Whether the formatted label differs from any underlying raw Canvas term name. */
  isStandardized: boolean;
}

export interface TermStyleOption {
  id: TermDisplayStyle;
  label: string;
  example: string;
  description: string;
}

export const TERM_DISPLAY_STYLE_OPTIONS: TermStyleOption[] = [
  {
    id: "season_year",
    label: "Season Year",
    example: "Fall 2026",
    description: "Clear human-readable section labels",
  },
  {
    id: "year_season",
    label: "Year Season",
    example: "2026 Fall",
    description: "Year-first academic chronology",
  },
  {
    id: "short_code",
    label: "Short Code",
    example: "FA26",
    description: "Compact registrar-style labels",
  },
  {
    id: "original",
    label: "Original (Canvas)",
    example: "2026.04",
    description: "Keep exact names from your school",
  },
];

const SEASON_META: Record<
  TermSeason,
  { label: string; shortCode: string; rank: number }
> = {
  winter: { label: "Winter", shortCode: "WI", rank: 1 },
  spring: { label: "Spring", shortCode: "SP", rank: 2 },
  summer: { label: "Summer", shortCode: "SU", rank: 3 },
  fall: { label: "Fall", shortCode: "FA", rank: 4 },
};

const NON_ACADEMIC_TERMS = new Set([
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
]);

function normalizeTwoDigitYear(yy: number): number {
  return yy >= 80 ? 1900 + yy : 2000 + yy;
}

function makeParsedTerm(
  year: number,
  season: TermSeason,
  source: ParsedTerm["source"],
): ParsedTerm | null {
  if (!Number.isFinite(year) || year < 1980 || year > 2099) return null;
  const seasonRank = SEASON_META[season].rank;
  return {
    year,
    season,
    seasonRank,
    sortKey: year * 10 + seasonRank,
    source,
  };
}

function parseIsoDateUtc(raw?: string | null): Date | null {
  if (!raw) return null;
  const m = raw.trim().match(/^(\d{4})-(\d{2})-(\d{2})/);
  if (!m) return null;
  const year = Number(m[1]);
  const month = Number(m[2]);
  const day = Number(m[3]);
  if (
    year < 1980 ||
    year > 2099 ||
    month < 1 ||
    month > 12 ||
    day < 1 ||
    day > 31
  ) {
    return null;
  }
  const dt = new Date(Date.UTC(year, month - 1, day));
  if (
    dt.getUTCFullYear() !== year ||
    dt.getUTCMonth() !== month - 1 ||
    dt.getUTCDate() !== day
  ) {
    return null;
  }
  return dt;
}

/**
 * Infers `(year, season)` from Canvas term or course dates.
 * Shifts 14 days into the term (clamped to 1/4 of duration) so early-published
 * Canvas shells (e.g. Dec 27 start for a Jan semester) land inside the true term.
 */
function inferTermFromDates(
  dates?: TermDateContext | null,
): { year: number; season: TermSeason } | null {
  if (!dates) return null;
  const start =
    parseIsoDateUtc(dates.termStartAt) ?? parseIsoDateUtc(dates.startAt);
  if (!start) return null;

  const end = parseIsoDateUtc(dates.termEndAt) ?? parseIsoDateUtc(dates.endAt);

  let durationDays: number | null = null;
  let offsetDays = 14;
  if (end && end.getTime() > start.getTime()) {
    durationDays = (end.getTime() - start.getTime()) / 86_400_000;
    // Skip full-year or evergreen shells (> ~7.5 months)
    if (durationDays > 230) return null;
    offsetDays = Math.min(14, Math.max(0, Math.floor(durationDays / 4)));
  }

  const anchor = new Date(start.getTime() + offsetDays * 86_400_000);
  const year = anchor.getUTCFullYear();
  const month = anchor.getUTCMonth() + 1;

  if (month === 12) {
    const winterYear = anchor.getUTCDate() >= 15 ? year + 1 : year;
    return { year: winterYear, season: "winter" };
  }
  if (month === 1) {
    if (end && durationDays !== null) {
      const endsByEarlyApril =
        end.getUTCFullYear() === year &&
        (end.getUTCMonth() + 1 <= 3 ||
          (end.getUTCMonth() + 1 === 4 && end.getUTCDate() <= 5));
      if (durationDays < 98 || endsByEarlyApril) {
        return { year, season: "winter" };
      }
    }
    return { year, season: "spring" };
  }
  if (month >= 2 && month <= 4) {
    return { year, season: "spring" };
  }
  if (month >= 5 && month <= 7) {
    return { year, season: "summer" };
  }
  return { year, season: "fall" };
}

function resolveAcademicRangeYear(
  y1: number,
  y2: number,
  season: TermSeason,
): number {
  if (y2 === y1 + 1) {
    return season === "fall" ? y1 : y2;
  }
  return y1;
}

function parseExplicitSeasonWord(raw: string): TermSeason | null {
  const normalized = raw.replace(/[_\-/.(),]+/g, " ");
  if (/\b(?:fall|autumn|aut)\b/i.test(normalized)) return "fall";
  if (/\b(?:spring|spr|spg)\b/i.test(normalized)) return "spring";
  if (/\b(?:summer|sum|smr)\b/i.test(normalized)) return "summer";
  if (/\b(?:winter|win|wtr|wint)\b/i.test(normalized)) return "winter";
  return null;
}

function extractYearWithSeason(
  raw: string,
  season: TermSeason,
  dates?: TermDateContext | null,
): number | null {
  // 1. Academic year range: "2025-2026", "2025/26", "2025-26"
  const range4 = raw.match(/\b((?:19|20)\d{2})\s*[-/]\s*((?:19|20)?\d{2})\b/);
  if (range4) {
    const y1 = Number(range4[1]);
    const y2 =
      range4[2].length === 2
        ? normalizeTwoDigitYear(Number(range4[2]))
        : Number(range4[2]);
    return resolveAcademicRangeYear(y1, y2, season);
  }

  // 2. Standalone 4-digit year: "2025", "(2026)"
  const year4 = raw.match(/(?:^|[^0-9])((?:19|20)\d{2})(?:[^0-9]|$)/);
  if (year4) {
    return Number(year4[1]);
  }

  // 3. Compact 2-digit academic year range: "AY25-26", "25/26"
  const range2 = raw.match(
    /(?:^|[^0-9])(?:AY\s*)?(\d{2})\s*[-/]\s*(\d{2})(?:[^0-9]|$)/i,
  );
  if (range2) {
    const y1 = normalizeTwoDigitYear(Number(range2[1]));
    const y2 = normalizeTwoDigitYear(Number(range2[2]));
    if (y2 === y1 + 1) {
      return resolveAcademicRangeYear(y1, y2, season);
    }
  }

  // 4. Two-digit year with apostrophe: "Fall '25", "Spring ’26"
  const aposYear = raw.match(/['’](\d{2})(?:\b|$)/);
  if (aposYear) {
    return normalizeTwoDigitYear(Number(aposYear[1]));
  }

  // 5. Two-digit year adjacent to season word: "Fall 25", "25 Fall"
  const adjacent2 =
    raw.match(
      /\b(?:fall|autumn|aut|spring|spr|spg|summer|sum|smr|winter|win|wtr|wint)\s*[-._\s]?\s*(\d{2})\b/i,
    ) ??
    raw.match(
      /\b(\d{2})\s*[-._\s]?\s*(?:fall|autumn|aut|spring|spr|spg|summer|sum|smr|winter|win|wtr|wint)\b/i,
    );
  if (adjacent2) {
    return normalizeTwoDigitYear(Number(adjacent2[1]));
  }

  // 6. Season word present without year -> borrow year from Canvas dates
  const fromDates = inferTermFromDates(dates);
  if (fromDates) {
    return fromDates.year;
  }

  return null;
}

function seasonFromCompactCode(
  code: string,
  dates?: TermDateContext | null,
): TermSeason | null {
  const upper = code.toUpperCase();
  if (upper === "FA" || upper === "FL" || upper === "AU" || upper === "F") {
    return "fall";
  }
  if (upper === "SP") return "spring";
  if (upper === "SU" || upper === "SM") return "summer";
  if (upper === "WI" || upper === "WN" || upper === "W") return "winter";
  if (upper === "S") {
    const fromDates = inferTermFromDates(dates);
    if (
      fromDates &&
      (fromDates.season === "summer" || fromDates.season === "spring")
    ) {
      return fromDates.season;
    }
    return "spring";
  }
  return null;
}

function parseCompactSeasonCode(
  raw: string,
  dates?: TermDateContext | null,
): ParsedTerm | null {
  const trimmed = raw.trim();

  // Academic range + short code: "2025-26 FA", "25/26 SP"
  const rangeCode = trimmed.match(
    /^(?:AY\s*)?((?:19|20)?\d{2})\s*[-/]\s*((?:19|20)?\d{2})\s*[-._\s]*(FA|FL|AU|SP|SU|SM|WI|WN)\b/i,
  );
  if (rangeCode) {
    const y1 =
      rangeCode[1].length === 2
        ? normalizeTwoDigitYear(Number(rangeCode[1]))
        : Number(rangeCode[1]);
    const y2 =
      rangeCode[2].length === 2
        ? normalizeTwoDigitYear(Number(rangeCode[2]))
        : Number(rangeCode[2]);
    const season = seasonFromCompactCode(rangeCode[3], dates);
    if (season) {
      return makeParsedTerm(
        resolveAcademicRangeYear(y1, y2, season),
        season,
        "code",
      );
    }
  }

  // Prefix code + year: "FA25", "FA2025", "SP-26", "F25", "SU '26"
  const prefixMatch = trimmed.match(
    /^(FA|FL|AU|SP|SU|SM|WI|WN|F|W|S)[\s._'’-]*((?:19|20)\d{2}|\d{2})(?:$|[\s\-_/(.])/i,
  );
  if (prefixMatch) {
    const season = seasonFromCompactCode(prefixMatch[1], dates);
    const yearStr = prefixMatch[2];
    const year =
      yearStr.length === 2
        ? normalizeTwoDigitYear(Number(yearStr))
        : Number(yearStr);
    if (season) return makeParsedTerm(year, season, "code");
  }

  // Year + suffix code: "25FA", "2026SP", "2025-FA", "26S"
  const suffixMatch = trimmed.match(
    /^((?:19|20)\d{2}|\d{2})[\s._-]*(FA|FL|AU|SP|SU|SM|WI|WN|F|W|S)(?:$|[\s\-_/(.])/i,
  );
  if (suffixMatch) {
    const yearStr = suffixMatch[1];
    const year =
      yearStr.length === 2
        ? normalizeTwoDigitYear(Number(yearStr))
        : Number(yearStr);
    const season = seasonFromCompactCode(suffixMatch[2], dates);
    if (season) return makeParsedTerm(year, season, "code");
  }

  return null;
}

/**
 * Checks whether a raw Canvas term name looks like a numeric or opaque SIS code
 * (e.g. `2026.04`, `2026-01`, `202610`, `2264`, `2026 Q3`, `2025-26 Term 2`).
 */
function looksLikeNumericOrOpaqueTermCode(raw: string): boolean {
  const trimmed = raw.trim();
  return (
    /^(?:19|20)\d{2}[._/-]\d{1,2}(?:$|[\s\-_/(])/.test(trimmed) ||
    /^(?:19|20)\d{2}\d{2}(?:$|[\s\-_/(])/.test(trimmed) ||
    /^[12]\d{3}$/.test(trimmed) ||
    /^(?:Q[1-4]\s*[-/]?\s*(?:(?:19|20)\d{2}|'?\d{2})|(?:19|20)\d{2}\s*[-._/\s]?Q[1-4])(?:$|[\s\-_/(])/i.test(
      trimmed,
    ) ||
    /\b(?:term|trimester|semester|session|quarter|block|period|mod|module)\s*#?\s*[1-6I]{1,3}\b/i.test(
      trimmed,
    ) ||
    /^(?:AY\s*)?(?:19|20)?\d{2}\s*[-/]\s*(?:19|20)?\d{2}\s*(?:T|S|Q)[1-4]\b/i.test(
      trimmed,
    ) ||
    /^(?:19|20)\d{2}\s*(?:T|S)[1-4]\b/i.test(trimmed)
  );
}

function seasonFromMonthNumber(mm: number): TermSeason | null {
  if (mm === 12 || mm === 1) return "winter";
  if (mm >= 2 && mm <= 4) return "spring";
  if (mm >= 5 && mm <= 7) return "summer";
  if (mm >= 8 && mm <= 11) return "fall";
  return null;
}

function seasonFromBannerCode(code: number): TermSeason | null {
  // Note: 01..12 (including 10 = October/Fall) are handled as calendar months
  // above; Banner-specific codes >= 20 resolve here when Canvas dates are absent.
  switch (code) {
    case 20:
    case 50:
    case 60:
      return "summer";
    case 30:
    case 80:
    case 90:
      return "fall";
    case 40:
      return "winter";
    default:
      return null;
  }
}

function parsePureNumericTerm(raw: string): ParsedTerm | null {
  const trimmed = raw.trim();

  // 1. Quarter code: "2026 Q1", "Q3 2026", "2026-Q4", "Q2 '26"
  const qFirst = trimmed.match(
    /^Q([1-4])\s*[-._/\s]*'?((?:19|20)\d{2}|\d{2})(?:$|[\s\-_/(])/i,
  );
  if (qFirst) {
    const q = Number(qFirst[1]);
    const yStr = qFirst[2];
    const year =
      yStr.length === 2 ? normalizeTwoDigitYear(Number(yStr)) : Number(yStr);
    const seasons: TermSeason[] = ["winter", "spring", "summer", "fall"];
    return makeParsedTerm(year, seasons[q - 1], "numeric");
  }
  const qLast = trimmed.match(
    /^((?:19|20)\d{2})\s*[-._/\s]*Q([1-4])(?:$|[\s\-_/(])/i,
  );
  if (qLast) {
    const year = Number(qLast[1]);
    const q = Number(qLast[2]);
    const seasons: TermSeason[] = ["winter", "spring", "summer", "fall"];
    return makeParsedTerm(year, seasons[q - 1], "numeric");
  }

  // 2. Delimited YYYY.MM / YYYY-MM / YYYY/MM / YYYY_MM (e.g., "2026.04", "2025-09", "2026.10")
  const delimited = trimmed.match(
    /^((?:19|20)\d{2})[._/-](\d{1,2})(?:$|[\s\-_/(])/,
  );
  if (delimited) {
    const year = Number(delimited[1]);
    const num = Number(delimited[2]);
    if (num >= 1 && num <= 12) {
      const season = seasonFromMonthNumber(num);
      if (season) return makeParsedTerm(year, season, "numeric");
    } else {
      const bannerSeason = seasonFromBannerCode(num);
      if (bannerSeason) return makeParsedTerm(year, bannerSeason, "numeric");
    }
  }

  // 3. Compact 6-digit YYYYMM or Banner YYYYTT (e.g., "202604", "202610", "202580")
  const compact6 = trimmed.match(/^((?:19|20)\d{2})(\d{2})(?:$|[\s\-_/(])/);
  if (compact6) {
    const year = Number(compact6[1]);
    const code = Number(compact6[2]);
    if (code >= 1 && code <= 12) {
      const season = seasonFromMonthNumber(code);
      if (season) return makeParsedTerm(year, season, "numeric");
    } else {
      const bannerSeason = seasonFromBannerCode(code);
      if (bannerSeason) return makeParsedTerm(year, bannerSeason, "numeric");
    }
  }

  // 4. 4-digit PeopleSoft term code: "2264" (2 = 2000s, 26 = 2026, 4 = term digit)
  const peoplesoft = trimmed.match(/^2(\d{2})([0-9])$/);
  if (peoplesoft) {
    const yy = Number(peoplesoft[1]);
    if (yy <= 50) {
      const year = 2000 + yy;
      const digit = Number(peoplesoft[2]);
      const season: TermSeason =
        digit === 0
          ? "winter"
          : digit <= 3
            ? "spring"
            : digit <= 6
              ? "summer"
              : "fall";
      return makeParsedTerm(year, season, "numeric");
    }
  }

  return null;
}

/**
 * Parses a raw Canvas term name (optionally assisted by Canvas term/course dates)
 * into a structured `(year, season)` record. Returns `null` for non-academic or
 * unrecognized labels so callers can preserve them losslessly.
 */
export function parseTerm(
  rawTermName: string | null | undefined,
  dates?: TermDateContext | null,
): ParsedTerm | null {
  const trimmed = (rawTermName ?? "").trim();
  if (!trimmed) return null;
  if (NON_ACADEMIC_TERMS.has(trimmed.toLowerCase())) return null;

  // Tier 1: Explicit season word + year ("Fall 2025", "2025 Fall", "2025-26 Spring", "Autumn '24")
  const explicitSeason = parseExplicitSeasonWord(trimmed);
  if (explicitSeason) {
    const year = extractYearWithSeason(trimmed, explicitSeason, dates);
    if (year !== null) {
      return makeParsedTerm(year, explicitSeason, "explicit");
    }
  }

  // Tier 2: Compact season + year codes ("FA25", "2026SP", "WI-26", "25F")
  const compact = parseCompactSeasonCode(trimmed, dates);
  if (compact) return compact;

  // Tier 3: Date-assisted disambiguation for numeric/opaque SIS codes ("2026.04", "202610", "2264", "2026 Term 2")
  if (looksLikeNumericOrOpaqueTermCode(trimmed)) {
    const fromDates = inferTermFromDates(dates);
    if (fromDates) {
      return makeParsedTerm(fromDates.year, fromDates.season, "date");
    }
  }

  // Tier 4: Pure-numeric fallback when Canvas omits dates
  const numeric = parsePureNumericTerm(trimmed);
  if (numeric) return numeric;

  return null;
}

export function formatParsedTerm(
  parsed: ParsedTerm,
  style: Exclude<TermDisplayStyle, "original">,
): string {
  const meta = SEASON_META[parsed.season];
  switch (style) {
    case "season_year":
      return `${meta.label} ${parsed.year}`;
    case "year_season":
      return `${parsed.year} ${meta.label}`;
    case "short_code":
      return `${meta.shortCode}${String(parsed.year % 100).padStart(2, "0")}`;
  }
}

/**
 * Formats a raw Canvas term name according to the user's preferred `TermDisplayStyle`.
 * Unrecognized or non-academic terms (e.g. "Default Term", "Undated") pass through cleanly.
 */
export function formatTermName(
  rawTermName: string | null | undefined,
  style: TermDisplayStyle,
  dates?: TermDateContext | null,
): string {
  const fallback = (rawTermName ?? "").trim() || "Undated";
  if (style === "original") return fallback;

  const parsed = parseTerm(fallback, dates);
  if (!parsed) return fallback;
  return formatParsedTerm(parsed, style);
}

function mergeDateContext(
  existing: TermDateContext | undefined,
  next: TermDateContext,
): TermDateContext {
  return {
    termStartAt: existing?.termStartAt || next.termStartAt || null,
    termEndAt: existing?.termEndAt || next.termEndAt || null,
    startAt: existing?.startAt || next.startAt || null,
    endAt: existing?.endAt || next.endAt || null,
  };
}

function courseTermKey(course: TermLikeCourse): string {
  const scope = course.institutionId ?? course.accountId ?? "";
  if (course.termId != null) {
    return `${scope}::id::${course.termId}`;
  }
  return `${scope}::name::${(course.termName || "Undated").trim().toLowerCase()}`;
}

function courseTermNameKey(course: TermLikeCourse): string {
  const scope = course.institutionId ?? course.accountId ?? "";
  return `${scope}::name::${(course.termName || "Undated").trim().toLowerCase()}`;
}

/**
 * Builds a shared lookup of Canvas term/course dates across a list of courses so
 * courses in the same numeric term (e.g. `2026.04`) still resolve consistently
 * even if an individual course shell is missing `start_at`.
 */
export function buildTermDateLookup(
  courses: ReadonlyArray<TermLikeCourse>,
): (course: TermLikeCourse) => TermDateContext {
  const byKey = new Map<string, TermDateContext>();

  for (const c of courses) {
    const dates: TermDateContext = {
      termStartAt: c.termStartAt ?? null,
      termEndAt: c.termEndAt ?? null,
      startAt: c.startAt ?? null,
      endAt: c.endAt ?? null,
    };
    const k1 = courseTermKey(c);
    byKey.set(k1, mergeDateContext(byKey.get(k1), dates));
    const k2 = courseTermNameKey(c);
    if (k2 !== k1) {
      byKey.set(k2, mergeDateContext(byKey.get(k2), dates));
    }
  }

  return (course: TermLikeCourse) => {
    const own: TermDateContext = {
      termStartAt: course.termStartAt ?? null,
      termEndAt: course.termEndAt ?? null,
      startAt: course.startAt ?? null,
      endAt: course.endAt ?? null,
    };
    const sharedById = byKey.get(courseTermKey(course));
    const sharedByName = byKey.get(courseTermNameKey(course));
    return mergeDateContext(
      mergeDateContext(own, sharedById ?? {}),
      sharedByName ?? {},
    );
  };
}

function seasonFromWord(word: string): TermSeason | null {
  const lower = word.toLowerCase();
  if (lower === "fall" || lower === "autumn" || lower === "aut") return "fall";
  if (lower === "spring" || lower === "spr" || lower === "spg") return "spring";
  if (lower === "summer" || lower === "sum" || lower === "smr") return "summer";
  if (
    lower === "winter" ||
    lower === "win" ||
    lower === "wtr" ||
    lower === "wint"
  ) {
    return "winter";
  }
  return null;
}

const EMBEDDED_RANGE_SEASON_RE =
  /(?:^|[^0-9])((?:19|20)\d{2})\s*[-/]\s*((?:19|20)?\d{2})\s*[-._/\s]\s*(Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?![A-Za-z])/i;

const EMBEDDED_SEASON_YEAR_RE =
  /(?:^|[^A-Za-z])(Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?:\s+(?:Quarter|Semester|Term|Session))?(?:[\s._/-]+|(?=['’])|(?=(?:19|20)\d{2}))(?:((?:19|20)\d{2})|['’](\d{2}))(?![0-9])/i;

const EMBEDDED_YEAR_SEASON_RE =
  /(?:^|[^0-9])((?:19|20)\d{2})[\s._/-]*(Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?![A-Za-z])/i;

function extractEmbeddedTermFromSegment(segment: string): ParsedTerm | null {
  const rangeMatch = segment.match(EMBEDDED_RANGE_SEASON_RE);
  if (rangeMatch) {
    const y1 = Number(rangeMatch[1]);
    const y2 =
      rangeMatch[2].length === 2
        ? normalizeTwoDigitYear(Number(rangeMatch[2]))
        : Number(rangeMatch[2]);
    const season = seasonFromWord(rangeMatch[3]);
    if (season) {
      return makeParsedTerm(
        resolveAcademicRangeYear(y1, y2, season),
        season,
        "explicit",
      );
    }
  }

  const seasonFirst = segment.match(EMBEDDED_SEASON_YEAR_RE);
  if (seasonFirst) {
    const season = seasonFromWord(seasonFirst[1]);
    const year = seasonFirst[2]
      ? Number(seasonFirst[2])
      : seasonFirst[3]
        ? normalizeTwoDigitYear(Number(seasonFirst[3]))
        : null;
    if (season && year !== null) {
      return makeParsedTerm(year, season, "explicit");
    }
  }

  const yearFirst = segment.match(EMBEDDED_YEAR_SEASON_RE);
  if (yearFirst) {
    const year = Number(yearFirst[1]);
    const season = seasonFromWord(yearFirst[2]);
    if (season) {
      return makeParsedTerm(year, season, "explicit");
    }
  }

  return null;
}

/**
 * Extracts an explicit season + year token embedded inside a course name or
 * course code (e.g. `(Autumn 2026)`, `[Spring 2024]`, `- Winter 2026`, `(Fall '25)`).
 * Requires both an explicit season word and an adjacent 4-digit or apostrophe
 * 2-digit year so course numbers like `HIST 2024` or `CS 2026` never false-match.
 */
export function extractEmbeddedTermFromTitle(
  text: string | null | undefined,
): ParsedTerm | null {
  const trimmed = (text ?? "").trim();
  if (!trimmed) return null;

  // Prefer explicit parenthesized/bracketed term tags before free-text matches
  // (e.g. "Spring 2011: Protest Movements (Autumn 2026)" -> Fall 2026).
  const bracketedRe = /[([]([^)\]]+)[)\]]/g;
  for (const match of trimmed.matchAll(bracketedRe)) {
    const inside = match[1]?.trim();
    if (!inside) continue;
    const fromBracket = extractEmbeddedTermFromSegment(inside);
    if (fromBracket) return fromBracket;
  }

  return extractEmbeddedTermFromSegment(trimmed);
}

/**
 * Resolves a course's structured academic term using Canvas term name + dates,
 * falling back to explicit embedded season+year tokens in `course.name` or
 * `course.courseCode` when `termName` is unparsed or an ambiguous numeric SIS
 * code (e.g. a quarter code like `2026.04` without Canvas dates).
 */
export function resolveCourseParsedTerm(
  course: TermLikeCourse,
  datesOverride?: TermDateContext,
): ParsedTerm | null {
  const parsed = parseTerm(course.termName, datesOverride ?? course);
  if (parsed === null || parsed.source === "numeric") {
    const fromTitle =
      extractEmbeddedTermFromTitle(course.name) ??
      extractEmbeddedTermFromTitle(course.courseCode);
    if (
      fromTitle !== null &&
      (parsed === null || Math.abs(fromTitle.year - parsed.year) <= 1)
    ) {
      return fromTitle;
    }
  }
  return parsed;
}

export function formatCourseTerm(
  course: TermLikeCourse,
  style: TermDisplayStyle,
  datesOverride?: TermDateContext,
): string {
  const fallback = (course.termName ?? "").trim() || "Undated";
  if (style === "original") return fallback;

  const parsed = resolveCourseParsedTerm(course, datesOverride);
  if (!parsed) return fallback;
  return formatParsedTerm(parsed, style);
}

/**
 * Comparator for term groups: chronological newest-first for parsed terms,
 * then named unparsed terms alphabetically, with "Undated" last.
 */
export function compareTermGroupsDesc(
  a: { label: string; sortKey: number | null },
  b: { label: string; sortKey: number | null },
): number {
  if (a.sortKey !== null && b.sortKey !== null) {
    if (b.sortKey !== a.sortKey) return b.sortKey - a.sortKey;
    return a.label.localeCompare(b.label);
  }
  if (a.sortKey !== null) return -1;
  if (b.sortKey !== null) return 1;

  const aUndated = a.label.toLowerCase() === "undated";
  const bUndated = b.label.toLowerCase() === "undated";
  if (aUndated && !bUndated) return 1;
  if (!aUndated && bUndated) return -1;
  return a.label.localeCompare(b.label);
}

/**
 * Groups courses by their formatted term label and sorts sections chronologically
 * (newest term first). Courses from different schools whose raw terms resolve to
 * the same formatted label (e.g. `2025 Fall` and `2025.04` -> `Fall 2025`) are
 * cleanly merged into one section while preserving their `rawNames` for filtering
 * and tooltips.
 */
export function groupCoursesByTerm<T extends TermLikeCourse>(
  courses: ReadonlyArray<T>,
  style: TermDisplayStyle,
): TermGroup<T>[] {
  const resolveDates = buildTermDateLookup(courses);
  const groups = new Map<
    string,
    {
      label: string;
      rawNames: Set<string>;
      courses: T[];
      sortKey: number | null;
    }
  >();

  for (const course of courses) {
    const rawName = (course.termName || "Undated").trim() || "Undated";
    const dates = resolveDates(course);
    const parsed = resolveCourseParsedTerm(course, dates);
    const label =
      style === "original" || !parsed
        ? rawName
        : formatParsedTerm(parsed, style);

    let entry = groups.get(label);
    if (!entry) {
      entry = {
        label,
        rawNames: new Set<string>(),
        courses: [],
        sortKey: parsed?.sortKey ?? null,
      };
      groups.set(label, entry);
    } else if (
      parsed &&
      (entry.sortKey === null || parsed.sortKey > entry.sortKey)
    ) {
      entry.sortKey = parsed.sortKey;
    }

    entry.rawNames.add(rawName);
    entry.courses.push(course);
  }

  return Array.from(groups.values())
    .map((g) => {
      const rawNames = Array.from(g.rawNames);
      const isStandardized = rawNames.some((r) => r !== g.label);
      return {
        label: g.label,
        rawNames,
        courses: g.courses,
        sortKey: g.sortKey,
        isStandardized,
      };
    })
    .sort(compareTermGroupsDesc);
}

/**
 * Formats a subtle tooltip string when the displayed term label differs from
 * the raw Canvas term name(s).
 */
export function formatTermTooltip(
  label: string,
  rawNames: ReadonlyArray<string>,
): string | undefined {
  const distinctRaw = rawNames.filter((r) => r && r !== label);
  if (distinctRaw.length === 0) return undefined;
  return `Canvas term: ${distinctRaw.join(", ")}`;
}
