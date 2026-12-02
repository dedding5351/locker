import type { CourseSummary, RemoteCourseSummary } from "./types";
import {
  buildTermDateLookup,
  resolveCourseParsedTerm,
  type TermDateContext,
} from "./term";

export interface CourseDisplayInput {
  courseCode: string;
  name: string;
}

export interface FormattedCourseDisplay {
  /** Concise subject + catalog number, e.g. "BUSN 30100", "CS-5210", "CS 101" */
  shortCode: string;
  /** Stripped section/campus tokens if present, e.g. "01,02,03", "O01, OCY", "A" */
  sectionDetail: string | null;
  /** Human-readable course title free of repeated codes/terms, e.g. "Organizational Strategy" */
  cleanTitle: string;
  /** Lossless hover tooltip combining raw Canvas metadata */
  fullTooltip: string;
}

export interface PartitionedCourses<T> {
  activeCourses: T[];
  pastCourses: T[];
}

interface ParsedShortCode {
  shortCode: string;
  dept: string;
  catalogNum: string;
  sectionDetail: string | null;
}

const MS_PER_DAY = 86_400_000;
const COURSE_END_GRACE_DAYS = 45;

// Matches a leading academic subject + catalog number:
// e.g. "BUSN 30100", "CS-5210", "CS 101A", "CS5320", "MATH-3110".
// Trailing letter stays part of the catalog number only when NOT preceded by a hyphen.
const LEADING_CODE_RE =
  /^([A-Za-z]{2,8})(\s+|-)?(\d{3,5}[A-Za-z]?)(?=$|[\s:·\-\u2013\u2014,/()])/;

// Section atoms containing at least one digit (never 4-digit years or "3D"/"2D").
const NUMERIC_SECTION_ATOM =
  "(?:[A-Z]{1,3}\\d{1,3}[A-Z]?|\\d{2,3}[A-Z]?|\\d{1,3})";

const LEADING_NUMERIC_SECTION_RE = new RegExp(
  `^(${NUMERIC_SECTION_ATOM}(?:\\s*,\\s*(?:${NUMERIC_SECTION_ATOM}|[A-Z]{1,4}))*)(?=$|[\\s:·\\-\\u2013\\u2014,/()])`,
);

// Strictly uppercase letter-only section/campus suffix allowed immediately after a tight hyphen
// (e.g. "CS-4120-A", "MATH-3110-K", "CS-5210-OCY"). Case-sensitive so title words never match.
const LEADING_ALPHA_SECTION_RE = new RegExp(
  `^([A-Z]{1,4}(?:\\s*,\\s*(?:[A-Z]{1,4}|${NUMERIC_SECTION_ATOM}))*)(?=$|[\\s:·\\-\\u2013\\u2014,/()])`,
);

const CHAINED_SECTION_RE = new RegExp(
  `^(\\s*,\\s*|[-/])(${NUMERIC_SECTION_ATOM}|[A-Z]{1,4})(?=$|[\\s:·\\-\\u2013\\u2014,/()])`,
);

const TERM_PAREN_BODY =
  "(?:(?:Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)(?:\\s+(?:Quarter|Semester|Term|Session))?\\s*['\\u2019]?\\d{2,4}|(?:FA|SP|SU|WI|FL|AU|WN)\\s*['\\u2019]?\\d{2,4}|(?:19|20)\\d{2}\\s*(?:Spring|Summer|Fall|Autumn|Winter|Spr|Spg|Sum|Smr|Aut|Win|Wtr|Wint)|(?:19|20)\\d{2}[._/-]\\d{2})";

const LEADING_TERM_PAREN_RE = new RegExp(
  `^\\(${TERM_PAREN_BODY}\\)(?:[\\s:·\\-\\u2013\\u2014,/]+|$)`,
  "i",
);

const TRAILING_TERM_PAREN_RE = new RegExp(
  `(?:[\\s:·\\-\\u2013\\u2014,/]+|^)\\(${TERM_PAREN_BODY}\\)$`,
  "i",
);

const TITLE_SEPARATOR_RE = /^[\s:·\-\u2013\u2014,/]+/;

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function consumeLeadingSections(
  input: string,
  afterTightHyphen: boolean,
): { section: string | null; rest: string } {
  const firstMatch =
    input.match(LEADING_NUMERIC_SECTION_RE) ??
    (afterTightHyphen ? input.match(LEADING_ALPHA_SECTION_RE) : null);

  if (!firstMatch) {
    return { section: null, rest: input };
  }

  let section = firstMatch[1];
  let rest = input.slice(firstMatch[0].length);

  while (rest.length > 0) {
    const chained = rest.match(CHAINED_SECTION_RE);
    if (!chained) break;
    section += chained[0];
    rest = rest.slice(chained[0].length);
  }

  return { section: section.trim() || null, rest };
}

