import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Check,
  Code2,
  Copy,
  ExternalLink,
  FolderOpen,
  Info,
  Table2,
} from "lucide-react";
import { hljs } from "../../lib/hljs";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import { formatBytes, getFileExtension } from "../../lib/aurora";
import { fileManagerName } from "../../lib/platform";
import { useUiStore } from "../../stores/ui-store";
import { Badge, Button, Skeleton, Tabs, TabsList, TabsTrigger } from "../ui";
import { MarkdownLink } from "./MarkdownLink";

export interface CodeMarkdownReaderProps {
  title: string;
  localPath: string;
  contentType?: string | null;
}

export const MAX_CSV_PREVIEW_ROWS = 200;

export interface ParsedDelimitedTable {
  headers: string[];
  rows: string[][];
  totalDataRows: number;
  truncated: boolean;
}

/**
 * RFC-4180 compliant CSV/TSV parser supporting quoted fields containing
 * delimiters, embedded newlines, and escaped double-quotes (`""`).
 */
export function parseRfc4180Delimited(
  raw: string,
  delimiter: string,
): string[][] {
  const input = raw.replace(/^\uFEFF/, "");
  if (!input.trim()) return [];

  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;
  let i = 0;

  while (i < input.length) {
    const ch = input[i];

    if (inQuotes) {
      if (ch === '"') {
        if (input[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }

    if (ch === '"' && field.length === 0) {
      inQuotes = true;
      i += 1;
      continue;
    }

    if (ch === delimiter) {
      row.push(field.trim());
      field = "";
      i += 1;
      continue;
    }

    if (ch === "\r" || ch === "\n") {
      row.push(field.trim());
      field = "";
      if (row.some((c) => c.length > 0)) {
        rows.push(row);
      }
      row = [];
      if (ch === "\r" && input[i + 1] === "\n") {
        i += 2;
      } else {
        i += 1;
      }
      continue;
    }

    field += ch;
    i += 1;
  }

  if (field.length > 0 || row.length > 0) {
    row.push(field.trim());
    if (row.some((c) => c.length > 0)) {
      rows.push(row);
    }
  }

  return rows;
}

function parseNumericCell(value: string): number | null {
  const cleaned = value.trim().replace(/,/g, "").replace(/%$/, "");
  if (!cleaned) return null;
  if (!/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(cleaned)) {
    return null;
  }
  const n = Number(cleaned);
  return Number.isFinite(n) ? n : null;
}

function compareCsvCells(aRaw: string, bRaw: string): number {
  const a = aRaw.trim();
  const b = bRaw.trim();
  if (!a && !b) return 0;
  if (!a) return 1;
  if (!b) return -1;

  const numA = parseNumericCell(a);
  const numB = parseNumericCell(b);
  if (numA !== null && numB !== null) {
    return numA - numB;
  }
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
}

interface IpynbCell {
  cell_type: "markdown" | "code" | string;
  source?: string[] | string;
}

export function CodeMarkdownReader({
  title,
  localPath,
}: CodeMarkdownReaderProps) {
  const ext = getFileExtension(localPath);
  const isMarkdown = ext === "md" || ext === "markdown";
  const isCsv = ext === "csv" || ext === "tsv";
  const isIpynb = ext === "ipynb";
  const isJson = ext === "json";

  const [viewMode, setViewMode] = useState<"formatted" | "raw">("formatted");
  const [copied, setCopied] = useState(false);
  const [csvSort, setCsvSort] = useState<{
    columnIndex: number;
    direction: "asc" | "desc";
  } | null>(null);
  const showToast = useUiStore((s) => s.showToast);

  const { data, isLoading } = useQuery({
    queryKey: ["text-file", localPath],
    queryFn: () => ipc.libraryReadTextFile(localPath),
  });

  const rawContent = data?.content ?? "";

  const highlightedHtml = useMemo(() => {
    if (!rawContent) return "";
    let textToHighlight = rawContent;
    if (isJson && viewMode === "formatted") {
      try {
        textToHighlight = JSON.stringify(JSON.parse(rawContent), null, 2);
      } catch {
        // Keep raw if invalid JSON
      }
    }
    const lang = data?.language ?? ext;
    if (lang && hljs.getLanguage(lang)) {
      return hljs.highlight(textToHighlight, { language: lang }).value;
    }
    return hljs.highlightAuto(textToHighlight).value;
  }, [rawContent, data?.language, ext, isJson, viewMode]);

  const parsedCsv = useMemo<ParsedDelimitedTable | null>(() => {
    if (!isCsv || !rawContent) return null;
    const allRows = parseRfc4180Delimited(
      rawContent,
      ext === "tsv" ? "\t" : ",",
    );
    if (allRows.length === 0) return null;
    const headers = allRows[0];
    const dataRows = allRows.slice(1).map((r) => {
      if (r.length >= headers.length) return r;
      return [...r, ...Array<string>(headers.length - r.length).fill("")];
    });
    return {
      headers,
      rows: dataRows,
      totalDataRows: dataRows.length,
      truncated: dataRows.length > MAX_CSV_PREVIEW_ROWS,
    };
  }, [isCsv, rawContent, ext]);

  const visibleCsvRows = useMemo(() => {
    if (!parsedCsv) return [];
    const base = [...parsedCsv.rows];
    if (csvSort) {
      const { columnIndex, direction } = csvSort;
      const mult = direction === "asc" ? 1 : -1;
      base.sort((a, b) => {
        const va = a[columnIndex] ?? "";
        const vb = b[columnIndex] ?? "";
        if (!va.trim() && !vb.trim()) return 0;
        if (!va.trim()) return 1;
        if (!vb.trim()) return -1;
        return compareCsvCells(va, vb) * mult;
      });
    }
    return base.slice(0, MAX_CSV_PREVIEW_ROWS);
  }, [parsedCsv, csvSort]);

  function toggleCsvSort(columnIndex: number) {
    setCsvSort((prev) => {
      if (!prev || prev.columnIndex !== columnIndex) {
        return { columnIndex, direction: "asc" };
      }
      if (prev.direction === "asc") {
        return { columnIndex, direction: "desc" };
      }
      return null;
    });
  }

  const notebookCells = useMemo<IpynbCell[] | null>(() => {
    if (!isIpynb || !rawContent) return null;
    try {
      const parsed = JSON.parse(rawContent) as { cells?: IpynbCell[] };
      return Array.isArray(parsed.cells) ? parsed.cells : null;
    } catch {
      return null;
    }
  }, [isIpynb, rawContent]);

  async function handleCopy() {
    if (!rawContent) return;
    try {
      await navigator.clipboard.writeText(rawContent);
      setCopied(true);
      showToast(`Copied ${title} to clipboard.`, "success");
      setTimeout(() => setCopied(false), 1800);
    } catch {
      showToast("Clipboard unavailable.", "warning");
    }
  }

  return (
    <div className="flex flex-col h-full bg-background">
      {/* Filename & Language Toolbar */}
      <div className="px-4 py-2 border-b border-border bg-[var(--surface-sunken)] flex flex-wrap items-center justify-between gap-2 shrink-0">
        <div className="flex items-center gap-2 min-w-0">
          <Badge variant="outline">
            {(data?.language || ext || "text").toUpperCase()}
          </Badge>
          {data && (
            <span className="text-xs text-muted-foreground tabular-nums">
              {formatBytes(data.sizeBytes)}
            </span>
          )}
          {(isMarkdown || isCsv || isIpynb) && (
            <Tabs
              value={viewMode}
              onValueChange={(v) => setViewMode(v as "formatted" | "raw")}
            >
              <TabsList variant="segmented" aria-label="Text file view mode">
                <TabsTrigger value="formatted">
                  {isCsv ? (
                    <Table2 className="size-3" />
                  ) : (
                    <Code2 className="size-3" />
                  )}
                  {isCsv ? "Table" : "Rendered"}
                </TabsTrigger>
                <TabsTrigger value="raw">Source</TabsTrigger>
              </TabsList>
            </Tabs>
          )}
        </div>

        <div className="flex items-center gap-1.5">
          <Button size="xs" variant="ghost" onClick={() => void handleCopy()}>
            {copied ? (
              <Check className="size-3 text-[var(--status-success)]" />
            ) : (
              <Copy className="size-3" />
            )}
            {copied ? "Copied" : "Copy"}
          </Button>
          <Button
            size="xs"
            variant="secondary"
            onClick={() => {
              void ipc
                .vaultOpenInDefaultApp(localPath)
                .then(() =>
                  showToast(`Opened ${title} in default app.`, "info"),
                )
                .catch((err) =>
                  showToast(normalizeIpcError(err).message, "error"),
                );
            }}
          >
            <ExternalLink className="size-3" />
            Open in App
          </Button>
          <Button
            size="xs"
            variant="outline"
            onClick={() => {
              void ipc
                .vaultRevealInOs(localPath)
                .then(() =>
                  showToast(`Revealed file in ${fileManagerName()}.`, "info"),
                )
                .catch((err) =>
                  showToast(normalizeIpcError(err).message, "error"),
                );
            }}
          >
            <FolderOpen className="size-3" />
            {fileManagerName()}
          </Button>
        </div>
      </div>

      {/* Body */}
      <div className="flex-1 overflow-auto p-5">
        {isLoading ? (
          <div className="space-y-3">
            <Skeleton className="h-5 w-48" />
            <Skeleton className="h-64 w-full" />
          </div>
        ) : isMarkdown && viewMode === "formatted" ? (
          <article className="locker-prose">
            <ReactMarkdown
              remarkPlugins={[remarkGfm]}
              rehypePlugins={[rehypeHighlight]}
              components={{ a: MarkdownLink }}
            >
              {rawContent}
            </ReactMarkdown>
          </article>
        ) : isCsv && viewMode === "formatted" && parsedCsv ? (
          <div className="space-y-2.5">
            {parsedCsv.truncated && (
              <div
                data-testid="csv-truncation-notice"
                role="status"
                className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--status-info-border)] bg-[var(--status-info-bg)]/65 px-3 py-2 text-xs text-foreground"
              >
                <span className="inline-flex items-center gap-1.5">
                  <Info className="size-3.5 shrink-0 text-[var(--status-info)]" />
                  Showing first {MAX_CSV_PREVIEW_ROWS} of{" "}
                  {parsedCsv.totalDataRows.toLocaleString()} rows. Switch to
                  Source or open in default app to inspect all rows.
                </span>
              </div>
            )}
            <div className="overflow-x-auto rounded-lg border border-border">
              <table className="w-full text-xs border-collapse">
                <thead>
                  <tr className="bg-[var(--surface-sunken)]">
                    {parsedCsv.headers.map((col, idx) => {
                      const isSorted = csvSort?.columnIndex === idx;
                      const ariaSort = isSorted
                        ? csvSort.direction === "asc"
                          ? "ascending"
                          : "descending"
                        : "none";
                      return (
                        <th
                          key={idx}
                          aria-sort={ariaSort}
                          className="text-left font-semibold text-foreground border-b border-border p-0"
                        >
                          <button
                            type="button"
                            onClick={() => toggleCsvSort(idx)}
                            className="w-full flex items-center justify-between gap-1.5 px-3 py-2 text-left hover:bg-[var(--surface-hover)] cursor-pointer transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:ring-inset"
                          >
                            <span className="truncate">{col}</span>
                            {isSorted ? (
                              csvSort.direction === "asc" ? (
                                <ArrowUp className="size-3 shrink-0 text-primary" />
                              ) : (
                                <ArrowDown className="size-3 shrink-0 text-primary" />
                              )
                            ) : (
                              <ArrowUpDown className="size-3 shrink-0 text-muted-foreground/60" />
                            )}
                          </button>
                        </th>
                      );
                    })}
                  </tr>
                </thead>
                <tbody>
                  {visibleCsvRows.map((row, rIdx) => (
                    <tr
                      key={rIdx}
                      className="border-b border-border last:border-b-0 hover:bg-[var(--surface-hover)]"
                    >
                      {row.map((cell, cIdx) => (
                        <td
                          key={cIdx}
                          className="px-3 py-2 text-muted-foreground tabular-nums"
                        >
                          {cell}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        ) : isIpynb && viewMode === "formatted" && notebookCells ? (
          <div className="space-y-4 max-w-3xl">
            {notebookCells.map((cell, idx) => {
              const src = Array.isArray(cell.source)
                ? cell.source.join("")
                : (cell.source ?? "");
              if (cell.cell_type === "markdown") {
                return (
                  <div key={idx} className="locker-prose">
                    <ReactMarkdown
                      remarkPlugins={[remarkGfm]}
                      components={{ a: MarkdownLink }}
                    >
                      {src}
                    </ReactMarkdown>
                  </div>
                );
              }
              const codeHtml = hljs.getLanguage("python")
                ? hljs.highlight(src, { language: "python" }).value
                : hljs.highlightAuto(src).value;
              return (
                <div
                  key={idx}
                  className="rounded-lg border border-[var(--code-border)] bg-[var(--code-bg)] p-3.5 overflow-x-auto"
                >
                  <p className="text-xs font-mono text-muted-foreground mb-1.5">
                    In [{idx + 1}]:
                  </p>
                  <pre className="m-0 text-xs font-mono leading-relaxed">
                    <code
                      className="hljs"
                      dangerouslySetInnerHTML={{ __html: codeHtml }}
                    />
                  </pre>
                </div>
              );
            })}
          </div>
        ) : (
          <div className="rounded-lg border border-[var(--code-border)] bg-[var(--code-bg)] overflow-x-auto">
            <pre className="m-0 p-4 text-[12.5px] font-mono leading-relaxed">
              <code
                className="hljs"
                dangerouslySetInnerHTML={{ __html: highlightedHtml }}
              />
            </pre>
          </div>
        )}
      </div>
    </div>
  );
}
