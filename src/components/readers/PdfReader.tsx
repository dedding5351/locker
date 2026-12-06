import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FileText,
  FolderOpen,
  Maximize2,
  RefreshCw,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import type {
  PDFDocumentLoadingTask,
  PDFDocumentProxy,
  RenderTask,
} from "pdfjs-dist";
import { ipc, isTauriRuntime, normalizeIpcError } from "../../lib/ipc";
import { formatBytes } from "../../lib/aurora";
import { truncateMiddlePath } from "../../lib/format";
import { fileManagerName, revealInFileManagerLabel } from "../../lib/platform";
import { useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
import { Button, Separator } from "../ui";

export interface PdfReaderProps {
  title: string;
  assetUrl?: string | null;
  localPath?: string | null;
  sizeBytes?: number | null;
  extractedTextPreview?: string | null;
  downloadStatus?: string | null;
  errorMessage?: string | null;
  courseId?: number | null;
}

type ZoomMode = "fit" | "custom";
type PdfjsModule = typeof import("pdfjs-dist/legacy/build/pdf.mjs");

interface LoadedPdfState {
  url: string;
  doc: PDFDocumentProxy;
  pdfjs: PdfjsModule;
}

const PDF_TEXT_LAYER_STYLE_ID = "locker-pdf-text-layer-styles";

const PDF_TEXT_LAYER_CSS = `
.locker-pdf-text-layer {
  color-scheme: only light;
  position: absolute;
  text-align: initial;
  inset: 0;
  overflow: clip;
  opacity: 1;
  line-height: 1;
  letter-spacing: normal;
  word-spacing: normal;
  -webkit-text-size-adjust: none;
  text-size-adjust: none;
  forced-color-adjust: none;
  transform-origin: 0 0;
  caret-color: CanvasText;
  z-index: 2;
  --min-font-size: 1;
  --scale-round-x: 1px;
  --scale-round-y: 1px;
  --text-scale-factor: calc(var(--total-scale-factor, 1) * var(--min-font-size));
  --min-font-size-inv: calc(1 / var(--min-font-size));
}
.locker-pdf-text-layer span,
.locker-pdf-text-layer br {
  color: transparent;
  position: absolute;
  white-space: pre;
  cursor: text;
  transform-origin: 0% 0%;
  -webkit-user-select: text;
  user-select: text;
}
.locker-pdf-text-layer > :not(.markedContent),
.locker-pdf-text-layer .markedContent span:not(.markedContent) {
  z-index: 1;
  --font-height: 0;
  font-size: calc(var(--text-scale-factor) * var(--font-height));
  --scale-x: 1;
  --rotate: 0deg;
  transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--min-font-size-inv));
}
.locker-pdf-text-layer .markedContent {
  display: contents;
}
.locker-pdf-text-layer ::selection {
  background: rgba(37, 99, 235, 0.28);
  color: transparent;
}
.locker-pdf-text-layer br::selection {
  background: transparent;
}
.locker-pdf-text-layer .endOfContent {
  display: block;
  position: absolute;
  inset: 100% 0 0;
  z-index: 0;
  cursor: default;
  -webkit-user-select: none;
  user-select: none;
}
`;

function ensurePdfTextLayerStyles(): void {
  if (typeof document === "undefined") return;
  if (document.getElementById(PDF_TEXT_LAYER_STYLE_ID)) return;
  const style = document.createElement("style");
  style.id = PDF_TEXT_LAYER_STYLE_ID;
  style.textContent = PDF_TEXT_LAYER_CSS;
  document.head.appendChild(style);
}

function isEditableKeyboardTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return (
    tag === "INPUT" ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    target.isContentEditable
  );
}

