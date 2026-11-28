import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useIndexRuns, qk } from "@/api/hooks";
import type { GlobalEvent, Repository } from "@/api/types";
import { Sha, StatusPill, TimeAgo } from "@/components/domain";
import { StreamDot } from "@/components/LiveJobs";
import { EmptyState, ErrorState, Page, Panel, SkeletonRows, Stat, StatStrip } from "@/components/ui";
import { useEventStream } from "@/hooks/useEventStream";
import { durationBetween, formatDuration, formatNumber } from "@/lib/format";
import { LANGUAGE_COLOR, LANGUAGE_LABEL, normalizeLanguages } from "@/lib/languages";

export function RepoOverviewTab({ repo }: { repo: Repository }) {
  const runs = useIndexRuns(repo.id, repo.status === "indexing");
  const qc = useQueryClient();
  const active = runs.data?.some((r) => r.status === "running" || r.status === "queued") || repo.status === "indexing";
  const [live, setLive] = useState<Record<string, { done: number; total: number; stage?: string }>>({});

  const stream = useEventStream<GlobalEvent>(active ? "/api/events" : null, ({ data }) => {
    if (!data || typeof data !== "object" || data.repo_id !== repo.id) return;
    const key = data.index_run_id ?? "current";
    if (data.event === "progress") setLive((p) => ({ ...p, [key]: { ...p[key], done: data.done, total: data.total } }));
    if (data.event === "stage") setLive((p) => ({ ...p, [key]: { done: p[key]?.done ?? 0, total: p[key]?.total ?? 0, stage: data.message || data.stage } }));
    if (data.event === "completed" || data.event === "failed") {
      qc.invalidateQueries({ queryKey: qk.indexRuns(repo.id) });
      qc.invalidateQueries({ queryKey: qk.repo(repo.id) });
    }
  });

  const langs = normalizeLanguages(repo.stats?.languages);
  const totalFiles = langs.reduce((a, l) => a + l.files, 0) || 1;
  const s = repo.stats ?? {};

  return (
    <Page>
      <StatStrip className="grid-cols-4">
        <Stat label="Files" value={formatNumber(s.files)} />
        <Stat label="Symbols" value={formatNumber(s.symbols)} sub="functions, types, methods…" />
        <Stat label="Graph edges" value={formatNumber(s.edges)} sub="imports, calls, references" />
        <Stat label="Lines" value={formatNumber(s.lines)} />
      </StatStrip>
      <div className="grid grid-cols-1 xl:grid-cols-[340px_1fr] gap-4 items-start">
        <Panel title="Languages">
          {langs.length === 0 ? (
            <EmptyState title="No language data" description="Language breakdown appears after the first index." className="py-6" />
          ) : (
            <div className="p-3 space-y-3">
              <div className="flex h-2 gap-[2px] overflow-hidden rounded">
                {langs.map((l) => <div key={l.language} style={{ width: `${(l.files / totalFiles) * 100}%`, background: LANGUAGE_COLOR[l.language] ?? LANGUAGE_COLOR.unknown }} title={`${l.language}: ${l.files} files`} />)}
              </div>
              <ul className="space-y-1">
                {langs.map((l) => (
                  <li key={l.language} className="flex items-center gap-2 text-sm">
                    <span className="h-2 w-2 rounded-full" style={{ background: LANGUAGE_COLOR[l.language] ?? LANGUAGE_COLOR.unknown }} />
                    <span className="flex-1">{LANGUAGE_LABEL[l.language] ?? l.language}</span>
                    <span className="text-xs tabular-nums text-fg-muted">{formatNumber(l.files)} files</span>
                    <span className="w-10 text-right text-xs tabular-nums text-fg-subtle">{Math.round((l.files / totalFiles) * 100)}%</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </Panel>
        <Panel title="Index runs" actions={active ? <StreamDot status={stream.status} /> : null}>
          {runs.isLoading ? (
            <SkeletonRows rows={4} cols={5} />
          ) : runs.error ? (
            <div className="p-3"><ErrorState error={runs.error} compact onRetry={() => runs.refetch()} /></div>
          ) : runs.data!.length === 0 ? (
            <EmptyState title="Not indexed yet" description="Use Re-index to parse the repository into its symbol graph." />
          ) : (
            <table className="table-base">
              <thead>
                <tr><th className="w-28">Status</th><th className="w-24">Mode</th><th className="w-24">Commit</th><th>Progress</th><th className="w-20 text-right">Symbols</th><th className="w-20 text-right">Edges</th><th className="w-20 text-right">Duration</th><th className="w-24 text-right">Started</th></tr>
              </thead>
              <tbody>
                {runs.data!.map((run, i) => {
                  const l = live[run.id] ?? (i === 0 && run.status === "running" ? live.current : undefined);
                  const done = l?.done ?? run.files_parsed + run.files_skipped;
                  const total = l?.total || run.files_total;
                  const pct = total ? Math.min(100, Math.round((done / total) * 100)) : run.status === "succeeded" ? 100 : 0;
                  return (
                    <tr key={run.id}>
                      <td><StatusPill status={run.status} /></td>
                      <td className="text-xs text-fg-muted">{run.mode}</td>
                      <td><Sha sha={run.commit_sha} /></td>
                      <td>
                        {run.error ? (
                          <span className="text-xs text-sev-critical" title={run.error}>{run.error}</span>
                        ) : (
                          <div className="flex items-center gap-2">
                            <div className="h-1 w-full max-w-[200px] overflow-hidden rounded bg-muted">
                              <div className={run.status === "failed" ? "h-full bg-sev-critical" : "h-full bg-accent"} style={{ width: `${pct}%` }} />
                            </div>
                            <span className="whitespace-nowrap text-2xs tabular-nums text-fg-muted">
                              {formatNumber(done)}/{formatNumber(total)} files{run.files_skipped ? ` · ${run.files_skipped} skipped` : ""}
                              {l?.stage && run.status === "running" ? ` · ${l.stage}` : ""}
                            </span>
                          </div>
                        )}
                      </td>
                      <td className="text-right text-xs tabular-nums">{formatNumber(run.symbols)}</td>
                      <td className="text-right text-xs tabular-nums">{formatNumber(run.edges)}</td>
                      <td className="text-right text-xs tabular-nums text-fg-muted">{formatDuration(durationBetween(run.started_at, run.finished_at))}</td>
                      <td className="text-right text-xs"><TimeAgo iso={run.started_at ?? run.created_at} /></td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </Panel>
      </div>
    </Page>
  );
}
