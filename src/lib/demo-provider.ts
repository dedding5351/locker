import {
  GEMINI_TIER_SOURCE_CAPS,
  type AppBuildInfo,
  type AssignmentDetail,
  type AssignmentWithSubmissionSummary,
  type AuthStatus,
  type AutoDiscoverMode,
  type AutoSyncCadence,
  type AutoSyncStatus,
  type BucketInventoryCounts,
  type CanvasAccount,
  type CourseActivityStatus,
  type CourseExternalTool,
  type CourseNotebookSummary,
  type CourseOverview,
  type CourseSummary,
  type CourseSyncPolicy,
  type CustomGoogleOAuthConfigInput,
  type DashboardSummary,
  type DemoSeedResult,
  type DiscoveredCourse,
  type EnrollmentState,
  type ExternalAccount,
  type ExternalCourseLink,
  type ExternalPlatformKind,
  type ExternalSubmissionDto,
  type ExternalSubmissionFileDto,
  type ExternalSyncFinishedEvent,
  type ExternalSyncProgressEvent,
  type ExternalSyncResult,
  type ExternalSyncRunSnapshot,
  type GeminiAuthStatus,
  type GeminiPlanTier,
  type GlobalSubmissionEntry,
  type GradescopeDomDiagnostic,
  type LayoutPreset,
  type LayoutPreviewNode,
  type LibraryFilter,
  type LibraryItem,
  type LinkedResourceDetail,
  type LinkedResourceSummary,
  type ModuleWithItems,
  type MyWorkFilter,
  type NotebookAppendPlan,
  type NotebookAppendStartRequest,
  type NotebookClassQaMode,
  type NotebookContentRecipe,
  type NotebookExportFinishedEvent,
  type NotebookExportPlan,
  type NotebookExportPlanRequest,
  type NotebookExportRunSnapshot,
  type NotebookExportStartRequest,
  type NotebookExportStartResult,
  type NotebookOverflowStrategy,
  type NotebookPlanWarning,
  type NotebookRenameResult,
  type NotebookScopeSelection,
  type PageDetail,
  type PathMove,
  type PlannedSourceItem,
  type PostDetail,
  type PostSummary,
  type PostType,
  type RemoteCourseSummary,
  type RemoveAccountResult,
  type ReorganizePlan,
  type ReorganizeResult,
  type SearchFilters,
  type SearchHit,
  type SearchResponse,
  type SkippedCourseItem,
  type SplitNotebookPreview,
  type SyncCourseProgress,
  type SyncOptions,
  type SyncScope,
  type SyncStartResult,
  type SyncStateSnapshot,
  type TextFileContent,
  type UpdateCheckResult,
  type UpdateInstallProgress,
  type VaultSettings,
  type VaultSettingsPatch,
} from "./types";
import { extractDomain, getFileExtension } from "./aurora";
import { detectHostPlatform } from "./platform";
import { parseTerm } from "./term";
import { PRESET_TEMPLATES } from "./vault-presets";

export { PRESET_TEMPLATES };

const THEME_STORAGE_KEY = "locker:theme";
const MS_PER_HOUR = 3600 * 1000;
const MS_PER_DAY = 24 * MS_PER_HOUR;

export interface DemoTimeContext {
  year: number;
  activeTermName: string;
  activeTermSeasonYear: string;
  activeTermId: number;
  activeStartAt: string;
  activeEndAt: string;
  pastTermName: string;
  pastTermSeasonYear: string;
  pastTermId: number;
  pastStartAt: string;
  pastEndAt: string;
  twoHoursAgo: string;
  yesterday: string;
  hw1DueAt: string;
  hw1SubmittedAt: string;
  hw1GradedAt: string;
  hw1ProfCommentAt: string;
  lab2DueAt: string;
  lab2SubmittedAt: string;
  lab2GradedAt: string;
  proposalDueAt: string;
  essayDueAt: string;
  essaySubmittedAt: string;
  essayGradedAt: string;
  psetDueAt: string;
  psetSubmittedAt: string;
  psetGradedAt: string;
  postMidtermAt: string;
  postProjectAt: string;
  postReply1At: string;
  postReply2At: string;
  postReply3At: string;
  postPhilAt: string;
  postMathConcludedAt: string;
}

function offsetIso(now: Date, deltaMs: number): string {
  return new Date(now.getTime() + deltaMs).toISOString();
}

/**
 * Computes current-year academic terms and relative timestamps matching Rust
 * `src-tauri/src/demo/mod.rs` (`DemoTimeContext::now`).
 */
export function getDemoTimeContext(now: Date = new Date()): DemoTimeContext {
  const year = now.getUTCFullYear();
  const month = now.getUTCMonth() + 1;

  let activeTermName: string;
  let activeTermSeasonYear: string;
  let activeTermId: number;
  let pastTermName: string;
  let pastTermSeasonYear: string;
  let pastTermId: number;

  if (month >= 1 && month <= 4) {
    activeTermName = `${year} Spring`;
    activeTermSeasonYear = `Spring ${year}`;
    activeTermId = year * 10 + 1;
    pastTermName = `${year - 1} Fall`;
    pastTermSeasonYear = `Fall ${year - 1}`;
    pastTermId = (year - 1) * 10 + 3;
  } else if (month >= 5 && month <= 7) {
    activeTermName = `${year} Summer`;
    activeTermSeasonYear = `Summer ${year}`;
    activeTermId = year * 10 + 2;
    pastTermName = `${year} Spring`;
    pastTermSeasonYear = `Spring ${year}`;
    pastTermId = year * 10 + 1;
  } else {
    activeTermName = `${year} Fall`;
    activeTermSeasonYear = `Fall ${year}`;
    activeTermId = year * 10 + 3;
    pastTermName = `${year} Spring`;
    pastTermSeasonYear = `Spring ${year}`;
    pastTermId = year * 10 + 1;
  }

  return {
    year,
    activeTermName,
    activeTermSeasonYear,
    activeTermId,
    activeStartAt: offsetIso(now, -45 * MS_PER_DAY),
    activeEndAt: offsetIso(now, 60 * MS_PER_DAY),
    pastTermName,
    pastTermSeasonYear,
    pastTermId,
    pastStartAt: offsetIso(now, -320 * MS_PER_DAY),
    pastEndAt: offsetIso(now, -200 * MS_PER_DAY),
    twoHoursAgo: offsetIso(now, -2 * MS_PER_HOUR),
    yesterday: offsetIso(now, -28 * MS_PER_HOUR),
    hw1DueAt: offsetIso(now, -14 * MS_PER_DAY),
    hw1SubmittedAt: offsetIso(now, -15 * MS_PER_DAY),
    hw1GradedAt: offsetIso(now, -11 * MS_PER_DAY),
    hw1ProfCommentAt: offsetIso(now, -10 * MS_PER_DAY),
    lab2DueAt: offsetIso(now, -7 * MS_PER_DAY),
    lab2SubmittedAt: offsetIso(now, -7 * MS_PER_DAY - 4 * MS_PER_HOUR),
    lab2GradedAt: offsetIso(now, -4 * MS_PER_DAY),
    proposalDueAt: offsetIso(now, 12 * MS_PER_DAY),
    essayDueAt: offsetIso(now, -10 * MS_PER_DAY),
    essaySubmittedAt: offsetIso(now, -10 * MS_PER_DAY - 4 * MS_PER_HOUR),
    essayGradedAt: offsetIso(now, -6 * MS_PER_DAY),
    psetDueAt: offsetIso(now, -220 * MS_PER_DAY),
    psetSubmittedAt: offsetIso(now, -221 * MS_PER_DAY),
    psetGradedAt: offsetIso(now, -216 * MS_PER_DAY),
    postMidtermAt: offsetIso(now, -9 * MS_PER_DAY),
    postProjectAt: offsetIso(now, -5 * MS_PER_DAY),
    postReply1At: offsetIso(now, -4 * MS_PER_DAY - 6 * MS_PER_HOUR),
    postReply2At: offsetIso(now, -4 * MS_PER_DAY - 3 * MS_PER_HOUR),
    postReply3At: offsetIso(now, -4 * MS_PER_DAY),
    postPhilAt: offsetIso(now, -30 * MS_PER_DAY),
    postMathConcludedAt: offsetIso(now, -198 * MS_PER_DAY),
  };
}

function readPersistedDemoTheme(): VaultSettings["theme"] {
  try {
    if (typeof window !== "undefined" && window.localStorage) {
      const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
      if (saved === "light" || saved === "dark" || saved === "system") {
        return saved;
      }
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
  return "system";
}

function writePersistedDemoTheme(theme: VaultSettings["theme"]): void {
  try {
    if (typeof window !== "undefined" && window.localStorage) {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    }
  } catch {
    // Ignore storage access errors in restricted environments.
  }
}

function canonicalTermKey(raw: string | null | undefined): string {
  const trimmed = (raw ?? "").trim();
  if (!trimmed) return "";
  const parsed = parseTerm(trimmed);
  if (parsed) {
    return `${parsed.year}:${parsed.season}`;
  }
  return trimmed.toLowerCase();
}

interface DemoFileEntry {
  item: LibraryItem;
  extractedText: string;
}

interface DemoRemoteCourseSpec {
  remoteId: number;
  courseCode: string;
  name: string;
  termId: number | null;
  termName: string;
  enrollmentState: EnrollmentState;
  workflowState: string;
  startAt: string | null;
  endAt: string | null;
  instructorNames: string[];
  accentHue: number;
  accessRestricted?: boolean;
  syllabusMarkdown: string;
}

interface DemoState {
  auth: AuthStatus;
  accounts: CanvasAccount[];
  hiddenAccountIds: Set<string>;
  remoteCatalogByAccount: Record<string, DemoRemoteCourseSpec[]>;
  customSyllabusByCourse: Record<number, string>;
  nextLocalCourseId: number;
  settings: VaultSettings;
  seeded: boolean;
  courses: CourseSummary[];
  modulesByCourse: Record<number, ModuleWithItems[]>;
  pagesById: Record<string, PageDetail>;
  filesByCourse: Record<number, DemoFileEntry[]>;
  linkedResourcesById: Record<string, LinkedResourceDetail>;
  assignmentsById: Record<number, AssignmentDetail>;
  postsById: Record<number, PostDetail>;
  textFiles: Record<string, TextFileContent>;
  syncState: SyncStateSnapshot;
  externalSyncState: ExternalSyncRunSnapshot;
  discoveredCourses: DiscoveredCourse[];
  dismissedDiscoveredKeys: Set<string>;
  lastAutoSyncAt: string | null;
  lastDiscoveryAt: string | null;
  lastAutoSyncSummary: string | null;
  standaloneExternalSubmissions: GlobalSubmissionEntry[];
  unassignedExternalSubmissions: ExternalSubmissionDto[];
  externalToolsByCourse: Record<number, CourseExternalTool[]>;
  externalAccounts: ExternalAccount[];
  externalCourseLinksByAccount: Record<string, ExternalCourseLink[]>;
  geminiAuth: GeminiAuthStatus;
  geminiForceOverflow: boolean;
  courseNotebooksByCourse: Record<number, CourseNotebookSummary[]>;
  notebookRecipesById: Record<
    string,
    {
      scope: NotebookScopeSelection;
      recipe: NotebookContentRecipe;
      exportedItemKeys: string[];
    }
  >;
  notebookExportState: NotebookExportRunSnapshot;
  appBuildInfo: AppBuildInfo;
  demoUpdateOverride: UpdateCheckResult | null;
  demoUpdateInstallHandler:
    | ((
        manifestUrl: string,
        onProgress?: (progress: UpdateInstallProgress) => void,
      ) => Promise<void>)
    | null;
}

function createDefaultDemoAppBuildInfo(): AppBuildInfo {
  const host = detectHostPlatform();
  const platformMeta =
    host === "windows"
      ? {
          os: "windows",
          arch: "x86_64",
          platformKey: "windows-x86_64",
          platformLabel: "Windows (x64)",
        }
      : host === "linux"
        ? {
            os: "linux",
            arch: "x86_64",
            platformKey: "linux-x86_64",
            platformLabel: "Linux (x64)",
          }
        : {
            os: "macos",
            arch: "aarch64",
            platformKey: "darwin-aarch64",
            platformLabel: "macOS (Apple Silicon)",
          };

  return {
    version: "0.1.0",
    ...platformMeta,
    isDebug: false,
    releasesUrl: "https://github.com/dedding5351/locker/releases",
    changelogUrl:
      "https://github.com/dedding5351/locker/blob/main/CHANGELOG.md",
    securityPolicyUrl:
      "https://github.com/dedding5351/locker/blob/main/SECURITY.md",
    noticesUrl:
      "https://github.com/dedding5351/locker/blob/main/THIRD_PARTY_NOTICES.md",
  };
}

function createEmptyNotebookExportSnapshot(): NotebookExportRunSnapshot {
  return {
    runId: null,
    courseId: null,
    deliveryMode: null,
    notebookTitle: null,
    status: "idle",
    sourcesDone: 0,
    sourcesTotal: 0,
    activeSourceLabel: null,
    retryWaitSeconds: null,
    webUrls: [],
    localPackPaths: [],
    failedSources: [],
    errorCode: null,
    errorMessage: null,
    startedAt: null,
    finishedAt: null,
  };
}

let activeNotebookExportTimers: Array<ReturnType<typeof setTimeout>> = [];

function clearDemoNotebookExportTimers(): void {
  for (const timer of activeNotebookExportTimers) {
    clearTimeout(timer);
  }
  activeNotebookExportTimers = [];
}

function createEmptyExternalSyncSnapshot(): ExternalSyncRunSnapshot {
  return {
    runId: null,
    status: "idle",
    startedAt: null,
    finishedAt: null,
    platform: null,
    accountId: null,
    accountName: null,
    activeCourseName: null,
    activeItemLabel: null,
    coursesDone: 0,
    coursesTotal: 0,
    itemsDone: 0,
    itemsTotal: 0,
    filesDownloaded: 0,
    submissionsSynced: 0,
    message: null,
    warnings: [],
    summary: null,
    errorMessage: null,
  };
}

let activeExternalSyncTimers: Array<ReturnType<typeof setTimeout>> = [];

function clearDemoExternalSyncTimers(): void {
  for (const timer of activeExternalSyncTimers) {
    clearTimeout(timer);
  }
  activeExternalSyncTimers = [];
}

function isVitestRuntime(): boolean {
  return (
    typeof import.meta !== "undefined" &&
    Boolean(
      (import.meta as unknown as { env?: { VITEST?: unknown; MODE?: string } })
        .env?.VITEST ||
      (import.meta as unknown as { env?: { MODE?: string } }).env?.MODE ===
        "test",
    )
  );
}

const ALLOWED_LAYOUT_TOKENS = new Set([
  "institution",
  "term",
  "term_year",
  "course_code",
  "course_name",
  "category",
  "module",
]);

const ALLOWED_LAYOUT_TOKENS_LABEL = Array.from(ALLOWED_LAYOUT_TOKENS)
  .map((tok) => `{${tok}}`)
  .join(", ");

const WINDOWS_RESERVED_RE = /^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$/i;
const MAX_LAYOUT_SEGMENT_CHARS = 100;

function hasAsciiControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      return true;
    }
  }
  return false;
}

function stripControlCharsToSpace(value: string): string {
  let out = "";
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    out += code < 0x20 || code === 0x7f ? " " : value[i];
  }
  return out;
}

/**
 * Validates a user-supplied custom vault folder template, rejecting empty input,
 * absolute paths / drive prefixes, `..` / `.` traversal segments, illegal filesystem
 * characters, unclosed or stray braces, and unrecognized `{token}` placeholders.
 */
export function validateCustomLayoutTemplate(
  template: string | undefined,
): string {
  const trimmed = (template ?? "").trim();
  if (!trimmed) {
    throw {
      code: "INVALID_INPUT",
      message: "Custom path template cannot be empty.",
    };
  }
  if (
    trimmed.startsWith("/") ||
    trimmed.startsWith("\\") ||
    /^[a-zA-Z]:/.test(trimmed)
  ) {
    throw {
      code: "INVALID_INPUT",
      message:
        "Custom path template must be a relative path (no leading '/' or drive prefix).",
    };
  }
  if (/[<>:"|?*\\]/.test(trimmed) || hasAsciiControlChars(trimmed)) {
    throw {
      code: "INVALID_INPUT",
      message:
        'Custom path template contains illegal filesystem characters (< > : " | ? * \\).',
    };
  }

  const segments = trimmed.split("/");
  const nonEmptySegments: string[] = [];
  for (const rawSeg of segments) {
    const seg = rawSeg.trim();
    if (!seg) continue;
    if (/^\.+$/.test(seg)) {
      throw {
        code: "INVALID_INPUT",
        message:
          "Custom path template cannot contain path traversal segments ('..' or '.').",
      };
    }
    nonEmptySegments.push(seg);
  }
  if (nonEmptySegments.length === 0) {
    throw {
      code: "INVALID_INPUT",
      message: "Custom path template must include at least one folder segment.",
    };
  }

  let inBrace = false;
  let tokenStart = -1;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === "{") {
      if (inBrace) {
        throw {
          code: "INVALID_INPUT",
          message:
            "Custom path template contains nested or unclosed '{' braces.",
        };
      }
      inBrace = true;
      tokenStart = i + 1;
    } else if (ch === "}") {
      if (!inBrace) {
        throw {
          code: "INVALID_INPUT",
          message: "Custom path template contains an unmatched '}' brace.",
        };
      }
      const tokenName = trimmed.slice(tokenStart, i);
      if (!tokenName) {
        throw {
          code: "INVALID_INPUT",
          message: "Custom path template contains an empty '{}' token.",
        };
      }
      if (!ALLOWED_LAYOUT_TOKENS.has(tokenName)) {
        throw {
          code: "INVALID_INPUT",
          message: `Unknown template token '{${tokenName}}'. Allowed tokens: ${ALLOWED_LAYOUT_TOKENS_LABEL}.`,
        };
      }
      inBrace = false;
      tokenStart = -1;
    }
  }
  if (inBrace) {
    throw {
      code: "INVALID_INPUT",
      message: "Custom path template contains an unclosed '{' brace.",
    };
  }

  return trimmed;
}

