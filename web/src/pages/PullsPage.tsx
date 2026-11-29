import { GitPullRequest, GitPullRequestDraft } from "lucide-react";
import { Link, useSearchParams } from "react-router-dom";
import { usePulls, useRepos } from "@/api/hooks";
import { MergeScoreBadge, SeverityCounts, StatusPill, TimeAgo } from "@/components/domain";
import { Badge, ButtonLink, EmptyState, ErrorState, Page, PageHeader, Panel, Select, SkeletonRows } from "@/components/ui";
import { isMockProvider } from "@/lib/severity";
import { PrSizeBadge } from "@/components/PrSize";
import { estimateFromCounts } from "@/lib/prSize";

export function PullsPage() {
  const [params, setParams] = useSearchParams();
  const repo = params.get("repo") ?? "";
  const state = params.get("state") ?? "open";
  const repos = useRepos();
  const pulls = usePulls({ repo: repo || undefined, state: state === "all" ? undefined : state });

  const set = (k: string, v: string) => {
    const p = new URLSearchParams(params);
    if (v) p.set(k, v);
    else p.delete(k);
    setParams(p, { replace: true });
  };

  return (
    <>
      <PageHeader title="Pull Requests" subtitle="Reviews run automatically on GitHub pull requests, or on demand for local branches" />
      <Page>
        <div className="flex flex-wrap items-center gap-2">
          <Select aria-label="Repository" className="w-60" value={repo} onChange={(e) => set("repo", e.target.value)}>
            <option value="">All repositories</option>
            {repos.data?.map((r) => (
              <option key={r.id} value={r.id}>
                {r.owner}/{r.name}
              </option>
            ))}
          </Select>
          <Select aria-label="State" className="w-32" value={state} onChange={(e) => set("state", e.target.value)}>
            <option value="open">Open</option>
            <option value="merged">Merged</option>
            <option value="closed">Closed</option>
            <option value="all">All states</option>
          </Select>
          {pulls.data && <span className="ml-auto text-xs text-fg-muted">{pulls.data.length} pull request(s)</span>}
        </div>
        <Panel>
          {pulls.isLoading ? (
            <SkeletonRows rows={8} cols={6} />
          ) : pulls.error ? (
            <div className="p-3"><ErrorState error={pulls.error} onRetry={() => pulls.refetch()} /></div>
          ) : pulls.data!.length === 0 ? (
            <EmptyState
              icon={<GitPullRequest className="h-6 w-6" />}
              title="No pull requests"
              description={repo || state !== "open" ? "No pull requests match these filters." : "Pull requests from connected GitHub repositories appear here. For a local repository, open its workspace and use “Review local branches”."}
              action={<ButtonLink to="/repos">Repositories</ButtonLink>}
            />
          ) : (
            <table className="table-base">
              <thead>
                <tr>
                  <th>Title</th>
                  <th className="w-16">#</th>
                  <th className="w-32">Author</th>
                  <th className="w-40">Size</th>
                  <th className="w-20">Score</th>
                  <th className="w-44">Findings</th>
                  <th className="w-32">Last review</th>
                  <th className="w-24 text-right">Updated</th>
                </tr>
              </thead>
              <tbody>
                {pulls.data!.map((p) => {
                  const r = p.latest_review;
                  return (
                    <tr key={p.id}>
                      <td className="max-w-0">
                        <div className="flex items-center gap-2">
                          {p.draft ? <GitPullRequestDraft className="h-4 w-4 shrink-0 text-fg-subtle" /> : <GitPullRequest className={p.state === "open" ? "h-4 w-4 shrink-0 text-accent" : "h-4 w-4 shrink-0 text-fg-subtle"} />}
                          <Link to={`/pulls/${p.id}`} className="truncate font-medium hover:underline">{p.title}</Link>
                          {r && r.providers.length > 0 && r.providers.every(isMockProvider) && <Badge tone="medium">mock</Badge>}
                        </div>
                        <div className="truncate pl-6 text-2xs text-fg-subtle">
                          {p.repo ? `${p.repo.owner}/${p.repo.name} · ` : ""}
                          <span className="font-mono">{p.head_ref} → {p.base_ref}</span>
                        </div>
                      </td>
                      <td className="font-mono text-xs text-fg-muted">#{p.number}</td>
                      <td className="truncate text-xs">{p.author}</td>
                      <td>{r?.size_report ? <PrSizeBadge report={r.size_report} /> : <PrSizeBadge report={estimateFromCounts(p.additions, p.deletions, p.changed_files)} estimated />}</td>
                      <td>{r ? <MergeScoreBadge score={r.merge_score} size="sm" /> : <span className="text-xs text-fg-subtle">—</span>}</td>
                      <td>{r ? <SeverityCounts counts={r.finding_counts} /> : <span className="text-xs text-fg-subtle">—</span>}</td>
                      <td>{r ? <StatusPill status={r.status} /> : <span className="text-xs text-fg-subtle">not reviewed</span>}</td>
                      <td className="text-right text-xs"><TimeAgo iso={p.updated_at} /></td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </Panel>
      </Page>
    </>
  );
}
