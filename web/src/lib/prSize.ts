import type { PrSizeReport, SizeBucket, SplitPart } from "@/api/types";

/** Same thresholds as `SizeBucket::for_lines` in mantis-core (pr_size.rs). */
export function sizeBucket(lines: number): SizeBucket {
  if (lines <= 50) return "XS";
  if (lines <= 200) return "S";
  if (lines <= 500) return "M";
  if (lines <= 1000) return "L";
  return "XL";
}

export const BUCKET_RANGE: Record<SizeBucket, string> = {
  XS: "≤ 50 lines",
  S: "51–200 lines",
  M: "201–500 lines",
  L: "501–1,000 lines",
  XL: "over 1,000 lines",
};

const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** "688 lines · 13 files" */
export function sizeSummary(r: Pick<PrSizeReport, "lines" | "files">): string {
  return `${plural(r.lines, "line")} · ${plural(r.files, "file")}`;
}

/**
 * Quotes a pathspec for a POSIX shell in single quotes, so nothing in it is expanded
 * (`$(…)`, backticks, globs). Same output as the server's `PrSizeReport::gt_command`.
 */
export function shellSingleQuote(s: string): string {
  return `'${s.replace(/'/g, "'\\''")}'`;
}

/** `gt split --by-file 'src/billing/**' --by-file 'Cargo.toml'` for one part. */
export function gtSplitCommand(part: Pick<SplitPart, "pathspecs">): string {
  return ["gt split", ...part.pathspecs.map((p) => `--by-file ${shellSingleQuote(p)}`)].join(" ");
}

/**
 * Commands for every part except the last: split each part off from the top of the
 * branch in order; what remains on the branch is the last part.
 */
export function splitCommands(split: readonly SplitPart[]): string[] {
  return split.slice(0, -1).filter((p) => p.pathspecs.length > 0).map(gtSplitCommand);
}

/** "builds on #1, #2" (depends_on holds 0-based part indices). Empty when independent. */
export function dependsLabel(part: Pick<SplitPart, "depends_on">): string {
  if (!part.depends_on.length) return "";
  return `builds on ${[...part.depends_on].sort((a, b) => a - b).map((d) => `#${d + 1}`).join(", ")}`;
}

/** Splits text on `inline code` spans so titles such as "`src/api`" render as code. */
export function inlineCodeSegments(text: string): Array<{ code: boolean; text: string }> {
  const out: Array<{ code: boolean; text: string }> = [];
  const re = /`([^`]+)`/g;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push({ code: false, text: text.slice(last, m.index) });
    out.push({ code: true, text: m[1]! });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ code: false, text: text.slice(last) });
  return out;
}

/** A size report for a PR row that has only raw counts (includes lock/generated files). */
export function estimateFromCounts(additions: number, deletions: number, files: number): Pick<PrSizeReport, "lines" | "files" | "bucket" | "additions" | "deletions"> {
  const lines = additions + deletions;
  return { lines, additions, deletions, files, bucket: sizeBucket(lines) };
}
