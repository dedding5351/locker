import { useState } from "react";
import {
  BookOpen,
  Code2,
  ExternalLink,
  FileCheck2,
  Film,
  Globe,
  Lock,
  MessageSquareText,
  Settings2,
  ShieldAlert,
  Upload,
} from "lucide-react";
import type { LinkedResourceSummary } from "../../lib/types";
import { extractDomain } from "../../lib/aurora";
import {
  getExternalPlatformBookmarkBadge,
  getPlatformInfo,
} from "../../lib/external-platforms";
import {
  ipc,
  normalizeIpcError,
  openExternalUrl,
  pickLocalFile,
} from "../../lib/ipc";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import { Button, Card } from "../ui";
import { getResourceStatusBadge } from "./ReferencedReadingsTray";

export interface ExternalBookmarkCardProps {
  resource: LinkedResourceSummary;
  onResourceUpdated?: (updated: LinkedResourceSummary) => void;
}

function statusExplanation(resource: LinkedResourceSummary): string {
  switch (resource.status) {
    case "auth_required":
      return "This reading is behind a university SSO or library login gate. Locker never attempts to bypass authentication or paywalls. You can open it in your browser or attach a PDF you downloaded directly.";
    case "paywalled":
      return "This publisher requires a subscription or library login. Open it in your browser to download with your school access, then attach your local PDF so it joins your offline vault and full-text search.";
    case "streaming_embed":
      return "This link points to an interactive video or lecture capture platform (such as Panopto, YouTube, or Zoom). Open it in your browser to watch.";
    case "external_platform": {
      const meta = getExternalPlatformBookmarkBadge(resource);
      const info = getPlatformInfo(meta.platformKind);
      if (meta.label === "Course Q&A") {
        return `This link points to ${info.label} for course discussions and Q&A.${info.connectable ? ` Connect ${info.label} in Settings to archive threads locally, or open it in your browser.` : " Open it in your browser or attach exported notes locally."}`;
      }
      if (meta.platformKind === "gradescope") {
        return "This link points to Gradescope for homework submissions and grading. Connect Gradescope in Settings to archive your PDFs & rubrics locally, or open it in your browser.";
      }
      if (meta.platformKind === "hbsp" || meta.platformKind === "courseware") {
        return `This link points to external courseware (${info.label}). Open it in your browser with your school license, or attach a downloaded PDF copy to keep it in your offline vault.`;
      }
      return `This link points to an external coursework platform (${info.label}). Open it in your browser or attach a local copy directly.`;
    }
    case "too_large":
      return "This external file exceeded your configured max download limit in Settings. You can raise the limit or attach a local copy directly.";
    case "unreachable":
      return "Locker could not reach this external URL during sync. The original link has been preserved here.";
    default:
      return "External bookmark preserved from your course materials.";
  }
}

export function ExternalBookmarkCard({
  resource,
  onResourceUpdated,
}: ExternalBookmarkCardProps) {
  const [attaching, setAttaching] = useState(false);
  const showToast = useUiStore((s) => s.showToast);
  const openSettings = useUiStore((s) => s.openSettings);

  const badge = getResourceStatusBadge(resource.status, resource);
  const domain = resource.domain ?? extractDomain(resource.originalUrl);
  const externalMeta =
    resource.status === "external_platform"
      ? getExternalPlatformBookmarkBadge(resource)
      : null;
  const platformInfo = externalMeta
    ? getPlatformInfo(externalMeta.platformKind)
    : null;

  const Icon =
    resource.status === "streaming_embed"
      ? Film
      : resource.status === "external_platform"
        ? externalMeta?.label === "Course Q&A"
          ? MessageSquareText
          : externalMeta?.platformKind === "gradescope"
            ? FileCheck2
            : externalMeta?.platformKind === "github"
              ? Code2
              : externalMeta?.platformKind === "hbsp" ||
                  externalMeta?.platformKind === "courseware"
                ? BookOpen
                : Globe
        : resource.status === "auth_required" || resource.status === "paywalled"
          ? Lock
          : ShieldAlert;

  async function handleAttachLocal() {
    setAttaching(true);
    try {
      const picked = await pickLocalFile({
        title: `Attach local copy for ${resource.title ?? "reading"}`,
        extensions: ["pdf", "md", "txt", "docx", "pptx"],
      });
      if (!picked) return;
      const updated = await ipc.libraryAttachLocalFileToResource(
        resource.id,
        picked,
      );
      onResourceUpdated?.(updated.resource);
      showToast("Local file attached to reading & indexed.", "success");
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setAttaching(false);
    }
  }

  const isWarningStatus =
    resource.status === "auth_required" ||
    resource.status === "paywalled" ||
    resource.status === "too_large";
  const isErrorStatus = resource.status === "unreachable";

  return (
    <div className="p-5 max-w-2xl mx-auto">
      <Card className="p-5 space-y-4">
        <div className="space-y-1.5">
          <h2 className="text-[16px] font-semibold tracking-[-0.015em] text-foreground leading-snug">
            {resource.title ?? resource.anchorText ?? resource.originalUrl}
          </h2>
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground">
            <Icon
              className={cn(
                "size-3.5 shrink-0",
                isErrorStatus
                  ? "text-[var(--status-error)]"
                  : isWarningStatus
                    ? "text-[var(--status-warning)]"
                    : "text-muted-foreground",
              )}
              aria-hidden="true"
            />
            <span
              className={cn(
                "font-medium",
                isErrorStatus
                  ? "text-[var(--status-error)]"
                  : isWarningStatus
                    ? "text-[var(--status-warning)]"
                    : "text-secondary-foreground",
              )}
            >
              {badge.label}
            </span>
            {domain && (
              <>
                <span aria-hidden="true" className="text-muted-foreground/50">
                  ·
                </span>
                <span>{domain}</span>
              </>
            )}
          </div>
        </div>

        <p className="text-[13.5px] text-muted-foreground leading-relaxed">
          {resource.errorMessage || statusExplanation(resource)}
        </p>

        <div
          className="rounded-lg bg-[var(--surface-sunken)] px-3 py-2 text-xs text-muted-foreground truncate"
          title={resource.originalUrl}
        >
          {resource.originalUrl}
        </div>

        <div className="flex flex-wrap items-center gap-2 pt-1">
          <Button
            size="sm"
            variant="default"
            onClick={() => void openExternalUrl(resource.originalUrl)}
          >
            <ExternalLink className="size-3.5" />
            Open in Browser
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={attaching}
            onClick={() => void handleAttachLocal()}
          >
            <Upload className="size-3.5" />
            {attaching ? "Attaching Local File…" : "Attach Local File…"}
          </Button>
          {platformInfo?.connectable && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => openSettings("integrations")}
            >
              <Settings2 className="size-3.5" />
              Connect {platformInfo.shortLabel}
            </Button>
          )}
        </div>
      </Card>
    </div>
  );
}
