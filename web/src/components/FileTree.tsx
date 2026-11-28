import { ChevronDown, ChevronRight, File, Folder } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { allDirPaths, buildTree, type TreeNode } from "@/lib/tree";
import { cn } from "@/lib/format";

export interface FileTreeProps<T> {
  items: readonly T[];
  getPath: (t: T) => string;
  selected: string | null;
  onSelect: (path: string) => void;
  renderMeta?: (t: T) => ReactNode;
  renderIcon?: (t: T) => ReactNode;
  defaultOpen?: boolean;
  filter?: string;
}

/** Keyboard-accessible tree (role=tree). Directory chains are compacted. */
export function FileTree<T>({ items, getPath, selected, onSelect, renderMeta, renderIcon, defaultOpen = false, filter = "" }: FileTreeProps<T>) {
  const filtered = useMemo(() => (filter ? items.filter((i) => getPath(i).toLowerCase().includes(filter.toLowerCase())) : items), [items, filter, getPath]);
  const tree = useMemo(() => buildTree(filtered, getPath), [filtered, getPath]);
  const [open, setOpen] = useState<Set<string>>(new Set());
  // open ancestors of the selection; open all when filtering or defaultOpen
  useEffect(() => {
    setOpen((prev) => {
      const next = new Set(prev);
      if (selected) {
        const parts = selected.split("/");
        for (let i = 1; i < parts.length; i++) next.add(parts.slice(0, i).join("/"));
      }
      return next;
    });
  }, [selected]);
  useEffect(() => {
    if (defaultOpen) setOpen((prev) => new Set([...prev, ...allDirPaths(tree)]));
  }, [defaultOpen, tree]);
  const forceOpen = !!filter;
  const isOpen = (n: TreeNode<T>) => forceOpen || open.has(n.path);
  const toggle = (p: string) => setOpen((prev) => { const n = new Set(prev); if (n.has(p)) n.delete(p); else n.add(p); return n; });

  const render = (nodes: TreeNode<T>[], depth: number): ReactNode =>
    nodes.map((n) => {
      const dir = n.item === undefined;
      const o = dir && isOpen(n);
      return (
        <li key={n.path} role="treeitem" aria-expanded={dir ? o : undefined} aria-selected={!dir && selected === n.path}>
          <button
            onClick={() => (dir ? toggle(n.path) : onSelect(n.path))}
            title={n.path}
            className={cn("flex w-full items-center gap-1 h-[26px] pr-2 text-left text-[13px]", !dir && selected === n.path ? "bg-accent/10 text-fg" : "text-fg-muted hover:bg-muted hover:text-fg")}
            style={{ paddingLeft: 6 + depth * 12 }}
          >
            {dir ? (o ? <ChevronDown className="h-3.5 w-3.5 shrink-0" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0" />) : <span className="w-3.5 shrink-0" />}
            {dir ? <Folder className="h-3.5 w-3.5 shrink-0 text-fg-subtle" /> : renderIcon?.(n.item as T) ?? <File className="h-3.5 w-3.5 shrink-0 text-fg-subtle" />}
            <span className={cn("truncate", !dir && selected === n.path && "font-medium")}>{n.name}</span>
            {!dir && renderMeta && <span className="ml-auto pl-1 shrink-0">{renderMeta(n.item as T)}</span>}
          </button>
          {dir && o && <ul role="group">{render(n.children, depth + 1)}</ul>}
        </li>
      );
    });

  if (!filtered.length) return <div className="px-3 py-4 text-xs text-fg-subtle">No files.</div>;
  return <ul role="tree" className="py-1">{render(tree, 0)}</ul>;
}
