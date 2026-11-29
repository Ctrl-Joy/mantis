/**
 * TypeScript mirror of `mantis-core` (crates/mantis-core/src/*.rs) plus the
 * HTTP DTOs described in docs/architecture.md §7. Enums are snake_case /
 * lowercase exactly as serde emits them; `ReviewConfig` is camelCase.
 *
 * IDs are UUID strings. Timestamps are RFC 3339 strings.
 */

export type Uuid = string;
export type Timestamp = string;

// ───────────────────────── code.rs ─────────────────────────

export type Language =
  | "rust"
  | "python"
  | "javascript"
  | "typescript"
  | "tsx"
  | "go"
  | "java"
  | "unknown";

/** Inclusive, 1-based. */
export interface LineRange {
  start: number;
  end: number;
}

export interface CodeLocation {
  path: string;
  lines: LineRange;
}

export type SymbolKind =
  | "module"
  | "class"
  | "struct"
  | "enum"
  | "interface"
  | "trait"
  | "impl"
  | "function"
  | "method"
  | "constant"
  | "type_alias";

export interface Symbol {
  id: string;
  name: string;
  qualified_name: string;
  kind: SymbolKind;
  language: Language;
  location: CodeLocation;
  signature: string | null;
  doc: string | null;
  parent: string | null;
  exported: boolean;
}

export type EdgeKind = "imports" | "calls" | "contains" | "inherits" | "references";

export interface Edge {
  from: string;
  to: string;
  kind: EdgeKind;
  site: CodeLocation | null;
  resolved: boolean;
}

// ───────────────────────── diff.rs ─────────────────────────

export type FileChangeKind = "added" | "modified" | "deleted" | "renamed";
export type DiffLineKind = "context" | "added" | "removed";

export interface DiffLine {
  kind: DiffLineKind;
  old_line: number | null;
  new_line: number | null;
  content: string;
}

export interface Hunk {
  old_start: number;
  old_lines: number;
  new_start: number;
  new_lines: number;
  header: string;
  lines: DiffLine[];
}

export interface FileDiff {
  path: string;
  old_path: string | null;
  change: FileChangeKind;
  is_binary: boolean;
  additions: number;
  deletions: number;
  hunks: Hunk[];
}

export interface ChangeSet {
  base_sha: string;
  head_sha: string;
  files: FileDiff[];
}

// ───────────────────────── review.rs ─────────────────────────

export type Severity = "critical" | "high" | "medium" | "low" | "info";
export const SEVERITIES: readonly Severity[] = ["critical", "high", "medium", "low", "info"] as const;

export type ConfidenceBand = "high" | "medium" | "low";

export type FindingCategory =
  | "logic_error"
  | "null_reference"
  | "concurrency"
  | "resource_leak"
  | "error_handling"
  | "api_contract"
  | "database"
  | "auth_n"
  | "auth_z"
  | "state_management"
  | "regression"
  | "edge_case"
  | "injection"
  | "secret_exposure"
  | "insecure_config"
  | "vulnerable_dependency"
  | "performance"
  | "architecture"
  | "missing_tests"
  | "code_quality"
  | "style"
  | "custom_rule";

export const FINDING_CATEGORIES: readonly FindingCategory[] = [
  "logic_error",
  "null_reference",
  "concurrency",
  "resource_leak",
  "error_handling",
  "api_contract",
  "database",
  "auth_n",
  "auth_z",
  "state_management",
  "regression",
  "edge_case",
  "injection",
  "secret_exposure",
  "insecure_config",
  "vulnerable_dependency",
  "performance",
  "architecture",
  "missing_tests",
  "code_quality",
  "style",
  "custom_rule",
] as const;

export type FindingSource = "llm" | "static" | "runtime_reproduced";

