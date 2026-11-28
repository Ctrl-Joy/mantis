import type { UseQueryResult } from "@tanstack/react-query";
import { ChevronDown, ChevronUp, FileDiff as FileDiffIcon, FileMinus, FilePen, FilePlus, FileSymlink } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import type { ChangeSet, FileDiff, FindingRecord, PullRequest, Review } from "@/api/types";
import { DiffViewer, type DiffMode } from "@/components/diff/DiffViewer";
import { FileTree } from "@/components/FileTree";
import { SeverityDot } from "@/components/domain";
import { EmptyState, ErrorState, IconButton, Input, Kbd, Segmented, SkeletonRows } from "@/components/ui";
import { useHotkeys } from "@/hooks/useHotkeys";
import { cn } from "@/lib/format";
import { countBySeverity, sortFindings } from "@/lib/severity";
import { SEVERITIES } from "@/api/types";

const MODE_KEY = "mantis.diff.mode";
const CHANGE_ICON = { added: FilePlus, deleted: FileMinus, modified: FilePen, renamed: FileSymlink } as const;
const CHANGE_COLOR = { added: "text-accent", deleted: "text-sev-critical", modified: "text-sev-medium", renamed: "text-sev-low" } as const;

/** Findings in navigation order: diff file order, then line, then severity. */
export function orderFindings(files: readonly FileDiff[], findings: readonly FindingRecord[]): FindingRecord[] {
  const idx = new Map(files.map((f, i) => [f.path, i]));
  return sortFindings(findings).sort((a, b) => (idx.get(a.location.path) ?? 1e9) - (idx.get(b.location.path) ?? 1e9) || a.location.lines.end - b.location.lines.end);
}

