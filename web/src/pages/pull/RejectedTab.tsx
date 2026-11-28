import { ChevronDown, ChevronRight, ShieldCheck, XCircle, CheckCircle2 } from "lucide-react";
import { useState } from "react";
import type { FindingRecord, Review } from "@/api/types";
import { EvidenceItem } from "@/components/diff/FindingThread";
import { Markdown } from "@/components/Markdown";
import { PathLine, ProviderChip, SeverityBadge, SourceChip } from "@/components/domain";
import { Badge, EmptyState, Page, Panel } from "@/components/ui";
import { categoryLabel, sortFindings } from "@/lib/severity";

function RejectedRow({ f }: { f: FindingRecord }) {
  const [open, setOpen] = useState(false);
  const failed = f.validation?.checks.filter((c) => !c.passed) ?? [];
  return (
    <li className="border-b border-border last:border-0">
      <button className="flex w-full items-start gap-2 px-3 py-2 text-left hover:bg-subtle" onClick={() => setOpen(!open)} aria-expanded={open}>
        {open ? <ChevronDown className="mt-0.5 h-4 w-4 shrink-0 text-fg-subtle" /> : <ChevronRight className="mt-0.5 h-4 w-4 shrink-0 text-fg-subtle" />}
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <SeverityBadge severity={f.severity} />
            <span className="font-medium">{f.title}</span>
            <span className="text-2xs text-fg-muted">{Math.round(f.confidence * 100)}%</span>
          </div>
          <div className="mt-0.5 flex flex-wrap items-center gap-2">
            <PathLine path={f.location.path} start={f.location.lines.start} end={f.location.lines.end} />
            {failed.length ? failed.map((c) => <Badge key={c.name} tone="high" mono><XCircle className="h-3 w-3" />{c.name}</Badge>) : <Badge tone="neutral">no check details</Badge>}
          </div>
        </div>
      </button>
      {open && (
        <div className="space-y-3 px-9 pb-3">
          <div className="flex flex-wrap gap-1.5">
            <Badge tone="neutral">{categoryLabel(f.category)}</Badge>
            <SourceChip source={f.source} />
            <ProviderChip provider={f.provider} />
            {f.agents.map((a) => <Badge key={a} tone="outline" className="capitalize">{a}</Badge>)}
          </div>
          {f.validation && (
            <table className="table-base rounded border border-border">
              <thead><tr><th className="w-8" /><th className="w-48">Check</th><th>Detail</th></tr></thead>
              <tbody>
                {f.validation.checks.map((c) => (
                  <tr key={c.name}>
                    <td>{c.passed ? <CheckCircle2 className="h-3.5 w-3.5 text-accent" /> : <XCircle className="h-3.5 w-3.5 text-sev-critical" />}</td>
                    <td className="font-mono text-xs">{c.name}</td>
                    <td className="text-xs text-fg-muted">{c.detail}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <Markdown>{f.body}</Markdown>
          {f.evidence.length > 0 && <div className="space-y-2">{f.evidence.map((e, i) => <EvidenceItem key={i} ev={e} />)}</div>}
        </div>
      )}
    </li>
  );
}

export function RejectedTab({ review, rejected }: { review: Review | undefined; rejected: FindingRecord[] }) {
  if (!review) return <EmptyState className="mt-10" title="No review selected" />;
  return (
    <Page>
      <p className="max-w-3xl text-xs text-fg-muted">
        Candidates removed by validation are kept for transparency and never posted. A finding is rejected when it does not point at a real line at head, quotes code that does not match, cannot be anchored in the diff, lacks non-reasoning evidence for High+ severity, falls below thresholds, is suppressed, or exceeds the comment budget.
      </p>
      <Panel title={`Rejected (${rejected.length})`}>
        {rejected.length === 0 ? (
          <EmptyState icon={<ShieldCheck className="h-6 w-6" />} title="Nothing was rejected" description={review.status === "succeeded" ? "Every candidate passed validation." : "Rejected findings appear once validation runs."} />
        ) : (
          <ul>{sortFindings(rejected).map((f) => <RejectedRow key={f.id} f={f} />)}</ul>
        )}
      </Panel>
    </Page>
  );
}
