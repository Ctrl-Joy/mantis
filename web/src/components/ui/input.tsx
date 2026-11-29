import * as React from "react";
import { cn } from "@/lib/utils";

export const inputClasses =
  "h-8 w-full rounded border border-border bg-panel px-2.5 text-sm text-fg placeholder:text-fg-subtle focus:border-accent focus:outline-none focus:ring-1 focus:ring-accent/40";

export const Input = React.forwardRef<HTMLInputElement, React.InputHTMLAttributes<HTMLInputElement>>(function Input({ className, type, ...props }, ref) {
  return <input ref={ref} type={type} className={cn(inputClasses, className)} {...props} />;
});
