import { useQueryClient } from "@tanstack/react-query";
import { Activity } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { useJobs, qk } from "@/api/hooks";
import type { GlobalEvent, Job } from "@/api/types";
import { useEventStream } from "@/hooks/useEventStream";
import { StatusPill, TimeAgo } from "./domain";
import { EmptyState, ErrorState, Panel, SkeletonRows } from "./ui";
import { cn } from "@/lib/format";

interface Live {
  done?: number;
  total?: number;
  stage?: string;
  message?: string;
}

const KIND_LABEL: Record<string, string> = {
  index_repo: "Index repository",
  review_pr: "Review pull request",
  post_review: "Post review",
  sync_pr: "Sync pull request",
  rebuild_knowledge: "Rebuild knowledge base",
};

function jobLink(j: Job): string | null {
  const p = j.payload ?? {};
  if (typeof p.pr_id === "string") return `/pulls/${p.pr_id}`;
  if (typeof p.repo_id === "string") return `/repos/${p.repo_id}`;
  return null;
}

export function StreamDot({ status }: { status: string }) {
  const label = status === "open" ? "Live" : status === "reconnecting" ? "Reconnecting…" : status === "connecting" ? "Connecting…" : "Offline";
  return (
    <span className="inline-flex items-center gap-1.5 text-2xs text-fg-muted" title={`Event stream: ${status}`}>
      <span className={cn("h-1.5 w-1.5 rounded-full", status === "open" ? "bg-accent" : status === "closed" || status === "idle" ? "bg-fg-subtle" : "bg-sev-medium")} />
      {label}
    </span>
  );
}

/** Active jobs (queued/running) with live progress from GET /events. */
export function LiveJobs() {
  const running = useJobs("running");
  const queued = useJobs("queued");
  const qc = useQueryClient();
  const [live, setLive] = useState<Record<string, Live>>({});
  const pending = useRef<number | null>(null);

  const stream = useEventStream<GlobalEvent>("/api/events", ({ data }) => {
    if (!data || typeof data !== "object") return;
    const id = data.job_id ?? data.index_run_id ?? data.review_id;
    if (id) {
      setLive((prev) => {
        const cur = { ...(prev[id] ?? {}) };
        if (data.event === "progress") Object.assign(cur, { done: data.done, total: data.total });
        if (data.event === "stage") Object.assign(cur, { stage: data.stage, message: data.message });
        return { ...prev, [id]: cur };
      });
    }
    // Coalesce list refreshes on lifecycle events.
    if (["completed", "failed", "stage", "task_started"].includes(data.event) && pending.current === null) {
      pending.current = window.setTimeout(() => {
        pending.current = null;
        qc.invalidateQueries({ queryKey: qk.jobs("running") });
        qc.invalidateQueries({ queryKey: qk.jobs("queued") });
        if (data.event === "completed" || data.event === "failed") {
          qc.invalidateQueries({ queryKey: qk.repos });
          qc.invalidateQueries({ queryKey: ["pulls"] });
        }
      }, 400);
    }
  });

  const jobs = useMemo(() => [...(running.data ?? []), ...(queued.data ?? [])], [running.data, queued.data]);
  const err = running.error ?? queued.error;

  return (
    <Panel title="Active jobs" actions={<StreamDot status={stream.status} />}>
      {running.isLoading ? (
        <SkeletonRows rows={3} cols={3} />
      ) : err ? (
        <div className="p-3">
          <ErrorState error={err} compact onRetry={() => { running.refetch(); queued.refetch(); }} />
        </div>
      ) : jobs.length === 0 ? (
        <EmptyState icon={<Activity className="h-5 w-5" />} title="No jobs running" description="Index runs and reviews appear here with live progress." />
      ) : (
        <ul className="divide-y divide-border">
          {jobs.map((j) => {
            const l = live[j.id] ?? (typeof j.payload?.index_run_id === "string" ? live[j.payload.index_run_id] : undefined) ?? (typeof j.payload?.review_id === "string" ? live[j.payload.review_id] : undefined);
            const pct = l?.total ? Math.min(100, Math.round(((l.done ?? 0) / l.total) * 100)) : null;
            const to = jobLink(j);
            const title = j.label ?? KIND_LABEL[j.kind] ?? j.kind;
            return (
              <li key={j.id} className="px-3 py-2">
                <div className="flex items-center gap-2">
                  <StatusPill status={j.status} />
                  {to ? <Link to={to} className="truncate text-sm hover:underline">{title}</Link> : <span className="truncate text-sm">{title}</span>}
                  <span className="ml-auto text-2xs text-fg-subtle"><TimeAgo iso={j.locked_at ?? j.created_at} /></span>
                </div>
                {(l?.stage || pct !== null) && (
                  <div className="mt-1.5 flex items-center gap-2">
                    <div className="h-1 flex-1 overflow-hidden rounded bg-muted">
                      <div className="h-full bg-accent transition-[width]" style={{ width: `${pct ?? 5}%` }} />
                    </div>
                    <span className="w-48 truncate text-right text-2xs text-fg-muted">
                      {l?.stage ? `${l.stage}${l.message ? `: ${l.message}` : ""}` : ""}
                      {pct !== null ? ` ${l?.done}/${l?.total}` : ""}
                    </span>
                  </div>
                )}
                {j.attempts > 1 && <div className="mt-1 text-2xs text-sev-high">Attempt {j.attempts}{j.last_error ? ` — last error: ${j.last_error}` : ""}</div>}
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}
