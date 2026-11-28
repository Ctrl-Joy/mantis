import { Bot, KeyRound } from "lucide-react";
import { useMemo } from "react";
import { useAiSettings, useHealth, useMe, useSettings, useUpdateSettings } from "@/api/hooks";
import { mergeConfig, ReviewConfigForm } from "@/components/ReviewConfigForm";
import { Badge, ErrorState, Page, PageHeader, Panel, SkeletonRows } from "@/components/ui";

export function SettingsPage() {
  const me = useMe();
  const settings = useSettings();
  const save = useUpdateSettings();
  const value = useMemo(() => mergeConfig(settings.data), [settings.data]);
  const isAdmin = me.data?.role === "owner" || me.data?.role === "admin";

  return (
    <>
      <PageHeader title="Settings" subtitle="Organization review defaults and AI provider status" />
      <Page className="max-w-[1100px]">
        <Panel title="Review defaults" actions={<span className="text-xs text-fg-muted">Repositories inherit these unless they override them</span>}>
          <div className="px-4 pt-4">
            {settings.isLoading ? (
              <SkeletonRows rows={6} cols={3} />
            ) : settings.error ? (
              <div className="pb-4"><ErrorState error={settings.error} onRetry={() => settings.refetch()} /></div>
            ) : (
              <ReviewConfigForm
                value={value}
                onSave={(p) => save.mutate(p)}
                saving={save.isPending}
                error={save.error}
                saved={save.isSuccess}
                disabled={!isAdmin}
                disabledReason={isAdmin ? undefined : "Only owners and admins can change organization defaults."}
              />
            )}
          </div>
        </Panel>
        <AiProvidersPanel />
        <HealthPanel />
      </Page>
    </>
  );
}

function AiProvidersPanel() {
  const ai = useAiSettings();
  const real = ai.data?.providers.filter((p) => p.id !== "mock" && p.configured) ?? [];
  return (
    <Panel id="ai" title={<span className="inline-flex items-center gap-2"><Bot className="h-4 w-4" />AI providers</span>} actions={ai.isSuccess && (real.length ? <Badge tone="accent">{real.length} configured</Badge> : <Badge tone="medium">Mock only</Badge>)}>
      <div className="flex items-start gap-2 border-b border-border bg-subtle px-4 py-2.5 text-xs text-fg-muted">
        <KeyRound className="mt-0.5 h-3.5 w-3.5 shrink-0" />
        <span>
          API keys are configured on the server through environment variables (e.g. <code className="font-mono">ANTHROPIC_API_KEY</code>, <code className="font-mono">GEMINI_API_KEY</code>) and role routing in <code className="font-mono">ai-routing.toml</code>. Keys are never sent to the browser or shown here. Roles whose chain has no configured provider fall back to the deterministic mock, and the review is labelled “Mock AI”.
        </span>
      </div>
      {ai.isLoading ? (
        <SkeletonRows rows={3} cols={4} />
      ) : ai.error ? (
        <div className="p-3"><ErrorState error={ai.error} /></div>
      ) : (
        <div className="grid grid-cols-1 xl:grid-cols-2 divide-y xl:divide-y-0 xl:divide-x divide-border">
          <table className="table-base">
            <thead><tr><th>Provider</th><th className="w-24">Configured</th><th>Models</th></tr></thead>
            <tbody>
              {ai.data!.providers.map((p) => (
                <tr key={p.id}>
                  <td>
                    <div className="font-medium">{p.name ?? p.id}</div>
                    {p.env_var && <div className="font-mono text-2xs text-fg-subtle">{p.env_var}</div>}
                  </td>
                  <td>{p.configured ? <Badge tone="accent">yes</Badge> : <Badge tone="neutral">no</Badge>}</td>
                  <td className="py-1.5"><div className="flex flex-wrap gap-1">{p.models.map((m) => <Badge key={m} tone="outline" mono>{m}</Badge>)}{!p.models.length && <span className="text-xs text-fg-subtle">—</span>}</div></td>
                </tr>
              ))}
            </tbody>
          </table>
          <table className="table-base">
            <thead><tr><th className="w-28">Role</th><th>Routing chain</th><th className="w-40">Effective</th></tr></thead>
            <tbody>
              {ai.data!.roles.map((r) => (
                <tr key={r.role}>
                  <td className="font-mono text-xs">{r.role}</td>
                  <td className="py-1.5 text-2xs font-mono text-fg-muted">{r.chain.map((c) => `${c.provider}:${c.model}`).join(" → ") || "—"}</td>
                  <td>{r.effective_provider === "mock" || r.effective_provider.startsWith("mock") ? <Badge tone="medium">mock</Badge> : <Badge tone="outline" mono>{r.effective_provider}{r.effective_model ? `:${r.effective_model}` : ""}</Badge>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}

function HealthPanel() {
  const h = useHealth();
  const fmt = (v: unknown) => (v === true || v === "ok" || v === "up" ? <Badge tone="accent">ok</Badge> : v === undefined ? <span className="text-xs text-fg-subtle">—</span> : <Badge tone="high">{String(v === false ? "down" : v)}</Badge>);
  return (
    <Panel title="Server health">
      {h.isLoading ? <SkeletonRows rows={1} cols={4} /> : h.error ? <div className="p-3"><ErrorState error={h.error} compact /></div> : (
        <div className="grid grid-cols-4 divide-x divide-border">
          {(["status", "db", "redis", "docker"] as const).map((k) => (
            <div key={k} className="px-4 py-3">
              <div className="text-xs text-fg-muted capitalize">{k === "docker" ? "Docker (sandbox)" : k}</div>
              <div className="mt-1">{fmt(h.data?.[k])}</div>
            </div>
          ))}
        </div>
      )}
      {h.data && h.data.docker !== undefined && h.data.docker !== true && h.data.docker !== "ok" && (
        <div className="border-t border-border px-4 py-2 text-xs text-fg-muted">Without Docker, runtime validation runs are recorded as <b>Blocked</b> — never as passed.</div>
      )}
    </Panel>
  );
}
