import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import ReactMarkdown, { defaultUrlTransform } from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import {
  BookOpen,
  ChevronDown,
  ChevronRight,
  Code,
  ExternalLink,
  FolderOpen,
  ListTree,
} from "lucide-react";
import type { LibraryItem, LinkedResourceSummary } from "../../lib/types";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import { useUiStore } from "../../stores/ui-store";
import { getSavedFileShortLabel, truncateMiddlePath } from "../../lib/format";
import { fileManagerName } from "../../lib/platform";
import {
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Skeleton,
  Tabs,
  TabsList,
  TabsTrigger,
} from "../ui";
import { MarkdownLink } from "./MarkdownLink";
import { ReferencedReadingsTray } from "./ReferencedReadingsTray";

const LOCKER_INTERNAL_URL_RE =
  /^(?:locker:\/\/|locker-asset:\/\/|https?:\/\/locker-asset\.localhost(?:\/|$))/i;

const LOCKER_ASSET_SNAPSHOT_RE =
  /^(?:locker-asset:\/\/|https?:\/\/locker-asset\.localhost(?:\/|$))/i;

/**
 * Preserves Locker's internal `locker://` and `locker-asset://` URLs while
 * delegating all other URLs to react-markdown's `defaultUrlTransform` (which
 * strips unsafe schemes like `javascript:`, `data:`, `vbscript:`).
 */
export function safePageMarkdownUrlTransform(url: string): string {
  const trimmed = url.trim();
  if (LOCKER_INTERNAL_URL_RE.test(trimmed)) {
    return trimmed;
  }
  return defaultUrlTransform(url);
}

/**
 * Decodes `data:text/html` snapshot URLs (percent-encoded or base64) into raw
 * HTML so they can be rendered via same-origin `srcDoc` with full link click
 * interception instead of an opaque-origin `src=` frame.
 */
export function decodeDataHtmlUrl(url: string): string | null {
  if (!/^data:text\/html/i.test(url)) return null;
  const commaIdx = url.indexOf(",");
  if (commaIdx === -1) return null;
  const header = url.slice(0, commaIdx).toLowerCase();
  const payload = url.slice(commaIdx + 1);
  try {
    if (header.includes(";base64")) {
      const binary = atob(payload);
      const bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
      return new TextDecoder("utf-8").decode(bytes);
    }
    return decodeURIComponent(payload);
  } catch {
    return null;
  }
}

export interface PageArticleReaderProps {
  title: string;
  subtitle?: string | null;
  bodyMarkdown: string;
  snapshotAssetUrl?: string | null;
  localMdPath?: string | null;
  originalUrl?: string | null;
  courseId: number;
  headingLevel?: "h1" | "h2";
  referencedFiles?: LibraryItem[];
  referencedResources?: LinkedResourceSummary[];
  onOpenFile?: (file: LibraryItem) => void;
  onOpenResource?: (resource: LinkedResourceSummary) => void;
  onOpenPage?: (pageId: string) => void;
  onResourceUpdated?: (updated: LinkedResourceSummary) => void;
}

interface OutlineHeading {
  level: 2 | 3;
  text: string;
  /** 0-based occurrence among headings sharing identical text. */
  occurrence: number;
}

function cleanHeadingText(raw: string): string {
  return raw
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[*_`~]/g, "")
    .replace(/\s+#+\s*$/, "")
    .trim();
}

export function parseOutlineHeadings(markdown: string): OutlineHeading[] {
  const headings: OutlineHeading[] = [];
  const seen = new Map<string, number>();
  let fence: string | null = null;
  for (const line of markdown.split(/\r?\n/)) {
    const fenceMatch = line.match(/^\s{0,3}(`{3,}|~{3,})/);
    if (fenceMatch) {
      const marker = fenceMatch[1][0];
      if (fence === null) fence = marker;
      else if (fence === marker) fence = null;
      continue;
    }
    if (fence !== null) continue;
    const match = line.match(/^(#{2,3})\s+(.+?)\s*$/);
    if (!match) continue;
    const text = cleanHeadingText(match[2]);
    if (!text) continue;
    const occurrence = seen.get(text) ?? 0;
    seen.set(text, occurrence + 1);
    headings.push({
      level: match[1].length === 2 ? 2 : 3,
      text,
      occurrence,
    });
  }
  return headings;
}

