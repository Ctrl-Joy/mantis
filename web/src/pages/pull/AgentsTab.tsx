import { Bot, Brain, Database, MessageSquare, ScanSearch } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTaskEvents } from "@/api/hooks";
import type { AgentEventRecord, AgentTaskRecord, Review, TaskScope } from "@/api/types";
import { EvidenceItem } from "@/components/diff/FindingThread";
import { PathLine, StatusPill } from "@/components/domain";
import { Badge, EmptyState, ErrorState, Segmented, SkeletonRows } from "@/components/ui";
import { cn, durationBetween, formatDuration, formatNumber } from "@/lib/format";
import { isMockProvider } from "@/lib/severity";

const STATUS_STROKE: Record<string, string> = {
  succeeded: "rgb(var(--accent))",
  running: "rgb(var(--sev-low))",
  failed: "rgb(var(--sev-critical))",
  timed_out: "rgb(var(--sev-critical))",
  cancelled: "rgb(var(--fg-subtle))",
  skipped: "rgb(var(--fg-subtle))",
  pending: "rgb(var(--border-strong))",
};

export function scopeLabel(s: TaskScope): string {
  switch (s.type) {
    case "files":
      return s.paths.length === 1 ? s.paths[0]! : `${s.paths.length} files`;
    case "symbol":
      return s.symbol_id;
    case "verify":
      return `verify ${s.finding_fingerprint.slice(0, 10)}`;
    case "change_set":
      return "whole change set";
  }
}

/** Dependency depth per task (longest path from a root). Cycles are cut. */
export function taskDepths(tasks: readonly AgentTaskRecord[]): Map<string, number> {
  const byId = new Map(tasks.map((t) => [t.id, t]));
  const depth = new Map<string, number>();
  const visiting = new Set<string>();
  const visit = (id: string): number => {
    if (depth.has(id)) return depth.get(id)!;
    if (visiting.has(id)) return 0;
    visiting.add(id);
    const t = byId.get(id);
    const d = t && t.depends_on.length ? 1 + Math.max(...t.depends_on.filter((x) => byId.has(x)).map(visit), -1) : 0;
    visiting.delete(id);
    depth.set(id, Math.max(0, d));
    return depth.get(id)!;
  };
  tasks.forEach((t) => visit(t.id));
  return depth;
}

const W = 210, H = 48, GX = 56, GY = 10;

function TaskDag({ tasks, selected, onSelect }: { tasks: AgentTaskRecord[]; selected: string | null; onSelect: (id: string) => void }) {
  const layout = useMemo(() => {
    const d = taskDepths(tasks);
    const cols = new Map<number, AgentTaskRecord[]>();
    for (const t of tasks) (cols.get(d.get(t.id)!) ?? cols.set(d.get(t.id)!, []).get(d.get(t.id)!)!).push(t);
    const pos = new Map<string, { x: number; y: number }>();
    let maxRows = 0;
    [...cols.keys()].sort((a, b) => a - b).forEach((c) => {
      const col = cols.get(c)!.sort((a, b) => a.agent.localeCompare(b.agent));
      maxRows = Math.max(maxRows, col.length);
      col.forEach((t, i) => pos.set(t.id, { x: 12 + c * (W + GX), y: 12 + i * (H + GY) }));
    });
    return { pos, width: 24 + cols.size * (W + GX) - GX, height: 24 + maxRows * (H + GY) - GY };
  }, [tasks]);

  return (
    <div className="overflow-auto">
      <svg width={layout.width} height={layout.height} role="img" aria-label="Agent task dependency graph">
        {tasks.flatMap((t) =>
          t.depends_on.map((dep) => {
            const a = layout.pos.get(dep), b = layout.pos.get(t.id);
            if (!a || !b) return null;
            const x1 = a.x + W, y1 = a.y + H / 2, x2 = b.x, y2 = b.y + H / 2, mx = (x1 + x2) / 2;
            const hot = selected === t.id || selected === dep;
            return <path key={`${dep}-${t.id}`} d={`M${x1},${y1} C${mx},${y1} ${mx},${y2} ${x2},${y2}`} fill="none" stroke={hot ? "rgb(var(--fg-muted))" : "rgb(var(--border-strong))"} strokeWidth={hot ? 1.6 : 1} />;
          }),
        )}
        {tasks.map((t) => {
          const p = layout.pos.get(t.id)!;
          const sel = selected === t.id;
          return (
            <g key={t.id} transform={`translate(${p.x},${p.y})`} tabIndex={0} role="button" aria-label={`${t.agent} task, ${t.status}`} className="cursor-pointer focus:outline-none" onClick={() => onSelect(t.id)} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onSelect(t.id))}>
              <rect width={W} height={H} rx={5} className={sel ? "fill-accent/10" : "fill-panel"} stroke={sel ? "rgb(var(--fg))" : "rgb(var(--border-strong))"} strokeWidth={sel ? 1.5 : 1} />
              <rect width={3} height={H - 10} x={0} y={5} rx={1.5} fill={STATUS_STROKE[t.status] ?? STATUS_STROKE.pending} />
              <text x={12} y={18} fontSize={11.5} className="fill-fg font-semibold capitalize">{t.agent}</text>
              <text x={W - 10} y={18} fontSize={10} textAnchor="end" className="fill-fg-subtle">{t.status.replace("_", " ")}</text>
              <text x={12} y={36} fontSize={10.5} className="fill-fg-muted font-mono">{((s) => (s.length > (t.findings > 0 ? 20 : 28) ? "…" + s.slice(-(t.findings > 0 ? 19 : 27)) : s))(scopeLabel(t.scope))}</text>
              {t.findings > 0 && <text x={W - 10} y={36} fontSize={10} textAnchor="end" className="fill-fg font-semibold">{t.findings} found</text>}
              <title>{t.objective}</title>
            </g>
          );
        })}
      </svg>
    </div>
  );
}

