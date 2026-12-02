import type {
  CourseExternalTool,
  ExternalPlatformKind,
  LinkedResourceSummary,
} from "./types";
import type { BadgeVariant } from "../components/ui/badge";
import { extractDomain } from "./aurora";

export interface PlatformDisplayInfo {
  kind: ExternalPlatformKind;
  label: string;
  shortLabel: string;
  bookmarkCategoryLabel: string;
  badgeVariant: BadgeVariant;
  connectable: boolean;
}

const PLATFORM_INFO_MAP: Record<ExternalPlatformKind, PlatformDisplayInfo> = {
  gradescope: {
    kind: "gradescope",
    label: "Gradescope",
    shortLabel: "Gradescope",
    bookmarkCategoryLabel: "External Homework",
    badgeVariant: "info",
    connectable: true,
  },
  github: {
    kind: "github",
    label: "GitHub",
    shortLabel: "GitHub",
    bookmarkCategoryLabel: "Code Repository",
    badgeVariant: "secondary",
    connectable: false,
  },
  ed_discussion: {
    kind: "ed_discussion",
    label: "Ed Discussion",
    shortLabel: "Ed",
    bookmarkCategoryLabel: "Course Q&A",
    badgeVariant: "info",
    connectable: false,
  },
  piazza: {
    kind: "piazza",
    label: "Piazza",
    shortLabel: "Piazza",
    bookmarkCategoryLabel: "Course Q&A",
    badgeVariant: "info",
    connectable: false,
  },
  google_drive: {
    kind: "google_drive",
    label: "Google Drive",
    shortLabel: "Google Drive",
    bookmarkCategoryLabel: "Cloud Drive",
    badgeVariant: "info",
    connectable: false,
  },
  onedrive: {
    kind: "onedrive",
    label: "OneDrive",
    shortLabel: "OneDrive",
    bookmarkCategoryLabel: "Cloud Drive",
    badgeVariant: "info",
    connectable: false,
  },
  new_quizzes: {
    kind: "new_quizzes",
    label: "New Quiz",
    shortLabel: "New Quiz",
    bookmarkCategoryLabel: "External Quiz",
    badgeVariant: "purple",
    connectable: false,
  },
  hbsp: {
    kind: "hbsp",
    label: "Harvard Business Publishing",
    shortLabel: "HBSP",
    bookmarkCategoryLabel: "Courseware",
    badgeVariant: "warning",
    connectable: false,
  },
  video_stream: {
    kind: "video_stream",
    label: "Video / Stream",
    shortLabel: "Video",
    bookmarkCategoryLabel: "Video / Stream",
    badgeVariant: "purple",
    connectable: false,
  },
  courseware: {
    kind: "courseware",
    label: "Courseware",
    shortLabel: "Courseware",
    bookmarkCategoryLabel: "Courseware",
    badgeVariant: "secondary",
    connectable: false,
  },
  manual_local: {
    kind: "manual_local",
    label: "Attached Locally",
    shortLabel: "Attached Locally",
    bookmarkCategoryLabel: "Attached Locally",
    badgeVariant: "success",
    connectable: false,
  },
  other: {
    kind: "other",
    label: "External Tool",
    shortLabel: "External Tool",
    bookmarkCategoryLabel: "External Platform",
    badgeVariant: "secondary",
    connectable: false,
  },
};

export function getPlatformInfo(
  kind: ExternalPlatformKind | string | null | undefined,
): PlatformDisplayInfo {
  if (!kind) return PLATFORM_INFO_MAP.other;
  const normalized = kind.toLowerCase() as ExternalPlatformKind;
  return PLATFORM_INFO_MAP[normalized] ?? PLATFORM_INFO_MAP.other;
}

