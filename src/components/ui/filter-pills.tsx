import { cn } from "@/lib/utils";

export interface FilterPillOption<T extends string = string> {
  id: T;
  label: string;
  count?: number;
  disabled?: boolean;
  title?: string;
}

export interface FilterPillsProps<T extends string = string> {
  options: readonly FilterPillOption<T>[];
  value: T;
  onChange: (value: T) => void;
  ariaLabel?: string;
  "aria-label"?: string;
  variant?: "tonal" | "primary";
  size?: "sm" | "default";
  className?: string;
}

export function FilterPills<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel,
  "aria-label": ariaLabelProp,
  variant = "tonal",
  size = "sm",
  className,
}: FilterPillsProps<T>) {
  const groupLabel = ariaLabel ?? ariaLabelProp ?? "Filters";

  return (
    <div
      data-slot="filter-pills"
      role="group"
      aria-label={groupLabel}
      className={cn("flex flex-wrap items-center gap-1", className)}
    >
      {options.map((option) => {
        const selected = option.id === value;
        return (
          <button
            key={option.id}
            type="button"
            disabled={option.disabled}
            title={option.title}
            aria-pressed={selected}
            onClick={() => onChange(option.id)}
            className={cn(
              "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-lg transition-[background-color,color] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] outline-none focus-visible:ring-2 focus-visible:ring-ring/40 disabled:pointer-events-none disabled:opacity-50 cursor-pointer select-none",
              size === "sm" ? "h-7 px-2.5 text-xs" : "h-8 px-3 text-[13.5px]",
              selected
                ? variant === "primary"
                  ? "bg-primary text-primary-foreground font-medium shadow-2xs"
                  : "bg-accent text-accent-foreground font-medium"
                : "bg-transparent text-muted-foreground font-normal hover:bg-[var(--surface-hover)] hover:text-foreground",
            )}
          >
            <span>{option.label}</span>
            {option.count !== undefined && (
              <span
                className={cn(
                  "tabular-nums",
                  selected ? "opacity-85" : "text-muted-foreground/80",
                )}
              >
                ({option.count})
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}
