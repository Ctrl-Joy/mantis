import { FolderGit2, Github, Globe, HardDrive, Lock, MoreHorizontal, Plus, RefreshCw, Settings, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { useConnectRepo, useDeleteRepo, useGithubUserRepos, useIntegrations, useReindex, useRepos } from "@/api/hooks";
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

/** `owner/name`, `github.com/owner/name` or any GitHub URL inside that repository. */
export function parseGithubRepo(input: string): { owner: string; name: string } | null {
  const t = input.trim().replace(/\.git$/, "");
  const m = t.match(/^(?:https?:\/\/)?(?:www\.)?github\.com\/([^/\s]+)\/([^/\s#?]+)/i) ?? t.match(/^([A-Za-z0-9-]+)\/([A-Za-z0-9._-]+)$/);
  return m && m[1] && m[2] ? { owner: m[1], name: m[2] } : null;
}

export function ConnectRepoDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [tab, setTab] = useState("github");
  const [path, setPath] = useState("");
  const [publicRepo, setPublicRepo] = useState("");
  const [filter, setFilter] = useState("");
  const connect = useConnectRepo();
  const integrations = useIntegrations();
  const nav = useNavigate();

  useEffect(() => {
    if (!open) {
      connect.reset();
      setPath("");
      setPublicRepo("");
      setFilter("");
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
  const mine = useGithubUserRepos(open && tab === "github");
  const installed = (gh?.installations ?? []).flatMap((i) => (i.repositories ?? []).map((r) => ({ ...r, account: i.account })));
  const installedKeys = new Set(installed.map((r) => `${r.owner}/${r.name}`.toLowerCase()));
  const f = filter.trim().toLowerCase();
  const match = (o: string, n: string) => !f || `${o}/${n}`.toLowerCase().includes(f);
  const others = (mine.data?.repositories ?? []).filter((r) => !installedKeys.has(`${r.owner}/${r.name}`.toLowerCase()) && match(r.owner, r.name));
  const parsed = parseGithubRepo(publicRepo);
  const pending = (o: string, n: string) => connect.isPending && connect.variables?.provider === "github" && connect.variables.owner === o && connect.variables.name === n;
  const add = (owner: string, name: string) => connect.mutate({ provider: "github", owner, name }, { onSuccess: done });

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Connect repository" description="MANTIS clones the repository and builds its code graph, then reviews its pull requests." width="w-[640px]">
      <TabsRoot value={tab} onValueChange={setTab}>
        <TabsList
          className="!px-0 border-b border-border mb-4"
          tabs={[
            { value: "github", label: <span className="inline-flex items-center gap-1.5"><Github className="h-3.5 w-3.5" />Your repositories</span> },
            { value: "public", label: <span className="inline-flex items-center gap-1.5"><Globe className="h-3.5 w-3.5" />Any public repository</span> },
            ...(localSupported ? [{ value: "local", label: <span className="inline-flex items-center gap-1.5"><HardDrive className="h-3.5 w-3.5" />Local path</span> }] : []),
          ]}
        />
        <TabsContent value="github">
          {integrations.isLoading ? (
            <SkeletonRows rows={4} cols={2} />
          ) : integrations.error ? (
            <ErrorState error={integrations.error} compact />
          ) : !gh?.configured ? (
            <EmptyState title="GitHub App not configured" description="Set GITHUB_APP_ID, GITHUB_APP_PRIVATE_KEY_PATH and GITHUB_WEBHOOK_SECRET on the server, then install the app on your account." action={<ButtonLink to="/integrations">Open integrations</ButtonLink>} />
          ) : (
            <div className="space-y-3">
              <Input aria-label="Filter repositories" placeholder="Filter repositories…" value={filter} onChange={(e) => setFilter(e.target.value)} />
              <ul className="max-h-[360px] overflow-y-auto divide-y divide-border rounded border border-border" aria-label="Your repositories">
                {installed.filter((r) => match(r.owner, r.name)).map((r) => (
                  <li key={`i:${r.owner}/${r.name}`} className="flex items-center gap-2 px-3 h-11">
                    <Github className="h-4 w-4 shrink-0 text-fg-subtle" />
                    <span className="flex-1 truncate text-sm">{r.owner}/{r.name}</span>
                    {r.private && <Lock className="h-3 w-3 text-fg-subtle" aria-label="private" />}
                    <Badge tone="neutral">App installed</Badge>
                    {r.connected ? <Badge tone="accent">Connected</Badge> : <Button size="sm" loading={pending(r.owner, r.name)} onClick={() => add(r.owner, r.name)}>Connect</Button>}
                  </li>
                ))}
                {mine.isLoading && <li className="px-3 py-3"><SkeletonRows rows={3} cols={2} /></li>}
                {others.map((r) => (
                  <li key={`p:${r.owner}/${r.name}`} className="flex items-center gap-2 px-3 min-h-11 py-1.5">
                    <Github className="h-4 w-4 shrink-0 text-fg-subtle" />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm">{r.owner}/{r.name}{r.fork && <span className="ml-1.5 text-2xs text-fg-subtle">fork</span>}</div>
                      {r.description && <div className="truncate text-2xs text-fg-muted">{r.description}</div>}
                    </div>
                    {r.status === "connected" ? (
                      <Badge tone="accent">Connected · read-only</Badge>
                    ) : r.status === "elsewhere" ? (
                      <Badge tone="neutral">Connected by another account</Badge>
                    ) : (
                      <>
                        {r.install_url && (
                          <a className="inline-flex h-7 items-center rounded border border-border px-2 text-xs hover:bg-muted" href={r.install_url} target="_blank" rel="noreferrer" title="Install the MANTIS GitHub App on this repository: reviews are posted on your pull requests">
                            Install app
                          </a>
                        )}
                        <Button size="sm" loading={pending(r.owner, r.name)} onClick={() => add(r.owner, r.name)} title="Index it now; review pull requests from the dashboard">
                          Add read-only
                        </Button>
                      </>
                    )}
                  </li>
                ))}
                {!mine.isLoading && installed.length === 0 && others.length === 0 && (
                  <li className="px-3 py-6 text-center text-sm text-fg-muted">{f ? "No repositories match the filter." : "No public repositories found on your GitHub account."}</li>
                )}
              </ul>
              {mine.error && <InlineError error={mine.error} />}
              <InlineError error={connect.error} />
              <p className="text-xs text-fg-muted">
                <b>Install app</b>: MANTIS reviews every pull request and comments on GitHub. <b>Add read-only</b>: MANTIS indexes the code now and you start reviews from the dashboard; nothing is posted on GitHub.
                Private repositories appear here after you{" "}
                {gh.install_url ? <a className="text-accent hover:underline" href={gh.install_url} target="_blank" rel="noreferrer">install the app on them</a> : "install the app on them"}.
              </p>
            </div>
          )}
        </TabsContent>
        <TabsContent value="public">
          <form
            className="space-y-3"
            onSubmit={(e) => {
              e.preventDefault();
              if (parsed) add(parsed.owner, parsed.name);
            }}
          >
            <Field label="GitHub repository" hint="Paste a link or type owner/name. Any public repository works; MANTIS indexes it read-only and you review its pull requests from the dashboard." htmlFor="public-repo">
              <Input id="public-repo" autoFocus className="font-mono text-xs" placeholder="https://github.com/owner/name" value={publicRepo} onChange={(e) => setPublicRepo(e.target.value)} />
            </Field>
            {publicRepo.trim() && !parsed && <p className="text-xs text-sev-high">Enter owner/name or a github.com link.</p>}
            <div className="flex items-center justify-end gap-2 pt-1">
              <InlineError error={connect.error} />
              <Button type="submit" variant="primary" disabled={!parsed} loading={connect.isPending}>Add & index</Button>
            </div>
          </form>
        </TabsContent>
        {localSupported && (
          <TabsContent value="local">
            <form
              className="space-y-3"
              onSubmit={(e) => {
                e.preventDefault();
                if (path.trim()) connect.mutate({ provider: "local", path: path.trim() }, { onSuccess: done });
              }}
            >
              <Field label="Repository path on the server" hint="Absolute path to a git checkout readable by the MANTIS server. Local repositories can be reviewed branch-to-branch without GitHub." htmlFor="repo-path">
                <Input id="repo-path" className="font-mono text-xs" placeholder="/home/you/code/project" value={path} onChange={(e) => setPath(e.target.value)} />
              </Field>
              <div className="flex items-center justify-end gap-2 pt-1">
                <InlineError error={connect.error} />
                <Button type="submit" variant="primary" disabled={!path.trim()} loading={connect.isPending}>Connect & index</Button>
              </div>
            </form>
          </TabsContent>
        )}
      </TabsRoot>
    </Dialog>
  );
}
