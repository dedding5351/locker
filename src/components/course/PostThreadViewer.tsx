import { useMemo } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import ReactMarkdown, {
  defaultUrlTransform,
  type Components,
} from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import {
  ExternalLink,
  FolderOpen,
  Megaphone,
  MessageSquare,
  UserCheck,
} from "lucide-react";
import { ipc, normalizeIpcError, openExternalUrl } from "../../lib/ipc";
import type { LibraryItem, PostReplyDto } from "../../lib/types";
import { formatDateTime } from "../../lib/aurora";
import { fileManagerName } from "../../lib/platform";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import { Badge, Button, Skeleton } from "../ui";
import { MarkdownLink, ReferencedReadingsTray } from "../readers";

const LOCKER_ASSET_URL_RE =
  /^(?:locker-asset:\/\/|https?:\/\/locker-asset\.localhost(?:\/|$))/i;

/**
 * Allows Locker's sandboxed `locker-asset://` (macOS/Linux) and
 * `http://locker-asset.localhost/` (Windows WebView2) custom protocol URLs
 * for offline post images & attachments while keeping `defaultUrlTransform`
 * safety guarantees (blocking `javascript:`, `data:`, `vbscript:`, etc.).
 */
function safePostMarkdownUrlTransform(url: string): string {
  const trimmed = url.trim();
  if (LOCKER_ASSET_URL_RE.test(trimmed)) {
    return trimmed;
  }
  return defaultUrlTransform(url);
}

interface ReplyNode {
  reply: PostReplyDto;
  children: ReplyNode[];
}

function buildReplyTree(replies: PostReplyDto[]): ReplyNode[] {
  const byId = new Map<number, ReplyNode>();
  for (const r of replies) {
    byId.set(r.id, { reply: r, children: [] });
  }
  const roots: ReplyNode[] = [];
  for (const r of replies) {
    const node = byId.get(r.id)!;
    if (r.parentReplyId && byId.has(r.parentReplyId)) {
      byId.get(r.parentReplyId)!.children.push(node);
    } else {
      roots.push(node);
    }
  }
  return roots;
}

function ReplyBranch({
  node,
  depth,
  markdownComponents,
}: {
  node: ReplyNode;
  depth: number;
  markdownComponents: Components;
}) {
  const { reply } = node;
  return (
    <div
      className={cn(
        depth > 0 ? "mt-2.5 pl-3.5 border-l border-border" : "mt-3",
      )}
    >
      <div className="rounded-lg bg-[var(--surface-sunken)] p-3 space-y-1.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <span className="text-[13px] font-semibold text-foreground">
              {reply.authorName ?? "Participant"}
            </span>
            {reply.isInstructor && (
              <Badge variant="info">
                <UserCheck className="size-3" />
                Instructor
              </Badge>
            )}
          </div>
          {reply.createdAt && (
            <span className="text-xs text-muted-foreground tabular-nums">
              {formatDateTime(reply.createdAt)}
            </span>
          )}
        </div>
        <div className="locker-prose text-[13.5px]">
          <ReactMarkdown
            remarkPlugins={[remarkGfm]}
            rehypePlugins={[rehypeHighlight]}
            urlTransform={safePostMarkdownUrlTransform}
            components={markdownComponents}
          >
            {reply.messageMd}
          </ReactMarkdown>
        </div>
      </div>
      {node.children.map((child) => (
        <ReplyBranch
          key={child.reply.id}
          node={child}
          depth={depth + 1}
          markdownComponents={markdownComponents}
        />
      ))}
    </div>
  );
}

