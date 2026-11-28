import { lazy, Suspense, useState } from "react";
import { Waypoints } from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { useFile, useSymbols, useTree } from "@/api/hooks";
import type { Repository, TreeEntry } from "@/api/types";
import { FileTree } from "@/components/FileTree";
import { Badge, EmptyState, ErrorState, IconButton, Input, Skeleton, SkeletonRows } from "@/components/ui";
import { cn, formatNumber } from "@/lib/format";

const CodeViewer = lazy(() => import("@/components/CodeViewer"));
const getPath = (t: TreeEntry) => t.path;

export const KIND_ABBR: Record<string, string> = { module: "mod", class: "cls", struct: "st", enum: "en", interface: "if", trait: "tr", impl: "impl", function: "fn", method: "m", constant: "const", type_alias: "type", file: "file" };

export function FilesTab({ repo }: { repo: Repository }) {
  const [params, setParams] = useSearchParams();
  const path = params.get("path");
  const line = Number(params.get("line")) || null;
  const [filter, setFilter] = useState("");
  const tree = useTree(repo.id);
  const file = useFile(repo.id, path);
  const symbols = useSymbols(repo.id, "", path ?? "", !!path);
  const nav = useNavigate();

  const select = (p: string, l?: number) => setParams(l ? { path: p, line: String(l) } : { path: p }, { replace: false });

  return (
    <div className="grid h-full grid-cols-[260px_1fr_250px] max-[1279px]:grid-cols-[230px_1fr]">
      <aside className="flex min-h-0 flex-col border-r border-border bg-subtle">
        <div className="p-2 border-b border-border">
          <Input aria-label="Filter files" placeholder="Filter files…" className="h-7 text-xs" value={filter} onChange={(e) => setFilter(e.target.value)} />
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto">
          {tree.isLoading ? <SkeletonRows rows={10} cols={1} /> : tree.error ? <div className="p-2"><ErrorState error={tree.error} compact /></div> : (
            <FileTree items={tree.data!} getPath={getPath} selected={path} onSelect={(p) => select(p)} filter={filter} renderMeta={(t) => t.line_count ? <span className="text-2xs text-fg-subtle tabular-nums">{formatNumber(t.line_count)}</span> : null} />
          )}
        </div>
      </aside>
      <section className="flex min-h-0 min-w-0 flex-col">
        {path ? (
          <>
            <div className="flex h-9 items-center gap-2 border-b border-border px-3">
              <span className="truncate font-mono text-xs">{path}</span>
              {file.data?.language && <Badge tone="outline">{file.data.language}</Badge>}
              {file.data?.line_count !== undefined && <span className="text-2xs text-fg-subtle">{formatNumber(file.data.line_count)} lines</span>}
              <IconButton className="ml-auto" size="sm" label="Show dependency graph for this file" onClick={() => nav(`/repos/${repo.id}/graph?path=${encodeURIComponent(path)}`)}><Waypoints className="h-3.5 w-3.5" /></IconButton>
            </div>
            <div className="min-h-0 flex-1">
              {file.isLoading ? <div className="p-4 space-y-2"><Skeleton className="w-2/3" /><Skeleton className="w-1/2" /><Skeleton className="w-3/4" /></div> : file.error ? <div className="p-4"><ErrorState error={file.error} onRetry={() => file.refetch()} /></div> : (
                <Suspense fallback={<div className="p-4"><Skeleton className="h-64 w-full" /></div>}>
                  <CodeViewer path={path} content={file.data!.content} language={file.data!.language} line={line} />
                </Suspense>
              )}
            </div>
          </>
        ) : (
          <EmptyState className="h-full" title="Select a file" description="Browse the indexed tree on the left. Files open read-only with their symbol outline." />
        )}
      </section>
      <aside className="min-h-0 overflow-y-auto border-l border-border max-[1279px]:hidden">
        <div className="flex h-9 items-center border-b border-border px-3 text-xs font-semibold text-fg-muted">Outline</div>
        {!path ? <div className="px-3 py-3 text-xs text-fg-subtle">No file selected.</div> : symbols.isLoading ? <SkeletonRows rows={6} cols={1} /> : symbols.error ? <div className="p-2"><ErrorState error={symbols.error} compact /></div> : symbols.data!.length === 0 ? <div className="px-3 py-3 text-xs text-fg-subtle">No symbols in this file.</div> : (
          <ul className="py-1">
            {[...symbols.data!].sort((a, b) => a.location.lines.start - b.location.lines.start).map((s) => (
              <li key={s.id}>
                <button
                  onClick={() => select(path, s.location.lines.start)}
                  className={cn("group flex w-full items-center gap-1.5 h-[26px] px-3 text-left text-xs hover:bg-muted", line === s.location.lines.start && "bg-accent/10")}
                  style={{ paddingLeft: s.parent ? 24 : 12 }}
                  title={s.signature ?? s.qualified_name}
                >
                  <span className="w-8 shrink-0 font-mono text-[10px] text-fg-subtle">{KIND_ABBR[s.kind] ?? s.kind}</span>
                  <span className="truncate font-mono">{s.name}</span>
                  {s.exported && <span className="text-[10px] text-accent" title="exported">●</span>}
                  <span className="ml-auto text-2xs text-fg-subtle tabular-nums">{s.location.lines.start}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </aside>
    </div>
  );
}
