import { FolderGit2, GitPullRequest } from "lucide-react";
import { Link } from "react-router-dom";
import { useAnalyticsOverview, usePulls, useRepos } from "@/api/hooks";
import { SEVERITIES } from "@/api/types";
import { LiveJobs } from "@/components/LiveJobs";
import { MergeScoreBadge, SeverityCounts, StatusPill, TimeAgo } from "@/components/domain";
import { ButtonLink, EmptyState, ErrorState, Page, PageHeader, Panel, Skeleton, SkeletonRows, Stat, StatStrip } from "@/components/ui";
import { cn, formatNumber, formatPercent } from "@/lib/format";
import { SEVERITY_CLASS, SEVERITY_LABEL } from "@/lib/severity";

export function OverviewPage() {
  const overview = useAnalyticsOverview({ days: 30 });
  const pulls = usePulls({});
  const repos = useRepos();

  const reviewed = (pulls.data ?? [])
    .filter((p) => p.latest_review)
    .sort((a, b) => Date.parse(b.latest_review!.created_at) - Date.parse(a.latest_review!.created_at))
    .slice(0, 10);

  const noRepos = repos.isSuccess && repos.data.length === 0;
  const o = overview.data;

  return (
    <>
      <PageHeader title="Overview" subtitle="Last 30 days across all repositories" />
      <Page>
        {noRepos && (
          <div className="rounded-md border border-accent/30 bg-accent/5 px-4 py-3 flex items-center gap-3">
            <FolderGit2 className="h-5 w-5 text-accent" />
            <div className="flex-1">
              <div className="text-sm font-medium">Connect your first repository</div>
              <div className="text-xs text-fg-muted">MANTIS indexes the code graph before it can review. Use a local path or a GitHub App installation.</div>
            </div>
            <ButtonLink to="/repos?connect=1" variant="primary">Connect repository</ButtonLink>
          </div>
        )}

        {overview.error ? (
          <ErrorState error={overview.error} title="Could not load review statistics" onRetry={() => overview.refetch()} />
        ) : (
          <StatStrip className="grid-cols-2 lg:grid-cols-4 xl:grid-cols-[1fr_1fr_2.2fr_1fr_1fr]">
            {overview.isLoading || !o ? (
              Array.from({ length: 5 }).map((_, i) => (
                <div key={i} className="px-4 py-3 space-y-2">
                  <Skeleton className="h-3 w-20" />
                  <Skeleton className="h-5 w-12" />
                </div>
              ))
            ) : (
              <>
                <Stat label="Reviews" value={formatNumber(o.reviews)} sub={`${formatNumber(o.prs_reviewed)} pull requests`} />
                <Stat label="Findings" value={formatNumber(o.findings_total)} sub="posted after validation" />
                <div className="px-4 py-3 min-w-0">
                  <div className="text-xs text-fg-muted">Findings by severity</div>
                  <div className="mt-1.5 flex h-2 overflow-hidden rounded bg-muted">
                    {SEVERITIES.map((s) => {
                      const n = o.findings_by_severity[s] ?? 0;
                      return n > 0 ? <div key={s} className={SEVERITY_CLASS[s].dot} style={{ width: `${(n / Math.max(1, o.findings_total)) * 100}%` }} title={`${SEVERITY_LABEL[s]}: ${n}`} /> : null;
                    })}
                  </div>
                  <div className="mt-1.5 flex flex-wrap gap-x-3 gap-y-0.5">
                    {SEVERITIES.map((s) => (
                      <span key={s} className={cn("text-2xs tabular-nums", (o.findings_by_severity[s] ?? 0) ? SEVERITY_CLASS[s].text : "text-fg-subtle")}>
                        {SEVERITY_LABEL[s]} {o.findings_by_severity[s] ?? 0}
                      </span>
                    ))}
                  </div>
                </div>
                <Stat label="Addressed rate" value={formatPercent(o.addressed_rate)} sub="flagged code changed before merge" />
                <Stat label="Runtime-reproduced" value={formatNumber(o.runtime_reproduced)} sub="confirmed in sandbox" tone={o.runtime_reproduced ? "text-accent" : undefined} />
              </>
            )}
          </StatStrip>
        )}

        <div className="grid grid-cols-1 xl:grid-cols-[1fr_380px] gap-5 items-start">
          <Panel title="Recent reviews" actions={<ButtonLink to="/pulls" size="sm" variant="ghost">All pull requests</ButtonLink>}>
            {pulls.isLoading ? (
              <SkeletonRows rows={6} cols={4} />
            ) : pulls.error ? (
              <div className="p-3"><ErrorState error={pulls.error} compact onRetry={() => pulls.refetch()} /></div>
            ) : reviewed.length === 0 ? (
              <EmptyState
                icon={<GitPullRequest className="h-5 w-5" />}
                title="No reviews yet"
                description="Open a pull request on a connected GitHub repository, or review two local branches from a repository workspace."
                action={<ButtonLink to="/repos">Go to repositories</ButtonLink>}
              />
            ) : (
              <table className="table-base">
                <thead>
                  <tr>
                    <th>Pull request</th>
                    <th className="w-24">Status</th>
                    <th className="w-20">Score</th>
                    <th className="w-40">Findings</th>
                    <th className="w-24 text-right">When</th>
                  </tr>
                </thead>
                <tbody>
                  {reviewed.map((p) => (
                    <tr key={p.id}>
                      <td className="max-w-0">
                        <Link to={`/pulls/${p.id}`} className="block truncate hover:underline">
                          {p.title}
                        </Link>
                        <div className="truncate text-2xs text-fg-subtle font-mono">
                          {p.repo ? `${p.repo.owner}/${p.repo.name}` : ""} #{p.number}
                        </div>
                      </td>
                      <td><StatusPill status={p.latest_review!.status} /></td>
                      <td><MergeScoreBadge score={p.latest_review!.merge_score} size="sm" /></td>
                      <td><SeverityCounts counts={p.latest_review!.finding_counts} /></td>
                      <td className="text-right text-xs"><TimeAgo iso={p.latest_review!.created_at} /></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </Panel>
          <LiveJobs />
        </div>
      </Page>
    </>
  );
}
