import type { DiffLine, FileDiff, Finding, Hunk } from "@/api/types";

/**
 * Diff rendering model. Pure functions (unit-tested) that turn a core
 * `FileDiff` into rows for the unified and split viewers, collapse long
 * context runs, describe the gaps between hunks, and anchor findings to
 * head-side lines.
 */

export interface HunkRow {
  kind: "hunk";
  key: string;
  hunkIndex: number;
  text: string;
}
export interface LineRow {
  kind: "line";
  key: string;
  hunkIndex: number;
  line: DiffLine;
  /** True for lines revealed from a gap (not part of the server diff). */
  expanded?: boolean;
}
export interface CollapsedRow {
  kind: "collapsed";
  key: string;
  id: string;
  hunkIndex: number;
  count: number;
}
export interface GapRow {
  kind: "gap";
  key: string;
  gap: Gap;
}
export type UnifiedRow = HunkRow | LineRow | CollapsedRow | GapRow;

export interface SplitPairRow {
  kind: "pair";
  key: string;
  hunkIndex: number;
  left: DiffLine | null;
  right: DiffLine | null;
  expanded?: boolean;
}
export type SplitRow = HunkRow | SplitPairRow | CollapsedRow | GapRow;

/** Unchanged head-side lines not present in the diff, before hunk `beforeHunk`. */
export interface Gap {
  id: string;
  beforeHunk: number;
  /** Inclusive head-side range. */
  newStart: number;
  newEnd: number;
  /** new_line - old_line for lines in this gap. */
  offset: number;
}

export interface BuildOptions {
  /** Collapsed in-hunk context ids the user has expanded. */
  expanded?: ReadonlySet<string>;
  /** Gap id → revealed context lines. */
  gapLines?: Readonly<Record<string, DiffLine[]>>;
  /** Context lines kept around changes when collapsing. */
  context?: number;
  /** Only collapse context runs at least this long. */
  minCollapse?: number;
}

export function hunkHeaderText(h: Hunk): string {
  const head = h.header?.trim() ?? "";
  if (head.startsWith("@@")) return head;
  const base = `@@ -${h.old_start},${h.old_lines} +${h.new_start},${h.new_lines} @@`;
  return head ? `${base} ${head}` : base;
}

/** Gaps of unchanged lines between hunks (and before the first hunk). */
export function computeGaps(file: FileDiff): Gap[] {
  const gaps: Gap[] = [];
  let prevNewEnd = 0; // last head line covered so far
  file.hunks.forEach((h, i) => {
    const start = prevNewEnd + 1;
    // A pure-deletion hunk has new_lines=0 and new_start = line *before* the deletion.
    const hunkNewStart = h.new_lines === 0 ? h.new_start + 1 : h.new_start;
    const end = hunkNewStart - 1;
    if (end >= start) {
      gaps.push({ id: `g${i}`, beforeHunk: i, newStart: start, newEnd: end, offset: h.new_start - h.old_start });
    }
    prevNewEnd = h.new_lines === 0 ? h.new_start : h.new_start + h.new_lines - 1;
  });
  return gaps;
}

/** Turns head-file content into context DiffLines for a gap. */
export function gapToLines(gap: Gap, headLines: readonly string[]): DiffLine[] {
  const out: DiffLine[] = [];
  for (let n = gap.newStart; n <= gap.newEnd && n <= headLines.length; n++) {
    out.push({ kind: "context", old_line: n - gap.offset, new_line: n, content: headLines[n - 1] ?? "" });
  }
  return out;
}

type Segment = { type: "lines"; lines: DiffLine[] } | { type: "collapsed"; id: string; count: number };

/** Splits a hunk's lines into visible runs and collapsible context runs. */
export function segmentHunk(
  lines: readonly DiffLine[],
  hunkIndex: number,
  opts: Pick<BuildOptions, "expanded" | "context" | "minCollapse"> = {},
): Segment[] {
  const ctx = opts.context ?? 3;
  const minCollapse = opts.minCollapse ?? 8;
  const segs: Segment[] = [];
  let buf: DiffLine[] = [];
  const flush = () => {
    if (buf.length) segs.push({ type: "lines", lines: buf });
    buf = [];
  };
  let i = 0;
  while (i < lines.length) {
    const l = lines[i]!;
    if (l.kind !== "context") {
      buf.push(l);
      i++;
      continue;
    }
    let j = i;
    while (j < lines.length && lines[j]!.kind === "context") j++;
    const run = lines.slice(i, j);
    const atStart = i === 0;
    const atEnd = j === lines.length;
    const keepHead = atStart ? 0 : ctx;
    const keepTail = atEnd ? 0 : ctx;
    const hidden = run.length - keepHead - keepTail;
    const id = `h${hunkIndex}c${i}`;
    if (run.length >= minCollapse && hidden > 0 && !opts.expanded?.has(id)) {
      buf.push(...run.slice(0, keepHead));
      flush();
      segs.push({ type: "collapsed", id, count: hidden });
      buf.push(...run.slice(run.length - keepTail));
    } else {
      buf.push(...run);
    }
    i = j;
  }
  flush();
  return segs;
}

export function lineKey(l: DiffLine): string {
  return `${l.kind[0]}${l.old_line ?? "_"}:${l.new_line ?? "_"}`;
}

