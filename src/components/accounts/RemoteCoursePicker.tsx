import { useMemo, useState, type ReactNode } from "react";
import { CheckCircle2, Search, X } from "lucide-react";
import type { RemoteCourseSummary } from "../../lib/types";
import { formatRelativeTime } from "../../lib/aurora";
import {
  formatCourseDisplay,
  isRemoteCourseCurrent,
} from "../../lib/course-display";
import {
  buildTermDateLookup,
  formatCourseTerm,
  formatTermTooltip,
  groupCoursesByTerm,
} from "../../lib/term";
import { useUiStore } from "../../stores/ui-store";
import { cn } from "@/lib/utils";
import {
  Button,
  Checkbox,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Skeleton,
} from "../ui";

export type AvailabilityFilter = "all" | "available" | "active";

/**
 * - `add`: incremental Add Courses flow. Courses already in the vault are
 *   marked and quick actions target only new courses.
 * - `initial`: first-run onboarding. Quick actions target every course.
 */
export type RemoteCoursePickerMode = "add" | "initial";

export interface RemoteCoursePickerProps {
  courses: RemoteCourseSummary[];
  selectedIds: ReadonlySet<number>;
  onSelectedIdsChange: (next: Set<number>) => void;
  mode?: RemoteCoursePickerMode;
  loading?: boolean;
  /** Accessible label for the search input. */
  searchLabel?: string;
  /** Rendered in place of the course list (e.g. a fetch error with retry). */
  errorSlot?: ReactNode;
  /** Rendered at the end of the scrollable list (e.g. a submit error). */
  listFooter?: ReactNode;
  className?: string;
  toolbarClassName?: string;
  listClassName?: string;
}

export function isCourseInVault(course: RemoteCourseSummary): boolean {
  return Boolean(course.alreadyAdded || course.alreadySynced);
}

