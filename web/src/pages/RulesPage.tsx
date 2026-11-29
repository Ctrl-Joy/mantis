import { Brain, Pencil, Plus, Scale, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { useCreateRule, useDeleteRule, useRepos, useRules, useUpdateRule } from "@/api/hooks";
import type { Rule, RuleInput, Severity } from "@/api/types";
import { SEVERITIES } from "@/api/types";
import { SeverityBadge } from "@/components/domain";
import { Badge, Button, ConfirmDialog, Dialog, EmptyState, ErrorState, Field, IconButton, InlineError, Input, Page, PageHeader, Panel, Select, SkeletonRows, Switch, Textarea, Tooltip } from "@/components/ui";
import { SEVERITY_LABEL } from "@/lib/severity";
import { formatNumber } from "@/lib/format";

const ORIGIN_TIP: Record<string, string> = {
  user: "Created in the dashboard",
  config_file: "From mantis.json / .mantis/config.json in the repository",
  instruction_file: "Extracted from an instruction file (AGENTS.md, CONTRIBUTING.md, …)",
  learned: "Learned: recorded from an “@mantis remember …” comment on a pull request",
};

export function RulesPage() {
  const [params, setParams] = useSearchParams();
  const repoFilter = params.get("repo") ?? "";
  const repos = useRepos();
  const rules = useRules(repoFilter || undefined);
  const update = useUpdateRule();
  const del = useDeleteRule();
  const [editing, setEditing] = useState<Rule | "new" | null>(null);
  const [deleting, setDeleting] = useState<Rule | null>(null);
  const repoName = (id: string | null) => {
    if (!id) return null;
    const r = repos.data?.find((x) => x.id === id);
    return r ? `${r.owner}/${r.name}` : id.slice(0, 8);
  };

  return (
    <>
      <PageHeader
        title="Rules"
        subtitle={<>Natural-language review rules enforced by the Code Quality agent, scoped by glob. Comment <code className="font-mono">@mantis remember …</code> on a pull request to add a learned rule.</>}
        actions={<Button variant="primary" icon={<Plus className="h-4 w-4" />} onClick={() => setEditing("new")}>New rule</Button>}
      />
      <Page>
        <div className="flex items-center gap-2">
          <Select aria-label="Repository" className="w-64" value={repoFilter} onChange={(e) => setParams(e.target.value ? { repo: e.target.value } : {}, { replace: true })}>
            <option value="">All rules</option>
            {repos.data?.map((r) => <option key={r.id} value={r.id}>{r.owner}/{r.name} (+ org-wide)</option>)}
          </Select>
          <InlineError error={update.error} />
        </div>
        <Panel>
          {rules.isLoading ? (
            <SkeletonRows rows={5} cols={5} />
          ) : rules.error ? (
            <div className="p-3"><ErrorState error={rules.error} onRetry={() => rules.refetch()} /></div>
          ) : rules.data!.length === 0 ? (
            <EmptyState
              icon={<Scale className="h-6 w-6" />}
              title="No rules yet"
              description="Write rules the way you would explain them to a reviewer, e.g. “All database access must go through the repository layer.” Scope them with globs like src/db/**."
              action={<Button variant="primary" icon={<Plus className="h-4 w-4" />} onClick={() => setEditing("new")}>New rule</Button>}
            />
          ) : (
            <table className="table-base">
              <thead>
                <tr>
                  <th className="w-14">On</th>
                  <th>Rule</th>
                  <th className="w-[200px]">Scope</th>
                  <th className="w-24">Severity</th>
                  <th className="w-44">Applies to</th>
                  <th className="w-28">Origin</th>
                  <th className="w-16 text-right">Hits</th>
                  <th className="w-20" />
                </tr>
              </thead>
              <tbody>
                {rules.data!.map((r) => (
                  <tr key={r.id}>
                    <td><Switch checked={r.enabled} label={r.enabled ? "Disable rule" : "Enable rule"} disabled={update.isPending && update.variables?.id === r.id} onChange={(v) => update.mutate({ id: r.id, enabled: v })} /></td>
                    <td className="py-2 text-sm">{r.text}</td>
                    <td>
                      {r.scope.length ? (
                        <div className="flex flex-wrap gap-1">{r.scope.map((s) => <Badge key={s} tone="outline" mono>{s}</Badge>)}</div>
                      ) : (
                        <span className="text-xs text-fg-subtle">whole repo</span>
                      )}
                    </td>
                    <td><SeverityBadge severity={r.severity} /></td>
                    <td className="text-xs">{r.repo_id ? <span className="font-mono">{repoName(r.repo_id)}</span> : <Badge tone="neutral">Org-wide</Badge>}</td>
                    <td>
                      <Tooltip content={ORIGIN_TIP[r.origin] ?? r.origin}>
                        {r.origin === "learned" ? (
                          <span tabIndex={0}><Badge tone="accent"><Brain className="h-3 w-3" />learned</Badge></span>
                        ) : (
                          <span className="text-xs text-fg-muted">{r.origin.replace(/_/g, " ")}</span>
                        )}
                      </Tooltip>
                    </td>
                    <td className="text-right text-xs tabular-nums">{formatNumber(r.hits)}</td>
                    <td className="text-right whitespace-nowrap">
                      <IconButton label="Edit rule" size="sm" onClick={() => setEditing(r)}><Pencil className="h-3.5 w-3.5" /></IconButton>
                      <IconButton label="Delete rule" size="sm" onClick={() => setDeleting(r)}><Trash2 className="h-3.5 w-3.5" /></IconButton>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Panel>
      </Page>
      {editing && <RuleDialog rule={editing === "new" ? null : editing} defaultRepo={repoFilter || null} onClose={() => setEditing(null)} />}
      <ConfirmDialog
        open={!!deleting}
        onOpenChange={(o) => { if (!o) { setDeleting(null); del.reset(); } }}
        title="Delete rule"
        danger
        confirmLabel="Delete"
        loading={del.isPending}
        error={del.error}
        description={<>Delete “{deleting?.text}”? Future reviews will no longer enforce it.</>}
        onConfirm={() => deleting && del.mutate(deleting.id, { onSuccess: () => setDeleting(null) })}
      />
    </>
  );
}

function RuleDialog({ rule, defaultRepo, onClose }: { rule: Rule | null; defaultRepo: string | null; onClose: () => void }) {
  const repos = useRepos();
  const create = useCreateRule();
  const update = useUpdateRule();
  const [form, setForm] = useState<RuleInput>({
    text: rule?.text ?? "",
    scope: rule?.scope ?? [],
    severity: rule?.severity ?? "medium",
    enabled: rule?.enabled ?? true,
    repo_id: rule ? rule.repo_id : defaultRepo,
  });
  const [scopeText, setScopeText] = useState((rule?.scope ?? []).join(", "));
  useEffect(() => setForm((f) => ({ ...f, scope: scopeText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean) })), [scopeText]);
  const m = rule ? update : create;

  const submit = () => {
    if (!form.text.trim()) return;
    if (rule) update.mutate({ id: rule.id, ...form }, { onSuccess: onClose });
    else create.mutate(form, { onSuccess: onClose });
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={rule ? "Edit rule" : "New rule"}
      footer={
        <>
          <InlineError error={m.error} />
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={m.isPending} disabled={!form.text.trim()} onClick={submit}>{rule ? "Save" : "Create rule"}</Button>
        </>
      }
    >
      <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); submit(); }}>
        <Field label="Rule" htmlFor="rule-text" hint="Plain language. Be specific about what is wrong and what to do instead.">
          <Textarea id="rule-text" autoFocus rows={3} value={form.text} onChange={(e) => setForm({ ...form, text: e.target.value })} placeholder="Never log request bodies; they may contain credentials." />
        </Field>
        <Field label="Scope (globs)" htmlFor="rule-scope" hint="Comma-separated. Empty means the whole repository.">
          <Input id="rule-scope" className="font-mono text-xs" value={scopeText} onChange={(e) => setScopeText(e.target.value)} placeholder="src/api/**, **/*.handler.ts" />
        </Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Severity" htmlFor="rule-sev">
            <Select id="rule-sev" value={form.severity} onChange={(e) => setForm({ ...form, severity: e.target.value as Severity })}>
              {SEVERITIES.map((s) => <option key={s} value={s}>{SEVERITY_LABEL[s]}</option>)}
            </Select>
          </Field>
          <Field label="Applies to" htmlFor="rule-repo">
            <Select id="rule-repo" value={form.repo_id ?? ""} onChange={(e) => setForm({ ...form, repo_id: e.target.value || null })}>
              <option value="">Org-wide (all repositories)</option>
              {repos.data?.map((r) => <option key={r.id} value={r.id}>{r.owner}/{r.name}</option>)}
            </Select>
          </Field>
        </div>
        <label className="flex items-center gap-2 text-sm">
          <Switch checked={form.enabled} onChange={(v) => setForm({ ...form, enabled: v })} label="Enabled" />
          Enabled
        </label>
      </form>
    </Dialog>
  );
}
