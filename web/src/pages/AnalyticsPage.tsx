import { useState, type ReactNode } from "react";
import { Bar, BarChart, CartesianGrid, Legend, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { useAnalyticsOverview, useRepos, useTimeseries, type AnalyticsFilters } from "@/api/hooks";
import { SEVERITIES, type FindingCategory, type Timeseries } from "@/api/types";
import { ErrorState, EmptyState, Page, PageHeader, Panel, Segmented, Select, Skeleton, SkeletonRows, Stat, StatStrip } from "@/components/ui";
import { useTheme } from "@/hooks/useTheme";
import { formatNumber, formatPercent } from "@/lib/format";
import { categoryLabel, SEVERITY_LABEL } from "@/lib/severity";

/** Chart severity palette, validated for CVD separation (adjacent pairs) per theme.
 *  Info is intentionally neutral gray (semantic, not categorical). */
const SEV_CHART = {
  light: { critical: "#a51d1d", high: "#f2711c", medium: "#e8b10c", low: "#2f6fe0", info: "#8a94a3" },
  dark: { critical: "#e5484d", high: "#f59e5b", medium: "#f5d04a", low: "#5b8def", info: "#7d8590" },
};
const ACCENT = { light: "#16a34a", dark: "#22c55e" };
const NEG = { light: "#9ca3af", dark: "#6b7280" };

function useChartTheme() {
  const { resolved } = useTheme();
  const dark = resolved === "dark";
  return {
    sev: SEV_CHART[resolved],
    accent: ACCENT[resolved],
    neg: NEG[resolved],
    grid: dark ? "#2a2e34" : "#eceef1",
    axis: dark ? "#8b949e" : "#6b7280",
    surface: dark ? "#141619" : "#ffffff",
    tooltip: {
      contentStyle: { background: dark ? "#181a1e" : "#fff", border: `1px solid ${dark ? "#2a2e34" : "#e4e7eb"}`, borderRadius: 4, fontSize: 12, padding: "6px 8px" },
      labelStyle: { color: dark ? "#e6e8eb" : "#181b1f", fontWeight: 600, marginBottom: 2 },
      itemStyle: { color: dark ? "#c9ced6" : "#373c43", padding: 0 },
      cursor: { fill: dark ? "rgba(255,255,255,0.04)" : "rgba(0,0,0,0.04)", stroke: dark ? "#3a3f47" : "#d0d5db" },
    },
  };
}

const shortDate = (d: string) => {
  const t = Date.parse(d);
  return Number.isNaN(t) ? d : new Date(t).toLocaleDateString("en-US", { month: "short", day: "numeric" });
};

function ChartPanel({ title, q, children, height = 220, table }: { title: string; q: { isLoading: boolean; error: unknown; data?: Timeseries; refetch: () => void }; children: (d: Timeseries) => ReactNode; height?: number; table?: boolean }) {
  const [view, setView] = useState<"chart" | "table">("chart");
  return (
    <Panel title={title} actions={table !== false && q.data ? <Segmented label={`${title} view`} value={view} onChange={setView} options={[{ value: "chart", label: "Chart" }, { value: "table", label: "Table" }]} /> : null}>
      <div className="p-3">
        {q.isLoading ? (
          <Skeleton className="w-full" />
        ) : q.error ? (
          <ErrorState error={q.error} compact onRetry={q.refetch} />
        ) : !q.data || q.data.points.length === 0 ? (
          <EmptyState title="No data for this period" className="py-8" />
        ) : view === "table" ? (
          <div className="max-h-[240px] overflow-auto">
            <table className="table-base">
              <thead><tr><th>Date</th>{q.data.series.map((s) => <th key={s} className="text-right">{s}</th>)}</tr></thead>
              <tbody>{q.data.points.map((p) => <tr key={p.date}><td className="text-xs">{p.date}</td>{q.data!.series.map((s) => <td key={s} className="text-right text-xs tabular-nums">{p[s] ?? "—"}</td>)}</tr>)}</tbody>
            </table>
          </div>
        ) : (
          <div style={{ height }}>
            <ResponsiveContainer width="100%" height="100%">{children(q.data) as React.ReactElement}</ResponsiveContainer>
          </div>
        )}
      </div>
    </Panel>
  );
}

export default function AnalyticsPage() {
  const [f, setF] = useState<AnalyticsFilters>({ days: 30 });
  const repos = useRepos();
  const ov = useAnalyticsOverview(f);
  const reviews = useTimeseries("reviews", f);
  const findings = useTimeseries("findings", f);
  const addressed = useTimeseries("addressed_rate", f);
  const feedback = useTimeseries("feedback", f);
  const t = useChartTheme();
  const o = ov.data;

  const axisProps = { stroke: t.axis, fontSize: 11, tickLine: false, axisLine: { stroke: t.grid } };
  const cats = o
    ? (Object.entries(o.findings_by_category) as Array<[FindingCategory, number]>).filter(([, n]) => n > 0).sort((a, b) => b[1] - a[1]).map(([c, n]) => ({ category: categoryLabel(c), count: n }))
    : [];
  const fbTotal = o ? o.upvotes + o.downvotes : 0;

  return (
    <>
      <PageHeader
        title="Analytics"
        subtitle="Review volume, what was caught, and whether teams acted on it"
        actions={
          <>
            <Select aria-label="Repository" className="w-56" value={f.repo ?? ""} onChange={(e) => setF({ ...f, repo: e.target.value || undefined })}>
              <option value="">All repositories</option>
              {repos.data?.map((r) => <option key={r.id} value={r.id}>{r.owner}/{r.name}</option>)}
            </Select>
            <Segmented label="Period" value={String(f.days)} onChange={(v) => setF({ ...f, days: Number(v) })} options={[{ value: "7", label: "7d" }, { value: "30", label: "30d" }, { value: "90", label: "90d" }]} />
          </>
        }
      />
      <Page>
        {ov.error ? (
          <ErrorState error={ov.error} onRetry={() => ov.refetch()} />
        ) : (
          <StatStrip className="grid-cols-3 xl:grid-cols-6">
            {!o ? Array.from({ length: 6 }).map((_, i) => <div key={i} className="px-4 py-3 space-y-2"><Skeleton className="h-3 w-20" /><Skeleton className="h-5 w-12" /></div>) : (
              <>
                <Stat label="Reviews" value={formatNumber(o.reviews)} />
                <Stat label="PRs reviewed" value={formatNumber(o.prs_reviewed)} />
                <Stat label="Findings" value={formatNumber(o.findings_total)} sub={`${o.findings_by_severity.critical ?? 0} critical · ${o.findings_by_severity.high ?? 0} high`} />
                <Stat label="Addressed rate" value={formatPercent(o.addressed_rate)} sub="flagged code changed before merge" />
                <Stat label="Runtime-reproduced" value={formatNumber(o.runtime_reproduced)} sub="confirmed by sandbox execution" />
                <Stat label="Helpful votes" value={fbTotal ? formatPercent(o.upvotes / fbTotal) : "—"} sub={`${o.upvotes} up · ${o.downvotes} down`} />
              </>
            )}
          </StatStrip>
        )}

        <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
          <ChartPanel title="Reviews over time" q={reviews}>
            {(d) => (
              <LineChart data={d.points} margin={{ top: 8, right: 12, left: -16, bottom: 0 }}>
                <CartesianGrid vertical={false} stroke={t.grid} />
                <XAxis dataKey="date" tickFormatter={shortDate} {...axisProps} minTickGap={24} />
                <YAxis allowDecimals={false} {...axisProps} width={40} />
                <Tooltip {...t.tooltip} labelFormatter={shortDate} />
                <Line type="monotone" dataKey={d.series[0] ?? "value"} name="Reviews" stroke={t.accent} strokeWidth={2} dot={false} activeDot={{ r: 4, stroke: t.surface, strokeWidth: 2 }} />
              </LineChart>
            )}
          </ChartPanel>
          <ChartPanel title="Findings by severity" q={findings}>
            {(d) => (
              <BarChart data={d.points} margin={{ top: 8, right: 12, left: -16, bottom: 0 }} barCategoryGap="20%">
                <CartesianGrid vertical={false} stroke={t.grid} />
                <XAxis dataKey="date" tickFormatter={shortDate} {...axisProps} minTickGap={24} />
                <YAxis allowDecimals={false} {...axisProps} width={40} />
                <Tooltip {...t.tooltip} labelFormatter={shortDate} />
                <Legend iconType="circle" iconSize={8} wrapperStyle={{ fontSize: 11, color: t.axis }} />
                {SEVERITIES.filter((s) => d.series.includes(s)).map((s, i, arr) => (
                  <Bar key={s} dataKey={s} name={SEVERITY_LABEL[s]} stackId="sev" fill={t.sev[s]} stroke={t.surface} strokeWidth={1} radius={i === arr.length - 1 ? [3, 3, 0, 0] : 0} maxBarSize={22} />
                ))}
              </BarChart>
            )}
          </ChartPanel>
          <Panel title="Findings by category">
            <div className="p-3">
              {!o ? <Skeleton className="h-40 w-full" /> : cats.length === 0 ? <EmptyState title="No findings in this period" className="py-8" /> : (
                <div style={{ height: Math.max(160, cats.length * 24 + 24) }}>
                  <ResponsiveContainer width="100%" height="100%">
                    <BarChart data={cats} layout="vertical" margin={{ top: 0, right: 24, left: 8, bottom: 0 }}>
                      <CartesianGrid horizontal={false} stroke={t.grid} />
                      <XAxis type="number" allowDecimals={false} {...axisProps} />
                      <YAxis type="category" dataKey="category" {...axisProps} width={120} />
                      <Tooltip {...t.tooltip} />
                      <Bar dataKey="count" name="Findings" fill={t.accent} radius={[0, 3, 3, 0]} maxBarSize={14} label={{ position: "right", fontSize: 11, fill: t.axis }} />
                    </BarChart>
                  </ResponsiveContainer>
                </div>
              )}
            </div>
          </Panel>
          <ChartPanel title="Addressed rate" q={addressed}>
            {(d) => (
              <LineChart data={d.points} margin={{ top: 8, right: 12, left: -8, bottom: 0 }}>
                <CartesianGrid vertical={false} stroke={t.grid} />
                <XAxis dataKey="date" tickFormatter={shortDate} {...axisProps} minTickGap={24} />
                <YAxis domain={[0, 1]} tickFormatter={(v: number) => `${Math.round(v * 100)}%`} {...axisProps} width={44} />
                <Tooltip {...t.tooltip} labelFormatter={shortDate} formatter={(v: number) => formatPercent(v)} />
                <Line type="monotone" dataKey={d.series[0] ?? "value"} name="Addressed" stroke={t.accent} strokeWidth={2} dot={false} connectNulls activeDot={{ r: 4, stroke: t.surface, strokeWidth: 2 }} />
              </LineChart>
            )}
          </ChartPanel>
          <ChartPanel title="Comment feedback" q={feedback}>
            {(d) => (
              <BarChart data={d.points} margin={{ top: 8, right: 12, left: -16, bottom: 0 }} barGap={2}>
                <CartesianGrid vertical={false} stroke={t.grid} />
                <XAxis dataKey="date" tickFormatter={shortDate} {...axisProps} minTickGap={24} />
                <YAxis allowDecimals={false} {...axisProps} width={40} />
                <Tooltip {...t.tooltip} labelFormatter={shortDate} />
                <Legend iconType="circle" iconSize={8} wrapperStyle={{ fontSize: 11, color: t.axis }} />
                <Bar dataKey="upvotes" name="👍 Upvotes" fill={t.accent} radius={[3, 3, 0, 0]} maxBarSize={12} />
                <Bar dataKey="downvotes" name="👎 Downvotes" fill={t.neg} radius={[3, 3, 0, 0]} maxBarSize={12} />
              </BarChart>
            )}
          </ChartPanel>
          <Panel title="Top repositories">
            {!o ? <SkeletonRows rows={4} cols={4} /> : o.top_repos.length === 0 ? <EmptyState title="No reviewed repositories in this period" className="py-8" /> : (
              <table className="table-base">
                <thead><tr><th>Repository</th><th className="text-right w-20">Reviews</th><th className="text-right w-20">Findings</th><th className="text-right w-24">Addressed</th></tr></thead>
                <tbody>
                  {o.top_repos.map((r) => (
                    <tr key={r.repo_id}>
                      <td className="font-medium">{r.full_name}</td>
                      <td className="text-right tabular-nums">{formatNumber(r.reviews)}</td>
                      <td className="text-right tabular-nums">{formatNumber(r.findings)}</td>
                      <td className="text-right tabular-nums">{formatPercent(r.addressed_rate)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </Panel>
        </div>
      </Page>
    </>
  );
}
