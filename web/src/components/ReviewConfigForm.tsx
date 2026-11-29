import { useEffect, useMemo, useState } from "react";
import type { AgentKind, ReviewConfig, ReviewProfile, Severity, Strictness } from "@/api/types";
import { AGENT_KINDS, DEFAULT_REVIEW_CONFIG as DEFAULTS, REVIEW_PROFILES, SEVERITIES } from "@/api/types";
import { Badge, Button, Field, InlineError, Input, Select, Switch, Textarea } from "./ui";
import { cn } from "@/lib/format";

const AGENT_INFO: Record<AgentKind, string> = {
  logic: "Wrong conditions, null handling, error handling, off-by-one, edge cases",
  security: "Injection, secrets, authn/z, insecure config, vulnerable dependencies",
  performance: "N+1 queries, quadratic loops, blocking calls in async code",
  architecture: "Layering violations, import cycles, public contract changes",
  testing: "Coverage gaps, generated tests, sandboxed runtime validation",
  regression: "Changes that break callers and dependents",
  quality: "Custom rules, conventions, duplication, dead code",
};

const STRICTNESS_INFO: Record<Strictness, string> = {
  low: "Only high-confidence Medium+ findings",
  medium: "Balanced (default)",
  high: "Everything that passes validation, including Low/Info",
};

/** CodeRabbit-style review profiles: what earns an inline comment. */
export const PROFILE_INFO: Record<ReviewProfile, { label: string; hint: string }> = {
  quiet: { label: "Quiet", hint: "Inline only Critical/High; everything else in a collapsed section" },
  chill: { label: "Chill", hint: "Critical/High/Medium inline (default)" },
  assertive: { label: "Assertive", hint: "Every severity inline" },
};

function diff(a: ReviewConfig, b: ReviewConfig): Partial<ReviewConfig> {
  const out: Partial<ReviewConfig> = {};
  for (const k of Object.keys(b) as Array<keyof ReviewConfig>) {
    if (JSON.stringify(a[k]) !== JSON.stringify(b[k])) (out as Record<string, unknown>)[k] = b[k];
  }
  return out;
}

export interface ReviewConfigFormProps {
  /** Effective values shown in the form. */
  value: ReviewConfig;
  /** Keys explicitly overridden at this level (repo form only). */
  overridden?: ReadonlySet<keyof ReviewConfig>;
  onSave: (patch: Partial<ReviewConfig>) => void;
  saving?: boolean;
  error?: unknown;
  saved?: boolean;
  disabled?: boolean;
  disabledReason?: string;
}

