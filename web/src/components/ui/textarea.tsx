import * as React from "react";
import { cn } from "@/lib/utils";
import { inputClasses } from "./input";

// Line height is an arbitrary property so a `text-xs` override keeps the 20px rhythm
// (tailwind-merge would otherwise drop a `leading-*` class that precedes a font size).
export const Textarea = React.forwardRef<HTMLTextAreaElement, React.TextareaHTMLAttributes<HTMLTextAreaElement>>(function Textarea({ className, ...props }, ref) {
  return <textarea ref={ref} className={cn(inputClasses, "h-auto py-1.5 [line-height:1.25rem]", className)} {...props} />;
});
