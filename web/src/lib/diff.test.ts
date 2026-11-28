import { describe, expect, it } from "vitest";
import type { DiffLine, FileDiff } from "@/api/types";
import { anchorFindings, buildSplitRows, buildUnifiedRows, commentableLines, computeGaps, gapToLines, hunkHeaderText, pairLines, segmentHunk } from "./diff";
import { diff as fixtureDiff, findings } from "@/dev/fixtures";

const ctx = (o: number, n: number, c = `l${n}`): DiffLine => ({ kind: "context", old_line: o, new_line: n, content: c });
const add = (n: number, c = `a${n}`): DiffLine => ({ kind: "added", old_line: null, new_line: n, content: c });
const del = (o: number, c = `d${o}`): DiffLine => ({ kind: "removed", old_line: o, new_line: null, content: c });

const file: FileDiff = {
  path: "src/x.rs",
  old_path: null,
  change: "modified",
  is_binary: false,
  additions: 2,
  deletions: 1,
  hunks: [
    { old_start: 10, old_lines: 4, new_start: 10, new_lines: 5, header: "fn foo()", lines: [ctx(10, 10), del(11), add(11), add(12), ctx(12, 13), ctx(13, 14)] },
    { old_start: 30, old_lines: 2, new_start: 31, new_lines: 2, header: "", lines: [ctx(30, 31), ctx(31, 32)] },
  ],
};

describe("diff line mapping", () => {
  it("formats hunk headers", () => {
    expect(hunkHeaderText(file.hunks[0]!)).toBe("@@ -10,4 +10,5 @@ fn foo()");
    expect(hunkHeaderText({ ...file.hunks[0]!, header: "@@ -1 +1 @@ x" })).toBe("@@ -1 +1 @@ x");
  });

  it("unified rows keep old/new numbers in order", () => {
    const rows = buildUnifiedRows(file);
    const lines = rows.filter((r) => r.kind === "line").map((r) => (r.kind === "line" ? [r.line.old_line, r.line.new_line] : null));
    expect(lines).toEqual([[10, 10], [11, null], [null, 11], [null, 12], [12, 13], [13, 14], [30, 31], [31, 32]]);
    expect(rows.filter((r) => r.kind === "hunk")).toHaveLength(2);
  });

  it("computes gaps before and between hunks with the right offset", () => {
    const gaps = computeGaps(file);
    expect(gaps).toEqual([
      { id: "g0", beforeHunk: 0, newStart: 1, newEnd: 9, offset: 0 },
      { id: "g1", beforeHunk: 1, newStart: 15, newEnd: 30, offset: 1 },
    ]);
    const head = Array.from({ length: 40 }, (_, i) => `line ${i + 1}`);
    const revealed = gapToLines(gaps[1]!, head);
    expect(revealed[0]).toEqual({ kind: "context", old_line: 14, new_line: 15, content: "line 15" });
    expect(revealed.at(-1)).toEqual({ kind: "context", old_line: 29, new_line: 30, content: "line 30" });
  });

  it("replaces a gap row with revealed lines", () => {
    const head = Array.from({ length: 40 }, (_, i) => `line ${i + 1}`);
    const g = computeGaps(file)[1]!;
    const rows = buildUnifiedRows(file, { gapLines: { g1: gapToLines(g, head) } });
    expect(rows.some((r) => r.kind === "gap" && r.gap.id === "g1")).toBe(false);
    expect(rows.filter((r) => r.kind === "line" && r.expanded)).toHaveLength(16);
  });

  it("collapses long context runs and expands on request", () => {
    const lines = [add(1), ...Array.from({ length: 12 }, (_, i) => ctx(i + 1, i + 2)), add(14)];
    const segs = segmentHunk(lines, 0, { context: 3, minCollapse: 8 });
    const col = segs.find((s) => s.type === "collapsed");
    expect(col).toMatchObject({ type: "collapsed", count: 6 });
    const expanded = segmentHunk(lines, 0, { expanded: new Set([(col as { id: string }).id]) });
    expect(expanded.some((s) => s.type === "collapsed")).toBe(false);
  });

  it("pairs removed/added runs side by side for split view", () => {
    expect(pairLines([ctx(1, 1), del(2), del(3), add(2), ctx(4, 3)]).map((p) => [p.left?.old_line ?? null, p.right?.new_line ?? null])).toEqual([[1, 1], [2, 2], [3, null], [4, 3]]);
    const split = buildSplitRows(file).filter((r) => r.kind === "pair");
    expect(split.map((r) => (r.kind === "pair" ? [r.left?.old_line ?? null, r.right?.new_line ?? null] : null))).toEqual([[10, 10], [11, 11], [null, 12], [12, 13], [13, 14], [30, 31], [31, 32]]);
  });

  it("handles pure-deletion hunks in gap computation", () => {
    const f: FileDiff = { ...file, hunks: [{ old_start: 5, old_lines: 1, new_start: 4, new_lines: 0, header: "", lines: [del(5)] }, { old_start: 20, old_lines: 1, new_start: 19, new_lines: 1, header: "", lines: [ctx(20, 19)] }] };
    expect(computeGaps(f)).toEqual([
      { id: "g0", beforeHunk: 0, newStart: 1, newEnd: 4, offset: -1 },
      { id: "g1", beforeHunk: 1, newStart: 5, newEnd: 18, offset: -1 },
    ]);
  });
});

describe("finding anchoring", () => {
  const F = (start: number, end: number, path = "src/x.rs") => ({ id: `${start}-${end}`, location: { path, lines: { start, end } } });

  it("never anchors on removed-only lines", () => {
    expect([...commentableLines(file)].sort((a, b) => a - b)).toEqual([10, 11, 12, 13, 14, 31, 32]);
  });

  it("anchors to the end line when commentable", () => {
    const a = anchorFindings(file, [F(11, 12)]);
    expect([...a.byLine.keys()]).toEqual([12]);
  });

  it("falls back to the last commentable line in range", () => {
    const a = anchorFindings(file, [F(13, 20)]);
    expect(a.byLine.get(14)?.map((f) => f.id)).toEqual(["13-20"]);
  });

  it("reports findings outside the diff as unanchored and ignores other files", () => {
    const a = anchorFindings(file, [F(50, 52), F(11, 11, "other.rs")]);
    expect(a.unanchored.map((f) => f.id)).toEqual(["50-52"]);
    expect(a.byLine.size).toBe(0);
  });

  it("anchors fixture findings onto their added lines", () => {
    const users = fixtureDiff.files[0]!;
    const a = anchorFindings(users, findings);
    expect(a.byLine.get(7)?.[0]?.title).toMatch(/SQL injection/);
    expect(a.byLine.get(19)?.[0]?.category).toBe("error_handling");
    expect(a.unanchored).toHaveLength(0);
  });
});
