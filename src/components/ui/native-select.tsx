import * as React from "react";
import { ChevronDown } from "lucide-react";
import { cn } from "@/lib/utils";

export interface NativeSelectProps extends React.SelectHTMLAttributes<HTMLSelectElement> {
  wrapperClassName?: string;
}

const NativeSelect = React.forwardRef<HTMLSelectElement, NativeSelectProps>(
  ({ className, wrapperClassName, children, ...props }, ref) => {
    return (
      <div
        data-slot="native-select-wrapper"
        className={cn("relative inline-flex items-center", wrapperClassName)}
      >
        <select
          ref={ref}
          data-slot="native-select"
          className={cn(
            "h-8.5 w-full appearance-none rounded-lg border border-input bg-card pl-3 pr-8 text-[13.5px] text-foreground shadow-2xs transition-[background-color,border-color,box-shadow] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)] hover:bg-[var(--surface-hover)] hover:border-[var(--border-strong)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/30 disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer",
            className,
          )}
          {...props}
        >
          {children}
        </select>
        <ChevronDown
          aria-hidden="true"
          className="pointer-events-none absolute right-2.5 size-3.5 text-muted-foreground"
        />
      </div>
    );
  },
);
NativeSelect.displayName = "NativeSelect";

export { NativeSelect };