export function detectPlatformFromResource(
  resource: Pick<
    LinkedResourceSummary,
    "originalUrl" | "finalUrl" | "domain" | "title" | "anchorText"
  >,
): ExternalPlatformKind {
  const domain = (
    resource.domain ??
    extractDomain(resource.finalUrl ?? resource.originalUrl) ??
    ""
  ).toLowerCase();
  const url = (resource.finalUrl ?? resource.originalUrl ?? "").toLowerCase();
  const text =
    `${resource.title ?? ""} ${resource.anchorText ?? ""}`.toLowerCase();

  if (domain.includes("gradescope.com") || url.includes("gradescope")) {
    return "gradescope";
  }
  if (domain.includes("piazza.com") || url.includes("piazza.com")) {
    return "piazza";
  }
  if (domain.includes("edstem.org") || url.includes("edstem.org")) {
    return "ed_discussion";
  }
  if (
    domain.includes("hbsp.harvard.edu") ||
    url.includes("hbsp.harvard.edu") ||
    text.includes("harvard business publishing")
  ) {
    return "hbsp";
  }
  if (
    domain === "github.com" ||
    domain.endsWith(".github.com") ||
    domain.startsWith("github.")
  ) {
    return "github";
  }
  if (
    domain.includes("drive.google.com") ||
    domain.includes("docs.google.com")
  ) {
    return "google_drive";
  }
  if (
    domain.includes("onedrive.live.com") ||
    domain.includes("sharepoint.com")
  ) {
    return "onedrive";
  }
  if (
    domain.includes("panopto.com") ||
    domain.includes("kaltura.com") ||
    domain.includes("echo360.") ||
    domain.includes("youtube.com") ||
    domain.includes("youtu.be") ||
    domain.includes("vimeo.com") ||
    domain.includes("zoom.us") ||
    domain.includes("instructuremedia.com") ||
    domain.includes("mediasite.com")
  ) {
    return "video_stream";
  }
  if (
    domain.includes("campuswire.com") ||
    domain.includes("slack.com") ||
    domain.includes("pollev.com") ||
    domain.includes("perusall.com") ||
    domain.includes("kahoot.it") ||
    domain.includes("prairielearn.com") ||
    domain.includes("vocareum.com") ||
    domain.includes("webassign.net") ||
    domain.includes("pearson.com") ||
    domain.includes("mheducation.com") ||
    domain.includes("zybooks.com") ||
    domain.includes("qualtrics.com") ||
    domain.includes("turnitin.com") ||
    domain.includes("voicethread.com") ||
    domain.includes("catme.org") ||
    domain.includes("honorlock.com")
  ) {
    return "courseware";
  }

  return "other";
}

export function getExternalPlatformBookmarkBadge(
  resource: Pick<
    LinkedResourceSummary,
    "originalUrl" | "finalUrl" | "domain" | "title" | "anchorText"
  >,
): {
  label: string;
  variant: BadgeVariant;
  platformKind: ExternalPlatformKind;
} {
  const kind = detectPlatformFromResource(resource);
  const domain = (
    resource.domain ??
    extractDomain(resource.finalUrl ?? resource.originalUrl) ??
    ""
  ).toLowerCase();

  if (domain.includes("campuswire.com") || domain.includes("slack.com")) {
    return { label: "Course Q&A", variant: "info", platformKind: "courseware" };
  }

  const info = getPlatformInfo(kind);
  return {
    label: info.bookmarkCategoryLabel,
    variant: info.badgeVariant,
    platformKind: kind,
  };
}

export interface NormalizedExternalTool extends CourseExternalTool {
  displayLabel: string;
  rawLabel: string;
  externalDomain: string | null;
}

const HOSTNAME_LABEL_RE = /^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/i;
const MULTI_PART_TLDS = new Set([
  "co.uk",
  "ac.uk",
  "org.uk",
  "edu.au",
  "com.au",
]);

function isCanvasWrapperUrl(url: string | null | undefined): boolean {
  if (!url) return false;
  return /\/courses\/\d+\/external_tools\b/i.test(url);
}

function extractRegistrableBrand(host: string): string | null {
  const cleaned = host
    .trim()
    .toLowerCase()
    .replace(/^(?:www|app|lti|services|api|us|eu|au|ca|uk)\./, "");
  // Never treat university (.edu / .ac.*) or LMS domains as a shared SaaS vendor brand
  if (
    cleaned.endsWith(".edu") ||
    cleaned.includes(".edu.") ||
    cleaned.includes(".ac.") ||
    cleaned.includes("instructure.com")
  ) {
    return null;
  }
  const parts = cleaned.split(".").filter(Boolean);
  if (parts.length < 2) return null;
  const lastTwo = `${parts[parts.length - 2]}.${parts[parts.length - 1]}`;
  if (MULTI_PART_TLDS.has(lastTwo) && parts.length >= 3) {
    return parts[parts.length - 3];
  }
  return parts[parts.length - 2];
}

