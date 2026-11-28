import type { LanguageStat, RepoStats } from "@/api/types";

/** Normalises the several shapes `stats.languages` may take into a sorted list. */
export function normalizeLanguages(raw: RepoStats["languages"]): LanguageStat[] {
  if (!raw) return [];
  let out: LanguageStat[] = [];
  if (Array.isArray(raw)) {
    out = raw.map((x) =>
      Array.isArray(x) ? { language: String(x[0]), files: Number(x[1]) || 0 } : { ...x, files: Number(x.files) || 0 },
    );
  } else if (typeof raw === "object") {
    out = Object.entries(raw).map(([language, files]) => ({ language, files: Number(files) || 0 }));
  }
  return out.filter((l) => l.language !== "unknown" || l.files > 0).sort((a, b) => b.files - a.files);
}

export const LANGUAGE_COLOR: Record<string, string> = {
  rust: "#c2410c",
  python: "#2563eb",
  javascript: "#ca8a04",
  typescript: "#0284c7",
  tsx: "#0891b2",
  go: "#0d9488",
  java: "#b45309",
  unknown: "#9ca3af",
};

export const LANGUAGE_LABEL: Record<string, string> = {
  rust: "Rust",
  python: "Python",
  javascript: "JavaScript",
  typescript: "TypeScript",
  tsx: "TSX",
  go: "Go",
  java: "Java",
  unknown: "Other",
};

export function languageFromPath(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  const map: Record<string, string> = {
    rs: "rust", py: "python", pyi: "python", js: "javascript", jsx: "javascript", mjs: "javascript", cjs: "javascript",
    ts: "typescript", mts: "typescript", cts: "typescript", tsx: "tsx", go: "go", java: "java",
    json: "json", md: "markdown", toml: "toml", yml: "yaml", yaml: "yaml", sql: "sql", sh: "shell", css: "css", html: "html",
  };
  return map[ext] ?? "plaintext";
}

/** Monaco language id for a MANTIS language / path. */
export function monacoLanguage(lang: string | undefined, path: string): string {
  const l = (lang && lang !== "unknown" ? lang : languageFromPath(path)).toLowerCase();
  if (l === "tsx") return "typescript";
  if (l === "shell") return "shell";
  return l;
}
