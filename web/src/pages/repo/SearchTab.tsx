import { Search } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { useCodeSearch } from "@/api/hooks";
import type { Repository } from "@/api/types";
import { PathLine } from "@/components/domain";
import { EmptyState, ErrorState, Input, Page, Panel, SkeletonRows } from "@/components/ui";
import { tokenizeLine } from "@/lib/tokenize";
import { languageFromPath } from "@/lib/languages";

function highlight(text: string, q: string) {
  const words = q.split(/\s+/).filter((w) => w.length > 1).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (!words.length) return text;
  const re = new RegExp(`(${words.join("|")})`, "ig");
  return text.split(re).map((part, i) => (i % 2 ? <mark key={i} className="bg-sev-medium/30 text-fg rounded-sm">{part}</mark> : part));
}

export function SearchTab({ repo }: { repo: Repository }) {
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  const [text, setText] = useState(q);
  const hits = useCodeSearch(repo.id, q);
  useEffect(() => {
    const t = setTimeout(() => text !== q && setParams(text ? { q: text } : {}, { replace: true }), 300);
    return () => clearTimeout(t);
  }, [text, q, setParams]);

  return (
    <Page>
      <div className="relative w-[520px] max-w-full">
        <Search className="pointer-events-none absolute left-2 top-2 h-4 w-4 text-fg-subtle" />
        <Input autoFocus aria-label="Search code" className="pl-7 font-mono text-xs" placeholder="Full-text code search" value={text} onChange={(e) => setText(e.target.value)} />
      </div>
      {q.length < 2 ? (
        <Panel><EmptyState title="Search code at the indexed revision" description="Lexical full-text search over code chunks (Postgres FTS). Identifiers work best." /></Panel>
      ) : hits.isLoading ? <Panel><SkeletonRows rows={5} cols={2} /></Panel> : hits.error ? <ErrorState error={hits.error} /> : hits.data!.length === 0 ? <Panel><EmptyState title={`No results for “${q}”`} /></Panel> : (
        <div className="space-y-3">
          <div className="text-xs text-fg-muted">{hits.data!.length} result(s)</div>
          {hits.data!.map((h, i) => {
            const lang = languageFromPath(h.location.path);
            return (
              <Panel key={`${h.location.path}:${h.location.lines.start}:${i}`} title={<Link className="hover:underline" to={`/repos/${repo.id}/files?path=${encodeURIComponent(h.location.path)}&line=${h.location.lines.start}`}><PathLine path={h.location.path} start={h.location.lines.start} end={h.location.lines.end} /></Link>} actions={<span className="text-2xs text-fg-subtle tabular-nums">score {h.score.toFixed(2)}</span>}>
                <pre className="overflow-x-auto py-1.5 font-mono text-xs leading-5">
                  {h.snippet.split("\n").map((l, j) => (
                    <div key={j} className="flex">
                      <span className="w-12 shrink-0 select-none pr-3 text-right text-fg-subtle">{h.location.lines.start + j}</span>
                      <span className="pr-3">{q.trim() ? highlight(l, q) : tokenizeLine(l, lang).map((t, k) => <span key={k} className={t.kind === "plain" ? "" : `tok-${t.kind}`}>{t.text}</span>)}</span>
                    </div>
                  ))}
                </pre>
              </Panel>
            );
          })}
        </div>
      )}
    </Page>
  );
}