export function cleanExternalToolLabel(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed || HOSTNAME_LABEL_RE.test(trimmed)) return trimmed;
  const withoutLti = trimmed
    .replace(/\s*\(?LTI(?:\s+\d+(?:\.\d+)*)?\)?$/i, "")
    .trim();
  const versionMatch = /^([A-Za-z][A-Za-z\s&/-]{2,}?)\s+\d+\.\d+$/.exec(
    withoutLti,
  );
  return (versionMatch ? versionMatch[1] : withoutLti).trim() || trimmed;
}

function resolveToolPlatformKind(
  tool: CourseExternalTool,
): ExternalPlatformKind {
  const kind = tool.platformKind;
  if (kind && kind !== "other" && kind !== "courseware") {
    return kind;
  }
  const text =
    `${tool.label} ${tool.domain ?? ""} ${tool.launchUrl ?? ""}`.toLowerCase();
  if (text.includes("gradescope")) return "gradescope";
  if (
    text.includes("ed discussion") ||
    text.includes("edstem.org") ||
    /\bed stem\b/.test(text)
  ) {
    return "ed_discussion";
  }
  if (text.includes("piazza")) return "piazza";
  if (
    text.includes("harvard business") ||
    text.includes("hbsp.harvard.edu") ||
    /\bhbsp\b/.test(text)
  ) {
    return "hbsp";
  }
  if (
    text.includes("github") ||
    (tool.domain ?? "").toLowerCase().startsWith("github.")
  ) {
    return "github";
  }
  if (
    text.includes("google drive") ||
    text.includes("google docs") ||
    text.includes("drive.google.com") ||
    text.includes("docs.google.com")
  ) {
    return "google_drive";
  }
  if (
    text.includes("onedrive") ||
    text.includes("sharepoint") ||
    text.includes("office 365")
  ) {
    return "onedrive";
  }
  if (
    text.includes("panopto") ||
    text.includes("kaltura") ||
    text.includes("echo360") ||
    text.includes("zoom") ||
    text.includes("canvas studio") ||
    text.includes("mediasite")
  ) {
    return "video_stream";
  }
  return kind || "other";
}

function toolSourcePriority(source: string): number {
  switch (source) {
    case "visible_nav_tool":
      return 5;
    case "canvas_tab":
      return 4;
    case "assignment_lti":
      return 3;
    case "module_item":
      return 2;
    case "iframe_embed":
      return 1;
    default:
      return 0;
  }
}

function portalSortRank(kind: ExternalPlatformKind): number {
  switch (kind) {
    case "video_stream":
      return 1;
    case "piazza":
    case "ed_discussion":
      return 2;
    case "hbsp":
      return 3;
    case "github":
    case "google_drive":
    case "onedrive":
      return 4;
    case "new_quizzes":
    case "courseware":
      return 5;
    default:
      return 6;
  }
}

/**
 * Normalizes, re-classifies, cleans LTI labels, and deduplicates discovered course external tools.
 */
