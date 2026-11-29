import { ChevronDown, ChevronRight, Scissors } from "lucide-react";
import { useState } from "react";
import type { PrSizeReport, SizeBucket, SplitPart } from "@/api/types";
import { cn } from "@/lib/format";
import { BUCKET_RANGE, dependsLabel, gtSplitCommand, inlineCodeSegments, sizeSummary, splitCommands } from "@/lib/prSize";
import { CopyButton, Tooltip } from "./ui";

const BUCKET_TONE: Record<SizeBucket, string> = {
  XS: "bg-accent/10 text-accent border-accent/30",
  S: "bg-accent/10 text-accent border-accent/30",
  M: "bg-sev-low/10 text-sev-low border-sev-low/30",
  L: "bg-sev-medium/10 text-sev-medium border-sev-medium/40",
  XL: "bg-sev-high/10 text-sev-high border-sev-high/40",
};

export const SMALL_PR_ADVICE = "Smaller PRs get faster, better reviews: under ~200 changed lines merge much faster, and ~50 is the sweet spot.";

/** Renders `inline code` spans in split-part titles such as "`src/api`". */
export function InlineCodeText({ text }: { text: string }) {
  return (
    <>
      {inlineCodeSegments(text).map((s, i) => (s.code ? <code key={i} className="rounded bg-muted px-1 font-mono text-[0.92em]">{s.text}</code> : <span key={i}>{s.text}</span>))}
    </>
  );
}

export interface PrSizeBadgeProps {
  report: Pick<PrSizeReport, "lines" | "files" | "bucket" | "additions" | "deletions"> & Partial<Pick<PrSizeReport, "excluded_files" | "large">>;
  /** Counted from the PR's raw diff rather than the review's size report. */
  estimated?: boolean;
  className?: string;
}

/** "L | 688 lines · 13 files" */
export function PrSizeBadge({ report: r, estimated, className }: PrSizeBadgeProps) {
  const summary = sizeSummary(r);
  const tip = (
    <div className="space-y-1">
      <div>
        <b>{r.bucket}</b> ({BUCKET_RANGE[r.bucket]}): <span className="text-accent">+{r.additions.toLocaleString("en-US")}</span> <span className="text-sev-critical">−{r.deletions.toLocaleString("en-US")}</span> in {r.files.toLocaleString("en-US")} file{r.files === 1 ? "" : "s"}
        {r.excluded_files ? `, ${r.excluded_files} excluded (lock, generated or ignored files)` : ""}.
      </div>
      {estimated && <div className="text-fg-muted">From the pull request's raw diff, including lock and generated files.</div>}
      <div className="text-fg-muted">{SMALL_PR_ADVICE}</div>
    </div>
  );
  return (
    <Tooltip content={tip}>
      <span tabIndex={0} aria-label={`Size ${r.bucket}: ${summary}${estimated ? " (estimated)" : ""}`} className={cn("inline-flex h-5 shrink-0 items-stretch overflow-hidden rounded border text-2xs font-medium whitespace-nowrap", BUCKET_TONE[r.bucket], className)}>
        <span className="flex items-center px-1.5 font-semibold">{r.bucket}</span>
        <span className="flex items-center border-l bg-panel/70 px-1.5 tabular-nums text-fg-muted" style={{ borderLeftColor: "inherit" }}>
          {estimated ? "~" : ""}
          {summary}
        </span>
      </span>
    </Tooltip>
  );
}

function SplitPartItem({ part, index, isLast }: { part: SplitPart; index: number; isLast: boolean }) {
  const [open, setOpen] = useState(false);
  const deps = dependsLabel(part);
  const cmd = gtSplitCommand(part);
  return (
    <li className="flex gap-3 px-3 py-2.5" aria-label={`Part ${index + 1}`}>
      <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full border border-border bg-subtle text-2xs font-semibold tabular-nums text-fg-muted">{index + 1}</span>
      <div className="min-w-0 flex-1 space-y-1.5">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm">
          <span className="font-medium"><InlineCodeText text={part.title} /></span>
          <span className="text-xs tabular-nums text-fg-muted">{part.lines.toLocaleString("en-US")} lines</span>
          {deps && <span className="rounded bg-muted px-1.5 text-2xs text-fg-muted">{deps}</span>}
        </div>
        <button className="flex items-center gap-1 text-xs text-fg-muted hover:text-fg" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
          {part.files.length} file{part.files.length === 1 ? "" : "s"}
        </button>
        {open && (
          <ul className="ml-4 space-y-0.5">
            {part.files.map((f) => <li key={f} className="font-mono text-xs text-fg-muted break-all">{f}</li>)}
          </ul>
        )}
        {isLast ? (
          <p className="text-2xs text-fg-subtle">What remains on the branch after the splits above.</p>
        ) : part.pathspecs.length > 0 ? (
          <div className="flex items-center gap-1 rounded border border-border bg-subtle pl-2.5">
            <code className="min-w-0 flex-1 overflow-x-auto whitespace-pre py-1 font-mono text-xs">{cmd}</code>
            <CopyButton text={cmd} />
          </div>
        ) : null}
      </div>
    </li>
  );
}

/** Graphite-style "keep PRs small" note with the suggested split, shown when `report.large`. */
export function LargePrCallout({ report }: { report: PrSizeReport }) {
  const cmds = splitCommands(report.split);
  return (
    <section aria-labelledby="large-pr-title" className="rounded-md border border-sev-medium/40 bg-sev-medium/5">
      <div className="flex items-start gap-3 px-4 py-3">
        <Scissors className="mt-0.5 h-4 w-4 shrink-0 text-sev-medium" />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h2 id="large-pr-title" className="text-sm font-semibold">Large pull request</h2>
            <PrSizeBadge report={report} />
          </div>
          <p className="mt-1 text-sm text-fg-muted">
            {report.lines.toLocaleString("en-US")} changed lines across {report.files} files
            {report.excluded_files ? ` (${report.excluded_files} lock, generated or ignored files not counted)` : ""}. {SMALL_PR_ADVICE}
          </p>
        </div>
      </div>
      {report.split.length > 1 && (
        <div className="border-t border-sev-medium/20">
          <div className="flex items-center gap-2 px-4 pt-2.5">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-fg-subtle">Suggested split · {report.split.length} PRs, merge in this order</h3>
            {cmds.length > 1 && <span className="ml-auto"><CopyButton text={cmds.join("\n")} label="Copy all commands" /></span>}
          </div>
          <ol className="divide-y divide-border">
            {report.split.map((p, i) => <SplitPartItem key={i} part={p} index={i} isLast={i === report.split.length - 1} />)}
          </ol>
          <p className="px-4 pb-3 pt-1 text-2xs text-fg-subtle">
            Run the <a className="underline hover:text-fg" href="https://graphite.com/docs/squash-fold-split" target="_blank" rel="noreferrer">Graphite CLI</a> commands from the top of the branch: each one moves the matched files into a new parent branch, giving a stack you review and merge in order.
          </p>
        </div>
      )}
    </section>
  );
}
