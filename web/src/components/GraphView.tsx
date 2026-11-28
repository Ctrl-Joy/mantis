import { Maximize2, Minus, Plus } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { Edge, EdgeKind, GraphNode } from "@/api/types";
import { edgePath, layeredLayout, NODE_H, NODE_W, type LaidOutNode } from "@/lib/graphLayout";
import { cn } from "@/lib/format";
import { IconButton } from "./ui";

export const EDGE_STYLE: Record<EdgeKind, { color: string; dash?: string; label: string }> = {
  calls: { color: "rgb(var(--accent))", label: "calls" },
  imports: { color: "rgb(var(--sev-low))", label: "imports" },
  references: { color: "rgb(var(--fg-subtle))", dash: "4 3", label: "references" },
  inherits: { color: "rgb(var(--sev-high))", label: "inherits" },
  contains: { color: "rgb(var(--border-strong))", dash: "2 3", label: "contains" },
};

const ABBR: Record<string, string> = { module: "mod", class: "class", struct: "struct", enum: "enum", interface: "iface", trait: "trait", impl: "impl", function: "fn", method: "method", constant: "const", type_alias: "type", file: "file" };

export function GraphView({ root, nodes, edges, selected, onSelect, onOpen }: { root: string; nodes: GraphNode[]; edges: Edge[]; selected: string | null; onSelect: (n: GraphNode) => void; onOpen: (n: GraphNode) => void }) {
  const layout = useMemo(() => layeredLayout(root, nodes, edges), [root, nodes, edges]);
  const byId = useMemo(() => new Map(layout.nodes.map((n) => [n.id, n])), [layout]);
  const [hover, setHover] = useState<string | null>(null);
  const [view, setView] = useState({ x: 0, y: 0, k: 1 });
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number; vx: number; vy: number } | null>(null);

  const fit = () => {
    const el = box.current;
    if (!el) return;
    const k = Math.min(1.2, Math.max(0.3, Math.min(el.clientWidth / (layout.width + 20), el.clientHeight / (layout.height + 20))));
    setView({ k, x: (el.clientWidth - layout.width * k) / 2, y: (el.clientHeight - layout.height * k) / 2 });
  };
  useEffect(fit, [layout]); // eslint-disable-line react-hooks/exhaustive-deps

  const focus = hover ?? selected;
  const connected = useMemo(() => {
    const s = new Set<string>();
    if (focus) for (const e of layout.edges) if (e.from === focus || e.to === focus) { s.add(e.from); s.add(e.to); }
    return s;
  }, [focus, layout.edges]);

  const zoom = (f: number) => setView((v) => {
    const el = box.current;
    const cx = (el?.clientWidth ?? 0) / 2, cy = (el?.clientHeight ?? 0) / 2;
    const k = Math.min(2.5, Math.max(0.2, v.k * f));
    return { k, x: cx - ((cx - v.x) * k) / v.k, y: cy - ((cy - v.y) * k) / v.k };
  });

  return (
    <div
      ref={box}
      className="relative h-full w-full overflow-hidden bg-subtle cursor-grab active:cursor-grabbing select-none"
      onPointerDown={(e) => { if ((e.target as Element).closest("[data-node]")) return; drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y }; (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); }}
      onPointerMove={(e) => { const d = drag.current; if (d) setView((v) => ({ ...v, x: d.vx + e.clientX - d.x, y: d.vy + e.clientY - d.y })); }}
      onPointerUp={() => (drag.current = null)}
      onWheel={(e) => { if (e.ctrlKey || e.metaKey || Math.abs(e.deltaY) > 0) { zoom(e.deltaY < 0 ? 1.1 : 1 / 1.1); } }}
    >
      <svg className="h-full w-full" role="img" aria-label="Dependency graph">
        <defs>
          {(Object.keys(EDGE_STYLE) as EdgeKind[]).map((k) => (
            <marker key={k} id={`arrow-${k}`} viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
              <path d="M0,0 L8,4 L0,8 z" fill={EDGE_STYLE[k].color} />
            </marker>
          ))}
        </defs>
        <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
          {layout.edges.map((e, i) => {
            const a = byId.get(e.from), b = byId.get(e.to);
            if (!a || !b) return null;
            const st = EDGE_STYLE[e.kind] ?? EDGE_STYLE.references;
            const active = focus ? e.from === focus || e.to === focus : true;
            return (
              <path key={i} d={edgePath(a, b)} fill="none" stroke={st.color} strokeWidth={active && focus ? 1.75 : 1.1} strokeDasharray={st.dash ?? (e.resolved ? undefined : "1 3")} opacity={active ? 0.9 : 0.15} markerEnd={`url(#arrow-${e.kind})`}>
                <title>{`${a.name} ${st.label} ${b.name}${e.site ? ` (${e.site.path}:${e.site.lines.start})` : ""}${e.resolved ? "" : " — name-based, unresolved"}`}</title>
              </path>
            );
          })}
          {layout.nodes.map((n) => <Node key={n.id} n={n} root={n.id === root} selected={n.id === selected} dim={!!focus && !connected.has(n.id) && n.id !== focus} onHover={setHover} onSelect={onSelect} onOpen={onOpen} />)}
        </g>
      </svg>
      <div className="absolute right-2 top-2 flex flex-col rounded border border-border bg-panel shadow-sm">
        <IconButton size="sm" label="Zoom in" onClick={() => zoom(1.2)}><Plus className="h-3.5 w-3.5" /></IconButton>
        <IconButton size="sm" label="Zoom out" onClick={() => zoom(1 / 1.2)}><Minus className="h-3.5 w-3.5" /></IconButton>
        <IconButton size="sm" label="Fit to view" onClick={fit}><Maximize2 className="h-3.5 w-3.5" /></IconButton>
      </div>
      <div className="absolute bottom-2 left-2 flex flex-wrap gap-3 rounded border border-border bg-panel/95 px-2.5 py-1.5 text-2xs text-fg-muted">
        <span className="text-fg-subtle">← upstream · downstream →</span>
        {(Object.keys(EDGE_STYLE) as EdgeKind[]).map((k) => (
          <span key={k} className="inline-flex items-center gap-1">
            <svg width="18" height="6"><line x1="0" y1="3" x2="18" y2="3" stroke={EDGE_STYLE[k].color} strokeWidth="1.5" strokeDasharray={EDGE_STYLE[k].dash} /></svg>
            {EDGE_STYLE[k].label}
          </span>
        ))}
      </div>
    </div>
  );
}