export function normalizeCourseExternalTools(
  tools: readonly CourseExternalTool[],
): NormalizedExternalTool[] {
  const candidates: Array<{
    item: NormalizedExternalTool;
    dedupKeys: string[];
    isHostnameLabel: boolean;
    priority: number;
  }> = [];

  for (const raw of tools) {
    const rawLabel = (raw.label || "").trim();
    if (!rawLabel && !raw.launchUrl) continue;

    const platformKind = resolveToolPlatformKind(raw);
    const displayLabel = cleanExternalToolLabel(rawLabel || "External Tool");
    const isHostnameLabel = HOSTNAME_LABEL_RE.test(rawLabel);

    const rawHost =
      (!isCanvasWrapperUrl(raw.launchUrl)
        ? extractDomain(raw.launchUrl ?? undefined)
        : null) ??
      (raw.domain &&
      !raw.domain.includes("instructure.com") &&
      !isCanvasWrapperUrl(raw.launchUrl)
        ? raw.domain
        : null) ??
      (isHostnameLabel ? rawLabel.toLowerCase() : null);

    const externalDomain = rawHost ? rawHost.toLowerCase() : null;

    const keys = new Set<string>();
    if (
      platformKind === "gradescope" ||
      platformKind === "ed_discussion" ||
      platformKind === "piazza" ||
      platformKind === "hbsp"
    ) {
      keys.add(`singleton:${platformKind}`);
    }

    if (!isHostnameLabel) {
      const slug = displayLabel
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, " ")
        .trim();
      if (slug) {
        keys.add(`label:${slug}`);
        if (!slug.includes(" ")) {
          keys.add(`brand:${slug}`);
        }
      }
    } else {
      const brand = extractRegistrableBrand(rawLabel);
      if (brand && brand.length >= 4) {
        keys.add(`brand:${brand}`);
      }
    }

    if (externalDomain) {
      const brand = extractRegistrableBrand(externalDomain);
      if (
        brand &&
        brand.length >= 4 &&
        brand !== "google" &&
        brand !== "microsoft" &&
        brand !== "github"
      ) {
        keys.add(`brand:${brand}`);
      }
    }

    if (keys.size === 0 && raw.launchUrl) {
      keys.add(`url:${raw.launchUrl.toLowerCase()}`);
    }

    candidates.push({
      item: {
        ...raw,
        platformKind,
        displayLabel,
        rawLabel,
        externalDomain,
      },
      dedupKeys: Array.from(keys),
      isHostnameLabel,
      priority: toolSourcePriority(raw.source),
    });
  }

  const merged: typeof candidates = [];
  for (const next of candidates) {
    const existingIdx = merged.findIndex((entry) =>
      entry.dedupKeys.some((k) => next.dedupKeys.includes(k)),
    );
    if (existingIdx === -1) {
      merged.push(next);
      continue;
    }

    const curr = merged[existingIdx];
    const preferNextLabel =
      (curr.isHostnameLabel && !next.isHostnameLabel) ||
      (curr.isHostnameLabel === next.isHostnameLabel &&
        next.priority > curr.priority);
    const preferNextUrl =
      (!curr.item.launchUrl && Boolean(next.item.launchUrl)) ||
      (Boolean(next.item.launchUrl) && next.priority > curr.priority);

    const combinedKeys = Array.from(
      new Set([...curr.dedupKeys, ...next.dedupKeys]),
    );

    const mergedKind =
      curr.item.platformKind === "other" ||
      (curr.item.platformKind === "courseware" &&
        next.item.platformKind !== "other")
        ? next.item.platformKind
        : curr.item.platformKind;

    merged[existingIdx] = {
      item: {
        ...curr.item,
        id: preferNextLabel ? next.item.id : curr.item.id,
        platformKind: mergedKind,
        label: preferNextLabel ? next.item.label : curr.item.label,
        displayLabel: preferNextLabel
          ? next.item.displayLabel
          : curr.item.displayLabel,
        rawLabel: preferNextLabel ? next.item.rawLabel : curr.item.rawLabel,
        launchUrl: preferNextUrl ? next.item.launchUrl : curr.item.launchUrl,
        externalDomain: curr.item.externalDomain ?? next.item.externalDomain,
        domain: curr.item.domain ?? next.item.domain,
      },
      dedupKeys: combinedKeys,
      isHostnameLabel: curr.isHostnameLabel && next.isHostnameLabel,
      priority: Math.max(curr.priority, next.priority),
    };
  }

  return merged.map((m) => m.item);
}

export function partitionCourseExternalTools(
  tools: readonly CourseExternalTool[],
): {
  integrations: NormalizedExternalTool[];
  portals: NormalizedExternalTool[];
} {
  const normalized = normalizeCourseExternalTools(tools);
  const integrations: NormalizedExternalTool[] = [];
  const portals: NormalizedExternalTool[] = [];

  for (const tool of normalized) {
    if (getPlatformInfo(tool.platformKind).connectable) {
      integrations.push(tool);
    } else {
      portals.push(tool);
    }
  }

  portals.sort((a, b) => {
    const rankDiff =
      portalSortRank(a.platformKind) - portalSortRank(b.platformKind);
    if (rankDiff !== 0) return rankDiff;
    return a.displayLabel.localeCompare(b.displayLabel);
  });

  return { integrations, portals };
}

export interface SubmissionSourceBadge {
  key: string;
  label: string;
  variant: BadgeVariant;
}

export interface AssignmentBadgeInput {
  externalPlatform?: ExternalPlatformKind | null;
  submissionType?: string | null;
  submissionTypes?: string[];
  submittedUrl?: string | null;
  isQuizLti?: boolean;
  externalSubmissionCount?: number;
  hasManualLocalSubmission?: boolean;
}

/**
 * Derives crisp, honest source/submission-type pills for Course My Work and Global My Work rows.
 */
