import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import { Loader2 } from "lucide-react";
import * as React from "react";
import { cn } from "@/lib/utils";

// shadcn/ui Button, with MANTIS variant names mapped onto the project tokens.
export const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 rounded border font-medium whitespace-nowrap transition-colors disabled:pointer-events-none disabled:opacity-50 [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        primary: "bg-accent text-accent-fg border-accent hover:bg-accent/90",
        secondary: "bg-panel text-fg border-border hover:bg-subtle hover:border-border-strong",
        ghost: "bg-transparent text-fg-muted border-transparent hover:bg-muted hover:text-fg",
        danger: "bg-panel text-sev-critical border-border hover:bg-sev-critical/10 hover:border-sev-critical/40",
      },
      size: {
        sm: "h-7 px-2 text-xs",
        md: "h-8 px-3 text-sm",
        icon: "h-8 w-8 px-0 text-sm",
        // 32px wide like `icon`: matches what the pre-shadcn IconButton rendered at size "sm"
        // (its w-7 lost to w-8 in CSS order), so table columns keep their widths.
        "icon-sm": "h-7 w-8 px-0 text-xs",
      },
    },
    defaultVariants: { variant: "secondary", size: "md" },
  },
);

export type ButtonVariant = NonNullable<VariantProps<typeof buttonVariants>["variant"]>;
export type ButtonSize = NonNullable<VariantProps<typeof buttonVariants>["size"]>;

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement>, VariantProps<typeof buttonVariants> {
  /** Render the single child (e.g. a router Link) with button styling. */
  asChild?: boolean;
  /** Shows a spinner in place of `icon` and disables the button. */
  loading?: boolean;
  icon?: React.ReactNode;
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { className, variant, size, asChild = false, loading, icon, children, disabled, type, ...props },
  ref,
) {
  const classes = cn(buttonVariants({ variant, size }), className);
  if (asChild) {
    return (
      <Slot ref={ref} className={classes} {...props}>
        {children}
      </Slot>
    );
  }
  return (
    <button ref={ref} type={type ?? "button"} disabled={disabled || loading} className={classes} {...props}>
      {loading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : icon}
      {children}
    </button>
  );
});
