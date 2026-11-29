import { GitBranch, GitPullRequest, Play } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { useGithubPulls, usePulls, useReviewPullNumber } from "@/api/hooks";
import type { Repository } from "@/api/types";
import { MergeScoreBadge, SeverityCounts, StatusPill, TimeAgo } from "@/components/domain";
import { Button, EmptyState, ErrorState, InlineError, Input, Page, Panel, SkeletonRows } from "@/components/ui";

export function RepoPullsTab({ repo, onLocalReview }: { repo: Repository; onLocalReview: () => void }) {
  const pulls = usePulls({ repo: repo.id });
  const readOnly = repo.provider === "github" && !repo.integration_id;
  return (
    <Page>
      {readOnly && <ReadOnlyGithubPulls repo={repo} />}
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

/** Read-only GitHub repositories get no webhooks: list open pull requests from
 * GitHub and start reviews from here. Results stay in the dashboard. */
function ReadOnlyGithubPulls({ repo }: { repo: Repository }) {
  const open = useGithubPulls(repo.id);
  const review = useReviewPullNumber(repo.id);
  const [num, setNum] = useState("");
  const [started, setStarted] = useState<number[]>([]);
  const run = (n: number) => review.mutate(n, { onSuccess: () => setStarted((s) => [...s, n]) });
  const n = Number(num.replace(/^.*\/pull\//, "").replace(/^#/, ""));
  return (
    <Panel title="Review a pull request" className="mb-4">
      <div className="space-y-3 p-3">
        <p className="text-xs text-fg-muted">
          This repository is <b>read-only</b> in MANTIS: the GitHub App is not installed on it, so new pull requests are not reviewed automatically and nothing is posted on GitHub.
          Pick a pull request to review; the result appears below and on its page here.
        </p>
        <form
          className="flex items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (Number.isInteger(n) && n > 0) run(n);
          }}
        >
          <Input aria-label="Pull request number or link" className="max-w-xs font-mono text-xs" placeholder="PR number or link, e.g. 42" value={num} onChange={(e) => setNum(e.target.value)} />
          <Button type="submit" size="sm" variant="primary" icon={<Play className="h-3.5 w-3.5" />} disabled={!(Number.isInteger(n) && n > 0)} loading={review.isPending}>Review</Button>
          <InlineError error={review.error} />
        </form>
        {open.isLoading ? (
          <SkeletonRows rows={3} cols={3} />
        ) : open.error ? (
          <ErrorState error={open.error} compact />
        ) : open.data!.pulls.length === 0 ? (
          <p className="text-xs text-fg-subtle">No open pull requests on GitHub.</p>
        ) : (
          <table className="table-base">
            <thead><tr><th className="w-16">#</th><th>Open on GitHub</th><th className="w-32">Author</th><th className="w-28 text-right" /></tr></thead>
            <tbody>
              {open.data!.pulls.map((p) => (
                <tr key={p.number}>
                  <td className="font-mono text-xs text-fg-muted">#{p.number}</td>
                  <td className="max-w-0"><a className="block truncate hover:underline" href={p.url ?? undefined} target="_blank" rel="noreferrer">{p.title}</a></td>
                  <td className="text-xs">{p.author}</td>
                  <td className="text-right">
                    {started.includes(p.number) ? <span className="text-xs text-fg-muted">Queued</span> : <Button size="sm" onClick={() => run(p.number)} loading={review.isPending && review.variables === p.number}>Review</Button>}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </Panel>
  );
}