function StepRow({ e }: { e: AgentEventRecord }) {
  const s = e.step;
  const time = new Date(e.at).toLocaleTimeString([], { hour12: false });
  let icon = <MessageSquare className="h-3.5 w-3.5" />;
  let body: React.ReactNode = null;
  if (s.type === "retrieve") {
    icon = <Database className="h-3.5 w-3.5 text-sev-low" />;
    body = <><b className="font-medium">retrieve</b> <code className="font-mono">{s.tool}</code> <span className="text-fg-muted">“{s.query}”</span> → <span className="tabular-nums">{s.results}</span> result(s)</>;
  } else if (s.type === "analyze") {
    icon = <ScanSearch className="h-3.5 w-3.5 text-accent" />;
    body = <><b className="font-medium">analyzer</b> <code className="font-mono">{s.analyzer}</code> → <span className="tabular-nums">{s.candidates}</span> candidate(s)</>;
  } else if (s.type === "model_call") {
    icon = <Brain className="h-3.5 w-3.5 text-sev-high" />;
    body = (
      <>
        <b className="font-medium">model</b> <code className="font-mono">{s.provider}/{s.model}</code>
        {isMockProvider(s.provider) && <Badge tone="medium" className="ml-1">mock</Badge>}
        <span className="ml-2 tabular-nums text-fg-muted">{formatNumber(s.input_tokens)} in · {formatNumber(s.output_tokens)} out · {formatDuration(s.latency_ms)}</span>
      </>
    );
  } else {
    body = <span className="text-fg-muted">{s.message}</span>;
  }
  return (
    <li className="flex items-start gap-2 px-3 py-1.5 text-xs">
      <span className="w-16 shrink-0 font-mono text-2xs text-fg-subtle tabular-nums pt-px">{time}</span>
      <span className="pt-px">{icon}</span>
      <span className="min-w-0 break-words">{body}</span>
    </li>
  );
}

function TaskDetail({ review, task, live }: { review: Review; task: AgentTaskRecord; live: boolean }) {
  const events = useTaskEvents(review.id, task.id, live && (task.status === "running" || task.status === "pending"));
  const byId = new Map((review.tasks ?? []).map((t) => [t.id, t]));
  const model = (events.data ?? []).filter((e) => e.step.type === "model_call");
  const tokens = model.reduce((a, e) => a + (e.step.type === "model_call" ? e.step.input_tokens + e.step.output_tokens : 0), 0);
  return (
    <div className="flex h-full flex-col">
      <div className="space-y-2 border-b border-border p-3">
        <div className="flex items-center gap-2">
          <span className="text-sm font-semibold capitalize">{task.agent}</span>
          <StatusPill status={task.status} />
          {task.attempt > 1 && <Badge tone="high">attempt {task.attempt}</Badge>}
          <span className="ml-auto text-xs tabular-nums text-fg-muted">{formatDuration(task.duration_ms ?? durationBetween(task.started_at, task.finished_at))}</span>
        </div>
        <p className="text-sm">{task.objective}</p>
        <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-fg-muted">
          <span>Scope: {task.scope.type === "files" ? task.scope.paths.map((p) => <span key={p} className="mr-1"><PathLine path={p} /></span>) : <code className="font-mono">{scopeLabel(task.scope)}</code>}</span>
          <span>Findings: <b className="text-fg tabular-nums">{task.findings}</b></span>
          {model.length > 0 && <span>Model calls: <b className="text-fg tabular-nums">{model.length}</b> · {formatNumber(tokens)} tokens</span>}
        </div>
        {task.depends_on.length > 0 && (
          <div className="text-xs text-fg-muted">
            Depends on: {task.depends_on.map((d) => <Badge key={d} tone="outline" className="mr-1 capitalize">{byId.get(d)?.agent ?? d.slice(0, 8)}</Badge>)}
          </div>
        )}
        {task.error && <div className="rounded border border-sev-critical/30 bg-sev-critical/5 px-2 py-1 font-mono text-xs text-sev-critical">{task.error}</div>}
      </div>
      {task.notes.length > 0 && (
        <div className="border-b border-border p-3 space-y-2">
          <div className="text-2xs font-medium uppercase tracking-wide text-fg-subtle">Notes for other agents</div>
          {task.notes.map((n, i) => (
            <div key={i} className="text-xs">
              {n.location && <PathLine path={n.location.path} start={n.location.lines.start} end={n.location.lines.end} />}
              <p>{n.text}</p>
              {n.evidence.map((e, j) => <div key={j} className="mt-1"><EvidenceItem ev={e} /></div>)}
            </div>
          ))}
        </div>
      )}
      <div className="flex items-center justify-between px-3 pt-2 pb-1 text-2xs font-medium uppercase tracking-wide text-fg-subtle">
        <span>Investigation log</span>
        <span>{events.data?.length ?? 0} steps</span>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {events.isLoading ? <SkeletonRows rows={6} cols={2} /> : events.error ? <div className="p-3"><ErrorState error={events.error} compact /></div> : events.data!.length === 0 ? <div className="px-3 py-3 text-xs text-fg-subtle">{task.status === "pending" ? "Not started yet." : "No steps recorded."}</div> : (
          <ol className="divide-y divide-border">{events.data!.map((e, i) => <StepRow key={e.id ?? i} e={e} />)}</ol>
        )}
      </div>
    </div>
  );
}

