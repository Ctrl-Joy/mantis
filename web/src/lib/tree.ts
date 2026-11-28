export interface TreeNode<T = unknown> {
  name: string;
  path: string;
  children: TreeNode<T>[];
  /** Present on leaves (files). */
  item?: T;
}

/** Builds a directory tree from flat `a/b/c.ts` paths; directories first, then alpha. */
export function buildTree<T>(items: readonly T[], getPath: (t: T) => string): TreeNode<T>[] {
  const root: TreeNode<T> = { name: "", path: "", children: [] };
  for (const it of items) {
    const parts = getPath(it).split("/").filter(Boolean);
    let cur = root;
    parts.forEach((part, idx) => {
      const path = parts.slice(0, idx + 1).join("/");
      let next = cur.children.find((c) => c.name === part && (idx === parts.length - 1 ? true : !c.item));
      if (!next) {
        next = { name: part, path, children: [] };
        cur.children.push(next);
      }
      if (idx === parts.length - 1) next.item = it;
      cur = next;
    });
  }
  const sort = (n: TreeNode<T>) => {
    n.children.sort((a, b) => {
      const ad = a.item === undefined ? 0 : 1;
      const bd = b.item === undefined ? 0 : 1;
      return ad - bd || a.name.localeCompare(b.name);
    });
    n.children.forEach(sort);
  };
  sort(root);
  // compact single-child directory chains (a/b/c)
  const compact = (n: TreeNode<T>): TreeNode<T> => {
    n.children = n.children.map(compact);
    if (n.item === undefined && n.children.length === 1 && n.children[0]!.item === undefined && n.name) {
      const c = n.children[0]!;
      return { ...c, name: `${n.name}/${c.name}` };
    }
    return n;
  };
  return root.children.map(compact);
}

export function allDirPaths<T>(nodes: TreeNode<T>[]): string[] {
  const out: string[] = [];
  const walk = (n: TreeNode<T>) => {
    if (n.item === undefined) {
      out.push(n.path);
      n.children.forEach(walk);
    }
  };
  nodes.forEach(walk);
  return out;
}