export function PdfReader({
  title,
  assetUrl,
  localPath,
  sizeBytes,
  extractedTextPreview,
  downloadStatus,
  errorMessage,
  courseId,
}: PdfReaderProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const textLayerRef = useRef<HTMLDivElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const prevPageButtonRef = useRef<HTMLButtonElement | null>(null);
  const nextPageButtonRef = useRef<HTMLButtonElement | null>(null);
  const lastFitScaleRef = useRef<number>(1.0);
  const renderedWidthRef = useRef<number>(0);

  const [loadedPdf, setLoadedPdf] = useState<LoadedPdfState | null>(null);
  const [numPages, setNumPages] = useState<number>(1);
  const [pageNumber, setPageNumber] = useState<number>(1);
  const [zoomMode, setZoomMode] = useState<ZoomMode>("fit");
  const [scale, setScale] = useState<number>(1.0);
  const [docLoading, setDocLoading] = useState<boolean>(false);
  const [pageReady, setPageReady] = useState<boolean>(false);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [fitWidth, setFitWidth] = useState<number>(0);
  const [resyncing, setResyncing] = useState<boolean>(false);
  const showToast = useUiStore((s) => s.showToast);
  const setSyncDrawerOpen = useUiStore((s) => s.setSyncDrawerOpen);
  const refreshSyncStatus = useSyncStore((s) => s.refreshStatus);
  const refreshAutoStatus = useSyncStore((s) => s.refreshAutoStatus);

  useEffect(() => {
    ensurePdfTextLayerStyles();
  }, []);

  useEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const node = containerRef.current;
    if (!node) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const observer = new ResizeObserver((entries) => {
      const width = Math.round(
        entries[0]?.contentRect.width ?? node.clientWidth,
      );
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        if (Math.abs(width - renderedWidthRef.current) >= 2) {
          setFitWidth(width);
        }
      }, 80);
    });
    observer.observe(node);
    return () => {
      if (timer) clearTimeout(timer);
      observer.disconnect();
    };
  }, []);

  // Reset reader state when document source changes
  useEffect(() => {
    setPageNumber(1);
    setNumPages(1);
    setZoomMode("fit");
    setScale(1.0);
    setPageReady(false);
    setRenderError(null);
    lastFitScaleRef.current = 1.0;
  }, [assetUrl, localPath]);

  // Effect 1: Load and cache the PDFDocumentProxy once per assetUrl
  useEffect(() => {
    if (!assetUrl) {
      setLoadedPdf(null);
      setDocLoading(false);
      return;
    }

    let cancelled = false;
    let loadingTask: PDFDocumentLoadingTask | null = null;
    let loadedDoc: PDFDocumentProxy | null = null;

    async function loadPdfDocument() {
      setDocLoading(true);
      setPageReady(false);
      setRenderError(null);
      setLoadedPdf(null);

      try {
        const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
        pdfjs.GlobalWorkerOptions.workerSrc = new URL(
          "pdfjs-dist/legacy/build/pdf.worker.min.mjs",
          import.meta.url,
        ).toString();

        let docSource: { data: Uint8Array } | { url: string } = {
          url: assetUrl!,
        };
        if (
          typeof fetch === "function" &&
          (assetUrl!.startsWith("locker-asset://") ||
            assetUrl!.startsWith("http://locker-asset.localhost") ||
            assetUrl!.startsWith("https://locker-asset.localhost"))
        ) {
          const resp = await fetch(assetUrl!);
          if (!resp.ok) {
            throw new Error(`Failed to load local PDF (HTTP ${resp.status})`);
          }
          const buf = await resp.arrayBuffer();
          if (cancelled) return;
          docSource = { data: new Uint8Array(buf) };
        }

        const documentParams: NonNullable<
          Parameters<typeof pdfjs.getDocument>[0]
        > & { isEvalSupported?: boolean } = {
          ...docSource,
          isEvalSupported: false,
        };
        loadingTask = pdfjs.getDocument(documentParams);
        loadedDoc = await loadingTask.promise;
        if (cancelled) {
          void loadedDoc.cleanup();
          void loadingTask.destroy();
          return;
        }
        setNumPages(loadedDoc.numPages);
        setLoadedPdf({ url: assetUrl!, doc: loadedDoc, pdfjs });
      } catch (err) {
        if (!cancelled) {
          setRenderError(
            err instanceof Error
              ? err.message
              : "Could not render PDF preview inline.",
          );
        }
      } finally {
        if (!cancelled) setDocLoading(false);
      }
    }

    void loadPdfDocument();

    return () => {
      cancelled = true;
      if (loadedDoc) {
        void loadedDoc.cleanup();
      }
      if (loadingTask) {
        void loadingTask.destroy();
      }
    };
  }, [assetUrl]);

  const effectiveFitWidth = zoomMode === "fit" ? fitWidth : 0;

  // Effect 2: Render the current page canvas & selectable text layer from the cached PDFDocumentProxy
  useEffect(() => {
    if (!loadedPdf) return;
    const { doc, pdfjs } = loadedPdf;

    let cancelled = false;
    let renderTask: RenderTask | null = null;
    let textLayerInstance: InstanceType<PdfjsModule["TextLayer"]> | null = null;

    async function renderCurrentPage() {
      try {
        const safePage = Math.min(Math.max(1, pageNumber), doc.numPages);
        const page = await doc.getPage(safePage);
        if (cancelled) return;

        const baseViewport = page.getViewport({ scale: 1.0 });
        renderedWidthRef.current = containerRef.current?.clientWidth ?? 0;
        const containerWidth = containerRef.current?.clientWidth
          ? Math.max(240, containerRef.current.clientWidth - 48)
          : 640;
        const computedFitScale = containerWidth / baseViewport.width;
        lastFitScaleRef.current = computedFitScale;

        const effectiveScale = zoomMode === "fit" ? computedFitScale : scale;
        const viewport = page.getViewport({ scale: effectiveScale });

        const canvas = canvasRef.current;
        if (!canvas) return;
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          setRenderError("Canvas 2D context unavailable in this environment.");
          return;
        }
        const dpr =
          typeof window !== "undefined"
            ? Math.min(window.devicePixelRatio || 1, 3)
            : 1;
        canvas.width = Math.floor(viewport.width * dpr);
        canvas.height = Math.floor(viewport.height * dpr);
        canvas.style.width = `${Math.floor(viewport.width)}px`;
        canvas.style.height = `${Math.floor(viewport.height)}px`;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

        renderTask = page.render({ canvasContext: ctx, viewport, canvas });
        await renderTask.promise;
        if (cancelled) return;
        setPageReady(true);

        const textLayerEl = textLayerRef.current;
        if (
          textLayerEl &&
          typeof page.getTextContent === "function" &&
          typeof pdfjs.TextLayer === "function"
        ) {
          textLayerEl.replaceChildren();
          textLayerEl.style.setProperty(
            "--total-scale-factor",
            String(effectiveScale),
          );
          textLayerEl.style.setProperty("--scale-round-x", "1px");
          textLayerEl.style.setProperty("--scale-round-y", "1px");
          try {
            const textContent = await page.getTextContent();
            if (cancelled) return;
            textLayerInstance = new pdfjs.TextLayer({
              textContentSource: textContent,
              container: textLayerEl,
              viewport,
            });
            await textLayerInstance.render();
          } catch {
            // Text selection layer is best-effort; never fail canvas preview
          }
        }
      } catch (err) {
        if (cancelled) return;
        if (
          err &&
          typeof err === "object" &&
          "name" in err &&
          (err as { name?: string }).name === "RenderingCancelledException"
        ) {
          return;
        }
        setRenderError(
          err instanceof Error
            ? err.message
            : "Could not render PDF preview inline.",
        );
      }
    }

    void renderCurrentPage();

    return () => {
      cancelled = true;
      renderTask?.cancel();
      try {
        textLayerInstance?.cancel();
      } catch {
        // Ignore cancellation rejection from TextLayer
      }
    };
  }, [loadedPdf, pageNumber, scale, zoomMode, effectiveFitWidth]);

  function handleZoomStep(delta: number) {
    const baseScale = zoomMode === "fit" ? lastFitScaleRef.current : scale;
    const nextScale = Math.min(
      2.5,
      Math.max(0.25, Number((baseScale + delta).toFixed(2))),
    );
    setZoomMode("custom");
    setScale(nextScale);
  }

  function stepPage(delta: -1 | 1, sourceButton?: "prev" | "next") {
    const nextPage = Math.min(numPages, Math.max(1, pageNumber + delta));
    const activeEl =
      typeof document !== "undefined" ? document.activeElement : null;
    const prevWillDisable =
      nextPage <= 1 &&
      (sourceButton === "prev" || activeEl === prevPageButtonRef.current);
    const nextWillDisable =
      nextPage >= numPages &&
      (sourceButton === "next" || activeEl === nextPageButtonRef.current);
    if (prevWillDisable || nextWillDisable) {
      containerRef.current?.focus({ preventScroll: true });
    }
    setPageNumber(nextPage);
  }

  function handleKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    if (isEditableKeyboardTarget(event.target)) return;
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      stepPage(-1);
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      stepPage(1);
    }
  }

  async function handleOpenDefault() {
    if (!localPath) return;
    try {
      await ipc.vaultOpenInDefaultApp(localPath);
      showToast("Opened PDF in default application.", "info");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    }
  }

  async function handleReveal() {
    if (!localPath) return;
    try {
      await ipc.vaultRevealInOs(localPath);
      showToast(`Revealed PDF in ${fileManagerName()}.`, "info");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    }
  }

  async function handleResyncCourse() {
    if (courseId == null || resyncing) return;
    setResyncing(true);
    try {
      await ipc.syncStart([courseId]);
      await Promise.all([refreshSyncStatus(), refreshAutoStatus()]);
      setSyncDrawerOpen(true);
      showToast(
        "Course sync started to retry downloading missing files.",
        "info",
      );
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setResyncing(false);
    }
  }

  const normalizedDownloadStatus = downloadStatus?.trim().toLowerCase() ?? null;
  const trimmedDownloadError = errorMessage?.trim() || null;
  const isDownloadFailed =
    !assetUrl &&
    (normalizedDownloadStatus === "failed" || Boolean(trimmedDownloadError));
  const isDownloadPending =
    !assetUrl &&
    !isDownloadFailed &&
    (normalizedDownloadStatus === "pending" ||
      normalizedDownloadStatus === "skipped");
  const isDesktopMissingLocalCopy =
    !assetUrl && !isDownloadFailed && !isDownloadPending && isTauriRuntime();
  const showSyncRecoveryActions =
    !assetUrl &&
    (isDownloadFailed || isDownloadPending || isDesktopMissingLocalCopy);
  const visibleError = renderError ?? (!assetUrl ? trimmedDownloadError : null);

  return (
    <div
      className="flex flex-col h-full bg-background"
      onKeyDown={handleKeyDown}
    >
      {/* Sleek Neutral PDF Toolbar */}
      <div className="px-3.5 py-2 border-b border-border bg-[var(--surface-sunken)] flex flex-wrap items-center justify-between gap-2 shrink-0">
        <div className="flex items-center gap-1">
          <Button
            ref={prevPageButtonRef}
            size="icon-sm"
            variant="ghost"
            className="size-7"
            aria-label="Previous page"
            disabled={pageNumber <= 1}
            onClick={() => stepPage(-1, "prev")}
          >
            <ChevronLeft className="size-3.5" />
          </Button>
          <span className="text-xs tabular-nums text-muted-foreground px-1">
            {pageNumber} / {numPages}
          </span>
          <Button
            ref={nextPageButtonRef}
            size="icon-sm"
            variant="ghost"
            className="size-7"
            aria-label="Next page"
            disabled={pageNumber >= numPages}
            onClick={() => stepPage(1, "next")}
          >
            <ChevronRight className="size-3.5" />
          </Button>

          <Separator orientation="vertical" className="h-4 mx-1" />

          <Button
            size="icon-sm"
            variant="ghost"
            className="size-7"
            aria-label="Zoom out"
            onClick={() => handleZoomStep(-0.15)}
          >
            <ZoomOut className="size-3.5" />
          </Button>
          <Button
            size="xs"
            variant={zoomMode === "fit" ? "secondary" : "ghost"}
            onClick={() => setZoomMode("fit")}
          >
            <Maximize2 className="size-3" />
            Fit
          </Button>
          <Button
            size="xs"
            variant={
              zoomMode === "custom" && scale === 1 ? "secondary" : "ghost"
            }
            className="tabular-nums"
            onClick={() => {
              setZoomMode("custom");
              setScale(1.0);
            }}
          >
            {zoomMode === "custom" ? `${Math.round(scale * 100)}%` : "100%"}
          </Button>
          <Button
            size="icon-sm"
            variant="ghost"
            className="size-7"
            aria-label="Zoom in"
            onClick={() => handleZoomStep(0.15)}
          >
            <ZoomIn className="size-3.5" />
          </Button>
        </div>

        <div className="flex items-center gap-1.5">
          {localPath && (
            <>
              <Button
                size="xs"
                variant="secondary"
                onClick={() => void handleOpenDefault()}
              >
                <ExternalLink className="size-3" />
                Open in App
              </Button>
              <Button
                size="xs"
                variant="outline"
                onClick={() => void handleReveal()}
              >
                <FolderOpen className="size-3" />
                {fileManagerName()}
              </Button>
            </>
          )}
        </div>
      </div>

      {/* PDF Viewport */}
      <div
        ref={containerRef}
        tabIndex={0}
        role="region"
        aria-label={`${title} PDF viewer. Use left and right arrow keys to change pages.`}
        className="flex-1 overflow-auto bg-[var(--surface-sunken)] p-5 outline-none focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:ring-inset"
      >
        {assetUrl && !renderError ? (
          <div
            className={`relative mx-auto w-fit shrink-0 bg-white rounded-md shadow-sm border border-border overflow-hidden ${!pageReady ? "min-w-[240px] min-h-[320px]" : ""}`}
          >
            {(docLoading || !pageReady) && (
              <div
                data-testid="pdf-loading-overlay"
                className="absolute inset-0 z-10 flex items-center justify-center bg-background/80 text-xs text-muted-foreground"
              >
                Rendering PDF page…
              </div>
            )}
            <canvas ref={canvasRef} className="block" />
            <div
              ref={textLayerRef}
              data-testid="pdf-text-layer"
              className="locker-pdf-text-layer textLayer"
            />
          </div>
        ) : (
          <div className="mx-auto w-full max-w-xl rounded-xl bg-card p-5 space-y-3.5">
            <div className="space-y-1.5">
              <h2 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground break-words">
                {title}
              </h2>
              <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground tabular-nums">
                {isDownloadFailed || Boolean(renderError) ? (
                  <AlertTriangle
                    className="size-3.5 text-[var(--status-error)] shrink-0"
                    aria-hidden="true"
                  />
                ) : (
                  <FileText
                    className="size-3.5 text-muted-foreground shrink-0"
                    aria-hidden="true"
                  />
                )}
                {isDownloadFailed ? (
                  <span className="font-medium text-[var(--status-error)]">
                    Download failed
                  </span>
                ) : isDownloadPending ? (
                  <span className="font-medium text-secondary-foreground">
                    {normalizedDownloadStatus === "skipped"
                      ? "Skipped"
                      : "Not downloaded"}
                  </span>
                ) : (
                  <span className="font-medium text-secondary-foreground">
                    PDF
                  </span>
                )}
                {sizeBytes != null && (
                  <>
                    <span
                      aria-hidden="true"
                      className="text-muted-foreground/50"
                    >
                      ·
                    </span>
                    <span>{formatBytes(sizeBytes)}</span>
                  </>
                )}
                {localPath && (
                  <>
                    <span
                      aria-hidden="true"
                      className="text-muted-foreground/50"
                    >
                      ·
                    </span>
                    <span title={localPath}>
                      {truncateMiddlePath(localPath, 60)}
                    </span>
                  </>
                )}
              </div>
            </div>

            {visibleError && (
              <p
                data-testid="pdf-error-message"
                className="rounded-lg bg-[var(--status-error-bg)] px-3 py-2 text-xs text-[var(--status-error)] break-words"
              >
                {visibleError}
              </p>
            )}

            {extractedTextPreview && (
              <div className="rounded-lg bg-[var(--surface-sunken)] p-3.5">
                <p className="text-xs font-medium text-muted-foreground mb-1.5">
                  Indexed text excerpt
                </p>
                <p className="text-xs text-foreground/85 leading-relaxed whitespace-pre-wrap">
                  {extractedTextPreview}
                </p>
              </div>
            )}

            {!assetUrl && (
              <p className="text-[13px] text-muted-foreground leading-relaxed">
                {isDownloadFailed ? (
                  "This PDF failed to download during sync, so no local copy is stored in your vault yet. Re-sync the course to retry downloading it."
                ) : isDownloadPending ? (
                  "This PDF hasn't been downloaded to your local vault yet. Sync the course to archive a local copy for inline preview."
                ) : isDesktopMissingLocalCopy ? (
                  "No local copy of this PDF is stored in your vault yet. Re-sync the course to download it for inline preview."
                ) : (
                  <>
                    Inline PDF.js canvas rendering activates automatically when
                    backed by a local{" "}
                    <code className="font-mono text-xs">locker-asset://</code>{" "}
                    PDF stream in the Tauri desktop app.
                  </>
                )}
              </p>
            )}

            {showSyncRecoveryActions && (
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                {courseId != null && (
                  <Button
                    size="sm"
                    variant="default"
                    disabled={resyncing}
                    onClick={() => void handleResyncCourse()}
                  >
                    <RefreshCw
                      className={`size-3.5 ${resyncing ? "animate-spin" : ""}`}
                    />
                    {resyncing
                      ? "Starting Sync…"
                      : isDownloadFailed
                        ? "Retry Course Sync"
                        : "Sync Course"}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => setSyncDrawerOpen(true)}
                >
                  Open Sync Center
                </Button>
              </div>
            )}

            {localPath && (
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                <Button
                  size="sm"
                  variant="default"
                  onClick={() => void handleOpenDefault()}
                >
                  <ExternalLink className="size-3.5" />
                  Open in Default App
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => void handleReveal()}
                >
                  <FolderOpen className="size-3.5" />
                  {revealInFileManagerLabel()}
                </Button>
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
