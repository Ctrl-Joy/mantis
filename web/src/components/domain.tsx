import { Bot, CheckCircle2, Circle, CircleDashed, CircleSlash, Clock, FlaskConical, Loader2, ScanSearch, Sparkles, XCircle } from "lucide-react";
import type { ReactNode } from "react";
import type { FindingSource, Severity } from "@/api/types";
import { SEVERITIES } from "@/api/types";
import { Badge, Tooltip, type Tone } from "./ui";
import { absoluteTime, cn, relativeTime } from "@/lib/format";
import { MERGE_SCORE_MEANING, SEVERITY_CLASS, SEVERITY_LABEL, SOURCE_LABEL, isMockProvider } from "@/lib/severity";

export function MantisMark({ className = "h-5 w-5" }: { className?: string }) {
  // Original geometric mark: inverted-triangle head, two compound eyes, antennae.
  return (
    <svg viewBox="0 0 32 32" className={className} aria-hidden>
      <rect width="32" height="32" rx="6" className="fill-accent" />
      <path d="M8 9 L16 25 L24 9 Z" fill="none" stroke="white" strokeWidth="2.4" strokeLinejoin="round" />
      <circle cx="11.5" cy="11.5" r="1.8" fill="white" />
      <circle cx="20.5" cy="11.5" r="1.8" fill="white" />
      <path d="M10 8 L7 4 M22 8 L25 4" stroke="white" strokeWidth="2" strokeLinecap="round" />
    </svg>
  );
}

export function SeverityBadge({ severity, className }: { severity: Severity; className?: string }) {
  return (
    <Badge tone={severity} className={cn("uppercase tracking-wide !text-[10px]", className)}>
      {SEVERITY_LABEL[severity]}
    </Badge>
  );
}

export function SeverityDot({ severity }: { severity: Severity }) {
  return <span className={cn("inline-block h-2 w-2 rounded-full", SEVERITY_CLASS[severity].dot)} aria-label={severity} />;
}

/** Compact "2 · 1 · 4" severity counts. Zeroes are muted. */
export function SeverityCounts({ counts, showZero = false }: { counts: Partial<Record<Severity, number>>; showZero?: boolean }) {
  const items = SEVERITIES.filter((s) => showZero || (counts[s] ?? 0) > 0);
  if (!items.length) return <span className="text-xs text-fg-subtle">none</span>;
  return (
    <span className="inline-flex items-center gap-2">
      {items.map((s) => (
        <span key={s} title={`${counts[s] ?? 0} ${s}`} className={cn("inline-flex items-center gap-1 text-xs tabular-nums", (counts[s] ?? 0) === 0 ? "text-fg-subtle" : SEVERITY_CLASS[s].text)}>
          <SeverityDot severity={s} />
          {counts[s] ?? 0}
        </span>
      ))}
    </span>
  );
}

export function SourceChip({ source }: { source: FindingSource }) {
  const map: Record<FindingSource, { tone: Tone; icon: ReactNode; tip: string }> = {
    static: { tone: "outline", icon: <ScanSearch className="h-3 w-3" />, tip: "Found by a deterministic analyzer (pattern / AST / graph)." },
    llm: { tone: "outline", icon: <Sparkles className="h-3 w-3" />, tip: "Produced by model reasoning only. Weakest evidence." },
    runtime_reproduced: { tone: "accent", icon: <FlaskConical className="h-3 w-3" />, tip: "Confirmed by executing code in the sandbox." },
  };
  const m = map[source];
  return (
    <Tooltip content={m.tip}>
      <span>
        <Badge tone={m.tone}>
          {m.icon}
          {SOURCE_LABEL[source]}
        </Badge>
      </span>
    </Tooltip>
  );
}

export function ProviderChip({ provider }: { provider: string | null }) {
  if (!provider) return null;
  const mock = isMockProvider(provider);
  return (
    <Tooltip content={mock ? "Mock provider — deterministic, not real model analysis." : `Model provider: ${provider}`}>
      <span>
        <Badge tone={mock ? "medium" : "outline"} mono>
          <Bot className="h-3 w-3" />
          {provider}
          {mock && <span className="font-sans font-semibold uppercase">mock</span>}
        </Badge>
      </span>
    </Tooltip>
  );
}

export function MockBanner({ providers }: { providers: string[] }) {
  if (!providers.some(isMockProvider)) return null;
  const allMock = providers.length > 0 && providers.every(isMockProvider);
  return (
    <div className="flex items-center gap-2 rounded border border-sev-medium/40 bg-sev-medium/10 px-3 py-1.5 text-xs text-fg">
      <Bot className="h-3.5 w-3.5 text-sev-medium" />
      <span className="font-semibold">Mock AI — not real model analysis.</span>
      <span className="text-fg-muted">
        {allMock ? "Every model step in this review used the deterministic mock provider." : "Some model steps used the mock provider."} Static and runtime evidence is real.
      </span>
    </div>
  );
}