export function PullFilesTab({ pr, diff, review, findings, focusedFinding, setFocusedFinding, onOpenTestRun }: { pr: PullRequest; diff: UseQueryResult<ChangeSet>; review: Review | undefined; findings: FindingRecord[]; focusedFinding: string | null; setFocusedFinding: (id: string | null) => void; onOpenTestRun: (id: string) => void }) {
  const files = useMemo(() => diff.data?.files ?? [], [diff.data]);
  const [mode, setModeState] = useState<DiffMode>(() => {
    try {
      return localStorage.getItem(MODE_KEY) === "split" ? "split" : "unified";
    } catch {
      return "unified";
    }
  });
  const setMode = (m: DiffMode) => {
    setModeState(m);
    try {
      localStorage.setItem(MODE_KEY, m);
    } catch {
      /* ignore */
    }
  };
  const [selected, setSelected] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const ordered = useMemo(() => orderFindings(files, findings), [files, findings]);
  const byFile = useMemo(() => {
    const m = new Map<string, FindingRecord[]>();
    for (const f of findings) (m.get(f.location.path) ?? m.set(f.location.path, []).get(f.location.path)!).push(f);
    return m;
  }, [findings]);

  // initial / focused selection
  useEffect(() => {
    if (focusedFinding) {
      const f = findings.find((x) => x.id === focusedFinding);
      if (f && files.some((x) => x.path === f.location.path)) {
        setSelected(f.location.path);
        return;
      }
    }
    if (!selected && files.length) setSelected((ordered[0] && files.some((x) => x.path === ordered[0]!.location.path) ? ordered[0].location.path : files[0]!.path));
  }, [focusedFinding, files, findings]); // eslint-disable-line react-hooks/exhaustive-deps

  // scroll focused finding into view once rendered
  useEffect(() => {
    if (!focusedFinding) return;
    const t = window.setTimeout(() => document.getElementById(`finding-${focusedFinding}`)?.scrollIntoView({ block: "center", behavior: "auto" }), 60);
    return () => window.clearTimeout(t);
  }, [focusedFinding, selected, mode]);

  const pos = focusedFinding ? ordered.findIndex((f) => f.id === focusedFinding) : -1;
  const step = useCallback(
    (d: 1 | -1) => {
      if (!ordered.length) return;
      const next = pos < 0 ? (d === 1 ? 0 : ordered.length - 1) : (pos + d + ordered.length) % ordered.length;
      setFocusedFinding(ordered[next]!.id);
    },
    [ordered, pos, setFocusedFinding],
  );
  const fileIdx = files.findIndex((f) => f.path === selected);
  const stepFile = (d: 1 | -1) => {
    if (!files.length) return;
    const n = fileIdx < 0 ? 0 : Math.min(files.length - 1, Math.max(0, fileIdx + d));
    setSelected(files[n]!.path);
    setFocusedFinding(null);
    document.getElementById("diff-scroll")?.scrollTo({ top: 0 });
  };

  useHotkeys({ j: () => step(1), k: () => step(-1), "]": () => stepFile(1), "[": () => stepFile(-1), u: () => setMode("unified"), s: () => setMode("split") });

  if (diff.isLoading) return <div className="p-4"><SkeletonRows rows={10} cols={2} /></div>;
  if (diff.error) return <div className="p-6"><ErrorState error={diff.error} title="Could not load the diff" onRetry={() => diff.refetch()} /></div>;
  if (!files.length) return <EmptyState className="mt-10" icon={<FileDiffIcon className="h-6 w-6" />} title="No changed files" />;

  const file = files.find((f) => f.path === selected) ?? files[0]!;
  const stale = review && diff.data && review.head_sha !== diff.data.head_sha;

  return (
    <div className="grid h-full grid-cols-[280px_1fr] max-[1279px]:grid-cols-[230px_1fr]">
      <aside className="flex min-h-0 flex-col border-r border-border bg-subtle">
        <div className="border-b border-border p-2">
          <Input aria-label="Filter changed files" className="h-7 text-xs" placeholder={`Filter ${files.length} files…`} value={filter} onChange={(e) => setFilter(e.target.value)} />
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto">
          <FileTree
            items={files}
            getPath={(f) => f.path}
            selected={file.path}
            defaultOpen
            filter={filter}
            onSelect={(p) => { setSelected(p); setFocusedFinding(null); }}
            renderIcon={(f) => { const I = CHANGE_ICON[f.change]; return <I className={cn("h-3.5 w-3.5 shrink-0", CHANGE_COLOR[f.change])} />; }}
            renderMeta={(f) => {
              const fs = byFile.get(f.path);
              if (!fs?.length) return <span className="text-[10px] tabular-nums text-fg-subtle">+{f.additions} −{f.deletions}</span>;
              const c = countBySeverity(fs);
              const top = SEVERITIES.find((s) => c[s] > 0)!;
              return <span className="inline-flex items-center gap-1 text-2xs tabular-nums text-fg-muted" title={`${fs.length} finding(s)`}><SeverityDot severity={top} />{fs.length}</span>;
            }}
          />
        </div>
        <div className="border-t border-border px-3 py-2 text-2xs text-fg-subtle space-y-1">
          <div><Kbd>j</Kbd> <Kbd>k</Kbd> next / prev finding</div>
          <div><Kbd>[</Kbd> <Kbd>]</Kbd> prev / next file · <Kbd>u</Kbd> <Kbd>s</Kbd> unified / split</div>
        </div>
      </aside>
      <section className="flex min-h-0 min-w-0 flex-col">
        <div className="flex h-10 shrink-0 items-center gap-3 border-b border-border bg-panel px-3">
          <span className="truncate font-mono text-xs font-medium" title={file.path}>{file.old_path && file.old_path !== file.path ? <><span className="text-fg-subtle">{file.old_path} → </span>{file.path}</> : file.path}</span>
          <span className="shrink-0 text-2xs tabular-nums"><span className="text-accent">+{file.additions}</span> <span className="text-sev-critical">−{file.deletions}</span></span>
          <div className="ml-auto flex items-center gap-2">
            <span className="text-2xs tabular-nums text-fg-muted">{ordered.length ? `${pos >= 0 ? pos + 1 : "–"} / ${ordered.length} findings` : "no findings"}</span>
            <IconButton size="sm" label="Previous finding (k)" disabled={!ordered.length} onClick={() => step(-1)}><ChevronUp className="h-4 w-4" /></IconButton>
            <IconButton size="sm" label="Next finding (j)" disabled={!ordered.length} onClick={() => step(1)}><ChevronDown className="h-4 w-4" /></IconButton>
            <Segmented label="Diff layout" value={mode} onChange={setMode} options={[{ value: "unified", label: "Unified", title: "u" }, { value: "split", label: "Split", title: "s" }]} />
          </div>
        </div>
        {stale && (
          <div className="border-b border-sev-medium/30 bg-sev-medium/10 px-3 py-1 text-2xs text-fg">
            This review ran on <code className="font-mono">{review!.head_sha.slice(0, 7)}</code>; the diff shows the current head <code className="font-mono">{diff.data!.head_sha.slice(0, 7)}</code>. Some findings may no longer anchor.
          </div>
        )}
        <div id="diff-scroll" className="min-h-0 flex-1 overflow-auto bg-panel">
          <DiffViewer key={file.path} file={file} mode={mode} findings={byFile.get(file.path) ?? []} repoId={pr.repo_id} headSha={diff.data!.head_sha} reviewId={review?.id} focusedFinding={focusedFinding} onOpenTestRun={onOpenTestRun} />
        </div>
      </section>
    </div>
  );
}
