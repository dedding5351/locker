import { classifyFileKind, getFileExtension } from "./aurora";
import type {
  AuthMethod,
  AutoDiscoverMode,
  AutoSyncCadence,
  CourseSyncPolicy,
  LibraryItemCategory,
  LinkedResourceStatus,
  SessionState,
} from "./types";

function humanizeSnakeCase(raw: string): string {
  const spaced = raw.replace(/_/g, " ").trim();
  if (!spaced) return "";
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

const SYNC_STATUS_LABELS: Record<string, string> = {
  synced: "Synced",
  syncing: "Syncing",
  running: "Syncing",
  paused_auth: "Sign-in needed",
  paused: "Paused",
  partial: "Partial",
  completed: "Up to date",
  cancelled: "Cancelled",
  pending: "Pending",
  failed: "Failed",
  error: "Failed",
  idle: "Ready",
};

export function formatSyncStatus(status: string): string {
  const normalized = status.trim().toLowerCase();
  return SYNC_STATUS_LABELS[normalized] ?? humanizeSnakeCase(status);
}

const SYNC_STAGE_LABELS: Record<string, string> = {
  syllabus: "Syllabus",
  modules: "Modules",
  pages: "Pages",
  files: "Course files",
  embedded_files: "Linked files",
  assignments: "Assignments & work",
  posts: "Discussions",
  quizzes: "Quizzes",
  downloads: "Downloading files",
  harvester: "Archiving readings",
  index: "Indexing search",
  done: "Complete",
};

export function formatSyncStage(
  stage: string | null | undefined,
): string | null {
  if (!stage) return null;
  const normalized = stage.trim().toLowerCase();
  if (!normalized) return null;
  return SYNC_STAGE_LABELS[normalized] ?? humanizeSnakeCase(stage);
}

const LIBRARY_CATEGORY_LABELS: Record<string, string> = {
  all: "All",
  pdfs: "PDFs",
  slides: "Slides",
  documents: "Documents",
  archived_articles: "Archived Articles",
  code_data: "Code & Data",
  images_media: "Media",
  bookmarks: "Bookmarks",
};

export function formatLibraryCategory(
  category: LibraryItemCategory | string,
): string {
  const normalized = category.trim().toLowerCase();
  return LIBRARY_CATEGORY_LABELS[normalized] ?? humanizeSnakeCase(category);
}

const NAMED_FILE_BADGE_EXTS = new Set([
  "csv",
  "tsv",
  "json",
  "md",
  "txt",
  "docx",
  "pptx",
  "xlsx",
  "ipynb",
  "zip",
]);

export interface FileTypeDescriptor {
  localPath?: string | null;
  filename?: string | null;
  originalUrl?: string | null;
  finalUrl?: string | null;
  title?: string | null;
  contentType?: string | null;
}

function extractDescriptorExtension(desc?: FileTypeDescriptor | null): string {
  if (!desc) return "";
  const candidates = [
    desc.localPath,
    desc.filename,
    desc.finalUrl,
    desc.originalUrl,
    desc.title,
  ];
  for (const candidate of candidates) {
    if (!candidate) continue;
    const cleaned = candidate.split("#")[0].split("?")[0];
    const ext = getFileExtension(cleaned);
    if (ext) return ext;
  }
  return "";
}

export function isPdfDescriptor(desc?: FileTypeDescriptor | null): boolean {
  if (!desc) return false;
  if (desc.contentType?.toLowerCase().includes("pdf")) return true;
  return extractDescriptorExtension(desc) === "pdf";
}

/**
 * Extension/MIME-aware short badge label for a saved file or resource,
 * e.g. `"PDF"`, `"CSV"`, `"DOCX"`, or `"File"`.
 */
export function getSavedFileShortLabel(
  desc?: FileTypeDescriptor | null,
): string {
  if (!desc) return "File";
  if (isPdfDescriptor(desc)) return "PDF";
  const ext = extractDescriptorExtension(desc);
  if (ext && NAMED_FILE_BADGE_EXTS.has(ext)) {
    return ext.toUpperCase();
  }
  const mime = (desc.contentType ?? "").toLowerCase();
  if (mime.includes("text/csv")) return "CSV";
  if (mime.includes("tab-separated-values")) return "TSV";
  if (mime.includes("application/json")) return "JSON";
  if (mime.includes("text/markdown")) return "MD";
  if (mime.includes("wordprocessingml")) return "DOCX";
  if (mime.includes("presentationml")) return "PPTX";
  if (mime.includes("spreadsheetml")) return "XLSX";
  return "File";
}

/**
 * Extension/MIME-aware status badge label for a saved file or resource,
 * e.g. `"PDF Saved"`, `"CSV Saved"`, `"DOCX Saved"`, or `"File Saved"`.
 */
export function getSavedFileBadgeLabel(
  desc?: FileTypeDescriptor | null,
): string {
  return `${getSavedFileShortLabel(desc)} Saved`;
}

/**
 * Derives a `LibraryItemCategory` from file contentType and filename/path.
 */
export function inferLibraryItemCategory(
  contentType: string | null | undefined,
  filenameOrPath: string | null | undefined,
): LibraryItemCategory {
  const ext = getFileExtension(filenameOrPath);
  const mime = (contentType ?? "").toLowerCase();

  if (
    ext === "ppt" ||
    ext === "pptx" ||
    ext === "key" ||
    mime.includes("presentation") ||
    mime.includes("powerpoint")
  ) {
    return "slides";
  }

  const fileKind = classifyFileKind(contentType, filenameOrPath);
  switch (fileKind) {
    case "pdf":
      return "pdfs";
    case "code_text":
      return "code_data";
    case "image":
    case "audio":
    case "video":
      return "images_media";
    default:
      return "documents";
  }
}

const RESOURCE_STATUS_LABELS: Record<string, string> = {
  downloaded: "File Saved",
  manual_attached: "Attached Locally",
  archived: "Article Archived",
  auth_required: "Auth Required",
  paywalled: "Paywalled",
  streaming_embed: "Video / Stream",
  external_platform: "External Platform",
  too_large: "Too Large",
  unreachable: "Unreachable",
  pending: "Pending",
};

export function formatResourceStatus(
  status: LinkedResourceStatus | string,
  resource?: FileTypeDescriptor | null,
): string {
  const normalized = status.trim().toLowerCase();
  if (normalized === "downloaded" && resource) {
    return getSavedFileBadgeLabel(resource);
  }
  return RESOURCE_STATUS_LABELS[normalized] ?? humanizeSnakeCase(status);
}

export interface AccountBadgeFormat {
  stateLabel: string;
  methodLabel: "SSO" | "Token" | null;
}

export function formatAccountBadge(
  sessionState: SessionState,
  authMethod: AuthMethod,
): AccountBadgeFormat {
  if (sessionState === "demo" || authMethod === "demo") {
    return {
      stateLabel: "Sample vault",
      methodLabel: null,
    };
  }

  return {
    stateLabel: sessionState,
    methodLabel: authMethod === "sso_cookie" ? "SSO" : "Token",
  };
}

export function truncateMiddlePath(path: string, maxChars = 56): string {
  if (!path) return "";
  if (path.length <= maxChars) return path;
  if (maxChars <= 5) return path.slice(0, Math.max(0, maxChars));

  const separator = path.includes("/")
    ? "/"
    : path.includes("\\")
      ? "\\"
      : null;
  if (separator) {
    const hasLeadingSep = path.startsWith(separator);
    const segments = path.split(separator).filter(Boolean);
    if (segments.length >= 3) {
      const tail = segments[segments.length - 1];
      const middleToken = `${separator}...${separator}`;
      const minWithTail =
        (hasLeadingSep ? 1 : 0) + middleToken.length + tail.length;

      if (minWithTail < maxChars) {
        const prefixBudget = maxChars - middleToken.length - tail.length;
        const chosenLead: string[] = [];
        let currentLen = hasLeadingSep ? 1 : 0;

        for (let i = 0; i < Math.min(2, segments.length - 2); i += 1) {
          const seg = segments[i];
          const needed = seg.length + (chosenLead.length > 0 ? 1 : 0);
          if (currentLen + needed <= prefixBudget) {
            chosenLead.push(seg);
            currentLen += needed;
          } else {
            break;
          }
        }

        if (chosenLead.length > 0) {
          const leadStr =
            (hasLeadingSep ? separator : "") + chosenLead.join(separator);
          return `${leadStr}${middleToken}${tail}`;
        }
      }
    }
  }

  const available = maxChars - 3;
  const headLen = Math.ceil(available * 0.45);
  const tailLen = available - headLen;
  return `${path.slice(0, headLen)}...${path.slice(path.length - tailLen)}`;
}

export function formatAutoSyncCadence(
  cadence: AutoSyncCadence,
  enabled = true,
): string {
  if (!enabled || cadence === "off") return "Off";
  switch (cadence) {
    case "on_launch":
      return "On launch";
    case "every_6_hours":
      return "Every 6 hours";
    case "every_12_hours":
      return "Every 12 hours";
    case "daily":
      return "Daily";
  }
}

export function formatAutoDiscoverMode(mode: AutoDiscoverMode): string {
  switch (mode) {
    case "off":
      return "Off";
    case "notify":
      return "Notify me";
    case "auto_add_active":
      return "Auto-add active";
  }
}

export function formatCourseSyncPolicy(policy: CourseSyncPolicy): string {
  switch (policy) {
    case "always":
      return "Always";
    case "manual":
      return "Manual";
    case "auto":
    default:
      return "Auto";
  }
}

export function formatUpcomingRelativeTime(
  iso: string | null | undefined,
): string | null {
  if (!iso) return null;
  const targetMs = Date.parse(iso);
  if (!Number.isFinite(targetMs)) return null;
  const diffMin = Math.round((targetMs - Date.now()) / 60_000);
  if (diffMin <= 2) return "soon";
  if (diffMin < 60) return `in ${diffMin}m`;
  const diffHours = Math.round(diffMin / 60);
  if (diffHours < 24) return `in ${diffHours}h`;
  const diffDays = Math.round(diffHours / 24);
  return diffDays === 1 ? "in 1 day" : `in ${diffDays} days`;
}
