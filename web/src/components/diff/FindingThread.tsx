import { Check, ChevronDown, ChevronRight, CircleSlash, Code2, FlaskConical, GitFork, RotateCcw, ScrollText, Sparkles, ThumbsDown, ThumbsUp } from "lucide-react";
import { useCallback, useState } from "react";
import type { DiffLine, Evidence, FindingRecord } from "@/api/types";
import { useFindingFeedback, useUpdateFinding } from "@/api/hooks";
import { usePullWorkspaceStore } from "@/stores/pullWorkspace";
import { FixMenu } from "../FixMenu";
import { Markdown } from "../Markdown";
import { PathLine, ProviderChip, SeverityBadge, SourceChip, StatusPill } from "../domain";
import { Badge, Button, CopyButton, InlineError, Tooltip } from "../ui";
import { categoryLabel } from "@/lib/severity";
import { cn } from "@/lib/format";
import { suggestionDiff } from "@/lib/diff";
import { tokenizeLine } from "@/lib/tokenize";
import { languageFromPath } from "@/lib/languages";

export function Code({ text, lang, startLine, className }: { text: string; lang: string; startLine?: number; className?: string }) {
  const lines = text.replace(/\n$/, "").split("\n");
  return (
    <pre className={cn("overflow-x-auto rounded border border-border bg-subtle py-1.5 font-mono text-[12px] leading-[18px]", className)}>
      {lines.map((l, i) => (
        <div key={i} className="flex">
          {startLine !== undefined && <span className="w-10 shrink-0 select-none pr-2 text-right text-fg-subtle">{startLine + i}</span>}
          <span className={cn("pr-3 whitespace-pre", startLine === undefined && "pl-3")}>
            <Tokens text={l} lang={lang} />
          </span>
        </div>
      ))}
    </pre>
  );
}

export function Tokens({ text, lang }: { text: string; lang: string }) {
  return (
    <>
      {tokenizeLine(text, lang).map((t, i) => (t.kind === "plain" ? <span key={i}>{t.text}</span> : <span key={i} className={`tok-${t.kind}`}>{t.text}</span>))}
    </>
  );
}

export function EvidenceItem({ ev, onOpenTestRun }: { ev: Evidence; onOpenTestRun?: (id: string) => void }) {
  switch (ev.type) {
    case "code":
      return (
        <div>
          <div className="mb-1 flex items-center gap-1.5 text-2xs text-fg-muted"><Code2 className="h-3 w-3" />Code <PathLine path={ev.location.path} start={ev.location.lines.start} end={ev.location.lines.end} /></div>
          <Code text={ev.snippet} lang={languageFromPath(ev.location.path)} startLine={ev.location.lines.start} />
        </div>
      );
    case "relationship":
      return (
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          <GitFork className="h-3 w-3 text-fg-subtle" />
          <span className="text-2xs text-fg-muted">Relationship</span>
          <code className="font-mono">{ev.from}</code>
          <span className="rounded bg-muted px-1 text-2xs text-fg-muted">{ev.relation}</span>
          <code className="font-mono">{ev.to}</code>
        </div>
      );
    case "rule":
      return (
        <div className="flex items-start gap-1.5 text-xs">
          <ScrollText className="mt-0.5 h-3 w-3 shrink-0 text-fg-subtle" />
          <span className="text-2xs text-fg-muted shrink-0">Rule hit</span>
          <Badge tone="outline" mono>{ev.rule_id}</Badge>
          <span className="text-fg-muted">{ev.detail}</span>
        </div>
      );
    case "execution":
      return (
        <div>
          <div className="mb-1 flex flex-wrap items-center gap-1.5 text-2xs text-fg-muted">
            <FlaskConical className="h-3 w-3" />Execution
            <code className="font-mono text-fg">{ev.command}</code>
            <Badge tone={ev.exit_code === 0 ? "accent" : "critical"} mono>exit {ev.exit_code}</Badge>
            {onOpenTestRun && <button className="text-accent hover:underline" onClick={() => onOpenTestRun(ev.test_run_id)}>view run</button>}
          </div>
          <pre className="max-h-48 overflow-auto rounded border border-border bg-subtle px-3 py-1.5 font-mono text-[11.5px] leading-[17px] whitespace-pre-wrap">{ev.excerpt}</pre>
        </div>
      );
    case "reasoning":
      return (
        <div className="flex items-start gap-1.5 text-xs">
          <Sparkles className="mt-0.5 h-3 w-3 shrink-0 text-fg-subtle" />
          <span className="text-2xs text-fg-muted shrink-0">Model reasoning</span>
          <span className="italic text-fg-muted">{ev.text}</span>
        </div>
      );
  }
}

