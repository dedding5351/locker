import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import ReactMarkdown, {
  defaultUrlTransform,
  type Components,
} from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  ArrowRight,
  Check,
  Copy,
  Download,
  ExternalLink,
  FileCheck2,
  Package,
  Sparkles,
} from "lucide-react";
import { toast } from "sonner";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import { formatBytes, formatDate } from "../../lib/aurora";
import {
  computeSnoozeUntil,
  normalizeVersionString,
  useUpdateStore,
} from "../../stores/update-store";
import { MarkdownLink } from "../readers/MarkdownLink";
import {
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "../ui";
import { UnsignedUpdateGuidance } from "./UnsignedUpdateGuidance";

function formatSha256Preview(hash: string): string {
  const trimmed = hash.trim();
  if (trimmed.length <= 24) return trimmed;
  return `${trimmed.slice(0, 12)}…${trimmed.slice(-8)}`;
}

export function UpdateModal() {
  const queryClient = useQueryClient();
  const modalOpen = useUpdateStore((s) => s.modalOpen);
  const closeModal = useUpdateStore((s) => s.closeModal);
  const release = useUpdateStore((s) => s.release);
  const appInfo = useUpdateStore((s) => s.appInfo);

  const [copiedSha, setCopiedSha] = useState(false);
  const [actionBusy, setActionBusy] = useState<"skip" | "snooze" | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    },
    [],
  );

  useEffect(() => {
    setCopiedSha(false);
  }, [release?.version, modalOpen]);

  const markdownComponents = useMemo<Components>(
    () => ({
      a: ({ node: _node, ...props }) => <MarkdownLink {...props} />,
    }),
    [],
  );

  if (!release) {
    return null;
  }

  const currentVersion = normalizeVersionString(appInfo?.version) ?? "0.1.0";
  const nextVersion =
    normalizeVersionString(release.version) ?? release.version;
  const platformLabel = appInfo?.platformLabel ?? "your device";
  const recommendedAsset = release.recommendedAsset;
  const publishedLabel = release.publishedAt
    ? formatDate(release.publishedAt)
    : null;
  const trimmedNotes = release.notes.trim();

  async function handleCopySha256(hash: string) {
    try {
      await navigator.clipboard?.writeText(hash);
      setCopiedSha(true);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopiedSha(false), 2000);
    } catch {
      toast.error("Couldn't copy SHA-256 checksum to clipboard.");
    }
  }

  async function handleSkipVersion() {
    if (!release) return;
    setActionBusy("skip");
    try {
      await ipc.vaultUpdateSettings({
        skippedUpdateVersion: nextVersion,
        updateSnoozedUntil: null,
      });
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
      closeModal();
      toast.info(`Skipped Locker v${nextVersion}`, {
        description:
          "You won't be reminded about this version automatically. You can still download it anytime in Settings.",
      });
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setActionBusy(null);
    }
  }

  async function handleRemindLater() {
    if (!release) return;
    setActionBusy("snooze");
    try {
      const snoozeUntil = computeSnoozeUntil(7);
      await ipc.vaultUpdateSettings({ updateSnoozedUntil: snoozeUntil });
      await queryClient.invalidateQueries({ queryKey: ["vault-settings"] });
      closeModal();
      toast.info(`We'll remind you about Locker v${nextVersion} in 7 days.`);
    } catch (err) {
      toast.error(normalizeIpcError(err).message);
    } finally {
      setActionBusy(null);
    }
  }

  function handlePrimaryDownload() {
    const targetUrl = recommendedAsset?.url ?? release?.releaseUrl;
    if (!targetUrl) return;
    void openExternalUrl(targetUrl);
  }

  return (
    <Dialog
      open={modalOpen}
      onOpenChange={(open) => {
        if (!open) closeModal();
      }}
    >
      <DialogContent
        data-testid="update-available-modal"
        className="max-w-2xl max-h-[86vh] flex flex-col gap-4 overflow-hidden"
      >
        <DialogHeader className="shrink-0 space-y-2">
          <div className="flex flex-wrap items-center gap-2">
            <Badge
              variant="info"
              data-testid="update-version-transition"
              className="font-mono tabular-nums px-2.5 py-0.5"
            >
              <Sparkles className="size-3" aria-hidden="true" />
              <span>v{currentVersion}</span>
              <ArrowRight className="size-3 opacity-75" aria-hidden="true" />
              <span>v{nextVersion}</span>
            </Badge>
            {release.isPrerelease && (
              <Badge
                variant="warning"
                data-testid="update-prerelease-badge"
                className="text-[11px]"
              >
                Pre-release
              </Badge>
            )}
            {publishedLabel && (
              <span className="text-xs text-muted-foreground">
                Released {publishedLabel}
              </span>
            )}
          </div>
          <DialogTitle className="text-[17px] tracking-[-0.02em]">
            {release.name || `Locker v${nextVersion}`}
          </DialogTitle>
          <DialogDescription>
            A new version of Locker is ready to download from GitHub Releases.
            Updates never install automatically.
          </DialogDescription>
        </DialogHeader>

        {/* Scrollable body */}
        <div className="min-h-0 flex-1 overflow-y-auto pr-1 space-y-4">
          {/* What's New release notes */}
          <section aria-label="Release notes" className="space-y-1.5">
            <div className="flex items-center justify-between gap-2">
              <h3 className="text-xs font-semibold text-muted-foreground">
                What&apos;s New
              </h3>
              <button
                type="button"
                onClick={() => void openExternalUrl(release.releaseUrl)}
                className="inline-flex items-center gap-1 text-xs font-medium text-primary hover:underline cursor-pointer"
              >
                View on GitHub
                <ExternalLink className="size-3" aria-hidden="true" />
              </button>
            </div>
            <div
              data-testid="update-release-notes"
              className="max-h-52 overflow-y-auto rounded-lg border border-border bg-[var(--surface-sunken)]/60 px-4 py-3"
            >
              {trimmedNotes ? (
                <div className="locker-prose text-[13.5px] max-w-none">
                  <ReactMarkdown
                    remarkPlugins={[remarkGfm]}
                    urlTransform={defaultUrlTransform}
                    components={markdownComponents}
                  >
                    {trimmedNotes}
                  </ReactMarkdown>
                </div>
              ) : (
                <p className="text-[13.5px] text-muted-foreground">
                  View the release page on GitHub for the full list of changes
                  and improvements.
                </p>
              )}
            </div>
          </section>

          {/* OS-matched Download Card */}
          <section
            aria-label="Download options"
            data-testid="update-download-card"
            className="rounded-lg border border-border bg-card p-3.5 space-y-3"
          >
            {recommendedAsset ? (
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <Package
                      className="size-4 shrink-0 text-primary"
                      aria-hidden="true"
                    />
                    <span className="text-[13.5px] font-semibold text-foreground">
                      {recommendedAsset.label || platformLabel}
                    </span>
                    <Badge
                      variant="secondary"
                      className="uppercase text-[11px]"
                    >
                      {recommendedAsset.format}
                    </Badge>
                  </div>
                  <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-xs text-muted-foreground">
                    <code className="font-mono text-foreground/85 break-all">
                      {recommendedAsset.filename}
                    </code>
                    {recommendedAsset.sizeBytes != null && (
                      <>
                        <span aria-hidden="true">·</span>
                        <span className="tabular-nums">
                          {formatBytes(recommendedAsset.sizeBytes)}
                        </span>
                      </>
                    )}
                  </div>
                  {recommendedAsset.sha256 && (
                    <div className="pt-1 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                      <span className="inline-flex items-center gap-1 font-mono text-[11.5px]">
                        <FileCheck2
                          className="size-3 shrink-0"
                          aria-hidden="true"
                        />
                        SHA-256: {formatSha256Preview(recommendedAsset.sha256)}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          void handleCopySha256(recommendedAsset.sha256!)
                        }
                        aria-label="Copy SHA-256 checksum"
                        className="inline-flex items-center gap-1 rounded-md border border-border bg-[var(--surface-sunken)] px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
                      >
                        {copiedSha ? (
                          <>
                            <Check
                              className="size-3 text-[var(--status-success)]"
                              aria-hidden="true"
                            />
                            Copied
                          </>
                        ) : (
                          <>
                            <Copy className="size-3" aria-hidden="true" />
                            Copy SHA-256
                          </>
                        )}
                      </button>
                    </div>
                  )}
                </div>
              </div>
            ) : (
              <div className="space-y-1">
                <p className="text-[13.5px] font-medium text-foreground">
                  Download from GitHub Releases
                </p>
                <p className="text-xs text-muted-foreground">
                  No direct installer asset matched {platformLabel}. Open the
                  GitHub release page to pick a package for your system.
                </p>
              </div>
            )}

            {release.alternateAssets.length > 0 && (
              <div className="border-t border-border pt-2.5 space-y-1.5">
                <p className="text-xs font-medium text-muted-foreground">
                  Other installers for this platform
                </p>
                <div className="flex flex-wrap gap-2">
                  {release.alternateAssets.map((asset) => (
                    <Button
                      key={asset.id || asset.filename}
                      variant="outline"
                      size="xs"
                      onClick={() => void openExternalUrl(asset.url)}
                    >
                      <Download className="size-3" aria-hidden="true" />
                      <span>{asset.label || asset.filename}</span>
                      {asset.sizeBytes != null && (
                        <span className="text-muted-foreground tabular-nums">
                          ({formatBytes(asset.sizeBytes)})
                        </span>
                      )}
                    </Button>
                  ))}
                </div>
              </div>
            )}

            <div className="border-t border-border pt-2.5 flex flex-wrap items-center gap-x-4 gap-y-1.5 text-xs">
              <button
                type="button"
                onClick={() => void openExternalUrl(release.releaseUrl)}
                className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
              >
                <ExternalLink className="size-3" aria-hidden="true" />
                View on GitHub
              </button>
              {release.checksumsUrl && (
                <button
                  type="button"
                  onClick={() => void openExternalUrl(release.checksumsUrl!)}
                  className="inline-flex items-center gap-1 font-mono text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
                >
                  <FileCheck2 className="size-3" aria-hidden="true" />
                  SHA256SUMS.txt
                </button>
              )}
            </div>
          </section>

          {/* Unsigned Release & Keychain Guidance Callout */}
          {!release.isSigned && <UnsignedUpdateGuidance os={appInfo?.os} />}
        </div>

        {/* Footer actions */}
        <DialogFooter className="shrink-0 border-t border-border pt-3 flex-wrap justify-between gap-2 sm:justify-between">
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="ghost"
              size="sm"
              disabled={actionBusy != null}
              onClick={() => void handleSkipVersion()}
            >
              Skip this version
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={actionBusy != null}
              onClick={() => void handleRemindLater()}
            >
              Remind me later
            </Button>
          </div>
          <Button variant="default" size="sm" onClick={handlePrimaryDownload}>
            {recommendedAsset ? (
              <>
                <Download className="size-3.5" aria-hidden="true" />
                Download for {platformLabel}
              </>
            ) : (
              <>
                <ExternalLink className="size-3.5" aria-hidden="true" />
                Open GitHub Release
              </>
            )}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