export function getAssignmentSourceBadges(
  input: AssignmentBadgeInput,
): SubmissionSourceBadge[] {
  const badges: SubmissionSourceBadge[] = [];
  const seen = new Set<string>();
  const add = (badge: SubmissionSourceBadge) => {
    if (seen.has(badge.key)) return;
    seen.add(badge.key);
    badges.push(badge);
  };

  const types = new Set<string>(input.submissionTypes ?? []);
  if (input.submissionType) types.add(input.submissionType);

  let inferredPlatform: ExternalPlatformKind | null =
    input.externalPlatform ?? null;
  if (!inferredPlatform && input.submittedUrl) {
    const detected = detectPlatformFromResource({
      originalUrl: input.submittedUrl,
      finalUrl: null,
      domain: null,
      title: null,
      anchorText: null,
    });
    if (detected !== "other") {
      inferredPlatform = detected;
    }
  }

  if (input.isQuizLti || inferredPlatform === "new_quizzes") {
    add({ key: "new_quizzes", label: "New Quiz", variant: "purple" });
  } else if (types.has("online_quiz")) {
    add({ key: "classic_quiz", label: "Classic Quiz", variant: "purple" });
  }

  if (inferredPlatform && inferredPlatform !== "new_quizzes") {
    const info = getPlatformInfo(inferredPlatform);
    add({
      key: `platform:${info.kind}`,
      label: info.shortLabel,
      variant: info.badgeVariant,
    });
  } else if (types.has("external_tool") && !input.isQuizLti) {
    add({ key: "external_tool", label: "External Tool", variant: "info" });
  }

  if (types.has("on_paper")) {
    add({ key: "on_paper", label: "On Paper", variant: "secondary" });
  } else if (types.has("none") && types.size === 1) {
    add({ key: "grade_only", label: "Grade Only", variant: "secondary" });
  }

  if (
    Boolean(input.hasManualLocalSubmission) &&
    !seen.has("platform:manual_local")
  ) {
    add({
      key: "attached_locally",
      label: "Attached Locally",
      variant: "success",
    });
  }

  return badges;
}

/**
 * Formats an assignment/submission score cleanly, handling letter/complete grades when `score == null`.
 */
export function formatScoreOrGrade(
  score: number | null | undefined,
  pointsPossible: number | null | undefined,
  grade: string | null | undefined,
): string | null {
  const trimmedGrade = grade?.trim() || null;
  if (score != null && pointsPossible != null) {
    return trimmedGrade && trimmedGrade !== String(score)
      ? `${score}/${pointsPossible} (${trimmedGrade})`
      : `${score}/${pointsPossible}`;
  }
  if (score != null) {
    return trimmedGrade && trimmedGrade !== String(score)
      ? `${score} pts (${trimmedGrade})`
      : `${score} pts`;
  }
  if (trimmedGrade) {
    return trimmedGrade;
  }
  return null;
}

// ============================================================================
// Defensive Parsers for Gradescope JSON payloads (rubric, autograder, regrades)
// ============================================================================

export interface ParsedRubricItem {
  id: string;
  questionTitle?: string | null;
  description: string;
  weight?: number | null;
  applied: boolean;
  comment?: string | null;
}

export interface ParsedRubricData {
  items: ParsedRubricItem[];
  comments: string[];
}

export interface ParsedAutograderTest {
  name: string;
  score?: number | null;
  maxScore?: number | null;
  status?: string | null;
  output?: string | null;
  visibility?: string | null;
}

export interface ParsedAutograderData {
  score?: number | null;
  maxScore?: number | null;
  output?: string | null;
  tests: ParsedAutograderTest[];
}

export interface ParsedRegradeRequest {
  id: string;
  questionTitle?: string | null;
  status?: string | null;
  studentComment: string;
  staffResponse?: string | null;
  createdAt?: string | null;
}

function asRecord(val: unknown): Record<string, unknown> | null {
  if (val && typeof val === "object" && !Array.isArray(val)) {
    return val as Record<string, unknown>;
  }
  return null;
}

function readNum(
  obj: Record<string, unknown>,
  ...keys: string[]
): number | null {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "number" && Number.isFinite(val)) return val;
    if (typeof val === "string" && val.trim() !== "") {
      const parsed = Number(val);
      if (Number.isFinite(parsed)) return parsed;
    }
  }
  return null;
}

function readStr(
  obj: Record<string, unknown>,
  ...keys: string[]
): string | null {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "string" && val.trim().length > 0) return val.trim();
  }
  return null;
}

