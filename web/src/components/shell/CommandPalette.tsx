import * as RDialog from "@radix-ui/react-dialog";
import { Bug, FolderGit2, GitPullRequest, Search } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import { useFindings, usePulls, useRepos } from "@/api/hooks";
import { cn } from "@/lib/format";
import { SeverityDot } from "../domain";
import { Kbd, Spinner } from "../ui";

interface Item {
  id: string;
  group: string;
  icon: ReactNode;
  title: ReactNode;
  meta?: ReactNode;
  to: string;
}

function useDebounced<T>(v: T, ms: number): T {
  const [d, setD] = useState(v);
  useEffect(() => {
    const t = setTimeout(() => setD(v), ms);
    return () => clearTimeout(t);
  }, [v, ms]);
  return d;
}

/** Global search across repositories, pull requests and findings (all real endpoints). */
export function CommandPalette({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [q, setQ] = useState("");
  const [active, setActive] = useState(0);
  const dq = useDebounced(q.trim(), 200);
  const nav = useNavigate();
  const repos = useRepos();
  const pulls = usePulls({});
  // (repos/pulls are small, cached lists shared with the rest of the app)
  const findingsEnabled = open && dq.length >= 2;
  const findings = useFindings({ q: dq }, findingsEnabled);

  useEffect(() => {
    if (open) {
      setQ("");
      setActive(0);
    }
  }, [open]);

  const items = useMemo<Item[]>(() => {
    const needle = dq.toLowerCase();
    const match = (s: string) => !needle || s.toLowerCase().includes(needle);
    const out: Item[] = [];
    for (const r of (repos.data ?? []).filter((r) => match(`${r.owner}/${r.name}`)).slice(0, 5)) {
      out.push({ id: `r${r.id}`, group: "Repositories", icon: <FolderGit2 className="h-4 w-4" />, title: `${r.owner}/${r.name}`, meta: r.provider, to: `/repos/${r.id}` });
    }
    for (const p of (pulls.data ?? []).filter((p) => match(`${p.title} #${p.number} ${p.author}`)).slice(0, 6)) {
      out.push({
        id: `p${p.id}`,
        group: "Pull requests",
        icon: <GitPullRequest className="h-4 w-4" />,
        title: p.title,
        meta: `${p.repo ? `${p.repo.owner}/${p.repo.name} ` : ""}#${p.number}`,
        to: `/pulls/${p.id}`,
      });
    }
    if (findingsEnabled) {
      for (const f of (findings.data ?? []).slice(0, 8)) {
        out.push({
          id: `f${f.id}`,
          group: "Findings",
          icon: <Bug className="h-4 w-4" />,
          title: (
            <span className="inline-flex items-center gap-2">
              <SeverityDot severity={f.severity} />
              {f.title}
            </span>
          ),
          meta: `${f.location.path}:${f.location.lines.start}`,
          to: f.pr_id ?? f.pr?.id ? `/pulls/${f.pr_id ?? f.pr?.id}?tab=files&finding=${f.id}` : `/issues?q=${encodeURIComponent(f.title)}`,
        });
      }
    }
    return out;
  }, [dq, repos.data, pulls.data, findings.data, findingsEnabled]);

  useEffect(() => setActive(0), [dq]);

  const go = (it: Item | undefined) => {
    if (!it) return;
    onOpenChange(false);
    nav(it.to);
  };

  let lastGroup = "";
  const loading = repos.isLoading || pulls.isLoading || (findingsEnabled && findings.isFetching);

  return (
    <RDialog.Root open={open} onOpenChange={onOpenChange}>
      <RDialog.Portal>
        <RDialog.Overlay className="fixed inset-0 z-40 bg-black/30" />
        <RDialog.Content className="fixed left-1/2 top-[14vh] z-50 w-[600px] max-w-[calc(100vw-32px)] -translate-x-1/2 rounded-md border border-border bg-panel shadow-2xl" aria-describedby={undefined}>
          <RDialog.Title className="sr-only">Search</RDialog.Title>
          <div className="flex items-center gap-2 border-b border-border px-3">
            <Search className="h-4 w-4 text-fg-subtle" />
            <input
              autoFocus
              value={q}
              onChange={(e) => setQ(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setActive((a) => Math.min(items.length - 1, a + 1));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setActive((a) => Math.max(0, a - 1));
                } else if (e.key === "Enter") {
                  e.preventDefault();
                  go(items[active]);
                }
              }}
              placeholder="Search repositories, pull requests, findings…"
              className="h-11 flex-1 bg-transparent text-sm outline-none placeholder:text-fg-subtle"
              aria-label="Search"
              role="combobox"
              aria-expanded="true"
              aria-controls="palette-results"
            />
            {loading && <Spinner />}
          </div>
          <ul id="palette-results" role="listbox" className="max-h-[50vh] overflow-y-auto py-1">
            {items.length === 0 && !loading && (
              <li className="px-4 py-6 text-center text-xs text-fg-muted">{dq ? "No matches." : "Type to search."}</li>
            )}
            {items.map((it, i) => {
              const header = it.group !== lastGroup ? it.group : null;
              lastGroup = it.group;
              return (
                <li key={it.id} role="presentation">
                  {header && <div className="px-3 pt-2 pb-1 text-2xs font-medium uppercase tracking-wide text-fg-subtle">{header}</div>}
                  <button
                    role="option"
                    aria-selected={i === active}
                    onMouseEnter={() => setActive(i)}
                    onClick={() => go(it)}
                    className={cn("flex w-full items-center gap-2.5 px-3 h-8 text-left text-sm", i === active ? "bg-muted" : "")}
                  >
                    <span className="text-fg-subtle">{it.icon}</span>
                    <span className="min-w-0 flex-1 truncate">{it.title}</span>
                    {it.meta && <span className="truncate font-mono text-2xs text-fg-subtle max-w-[40%]">{it.meta}</span>}
                  </button>
                </li>
              );
            })}
          </ul>
          {findingsEnabled && findings.error ? <div className="border-t border-border px-3 py-2 text-xs text-sev-critical">Finding search failed: {(findings.error as Error).message}</div> : null}
          <div className="flex items-center gap-3 border-t border-border px-3 py-1.5 text-2xs text-fg-subtle">
            <span><Kbd>↑</Kbd> <Kbd>↓</Kbd> navigate</span>
            <span><Kbd>↵</Kbd> open</span>
            <span><Kbd>esc</Kbd> close</span>
          </div>
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}