export type Evidence =
  | { type: "code"; location: CodeLocation; snippet: string }
  | { type: "relationship"; from: string; to: string; relation: string }
  | { type: "rule"; rule_id: string; detail: string }
  | { type: "execution"; test_run_id: string; command: string; exit_code: number; excerpt: string }
  | { type: "reasoning"; text: string };

export interface SuggestedFix {
  description: string;
  replacement: string | null;
  location: CodeLocation;
}

export type FindingStatus = "open" | "resolved" | "dismissed" | "rejected";

export interface ValidationCheck {
  name: string;
  passed: boolean;
  detail: string;
}

export interface ValidationReport {
  passed: boolean;
  checks: ValidationCheck[];
}

export interface Finding {
  id: Uuid;
  title: string;
  body: string;
  category: FindingCategory;
  severity: Severity;
  /** 0..1 */
  confidence: number;
  source: FindingSource;
  location: CodeLocation;
  related: CodeLocation[];
  evidence: Evidence[];
  suggested_fix: SuggestedFix | null;
  agents: AgentKind[];
  provider: string | null;
  rule_id: string | null;
  fingerprint: string;
  status: FindingStatus;
  validation: ValidationReport | null;
}

export interface FileSummary {
  path: string;
  summary: string;
}

export interface ReviewStats {
  files_reviewed: number;
  agent_tasks: number;
  tasks_failed: number;
  candidates: number;
  duplicates_merged: number;
  rejected_by_validation: number;
  runtime_reproduced: number;
  llm_requests: number;
  llm_failed?: number;
  input_tokens: number;
  output_tokens: number;
  duration_ms: number;
}

// ───────────────────────── agent.rs ─────────────────────────

export type AgentKind =
  | "logic"
  | "security"
  | "performance"
  | "architecture"
  | "testing"
  | "regression"
  | "quality";

export const AGENT_KINDS: readonly AgentKind[] = [
  "logic",
  "security",
  "performance",
  "architecture",
  "testing",
  "regression",
  "quality",
] as const;

export type TaskStatus =
  | "pending"
  | "running"
  | "succeeded"
  | "failed"
  | "timed_out"
  | "cancelled"
  | "skipped";

export type TaskScope =
  | { type: "files"; paths: string[] }
  | { type: "symbol"; symbol_id: string }
  | { type: "verify"; finding_fingerprint: string }
  | { type: "change_set" };

export type AgentStep =
  | { type: "retrieve"; tool: string; query: string; results: number }
  | { type: "analyze"; analyzer: string; candidates: number }
  | {
      type: "model_call";
      provider: string;
      model: string;
      input_tokens: number;
      output_tokens: number;
      latency_ms: number;
    }
  | { type: "note"; message: string };

export interface AgentEvent {
  task_id: Uuid;
  agent: AgentKind;
  at: Timestamp;
  step: AgentStep;
}

export interface AgentNote {
  location: CodeLocation | null;
  text: string;
  evidence: Evidence[];
}

/** Live progress event (SSE). Internally tagged by `event`. */
export type ProgressEvent =
  | { event: "stage"; stage: string; message: string }
  | { event: "task_started"; task_id: Uuid; agent: AgentKind; objective: string }
  | { event: "task_finished"; task_id: Uuid; agent: AgentKind; status: TaskStatus; findings: number }
  | { event: "log"; level: string; message: string }
  | { event: "progress"; done: number; total: number }
  | { event: "completed"; summary: string }
  | { event: "failed"; error: string };

// ───────────────────────── config.rs ─────────────────────────

export type Strictness = "low" | "medium" | "high";

/**
 * What is posted inline (CodeRabbit-style). Strictness decides what is reported at
 * all; the profile decides what earns an inline comment. The rest goes to a
 * collapsed section of the summary.
 */
export type ReviewProfile = "quiet" | "chill" | "assertive";
export const REVIEW_PROFILES: readonly ReviewProfile[] = ["quiet", "chill", "assertive"] as const;

