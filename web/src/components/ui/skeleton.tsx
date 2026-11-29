import * as React from "react";
import { cn } from "@/lib/utils";

/** Uses the `.skeleton` pulse from index.css (honours prefers-reduced-motion). */
export function Skeleton({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div aria-hidden className={cn("skeleton h-4", className)} {...props} />;
}
