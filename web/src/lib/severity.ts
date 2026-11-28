import type { Finding, FindingCategory, FindingSource, Severity } from "@/api/types";

export const SEVERITY_RANK: Record<Severity, number> = { critical: 4, high: 3, medium: 2, low: 1, info: 0 };

export const SEVERITY_LABEL: Record<Severity, string> = {
  critical: "Critical",
  high: "High",
  medium: "Medium",
  low: "Low",
  info: "Info",
};

/** Tailwind classes per severity (text / bg / border use the same token). */
export const SEVERITY_CLASS: Record<Severity, { text: string; bg: string; dot: string; border: string }> = {
  critical: { text: "text-sev-critical", bg: "bg-sev-critical/10", dot: "bg-sev-critical", border: "border-sev-critical/40" },
  high: { text: "text-sev-high", bg: "bg-sev-high/10", dot: "bg-sev-high", border: "border-sev-high/40" },
  medium: { text: "text-sev-medium", bg: "bg-sev-medium/10", dot: "bg-sev-medium", border: "border-sev-medium/40" },
  low: { text: "text-sev-low", bg: "bg-sev-low/10", dot: "bg-sev-low", border: "border-sev-low/40" },
  info: { text: "text-sev-info", bg: "bg-sev-info/10", dot: "bg-sev-info", border: "border-sev-info/40" },
};

/** Chart colours, matching the CSS tokens (light theme values). */
export const SEVERITY_HEX: Record<Severity, string> = {
  critical: "#dc2626",
  high: "#ea580c",
  medium: "#ca8a04",
  low: "#2563eb",
  info: "#6b7280",
};

export function severityRank(s: Severity | string | null | undefined): number {
  return s && s in SEVERITY_RANK ? SEVERITY_RANK[s as Severity] : -1;
}

export type FindingSortKey = "severity" | "confidence" | "path";

type Sortable = Pick<Finding, "severity" | "confidence" | "location" | "title">;

/**
 * Default ordering: severity desc, then confidence desc, then path/line asc.
 * `confidence` key: confidence desc, then severity desc.
 */
export function compareFindings(a: Sortable, b: Sortable, key: FindingSortKey = "severity"): number {
  const sev = severityRank(b.severity) - severityRank(a.severity);
  const conf = (b.confidence ?? 0) - (a.confidence ?? 0);
  const loc =
    a.location.path.localeCompare(b.location.path) || a.location.lines.start - b.location.lines.start;
  if (key === "confidence") return conf || sev || loc;
  if (key === "path") return loc || sev || conf;
  return sev || conf || loc || a.title.localeCompare(b.title);
}

export function sortFindings<T extends Sortable>(list: readonly T[], key: FindingSortKey = "severity", dir: "asc" | "desc" = "desc"): T[] {
  const out = [...list].sort((a, b) => compareFindings(a, b, key));
  return dir === "desc" ? out : out.reverse();
}

export function countBySeverity(list: ReadonlyArray<{ severity: Severity }>): Record<Severity, number> {
  const c: Record<Severity, number> = { critical: 0, high: 0, medium: 0, low: 0, info: 0 };
  for (const f of list) c[f.severity] = (c[f.severity] ?? 0) + 1;
  return c;
}

export const SOURCE_LABEL: Record<FindingSource, string> = {
  static: "Static",
  llm: "LLM",
  runtime_reproduced: "Runtime-reproduced",
};

export function categoryLabel(c: FindingCategory | string): string {
  const special: Record<string, string> = { auth_n: "AuthN", auth_z: "AuthZ", api_contract: "API contract" };
  if (special[c]) return special[c];
  const s = c.replace(/_/g, " ");
  return s.charAt(0).toUpperCase() + s.slice(1);
}

export const MERGE_SCORE_MEANING: Record<number, string> = {
  5: "Safe to merge",
  4: "Minor polish only",
  3: "Issues worth fixing before merge",
  2: "Significant bugs found",
  1: "Do not merge: critical issues",
};

export function isMockProvider(p: string | null | undefined): boolean {
  return !!p && (p === "mock" || p.startsWith("mock:"));
}
