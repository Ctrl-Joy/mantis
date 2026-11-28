import { FileCode2, Search, Waypoints } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { useGraph, useSymbols } from "@/api/hooks";
import type { GraphNode, Repository } from "@/api/types";
import { GraphView, EDGE_STYLE } from "@/components/GraphView";
import { PathLine } from "@/components/domain";
import { Badge, EmptyState, ErrorState, Input, Segmented, Skeleton } from "@/components/ui";
import { cn } from "@/lib/format";

export function GraphTab({ repo }: { repo: Repository }) {
  const [params, setParams] = useSearchParams();
  const symbol = params.get("symbol") ?? undefined;
  const path = symbol ? undefined : params.get("path") ?? undefined;
  const depth = Number(params.get("depth") ?? 2);
  const graph = useGraph(repo.id, { symbol, path }, depth);
  const [sel, setSel] = useState<GraphNode | null>(null);
  const [q, setQ] = useState("");
  const [dq, setDq] = useState("");
  useEffect(() => { const t = setTimeout(() => setDq(q.trim()), 250); return () => clearTimeout(t); }, [q]);
  const sugg = useSymbols(repo.id, dq, "", dq.length > 1);
  useEffect(() => setSel(null), [symbol, path]);

  const recenter = (n: GraphNode) => {
    const p = new URLSearchParams(params);
    p.delete("symbol");
    p.delete("path");
    if (n.kind === "file") p.set("path", n.id);
    else p.set("symbol", n.id);
    setParams(p);
  };

  const g = graph.data;
  const rel = useMemo(() => {
    if (!g) return null;
    const focus = sel?.id ?? g.root;
    const name = (id: string) => g.nodes.find((n) => n.id === id);
    const pick = (dir: "in" | "out", kinds: string[]) =>
      g.edges.filter((e) => kinds.includes(e.kind) && (dir === "in" ? e.to === focus : e.from === focus)).map((e) => ({ edge: e, node: name(dir === "in" ? e.from : e.to) })).filter((x) => x.node);
    return {
      focus: name(focus),
      callers: pick("in", ["calls", "references"]),
      callees: pick("out", ["calls", "references"]),
      importers: pick("in", ["imports"]),
      imports: pick("out", ["imports"]),
    };
  }, [g, sel]);

  return (
    <div className="grid h-full grid-cols-[1fr_300px]">
      <div className="flex min-h-0 flex-col">
        <div className="flex flex-wrap items-center gap-2 border-b border-border bg-panel px-3 py-2">
          <div className="relative w-[360px]">
            <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-fg-subtle" />
            <Input aria-label="Find a symbol to graph" className="pl-7 font-mono text-xs" placeholder="Find symbol to center on…" value={q} onChange={(e) => setQ(e.target.value)} />
            {dq.length > 1 && q && (
              <ul className="absolute z-20 mt-1 max-h-72 w-full overflow-y-auto rounded border border-border bg-panel py-1 shadow-lg">
                {sugg.isLoading ? <li className="px-3 py-2"><Skeleton className="h-3 w-40" /></li> : sugg.error ? <li className="px-3 py-2 text-xs text-sev-critical">{(sugg.error as Error).message}</li> : sugg.data!.length === 0 ? <li className="px-3 py-2 text-xs text-fg-subtle">No symbols.</li> : sugg.data!.slice(0, 12).map((s) => (
                  <li key={s.id}>
                    <button className="flex w-full flex-col px-3 py-1 text-left hover:bg-muted" onClick={() => { setQ(""); recenter({ id: s.id, name: s.name, kind: s.kind }); }}>
                      <span className="font-mono text-xs">{s.qualified_name}</span>
                      <span className="font-mono text-2xs text-fg-subtle">{s.location.path}:{s.location.lines.start}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
          <Segmented label="Depth" value={String(depth)} onChange={(v) => { const p = new URLSearchParams(params); p.set("depth", v); setParams(p, { replace: true }); }} options={[{ value: "1", label: "Depth 1" }, { value: "2", label: "2" }, { value: "3", label: "3" }]} />
          {g && <span className="ml-auto text-2xs text-fg-subtle">{g.nodes.length} nodes · {g.edges.length} edges</span>}
        </div>
        <div className="min-h-0 flex-1">
          {!symbol && !path ? (
            <EmptyState className="h-full" icon={<Waypoints className="h-6 w-6" />} title="Pick a file or symbol" description="Search for a symbol above, or open the graph from a file or symbol elsewhere. Callers and importers appear to the left, callees and imports to the right." />
          ) : graph.isLoading ? (
            <div className="p-6"><Skeleton className="h-80 w-full" /></div>
          ) : graph.error ? (
            <div className="p-4"><ErrorState error={graph.error} onRetry={() => graph.refetch()} /></div>
          ) : g!.nodes.length <= 1 ? (
            <EmptyState className="h-full" title="No relationships found" description="The parser found no callers, callees or imports for this target at the indexed revision." />
          ) : (
            <GraphView root={g!.root} nodes={g!.nodes} edges={g!.edges} selected={sel?.id ?? null} onSelect={setSel} onOpen={recenter} />
          )}
        </div>
      </div>
      <aside className="min-h-0 overflow-y-auto border-l border-border bg-panel">
        {rel?.focus ? (
          <div>
            <div className="border-b border-border p-3">
              <div className="flex items-center gap-2">
                <Badge tone="outline">{rel.focus.kind}</Badge>
                {rel.focus.id === g?.root && <Badge tone="accent">center</Badge>}
              </div>
              <div className="mt-1.5 break-all font-mono text-xs font-medium">{rel.focus.id}</div>
              {rel.focus.path && (
                <Link className="mt-1 inline-flex items-center gap-1 text-xs text-accent hover:underline" to={`/repos/${repo.id}/files?path=${encodeURIComponent(rel.focus.path)}${rel.focus.line ? `&line=${rel.focus.line}` : ""}`}>
                  <FileCode2 className="h-3.5 w-3.5" /> <PathLine path={rel.focus.path} start={rel.focus.line ?? undefined} />
                </Link>
              )}
              {rel.focus.id !== g?.root && <button className="mt-2 block text-xs text-accent hover:underline" onClick={() => recenter(rel.focus!)}>Re-center graph here</button>}
            </div>
            {([["Callers / referenced by", rel.callers], ["Callees / references", rel.callees], ["Imported by", rel.importers], ["Imports", rel.imports]] as const).map(([label, list]) => (
              <div key={label} className="border-b border-border">
                <div className="flex items-center justify-between px-3 pt-2 pb-1 text-2xs font-medium uppercase tracking-wide text-fg-subtle"><span>{label}</span><span>{list.length}</span></div>
                {list.length === 0 ? <div className="px-3 pb-2 text-xs text-fg-subtle">none</div> : (
                  <ul className="pb-1">
                    {list.map(({ edge, node }, i) => (
                      <li key={i}>
                        <button className={cn("flex w-full items-center gap-2 px-3 h-7 text-left hover:bg-muted")} onClick={() => setSel(node!)} onDoubleClick={() => recenter(node!)}>
                          <span className="h-1.5 w-1.5 rounded-full shrink-0" style={{ background: EDGE_STYLE[edge.kind].color }} />
                          <span className="truncate font-mono text-xs">{node!.name}</span>
                          {!edge.resolved && <span className="text-[10px] text-fg-subtle" title="Name-based resolution (heuristic)">~</span>}
                          {edge.site && <span className="ml-auto shrink-0 font-mono text-2xs text-fg-subtle">:{edge.site.lines.start}</span>}
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            ))}
            <p className="px-3 py-2 text-2xs text-fg-subtle">~ marks name-based (unresolved) edges. Graph reflects the indexed revision.</p>
          </div>
        ) : (
          <div className="p-3 text-xs text-fg-subtle">Select a node to inspect it.</div>
        )}
      </aside>
    </div>
  );
}
