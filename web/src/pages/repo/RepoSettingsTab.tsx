import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useDeleteRepo, useMe, useSettings, useUpdateRepoSettings } from "@/api/hooks";
import type { Repository, ReviewConfig } from "@/api/types";
import { mergeConfig, ReviewConfigForm } from "@/components/ReviewConfigForm";
import { Button, ConfirmDialog, ErrorState, Page, Panel, SkeletonRows } from "@/components/ui";

export function RepoSettingsTab({ repo }: { repo: Repository }) {
  const org = useSettings();
  const me = useMe();
  const save = useUpdateRepoSettings(repo.id);
  const del = useDeleteRepo();
  const nav = useNavigate();
  const [confirm, setConfirm] = useState(false);
  const value = useMemo(() => mergeConfig(org.data, repo.settings), [org.data, repo.settings]);
  const overridden = useMemo(() => new Set(Object.keys(repo.settings ?? {}) as Array<keyof ReviewConfig>), [repo.settings]);
  const canEdit = me.data?.role !== "viewer";

  return (
    <Page className="max-w-[1100px]">
      <Panel title="Review configuration" actions={<span className="text-xs text-fg-muted">Overrides organization defaults. A <code className="font-mono">mantis.json</code> in the repository takes precedence over both.</span>}>
        <div className="px-4 pt-4">
          {org.isLoading ? <SkeletonRows rows={6} cols={3} /> : org.error ? <div className="pb-4"><ErrorState error={org.error} title="Could not load organization defaults" /></div> : (
            <ReviewConfigForm value={value} overridden={overridden} onSave={(p) => save.mutate(p)} saving={save.isPending} error={save.error} saved={save.isSuccess} disabled={!canEdit} disabledReason={canEdit ? undefined : "Viewers cannot change settings."} />
          )}
        </div>
      </Panel>
      <Panel title="Danger zone" className="border-sev-critical/30">
        <div className="flex items-center justify-between gap-4 p-4">
          <div>
            <div className="text-sm font-medium">Remove repository</div>
            <div className="text-xs text-fg-muted">Deletes the index, reviews and findings from MANTIS. Nothing changes on the code host.</div>
          </div>
          <Button variant="danger" onClick={() => setConfirm(true)}>Remove</Button>
        </div>
      </Panel>
      <ConfirmDialog open={confirm} onOpenChange={setConfirm} danger title="Remove repository" confirmLabel="Remove" loading={del.isPending} error={del.error} description={<>Remove <b className="text-fg">{repo.owner}/{repo.name}</b>?</>} onConfirm={() => del.mutate(repo.id, { onSuccess: () => nav("/repos") })} />
    </Page>
  );
}