function Node({ n, root, selected, dim, onHover, onSelect, onOpen }: { n: LaidOutNode; root: boolean; selected: boolean; dim: boolean; onHover: (id: string | null) => void; onSelect: (n: GraphNode) => void; onOpen: (n: GraphNode) => void }) {
  return (
    <g
      data-node
      transform={`translate(${n.x},${n.y})`}
      tabIndex={0}
      role="button"
      aria-label={`${n.kind} ${n.name}`}
      className="cursor-pointer focus:outline-none"
      opacity={dim ? 0.35 : 1}
      onMouseEnter={() => onHover(n.id)}
      onMouseLeave={() => onHover(null)}
      onFocus={() => onHover(n.id)}
      onBlur={() => onHover(null)}
      onClick={() => onSelect(n)}
      onDoubleClick={() => onOpen(n)}
      onKeyDown={(e) => { if (e.key === "Enter") onOpen(n); if (e.key === " ") { e.preventDefault(); onSelect(n); } }}
    >
      <rect width={NODE_W} height={NODE_H} rx={4} className={cn(root ? "fill-accent/15 stroke-accent" : selected ? "fill-panel stroke-fg" : "fill-panel stroke-border-strong")} strokeWidth={root || selected ? 1.5 : 1} />
      <text x={8} y={NODE_H / 2 + 4} className="fill-fg-subtle font-mono" fontSize={9.5}>{ABBR[n.kind] ?? n.kind}</text>
      <text x={48} y={NODE_H / 2 + 4} className={cn("font-mono", root ? "fill-fg font-semibold" : "fill-fg")} fontSize={11}>
        {n.name.length > 19 ? `${n.name.slice(0, 18)}…` : n.name}
      </text>
      <title>{`${n.id}${n.path ? `\n${n.path}${n.line ? `:${n.line}` : ""}` : ""}\nClick to inspect · double-click / Enter to re-center`}</title>
    </g>
  );
}
