import type { KeyboardEvent, MouseEvent } from "react";
import { Grid2X2, List } from "lucide-react";
import type { CourseSummary } from "../../lib/types";
import { getCourseAccent } from "../../lib/aurora";
import {
  compactInstitutionDomain,
  formatCourseDisplay,
} from "../../lib/course-display";
import { formatTermTooltip, type TermGroup } from "../../lib/term";
import type { ArchiveViewMode, CourseTab } from "../../stores/ui-store";
import { cn } from "@/lib/utils";
import { CourseCard } from "./CourseCard";

export interface ArchiveCourseLedgerProps {
  groups: TermGroup<CourseSummary>[];
  totalPastCourses: number;
  viewMode: ArchiveViewMode;
  onViewModeChange: (mode: ArchiveViewMode) => void;
  /** Passed only when >1 Canvas account exists; maps institutionId to display name. */
  institutionNames?: ReadonlyMap<string, string>;
  onOpenCourse: (courseId: number, tab?: CourseTab) => void;
}

function pluralWord(
  count: number,
  singular: string,
  pluralLabel = `${singular}s`,
): string {
  return count === 1 ? singular : pluralLabel;
}

function pluralCount(
  count: number,
  singular: string,
  pluralLabel = `${singular}s`,
): string {
  return `${count} ${pluralWord(count, singular, pluralLabel)}`;
}

const LEDGER_LINK_CLASS =
  "whitespace-nowrap text-xs text-muted-foreground hover:text-foreground focus-visible:text-foreground underline-offset-4 hover:underline cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 rounded-xs transition-colors duration-150 ease-[var(--ease-out-quart)]";

const TOGGLE_BUTTON_BASE =
  "inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-[13.5px] cursor-pointer outline-none transition-[background-color,color] duration-150 ease-[var(--ease-out-quart)] focus-visible:ring-2 focus-visible:ring-ring/40 select-none";

