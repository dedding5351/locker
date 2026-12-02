import type { AnchorHTMLAttributes, MouseEvent } from "react";
import { cn } from "@/lib/utils";
import { isSafeExternalUrl, openExternalUrl } from "../../lib/ipc";

export interface MarkdownLinkProps extends AnchorHTMLAttributes<HTMLAnchorElement> {
  /**
   * Optional custom handler for app-internal links (e.g. archived readings or
   * referenced files). Return `true` to indicate the click was handled.
   */
  onInterceptClick?: (
    href: string,
    event: MouseEvent<HTMLAnchorElement>,
  ) => boolean | void;
}

/**
 * Safe link renderer for archived Markdown (`<ReactMarkdown components={{ a: MarkdownLink }}>`).
 *
 * Guarantees that clicking links inside untrusted course HTML/Markdown never
 * navigates the privileged Tauri main WebView:
 * - Same-document `#anchor` links stay in-document.
 * - `http://` and `https://` links open in the user's external browser via `openExternalUrl`.
 * - Intercepted `locker://` and `locker-asset://` links route into Locker's Split Inspector.
 * - All other schemes (`javascript:`, `data:`, `file:`, `mailto:`, etc.) and unhandled relative
 *   URLs render as muted, non-clickable text (`<span>`) so they never appear clickable or navigate.
 */
const SAFE_INTERNAL_INTERCEPT_RE =
  /^(?:locker-asset:\/\/|https?:\/\/locker-asset\.localhost(?:\/|$)|locker:\/\/)/i;

export function MarkdownLink({
  href,
  children,
  className,
  title,
  onClick,
  onInterceptClick,
  ...rest
}: MarkdownLinkProps) {
  const trimmed = href?.trim() ?? "";
  const isAnchor = trimmed.startsWith("#");
  const isExternal = isSafeExternalUrl(trimmed);
  const isSafeInternal =
    Boolean(onInterceptClick) && SAFE_INTERNAL_INTERCEPT_RE.test(trimmed);
  const safeHref =
    isAnchor || isExternal || isSafeInternal ? trimmed : undefined;

  if (!safeHref) {
    return (
      <span
        data-blocked-link="true"
        title={title}
        className={cn(
          "text-muted-foreground no-underline cursor-default",
          className,
        )}
      >
        {children}
      </span>
    );
  }

  return (
    <a
      {...rest}
      href={safeHref}
      title={title}
      className={className}
      rel={isExternal ? "noopener noreferrer" : rest.rel}
      onClick={(event) => {
        onClick?.(event);
        if (event.defaultPrevented) return;

        if (trimmed && onInterceptClick?.(trimmed, event) === true) {
          event.preventDefault();
          return;
        }

        if (isAnchor) {
          return;
        }

        event.preventDefault();
        if (isExternal) {
          void openExternalUrl(trimmed);
        }
      }}
    >
      {children}
    </a>
  );
}