function SuggestedFixView({ f, original }: { f: FindingRecord; original: string | null }) {
  const fix = f.suggested_fix!;
  const lang = languageFromPath(fix.location.path);
  const lines: DiffLine[] = fix.replacement !== null ? suggestionDiff(original, fix.replacement) : [];
  return (
    <div className="rounded border border-border">
      <div className="flex items-center gap-2 border-b border-border bg-subtle px-2.5 h-8">
        <span className="text-xs font-medium">Suggested fix</span>
        <PathLine path={fix.location.path} start={fix.location.lines.start} end={fix.location.lines.end} />
        <span className="ml-auto">{fix.replacement !== null && <CopyButton text={fix.replacement} />}</span>
      </div>
      {fix.description && <div className="px-3 py-1.5 text-xs text-fg-muted">{fix.description}</div>}
      {lines.length > 0 && (
        <pre className="overflow-x-auto py-1 font-mono text-[12px] leading-[18px]">
          {lines.map((l, i) => (
            <div key={i} className={cn("flex", l.kind === "added" ? "bg-add" : "bg-del")}>
              <span className={cn("w-6 shrink-0 select-none text-center", l.kind === "added" ? "text-accent" : "text-sev-critical")}>{l.kind === "added" ? "+" : "−"}</span>
              <span className="pr-3 whitespace-pre"><Tokens text={l.content} lang={lang} /></span>
            </div>
          ))}
        </pre>
      )}
    </div>
  );
}

export interface FindingThreadProps {
  finding: FindingRecord;
  reviewId?: string;
  /** Head-side code currently at the finding's fix location (for the suggestion diff). */
  originalCode?: string | null;
  focused?: boolean;
  readOnly?: boolean;
  onOpenTestRun?: (id: string) => void;
}