function sanitizeLayoutSegment(raw: string): string | null {
  const trimmedRaw = raw.trim();
  if (!trimmedRaw || /^\.+$/.test(trimmedRaw)) {
    return null;
  }
  const replaced = stripControlCharsToSpace(trimmedRaw)
    .replace(/[/\\:*?"<>|]/g, " ")
    .replace(/\s+/g, " ")
    .replace(/^[\s.]+|[\s.]+$/g, "");
  if (!replaced) {
    return null;
  }
  const stem = replaced.split(".")[0]?.trim() ?? "";
  const guarded = WINDOWS_RESERVED_RE.test(stem) ? `_${replaced}` : replaced;
  if (guarded.length <= MAX_LAYOUT_SEGMENT_CHARS) {
    return guarded;
  }
  return (
    guarded.slice(0, MAX_LAYOUT_SEGMENT_CHARS).replace(/[\s.]+$/g, "") ||
    "Untitled"
  );
}

function buildLayoutSegments(
  preset: LayoutPreset,
  customTemplate: string | undefined,
  ctx: {
    term: string;
    courseCode: string;
    courseName: string;
    category: string;
    module: string;
    institution?: string;
  },
): string[] {
  const yearMatch = ctx.term.match(/\b(19|20)\d{2}\b/);
  const termYear = yearMatch ? yearMatch[0] : "Undated";
  const rawTemplate =
    preset === "custom"
      ? customTemplate?.trim() || PRESET_TEMPLATES.term_course_category
      : PRESET_TEMPLATES[preset];

  const resolved = rawTemplate
    .replaceAll("\\", "/")
    .replaceAll("{institution}", ctx.institution || "Pacific Tech (Demo)")
    .replaceAll("{term}", ctx.term || "Undated")
    .replaceAll("{term_year}", termYear)
    .replaceAll("{course_code}", ctx.courseCode)
    .replaceAll("{course_name}", ctx.courseName)
    .replaceAll("{category}", ctx.category)
    .replaceAll("{module}", ctx.module || "General");

  const segments: string[] = [];
  for (const part of resolved.split("/")) {
    const clean = sanitizeLayoutSegment(part);
    if (clean) {
      segments.push(clean);
    }
  }
  return segments;
}

function insertIntoTree(
  roots: LayoutPreviewNode[],
  segments: string[],
  isLeafDir = false,
) {
  let list = roots;
  let acc = "";
  segments.forEach((seg, idx) => {
    const isLast = idx === segments.length - 1;
    const isDir = isLast ? isLeafDir : true;
    acc = acc ? `${acc}/${seg}` : seg;
    let existing = list.find((n) => n.name === seg && n.isDir === isDir);
    if (!existing) {
      existing = {
        name: seg,
        relativePath: acc,
        isDir,
        children: [],
      };
      list.push(existing);
    }
    list = existing.children;
  });
}

export function buildSampleLayoutPreview(
  preset: LayoutPreset,
  customTemplate?: string,
): LayoutPreviewNode[] {
  const timeCtx = getDemoTimeContext();
  const roots: LayoutPreviewNode[] = [];
  const samples = [
    {
      term: timeCtx.activeTermName,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      category: "Modules/01 - Memory & Pointers",
      module: "01 - Memory & Pointers",
      leaf: "Week 4 Readings.md",
    },
    {
      term: timeCtx.activeTermName,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      category: "Readings",
      module: "01 - Memory & Pointers/Readings",
      leaf: "attention-is-all-you-need.pdf",
    },
    {
      term: timeCtx.activeTermName,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      category: "Readings",
      module: "01 - Memory & Pointers/Readings",
      leaf: "understanding-memory-hierarchy.md",
    },
    {
      term: timeCtx.activeTermName,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      category: "Assignments/HW 01 - Custom Allocator/My Submission",
      module: "Assignments/HW 01 - Custom Allocator/My Submission",
      leaf: "allocator.c",
    },
    {
      term: timeCtx.activeTermName,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      category: "Assignments/HW 01 - Custom Allocator/My Submission",
      module: "Assignments/HW 01 - Custom Allocator/My Submission",
      leaf: "report.pdf",
    },
    {
      term: timeCtx.pastTermName,
      courseCode: "MATH 240",
      courseName: "Linear Algebra & Proofs",
      category: "Files",
      module: "02 - Eigenvalues",
      leaf: "Spectral_Theorem_Notes.pdf",
    },
  ];

  for (const s of samples) {
    const dirSegments = buildLayoutSegments(preset, customTemplate, s);
    insertIntoTree(roots, [...dirSegments, s.leaf], false);
  }
  return roots;
}

const ALLOCATOR_C_SOURCE = `#include <stddef.h>
#include <stdint.h>
#include <string.h>

/*
 * CS 101 — HW 01: Segregated Free List Memory Allocator
 * Supports immediate boundary-tag coalescing and 16-byte alignment.
 */
typedef struct block_header {
    size_t size_and_flags;
    struct block_header *next_free;
    struct block_header *prev_free;
} block_header_t;

#define ALIGNMENT 16UL
#define ALLOC_FLAG 1UL

static inline size_t align_up(size_t size) {
    return (size + (ALIGNMENT - 1UL)) & ~(ALIGNMENT - 1UL);
}

static inline size_t block_size(const block_header_t *hdr) {
    return hdr->size_and_flags & ~ALLOC_FLAG;
}

static inline int is_allocated(const block_header_t *hdr) {
    return (hdr->size_and_flags & ALLOC_FLAG) != 0;
}

void *coalesce(block_header_t *blk, block_header_t *next_blk) {
    if (next_blk && !is_allocated(next_blk)) {
        size_t combined = block_size(blk) + block_size(next_blk);
        blk->size_and_flags = combined;
    }
    return blk;
}
`;

const BENCHMARKS_CSV = `algorithm,matrix_size,runtime_ms,l1_miss_rate,memory_mb
naive_matmul,512,184.2,14.8%,6.0
blocked_matmul,512,41.6,2.1%,6.1
naive_matmul,1024,1690.5,19.4%,24.0
blocked_matmul,1024,312.8,2.6%,24.2
strassen_hybrid,1024,264.1,3.0%,31.5
`;

const WEEK_4_HTML_SNAPSHOT = `<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <style>
    body { font-family: -apple-system, BlinkMacSystemFont, sans-serif; color: #131a29; line-height: 1.65; padding: 24px; margin: 0; background: #ffffff; }
    h1 { font-size: 22px; margin-top: 0; }
    .callout { background: #eef2f8; border-left: 4px solid #3b5bdb; padding: 12px 16px; border-radius: 8px; margin: 16px 0; }
    table { width: 100%; border-collapse: collapse; margin: 16px 0; font-size: 14px; }
    th, td { border: 1px solid #dbe2ef; padding: 8px 12px; text-align: left; }
    th { background: #f6f8fc; }
    a { color: #3b5bdb; font-weight: 500; }
  </style>
</head>
<body>
  <h1>Week 4 Readings — Virtual Memory &amp; Attention Systems</h1>
  <div class="callout">
    <strong>Before Thursday Seminar:</strong> Read the lecture slides and at least one systems reading below. Bring two questions to discussion.
  </div>
  <table>
    <thead>
      <tr><th>Type</th><th>Reading</th><th>Estimated Time</th></tr>
    </thead>
    <tbody>
      <tr>
        <td>Canvas Slides</td>
        <td><a href="#" data-locker-kind="file" data-locker-id="file:5002">Lecture 04 — Virtual Memory &amp; Page Tables (PDF)</a></td>
        <td>20 min</td>
      </tr>
      <tr>
        <td>External Paper</td>
        <td><a href="#" data-locker-kind="article" data-locker-id="res:attention-pdf">Attention Is All You Need (arXiv PDF)</a></td>
        <td>35 min</td>
      </tr>
      <tr>
        <td>Web Article</td>
        <td><a href="#" data-locker-kind="article" data-locker-id="res:memory-hierarchy">Understanding the Modern Memory Hierarchy</a></td>
        <td>8 min</td>
      </tr>
      <tr>
        <td>Journal (SSO)</td>
        <td><a href="#" data-locker-kind="bookmark" data-locker-id="res:acm-locked">ACM Queue: Cache-Conscious Algorithms</a></td>
        <td>15 min</td>
      </tr>
      <tr>
        <td>Recorded Lecture</td>
        <td><a href="#" data-locker-kind="bookmark" data-locker-id="res:panopto-w4">Week 4 Recorded Lecture — Page Tables (Panopto)</a></td>
        <td>50 min</td>
      </tr>
    </tbody>
  </table>
</body>
</html>`;

const MEMORY_ARTICLE_HTML_SNAPSHOT = `<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <style>
    body { font-family: -apple-system, BlinkMacSystemFont, sans-serif; color: #131a29; line-height: 1.7; padding: 24px; margin: 0; background: #ffffff; max-width: 720px; }
    h1 { font-size: 22px; margin-top: 0; }
    code { background: #eef2f8; padding: 2px 6px; border-radius: 5px; font-family: monospace; }
  </style>
</head>
<body>
  <h1>Understanding the Modern Memory Hierarchy</h1>
  <p><em>Archived cleanly from systems-notes.edu · 8 min read</em></p>
  <p>Modern CPUs bridge a 300x latency chasm between register access (~0.3 ns) and DRAM (~100 ns) through multi-level SRAM caches (L1, L2, L3) and hardware prefetchers.</p>
  <h2>Spatial vs. Temporal Locality</h2>
  <p>Iterating across contiguous rows in C maximizes <strong>spatial locality</strong> because each 64-byte cache line brings neighboring elements into L1 before they are requested.</p>
</body>
</html>`;

function createInitialState(): DemoState {
  const timeCtx = getDemoTimeContext();
  const {
    activeTermName,
    activeTermId,
    activeStartAt,
    activeEndAt,
    pastTermName,
    pastTermId,
    pastStartAt,
    pastEndAt,
    twoHoursAgo,
    yesterday,
  } = timeCtx;

  const courses: CourseSummary[] = [
    {
      id: 101,
      canvasCourseId: 101,
      institutionId: "demo-univ",
      institutionName: "Pacific Tech (Demo)",
      institutionBaseUrl: "https://canvas.demo.edu",
      courseCode: "CS 101",
      name: "Intro to Systems",
      termId: activeTermId,
      termName: activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: activeStartAt,
      endAt: activeEndAt,
      instructorNames: ["Prof. Elena Vance", "TA Marcus Chen"],
      accentHue: 225,
      selectedForSync: true,
      syncStatus: "synced",
      lastSyncedAt: twoHoursAgo,
      modulesCount: 2,
      filesCount: 3,
      linkedResourcesCount: 4,
      assignmentsCount: 3,
      submissionsCount: 2,
      postsCount: 2,
      autoSyncPolicy: "auto",
      activityStatus: "active_today",
      activityReason: "Current term",
      autoSyncEligible: true,
    },
    {
      id: 204,
      canvasCourseId: 204,
      institutionId: "demo-univ",
      institutionName: "Pacific Tech (Demo)",
      institutionBaseUrl: "https://canvas.demo.edu",
      courseCode: "PHIL 204",
      name: "Epistemology & Ethics",
      termId: activeTermId,
      termName: activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: activeStartAt,
      endAt: activeEndAt,
      instructorNames: ["Dr. Julian Thorne"],
      accentHue: 285,
      selectedForSync: true,
      syncStatus: "partial",
      lastSyncedAt: twoHoursAgo,
      modulesCount: 1,
      filesCount: 2,
      linkedResourcesCount: 1,
      assignmentsCount: 1,
      submissionsCount: 1,
      postsCount: 1,
      autoSyncPolicy: "auto",
      activityStatus: "active_today",
      activityReason: "Current term",
      autoSyncEligible: true,
    },
    {
      id: 240,
      canvasCourseId: 240,
      institutionId: "demo-univ",
      institutionName: "Pacific Tech (Demo)",
      institutionBaseUrl: "https://canvas.demo.edu",
      courseCode: "MATH 240",
      name: "Linear Algebra & Proofs",
      termId: pastTermId,
      termName: pastTermName,
      enrollmentState: "completed",
      workflowState: "completed",
      startAt: pastStartAt,
      endAt: pastEndAt,
      instructorNames: ["Prof. Priya Nair"],
      accentHue: 175,
      selectedForSync: true,
      syncStatus: "synced",
      lastSyncedAt: yesterday,
      modulesCount: 1,
      filesCount: 2,
      linkedResourcesCount: 0,
      assignmentsCount: 1,
      submissionsCount: 1,
      postsCount: 1,
      autoSyncPolicy: "auto",
      activityStatus: "archived",
      activityReason: "Concluded course",
      autoSyncEligible: false,
    },
  ];

  // Linked resources (deep-harvested readings)
  const resAttention: LinkedResourceSummary = {
    id: "res:attention-pdf",
    courseId: 101,
    originalUrl: "https://arxiv.org/pdf/1706.03762.pdf",
    finalUrl: "https://arxiv.org/pdf/1706.03762.pdf",
    title: "Attention Is All You Need",
    anchorText: "Attention Is All You Need (arXiv PDF)",
    domain: "arxiv.org",
    tier: "external_file",
    status: "downloaded",
    contentType: "application/pdf",
    sizeBytes: 2_215_244,
    localPath: `${activeTermName}/CS 101 - Intro to Systems/Readings/attention-is-all-you-need.pdf`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    httpStatus: 200,
    errorMessage: null,
    fetchedAt: twoHoursAgo,
  };

  const resMemoryArticle: LinkedResourceSummary = {
    id: "res:memory-hierarchy",
    courseId: 101,
    originalUrl: "https://systems-notes.edu/articles/memory-hierarchy",
    finalUrl: "https://systems-notes.edu/articles/memory-hierarchy",
    title: "Understanding the Modern Memory Hierarchy",
    anchorText: "Understanding Memory Hierarchy",
    domain: "systems-notes.edu",
    tier: "web_article",
    status: "archived",
    contentType: "text/html",
    sizeBytes: 18_420,
    localPath: `${activeTermName}/CS 101 - Intro to Systems/Readings/understanding-memory-hierarchy.md`,
    assetUrl: null,
    snapshotAssetUrl: `data:text/html;charset=utf-8,${encodeURIComponent(MEMORY_ARTICLE_HTML_SNAPSHOT)}`,
    readingTimeMin: 8,
    httpStatus: 200,
    errorMessage: null,
    fetchedAt: twoHoursAgo,
  };

  const resAcmLocked: LinkedResourceSummary = {
    id: "res:acm-locked",
    courseId: 101,
    originalUrl: "https://dl.acm.org/doi/10.1145/cache-conscious-algorithms",
    finalUrl: "https://dl.acm.org/action/ssostart",
    title: "ACM Queue: Cache-Conscious Algorithms",
    anchorText: "ACM Queue: Cache-Conscious Algorithms",
    domain: "dl.acm.org",
    tier: "bookmark",
    status: "auth_required",
    contentType: "text/html",
    sizeBytes: null,
    localPath: null,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    httpStatus: 403,
    errorMessage: "Institutional SSO or library login required (not bypassed).",
    fetchedAt: twoHoursAgo,
  };

  const resPanopto: LinkedResourceSummary = {
    id: "res:panopto-w4",
    courseId: 101,
    originalUrl:
      "https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123",
    finalUrl: null,
    title: "Week 4 Recorded Lecture — Page Tables",
    anchorText: "Week 4 Recorded Lecture (Panopto)",
    domain: "school.hosted.panopto.com",
    tier: "bookmark",
    status: "streaming_embed",
    contentType: null,
    sizeBytes: null,
    localPath: null,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    httpStatus: null,
    errorMessage: "Streaming lecture platform — open in browser to watch.",
    fetchedAt: twoHoursAgo,
  };

  const resSepEpistemology: LinkedResourceSummary = {
    id: "res:sep-epistemology",
    courseId: 204,
    originalUrl: "https://plato.stanford.edu/entries/epistemology/",
    finalUrl: "https://plato.stanford.edu/entries/epistemology/",
    title: "Stanford Encyclopedia of Philosophy: Epistemology",
    anchorText: "SEP — Epistemology",
    domain: "plato.stanford.edu",
    tier: "web_article",
    status: "archived",
    contentType: "text/html",
    sizeBytes: 42_100,
    localPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Readings/sep-epistemology.md`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: 14,
    httpStatus: 200,
    errorMessage: null,
    fetchedAt: twoHoursAgo,
  };

  // Canvas native files
  const csFile5001: LibraryItem = {
    id: "file:5001",
    courseId: 101,
    source: "canvas_file",
    title: "Lecture 01 — Memory & Pointers Slides",
    filename: "Lecture_01_Slides.pdf",
    contentType: "application/pdf",
    category: "slides",
    sizeBytes: 1_840_120,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/101/files/5001",
    localPath: `${activeTermName}/CS 101 - Intro to Systems/Files/Lecture_01_Slides.pdf`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "files_api",
    updatedAt: twoHoursAgo,
  };

  const csFile5002: LibraryItem = {
    id: "file:5002",
    courseId: 101,
    source: "canvas_file",
    title: "Lecture 04 — Virtual Memory & Page Tables",
    filename: "Lecture_04_Virtual_Memory.pdf",
    contentType: "application/pdf",
    category: "pdfs",
    sizeBytes: 2_516_582,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/101/files/5002",
    localPath: `${activeTermName}/CS 101 - Intro to Systems/Files/Lecture_04_Virtual_Memory.pdf`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "html_link",
    updatedAt: twoHoursAgo,
  };

  const csFile5003: LibraryItem = {
    id: "file:5003",
    courseId: 101,
    source: "canvas_file",
    title: "Cache Benchmark Results (CSV)",
    filename: "dataset_benchmarks.csv",
    contentType: "text/csv",
    category: "code_data",
    sizeBytes: 312,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/101/files/5003",
    localPath: `${activeTermName}/CS 101 - Intro to Systems/Files/dataset_benchmarks.csv`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "files_api",
    updatedAt: twoHoursAgo,
  };

  const philFile9001: LibraryItem = {
    id: "file:9001",
    courseId: 204,
    source: "canvas_file",
    title: "Kant — Critique of Pure Reason (Excerpt)",
    filename: "Kant_Critique_Excerpt.pdf",
    contentType: "application/pdf",
    category: "pdfs",
    sizeBytes: 940_210,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/204/files/9001",
    localPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Files/Kant_Critique_Excerpt.pdf`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "html_link",
    updatedAt: twoHoursAgo,
  };

  const philFile9002: LibraryItem = {
    id: "file:9002",
    courseId: 204,
    source: "canvas_file",
    title: "Seminar Discussion Prompts.docx",
    filename: "Seminar_Discussion_Prompts.docx",
    contentType:
      "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    category: "documents",
    sizeBytes: 64_512,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/204/files/9002",
    localPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Files/Seminar_Discussion_Prompts.docx`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "module",
    updatedAt: twoHoursAgo,
  };

  const mathFile7001: LibraryItem = {
    id: "file:7001",
    courseId: 240,
    source: "canvas_file",
    title: "Spectral Theorem & Orthogonal Diagonalization",
    filename: "Spectral_Theorem_Notes.pdf",
    contentType: "application/pdf",
    category: "pdfs",
    sizeBytes: 1_420_000,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/240/files/7001",
    localPath: `${pastTermName}/MATH 240 - Linear Algebra & Proofs/Files/Spectral_Theorem_Notes.pdf`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "files_api",
    updatedAt: yesterday,
  };

  const mathFile7002: LibraryItem = {
    id: "file:7002",
    courseId: 240,
    source: "canvas_file",
    title: "Singular Value Decomposition Deck",
    filename: "SVD_Lecture_Deck.pptx",
    contentType:
      "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    category: "slides",
    sizeBytes: 3_120_000,
    status: "downloaded",
    domain: null,
    originalUrl: "https://canvas.demo.edu/courses/240/files/7002",
    localPath: `${pastTermName}/MATH 240 - Linear Algebra & Proofs/Files/SVD_Lecture_Deck.pptx`,
    assetUrl: null,
    snapshotAssetUrl: null,
    readingTimeMin: null,
    discoveredVia: "files_api",
    updatedAt: yesterday,
  };

  const filesByCourse: Record<number, DemoFileEntry[]> = {
    101: [
      {
        item: csFile5001,
        extractedText:
          "Pointer arithmetic, stack frames, virtual address layout, and heap fragmentation basics.",
      },
      {
        item: csFile5002,
        extractedText:
          "Multi-level page tables, TLB shootdowns, demand paging, and virtual memory translation lookaside buffers.",
      },
      {
        item: csFile5003,
        extractedText: BENCHMARKS_CSV,
      },
    ],
    204: [
      {
        item: philFile9001,
        extractedText:
          "Synthetic a priori judgments, transcendental aesthetic, and the structure of empirical knowledge.",
      },
      {
        item: philFile9002,
        extractedText:
          "Gettier counterexamples, justified true belief, reliabilism, and epistemic virtue.",
      },
    ],
    240: [
      {
        item: mathFile7001,
        extractedText:
          "Every real symmetric matrix admits an orthonormal eigenbasis. Spectral decomposition theorem.",
      },
      {
        item: mathFile7002,
        extractedText:
          "Singular value decomposition, low-rank matrix approximation, Eckart-Young theorem.",
      },
    ],
  };

  const linkedResourcesById: Record<string, LinkedResourceDetail> = {
    [resAttention.id]: {
      resource: resAttention,
      bodyMarkdown:
        "Extracted searchable text: We propose the Transformer architecture relying entirely on scaled dot-product attention and multi-head self-attention mechanisms.",
      referencedBy: [
        {
          sourceKind: "page",
          sourceId: "101:week-4-readings",
          title: "Week 4 Readings",
        },
      ],
    },
    [resMemoryArticle.id]: {
      resource: resMemoryArticle,
      bodyMarkdown: `# Understanding the Modern Memory Hierarchy

*Archived cleanly from systems-notes.edu · 8 min read*

Modern CPUs bridge a 300x latency chasm between register access (~0.3 ns) and DRAM (~100 ns) through multi-level SRAM caches (L1, L2, L3) and hardware prefetchers.

## Spatial vs. Temporal Locality

Iterating across contiguous rows in C maximizes **spatial locality** because each 64-byte cache line brings neighboring elements into L1 before they are requested.

\`\`\`c
for (int i = 0; i < N; i++) {
  for (int j = 0; j < N; j++) {
    sum += matrix[i][j]; // Row-major stride = 1
  }
}
\`\`\`

## Key Takeaways
- Keep hot working sets inside L2 cache (~256 KB–1 MB per core).
- Avoid pointer chasing across fragmented heap pages.
- Profile TLB misses alongside L1/L3 cache misses using \`perf stat\`.`,
      referencedBy: [
        {
          sourceKind: "page",
          sourceId: "101:week-4-readings",
          title: "Week 4 Readings",
        },
      ],
    },
    [resAcmLocked.id]: {
      resource: resAcmLocked,
      bodyMarkdown: null,
      referencedBy: [
        {
          sourceKind: "page",
          sourceId: "101:week-4-readings",
          title: "Week 4 Readings",
        },
      ],
    },
    [resPanopto.id]: {
      resource: resPanopto,
      bodyMarkdown: null,
      referencedBy: [
        {
          sourceKind: "page",
          sourceId: "101:week-4-readings",
          title: "Week 4 Readings",
        },
      ],
    },
    [resSepEpistemology.id]: {
      resource: resSepEpistemology,
      bodyMarkdown: `# Epistemology (Stanford Encyclopedia of Philosophy)

Epistemology is the study of knowledge and justified belief. As the study of knowledge, epistemology is concerned with the necessary and sufficient conditions of knowledge, its sources, its structure, and its limits.

## Foundationalism vs. Coherentism
- **Foundationalism** holds that basic beliefs justify non-basic beliefs without circularity.
- **Coherentism** argues that justification arises from mutual support across a web of beliefs.`,
      referencedBy: [
        {
          sourceKind: "page",
          sourceId: "204:week-2-readings",
          title: "Week 2 — Theories of Justification",
        },
      ],
    },
  };

  const pagesById: Record<string, PageDetail> = {
    "101:week-4-readings": {
      id: "101:week-4-readings",
      courseId: 101,
      canvasPageId: 4001,
      slug: "week-4-readings",
      title: "Week 4 Readings",
      htmlUrl: "https://canvas.demo.edu/courses/101/pages/week-4-readings",
      updatedAt: twoHoursAgo,
      localMdPath: `${activeTermName}/CS 101 - Intro to Systems/Modules/02 - Virtual Memory & Readings/Week 4 Readings.md`,
      snapshotPath: ".locker/snapshots/pages/101/week-4-readings.html",
      snapshotAssetUrl: `data:text/html;charset=utf-8,${encodeURIComponent(WEEK_4_HTML_SNAPSHOT)}`,
      bodyMarkdown: `# Week 4 Readings — Virtual Memory & Attention Systems

> **Before Thursday Seminar:** Read the lecture slides and at least one systems reading below. Bring two questions to discussion.

### Required & Supplemental Materials
1. **Lecture Slides:** [Lecture 04 — Virtual Memory & Page Tables](locker://file/file:5002)
2. **External Paper (arXiv):** [Attention Is All You Need](locker://resource/res:attention-pdf)
3. **Public Systems Guide:** [Understanding the Modern Memory Hierarchy](locker://resource/res:memory-hierarchy)
4. **Journal Article (University SSO):** [ACM Queue: Cache-Conscious Algorithms](https://dl.acm.org/doi/10.1145/cache-conscious-algorithms) *(Auth required)*
5. **Recorded Lecture:** [Week 4 Recorded Lecture — Page Tables (Panopto)](https://school.hosted.panopto.com/Panopto/Pages/Viewer.aspx?id=123) *(Streaming embed)*

### Study Questions
- How does a 4-level page table keep per-process page table memory sparse?
- Why do **Transformer self-attention** layers become memory-bandwidth bound for long sequences?`,
      isFrontPage: false,
      referencedResources: [
        resAttention,
        resMemoryArticle,
        resAcmLocked,
        resPanopto,
      ],
      referencedFiles: [csFile5002],
    },
    "204:week-2-readings": {
      id: "204:week-2-readings",
      courseId: 204,
      canvasPageId: 4002,
      slug: "week-2-readings",
      title: "Week 2 — Theories of Justification",
      htmlUrl: "https://canvas.demo.edu/courses/204/pages/week-2-readings",
      updatedAt: twoHoursAgo,
      localMdPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Modules/01 - Justification/Week 2 - Theories of Justification.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      bodyMarkdown: `# Week 2 — Theories of Justification

Please read the excerpt from Kant and the Stanford Encyclopedia overview before seminar:

- [Kant — Critique of Pure Reason (Excerpt)](locker://file/file:9001)
- [Stanford Encyclopedia of Philosophy: Epistemology](locker://resource/res:sep-epistemology)`,
      isFrontPage: true,
      referencedResources: [resSepEpistemology],
      referencedFiles: [philFile9001],
    },
  };

  const modulesByCourse: Record<number, ModuleWithItems[]> = {
    101: [
      {
        id: 301,
        courseId: 101,
        name: "01 - Memory & Pointers",
        position: 1,
        published: true,
        items: [
          {
            id: 3011,
            moduleId: 301,
            courseId: 101,
            title: "Core Lectures & Lab Materials",
            itemType: "SubHeader",
            position: 1,
            indent: 0,
            contentId: null,
            pageUrl: null,
            pageId: null,
            externalUrl: null,
            linkedResourceId: null,
            localStatus: null,
            contentType: null,
            localPath: null,
            assetUrl: null,
          },
          {
            id: 3012,
            moduleId: 301,
            courseId: 101,
            title: "Lecture 01 — Memory & Pointers Slides",
            itemType: "File",
            position: 2,
            indent: 1,
            contentId: 5001,
            pageUrl: null,
            pageId: null,
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "downloaded",
            contentType: "application/pdf",
            localPath: csFile5001.localPath,
            assetUrl: null,
          },
          {
            id: 3013,
            moduleId: 301,
            courseId: 101,
            title: "HW 01 — Custom Memory Allocator",
            itemType: "Assignment",
            position: 3,
            indent: 1,
            contentId: 1001,
            pageUrl: null,
            pageId: null,
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "graded",
            contentType: null,
            localPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/Assignment.md`,
            assetUrl: null,
          },
        ],
      },
      {
        id: 302,
        courseId: 101,
        name: "02 - Virtual Memory & Readings",
        position: 2,
        published: true,
        items: [
          {
            id: 3021,
            moduleId: 302,
            courseId: 101,
            title: "Week 4 Readings",
            itemType: "Page",
            position: 1,
            indent: 0,
            contentId: 4001,
            pageUrl: "week-4-readings",
            pageId: "101:week-4-readings",
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "saved",
            contentType: "text/markdown",
            localPath: pagesById["101:week-4-readings"].localMdPath,
            assetUrl: null,
          },
          {
            id: 3022,
            moduleId: 302,
            courseId: 101,
            title: "Understanding the Modern Memory Hierarchy",
            itemType: "ExternalUrl",
            position: 2,
            indent: 1,
            contentId: null,
            pageUrl: null,
            pageId: null,
            externalUrl: resMemoryArticle.originalUrl,
            linkedResourceId: resMemoryArticle.id,
            localStatus: "archived",
            contentType: "text/html",
            localPath: resMemoryArticle.localPath,
            assetUrl: null,
          },
          {
            id: 3023,
            moduleId: 302,
            courseId: 101,
            title: "Final Project Ideas",
            itemType: "Discussion",
            position: 3,
            indent: 1,
            contentId: 8002,
            pageUrl: null,
            pageId: null,
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "saved",
            contentType: null,
            localPath: `${activeTermName}/CS 101 - Intro to Systems/Posts/Discussions/Final Project Ideas.md`,
            assetUrl: null,
          },
        ],
      },
    ],
    204: [
      {
        id: 303,
        courseId: 204,
        name: "01 - Foundations of Epistemology",
        position: 1,
        published: true,
        items: [
          {
            id: 3031,
            moduleId: 303,
            courseId: 204,
            title: "Week 2 — Theories of Justification",
            itemType: "Page",
            position: 1,
            indent: 0,
            contentId: 4002,
            pageUrl: "week-2-readings",
            pageId: "204:week-2-readings",
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "saved",
            contentType: "text/markdown",
            localPath: pagesById["204:week-2-readings"].localMdPath,
            assetUrl: null,
          },
          {
            id: 3032,
            moduleId: 303,
            courseId: 204,
            title: "Seminar Discussion Prompts.docx",
            itemType: "File",
            position: 2,
            indent: 1,
            contentId: 9002,
            pageUrl: null,
            pageId: null,
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "downloaded",
            contentType: philFile9002.contentType,
            localPath: philFile9002.localPath,
            assetUrl: null,
          },
        ],
      },
    ],
    240: [
      {
        id: 304,
        courseId: 240,
        name: "01 - Eigenvalues & Spectral Theory",
        position: 1,
        published: true,
        items: [
          {
            id: 3041,
            moduleId: 304,
            courseId: 240,
            title: "Spectral Theorem & Orthogonal Diagonalization",
            itemType: "File",
            position: 1,
            indent: 0,
            contentId: 7001,
            pageUrl: null,
            pageId: null,
            externalUrl: null,
            linkedResourceId: null,
            localStatus: "downloaded",
            contentType: "application/pdf",
            localPath: mathFile7001.localPath,
            assetUrl: null,
          },
        ],
      },
    ],
  };

  const hw1GradescopeFeedbackPath = `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/Gradescope Feedback.md`;
  const hw1GradescopeFeedbackMd = `# Gradescope Feedback — HW 01 — Custom Memory Allocator

- **Score:** 95 / 100
- **Submitted:** ${timeCtx.hw1SubmittedAt}
- **Platform:** Gradescope (Course #45101)

## Rubric Breakdown

- **Memory Safety & Trace Correctness:** +50 pts (all 12 traces clean under Valgrind)
- **Space Utilization & Throughput:** +25 / 30 pts (94.1% utilization; minor memcpy overhead on 16-byte realloc growth)
- **Design Report & Analysis:** +20 pts (clear coalescing invariant proofs)

## Autograder Summary

Passed 3/4 automated suites (95/100 total automated + manual score).`;

  const assignmentsById: Record<number, AssignmentDetail> = {
    1001: {
      id: 1001,
      courseId: 101,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      name: "HW 01 — Custom Memory Allocator",
      htmlUrl: "https://canvas.demo.edu/courses/101/assignments/1001",
      dueAt: timeCtx.hw1DueAt,
      pointsPossible: 100,
      submissionTypes: ["online_upload"],
      updatedAt: twoHoursAgo,
      localMdPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/Assignment.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      descriptionMd: `Implement a 64-bit dynamic memory allocator in C (\`mm_malloc\`, \`mm_free\`, \`mm_realloc\`) using segregated free lists and immediate boundary-tag coalescing.

### Deliverables
- Upload your cleanly documented \`allocator.c\` implementation.
- Upload a 2-page PDF performance writeup (\`report.pdf\`) analyzing throughput and heap utilization across trace benchmarks.`,
      rubric: [
        {
          id: "crit-1",
          description: "Correctness & Alignment",
          longDescription:
            "Passes all trace tests with 16-byte alignment and zero overlaps.",
          points: 50,
          ratings: [
            {
              id: "r-1a",
              description: "Full Credit",
              longDescription: "All traces pass with Valgrind clean.",
              points: 50,
            },
            {
              id: "r-1b",
              description: "Minor Edge Case",
              longDescription: "1-2 stress traces fail.",
              points: 35,
            },
          ],
          earnedPoints: 50,
          earnedRatingId: "r-1a",
          comments: "Zero memory leaks across all 12 benchmark traces.",
        },
        {
          id: "crit-2",
          description: "Utilization & Coalescing",
          longDescription:
            "Achieves > 74% space utilization via segregated lists.",
          points: 30,
          ratings: [
            {
              id: "r-2a",
              description: "Exemplary (>78%)",
              longDescription: null,
              points: 30,
            },
            {
              id: "r-2b",
              description: "Proficient (70-78%)",
              longDescription: null,
              points: 25,
            },
          ],
          earnedPoints: 25,
          earnedRatingId: "r-2b",
          comments:
            "Strong utilization (94.1%); minor extra memcpy on 16-byte realloc bursts.",
        },
        {
          id: "crit-3",
          description: "Written Performance Report",
          longDescription:
            "Clear graphs, latency breakdown, and design trade-offs.",
          points: 20,
          ratings: [
            {
              id: "r-3a",
              description: "Thorough Analysis",
              longDescription: null,
              points: 20,
            },
          ],
          earnedPoints: 20,
          earnedRatingId: "r-3a",
          comments: "Excellent profiling breakdown!",
        },
      ],
      submission: {
        id: 91001,
        assignmentId: 1001,
        courseId: 101,
        attempt: 2,
        workflowState: "graded",
        submissionType: "online_upload",
        submittedAt: timeCtx.hw1SubmittedAt,
        gradedAt: timeCtx.hw1GradedAt,
        score: 95,
        grade: "A",
        late: false,
        missing: false,
        bodyHtml: null,
        bodyMd: null,
        submittedUrl: null,
        feedbackMdPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/Feedback.md`,
        attachments: [
          {
            id: 71001,
            submissionId: 91001,
            assignmentId: 1001,
            courseId: 101,
            displayName: "allocator.c",
            filename: "allocator.c",
            contentType: "text/x-c",
            sizeBytes: ALLOCATOR_C_SOURCE.length,
            sourceUrl: "https://canvas.demo.edu/files/71001",
            localPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/allocator.c`,
            assetUrl: null,
            downloadStatus: "downloaded",
            errorMessage: null,
          },
          {
            id: 71002,
            submissionId: 91001,
            assignmentId: 1001,
            courseId: 101,
            displayName: "report.pdf",
            filename: "report.pdf",
            contentType: "application/pdf",
            sizeBytes: 428_900,
            sourceUrl: "https://canvas.demo.edu/files/71002",
            localPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/report.pdf`,
            assetUrl: null,
            downloadStatus: "downloaded",
            errorMessage: null,
          },
        ],
        comments: [
          {
            id: 61001,
            submissionId: 91001,
            authorName: "TA Marcus Chen",
            authorId: 502,
            createdAt: timeCtx.hw1GradedAt,
            commentText:
              "Super clean boundary-tag invariants and helper inline functions in allocator.c. Great job documenting the coalescing cases in report.pdf!",
          },
          {
            id: 61002,
            submissionId: 91001,
            authorName: "Prof. Elena Vance",
            authorId: 501,
            createdAt: timeCtx.hw1ProfCommentAt,
            commentText:
              "Top 10% throughput in the section. Consider comparing best-fit vs first-fit search depth if you extend this for your final project.",
          },
        ],
      },
      externalPlatform: "gradescope",
      externalToolUrl:
        "https://www.gradescope.com/courses/45101/assignments/8801",
      externalSubmissions: [
        {
          id: "demo-gs-sub-cs101-hw1",
          courseId: 101,
          assignmentId: 1001,
          platform: "gradescope",
          externalAssignmentId: "8801",
          externalSubmissionId: "992104",
          title: "HW 01 — Custom Memory Allocator",
          sourceUrl:
            "https://www.gradescope.com/courses/45101/assignments/8801/submissions/992104",
          status: "graded",
          score: 95,
          maxScore: 100,
          submittedAt: timeCtx.hw1SubmittedAt,
          rubricJson: JSON.stringify({
            items: [
              {
                id: "gs-r1",
                questionTitle: "Q1: Segregated Free-List Correctness",
                description:
                  "All 12 traces pass with zero Valgrind leaks or overlaps",
                weight: 50,
                applied: true,
              },
              {
                id: "gs-r2",
                questionTitle: "Q2: Realloc In-Place Optimization",
                description:
                  "Extra memcpy when expanding 16-byte blocks in place",
                weight: -5,
                applied: true,
                comment:
                  "Check next free block size before allocating a new chunk.",
              },
              {
                id: "gs-r3",
                questionTitle: "Q3: Benchmark & Design Report",
                description:
                  "Clear coalescing invariants and utilization analysis",
                weight: 20,
                applied: true,
              },
            ],
            comments: [
              "Clean segregated bin indexing and zero Valgrind warnings. Great benchmark methodology!",
            ],
          }),
          autograderJson: JSON.stringify({
            score: 95,
            max_score: 100,
            output:
              "Compiled allocator.c with -Wall -Wextra -O2 (0 warnings). Ran 12 stress traces.",
            tests: [
              {
                name: "test_segregated_bins",
                score: 25,
                max_score: 25,
                status: "passed",
                output:
                  "All 14 power-of-two size classes balanced under random trace.",
              },
              {
                name: "test_boundary_coalescing",
                score: 25,
                max_score: 25,
                status: "passed",
                output:
                  "Immediate coalescing verified across 4-way merge cases.",
              },
              {
                name: "test_realloc_in_place_growth",
                score: 25,
                max_score: 30,
                status: "failed",
                output:
                  "Throughput 18.4 Mops/s (16B realloc triggered extra copy).",
              },
              {
                name: "test_valgrind_zero_leaks",
                score: 20,
                max_score: 20,
                status: "passed",
                output: "0 bytes lost, 0 invalid reads/writes.",
              },
            ],
          }),
          regradesJson: JSON.stringify([
            {
              id: "gs-regrade-1",
              questionTitle: "Q3: Benchmark & Design Report",
              status: "resolved",
              studentComment:
                "Coalescing proof for adjacent free blocks is included in Section 1 of the report PDF.",
              staffResponse:
                "Confirmed — full 20/20 awarded for the design report.",
              createdAt: timeCtx.hw1GradedAt,
            },
          ]),
          feedbackMdPath: hw1GradescopeFeedbackPath,
          files: [
            {
              id: "demo-gs-file-cs101-hw1-graded",
              externalSubmissionId: "demo-gs-sub-cs101-hw1",
              fileRole: "graded_pdf",
              displayName: "Graded Copy.pdf",
              filename: "Graded Copy.pdf",
              contentType: "application/pdf",
              sizeBytes: 548_200,
              localPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/Gradescope/Graded Copy.pdf`,
              assetUrl: null,
              downloadStatus: "downloaded",
            },
            {
              id: "demo-gs-file-cs101-hw1-orig",
              externalSubmissionId: "demo-gs-sub-cs101-hw1",
              fileRole: "original_pdf",
              displayName: "Original.pdf",
              filename: "Original.pdf",
              contentType: "application/pdf",
              sizeBytes: 412_800,
              localPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/Gradescope/Original.pdf`,
              assetUrl: null,
              downloadStatus: "downloaded",
            },
          ],
        },
      ],
      referencedResources: [],
      referencedFiles: [],
    },
    1002: {
      id: 1002,
      courseId: 101,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      name: "Lab 02 — Cache Locality Essay",
      htmlUrl: "https://canvas.demo.edu/courses/101/assignments/1002",
      dueAt: timeCtx.lab2DueAt,
      pointsPossible: 50,
      submissionTypes: ["online_text_entry"],
      updatedAt: twoHoursAgo,
      localMdPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/Lab 02 - Cache Locality Essay/Assignment.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      descriptionMd:
        "Write a concise 400-word analysis explaining why tiled matrix multiplication reduced L1 cache misses from 19.4% to 2.6% in your benchmark runs.",
      rubric: [],
      submission: {
        id: 91002,
        assignmentId: 1002,
        courseId: 101,
        attempt: 1,
        workflowState: "graded",
        submissionType: "online_text_entry",
        submittedAt: timeCtx.lab2SubmittedAt,
        gradedAt: timeCtx.lab2GradedAt,
        score: 48,
        grade: "A",
        late: false,
        missing: false,
        bodyHtml:
          "<p>By partitioning the 1024x1024 matrix into 32x32 tiles, each active sub-block fits comfortably within the 32 KB L1 data cache, turning repeated column accesses from DRAM stalls into L1 hits.</p>",
        bodyMd:
          "By partitioning the `1024x1024` matrix into `32x32` tiles, each active sub-block fits comfortably within the 32 KB L1 data cache, turning repeated column accesses from DRAM stalls into L1 hits.\n\nWe observed a **5.4x speedup** (1690.5 ms → 312.8 ms) with L1 miss rate dropping from 19.4% to 2.6%.",
        submittedUrl: null,
        feedbackMdPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/Lab 02 - Cache Locality Essay/My Submission/Feedback.md`,
        attachments: [],
        comments: [
          {
            id: 61003,
            submissionId: 91002,
            authorName: "TA Marcus Chen",
            authorId: 502,
            createdAt: timeCtx.lab2GradedAt,
            commentText:
              "Clear quantitative tie-in to the L1 working set size!",
          },
        ],
      },
      referencedResources: [],
      referencedFiles: [csFile5003],
    },
    1003: {
      id: 1003,
      courseId: 101,
      courseCode: "CS 101",
      courseName: "Intro to Systems",
      name: "Final Project Proposal",
      htmlUrl: "https://canvas.demo.edu/courses/101/assignments/1003",
      dueAt: timeCtx.proposalDueAt,
      pointsPossible: 25,
      submissionTypes: ["online_upload", "online_url"],
      updatedAt: twoHoursAgo,
      localMdPath: `${activeTermName}/CS 101 - Intro to Systems/Assignments/Final Project Proposal/Assignment.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      descriptionMd:
        "Submit a 1-page project proposal outlining your systems research question, benchmark plan, and milestone schedule.",
      rubric: [],
      submission: null,
      referencedResources: [],
      referencedFiles: [],
    },
    2001: {
      id: 2001,
      courseId: 204,
      courseCode: "PHIL 204",
      courseName: "Epistemology & Ethics",
      name: "Essay 01 — Gettier & Epistemic Luck",
      htmlUrl: "https://canvas.demo.edu/courses/204/assignments/2001",
      dueAt: timeCtx.essayDueAt,
      pointsPossible: 100,
      submissionTypes: ["online_upload"],
      updatedAt: twoHoursAgo,
      localMdPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Assignments/Essay 01/Assignment.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      descriptionMd:
        "Evaluate whether safety or sensitivity conditions successfully resolve Gettier-style counterexamples to Justified True Belief.",
      rubric: [],
      submission: {
        id: 92001,
        assignmentId: 2001,
        courseId: 204,
        attempt: 1,
        workflowState: "graded",
        submissionType: "online_upload",
        submittedAt: timeCtx.essaySubmittedAt,
        gradedAt: timeCtx.essayGradedAt,
        score: 94,
        grade: "A",
        late: false,
        missing: false,
        bodyHtml: null,
        bodyMd: null,
        submittedUrl: null,
        feedbackMdPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Assignments/Essay 01/My Submission/Feedback.md`,
        attachments: [
          {
            id: 72001,
            submissionId: 92001,
            assignmentId: 2001,
            courseId: 204,
            displayName: "epistemology-essay.pdf",
            filename: "epistemology-essay.pdf",
            contentType: "application/pdf",
            sizeBytes: 312_450,
            sourceUrl: "https://canvas.demo.edu/files/72001",
            localPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Assignments/Essay 01/My Submission/epistemology-essay.pdf`,
            assetUrl: null,
            downloadStatus: "downloaded",
            errorMessage: null,
          },
        ],
        comments: [
          {
            id: 62001,
            submissionId: 92001,
            authorName: "Dr. Julian Thorne",
            authorId: 510,
            createdAt: timeCtx.essayGradedAt,
            commentText:
              "Lucid distinction between Pritchard's anti-luck epistemology and Sosa's virtue approach.",
          },
        ],
      },
      referencedResources: [resSepEpistemology],
      referencedFiles: [],
    },
    3001: {
      id: 3001,
      courseId: 240,
      courseCode: "MATH 240",
      courseName: "Linear Algebra & Proofs",
      name: "PSet 07 — Spectral Decomposition",
      htmlUrl: "https://canvas.demo.edu/courses/240/assignments/3001",
      dueAt: timeCtx.psetDueAt,
      pointsPossible: 100,
      submissionTypes: ["online_upload"],
      updatedAt: yesterday,
      localMdPath: `${pastTermName}/MATH 240 - Linear Algebra & Proofs/Assignments/PSet 07/Assignment.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      descriptionMd:
        "Prove that every real symmetric operator has real eigenvalues and mutually orthogonal eigenspaces.",
      rubric: [],
      submission: {
        id: 93001,
        assignmentId: 3001,
        courseId: 240,
        attempt: 1,
        workflowState: "graded",
        submissionType: "online_upload",
        submittedAt: timeCtx.psetSubmittedAt,
        gradedAt: timeCtx.psetGradedAt,
        score: 89,
        grade: "B+",
        late: false,
        missing: false,
        bodyHtml: null,
        bodyMd: null,
        submittedUrl: null,
        feedbackMdPath: `${pastTermName}/MATH 240 - Linear Algebra & Proofs/Assignments/PSet 07/My Submission/Feedback.md`,
        attachments: [
          {
            id: 73001,
            submissionId: 93001,
            assignmentId: 3001,
            courseId: 240,
            displayName: "PSet_07_Proofs.pdf",
            filename: "PSet_07_Proofs.pdf",
            contentType: "application/pdf",
            sizeBytes: 518_200,
            sourceUrl: "https://canvas.demo.edu/files/73001",
            localPath: `${pastTermName}/MATH 240 - Linear Algebra & Proofs/Assignments/PSet 07/My Submission/PSet_07_Proofs.pdf`,
            assetUrl: null,
            downloadStatus: "downloaded",
            errorMessage: null,
          },
        ],
        comments: [
          {
            id: 63001,
            submissionId: 93001,
            authorName: "Prof. Priya Nair",
            authorId: 520,
            createdAt: timeCtx.psetGradedAt,
            commentText:
              "Clean induction step on the orthogonal complement; remember to verify invariance of W⊥ explicitly in Problem 3.",
          },
        ],
      },
      referencedResources: [],
      referencedFiles: [mathFile7001],
    },
  };

  const postsById: Record<number, PostDetail> = {
    8001: {
      id: 8001,
      courseId: 101,
      postType: "announcement",
      title: "Midterm Review Session & Allocator Benchmarks Posted",
      authorName: "Prof. Elena Vance",
      postedAt: timeCtx.postMidtermAt,
      htmlUrl: "https://canvas.demo.edu/courses/101/discussion_topics/8001",
      bodyMarkdown:
        "We have uploaded the Week 4 readings and sample cache benchmark CSV. Office hours are extended on Wednesday 3–6 PM in Gates 204.",
      localMdPath: `${activeTermName}/CS 101 - Intro to Systems/Posts/Announcements/Midterm Review Session.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      replies: [],
      referencedResources: [],
      referencedFiles: [csFile5003],
    },
    8002: {
      id: 8002,
      courseId: 101,
      postType: "discussion",
      title: "Final Project Ideas — Systems & Memory",
      authorName: "Prof. Elena Vance",
      postedAt: timeCtx.postProjectAt,
      htmlUrl: "https://canvas.demo.edu/courses/101/discussion_topics/8002",
      bodyMarkdown:
        "Share your initial ideas for the CS 101 final project! Feel free to look for teammates or ask for scope feedback below.",
      localMdPath: `${activeTermName}/CS 101 - Intro to Systems/Posts/Discussions/Final Project Ideas.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      replies: [
        {
          id: 8101,
          postId: 8002,
          parentReplyId: null,
          authorName: "Maya Lin",
          createdAt: timeCtx.postReply1At,
          messageMd:
            "I'm interested in building a lock-free ring buffer in Rust and comparing tail latency against a mutex-guarded queue.",
          isInstructor: false,
        },
        {
          id: 8102,
          postId: 8002,
          parentReplyId: 8101,
          authorName: "Prof. Elena Vance",
          createdAt: timeCtx.postReply2At,
          messageMd:
            "Great scope, Maya! Make sure to pin producer/consumer threads to separate cores and measure cache-line bouncing with `Acquire`/`Release` ordering.",
          isInstructor: true,
        },
        {
          id: 8103,
          postId: 8002,
          parentReplyId: 8102,
          authorName: "Jordan Brooks",
          createdAt: timeCtx.postReply3At,
          messageMd:
            "Would love to team up on this — I can write the perf benchmarking harness and latency histogram plots!",
          isInstructor: false,
        },
      ],
      referencedResources: [],
      referencedFiles: [],
    },
    8003: {
      id: 8003,
      courseId: 204,
      postType: "announcement",
      title: "Reading PDFs Linked Directly Inside Weekly Pages",
      authorName: "Dr. Julian Thorne",
      postedAt: timeCtx.postPhilAt,
      htmlUrl: "https://canvas.demo.edu/courses/204/discussion_topics/8003",
      bodyMarkdown:
        "Note: the Files tab is hidden for this course, so please grab all PDFs directly from each Week's reading page.",
      localMdPath: `${activeTermName}/PHIL 204 - Epistemology & Ethics/Posts/Announcements/Reading PDFs.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      replies: [],
      referencedResources: [],
      referencedFiles: [philFile9001],
    },
    8004: {
      id: 8004,
      courseId: 240,
      postType: "announcement",
      title: "Course Concluded — Thank You for a Wonderful Semester!",
      authorName: "Prof. Priya Nair",
      postedAt: timeCtx.postMathConcludedAt,
      htmlUrl: "https://canvas.demo.edu/courses/240/discussion_topics/8004",
      bodyMarkdown:
        "Final grades are posted. Download any notes and problem sets you want to keep before institutional archiving.",
      localMdPath: `${pastTermName}/MATH 240 - Linear Algebra & Proofs/Posts/Announcements/Course Concluded.md`,
      snapshotPath: null,
      snapshotAssetUrl: null,
      replies: [],
      referencedResources: [],
      referencedFiles: [],
    },
  };

  const textFiles: Record<string, TextFileContent> = {
    [`${activeTermName}/CS 101 - Intro to Systems/Assignments/HW 01 - Custom Memory Allocator/My Submission/allocator.c`]:
      {
        content: ALLOCATOR_C_SOURCE,
        language: "c",
        sizeBytes: ALLOCATOR_C_SOURCE.length,
      },
    [hw1GradescopeFeedbackPath]: {
      content: hw1GradescopeFeedbackMd,
      language: "markdown",
      sizeBytes: hw1GradescopeFeedbackMd.length,
    },
    [`${activeTermName}/CS 101 - Intro to Systems/Files/dataset_benchmarks.csv`]:
      {
        content: BENCHMARKS_CSV,
        language: "csv",
        sizeBytes: BENCHMARKS_CSV.length,
      },
    [`${activeTermName}/CS 101 - Intro to Systems/Readings/understanding-memory-hierarchy.md`]:
      {
        content: linkedResourcesById[resMemoryArticle.id].bodyMarkdown ?? "",
        language: "markdown",
        sizeBytes: 1200,
      },
  };

  const syncState: SyncStateSnapshot = {
    runId: null,
    status: "idle",
    startedAt: twoHoursAgo,
    finishedAt: twoHoursAgo,
    activeAccountId: "demo-univ",
    activeCourseId: null,
    activeCourseName: null,
    stage: "done",
    message: "Demo vault ready",
    coursesTotal: 3,
    coursesDone: 3,
    filesDownloaded: 7,
    articlesArchived: 2,
    bookmarksSaved: 2,
    currentItemProgress: null,
    courses: [
      {
        courseId: 101,
        institutionId: "demo-univ",
        institutionName: "Pacific Tech (Demo)",
        courseCode: "CS 101",
        courseName: "Intro to Systems",
        syncStatus: "synced",
        stage: "done",
        message: "Synced cleanly",
        filesDownloaded: 3,
        articlesArchived: 1,
        bookmarksSaved: 2,
        warnings: [],
      },
      {
        courseId: 204,
        institutionId: "demo-univ",
        institutionName: "Pacific Tech (Demo)",
        courseCode: "PHIL 204",
        courseName: "Epistemology & Ethics",
        syncStatus: "partial",
        stage: "done",
        message: "Recovered hidden files from pages & modules",
        filesDownloaded: 2,
        articlesArchived: 1,
        bookmarksSaved: 0,
        warnings: [
          "Files tab disabled by professor (403) — recovered 2 files from Modules & Pages instead.",
        ],
      },
      {
        courseId: 240,
        institutionId: "demo-univ",
        institutionName: "Pacific Tech (Demo)",
        courseCode: "MATH 240",
        courseName: "Linear Algebra & Proofs",
        syncStatus: "synced",
        stage: "done",
        message: "Concluded course archived",
        filesDownloaded: 2,
        articlesArchived: 0,
        bookmarksSaved: 0,
        warnings: [],
      },
    ],
    warnings: [
      {
        runId: "demo-run-1",
        accountId: "demo-univ",
        courseId: 204,
        stage: "files",
        message:
          "PHIL 204: Files tab disabled by professor — recovered 2 files from Modules & Pages.",
      },
    ],
    authRequiredReason: null,
    authRequiredAccountId: null,
    authRequiredInstitutionName: null,
    authRequiredInstitutionUrl: null,
    authRequiredAuthMethod: null,
  };

  const demoCatalog: DemoRemoteCourseSpec[] = [
    {
      remoteId: 101,
      courseCode: "CS 101",
      name: "Intro to Systems",
      termId: activeTermId,
      termName: activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: activeStartAt,
      endAt: activeEndAt,
      instructorNames: ["Prof. Elena Vance", "TA Marcus Chen"],
      accentHue: 225,
      syllabusMarkdown:
        "## Course Description\n\nCS 101 introduces computer systems from the programmer's perspective.",
    },
    {
      remoteId: 204,
      courseCode: "PHIL 204",
      name: "Epistemology & Ethics",
      termId: activeTermId,
      termName: activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: activeStartAt,
      endAt: activeEndAt,
      instructorNames: ["Dr. Julian Thorne"],
      accentHue: 285,
      syllabusMarkdown:
        "## Seminar Overview\n\nAn inquiry into knowledge, justification, epistemic injustice, and moral responsibility.",
    },
    {
      remoteId: 240,
      courseCode: "MATH 240",
      name: "Linear Algebra & Proofs",
      termId: pastTermId,
      termName: pastTermName,
      enrollmentState: "completed",
      workflowState: "completed",
      startAt: pastStartAt,
      endAt: pastEndAt,
      instructorNames: ["Prof. Priya Nair"],
      accentHue: 175,
      syllabusMarkdown:
        "## Course Archive (Concluded)\n\nVector spaces, linear transformations, orthogonality, eigenvalues, spectral theorem, and SVD.",
    },
    {
      remoteId: 220,
      courseCode: "CS 220",
      name: "Distributed Systems & Consensus",
      termId: activeTermId,
      termName: activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: activeStartAt,
      endAt: activeEndAt,
      instructorNames: ["Prof. Kenji Takahashi"],
      accentHue: 145,
      syllabusMarkdown:
        "## Distributed Systems & Consensus\n\nCovers Raft, Paxos, logical clocks, linearizability, replicated state machines, and fault-tolerant storage engines.",
    },
    {
      remoteId: 105,
      courseCode: "ECON 105",
      name: "Game Theory & Markets",
      termId: pastTermId,
      termName: pastTermName,
      enrollmentState: "completed",
      workflowState: "completed",
      startAt: pastStartAt,
      endAt: pastEndAt,
      instructorNames: ["Dr. Hannah Brooks"],
      accentHue: 38,
      syllabusMarkdown:
        "## Game Theory & Markets\n\nStrategic form games, Nash equilibrium, Bayesian games, mechanism design, and auction theory.",
    },
  ];

  return {
    auth: {
      authenticated: false,
      sessionState: "disconnected",
      institution: null,
    },
    accounts: [],
    hiddenAccountIds: new Set<string>(),
    remoteCatalogByAccount: {
      "demo-univ": demoCatalog,
    },
    customSyllabusByCourse: {},
    nextLocalCourseId: 10001,
    settings: {
      vaultRoot: "~/Documents/Locker",
      layoutPreset: "term_course_category",
      layoutTemplate: PRESET_TEMPLATES.term_course_category,
      saveHtmlOnDisk: false,
      harvestExternalPdfs: true,
      harvestWebArticles: true,
      harvestCourseSitePdfs: true,
      maxExternalFileMb: 100,
      theme: readPersistedDemoTheme(),
      termDisplayStyle: "season_year",
      onboardingCompleted: false,
      autoSyncEnabled: true,
      autoSyncCadence: "daily",
      autoSyncIncludeExternal: true,
      autoDiscoverCourses: "notify",
      autoCheckUpdates: true,
      skippedUpdateVersion: null,
      updateSnoozedUntil: null,
      lastUpdateCheckAt: null,
      lastSeenAppVersion: null,
    },
    seeded: false,
    courses,
    modulesByCourse,
    pagesById,
    filesByCourse,
    linkedResourcesById,
    assignmentsById,
    postsById,
    textFiles,
    syncState,
    discoveredCourses: [],
    dismissedDiscoveredKeys: new Set<string>(),
    lastAutoSyncAt: twoHoursAgo,
    lastDiscoveryAt: twoHoursAgo,
    lastAutoSyncSummary: "Checked 2 active courses, all up to date",
    externalToolsByCourse: {
      101: [
        {
          id: "tool:101:gradescope",
          courseId: 101,
          toolId: "gs-45101",
          label: "Gradescope",
          platformKind: "gradescope",
          launchUrl: "https://www.gradescope.com/courses/45101",
          domain: "www.gradescope.com",
          source: "canvas_tab",
        },
        {
          id: "tool:101:ed",
          courseId: 101,
          toolId: "ed-8120",
          label: "Ed Discussion",
          platformKind: "ed_discussion",
          launchUrl: "https://us.edstem.org/courses/8120/discussion",
          domain: "us.edstem.org",
          source: "visible_nav_tool",
        },
        {
          id: "tool:101:github",
          courseId: 101,
          toolId: null,
          label: "GitHub Starter Repos",
          platformKind: "github",
          launchUrl: "https://github.com/pacific-tech-cs101",
          domain: "github.com",
          source: "module_item",
        },
        {
          id: "tool:101:panopto",
          courseId: 101,
          toolId: "panopto-101",
          label: "Panopto Video",
          platformKind: "video_stream",
          launchUrl:
            "https://school.hosted.panopto.com/Panopto/Pages/Sessions/List.aspx",
          domain: "school.hosted.panopto.com",
          source: "visible_nav_tool",
        },
        {
          id: "tool:101:zoom",
          courseId: 101,
          toolId: "zoom-101",
          label: "Campus Zoom LTI 1.3",
          platformKind: "video_stream",
          launchUrl: "https://applications.zoom.us/lti/rich",
          domain: "applications.zoom.us",
          source: "visible_nav_tool",
        },
        {
          id: "tool:101:library",
          courseId: 101,
          toolId: "lib-101",
          label: "Library Resources",
          platformKind: "other",
          launchUrl: "https://canvas.demo.edu/courses/101/external_tools/71",
          domain: "canvas.demo.edu",
          source: "canvas_tab",
        },
        {
          id: "tool:101:follett",
          courseId: 101,
          toolId: "follett-101",
          label: "Follett Discover",
          platformKind: "other",
          launchUrl: "https://canvas.demo.edu/courses/101/external_tools/72",
          domain: "canvas.demo.edu",
          source: "canvas_tab",
        },
        {
          id: "tool:101:honorlock",
          courseId: 101,
          toolId: "hl-101",
          label: "Honorlock 1.3",
          platformKind: "courseware",
          launchUrl: "https://app.honorlock.com/lti",
          domain: "app.honorlock.com",
          source: "visible_nav_tool",
        },
        {
          id: "tool:101:evals",
          courseId: 101,
          toolId: "evals-101",
          label: "Course Evaluations",
          platformKind: "other",
          launchUrl: "https://canvas.demo.edu/courses/101/external_tools/74",
          domain: "canvas.demo.edu",
          source: "canvas_tab",
        },
      ],
    },
    externalSyncState: createEmptyExternalSyncSnapshot(),
    standaloneExternalSubmissions: [],
    unassignedExternalSubmissions: [],
    externalAccounts: [],
    externalCourseLinksByAccount: {},
    geminiAuth: {
      connected: true,
      account: {
        id: "demo-gmail-student",
        email: "student.demo@gmail.com",
        displayName: "Demo Student",
        avatarUrl: null,
        sessionExpired: false,
        lastVerifiedAt: twoHoursAgo,
      },
      planTier: "free",
      sourceCap: GEMINI_TIER_SOURCE_CAPS.free,
      oauthConfigured: true,
      usingCustomOAuthClient: false,
      customClientIdPreview: null,
      customQuotaProjectId: null,
    },
    geminiForceOverflow: false,
    courseNotebooksByCourse: {
      101: [
        {
          id: "demo-nb-cs101",
          courseId: 101,
          deliveryMode: "gemini_api",
          title: "CS 101 · Intro to Systems",
          webUrl: "https://notebook.google.com/notebook/demo-cs101-systems",
          localPackPath: null,
          scopeKind: "full_course",
          scopeLabel: "Full course",
          planTier: "free",
          sourceCount: 8,
          sourceCap: GEMINI_TIER_SOURCE_CAPS.free,
          totalWordEstimate: 14200,
          status: "synced",
          lastExportedAt: twoHoursAgo,
          createdAt: twoHoursAgo,
          pendingNewCount: 2,
          pendingModifiedCount: 0,
        },
      ],
    },
    notebookRecipesById: {
      "demo-nb-cs101": {
        scope: { kind: "full_course" },
        recipe: {
          includeCourseMaterials: true,
          includeAssignments: true,
          classQaMode: "high_signal",
          includeMyWork: false,
          includeCode: false,
        },
        exportedItemKeys: [
          "syllabus:101",
          "file:5001",
          "file:5002",
          "file:5003",
          "page:101:week-1-pointers",
          "page:101:week-2-virtual-memory",
          "assignment:1001",
          "assignment:1002",
          "assignment:1003",
          "post:8001",
          "post:8002",
        ],
      },
    },
    notebookExportState: createEmptyNotebookExportSnapshot(),
    appBuildInfo: createDefaultDemoAppBuildInfo(),
    demoUpdateOverride: null,
    demoUpdateInstallHandler: null,
  };
}

let state: DemoState = createInitialState();

function stripMarkdownForSnippet(raw: string): string {
  return raw
    .replace(/!\[([^\]]*)\]\([^)]+\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/```[a-z0-9_-]*\n?/gi, " ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/^[ \t]*(?:#{1,6}\s+|>\s*|[-*+]\s+|\d+\.\s+)/gm, "")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/(?<!\w)__([^_\n]+)__(?!\w)/g, "$1")
    .replace(/\*([^*]+)\*/g, "$1")
    .replace(/(?<!\w)_([^_\n]+)_(?!\w)/g, "$1")
    .replace(/~~([^~]+)~~/g, "$1")
    .replace(/\s+/g, " ")
    .trim();
}

function makeSnippet(source: string, query: string): string {
  const lower = source.toLowerCase();
  const qLower = query.trim().toLowerCase();
  const terms = qLower.split(/\s+/).filter(Boolean);
  let hitIdx = lower.indexOf(qLower);
  let hitLen = qLower.length;
  if (hitIdx < 0 && terms.length > 0) {
    for (const term of terms) {
      const idx = lower.indexOf(term);
      if (idx >= 0) {
        hitIdx = idx;
        hitLen = term.length;
        break;
      }
    }
  }
  if (hitIdx < 0) {
    return source.slice(0, 120);
  }
  const start = Math.max(0, hitIdx - 42);
  const end = Math.min(source.length, hitIdx + hitLen + 68);
  const prefix = start > 0 ? "…" : "";
  const suffix = end < source.length ? "…" : "";
  const before = source.slice(start, hitIdx);
  const matched = source.slice(hitIdx, hitIdx + hitLen);
  const after = source.slice(hitIdx + hitLen, end);
  return `${prefix}${before}<mark>${matched}</mark>${after}${suffix}`;
}

function linkedResourceToLibraryItem(r: LinkedResourceSummary): LibraryItem {
  const ext = getFileExtension(r.localPath ?? r.originalUrl);
  let category: LibraryItem["category"] = "bookmarks";
  let source: LibraryItem["source"] = "bookmark";

  if (r.tier === "web_article" && r.status === "archived") {
    category = "archived_articles";
    source = "web_article";
  } else if (r.status === "downloaded" || r.status === "manual_attached") {
    source = "external_file";
    category =
      ext === "pdf" || r.contentType === "application/pdf"
        ? "pdfs"
        : "documents";
  }

  return {
    id: r.id,
    courseId: r.courseId,
    source,
    title: r.title ?? r.anchorText ?? r.originalUrl,
    filename: r.localPath ? (r.localPath.split("/").pop() ?? null) : null,
    contentType: r.contentType,
    category,
    sizeBytes: r.sizeBytes,
    status: r.status,
    domain: r.domain ?? extractDomain(r.originalUrl),
    originalUrl: r.originalUrl,
    localPath: r.localPath,
    assetUrl: r.assetUrl,
    snapshotAssetUrl: r.snapshotAssetUrl,
    readingTimeMin: r.readingTimeMin,
    discoveredVia: "harvester",
    updatedAt: r.fetchedAt,
  };
}

function buildSecondaryAccountCatalog(
  displayName: string,
): DemoRemoteCourseSpec[] {
  const timeCtx = getDemoTimeContext();
  return [
    {
      remoteId: 101,
      courseCode: "CS 101",
      name: "Systems Design Seminar",
      termId: timeCtx.activeTermId,
      termName: timeCtx.activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: timeCtx.activeStartAt,
      endAt: timeCtx.activeEndAt,
      instructorNames: ["Prof. Maya Lin"],
      accentHue: 205,
      syllabusMarkdown: `## Systems Design Seminar (${displayName})\n\nCase studies in distributed storage, reliability engineering, and performance architecture.`,
    },
    {
      remoteId: 301,
      courseCode: "DATA 301",
      name: "Applied Data Visualization",
      termId: timeCtx.activeTermId,
      termName: timeCtx.activeTermName,
      enrollmentState: "active",
      workflowState: "available",
      startAt: timeCtx.activeStartAt,
      endAt: timeCtx.activeEndAt,
      instructorNames: ["Dr. Samuel Ortiz"],
      accentHue: 325,
      syllabusMarkdown: `## Applied Data Visualization (${displayName})\n\nPerceptual principles, interactive statistical graphics, and visual storytelling with real datasets.`,
    },
    {
      remoteId: 215,
      courseCode: "STAT 215",
      name: "Bayesian Statistical Inference",
      termId: timeCtx.pastTermId,
      termName: timeCtx.pastTermName,
      enrollmentState: "completed",
      workflowState: "completed",
      startAt: timeCtx.pastStartAt,
      endAt: timeCtx.pastEndAt,
      instructorNames: ["Prof. Clara Novak"],
      accentHue: 155,
      syllabusMarkdown: `## Bayesian Statistical Inference (${displayName})\n\nConjugate priors, hierarchical models, MCMC sampling, and posterior predictive checks.`,
    },
  ];
}

function accountToInstitutionInfo(acct: CanvasAccount) {
  return {
    id: acct.id,
    baseUrl: acct.baseUrl,
    displayName: acct.displayName,
    authMethod: acct.authMethod,
    canvasUserId: acct.canvasUserId,
    userName: acct.userName,
    userEmail: acct.userEmail,
    userAvatarUrl: acct.userAvatarUrl,
    lastVerifiedAt: acct.lastVerifiedAt,
    createdAt: acct.createdAt,
  };
}

function syncPrimaryAuthFromAccounts() {
  const visible = state.accounts.filter(
    (a) => !state.hiddenAccountIds.has(a.id),
  );
  const preferred =
    visible.find(
      (a) => a.sessionState === "connected" || a.sessionState === "demo",
    ) ?? visible[0];

  if (!preferred) {
    state.auth = {
      authenticated: false,
      sessionState: "disconnected",
      institution: null,
    };
    return;
  }

  state.auth = {
    authenticated:
      preferred.sessionState === "connected" ||
      preferred.sessionState === "demo",
    sessionState: preferred.sessionState,
    institution: accountToInstitutionInfo(preferred),
  };
}

function hasNonAuthorityScheme(raw: string): boolean {
  if (raw.startsWith("[")) {
    return false;
  }
  const authorityEnd = raw.search(/[/?#]/);
  const prefix = authorityEnd >= 0 ? raw.slice(0, authorityEnd) : raw;
  const colonIdx = prefix.indexOf(":");
  if (colonIdx < 0) {
    return false;
  }
  const beforeColon = prefix.slice(0, colonIdx);
  const afterColon = prefix.slice(colonIdx + 1);
  if (/^\d+$/.test(afterColon)) {
    const port = Number(afterColon);
    if (port >= 1 && port <= 65535) {
      return false;
    }
  }
  return /^[A-Za-z][A-Za-z0-9+.-]*$/.test(beforeColon);
}

function isLocalhostHost(hostname: string): boolean {
  const lower = hostname.toLowerCase();
  return (
    lower === "localhost" ||
    lower === "::1" ||
    lower === "[::1]" ||
    /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(lower)
  );
}

/**
 * Normalizes and validates a Canvas institution URL matching Rust
 * `normalize_institution_url` (`src-tauri/src/auth/types.rs`).
 */
export function normalizeDemoHost(baseUrl: string): {
  host: string;
  origin: string;
} {
  const trimmed = baseUrl.trim();
  if (!trimmed) {
    throw {
      code: "INVALID_INPUT",
      message: "Canvas institution URL cannot be empty.",
    };
  }
  if (/\s/.test(trimmed)) {
    throw {
      code: "INVALID_INPUT",
      message: "Canvas institution URL must not contain whitespace.",
    };
  }

  let candidate: string;
  if (trimmed.includes("://")) {
    candidate = trimmed;
  } else {
    if (hasNonAuthorityScheme(trimmed)) {
      throw {
        code: "INVALID_INPUT",
        message: "Canvas institution URL must use https://.",
      };
    }
    candidate = `https://${trimmed}`;
  }

  let parsed: URL;
  try {
    parsed = new URL(candidate);
  } catch {
    throw {
      code: "INVALID_INPUT",
      message: "Enter a valid Canvas hostname (e.g. canvas.university.edu).",
    };
  }

  if (parsed.username || parsed.password) {
    throw {
      code: "INVALID_INPUT",
      message: "Canvas institution URL must not contain embedded credentials.",
    };
  }

  const hostname = parsed.hostname.toLowerCase();
  if (!hostname) {
    throw {
      code: "INVALID_INPUT",
      message: "Canvas institution URL is missing a valid hostname.",
    };
  }

  const localhost = isLocalhostHost(hostname);
  if (parsed.protocol === "http:") {
    if (!localhost) {
      throw {
        code: "INVALID_INPUT",
        message:
          "Canvas institution URL must use HTTPS (HTTP is only allowed for localhost testing).",
      };
    }
  } else if (parsed.protocol !== "https:") {
    const scheme = parsed.protocol.replace(/:$/, "");
    throw {
      code: "INVALID_INPUT",
      message: `Unsupported URL scheme '${scheme}': Canvas institution URL must use https://.`,
    };
  }

  // Inspect raw authority host before WHATWG numeric IPv4 normalization (e.g. "12345")
  const afterScheme = candidate.slice(candidate.indexOf("://") + 3);
  const authorityEnd = afterScheme.search(/[/?#]/);
  const rawAuthority =
    authorityEnd >= 0 ? afterScheme.slice(0, authorityEnd) : afterScheme;
  const rawHost = rawAuthority.startsWith("[")
    ? rawAuthority.slice(0, rawAuthority.indexOf("]") + 1)
    : rawAuthority.replace(/:\d+$/, "");

  if (
    !rawHost ||
    (!rawHost.startsWith("[") &&
      (rawHost.startsWith(".") ||
        rawHost.endsWith(".") ||
        rawHost.includes("..") ||
        (!localhost && !rawHost.includes("."))))
  ) {
    throw {
      code: "INVALID_INPUT",
      message: `Invalid Canvas institution hostname '${rawHost || hostname}'.`,
    };
  }

  const isIpv4 = /^(?:\d{1,3}\.){3}\d{1,3}$/.test(hostname);
  const isIpv6 = hostname.startsWith("[") && hostname.endsWith("]");
  if (!isIpv4 && !isIpv6) {
    if (
      hostname.startsWith(".") ||
      hostname.endsWith(".") ||
      hostname.includes("..") ||
      (!localhost && !hostname.includes("."))
    ) {
      throw {
        code: "INVALID_INPUT",
        message: `Invalid Canvas institution hostname '${hostname}'.`,
      };
    }
    const labels = hostname.split(".");
    const labelRe = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
    if (labels.some((lbl) => !labelRe.test(lbl))) {
      throw {
        code: "INVALID_INPUT",
        message: `Invalid Canvas institution hostname '${hostname}'.`,
      };
    }
  }

  const host = parsed.port ? `${hostname}:${parsed.port}` : hostname;
  return { host, origin: parsed.origin };
}

function hydrateAccountSummary(acct: CanvasAccount): CanvasAccount {
  const ownedCourses = state.courses.filter((c) => c.institutionId === acct.id);
  const latestSync =
    ownedCourses
      .map((c) => c.lastSyncedAt)
      .filter((t): t is string => Boolean(t))
      .sort()
      .at(-1) ?? acct.lastSyncedAt;

  return {
    ...acct,
    syncedCoursesCount: ownedCourses.length,
    lastSyncedAt: latestSync,
  };
}

function allocateLocalCourseId(preferredRemoteId: number): number {
  const used = new Set(state.courses.map((c) => c.id));
  if (!used.has(preferredRemoteId)) {
    return preferredRemoteId;
  }
  while (used.has(state.nextLocalCourseId)) {
    state.nextLocalCourseId += 1;
  }
  const allocated = state.nextLocalCourseId;
  state.nextLocalCourseId += 1;
  return allocated;
}

function upsertDemoAccount(params: {
  baseUrl: string;
  authMethod: "sso_cookie" | "pat";
  accountId?: string;
}): AuthStatus {
  const { host, origin } = normalizeDemoHost(params.baseUrl);
  const now = new Date().toISOString();

  let existing = params.accountId
    ? state.accounts.find((a) => a.id === params.accountId)
    : state.accounts.find(
        (a) => a.baseUrl.toLowerCase() === origin.toLowerCase(),
      );

  if (existing) {
    existing.authMethod = params.authMethod;
    existing.sessionState = "connected";
    existing.lastVerifiedAt = now;
    state.hiddenAccountIds.delete(existing.id);
  } else {
    const slug = host.replace(/[^a-z0-9]+/gi, "-").replace(/^-|-$/g, "");
    const id = `acct-${slug || Date.now()}`;
    const domainPart = host.replace(/^canvas\./, "");
    existing = {
      id,
      baseUrl: origin,
      displayName: host,
      authMethod: params.authMethod,
      sessionState: "connected",
      canvasUserId: 4201 + state.accounts.length,
      userName: "Alex Rivera",
      userEmail: `alex.rivera@${domainPart || "university.edu"}`,
      userAvatarUrl: null,
      lastVerifiedAt: now,
      lastSyncedAt: null,
      createdAt: now,
      syncedCoursesCount: 0,
    };
    state.accounts.push(existing);

    // Unseeded onboarding uses the 3 core courses so OnboardingWizard flow stays consistent;
    // post-initial-sync additional accounts get a distinct realistic remote catalog.
    if (!state.seeded && state.accounts.length === 1) {
      state.remoteCatalogByAccount[id] = (
        state.remoteCatalogByAccount["demo-univ"] ?? []
      ).slice(0, 3);
    } else {
      state.remoteCatalogByAccount[id] = buildSecondaryAccountCatalog(
        existing.displayName,
      );
    }
  }

  const status: AuthStatus = {
    authenticated: true,
    sessionState: "connected",
    institution: accountToInstitutionInfo(existing),
  };
  state.auth = status;
  return { ...status };
}

function normalizeCourseToken(raw: string | null | undefined): string {
  return (raw ?? "").toLowerCase().replace(/[^a-z0-9]/g, "");
}

function reconcileStandaloneForLink(
  link: ExternalCourseLink,
  targetCourse: CourseSummary,
): void {
  const remaining: GlobalSubmissionEntry[] = [];
  for (const entry of state.standaloneExternalSubmissions) {
    const matchesLink =
      entry.externalCourseLinkId === link.id ||
      (entry.courseId === 0 &&
        entry.externalPlatform === link.platform &&
        normalizeCourseToken(entry.courseCode) !== "" &&
        normalizeCourseToken(entry.courseCode) ===
          normalizeCourseToken(link.externalCode ?? link.externalName));
    if (!matchesLink) {
      remaining.push(entry);
      continue;
    }

    const extSubId =
      entry.externalSubmissionId ??
      `reconciled-${link.id}-${Math.abs(entry.submissionId)}`;
    const courseAssignments = Object.values(state.assignmentsById).filter(
      (a) => a.courseId === targetCourse.id,
    );
    const matchedAssignment = courseAssignments.find(
      (a) =>
        normalizeCourseToken(a.name) ===
        normalizeCourseToken(entry.assignmentName),
    );
    const dto: ExternalSubmissionDto = {
      id: extSubId,
      courseId: targetCourse.id,
      assignmentId: matchedAssignment?.id ?? null,
      platform: entry.externalPlatform ?? link.platform,
      externalAssignmentId: null,
      externalSubmissionId: extSubId,
      title: entry.assignmentName,
      sourceUrl: entry.submittedUrl ?? null,
      status: entry.workflowState ?? "submitted",
      score: entry.score,
      maxScore: entry.pointsPossible,
      submittedAt: entry.submittedAt,
      rubricJson: null,
      autograderJson: null,
      regradesJson: null,
      feedbackMdPath: null,
      files: entry.attachments.map((att, idx) => ({
        id: `${extSubId}-file-${idx}`,
        externalSubmissionId: extSubId,
        fileRole: att.filename.toLowerCase().includes("graded")
          ? "graded_pdf"
          : att.filename.toLowerCase().includes("original")
            ? "original_pdf"
            : "file",
        displayName: att.displayName,
        filename: att.filename,
        contentType: att.contentType,
        sizeBytes: att.sizeBytes,
        localPath: att.localPath,
        assetUrl: att.assetUrl,
        downloadStatus: att.downloadStatus,
      })),
    };

    if (matchedAssignment) {
      const existing = matchedAssignment.externalSubmissions ?? [];
      if (!existing.some((s) => s.id === dto.id)) {
        matchedAssignment.externalSubmissions = [...existing, dto];
      }
    } else if (
      !state.unassignedExternalSubmissions.some((s) => s.id === dto.id)
    ) {
      state.unassignedExternalSubmissions.push(dto);
    }
  }
  state.standaloneExternalSubmissions = remaining;
}

function reconcileStandaloneLinksForCourse(course: CourseSummary): void {
  const courseCodeNorm = normalizeCourseToken(course.courseCode);
  const courseNameNorm = normalizeCourseToken(course.name);
  if (!courseCodeNorm && !courseNameNorm) return;

  for (const [accountId, links] of Object.entries(
    state.externalCourseLinksByAccount,
  )) {
    let changed = false;
    for (const link of links) {
      if (link.courseId != null || link.matchConfidence === "manual") continue;
      const extCodeNorm = normalizeCourseToken(link.externalCode);
      const extNameNorm = normalizeCourseToken(link.externalName);
      const matched =
        (courseCodeNorm !== "" &&
          (extCodeNorm === courseCodeNorm ||
            extNameNorm.includes(courseCodeNorm))) ||
        (courseNameNorm !== "" && extNameNorm === courseNameNorm);
      if (matched) {
        link.courseId = course.id;
        link.matchConfidence =
          extCodeNorm === courseCodeNorm ? "exact" : "fuzzy";
        link.syncEnabled = true;
        reconcileStandaloneForLink(link, course);
        changed = true;
      }
    }
    if (changed) {
      const acct = state.externalAccounts.find((a) => a.id === accountId);
      if (acct) {
        acct.linkedCoursesCount = links.filter(
          (l) => l.courseId != null && l.syncEnabled,
        ).length;
      }
    }
  }
}

export const demoProvider = {
  reset(options?: { seeded?: boolean }) {
    clearDemoExternalSyncTimers();
    clearDemoNotebookExportTimers();
    state = createInitialState();
    if (options?.seeded) {
      this.vaultSeedDemo();
    }
  },

  markAccountExpired(accountId: string): void {
    const acct = state.accounts.find((a) => a.id === accountId);
    if (!acct) return;
    acct.sessionState = "expired";
    syncPrimaryAuthFromAccounts();
  },

  authGetStatus(): AuthStatus {
    return { ...state.auth };
  },

  authListAccounts(): CanvasAccount[] {
    return state.accounts
      .filter((a) => !state.hiddenAccountIds.has(a.id))
      .map(hydrateAccountSummary);
  },

  authStartSsoLogin(baseUrl: string, accountId?: string): AuthStatus {
    return upsertDemoAccount({
      baseUrl,
      authMethod: "sso_cookie",
      accountId,
    });
  },

  authConnectPat(
    baseUrl: string,
    token: string,
    accountId?: string,
  ): AuthStatus {
    if (!token.trim()) {
      throw {
        code: "INVALID_INPUT",
        message: "Personal Access Token cannot be empty.",
      };
    }
    return upsertDemoAccount({
      baseUrl,
      authMethod: "pat",
      accountId,
    });
  },

  authValidateAccount(accountId: string): CanvasAccount {
    const acct = state.accounts.find(
      (a) => a.id === accountId && !state.hiddenAccountIds.has(a.id),
    );
    if (!acct) {
      throw {
        code: "INVALID_INPUT",
        message: `Account not found: ${accountId}`,
      };
    }
    if (acct.sessionState === "disconnected") {
      throw {
        code: "AUTH_REQUIRED",
        message: `Account ${acct.displayName} is disconnected. Reconnect to verify credentials.`,
      };
    }
    acct.lastVerifiedAt = new Date().toISOString();
    if (acct.sessionState === "expired") {
      acct.sessionState = acct.authMethod === "demo" ? "demo" : "connected";
    }
    syncPrimaryAuthFromAccounts();
    return hydrateAccountSummary(acct);
  },

  authDisconnect(accountId?: string): void {
    const target = accountId
      ? state.accounts.find((a) => a.id === accountId)
      : ((state.auth.institution
          ? state.accounts.find(
              (a) =>
                a.id === state.auth.institution?.id &&
                !state.hiddenAccountIds.has(a.id),
            )
          : undefined) ??
        state.accounts.find((a) => !state.hiddenAccountIds.has(a.id)));
    if (target) {
      target.sessionState = "disconnected";
    }
    syncPrimaryAuthFromAccounts();
  },

  authRemoveAccount(
    accountId: string,
    deleteLocalCourses = false,
  ): RemoveAccountResult {
    const idx = state.accounts.findIndex((a) => a.id === accountId);
    if (idx < 0) {
      throw {
        code: "INVALID_INPUT",
        message: `Account not found: ${accountId}`,
      };
    }
    if (
      state.syncState.status === "running" &&
      state.syncState.activeAccountId === accountId
    ) {
      throw {
        code: "INVALID_INPUT",
        message: "Cannot remove an account while a sync is running for it.",
      };
    }

    const ownedCourses = state.courses.filter(
      (c) => c.institutionId === accountId,
    );
    let removedCoursesCount = 0;

    if (deleteLocalCourses) {
      const removedIds = new Set(ownedCourses.map((c) => c.id));
      removedCoursesCount = removedIds.size;
      state.courses = state.courses.filter((c) => !removedIds.has(c.id));
      for (const cid of removedIds) {
        delete state.modulesByCourse[cid];
        delete state.filesByCourse[cid];
        delete state.customSyllabusByCourse[cid];
      }
      for (const [pid, page] of Object.entries(state.pagesById)) {
        if (removedIds.has(page.courseId)) delete state.pagesById[pid];
      }
      for (const [rid, detail] of Object.entries(state.linkedResourcesById)) {
        if (removedIds.has(detail.resource.courseId)) {
          delete state.linkedResourcesById[rid];
        }
      }
      for (const [aid, assignment] of Object.entries(state.assignmentsById)) {
        if (removedIds.has(assignment.courseId)) {
          delete state.assignmentsById[Number(aid)];
        }
      }
      for (const [postId, post] of Object.entries(state.postsById)) {
        if (removedIds.has(post.courseId)) {
          delete state.postsById[Number(postId)];
        }
      }
      state.accounts.splice(idx, 1);
      state.hiddenAccountIds.delete(accountId);
    } else if (ownedCourses.length === 0) {
      state.accounts.splice(idx, 1);
      state.hiddenAccountIds.delete(accountId);
    } else {
      state.accounts[idx].sessionState = "disconnected";
      state.hiddenAccountIds.add(accountId);
    }

    syncPrimaryAuthFromAccounts();
    return { accountId, removedCoursesCount };
  },

  vaultGetSettings(): VaultSettings {
    return { ...state.settings };
  },

  vaultUpdateSettings(patch: VaultSettingsPatch): VaultSettings {
    const nextPreset = patch.layoutPreset ?? state.settings.layoutPreset;
    let nextTemplate =
      patch.layoutTemplate ??
      (patch.layoutPreset && patch.layoutPreset !== "custom"
        ? PRESET_TEMPLATES[patch.layoutPreset]
        : state.settings.layoutTemplate);

    if (
      nextPreset === "custom" &&
      (patch.layoutPreset === "custom" || patch.layoutTemplate !== undefined)
    ) {
      nextTemplate = validateCustomLayoutTemplate(nextTemplate);
    }

    const nextVaultRoot =
      patch.vaultRoot !== undefined
        ? patch.vaultRoot.trim() || state.settings.vaultRoot
        : state.settings.vaultRoot;

    state.settings = {
      ...state.settings,
      ...patch,
      vaultRoot: nextVaultRoot,
      layoutTemplate: nextTemplate,
    };

    if (
      patch.theme === "light" ||
      patch.theme === "dark" ||
      patch.theme === "system"
    ) {
      writePersistedDemoTheme(patch.theme);
    }

    return { ...state.settings };
  },

  vaultPreviewLayout(
    preset: LayoutPreset,
    customTemplate?: string,
  ): LayoutPreviewNode[] {
    if (preset === "custom") {
      const validated = validateCustomLayoutTemplate(customTemplate);
      return buildSampleLayoutPreview(preset, validated);
    }
    return buildSampleLayoutPreview(preset, customTemplate);
  },

  vaultPlanReorganize(
    preset: LayoutPreset,
    customTemplate?: string,
  ): ReorganizePlan {
    const toTemplate =
      preset === "custom"
        ? validateCustomLayoutTemplate(
            customTemplate !== undefined
              ? customTemplate
              : state.settings.layoutTemplate,
          )
        : PRESET_TEMPLATES[preset];
    const moves: PathMove[] = [];
    let unchanged = 0;

    for (const course of state.courses) {
      const files = state.filesByCourse[course.id] ?? [];
      for (const entry of files) {
        if (!entry.item.localPath) continue;
        const filename =
          entry.item.localPath.split("/").pop() ?? entry.item.title;
        const nextDir = buildLayoutSegments(preset, toTemplate, {
          term: course.termName,
          courseCode: course.courseCode,
          courseName: course.name,
          category: "Files",
          module: "01 - Course Files",
          institution: course.institutionName,
        }).join("/");
        const toPath = nextDir ? `${nextDir}/${filename}` : filename;
        if (toPath !== entry.item.localPath) {
          moves.push({
            entityKind: "file",
            entityId: entry.item.id,
            fromPath: entry.item.localPath,
            toPath,
          });
        } else {
          unchanged += 1;
        }
      }
    }

    for (const detail of Object.values(state.linkedResourcesById)) {
      const r = detail.resource;
      if (!r.localPath) continue;
      const course = state.courses.find((c) => c.id === r.courseId);
      if (!course) continue;
      const filename = r.localPath.split("/").pop() ?? "reading";
      const nextDir = buildLayoutSegments(preset, toTemplate, {
        term: course.termName,
        courseCode: course.courseCode,
        courseName: course.name,
        category: "Readings",
        module: "02 - Readings",
        institution: course.institutionName,
      }).join("/");
      const toPath = nextDir ? `${nextDir}/${filename}` : filename;
      if (toPath !== r.localPath) {
        moves.push({
          entityKind: "linked_resource",
          entityId: r.id,
          fromPath: r.localPath,
          toPath,
        });
      } else {
        unchanged += 1;
      }
    }

    return {
      fromPreset: state.settings.layoutPreset,
      toPreset: preset,
      toTemplate,
      moves,
      totalFiles: moves.length + unchanged,
      unchangedFiles: unchanged,
      warnings: [],
    };
  },

  vaultExecuteReorganize(
    preset: LayoutPreset,
    customTemplate?: string,
  ): ReorganizeResult {
    const plan = this.vaultPlanReorganize(preset, customTemplate);
    for (const mv of plan.moves) {
      if (mv.entityKind === "file") {
        for (const list of Object.values(state.filesByCourse)) {
          const found = list.find((f) => f.item.id === mv.entityId);
          if (found) {
            if (found.item.localPath && state.textFiles[found.item.localPath]) {
              state.textFiles[mv.toPath] =
                state.textFiles[found.item.localPath];
            }
            found.item.localPath = mv.toPath;
          }
        }
      } else if (mv.entityKind === "linked_resource") {
        const res = state.linkedResourcesById[mv.entityId];
        if (res) {
          res.resource.localPath = mv.toPath;
        }
      }
    }
    state.settings.layoutPreset = preset;
    state.settings.layoutTemplate = plan.toTemplate;
    return {
      movedFiles: plan.moves.length,
      prunedDirs: plan.moves.length > 0 ? 3 : 0,
      rewrittenMarkdownFiles: plan.moves.length > 0 ? 2 : 0,
      warnings: [],
    };
  },

  vaultSeedDemo(): DemoSeedResult {
    const now = new Date().toISOString();
    state.seeded = true;
    state.settings.onboardingCompleted = true;

    // Restore baseline demo courses if previously cleared via deleteLocalCourses
    if (!state.courses.some((c) => c.institutionId === "demo-univ")) {
      const fresh = createInitialState();
      const existingIds = new Set(state.courses.map((c) => c.id));
      for (const c of fresh.courses) {
        if (!existingIds.has(c.id)) {
          state.courses.push(c);
        }
      }
      state.modulesByCourse = {
        ...fresh.modulesByCourse,
        ...state.modulesByCourse,
      };
      state.pagesById = { ...fresh.pagesById, ...state.pagesById };
      state.filesByCourse = { ...fresh.filesByCourse, ...state.filesByCourse };
      state.linkedResourcesById = {
        ...fresh.linkedResourcesById,
        ...state.linkedResourcesById,
      };
      state.assignmentsById = {
        ...fresh.assignmentsById,
        ...state.assignmentsById,
      };
      state.postsById = { ...fresh.postsById, ...state.postsById };
      state.textFiles = { ...fresh.textFiles, ...state.textFiles };
    }

    let demoAcct = state.accounts.find((a) => a.id === "demo-univ");
    if (!demoAcct) {
      demoAcct = {
        id: "demo-univ",
        baseUrl: "https://canvas.demo.edu",
        displayName: "Pacific Tech (Demo)",
        authMethod: "demo",
        sessionState: "demo",
        canvasUserId: 1000,
        userName: "Alex Rivera",
        userEmail: "alex.rivera@demo.edu",
        userAvatarUrl: null,
        lastVerifiedAt: now,
        lastSyncedAt: state.courses[0]?.lastSyncedAt ?? now,
        createdAt: now,
        syncedCoursesCount: state.courses.filter(
          (c) => c.institutionId === "demo-univ",
        ).length,
      };
      state.accounts.unshift(demoAcct);
    } else {
      demoAcct.sessionState = "demo";
      demoAcct.lastVerifiedAt = now;
      state.hiddenAccountIds.delete("demo-univ");
    }

    syncPrimaryAuthFromAccounts();
    return {
      vaultRoot: state.settings.vaultRoot,
      coursesCount: state.courses.length,
    };
  },

  syncFetchRemoteCourses(accountId?: string): RemoteCourseSummary[] {
    const visible = state.accounts.filter(
      (a) => !state.hiddenAccountIds.has(a.id),
    );
    const account = accountId
      ? visible.find((a) => a.id === accountId)
      : (visible.find(
          (a) => a.sessionState === "connected" || a.sessionState === "demo",
        ) ?? visible[0]);

    if (!account) {
      if (!state.seeded) {
        return state.courses.map((c) => ({
          id: c.canvasCourseId ?? c.id,
          accountId: c.institutionId,
          localCourseId: null,
          courseCode: c.courseCode,
          name: c.name,
          termId: c.termId,
          termName: c.termName,
          enrollmentState: c.enrollmentState,
          workflowState: c.workflowState,
          startAt: c.startAt,
          endAt: c.endAt,
          instructorNames: c.instructorNames,
          accessRestricted: false,
          alreadySynced: false,
          alreadyAdded: false,
          syncStatus: null,
          lastSyncedAt: null,
          activityStatus: c.activityStatus ?? "active_today",
          activityReason: c.activityReason ?? "Current term",
        }));
      }
      throw {
        code: "AUTH_REQUIRED",
        message:
          "No connected Canvas account found. Add a Canvas account first.",
      };
    }

    if (
      account.sessionState === "disconnected" ||
      account.sessionState === "expired"
    ) {
      throw {
        code: "AUTH_REQUIRED",
        message: `Session for ${account.displayName} has expired. Reconnect to browse remote courses.`,
      };
    }

    const catalog = state.remoteCatalogByAccount[account.id] ?? [];
    return catalog.map((spec) => {
      const local = state.seeded
        ? state.courses.find(
            (c) =>
              c.institutionId === account.id &&
              (c.canvasCourseId ?? c.id) === spec.remoteId,
          )
        : undefined;
      const alreadySynced = Boolean(
        local &&
        (local.syncStatus === "synced" || local.syncStatus === "partial"),
      );
      const isActiveSpec =
        spec.enrollmentState === "active" &&
        spec.workflowState !== "completed" &&
        !spec.accessRestricted;
      return {
        id: spec.remoteId,
        accountId: account.id,
        localCourseId: local?.id ?? null,
        courseCode: spec.courseCode,
        name: spec.name,
        termId: spec.termId,
        termName: spec.termName,
        enrollmentState: spec.enrollmentState,
        workflowState: spec.workflowState,
        startAt: spec.startAt,
        endAt: spec.endAt,
        instructorNames: spec.instructorNames,
        accessRestricted: Boolean(spec.accessRestricted),
        alreadySynced,
        alreadyAdded: Boolean(local),
        syncStatus: local?.syncStatus ?? null,
        lastSyncedAt: local?.lastSyncedAt ?? null,
        activityStatus: isActiveSpec ? "active_today" : "archived",
        activityReason: isActiveSpec ? "Current term" : "Concluded course",
      };
    });
  },

  syncAddCourses(
    accountId: string,
    remoteCourseIds: number[],
    _options?: SyncOptions,
  ): SyncStartResult {
    const account = state.accounts.find(
      (a) => a.id === accountId && !state.hiddenAccountIds.has(a.id),
    );
    if (!account) {
      throw {
        code: "AUTH_REQUIRED",
        message: `Canvas account not found: ${accountId}`,
      };
    }
    if (
      account.sessionState === "disconnected" ||
      account.sessionState === "expired"
    ) {
      throw {
        code: "AUTH_REQUIRED",
        message: `Session expired for ${account.displayName}. Reconnect before syncing.`,
      };
    }

    const runId = `demo-run-${Date.now()}`;
    const now = new Date().toISOString();
    const catalog = state.remoteCatalogByAccount[account.id] ?? [];
    const progressRows: SyncCourseProgress[] = [];
    let filesCountTotal = 0;

    // First-run onboarding before Demo Vault was seeded: adopt matching template courses cleanly.
    if (!state.seeded) {
      const selectedSet = new Set(remoteCourseIds);
      state.courses = state.courses
        .filter((c) => selectedSet.has(c.canvasCourseId ?? c.id))
        .map((c) => ({
          ...c,
          institutionId: account.id,
          institutionName: account.displayName,
          institutionBaseUrl: account.baseUrl,
          syncStatus: "synced",
          lastSyncedAt: now,
        }));
    }

    for (const remoteId of remoteCourseIds) {
      const spec = catalog.find((c) => c.remoteId === remoteId);
      if (!spec) continue;

      let local = state.courses.find(
        (c) =>
          c.institutionId === account.id &&
          (c.canvasCourseId ?? c.id) === remoteId,
      );

      if (local) {
        local.syncStatus = "synced";
        local.lastSyncedAt = now;
        filesCountTotal += local.filesCount;
      } else {
        const localId = allocateLocalCourseId(remoteId);
        const courseDir = `${spec.termName}/${spec.courseCode} - ${spec.name}`;
        const pageId = `${localId}:course-overview`;
        const fileId = `file:${localId}01`;
        const filePath = `${courseDir}/Files/${spec.courseCode.replace(/\s+/g, "_")}_Syllabus_Notes.pdf`;

        local = {
          id: localId,
          canvasCourseId: remoteId,
          institutionId: account.id,
          institutionName: account.displayName,
          institutionBaseUrl: account.baseUrl,
          courseCode: spec.courseCode,
          name: spec.name,
          termId: spec.termId,
          termName: spec.termName,
          enrollmentState: spec.enrollmentState,
          workflowState: spec.workflowState,
          startAt: spec.startAt,
          endAt: spec.endAt,
          instructorNames: spec.instructorNames,
          accentHue: spec.accentHue,
          selectedForSync: true,
          syncStatus: "synced",
          lastSyncedAt: now,
          modulesCount: 1,
          filesCount: 1,
          linkedResourcesCount: 0,
          assignmentsCount: 0,
          submissionsCount: 0,
          postsCount: 0,
          autoSyncPolicy: "auto",
          activityStatus:
            spec.enrollmentState === "active" &&
            spec.workflowState !== "completed"
              ? "active_today"
              : "archived",
          activityReason:
            spec.enrollmentState === "active" &&
            spec.workflowState !== "completed"
              ? "Current term"
              : "Concluded course",
          autoSyncEligible:
            spec.enrollmentState === "active" &&
            spec.workflowState !== "completed",
        };
        state.courses.push(local);
        state.discoveredCourses = state.discoveredCourses.filter(
          (d) => !(d.accountId === accountId && d.canvasCourseId === remoteId),
        );
        state.customSyllabusByCourse[localId] = spec.syllabusMarkdown;

        state.pagesById[pageId] = {
          id: pageId,
          courseId: localId,
          canvasPageId: localId * 10,
          slug: "course-overview",
          title: `${spec.courseCode} — Getting Started`,
          htmlUrl: `${account.baseUrl}/courses/${remoteId}/pages/course-overview`,
          updatedAt: now,
          localMdPath: `${courseDir}/Modules/01 - Overview/${spec.courseCode} - Getting Started.md`,
          snapshotPath: null,
          snapshotAssetUrl: null,
          bodyMarkdown: `# ${spec.courseCode} — ${spec.name}\n\n${spec.syllabusMarkdown}\n\nArchived from **${account.displayName}**.`,
          isFrontPage: true,
          referencedResources: [],
          referencedFiles: [],
        };

        const sampleFile: LibraryItem = {
          id: fileId,
          courseId: localId,
          source: "canvas_file",
          title: `${spec.courseCode} Course Pack & Notes`,
          filename: `${spec.courseCode.replace(/\s+/g, "_")}_Syllabus_Notes.pdf`,
          contentType: "application/pdf",
          category: "pdfs",
          sizeBytes: 842_000,
          status: "downloaded",
          domain: null,
          originalUrl: `${account.baseUrl}/files/${localId}01`,
          localPath: filePath,
          assetUrl: null,
          snapshotAssetUrl: null,
          readingTimeMin: null,
          discoveredVia: "files_api",
          updatedAt: now,
        };

        state.filesByCourse[localId] = [
          {
            item: sampleFile,
            extractedText: `${spec.courseCode} ${spec.name} ${spec.syllabusMarkdown}`,
          },
        ];

        state.modulesByCourse[localId] = [
          {
            id: localId * 100 + 1,
            courseId: localId,
            name: "01 - Course Overview & Core Notes",
            position: 1,
            published: true,
            items: [
              {
                id: localId * 1000 + 1,
                moduleId: localId * 100 + 1,
                courseId: localId,
                title: `${spec.courseCode} — Getting Started`,
                itemType: "Page",
                position: 1,
                indent: 0,
                contentId: localId * 10,
                pageUrl: "course-overview",
                pageId,
                externalUrl: null,
                linkedResourceId: null,
                localStatus: "saved",
                contentType: "text/markdown",
                localPath: state.pagesById[pageId].localMdPath,
                assetUrl: null,
              },
              {
                id: localId * 1000 + 2,
                moduleId: localId * 100 + 1,
                courseId: localId,
                title: sampleFile.title,
                itemType: "File",
                position: 2,
                indent: 1,
                contentId: localId * 100,
                pageUrl: null,
                pageId: null,
                externalUrl: null,
                linkedResourceId: null,
                localStatus: "downloaded",
                contentType: "application/pdf",
                localPath: sampleFile.localPath,
                assetUrl: null,
              },
            ],
          },
        ];

        filesCountTotal += 1;
      }

      reconcileStandaloneLinksForCourse(local);

      progressRows.push({
        courseId: local.id,
        institutionId: account.id,
        institutionName: account.displayName,
        courseCode: local.courseCode,
        courseName: local.name,
        syncStatus: "synced",
        stage: "done",
        message: `Synced from ${account.displayName}`,
        filesDownloaded: local.filesCount,
        articlesArchived: 0,
        bookmarksSaved: 0,
        warnings: [],
      });
    }

    account.lastSyncedAt = now;
    state.seeded = true;
    state.settings.onboardingCompleted = true;
    state.syncState = {
      ...state.syncState,
      runId,
      status: "completed",
      startedAt: now,
      finishedAt: now,
      activeAccountId: account.id,
      activeCourseId: progressRows.at(-1)?.courseId ?? null,
      activeCourseName: progressRows.at(-1)?.courseName ?? null,
      coursesTotal: progressRows.length,
      coursesDone: progressRows.length,
      filesDownloaded: filesCountTotal,
      articlesArchived: 0,
      bookmarksSaved: 0,
      stage: "done",
      message: `Added and synced ${progressRows.length} ${progressRows.length === 1 ? "course" : "courses"} from ${account.displayName}.`,
      courses: progressRows,
      warnings: [],
      authRequiredReason: null,
      authRequiredAccountId: null,
      authRequiredInstitutionName: null,
      authRequiredInstitutionUrl: null,
      authRequiredAuthMethod: null,
    };

    return { runId };
  },

  syncStart(
    courseIds: number[],
    options?: SyncOptions,
    accountId?: string,
  ): SyncStartResult {
    if (accountId) {
      return this.syncAddCourses(accountId, courseIds, options);
    }

    const runId = `demo-run-${Date.now()}`;
    const now = new Date().toISOString();

    // First-run onboarding completion before Demo Vault is seeded
    if (!state.seeded) {
      const onboardingAcct = state.accounts[0];
      if (onboardingAcct) {
        for (const c of state.courses) {
          c.institutionId = onboardingAcct.id;
          c.institutionName = onboardingAcct.displayName;
          c.institutionBaseUrl = onboardingAcct.baseUrl;
        }
      }
      const selected =
        courseIds.length > 0
          ? state.courses.filter((c) => courseIds.includes(c.id))
          : state.courses;
      if (courseIds.length > 0 && selected.length > 0) {
        state.courses = selected;
      }
      const filesDownloaded = selected.reduce(
        (sum, c) => sum + c.filesCount,
        0,
      );
      const selectedIds = new Set(selected.map((c) => c.id));
      const selectedLinked = Object.values(state.linkedResourcesById)
        .map((d) => d.resource)
        .filter((r) => selectedIds.has(r.courseId));
      const articlesArchived = selectedLinked.filter(
        (r) => r.status === "archived",
      ).length;
      const bookmarksSaved = selectedLinked.filter(
        (r) =>
          r.tier === "bookmark" &&
          r.status !== "manual_attached" &&
          r.status !== "downloaded",
      ).length;
      state.syncState = {
        ...state.syncState,
        runId,
        status: "completed",
        startedAt: now,
        finishedAt: now,
        activeAccountId: onboardingAcct?.id ?? null,
        coursesTotal: selected.length || state.courses.length,
        coursesDone: selected.length || state.courses.length,
        filesDownloaded,
        articlesArchived,
        bookmarksSaved,
        stage: "done",
        message: "All selected courses synced cleanly.",
      };
      state.seeded = true;
      state.settings.onboardingCompleted = true;
      return { runId };
    }

    const targets =
      courseIds.length > 0
        ? state.courses.filter((c) => courseIds.includes(c.id))
        : state.courses;

    const syncedRows: SyncCourseProgress[] = [];
    const warnings = [] as SyncStateSnapshot["warnings"];

    for (const course of targets) {
      const acct = state.accounts.find((a) => a.id === course.institutionId);
      const isHidden = state.hiddenAccountIds.has(course.institutionId);
      const isUnavailable =
        !acct ||
        isHidden ||
        acct.sessionState === "disconnected" ||
        acct.sessionState === "expired";

      if (isUnavailable) {
        if (targets.length === 1) {
          throw {
            code: "AUTH_REQUIRED",
            message: `Reconnect ${course.institutionName ?? "your Canvas account"} to sync ${course.courseCode}.`,
          };
        }
        warnings.push({
          runId,
          accountId: course.institutionId,
          courseId: course.id,
          stage: "syllabus",
          message: `Skipped ${course.courseCode} (${course.institutionName ?? course.institutionId}) — account is disconnected or expired.`,
        });
        continue;
      }

      course.lastSyncedAt = now;
      if (course.syncStatus !== "partial") {
        course.syncStatus = "synced";
      }

      const courseLinked = Object.values(state.linkedResourcesById)
        .map((d) => d.resource)
        .filter((r) => r.courseId === course.id);
      const courseArticles = courseLinked.filter(
        (r) => r.status === "archived",
      ).length;
      const courseBookmarks = courseLinked.filter(
        (r) =>
          r.tier === "bookmark" &&
          r.status !== "manual_attached" &&
          r.status !== "downloaded",
      ).length;
      const isPartialHiddenFiles = course.syncStatus === "partial";
      const courseWarnings = isPartialHiddenFiles
        ? [
            `Files tab disabled by professor (403) — recovered ${course.filesCount} files from Modules & Pages instead.`,
          ]
        : [];
      if (isPartialHiddenFiles) {
        warnings.push({
          runId,
          accountId: course.institutionId,
          courseId: course.id,
          stage: "files",
          message: `${course.courseCode}: Files tab disabled by professor — recovered ${course.filesCount} files from Modules & Pages.`,
        });
      }

      syncedRows.push({
        courseId: course.id,
        institutionId: course.institutionId,
        institutionName: course.institutionName ?? acct.displayName,
        courseCode: course.courseCode,
        courseName: course.name,
        syncStatus: course.syncStatus,
        stage: "done",
        message: isPartialHiddenFiles
          ? "Recovered hidden files from pages & modules"
          : "Up to date",
        filesDownloaded: course.filesCount,
        articlesArchived: courseArticles,
        bookmarksSaved: courseBookmarks,
        warnings: courseWarnings,
      });
    }

    const filesDownloaded = syncedRows.reduce(
      (sum, row) => sum + row.filesDownloaded,
      0,
    );
    const articlesArchived = syncedRows.reduce(
      (sum, row) => sum + row.articlesArchived,
      0,
    );
    const bookmarksSaved = syncedRows.reduce(
      (sum, row) => sum + row.bookmarksSaved,
      0,
    );
    const skippedCount = warnings.filter((w) => w.stage === "syllabus").length;
    const partialCount = syncedRows.filter(
      (row) => row.syncStatus === "partial",
    ).length;

    state.syncState = {
      ...state.syncState,
      runId,
      status: warnings.length > 0 || partialCount > 0 ? "partial" : "completed",
      startedAt: now,
      finishedAt: now,
      activeAccountId: syncedRows.at(-1)?.institutionId ?? null,
      coursesTotal: syncedRows.length,
      coursesDone: syncedRows.length,
      filesDownloaded,
      articlesArchived,
      bookmarksSaved,
      stage: "done",
      message:
        skippedCount > 0
          ? `Synced ${syncedRows.length} courses (${skippedCount} skipped from disconnected accounts).`
          : partialCount > 0
            ? `Synced ${syncedRows.length} ${syncedRows.length === 1 ? "course" : "courses"} (${partialCount} partial — recovered hidden files).`
            : "All selected courses synced cleanly.",
      courses: syncedRows,
      warnings,
    };

    return { runId };
  },

  syncPause(): void {
    state.syncState = { ...state.syncState, status: "paused" };
  },

  syncResume(): void {
    state.syncState = {
      ...state.syncState,
      status: "completed",
      authRequiredReason: null,
      authRequiredAccountId: null,
      authRequiredInstitutionName: null,
      authRequiredInstitutionUrl: null,
      authRequiredAuthMethod: null,
    };
  },

  syncCancel(): void {
    state.syncState = { ...state.syncState, status: "cancelled" };
  },

  syncGetStatus(): SyncStateSnapshot {
    return { ...state.syncState };
  },

  syncStartSmart(scope: SyncScope, forceFull?: boolean): SyncStartResult {
    const eligible =
      scope === "active"
        ? state.courses.filter((c) => c.autoSyncEligible !== false)
        : state.courses;
    if (eligible.length === 0) {
      throw {
        code: "INVALID_INPUT",
        message:
          scope === "active"
            ? "No active courses are scheduled for sync. Choose Sync all courses or pin a course to Always include."
            : "No courses are archived in Locker yet.",
      };
    }
    const result = this.syncStart(
      eligible.map((c) => c.id),
      { forceFullResync: Boolean(forceFull), trigger: "manual" },
    );
    if (forceFull) {
      state.syncState = {
        ...state.syncState,
        message: `Fresh sync completed for ${eligible.length} ${eligible.length === 1 ? "course" : "courses"}.`,
      };
    }
    return result;
  },

  syncGetAutoStatus(): AutoSyncStatus {
    const enabled = state.settings.autoSyncEnabled ?? true;
    const cadence: AutoSyncCadence = state.settings.autoSyncCadence ?? "daily";
    const discoverMode: AutoDiscoverMode =
      state.settings.autoDiscoverCourses ?? "notify";
    const includeExternal = state.settings.autoSyncIncludeExternal ?? true;

    const activeCoursesCount = state.courses.filter(
      (c) => c.autoSyncEligible !== false,
    ).length;
    const archivedCoursesCount = state.courses.length - activeCoursesCount;

    const intervalMs =
      cadence === "every_6_hours"
        ? 6 * 3600 * 1000
        : cadence === "every_12_hours"
          ? 12 * 3600 * 1000
          : cadence === "daily"
            ? 24 * 3600 * 1000
            : null;
    const baseTime = state.lastAutoSyncAt
      ? new Date(state.lastAutoSyncAt).getTime()
      : Date.now();
    const nextAutoSyncAt =
      enabled && intervalMs !== null
        ? new Date(Math.max(Date.now(), baseTime + intervalMs)).toISOString()
        : null;

    const localKeys = new Set(
      state.courses.map(
        (c) => `${c.institutionId}:${c.canvasCourseId ?? c.id}`,
      ),
    );
    state.discoveredCourses = state.discoveredCourses.filter(
      (d) =>
        !localKeys.has(`${d.accountId}:${d.canvasCourseId}`) &&
        !state.dismissedDiscoveredKeys.has(
          `${d.accountId}:${d.canvasCourseId}`,
        ),
    );

    return {
      enabled,
      cadence,
      discoverMode,
      includeExternal,
      checkingDiscovery: false,
      lastAutoSyncAt: state.lastAutoSyncAt,
      nextAutoSyncAt,
      lastDiscoveryAt: state.lastDiscoveryAt,
      lastAutoSyncSummary: state.lastAutoSyncSummary,
      activeCoursesCount,
      archivedCoursesCount,
      discoveredCourses: [...state.discoveredCourses],
    };
  },

  syncCheckNewCourses(): AutoSyncStatus {
    const now = new Date().toISOString();
    const localKeys = new Set(
      state.courses.map(
        (c) => `${c.institutionId}:${c.canvasCourseId ?? c.id}`,
      ),
    );
    const visibleAccounts = state.accounts.filter(
      (a) =>
        !state.hiddenAccountIds.has(a.id) &&
        a.sessionState !== "disconnected" &&
        a.sessionState !== "expired",
    );
    const found: DiscoveredCourse[] = [];
    for (const acct of visibleAccounts) {
      const catalog = state.remoteCatalogByAccount[acct.id] ?? [];
      for (const spec of catalog) {
        const key = `${acct.id}:${spec.remoteId}`;
        if (
          localKeys.has(key) ||
          state.dismissedDiscoveredKeys.has(key) ||
          spec.accessRestricted
        ) {
          continue;
        }
        const isActive =
          spec.enrollmentState === "active" &&
          spec.workflowState !== "completed";
        if (isActive) {
          found.push({
            accountId: acct.id,
            institutionName: acct.displayName,
            canvasCourseId: spec.remoteId,
            courseCode: spec.courseCode,
            name: spec.name,
            termName: spec.termName,
            startAt: spec.startAt,
            endAt: spec.endAt,
            instructorNames: spec.instructorNames,
            activityReason: "Current term",
            discoveredAt: now,
          });
        }
      }
    }
    state.discoveredCourses = found;
    state.lastDiscoveryAt = now;
    return this.syncGetAutoStatus();
  },

  syncDismissDiscoveredCourse(
    accountId: string,
    canvasCourseId: number,
  ): AutoSyncStatus {
    state.dismissedDiscoveredKeys.add(`${accountId}:${canvasCourseId}`);
    state.discoveredCourses = state.discoveredCourses.filter(
      (d) =>
        !(d.accountId === accountId && d.canvasCourseId === canvasCourseId),
    );
    return this.syncGetAutoStatus();
  },

  courseSetSyncPolicy(
    courseId: number,
    policy: CourseSyncPolicy,
  ): CourseSummary {
    const course = state.courses.find((c) => c.id === courseId);
    if (!course) {
      throw { code: "INVALID_INPUT", message: `Course ${courseId} not found` };
    }
    course.autoSyncPolicy = policy;
    const activity: CourseActivityStatus =
      course.activityStatus ?? "active_today";
    course.autoSyncEligible =
      policy === "always"
        ? true
        : policy === "manual"
          ? false
          : activity === "active_today" ||
            course.syncStatus === "pending" ||
            course.syncStatus === "error";
    return { ...course };
  },

  libraryGetDashboard(): DashboardSummary {
    const activeCourseIds = new Set(state.courses.map((c) => c.id));
    const allFiles = Object.entries(state.filesByCourse)
      .filter(([courseId]) => activeCourseIds.has(Number(courseId)))
      .flatMap(([, entries]) => entries);
    const allLinked = Object.values(state.linkedResourcesById)
      .map((d) => d.resource)
      .filter((r) => activeCourseIds.has(r.courseId));
    const submissions = Object.values(state.assignmentsById).filter(
      (a) => activeCourseIds.has(a.courseId) && a.submission !== null,
    );
    const cs101 = state.courses.find((c) => c.id === 101);
    const recentItems: DashboardSummary["recentItems"] = [];

    if (cs101) {
      if (state.pagesById["101:week-4-readings"]) {
        recentItems.push({
          entityKind: "page",
          entityId: "101:week-4-readings",
          courseId: 101,
          courseCode: "CS 101",
          courseName: "Intro to Systems",
          title: "Week 4 Readings",
          subtitle: "5 referenced readings · Clean Reader",
          updatedAt: cs101.lastSyncedAt,
          localPath: state.pagesById["101:week-4-readings"].localMdPath,
          assetUrl: null,
        });
      }
      if (state.assignmentsById[1001]) {
        recentItems.push({
          entityKind: "assignment",
          entityId: "1001",
          courseId: 101,
          courseCode: "CS 101",
          courseName: "Intro to Systems",
          title: "HW 01 — Custom Memory Allocator",
          subtitle: "Graded 95/100 (A) · allocator.c, report.pdf",
          updatedAt: cs101.lastSyncedAt,
          localPath: state.assignmentsById[1001].localMdPath,
          assetUrl: null,
        });
      }
      if (state.linkedResourcesById["res:memory-hierarchy"]) {
        recentItems.push({
          entityKind: "article",
          entityId: "res:memory-hierarchy",
          courseId: 101,
          courseCode: "CS 101",
          courseName: "Intro to Systems",
          title: "Understanding the Modern Memory Hierarchy",
          subtitle: "Archived Article · 8 min read",
          updatedAt: cs101.lastSyncedAt,
          localPath:
            state.linkedResourcesById["res:memory-hierarchy"].resource
              .localPath,
          assetUrl: null,
        });
      }
      if (state.filesByCourse[101]?.[1]) {
        recentItems.push({
          entityKind: "file",
          entityId: "file:5002",
          courseId: 101,
          courseCode: "CS 101",
          courseName: "Intro to Systems",
          title: "Lecture 04 — Virtual Memory & Page Tables",
          subtitle: "PDF · 2.4 MB",
          updatedAt: cs101.lastSyncedAt,
          localPath: state.filesByCourse[101][1].item.localPath,
          assetUrl: null,
        });
      }
    }

    return {
      coursesArchived: state.courses.length,
      totalFiles:
        allFiles.length +
        allLinked.filter(
          (r) => r.status === "downloaded" || r.status === "manual_attached",
        ).length,
      totalArchivedArticles: allLinked.filter((r) => r.status === "archived")
        .length,
      totalBookmarks: allLinked.filter(
        (r) =>
          r.tier === "bookmark" &&
          r.status !== "manual_attached" &&
          r.status !== "downloaded",
      ).length,
      totalSubmissions: submissions.length,
      lastSyncedAt:
        state.courses
          .map((c) => c.lastSyncedAt)
          .filter((t): t is string => Boolean(t))
          .sort()
          .at(-1) ?? null,
      recentItems,
      courses: state.courses.map((c) => ({ ...c })),
    };
  },

  libraryListCourses(): CourseSummary[] {
    return state.courses.map((c) => ({ ...c }));
  },

  libraryGetCourseOverview(courseId: number): CourseOverview {
    const course =
      state.courses.find((c) => c.id === courseId) ?? state.courses[0];
    const syllabusByCourse: Record<number, string> = {
      101: `## Course Description\n\nCS 101 introduces computer systems from the programmer's perspective: data representation, C memory management, caches, virtual memory, linking, and concurrency.\n\n### Grading Breakdown\n| Component | Weight |\n| :--- | :--- |\n| Programming Assignments | 45% |\n| Lab Writeups | 15% |\n| Midterm Exam | 15% |\n| Final Systems Project | 25% |\n\n### Office Hours\nWednesdays 3:00–6:00 PM in Gates 204.`,
      204: `## Seminar Overview\n\nAn inquiry into knowledge, justification, epistemic injustice, and moral responsibility.\n\n> *Note: Canvas Files tab is disabled in this course; Locker automatically discovered and archived linked PDFs from weekly pages and modules.*`,
      240: `## Course Archive (Concluded)\n\nVector spaces, linear transformations, orthogonality, eigenvalues, spectral theorem, and SVD.`,
      ...state.customSyllabusByCourse,
    };
    const posts = this.libraryGetCoursePosts(course.id, "announcement");
    const files = this.libraryGetCourseLibrary(course.id).slice(0, 4);
    const syllabusRefs =
      course.id === 101 && state.linkedResourcesById["res:memory-hierarchy"]
        ? [state.linkedResourcesById["res:memory-hierarchy"].resource]
        : course.id === 204 && state.linkedResourcesById["res:sep-epistemology"]
          ? [state.linkedResourcesById["res:sep-epistemology"].resource]
          : [];

    return {
      course: { ...course },
      syllabusMarkdown: syllabusByCourse[course.id] ?? null,
      syllabusMdPath: `${course.termName}/${course.courseCode} - ${course.name}/Syllabus.md`,
      syllabusSnapshotAssetUrl: null,
      syllabusReferencedResources: syllabusRefs,
      latestAnnouncements: posts,
      recentFiles: files,
      vaultCourseRelativePath: `${course.termName}/${course.courseCode} - ${course.name}`,
      externalTools: (state.externalToolsByCourse[course.id] ?? []).map(
        (t) => ({
          ...t,
        }),
      ),
    };
  },

  libraryGetCourseModules(courseId: number): ModuleWithItems[] {
    return (state.modulesByCourse[courseId] ?? []).map((m) => ({
      ...m,
      items: m.items.map((it) => ({ ...it })),
    }));
  },

  libraryGetCourseLibrary(
    courseId: number,
    filter?: LibraryFilter,
  ): LibraryItem[] {
    const nativeItems = (state.filesByCourse[courseId] ?? []).map((e) => ({
      ...e.item,
    }));
    const linkedItems = Object.values(state.linkedResourcesById)
      .filter((d) => d.resource.courseId === courseId)
      .map((d) => linkedResourceToLibraryItem(d.resource));

    let combined = [...nativeItems, ...linkedItems];

    if (filter?.category && filter.category !== "all") {
      combined = combined.filter((i) => i.category === filter.category);
    }
    if (filter?.query?.trim()) {
      const q = filter.query.trim().toLowerCase();
      combined = combined.filter(
        (i) =>
          i.title.toLowerCase().includes(q) ||
          (i.filename ?? "").toLowerCase().includes(q) ||
          (i.domain ?? "").toLowerCase().includes(q),
      );
    }
    const sortBy = filter?.sortBy ?? "name";
    const dir = filter?.sortDesc ? -1 : 1;
    combined.sort((a, b) => {
      if (sortBy === "size") {
        return ((a.sizeBytes ?? 0) - (b.sizeBytes ?? 0)) * dir;
      }
      if (sortBy === "date") {
        return (a.updatedAt ?? "").localeCompare(b.updatedAt ?? "") * dir;
      }
      return a.title.localeCompare(b.title) * dir;
    });

    return combined;
  },

  libraryGetPageDetail(pageId: string): PageDetail {
    const page = state.pagesById[pageId];
    if (!page) {
      throw { code: "INVALID_INPUT", message: `Page not found: ${pageId}` };
    }
    // Always reflect latest linked resource states (e.g., after manual attach!)
    const freshResources = page.referencedResources.map(
      (r) => state.linkedResourcesById[r.id]?.resource ?? r,
    );
    return {
      ...page,
      referencedResources: freshResources,
    };
  },

  libraryGetCourseAssignments(
    courseId: number,
  ): AssignmentWithSubmissionSummary[] {
    return Object.values(state.assignmentsById)
      .filter((a) => a.courseId === courseId)
      .map((a) => ({
        id: a.id,
        courseId: a.courseId,
        name: a.name,
        htmlUrl: a.htmlUrl,
        dueAt: a.dueAt,
        pointsPossible: a.pointsPossible,
        submissionTypes: a.submissionTypes,
        updatedAt: a.updatedAt,
        localMdPath: a.localMdPath,
        submissionId: a.submission?.id ?? null,
        workflowState: a.submission?.workflowState ?? "unsubmitted",
        submissionType: a.submission?.submissionType ?? null,
        submittedAt: a.submission?.submittedAt ?? null,
        score: a.submission?.score ?? null,
        grade: a.submission?.grade ?? null,
        late: a.submission?.late ?? false,
        missing: a.submission?.missing ?? false,
        attachmentNames:
          a.submission?.attachments.map((att) => att.displayName) ?? [],
        commentsCount: a.submission?.comments.length ?? 0,
        externalPlatform: a.externalPlatform ?? null,
        externalToolUrl: a.externalToolUrl ?? null,
        isQuizLti: a.isQuizLti ?? false,
        externalSubmissionCount: a.externalSubmissions?.length ?? 0,
        hasManualLocalSubmission: (a.externalSubmissions ?? []).some(
          (s) => s.platform === "manual_local",
        ),
      }));
  },

  libraryGetAssignmentDetail(assignmentId: number): AssignmentDetail {
    const detail = state.assignmentsById[assignmentId];
    if (!detail) {
      throw {
        code: "INVALID_INPUT",
        message: `Assignment not found: ${assignmentId}`,
      };
    }
    return {
      ...detail,
      externalSubmissions: (detail.externalSubmissions ?? []).map((s) => ({
        ...s,
        files: s.files.map((f) => ({ ...f })),
      })),
      commentAttachments: (detail.commentAttachments ?? []).map((a) => ({
        ...a,
      })),
    };
  },

  libraryGetGlobalMyWork(filter?: MyWorkFilter): GlobalSubmissionEntry[] {
    const activeCourseIds = new Set(state.courses.map((c) => c.id));
    let entries: GlobalSubmissionEntry[] = [
      ...Object.values(state.assignmentsById)
        .filter(
          (a) =>
            activeCourseIds.has(a.courseId) &&
            (a.submission !== null || (a.externalSubmissions?.length ?? 0) > 0),
        )
        .map((a) => {
          const course = state.courses.find((c) => c.id === a.courseId);
          const sub = a.submission;
          const extSubs = a.externalSubmissions ?? [];
          const hasManualLocalSubmission = extSubs.some(
            (s) => s.platform === "manual_local",
          );
          if (sub) {
            return {
              submissionId: sub.id,
              assignmentId: a.id,
              assignmentName: a.name,
              courseId: a.courseId,
              courseCode: a.courseCode,
              courseName: a.courseName,
              termName: course?.termName ?? "Undated",
              dueAt: a.dueAt,
              submittedAt: sub.submittedAt,
              workflowState: sub.workflowState,
              submissionType: sub.submissionType,
              submissionTypes: a.submissionTypes,
              submittedUrl: sub.submittedUrl,
              score: sub.score,
              pointsPossible: a.pointsPossible,
              grade: sub.grade,
              late: sub.late,
              missing: sub.missing,
              attachments: sub.attachments,
              commentsCount: sub.comments.length,
              externalPlatform: a.externalPlatform ?? null,
              externalSubmissionCount: extSubs.length,
              isStandaloneExternal: false,
              hasManualLocalSubmission,
            };
          }
          const primaryExt =
            extSubs.find((s) => s.score != null) ??
            extSubs.find((s) => s.platform !== "manual_local") ??
            extSubs[0];
          const extAttachments = extSubs
            .flatMap((es) => es.files)
            .map((f, fIdx) => ({
              id: -(a.id * 100 + fIdx + 1),
              submissionId: -a.id,
              assignmentId: a.id,
              courseId: a.courseId,
              displayName: f.displayName,
              filename: f.filename,
              contentType: f.contentType,
              sizeBytes: f.sizeBytes,
              sourceUrl: null,
              localPath: f.localPath ?? null,
              assetUrl: f.assetUrl ?? null,
              downloadStatus: f.downloadStatus,
              errorMessage: null,
            }));
          const derivedWorkflowState =
            primaryExt?.status === "graded" || primaryExt?.score != null
              ? "graded"
              : primaryExt?.status && primaryExt.status !== "manual"
                ? primaryExt.status
                : "submitted";
          return {
            submissionId: -a.id,
            assignmentId: a.id,
            assignmentName: a.name,
            courseId: a.courseId,
            courseCode: a.courseCode,
            courseName: a.courseName,
            termName: course?.termName ?? "Undated",
            dueAt: a.dueAt,
            submittedAt: primaryExt?.submittedAt ?? null,
            workflowState: derivedWorkflowState,
            submissionType: "external_tool",
            submissionTypes: a.submissionTypes,
            submittedUrl: primaryExt?.sourceUrl ?? null,
            score: primaryExt?.score ?? null,
            pointsPossible: a.pointsPossible ?? primaryExt?.maxScore ?? null,
            grade: null,
            late: false,
            missing: false,
            attachments: extAttachments,
            commentsCount: 0,
            externalPlatform:
              a.externalPlatform ??
              (primaryExt?.platform as ExternalPlatformKind | undefined) ??
              null,
            externalSubmissionCount: extSubs.length,
            isStandaloneExternal: false,
            hasManualLocalSubmission,
          };
        }),
      ...state.unassignedExternalSubmissions.map((sub, idx) => {
        const course =
          sub.courseId != null
            ? state.courses.find((c) => c.id === sub.courseId)
            : undefined;
        const syntheticId = -2001 - idx;
        const resolvedCourseId = sub.courseId ?? 0;
        return {
          submissionId: syntheticId,
          assignmentId: syntheticId,
          assignmentName: sub.title,
          courseId: resolvedCourseId,
          courseCode: course?.courseCode ?? sub.platform,
          courseName: course?.name ?? "Standalone Course",
          termName: course?.termName ?? "Standalone",
          dueAt: null,
          submittedAt: sub.submittedAt ?? null,
          workflowState:
            sub.status ?? (sub.score != null ? "graded" : "submitted"),
          submissionType: "external_tool",
          submissionTypes: ["external_tool"],
          submittedUrl: sub.sourceUrl ?? null,
          score: sub.score ?? null,
          pointsPossible: sub.maxScore ?? null,
          grade: null,
          late: false,
          missing: false,
          attachments: sub.files.map((f, fIdx) => ({
            id: -20000 - idx * 100 - fIdx,
            submissionId: syntheticId,
            assignmentId: syntheticId,
            courseId: resolvedCourseId,
            displayName: f.displayName,
            filename: f.filename,
            contentType: f.contentType,
            sizeBytes: f.sizeBytes,
            sourceUrl: null,
            localPath: f.localPath ?? null,
            assetUrl: f.assetUrl ?? null,
            downloadStatus: f.downloadStatus,
            errorMessage: null,
          })),
          commentsCount: 0,
          externalPlatform: sub.platform as ExternalPlatformKind,
          externalSubmissionCount: 1,
          externalSubmissionId: sub.id,
          isStandaloneExternal: resolvedCourseId <= 0,
          externalCourseLinkId: null,
          hasManualLocalSubmission: sub.platform === "manual_local",
        };
      }),
      ...state.standaloneExternalSubmissions.map((entry) => ({
        ...entry,
        isStandaloneExternal: entry.courseId <= 0,
        hasManualLocalSubmission:
          entry.hasManualLocalSubmission ??
          entry.externalPlatform === "manual_local",
        attachments: entry.attachments.map((att) => ({ ...att })),
      })),
    ];

    if (filter?.termNames && filter.termNames.length > 0) {
      const allowedRaw = new Set(
        filter.termNames.map((t) => t.trim().toLowerCase()).filter(Boolean),
      );
      const allowedCanonical = new Set(
        filter.termNames.map((t) => canonicalTermKey(t)).filter(Boolean),
      );
      if (allowedRaw.size > 0 || allowedCanonical.size > 0) {
        entries = entries.filter(
          (e) =>
            allowedRaw.has(e.termName.trim().toLowerCase()) ||
            allowedCanonical.has(canonicalTermKey(e.termName)),
        );
      }
    } else if (filter?.termName) {
      const targetRaw = filter.termName.trim().toLowerCase();
      const targetCanonical = canonicalTermKey(filter.termName);
      entries = entries.filter(
        (e) =>
          e.termName.trim().toLowerCase() === targetRaw ||
          (targetCanonical !== "" &&
            canonicalTermKey(e.termName) === targetCanonical),
      );
    }
    if (filter?.courseId) {
      entries = entries.filter((e) => e.courseId === filter.courseId);
    }
    if (filter?.submissionType) {
      entries = entries.filter((e) => {
        if (filter.submissionType === "external_tool") {
          return (
            e.submissionType === "external_tool" ||
            (e.submissionTypes ?? []).includes("external_tool") ||
            Boolean(e.externalPlatform && e.externalPlatform !== "new_quizzes")
          );
        }
        if (filter.submissionType === "quizzes") {
          return (
            e.submissionType === "online_quiz" ||
            (e.submissionTypes ?? []).includes("online_quiz") ||
            e.externalPlatform === "new_quizzes"
          );
        }
        if (filter.submissionType === "on_paper") {
          return (
            e.submissionType === "on_paper" ||
            e.submissionType === "none" ||
            (e.submissionTypes ?? []).includes("on_paper") ||
            (e.submissionTypes ?? []).includes("none")
          );
        }
        if (filter.submissionType === "has_local_files") {
          return (
            e.attachments.length > 0 || (e.externalSubmissionCount ?? 0) > 0
          );
        }
        return e.submissionType === filter.submissionType;
      });
    }
    if (filter?.fileExtension) {
      const targetExt = filter.fileExtension.replace(/^\./, "").toLowerCase();
      entries = entries.filter((e) =>
        e.attachments.some(
          (att) => getFileExtension(att.filename) === targetExt,
        ),
      );
    }
    if (filter?.gradeStatus) {
      entries = entries.filter((e) => {
        if (filter.gradeStatus === "graded")
          return e.workflowState === "graded";
        if (filter.gradeStatus === "submitted")
          return e.workflowState === "submitted";
        if (filter.gradeStatus === "pending_review")
          return e.workflowState === "pending_review";
        if (filter.gradeStatus === "unsubmitted")
          return e.workflowState === "unsubmitted";
        if (filter.gradeStatus === "missing") return e.missing;
        return true;
      });
    }
    if (filter?.query?.trim()) {
      const q = filter.query.trim().toLowerCase();
      entries = entries.filter(
        (e) =>
          e.assignmentName.toLowerCase().includes(q) ||
          e.courseCode.toLowerCase().includes(q) ||
          e.attachments.some(
            (a) =>
              a.displayName.toLowerCase().includes(q) ||
              a.filename.toLowerCase().includes(q),
          ),
      );
    }

    return entries;
  },

  libraryGetCoursePosts(courseId: number, postType?: PostType): PostSummary[] {
    return Object.values(state.postsById)
      .filter(
        (p) =>
          p.courseId === courseId && (!postType || p.postType === postType),
      )
      .map((p) => ({
        id: p.id,
        courseId: p.courseId,
        postType: p.postType,
        title: p.title,
        authorName: p.authorName,
        postedAt: p.postedAt,
        htmlUrl: p.htmlUrl,
        excerpt: p.bodyMarkdown.slice(0, 140),
        localMdPath: p.localMdPath,
        replyCount: p.replies.length,
      }));
  },

  libraryGetPostDetail(postId: number): PostDetail {
    const post = state.postsById[postId];
    if (!post) {
      throw { code: "INVALID_INPUT", message: `Post not found: ${postId}` };
    }
    return { ...post };
  },

  libraryGetLinkedResourceDetail(resourceId: string): LinkedResourceDetail {
    const detail = state.linkedResourcesById[resourceId];
    if (!detail) {
      throw {
        code: "INVALID_INPUT",
        message: `Linked resource not found: ${resourceId}`,
      };
    }
    return { ...detail, resource: { ...detail.resource } };
  },

  libraryAttachLocalFileToResource(
    resourceId: string,
    sourceFilePath: string,
  ): LinkedResourceDetail {
    const detail = state.linkedResourcesById[resourceId];
    if (!detail) {
      throw {
        code: "INVALID_INPUT",
        message: `Linked resource not found: ${resourceId}`,
      };
    }
    const filename =
      sourceFilePath.split(/[\\/]/).pop() || "attached-reading.pdf";
    const ext = getFileExtension(filename);
    const course = state.courses.find((c) => c.id === detail.resource.courseId);
    const fallbackTerm = getDemoTimeContext().activeTermName;
    const localPath = `${course?.termName ?? fallbackTerm}/${course?.courseCode ?? "CS 101"} - ${course?.name ?? "Course"}/Readings/${filename}`;

    detail.resource = {
      ...detail.resource,
      status: "manual_attached",
      tier: "external_file",
      contentType: ext === "pdf" ? "application/pdf" : "text/plain",
      sizeBytes: 1_240_500,
      localPath,
      errorMessage: null,
      fetchedAt: new Date().toISOString(),
    };
    detail.bodyMarkdown =
      detail.bodyMarkdown ??
      `Manually attached local file: ${filename}. Indexed into local search.`;

    // Also update any page references
    for (const page of Object.values(state.pagesById)) {
      page.referencedResources = page.referencedResources.map((r) =>
        r.id === resourceId ? detail.resource : r,
      );
    }

    return { ...detail, resource: { ...detail.resource } };
  },

  libraryAttachLocalSubmission(
    assignmentId: number,
    filePaths: string[],
  ): AssignmentDetail {
    const detail = state.assignmentsById[assignmentId];
    if (!detail) {
      throw {
        code: "INVALID_INPUT",
        message: `Assignment not found: ${assignmentId}`,
      };
    }
    if (!filePaths || filePaths.length === 0) {
      throw {
        code: "INVALID_INPUT",
        message: "Select at least one local file to attach.",
      };
    }

    const course = state.courses.find((c) => c.id === detail.courseId);
    const fallbackTerm = getDemoTimeContext().activeTermName;
    const now = new Date().toISOString();
    const submissionId = `manual-sub-${assignmentId}`;
    const newFiles: ExternalSubmissionFileDto[] = filePaths.map((fp, idx) => {
      const filename = fp.split(/[\\/]/).pop() || `attachment-${idx + 1}.pdf`;
      const ext = getFileExtension(filename);
      const contentType =
        ext === "pdf"
          ? "application/pdf"
          : ext === "zip"
            ? "application/zip"
            : ext === "md"
              ? "text/markdown"
              : "application/octet-stream";
      const localPath = `${course?.termName ?? fallbackTerm}/${course?.courseCode ?? detail.courseCode} - ${course?.name ?? detail.courseName}/Assignments/${detail.name}/My Submission/${filename}`;
      return {
        id: `${submissionId}-file-${filename.toLowerCase().replace(/[^a-z0-9.]+/g, "-")}`,
        externalSubmissionId: submissionId,
        fileRole: "manual_attachment",
        displayName: filename,
        filename,
        contentType,
        sizeBytes: 342_120,
        localPath,
        assetUrl: null,
        downloadStatus: "downloaded",
      };
    });

    const existingList = detail.externalSubmissions ?? [];
    const existingManualIdx = existingList.findIndex(
      (s) => s.platform === "manual_local",
    );
    if (existingManualIdx >= 0) {
      const existingManual = existingList[existingManualIdx];
      const mergedFiles = [...existingManual.files];
      for (const file of newFiles) {
        const dupIdx = mergedFiles.findIndex(
          (f) => f.filename === file.filename,
        );
        if (dupIdx >= 0) {
          mergedFiles[dupIdx] = file;
        } else {
          mergedFiles.push(file);
        }
      }
      existingList[existingManualIdx] = {
        ...existingManual,
        submittedAt: now,
        files: mergedFiles,
      };
      detail.externalSubmissions = [...existingList];
    } else {
      const manualSub: ExternalSubmissionDto = {
        id: submissionId,
        courseId: detail.courseId,
        assignmentId: detail.id,
        platform: "manual_local",
        externalAssignmentId: String(detail.id),
        externalSubmissionId: `manual-${detail.id}`,
        title: `${detail.name} — Local Submission`,
        sourceUrl: null,
        status: "manual",
        score: null,
        maxScore: detail.pointsPossible,
        submittedAt: now,
        rubricJson: null,
        autograderJson: null,
        regradesJson: null,
        feedbackMdPath: null,
        files: newFiles,
      };
      detail.externalSubmissions = [...existingList, manualSub];
    }
    return this.libraryGetAssignmentDetail(assignmentId);
  },

  // --- External Platform Connectors ---
  connectorListAccounts(): ExternalAccount[] {
    return state.externalAccounts.map((a) => ({ ...a }));
  },

  connectorConnectGradescopeWebview(baseUrl?: string): ExternalAccount {
    const now = new Date().toISOString();
    const timeCtx = getDemoTimeContext();
    const normalized = (
      baseUrl?.trim() || "https://www.gradescope.com"
    ).replace(/\/+$/, "");
    const id = `ext-gradescope-${normalized.replace(/[^a-z0-9]/gi, "").toLowerCase()}`;
    const existing = state.externalAccounts.find((a) => a.id === id);
    const links: ExternalCourseLink[] = state.externalCourseLinksByAccount[
      id
    ] ?? [
      {
        id: `${id}-link-45101`,
        courseId: 101,
        externalAccountId: id,
        platform: "gradescope",
        externalCourseId: "45101",
        externalCode: "CS 101",
        externalName: "Intro to Systems",
        externalTerm: timeCtx.activeTermSeasonYear,
        matchConfidence: "exact",
        syncEnabled: true,
        lastSyncedAt: null,
      },
      {
        id: `${id}-link-45240`,
        courseId: 240,
        externalAccountId: id,
        platform: "gradescope",
        externalCourseId: "45240",
        externalCode: "MATH 240",
        externalName: "Linear Algebra & Proofs",
        externalTerm: timeCtx.pastTermSeasonYear,
        matchConfidence: "fuzzy",
        syncEnabled: true,
        lastSyncedAt: null,
      },
      {
        id: `${id}-link-45109`,
        courseId: null,
        externalAccountId: id,
        platform: "gradescope",
        externalCourseId: "45109",
        externalCode: "CS 4510",
        externalName: "Automata & Complexity",
        externalTerm: timeCtx.activeTermSeasonYear,
        matchConfidence: "unmatched",
        syncEnabled: true,
        lastSyncedAt: null,
      },
    ];
    state.externalCourseLinksByAccount[id] = links;
    const linkedCoursesCount = links.filter(
      (l) => l.courseId != null && l.syncEnabled,
    ).length;

    const account: ExternalAccount = {
      id,
      platform: "gradescope",
      baseUrl: normalized,
      displayName: "Gradescope",
      authMethod: "sso_cookie",
      externalUserId: "gs-user-101",
      userName: "Alex Rivera",
      userEmail: "arivera@demo.edu",
      region: null,
      isDisconnected: false,
      sessionExpired: false,
      linkedCoursesCount,
      lastVerifiedAt: now,
      createdAt: existing?.createdAt ?? now,
    };

    if (existing) {
      Object.assign(existing, account);
    } else {
      state.externalAccounts.push(account);
    }
    return { ...account };
  },

  connectorDisconnect(accountId: string): void {
    const acct = state.externalAccounts.find((a) => a.id === accountId);
    if (acct) {
      acct.isDisconnected = true;
    }
  },

  connectorRemoveAccount(accountId: string, deleteLocalData: boolean): void {
    const idx = state.externalAccounts.findIndex((a) => a.id === accountId);
    if (idx === -1) return;
    const [removed] = state.externalAccounts.splice(idx, 1);
    const removedLinkIds = new Set(
      (state.externalCourseLinksByAccount[accountId] ?? []).map((l) => l.id),
    );
    delete state.externalCourseLinksByAccount[accountId];
    if (deleteLocalData && removed) {
      for (const a of Object.values(state.assignmentsById)) {
        if (a.externalSubmissions) {
          a.externalSubmissions = a.externalSubmissions.filter(
            (s) => s.platform !== removed.platform,
          );
        }
      }
      state.unassignedExternalSubmissions =
        state.unassignedExternalSubmissions.filter(
          (s) => s.platform !== removed.platform,
        );
      state.standaloneExternalSubmissions =
        state.standaloneExternalSubmissions.filter(
          (s) =>
            !(
              s.externalPlatform === removed.platform &&
              (!s.externalCourseLinkId ||
                removedLinkIds.has(s.externalCourseLinkId))
            ),
        );
    }
  },

  connectorFetchRemoteCourses(accountId: string): ExternalCourseLink[] {
    return (state.externalCourseLinksByAccount[accountId] ?? []).map((l) => ({
      ...l,
    }));
  },

  connectorLinkCourse(
    linkId: string,
    courseId: number | null,
    syncEnabled: boolean,
  ): ExternalCourseLink {
    for (const [accountId, links] of Object.entries(
      state.externalCourseLinksByAccount,
    )) {
      const target = links.find((l) => l.id === linkId);
      if (target) {
        const existingCourseId = target.courseId ?? null;
        target.courseId = courseId;
        target.syncEnabled = syncEnabled;
        if (courseId !== existingCourseId) {
          target.matchConfidence = "manual";
        }
        const acct = state.externalAccounts.find((a) => a.id === accountId);
        if (acct) {
          acct.linkedCoursesCount = links.filter(
            (l) => l.courseId != null && l.syncEnabled,
          ).length;
        }
        if (courseId != null) {
          const targetCourse = state.courses.find((c) => c.id === courseId);
          if (targetCourse) {
            reconcileStandaloneForLink(target, targetCourse);
          }
        }
        return { ...target };
      }
    }
    throw {
      code: "INVALID_INPUT",
      message: `Course link not found: ${linkId}`,
    };
  },

  connectorListExternalSubmissions(courseId: number): ExternalSubmissionDto[] {
    const linked = Object.values(state.assignmentsById)
      .filter((a) => a.courseId === courseId)
      .flatMap((a) => a.externalSubmissions ?? []);
    const unassigned = state.unassignedExternalSubmissions.filter(
      (s) => s.courseId === courseId,
    );
    return [...linked, ...unassigned].map((s) => ({
      ...s,
      files: s.files.map((f) => ({ ...f })),
    }));
  },

  connectorLinkSubmission(
    externalSubmissionId: string,
    assignmentId: number | null,
  ): void {
    let found: ExternalSubmissionDto | null = null;
    for (const a of Object.values(state.assignmentsById)) {
      if (!a.externalSubmissions) continue;
      const idx = a.externalSubmissions.findIndex(
        (s) => s.id === externalSubmissionId,
      );
      if (idx !== -1) {
        found = a.externalSubmissions[idx];
        a.externalSubmissions.splice(idx, 1);
        break;
      }
    }
    if (!found) {
      const uIdx = state.unassignedExternalSubmissions.findIndex(
        (s) => s.id === externalSubmissionId,
      );
      if (uIdx !== -1) {
        found = state.unassignedExternalSubmissions[uIdx];
        state.unassignedExternalSubmissions.splice(uIdx, 1);
      }
    }
    if (!found) return;

    if (assignmentId != null && state.assignmentsById[assignmentId]) {
      const targetAssignment = state.assignmentsById[assignmentId];
      found.assignmentId = assignmentId;
      found.courseId = targetAssignment.courseId;
      targetAssignment.externalSubmissions = [
        ...(targetAssignment.externalSubmissions ?? []),
        found,
      ];
    } else {
      found.assignmentId = null;
      state.unassignedExternalSubmissions.push(found);
    }
  },

  connectorSyncGetStatus(): ExternalSyncRunSnapshot {
    return {
      ...state.externalSyncState,
      warnings: [...state.externalSyncState.warnings],
      summary: state.externalSyncState.summary
        ? {
            ...state.externalSyncState.summary,
            warnings: [...state.externalSyncState.summary.warnings],
          }
        : null,
    };
  },

  connectorSyncCancel(
    onFinished?: (ev: ExternalSyncFinishedEvent) => void,
  ): ExternalSyncRunSnapshot {
    clearDemoExternalSyncTimers();
    if (state.externalSyncState.status === "running") {
      const now = new Date().toISOString();
      const runId = state.externalSyncState.runId ?? `ext-sync-${Date.now()}`;
      const summary: ExternalSyncResult = {
        runId,
        accountsSynced: state.externalSyncState.accountId ? 1 : 0,
        coursesSynced: state.externalSyncState.coursesDone,
        submissionsSynced: state.externalSyncState.submissionsSynced,
        filesDownloaded: state.externalSyncState.filesDownloaded,
        warnings: [...state.externalSyncState.warnings],
      };
      state.externalSyncState = {
        ...state.externalSyncState,
        status: "cancelled",
        finishedAt: now,
        activeCourseName: null,
        activeItemLabel: null,
        message: "External sync cancelled.",
        summary,
      };
      onFinished?.({
        runId,
        status: "cancelled",
        summary,
        errorMessage: null,
      });
    }
    return this.connectorSyncGetStatus();
  },

  connectorSyncStart(
    params?: {
      accountId?: string;
      courseId?: number;
    },
    callbacks?: {
      onProgress?: (ev: ExternalSyncProgressEvent) => void;
      onFinished?: (ev: ExternalSyncFinishedEvent) => void;
    },
  ): ExternalSyncRunSnapshot {
    if (state.externalSyncState.status === "running") {
      throw {
        code: "INVALID_INPUT",
        message: "An external platform sync is already running.",
      };
    }

    const startedAt = new Date().toISOString();
    const runId = `ext-sync-${Date.now()}`;
    const targetAccounts = state.externalAccounts.filter(
      (a) =>
        !a.isDisconnected &&
        !a.sessionExpired &&
        (!params?.accountId || a.id === params.accountId),
    );
    const workItems: Array<{
      acct: ExternalAccount;
      link: ExternalCourseLink;
    }> = [];
    for (const acct of targetAccounts) {
      const links = (state.externalCourseLinksByAccount[acct.id] ?? []).filter(
        (l) =>
          l.syncEnabled &&
          (params?.courseId === undefined || l.courseId === params.courseId),
      );
      for (const link of links) {
        workItems.push({ acct, link });
      }
    }

    const firstAccount = targetAccounts[0] ?? null;
    const firstLink = workItems[0]?.link ?? null;
    const coursesTotal = workItems.length;
    const itemsTotal = Math.max(coursesTotal, coursesTotal * 2);

    state.externalSyncState = {
      runId,
      status: "running",
      startedAt,
      finishedAt: null,
      platform: firstAccount?.platform ?? null,
      accountId: params?.accountId ?? firstAccount?.id ?? null,
      accountName:
        targetAccounts.length === 1
          ? (firstAccount?.displayName ?? null)
          : targetAccounts.length > 1
            ? `${targetAccounts.length} external platforms`
            : null,
      activeCourseName: firstLink
        ? `${firstLink.externalCode ? `${firstLink.externalCode} · ` : ""}${firstLink.externalName}`
        : null,
      activeItemLabel: firstLink ? "Checking submissions…" : "Preparing sync…",
      coursesDone: 0,
      coursesTotal,
      itemsDone: 0,
      itemsTotal,
      filesDownloaded: 0,
      submissionsSynced: 0,
      message: firstLink
        ? `Syncing ${firstLink.externalName}…`
        : "Checking external platforms…",
      warnings: [],
      summary: null,
      errorMessage: null,
    };

    const initialSnapshot = this.connectorSyncGetStatus();
    const delayMs = isVitestRuntime() ? 0 : 140;

    const executeDemoSync = () => {
      if (
        state.externalSyncState.runId !== runId ||
        state.externalSyncState.status !== "running"
      ) {
        return;
      }
      const now = new Date().toISOString();
      let coursesSynced = 0;
      let submissionsSynced = 0;
      let filesDownloaded = 0;

      for (const { acct, link } of workItems) {
        const courseLabel = link.externalCode
          ? `${link.externalCode} · ${link.externalName}`
          : link.externalName;
        const itemLabel = "Fetching graded PDF & rubric…";

        const progressEvent: ExternalSyncProgressEvent = {
          runId,
          status: "running",
          platform: acct.platform,
          accountId: acct.id,
          accountName: acct.displayName,
          activeCourseName: courseLabel,
          activeItemLabel: itemLabel,
          coursesDone: coursesSynced,
          coursesTotal,
          itemsDone: Math.min(itemsTotal, coursesSynced * 2 + 1),
          itemsTotal,
          filesDownloaded,
          submissionsSynced,
          message: itemLabel,
        };
        state.externalSyncState = {
          ...state.externalSyncState,
          platform: acct.platform,
          accountId: acct.id,
          accountName: acct.displayName,
          activeCourseName: courseLabel,
          activeItemLabel: itemLabel,
          coursesDone: progressEvent.coursesDone,
          itemsDone: progressEvent.itemsDone,
          filesDownloaded,
          submissionsSynced,
          message: itemLabel,
        };
        callbacks?.onProgress?.(progressEvent);

        link.lastSyncedAt = now;
        coursesSynced += 1;

        if (acct.platform === "gradescope" && link.courseId === 101) {
          const a1003 = state.assignmentsById[1003];
          if (a1003) {
            const subId = `gs-sub-${link.externalCourseId}-1003`;
            const existing = (a1003.externalSubmissions ?? []).some(
              (s) => s.id === subId,
            );
            if (!existing) {
              const cs101Term =
                state.courses.find((c) => c.id === 101)?.termName ??
                getDemoTimeContext().activeTermName;
              a1003.externalPlatform = "gradescope";
              a1003.externalToolUrl =
                "https://www.gradescope.com/courses/45101/assignments/8803";
              a1003.externalSubmissions = [
                ...(a1003.externalSubmissions ?? []),
                {
                  id: subId,
                  courseId: 101,
                  assignmentId: 1003,
                  platform: "gradescope",
                  externalAssignmentId: "8803",
                  externalSubmissionId: "992104",
                  title: "Final Project Proposal",
                  sourceUrl:
                    "https://www.gradescope.com/courses/45101/assignments/8803/submissions/992104",
                  status: "graded",
                  score: 24,
                  maxScore: 25,
                  submittedAt: now,
                  rubricJson: JSON.stringify({
                    items: [
                      {
                        questionTitle: "Q1: Research Question",
                        description: "Clear hypothesis and systems motivation",
                        weight: 10,
                        applied: true,
                      },
                      {
                        questionTitle: "Q2: Benchmark Plan",
                        description: "Missing memory-bandwidth baseline metric",
                        weight: -1,
                        applied: true,
                      },
                    ],
                    comments: ["Great systems proposal scope!"],
                  }),
                  autograderJson: null,
                  regradesJson: JSON.stringify([
                    {
                      questionTitle: "Q2: Benchmark Plan",
                      status: "resolved",
                      studentComment:
                        "Added bandwidth baseline on page 2 paragraph 3.",
                      staffResponse:
                        "Confirmed — kept -1 since units were omitted in table.",
                    },
                  ]),
                  feedbackMdPath: `${cs101Term}/CS 101 - Intro to Systems/Assignments/Final Project Proposal/My Submission/Gradescope Feedback.md`,
                  files: [
                    {
                      id: `${subId}-graded`,
                      externalSubmissionId: subId,
                      fileRole: "graded_pdf",
                      displayName: "Graded Copy.pdf",
                      filename: "Graded Copy.pdf",
                      contentType: "application/pdf",
                      sizeBytes: 512_400,
                      localPath: `${cs101Term}/CS 101 - Intro to Systems/Assignments/Final Project Proposal/My Submission/Gradescope/Graded Copy.pdf`,
                      assetUrl: null,
                      downloadStatus: "downloaded",
                    },
                    {
                      id: `${subId}-orig`,
                      externalSubmissionId: subId,
                      fileRole: "original_pdf",
                      displayName: "Original.pdf",
                      filename: "Original.pdf",
                      contentType: "application/pdf",
                      sizeBytes: 420_100,
                      localPath: `${cs101Term}/CS 101 - Intro to Systems/Assignments/Final Project Proposal/My Submission/Gradescope/Original.pdf`,
                      assetUrl: null,
                      downloadStatus: "downloaded",
                    },
                  ],
                },
              ];
              submissionsSynced += 1;
              filesDownloaded += 2;
            }
          }
        } else if (acct.platform === "gradescope" && link.courseId == null) {
          const extSubId = `gs-standalone-${link.externalCourseId}-hw1`;
          if (
            !state.standaloneExternalSubmissions.some(
              (s) => s.externalSubmissionId === extSubId,
            )
          ) {
            state.standaloneExternalSubmissions.push({
              submissionId: -1001 - state.standaloneExternalSubmissions.length,
              assignmentId: -1001 - state.standaloneExternalSubmissions.length,
              assignmentName: "HW 1 — DFA & Regular Languages",
              courseId: 0,
              courseCode: link.externalCode ?? link.externalName,
              courseName: link.externalName,
              termName: link.externalTerm ?? "Standalone",
              dueAt: null,
              submittedAt: now,
              workflowState: "graded",
              submissionType: "external_tool",
              submissionTypes: ["external_tool"],
              submittedUrl: `https://www.gradescope.com/courses/${link.externalCourseId}`,
              score: 96,
              pointsPossible: 100,
              grade: null,
              late: false,
              missing: false,
              attachments: [
                {
                  id: -9001 - state.standaloneExternalSubmissions.length,
                  submissionId:
                    -1001 - state.standaloneExternalSubmissions.length,
                  assignmentId:
                    -1001 - state.standaloneExternalSubmissions.length,
                  courseId: 0,
                  displayName: "Graded Copy.pdf",
                  filename: "Graded Copy.pdf",
                  contentType: "application/pdf",
                  sizeBytes: 384_200,
                  sourceUrl: null,
                  localPath: `External/Gradescope/${link.externalTerm ?? "Standalone"}/${link.externalCode ?? link.externalName}/HW 1/Graded Copy.pdf`,
                  assetUrl: null,
                  downloadStatus: "downloaded",
                  errorMessage: null,
                },
              ],
              commentsCount: 0,
              externalPlatform: "gradescope",
              externalSubmissionCount: 1,
              externalSubmissionId: extSubId,
              isStandaloneExternal: true,
              externalCourseLinkId: link.id,
            });
            submissionsSynced += 1;
            filesDownloaded += 1;
          }
        }
      }

      const summary: ExternalSyncResult = {
        runId,
        accountsSynced: targetAccounts.length,
        coursesSynced,
        submissionsSynced,
        filesDownloaded,
        warnings: [],
      };

      state.externalSyncState = {
        ...state.externalSyncState,
        status: "completed",
        finishedAt: now,
        activeCourseName: null,
        activeItemLabel: null,
        coursesDone: coursesTotal,
        itemsDone: itemsTotal,
        filesDownloaded,
        submissionsSynced,
        message:
          submissionsSynced > 0 || filesDownloaded > 0
            ? "External sync complete."
            : "External platforms are already up to date.",
        summary,
        errorMessage: null,
      };

      callbacks?.onFinished?.({
        runId,
        status: "completed",
        summary,
        errorMessage: null,
      });
    };

    const timer = setTimeout(() => {
      activeExternalSyncTimers = activeExternalSyncTimers.filter(
        (t) => t !== timer,
      );
      executeDemoSync();
    }, delayMs);
    activeExternalSyncTimers.push(timer);

    return initialSnapshot;
  },

  connectorDiagnoseGradescopeSubmission(_params: {
    accountId: string;
    courseId: string;
    assignmentId: string;
    submissionId: string;
  }): GradescopeDomDiagnostic {
    return {
      components: [
        {
          componentName: "SubmissionGrader",
          keys: ["pdf_attachment", "rubric_items", "regrade_requests", "score"],
        },
      ],
      linkTemplates: [
        "/courses/{cid}/assignments/{aid}/submissions/{sid}.pdf",
        "/courses/{cid}/assignments/{aid}/submissions/{sid}/download",
      ],
      hasPdfLink: true,
      hasGradedPdfLink: true,
      hasOriginalPdfLink: true,
      hasRubricData: true,
      hasAutograderData: true,
      detectedSelectors: [
        "div[data-react-class='SubmissionGrader']",
        "a.js-downloadSubmissionPdf",
        ".rubricEntry",
      ],
    };
  },

  libraryReadTextFile(relativePath: string): TextFileContent {
    const found = state.textFiles[relativePath];
    if (found) return { ...found };
    const ext = getFileExtension(relativePath);
    return {
      content: `// Preview for ${relativePath}\n// Open this file in your vault or connect Tauri backend to read raw bytes from disk.\n`,
      language: ext || "text",
      sizeBytes: 112,
    };
  },

  searchQuery(query: string, filters?: SearchFilters): SearchResponse {
    const start = performance.now();
    const trimmed = query.trim();
    if (!trimmed) {
      return { query, totalHits: 0, elapsedMs: 1, hits: [] };
    }
    const qLower = trimmed.toLowerCase();
    const tokens = qLower.split(/\s+/).filter(Boolean);
    const matches = (text: string) => {
      const lower = text.toLowerCase();
      return tokens.every((t) => lower.includes(t));
    };

    const hits: SearchHit[] = [];

    const courseById = new Map(state.courses.map((c) => [c.id, c]));
    const courseLabelFor = (courseId: number) => {
      const c = courseById.get(courseId);
      return c ? `${c.termName} · ${c.courseCode}` : `Course ${courseId}`;
    };

    // 1. Courses
    for (const c of state.courses) {
      const hay = `${c.courseCode} ${c.name} ${c.termName} ${c.instructorNames.join(" ")}`;
      if (matches(hay)) {
        hits.push({
          entityKind: "course",
          entityId: String(c.id),
          courseId: c.id,
          courseLabel: courseLabelFor(c.id),
          title: `${c.courseCode} — ${c.name}`,
          snippet: makeSnippet(hay, trimmed),
          rank: 1,
          localPath: null,
          assetUrl: null,
        });
      }
    }

    // 2. Pages
    for (const p of Object.values(state.pagesById)) {
      if (!courseById.has(p.courseId)) continue;
      const cleanBody = stripMarkdownForSnippet(p.bodyMarkdown);
      const hay = `${p.title} ${cleanBody}`;
      if (matches(hay)) {
        hits.push({
          entityKind: "page",
          entityId: p.id,
          courseId: p.courseId,
          courseLabel: courseLabelFor(p.courseId),
          title: p.title,
          snippet: makeSnippet(cleanBody || p.title, trimmed),
          rank: 2,
          localPath: p.localMdPath,
          assetUrl: p.snapshotAssetUrl,
        });
      }
    }

    // 3. Files (including extracted PDF text!)
    for (const [cidStr, entries] of Object.entries(state.filesByCourse)) {
      const cid = Number(cidStr);
      if (!courseById.has(cid)) continue;
      for (const e of entries) {
        const hay = `${e.item.title} ${e.item.filename ?? ""} ${e.extractedText}`;
        if (matches(hay)) {
          hits.push({
            entityKind: "file",
            entityId: e.item.id,
            courseId: cid,
            courseLabel: courseLabelFor(cid),
            title: e.item.filename ?? e.item.title,
            snippet: makeSnippet(e.extractedText || e.item.title, trimmed),
            rank: 3,
            localPath: e.item.localPath,
            assetUrl: e.item.assetUrl,
          });
        }
      }
    }

    // 4. Harvested Articles & External PDFs
    for (const d of Object.values(state.linkedResourcesById)) {
      const r = d.resource;
      if (!courseById.has(r.courseId)) continue;
      const cleanBody = d.bodyMarkdown
        ? stripMarkdownForSnippet(d.bodyMarkdown)
        : "";
      const hay = `${r.title ?? ""} ${r.anchorText ?? ""} ${r.domain ?? ""} ${cleanBody}`;
      if (matches(hay)) {
        const isFile =
          r.tier === "external_file" ||
          r.status === "downloaded" ||
          r.status === "manual_attached";
        hits.push({
          entityKind: isFile ? "file" : "article",
          entityId: r.id,
          courseId: r.courseId,
          courseLabel: courseLabelFor(r.courseId),
          title: r.title ?? r.originalUrl,
          snippet: makeSnippet(cleanBody || r.title || r.originalUrl, trimmed),
          rank: 2.5,
          localPath: r.localPath,
          assetUrl: r.assetUrl,
        });
      }
    }

    // 5. Assignments & Submissions (including external & manual local submissions)
    for (const a of Object.values(state.assignmentsById)) {
      if (!courseById.has(a.courseId)) continue;
      const cleanDesc = stripMarkdownForSnippet(a.descriptionMd);
      const promptHay = `${a.name} ${cleanDesc}`;
      if (matches(promptHay)) {
        hits.push({
          entityKind: "assignment",
          entityId: String(a.id),
          courseId: a.courseId,
          courseLabel: courseLabelFor(a.courseId),
          title: a.name,
          snippet: makeSnippet(cleanDesc || a.name, trimmed),
          rank: 4,
          localPath: a.localMdPath,
          assetUrl: null,
          targetAssignmentId: a.id,
          externalSubmissionId: null,
        });
      }
      if (a.submission) {
        const subHay = [
          a.name,
          a.submission.bodyMd
            ? stripMarkdownForSnippet(a.submission.bodyMd)
            : "",
          ...a.submission.attachments.map((att) => att.displayName),
          ...a.submission.comments.map(
            (c) => `${c.authorName}: ${c.commentText}`,
          ),
        ]
          .filter(Boolean)
          .join(" ");
        if (matches(subHay)) {
          hits.push({
            entityKind: "submission",
            entityId: String(a.id),
            courseId: a.courseId,
            courseLabel: courseLabelFor(a.courseId),
            title: `My Submission — ${a.name}`,
            snippet: makeSnippet(subHay, trimmed),
            rank: 3.5,
            localPath: a.submission.feedbackMdPath,
            assetUrl: null,
            targetAssignmentId: a.id,
            externalSubmissionId: null,
          });
        }
      }
      for (const extSub of a.externalSubmissions ?? []) {
        for (const file of extSub.files) {
          const textBody = file.localPath
            ? (state.textFiles[file.localPath]?.content ?? "")
            : "";
          const fileHay = `${a.name} ${extSub.title} ${file.displayName} ${file.filename} ${textBody}`;
          if (matches(fileHay)) {
            hits.push({
              entityKind: "submission",
              entityId: `external_submission_file:${file.id}`,
              courseId: a.courseId,
              courseLabel: courseLabelFor(a.courseId),
              title: `${a.name} — ${file.displayName}`,
              snippet: makeSnippet(fileHay, trimmed),
              rank: 3.2,
              localPath: file.localPath ?? null,
              assetUrl: file.assetUrl ?? null,
              targetAssignmentId: a.id,
              externalSubmissionId: extSub.id,
            });
          }
        }
        if (extSub.feedbackMdPath) {
          const fbHay = `${a.name} ${extSub.title} ${extSub.rubricJson ?? ""} ${extSub.regradesJson ?? ""}`;
          if (matches(fbHay)) {
            hits.push({
              entityKind: "submission",
              entityId: `external_submission_feedback:${extSub.id}`,
              courseId: a.courseId,
              courseLabel: courseLabelFor(a.courseId),
              title: `${extSub.title} — Feedback`,
              snippet: makeSnippet(fbHay, trimmed),
              rank: 3.3,
              localPath: extSub.feedbackMdPath,
              assetUrl: null,
              targetAssignmentId: a.id,
              externalSubmissionId: extSub.id,
            });
          }
        }
      }
    }

    // 5b. Course-linked unassigned & standalone external submissions
    for (const extSub of state.unassignedExternalSubmissions) {
      const cid = extSub.courseId ?? 0;
      const label = cid > 0 ? courseLabelFor(cid) : "Standalone";
      for (const file of extSub.files) {
        const textBody = file.localPath
          ? (state.textFiles[file.localPath]?.content ?? "")
          : "";
        const fileHay = `${extSub.title} ${file.displayName} ${file.filename} ${textBody}`;
        if (matches(fileHay)) {
          hits.push({
            entityKind: "submission",
            entityId: `external_submission_file:${file.id}`,
            courseId: cid,
            courseLabel: label,
            title: `${extSub.title} — ${file.displayName}`,
            snippet: makeSnippet(fileHay, trimmed),
            rank: 3.4,
            localPath: file.localPath ?? null,
            assetUrl: file.assetUrl ?? null,
            targetAssignmentId: extSub.assignmentId ?? null,
            externalSubmissionId: extSub.id,
          });
        }
      }
    }
    for (const standalone of state.standaloneExternalSubmissions) {
      for (const att of standalone.attachments) {
        const hay = `${standalone.courseCode} ${standalone.assignmentName} ${att.displayName} ${att.filename}`;
        if (matches(hay)) {
          hits.push({
            entityKind: "submission",
            entityId: `external_submission_file:${att.id}`,
            courseId: standalone.courseId,
            courseLabel:
              standalone.courseId > 0
                ? courseLabelFor(standalone.courseId)
                : `${standalone.termName} · ${standalone.courseCode}`,
            title: `${standalone.assignmentName} — ${att.displayName}`,
            snippet: makeSnippet(hay, trimmed),
            rank: 3.6,
            localPath: att.localPath,
            assetUrl: att.assetUrl,
            targetAssignmentId: null,
            externalSubmissionId: standalone.externalSubmissionId ?? null,
          });
        }
      }
    }

    // 6. Posts
    for (const post of Object.values(state.postsById)) {
      if (!courseById.has(post.courseId)) continue;
      const cleanPost = stripMarkdownForSnippet(
        `${post.title} ${post.bodyMarkdown} ${post.replies.map((r) => r.messageMd).join(" ")}`,
      );
      if (matches(cleanPost)) {
        hits.push({
          entityKind: "post",
          entityId: String(post.id),
          courseId: post.courseId,
          courseLabel: courseLabelFor(post.courseId),
          title: post.title,
          snippet: makeSnippet(cleanPost, trimmed),
          rank: 5,
          localPath: post.localMdPath,
          assetUrl: null,
        });
      }
    }

    // Apply filters
    let filtered = hits;
    if (filters?.entityKinds && filters.entityKinds.length > 0) {
      const set = new Set(filters.entityKinds);
      filtered = filtered.filter((h) => set.has(h.entityKind));
    }
    if (filters?.courseId) {
      filtered = filtered.filter((h) => h.courseId === filters.courseId);
    }
    if (filters?.termNames && filters.termNames.length > 0) {
      const allowedRaw = new Set(
        filters.termNames.map((t) => t.trim().toLowerCase()).filter(Boolean),
      );
      const allowedCanonical = new Set(
        filters.termNames.map((t) => canonicalTermKey(t)).filter(Boolean),
      );
      if (allowedRaw.size > 0 || allowedCanonical.size > 0) {
        filtered = filtered.filter((h) => {
          const c = courseById.get(h.courseId);
          if (!c) return false;
          return (
            allowedRaw.has(c.termName.trim().toLowerCase()) ||
            allowedCanonical.has(canonicalTermKey(c.termName))
          );
        });
      }
    } else if (filters?.termName) {
      const targetRaw = filters.termName.trim().toLowerCase();
      const targetCanonical = canonicalTermKey(filters.termName);
      filtered = filtered.filter((h) => {
        const c = courseById.get(h.courseId);
        if (!c) return false;
        return (
          c.termName.trim().toLowerCase() === targetRaw ||
          (targetCanonical !== "" &&
            canonicalTermKey(c.termName) === targetCanonical)
        );
      });
    }

    filtered.sort((a, b) => a.rank - b.rank);
    const totalHits = filtered.length;
    const offset = filters?.offset ?? 0;
    const limit = filters?.limit ?? 30;
    const sliced = filtered.slice(offset, offset + limit);

    return {
      query,
      totalHits,
      elapsedMs: Math.max(1, Math.round(performance.now() - start)),
      hits: sliced,
    };
  },

  // --- Gemini Notebook ---
  setDemoNotebookOAuthConfigured(configured: boolean): void {
    state.geminiAuth = {
      ...state.geminiAuth,
      oauthConfigured: configured || state.geminiAuth.usingCustomOAuthClient,
      ...(configured ? {} : { connected: false, account: null }),
    };
  },

  setDemoNotebookForceOverflow(enabled: boolean): void {
    state.geminiForceOverflow = enabled;
  },

  notebookGetAuthStatus(): GeminiAuthStatus {
    return {
      ...state.geminiAuth,
      account: state.geminiAuth.account
        ? { ...state.geminiAuth.account }
        : null,
    };
  },

  notebookConnectGoogle(): GeminiAuthStatus {
    if (!state.geminiAuth.oauthConfigured) {
      throw {
        code: "INVALID_INPUT",
        message:
          "Google OAuth credentials are not configured. Add custom credentials in Settings or use Save Pack to Folder.",
      };
    }
    const now = new Date().toISOString();
    state.geminiAuth = {
      ...state.geminiAuth,
      connected: true,
      account: {
        id: "demo-gmail-student",
        email: "student.demo@gmail.com",
        displayName: "Demo Student",
        avatarUrl: null,
        sessionExpired: false,
        lastVerifiedAt: now,
      },
    };
    return this.notebookGetAuthStatus();
  },

  notebookDisconnectGoogle(): void {
    state.geminiAuth = {
      ...state.geminiAuth,
      connected: false,
      account: null,
    };
  },

  notebookSaveCustomOAuthConfig(
    config: CustomGoogleOAuthConfigInput,
  ): GeminiAuthStatus {
    const clientId = config.clientId.trim();
    const clientSecret = config.clientSecret.trim();
    if (!clientId || !clientSecret) {
      throw {
        code: "INVALID_INPUT",
        message: "Both OAuth Client ID and Client Secret are required.",
      };
    }
    const googleClientIdSuffix = ".apps.googleusercontent.com";
    if (
      /\s/.test(clientId) ||
      !clientId.toLowerCase().endsWith(googleClientIdSuffix) ||
      clientId.length <= googleClientIdSuffix.length
    ) {
      throw {
        code: "INVALID_INPUT",
        message:
          "Enter a valid Google Desktop OAuth Client ID ending in .apps.googleusercontent.com (no spaces).",
      };
    }
    if (/\s/.test(clientSecret) || clientSecret.length < 8) {
      throw {
        code: "INVALID_INPUT",
        message:
          "Enter a valid Google OAuth Client Secret (at least 8 characters, no spaces).",
      };
    }
    const preview =
      clientId.length > 14
        ? `${clientId.slice(0, 8)}…${clientId.slice(-6)}`
        : `${clientId.slice(0, 4)}…`;
    const quotaProjectId = config.quotaProjectId?.trim() || null;

    state.geminiAuth = {
      ...state.geminiAuth,
      oauthConfigured: true,
      usingCustomOAuthClient: true,
      customClientIdPreview: preview,
      customQuotaProjectId: quotaProjectId,
    };
    return this.notebookGetAuthStatus();
  },

  notebookClearCustomOAuthConfig(): GeminiAuthStatus {
    state.geminiAuth = {
      ...state.geminiAuth,
      oauthConfigured: true,
      usingCustomOAuthClient: false,
      customClientIdPreview: null,
      customQuotaProjectId: null,
    };
    return this.notebookGetAuthStatus();
  },

  notebookSetPlanTier(tier: GeminiPlanTier): GeminiAuthStatus {
    const sourceCap = GEMINI_TIER_SOURCE_CAPS[tier];
    state.geminiAuth = {
      ...state.geminiAuth,
      planTier: tier,
      sourceCap,
    };
    return this.notebookGetAuthStatus();
  },

  notebookListCourseNotebooks(courseId: number): CourseNotebookSummary[] {
    const list = state.courseNotebooksByCourse[courseId] ?? [];
    return list.map((nb) => ({ ...nb }));
  },

  notebookPlanExport(request: NotebookExportPlanRequest): NotebookExportPlan {
    const course = state.courses.find((c) => c.id === request.courseId);
    const courseCode = course?.courseCode ?? `Course ${request.courseId}`;
    const courseName = course?.name ?? "Study Archive";
    const planTier: GeminiPlanTier =
      request.planTier ?? state.geminiAuth.planTier;
    const sourceCap = GEMINI_TIER_SOURCE_CAPS[planTier];

    const modules = state.modulesByCourse[request.courseId] ?? [];
    const selectedModuleIds =
      request.scope.kind === "modules"
        ? new Set(request.scope.moduleIds ?? modules.map((m) => m.id))
        : null;
    const selectedModules = selectedModuleIds
      ? modules.filter((m) => selectedModuleIds.has(m.id))
      : modules;

    let suggestedTitle = request.title?.trim() || "";
    if (!suggestedTitle) {
      if (request.scope.kind === "modules" && selectedModules.length === 1) {
        suggestedTitle = `${courseCode} · ${selectedModules[0].name}`;
      } else if (
        request.scope.kind === "modules" &&
        selectedModules.length > 1
      ) {
        suggestedTitle = `${courseCode} · ${selectedModules.length} Modules`;
      } else if (request.scope.kind === "custom") {
        suggestedTitle = `${courseCode} · Study Selection`;
      } else {
        suggestedTitle = `${courseCode} · ${courseName}`;
      }
    }

    const excludedKeys = new Set(request.scope.excludedItemKeys ?? []);
    const customIncludedKeys =
      request.scope.kind === "custom"
        ? new Set(request.scope.includedItemKeys ?? [])
        : null;

    const courseFiles = state.filesByCourse[request.courseId] ?? [];
    const coursePages = Object.values(state.pagesById).filter(
      (p) => p.courseId === request.courseId,
    );
    const courseAssignments = Object.values(state.assignmentsById).filter(
      (a) => a.courseId === request.courseId,
    );
    const coursePosts = Object.values(state.postsById).filter(
      (p) => p.courseId === request.courseId,
    );
    const highSignalPosts = coursePosts.filter(
      (p) =>
        p.postType === "announcement" ||
        p.replies.some((r) => r.isInstructor) ||
        p.replies.length >= 2,
    );
    const myWorkAssignments = courseAssignments.filter(
      (a) => Boolean(a.submission) || (a.externalSubmissions?.length ?? 0) > 0,
    );
    const codeEntries = Object.entries(state.textFiles).filter(([path]) =>
      /\.(c|h|py|rs|ts|tsx|js|ipynb|sql|sh)$/i.test(path),
    );

    const bucketCounts: BucketInventoryCounts = {
      courseMaterialsFiles: courseFiles.length,
      courseMaterialsPages: coursePages.length,
      assignmentsCount: courseAssignments.length,
      classQaHighSignalCount: highSignalPosts.length,
      classQaTotalCount: coursePosts.length,
      myWorkCount: myWorkAssignments.length,
      codeFilesCount: Math.max(
        codeEntries.length,
        request.courseId === 101 ? 2 : 0,
      ),
    };

    const isItemIncluded = (key: string): boolean => {
      if (excludedKeys.has(key)) return false;
      if (customIncludedKeys && customIncludedKeys.size > 0) {
        return customIncludedKeys.has(key);
      }
      return true;
    };

    const sources: PlannedSourceItem[] = [];
    const skippedItems: SkippedCourseItem[] = [];
    const warnings: NotebookPlanWarning[] = [];

    // 1. Course Materials
    if (request.recipe.includeCourseMaterials) {
      const syllabusKey = `syllabus:${request.courseId}`;
      if (isItemIncluded(syllabusKey)) {
        sources.push({
          id: `plan-syllabus-${request.courseId}`,
          displayName: "Course Overview & Syllabus.md",
          kind: "course_digest",
          mimeType: "text/markdown",
          estimatedWords: 1200,
          estimatedBytes: 7400,
          constituentItemKeys: [syllabusKey],
          constituentCount: 1,
          moduleName: null,
          bucket: "course_materials",
          excludable: true,
          warnings: [],
        });
      }

      for (const entry of courseFiles) {
        const key = `file:${entry.item.id}`;
        if (!isItemIncluded(key)) continue;
        const name = entry.item.filename ?? entry.item.title;
        const isPdf = name.toLowerCase().endsWith(".pdf");
        sources.push({
          id: `plan-file-${entry.item.id}`,
          displayName: name,
          kind: "standalone_file",
          mimeType:
            entry.item.contentType ?? (isPdf ? "application/pdf" : "text/csv"),
          estimatedWords: Math.max(
            450,
            Math.round((entry.item.sizeBytes ?? 12000) / 16),
          ),
          estimatedBytes: entry.item.sizeBytes ?? 12000,
          constituentItemKeys: [key],
          constituentCount: 1,
          moduleName: selectedModules[0]?.name ?? null,
          bucket: "course_materials",
          excludable: true,
          warnings: [],
        });
      }

      if (coursePages.length > 0) {
        const targetModules =
          selectedModules.length > 0
            ? selectedModules
            : [{ id: 0, name: "Course Pages", position: 1, items: [] }];
        const activePages = coursePages.filter((p) =>
          isItemIncluded(`page:${p.id}`),
        );
        if (activePages.length > 0) {
          const modName = targetModules[0]?.name ?? "Module 1";
          sources.push({
            id: `plan-mod-pages-${targetModules[0]?.id ?? 0}`,
            displayName: `${modName} - Pages & Notes.md`,
            kind: "module_digest",
            mimeType: "text/markdown",
            estimatedWords: activePages.length * 1350,
            estimatedBytes: activePages.length * 8200,
            constituentItemKeys: activePages.map((p) => `page:${p.id}`),
            constituentCount: activePages.length,
            moduleName: modName,
            bucket: "course_materials",
            excludable: true,
            warnings: [],
          });
        }
      }

      if (request.courseId === 101) {
        skippedItems.push({
          itemKey: "file:demo-starter-zip",
          title: "lab01-starter-kit.zip",
          reason: "archive_zip",
          message:
            "Archive (.zip) files cannot be uploaded directly to Gemini Notebook.",
        });
        warnings.push({
          code: "skipped_archives",
          message: "1 archive file (lab01-starter-kit.zip) will be skipped.",
          itemKeys: ["file:demo-starter-zip"],
        });
      }
    }

    // 2. Assignments & Rubrics
    if (request.recipe.includeAssignments && courseAssignments.length > 0) {
      const includedAssigns = courseAssignments.filter((a) =>
        isItemIncluded(`assignment:${a.id}`),
      );
      if (includedAssigns.length > 0) {
        sources.push({
          id: `plan-assignments-${request.courseId}`,
          displayName: "Assignments & Rubrics.md",
          kind: "course_digest",
          mimeType: "text/markdown",
          estimatedWords: includedAssigns.length * 950,
          estimatedBytes: includedAssigns.length * 6100,
          constituentItemKeys: includedAssigns.map((a) => `assignment:${a.id}`),
          constituentCount: includedAssigns.length,
          moduleName: null,
          bucket: "assignments",
          excludable: true,
          warnings: [],
        });
      }
    }

    // 3. Class Q&A & Announcements
    if (request.recipe.classQaMode !== "off") {
      const qaPool =
        request.recipe.classQaMode === "high_signal"
          ? highSignalPosts
          : coursePosts;
      const includedPosts = qaPool.filter((p) =>
        isItemIncluded(`post:${p.id}`),
      );
      if (includedPosts.length > 0) {
        sources.push({
          id: `plan-qa-${request.courseId}`,
          displayName: "Class Q&A & Announcements Digest.md",
          kind: "course_digest",
          mimeType: "text/markdown",
          estimatedWords: includedPosts.length * 780,
          estimatedBytes: includedPosts.length * 4900,
          constituentItemKeys: includedPosts.map((p) => `post:${p.id}`),
          constituentCount: includedPosts.length,
          moduleName: null,
          bucket: "class_qa",
          excludable: true,
          warnings: [],
        });
      }
    }

    // 4. My Work & Graded Feedback
    if (request.recipe.includeMyWork && myWorkAssignments.length > 0) {
      const includedWork = myWorkAssignments.filter((a) =>
        isItemIncluded(`submission:${a.id}`),
      );
      if (includedWork.length > 0) {
        sources.push({
          id: `plan-my-work-${request.courseId}`,
          displayName: "My Work & Graded Feedback.md",
          kind: "course_digest",
          mimeType: "text/markdown",
          estimatedWords: includedWork.length * 1100,
          estimatedBytes: includedWork.length * 7000,
          constituentItemKeys: includedWork.map((a) => `submission:${a.id}`),
          constituentCount: includedWork.length,
          moduleName: null,
          bucket: "my_work",
          excludable: true,
          warnings: [],
        });
      }
    }

    // 5. Code & Repositories
    if (request.recipe.includeCode && bucketCounts.codeFilesCount > 0) {
      const codeKey = `code:${request.courseId}`;
      if (isItemIncluded(codeKey)) {
        sources.push({
          id: `plan-code-${request.courseId}`,
          displayName: "Course Code Reference.md",
          kind: "converted_markdown",
          mimeType: "text/markdown",
          estimatedWords: bucketCounts.codeFilesCount * 850,
          estimatedBytes: bucketCounts.codeFilesCount * 5400,
          constituentItemKeys: [codeKey],
          constituentCount: bucketCounts.codeFilesCount,
          moduleName: null,
          bucket: "code",
          excludable: true,
          warnings: [],
        });
      }
    }

    // Overflow simulation when forceOverflow is enabled and cap < 68
    const rawStandaloneCount = state.geminiForceOverflow
      ? Math.max(68, sources.length)
      : sources.length;
    const requestedStrategy: NotebookOverflowStrategy =
      request.overflowStrategy ?? "auto";
    let escalationTier: 0 | 1 | 2 = 0;
    let overflowChoiceRequired = false;
    let activeOverflowStrategy: NotebookOverflowStrategy = requestedStrategy;
    let splitPreview: SplitNotebookPreview | null = null;
    let plannedSourceCount = sources.length;

    if (rawStandaloneCount > sourceCap) {
      escalationTier = 2;
      overflowChoiceRequired = true;
      activeOverflowStrategy =
        requestedStrategy === "auto"
          ? "merge_pdfs_by_module"
          : requestedStrategy;
      const part1Count = Math.min(sourceCap, Math.ceil(rawStandaloneCount / 2));
      const part2Count = Math.min(
        sourceCap,
        rawStandaloneCount - Math.ceil(rawStandaloneCount / 2),
      );
      splitPreview = {
        part1Title: `${suggestedTitle} (Part 1)`,
        part1ModuleRange: "Modules 1-4",
        part1SourceCount: part1Count,
        part2Title: `${suggestedTitle} (Part 2)`,
        part2ModuleRange: "Modules 5-8",
        part2SourceCount: part2Count,
      };
      plannedSourceCount =
        activeOverflowStrategy === "split_two_notebooks"
          ? part1Count
          : Math.min(sourceCap, Math.max(sources.length, 18));
      warnings.push({
        code: "overflow_escalation_needed",
        message: `This course has ${rawStandaloneCount} standalone files, exceeding your ${sourceCap}-source limit.`,
        itemKeys: [],
      });
    }

    if (sources.length === 0) {
      warnings.push({
        code: "empty_selection",
        message:
          "Select at least one content section or item to create a notebook.",
        itemKeys: [],
      });
    }

    const totalEstimatedWords = sources.reduce(
      (sum, s) => sum + s.estimatedWords,
      0,
    );
    const totalEstimatedBytes = sources.reduce(
      (sum, s) => sum + s.estimatedBytes,
      0,
    );
    const estimatedUploadSeconds =
      plannedSourceCount === 0 ? 0 : Math.max(4, plannedSourceCount * 3);

    return {
      courseId: request.courseId,
      suggestedTitle,
      planTier,
      sourceCap,
      escalationTier,
      overflowChoiceRequired,
      activeOverflowStrategy,
      rawStandaloneCount,
      plannedSourceCount,
      totalEstimatedWords,
      totalEstimatedBytes,
      estimatedUploadSeconds,
      bucketCounts,
      sources,
      skippedItems,
      warnings,
      splitPreview,
    };
  },

  notebookStartExport(
    request: NotebookExportStartRequest,
    callbacks?: {
      onProgress?: (snap: NotebookExportRunSnapshot) => void;
      onFinished?: (ev: NotebookExportFinishedEvent) => void;
    },
  ): NotebookExportStartResult {
    clearDemoNotebookExportTimers();
    const plan = this.notebookPlanExport({
      courseId: request.courseId,
      title: request.title,
      scope: request.scope,
      recipe: request.recipe,
      planTier: request.planTier,
      overflowStrategy: request.overflowStrategy,
    });

    const now = new Date().toISOString();
    const runId = `demo-nb-run-${Date.now()}`;
    const isSplit =
      plan.overflowChoiceRequired &&
      plan.activeOverflowStrategy === "split_two_notebooks";
    const batchTitles = isSplit
      ? [
          plan.splitPreview?.part1Title ?? `${request.title} (Part 1)`,
          plan.splitPreview?.part2Title ?? `${request.title} (Part 2)`,
        ]
      : [request.title.trim() || plan.suggestedTitle];

    const recordIds = batchTitles.map(
      (_, idx) => `demo-nb-${request.courseId}-${Date.now()}-${idx + 1}`,
    );
    const slug = (request.title || plan.suggestedTitle)
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "");
    const webUrls =
      request.deliveryMode === "gemini_api"
        ? recordIds.map((id) => `https://notebook.google.com/notebook/${id}`)
        : [];
    const localPackPaths =
      request.deliveryMode === "local_pack"
        ? recordIds.map((_, idx) => {
            const base =
              request.localTargetDir?.trim() ||
              `${state.settings.vaultRoot}/.locker/notebook-packs`;
            const suffix = batchTitles.length > 1 ? `-part-${idx + 1}` : "";
            return `${base}/${slug || "study-pack"}${suffix}`;
          })
        : [];

    const scopeLabel = formatDemoScopeLabel(request.scope);

    const sourcesTotal = Math.max(1, plan.plannedSourceCount);
    const firstLabel =
      plan.sources[0]?.displayName ?? "Course Overview & Syllabus.md";
    const exportedKeysForCreate = Array.from(
      new Set(plan.sources.flatMap((s) => s.constituentItemKeys)),
    ).sort();

    const finalize = () => {
      const finishedAt = new Date().toISOString();
      const existing = state.courseNotebooksByCourse[request.courseId] ?? [];
      const created: CourseNotebookSummary[] = recordIds.map((id, idx) => ({
        id,
        courseId: request.courseId,
        deliveryMode: request.deliveryMode,
        title: batchTitles[idx],
        webUrl: webUrls[idx] ?? null,
        localPackPath: localPackPaths[idx] ?? null,
        scopeKind: request.scope.kind,
        scopeLabel,
        planTier: plan.planTier,
        sourceCount:
          isSplit && idx === 0
            ? (plan.splitPreview?.part1SourceCount ?? sourcesTotal)
            : isSplit && idx === 1
              ? (plan.splitPreview?.part2SourceCount ?? sourcesTotal)
              : sourcesTotal,
        sourceCap: plan.sourceCap,
        totalWordEstimate: plan.totalEstimatedWords,
        status: "synced",
        lastExportedAt: finishedAt,
        createdAt: finishedAt,
        pendingNewCount: 0,
        pendingModifiedCount: 0,
      }));
      for (const id of recordIds) {
        state.notebookRecipesById[id] = {
          scope: normalizeDemoScope(request.scope),
          recipe: { ...request.recipe },
          exportedItemKeys: [...exportedKeysForCreate],
        };
      }
      state.courseNotebooksByCourse[request.courseId] = [
        ...created,
        ...existing,
      ];

      state.notebookExportState = {
        runId,
        courseId: request.courseId,
        deliveryMode: request.deliveryMode,
        notebookTitle: batchTitles[0],
        status: "completed",
        sourcesDone: sourcesTotal,
        sourcesTotal,
        activeSourceLabel: null,
        retryWaitSeconds: null,
        webUrls,
        localPackPaths,
        failedSources: [],
        errorCode: null,
        errorMessage: null,
        startedAt: now,
        finishedAt,
      };
      callbacks?.onProgress?.({ ...state.notebookExportState });
      callbacks?.onFinished?.({
        runId,
        courseId: request.courseId,
        deliveryMode: request.deliveryMode,
        status: "completed",
        notebookRecordIds: recordIds,
        webUrls,
        localPackPaths,
        sourcesUploaded: sourcesTotal,
        sourcesFailed: 0,
        failedSources: [],
        errorCode: null,
        errorMessage: null,
      });
    };

    state.notebookExportState = {
      runId,
      courseId: request.courseId,
      deliveryMode: request.deliveryMode,
      notebookTitle: batchTitles[0],
      status: "uploading",
      sourcesDone: 0,
      sourcesTotal,
      activeSourceLabel: firstLabel,
      retryWaitSeconds: null,
      webUrls: [],
      localPackPaths: [],
      failedSources: [],
      errorCode: null,
      errorMessage: null,
      startedAt: now,
      finishedAt: null,
    };
    callbacks?.onProgress?.({ ...state.notebookExportState });

    if (isVitestRuntime()) {
      finalize();
    } else {
      const midTimer = setTimeout(() => {
        if (state.notebookExportState.runId !== runId) return;
        const done = Math.max(1, Math.floor(sourcesTotal / 2));
        state.notebookExportState = {
          ...state.notebookExportState,
          sourcesDone: done,
          activeSourceLabel:
            plan.sources[Math.min(done, plan.sources.length - 1)]
              ?.displayName ?? firstLabel,
        };
        callbacks?.onProgress?.({ ...state.notebookExportState });
      }, 220);
      const doneTimer = setTimeout(() => {
        if (state.notebookExportState.runId !== runId) return;
        finalize();
      }, 500);
      activeNotebookExportTimers.push(midTimer, doneTimer);
    }

    return {
      runId,
      deliveryMode: request.deliveryMode,
      notebookRecordIds: recordIds,
    };
  },

  notebookPlanAppend(
    notebookRecordId: string,
    scopeOverride?: NotebookScopeSelection,
    recipeOverride?: NotebookContentRecipe,
  ): NotebookAppendPlan {
    let found: CourseNotebookSummary | undefined;
    for (const list of Object.values(state.courseNotebooksByCourse)) {
      found = list.find((nb) => nb.id === notebookRecordId);
      if (found) break;
    }
    if (!found) {
      throw {
        code: "INVALID_INPUT",
        message: `Notebook '${notebookRecordId}' was not found.`,
      };
    }

    const stored = state.notebookRecipesById[found.id] ?? {
      scope: { kind: found.scopeKind },
      recipe: {
        includeCourseMaterials: true,
        includeAssignments: true,
        classQaMode: "high_signal" as NotebookClassQaMode,
        includeMyWork: false,
        includeCode: false,
      },
      exportedItemKeys: [],
    };

    const currentScope = normalizeDemoScope(stored.scope);
    const currentRecipe: NotebookContentRecipe = { ...stored.recipe };
    const exportedItemKeys = Array.from(
      new Set(stored.exportedItemKeys),
    ).sort();
    const effectiveScope = computeEffectiveDemoScope(
      currentScope,
      scopeOverride,
      exportedItemKeys,
    );
    const effectiveRecipe = computeEffectiveDemoRecipe(
      currentRecipe,
      recipeOverride,
    );
    const scopeChanged =
      JSON.stringify(effectiveScope) !== JSON.stringify(currentScope) ||
      JSON.stringify(effectiveRecipe) !== JSON.stringify(currentRecipe);

    const newSources: PlannedSourceItem[] = [];
    if (found.pendingNewCount > 0) {
      newSources.push({
        id: `append-src-1-${found.id}`,
        displayName: "Week 5 - Virtual Memory & Paging.pdf",
        kind: "standalone_file",
        mimeType: "application/pdf",
        estimatedWords: 2800,
        estimatedBytes: 420_000,
        constituentItemKeys: ["file:5099"],
        constituentCount: 1,
        moduleName: "Week 5: Virtual Memory",
        bucket: "course_materials",
        excludable: true,
        warnings: [],
      });
    }
    if (found.pendingNewCount > 1) {
      newSources.push({
        id: `append-src-2-${found.id}`,
        displayName: "Class Q&A & Announcements Update (2026-12-01).md",
        kind: "course_digest",
        mimeType: "text/markdown",
        estimatedWords: 1150,
        estimatedBytes: 6800,
        constituentItemKeys: ["post:8099"],
        constituentCount: 1,
        moduleName: null,
        bucket: "class_qa",
        excludable: true,
        warnings: [],
      });
    }

    if (scopeChanged) {
      const exportedSet = new Set(exportedItemKeys);
      const alreadyQueuedKeys = new Set(
        newSources.flatMap((s) => s.constituentItemKeys),
      );
      const expandedPlan = this.notebookPlanExport({
        courseId: found.courseId,
        scope: effectiveScope,
        recipe: effectiveRecipe,
        planTier: found.planTier,
      });
      for (const src of expandedPlan.sources) {
        const uncovered = src.constituentItemKeys.filter(
          (k) => !exportedSet.has(k) && !alreadyQueuedKeys.has(k),
        );
        if (uncovered.length > 0) {
          newSources.push({
            ...src,
            constituentItemKeys: uncovered,
            constituentCount: uncovered.length,
          });
          for (const k of uncovered) alreadyQueuedKeys.add(k);
        }
      }
    }

    const modifiedItems =
      found.pendingModifiedCount > 0
        ? [
            {
              itemKey: `syllabus:${found.courseId}`,
              title: "Course Syllabus",
              previousExportedFilename: "Course Overview & Syllabus.md",
              suggestedAppendName:
                "Course Overview & Syllabus (Updated Dec 1).md",
            },
          ]
        : [];

    const wouldExceedCap =
      found.sourceCount + newSources.length > found.sourceCap;

    return {
      notebookRecordId: found.id,
      notebookTitle: found.title,
      currentSourceCount: found.sourceCount,
      sourceCap: found.sourceCap,
      currentScope,
      currentRecipe,
      effectiveScope,
      effectiveRecipe,
      exportedItemKeys,
      scopeChanged,
      newSources,
      modifiedItems,
      wouldExceedCap,
      warnings: wouldExceedCap
        ? [
            {
              code: "overflow_escalation_needed",
              message: `Adding ${newSources.length} sources would exceed your ${found.sourceCap}-source limit.`,
              itemKeys: [],
            },
          ]
        : [],
    };
  },

  notebookStartAppend(
    request: NotebookAppendStartRequest,
    callbacks?: {
      onProgress?: (snap: NotebookExportRunSnapshot) => void;
      onFinished?: (ev: NotebookExportFinishedEvent) => void;
    },
  ): NotebookExportStartResult {
    clearDemoNotebookExportTimers();
    const plan = this.notebookPlanAppend(
      request.notebookRecordId,
      request.scopeOverride,
      request.recipeOverride,
    );

    let found: CourseNotebookSummary | undefined;
    for (const list of Object.values(state.courseNotebooksByCourse)) {
      found = list.find((nb) => nb.id === request.notebookRecordId);
      if (found) break;
    }
    if (!found) {
      throw {
        code: "INVALID_INPUT",
        message: `Notebook '${request.notebookRecordId}' was not found.`,
      };
    }

    const deliveryMode = request.deliveryModeOverride ?? found.deliveryMode;
    const runId = `demo-nb-append-${Date.now()}`;
    const now = new Date().toISOString();
    const extraModified = request.includeModifiedItemKeys?.length ?? 0;
    const sourcesTotal = Math.max(1, plan.newSources.length + extraModified);
    const webUrls = found.webUrl ? [found.webUrl] : [];
    const localPackPaths = found.localPackPath ? [found.localPackPath] : [];
    const targetNb = found;

    const finalize = () => {
      const finishedAt = new Date().toISOString();
      targetNb.sourceCount += plan.newSources.length + extraModified;
      targetNb.pendingNewCount = 0;
      targetNb.pendingModifiedCount = 0;
      targetNb.lastExportedAt = finishedAt;
      targetNb.status = "synced";
      if (plan.scopeChanged) {
        targetNb.scopeKind = plan.effectiveScope.kind;
        targetNb.scopeLabel = formatDemoScopeLabel(plan.effectiveScope);
      }
      const nextExportedKeys = Array.from(
        new Set([
          ...plan.exportedItemKeys,
          ...plan.newSources.flatMap((s) => s.constituentItemKeys),
        ]),
      ).sort();
      state.notebookRecipesById[targetNb.id] = {
        scope: plan.effectiveScope,
        recipe: plan.effectiveRecipe,
        exportedItemKeys: nextExportedKeys,
      };

      state.notebookExportState = {
        runId,
        courseId: targetNb.courseId,
        deliveryMode,
        notebookTitle: targetNb.title,
        status: "completed",
        sourcesDone: sourcesTotal,
        sourcesTotal,
        activeSourceLabel: null,
        retryWaitSeconds: null,
        webUrls,
        localPackPaths,
        failedSources: [],
        errorCode: null,
        errorMessage: null,
        startedAt: now,
        finishedAt,
      };
      callbacks?.onProgress?.({ ...state.notebookExportState });
      callbacks?.onFinished?.({
        runId,
        courseId: targetNb.courseId,
        deliveryMode,
        status: "completed",
        notebookRecordIds: [targetNb.id],
        webUrls,
        localPackPaths,
        sourcesUploaded: sourcesTotal,
        sourcesFailed: 0,
        failedSources: [],
        errorCode: null,
        errorMessage: null,
      });
    };

    state.notebookExportState = {
      runId,
      courseId: targetNb.courseId,
      deliveryMode,
      notebookTitle: targetNb.title,
      status: "uploading",
      sourcesDone: 0,
      sourcesTotal,
      activeSourceLabel:
        plan.newSources[0]?.displayName ?? "Updating notebook sources",
      retryWaitSeconds: null,
      webUrls,
      localPackPaths,
      failedSources: [],
      errorCode: null,
      errorMessage: null,
      startedAt: now,
      finishedAt: null,
    };
    callbacks?.onProgress?.({ ...state.notebookExportState });

    if (isVitestRuntime()) {
      finalize();
    } else {
      const timer = setTimeout(() => {
        if (state.notebookExportState.runId !== runId) return;
        finalize();
      }, 320);
      activeNotebookExportTimers.push(timer);
    }

    return {
      runId,
      deliveryMode,
      notebookRecordIds: [targetNb.id],
    };
  },

  notebookGetExportStatus(): NotebookExportRunSnapshot {
    return {
      ...state.notebookExportState,
      webUrls: [...state.notebookExportState.webUrls],
      localPackPaths: [...state.notebookExportState.localPackPaths],
      failedSources: state.notebookExportState.failedSources.map((s) => ({
        ...s,
      })),
    };
  },

  notebookCancelExport(
    onFinished?: (ev: NotebookExportFinishedEvent) => void,
  ): void {
    clearDemoNotebookExportTimers();
    const cur = state.notebookExportState;
    if (
      cur.status === "preparing" ||
      cur.status === "uploading" ||
      cur.status === "rate_limited"
    ) {
      const finishedAt = new Date().toISOString();
      state.notebookExportState = {
        ...cur,
        status: "cancelled",
        activeSourceLabel: null,
        retryWaitSeconds: null,
        finishedAt,
      };
      if (cur.runId && cur.courseId !== null && cur.deliveryMode) {
        onFinished?.({
          runId: cur.runId,
          courseId: cur.courseId,
          deliveryMode: cur.deliveryMode,
          status: "cancelled",
          notebookRecordIds: [],
          webUrls: [...cur.webUrls],
          localPackPaths: [...cur.localPackPaths],
          sourcesUploaded: cur.sourcesDone,
          sourcesFailed: cur.failedSources.length,
          failedSources: cur.failedSources.map((s) => ({ ...s })),
          errorCode: null,
          errorMessage: null,
        });
      }
    }
  },

  notebookRemoveCourseNotebook(notebookRecordId: string): void {
    for (const [cidKey, list] of Object.entries(
      state.courseNotebooksByCourse,
    )) {
      const next = list.filter((nb) => nb.id !== notebookRecordId);
      if (next.length !== list.length) {
        state.courseNotebooksByCourse[Number(cidKey)] = next;
      }
    }
    delete state.notebookRecipesById[notebookRecordId];
  },

  notebookRenameCourseNotebook(
    notebookRecordId: string,
    title: string,
  ): NotebookRenameResult {
    const trimmed = title.trim().slice(0, 500);
    if (!trimmed) {
      throw {
        code: "INVALID_INPUT",
        message: "Notebook title cannot be empty.",
      };
    }

    let found: CourseNotebookSummary | undefined;
    for (const list of Object.values(state.courseNotebooksByCourse)) {
      found = list.find((nb) => nb.id === notebookRecordId);
      if (found) break;
    }
    if (!found) {
      throw {
        code: "INVALID_INPUT",
        message: `Notebook '${notebookRecordId}' was not found.`,
      };
    }

    found.title = trimmed;
    const remoteUpdated =
      found.deliveryMode === "gemini_api" && state.geminiAuth.connected;
    return {
      notebook: { ...found },
      remoteUpdated,
    };
  },

  // --- App Info & Release Updates (100% local / zero network in demo mode) ---
  setDemoAppBuildInfo(patch: Partial<AppBuildInfo>): void {
    state.appBuildInfo = {
      ...state.appBuildInfo,
      ...patch,
    };
  },

  setDemoUpdateCheckResult(result: UpdateCheckResult | null): void {
    state.demoUpdateOverride = result
      ? {
          ...result,
          release: result.release
            ? {
                ...result.release,
                recommendedAsset: result.release.recommendedAsset
                  ? { ...result.release.recommendedAsset }
                  : null,
                alternateAssets: result.release.alternateAssets.map((a) => ({
                  ...a,
                })),
              }
            : null,
        }
      : null;
  },

  setDemoUpdateInstallHandler(
    handler:
      | ((
          manifestUrl: string,
          onProgress?: (progress: UpdateInstallProgress) => void,
        ) => Promise<void>)
      | null,
  ): void {
    state.demoUpdateInstallHandler = handler;
  },

  appGetInfo(): AppBuildInfo {
    return { ...state.appBuildInfo };
  },

  appCheckForUpdates(force = false): UpdateCheckResult {
    const currentVersion = state.appBuildInfo.version;
    const autoEnabled = state.settings.autoCheckUpdates !== false;
    const lastCheckedAt = state.settings.lastUpdateCheckAt ?? null;

    if (!force) {
      if (!autoEnabled) {
        return {
          status: "disabled",
          currentVersion,
          checkedAt: lastCheckedAt,
          source: "none",
          release: null,
          error: null,
        };
      }
      if (lastCheckedAt) {
        const lastMs = Date.parse(lastCheckedAt);
        if (Number.isFinite(lastMs) && Date.now() - lastMs < MS_PER_DAY) {
          return {
            status: "throttled",
            currentVersion,
            checkedAt: lastCheckedAt,
            source: "none",
            release: null,
            error: null,
          };
        }
      }
    }

    const checkedAt = new Date().toISOString();

    if (state.demoUpdateOverride) {
      const override = state.demoUpdateOverride;
      const effectiveCheckedAt =
        override.status === "update_available" ||
        override.status === "up_to_date"
          ? (override.checkedAt ?? checkedAt)
          : (override.checkedAt ?? lastCheckedAt);
      if (
        override.status === "update_available" ||
        override.status === "up_to_date"
      ) {
        state.settings = {
          ...state.settings,
          lastUpdateCheckAt: effectiveCheckedAt,
        };
      }
      return {
        ...override,
        currentVersion: override.currentVersion || currentVersion,
        checkedAt: effectiveCheckedAt,
        release: override.release
          ? {
              ...override.release,
              recommendedAsset: override.release.recommendedAsset
                ? { ...override.release.recommendedAsset }
                : null,
              alternateAssets: override.release.alternateAssets.map((a) => ({
                ...a,
              })),
            }
          : null,
      };
    }

    state.settings = {
      ...state.settings,
      lastUpdateCheckAt: checkedAt,
    };
    return {
      status: "up_to_date",
      currentVersion,
      checkedAt,
      source: "none",
      release: null,
      error: null,
    };
  },

  async appInstallUpdate(
    manifestUrl: string,
    callbacks?: {
      onProgress?: (progress: UpdateInstallProgress) => void;
    },
  ): Promise<void> {
    if (state.demoUpdateInstallHandler) {
      return state.demoUpdateInstallHandler(manifestUrl, callbacks?.onProgress);
    }
    const trimmed = manifestUrl.trim();
    if (!trimmed) {
      throw {
        code: "INVALID_INPUT",
        message: "Updater manifest URL is required.",
      };
    }
    const totalBytes = 14_889_779;
    callbacks?.onProgress?.({
      phase: "downloading",
      downloadedBytes: Math.round(totalBytes * 0.5),
      totalBytes,
    });
    callbacks?.onProgress?.({
      phase: "verifying",
      downloadedBytes: totalBytes,
      totalBytes,
    });
    callbacks?.onProgress?.({
      phase: "installing",
      downloadedBytes: totalBytes,
      totalBytes,
    });
    callbacks?.onProgress?.({
      phase: "restarting",
      downloadedBytes: totalBytes,
      totalBytes,
    });
  },
};

function formatDemoScopeLabel(scope: NotebookScopeSelection): string {
  if (scope.kind === "full_course") return "Full course";
  if (scope.kind === "modules") {
    const count = scope.moduleIds?.length ?? 0;
    if (count === 1) return "1 module";
    if (count > 1) return `${count} modules`;
    return "By module";
  }
  return "Custom";
}

function normalizeDemoStrings(keys?: string[]): string[] | undefined {
  if (!keys) return undefined;
  const cleaned = Array.from(
    new Set(keys.map((k) => k.trim()).filter(Boolean)),
  ).sort();
  return cleaned.length > 0 ? cleaned : undefined;
}

function normalizeDemoNumbers(ids?: number[]): number[] | undefined {
  if (!ids) return undefined;
  const cleaned = Array.from(new Set(ids)).sort((a, b) => a - b);
  return cleaned.length > 0 ? cleaned : undefined;
}

function normalizeDemoScope(
  scope: NotebookScopeSelection,
): NotebookScopeSelection {
  const excludedItemKeys = normalizeDemoStrings(scope.excludedItemKeys);
  if (scope.kind === "full_course") {
    return {
      kind: "full_course",
      ...(excludedItemKeys ? { excludedItemKeys } : {}),
    };
  }
  if (scope.kind === "modules") {
    const moduleIds = normalizeDemoNumbers(scope.moduleIds);
    return {
      kind: "modules",
      ...(moduleIds ? { moduleIds } : {}),
      ...(excludedItemKeys ? { excludedItemKeys } : {}),
    };
  }
  const includedItemKeys = normalizeDemoStrings(scope.includedItemKeys);
  return {
    kind: "custom",
    ...(includedItemKeys ? { includedItemKeys } : {}),
    ...(excludedItemKeys ? { excludedItemKeys } : {}),
  };
}

function computeEffectiveDemoScope(
  current: NotebookScopeSelection,
  overrideOpt: NotebookScopeSelection | undefined,
  exportedItemKeys: string[],
): NotebookScopeSelection {
  if (!overrideOpt) return current;
  const ov = normalizeDemoScope(overrideOpt);
  if (ov.kind === "full_course") return ov;
  if (current.kind === "modules" && ov.kind === "modules") {
    const moduleIds = normalizeDemoNumbers([
      ...(current.moduleIds ?? []),
      ...(ov.moduleIds ?? []),
    ]);
    return {
      kind: "modules",
      ...(moduleIds ? { moduleIds } : {}),
      ...(ov.excludedItemKeys ? { excludedItemKeys: ov.excludedItemKeys } : {}),
    };
  }
  if (current.kind === "custom" && ov.kind === "custom") {
    const includedItemKeys = normalizeDemoStrings([
      ...(current.includedItemKeys ?? []),
      ...(ov.includedItemKeys ?? []),
    ]);
    return {
      kind: "custom",
      ...(includedItemKeys ? { includedItemKeys } : {}),
      ...(ov.excludedItemKeys ? { excludedItemKeys: ov.excludedItemKeys } : {}),
    };
  }
  if (ov.kind === "custom") {
    const includedItemKeys = normalizeDemoStrings([
      ...exportedItemKeys,
      ...(ov.includedItemKeys ?? []),
    ]);
    return {
      kind: "custom",
      ...(includedItemKeys ? { includedItemKeys } : {}),
      ...(ov.excludedItemKeys ? { excludedItemKeys: ov.excludedItemKeys } : {}),
    };
  }
  return ov;
}

function demoQaRank(mode: NotebookClassQaMode): number {
  if (mode === "all") return 2;
  if (mode === "high_signal") return 1;
  return 0;
}

function computeEffectiveDemoRecipe(
  current: NotebookContentRecipe,
  overrideOpt?: NotebookContentRecipe,
): NotebookContentRecipe {
  if (!overrideOpt) return { ...current };
  return {
    includeCourseMaterials:
      current.includeCourseMaterials || overrideOpt.includeCourseMaterials,
    includeAssignments:
      current.includeAssignments || overrideOpt.includeAssignments,
    classQaMode:
      demoQaRank(overrideOpt.classQaMode) > demoQaRank(current.classQaMode)
        ? overrideOpt.classQaMode
        : current.classQaMode,
    includeMyWork: current.includeMyWork || overrideOpt.includeMyWork,
    includeCode: current.includeCode || overrideOpt.includeCode,
  };
}
