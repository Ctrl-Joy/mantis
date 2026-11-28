import { CheckCircle2, ExternalLink, Github, XCircle } from "lucide-react";
import { useIntegrations } from "@/api/hooks";
import { StatusPill, TimeAgo } from "@/components/domain";
import { Badge, CopyButton, EmptyState, ErrorState, Page, PageHeader, Panel, SkeletonRows, Tooltip } from "@/components/ui";

function Check({ ok, label }: { ok: boolean | undefined; label: string }) {
  return (
    <div className="flex items-center gap-2 text-sm">
      {ok ? <CheckCircle2 className="h-4 w-4 text-accent" /> : <XCircle className="h-4 w-4 text-fg-subtle" />}
      <span className={ok ? "" : "text-fg-muted"}>{label}</span>
    </div>
  );
}

export function IntegrationsPage() {
  const q = useIntegrations();
  const gh = q.data?.github;
  return (
    <>
      <PageHeader title="Integrations" subtitle="Code hosts MANTIS reviews pull requests on" />
      <Page>
        {q.isLoading ? (
          <Panel><SkeletonRows rows={4} cols={2} /></Panel>
        ) : q.error ? (
          <ErrorState error={q.error} onRetry={() => q.refetch()} />
        ) : (
          <>
            <Panel
              title={<span className="inline-flex items-center gap-2"><Github className="h-4 w-4" />GitHub App</span>}
              actions={gh?.configured ? <Badge tone="accent">Configured</Badge> : <Badge tone="neutral">Not configured</Badge>}
            >
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-6 p-4">
                <div className="space-y-2">
                  <Check ok={gh?.configured} label="App credentials (GITHUB_APP_ID + private key)" />
                  <Check ok={q.data?.webhook_secret_configured} label="Webhook secret (GITHUB_WEBHOOK_SECRET)" />
                  <Check ok={gh?.oauth_configured} label="OAuth sign-in (GITHUB_CLIENT_ID / SECRET)" />
                  {gh?.app_slug && <div className="pt-1 text-xs text-fg-muted">App: <span className="font-mono">{gh.app_slug}</span>{gh.app_id ? ` · id ${gh.app_id}` : ""}</div>}
                  {gh?.install_url && (
                    <a href={gh.install_url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 pt-1 text-sm text-accent hover:underline">
                      Install on an account <ExternalLink className="h-3.5 w-3.5" />
                    </a>
                  )}
                  {!gh?.configured && <p className="pt-2 text-xs text-fg-muted">Create a GitHub App with Pull requests (read/write), Contents (read), Checks (write) and Issues (read/write) permissions, subscribe it to pull_request and issue_comment events, then set the variables above on the server.</p>}
                </div>
                <div>
                  <div className="label">Webhook URL</div>
                  <div className="flex items-center gap-1 rounded border border-border bg-subtle pl-2.5">
                    <code className="flex-1 truncate py-1.5 font-mono text-xs">{q.data?.webhook_url}</code>
                    {q.data?.webhook_url && <CopyButton text={q.data.webhook_url} />}
                  </div>
                  <p className="mt-1 text-xs text-fg-subtle">Set this as the GitHub App’s webhook URL. Deliveries are HMAC-verified and idempotent on X-GitHub-Delivery.</p>
                </div>
              </div>
              <div className="border-t border-border">
                <div className="px-4 pt-3 pb-1 text-xs font-semibold text-fg-muted">Installations</div>
                {gh?.installations.length ? (
                  <table className="table-base">
                    <thead><tr><th>Account</th><th className="w-32">Installation</th><th className="w-28">Repositories</th><th className="w-28">Status</th><th className="w-28">Added</th></tr></thead>
                    <tbody>
                      {gh.installations.map((i) => (
                        <tr key={i.id}>
                          <td className="font-medium">{i.account ?? "—"}</td>
                          <td className="font-mono text-xs text-fg-muted">{i.external_id ?? "—"}</td>
                          <td className="text-xs tabular-nums">{i.repositories?.length ?? "—"}</td>
                          <td><StatusPill status={i.status === "active" ? "ready" : i.status} /></td>
                          <td className="text-xs"><TimeAgo iso={i.created_at} /></td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                ) : (
                  <EmptyState title="No installations" description="Install the GitHub App on a user or organization to make its repositories available." />
                )}
              </div>
            </Panel>
            <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
              {["GitLab", "Bitbucket"].map((p) => (
                <Panel key={p} title={p} actions={<Badge tone="neutral">Not yet supported</Badge>} className="opacity-70">
                  <div className="p-4 text-xs text-fg-muted">
                    The {p} provider exists behind MANTIS’s SCM interface but is not implemented yet. Repositories on {p} can still be reviewed by cloning them locally and connecting the local path.
                    <div className="mt-3">
                      <Tooltip content={`${p} support is not implemented yet`}>
                        <span><button disabled className="h-7 rounded border border-border px-2 text-xs text-fg-subtle">Connect {p}</button></span>
                      </Tooltip>
                    </div>
                  </div>
                </Panel>
              ))}
            </div>
          </>
        )}
      </Page>
    </>
  );
}
