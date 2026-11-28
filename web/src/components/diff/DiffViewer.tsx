import { ChevronsUpDown, FileWarning, MessageSquareWarning } from "lucide-react";
import { memo, useMemo, useState } from "react";
import type { DiffLine, FileDiff, FindingRecord } from "@/api/types";
import { useFile } from "@/api/hooks";
import { anchorFindings, buildSplitRows, buildUnifiedRows, computeGaps, gapToLines, type Gap } from "@/lib/diff";
import { languageFromPath } from "@/lib/languages";
import { cn } from "@/lib/format";
import { sortFindings } from "@/lib/severity";
import { FindingThread, Tokens } from "./FindingThread";
import { InlineError, Spinner } from "../ui";

export type DiffMode = "unified" | "split";

export interface DiffViewerProps {
  file: FileDiff;
  mode: DiffMode;
  findings: FindingRecord[];
  repoId: string;
  headSha: string;
  reviewId?: string;
  focusedFinding?: string | null;
  onOpenTestRun?: (id: string) => void;
}

const LINE_BG: Record<DiffLine["kind"], string> = { added: "bg-add", removed: "bg-del", context: "" };
const NUM_BG: Record<DiffLine["kind"], string> = { added: "bg-add-strong/50", removed: "bg-del-strong/50", context: "" };
const SIGN: Record<DiffLine["kind"], string> = { added: "+", removed: "−", context: " " };

/** Head-side text of lines [start..end] as visible in the diff (for suggestion diffs). */
function headText(file: FileDiff, start: number, end: number): string | null {
  const m = new Map<number, string>();
  for (const h of file.hunks) for (const l of h.lines) if (l.new_line !== null && l.kind !== "removed") m.set(l.new_line, l.content);
  const out: string[] = [];
  for (let n = start; n <= end; n++) {
    const c = m.get(n);
    if (c === undefined) return null;
    out.push(c);
  }
  return out.join("\n");
}