/** Inline review thread shown under the anchored diff line. */
export function FindingThread({ finding: f, reviewId, originalCode = null, focused, readOnly, onOpenTestRun }: FindingThreadProps) {
  const [open, setOpen] = useState(f.status === "open" || !!focused);
  const [evOpen, setEvOpen] = useState(f.severity === "critical" || f.severity === "high");
  const update = useUpdateFinding(reviewId);
  const fb = useFindingFeedback(reviewId);
  const [voted, setVoted] = useState<"upvote" | "downvote" | null>(f.feedback?.mine ?? null);
  const err = update.error ?? fb.error;
  const autoOpenFix = usePullWorkspaceStore((s) => s.fixMenuFor === f.id);
  const setFixMenuFor = usePullWorkspaceStore((s) => s.setFixMenuFor);
  const clearAutoFix = useCallback(() => setFixMenuFor(null), [setFixMenuFor]);

  return (
    <div id={`finding-${f.id}`} data-finding={f.id} className={cn("my-1.5 max-w-[920px] rounded-md border bg-panel font-sans text-sm shadow-[0_1px_2px_rgba(0,0,0,0.04)] scroll-mt-24", focused ? "border-accent ring-2 ring-accent/25" : "border-border", "border-l-[3px]")} style={{ borderLeftColor: `rgb(var(--sev-${f.severity}))` }}>
      <div className="flex items-start">
      <button className="flex min-w-0 flex-1 items-start gap-2 px-3 py-2 text-left" onClick={() => setOpen(!open)} aria-expanded={open}>
        {open ? <ChevronDown className="mt-0.5 h-4 w-4 shrink-0 text-fg-subtle" /> : <ChevronRight className="mt-0.5 h-4 w-4 shrink-0 text-fg-subtle" />}
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <SeverityBadge severity={f.severity} />
            <span className={cn("font-medium", f.status !== "open" && "text-fg-muted line-through decoration-fg-subtle/50")}>{f.title}</span>
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-1.5 text-2xs text-fg-muted">
            <Badge tone="neutral">{categoryLabel(f.category)}</Badge>
            <Tooltip content="Calibrated confidence after aggregation and validation">
              <span className="tabular-nums">{Math.round(f.confidence * 100)}% confidence</span>
            </Tooltip>
            <span onClick={(e) => e.stopPropagation()} className="inline-flex gap-1.5">
              <SourceChip source={f.source} />
              <ProviderChip provider={f.provider} />
            </span>
            {f.agents.map((a) => <Badge key={a} tone="outline" className="capitalize">{a}</Badge>)}
            {f.status !== "open" && <StatusPill status={f.status} />}
          </div>
        </div>
      </button>
      {f.status !== "rejected" && (
        <div className="shrink-0 py-2 pr-3">
          <FixMenu findingId={f.id} autoOpen={autoOpenFix} onAutoOpened={clearAutoFix} align="end" />
        </div>
      )}
      </div>
      {open && (
        <div className="space-y-3 border-t border-border px-3 pb-3 pt-2.5 pl-9">
          <Markdown>{f.body}</Markdown>
          {f.related.length > 0 && (
            <div className="text-xs text-fg-muted">
              Related: {f.related.map((r, i) => <span key={i} className="mr-2"><PathLine path={r.path} start={r.lines.start} end={r.lines.end} /></span>)}
            </div>
          )}
          {f.evidence.length > 0 && (
            <div>
              <button className="flex items-center gap-1 text-xs font-medium text-fg-muted hover:text-fg" onClick={() => setEvOpen(!evOpen)} aria-expanded={evOpen}>
                {evOpen ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
                Evidence ({f.evidence.length})
              </button>
              {evOpen && <div className="mt-2 space-y-2.5">{f.evidence.map((e, i) => <EvidenceItem key={i} ev={e} onOpenTestRun={onOpenTestRun} />)}</div>}
            </div>
          )}
          {f.suggested_fix && <SuggestedFixView f={f} original={originalCode} />}
          {!readOnly && (
            <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
              {f.status === "open" ? (
                <>
                  <Button size="sm" icon={<Check className="h-3.5 w-3.5" />} loading={update.isPending && update.variables?.status === "resolved"} onClick={() => update.mutate({ id: f.id, status: "resolved" })}>Resolve</Button>
                  <Button size="sm" icon={<CircleSlash className="h-3.5 w-3.5" />} loading={update.isPending && update.variables?.status === "dismissed"} onClick={() => update.mutate({ id: f.id, status: "dismissed" })}>Dismiss</Button>
                </>
              ) : f.status !== "rejected" ? (
                <Button size="sm" icon={<RotateCcw className="h-3.5 w-3.5" />} loading={update.isPending} onClick={() => update.mutate({ id: f.id, status: "open" })}>Reopen</Button>
              ) : null}
              <span className="mx-1 h-4 w-px bg-border" />
              <Tooltip content="Teaches MANTIS: 👍 more like this · 👎 stop making these. Critical, logic and security findings are never suppressed.">
                <span tabIndex={0} className="cursor-help text-2xs text-fg-subtle underline decoration-dotted underline-offset-2">Teach MANTIS</span>
              </Tooltip>
              <Tooltip content="Teaches MANTIS: 👍 more like this — similar findings get a lower confidence bar">
                <Button size="sm" variant={voted === "upvote" ? "primary" : "ghost"} aria-pressed={voted === "upvote"} aria-label="Upvote: more like this" loading={fb.isPending && fb.variables?.kind === "upvote"} onClick={() => fb.mutate({ id: f.id, kind: "upvote" }, { onSuccess: () => setVoted("upvote") })}>
                  <ThumbsUp className="h-3.5 w-3.5" />{f.feedback ? <span className="tabular-nums">{f.feedback.upvotes + (voted === "upvote" && f.feedback.mine !== "upvote" ? 1 : 0)}</span> : null}
                </Button>
              </Tooltip>
              <Tooltip content="Teaches MANTIS: 👎 stop making these — similar findings are hidden; a category is muted once it is net downvoted (never Critical, logic or security)">
                <Button size="sm" variant={voted === "downvote" ? "primary" : "ghost"} aria-pressed={voted === "downvote"} aria-label="Downvote: stop making these" loading={fb.isPending && fb.variables?.kind === "downvote"} onClick={() => fb.mutate({ id: f.id, kind: "downvote" }, { onSuccess: () => setVoted("downvote") })}>
                  <ThumbsDown className="h-3.5 w-3.5" />{f.feedback ? <span className="tabular-nums">{f.feedback.downvotes + (voted === "downvote" && f.feedback.mine !== "downvote" ? 1 : 0)}</span> : null}
                </Button>
              </Tooltip>
              <span className="ml-auto font-mono text-[10px] text-fg-subtle" title="Fingerprint (stable across PR updates)">{f.fingerprint}</span>
              <InlineError error={err} />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