/** camelCase, as in `mantis.json`. The server rejects unknown keys. */
export interface ReviewConfig {
  profile: ReviewProfile;
  strictness: Strictness;
  ignorePatterns: string[];
  enabledAgents: AgentKind[];
  autoReview: boolean;
  reviewDrafts: boolean;
  triggerOnUpdates: boolean;
  /** Inline-comment budget; overflow moves to a collapsed section of the summary. */
  maxComments: number;
  minSeverity: Severity;
  minConfidence: number;
  postSummary: boolean;
  updateExistingSummary: boolean;
  includeDiagram: boolean;
  runtimeValidation: boolean;
  rules: string[];
  /** Resolve MANTIS threads on the SCM once a later push fixes the finding. */
  resolveFixedThreads: boolean;
  autofix: boolean;
  /** "Fix in Cursor" / "Fix in MANTIS" links on comments. */
  fixLinks: boolean;
  /** How "no related tests" is reported: one summary line (default), a comment per file, or not at all. */
  missingTests: "summary" | "comments" | "off";
  /** Above this many changed lines (or `largePrFiles` files) the summary shows a large-PR note. */
  largePrLines: number;
  largePrFiles: number;
  /** Skip the review (and ask to split) above this many changed lines; 0 = never. */
  skipReviewAboveLines: number;
}

/** Mirrors `ReviewConfig::default()` in config.rs. Used only to fill absent keys. */
export const DEFAULT_REVIEW_CONFIG: ReviewConfig = {
  profile: "chill",
  strictness: "medium",
  ignorePatterns: [
    "**/*.lock",
    "**/package-lock.json",
    "**/yarn.lock",
    "**/pnpm-lock.yaml",
    "**/bun.lockb",
    "**/Package.resolved",
    "**/go.sum",
    "**/generated/**",
    "**/gen/**",
    "**/__generated__/**",
    "**/*.generated.*",
    "**/*.tsbuildinfo",
    "**/dist/**",
    "**/vendor/**",
    "**/*.min.js",
    "**/*.min.css",
    "**/*.map",
  ],
  enabledAgents: [...AGENT_KINDS],
  autoReview: true,
  reviewDrafts: false,
  triggerOnUpdates: true,
  maxComments: 20,
  minSeverity: "low",
  minConfidence: 0.5,
  postSummary: true,
  updateExistingSummary: true,
  includeDiagram: true,
  runtimeValidation: false,
  rules: [],
  resolveFixedThreads: true,
  autofix: true,
  fixLinks: true,
  missingTests: "summary",
  largePrLines: 500,
  largePrFiles: 10,
  skipReviewAboveLines: 0,
};

// ───────────────────────── pr_size.rs ─────────────────────────

/** XS ≤ 50 · S ≤ 200 · M ≤ 500 · L ≤ 1000 · XL above (changed lines). */
export type SizeBucket = "XS" | "S" | "M" | "L" | "XL";

/** One suggested smaller PR. Parts are ordered: each depends only on earlier parts. */
export interface SplitPart {
  title: string;
  files: string[];
  lines: number;
  /** 0-based indices of earlier parts this one builds on. */
  depends_on: number[];
  /** Pathspecs for `gt split --by-file`. */
  pathspecs: string[];
}

/** Graphite-style PR size report recorded with each review. */
export interface PrSizeReport {
  /** Changed lines (additions + deletions) in reviewed files. */
  lines: number;
  additions: number;
  deletions: number;
  files: number;
  /** Changed files left out of the count (lock files, generated, ignored). */
  excluded_files: number;
  bucket: SizeBucket;
  /** Above the configured line or file threshold. */
  large: boolean;
  split: SplitPart[];
}

// ───────────────────────── fix.rs ─────────────────────────

