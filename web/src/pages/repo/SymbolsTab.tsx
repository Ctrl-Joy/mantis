import { Search, Waypoints } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { useSymbols } from "@/api/hooks";
import type { Repository } from "@/api/types";
import { PathLine } from "@/components/domain";
import { Badge, EmptyState, ErrorState, IconButton, Input, Page, Panel, SkeletonRows } from "@/components/ui";
import { useNavigate } from "react-router-dom";

export function SymbolsTab({ repo }: { repo: Repository }) {
  const [params, setParams] = useSearchParams();
  const [text, setText] = useState(params.get("q") ?? "");
  const q = params.get("q") ?? "";
  const symbols = useSymbols(repo.id, q, "", q.length > 0);
  const nav = useNavigate();
  useEffect(() => {
    const t = setTimeout(() => text !== q && setParams(text ? { q: text } : {}, { replace: true }), 250);
    return () => clearTimeout(t);
  }, [text, q, setParams]);

  return (
    <Page>
      <div className="relative w-[420px] max-w-full">
        <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-fg-subtle" />
        <Input autoFocus aria-label="Search symbols" className="pl-7 font-mono text-xs" placeholder="Symbol name, e.g. authenticate or Pool::get" value={text} onChange={(e) => setText(e.target.value)} />
      </div>
      <Panel>
        {!q ? (
          <EmptyState title="Search the symbol index" description="Functions, methods, types and constants extracted by the parser. Matching is by name (trigram)." />
        ) : symbols.isLoading ? <SkeletonRows rows={8} cols={4} /> : symbols.error ? <div className="p-3"><ErrorState error={symbols.error} /></div> : symbols.data!.length === 0 ? <EmptyState title={`No symbols match “${q}”`} /> : (
          <table className="table-base">
            <thead><tr><th>Symbol</th><th className="w-24">Kind</th><th>Location</th><th>Signature</th><th className="w-10" /></tr></thead>
            <tbody>
              {symbols.data!.map((s) => (
                <tr key={s.id}>
                  <td className="max-w-0"><Link className="block truncate font-mono text-xs font-medium hover:underline" to={`/repos/${repo.id}/files?path=${encodeURIComponent(s.location.path)}&line=${s.location.lines.start}`}>{s.qualified_name}</Link></td>
                  <td><Badge tone="outline">{s.kind.replace("_", " ")}</Badge>{s.exported && <Badge tone="accent" className="ml-1">pub</Badge>}</td>
                  <td className="max-w-0 truncate"><PathLine path={s.location.path} start={s.location.lines.start} end={s.location.lines.end} /></td>
                  <td className="max-w-0 truncate font-mono text-2xs text-fg-muted" title={s.signature ?? ""}>{s.signature ?? "—"}</td>
                  <td><IconButton size="sm" label="Dependency graph" onClick={() => nav(`/repos/${repo.id}/graph?symbol=${encodeURIComponent(s.id)}`)}><Waypoints className="h-3.5 w-3.5" /></IconButton></td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </Page>
  );
}
