import { useEffect, useId, useRef, useState } from "react";
import { useTheme } from "@/hooks/useTheme";
import { Skeleton } from "./ui";

/** Renders a Mermaid diagram (lazy-loads mermaid; strict security level). */
export function Mermaid({ code }: { code: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const { resolved } = useTheme();
  const rawId = useId();
  const id = `mmd-${rawId.replace(/[^a-zA-Z0-9]/g, "")}`;

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    import("mermaid")
      .then(async ({ default: mermaid }) => {
        mermaid.initialize({
          startOnLoad: false,
          securityLevel: "strict",
          theme: resolved === "dark" ? "dark" : "neutral",
          fontFamily: "Inter, ui-sans-serif, system-ui",
          fontSize: 12,
        });
        const { svg } = await mermaid.render(`${id}-${Date.now()}`, code);
        if (!cancelled && ref.current) ref.current.innerHTML = svg;
      })
      .catch((e: unknown) => !cancelled && setError(e instanceof Error ? e.message : String(e)))
      .finally(() => !cancelled && setLoading(false));
    return () => {
      cancelled = true;
    };
  }, [code, resolved, id]);

  return (
    <div className="overflow-x-auto">
      {loading && <Skeleton className="h-40 w-full" />}
      {error ? (
        <div className="space-y-2">
          <p className="text-xs text-sev-high">Diagram could not be rendered: {error}</p>
          <pre className="font-mono text-xs bg-subtle border border-border rounded p-2 overflow-x-auto">{code}</pre>
        </div>
      ) : (
        <div ref={ref} className="[&_svg]:max-w-full [&_svg]:h-auto flex justify-center" />
      )}
    </div>
  );
}
