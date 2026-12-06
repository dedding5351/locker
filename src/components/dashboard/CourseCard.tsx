import type { KeyboardEvent, MouseEvent } from "react";
import type { CourseSummary } from "../../lib/types";
import { formatRelativeTime, getCourseAccent } from "../../lib/aurora";
import {
  compactInstitutionDomain,
  formatCourseDisplay,
} from "../../lib/course-display";
import type { CourseTab } from "../../stores/ui-store";
import { cn } from "@/lib/utils";
import { Card } from "../ui";

export interface CourseCardProps {
  course: CourseSummary;
  onOpen: (courseId: number, tab?: CourseTab) => void;
  /** Passed only when >1 Canvas account exists; renders plain typographic provenance. */
  institutionName?: string;
}

function pluralCount(
  count: number,
  singular: string,
  pluralLabel = `${singular}s`,
): string {
  return `${count} ${count === 1 ? singular : pluralLabel}`;
}

const FOOTER_LINK_CLASS =
  "whitespace-nowrap text-[13.5px] text-muted-foreground hover:text-foreground focus-visible:text-foreground underline-offset-4 hover:underline cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-xs transition-colors duration-150 ease-[var(--ease-out-quart)]";

export function CourseCard({
  course,
  onOpen,
  institutionName,
}: CourseCardProps) {
  const accent = getCourseAccent(course.accentHue);
  const display = formatCourseDisplay(course);
  const totalReadings = course.filesCount + course.linkedResourcesCount;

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
        "group relative flex flex-col overflow-hidden cursor-pointer outline-none shadow-none",
        "transition-[background-color,border-color] duration-150 ease-[var(--ease-out-quart)]",
        "hover:border-[var(--border-strong)] hover:bg-[var(--surface-hover)]",
        "focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background",
      )}
    >
      <div className="flex flex-1 flex-col px-4 py-3.5">
        <h3 className="line-clamp-2 text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground">
          {display.cleanTitle}
        </h3>

        <div className="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[13.5px] text-muted-foreground min-w-0">
          <span
            aria-hidden="true"
            className="size-2 shrink-0 rounded-full"
            style={{ backgroundColor: accent.dotColor }}
          />
          <span className="font-medium text-secondary-foreground truncate">
            {display.shortCode}
          </span>
          {institutionName && (
            <>
              <span aria-hidden="true" className="text-muted-foreground/55">
                ·
              </span>
              <span
                data-testid="course-institution-badge"
                title={institutionName}
                className="truncate text-muted-foreground"
              >
                {compactInstitutionDomain(institutionName)}
              </span>
            </>
          )}
          {course.instructorNames.length > 0 && (
            <>
              <span aria-hidden="true" className="text-muted-foreground/55">
                ·
              </span>
              <span className="truncate">
                {course.instructorNames.join(" · ")}
              </span>
            </>
          )}
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-border/70 px-4 py-2 text-[13.5px] tabular-nums text-muted-foreground">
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
          <span aria-hidden="true" className="text-muted-foreground/55">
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
          <span aria-hidden="true" className="text-muted-foreground/55">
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
        {course.syncStatus === "error" ? (
          <span className="inline-flex items-center gap-1.5 shrink-0 whitespace-nowrap font-medium text-[var(--status-error)]">
            <span
              aria-hidden="true"
              className="size-1.5 rounded-full bg-[var(--status-error)]"
            />
            Sync error
          </span>
        ) : course.syncStatus === "syncing" ? (
          <span className="inline-flex items-center gap-1.5 shrink-0 whitespace-nowrap font-medium text-[var(--status-info)]">
            <span
              aria-hidden="true"
              className="size-1.5 rounded-full bg-[var(--status-info)]"
            />
            Syncing…
          </span>
        ) : course.syncStatus === "partial" ? (
          <span className="inline-flex items-center gap-1.5 shrink-0 whitespace-nowrap text-[var(--status-warning)]">
            <span
              aria-hidden="true"
              className="size-1.5 rounded-full bg-[var(--status-warning)]"
            />
            Partial sync
          </span>
        ) : (
          <span className="shrink-0 whitespace-nowrap text-muted-foreground/80">
            {course.lastSyncedAt
              ? formatRelativeTime(course.lastSyncedAt)
              : "Not synced"}
          </span>
        )}
      </div>
    </Card>
  );
}
