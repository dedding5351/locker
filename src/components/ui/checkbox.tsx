import * as React from "react";
import { Check } from "lucide-react";
import { cn } from "@/lib/utils";

export interface CheckboxProps extends Omit<
  React.InputHTMLAttributes<HTMLInputElement>,
  "type"
> {
  onCheckedChange?: (checked: boolean) => void;
}

const Checkbox = React.forwardRef<HTMLInputElement, CheckboxProps>(
  (
    { className, checked, onChange, onCheckedChange, disabled, ...props },
    ref,
  ) => {
    return (
      <span
        data-slot="checkbox"
        className={cn(
          "relative inline-flex size-4 shrink-0 items-center justify-center align-middle",
          className,
        )}
      >
        <input
          ref={ref}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          onChange={(event) => {
            onChange?.(event);
            onCheckedChange?.(event.target.checked);
          }}
          className="peer absolute inset-0 z-10 m-0 size-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
          {...props}
        />
        <span
          aria-hidden="true"
          className={cn(
            "pointer-events-none flex size-4 items-center justify-center rounded-[5px] border border-[var(--border-strong)] bg-card text-primary-foreground shadow-2xs transition-[background-color,border-color,box-shadow] duration-[var(--duration-fast)] ease-[var(--ease-out-quart)]",
            "peer-hover:border-primary/70",
            "peer-checked:border-primary peer-checked:bg-primary",
            "peer-focus-visible:ring-2 peer-focus-visible:ring-ring/40 peer-focus-visible:ring-offset-1 peer-focus-visible:ring-offset-background",
            "peer-disabled:opacity-50",
            "[&_svg]:opacity-0 peer-checked:[&_svg]:opacity-100",
          )}
        >
          <Check className="size-3 stroke-[2.5] transition-opacity duration-[var(--duration-fast)]" />
        </span>
      </span>
    );
  },
);
Checkbox.displayName = "Checkbox";

export { Checkbox };
