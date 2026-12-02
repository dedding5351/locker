/**
 * Deterministic Light/Dark OKLCH course accent palette & formatting helpers.
 */

export interface CourseAccent {
  id: "cobalt" | "lagoon" | "orchid" | "solar" | "alpine" | "twilight";
  name: string;
  /** Light/dark adaptive CSS color for the 8px course dot */
  dotColor: string;
  /** Soft radial Aurora mesh background-image for CourseHub & Onboarding headers */
  washGradient: string;
  /** Subtle surface tint for hover/chip highlights */
  accentTint: string;
  /** CSS custom property backing this accent */
  cssVar: string;
}

export type AuroraPalette = CourseAccent;

function buildCourseAccent(
  id: CourseAccent["id"],
  name: string,
  cssVar: string,
): CourseAccent {
  return {
    id,
    name,
    dotColor: `var(${cssVar})`,
    washGradient: `radial-gradient(120% 140% at 0% 0%, color-mix(in oklch, var(${cssVar}) var(--course-wash-strength, 10%), transparent), transparent 70%)`,
    accentTint: `color-mix(in oklch, var(${cssVar}) 10%, transparent)`,
    cssVar,
  };
}

export const AURORA_PALETTES: readonly CourseAccent[] = [
  buildCourseAccent("cobalt", "Cobalt", "--course-cobalt"),
  buildCourseAccent("lagoon", "Teal", "--course-lagoon"),
  buildCourseAccent("orchid", "Violet", "--course-orchid"),
  buildCourseAccent("solar", "Amber", "--course-solar"),
  buildCourseAccent("alpine", "Emerald", "--course-alpine"),
  buildCourseAccent("twilight", "Indigo", "--course-twilight"),
] as const;

export function getAuroraPalette(accentHue: number): CourseAccent {
  const normalized = ((Math.round(accentHue) % 360) + 360) % 360;
  if (normalized >= 200 && normalized < 245) return AURORA_PALETTES[0];
  if (normalized >= 165 && normalized < 200) return AURORA_PALETTES[1];
  if (normalized >= 265 && normalized < 335) return AURORA_PALETTES[2];
  if (normalized >= 20 && normalized < 85) return AURORA_PALETTES[3];
  if (normalized >= 115 && normalized < 165) return AURORA_PALETTES[4];
  if (normalized >= 245 && normalized < 265) return AURORA_PALETTES[5];
  const idx = Math.abs(Math.round(accentHue)) % AURORA_PALETTES.length;
  return AURORA_PALETTES[idx];
}

export const getCourseAccent = getAuroraPalette;

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || Number.isNaN(bytes) || bytes < 0) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  return `${value >= 10 || idx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}

export function formatDate(iso: string | null | undefined): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    year: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

export function formatRelativeTime(iso: string | null | undefined): string {
  if (!iso) return "Never";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const diffSec = Math.round((Date.now() - d.getTime()) / 1000);
  if (diffSec < 60) return "Just now";
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h ago`;
  if (diffSec < 86400 * 14) return `${Math.floor(diffSec / 86400)}d ago`;
  return formatDate(iso);
}

export function extractDomain(url: string | null | undefined): string | null {
  if (!url) return null;
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return null;
  }
}

export interface SnippetPart {
  text: string;
  highlighted: boolean;
}

/**
 * Safely splits an FTS5 snippet containing `<mark>...</mark>` into plain React text segments.
 * Never injects raw HTML, eliminating XSS even if arbitrary tags appear in indexed content.
 */
export function parseSafeSnippet(snippet: string): SnippetPart[] {
  const parts: SnippetPart[] = [];
  const regex = /<mark>([\s\S]*?)<\/mark>/gi;
  let lastIndex = 0;
  let match: RegExpExecArray | null;

  while ((match = regex.exec(snippet)) !== null) {
    if (match.index > lastIndex) {
      parts.push({
        text: snippet.slice(lastIndex, match.index),
        highlighted: false,
      });
    }
    parts.push({
      text: match[1],
      highlighted: true,
    });
    lastIndex = match.index + match[0].length;
  }

  if (lastIndex < snippet.length) {
    parts.push({
      text: snippet.slice(lastIndex),
      highlighted: false,
    });
  }

  return parts.length > 0 ? parts : [{ text: snippet, highlighted: false }];
}

export function getFileExtension(
  pathOrName: string | null | undefined,
): string {
  if (!pathOrName) return "";
  const base = pathOrName.split(/[\\/]/).pop() ?? pathOrName;
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

export const CODE_EXTENSIONS = new Set([
  "c",
  "h",
  "cpp",
  "hpp",
  "cc",
  "rs",
  "py",
  "ts",
  "tsx",
  "js",
  "jsx",
  "mjs",
  "java",
  "go",
  "rb",
  "sh",
  "bash",
  "zsh",
  "sql",
  "json",
  "yaml",
  "yml",
  "toml",
  "xml",
  "html",
  "css",
  "md",
  "markdown",
  "txt",
  "csv",
  "tsv",
  "ipynb",
  "r",
  "m",
  "tex",
]);

export const IMAGE_EXTENSIONS = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "svg",
  "bmp",
]);

export const AUDIO_EXTENSIONS = new Set([
  "mp3",
  "wav",
  "ogg",
  "m4a",
  "aac",
  "flac",
]);

export const VIDEO_EXTENSIONS = new Set(["mp4", "webm", "mov", "m4v"]);

export const OFFICE_EXTENSIONS = new Set([
  "docx",
  "doc",
  "pptx",
  "ppt",
  "xlsx",
  "xls",
]);

export function classifyFileKind(
  contentType: string | null | undefined,
  filenameOrPath: string | null | undefined,
): "pdf" | "code_text" | "image" | "audio" | "video" | "office" | "other" {
  const ext = getFileExtension(filenameOrPath);
  const mime = (contentType ?? "").toLowerCase();

  if (ext === "pdf" || mime === "application/pdf") return "pdf";
  if (IMAGE_EXTENSIONS.has(ext) || mime.startsWith("image/")) return "image";
  if (AUDIO_EXTENSIONS.has(ext) || mime.startsWith("audio/")) return "audio";
  if (VIDEO_EXTENSIONS.has(ext) || mime.startsWith("video/")) return "video";
  if (
    OFFICE_EXTENSIONS.has(ext) ||
    mime.includes("officedocument") ||
    mime.includes("msword") ||
    mime.includes("ms-powerpoint") ||
    mime.includes("ms-excel")
  ) {
    return "office";
  }
  if (
    CODE_EXTENSIONS.has(ext) ||
    mime.startsWith("text/") ||
    mime === "application/json" ||
    mime === "application/x-ipynb+json"
  ) {
    return "code_text";
  }
  return "other";
}
