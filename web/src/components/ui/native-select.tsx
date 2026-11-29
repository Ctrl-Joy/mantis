import * as React from "react";
import { cn } from "@/lib/utils";
import { inputClasses } from "./input";

const CHEVRON = `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23888' stroke-width='2'%3E%3Cpath d='M4 6l4 4 4-4'/%3E%3C/svg%3E")`;

/**
 * shadcn/ui NativeSelect: a styled native <select>. The app's filters rely on the
 * native `onChange(e.target.value)` contract, so this is used instead of the Radix Select.
 */
export const NativeSelect = React.forwardRef<HTMLSelectElement, React.SelectHTMLAttributes<HTMLSelectElement>>(function NativeSelect({ className, style, children, ...props }, ref) {
  return (
    <select
      ref={ref}
      className={cn(inputClasses, "cursor-pointer appearance-none bg-[length:12px] bg-[position:right_8px_center] bg-no-repeat pr-7", className)}
      style={{ backgroundImage: CHEVRON, ...style }}
      {...props}
    >
      {children}
    </select>
  );
});