/** GET /findings/:id/fix — one-click hand-off to a coding agent. */
export interface FindingFix {
  finding_id: Uuid;
  /** Agent-ready prompt. */
  prompt: string;
  /** cursor://anysphere.cursor-deeplink/prompt?text=… */
  cursor_url: string;
  /** https://cursor.com/link/prompt?text=… */
  cursor_web_url: string;
  /** claude '<prompt>' */
  claude_code_command: string;
  /** `git apply`-able unified diff, when the finding has a concrete replacement. */
  patch: string | null;
  patch_filename: string;
  branch: string;
  head_sha: string;
}

// ───────────────────────── feedback.rs ─────────────────────────

/** One voted-on finding. */
export interface FeedbackExample {
  category: FindingCategory;
  title: string;
  path: string;
  /** Reason given with the vote or in a reply, if any. */
  reason: string | null;
}

export interface FeedbackTuning {
  /** Net-downvoted or dismissed findings: "stop making these comments". */
  rejected: FeedbackExample[];
  /** Net-upvoted findings: "make more comments like this". */
  endorsed: FeedbackExample[];
}

/** Per-category learning counters (`learning_stats` row). */
export interface LearningStat {
  repo_id?: Uuid;
  category: FindingCategory | string;
  made: number;
  addressed: number;
  upvotes: number;
  downvotes: number;
}

// ───────────────────────── context.rs / testing.rs ─────────────────────────

export interface SearchHit {
  location: CodeLocation;
  snippet: string;
  score: number;
  symbol_id: string | null;
}

export type TestRunKind = "existing_suite" | "generated_test" | "reproduction";
/** DB status for a test run (superset of core `TestOutcome`). */
export type TestRunStatus =
  | "queued"
  | "running"
  | "passed"
  | "failed"
  | "error"
  | "blocked"
  | "timed_out"
  | "skipped";

// ═════════════════════════ API DTOs ═════════════════════════

export interface ApiErrorBody {
  error: { code: string; message: string };
}

export type Role = "owner" | "admin" | "member" | "viewer";

export interface User {
  id: Uuid;
  login: string;
  name: string | null;
  email: string | null;
  avatar_url: string | null;
}

export interface Org {
  id: Uuid;
  name: string;
  slug: string;
  created_at?: Timestamp;
}

/** GET /auth/me */
export interface Me {
  user: User;
  org: Org | null;
  role: Role;
  /** Present when the user belongs to several orgs. */
  orgs?: Array<Org & { role: Role }>;
  auth_mode?: "dev" | "github";
}

/** GET /org/members */
export interface Member {
  user_id: Uuid;
  login: string;
  name: string | null;
  avatar_url: string | null;
  role: Role;
  created_at: Timestamp;
}

export type RepoProvider = "github" | "gitlab" | "bitbucket" | "local";
export type RepoStatus = "pending" | "indexing" | "ready" | "failed" | "disabled";

export interface LanguageStat {
  language: Language | string;
  files: number;
  lines?: number;
}

export interface RepoStats {
  files?: number;
  symbols?: number;
  edges?: number;
  lines?: number;
  /** Either `[["rust", 12], ...]` (core tuple form) or `LanguageStat[]` or `{rust: 12}`. */
  languages?: Array<[string, number]> | LanguageStat[] | Record<string, number>;
}

export interface Repository {
  id: Uuid;
  provider: RepoProvider;
  owner: string;
  name: string;
  clone_url: string;
  default_branch: string;
  private: boolean;
  /** Set when the GitHub App (or a GitLab/Bitbucket token) covers the repository; null for read-only public repos. */
  integration_id?: Uuid | null;
  status: RepoStatus;
  last_indexed_sha: string | null;
  last_indexed_at: Timestamp | null;
  /** Repo-level overrides only. Effective = org defaults ⊕ settings. */
  settings: Partial<ReviewConfig>;
  stats: RepoStats;
  created_at: Timestamp;
}

/** GET /repos/:id adds these to the repository. */
/** What `DELETE /repos/:id/learning` clears: votes and counters, `@mantis remember` rules, or both. */
export type LearningResetScope = "feedback" | "rules" | "all";

