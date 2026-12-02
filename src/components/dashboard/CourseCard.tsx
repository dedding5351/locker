import type { KeyboardEvent, MouseEvent } from "react";
import type { CourseSummary } from "../../lib/types";
import { formatRelativeTime, getCourseAccent } from "../../lib/aurora";
import {
  compactInstitutionDomain,
  formatCourseDisplay,
} from "../../lib/course-display";
import { formatSyncStatus } from "../../lib/format";
import type { CourseTab } from "../../stores/ui-store";
import { cn } from "@/lib/utils";
import { Badge, Card, type BadgeVariant } from "../ui";

export interface CourseCardProps {
  course: CourseSummary;
  onOpen: (courseId: number, tab?: CourseTab) => void;
  /** Passed only when >1 Canvas account exists; renders plain typographic provenance. */
  institutionName?: string;
}

function statusBadgeVariant(status: CourseSummary["syncStatus"]): BadgeVariant {
  switch (status) {
    case "synced":
      return "success";
    case "syncing":
      return "info";
    case "partial":
      return "warning";
    case "error":
      return "destructive";
    default:
      return "secondary";
  }
}

function pluralCount(
  count: number,
  singular: string,
  pluralLabel = `${singular}s`,
): string {
  return `${count} ${count === 1 ? singular : pluralLabel}`;
}

const FOOTER_LINK_CLASS =
  "whitespace-nowrap text-[13.5px] text-muted-foreground hover:text-foreground focus-visible:text-foreground underline-offset-4 hover:underline cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-xs transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]";

export function CourseCard({
  course,
  onOpen,
  institutionName,
}: CourseCardProps) {
  const accent = getCourseAccent(course.accentHue);
  const display = formatCourseDisplay(course);
  const totalReadings = course.filesCount + course.linkedResourcesCount;
  const isSynced = course.syncStatus === "synced";

  function handleTabClick(e: MouseEvent<HTMLButtonElement>, tab: CourseTab) {
    e.stopPropagation();
    onOpen(course.id, tab);
  }

  function handleTabKeyDown(
    e: KeyboardEvent<HTMLButtonElement>,
    tab: CourseTab,
  ) {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      onOpen(course.id, tab);
    }
  }

  return (
    <Card
      onClick={() => onOpen(course.id, "overview")}
      role="button"
      tabIndex={0}
      title={display.fullTooltip}
      aria-label={`Open ${course.courseCode} ${course.name}`}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onOpen(course.id, "overview");
        }
      }}
      className={cn(
        "group relative flex flex-col overflow-hidden cursor-pointer outline-none",
        "transition-[transform,border-color,box-shadow] duration-[var(--duration-normal)] ease-[var(--ease-out-quart)]",
        "hover:-translate-y-px hover:border-[var(--border-strong)] hover:shadow-[0_6px_18px_-8px_rgba(17,22,35,0.18)]",
        "focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background",
        "motion-reduce:hover:translate-y-0",
      )}
    >
      <div className="flex flex-1 flex-col p-4">
        <div className="flex min-h-6 items-center justify-between gap-2">
          <div className="inline-flex min-w-0 items-center gap-2 text-[13.5px]">
            <span
              aria-hidden="true"
              className="size-2 shrink-0 rounded-full"
              style={{ backgroundColor: accent.dotColor }}
            />
            <span
              className={cn(
                "font-semibold text-foreground",
                institutionName ? "shrink-0 max-w-[60%] truncate" : "truncate",
              )}
            >
              {display.shortCode}
            </span>
            {institutionName && (
              <>
                <span
                  aria-hidden="true"
                  className="shrink-0 text-muted-foreground/60"
                >
                  ·
                </span>
                <span
                  data-testid="course-institution-badge"
                  title={institutionName}
                  className="truncate font-normal text-muted-foreground"
                >
                  {compactInstitutionDomain(institutionName)}
                </span>
              </>
            )}
          </div>
          {!isSynced && (
            <Badge
              variant={statusBadgeVariant(course.syncStatus)}
              className="text-[13.5px]"
            >
              {course.syncStatus === "error"
                ? "Error"
                : formatSyncStatus(course.syncStatus)}
            </Badge>
          )}
        </div>

        <h3 className="mt-2 line-clamp-2 text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
          {display.cleanTitle}
        </h3>

        {course.instructorNames.length > 0 && (
          <p className="mt-1 truncate text-[13.5px] text-muted-foreground">
            {course.instructorNames.join(" · ")}
          </p>
        )}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-border/70 px-4 py-2.5 text-[13.5px] tabular-nums text-muted-foreground">
        <div className="flex min-w-0 flex-wrap items-center gap-x-1 gap-y-0.5">
          <button
            type="button"
            title={`Open ${display.shortCode} modules`}
            onClick={(e) => handleTabClick(e, "modules")}
            onKeyDown={(e) => handleTabKeyDown(e, "modules")}
            className={FOOTER_LINK_CLASS}
          >
            {pluralCount(course.modulesCount, "module")}
          </button>
          <span aria-hidden="true" className="text-muted-foreground/60">
            ·
          </span>
          <button
            type="button"
            title={`Open ${display.shortCode} readings`}
            onClick={(e) => handleTabClick(e, "readings")}
            onKeyDown={(e) => handleTabKeyDown(e, "readings")}
            className={FOOTER_LINK_CLASS}
          >
            {pluralCount(totalReadings, "reading")}
          </button>
          <span aria-hidden="true" className="text-muted-foreground/60">
            ·
          </span>
          <button
            type="button"
            title={`Open ${display.shortCode} submissions`}
            onClick={(e) => handleTabClick(e, "my_work")}
            onKeyDown={(e) => handleTabKeyDown(e, "my_work")}
            className={FOOTER_LINK_CLASS}
          >
            {pluralCount(course.submissionsCount, "submission")}
          </button>
        </div>
        <span className="shrink-0 whitespace-nowrap text-muted-foreground/80">
          {course.lastSyncedAt
            ? formatRelativeTime(course.lastSyncedAt)
            : "Not synced"}
        </span>
      </div>
    </Card>
  );
}
