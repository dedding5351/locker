import { useState } from "react";
import {
  ExternalLink,
  FileSpreadsheet,
  FileText,
  FolderOpen,
  Image as ImageIcon,
  Music,
  Presentation,
  RotateCcw,
  Video,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import {
  classifyFileKind,
  formatBytes,
  getFileExtension,
} from "../../lib/aurora";
import { truncateMiddlePath } from "../../lib/format";
import { fileManagerName, revealInFileManagerLabel } from "../../lib/platform";
import { useUiStore } from "../../stores/ui-store";
import { Button, Card } from "../ui";

export interface MediaViewerProps {
  title: string;
  filename?: string | null;
  contentType?: string | null;
  sizeBytes?: number | null;
  localPath?: string | null;
  assetUrl?: string | null;
}

export function MediaViewer({
  title,
  filename,
  contentType,
  sizeBytes,
  localPath,
  assetUrl,
}: MediaViewerProps) {
  const [zoom, setZoom] = useState(1);
  const showToast = useUiStore((s) => s.showToast);

  const kind = classifyFileKind(contentType, filename ?? localPath);
  const ext = getFileExtension(filename ?? localPath).toUpperCase();

  async function handleOpenDefault() {
    if (!localPath) return;
    try {
      await ipc.vaultOpenInDefaultApp(localPath);
      showToast(`Opened ${title} in default app.`, "info");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    }
  }

  async function handleReveal() {
    if (!localPath) return;
    try {
      await ipc.vaultRevealInOs(localPath);
      showToast(`Revealed file in ${fileManagerName()}.`, "info");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    }
  }

  if (kind === "image" && assetUrl) {
    return (
      <div className="flex flex-col h-full bg-background">
        <div className="px-3.5 py-2 border-b border-border bg-[var(--surface-sunken)] flex items-center justify-between gap-2">
          <div className="flex items-center gap-1">
            <Button
              size="icon-sm"
              variant="ghost"
              className="size-7"
              aria-label="Zoom out"
              onClick={() => setZoom((z) => Math.max(0.25, z - 0.25))}
            >
              <ZoomOut className="size-3.5" />
            </Button>
            <span className="text-xs tabular-nums text-muted-foreground px-1">
              {Math.round(zoom * 100)}%
            </span>
            <Button
              size="icon-sm"
              variant="ghost"
              className="size-7"
              aria-label="Zoom in"
              onClick={() => setZoom((z) => Math.min(3, z + 0.25))}
            >
              <ZoomIn className="size-3.5" />
            </Button>
            <Button size="xs" variant="ghost" onClick={() => setZoom(1)}>
              <RotateCcw className="size-3" />
              Reset
            </Button>
          </div>
          {localPath && (
            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant="secondary"
                onClick={() => void handleOpenDefault()}
              >
                <ExternalLink className="size-3" />
                Open
              </Button>
              <Button
                size="xs"
                variant="outline"
                onClick={() => void handleReveal()}
              >
                <FolderOpen className="size-3" />
                {fileManagerName()}
              </Button>
            </div>
          )}
        </div>
        <div className="flex-1 overflow-auto bg-[var(--surface-sunken)] p-6 flex items-center justify-center">
          <img
            src={assetUrl}
            alt={title}
            style={{ transform: `scale(${zoom})`, transformOrigin: "center" }}
            className="max-w-full max-h-full rounded-lg border border-border shadow-sm transition-transform duration-150 ease-[var(--ease-out-quart)] motion-reduce:transition-none"
          />
        </div>
      </div>
    );
  }

  if (kind === "video" && assetUrl) {
    return (
      <div className="flex flex-col h-full bg-background p-5 space-y-4">
        <video
          controls
          src={assetUrl}
          className="w-full max-h-[65vh] rounded-lg bg-black border border-border"
        />
        <div className="flex items-center justify-between gap-3">
          <div>
            <p className="text-sm font-semibold text-foreground">{title}</p>
            {sizeBytes != null && (
              <p className="text-xs text-muted-foreground tabular-nums">
                {formatBytes(sizeBytes)}
              </p>
            )}
          </div>
          {localPath && (
            <Button
              size="sm"
              variant="outline"
              onClick={() => void handleReveal()}
            >
              <FolderOpen className="size-3.5" />
              {revealInFileManagerLabel()}
            </Button>
          )}
        </div>
      </div>
    );
  }

  if (kind === "audio" && assetUrl) {
    return (
      <div className="p-5 max-w-xl mx-auto">
        <Card className="p-5 space-y-4">
          <div className="space-y-1">
            <h2 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground truncate">
              {title}
            </h2>
            <p className="flex items-center gap-1.5 text-xs text-muted-foreground tabular-nums">
              <Music className="size-3.5 shrink-0" aria-hidden="true" />
              <span>Audio recording</span>
              {sizeBytes != null && (
                <>
                  <span aria-hidden="true" className="text-muted-foreground/50">
                    ·
                  </span>
                  <span>{formatBytes(sizeBytes)}</span>
                </>
              )}
            </p>
          </div>
          <audio controls src={assetUrl} className="w-full" />
        </Card>
      </div>
    );
  }

  const Icon =
    ext === "PPTX" || ext === "PPT"
      ? Presentation
      : ext === "XLSX" || ext === "XLS"
        ? FileSpreadsheet
        : kind === "image"
          ? ImageIcon
          : kind === "video"
            ? Video
            : FileText;

  return (
    <div className="p-5 max-w-xl mx-auto">
      <Card className="p-5 space-y-4">
        <div className="space-y-1.5">
          <h2 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground break-words">
            {title}
          </h2>
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground tabular-nums">
            <Icon className="size-3.5 shrink-0" aria-hidden="true" />
            <span className="font-medium text-secondary-foreground">
              {ext || "File"}
            </span>
            {sizeBytes != null && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span>{formatBytes(sizeBytes)}</span>
              </>
            )}
            {localPath && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span title={localPath}>
                  {truncateMiddlePath(localPath, 60)}
                </span>
              </>
            )}
          </div>
        </div>

        <p className="text-[13.5px] text-muted-foreground leading-relaxed">
          {kind === "office"
            ? "This Office document is stored locally in your vault and indexed for full-text search. Open it in Keynote, PowerPoint, Word, Pages, or Excel directly from Locker."
            : "This file is archived safely in your local vault."}
        </p>

        {localPath && (
          <div className="flex flex-wrap items-center gap-2">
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
      </Card>
    </div>
  );
}