export const DiffViewer = memo(function DiffViewer({ file, mode, findings, repoId, headSha, reviewId, focusedFinding, onOpenTestRun }: DiffViewerProps) {
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [wantGaps, setWantGaps] = useState<Set<string>>(new Set());
  const lang = languageFromPath(file.path);
  // Gap expansion needs head content: GET /repos/:id/file?path=&ref=<head_sha>
  const head = useFile(repoId, wantGaps.size ? file.path : null, headSha);

  const gapLines = useMemo(() => {
    if (!head.data) return undefined;
    const lines = head.data.content.split("\n");
    const out: Record<string, DiffLine[]> = {};
    for (const g of computeGaps(file)) if (wantGaps.has(g.id)) out[g.id] = gapToLines(g, lines);
    return out;
  }, [head.data, wantGaps, file]);

  const anchoring = useMemo(() => anchorFindings(file, findings), [file, findings]);
  const opts = { expanded, gapLines };
  const rows = useMemo(() => (mode === "unified" ? buildUnifiedRows(file, opts) : buildSplitRows(file, opts)), [file, mode, expanded, gapLines]); // eslint-disable-line react-hooks/exhaustive-deps

  const threads = (line: number | null | undefined) => {
    if (line === null || line === undefined) return null;
    const fs = anchoring.byLine.get(line);
    if (!fs) return null;
    return sortFindings(fs).map((f) => (
      <FindingThread key={f.id} finding={f} reviewId={reviewId} focused={focusedFinding === f.id} onOpenTestRun={onOpenTestRun} originalCode={f.suggested_fix ? headText(file, f.suggested_fix.location.lines.start, f.suggested_fix.location.lines.end) : null} />
    ));
  };

  if (file.is_binary) return <div className="flex items-center gap-2 px-4 py-6 text-xs text-fg-muted"><FileWarning className="h-4 w-4" />Binary file — not shown.</div>;
  if (!file.hunks.length) return <div className="px-4 py-6 text-xs text-fg-muted">No textual changes{file.change === "renamed" ? ` (renamed from ${file.old_path})` : ""}.</div>;

  const GapButton = ({ gap }: { gap: Gap }) => (
    <button
      className="flex w-full items-center gap-2 px-3 h-7 text-left text-xs text-fg-muted hover:text-fg"
      onClick={() => setWantGaps((s) => new Set(s).add(gap.id))}
      disabled={head.isFetching}
      aria-label={`Expand ${gap.newEnd - gap.newStart + 1} unchanged lines`}
    >
      <ChevronsUpDown className="h-3.5 w-3.5" />
      {head.isFetching && wantGaps.has(gap.id) ? <Spinner className="h-3 w-3" /> : null}
      Expand {gap.newEnd - gap.newStart + 1} unchanged line{gap.newEnd === gap.newStart ? "" : "s"} ({gap.newStart}–{gap.newEnd})
      {head.error && wantGaps.has(gap.id) ? <InlineError error={head.error} /> : null}
    </button>
  );

  return (
    <div className="font-mono text-[12px] leading-[20px]">
      {anchoring.unanchored.length > 0 && (
        <div className="border-b border-border bg-subtle px-3 py-2">
          <div className="mb-1 flex items-center gap-1.5 font-sans text-xs text-fg-muted">
            <MessageSquareWarning className="h-3.5 w-3.5" />
            {anchoring.unanchored.length} finding(s) reference lines outside the visible diff
          </div>
          {sortFindings(anchoring.unanchored).map((f) => (
            <FindingThread key={f.id} finding={f} reviewId={reviewId} focused={focusedFinding === f.id} onOpenTestRun={onOpenTestRun} />
          ))}
        </div>
      )}
      <table className="w-full table-fixed border-collapse">
        <colgroup>
          {mode === "unified" ? (
            <>
              <col className="w-11" />
              <col className="w-11" />
              <col className="w-5" />
              <col />
            </>
          ) : (
            <>
              <col className="w-11" />
              <col className="w-5" />
              <col />
              <col className="w-11" />
              <col className="w-5" />
              <col />
            </>
          )}
        </colgroup>
        <tbody>
          {rows.map((row) => {
            const span = mode === "unified" ? 4 : 6;
            if (row.kind === "hunk")
              return (
                <tr key={row.key} className="bg-hunk text-fg-muted">
                  <td colSpan={span} className="px-3 h-7 truncate border-y border-border/60">{row.text}</td>
                </tr>
              );
            if (row.kind === "gap")
              return (
                <tr key={row.key} className="bg-hunk/60">
                  <td colSpan={span} className="font-sans">
                    <GapButton gap={row.gap} />
                  </td>
                </tr>
              );
            if (row.kind === "collapsed")
              return (
                <tr key={row.key} className="bg-hunk/60">
                  <td colSpan={span}>
                    <button className="flex w-full items-center gap-2 px-3 h-6 font-sans text-xs text-fg-muted hover:text-fg" onClick={() => setExpanded((s) => new Set(s).add(row.id))}>
                      <ChevronsUpDown className="h-3.5 w-3.5" /> Show {row.count} hidden context line{row.count === 1 ? "" : "s"}
                    </button>
                  </td>
                </tr>
              );
            if (row.kind === "line") {
              const l = row.line;
              const t = l.kind !== "removed" ? threads(l.new_line) : null;
              return (
                <FragmentRows key={row.key}>
                  <tr className={cn(LINE_BG[l.kind], row.expanded && "opacity-80")} data-new-line={l.new_line ?? undefined}>
                    <td className={cn("select-none pr-2 text-right text-fg-subtle align-top", NUM_BG[l.kind])}>{l.old_line ?? ""}</td>
                    <td className={cn("select-none pr-2 text-right text-fg-subtle align-top", NUM_BG[l.kind])}>{l.new_line ?? ""}</td>
                    <td className={cn("select-none text-center align-top", l.kind === "added" ? "text-accent" : l.kind === "removed" ? "text-sev-critical" : "text-fg-subtle")}>{SIGN[l.kind]}</td>
                    <td className="whitespace-pre-wrap break-all pr-3"><Tokens text={l.content} lang={lang} /></td>
                  </tr>
                  {t && (
                    <tr>
                      <td colSpan={4} className="bg-subtle/60 py-0.5 pl-[100px] pr-3">{t}</td>
                    </tr>
                  )}
                </FragmentRows>
              );
            }
            // split pair
            const L = row.left, R = row.right;
            const t = R && R.kind !== "removed" ? threads(R.new_line) : null;
            const lk = L?.kind === "context" ? "context" : L ? "removed" : null;
            const rk = R?.kind === "context" ? "context" : R ? "added" : null;
            return (
              <FragmentRows key={row.key}>
                <tr data-new-line={R?.new_line ?? undefined}>
                  <td className={cn("select-none pr-2 text-right text-fg-subtle align-top", lk ? NUM_BG[lk] : "bg-muted/60")}>{L?.old_line ?? ""}</td>
                  <td className={cn("select-none text-center align-top", lk ? LINE_BG[lk] : "bg-muted/60", lk === "removed" ? "text-sev-critical" : "text-fg-subtle")}>{lk === "removed" ? "−" : ""}</td>
                  <td className={cn("whitespace-pre-wrap break-all pr-3 border-r border-border", lk ? LINE_BG[lk] : "bg-muted/60")}>{L ? <Tokens text={L.content} lang={lang} /> : null}</td>
                  <td className={cn("select-none pr-2 text-right text-fg-subtle align-top", rk ? NUM_BG[rk] : "bg-muted/60")}>{R?.new_line ?? ""}</td>
                  <td className={cn("select-none text-center align-top", rk ? LINE_BG[rk] : "bg-muted/60", rk === "added" ? "text-accent" : "text-fg-subtle")}>{rk === "added" ? "+" : ""}</td>
                  <td className={cn("whitespace-pre-wrap break-all pr-3", rk ? LINE_BG[rk] : "bg-muted/60")}>{R ? <Tokens text={R.content} lang={lang} /> : null}</td>
                </tr>
                {t && (
                  <tr>
                    <td colSpan={6} className="bg-subtle/60 py-0.5 pl-[50%] pr-3"><div className="pl-3">{t}</div></td>
                  </tr>
                )}
              </FragmentRows>
            );
          })}
        </tbody>
      </table>
    </div>
  );
});

function FragmentRows({ children }: { children: React.ReactNode }) {
  return <>{children}</>;
}
