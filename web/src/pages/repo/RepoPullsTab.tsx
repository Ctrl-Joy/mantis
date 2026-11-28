import { GitBranch, GitPullRequest } from "lucide-react";
import { Link } from "react-router-dom";
import { usePulls } from "@/api/hooks";
import type { Repository } from "@/api/types";
import { MergeScoreBadge, SeverityCounts, StatusPill, TimeAgo } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Panel, SkeletonRows } from "@/components/ui";

export function RepoPullsTab({ repo, onLocalReview }: { repo: Repository; onLocalReview: () => void }) {
  const pulls = usePulls({ repo: repo.id });
  return (
    <Page>
      <Panel title="Pull requests" actions={<Button size="sm" icon={<GitBranch className="h-3.5 w-3.5" />} onClick={onLocalReview}>Review local branches</Button>}>
        {pulls.isLoading ? <SkeletonRows rows={5} cols={5} /> : pulls.error ? <div className="p-3"><ErrorState error={pulls.error} compact /></div> : pulls.data!.length === 0 ? (
          <EmptyState icon={<GitPullRequest className="h-6 w-6" />} title="No pull requests for this repository" description={repo.provider === "github" ? "New pull requests are picked up from webhooks. You can also review two local branches." : "Compare two branches to create a local review."} action={<Button variant="primary" onClick={onLocalReview}>Review local branches</Button>} />
        ) : (
          <table className="table-base">
            <thead><tr><th>Title</th><th className="w-16">#</th><th className="w-28">Author</th><th className="w-20">Score</th><th className="w-40">Findings</th><th className="w-28">Review</th><th className="w-24 text-right">Updated</th></tr></thead>
            <tbody>
              {pulls.data!.map((p) => (
                <tr key={p.id}>
                  <td className="max-w-0"><Link to={`/pulls/${p.id}`} className="block truncate font-medium hover:underline">{p.title}</Link><div className="truncate font-mono text-2xs text-fg-subtle">{p.head_ref} → {p.base_ref}</div></td>
                  <td className="font-mono text-xs text-fg-muted">#{p.number}</td>
                  <td className="text-xs">{p.author}</td>
                  <td>{p.latest_review ? <MergeScoreBadge score={p.latest_review.merge_score} size="sm" /> : "—"}</td>
                  <td>{p.latest_review ? <SeverityCounts counts={p.latest_review.finding_counts} /> : "—"}</td>
                  <td>{p.latest_review ? <StatusPill status={p.latest_review.status} /> : <span className="text-xs text-fg-subtle">not reviewed</span>}</td>
                  <td className="text-right text-xs"><TimeAgo iso={p.updated_at} /></td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </Page>
  );
}
