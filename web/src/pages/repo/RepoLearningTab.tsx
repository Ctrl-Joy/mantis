import { Brain, ShieldCheck, ThumbsDown, ThumbsUp, VolumeX } from "lucide-react";
import { Link } from "react-router-dom";
import type { FeedbackExample, LearningStat, RepositoryDetail } from "@/api/types";
import { PathLine } from "@/components/domain";
import { InlineCodeText } from "@/components/PrSize";
import { Badge, EmptyState, Page, Panel, Stat, StatStrip, Tooltip } from "@/components/ui";
import { formatNumber, formatPercent } from "@/lib/format";
import { addressedRate, categoryState, suppressionReason, SUPPRESSION_RULE } from "@/lib/learning";
import { categoryLabel } from "@/lib/severity";

function ExampleTable({ rows, empty, kind }: { rows: FeedbackExample[]; empty: string; kind: "rejected" | "endorsed" }) {
  if (!rows.length) return <EmptyState className="py-6" title={empty} />;
  return (
    <table className="table-base">
      <thead>
        <tr>
          <th>Comment</th>
          <th className="w-36">Category</th>
          <th className="w-[34%]">{kind === "rejected" ? "Reason given" : "Why it helped"}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((r, i) => (
          <tr key={`${r.path}-${r.title}-${i}`}>
            <td className="max-w-0 py-1.5">
              <div className="truncate font-medium" title={r.title}><InlineCodeText text={r.title} /></div>
              <PathLine path={r.path} />
            </td>
            <td className="text-xs text-fg-muted">{categoryLabel(r.category)}</td>
            <td className="text-xs">{r.reason ? <span className="text-fg">“{r.reason}”</span> : <span className="text-fg-subtle">no reason given</span>}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** Greptile-style transparency: what 👍/👎 and addressed/ignored comments taught MANTIS for this repository. */
export function RepoLearningTab({ repo }: { repo: RepositoryDetail }) {
  const stats: LearningStat[] = [...(repo.learning ?? [])].sort((a, b) => b.made - a.made);
  const suppressed = new Set<string>(repo.suppressed_categories ?? []);
  const tuning = repo.feedback_tuning ?? { rejected: [], endorsed: [] };
  const byCategory = new Map(stats.map((s) => [s.category, s]));
  const total = stats.reduce((a, s) => ({ made: a.made + s.made, addressed: a.addressed + s.addressed, up: a.up + s.upvotes, down: a.down + s.downvotes }), { made: 0, addressed: 0, up: 0, down: 0 });

  return (
    <Page className="max-w-[1200px]">
      <div className="flex items-start gap-3">
        <Brain className="mt-0.5 h-5 w-5 shrink-0 text-accent" />
        <div>
          <h2 className="text-base font-semibold">What MANTIS learned</h2>
          <p className="mt-0.5 max-w-3xl text-sm text-fg-muted">
            Reviews of this repository are tuned by your team's 👍/👎 on comments (in MANTIS or as GitHub reactions), dismissals, and whether comments get addressed by a later push.
            👍 means “more like this”, 👎 means “stop making these”. Reply to a 👎 with the reason; agents are told about it. Team rules from <code className="font-mono">@mantis remember …</code> are on the <Link to={`/rules?repo=${repo.id}`} className="text-accent hover:underline">Rules</Link> page.
          </p>
        </div>
      </div>

      <StatStrip className="grid-cols-2 lg:grid-cols-5">
        <Stat label="Comments made" value={formatNumber(total.made)} />
        <Stat label="Addressed" value={formatPercent(total.made ? total.addressed / total.made : null)} sub={`${formatNumber(total.addressed)} fixed by a later push`} />
        <Stat label="👍 Upvotes" value={formatNumber(total.up)} />
        <Stat label="👎 Downvotes" value={formatNumber(total.down)} />
        <Stat label="Suppressed categories" value={formatNumber(suppressed.size)} tone={suppressed.size ? "text-sev-medium" : undefined} />
      </StatStrip>

      <Panel title={<span className="inline-flex items-center gap-2"><VolumeX className="h-4 w-4" />Suppressed categories</span>}>
        {suppressed.size === 0 ? (
          <EmptyState className="py-6" title="Nothing is suppressed" description="Every category is still reviewed for this repository." />
        ) : (
          <ul className="divide-y divide-border">
            {[...suppressed].map((c) => {
              const s = byCategory.get(c);
              return (
                <li key={c} className="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2.5">
                  <Badge tone="medium">{categoryLabel(c)}</Badge>
                  <span className="text-sm text-fg-muted">{(s && suppressionReason(s)) ?? "ignored 3+ times or net downvoted"}</span>
                </li>
              );
            })}
          </ul>
        )}
        <div className="flex items-start gap-2 border-t border-border bg-subtle px-4 py-2 text-xs text-fg-muted">
          <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0 text-accent" />
          <span>{SUPPRESSION_RULE}</span>
        </div>
      </Panel>

      <div className="grid grid-cols-1 xl:grid-cols-2 gap-4 items-start">
        <Panel title={<span className="inline-flex items-center gap-2"><ThumbsDown className="h-4 w-4" />Comments your team rejected <Badge tone="neutral">{tuning.rejected.length}</Badge></span>} actions={<span className="text-xs text-fg-muted">Similar comments are no longer made</span>}>
          <ExampleTable kind="rejected" rows={tuning.rejected} empty="No comments rejected yet" />
        </Panel>
        <Panel title={<span className="inline-flex items-center gap-2"><ThumbsUp className="h-4 w-4" />Comments your team endorsed <Badge tone="neutral">{tuning.endorsed.length}</Badge></span>} actions={<span className="text-xs text-fg-muted">Similar comments get a lower confidence bar</span>}>
          <ExampleTable kind="endorsed" rows={tuning.endorsed} empty="No comments endorsed yet" />
        </Panel>
      </div>

      <Panel title="Per-category stats">
        {stats.length === 0 ? (
          <EmptyState className="py-6" title="No feedback yet" description="Counters start with the first review of this repository." />
        ) : (
          <table className="table-base">
            <thead>
              <tr>
                <th>Category</th>
                <th className="w-24 text-right">Made</th>
                <th className="w-32 text-right">Addressed</th>
                <th className="w-20 text-right">👍</th>
                <th className="w-20 text-right">👎</th>
                <th className="w-48">Next review</th>
              </tr>
            </thead>
            <tbody>
              {stats.map((s) => {
                const state = categoryState(s.category, suppressed);
                return (
                  <tr key={s.category}>
                    <td className="text-sm">{categoryLabel(s.category)}</td>
                    <td className="text-right text-xs tabular-nums">{formatNumber(s.made)}</td>
                    <td className="text-right text-xs tabular-nums">{formatNumber(s.addressed)} <span className="text-fg-subtle">({formatPercent(addressedRate(s))})</span></td>
                    <td className="text-right text-xs tabular-nums">{formatNumber(s.upvotes)}</td>
                    <td className="text-right text-xs tabular-nums">{formatNumber(s.downvotes)}</td>
                    <td>
                      {state === "suppressed" ? (
                        <Badge tone="medium">suppressed</Badge>
                      ) : state === "always" ? (
                        <Tooltip content="Logic and security categories are never suppressed by feedback"><span tabIndex={0}><Badge tone="accent">always reviewed</Badge></span></Tooltip>
                      ) : (
                        <Badge tone="outline">reviewed</Badge>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </Panel>
    </Page>
  );
}