export interface LearningResetResult {
  scope: LearningResetScope;
  removed: { feedback: number; stats: number; rules: number };
}

export interface RepositoryDetail extends Repository {
  latest_index_run?: IndexRun | null;
  effective_settings?: Partial<ReviewConfig>;
  learning?: LearningStat[];
  /** Categories feedback learning currently suppresses (never logic/security). */
  suppressed_categories?: FindingCategory[];
  feedback_tuning?: FeedbackTuning;
}

export type ConnectRepoRequest =
  | { provider: "local"; path: string }
  | { provider: "github"; owner: string; name: string };

/** GET /github/repos: the signed-in user's public repositories and those of their public organizations. */
export interface GithubUserRepo {
  owner: string;
  name: string;
  description?: string | null;
  private: boolean;
  fork: boolean;
  language?: string | null;
  stars?: number | null;
  pushed_at?: Timestamp | null;
  /** connected: in this organization · elsewhere: connected by another MANTIS account · available */
  status: "connected" | "elsewhere" | "available";
  repo_id?: Uuid | null;
  /** GitHub page that installs the App with this repository preselected. */
  install_url?: string | null;
}

export interface GithubUserReposResponse {
  login: string;
  repositories: GithubUserRepo[];
}

/** "Ask MANTIS": a code location an answer was grounded in. */
export interface ChatSource {
  path: string;
  start_line: number;
  end_line: number;
  /** The answer cites it (otherwise it was retrieved only). */
  cited: boolean;
}

export interface ChatThread {
  id: Uuid;
  org_id: Uuid;
  repo_id: Uuid;
  pr_id: Uuid | null;
  user_id: Uuid | null;
  origin: "dashboard" | "github" | "gitlab" | "bitbucket";
  title: string;
  created_at: Timestamp;
  updated_at: Timestamp;
}

export interface ChatMessage {
  id: Uuid;
  thread_id: Uuid;
  role: "user" | "assistant";
  content: string;
  sources: ChatSource[];
  providers: string[];
  status: "pending" | "done" | "failed";
  error: string | null;
  created_at: Timestamp;
}

/** GET /repos/:id/github-pulls */
export interface GithubOpenPull {
  number: number;
  title: string;
  author?: string | null;
  draft?: boolean | null;
  updated_at?: Timestamp | null;
  url?: string | null;
}

export type IndexRunStatus = "queued" | "running" | "succeeded" | "failed";

export interface IndexRun {
  id: Uuid;
  repo_id: Uuid;
  commit_sha: string;
  base_sha: string | null;
  mode: "full" | "incremental";
  status: IndexRunStatus;
  files_total: number;
  files_parsed: number;
  files_skipped: number;
  symbols: number;
  edges: number;
  error: string | null;
  started_at: Timestamp | null;
  finished_at: Timestamp | null;
  created_at: Timestamp;
}

/** GET /repos/:id/tree — flat list of indexed files. */
export interface TreeEntry {
  path: string;
  language?: Language | string;
  line_count?: number;
  size_bytes?: number;
}

/** GET /repos/:id/file?path= */
export interface FileContent {
  path: string;
  language?: Language | string;
  content: string;
  line_count?: number;
}

export interface GraphNode {
  /** Symbol id (`path::qualified`) or file path. */
  id: string;
  name: string;
  kind: SymbolKind | "file";
  path?: string | null;
  line?: number | null;
}

/** GET /repos/:id/graph?path=|symbol=&depth= */
export interface GraphResponse {
  root: string;
  nodes: GraphNode[];
  edges: Edge[];
}

export interface Branch {
  name: string;
  sha?: string;
  is_default?: boolean;
}

export type KnowledgeKind = "index" | "module" | "flow" | "conventions" | "instructions" | "reverts";