export function ArchiveCourseLedger({
  groups,
  totalPastCourses,
  viewMode,
  onViewModeChange,
  institutionNames,
  onOpenCourse,
}: ArchiveCourseLedgerProps) {
  function resolveInstitutionName(course: CourseSummary): string | undefined {
    if (!institutionNames) return undefined;
    return course.institutionName ?? institutionNames.get(course.institutionId);
  }

  function handleTabClick(
    e: MouseEvent<HTMLButtonElement>,
    courseId: number,
    tab: CourseTab,
  ) {
    e.stopPropagation();
    onOpenCourse(courseId, tab);
  }

  function handleTabKeyDown(
    e: KeyboardEvent<HTMLButtonElement>,
    courseId: number,
    tab: CourseTab,
  ) {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      onOpenCourse(courseId, tab);
    }
  }

  return (
    <section aria-labelledby="past-courses-heading" className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-baseline gap-2">
          <h2
            id="past-courses-heading"
            className="text-[15px] font-semibold leading-snug tracking-[-0.015em] text-foreground"
          >
            Past courses
          </h2>
          <span className="text-[13.5px] tabular-nums text-muted-foreground">
            · {totalPastCourses} {pluralWord(totalPastCourses, "course")}
          </span>
        </div>

        <div
          role="group"
          aria-label="Past courses layout"
          className="inline-flex items-center rounded-lg bg-[var(--surface-sunken)] p-0.5"
        >
          <button
            type="button"
            aria-pressed={viewMode === "ledger"}
            onClick={() => onViewModeChange("ledger")}
            className={cn(
              TOGGLE_BUTTON_BASE,
              viewMode === "ledger"
                ? "bg-card font-medium text-foreground shadow-2xs"
                : "font-normal text-muted-foreground hover:text-foreground",
            )}
          >
            <List className="size-3.5 shrink-0" aria-hidden="true" />
            <span>Ledger</span>
          </button>
          <button
            type="button"
            aria-pressed={viewMode === "cards"}
            onClick={() => onViewModeChange("cards")}
            className={cn(
              TOGGLE_BUTTON_BASE,
              viewMode === "cards"
                ? "bg-card font-medium text-foreground shadow-2xs"
                : "font-normal text-muted-foreground hover:text-foreground",
            )}
          >
            <Grid2X2 className="size-3.5 shrink-0" aria-hidden="true" />
            <span>Cards</span>
          </button>
        </div>
      </div>

      {viewMode === "cards" ? (
        <div className="space-y-6">
          {groups.map((group) => (
            <div key={group.label} className="space-y-3">
              <div className="flex items-baseline gap-2">
                <h3
                  title={formatTermTooltip(group.label, group.rawNames)}
                  className="text-[13.5px] font-semibold text-secondary-foreground"
                >
                  {group.label}
                </h3>
                <span className="text-xs tabular-nums text-muted-foreground">
                  {group.courses.length}{" "}
                  {pluralWord(group.courses.length, "course")}
                </span>
              </div>
              <div className="grid grid-cols-1 @2xl:grid-cols-2 @4xl:grid-cols-3 gap-3.5">
                {group.courses.map((course) => (
                  <CourseCard
                    key={course.id}
                    course={course}
                    institutionName={resolveInstitutionName(course)}
                    onOpen={onOpenCourse}
                  />
                ))}
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="space-y-5">
          {groups.map((group) => (
            <div key={group.label} className="space-y-2">
              <div className="flex items-baseline gap-2">
                <h3
                  title={formatTermTooltip(group.label, group.rawNames)}
                  className="text-[13.5px] font-semibold text-secondary-foreground"
                >
                  {group.label}
                </h3>
                <span className="text-xs tabular-nums text-muted-foreground">
                  {group.courses.length}{" "}
                  {pluralWord(group.courses.length, "course")}
                </span>
              </div>

              <div className="rounded-xl border border-border bg-card divide-y divide-border overflow-hidden">
                {group.courses.map((course) => {
                  const display = formatCourseDisplay(course);
                  const accent = getCourseAccent(course.accentHue);
                  const institutionName = resolveInstitutionName(course);
                  const totalReadings =
                    course.filesCount + course.linkedResourcesCount;

                  return (
                    <div
                      key={course.id}
                      role="button"
                      tabIndex={0}
                      title={display.fullTooltip}
                      aria-label={`Open ${course.courseCode} ${course.name}`}
                      onClick={() => onOpenCourse(course.id, "overview")}
                      onKeyDown={(e) => {
                        if (e.target !== e.currentTarget) return;
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          onOpenCourse(course.id, "overview");
                        }
                      }}
                      className="flex flex-col @2xl:flex-row @2xl:items-center justify-between gap-2 @2xl:gap-4 px-4 py-2.5 cursor-pointer outline-none transition-[background-color,border-color] duration-150 ease-[var(--ease-out-quart)] hover:bg-[var(--surface-hover)] focus-visible:bg-[var(--surface-hover)] focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/40"
                    >
                      <div className="min-w-0 flex-1 flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
                        <span
                          aria-hidden="true"
                          className="size-2 shrink-0 self-center rounded-full"
                          style={{ backgroundColor: accent.dotColor }}
                        />
                        <span className="text-[13.5px] font-semibold text-foreground shrink-0">
                          {display.shortCode}
                        </span>
                        <span className="min-w-0 max-w-full text-[13.5px] font-medium text-foreground truncate">
                          {display.cleanTitle}
                        </span>
                        {institutionName ? (
                          <>
                            <span
                              aria-hidden="true"
                              className="text-xs text-muted-foreground/60 shrink-0"
                            >
                              ·
                            </span>
                            <span
                              data-testid="course-institution-badge"
                              title={institutionName}
                              className="text-xs text-muted-foreground shrink-0"
                            >
                              {compactInstitutionDomain(institutionName)}
                            </span>
                          </>
                        ) : (
                          course.instructorNames.length > 0 && (
                            <span className="hidden @3xl:inline text-xs text-muted-foreground truncate">
                              · {course.instructorNames[0]}
                            </span>
                          )
                        )}
                      </div>

                      <div className="shrink-0 flex flex-wrap items-center gap-x-1.5 gap-y-1 pl-4 @2xl:pl-0 text-xs tabular-nums text-muted-foreground">
                        {course.syncStatus === "error" && (
                          <>
                            <span className="font-medium text-[var(--status-error)]">
                              Error
                            </span>
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/55"
                            >
                              ·
                            </span>
                          </>
                        )}
                        {course.syncStatus === "syncing" && (
                          <>
                            <span className="font-medium text-[var(--status-info)]">
                              Syncing…
                            </span>
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/55"
                            >
                              ·
                            </span>
                          </>
                        )}
                        {course.syncStatus === "partial" && (
                          <>
                            <span className="text-[var(--status-warning)]">
                              Partial sync
                            </span>
                            <span
                              aria-hidden="true"
                              className="text-muted-foreground/55"
                            >
                              ·
                            </span>
                          </>
                        )}
                        <button
                          type="button"
                          title={`Open ${display.shortCode} modules`}
                          onClick={(e) =>
                            handleTabClick(e, course.id, "modules")
                          }
                          onKeyDown={(e) =>
                            handleTabKeyDown(e, course.id, "modules")
                          }
                          className={LEDGER_LINK_CLASS}
                        >
                          {pluralCount(course.modulesCount, "module")}
                        </button>
                        <span
                          aria-hidden="true"
                          className="text-muted-foreground/60"
                        >
                          ·
                        </span>
                        <button
                          type="button"
                          title={`Open ${display.shortCode} readings`}
                          onClick={(e) =>
                            handleTabClick(e, course.id, "readings")
                          }
                          onKeyDown={(e) =>
                            handleTabKeyDown(e, course.id, "readings")
                          }
                          className={LEDGER_LINK_CLASS}
                        >
                          {pluralCount(totalReadings, "reading")}
                        </button>
                        <span
                          aria-hidden="true"
                          className="text-muted-foreground/60"
                        >
                          ·
                        </span>
                        <button
                          type="button"
                          title={`Open ${display.shortCode} submissions`}
                          onClick={(e) =>
                            handleTabClick(e, course.id, "my_work")
                          }
                          onKeyDown={(e) =>
                            handleTabKeyDown(e, course.id, "my_work")
                          }
                          className={LEDGER_LINK_CLASS}
                        >
                          {pluralCount(course.submissionsCount, "submission")}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