function parseCourseCode(rawCode: string): ParsedShortCode | null {
  const match = rawCode.match(LEADING_CODE_RE);
  if (!match) return null;

  const dept = match[1];
  const sep = match[2] ? (match[2] === "-" ? "-" : " ") : "";
  const catalogNum = match[3];
  const shortCode = `${dept}${sep}${catalogNum}`;
  const tail = rawCode.slice(match[0].length);

  if (!tail) {
    return { shortCode, dept, catalogNum, sectionDetail: null };
  }

  let sectionDetail: string | null = null;

  // Tight hyphen/underscore/slash suffix (e.g. "-O01, OCY", "-A", "-K")
  if (/^[-_/]/.test(tail)) {
    const afterDelim = tail.slice(1);
    const consumed = consumeLeadingSections(afterDelim, true);
    sectionDetail = consumed.section;
  } else if (/^\s+/.test(tail)) {
    const afterSpace = tail.replace(/^\s+/, "");
    // Do not treat spaced title delimiters (" - ", ": ") as sections.
    if (!/^[:·\-\u2013\u2014/]/.test(afterSpace)) {
      const consumed = consumeLeadingSections(afterSpace, false);
      sectionDetail = consumed.section;
    }
  }

  return { shortCode, dept, catalogNum, sectionDetail };
}

function stripEdgeTermParens(value: string): string {
  let working = value.trim();
  for (let i = 0; i < 2; i += 1) {
    const next = working
      .replace(LEADING_TERM_PAREN_RE, "")
      .replace(TRAILING_TERM_PAREN_RE, "")
      .trim();
    if (next === working) break;
    working = next;
  }
  return working;
}

function stripLeadingShortCodePass(
  value: string,
  codeRe: RegExp,
): string | null {
  const match = value.match(codeRe);
  if (!match) return null;

  let rest = value.slice(match[0].length);
  if (!rest) return null;

  if (/^[-_/]/.test(rest)) {
    const afterDelim = rest.slice(1);
    const consumed = consumeLeadingSections(afterDelim, true);
    if (consumed.section) {
      rest = consumed.rest;
    }
  } else if (/^\s+/.test(rest)) {
    const afterSpace = rest.replace(/^\s+/, "");
    if (!/^[:·\-\u2013\u2014/]/.test(afterSpace)) {
      const consumed = consumeLeadingSections(afterSpace, false);
      if (consumed.section) {
        rest = consumed.rest;
      }
    }
  }

  const sepMatch = rest.match(TITLE_SEPARATOR_RE);
  if (!sepMatch) return null;

  return rest.slice(sepMatch[0].length).trim();
}

function isValidTrailingSectionsOnly(tail: string): boolean {
  const trimmed = tail.trim();
  if (!trimmed) return true;

  if (/^[-_/]/.test(trimmed)) {
    const consumed = consumeLeadingSections(trimmed.slice(1), true);
    return Boolean(consumed.section) && consumed.rest.trim() === "";
  }

  const withoutLeadingSep = trimmed.replace(/^[\s,]+/, "");
  if (!withoutLeadingSep) return true;
  const consumed = consumeLeadingSections(withoutLeadingSep, true);
  return Boolean(consumed.section) && consumed.rest.trim() === "";
}

function stripTrailingShortCodePass(
  value: string,
  parsedCode: ParsedShortCode,
): string | null {
  const codePattern = new RegExp(
    `(\\s*[:·\\-\\u2013\\u2014/]+\\s*)(${escapeRegExp(parsedCode.dept)}[\\s-]*${escapeRegExp(parsedCode.catalogNum)})(?![0-9A-Za-z])`,
    "gi",
  );

  let lastMatch: RegExpExecArray | null = null;
  let m: RegExpExecArray | null;
  while ((m = codePattern.exec(value)) !== null) {
    lastMatch = m;
  }
  if (!lastMatch) return null;

  const prefix = value.slice(0, lastMatch.index).trim();
  if (prefix.length < 2) return null;

  const trailingTail = value.slice(lastMatch.index + lastMatch[0].length);
  if (!isValidTrailingSectionsOnly(trailingTail)) {
    return null;
  }

  return prefix;
}

/**
 * Normalizes raw Canvas `courseCode` and `name` strings into concise display
 * components while keeping clean titles (such as Demo Vault courses) verbatim
 * and preserving full raw Canvas strings in `fullTooltip`.
 */
