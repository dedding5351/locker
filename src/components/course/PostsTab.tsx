import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, MessageSquare } from "lucide-react";
import { ipc } from "../../lib/ipc";
import type { PostType } from "../../lib/types";
import { formatDate } from "../../lib/aurora";
import { cn } from "@/lib/utils";
import { useUiStore } from "../../stores/ui-store";
import { Badge, Button, Card, EmptyState, FilterPills, Skeleton } from "../ui";

const POST_FILTERS: Array<{ id: "all" | PostType; label: string }> = [
  { id: "all", label: "All posts" },
  { id: "announcement", label: "Announcements" },
  { id: "discussion", label: "Discussions" },
];
import { PostThreadViewer } from "./PostThreadViewer";

export interface PostsTabProps {
  courseId: number;
}

export function PostsTab({ courseId }: PostsTabProps) {
  const appShellMounted = useUiStore((s) => s.appShellMounted);
  const openInspector = useUiStore((s) => s.openInspector);
  const activeInspectorTarget = useUiStore((s) =>
    s.inspectorStack.length > 0
      ? s.inspectorStack[s.inspectorStack.length - 1]
      : null,
  );
  const [filter, setFilter] = useState<"all" | PostType>("all");
  // Inline fallback only when <CourseHub /> is rendered outside <AppShell />.
  const [selectedPostId, setSelectedPostId] = useState<number | null>(null);

  useEffect(() => {
    setSelectedPostId(null);
  }, [courseId]);

  const { data: posts = [], isLoading } = useQuery({
    queryKey: ["course-posts", courseId, filter],
    queryFn: () =>
      ipc.libraryGetCoursePosts(
        courseId,
        filter === "all" ? undefined : filter,
      ),
  });

  const activePostId =
    appShellMounted &&
    activeInspectorTarget?.kind === "post" &&
    activeInspectorTarget.courseId === courseId
      ? activeInspectorTarget.postId
      : null;

  function handleSelect(postId: number, title: string) {
    if (appShellMounted) {
      openInspector({ kind: "post", postId, courseId, title });
      return;
    }
    setSelectedPostId(postId);
  }

  if (!appShellMounted && selectedPostId != null) {
    return (
      <div className="space-y-3">
        <Button
          size="sm"
          variant="ghost"
          onClick={() => setSelectedPostId(null)}
        >
          <ArrowLeft className="size-3.5" />
          Back to Posts
        </Button>
        <div className="overflow-hidden rounded-xl border border-border/70 bg-card">
          <PostThreadViewer postId={selectedPostId} />
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-4">
      <FilterPills
        aria-label="Filter course posts"
        options={POST_FILTERS}
        value={filter}
        onChange={setFilter}
        size="default"
      />

      {isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-16" />
          <Skeleton className="h-16" />
        </div>
      ) : posts.length === 0 ? (
        <EmptyState
          icon={<MessageSquare className="size-5" />}
          title="No posts found"
          description="No announcements or discussion threads were archived in this category."
        />
      ) : (
        <Card className="divide-y divide-border overflow-hidden">
          {posts.map((post) => {
            const isActive = activePostId === post.id;
            return (
              <div
                key={post.id}
                onClick={() => handleSelect(post.id, post.title)}
                role="button"
                tabIndex={0}
                aria-current={isActive ? "true" : undefined}
                data-active={isActive ? "true" : undefined}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    handleSelect(post.id, post.title);
                  }
                }}
                className={cn(
                  "px-4 py-3 space-y-1.5 border-l-2 cursor-pointer outline-none transition-[background-color,border-color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] focus-visible:bg-[var(--surface-hover)]",
                  isActive
                    ? "bg-accent/60 border-l-primary"
                    : "border-l-transparent hover:bg-[var(--surface-hover)]",
                )}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Badge
                      variant={
                        post.postType === "announcement" ? "info" : "purple"
                      }
                    >
                      {post.postType === "announcement"
                        ? "Announcement"
                        : "Discussion"}
                    </Badge>
                    <span className="text-xs text-muted-foreground">
                      {post.authorName ?? "Course Staff"}
                    </span>
                  </div>
                  <div className="flex items-center gap-3 text-xs text-muted-foreground tabular-nums">
                    {post.replyCount > 0 && (
                      <span className="inline-flex items-center gap-1">
                        <MessageSquare className="size-3" />
                        {post.replyCount}{" "}
                        {post.replyCount === 1 ? "reply" : "replies"}
                      </span>
                    )}
                    {post.postedAt && <span>{formatDate(post.postedAt)}</span>}
                  </div>
                </div>
                <p className="text-[13.5px] font-semibold text-foreground">
                  {post.title}
                </p>
                {post.excerpt && (
                  <p className="text-xs text-muted-foreground line-clamp-2 leading-relaxed">
                    {post.excerpt}
                  </p>
                )}
              </div>
            );
          })}
        </Card>
      )}
    </div>
  );
}
