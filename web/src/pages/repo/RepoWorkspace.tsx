import { GitBranch, Github, HardDrive, RefreshCw } from "lucide-react";
import { useState } from "react";
import { NavLink, Navigate, Route, Routes, useParams } from "react-router-dom";
import { useReindex, useRepo } from "@/api/hooks";
import { Sha, StatusPill, TimeAgo } from "@/components/domain";
import { Badge, Button, ErrorState, InlineError, Page, Skeleton } from "@/components/ui";
import { KnowledgeBrowser } from "@/components/KnowledgeBrowser";
import { ChatPanel } from "@/components/ChatPanel";
import { cn } from "@/lib/format";
import { RepoOverviewTab } from "./RepoOverviewTab";
import { FilesTab } from "./FilesTab";
import { SymbolsTab } from "./SymbolsTab";
import { GraphTab } from "./GraphTab";
import { SearchTab } from "./SearchTab";
import { RepoPullsTab } from "./RepoPullsTab";
import { RepoSettingsTab } from "./RepoSettingsTab";
import { RepoLearningTab } from "./RepoLearningTab";
import { LocalReviewDialog } from "./LocalReviewDialog";

const TABS = [
  ["overview", "Overview"],
  ["files", "Files"],
  ["symbols", "Symbols"],
  ["graph", "Graph"],
  ["search", "Search"],
  ["knowledge", "Knowledge"],
  ["pulls", "Pull requests"],
  ["ask", "Ask"],
  ["learning", "Learning"],
  ["settings", "Settings"],
] as const;

export default function RepoWorkspace() {
  const { id = "" } = useParams();
  const repo = useRepo(id);
  const reindex = useReindex();
  const [localOpen, setLocalOpen] = useState(false);
  const r = repo.data;

  if (repo.error) return <Page><ErrorState error={repo.error} onRetry={() => repo.refetch()} /></Page>;

  return (
    <div className="flex h-full flex-col">
      <div className="border-b border-border bg-panel">
        <div className="flex items-start justify-between gap-4 px-6 pt-4 pb-2">
          <div className="min-w-0">
            {r ? (
              <>
                <div className="flex items-center gap-2">
                  {r.provider === "github" ? <Github className="h-4 w-4 text-fg-subtle" /> : <HardDrive className="h-4 w-4 text-fg-subtle" />}
                  <h1 className="truncate text-base font-semibold">{r.owner}/{r.name}</h1>
                  <StatusPill status={r.status} />
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-fg-muted">
                  <span className="inline-flex items-center gap-1"><GitBranch className="h-3.5 w-3.5" /><span className="font-mono">{r.default_branch}</span></span>
                  <span>indexed {r.last_indexed_at ? <><TimeAgo iso={r.last_indexed_at} /> at <Sha sha={r.last_indexed_sha} /></> : "never"}</span>
                  {r.provider === "local" && <span className="font-mono text-fg-subtle truncate">{r.clone_url}</span>}
                  <Badge tone="outline">{r.provider}</Badge>
                </div>
              </>
            ) : (
              <div className="space-y-2"><Skeleton className="h-5 w-64" /><Skeleton className="h-3 w-80" /></div>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <InlineError error={reindex.error} />
            <Button icon={<GitBranch className="h-4 w-4" />} disabled={!r} onClick={() => setLocalOpen(true)}>Review local branches</Button>
            <Button icon={<RefreshCw className="h-4 w-4" />} disabled={!r || r.status === "indexing"} loading={reindex.isPending} onClick={() => reindex.mutate({ id, mode: "incremental" })}>Re-index</Button>
          </div>
        </div>
        <nav className="flex gap-0.5 px-4 overflow-x-auto" aria-label="Repository sections">
          {TABS.map(([path, label]) => (
            <NavLink key={path} to={`/repos/${id}/${path}`} className={({ isActive }) => cn("relative inline-flex h-9 items-center px-2.5 text-sm", isActive ? "text-fg font-medium after:absolute after:inset-x-1 after:-bottom-px after:h-0.5 after:rounded-full after:bg-accent" : "text-fg-muted hover:text-fg")}>
              {label}
            </NavLink>
          ))}
        </nav>
      </div>
      <div className="min-h-0 flex-1">
        {r && (
          <Routes>
            <Route index element={<Navigate to="overview" replace />} />
            <Route path="overview" element={<RepoOverviewTab repo={r} />} />
            <Route path="files" element={<FilesTab repo={r} />} />
            <Route path="symbols" element={<SymbolsTab repo={r} />} />
            <Route path="graph" element={<GraphTab repo={r} />} />
            <Route path="search" element={<SearchTab repo={r} />} />
            <Route path="knowledge" element={<Page><KnowledgeBrowser repoId={r.id} /></Page>} />
            <Route path="pulls" element={<RepoPullsTab repo={r} onLocalReview={() => setLocalOpen(true)} />} />
            <Route path="ask" element={<Page><div className="h-[calc(100vh-220px)]"><ChatPanel key={r.id} repoId={r.id} repoName={`${r.owner}/${r.name}`} /></div></Page>} />
            <Route path="learning" element={<RepoLearningTab key={r.id} repo={r} />} />
            <Route path="settings" element={<RepoSettingsTab repo={r} />} />
            <Route path="*" element={<Navigate to="overview" replace />} />
          </Routes>
        )}
      </div>
      {r && localOpen && <LocalReviewDialog repo={r} onClose={() => setLocalOpen(false)} />}
    </div>
  );
}