export function PostThreadViewer({ postId }: { postId: number }) {
  const pushInspector = useUiStore((s) => s.pushInspector);
  const showToast = useUiStore((s) => s.showToast);
  const queryClient = useQueryClient();

  const { data: post, isLoading } = useQuery({
    queryKey: ["post-detail", postId],
    queryFn: () => ipc.libraryGetPostDetail(postId),
  });

  const tree = useMemo(
    () => buildReplyTree(post?.replies ?? []),
    [post?.replies],
  );

  const markdownComponents = useMemo<Components>(() => {
    const fileByAssetUrl = new Map<string, LibraryItem>();
    for (const file of post?.referencedFiles ?? []) {
      if (file.assetUrl) {
        fileByAssetUrl.set(file.assetUrl, file);
      }
    }
    return {
      a: ({ href, children, ...props }) => {
        const matchedFile = href ? fileByAssetUrl.get(href) : undefined;
        return (
          <MarkdownLink
            {...props}
            href={href}
            onInterceptClick={(targetHref) => {
              if (matchedFile) {
                pushInspector({
                  kind: "library_item",
                  item: matchedFile,
                  title: matchedFile.title,
                });
                return true;
              }
              if (LOCKER_ASSET_URL_RE.test(targetHref)) {
                return true;
              }
              return false;
            }}
          >
            {children}
          </MarkdownLink>
        );
      },
    };
  }, [post?.referencedFiles, pushInspector]);

  if (isLoading || !post) {
    return (
      <div className="p-5 space-y-4">
        <Skeleton className="h-7 w-64" />
        <Skeleton className="h-36 w-full" />
      </div>
    );
  }

  return (
    <div className="h-full flex flex-col bg-background">
      <div className="px-4 py-2.5 border-b border-border/70 bg-[var(--surface-sunken)] flex items-center justify-between gap-2 shrink-0">
        <Badge variant={post.postType === "announcement" ? "info" : "purple"}>
          {post.postType === "announcement" ? (
            <Megaphone className="size-3" />
          ) : (
            <MessageSquare className="size-3" />
          )}
          {post.postType === "announcement" ? "Announcement" : "Discussion"}
        </Badge>
        <div className="flex items-center gap-1.5">
          {post.localMdPath && (
            <Button
              size="xs"
              variant="outline"
              onClick={() => {
                void ipc
                  .vaultRevealInOs(post.localMdPath!)
                  .then(() =>
                    showToast(
                      `Revealed post Markdown in ${fileManagerName()}.`,
                      "info",
                    ),
                  )
                  .catch((err) =>
                    showToast(normalizeIpcError(err).message, "error"),
                  );
              }}
            >
              <FolderOpen className="size-3" />
              {fileManagerName()}
            </Button>
          )}
          {post.htmlUrl && (
            <Button
              size="xs"
              variant="ghost"
              onClick={() => void openExternalUrl(post.htmlUrl!)}
            >
              <ExternalLink className="size-3" />
              Canvas
            </Button>
          )}
        </div>
      </div>

      <div className="flex-1 overflow-y-auto px-5 py-5 space-y-5">
        <header>
          <h2 className="text-[20px] font-semibold leading-tight tracking-[-0.025em] text-foreground">
            {post.title}
          </h2>
          <p className="mt-1.5 text-[13px] text-muted-foreground tabular-nums">
            {post.authorName ?? "Course Staff"}
            {post.postedAt ? ` · ${formatDateTime(post.postedAt)}` : ""}
          </p>
        </header>

        <article className="locker-prose">
          <ReactMarkdown
            remarkPlugins={[remarkGfm]}
            rehypePlugins={[rehypeHighlight]}
            urlTransform={safePostMarkdownUrlTransform}
            components={markdownComponents}
          >
            {post.bodyMarkdown}
          </ReactMarkdown>
        </article>

        <ReferencedReadingsTray
          referencedFiles={post.referencedFiles}
          referencedResources={post.referencedResources}
          onOpenFile={(file) =>
            pushInspector({
              kind: "library_item",
              item: file,
              title: file.title,
            })
          }
          onOpenResource={(res) =>
            pushInspector({
              kind: "linked_resource",
              resourceId: res.id,
              courseId: post.courseId,
              title: res.title ?? res.originalUrl,
            })
          }
          onResourceUpdated={() => {
            void queryClient.invalidateQueries({
              queryKey: ["post-detail", postId],
            });
          }}
        />

        {post.replies.length > 0 && (
          <section className="pt-4 border-t border-border">
            <h3 className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
              Replies{" "}
              <span className="font-normal tabular-nums text-muted-foreground">
                ({post.replies.length})
              </span>
            </h3>
            {tree.map((node) => (
              <ReplyBranch
                key={node.reply.id}
                node={node}
                depth={0}
                markdownComponents={markdownComponents}
              />
            ))}
          </section>
        )}
      </div>
    </div>
  );
}
