import { useEffect, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  KeyRound,
  ShieldCheck,
} from "lucide-react";
import { cn } from "@/lib/utils";
import { detectHostPlatform, type HostPlatform } from "../../lib/platform";
import {
  Badge,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "../ui";

const MACOS_GATEKEEPER_CMD = "xattr -cr /Applications/Locker.app";
const MACOS_KEYCHAIN_SERVICE = "io.github.dedding5351.locker";

function normalizePlatform(os?: string | null): HostPlatform {
  if (!os) return detectHostPlatform();
  const lower = os.toLowerCase();
  if (lower.includes("mac") || lower.includes("darwin")) return "macos";
  if (lower.includes("win")) return "windows";
  if (lower.includes("linux")) return "linux";
  return detectHostPlatform();
}

export interface UnsignedUpdateGuidanceProps {
  os?: string | null;
  /** True when the 1-click Ed25519-verified in-app updater is available for this release. */
  inAppUpdaterAvailable?: boolean;
  /** Compact variant used in Settings -> About & Updates. */
  compact?: boolean;
  className?: string;
}

export function UnsignedUpdateGuidance({
  os,
  inAppUpdaterAvailable = false,
  compact = false,
  className,
}: UnsignedUpdateGuidanceProps) {
  const currentOs = normalizePlatform(os);
  const [copiedCmd, setCopiedCmd] = useState(false);
  const [showOtherPlatforms, setShowOtherPlatforms] = useState(false);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    },
    [],
  );

  async function handleCopyGatekeeperCmd() {
    try {
      await navigator.clipboard?.writeText(MACOS_GATEKEEPER_CMD);
      setCopiedCmd(true);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopiedCmd(false), 2000);
    } catch {
      // Ignore clipboard write errors in restricted environments
    }
  }

  const orderedPlatforms: HostPlatform[] = [
    currentOs,
    ...(["macos", "windows", "linux"] as const).filter((p) => p !== currentOs),
  ];

  const primaryOs = orderedPlatforms[0];
  const secondaryPlatforms = orderedPlatforms.slice(1);

  function renderPlatformTip(platform: HostPlatform, isPrimary: boolean) {
    if (platform === "macos") {
      if (inAppUpdaterAvailable) {
        return (
          <div
            key="macos"
            data-testid="update-guidance-macos"
            data-primary={isPrimary ? "true" : undefined}
            data-in-app-updater="true"
            className="space-y-1.5"
          >
            <div className="flex items-center gap-2">
              <span className="text-xs font-semibold text-foreground">
                macOS
              </span>
              {isPrimary && (
                <Badge variant="outline" className="text-[11px] py-0 px-1.5">
                  This Mac
                </Badge>
              )}
            </div>
            <ul className="space-y-1.5 text-xs text-secondary-foreground leading-relaxed list-disc pl-4 m-0">
              <li>
                <span className="font-medium text-foreground">
                  No Gatekeeper warnings:
                </span>{" "}
                Locker downloads, verifies the update signature, and installs
                the update directly — no manual macOS security steps are needed.
              </li>
              <li>
                <span className="font-medium text-foreground">
                  One-time macOS Keychain prompt:
                </span>{" "}
                After Locker restarts, macOS Keychain may ask once to allow
                access to your saved logins (
                <code className="font-mono text-[11.5px] text-foreground">
                  {MACOS_KEYCHAIN_SERVICE}
                </code>
                ). Just click{" "}
                <strong className="font-semibold text-foreground">
                  Always Allow
                </strong>{" "}
                — your vault and archived courses remain untouched.
              </li>
            </ul>
          </div>
        );
      }

      return (
        <div
          key="macos"
          data-testid="update-guidance-macos"
          data-primary={isPrimary ? "true" : undefined}
          className="space-y-1.5"
        >
          <div className="flex items-center gap-2">
            <span className="text-xs font-semibold text-foreground">macOS</span>
            {isPrimary && (
              <Badge variant="outline" className="text-[11px] py-0 px-1.5">
                This Mac
              </Badge>
            )}
          </div>
          <ul className="space-y-1.5 text-xs text-secondary-foreground leading-relaxed list-disc pl-4 m-0">
            <li>
              Drag the new{" "}
              <code className="font-mono text-[11.5px] text-foreground">
                Locker.app
              </code>{" "}
              into{" "}
              <code className="font-mono text-[11.5px] text-foreground">
                /Applications
              </code>{" "}
              to replace the previous build.
            </li>
            <li>
              <span className="font-medium text-foreground">
                Gatekeeper (unsigned build):
              </span>{" "}
              Double-click Locker in Applications. When macOS shows{" "}
              <strong className="font-semibold text-foreground">
                “Locker” Not Opened
              </strong>
              , click{" "}
              <strong className="font-semibold text-foreground">Done</strong>{" "}
              (not <em>Move to Trash</em>), then open{" "}
              <strong className="font-semibold text-foreground">
                System Settings → Privacy &amp; Security
              </strong>
              , scroll to{" "}
              <strong className="font-semibold text-foreground">
                Security
              </strong>
              , and click{" "}
              <strong className="font-semibold text-foreground">
                Open Anyway
              </strong>{" "}
              (confirm{" "}
              <strong className="font-semibold text-foreground">
                Open Anyway
              </strong>{" "}
              in the follow-up dialog).
              <span className="block mt-1 text-muted-foreground">
                Optional Terminal shortcut:
              </span>
              <div className="mt-1 flex items-center gap-1.5 max-w-full">
                <code className="flex-1 min-w-0 truncate rounded-md border border-border bg-card px-2 py-1 font-mono text-[11.5px] text-foreground">
                  {MACOS_GATEKEEPER_CMD}
                </code>
                <button
                  type="button"
                  onClick={() => void handleCopyGatekeeperCmd()}
                  aria-label="Copy Gatekeeper command"
                  className="inline-flex h-6.5 items-center gap-1 rounded-md border border-border bg-card px-2 text-[11px] font-medium text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer shrink-0"
                >
                  {copiedCmd ? (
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
                      Copy
                    </>
                  )}
                </button>
              </div>
            </li>
            <li>
              <span className="font-medium text-foreground">
                One-time macOS Keychain prompt:
              </span>{" "}
              Until releases are signed with an Apple Developer ID, replacing
              the app changes its local binary signature for{" "}
              <code className="font-mono text-[11.5px] text-foreground">
                {MACOS_KEYCHAIN_SERVICE}
              </code>
              . macOS Keychain will ask once to allow access to your saved
              credentials — click{" "}
              <strong className="font-semibold text-foreground">
                Always Allow
              </strong>
              .
            </li>
          </ul>
        </div>
      );
    }

    if (platform === "windows") {
      return (
        <div
          key="windows"
          data-testid="update-guidance-windows"
          data-primary={isPrimary ? "true" : undefined}
          className="space-y-1"
        >
          <div className="flex items-center gap-2">
            <span className="text-xs font-semibold text-foreground">
              Windows
            </span>
            {isPrimary && (
              <Badge variant="outline" className="text-[11px] py-0 px-1.5">
                This PC
              </Badge>
            )}
          </div>
          <p className="text-xs text-secondary-foreground leading-relaxed">
            {inAppUpdaterAvailable ? (
              <>
                Locker verifies and installs the Windows update directly in
                place — your vault and saved credentials stay intact.
              </>
            ) : (
              <>
                Run the downloaded{" "}
                <code className="font-mono text-[11.5px] text-foreground">
                  .exe
                </code>{" "}
                or{" "}
                <code className="font-mono text-[11.5px] text-foreground">
                  .msi
                </code>{" "}
                installer to upgrade in place. If{" "}
                <span className="font-medium text-foreground">
                  Windows Defender SmartScreen
                </span>{" "}
                appears on an unsigned build, choose{" "}
                <strong className="font-semibold text-foreground">
                  More info → Run anyway
                </strong>
                .
              </>
            )}
          </p>
        </div>
      );
    }

    return (
      <div
        key="linux"
        data-testid="update-guidance-linux"
        data-primary={isPrimary ? "true" : undefined}
        className="space-y-1"
      >
        <div className="flex items-center gap-2">
          <span className="text-xs font-semibold text-foreground">Linux</span>
          {isPrimary && (
            <Badge variant="outline" className="text-[11px] py-0 px-1.5">
              This device
            </Badge>
          )}
        </div>
        <p className="text-xs text-secondary-foreground leading-relaxed">
          {inAppUpdaterAvailable ? (
            <>
              Locker verifies and updates your AppImage directly in place. Saved
              tokens stay stored in your{" "}
              <span className="font-medium text-foreground">
                Linux Secret Service
              </span>{" "}
              keyring.
            </>
          ) : (
            <>
              Replace your AppImage (or upgrade the{" "}
              <code className="font-mono text-[11.5px] text-foreground">
                .deb
              </code>{" "}
              /{" "}
              <code className="font-mono text-[11.5px] text-foreground">
                .rpm
              </code>{" "}
              package). Saved tokens stay stored in your{" "}
              <span className="font-medium text-foreground">
                Linux Secret Service
              </span>{" "}
              keyring.
            </>
          )}
        </p>
      </div>
    );
  }

  return (
    <div
      data-testid="unsigned-update-guidance"
      className={cn(
        "rounded-lg border p-3.5 space-y-2.5",
        inAppUpdaterAvailable
          ? "border-[var(--status-info-border)] bg-[var(--status-info-bg)]/45"
          : "border-[var(--status-warning-border)] bg-[var(--status-warning-bg)]/55",
        className,
      )}
    >
      <div className="flex items-start gap-2.5">
        <ShieldCheck
          className={cn(
            "size-4 shrink-0 mt-0.5",
            inAppUpdaterAvailable
              ? "text-[var(--status-info)]"
              : "text-[var(--status-warning)]",
          )}
          aria-hidden="true"
        />
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <p className="text-xs font-semibold text-foreground">
              {inAppUpdaterAvailable
                ? "Your local vault stays untouched · Verified in-app update"
                : "Your local vault stays untouched · Unsigned release notes"}
            </p>
          </div>
          <p className="text-xs text-secondary-foreground leading-relaxed">
            Updating only replaces the Locker app binary — your vault folder,
            SQLite index, and archived Markdown/PDF files are never modified or
            deleted.
          </p>
        </div>
      </div>

      <div
        className={cn(
          "border-t pt-2.5 space-y-2.5 pl-0.5",
          inAppUpdaterAvailable
            ? "border-[var(--status-info-border)]/70"
            : "border-[var(--status-warning-border)]/70",
        )}
      >
        {renderPlatformTip(primaryOs, true)}

        {!compact ? (
          <div
            className={cn(
              "border-t pt-2 space-y-2",
              inAppUpdaterAvailable
                ? "border-[var(--status-info-border)]/50"
                : "border-[var(--status-warning-border)]/50",
            )}
          >
            {secondaryPlatforms.map((platform) =>
              renderPlatformTip(platform, false),
            )}
          </div>
        ) : (
          <Collapsible
            open={showOtherPlatforms}
            onOpenChange={setShowOtherPlatforms}
          >
            <CollapsibleTrigger asChild>
              <button
                type="button"
                className="inline-flex items-center gap-1 text-xs font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
              >
                {showOtherPlatforms ? (
                  <ChevronDown className="size-3.5" aria-hidden="true" />
                ) : (
                  <ChevronRight className="size-3.5" aria-hidden="true" />
                )}
                <KeyRound className="size-3" aria-hidden="true" />
                Notes for other operating systems
              </button>
            </CollapsibleTrigger>
            <CollapsibleContent
              className={cn(
                "pt-2 space-y-2.5 border-t mt-2",
                inAppUpdaterAvailable
                  ? "border-[var(--status-info-border)]/50"
                  : "border-[var(--status-warning-border)]/50",
              )}
            >
              {secondaryPlatforms.map((platform) =>
                renderPlatformTip(platform, false),
              )}
            </CollapsibleContent>
          </Collapsible>
        )}
      </div>
    </div>
  );
}