export function PageArticleReader({
  title,
  subtitle,
  bodyMarkdown,
  snapshotAssetUrl,
  localMdPath,
  originalUrl,
  headingLevel = "h1",
  referencedFiles = [],
  referencedResources = [],
  onOpenFile,
  onOpenResource,
  onOpenPage,
  onResourceUpdated,
}: PageArticleReaderProps) {
  const [mode, setMode] = useState<"reader" | "original">("reader");
  const [fetchedSnapshot, setFetchedSnapshot] = useState<{
    status: "idle" | "loading" | "loaded" | "error";
    html: string | null;
  }>({ status: "idle", html: null });
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const boundIframeDocsRef = useRef<WeakSet<Document>>(new WeakSet());
  const articleRef = useRef<HTMLElement | null>(null);
  const [outlineOpen, setOutlineOpen] = useState(false);
  const outline = useMemo(
    () => parseOutlineHeadings(bodyMarkdown),
    [bodyMarkdown],
  );

  const inlineDataHtml = useMemo(
    () => (snapshotAssetUrl ? decodeDataHtmlUrl(snapshotAssetUrl) : null),
    [snapshotAssetUrl],
  );

  const isAssetSnapshotUrl = Boolean(
    snapshotAssetUrl && LOCKER_ASSET_SNAPSHOT_RE.test(snapshotAssetUrl),
  );

  function jumpToHeading(heading: OutlineHeading) {
    const nodes = articleRef.current?.querySelectorAll("h2, h3");
    if (!nodes) return;
    let remaining = heading.occurrence;
    for (const node of Array.from(nodes)) {
      if ((node.textContent ?? "").trim() !== heading.text) continue;
      if (remaining === 0) {
        node.scrollIntoView?.({ behavior: "smooth", block: "start" });
        return;
      }
      remaining -= 1;
    }
  }
  const showToast = useUiStore((s) => s.showToast);

  useEffect(() => {
    if (!snapshotAssetUrl && mode === "original") {
      setMode("reader");
    }
  }, [snapshotAssetUrl, mode]);

  useEffect(() => {
    if (
      mode !== "original" ||
      !snapshotAssetUrl ||
      inlineDataHtml !== null ||
      !isAssetSnapshotUrl ||
      typeof fetch !== "function"
    ) {
      setFetchedSnapshot({ status: "idle", html: null });
      return;
    }
    let cancelled = false;
    setFetchedSnapshot({ status: "loading", html: null });
    fetch(snapshotAssetUrl)
      .then((res) =>
        res.ok ? res.text() : Promise.reject(new Error(`HTTP ${res.status}`)),
      )
      .then((html) => {
        if (!cancelled) setFetchedSnapshot({ status: "loaded", html });
      })
      .catch(() => {
        if (!cancelled) setFetchedSnapshot({ status: "error", html: null });
      });
    return () => {
      cancelled = true;
    };
  }, [mode, snapshotAssetUrl, inlineDataHtml, isAssetSnapshotUrl]);

  const handleLockerLink = useCallback(
    (kind: string, id: string, fallbackHref?: string) => {
      if (kind === "file") {
        const match = referencedFiles.find((f) => f.id === id);
        if (match && onOpenFile) {
          onOpenFile(match);
          return;
        }
      }
      if (kind === "article" || kind === "resource" || kind === "bookmark") {
        const match = referencedResources.find((r) => r.id === id);
        if (match && onOpenResource) {
          onOpenResource(match);
          return;
        }
      }
      if (kind === "page" && onOpenPage) {
        onOpenPage(id);
        return;
      }
      if (fallbackHref && /^https?:\/\//i.test(fallbackHref)) {
        void openExternalUrl(fallbackHref);
      }
    },
    [
      referencedFiles,
      referencedResources,
      onOpenFile,
      onOpenResource,
      onOpenPage,
    ],
  );

  function handleIframeLoad() {
    const iframe = iframeRef.current;
    if (!iframe) return;
    try {
      const doc = iframe.contentDocument;
      if (!doc || boundIframeDocsRef.current.has(doc)) return;
      boundIframeDocsRef.current.add(doc);
      doc.addEventListener("click", (ev) => {
        const target = ev.target as HTMLElement | null;
        const anchor = target?.closest("a");
        if (!anchor) return;
        const kind = anchor.getAttribute("data-locker-kind");
        const id = anchor.getAttribute("data-locker-id");
        const href = anchor.getAttribute("href") ?? undefined;
        if (kind && id) {
          ev.preventDefault();
          handleLockerLink(kind, id, href);
        } else if (href && /^https?:\/\//i.test(href)) {
          ev.preventDefault();
          void openExternalUrl(href);
        }
      });
    } catch {
      // Cross-origin frame security: no-op safely
    }
  }

  async function handleRevealMd() {
    if (!localMdPath) return;
    try {
      await ipc.vaultRevealInOs(localMdPath);
      showToast(`Revealed Markdown file in ${fileManagerName()}.`, "info");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    }
  }

  function resolveLinkBadge(href: string | undefined): {
    label: string;
    resolvedHref?: string;
    onClick?: () => void;
  } | null {
    if (!href) return null;
    if (href.startsWith("locker://file/")) {
      const id = href.replace("locker://file/", "");
      const file = referencedFiles.find((f) => f.id === id);
      return {
        label: file ? getSavedFileShortLabel(file) : "File",
        onClick: () => {
          if (file) onOpenFile?.(file);
        },
      };
    }
    if (href.startsWith("locker://resource/")) {
      const id = href.replace("locker://resource/", "");
      const res = referencedResources.find((r) => r.id === id);
      return {
        label:
          res?.status === "downloaded" || res?.status === "manual_attached"
            ? getSavedFileShortLabel(res)
            : res?.status === "archived"
              ? "Article"
              : "External",
        onClick: () => {
          if (res) onOpenResource?.(res);
        },
      };
    }
    if (href.startsWith("locker://page/")) {
      const id = href.replace("locker://page/", "");
      return {
        label: "Page",
        onClick: () => onOpenPage?.(id),
      };
    }
    const matchedRes = referencedResources.find((r) => r.originalUrl === href);
    if (matchedRes) {
      return {
        label:
          matchedRes.status === "downloaded" ||
          matchedRes.status === "manual_attached"
            ? getSavedFileShortLabel(matchedRes)
            : matchedRes.status === "archived"
              ? "Article"
              : "External",
        onClick: () => onOpenResource?.(matchedRes),
      };
    }
    if (!/^[a-z][a-z0-9+.-]*:/i.test(href)) {
      let decodedHref = href;
      try {
        decodedHref = decodeURIComponent(href);
      } catch {
        decodedHref = href;
      }
      const cleanBasename = decodedHref
        .split("#")[0]
        .split("?")[0]
        .split("/")
        .pop()
        ?.toLowerCase();
      if (cleanBasename) {
        const matchedFile = referencedFiles.find((f) => {
          const lp = f.localPath?.split("/").pop()?.toLowerCase();
          const fn = f.filename?.toLowerCase();
          return lp === cleanBasename || fn === cleanBasename;
        });
        if (matchedFile) {
          return {
            label: getSavedFileShortLabel(matchedFile),
            resolvedHref: `locker://file/${matchedFile.id}`,
            onClick: () => onOpenFile?.(matchedFile),
          };
        }
        const matchedLocalRes = referencedResources.find((r) => {
          const lp = r.localPath?.split("/").pop()?.toLowerCase();
          return lp === cleanBasename;
        });
        if (matchedLocalRes) {
          return {
            label:
              matchedLocalRes.status === "downloaded" ||
              matchedLocalRes.status === "manual_attached"
                ? getSavedFileShortLabel(matchedLocalRes)
                : matchedLocalRes.status === "archived"
                  ? "Article"
                  : "External",
            resolvedHref: `locker://resource/${matchedLocalRes.id}`,
            onClick: () => onOpenResource?.(matchedLocalRes),
          };
        }
      }
    }
    if (/^https?:\/\//i.test(href)) {
      return {
        label: "External",
        onClick: () => void openExternalUrl(href),
      };
    }
    return null;
  }

  const HeadingTag = headingLevel;
  const resolvedSrcDoc =
    inlineDataHtml !== null
      ? inlineDataHtml
      : fetchedSnapshot.status === "loaded"
        ? fetchedSnapshot.html
        : null;
  const waitingForAssetSnapshot =
    mode === "original" &&
    isAssetSnapshotUrl &&
    inlineDataHtml === null &&
    (fetchedSnapshot.status === "idle" || fetchedSnapshot.status === "loading");

  return (
    <div className="flex flex-col h-full bg-background">
      {/* Compact Header Toolbar */}
      <div className="px-4 py-2 border-b border-border/70 bg-background flex flex-wrap items-center justify-between gap-2 shrink-0">
        <Tabs
          value={mode}
          onValueChange={(next) => {
            if (next === "original" && !snapshotAssetUrl) return;
            setMode(next as "reader" | "original");
          }}
        >
          <TabsList variant="segmented" aria-label="Reader view mode">
            <TabsTrigger value="reader">
              <BookOpen className="size-3.5" />
              Clean Reader
            </TabsTrigger>
            {snapshotAssetUrl && (
              <TabsTrigger value="original">
                <Code className="size-3.5" />
                Original HTML
              </TabsTrigger>
            )}
          </TabsList>
        </Tabs>

        <div className="flex items-center gap-1.5">
          {localMdPath && (
            <Button
              size="xs"
              variant="outline"
              onClick={() => void handleRevealMd()}
            >
              <FolderOpen className="size-3" />
              Reveal .md
            </Button>
          )}
          {originalUrl && (
            <Button
              size="xs"
              variant="ghost"
              onClick={() => void openExternalUrl(originalUrl)}
            >
              <ExternalLink className="size-3" />
              Original
            </Button>
          )}
        </div>
      </div>

      {/* Document Scroll Area */}
      <div className="flex-1 overflow-y-auto px-5 py-5 space-y-5">
        <header className="max-w-[65ch]">
          <HeadingTag
            className={
              headingLevel === "h1"
                ? "text-[22px] font-semibold leading-tight tracking-[-0.025em] text-foreground"
                : "text-[18px] font-semibold leading-snug tracking-[-0.02em] text-foreground"
            }
          >
            {title}
          </HeadingTag>
          {subtitle && (
            <p
              className="mt-1 text-[13px] text-muted-foreground"
              title={subtitle}
            >
              {truncateMiddlePath(subtitle, 64)}
            </p>
          )}
        </header>

        {/* Referenced Readings Tray */}
        <ReferencedReadingsTray
          referencedFiles={referencedFiles}
          referencedResources={referencedResources}
          onOpenFile={onOpenFile}
          onOpenResource={onOpenResource}
          onResourceUpdated={onResourceUpdated}
        />

        {mode === "original" && snapshotAssetUrl ? (
          <div className="rounded-lg border border-border overflow-hidden bg-white">
            {waitingForAssetSnapshot ? (
              <div
                data-testid="snapshot-loading-state"
                className="p-6 space-y-3 bg-background"
              >
                <Skeleton className="h-5 w-48" />
                <Skeleton className="h-44 w-full" />
                <p className="text-xs text-muted-foreground">
                  Loading original HTML snapshot…
                </p>
              </div>
            ) : (
              <iframe
                ref={iframeRef}
                title={`${title}: Original HTML Snapshot`}
                src={resolvedSrcDoc != null ? undefined : snapshotAssetUrl}
                srcDoc={resolvedSrcDoc ?? undefined}
                sandbox="allow-same-origin"
                onLoad={handleIframeLoad}
                className="w-full min-h-[540px] border-0 bg-white"
              />
            )}
          </div>
        ) : (
          <>
            {outline.length >= 3 && (
              <Collapsible
                open={outlineOpen}
                onOpenChange={setOutlineOpen}
                className="max-w-[65ch] rounded-lg bg-[var(--surface-sunken)]"
              >
                <CollapsibleTrigger asChild>
                  <button
                    type="button"
                    className="w-full flex items-center gap-2 px-3 py-2 text-left text-[13px] font-medium text-foreground cursor-pointer rounded-lg hover:bg-[var(--surface-hover)] transition-colors duration-150 outline-none focus-visible:ring-2 focus-visible:ring-ring/40"
                  >
                    {outlineOpen ? (
                      <ChevronDown className="size-3.5 text-muted-foreground" />
                    ) : (
                      <ChevronRight className="size-3.5 text-muted-foreground" />
                    )}
                    <ListTree className="size-3.5 text-muted-foreground" />
                    Outline
                    <span className="text-xs font-normal text-muted-foreground tabular-nums">
                      {outline.length} sections
                    </span>
                  </button>
                </CollapsibleTrigger>
                <CollapsibleContent>
                  <nav
                    aria-label="Page outline"
                    className="border-t border-border/70 px-1.5 py-1.5 max-h-60 overflow-y-auto"
                  >
                    {outline.map((heading, idx) => (
                      <button
                        key={`${heading.text}-${idx}`}
                        type="button"
                        onClick={() => jumpToHeading(heading)}
                        className={`block w-full text-left rounded-md px-2 py-1 text-[13px] leading-snug cursor-pointer hover:bg-[var(--surface-hover)] hover:text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring/40 ${
                          heading.level === 3
                            ? "pl-6 text-muted-foreground"
                            : "text-foreground/90"
                        }`}
                      >
                        {heading.text}
                      </button>
                    ))}
                  </nav>
                </CollapsibleContent>
              </Collapsible>
            )}
            <article ref={articleRef} className="locker-prose">
              <ReactMarkdown
                remarkPlugins={[remarkGfm]}
                rehypePlugins={[rehypeHighlight]}
                urlTransform={safePageMarkdownUrlTransform}
                components={{
                  a: ({ href, children, ...props }) => {
                    const badge = resolveLinkBadge(href);
                    return (
                      <span className="inline-flex items-baseline gap-1">
                        <MarkdownLink
                          {...props}
                          href={badge?.resolvedHref ?? href}
                          onInterceptClick={
                            badge?.onClick
                              ? () => {
                                  badge.onClick?.();
                                  return true;
                                }
                              : undefined
                          }
                        >
                          {children}
                        </MarkdownLink>
                        {badge && (
                          <span className="inline-block px-1.5 py-0.5 rounded-sm bg-[var(--surface-sunken)] text-[11.5px] font-medium leading-none text-muted-foreground no-underline select-none">
                            {badge.label}
                          </span>
                        )}
                      </span>
                    );
                  },
                }}
              >
                {bodyMarkdown || "*No body content available.*"}
              </ReactMarkdown>
            </article>
          </>
        )}
      </div>
    </div>
  );
}
