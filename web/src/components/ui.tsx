import * as RDialog from "@radix-ui/react-dialog";
import * as RTooltip from "@radix-ui/react-tooltip";
import * as RTabs from "@radix-ui/react-tabs";
import * as RMenu from "@radix-ui/react-dropdown-menu";
import { AlertTriangle, Loader2, X } from "lucide-react";
import { forwardRef, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from "react";
import { Link } from "react-router-dom";
import { cn } from "@/lib/format";
import { ApiError, errorMessage } from "@/api/client";

// ───── Button ─────
type Variant = "primary" | "secondary" | "ghost" | "danger";
type Size = "sm" | "md";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
  loading?: boolean;
  icon?: ReactNode;
}

const variantClass: Record<Variant, string> = {
  primary: "bg-accent text-accent-fg border-accent hover:bg-accent/90",
  secondary: "bg-panel text-fg border-border hover:bg-subtle hover:border-border-strong",
  ghost: "bg-transparent text-fg-muted border-transparent hover:bg-muted hover:text-fg",
  danger: "bg-panel text-sev-critical border-border hover:bg-sev-critical/10 hover:border-sev-critical/40",
};

export function buttonClasses(variant: Variant = "secondary", size: Size = "md", className?: string) {
  return cn(
    "inline-flex items-center justify-center gap-1.5 rounded border font-medium whitespace-nowrap transition-colors disabled:opacity-50 disabled:pointer-events-none",
    size === "sm" ? "h-7 px-2 text-xs" : "h-8 px-3 text-sm",
    variantClass[variant],
    className,
  );
}

export function ButtonLink({ to, variant, size, className, children, icon }: { to: string; variant?: Variant; size?: Size; className?: string; children: ReactNode; icon?: ReactNode }) {
  return (
    <Link to={to} className={buttonClasses(variant, size, className)}>
      {icon}
      {children}
    </Link>
  );
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = "secondary", size = "md", loading, icon, className, children, disabled, type = "button", ...rest },
  ref,
) {
  return (
    <button
      ref={ref}
      type={type}
      disabled={disabled || loading}
      className={buttonClasses(variant, size, className)}
      {...rest}
    >
      {loading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : icon}
      {children}
    </button>
  );
});

export const IconButton = forwardRef<HTMLButtonElement, ButtonProps & { label: string }>(function IconButton(
  { label, className, children, variant = "ghost", ...rest },
  ref,
) {
  return (
    <Button ref={ref} aria-label={label} title={label} variant={variant} className={cn("!px-0 w-8", rest.size === "sm" && "w-7", className)} {...rest}>
      {children}
    </Button>
  );
});

// ───── Inputs ─────
export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(function Input({ className, ...p }, ref) {
  return <input ref={ref} className={cn("input", className)} {...p} />;
});

export const Textarea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(function Textarea({ className, ...p }, ref) {
  return <textarea ref={ref} className={cn("input h-auto py-1.5 leading-5", className)} {...p} />;
});

export function Select({ className, children, ...p }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select className={cn("input pr-7 appearance-none bg-[length:12px] bg-no-repeat bg-[right_8px_center] cursor-pointer", className)} style={{ backgroundImage: CHEVRON }} {...p}>
      {children}
    </select>
  );
}
const CHEVRON = `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23888' stroke-width='2'%3E%3Cpath d='M4 6l4 4 4-4'/%3E%3C/svg%3E")`;

export function Switch({ checked, onChange, label, disabled, id }: { checked: boolean; onChange: (v: boolean) => void; label?: string; disabled?: boolean; id?: string }) {
  return (
    <button
      id={id}
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative inline-flex h-[18px] w-8 shrink-0 items-center rounded-full border transition-colors disabled:opacity-50",
        checked ? "bg-accent border-accent" : "bg-muted border-border-strong",
      )}
    >
      <span className={cn("inline-block h-3 w-3 rounded-full bg-white shadow-sm transition-transform", checked ? "translate-x-[15px]" : "translate-x-[2px]")} />
    </button>
  );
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
export type Tone = "neutral" | "accent" | "critical" | "high" | "medium" | "low" | "info" | "outline";
const toneClass: Record<Tone, string> = {
  neutral: "bg-muted text-fg-muted border-transparent",
  accent: "bg-accent/10 text-accent border-accent/30",
  critical: "bg-sev-critical/10 text-sev-critical border-sev-critical/30",
  high: "bg-sev-high/10 text-sev-high border-sev-high/30",
  medium: "bg-sev-medium/10 text-sev-medium border-sev-medium/30",
  low: "bg-sev-low/10 text-sev-low border-sev-low/30",
  info: "bg-sev-info/10 text-sev-info border-sev-info/30",
  outline: "bg-transparent text-fg-muted border-border",
};

export function Badge({ tone = "neutral", children, className, title, mono }: { tone?: Tone; children: ReactNode; className?: string; title?: string; mono?: boolean }) {
  return (
    <span title={title} className={cn("inline-flex items-center gap-1 h-5 px-1.5 rounded border text-2xs font-medium whitespace-nowrap", mono && "font-mono", toneClass[tone], className)}>
      {children}
    </span>
  );
}

export function Dot({ className }: { className?: string }) {
  return <span className={cn("inline-block h-1.5 w-1.5 rounded-full", className)} />;
}