export function AgentsTab({ review, live }: { review: Review | undefined; live: boolean }) {
  const tasks = useMemo(() => review?.tasks ?? [], [review]);
  const [sel, setSel] = useState<string | null>(null);
  const [view, setView] = useState<"graph" | "list">("graph");
  useEffect(() => {
    if (!sel && tasks.length) setSel((tasks.find((t) => t.status === "running") ?? tasks.find((t) => t.findings > 0) ?? tasks[0]!).id);
  }, [tasks, sel]);
  if (!review) return <EmptyState className="mt-10" icon={<Bot className="h-6 w-6" />} title="No review selected" />;
  if (!tasks.length) return <EmptyState className="mt-10" icon={<Bot className="h-6 w-6" />} title={review.status === "queued" ? "Waiting for the planner" : "No agent tasks recorded"} description="The orchestrator plans one task per agent and file group, plus symbol tasks for high-impact changes." />;
  const task = tasks.find((t) => t.id === sel);
  const counts = tasks.reduce<Record<string, number>>((a, t) => ((a[t.status] = (a[t.status] ?? 0) + 1), a), {});

  return (
    <div className="grid h-full grid-cols-[1fr_440px] max-[1279px]:grid-cols-[1fr_380px]">
      <div className="flex min-h-0 flex-col">
        <div className="flex h-10 shrink-0 items-center gap-3 border-b border-border px-4">
          <Segmented label="Task view" value={view} onChange={setView} options={[{ value: "graph", label: "Graph" }, { value: "list", label: "List" }]} />
          <span className="text-xs text-fg-muted">{tasks.length} tasks · {Object.entries(counts).map(([k, v]) => `${v} ${k.replace("_", " ")}`).join(" · ")}</span>
        </div>
        <div className="min-h-0 flex-1 overflow-auto">
          {view === "graph" ? (
            <div className="p-3"><TaskDag tasks={tasks} selected={sel} onSelect={setSel} /></div>
          ) : (
            <table className="table-base">
              <thead><tr><th className="w-28">Agent</th><th>Objective</th><th className="w-[22%]">Scope</th><th className="w-28">Status</th><th className="w-20 text-right">Duration</th><th className="w-20 text-right">Findings</th><th className="w-16 text-right">Deps</th></tr></thead>
              <tbody>
                {tasks.map((t) => (
                  <tr key={t.id} className={cn("cursor-pointer", sel === t.id && "bg-accent/5")} onClick={() => setSel(t.id)}>
                    <td className="capitalize font-medium">{t.agent}</td>
                    <td className="max-w-0 truncate text-xs" title={t.objective}>{t.objective}</td>
                    <td className="max-w-0 truncate font-mono text-2xs text-fg-muted">{scopeLabel(t.scope)}</td>
                    <td><StatusPill status={t.status} /></td>
                    <td className="text-right text-xs tabular-nums text-fg-muted">{formatDuration(t.duration_ms ?? durationBetween(t.started_at, t.finished_at))}</td>
                    <td className="text-right text-xs tabular-nums">{t.findings}</td>
                    <td className="text-right text-xs tabular-nums text-fg-muted">{t.depends_on.length || ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      </div>
      <aside className="min-h-0 border-l border-border bg-panel">{task ? <TaskDetail key={task.id} review={review} task={task} live={live} /> : null}</aside>
    </div>
  );
}