export function formatCourseDisplay(
  input: CourseDisplayInput,
): FormattedCourseDisplay {
  const rawCode = (input.courseCode ?? "").trim();
  const rawName = (input.name ?? "").trim();

  const parsedCode = rawCode ? parseCourseCode(rawCode) : null;
  const shortCode = parsedCode?.shortCode ?? (rawCode || "Course");
  const sectionDetail = parsedCode?.sectionDetail ?? null;

  let working = rawName;

  if (working) {
    // Step A: Strip exact leading raw `courseCode` when `courseCode` carries extra
    // tokens beyond `shortCode` (or is non-standard), without splitting comma-chained
    // section suffixes like "CS-5210-O01, OCY" before Step B can strip them together.
    if (rawCode && (!parsedCode || rawCode !== shortCode)) {
      const exactPrefixRe = new RegExp(
        parsedCode
          ? `^${escapeRegExp(rawCode)}[\\s:·\\-\\u2013\\u2014/]+`
          : `^${escapeRegExp(rawCode)}[\\s:·\\-\\u2013\\u2014,/]+`,
        "i",
      );
      if (exactPrefixRe.test(working)) {
        working = working.replace(exactPrefixRe, "").trim();
      }
    }

    // Strip any leading/trailing term parenthetical that sits before a repeated code.
    working = stripEdgeTermParens(working);

    // Step B: Up to 2 passes stripping leading `shortCode` (spaced/hyphenated/compact)
    // plus optional section codes and separator.
    if (parsedCode) {
      const shortCodeRe = new RegExp(
        `^${escapeRegExp(parsedCode.dept)}[\\s-]*${escapeRegExp(parsedCode.catalogNum)}(?![0-9A-Za-z])`,
        "i",
      );
      for (let pass = 0; pass < 2; pass += 1) {
        const stripped = stripLeadingShortCodePass(working, shortCodeRe);
        if (stripped === null) break;
        working = stripped;
      }
    }

    // Step C: Strip leading/trailing redundant academic term parentheticals.
    working = stripEdgeTermParens(working);

    // Step D: Strip trailing repeated `rawCode` or `shortCode` + section suffix
    // (e.g. "Product Analytics - MGT-5410-OAN-001", "Graduate Algorithms - CS-5510-O01").
    if (rawCode) {
      const exactSuffixRe = new RegExp(
        `\\s*[:·\\-\\u2013\\u2014/]+\\s*${escapeRegExp(rawCode)}$`,
        "i",
      );
      if (exactSuffixRe.test(working)) {
        const candidate = working.replace(exactSuffixRe, "").trim();
        if (candidate.length >= 2) {
          working = candidate;
        }
      }
    }
    if (parsedCode) {
      for (let pass = 0; pass < 2; pass += 1) {
        const stripped = stripTrailingShortCodePass(working, parsedCode);
        if (stripped === null) break;
        working = stripped;
      }
    }

    working = stripEdgeTermParens(working);
  }

  // Step D: Lossless non-empty guard.
  const cleanTitle = working.length >= 2 ? working : rawName || shortCode;

  let fullTooltip: string;
  if (!rawCode) {
    fullTooltip = rawName || shortCode;
  } else if (!rawName || rawCode.toLowerCase() === rawName.toLowerCase()) {
    fullTooltip = rawName || rawCode;
  } else if (shortCode === rawCode && cleanTitle === rawName) {
    fullTooltip = `${shortCode} · ${cleanTitle}`;
  } else if (rawName.toLowerCase().includes(rawCode.toLowerCase())) {
    fullTooltip = rawName;
  } else {
    fullTooltip = `${rawCode} · ${rawName}`;
  }

  return {
    shortCode,
    sectionDetail,
    cleanTitle,
    fullTooltip,
  };
}

/**
 * Formats an institution display name cleanly for inline typographic provenance:
 * - "canvas.northstate.edu" -> "northstate.edu"
 * - "Pacific Tech (Demo)" -> "Pacific Tech"
 * - "westbridge.instructure.com" -> "westbridge.instructure.com"
 */