// ───── Panel / layout ─────
export function Panel({ title, actions, children, className, bodyClassName, id }: { title?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string; bodyClassName?: string; id?: string }) {
  return (
    <section id={id} className={cn("rounded-md border border-border bg-panel", className)}>
      {(title || actions) && (
        <header className="flex items-center justify-between gap-2 h-10 px-3 border-b border-border">
          <h2 className="text-sm font-semibold truncate">{title}</h2>
          <div className="flex items-center gap-1.5">{actions}</div>
        </header>
      )}
      <div className={bodyClassName}>{children}</div>
    </section>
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
export function Skeleton({ className }: { className?: string }) {
  return <div className={cn("skeleton h-4", className)} aria-hidden />;
}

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
    <RTooltip.Root delayDuration={250}>
      <RTooltip.Trigger asChild>{children}</RTooltip.Trigger>
      <RTooltip.Portal>
        <RTooltip.Content side={side} sideOffset={4} className="z-50 max-w-xs rounded border border-border bg-panel px-2 py-1 text-xs text-fg shadow-md">
          {content}
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
}
export const TooltipProvider = RTooltip.Provider;

// ───── Dialog ─────
export function Dialog({ open, onOpenChange, title, description, children, footer, width = "w-[520px]" }: { open: boolean; onOpenChange: (o: boolean) => void; title: string; description?: ReactNode; children: ReactNode; footer?: ReactNode; width?: string }) {
  return (
    <RDialog.Root open={open} onOpenChange={onOpenChange}>
      <RDialog.Portal>
        <RDialog.Overlay className="fixed inset-0 z-40 bg-black/40" />
        <RDialog.Content className={cn("fixed left-1/2 top-[12vh] z-50 -translate-x-1/2 max-w-[calc(100vw-32px)] rounded-md border border-border bg-panel shadow-xl focus:outline-none", width)}>
          <div className="flex items-start justify-between gap-4 px-4 pt-3.5 pb-3 border-b border-border">
            <div>
              <RDialog.Title className="text-sm font-semibold">{title}</RDialog.Title>
              {description ? <RDialog.Description className="mt-0.5 text-xs text-fg-muted">{description}</RDialog.Description> : <RDialog.Description className="sr-only">{title}</RDialog.Description>}
            </div>
            <RDialog.Close asChild>
              <IconButton label="Close" size="sm">
                <X className="h-4 w-4" />
              </IconButton>
            </RDialog.Close>
          </div>
          <div className="px-4 py-4 max-h-[65vh] overflow-y-auto">{children}</div>
          {footer && <div className="flex items-center justify-end gap-2 px-4 py-3 border-t border-border bg-subtle rounded-b-md">{footer}</div>}
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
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
export const TabsRoot = RTabs.Root;
export const TabsContent = RTabs.Content;
export function TabsList({ tabs, className }: { tabs: Array<{ value: string; label: ReactNode; count?: number | null; hint?: string }>; className?: string }) {
  return (
    <RTabs.List className={cn("flex items-end gap-0.5 px-4 overflow-x-auto", className)}>
      {tabs.map((t) => (
        <RTabs.Trigger
          key={t.value}
          value={t.value}
          title={t.hint}
          className="group relative inline-flex items-center gap-1.5 h-9 px-2.5 text-sm text-fg-muted hover:text-fg data-[state=active]:text-fg data-[state=active]:font-medium focus-visible:outline-offset-[-2px]"
        >
          {t.label}
          {t.count !== undefined && t.count !== null && <span className="rounded-full bg-muted px-1.5 text-2xs text-fg-muted">{t.count}</span>}
          <span className="absolute inset-x-1 -bottom-px h-0.5 rounded-full bg-transparent group-data-[state=active]:bg-accent" />
        </RTabs.Trigger>
      ))}
    </RTabs.List>
  );
}

// ───── Dropdown menu ─────
export const Menu = RMenu.Root;
export const MenuTrigger = RMenu.Trigger;
export function MenuContent({ children, align = "end" }: { children: ReactNode; align?: "start" | "end" }) {
  return (
    <RMenu.Portal>
      <RMenu.Content align={align} sideOffset={4} className="z-50 min-w-[180px] rounded-md border border-border bg-panel p-1 shadow-lg">
        {children}
      </RMenu.Content>
    </RMenu.Portal>
  );
}
export function MenuItem({ children, onSelect, danger, disabled, icon }: { children: ReactNode; onSelect: () => void; danger?: boolean; disabled?: boolean; icon?: ReactNode }) {
  return (
    <RMenu.Item
      disabled={disabled}
      onSelect={onSelect}
      className={cn(
        "flex items-center gap-2 h-7 px-2 rounded text-sm cursor-default select-none outline-none data-[highlighted]:bg-muted data-[disabled]:opacity-50",
        danger ? "text-sev-critical" : "text-fg",
      )}
    >
      {icon && <span className="text-fg-subtle">{icon}</span>}
      {children}
    </RMenu.Item>
  );
}
export function MenuLabel({ children }: { children: ReactNode }) {
  return <RMenu.Label className="px-2 py-1 text-2xs uppercase tracking-wide text-fg-subtle">{children}</RMenu.Label>;
}
export const MenuSeparator = () => <RMenu.Separator className="my-1 h-px bg-border" />;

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
