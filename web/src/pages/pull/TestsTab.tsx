import { AlertOctagon, FlaskConical } from "lucide-react";
import { useEffect, useState } from "react";
import { useTestRun, useTestRuns } from "@/api/hooks";
import type { FindingRecord, Review, TestRun } from "@/api/types";
import { Code } from "@/components/diff/FindingThread";
import { SeverityBadge, StatusPill } from "@/components/domain";
import { Badge, EmptyState, ErrorState, Page, Panel, Segmented, SkeletonRows } from "@/components/ui";
import { cn, formatDuration } from "@/lib/format";
import { languageFromPath } from "@/lib/languages";

const KIND_LABEL: Record<string, string> = { existing_suite: "Existing test suite", generated_test: "Generated test", reproduction: "Reproduction" };

function guessLang(image: string): string {
  if (image.includes("rust")) return "rust";
  if (image.includes("python")) return "python";
  if (image.includes("node")) return "typescript";
  if (image.includes("golang") || image.startsWith("go")) return "go";
  return languageFromPath("x.txt");
}

function RunCard({ run, finding, focused }: { run: TestRun; finding?: FindingRecord; focused: boolean }) {
  const needDetail = run.stdout === null && run.stderr === null && !["queued", "running", "blocked"].includes(run.status);
  const detail = useTestRun(run.id, needDetail);
  const r = detail.data ?? run;
  const [out, setOut] = useState<"stdout" | "stderr" | "code">(r.status === "failed" && r.stderr ? "stderr" : r.generated_code ? "code" : "stdout");
  const blocked = r.status === "blocked";

  return (
    <Panel
      id={`run-${r.id}`}
      className={cn(focused && "ring-2 ring-accent/30 border-accent", blocked && "border-sev-high/40")}
      title={<span className="inline-flex items-center gap-2"><FlaskConical className="h-4 w-4 text-fg-subtle" />{KIND_LABEL[r.kind] ?? r.kind}</span>}
      actions={
        <>
          {r.exit_code !== null && <Badge tone={r.exit_code === 0 ? "accent" : "critical"} mono>exit {r.exit_code}</Badge>}
          <span className="text-xs tabular-nums text-fg-muted">{formatDuration(r.duration_ms)}</span>
          <StatusPill status={r.status} />
        </>
      }
    >
      {blocked && (
        <div className="flex items-start gap-2 border-b border-sev-high/30 bg-sev-high/10 px-3 py-2 text-sm">
          <AlertOctagon className="mt-0.5 h-4 w-4 shrink-0 text-sev-high" />
          <div>
            <div className="font-semibold">Blocked — this is not a pass.</div>
            <div className="text-xs text-fg">{r.blocker ?? "The sandbox could not run this test. No verdict on the code was produced."}</div>
          </div>
        </div>
      )}
      <div className="space-y-2 px-3 py-2.5">
        <div className="grid grid-cols-[80px_1fr] gap-y-1 text-xs">
          <span className="text-fg-muted">Image</span><code className="font-mono">{r.image}</code>
          <span className="text-fg-muted">Command</span><code className="font-mono break-all">{r.command}</code>
          {finding && (<><span className="text-fg-muted">Verifies</span><span className="flex items-center gap-1.5"><SeverityBadge severity={finding.severity} />{finding.title}</span></>)}
          {!finding && r.finding_fingerprint && (<><span className="text-fg-muted">Verifies</span><code className="font-mono text-fg-muted">{r.finding_fingerprint}</code></>)}
        </div>
        {(r.stdout || r.stderr || r.generated_code) && (
          <div>
            <Segmented
              label="Output"
              value={out}
              onChange={setOut}
              options={[
                ...(r.generated_code ? [{ value: "code" as const, label: "Generated test" }] : []),
                { value: "stdout" as const, label: `stdout${r.stdout ? "" : " (empty)"}` },
                { value: "stderr" as const, label: `stderr${r.stderr ? "" : " (empty)"}` },
              ]}
            />
            <div className="mt-2">
              {out === "code" && r.generated_code ? (
                <Code text={r.generated_code} lang={guessLang(r.image)} startLine={1} className="max-h-[360px] overflow-auto" />
              ) : (
                <pre className={cn("max-h-[360px] overflow-auto rounded border border-border bg-subtle px-3 py-2 font-mono text-[11.5px] leading-[17px] whitespace-pre-wrap", out === "stderr" && r.stderr && "text-sev-critical")}>{(out === "stderr" ? r.stderr : r.stdout) || "(no output)"}</pre>
              )}
            </div>
          </div>
        )}
        {detail.error ? <ErrorState error={detail.error} compact title="Could not load run output" /> : null}
      </div>
    </Panel>
  );
}

export function TestsTab({ review, findings, focusRun }: { review: Review | undefined; findings: FindingRecord[]; focusRun: string | null }) {
  const runs = useTestRuns(review?.id ?? null);
  const [filter, setFilter] = useState<"all" | "blocked" | "failed" | "passed">("all");
  useEffect(() => {
    if (focusRun && runs.data) setTimeout(() => document.getElementById(`run-${focusRun}`)?.scrollIntoView({ block: "start" }), 50);
  }, [focusRun, runs.data]);
  if (!review) return <EmptyState className="mt-10" title="No review selected" />;
  const list = runs.data ?? [];
  const c = list.reduce<Record<string, number>>((a, r) => ((a[r.status] = (a[r.status] ?? 0) + 1), a), {});
  const shown = list.filter((r) => filter === "all" || r.status === filter || (filter === "failed" && (r.status === "error" || r.status === "timed_out")));
  const byFp = new Map(findings.map((f) => [f.fingerprint, f]));

  return (
    <Page>
      {runs.isLoading ? <Panel><SkeletonRows rows={4} cols={3} /></Panel> : runs.error ? <ErrorState error={runs.error} onRetry={() => runs.refetch()} /> : list.length === 0 ? (
        <Panel>
          <EmptyState
            icon={<FlaskConical className="h-6 w-6" />}
            title="No sandbox runs for this review"
            description="Runtime validation runs existing or generated tests in an isolated container to confirm High+ findings. Enable it in repository settings (requires Docker on the worker). No runs means nothing was verified at runtime — it is not a pass."
          />
        </Panel>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-3">
            <Segmented label="Filter runs" value={filter} onChange={setFilter} options={[{ value: "all", label: `All ${list.length}` }, { value: "passed", label: `Passed ${c.passed ?? 0}` }, { value: "failed", label: `Failed ${(c.failed ?? 0) + (c.error ?? 0) + (c.timed_out ?? 0)}` }, { value: "blocked", label: `Blocked ${c.blocked ?? 0}` }]} />
            {(c.blocked ?? 0) > 0 && <span className="inline-flex items-center gap-1.5 text-xs text-sev-high"><AlertOctagon className="h-3.5 w-3.5" />{c.blocked} run(s) could not execute. Blocked is not a pass.</span>}
          </div>
          <div className="space-y-3">{shown.map((r) => <RunCard key={r.id} run={r} finding={r.finding_fingerprint ? byFp.get(r.finding_fingerprint) : undefined} focused={focusRun === r.id} />)}</div>
        </>
      )}
    </Page>
  );
}