export interface KnowledgeDoc {
  id: Uuid;
  slug: string;
  kind: KnowledgeKind;
  title: string;
  /** Absent in list responses. */
  content?: string;
  /** 'static' | 'mock:...' | 'anthropic:...' | 'user' */
  generated_by: string;
  source_sha: string | null;
  updated_at: Timestamp;
}

export type PullState = "open" | "closed" | "merged";
export type ReviewStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";
export type ReviewTrigger = "opened" | "pushed" | "manual" | "mention" | "api";

export interface RepoRef {
  id: Uuid;
  provider: RepoProvider;
  owner: string;
  name: string;
}

/** Compact review info embedded in PR list rows. */
export interface ReviewBrief {
  id: Uuid;
  status: ReviewStatus;
  merge_score: number | null;
  finding_counts: Partial<Record<Severity, number>>;
  providers: string[];
  created_at: Timestamp;
  finished_at?: Timestamp | null;
  /** Present when the server includes the latest review's size report. */
  size_report?: PrSizeReport | null;
}

export interface PullRequest {
  id: Uuid;
  repo_id: Uuid;
  repo?: RepoRef;
  number: number;
  title: string;
  body: string;
  author: string;
  base_ref: string;
  head_ref: string;
  base_sha: string;
  head_sha: string;
  state: PullState;
  draft: boolean;
  url: string | null;
  labels: string[];
  additions: number;
  deletions: number;
  changed_files: number;
  opened_at: Timestamp;
  updated_at: Timestamp;
  latest_review?: ReviewBrief | null;
}

export interface LocalPullRequest {
  base: string;
  head: string;
  title: string;
  body: string;
}

/** Finding as persisted (core Finding + row context). */
export interface FindingRecord extends Finding {
  review_id?: Uuid;
  pr_id?: Uuid;
  repo_id?: Uuid;
  created_at?: Timestamp;
  resolved_at?: Timestamp | null;
  feedback?: { upvotes: number; downvotes: number; mine?: "upvote" | "downvote" | null };
}

/** GET /findings rows carry PR + repo context for linking. */
export interface FindingListItem extends FindingRecord {
  pr?: { id: Uuid; number: number; title: string };
  repo?: RepoRef;
}

export interface AgentTaskRecord {
  id: Uuid;
  review_id: Uuid;
  agent: AgentKind;
  scope: TaskScope;
  objective: string;
  depends_on: Uuid[];
  status: TaskStatus;
  attempt: number;
  /** Number of findings this task produced. */
  findings: number;
  notes: AgentNote[];
  error: string | null;
  started_at: Timestamp | null;
  finished_at: Timestamp | null;
  duration_ms: number | null;
}

export interface AgentEventRecord {
  id?: number;
  task_id: Uuid;
  agent?: AgentKind;
  at: Timestamp;
  step: AgentStep;
}

export interface Review {
  id: Uuid;
  pr_id: Uuid;
  repo_id: Uuid;
  head_sha: string;
  base_sha: string;
  trigger: ReviewTrigger;
  status: ReviewStatus;
  summary: string | null;
  file_summaries: FileSummary[];
  merge_score: number | null;
  diagram: string | null;
  stats: Partial<ReviewStats>;
  /** Every provider id used; any 'mock:*' entry marks mock analysis. */
  providers: string[];
  posted: boolean;
  error: string | null;
  started_at: Timestamp | null;
  finished_at: Timestamp | null;
  created_at: Timestamp;
  /** Included by GET /reviews/:id. May contain status=rejected entries. */
  findings?: FindingRecord[];
  /** Optional separate list of rejected findings. */
  rejected?: FindingRecord[];
  tasks?: AgentTaskRecord[];
  /** Changed-size report (null for reviews recorded before size reports existed). */
  size_report?: PrSizeReport | null;
}

