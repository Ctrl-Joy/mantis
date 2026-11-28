import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useBranches, useCreateLocalPull } from "@/api/hooks";
import type { Repository } from "@/api/types";
import { Button, Dialog, ErrorState, Field, InlineError, Input, Select, Skeleton, Textarea } from "@/components/ui";

export function LocalReviewDialog({ repo, onClose }: { repo: Repository; onClose: () => void }) {
  const branches = useBranches(repo.id);
  const create = useCreateLocalPull(repo.id);
  const nav = useNavigate();
  const [base, setBase] = useState(repo.default_branch);
  const [head, setHead] = useState("");
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");

  useEffect(() => {
    if (branches.data && !head) {
      const other = branches.data.find((b) => b.name !== repo.default_branch);
      if (other) setHead(other.name);
    }
  }, [branches.data, head, repo.default_branch]);
  useEffect(() => {
    if (head && !title) setTitle(`Review ${head} → ${base}`);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [head]);

  const valid = base && head && base !== head && title.trim();
  const submit = () => valid && create.mutate({ base, head, title: title.trim(), body }, { onSuccess: (pr) => { onClose(); nav(`/pulls/${pr.id}`); } });

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Review local branches"
      description="Creates a local pull request from two branches of this repository and reviews it. No code host needed."
      footer={
        <>
          <InlineError error={create.error} />
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!valid} loading={create.isPending} onClick={submit}>Create & review</Button>
        </>
      }
    >
      {branches.isLoading ? (
        <div className="space-y-2"><Skeleton className="h-8 w-full" /><Skeleton className="h-8 w-full" /></div>
      ) : branches.error ? (
        <ErrorState error={branches.error} compact onRetry={() => branches.refetch()} />
      ) : (
        <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); submit(); }}>
          <div className="grid grid-cols-2 gap-3">
            <Field label="Base (merge into)" htmlFor="lr-base">
              <Select id="lr-base" value={base} onChange={(e) => setBase(e.target.value)}>
                {branches.data!.map((b) => <option key={b.name} value={b.name}>{b.name}{b.is_default ? " (default)" : ""}</option>)}
              </Select>
            </Field>
            <Field label="Head (changes)" htmlFor="lr-head">
              <Select id="lr-head" value={head} onChange={(e) => setHead(e.target.value)}>
                <option value="" disabled>Select branch…</option>
                {branches.data!.map((b) => <option key={b.name} value={b.name}>{b.name}</option>)}
              </Select>
            </Field>
          </div>
          {base === head && head && <p className="text-xs text-sev-high">Base and head must differ.</p>}
          {branches.data!.length < 2 && <p className="text-xs text-fg-muted">This repository has only one branch. Create a branch with changes to review it.</p>}
          <Field label="Title" htmlFor="lr-title"><Input id="lr-title" value={title} onChange={(e) => setTitle(e.target.value)} /></Field>
          <Field label="Description" htmlFor="lr-body" hint="Optional. Agents read it as intent for the change."><Textarea id="lr-body" rows={4} value={body} onChange={(e) => setBody(e.target.value)} /></Field>
        </form>
      )}
    </Dialog>
  );
}
