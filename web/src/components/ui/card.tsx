import * as React from "react";
import { cn } from "@/lib/utils";

export const Card = React.forwardRef<HTMLElement, React.HTMLAttributes<HTMLElement>>(function Card({ className, ...props }, ref) {
  return <section ref={ref} className={cn("rounded-md border border-border bg-panel", className)} {...props} />;
});

export const CardHeader = React.forwardRef<HTMLElement, React.HTMLAttributes<HTMLElement>>(function CardHeader({ className, ...props }, ref) {
  return <header ref={ref} className={cn("flex h-10 items-center justify-between gap-2 border-b border-border px-3", className)} {...props} />;
});

export const CardTitle = React.forwardRef<HTMLHeadingElement, React.HTMLAttributes<HTMLHeadingElement>>(function CardTitle({ className, ...props }, ref) {
  return <h2 ref={ref} className={cn("truncate text-sm font-semibold", className)} {...props} />;
});

export const CardContent = React.forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(function CardContent({ className, ...props }, ref) {
  return <div ref={ref} className={className} {...props} />;
});