export function RemoteCoursePicker({
  courses,
  selectedIds,
  onSelectedIdsChange,
  mode = "add",
  loading = false,
  searchLabel = "Filter remote courses",
  errorSlot,
  listFooter,
  className,
  toolbarClassName,
  listClassName,
}: RemoteCoursePickerProps) {
  const termDisplayStyle = useUiStore((s) => s.termDisplayStyle);
  const [searchQuery, setSearchQuery] = useState("");
  const [termFilter, setTermFilter] = useState<string>("all");
  const [availabilityFilter, setAvailabilityFilter] =
    useState<AvailabilityFilter>("all");

  const isAddMode = mode === "add";

  const dateLookup = useMemo(() => buildTermDateLookup(courses), [courses]);

  const currentCourseIds = useMemo(() => {
    const ids = new Set<number>();
    for (const c of courses) {
      if (isRemoteCourseCurrent(c, courses)) {
        ids.add(c.id);
      }
    }
    return ids;
  }, [courses]);

  const terms = useMemo(
    () => groupCoursesByTerm(courses, termDisplayStyle).map((g) => g.label),
    [courses, termDisplayStyle],
  );

  const effectiveTermFilter =
    termFilter !== "all" && !terms.includes(termFilter) ? "all" : termFilter;

  const selectable = useMemo(
    () => courses.filter((c) => !c.accessRestricted),
    [courses],
  );

  const availableUnsynced = useMemo(
    () => selectable.filter((c) => !isCourseInVault(c)),
    [selectable],
  );

  const syncedCount = useMemo(
    () => courses.filter((c) => isCourseInVault(c)).length,
    [courses],
  );

  // Pool targeted by quick actions: new courses only when adding to an existing vault
  const quickPool = isAddMode ? availableUnsynced : selectable;
  const quickActivePool = useMemo(
    () => quickPool.filter((c) => currentCourseIds.has(c.id)),
    [quickPool, currentCourseIds],
  );

  const showActiveFilterPill = currentCourseIds.size > 0;
  const effectiveAvailabilityFilter: AvailabilityFilter =
    availabilityFilter === "active" && !showActiveFilterPill
      ? "all"
      : availabilityFilter;

  const filteredCourses = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return courses.filter((c) => {
      const formattedTerm = formatCourseTerm(
        c,
        termDisplayStyle,
        dateLookup(c),
      );
      if (
        effectiveTermFilter !== "all" &&
        formattedTerm !== effectiveTermFilter
      ) {
        return false;
      }
      if (effectiveAvailabilityFilter === "available" && isCourseInVault(c)) {
        return false;
      }
      if (
        effectiveAvailabilityFilter === "active" &&
        !currentCourseIds.has(c.id)
      ) {
        return false;
      }
      if (q) {
        const display = formatCourseDisplay(c);
        const hay =
          `${c.courseCode} ${c.name} ${display.shortCode} ${display.cleanTitle} ${c.termName} ${formattedTerm} ${c.instructorNames.join(" ")}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [
    courses,
    effectiveTermFilter,
    effectiveAvailabilityFilter,
    currentCourseIds,
    searchQuery,
    termDisplayStyle,
    dateLookup,
  ]);

  const groupedCourses = useMemo(
    () => groupCoursesByTerm(filteredCourses, termDisplayStyle),
    [filteredCourses, termDisplayStyle],
  );

  const hasActiveFilters =
    searchQuery !== "" ||
    effectiveTermFilter !== "all" ||
    effectiveAvailabilityFilter !== "all";

  function toggleCourse(remoteId: number) {
    const next = new Set(selectedIds);
    if (next.has(remoteId)) next.delete(remoteId);
    else next.add(remoteId);
    onSelectedIdsChange(next);
  }

  function toggleTermGroup(groupCourses: RemoteCourseSummary[]) {
    const targets = groupCourses.filter(
      (c) => !c.accessRestricted && (!isAddMode || !isCourseInVault(c)),
    );
    const pool =
      targets.length > 0
        ? targets
        : groupCourses.filter((c) => !c.accessRestricted);
    if (pool.length === 0) return;

    const allSelected = pool.every((c) => selectedIds.has(c.id));
    const next = new Set(selectedIds);
    if (allSelected) {
      for (const c of pool) next.delete(c.id);
    } else {
      for (const c of pool) next.add(c.id);
    }
    onSelectedIdsChange(next);
  }

  function clearFilters() {
    setSearchQuery("");
    setTermFilter("all");
    setAvailabilityFilter("all");
  }

  const availabilityOptions = useMemo(() => {
    const base: Array<{ id: AvailabilityFilter; label: string }> = [
      { id: "all", label: "All" },
      { id: "available", label: `Available (${availableUnsynced.length})` },
    ];
    if (showActiveFilterPill) {
      base.push({ id: "active", label: `Active (${currentCourseIds.size})` });
    }
    return base;
  }, [availableUnsynced.length, showActiveFilterPill, currentCourseIds.size]);

  const showActiveQuickAction =
    quickActivePool.length > 0 && quickActivePool.length < quickPool.length;

  return (
    <div className={cn("@container flex flex-col min-h-0", className)}>
      {/* Search, term & availability filters */}
      <div className={cn("space-y-2.5 shrink-0", toolbarClassName)}>
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative flex-1 min-w-[200px]">
            <Search className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <Input
              aria-label={searchLabel}
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Search by course code, title, or instructor"
              className="pl-8 pr-8 h-8.5 text-[13.5px] bg-card"
            />
            {searchQuery && (
              <button
                type="button"
                aria-label="Clear course search"
                onClick={() => setSearchQuery("")}
                className="absolute right-2 top-1/2 -translate-y-1/2 rounded-md p-0.5 text-muted-foreground hover:text-foreground hover:bg-[var(--surface-hover)] transition-[background-color,color] duration-[var(--duration-fast)] cursor-pointer"
              >
                <X className="size-3.5" />
              </button>
            )}
          </div>

          <Select value={effectiveTermFilter} onValueChange={setTermFilter}>
            <SelectTrigger
              aria-label="Filter by term"
              className="h-8.5 text-[13.5px] w-[156px]"
            >
              <SelectValue placeholder="All Terms" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All Terms</SelectItem>
              {terms.map((t) => (
                <SelectItem key={t} value={t}>
                  {t}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2.5">
            <div
              role="group"
              aria-label="Filter by availability"
              className="inline-flex flex-wrap items-center rounded-lg bg-[var(--surface-sunken)] p-0.5 border border-border/60"
            >
              {availabilityOptions.map((opt) => {
                const selected = effectiveAvailabilityFilter === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => setAvailabilityFilter(opt.id)}
                    className={cn(
                      "h-7 px-2.5 rounded-md text-xs whitespace-nowrap tabular-nums cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring/40 transition-[background-color,color,box-shadow] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
                      selected
                        ? "bg-card text-foreground font-medium shadow-2xs"
                        : "text-muted-foreground hover:text-foreground",
                    )}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
            {isAddMode && syncedCount > 0 && (
              <span className="text-xs text-muted-foreground tabular-nums">
                {syncedCount} in vault
              </span>
            )}
          </div>

          <div className="flex items-center gap-1">
            <Button
              size="xs"
              variant="ghost"
              disabled={quickPool.length === 0}
              onClick={() =>
                onSelectedIdsChange(new Set(quickPool.map((c) => c.id)))
              }
            >
              {isAddMode ? "Select All New" : "Select All"}
            </Button>
            {showActiveQuickAction && (
              <Button
                size="xs"
                variant="ghost"
                onClick={() =>
                  onSelectedIdsChange(new Set(quickActivePool.map((c) => c.id)))
                }
              >
                {isAddMode ? "Active New" : "Active Only"}
              </Button>
            )}
            <Button
              size="xs"
              variant="ghost"
              disabled={selectedIds.size === 0}
              onClick={() => onSelectedIdsChange(new Set())}
            >
              Clear
            </Button>
          </div>
        </div>
      </div>

      {/* Term-grouped hairline course ledger */}
      <div className={cn("overflow-y-auto space-y-4", listClassName)}>
        {loading ? (
          <div className="space-y-2.5" aria-label="Loading courses">
            <Skeleton className="h-4 w-24" />
            <div className="space-y-1.5">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </div>
          </div>
        ) : errorSlot ? (
          errorSlot
        ) : groupedCourses.length === 0 ? (
          <div className="py-10 text-center space-y-2.5">
            <p className="text-[13.5px] font-medium text-foreground">
              {courses.length === 0
                ? "No courses returned by this Canvas account."
                : "No courses match your search or filters."}
            </p>
            {hasActiveFilters && (
              <Button size="xs" variant="outline" onClick={clearFilters}>
                Clear Filters
              </Button>
            )}
          </div>
        ) : (
          groupedCourses.map((group) => {
            const selectableInGroup = group.courses.filter(
              (c) => !c.accessRestricted && (!isAddMode || !isCourseInVault(c)),
            );
            const allTermSelected =
              selectableInGroup.length > 1 &&
              selectableInGroup.every((c) => selectedIds.has(c.id));

            return (
              <section key={group.label} className="space-y-1.5">
                <div className="flex items-center justify-between gap-2 px-0.5">
                  <h3
                    title={formatTermTooltip(group.label, group.rawNames)}
                    className="text-[13px] font-semibold text-foreground"
                  >
                    {group.label}
                  </h3>
                  <div className="flex items-center gap-2.5 text-xs text-muted-foreground tabular-nums">
                    {selectableInGroup.length > 1 && (
                      <button
                        type="button"
                        onClick={() => toggleTermGroup(group.courses)}
                        className="font-medium text-muted-foreground hover:text-primary cursor-pointer transition-colors duration-[var(--duration-fast)]"
                      >
                        {allTermSelected ? "Deselect term" : "Select term"}
                      </button>
                    )}
                    <span>
                      {group.courses.length}{" "}
                      {group.courses.length === 1 ? "course" : "courses"}
                    </span>
                  </div>
                </div>

                <div className="divide-y divide-border border-y border-border/80">
                  {group.courses.map((c) => (
                    <RemoteCourseRow
                      key={c.id}
                      course={c}
                      checked={selectedIds.has(c.id)}
                      isCurrent={currentCourseIds.has(c.id)}
                      showVaultState={isAddMode}
                      onToggle={() => toggleCourse(c.id)}
                    />
                  ))}
                </div>
              </section>
            );
          })
        )}

        {listFooter}
      </div>
    </div>
  );
}

function RemoteCourseRow({
  course: c,
  checked,
  isCurrent,
  showVaultState,
  onToggle,
}: {
  course: RemoteCourseSummary;
  checked: boolean;
  isCurrent: boolean;
  showVaultState: boolean;
  onToggle: () => void;
}) {
  const inVault = showVaultState && isCourseInVault(c);
  const display = formatCourseDisplay(c);
  const hasDistinctTitle =
    display.cleanTitle.toLowerCase() !== display.shortCode.toLowerCase();

  const metaParts: string[] = [];
  if (c.instructorNames.length > 0) {
    metaParts.push(c.instructorNames.join(" · "));
  }
  if (inVault && c.lastSyncedAt) {
    metaParts.push(`Synced ${formatRelativeTime(c.lastSyncedAt)}`);
  }
  const subtitle = metaParts.join(" · ");

  return (
    <label
      title={display.fullTooltip}
      className={cn(
        "group flex items-center gap-3 px-2.5 py-2.5 cursor-pointer",
        "transition-colors duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
        checked
          ? "bg-accent/55"
          : inVault
            ? "bg-[var(--surface-sunken)]/35 hover:bg-[var(--surface-hover)]"
            : "hover:bg-[var(--surface-hover)]",
        c.accessRestricted && "opacity-50 pointer-events-none",
      )}
    >
      <Checkbox
        checked={checked}
        disabled={c.accessRestricted}
        aria-label={`Select ${display.shortCode} ${display.cleanTitle}`}
        onCheckedChange={onToggle}
        className="shrink-0"
      />

      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2 min-w-0">
          <span className="text-[13.5px] font-semibold tracking-[-0.01em] text-foreground shrink-0 tabular-nums">
            {display.shortCode}
          </span>
          {hasDistinctTitle && (
            <span className="text-[13.5px] font-medium text-secondary-foreground truncate">
              {display.cleanTitle}
            </span>
          )}
        </div>
        {subtitle && (
          <p className="text-[13px] text-muted-foreground truncate mt-0.5">
            {subtitle}
          </p>
        )}
      </div>

      {/* Honest, low-noise right-hand status (zero fake Active badges on past terms) */}
      <div className="shrink-0 text-[13px] flex items-center gap-1.5">
        {c.accessRestricted ? (
          <span className="text-muted-foreground font-medium">Restricted</span>
        ) : inVault ? (
          checked ? (
            <span className="font-medium text-primary">Re-sync</span>
          ) : c.syncStatus === "partial" ? (
            <span className="inline-flex items-center gap-1 font-medium text-[var(--status-warning)]">
              <CheckCircle2 className="size-3.5 shrink-0" />
              <span>In Vault (Partial)</span>
            </span>
          ) : (
            <span className="inline-flex items-center gap-1 font-medium text-[var(--status-success)]">
              <CheckCircle2 className="size-3.5 shrink-0" />
              <span>In Vault</span>
            </span>
          )
        ) : isCurrent ? (
          <span className="inline-flex items-center gap-1.5 font-medium text-[var(--status-success)]">
            <span
              aria-hidden="true"
              className="size-1.5 rounded-full bg-[var(--status-success)] shrink-0"
            />
            <span>Active</span>
          </span>
        ) : null}
      </div>
    </label>
  );
}