export function compactInstitutionDomain(label: string): string {
  const trimmed = (label ?? "").trim();
  if (!trimmed) return "";

  let cleaned = trimmed
    .replace(/^https?:\/\//i, "")
    .replace(/\/.*$/, "")
    .trim();
  cleaned = cleaned.replace(/\s*\(demo\)$/i, "").trim();

  const canvasSubdomain = cleaned.match(/^canvas\.([^/\s]+\.[^/\s]+)$/i);
  if (
    canvasSubdomain &&
    canvasSubdomain[1].toLowerCase() !== "instructure.com"
  ) {
    return canvasSubdomain[1];
  }

  return cleaned || trimmed;
}

function parseTimestampMs(raw?: string | null): number | null {
  if (!raw) return null;
  const ms = Date.parse(raw);
  return Number.isFinite(ms) ? ms : null;
}

function computeMinCurrentTermSortKey(now: Date): number {
  const year = now.getUTCFullYear();
  const month = now.getUTCMonth() + 1;
  const seasonRank =
    month === 1
      ? 1
      : month >= 2 && month <= 4
        ? 2
        : month >= 5 && month <= 7
          ? 3
          : 4;

  if (seasonRank === 1) {
    return (year - 1) * 10 + 4;
  }
  return year * 10 + (seasonRank - 1);
}

function isCourseCurrentWithDates(
  course: CourseSummary,
  dates: TermDateContext,
  now: Date,
): boolean {
  // 1. Explicitly concluded or unenrolled.
  if (
    course.enrollmentState !== "active" ||
    course.workflowState?.toLowerCase() === "completed"
  ) {
    return false;
  }

  // 2. Demo Vault fixture preservation (active Demo Vault courses stay active across all years).
  if (course.institutionId === "demo-univ") {
    return true;
  }

  // 3. Backend activity classification (e.g. Tauri Demo Mode or explicitly active/upcoming courses).
  if (
    course.activityStatus === "active_today" ||
    course.activityStatus === "upcoming"
  ) {
    return true;
  }

  // 4. Explicit end timestamp check (ended more than 45 days ago -> past).
  const endMs =
    parseTimestampMs(course.endAt) ?? parseTimestampMs(course.termEndAt);
  if (
    endMs !== null &&
    endMs < now.getTime() - COURSE_END_GRACE_DAYS * MS_PER_DAY
  ) {
    return false;
  }

  // 4. Academic term chronology check with 1-term grace window.
  const parsed = resolveCourseParsedTerm(course, dates);
  if (parsed === null) {
    return true;
  }

  const minCurrentSortKey = computeMinCurrentTermSortKey(now);
  return parsed.sortKey >= minCurrentSortKey;
}

/**
 * Determines whether a course belongs in the Active Courses tier rather than
 * Past Courses, accounting for Canvas schools that leave `enrollmentState = "active"`
 * on historical semesters while preserving Demo Vault's active courses across all years.
 */
export function isCourseCurrent(
  course: CourseSummary,
  allCourses?: ReadonlyArray<CourseSummary>,
  now?: Date,
): boolean {
  const effectiveNow = now ?? new Date();
  const dates =
    allCourses && allCourses.length > 0
      ? buildTermDateLookup(allCourses)(course)
      : course;
  return isCourseCurrentWithDates(course, dates, effectiveNow);
}

/**
 * Partitions courses into `activeCourses` and `pastCourses` for the Home Dashboard
 * while preserving original ordering within each partition.
 */
export function partitionCoursesForHome<T extends CourseSummary>(
  courses: ReadonlyArray<T>,
  allCourses?: ReadonlyArray<CourseSummary>,
  now?: Date,
): PartitionedCourses<T> {
  const effectiveNow = now ?? new Date();
  const lookupSource =
    allCourses && allCourses.length > 0 ? allCourses : courses;
  const resolveDates = buildTermDateLookup(lookupSource);

  const activeCourses: T[] = [];
  const pastCourses: T[] = [];

  for (const course of courses) {
    if (isCourseCurrentWithDates(course, resolveDates(course), effectiveNow)) {
      activeCourses.push(course);
    } else {
      pastCourses.push(course);
    }
  }

  return { activeCourses, pastCourses };
}

/**
 * Determines whether a `RemoteCourseSummary` represents a genuinely current/upcoming
 * course rather than a historical semester whose Canvas `enrollmentState` stayed `"active"`.
 */
export function isRemoteCourseCurrent(
  course: RemoteCourseSummary,
  allCourses?: ReadonlyArray<RemoteCourseSummary>,
  now?: Date,
): boolean {
  if (course.accessRestricted) return false;
  if (
    course.enrollmentState !== "active" ||
    course.workflowState?.toLowerCase() === "completed"
  ) {
    return false;
  }

  if (course.activityStatus) {
    return (
      course.activityStatus === "active_today" ||
      course.activityStatus === "upcoming"
    );
  }

  if (course.accountId === "demo-univ") {
    return true;
  }

  const effectiveNow = now ?? new Date();
  const endMs =
    parseTimestampMs(course.endAt) ?? parseTimestampMs(course.termEndAt);
  if (
    endMs !== null &&
    endMs < effectiveNow.getTime() - COURSE_END_GRACE_DAYS * MS_PER_DAY
  ) {
    return false;
  }

  const dates =
    allCourses && allCourses.length > 0
      ? buildTermDateLookup(allCourses)(course)
      : course;
  const parsed = resolveCourseParsedTerm(course, dates);
  if (parsed !== null) {
    return parsed.sortKey >= computeMinCurrentTermSortKey(effectiveNow);
  }

  return true;
}