export function parseGradescopeRubricJson(
  raw: string | null | undefined,
): ParsedRubricData | null {
  if (!raw?.trim()) return null;
  try {
    const parsed: unknown = JSON.parse(raw);
    const rawItems: unknown[] = [];
    const comments: string[] = [];

    if (Array.isArray(parsed)) {
      rawItems.push(...parsed);
    } else {
      const obj = asRecord(parsed);
      if (!obj) return null;
      const candidateList =
        obj.items ?? obj.rubricItems ?? obj.rubric_items ?? obj.criteria;
      if (Array.isArray(candidateList)) {
        rawItems.push(...candidateList);
      }
      const rawComments =
        obj.comments ?? obj.graderComments ?? obj.grader_comments;
      if (Array.isArray(rawComments)) {
        for (const c of rawComments) {
          if (typeof c === "string" && c.trim()) {
            comments.push(c.trim());
          } else {
            const rec = asRecord(c);
            const text = rec ? readStr(rec, "text", "comment", "body") : null;
            if (text) comments.push(text);
          }
        }
      }
    }

    const items: ParsedRubricItem[] = [];
    rawItems.forEach((entry, idx) => {
      const rec = asRecord(entry);
      if (!rec) return;
      const description =
        readStr(rec, "description", "title", "label", "name") ??
        `Rubric Item ${idx + 1}`;
      const appliedRaw = rec.applied ?? rec.selected ?? rec.checked;
      const applied = typeof appliedRaw === "boolean" ? appliedRaw : true;
      items.push({
        id: readStr(rec, "id") ?? `rubric-${idx}`,
        questionTitle: readStr(
          rec,
          "questionTitle",
          "question_title",
          "question",
        ),
        description,
        weight: readNum(rec, "weight", "points", "score"),
        applied,
        comment: readStr(
          rec,
          "comment",
          "notes",
          "graderComment",
          "grader_comment",
        ),
      });
    });

    if (items.length === 0 && comments.length === 0) return null;
    return { items, comments };
  } catch {
    return null;
  }
}

export function parseGradescopeAutograderJson(
  raw: string | null | undefined,
): ParsedAutograderData | null {
  if (!raw?.trim()) return null;
  try {
    const parsed: unknown = JSON.parse(raw);
    const obj = asRecord(parsed);
    if (!obj) return null;
    const rawTests = Array.isArray(obj.tests) ? obj.tests : [];
    const tests: ParsedAutograderTest[] = [];
    for (const entry of rawTests) {
      const rec = asRecord(entry);
      if (!rec) continue;
      tests.push({
        name: readStr(rec, "name", "title") ?? "Test Case",
        score: readNum(rec, "score"),
        maxScore: readNum(rec, "maxScore", "max_score"),
        status: readStr(rec, "status"),
        output: readStr(rec, "output", "message"),
        visibility: readStr(rec, "visibility"),
      });
    }
    const score = readNum(obj, "score");
    const maxScore = readNum(obj, "maxScore", "max_score");
    const output = readStr(obj, "output");
    if (tests.length === 0 && score == null && !output) return null;
    return { score, maxScore, output, tests };
  } catch {
    return null;
  }
}

export function parseGradescopeRegradesJson(
  raw: string | null | undefined,
): ParsedRegradeRequest[] {
  if (!raw?.trim()) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    const list: unknown[] = Array.isArray(parsed)
      ? parsed
      : Array.isArray(asRecord(parsed)?.requests)
        ? (asRecord(parsed)!.requests as unknown[])
        : Array.isArray(asRecord(parsed)?.regrades)
          ? (asRecord(parsed)!.regrades as unknown[])
          : [];

    const out: ParsedRegradeRequest[] = [];
    list.forEach((entry, idx) => {
      const rec = asRecord(entry);
      if (!rec) return;
      const studentComment =
        readStr(
          rec,
          "studentComment",
          "student_comment",
          "request",
          "reason",
        ) ?? "";
      const staffResponse = readStr(
        rec,
        "staffResponse",
        "staff_response",
        "response",
        "graderResponse",
        "grader_response",
      );
      if (!studentComment && !staffResponse) return;
      out.push({
        id: readStr(rec, "id") ?? `regrade-${idx}`,
        questionTitle: readStr(
          rec,
          "questionTitle",
          "question_title",
          "question",
        ),
        status: readStr(rec, "status"),
        studentComment,
        staffResponse,
        createdAt: readStr(rec, "createdAt", "created_at"),
      });
    });
    return out;
  } catch {
    return [];
  }
}