export function ReviewConfigForm({ value, overridden, onSave, saving, error, saved, disabled, disabledReason }: ReviewConfigFormProps) {
  const [draft, setDraft] = useState<ReviewConfig>(value);
  const [ignoreText, setIgnoreText] = useState(value.ignorePatterns.join("\n"));
  useEffect(() => {
    setDraft(value);
    setIgnoreText(value.ignorePatterns.join("\n"));
  }, [value]);

  const patch = useMemo(() => diff(value, draft), [value, draft]);
  const dirty = Object.keys(patch).length > 0;
  const set = <K extends keyof ReviewConfig>(k: K, v: ReviewConfig[K]) => setDraft((d) => ({ ...d, [k]: v }));
  const Ov = ({ k }: { k: keyof ReviewConfig }) =>
    overridden?.has(k) ? <Badge tone="accent" className="ml-1.5 !h-4 !text-[10px]">repo override</Badge> : null;

  const toggleAgent = (a: AgentKind) =>
    set("enabledAgents", draft.enabledAgents.includes(a) ? draft.enabledAgents.filter((x) => x !== a) : AGENT_KINDS.filter((x) => x === a || draft.enabledAgents.includes(x)));

  return (
    <form
      className="space-y-6"
      onSubmit={(e) => {
        e.preventDefault();
        if (dirty) onSave(patch);
      }}
    >
      <fieldset disabled={disabled} className="space-y-6 disabled:opacity-70">
        <section>
          <h3 id="cfg-profile-label" className="text-xs font-semibold uppercase tracking-wide text-fg-subtle mb-1">
            Review profile <Ov k="profile" />
          </h3>
          <p className="mb-2 text-xs text-fg-muted">How much is posted as inline comments. Strictness and the thresholds below decide what is reported at all; findings that do not earn an inline comment are listed in a collapsed <i>Minor notes</i> section of the summary.</p>
          <div role="radiogroup" aria-labelledby="cfg-profile-label" className="grid grid-cols-1 md:grid-cols-3 gap-2">
            {REVIEW_PROFILES.map((p) => {
              const on = draft.profile === p;
              return (
                <button
                  key={p}
                  type="button"
                  role="radio"
                  aria-checked={on}
                  aria-label={PROFILE_INFO[p].label}
                  aria-describedby={`cfg-profile-${p}`}
                  onClick={() => set("profile", p)}
                  className={cn("flex items-start gap-2.5 rounded border px-3 py-2 text-left transition-colors disabled:cursor-not-allowed", on ? "border-accent bg-accent/5 ring-1 ring-accent/40" : "border-border bg-panel hover:bg-subtle")}
                >
                  <span className={cn("mt-0.5 flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded-full border", on ? "border-accent" : "border-border-strong")}>{on && <span className="h-1.5 w-1.5 rounded-full bg-accent" />}</span>
                  <span className="min-w-0">
                    <span className="block text-sm font-medium">{PROFILE_INFO[p].label}</span>
                    <span id={`cfg-profile-${p}`} className="block text-xs text-fg-muted">{PROFILE_INFO[p].hint}</span>
                  </span>
                </button>
              );
            })}
          </div>
        </section>

        <section className="grid grid-cols-1 lg:grid-cols-3 gap-4">
          <Field label="Strictness" hint={STRICTNESS_INFO[draft.strictness]} htmlFor="cfg-strict">
            <Select id="cfg-strict" value={draft.strictness} onChange={(e) => set("strictness", e.target.value as Strictness)}>
              <option value="low">Low</option>
              <option value="medium">Medium</option>
              <option value="high">High</option>
            </Select>
          </Field>
          <Field label="Minimum severity" hint="Findings below this severity are not posted." htmlFor="cfg-minsev">
            <Select id="cfg-minsev" value={draft.minSeverity} onChange={(e) => set("minSeverity", e.target.value as Severity)}>
              {SEVERITIES.map((s) => (
                <option key={s} value={s}>
                  {s[0]!.toUpperCase() + s.slice(1)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={`Minimum confidence · ${Math.round(draft.minConfidence * 100)}%`} hint="Findings below this confidence are dropped." htmlFor="cfg-minconf">
            <input id="cfg-minconf" type="range" min={0} max={1} step={0.05} value={draft.minConfidence} onChange={(e) => set("minConfidence", Number(e.target.value))} className="w-full accent-[rgb(var(--accent))] h-8" />
          </Field>
          <Field label="Max inline comments" hint="Inline-comment budget, ranked by severity × confidence. Overflow goes to the summary." htmlFor="cfg-max">
            <Input id="cfg-max" type="number" min={0} max={200} value={draft.maxComments} onChange={(e) => set("maxComments", Math.max(0, Number(e.target.value) || 0))} />
          </Field>
          <Field label="Missing tests" hint="“No related tests” is context, rarely the bug: by default it is one line in the summary, not a comment." htmlFor="cfg-missing-tests">
            <Select id="cfg-missing-tests" value={draft.missingTests} onChange={(e) => set("missingTests", e.target.value as ReviewConfig["missingTests"])}>
              <option value="summary">Summary line (default)</option>
              <option value="comments">Comment per file</option>
              <option value="off">Off</option>
            </Select>
          </Field>
        </section>

        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-fg-subtle mb-1">Pull request size</h3>
          <p className="mb-2 text-xs text-fg-muted">Smaller PRs get faster, better reviews. Past either threshold the summary shows a <i>Large pull request</i> note with a suggested split into stacked PRs.</p>
          <div className="grid grid-cols-1 lg:grid-cols-3 gap-4">
            <Field label="Large PR above (lines)" hint={<>Changed lines, not counting lock or generated files. Default 500.<Ov k="largePrLines" /></>} htmlFor="cfg-large-lines">
              <Input id="cfg-large-lines" type="number" min={1} max={100000} value={draft.largePrLines} onChange={(e) => set("largePrLines", Math.max(1, Math.round(Number(e.target.value)) || 1))} />
            </Field>
            <Field label="…or above (files)" hint={<>Changed files. Default 10.<Ov k="largePrFiles" /></>} htmlFor="cfg-large-files">
              <Input id="cfg-large-files" type="number" min={1} max={10000} value={draft.largePrFiles} onChange={(e) => set("largePrFiles", Math.max(1, Math.round(Number(e.target.value)) || 1))} />
            </Field>
            <Field label="Skip review above (lines)" hint={<>Skip the review and ask the author to split the PR. 0 = never skip (default).<Ov k="skipReviewAboveLines" /></>} htmlFor="cfg-skip-lines">
              <Input id="cfg-skip-lines" type="number" min={0} max={1000000} value={draft.skipReviewAboveLines} onChange={(e) => set("skipReviewAboveLines", Math.max(0, Math.round(Number(e.target.value)) || 0))} />
            </Field>
          </div>
        </section>

        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-fg-subtle mb-2">
            Agents <Ov k="enabledAgents" />
          </h3>
          <div className="grid grid-cols-1 xl:grid-cols-2 gap-px bg-border border border-border rounded overflow-hidden">
            {AGENT_KINDS.map((a) => (
              <label key={a} className="flex items-start gap-3 bg-panel px-3 py-2 cursor-pointer hover:bg-subtle">
                <Switch checked={draft.enabledAgents.includes(a)} onChange={() => toggleAgent(a)} label={`${a} agent`} />
                <span className="min-w-0">
                  <span className="block text-sm font-medium capitalize">{a}</span>
                  <span className="block text-xs text-fg-muted">{AGENT_INFO[a]}</span>
                </span>
              </label>
            ))}
          </div>
        </section>

        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-fg-subtle mb-2">Triggers & output</h3>
          <div className="divide-y divide-border border border-border rounded">
            {(
              [
                ["autoReview", "Auto-review new pull requests", "Run a review when a PR is opened."],
                ["triggerOnUpdates", "Re-review on push", "Run again on each push to an open PR."],
                ["reviewDrafts", "Review draft PRs", "Drafts are skipped by default."],
                ["postSummary", "Post summary comment", "Summary, merge score and findings table."],
                ["updateExistingSummary", "Update summary in place", "Edit the previous summary instead of adding a new one."],
                ["includeDiagram", "Include diagram", "Mermaid diagram for multi-file flows."],
                ["fixLinks", "Fix links", "Add “Fix in Cursor” and “Fix in MANTIS” links to inline comments, and “Fix all” to the summary."],
                ["resolveFixedThreads", "Resolve fixed threads", "Resolve MANTIS comment threads on GitHub once a later push fixes the finding."],
                ["autofix", "Allow @mantis fix", "Let maintainers ask MANTIS to commit a finding's fix to the PR branch (GitHub, same-repository branches)."],
                ["runtimeValidation", "Runtime validation", "Run existing/generated tests in the sandbox to confirm High+ findings. Requires Docker on the worker."],
              ] as Array<[keyof ReviewConfig, string, string]>
            ).map(([k, label, hint]) => (
              <div key={k} className="flex items-center justify-between gap-4 px-3 py-2">
                <div className="min-w-0">
                  <div className="text-sm">
                    {label}
                    <Ov k={k} />
                  </div>
                  <div className="text-xs text-fg-muted">{hint}</div>
                </div>
                <Switch checked={!!draft[k]} onChange={(v) => set(k, v as never)} label={label} />
              </div>
            ))}
          </div>
        </section>

        <section className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <Field label="Ignore patterns" hint="One glob per line (gitignore syntax). Ignored files are still indexed for context." htmlFor="cfg-ignore">
            <Textarea
              id="cfg-ignore"
              rows={6}
              className="font-mono text-xs"
              value={ignoreText}
              onChange={(e) => {
                setIgnoreText(e.target.value);
                set("ignorePatterns", e.target.value.split("\n").map((s) => s.trim()).filter(Boolean));
              }}
            />
          </Field>
          <Field label="Inline rules" hint="One natural-language rule per line. For scoped rules with severity, use the Rules page." htmlFor="cfg-rules">
            <Textarea id="cfg-rules" rows={6} className="text-xs" value={draft.rules.join("\n")} onChange={(e) => set("rules", e.target.value.split("\n").filter((s) => s.trim()))} />
          </Field>
        </section>
      </fieldset>

      <div className={cn("sticky bottom-0 flex items-center justify-end gap-3 border-t border-border bg-panel py-3", !dirty && "opacity-90")}>
        {disabledReason && <span className="mr-auto text-xs text-fg-muted">{disabledReason}</span>}
        <InlineError error={error} />
        {saved && !dirty && !error && <span className="text-xs text-accent">Saved</span>}
        {dirty && <span className="text-xs text-fg-muted">{Object.keys(patch).length} unsaved change(s)</span>}
        <Button disabled={!dirty || disabled} onClick={() => { setDraft(value); setIgnoreText(value.ignorePatterns.join("\n")); }}>
          Revert
        </Button>
        <Button type="submit" variant="primary" disabled={!dirty || disabled} loading={saving}>
          Save settings
        </Button>
      </div>
    </form>
  );
}

export function mergeConfig(...layers: Array<Partial<ReviewConfig> | null | undefined>): ReviewConfig {
  const out = { ...DEFAULTS };
  for (const l of layers) if (l) for (const [k, v] of Object.entries(l)) if (v !== undefined && v !== null) (out as Record<string, unknown>)[k] = v;
  return out;
}
