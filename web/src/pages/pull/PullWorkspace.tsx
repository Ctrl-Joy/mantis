import { useQueryClient } from "@tanstack/react-query";
import { ExternalLink, GitBranch, GitCommitHorizontal, Github, Play, Send, Square } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import { qk, useCancelReview, useDiff, usePostReview, usePull, usePullReviews, useRepo, useReview, useRunReview } from "@/api/hooks";
import type { AgentKind, FindingRecord, ProgressEvent, Review } from "@/api/types";
import { AGENT_KINDS } from "@/api/types";
import { MergeScoreBadge, MockBanner, Sha, StatusPill, TimeAgo } from "@/components/domain";
import { ChatPanel } from "@/components/ChatPanel";
import { Badge, Button, ErrorState, InlineError, Page, Select, Skeleton, TabsContent, TabsList, TabsRoot, Tooltip } from "@/components/ui";
import { useEventStream } from "@/hooks/useEventStream";
import { cn, formatDuration, relativeTime } from "@/lib/format";
import type { ReviewLive } from "@/lib/reviewProgress";
import { MERGE_SCORE_MEANING } from "@/lib/severity";
import { StreamDot } from "@/components/LiveJobs";
import { PrSizeBadge } from "@/components/PrSize";
import { usePullWorkspaceStore } from "@/stores/pullWorkspace";
import { SummaryTab } from "./SummaryTab";
import { PullFilesTab } from "./PullFilesTab";
import { AgentsTab } from "./AgentsTab";
import { TestsTab } from "./TestsTab";
import { RejectedTab } from "./RejectedTab";

const ACTIVE = new Set(["queued", "running"]);

export function splitFindings(r: Review | undefined): { active: FindingRecord[]; rejected: FindingRecord[] } {
  const all = r?.findings ?? [];
  const active = all.filter((f) => f.status !== "rejected");
  const rejected = [...(r?.rejected ?? []), ...all.filter((f) => f.status === "rejected")];
  const seen = new Set<string>();
  return { active, rejected: rejected.filter((f) => (seen.has(f.id) ? false : (seen.add(f.id), true))) };
}