export function buildUnifiedRows(file: FileDiff, opts: BuildOptions = {}): UnifiedRow[] {
  const rows: UnifiedRow[] = [];
  const gaps = new Map(computeGaps(file).map((g) => [g.beforeHunk, g]));
  file.hunks.forEach((h, hi) => {
    const gap = gaps.get(hi);
    if (gap) {
      const revealed = opts.gapLines?.[gap.id];
      if (revealed) {
        for (const l of revealed) rows.push({ kind: "line", key: `x${hi}-${lineKey(l)}`, hunkIndex: hi, line: l, expanded: true });
      } else {
        rows.push({ kind: "gap", key: `gap-${gap.id}`, gap });
      }
    }
    if (!revealedCoversHeader(gap, opts)) rows.push({ kind: "hunk", key: `hunk-${hi}`, hunkIndex: hi, text: hunkHeaderText(h) });
    for (const seg of segmentHunk(h.lines, hi, opts)) {
      if (seg.type === "collapsed") rows.push({ kind: "collapsed", key: `col-${seg.id}`, id: seg.id, hunkIndex: hi, count: seg.count });
      else for (const l of seg.lines) rows.push({ kind: "line", key: `l${hi}-${lineKey(l)}`, hunkIndex: hi, line: l });
    }
  });
  return rows;
}

/** When a gap has been fully revealed the hunk header is redundant. */
function revealedCoversHeader(gap: Gap | undefined, opts: BuildOptions): boolean {
  return !!gap && !!opts.gapLines?.[gap.id];
}

/** Pairs removed/added runs side by side; context appears on both sides. */
export function pairLines(lines: readonly DiffLine[]): Array<{ left: DiffLine | null; right: DiffLine | null }> {
  const out: Array<{ left: DiffLine | null; right: DiffLine | null }> = [];
  let i = 0;
  while (i < lines.length) {
    const l = lines[i]!;
    if (l.kind === "context") {
      out.push({ left: l, right: l });
      i++;
      continue;
    }
    const removed: DiffLine[] = [];
    const added: DiffLine[] = [];
    while (i < lines.length && lines[i]!.kind === "removed") removed.push(lines[i++]!);
    while (i < lines.length && lines[i]!.kind === "added") added.push(lines[i++]!);
    // tolerate added-before-removed ordering
    while (i < lines.length && lines[i]!.kind === "removed" && added.length && !removed.length) removed.push(lines[i++]!);
    const n = Math.max(removed.length, added.length);
    for (let k = 0; k < n; k++) out.push({ left: removed[k] ?? null, right: added[k] ?? null });
  }
  return out;
}

export function buildSplitRows(file: FileDiff, opts: BuildOptions = {}): SplitRow[] {
  const rows: SplitRow[] = [];
  const gaps = new Map(computeGaps(file).map((g) => [g.beforeHunk, g]));
  file.hunks.forEach((h, hi) => {
    const gap = gaps.get(hi);
    if (gap) {
      const revealed = opts.gapLines?.[gap.id];
      if (revealed) {
        for (const l of revealed)
          rows.push({ kind: "pair", key: `x${hi}-${lineKey(l)}`, hunkIndex: hi, left: l, right: l, expanded: true });
      } else rows.push({ kind: "gap", key: `gap-${gap.id}`, gap });
    }
    if (!revealedCoversHeader(gap, opts)) rows.push({ kind: "hunk", key: `hunk-${hi}`, hunkIndex: hi, text: hunkHeaderText(h) });
    for (const seg of segmentHunk(h.lines, hi, opts)) {
      if (seg.type === "collapsed") {
        rows.push({ kind: "collapsed", key: `col-${seg.id}`, id: seg.id, hunkIndex: hi, count: seg.count });
        continue;
      }
      for (const p of pairLines(seg.lines)) {
        rows.push({
          kind: "pair",
          key: `p${hi}-${p.left ? lineKey(p.left) : "_"}-${p.right ? lineKey(p.right) : "_"}`,
          hunkIndex: hi,
          ...p,
        });
      }
    }
  });
  return rows;
}

/** Head-side lines a comment may anchor to (added or context; never removed). */
export function commentableLines(file: FileDiff): Set<number> {
  const s = new Set<number>();
  for (const h of file.hunks) for (const l of h.lines) if (l.kind !== "removed" && l.new_line !== null) s.add(l.new_line);
  return s;
}

export interface Anchoring<F> {
  /** head line → findings rendered under that line */
  byLine: Map<number, F[]>;
  /** findings in this file that cannot be placed on a visible diff line */
  unanchored: F[];
}

type Anchorable = Pick<Finding, "location">;

/**
 * Anchors each finding (for this file) to a head-side diff line:
 * 1. its end line (GitHub convention for multi-line comments) if commentable;
 * 2. otherwise the last commentable line inside its range;
 * 3. otherwise it is reported as unanchored (shown at the top of the file).
 */
export function anchorFindings<F extends Anchorable>(file: FileDiff, findings: readonly F[]): Anchoring<F> {
  const ok = commentableLines(file);
  const byLine = new Map<number, F[]>();
  const unanchored: F[] = [];
  for (const f of findings) {
    if (f.location.path !== file.path && f.location.path !== file.old_path) continue;
    const { start, end } = f.location.lines;
    const lo = Math.min(start, end);
    const hi = Math.max(start, end);
    let at: number | null = null;
    if (ok.has(hi)) at = hi;
    else for (let n = hi; n >= lo; n--) if (ok.has(n)) { at = n; break; }
    if (at === null) unanchored.push(f);
    else {
      const arr = byLine.get(at);
      if (arr) arr.push(f);
      else byLine.set(at, [f]);
    }
  }
  return { byLine, unanchored };
}

/** Builds a tiny before/after diff for a suggested fix. */
export function suggestionDiff(original: string | null, replacement: string): DiffLine[] {
  const out: DiffLine[] = [];
  if (original !== null) for (const c of original.replace(/\n$/, "").split("\n")) out.push({ kind: "removed", old_line: null, new_line: null, content: c });
  for (const c of replacement.replace(/\n$/, "").split("\n")) out.push({ kind: "added", old_line: null, new_line: null, content: c });
  return out;
}