export function MergeScoreBadge({ score, size = "md" }: { score: number | null | undefined; size?: "sm" | "md" }) {
  if (score === null || score === undefined) return <span className="text-xs text-fg-subtle">—</span>;
  const s = Math.max(1, Math.min(5, Math.round(score)));
  const tone = s >= 5 ? "text-accent border-accent/40 bg-accent/10" : s === 4 ? "text-sev-low border-sev-low/40 bg-sev-low/10" : s === 3 ? "text-sev-medium border-sev-medium/40 bg-sev-medium/10" : s === 2 ? "text-sev-high border-sev-high/40 bg-sev-high/10" : "text-sev-critical border-sev-critical/40 bg-sev-critical/10";
  return (
    <Tooltip content={`Merge score ${s}/5 — ${MERGE_SCORE_MEANING[s]}`}>
      <span className={cn("inline-flex items-center gap-1 rounded border font-semibold tabular-nums", size === "sm" ? "h-5 px-1.5 text-2xs" : "h-6 px-2 text-xs", tone)}>
        {s}/5
      </span>
    </Tooltip>
  );
}

type StatusTone = "ok" | "run" | "fail" | "wait" | "muted" | "warn";
const STATUS: Record<string, { tone: StatusTone; label?: string }> = {
  ready: { tone: "ok", label: "Ready" },
  succeeded: { tone: "ok", label: "Succeeded" },
  passed: { tone: "ok", label: "Passed" },
  open: { tone: "ok", label: "Open" },
  merged: { tone: "muted", label: "Merged" },
  closed: { tone: "muted", label: "Closed" },
  resolved: { tone: "ok", label: "Resolved" },
  indexing: { tone: "run", label: "Indexing" },
  running: { tone: "run", label: "Running" },
  queued: { tone: "wait", label: "Queued" },
  pending: { tone: "wait", label: "Pending" },
  failed: { tone: "fail", label: "Failed" },
  error: { tone: "fail", label: "Error" },
  timed_out: { tone: "fail", label: "Timed out" },
  blocked: { tone: "warn", label: "Blocked" },
  cancelled: { tone: "muted", label: "Cancelled" },
  skipped: { tone: "muted", label: "Skipped" },
  disabled: { tone: "muted", label: "Disabled" },
  dismissed: { tone: "muted", label: "Dismissed" },
  rejected: { tone: "warn", label: "Rejected" },
};

export function StatusPill({ status, className }: { status: string; className?: string }) {
  const s = STATUS[status] ?? { tone: "muted" as StatusTone, label: status };
  const icon =
    s.tone === "ok" ? <CheckCircle2 className="h-3.5 w-3.5 text-accent" /> :
    s.tone === "run" ? <Loader2 className="h-3.5 w-3.5 text-sev-low animate-spin motion-reduce:animate-none" /> :
    s.tone === "fail" ? <XCircle className="h-3.5 w-3.5 text-sev-critical" /> :
    s.tone === "warn" ? <CircleSlash className="h-3.5 w-3.5 text-sev-high" /> :
    s.tone === "wait" ? <Clock className="h-3.5 w-3.5 text-fg-subtle" /> :
    status === "skipped" ? <CircleDashed className="h-3.5 w-3.5 text-fg-subtle" /> : <Circle className="h-3.5 w-3.5 text-fg-subtle" />;
  return (
    <span className={cn("inline-flex items-center gap-1 text-xs whitespace-nowrap", s.tone === "fail" ? "text-sev-critical" : s.tone === "warn" ? "text-sev-high" : "text-fg-muted", className)}>
      {icon}
      {s.label ?? status}
    </span>
  );
}

export function TimeAgo({ iso, className }: { iso: string | null | undefined; className?: string }) {
  return (
    <time dateTime={iso ?? undefined} title={absoluteTime(iso)} className={cn("text-fg-muted whitespace-nowrap", className)}>
      {relativeTime(iso)}
    </time>
  );
}

export function Avatar({ src, login, size = 20 }: { src?: string | null; login: string; size?: number }) {
  if (src) return <img src={src} alt="" width={size} height={size} className="rounded-full border border-border" style={{ width: size, height: size }} />;
  return (
    <span className="inline-flex items-center justify-center rounded-full bg-muted text-fg-muted font-semibold uppercase" style={{ width: size, height: size, fontSize: size * 0.45 }} aria-hidden>
      {login.slice(0, 1)}
    </span>
  );
}

export function Sha({ sha }: { sha: string | null | undefined }) {
  return <code className="font-mono text-xs text-fg-muted">{sha ? sha.slice(0, 7) : "—"}</code>;
}

export function PathLine({ path, start, end }: { path: string; start?: number; end?: number }) {
  return (
    <span className="font-mono text-xs text-fg-muted break-all">
      {path}
      {start !== undefined && (
        <span className="text-fg-subtle">
          :{start}
          {end !== undefined && end !== start ? `-${end}` : ""}
        </span>
      )}
    </span>
  );
}
