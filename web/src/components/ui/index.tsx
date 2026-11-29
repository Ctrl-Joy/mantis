/**
 * MANTIS UI kit. The primitives are shadcn/ui components in this directory
 * (button.tsx, dialog.tsx, tabs.tsx, …, see web/components.json); this module keeps the
 * app-level API (`Button`, `Dialog`, `TabsList`, `Menu*`, `Panel`, …) that pages import
 * from "@/components/ui".
 */
import { AlertTriangle, Loader2, X } from "lucide-react";
import { forwardRef, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { cn } from "@/lib/utils";
import { ApiError, errorMessage } from "@/api/client";
import { Button, buttonVariants, type ButtonProps } from "./button";
import { Badge as BadgeBase, type Tone } from "./badge";
import { Card, CardHeader, CardTitle } from "./card";
import { Dialog as DialogRoot, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "./dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from "./dropdown-menu";
import { Skeleton } from "./skeleton";
import { Switch as SwitchBase } from "./switch";
import { Tabs, TabsContent as TabsContentBase, TabsList as TabsListBase, TabsTrigger } from "./tabs";
import { TooltipContent, TooltipProvider as TooltipProviderBase, TooltipRoot, TooltipTrigger } from "./tooltip";

export { Button, buttonVariants, type ButtonProps };
export { Input } from "./input";
export { Textarea } from "./textarea";
export { NativeSelect as Select } from "./native-select";
export { Skeleton };
export type { Tone };

// ───── Button ─────
type Variant = "primary" | "secondary" | "ghost" | "danger";
type Size = "sm" | "md";

export function buttonClasses(variant: Variant = "secondary", size: Size = "md", className?: string) {
  return cn(buttonVariants({ variant, size }), className);
}

export function ButtonLink({ to, variant, size, className, children, icon }: { to: string; variant?: Variant; size?: Size; className?: string; children: ReactNode; icon?: ReactNode }) {
  return (
    <Button asChild variant={variant} size={size} className={className}>
      <Link to={to}>
        {icon}
        {children}
      </Link>
    </Button>
  );
}

export const IconButton = forwardRef<HTMLButtonElement, ButtonProps & { label: string }>(function IconButton(
  { label, children, variant = "ghost", size, ...rest },
  ref,
) {
  return (
    <Button ref={ref} aria-label={label} title={label} variant={variant} size={size === "sm" || size === "icon-sm" ? "icon-sm" : "icon"} {...rest}>
      {children}
    </Button>
  );
});

// ───── Inputs ─────
export function Switch({ checked, onChange, label, disabled, id }: { checked: boolean; onChange: (v: boolean) => void; label?: string; disabled?: boolean; id?: string }) {
  return <SwitchBase id={id} checked={checked} onCheckedChange={onChange} aria-label={label} disabled={disabled} />;
}

export function Field({ label, hint, children, htmlFor }: { label: string; hint?: ReactNode; children: ReactNode; htmlFor?: string }) {
  return (
    <div>
      <label className="label" htmlFor={htmlFor}>
        {label}
      </label>
      {children}
      {hint && <p className="mt-1 text-xs text-fg-subtle">{hint}</p>}
    </div>
  );
}

// ───── Badge ─────
export function Badge({ tone = "neutral", children, className, title, mono }: { tone?: Tone; children: ReactNode; className?: string; title?: string; mono?: boolean }) {
  return (
    <BadgeBase tone={tone} mono={!!mono} title={title} className={className}>
      {children}
    </BadgeBase>
  );
}

export function Dot({ className }: { className?: string }) {
  return <span className={cn("inline-block h-1.5 w-1.5 rounded-full", className)} />;
}

// ───── Panel / layout ─────
export function Panel({ title, actions, children, className, bodyClassName, id }: { title?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string; bodyClassName?: string; id?: string }) {
  return (
    <Card id={id} className={className}>
      {(title || actions) && (
        <CardHeader>
          <CardTitle>{title}</CardTitle>
          <div className="flex items-center gap-1.5">{actions}</div>
        </CardHeader>
      )}
      <div className={bodyClassName}>{children}</div>
    </Card>
  );
}

export function PageHeader({ title, subtitle, actions, children }: { title: ReactNode; subtitle?: ReactNode; actions?: ReactNode; children?: ReactNode }) {
  return (
    <div className="border-b border-border bg-panel">
      <div className="flex items-start justify-between gap-4 px-6 pt-4 pb-3">
        <div className="min-w-0">
          <h1 className="text-base font-semibold leading-6 truncate">{title}</h1>
          {subtitle && <div className="mt-0.5 text-xs text-fg-muted">{subtitle}</div>}
        </div>
        {actions && <div className="flex items-center gap-2 shrink-0">{actions}</div>}
      </div>
      {children}
    </div>
  );
}

export function Page({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("px-6 py-5 space-y-5", className)}>{children}</div>;
}

// ───── Feedback states ─────
export function SkeletonRows({ rows = 5, cols = 4 }: { rows?: number; cols?: number }) {
  return (
    <div className="divide-y divide-border" aria-busy="true" aria-label="Loading">
      {Array.from({ length: rows }).map((_, i) => (
        <div key={i} className="flex gap-4 px-3 py-2.5">
          {Array.from({ length: cols }).map((__, j) => (
            <Skeleton key={j} className={cn("h-3.5", j === 0 ? "w-2/5" : "w-1/6")} />
          ))}
        </div>
      ))}
    </div>
  );
}

export function Spinner({ className }: { className?: string }) {
  return <Loader2 className={cn("h-4 w-4 animate-spin text-fg-subtle", className)} aria-label="Loading" />;
}

export function EmptyState({ icon, title, description, action, className }: { icon?: ReactNode; title: string; description?: ReactNode; action?: ReactNode; className?: string }) {
  return (
    <div className={cn("flex flex-col items-center justify-center text-center px-6 py-10", className)}>
      {icon && <div className="mb-3 text-fg-subtle">{icon}</div>}
      <div className="text-sm font-medium">{title}</div>
      {description && <div className="mt-1 max-w-md text-xs text-fg-muted">{description}</div>}
      {action && <div className="mt-4">{action}</div>}
    </div>
  );
}

export function ErrorState({ error, title, onRetry, compact, className }: { error: unknown; title?: string; onRetry?: () => void; compact?: boolean; className?: string }) {
  const e = error instanceof ApiError ? error : null;
  const heading =
    title ?? (e?.isNotImplemented ? "Not available on this server" : e?.isForbidden ? "You don't have access" : e?.status === 0 ? "Server unreachable" : "Something went wrong");
  return (
    <div role="alert" className={cn("flex items-start gap-2.5 rounded border border-sev-critical/30 bg-sev-critical/5 text-sm", compact ? "px-2.5 py-2" : "px-3 py-3", className)}>
      <AlertTriangle className="h-4 w-4 mt-0.5 shrink-0 text-sev-critical" />
      <div className="min-w-0 flex-1">
        <div className="font-medium text-fg">{heading}</div>
        <div className="text-xs text-fg-muted break-words">
          {errorMessage(error)}
          {e && <span className="ml-1 font-mono text-fg-subtle">[{e.code}]</span>}
        </div>
      </div>
      {onRetry && (
        <Button size="sm" variant="secondary" onClick={onRetry}>
          Retry
        </Button>
      )}
    </div>
  );
}

/** Inline mutation error, shown next to the control that triggered it. */
export function InlineError({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <span role="alert" className="inline-flex items-center gap-1 text-xs text-sev-critical">
      <AlertTriangle className="h-3.5 w-3.5" />
      {errorMessage(error)}
    </span>
  );
}

// ───── Tooltip ─────
export function Tooltip({ content, children, side = "top" }: { content: ReactNode; children: ReactNode; side?: "top" | "bottom" | "left" | "right" }) {
  if (!content) return <>{children}</>;
  return (
    <TooltipRoot delayDuration={250}>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side={side}>{content}</TooltipContent>
    </TooltipRoot>
  );
}
export const TooltipProvider = TooltipProviderBase;

// ───── Dialog ─────
export function Dialog({ open, onOpenChange, title, description, children, footer, width = "w-[520px]" }: { open: boolean; onOpenChange: (o: boolean) => void; title: string; description?: ReactNode; children: ReactNode; footer?: ReactNode; width?: string }) {
  return (
    <DialogRoot open={open} onOpenChange={onOpenChange}>
      <DialogContent className={width} showCloseButton={false}>
        <DialogHeader>
          <div>
            <DialogTitle>{title}</DialogTitle>
            {description ? <DialogDescription>{description}</DialogDescription> : <DialogDescription className="sr-only">{title}</DialogDescription>}
          </div>
          <DialogClose asChild>
            <IconButton label="Close" size="sm">
              <X className="h-4 w-4" />
            </IconButton>
          </DialogClose>
        </DialogHeader>
        <div className="max-h-[65vh] overflow-y-auto px-4 py-4">{children}</div>
        {footer && <DialogFooter>{footer}</DialogFooter>}
      </DialogContent>
    </DialogRoot>
  );
}

export function ConfirmDialog({ open, onOpenChange, title, description, confirmLabel = "Confirm", onConfirm, loading, error, danger }: { open: boolean; onOpenChange: (o: boolean) => void; title: string; description: ReactNode; confirmLabel?: string; onConfirm: () => void; loading?: boolean; error?: unknown; danger?: boolean }) {
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={title}
      width="w-[440px]"
      footer={
        <>
          <InlineError error={error} />
          <Button onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button variant={danger ? "danger" : "primary"} loading={loading} onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <div className="text-sm text-fg-muted">{description}</div>
    </Dialog>
  );
}

// ───── Tabs ─────
export const TabsRoot = Tabs;
export const TabsContent = TabsContentBase;
export function TabsList({ tabs, className }: { tabs: Array<{ value: string; label: ReactNode; count?: number | null; hint?: string }>; className?: string }) {
  return (
    <TabsListBase className={className}>
      {tabs.map((t) => (
        <TabsTrigger key={t.value} value={t.value} title={t.hint}>
          {t.label}
          {t.count !== undefined && t.count !== null && <span className="rounded-full bg-muted px-1.5 text-2xs text-fg-muted">{t.count}</span>}
        </TabsTrigger>
      ))}
    </TabsListBase>
  );
}

// ───── Dropdown menu ─────
export const Menu = DropdownMenu;
export const MenuTrigger = DropdownMenuTrigger;
export function MenuContent({ children, align = "end" }: { children: ReactNode; align?: "start" | "end" }) {
  return <DropdownMenuContent align={align}>{children}</DropdownMenuContent>;
}
export function MenuItem({ children, onSelect, danger, disabled, icon }: { children: ReactNode; onSelect: () => void; danger?: boolean; disabled?: boolean; icon?: ReactNode }) {
  return (
    <DropdownMenuItem disabled={disabled} onSelect={onSelect} variant={danger ? "danger" : "default"}>
      {icon && <span className="text-fg-subtle">{icon}</span>}
      {children}
    </DropdownMenuItem>
  );
}
export function MenuLabel({ children }: { children: ReactNode }) {
  return <DropdownMenuLabel>{children}</DropdownMenuLabel>;
}
export const MenuSeparator = () => <DropdownMenuSeparator />;

// ───── misc ─────
export function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="kbd">{children}</kbd>;
}

export function Segmented<T extends string>({ value, onChange, options, label }: { value: T; onChange: (v: T) => void; options: Array<{ value: T; label: ReactNode; title?: string }>; label: string }) {
  return (
    <div role="radiogroup" aria-label={label} className="inline-flex h-7 rounded border border-border bg-subtle p-0.5">
      {options.map((o) => (
        <button
          key={o.value}
          role="radio"
          aria-checked={value === o.value}
          title={o.title}
          onClick={() => onChange(o.value)}
          className={cn("px-2 rounded-[3px] text-xs", value === o.value ? "bg-panel text-fg shadow-sm border border-border" : "text-fg-muted hover:text-fg")}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Stat({ label, value, sub, tone }: { label: string; value: ReactNode; sub?: ReactNode; tone?: string }) {
  return (
    <div className="px-4 py-3 min-w-0">
      <div className="text-xs text-fg-muted truncate">{label}</div>
      <div className={cn("mt-1 text-lg font-semibold tabular-nums leading-6", tone)}>{value}</div>
      {sub && <div className="mt-0.5 text-2xs text-fg-subtle truncate">{sub}</div>}
    </div>
  );
}

export function StatStrip({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("grid rounded-md border border-border bg-panel divide-x divide-border", className)}>{children}</div>;
}

export function CopyButton({ text, label = "Copy" }: { text: string; label?: string }) {
  return (
    <Button
      size="sm"
      variant="ghost"
      onClick={async (e) => {
        const btn = e.currentTarget;
        try {
          await navigator.clipboard.writeText(text);
          btn.dataset.copied = "1";
          setTimeout(() => delete btn.dataset.copied, 1200);
        } catch {
          /* clipboard blocked; leave text selectable */
        }
      }}
      className="data-[copied]:text-accent"
    >
      <span className="[[data-copied]_&]:hidden">{label}</span>
      <span className="hidden [[data-copied]_&]:inline">Copied</span>
    </Button>
  );
}