export default function PullWorkspace() {
  const { id = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const pr = usePull(id);
  const repo = useRepo(pr.data?.repo_id ?? "");
  const reviews = usePullReviews(id);
  const diff = useDiff(id);
  const run = useRunReview(id);
  const post = usePostReview();
  const cancel = useCancelReview();
  const qc = useQueryClient();

  const sortedReviews = useMemo(() => [...(reviews.data ?? [])].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at)), [reviews.data]);
  const reviewId = params.get("review") ?? sortedReviews[0]?.id ?? null;
  const brief = sortedReviews.find((r) => r.id === reviewId);
  const isActive = !!brief && ACTIVE.has(brief.status);
  const review = useReview(reviewId, isActive);
  const r = review.data;
  const running = !!r && ACTIVE.has(r.status);
  const tab = params.get("tab") ?? "summary";
  // When a polled/streamed review reaches a terminal state, refresh the history list.
  const lastStatus = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (lastStatus.current && ACTIVE.has(lastStatus.current) && r && !ACTIVE.has(r.status)) {
      qc.invalidateQueries({ queryKey: qk.pullReviews(id) });
      qc.invalidateQueries({ queryKey: qk.pull(id) });
    }
    lastStatus.current = r?.status;
  }, [r, id, qc]);

  const setParam = useCallback(
    (k: string, v: string | null, replace = true) => {
      setParams((p) => {
        const n = new URLSearchParams(p);
        if (v === null) n.delete(k);
        else n.set(k, v);
        return n;
      }, { replace });
    },
    [setParams],
  );

  // ── live progress over SSE ──
  const live = usePullWorkspaceStore((s) => s.live);
  const resetLive = usePullWorkspaceStore((s) => s.resetLive);
  const applyProgress = usePullWorkspaceStore((s) => s.applyProgress);
  useEffect(() => resetLive(reviewId), [reviewId, resetLive]);

  // Deep link from a GitHub comment (/reviews/:id?finding=…, see ReviewRedirect): `fix=1`
  // asks the focused finding's thread to open its Fix menu once. The flag is consumed so
  // later j/k navigation does not reopen it.
  const setFixMenuFor = usePullWorkspaceStore((s) => s.setFixMenuFor);
  const fixParam = params.get("fix");
  const findingParam = params.get("finding");
  useEffect(() => {
    if (!fixParam) return;
    if (findingParam) setFixMenuFor(findingParam);
    setParam("fix", null);
  }, [fixParam, findingParam, setFixMenuFor, setParam]);
  useEffect(() => () => setFixMenuFor(null), [setFixMenuFor]);
  const refreshTimer = useRef<number | null>(null);
  const stream = useEventStream<ProgressEvent>(
    running && reviewId ? `/api/reviews/${encodeURIComponent(reviewId)}/stream` : null,
    ({ data }) => {
      if (!data || typeof data !== "object" || !("event" in data) || !reviewId) return;
      applyProgress(reviewId, data);
      if (["task_finished", "completed", "failed", "stage"].includes(data.event) && refreshTimer.current === null) {
        refreshTimer.current = window.setTimeout(() => {
          refreshTimer.current = null;
          qc.invalidateQueries({ queryKey: qk.review(reviewId!) });
          if (data.event === "completed" || data.event === "failed") {
            qc.invalidateQueries({ queryKey: qk.pullReviews(id) });
            qc.invalidateQueries({ queryKey: qk.testRuns(reviewId!) });
          }
        }, 500);
      }
    },
    { terminalTypes: ["completed", "failed"] },
  );

  const { active, rejected } = useMemo(() => splitFindings(r), [r]);
  const isGithub = (pr.data?.repo?.provider ?? repo.data?.provider) === "github";
  const providers = r?.providers ?? [];

  if (pr.error) return <Page><ErrorState error={pr.error} onRetry={() => pr.refetch()} /></Page>;
  const p = pr.data;

  return (
    <TabsRoot value={tab} onValueChange={(v) => setParam("tab", v)} className="flex h-full flex-col">
      <div className="border-b border-border bg-panel">
        <div className="flex items-start gap-4 px-6 pt-3.5 pb-2">
          <div className="min-w-0 flex-1">
            {p ? (
              <>
                <div className="flex items-center gap-2 text-xs text-fg-muted">
                  {p.repo && <Link to={`/repos/${p.repo_id}`} className="hover:underline">{p.repo.owner}/{p.repo.name}</Link>}
                  <StatusPill status={p.state} />
                  {p.draft && <Badge tone="neutral">Draft</Badge>}
                  {r?.size_report && <PrSizeBadge report={r.size_report} />}
                  {p.url && <a href={p.url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 hover:text-fg"><Github className="h-3.5 w-3.5" />View on GitHub<ExternalLink className="h-3 w-3" /></a>}
                </div>
                <h1 className="mt-1 truncate text-base font-semibold">
                  {p.title} <span className="font-normal text-fg-subtle">#{p.number}</span>
                </h1>
                <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-fg-muted">
                  <span className="inline-flex items-center gap-1"><GitBranch className="h-3.5 w-3.5" /><code className="font-mono text-fg">{p.head_ref}</code> → <code className="font-mono">{p.base_ref}</code></span>
                  <span>by <b className="font-medium text-fg">{p.author}</b></span>
                  <span className="inline-flex items-center gap-1"><GitCommitHorizontal className="h-3.5 w-3.5" />head <Sha sha={p.head_sha} /></span>
                  <span className="tabular-nums"><span className="text-accent">+{p.additions}</span> <span className="text-sev-critical">−{p.deletions}</span> · {p.changed_files} files</span>
                </div>
              </>
            ) : (
              <div className="space-y-2 py-1"><Skeleton className="h-3 w-40" /><Skeleton className="h-5 w-96" /><Skeleton className="h-3 w-72" /></div>
            )}
          </div>
          <div className="flex shrink-0 flex-col items-end gap-2">
            <div className="flex items-center gap-2">
              {r && r.merge_score !== null && (
                <div className="flex items-center gap-2 rounded border border-border px-2 py-1">
                  <MergeScoreBadge score={r.merge_score} />
                  <span className="hidden text-xs text-fg-muted 2xl:inline">{MERGE_SCORE_MEANING[Math.round(r.merge_score)]}</span>
                </div>
              )}
              {sortedReviews.length > 0 && (
                <Select aria-label="Review history" className="h-8 w-[230px] text-xs" value={reviewId ?? ""} onChange={(e) => setParam("review", e.target.value, false)}>
                  {sortedReviews.map((rv, i) => (
                    <option key={rv.id} value={rv.id}>
                      {i === 0 ? "Latest · " : `#${sortedReviews.length - i} · `}
                      {rv.status} · {rv.head_sha.slice(0, 7)} · {relativeTime(rv.created_at)}
                    </option>
                  ))}
                </Select>
              )}
              {running ? (
                <Button icon={<Square className="h-3.5 w-3.5" />} loading={cancel.isPending} onClick={() => reviewId && cancel.mutate(reviewId)}>Cancel</Button>
              ) : (
                <Button variant="primary" icon={<Play className="h-3.5 w-3.5" />} loading={run.isPending} disabled={!p} onClick={() => run.mutate(undefined, { onSuccess: (rv) => rv?.id && setParam("review", rv.id, false) })}>
                  {sortedReviews.length ? "Re-run review" : "Run review"}
                </Button>
              )}
              {isGithub && (
                <Tooltip content={!r ? "No review to post" : r.status !== "succeeded" ? "Only a finished review can be posted" : r.posted ? "Already posted — posting again updates the summary in place" : "Post summary, inline comments and check run to GitHub"}>
                  <span>
                    <Button icon={<Send className="h-3.5 w-3.5" />} disabled={!r || r.status !== "succeeded"} loading={post.isPending} onClick={() => r && post.mutate(r.id)}>
                      {r?.posted ? "Re-post" : "Post to GitHub"}
                    </Button>
                  </span>
                </Tooltip>
              )}
            </div>
            <div className="flex items-center gap-2 text-xs">
              <InlineError error={run.error ?? post.error ?? cancel.error} />
              {post.isSuccess && <span className="text-accent">Posting queued.</span>}
              {r && !running && (
                <span className="flex items-center gap-2 text-fg-muted">
                  <StatusPill status={r.status} />
                  {r.stats?.duration_ms ? <span>in {formatDuration(r.stats.duration_ms)}</span> : null}
                  {r.finished_at && <TimeAgo iso={r.finished_at} />}
                  {r.posted && <Badge tone="accent">Posted</Badge>}
                </span>
              )}
            </div>
          </div>
        </div>
        {r && <div className="px-6 pb-2"><MockBanner providers={providers} /></div>}
        {running && <LiveBanner live={live} streamStatus={stream.status} status={r!.status} />}
        {r?.status === "failed" && r.error && <div className="mx-6 mb-2 rounded border border-sev-critical/30 bg-sev-critical/5 px-3 py-1.5 text-xs"><b className="text-sev-critical">Review failed:</b> {r.error}</div>}
        <TabsList
          tabs={[
            { value: "summary", label: "Summary" },
            { value: "files", label: "Files", count: diff.data?.files.length ?? p?.changed_files },
            { value: "agents", label: "Agents", count: r?.tasks?.length },
            { value: "tests", label: "Tests" },
            { value: "rejected", label: "Rejected", count: rejected.length || null, hint: "Findings removed by validation" },
            { value: "ask", label: "Ask", hint: "Ask MANTIS about this pull request" },
          ]}
        />
      </div>

      <div className="min-h-0 flex-1 overflow-hidden">
        {reviews.error ? (
          <Page><ErrorState error={reviews.error} onRetry={() => reviews.refetch()} /></Page>
        ) : reviewId && review.error ? (
          <Page><ErrorState error={review.error} onRetry={() => review.refetch()} /></Page>
        ) : (
          <>
            <TabsContent value="summary" className="h-full overflow-y-auto">
              <SummaryTab review={r} loading={reviews.isLoading || (!!reviewId && review.isLoading)} findings={active} onOpenFinding={(fid) => setParams((q) => { const n = new URLSearchParams(q); n.set("tab", "files"); n.set("finding", fid); return n; })} onRun={() => run.mutate(undefined, { onSuccess: (rv) => rv?.id && setParam("review", rv.id, false) })} running={run.isPending} />
            </TabsContent>
            <TabsContent value="files" className="h-full">
              {p && <PullFilesTab pr={p} diff={diff} review={r} findings={active} focusedFinding={params.get("finding")} setFocusedFinding={(fid) => setParam("finding", fid)} onOpenTestRun={(tid) => setParams((q) => { const n = new URLSearchParams(q); n.set("tab", "tests"); n.set("run", tid); return n; })} />}
            </TabsContent>
            <TabsContent value="agents" className="h-full">
              <AgentsTab review={r} live={running} />
            </TabsContent>
            <TabsContent value="tests" className="h-full overflow-y-auto">
              <TestsTab review={r} findings={[...active, ...rejected]} focusRun={params.get("run")} />
            </TabsContent>
            <TabsContent value="rejected" className="h-full overflow-y-auto">
              <RejectedTab review={r} rejected={rejected} />
            </TabsContent>
            <TabsContent value="ask" className="h-full overflow-y-auto p-4">
              {p && <ChatPanel key={p.id} repoId={p.repo_id} repoName={p.repo ? `${p.repo.owner}/${p.repo.name}` : "this repository"} prId={p.id} />}
            </TabsContent>
          </>
        )}
      </div>
    </TabsRoot>
  );
}

function LiveBanner({ live, streamStatus, status }: { live: ReviewLive; streamStatus: string; status: string }) {
  const pct = live.progress?.total ? Math.round((live.progress.done / live.progress.total) * 100) : null;
  return (
    <div className="mx-6 mb-2 rounded border border-sev-low/30 bg-sev-low/5 px-3 py-2" role="status" aria-live="polite">
      <div className="flex items-center gap-3 text-xs">
        <StatusPill status={status} />
        <span className="font-medium">{live.stage ? live.stage.stage : status === "queued" ? "Waiting for a worker" : "Starting"}</span>
        {live.stage?.message && <span className="truncate text-fg-muted">{live.stage.message}</span>}
        <span className="ml-auto flex items-center gap-3">
          {pct !== null && <span className="tabular-nums text-fg-muted">{live.progress!.done}/{live.progress!.total} tasks</span>}
          <StreamDot status={streamStatus} />
        </span>
      </div>
      {pct !== null && <div className="mt-1.5 h-1 overflow-hidden rounded bg-muted"><div className="h-full bg-sev-low transition-[width]" style={{ width: `${pct}%` }} /></div>}
      <div className="mt-1.5 flex flex-wrap gap-1.5">
        {AGENT_KINDS.map((a: AgentKind) => {
          const s = live.agents[a];
          if (!s) return <span key={a} className="inline-flex h-5 items-center rounded border border-border px-1.5 text-2xs capitalize text-fg-subtle">{a}</span>;
          return (
            <span key={a} className={cn("inline-flex h-5 items-center gap-1 rounded border px-1.5 text-2xs capitalize", s.running ? "border-sev-low/40 text-sev-low" : s.failed ? "border-sev-critical/40 text-sev-critical" : "border-accent/40 text-accent")}>
              {a}
              <span className="tabular-nums text-fg-muted">{s.done + s.failed}{s.running ? `+${s.running}` : ""}</span>
              {s.findings > 0 && <span className="tabular-nums">· {s.findings}</span>}
            </span>
          );
        })}
      </div>
    </div>
  );
}

