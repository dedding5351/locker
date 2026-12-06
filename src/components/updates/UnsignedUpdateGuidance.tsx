import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, ChevronRight, Copy } from "lucide-react";
import { cn } from "@/lib/utils";
import { detectHostPlatform, type HostPlatform } from "../../lib/platform";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "../ui";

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
            <p className="text-ui-compact font-semibold text-foreground">
              macOS
            </p>
            <ol className="list-decimal pl-4 space-y-1.5 text-ui-compact text-secondary-foreground leading-relaxed m-0">
              <li>
                <span className="font-medium text-foreground">
                  No Gatekeeper warnings.
                </span>{" "}
                Locker downloads, verifies the update signature, and installs
                directly.
              </li>
              <li>
                <span className="font-medium text-foreground">
                  Keychain prompt after restart.
                </span>{" "}
                If macOS Keychain asks to access{" "}
                <code className="font-mono text-foreground">
                  {MACOS_KEYCHAIN_SERVICE}
                </code>
                , click{" "}
                <strong className="font-semibold text-foreground">
                  Always Allow
                </strong>
                .
              </li>
            </ol>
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
          <p className="text-ui-compact font-semibold text-foreground">macOS</p>
          <ol className="list-decimal pl-4 space-y-2 text-ui-compact text-secondary-foreground leading-relaxed m-0">
            <li>
              Drag <code className="font-mono text-foreground">Locker.app</code>{" "}
              into{" "}
              <code className="font-mono text-foreground">/Applications</code>{" "}
              to replace the previous build.
            </li>
            <li>
              If macOS blocks the unsigned app, open{" "}
              <strong className="font-semibold text-foreground">
                System Settings → Privacy &amp; Security
              </strong>{" "}
              and click{" "}
              <strong className="font-semibold text-foreground">
                Open Anyway
              </strong>
              , or clear quarantine in Terminal:
              <div className="mt-1.5 flex items-center gap-2 rounded-md bg-[var(--surface-sunken)] px-2.5 py-1.5 max-w-full">
                <code className="flex-1 min-w-0 truncate font-mono text-ui-compact text-foreground">
                  {MACOS_GATEKEEPER_CMD}
                </code>
                <button
                  type="button"
                  onClick={() => void handleCopyGatekeeperCmd()}
                  aria-label="Copy Gatekeeper command"
                  className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-ui-compact font-medium text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-colors duration-[var(--duration-fast)] cursor-pointer shrink-0"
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
              When macOS Keychain asks to access{" "}
              <code className="font-mono text-foreground">
                {MACOS_KEYCHAIN_SERVICE}
              </code>
              , click{" "}
              <strong className="font-semibold text-foreground">
                Always Allow
              </strong>
              .
            </li>
          </ol>
        </div>
      );
    }

    if (platform === "windows") {
      return (
        <div
          key="windows"
          data-testid="update-guidance-windows"
          data-primary={isPrimary ? "true" : undefined}
          className="space-y-1.5"
        >
          <p className="text-ui-compact font-semibold text-foreground">
            Windows
          </p>
          {inAppUpdaterAvailable ? (
            <p className="text-ui-compact text-secondary-foreground leading-relaxed">
              Locker verifies and installs the Windows update in place while
              keeping your vault and saved credentials intact.
            </p>
          ) : (
            <ol className="list-decimal pl-4 space-y-1.5 text-ui-compact text-secondary-foreground leading-relaxed m-0">
              <li>
                Run the downloaded{" "}
                <code className="font-mono text-foreground">.exe</code> or{" "}
                <code className="font-mono text-foreground">.msi</code>{" "}
                installer to upgrade in place.
              </li>
              <li>
                If{" "}
                <span className="font-medium text-foreground">
                  Windows Defender SmartScreen
                </span>{" "}
                appears on an unsigned build, select{" "}
                <strong className="font-semibold text-foreground">
                  More info → Run anyway
                </strong>
                .
              </li>
            </ol>
          )}
        </div>
      );
    }

    return (
      <div
        key="linux"
        data-testid="update-guidance-linux"
        data-primary={isPrimary ? "true" : undefined}
        className="space-y-1.5"
      >
        <p className="text-ui-compact font-semibold text-foreground">Linux</p>
        {inAppUpdaterAvailable ? (
          <p className="text-ui-compact text-secondary-foreground leading-relaxed">
            Locker verifies and updates your AppImage in place. Saved tokens
            remain in your{" "}
            <strong className="font-semibold text-foreground">
              Linux Secret Service
            </strong>{" "}
            keyring.
          </p>
        ) : (
          <ol className="list-decimal pl-4 space-y-1.5 text-ui-compact text-secondary-foreground leading-relaxed m-0">
            <li>
              Replace your AppImage or upgrade the{" "}
              <code className="font-mono text-foreground">.deb</code> /{" "}
              <code className="font-mono text-foreground">.rpm</code> package.
            </li>
            <li>
              Saved tokens remain in your{" "}
              <strong className="font-semibold text-foreground">
                Linux Secret Service
              </strong>{" "}
              keyring.
            </li>
          </ol>
        )}
      </div>
    );
  }

  return (
    <div
      data-testid="unsigned-update-guidance"
      className={cn("space-y-3", className)}
    >
      <div className="space-y-0.5">
        <h3
          className={cn(
            "font-semibold text-foreground",
            compact ? "text-ui-compact" : "text-ui-body",
          )}
        >
          {inAppUpdaterAvailable
            ? "Verified update & saved logins"
            : "Installing unsigned builds"}
        </h3>
        <p className="text-ui-compact text-muted-foreground leading-relaxed max-w-[65ch]">
          Updating replaces only the Locker app binary. Your local vault folder,
          SQLite index, and archived files stay untouched.
        </p>
      </div>

      <div className="space-y-2.5">
        {renderPlatformTip(primaryOs, true)}

        <Collapsible
          open={showOtherPlatforms}
          onOpenChange={setShowOtherPlatforms}
        >
          <CollapsibleTrigger asChild>
            <button
              type="button"
              className="inline-flex items-center gap-1 text-ui-compact font-medium text-muted-foreground hover:text-foreground transition-colors duration-[var(--duration-fast)] cursor-pointer"
            >
              {showOtherPlatforms ? (
                <ChevronDown className="size-3.5 shrink-0" aria-hidden="true" />
              ) : (
                <ChevronRight
                  className="size-3.5 shrink-0"
                  aria-hidden="true"
                />
              )}
              <span>Other operating systems</span>
            </button>
          </CollapsibleTrigger>
          <CollapsibleContent className="mt-2.5 border-t border-border pt-2.5 space-y-3">
            {secondaryPlatforms.map((platform) =>
              renderPlatformTip(platform, false),
            )}
          </CollapsibleContent>
        </Collapsible>
      </div>
    </div>
  );
}
