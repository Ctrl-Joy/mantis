import { ArrowDown, ArrowUp, Play, Sparkles } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import type { FindingRecord, Review } from "@/api/types";
import { Markdown } from "@/components/Markdown";
import { FixMenu } from "@/components/FixMenu";
import { LargePrCallout, PrSizeBadge } from "@/components/PrSize";
import { PathLine, ProviderChip, SeverityBadge, SeverityCounts, SourceChip, StatusPill } from "@/components/domain";
import { Badge, Button, EmptyState, Page, Panel, Skeleton } from "@/components/ui";
import { formatCompact, formatDuration, formatNumber } from "@/lib/format";
import { categoryLabel, countBySeverity, isMockProvider, sortFindings, type FindingSortKey } from "@/lib/severity";

const Mermaid = lazy(() => import("@/components/Mermaid").then((m) => ({ default: m.Mermaid })));

export function SummaryTab({ review, loading, findings, onOpenFinding, onRun, running }: { review: Review | undefined; loading: boolean; findings: FindingRecord[]; onOpenFinding: (id: string) => void; onRun: () => void; running: boolean }) {
  const [sort, setSort] = useState<{ key: FindingSortKey; dir: "asc" | "desc" }>({ key: "severity", dir: "desc" });
  if (loading) return <Page><Skeleton className="h-4 w-1/3" /><Skeleton className="h-24 w-full" /><Skeleton className="h-40 w-full" /></Page>;
  if (!review)
    return (
      <EmptyState
        className="mt-10"
        icon={<Sparkles className="h-6 w-6" />}
        title="This pull request has not been reviewed"
        description="Run a review: MANTIS builds the change set against the indexed graph, plans agent tasks, validates every finding, and writes a summary with a merge score."
        action={<Button variant="primary" icon={<Play className="h-4 w-4" />} loading={running} onClick={onRun}>Run review</Button>}
      />
    );

  const s = review.stats ?? {};
  const rows = sortFindings(findings, sort.key, sort.dir);
  const SortHead = ({ k, label, className }: { k: FindingSortKey; label: string; className?: string }) => (
    <th className={className} aria-sort={sort.key === k ? (sort.dir === "desc" ? "descending" : "ascending") : "none"}>
      <button className="inline-flex items-center gap-1 hover:text-fg" onClick={() => setSort((p) => ({ key: k, dir: p.key === k && p.dir === "desc" ? "asc" : "desc" }))}>
        {label}
        {sort.key === k && (sort.dir === "desc" ? <ArrowDown className="h-3 w-3" /> : <ArrowUp className="h-3 w-3" />)}
      </button>
    </th>
  );

  const size = review.size_report ?? null;

  return (
    <Page>
      {size?.large && <LargePrCallout report={size} />}
      <div className="grid grid-cols-1 xl:grid-cols-[1fr_300px] gap-4 items-start">
        <div className="space-y-4 min-w-0">
          <Panel title="Summary" actions={review.providers.some(isMockProvider) ? <Badge tone="medium">template summary (mock)</Badge> : null}>
            <div className="p-4">
              {review.summary ? <Markdown>{review.summary}</Markdown> : <p className="text-xs text-fg-muted">{review.status === "running" || review.status === "queued" ? "The summary is written after all agents finish." : "No summary was produced."}</p>}
            </div>
          </Panel>
          {review.diagram && (
            <Panel title="Change flow">
              <div className="p-4">
                <Suspense fallback={<Skeleton className="h-40 w-full" />}>
                  <Mermaid code={review.diagram} />
                </Suspense>
              </div>
            </Panel>
          )}
          {review.file_summaries.length > 0 && (
            <Panel title="Files">
              <ul className="divide-y divide-border">
                {review.file_summaries.map((f) => {
                  const fs = findings.filter((x) => x.location.path === f.path);
                  return (
                    <li key={f.path} className="px-4 py-2.5">
                      <div className="flex items-center gap-3">
                        <PathLine path={f.path} />
                        <span className="ml-auto">{fs.length > 0 && <SeverityCounts counts={countBySeverity(fs)} />}</span>
                      </div>
                      <div className="mt-0.5 text-sm text-fg-muted">{f.summary}</div>
                    </li>
                  );
                })}
              </ul>
            </Panel>
          )}
        </div>
        <Panel title="Review details">
          <dl className="grid grid-cols-2 gap-x-3 gap-y-2 p-3 text-xs">
            {([
              ["Status", <StatusPill key="s" status={review.status} />],
              ["Trigger", review.trigger],
              ...(size ? [["Size", <PrSizeBadge key="sz" report={size} />] as [string, React.ReactNode]] : []),
              ["Files reviewed", formatNumber(s.files_reviewed)],
              ["Agent tasks", `${formatNumber(s.agent_tasks)}${s.tasks_failed ? ` (${s.tasks_failed} failed)` : ""}`],
              ["Candidates", formatNumber(s.candidates)],
              ["Duplicates merged", formatNumber(s.duplicates_merged)],
              ["Rejected by validation", formatNumber(s.rejected_by_validation)],
              ["Runtime-reproduced", formatNumber(s.runtime_reproduced)],
              ["LLM requests", formatNumber(s.llm_requests)],
              ...(s.llm_failed ? [["LLM calls failed", formatNumber(s.llm_failed)] as [string, string]] : []),
              ["Tokens in / out", `${formatCompact(s.input_tokens)} / ${formatCompact(s.output_tokens)}`],
              ["Duration", formatDuration(s.duration_ms)],
            ] as Array<[string, React.ReactNode]>).map(([k, v]) => (
              <div key={k} className="contents">
                <dt className="text-fg-muted">{k}</dt>
                <dd className="text-right tabular-nums">{v}</dd>
              </div>
            ))}
          </dl>
          <div className="border-t border-border p-3">
            <div className="mb-1.5 text-xs text-fg-muted">Providers used</div>
            <div className="flex flex-wrap gap-1">{review.providers.length ? review.providers.map((p) => <ProviderChip key={p} provider={p} />) : <span className="text-xs text-fg-subtle">none (static only)</span>}</div>
          </div>
        </Panel>
      </div>
      <Panel title={`Findings (${findings.length})`} actions={<SeverityCounts counts={countBySeverity(findings)} />}>
        {rows.length === 0 ? (
          <EmptyState title={review.status === "succeeded" ? "No findings passed validation" : "No findings yet"} description={review.status === "succeeded" ? "Nothing met the configured severity/confidence thresholds. See the Rejected tab for candidates removed by validation." : undefined} />
        ) : (
          <table className="table-base">
            <thead>
              <tr>
                <SortHead k="severity" label="Severity" className="w-24" />
                <th>Finding</th>
                <SortHead k="path" label="Location" className="w-[28%]" />
                <th className="w-32">Category</th>
                <SortHead k="confidence" label="Confidence" className="w-24" />
                <th className="w-40">Source</th>
                <th className="w-16"><span className="sr-only">Fix</span></th>
              </tr>
            </thead>
            <tbody>
              {rows.map((f) => (
                <tr key={f.id} className="cursor-pointer" onClick={() => onOpenFinding(f.id)}>
                  <td><SeverityBadge severity={f.severity} /></td>
                  <td className="max-w-0">
                    <button className="block w-full truncate text-left font-medium hover:underline" onClick={(e) => { e.stopPropagation(); onOpenFinding(f.id); }}>{f.title}</button>
                  </td>
                  <td className="max-w-0 truncate"><PathLine path={f.location.path} start={f.location.lines.start} end={f.location.lines.end} /></td>
                  <td className="text-xs text-fg-muted">{categoryLabel(f.category)}</td>
                  <td className="tabular-nums text-xs">{Math.round(f.confidence * 100)}%</td>
                  <td><SourceChip source={f.source} /></td>
                  <td className="text-right"><FixMenu findingId={f.id} compact /></td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </Page>
  );
}
