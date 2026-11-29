import { FolderGit2, Github, HardDrive, Lock, MoreHorizontal, Plus, RefreshCw, Settings, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { useConnectRepo, useDeleteRepo, useIntegrations, useReindex, useRepos } from "@/api/hooks";
import type { Repository } from "@/api/types";
import { Sha, StatusPill, TimeAgo } from "@/components/domain";
import { Badge, Button, ButtonLink, ConfirmDialog, Dialog, EmptyState, ErrorState, Field, IconButton, InlineError, Input, Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger, Page, PageHeader, Panel, SkeletonRows, TabsContent, TabsList, TabsRoot } from "@/components/ui";
import { formatCompact } from "@/lib/format";
import { LANGUAGE_COLOR, LANGUAGE_LABEL, normalizeLanguages } from "@/lib/languages";

export function LanguageBar({ repo, max = 3 }: { repo: Repository; max?: number }) {
  const langs = normalizeLanguages(repo.stats?.languages);
  if (!langs.length) return <span className="text-xs text-fg-subtle">—</span>;
  return (
    <span className="inline-flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
      {langs.slice(0, max).map((l) => (
        <span key={l.language} className="inline-flex items-center gap-1 text-xs text-fg-muted">
          <span className="h-2 w-2 rounded-full" style={{ background: LANGUAGE_COLOR[l.language] ?? LANGUAGE_COLOR.unknown }} />
          {LANGUAGE_LABEL[l.language] ?? l.language}
        </span>
      ))}
      {langs.length > max && <span className="text-2xs text-fg-subtle">+{langs.length - max}</span>}
    </span>
  );
}

export function ReposPage() {
  const repos = useRepos();
  const [params, setParams] = useSearchParams();
  const [connectOpen, setConnectOpen] = useState(params.get("connect") === "1");
  const [removing, setRemoving] = useState<Repository | null>(null);
  const reindex = useReindex();
  const del = useDeleteRepo();
  const nav = useNavigate();

  useEffect(() => {
    if (params.get("connect") === "1") {
      setConnectOpen(true);
      params.delete("connect");
      setParams(params, { replace: true });
    }
  }, [params, setParams]);

  return (
    <>
      <PageHeader
        title="Repositories"
        subtitle="Indexed code graphs used as context for every review"
        actions={<Button variant="primary" icon={<Plus className="h-4 w-4" />} onClick={() => setConnectOpen(true)}>Connect repository</Button>}
      />
      <Page>
        {reindex.error ? <ErrorState error={reindex.error} title="Re-index failed to start" compact /> : null}
        <Panel>
          {repos.isLoading ? (
            <SkeletonRows rows={5} cols={5} />
          ) : repos.error ? (
            <div className="p-3"><ErrorState error={repos.error} onRetry={() => repos.refetch()} /></div>
          ) : repos.data!.length === 0 ? (
            <EmptyState
              icon={<FolderGit2 className="h-6 w-6" />}
              title="No repositories connected"
              description="Connect a local checkout (no GitHub needed) or a repository from your GitHub App installation. MANTIS parses every file into a symbol/import/call graph."
              action={<Button variant="primary" icon={<Plus className="h-4 w-4" />} onClick={() => setConnectOpen(true)}>Connect repository</Button>}
            />
          ) : (
            <table className="table-base">
              <thead>
                <tr>
                  <th>Repository</th>
                  <th className="w-28">Status</th>
                  <th className="w-[220px]">Languages</th>
                  <th className="w-28 text-right">Files · Symbols</th>
                  <th className="w-36">Last indexed</th>
                  <th className="w-12" />
                </tr>
              </thead>
              <tbody>
                {repos.data!.map((r) => (
                  <tr key={r.id}>
                    <td className="max-w-0">
                      <div className="flex items-center gap-2">
                        {r.provider === "github" ? <Github className="h-4 w-4 shrink-0 text-fg-subtle" /> : <HardDrive className="h-4 w-4 shrink-0 text-fg-subtle" />}
                        <Link to={`/repos/${r.id}`} className="truncate font-medium hover:underline">
                          {r.owner}/{r.name}
                        </Link>
                        {r.private && <Lock className="h-3 w-3 text-fg-subtle" aria-label="private" />}
                        <Badge tone="outline" mono>{r.default_branch}</Badge>
                      </div>
                      {r.provider === "local" && <div className="truncate pl-6 font-mono text-2xs text-fg-subtle">{r.clone_url}</div>}
                    </td>
                    <td><StatusPill status={r.status} /></td>
                    <td><LanguageBar repo={r} /></td>
                    <td className="text-right text-xs tabular-nums text-fg-muted">
                      {formatCompact(r.stats?.files)} · {formatCompact(r.stats?.symbols)}
                    </td>
                    <td className="text-xs">
                      {r.last_indexed_at ? (
                        <span className="inline-flex items-center gap-1.5">
                          <TimeAgo iso={r.last_indexed_at} /> <Sha sha={r.last_indexed_sha} />
                        </span>
                      ) : (
                        <span className="text-fg-subtle">never</span>
                      )}
                    </td>
                    <td>
                      <Menu>
                        <MenuTrigger asChild>
                          <IconButton label={`Actions for ${r.owner}/${r.name}`} size="sm">
                            <MoreHorizontal className="h-4 w-4" />
                          </IconButton>
                        </MenuTrigger>
                        <MenuContent>
                          <MenuItem icon={<RefreshCw className="h-3.5 w-3.5" />} disabled={r.status === "indexing"} onSelect={() => reindex.mutate({ id: r.id, mode: "incremental" })}>
                            Re-index (incremental)
                          </MenuItem>
                          <MenuItem icon={<RefreshCw className="h-3.5 w-3.5" />} disabled={r.status === "indexing"} onSelect={() => reindex.mutate({ id: r.id, mode: "full" })}>
                            Full re-index
                          </MenuItem>
                          <MenuItem icon={<Settings className="h-3.5 w-3.5" />} onSelect={() => nav(`/repos/${r.id}/settings`)}>
                            Settings
                          </MenuItem>
                          <MenuSeparator />
                          <MenuItem danger icon={<Trash2 className="h-3.5 w-3.5" />} onSelect={() => setRemoving(r)}>
                            Remove
                          </MenuItem>
                        </MenuContent>
                      </Menu>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Panel>
      </Page>
      <ConnectRepoDialog open={connectOpen} onOpenChange={setConnectOpen} />
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(o) => { if (!o) { setRemoving(null); del.reset(); } }}
        title="Remove repository"
        danger
        confirmLabel="Remove"
        loading={del.isPending}
        error={del.error}
        description={
          <>
            Remove <b className="text-fg">{removing?.owner}/{removing?.name}</b>? Its index, reviews and findings are deleted from MANTIS. Nothing changes on the code host.
          </>
        }
        onConfirm={() => removing && del.mutate(removing.id, { onSuccess: () => setRemoving(null) })}
      />
    </>
  );
}

export function ConnectRepoDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [tab, setTab] = useState("local");
  const [path, setPath] = useState("");
  const connect = useConnectRepo();
  const integrations = useIntegrations();
  const nav = useNavigate();

  useEffect(() => {
    if (!open) {
      connect.reset();
      setPath("");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const done = (r: Repository) => {
    onOpenChange(false);
    nav(`/repos/${r.id}`);
  };

  const gh = integrations.data?.github;
  // Servers with GitHub login don't read folders on the server unless the operator allows it.
  const localSupported = integrations.data?.local?.supported !== false;
  useEffect(() => {
    if (open && !localSupported) setTab("github");
  }, [open, localSupported]);
  const ghRepos = (gh?.installations ?? []).flatMap((i) => (i.repositories ?? []).map((r) => ({ ...r, account: i.account })));

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Connect repository" description="MANTIS will clone (or read) the repository and build its code graph." width="w-[560px]">
      <TabsRoot value={tab} onValueChange={setTab}>
        <TabsList className="!px-0 border-b border-border mb-4" tabs={[
            ...(localSupported ? [{ value: "local", label: <span className="inline-flex items-center gap-1.5"><HardDrive className="h-3.5 w-3.5" />Local path</span> }] : []),
            { value: "github", label: <span className="inline-flex items-center gap-1.5"><Github className="h-3.5 w-3.5" />GitHub</span> },
          ]} />
        <TabsContent value="local">
          <form
            className="space-y-3"
            onSubmit={(e) => {
              e.preventDefault();
              if (path.trim()) connect.mutate({ provider: "local", path: path.trim() }, { onSuccess: done });
            }}
          >
            <Field label="Repository path on the server" hint="Absolute path to a git checkout readable by the MANTIS server. Local repositories can be reviewed branch-to-branch without GitHub." htmlFor="repo-path">
              <Input id="repo-path" autoFocus className="font-mono text-xs" placeholder="/home/you/code/project" value={path} onChange={(e) => setPath(e.target.value)} />
            </Field>
            <div className="flex items-center justify-end gap-2 pt-1">
              <InlineError error={connect.error} />
              <Button type="submit" variant="primary" disabled={!path.trim()} loading={connect.isPending}>Connect & index</Button>
            </div>
          </form>
        </TabsContent>
        <TabsContent value="github">
          {integrations.isLoading ? (
            <SkeletonRows rows={3} cols={2} />
          ) : integrations.error ? (
            <ErrorState error={integrations.error} compact />
          ) : !gh?.configured ? (
            <EmptyState title="GitHub App not configured" description="Set GITHUB_APP_ID, GITHUB_APP_PRIVATE_KEY_PATH and GITHUB_WEBHOOK_SECRET on the server, then install the app on your account." action={<ButtonLink to="/integrations">Open integrations</ButtonLink>} />
          ) : ghRepos.length === 0 ? (
            <EmptyState
              title="No repositories available"
              description="The GitHub App has no installations with repository access yet."
              action={gh.install_url ? <a className="text-sm text-accent hover:underline" href={gh.install_url} target="_blank" rel="noreferrer">Install the GitHub App</a> : <ButtonLink to="/integrations">Open integrations</ButtonLink>}
            />
          ) : (
            <div className="space-y-2">
              <ul className="max-h-[320px] overflow-y-auto divide-y divide-border rounded border border-border">
                {ghRepos.map((r) => (
                  <li key={`${r.owner}/${r.name}`} className="flex items-center gap-2 px-3 h-10">
                    <Github className="h-4 w-4 text-fg-subtle" />
                    <span className="flex-1 truncate text-sm">{r.owner}/{r.name}</span>
                    {r.private && <Lock className="h-3 w-3 text-fg-subtle" />}
                    {r.connected ? (
                      <Badge tone="accent">Connected</Badge>
                    ) : (
                      <Button size="sm" loading={connect.isPending && connect.variables?.provider === "github" && connect.variables.name === r.name && connect.variables.owner === r.owner} onClick={() => connect.mutate({ provider: "github", owner: r.owner, name: r.name }, { onSuccess: done })}>
                        Connect
                      </Button>
                    )}
                  </li>
                ))}
              </ul>
              <InlineError error={connect.error} />
              {gh.install_url && (
                <p className="text-xs text-fg-muted">
                  Missing a repository?{" "}
                  <a className="text-accent hover:underline" href={gh.install_url} target="_blank" rel="noreferrer">
                    Add repositories or another account on GitHub
                  </a>
                  ; they appear here within a minute.
                </p>
              )}
            </div>
          )}
        </TabsContent>
      </TabsRoot>
    </Dialog>
  );
}
