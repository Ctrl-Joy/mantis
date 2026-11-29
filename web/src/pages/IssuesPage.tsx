import { Bug, Search } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { useFindings, useRepos, type FindingFilters } from "@/api/hooks";
import { FINDING_CATEGORIES, SEVERITIES } from "@/api/types";
import { PathLine, ProviderChip, SeverityBadge, SourceChip, StatusPill, TimeAgo } from "@/components/domain";
import { EmptyState, ErrorState, Input, Page, PageHeader, Panel, Select, SkeletonRows } from "@/components/ui";
import { categoryLabel, sortFindings, SEVERITY_LABEL, SOURCE_LABEL } from "@/lib/severity";
import { FixMenu } from "@/components/FixMenu";

const KEYS = ["repo", "severity", "category", "source", "status", "q"] as const;

export function IssuesPage() {
  const [params, setParams] = useSearchParams();
  const filters: FindingFilters = {};
  for (const k of KEYS) {
    const v = params.get(k);
    if (v) filters[k] = v;
  }
  if (!params.has("status")) filters.status = "open";
  const [text, setText] = useState(filters.q ?? "");
  const repos = useRepos();
  const findings = useFindings(filters);

  const set = (k: string, v: string) => {
    const p = new URLSearchParams(params);
    if (v) p.set(k, v);
    else if (k === "status") p.set("status", "");
    else p.delete(k);
    setParams(p, { replace: true });
  };

  useEffect(() => {
    const t = setTimeout(() => {
      if ((filters.q ?? "") !== text) set("q", text);
    }, 300);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [text]);

  const rows = sortFindings(findings.data ?? []);

  return (
    <>
      <PageHeader title="Issues" subtitle="Every validated finding across repositories" />
      <Page>
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative w-64">
            <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-fg-subtle" />
            <Input aria-label="Search findings" className="pl-7" placeholder="Search title, body, path…" value={text} onChange={(e) => setText(e.target.value)} />
          </div>
          <Select aria-label="Repository" className="w-52" value={filters.repo ?? ""} onChange={(e) => set("repo", e.target.value)}>
            <option value="">All repositories</option>
            {repos.data?.map((r) => <option key={r.id} value={r.id}>{r.owner}/{r.name}</option>)}
          </Select>
          <Select aria-label="Severity" className="w-32" value={filters.severity ?? ""} onChange={(e) => set("severity", e.target.value)}>
            <option value="">Any severity</option>
            {SEVERITIES.map((s) => <option key={s} value={s}>{SEVERITY_LABEL[s]}</option>)}
          </Select>
          <Select aria-label="Category" className="w-44" value={filters.category ?? ""} onChange={(e) => set("category", e.target.value)}>
            <option value="">Any category</option>
            {FINDING_CATEGORIES.map((c) => <option key={c} value={c}>{categoryLabel(c)}</option>)}
          </Select>
          <Select aria-label="Source" className="w-44" value={filters.source ?? ""} onChange={(e) => set("source", e.target.value)}>
            <option value="">Any source</option>
            {(["static", "llm", "runtime_reproduced"] as const).map((s) => <option key={s} value={s}>{SOURCE_LABEL[s]}</option>)}
          </Select>
          <Select aria-label="Status" className="w-32" value={filters.status ?? ""} onChange={(e) => set("status", e.target.value)}>
            <option value="">Any status</option>
            <option value="open">Open</option>
            <option value="resolved">Resolved</option>
            <option value="dismissed">Dismissed</option>
          </Select>
          {findings.data && <span className="ml-auto text-xs text-fg-muted">{findings.data.length} finding(s)</span>}
        </div>
        <Panel>
          {findings.isLoading ? (
            <SkeletonRows rows={8} cols={5} />
          ) : findings.error ? (
            <div className="p-3"><ErrorState error={findings.error} onRetry={() => findings.refetch()} /></div>
          ) : rows.length === 0 ? (
            <EmptyState icon={<Bug className="h-6 w-6" />} title="No findings match" description="Findings appear here after reviews run. Try widening the filters." />
          ) : (
            <table className="table-base">
              <thead>
                <tr>
                  <th className="w-24">Severity</th>
                  <th>Finding</th>
                  <th className="w-36">Category</th>
                  <th className="w-44">Source</th>
                  <th className="w-24">Status</th>
                  <th className="w-20 text-right">When</th>
                  <th className="w-16"><span className="sr-only">Fix</span></th>
                </tr>
              </thead>
              <tbody>
                {rows.map((f) => {
                  const prId = f.pr_id ?? f.pr?.id;
                  const to = prId ? `/pulls/${prId}?tab=files&finding=${f.id}${f.review_id ? `&review=${f.review_id}` : ""}` : null;
                  return (
                    <tr key={f.id}>
                      <td><SeverityBadge severity={f.severity} /></td>
                      <td className="max-w-0 py-1.5">
                        {to ? <Link to={to} className="block truncate font-medium hover:underline">{f.title}</Link> : <span className="block truncate font-medium">{f.title}</span>}
                        <div className="flex items-center gap-2 truncate">
                          {f.repo && <span className="text-2xs text-fg-subtle">{f.repo.owner}/{f.repo.name}{f.pr ? ` #${f.pr.number}` : ""}</span>}
                          <PathLine path={f.location.path} start={f.location.lines.start} end={f.location.lines.end} />
                        </div>
                      </td>
                      <td className="text-xs text-fg-muted">{categoryLabel(f.category)}</td>
                      <td>
                        <div className="flex flex-wrap gap-1">
                          <SourceChip source={f.source} />
                          {f.provider && f.provider.startsWith("mock") && <ProviderChip provider={f.provider} />}
                        </div>
                      </td>
                      <td><StatusPill status={f.status} /></td>
                      <td className="text-right text-xs"><TimeAgo iso={f.created_at} /></td>
                      <td className="text-right">{f.status !== "rejected" && <FixMenu findingId={f.id} compact />}</td>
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
