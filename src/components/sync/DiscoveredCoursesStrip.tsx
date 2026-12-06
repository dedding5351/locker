import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { ipc, normalizeIpcError } from "../../lib/ipc";
import { formatCourseTerm, formatTermTooltip } from "../../lib/term";
import type { DiscoveredCourse } from "../../lib/types";
import { useSyncStore } from "../../stores/sync-store";
import { useUiStore } from "../../stores/ui-store";
import { Button, Checkbox } from "../ui";

export interface DiscoveredCoursesStripProps {
  discoveredCourses: DiscoveredCourse[];
  compact?: boolean;
  onBeforeOpenModal?: () => void;
}

function courseKey(course: DiscoveredCourse): string {
  return `${course.accountId}:${course.canvasCourseId}`;
}

export function DiscoveredCoursesStrip({
  discoveredCourses,
  compact = false,
  onBeforeOpenModal,
}: DiscoveredCoursesStripProps) {
  const queryClient = useQueryClient();
  const refreshStatus = useSyncStore((s) => s.refreshStatus);
  const refreshAutoStatus = useSyncStore((s) => s.refreshAutoStatus);
  const showToast = useUiStore((s) => s.showToast);
  const openAddCoursesModal = useUiStore((s) => s.openAddCoursesModal);
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const [addingSelected, setAddingSelected] = useState(false);
  const [dismissingKey, setDismissingKey] = useState<string | null>(null);
  const [excludedKeys, setExcludedKeys] = useState<Set<string>>(new Set());

  if (discoveredCourses.length === 0) return null;

  const maxVisible = compact ? 3 : 5;
  const visibleList = discoveredCourses.slice(0, maxVisible);
  const overflowCount = Math.max(
    0,
    discoveredCourses.length - visibleList.length,
  );
  const singleAccountId =
    new Set(discoveredCourses.map((c) => c.accountId)).size === 1
      ? discoveredCourses[0].accountId
      : null;

  const selectedCourses = discoveredCourses.filter(
    (c) => !excludedKeys.has(courseKey(c)),
  );
  const hasMultiple = discoveredCourses.length > 1;
  const isPartialSelection =
    selectedCourses.length > 0 &&
    selectedCourses.length < discoveredCourses.length;

  function toggleCourseSelection(key: string, checked: boolean) {
    setExcludedKeys((prev) => {
      const next = new Set(prev);
      if (checked) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  async function handleAddSelected() {
    if (selectedCourses.length === 0) return;
    setAddingSelected(true);
    try {
      const byAccount = new Map<string, DiscoveredCourse[]>();
      for (const course of selectedCourses) {
        const list = byAccount.get(course.accountId) ?? [];
        list.push(course);
        byAccount.set(course.accountId, list);
      }

      let addedCount = 0;
      let singleAddedCourse: DiscoveredCourse | null = null;
      const errors: string[] = [];

      for (const [accountId, coursesForAccount] of byAccount.entries()) {
        const ids = coursesForAccount.map((c) => c.canvasCourseId);
        try {
          await ipc.syncAddCourses(accountId, ids);
          addedCount += ids.length;
          if (addedCount === 1 && coursesForAccount.length === 1) {
            singleAddedCourse = coursesForAccount[0];
          } else {
            singleAddedCourse = null;
          }
        } catch (err) {
          errors.push(normalizeIpcError(err).message);
        }
      }

      await Promise.all([
        refreshStatus(),
        refreshAutoStatus(),
        queryClient.invalidateQueries({ queryKey: ["courses"] }),
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
      ]);

      if (addedCount > 0 && errors.length === 0) {
        showToast(
          addedCount === 1 && singleAddedCourse
            ? `Added ${singleAddedCourse.courseCode} and started syncing.`
            : `Added ${addedCount} new ${addedCount === 1 ? "course" : "courses"} and started syncing.`,
          "info",
        );
      } else if (addedCount > 0 && errors.length > 0) {
        showToast(
          `Added ${addedCount} new ${addedCount === 1 ? "course" : "courses"}, but ${errors.length} ${errors.length === 1 ? "account" : "accounts"} could not start yet: ${errors[0]}`,
          "warning",
        );
      } else if (errors.length > 0) {
        showToast(errors[0], "error");
      }
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setAddingSelected(false);
    }
  }

  async function handleDismissOne(course: DiscoveredCourse) {
    const key = courseKey(course);
    setDismissingKey(key);
    try {
      await ipc.syncDismissDiscoveredCourse(
        course.accountId,
        course.canvasCourseId,
      );
      setExcludedKeys((prev) => {
        if (!prev.has(key)) return prev;
        const next = new Set(prev);
        next.delete(key);
        return next;
      });
      await refreshAutoStatus();
    } catch (err) {
      showToast(normalizeIpcError(err).message, "error");
    } finally {
      setDismissingKey(null);
    }
  }

  return (
    <section
      data-testid="discovered-courses-strip"
      aria-label="Newly discovered active courses"
      className="rounded-xl border border-border bg-card overflow-hidden"
    >
      <div
        className={cn(
          "flex flex-wrap items-center justify-between gap-2.5",
          compact ? "px-3.5 py-2.5" : "px-4 py-2.5",
        )}
      >
        <div className="flex items-center gap-2 min-w-0">
          <span
            aria-hidden="true"
            className="size-2 rounded-full bg-primary shrink-0"
          />
          <p className="text-[13.5px] font-medium text-foreground truncate tabular-nums">
            {discoveredCourses.length === 1
              ? "1 new active course found on Canvas"
              : `${discoveredCourses.length} new active courses found on Canvas`}
          </p>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <Button
            size="xs"
            variant="ghost"
            onClick={() => {
              onBeforeOpenModal?.();
              openAddCoursesModal(singleAccountId);
            }}
          >
            Choose…
          </Button>
          <Button
            size="xs"
            variant="default"
            disabled={addingSelected || selectedCourses.length === 0}
            onClick={() => void handleAddSelected()}
          >
            <Plus className="size-3.5" aria-hidden="true" />
            {addingSelected
              ? "Adding…"
              : isPartialSelection
                ? `Add & Sync (${selectedCourses.length})`
                : "Add & Sync"}
          </Button>
        </div>
      </div>

      <ul className="divide-y divide-border/70 border-t border-border/70 list-none m-0 p-0">
        {visibleList.map((course) => {
          const key = courseKey(course);
          const busy = dismissingKey === key;
          const isSelected = !excludedKeys.has(key);
          const formattedTerm = formatCourseTerm(course, termDisplayStyle);
          return (
            <li
              key={key}
              className={cn(
                "flex items-center justify-between gap-3 text-[13.5px]",
                compact ? "px-3.5 py-2" : "px-4 py-2",
              )}
            >
              <div className="min-w-0 flex-1 flex items-center gap-2.5">
                {hasMultiple && (
                  <Checkbox
                    checked={isSelected}
                    aria-label={`Select ${course.courseCode}`}
                    onCheckedChange={(checked) =>
                      toggleCourseSelection(key, checked)
                    }
                  />
                )}
                <div className="min-w-0 flex-1 flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
                  <span className="font-semibold text-foreground shrink-0">
                    {course.courseCode}
                  </span>
                  <span className="text-foreground/90 truncate">
                    {course.name}
                  </span>
                  <span
                    title={formatTermTooltip(formattedTerm, [course.termName])}
                    className="text-xs text-muted-foreground shrink-0 tabular-nums"
                  >
                    {formattedTerm} · {course.institutionName}
                  </span>
                </div>
              </div>
              <button
                type="button"
                disabled={busy}
                aria-label={`Dismiss ${course.courseCode}`}
                onClick={() => void handleDismissOne(course)}
                className="inline-flex items-center justify-center size-6 rounded-md text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] cursor-pointer shrink-0 transition-[background-color,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] disabled:opacity-50"
              >
                <X className="size-3.5" aria-hidden="true" />
              </button>
            </li>
          );
        })}
        {overflowCount > 0 && (
          <li
            className={cn(
              "py-1.5 text-xs text-muted-foreground tabular-nums",
              compact ? "px-3.5" : "px-4",
            )}
          >
            and {overflowCount} more{" "}
            {overflowCount === 1 ? "course" : "courses"}
          </li>
        )}
      </ul>
    </section>
  );
}
