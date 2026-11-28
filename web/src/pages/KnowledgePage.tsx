import { BookOpen } from "lucide-react";
import { useSearchParams } from "react-router-dom";
import { useRepos } from "@/api/hooks";
import { KnowledgeBrowser } from "@/components/KnowledgeBrowser";
import { ButtonLink, EmptyState, ErrorState, Page, PageHeader, Select, SkeletonRows } from "@/components/ui";

export function KnowledgePage() {
  const repos = useRepos();
  const [params, setParams] = useSearchParams();
  const repoId = params.get("repo") ?? repos.data?.[0]?.id ?? "";

  return (
    <>
      <PageHeader
        title="Knowledge Base"
        subtitle="Living documentation built from the code graph and instruction files (AGENTS.md, CLAUDE.md, .cursorrules…). Agents read it as context."
        actions={
          repos.data && repos.data.length > 0 ? (
            <Select aria-label="Repository" className="w-64" value={repoId} onChange={(e) => setParams({ repo: e.target.value }, { replace: true })}>
              {repos.data.map((r) => <option key={r.id} value={r.id}>{r.owner}/{r.name}</option>)}
            </Select>
          ) : null
        }
      />
      <Page>
        {repos.isLoading ? (
          <SkeletonRows rows={4} cols={2} />
        ) : repos.error ? (
          <ErrorState error={repos.error} onRetry={() => repos.refetch()} />
        ) : !repoId ? (
          <EmptyState icon={<BookOpen className="h-6 w-6" />} title="No repositories" description="Connect a repository to generate its knowledge base." action={<ButtonLink to="/repos?connect=1" variant="primary">Connect repository</ButtonLink>} />
        ) : (
          <KnowledgeBrowser repoId={repoId} />
        )}
      </Page>
    </>
  );
}