export interface TestRun {
  id: Uuid;
  review_id: Uuid | null;
  repo_id: Uuid;
  finding_fingerprint: string | null;
  kind: TestRunKind;
  image: string;
  command: string;
  generated_code: string | null;
  status: TestRunStatus;
  exit_code: number | null;
  stdout: string | null;
  stderr: string | null;
  blocker: string | null;
  duration_ms: number | null;
  created_at: Timestamp;
  finished_at: Timestamp | null;
}

export type FeedbackKind = "upvote" | "downvote";

export interface Rule {
  id: Uuid;
  org_id?: Uuid;
  repo_id: Uuid | null;
  text: string;
  scope: string[];
  severity: Severity;
  enabled: boolean;
  /** "user" | "config_file" | "instruction_file" | "learned" (`@mantis remember …`). */
  origin: string;
  hits: number;
  created_at?: Timestamp;
}

export type RuleInput = Pick<Rule, "text" | "scope" | "severity" | "enabled" | "repo_id">;

export interface AnalyticsOverview {
  days: number;
  reviews: number;
  prs_reviewed: number;
  findings_total: number;
  findings_by_severity: Partial<Record<Severity, number>>;
  findings_by_category: Partial<Record<FindingCategory, number>>;
  /** 0..1 */
  addressed_rate: number | null;
  runtime_reproduced: number;
  upvotes: number;
  downvotes: number;
  top_repos: Array<{
    repo_id: Uuid;
    full_name: string;
    reviews: number;
    findings: number;
    addressed_rate: number | null;
  }>;
}

export type TimeseriesMetric = "reviews" | "findings" | "addressed_rate" | "feedback";

/** Each point has `date` (YYYY-MM-DD) and one numeric field per series. */
export interface Timeseries {
  metric: TimeseriesMetric;
  series: string[];
  points: Array<{ date: string } & Record<string, number | string | null>>;
}

export interface GithubInstallation {
  id: Uuid;
  external_id: string | null;
  account: string | null;
  status: string;
  created_at?: Timestamp;
  repositories?: Array<{ owner: string; name: string; private?: boolean; connected?: boolean }>;
}

/** GET /integrations */
export interface IntegrationsResponse {
  github: {
    configured: boolean;
    app_slug?: string | null;
    app_id?: string | null;
    install_url?: string | null;
    oauth_configured?: boolean;
    installations: GithubInstallation[];
  };
  webhook_url: string;
  webhook_secret_configured?: boolean;
  local?: { supported: boolean; allowed_roots?: string[] };
}

export interface AiProviderStatus {
  /** e.g. "mock", "anthropic", "gemini" */
  id: string;
  name?: string;
  configured: boolean;
  models: string[];
  /** Name of the env var the server reads (never its value). */
  env_var?: string | null;
}

export interface AiRoleRoute {
  role: string;
  chain: Array<{ provider: string; model: string }>;
  /** First configured provider in the chain; "mock" when nothing is configured. */
  effective_provider: string;
  effective_model?: string | null;
}

/** GET /settings/ai */
export interface AiSettings {
  providers: AiProviderStatus[];
  roles: AiRoleRoute[];
}

export type JobStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface Job {
  id: Uuid;
  kind: string;
  payload: Record<string, unknown>;
  status: JobStatus;
  attempts: number;
  max_attempts?: number;
  last_error: string | null;
  run_at?: Timestamp;
  locked_at?: Timestamp | null;
  created_at: Timestamp;
  finished_at: Timestamp | null;
  /** Optional human label, e.g. "acme/api #42". */
  label?: string | null;
}

/** GET /events — global progress. ProgressEvent plus routing fields. */
export type GlobalEvent = ProgressEvent & {
  job_id?: Uuid;
  kind?: string;
  repo_id?: Uuid;
  review_id?: Uuid;
  pr_id?: Uuid;
  index_run_id?: Uuid;
};

export interface Health {
  status: string;
  db?: string | boolean;
  redis?: string | boolean;
  docker?: string | boolean;
}
