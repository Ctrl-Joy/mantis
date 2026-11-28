import type { Edge, GraphNode } from "@/api/types";

export interface LaidOutNode extends GraphNode {
  x: number;
  y: number;
  /** Signed hop distance from root: negative = upstream (callers/importers), positive = downstream. */
  layer: number;
}

export interface Layout {
  nodes: LaidOutNode[];
  edges: Edge[];
  width: number;
  height: number;
}

export const NODE_W = 184;
export const NODE_H = 28;
const COL_GAP = 84;
const ROW_GAP = 10;

/**
 * Layered layout around a root: upstream nodes (things that call/import/reference
 * the root) to the left, downstream nodes to the right, by BFS hop distance.
 * Deterministic: within a column nodes are sorted by kind then name.
 */
export function layeredLayout(root: string, nodes: readonly GraphNode[], edges: readonly Edge[]): Layout {
  const ids = new Set(nodes.map((n) => n.id));
  const es = edges.filter((e) => ids.has(e.from) && ids.has(e.to) && e.from !== e.to);
  const out = new Map<string, string[]>();
  const inc = new Map<string, string[]>();
  for (const e of es) {
    (out.get(e.from) ?? out.set(e.from, []).get(e.from)!).push(e.to);
    (inc.get(e.to) ?? inc.set(e.to, []).get(e.to)!).push(e.from);
  }
  const layer = new Map<string, number>();
  if (ids.has(root)) layer.set(root, 0);
  const bfs = (adj: Map<string, string[]>, sign: 1 | -1) => {
    let frontier = [root];
    let d = 0;
    const seen = new Set([root]);
    while (frontier.length) {
      d++;
      const next: string[] = [];
      for (const n of frontier)
        for (const m of adj.get(n) ?? []) {
          if (seen.has(m)) continue;
          seen.add(m);
          next.push(m);
          const cur = layer.get(m);
          if (cur === undefined || Math.abs(cur) > d) layer.set(m, sign * d);
        }
      frontier = next;
    }
  };
  bfs(out, 1);
  bfs(inc, -1);
  // anything else: attach next to a placed neighbour, or far right
  let changed = true;
  while (changed) {
    changed = false;
    for (const n of nodes) {
      if (layer.has(n.id)) continue;
      const nb = [...(out.get(n.id) ?? []), ...(inc.get(n.id) ?? [])].find((m) => layer.has(m));
      if (nb !== undefined) {
        const l = layer.get(nb)!;
        layer.set(n.id, l >= 0 ? l + 1 : l - 1);
        changed = true;
      }
    }
  }
  const maxL = Math.max(0, ...layer.values());
  for (const n of nodes) if (!layer.has(n.id)) layer.set(n.id, maxL + 1);

  const cols = new Map<number, GraphNode[]>();
  for (const n of nodes) {
    const l = layer.get(n.id)!;
    (cols.get(l) ?? cols.set(l, []).get(l)!).push(n);
  }
  const layers = [...cols.keys()].sort((a, b) => a - b);
  const minL = layers[0] ?? 0;
  const tallest = Math.max(1, ...[...cols.values()].map((c) => c.length));
  const height = tallest * (NODE_H + ROW_GAP) + 40;
  const laid: LaidOutNode[] = [];
  for (const l of layers) {
    const col = cols.get(l)!.sort((a, b) => a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name));
    const colH = col.length * (NODE_H + ROW_GAP) - ROW_GAP;
    const y0 = (height - colH) / 2;
    col.forEach((n, i) => laid.push({ ...n, layer: l, x: 20 + (l - minL) * (NODE_W + COL_GAP), y: y0 + i * (NODE_H + ROW_GAP) }));
  }
  const width = 40 + (layers.length ? (layers[layers.length - 1]! - minL + 1) : 1) * (NODE_W + COL_GAP) - COL_GAP;
  return { nodes: laid, edges: es, width, height };
}

/** Cubic edge path between two laid-out nodes. */
export function edgePath(a: LaidOutNode, b: LaidOutNode): string {
  const ay = a.y + NODE_H / 2;
  const by = b.y + NODE_H / 2;
  if (a.x < b.x) {
    const x1 = a.x + NODE_W, x2 = b.x, mx = (x1 + x2) / 2;
    return `M${x1},${ay} C${mx},${ay} ${mx},${by} ${x2},${by}`;
  }
  if (a.x > b.x) {
    const x1 = a.x, x2 = b.x + NODE_W, mx = (x1 + x2) / 2;
    return `M${x1},${ay} C${mx},${ay} ${mx},${by} ${x2},${by}`;
  }
  // same column: loop out to the right
  const x = a.x + NODE_W;
  return `M${x},${ay} C${x + 40},${ay} ${x + 40},${by} ${x},${by}`;
}
