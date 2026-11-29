import { cva, type VariantProps } from "class-variance-authority";
import * as React from "react";
import { cn } from "@/lib/utils";

export const badgeVariants = cva("inline-flex h-5 items-center gap-1 whitespace-nowrap rounded border px-1.5 text-2xs font-medium", {
  variants: {
    tone: {
      neutral: "bg-muted text-fg-muted border-transparent",
      accent: "bg-accent/10 text-accent border-accent/30",
      critical: "bg-sev-critical/10 text-sev-critical border-sev-critical/30",
      high: "bg-sev-high/10 text-sev-high border-sev-high/30",
      medium: "bg-sev-medium/10 text-sev-medium border-sev-medium/30",
      low: "bg-sev-low/10 text-sev-low border-sev-low/30",
      info: "bg-sev-info/10 text-sev-info border-sev-info/30",
      outline: "bg-transparent text-fg-muted border-border",
    },
    mono: { true: "font-mono", false: "" },
  },
  defaultVariants: { tone: "neutral", mono: false },
});

export type Tone = NonNullable<VariantProps<typeof badgeVariants>["tone"]>;

export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement>, VariantProps<typeof badgeVariants> {}

export function Badge({ className, tone, mono, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ tone, mono }), className)} {...props} />;
}
