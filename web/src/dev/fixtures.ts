/**
 * FAKE FIXTURE DATA — for vitest unit tests and the Playwright suite
 * (e2e/*.spec.ts via e2e/support.ts) ONLY. Nothing in the application imports this module, and a
 * unit test (src/test/no-fixtures-in-app.test.ts) enforces that, so it can
 * never reach the production bundle. Every name here is invented.
 */
import type {
  AgentEventRecord,
  AgentTaskRecord,
  AiSettings,
  AnalyticsOverview,
  ChangeSet,
  FeedbackTuning,
  FileDiff,
  FindingFix,
  FindingListItem,
  FindingRecord,
  Hunk,
  GraphResponse,
  IndexRun,
  IntegrationsResponse,
  Job,
  KnowledgeDoc,
  LearningStat,
  Me,
  Member,
  PullRequest,
  PrSizeReport,
  Repository,
  RepositoryDetail,
  Review,
  ReviewConfig,
  Rule,
  Symbol,
  TestRun,
  Timeseries,
  TreeEntry,
} from "@/api/types";

export const FIXTURE_MARKER = "__MANTIS_FAKE_FIXTURES__";

const NOW = Date.parse("2026-11-28T12:00:00Z");
const ago = (min: number) => new Date(NOW - min * 60_000).toISOString();
const uuid = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

export const ids = {
  org: uuid(1),
  user: uuid(2),
  repoApi: uuid(10),
  repoWeb: uuid(11),
  pr42: uuid(20),
  pr41: uuid(21),
  /** Large PR whose review carries a size report with a suggested split. */
  pr44: uuid(24),
  review: uuid(30),
  reviewOld: uuid(31),
  reviewLarge: uuid(34),
  f1: uuid(40),
  f2: uuid(41),
  f3: uuid(42),
  f4: uuid(43),
  fRej: uuid(44),
  t: (n: number) => uuid(100 + n),
  run1: uuid(60),
  run2: uuid(61),
  run3: uuid(62),
};

export const me: Me = {
  user: { id: ids.user, login: "fixture-dev", name: "Fixture Developer", email: null, avatar_url: null },
  org: { id: ids.org, name: "Fixture Org (fake data)", slug: "fixture-org" },
  role: "owner",
  auth_mode: "dev",
};

export const aiSettings: AiSettings = {
  providers: [
    { id: "mock", name: "Mock (deterministic)", configured: true, models: ["deterministic"], env_var: null },
    { id: "anthropic", name: "Anthropic", configured: false, models: [], env_var: "ANTHROPIC_API_KEY" },
    { id: "gemini", name: "Google Gemini", configured: false, models: [], env_var: "GEMINI_API_KEY" },
  ],
  roles: ["logic", "security", "performance", "architecture", "testing", "regression", "quality", "summary"].map((role) => ({
    role,
    chain: [{ provider: "anthropic", model: "claude-model" }],
    effective_provider: "mock",
    effective_model: "deterministic",
  })),
};

export const repos: Repository[] = [
  {
    id: ids.repoApi,
    provider: "github",
    integration_id: uuid(50),
    owner: "example",
    name: "fixture-api",
    clone_url: "https://github.com/example/fixture-api.git",
    default_branch: "main",
    private: true,
    status: "ready",
    last_indexed_sha: "9f3c2a1b7e6d5c4b3a291807f6e5d4c3b2a19087",
    last_indexed_at: ago(42),
    settings: { strictness: "high", runtimeValidation: true },
    stats: { files: 412, symbols: 3870, edges: 11240, lines: 58210, languages: [["rust", 288], ["typescript", 96], ["python", 21], ["unknown", 7]] },
    created_at: ago(60 * 24 * 20),
  },
  {
    id: ids.repoWeb,
    provider: "local",
    owner: "local",
    name: "fixture-web",
    clone_url: "/srv/code/fixture-web",
    default_branch: "main",
    private: true,
    status: "indexing",
    last_indexed_sha: "11aa22bb33cc44dd55ee66ff7788990011223344",
    last_indexed_at: ago(60 * 26),
    settings: {},
    stats: { files: 188, symbols: 1402, edges: 3920, lines: 20110, languages: { tsx: 120, typescript: 61, javascript: 7 } },
    created_at: ago(60 * 24 * 8),
  },
];

export const indexRuns: IndexRun[] = [
  { id: uuid(70), repo_id: ids.repoApi, commit_sha: "9f3c2a1b7e6d", base_sha: "7a6b5c4d3e2f", mode: "incremental", status: "succeeded", files_total: 37, files_parsed: 36, files_skipped: 1, symbols: 3870, edges: 11240, error: null, started_at: ago(43), finished_at: ago(42.6), created_at: ago(43) },
  { id: uuid(71), repo_id: ids.repoApi, commit_sha: "7a6b5c4d3e2f", base_sha: null, mode: "full", status: "succeeded", files_total: 410, files_parsed: 403, files_skipped: 7, symbols: 3851, edges: 11190, error: null, started_at: ago(60 * 30), finished_at: ago(60 * 30 - 1.4), created_at: ago(60 * 30) },
  { id: uuid(72), repo_id: ids.repoApi, commit_sha: "5e4d3c2b1a09", base_sha: null, mode: "full", status: "failed", files_total: 0, files_parsed: 0, files_skipped: 0, symbols: 0, edges: 0, error: "git fetch failed: authentication required", started_at: ago(60 * 31), finished_at: ago(60 * 31 - 0.1), created_at: ago(60 * 31) },
];

export const tree: TreeEntry[] = [
  "Cargo.toml",
  "README.md",
  "src/main.rs",
  "src/lib.rs",
  "src/db/mod.rs",
  "src/db/users.rs",
  "src/db/pool.rs",
  "src/api/mod.rs",
  "src/api/handlers.rs",
  "src/api/auth.rs",
  "src/api/middleware.rs",
  "src/billing/invoice.rs",
  "tests/users_test.rs",
  "web/src/App.tsx",
  "web/src/api/client.ts",
].map((path, i) => ({ path, language: path.endsWith(".rs") ? "rust" : path.endsWith(".tsx") ? "tsx" : path.endsWith(".ts") ? "typescript" : "unknown", line_count: 40 + i * 17, size_bytes: 1200 + i * 300 }));

export const usersRs = `use crate::db::pool::Pool;
use crate::error::Result;

/// Look up a user by login. Returns None when no row matches.
pub async fn find_by_login(pool: &Pool, login: &str) -> Result<Option<User>> {
    let sql = format!("SELECT id, login, email FROM users WHERE login = '{}'", login);
    let row = pool.query_opt(&sql).await?;
    Ok(row.map(User::from_row))
}

pub async fn list_active(pool: &Pool, limit: i64) -> Result<Vec<User>> {
    let rows = pool
        .query("SELECT id, login, email FROM users WHERE active = true LIMIT $1", &[&limit])
        .await?;
    Ok(rows.into_iter().map(User::from_row).collect())
}

pub async fn deactivate(pool: &Pool, id: i64) -> Result<()> {
    pool.execute("UPDATE users SET active = false WHERE id = $1", &[&id]).await?;
    Ok(())
}
`;

export const symbols: Symbol[] = [
  { id: "src/db/users.rs::find_by_login", name: "find_by_login", qualified_name: "db::users::find_by_login", kind: "function", language: "rust", location: { path: "src/db/users.rs", lines: { start: 5, end: 9 } }, signature: "pub async fn find_by_login(pool: &Pool, login: &str) -> Result<Option<User>>", doc: "Look up a user by login.", parent: null, exported: true },
  { id: "src/db/users.rs::list_active", name: "list_active", qualified_name: "db::users::list_active", kind: "function", language: "rust", location: { path: "src/db/users.rs", lines: { start: 11, end: 16 } }, signature: "pub async fn list_active(pool: &Pool, limit: i64) -> Result<Vec<User>>", doc: null, parent: null, exported: true },
  { id: "src/db/users.rs::deactivate", name: "deactivate", qualified_name: "db::users::deactivate", kind: "function", language: "rust", location: { path: "src/db/users.rs", lines: { start: 18, end: 21 } }, signature: "pub async fn deactivate(pool: &Pool, id: i64) -> Result<()>", doc: null, parent: null, exported: true },
];

export const graph: GraphResponse = {
  root: "src/db/users.rs::find_by_login",
  nodes: [
    { id: "src/db/users.rs::find_by_login", name: "find_by_login", kind: "function", path: "src/db/users.rs", line: 5 },
    { id: "src/api/auth.rs::login", name: "login", kind: "function", path: "src/api/auth.rs", line: 22 },
    { id: "src/api/handlers.rs::get_profile", name: "get_profile", kind: "function", path: "src/api/handlers.rs", line: 48 },
    { id: "src/api/handlers.rs::admin_lookup", name: "admin_lookup", kind: "function", path: "src/api/handlers.rs", line: 91 },
    { id: "src/api/mod.rs::router", name: "router", kind: "function", path: "src/api/mod.rs", line: 10 },
    { id: "src/db/pool.rs::Pool::query_opt", name: "query_opt", kind: "method", path: "src/db/pool.rs", line: 61 },
    { id: "src/db/users.rs::User::from_row", name: "from_row", kind: "method", path: "src/db/users.rs", line: 30 },
    { id: "src/db/pool.rs", name: "pool.rs", kind: "file", path: "src/db/pool.rs", line: null },
  ],
  edges: [
    { from: "src/api/auth.rs::login", to: "src/db/users.rs::find_by_login", kind: "calls", site: { path: "src/api/auth.rs", lines: { start: 31, end: 31 } }, resolved: true },
    { from: "src/api/handlers.rs::get_profile", to: "src/db/users.rs::find_by_login", kind: "calls", site: { path: "src/api/handlers.rs", lines: { start: 55, end: 55 } }, resolved: true },
    { from: "src/api/handlers.rs::admin_lookup", to: "src/db/users.rs::find_by_login", kind: "calls", site: null, resolved: false },
    { from: "src/api/mod.rs::router", to: "src/api/auth.rs::login", kind: "references", site: null, resolved: true },
    { from: "src/api/mod.rs::router", to: "src/api/handlers.rs::get_profile", kind: "references", site: null, resolved: true },
    { from: "src/db/users.rs::find_by_login", to: "src/db/pool.rs::Pool::query_opt", kind: "calls", site: { path: "src/db/users.rs", lines: { start: 7, end: 7 } }, resolved: true },
    { from: "src/db/users.rs::find_by_login", to: "src/db/users.rs::User::from_row", kind: "calls", site: { path: "src/db/users.rs", lines: { start: 8, end: 8 } }, resolved: true },
    { from: "src/db/users.rs::find_by_login", to: "src/db/pool.rs", kind: "imports", site: null, resolved: true },
  ],
};

const usersDiff: FileDiff = {
  path: "src/db/users.rs",
  old_path: null,
  change: "modified",
  is_binary: false,
  additions: 6,
  deletions: 3,
  hunks: [
    {
      old_start: 3,
      old_lines: 8,
      new_start: 3,
      new_lines: 8,
      header: "@@ -3,8 +3,8 @@ use crate::error::Result;",
      lines: [
        { kind: "context", old_line: 3, new_line: 3, content: "" },
        { kind: "context", old_line: 4, new_line: 4, content: "/// Look up a user by login. Returns None when no row matches." },
        { kind: "context", old_line: 5, new_line: 5, content: "pub async fn find_by_login(pool: &Pool, login: &str) -> Result<Option<User>> {" },
        { kind: "removed", old_line: 6, new_line: null, content: '    let row = pool.query_opt("SELECT id, login, email FROM users WHERE login = $1", &[&login]).await?;' },
        { kind: "added", old_line: null, new_line: 6, content: `    let sql = format!("SELECT id, login, email FROM users WHERE login = '{}'", login);` },
        { kind: "added", old_line: null, new_line: 7, content: "    let row = pool.query_opt(&sql).await?;" },
        { kind: "context", old_line: 7, new_line: 8, content: "    Ok(row.map(User::from_row))" },
        { kind: "context", old_line: 8, new_line: 9, content: "}" },
        { kind: "context", old_line: 9, new_line: 10, content: "" },
      ],
    },
    {
      old_start: 17,
      old_lines: 5,
      new_start: 17,
      new_lines: 6,
      header: "@@ -17,5 +17,6 @@ pub async fn list_active(pool: &Pool, limit: i64) -> Result<Vec<User>> {",
      lines: [
        { kind: "context", old_line: 17, new_line: 17, content: "" },
        { kind: "context", old_line: 18, new_line: 18, content: "pub async fn deactivate(pool: &Pool, id: i64) -> Result<()> {" },
        { kind: "removed", old_line: 19, new_line: null, content: '    pool.execute("UPDATE users SET active = false WHERE id = $1", &[&id]).await?;' },
        { kind: "added", old_line: null, new_line: 19, content: '    let _ = pool.execute("UPDATE users SET active = false WHERE id = $1", &[&id]).await;' },
        { kind: "added", old_line: null, new_line: 20, content: '    tracing::info!("deactivated user {}", id);' },
        { kind: "context", old_line: 20, new_line: 21, content: "    Ok(())" },
        { kind: "removed", old_line: 21, new_line: null, content: "}" },
        { kind: "added", old_line: null, new_line: 22, content: "}" },
      ],
    },
  ],
};

const handlersDiff: FileDiff = {
  path: "src/api/handlers.rs",
  old_path: null,
  change: "modified",
  is_binary: false,
  additions: 4,
  deletions: 1,
  hunks: [
    {
      old_start: 88,
      old_lines: 6,
      new_start: 88,
      new_lines: 9,
      header: "@@ -88,6 +88,9 @@ impl Handlers {",
      lines: [
        { kind: "context", old_line: 88, new_line: 88, content: "" },
        { kind: "context", old_line: 89, new_line: 89, content: '#[get("/admin/users/:login")]' },
        { kind: "removed", old_line: 90, new_line: null, content: "pub async fn admin_lookup(State(s): State<App>, _admin: RequireAdmin, Path(login): Path<String>) -> Response {" },
        { kind: "added", old_line: null, new_line: 90, content: "pub async fn admin_lookup(State(s): State<App>, Path(login): Path<String>) -> Response {" },
        { kind: "added", old_line: null, new_line: 91, content: "    for _ in 0..3 {" },
        { kind: "added", old_line: null, new_line: 92, content: "        let _ = users::find_by_login(&s.pool, &login).await;" },
        { kind: "added", old_line: null, new_line: 93, content: "    }" },
        { kind: "context", old_line: 91, new_line: 94, content: "    let user = users::find_by_login(&s.pool, &login).await?;" },
        { kind: "context", old_line: 92, new_line: 95, content: "    Json(user).into_response()" },
        { kind: "context", old_line: 93, new_line: 96, content: "}" },
      ],
    },
  ],
};

const cargoDiff: FileDiff = {
  path: "Cargo.toml",
  old_path: null,
  change: "modified",
  is_binary: false,
  additions: 1,
  deletions: 0,
  hunks: [
    {
      old_start: 12,
      old_lines: 3,
      new_start: 12,
      new_lines: 4,
      header: "@@ -12,3 +12,4 @@ [dependencies]",
      lines: [
        { kind: "context", old_line: 12, new_line: 12, content: 'tokio = { version = "1", features = ["full"] }' },
        { kind: "context", old_line: 13, new_line: 13, content: 'serde = { version = "1", features = ["derive"] }' },
        { kind: "added", old_line: null, new_line: 14, content: 'tracing = "0.1"' },
        { kind: "context", old_line: 14, new_line: 15, content: 'sqlx = { version = "0.8" }' },
      ],
    },
  ],
};

export const diff: ChangeSet = { base_sha: "7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b", head_sha: "c0ffee1234567890abcdef1234567890abcdef12", files: [usersDiff, handlersDiff, cargoDiff] };

const baseFinding = { related: [], rule_id: null, validation: { passed: true, checks: [{ name: "location_exists", passed: true, detail: "line exists at head" }] }, review_id: ids.review, pr_id: ids.pr42, repo_id: ids.repoApi, created_at: ago(18) };

export const findings: FindingRecord[] = [
  {
    ...baseFinding,
    id: ids.f1,
    title: "SQL injection: login interpolated into query string",
    body: "`find_by_login` now builds SQL with `format!` and passes the caller-controlled `login` straight into the query. The previous version used a bound parameter (`$1`).\n\n`login` reaches this function from the public `POST /auth/login` handler, so any client can inject SQL.",
    category: "injection",
    severity: "critical",
    confidence: 0.93,
    source: "runtime_reproduced",
    location: { path: "src/db/users.rs", lines: { start: 6, end: 7 } },
    evidence: [
      { type: "code", location: { path: "src/db/users.rs", lines: { start: 6, end: 7 } }, snippet: `    let sql = format!("SELECT id, login, email FROM users WHERE login = '{}'", login);\n    let row = pool.query_opt(&sql).await?;` },
      { type: "relationship", from: "api::auth::login", to: "db::users::find_by_login", relation: "calls (public route)" },
      { type: "rule", rule_id: "sec.sql-string-build", detail: "SQL built with format!/concatenation and executed" },
      { type: "execution", test_run_id: ids.run1, command: "cargo test --test repro_sqli", exit_code: 101, excerpt: "thread 'repro_sqli' panicked: expected 1 row for login \"' OR '1'='1\", got 3 rows\ntest repro_sqli ... FAILED" },
    ],
    suggested_fix: {
      description: "Restore the bound parameter.",
      replacement: '    let row = pool.query_opt("SELECT id, login, email FROM users WHERE login = $1", &[&login]).await?;',
      location: { path: "src/db/users.rs", lines: { start: 6, end: 7 } },
    },
    agents: ["security", "testing"],
    provider: "mock:deterministic",
    fingerprint: "a1b2c3d4e5f60718",
    status: "open",
    feedback: { upvotes: 2, downvotes: 0, mine: null },
  },
  {
    ...baseFinding,
    id: ids.f2,
    title: "Admin route lost its RequireAdmin extractor",
    body: "`admin_lookup` no longer takes `_admin: RequireAdmin`. Its 6 sibling routes under `/admin` all require it, so this endpoint is now reachable by any authenticated user.",
    category: "auth_z",
    severity: "high",
    confidence: 0.86,
    source: "static",
    location: { path: "src/api/handlers.rs", lines: { start: 90, end: 90 } },
    evidence: [
      { type: "code", location: { path: "src/api/handlers.rs", lines: { start: 90, end: 90 } }, snippet: "pub async fn admin_lookup(State(s): State<App>, Path(login): Path<String>) -> Response {" },
      { type: "rule", rule_id: "sec.missing-auth-sibling", detail: "6/6 sibling handlers in /admin use RequireAdmin" },
    ],
    suggested_fix: { description: "Re-add the extractor.", replacement: "pub async fn admin_lookup(State(s): State<App>, _admin: RequireAdmin, Path(login): Path<String>) -> Response {", location: { path: "src/api/handlers.rs", lines: { start: 90, end: 90 } } },
    agents: ["security", "regression"],
    provider: "mock:deterministic",
    fingerprint: "b2c3d4e5f6071829",
    status: "open",
  },
  {
    ...baseFinding,
    id: ids.f3,
    title: "Database error silently discarded in deactivate",
    body: "`let _ = …await` drops the `Result`, and the function still returns `Ok(())`. Callers will report success when the UPDATE failed.",
    category: "error_handling",
    severity: "medium",
    confidence: 0.78,
    source: "static",
    location: { path: "src/db/users.rs", lines: { start: 19, end: 19 } },
    evidence: [{ type: "code", location: { path: "src/db/users.rs", lines: { start: 19, end: 19 } }, snippet: '    let _ = pool.execute("UPDATE users SET active = false WHERE id = $1", &[&id]).await;' }],
    suggested_fix: { description: "Propagate the error.", replacement: '    pool.execute("UPDATE users SET active = false WHERE id = $1", &[&id]).await?;', location: { path: "src/db/users.rs", lines: { start: 19, end: 19 } } },
    agents: ["logic"],
    provider: "mock:deterministic",
    fingerprint: "c3d4e5f607182930",
    status: "open",
  },
  {
    ...baseFinding,
    id: ids.f4,
    title: "Repeated identical query in a loop",
    body: "The loop performs the same lookup three times and discards the results before the real call.",
    category: "performance",
    severity: "low",
    confidence: 0.64,
    source: "llm",
    location: { path: "src/api/handlers.rs", lines: { start: 91, end: 93 } },
    evidence: [{ type: "reasoning", text: "Loop body has no side effects besides the discarded query." }, { type: "code", location: { path: "src/api/handlers.rs", lines: { start: 91, end: 93 } }, snippet: "    for _ in 0..3 {\n        let _ = users::find_by_login(&s.pool, &login).await;\n    }" }],
    suggested_fix: null,
    agents: ["performance"],
    provider: "mock:deterministic",
    fingerprint: "d4e5f60718293041",
    status: "open",
  },
];

export const rejected: FindingRecord[] = [
  {
    ...baseFinding,
    id: ids.fRej,
    title: "Possible missing index on users.login",
    body: "Query filters on `login`; an index may be missing.",
    category: "database",
    severity: "medium",
    confidence: 0.41,
    source: "llm",
    location: { path: "src/db/users.rs", lines: { start: 6, end: 6 } },
    evidence: [{ type: "reasoning", text: "No migration in the diff adds an index." }],
    suggested_fix: null,
    agents: ["performance"],
    provider: "mock:deterministic",
    fingerprint: "e5f6071829304152",
    status: "rejected",
    validation: {
      passed: false,
      checks: [
        { name: "location_exists", passed: true, detail: "line exists at head" },
        { name: "min_confidence", passed: false, detail: "0.41 < configured 0.50" },
        { name: "evidence_strength", passed: false, detail: "only reasoning evidence" },
      ],
    },
  },
];

const T = (n: number, t: Partial<AgentTaskRecord> & Pick<AgentTaskRecord, "agent" | "objective">): AgentTaskRecord => ({
  id: ids.t(n),
  review_id: ids.review,
  scope: { type: "files", paths: ["src/db/users.rs"] },
  depends_on: [],
  status: "succeeded",
  attempt: 1,
  findings: 0,
  notes: [],
  error: null,
  started_at: ago(20),
  finished_at: ago(19.5),
  duration_ms: 2400,
  ...t,
});

export const tasks: AgentTaskRecord[] = [
  T(1, { agent: "logic", objective: "Check changed hunks in src/db/users.rs for error-handling and null bugs", findings: 1, duration_ms: 1830 }),
  T(2, { agent: "security", objective: "Look for injection, secrets and auth regressions in changed DB and API code", scope: { type: "files", paths: ["src/db/users.rs", "src/api/handlers.rs"] }, findings: 2, duration_ms: 3410, notes: [{ location: { path: "src/db/users.rs", lines: { start: 6, end: 7 } }, text: "find_by_login is reached from 3 handlers, one public.", evidence: [] }] }),
  T(3, { agent: "performance", objective: "Find queries or awaits inside loops in handlers", scope: { type: "files", paths: ["src/api/handlers.rs"] }, findings: 1, duration_ms: 1210 }),
  T(4, { agent: "regression", objective: "Assess blast radius of find_by_login signature/behaviour change", scope: { type: "symbol", symbol_id: "src/db/users.rs::find_by_login" }, findings: 1, duration_ms: 2950 }),
  T(5, { agent: "architecture", objective: "Check layering and import changes", scope: { type: "change_set" }, duration_ms: 640 }),
  T(6, { agent: "quality", objective: "Apply org rules and conventions to changed files", scope: { type: "files", paths: ["src/db/users.rs", "src/api/handlers.rs", "Cargo.toml"] }, duration_ms: 980 }),
  T(7, { agent: "testing", objective: "Reproduce the SQL injection candidate in the sandbox", scope: { type: "verify", finding_fingerprint: "a1b2c3d4e5f60718" }, depends_on: [ids.t(2), ids.t(4)], findings: 1, duration_ms: 18400 }),
  T(8, { agent: "testing", objective: "Run existing test suite for src/db", scope: { type: "files", paths: ["tests/users_test.rs"] }, depends_on: [ids.t(1), ids.t(2)], status: "failed", error: "sandbox unavailable: docker daemon not reachable", duration_ms: 120 }),
];

export const taskEvents: AgentEventRecord[] = [
  { id: 1, task_id: ids.t(2), agent: "security", at: ago(20), step: { type: "analyze", analyzer: "sql_string_build", candidates: 1 } },
  { id: 2, task_id: ids.t(2), agent: "security", at: ago(19.98), step: { type: "analyze", analyzer: "missing_auth_sibling", candidates: 1 } },
  { id: 3, task_id: ids.t(2), agent: "security", at: ago(19.95), step: { type: "retrieve", tool: "dependents", query: "src/db/users.rs::find_by_login depth=2", results: 3 } },
  { id: 4, task_id: ids.t(2), agent: "security", at: ago(19.93), step: { type: "retrieve", tool: "read_lines", query: "src/api/auth.rs:20-40", results: 1 } },
  { id: 5, task_id: ids.t(2), agent: "security", at: ago(19.9), step: { type: "model_call", provider: "mock", model: "deterministic", input_tokens: 2140, output_tokens: 312, latency_ms: 4 } },
  { id: 6, task_id: ids.t(2), agent: "security", at: ago(19.88), step: { type: "note", message: "2 candidates confirmed; forwarded SQLi to testing agent for reproduction." } },
];

export const review: Review = {
  id: ids.review,
  pr_id: ids.pr42,
  repo_id: ids.repoApi,
  head_sha: diff.head_sha,
  base_sha: diff.base_sha,
  trigger: "opened",
  status: "succeeded",
  summary: "This PR changes user lookup to build SQL with string formatting, drops the admin guard on `admin_lookup`, and swallows a database error in `deactivate`.\n\n- **1 critical** (SQL injection, reproduced in sandbox)\n- **1 high** (authorization regression)\n- 1 medium, 1 low\n\n_Summary generated by the mock provider from structured findings._",
  file_summaries: [
    { path: "src/db/users.rs", summary: "Replaces a parameterized query with string-built SQL; discards the UPDATE result in deactivate." },
    { path: "src/api/handlers.rs", summary: "Removes RequireAdmin from admin_lookup and adds a redundant lookup loop." },
    { path: "Cargo.toml", summary: "Adds the tracing dependency." },
  ],
  merge_score: 1,
  diagram: "sequenceDiagram\n  participant C as Client\n  participant A as api::auth::login\n  participant U as db::users::find_by_login\n  participant P as Pool\n  C->>A: POST /auth/login\n  A->>U: find_by_login(login)\n  U->>P: query_opt(format!(...login...))\n  P-->>U: rows\n  U-->>A: Option<User>",
  stats: { files_reviewed: 3, agent_tasks: 8, tasks_failed: 1, candidates: 9, duplicates_merged: 2, rejected_by_validation: 1, runtime_reproduced: 1, llm_requests: 7, input_tokens: 14820, output_tokens: 2210, duration_ms: 41200 },
  providers: ["mock:deterministic"],
  posted: false,
  error: null,
  started_at: ago(20),
  finished_at: ago(19.3),
  created_at: ago(20.2),
  findings: [...findings, ...rejected],
  tasks,
  size_report: { lines: 15, additions: 11, deletions: 4, files: 3, excluded_files: 0, bucket: "XS", large: false, split: [] },
};

// Recorded before size reports existed (migration 0004): no size_report.
export const reviewOld: Review = { ...review, id: ids.reviewOld, head_sha: "aaaabbbbccccdddd", status: "succeeded", merge_score: 2, created_at: ago(60 * 5), finished_at: ago(60 * 5 - 1), findings: [], tasks: [], size_report: null };

export const largeSizeReport: PrSizeReport = {
  lines: 688,
  additions: 540,
  deletions: 148,
  files: 13,
  excluded_files: 1,
  bucket: "L",
  large: true,
  split: [
    { title: "`src/billing`", files: ["src/billing/mod.rs", "src/billing/invoice.rs", "src/billing/rounding.rs", "src/billing/tax.rs", "tests/billing_test.rs"], lines: 302, depends_on: [], pathspecs: ["src/billing/**", "tests/billing_test.rs"] },
    { title: "`src/db`", files: ["src/db/mod.rs", "src/db/invoices.rs", "migrations/0007_invoices.sql"], lines: 164, depends_on: [0], pathspecs: ["src/db/**", "migrations/0007_invoices.sql"] },
    { title: "`src/api`", files: ["src/api/mod.rs", "src/api/invoices.rs", "src/api/handlers.rs", "src/lib.rs", "tests/invoices_api_test.rs"], lines: 222, depends_on: [0, 1], pathspecs: ["src/api/**", "src/lib.rs", "tests/invoices_api_test.rs"] },
  ],
};

// PR #44's diff: 14 files whose totals match the PR header (552+/149-) and the size
// report (540+/148- across 13 counted files; Cargo.lock is excluded as a lock file).
const CODE_POOL = [
  "    let total = items.iter().map(|i| i.amount_cents).sum::<i64>();",
  "    if total < 0 {",
  "        return Err(BillingError::NegativeTotal(total));",
  "    }",
  "    let tax = tax::for_region(&invoice.region, total)?;",
  "    Ok(Invoice { id, customer_id, total, tax, issued_at: Utc::now() })",
  "}",
  "",
  "#[derive(Debug, Clone, Serialize, Deserialize)]",
  "pub struct InvoiceLine { pub sku: String, pub quantity: u32, pub amount_cents: i64 }",
  "pub fn round_half_even(cents: i64, places: u32) -> i64 {",
  "    let factor = 10_i64.pow(places);",
  "    let rem = cents % factor;",
  "    sqlx::query_as!(InvoiceRow, \"SELECT * FROM invoices WHERE customer_id = $1\", customer_id)",
  "        .fetch_all(pool)",
  "        .await?;",
];
function synthDiff(path: string, change: FileDiff["change"], additions: number, deletions: number, oldPath: string | null = null): FileDiff {
  const lines: Hunk["lines"] = [];
  for (let i = 0; i < deletions; i++) lines.push({ kind: "removed", old_line: i + 1, new_line: null, content: CODE_POOL[(i * 7) % CODE_POOL.length]! });
  for (let i = 0; i < additions; i++) lines.push({ kind: "added", old_line: null, new_line: i + 1, content: CODE_POOL[i % CODE_POOL.length]! });
  const hunk: Hunk = {
    old_start: deletions ? 1 : 0,
    old_lines: deletions,
    new_start: additions ? 1 : 0,
    new_lines: additions,
    header: `@@ -${deletions ? 1 : 0},${deletions} +${additions ? 1 : 0},${additions} @@`,
    lines,
  };
  return { path, old_path: oldPath, change, is_binary: false, additions, deletions, hunks: [hunk] };
}

export const largeDiff: ChangeSet = {
  base_sha: diff.base_sha,
  head_sha: "beefcafe00112233445566778899aabbccddeeff",
  files: [
    synthDiff("src/billing/mod.rs", "added", 24, 0),
    synthDiff("src/billing/invoice.rs", "renamed", 148, 40, "src/invoices.rs"),
    synthDiff("src/billing/rounding.rs", "added", 38, 0),
    synthDiff("src/billing/tax.rs", "added", 32, 0),
    synthDiff("tests/billing_test.rs", "added", 20, 0),
    synthDiff("src/db/mod.rs", "modified", 6, 2),
    synthDiff("src/db/invoices.rs", "added", 110, 0),
    synthDiff("migrations/0007_invoices.sql", "added", 46, 0),
    synthDiff("src/api/mod.rs", "modified", 4, 1),
    synthDiff("src/api/invoices.rs", "added", 72, 0),
    synthDiff("src/api/handlers.rs", "modified", 8, 102),
    synthDiff("src/lib.rs", "modified", 2, 3),
    synthDiff("tests/invoices_api_test.rs", "added", 30, 0),
    synthDiff("Cargo.lock", "modified", 12, 1),
  ],
};

export const reviewLarge: Review = {
  ...review,
  id: ids.reviewLarge,
  pr_id: ids.pr44,
  head_sha: "beefcafe00112233445566778899aabbccddeeff",
  base_sha: diff.base_sha,
  summary: "Moves invoice logic into a new `billing` module, adds an `invoices` table and exposes it over a new `/invoices` API.\n\nNo findings passed validation.",
  file_summaries: [],
  merge_score: 4,
  diagram: null,
  stats: { ...review.stats, files_reviewed: 13, agent_tasks: 11, tasks_failed: 0, candidates: 3, rejected_by_validation: 3, runtime_reproduced: 0 },
  created_at: ago(35),
  started_at: ago(35),
  finished_at: ago(33),
  findings: [],
  rejected: [],
  tasks: [],
  size_report: largeSizeReport,
};

export const testRuns: TestRun[] = [
  { id: ids.run1, review_id: ids.review, repo_id: ids.repoApi, finding_fingerprint: "a1b2c3d4e5f60718", kind: "reproduction", image: "rust:1-slim", command: "cargo test --test repro_sqli", generated_code: '#[tokio::test]\nasync fn repro_sqli() {\n    let pool = test_pool().await;\n    seed_users(&pool, 3).await;\n    let rows = find_by_login(&pool, "\' OR \'1\'=\'1").await.unwrap();\n    assert!(rows.is_none(), "expected no match");\n}\n', status: "failed", exit_code: 101, stdout: "running 1 test\ntest repro_sqli ... FAILED\n", stderr: "thread 'repro_sqli' panicked at tests/repro_sqli.rs:6:5:\nexpected no match, got Some(User { id: 1, login: \"alice\" })\n", blocker: null, duration_ms: 18110, created_at: ago(19.8), finished_at: ago(19.5) },
  { id: ids.run2, review_id: ids.review, repo_id: ids.repoApi, finding_fingerprint: null, kind: "existing_suite", image: "rust:1-slim", command: "cargo test -p fixture-api db::", generated_code: null, status: "blocked", exit_code: null, stdout: null, stderr: null, blocker: "Docker daemon not reachable from the worker (unix:///var/run/docker.sock: connection refused).", duration_ms: 12, created_at: ago(19.7), finished_at: ago(19.7) },
  { id: ids.run3, review_id: ids.review, repo_id: ids.repoApi, finding_fingerprint: "c3d4e5f607182930", kind: "generated_test", image: "rust:1-slim", command: "cargo test --test deactivate_err", generated_code: "#[tokio::test]\nasync fn deactivate_propagates_error() {\n    let pool = closed_pool().await;\n    assert!(deactivate(&pool, 1).await.is_err());\n}\n", status: "passed", exit_code: 0, stdout: "running 1 test\ntest deactivate_propagates_error ... ok\n", stderr: "", blocker: null, duration_ms: 9400, created_at: ago(19.6), finished_at: ago(19.4) },
];

export const pulls: PullRequest[] = [
  { id: ids.pr42, repo_id: ids.repoApi, repo: { id: ids.repoApi, provider: "github", owner: "example", name: "fixture-api" }, number: 42, title: "Simplify user lookup and admin endpoints", body: "", author: "fixture-contributor", base_ref: "main", head_ref: "feat/user-lookup", base_sha: diff.base_sha, head_sha: diff.head_sha, state: "open", draft: false, url: "https://github.com/example/fixture-api/pull/42", labels: [], additions: 11, deletions: 4, changed_files: 3, opened_at: ago(60), updated_at: ago(19), latest_review: { id: ids.review, status: "succeeded", merge_score: 1, finding_counts: { critical: 1, high: 1, medium: 1, low: 1 }, providers: ["mock:deterministic"], created_at: ago(20) } },
  { id: ids.pr41, repo_id: ids.repoApi, repo: { id: ids.repoApi, provider: "github", owner: "example", name: "fixture-api" }, number: 41, title: "Add invoice rounding helper", body: "", author: "another-dev", base_ref: "main", head_ref: "fix/rounding", base_sha: "x", head_sha: "y", state: "open", draft: false, url: null, labels: [], additions: 40, deletions: 2, changed_files: 2, opened_at: ago(300), updated_at: ago(200), latest_review: { id: uuid(32), status: "succeeded", merge_score: 4, finding_counts: { low: 2 }, providers: ["mock:deterministic"], created_at: ago(210) } },
  { id: uuid(22), repo_id: ids.repoWeb, repo: { id: ids.repoWeb, provider: "local", owner: "local", name: "fixture-web" }, number: 3, title: "Review feature/settings → main", body: "", author: "fixture-dev", base_ref: "main", head_ref: "feature/settings", base_sha: "x", head_sha: "z", state: "open", draft: false, url: null, labels: [], additions: 120, deletions: 30, changed_files: 9, opened_at: ago(10), updated_at: ago(2), latest_review: { id: uuid(33), status: "running", merge_score: null, finding_counts: {}, providers: [], created_at: ago(2) } },
  { id: ids.pr44, repo_id: ids.repoApi, repo: { id: ids.repoApi, provider: "github", owner: "example", name: "fixture-api" }, number: 44, title: "Move billing into its own module with an invoices API", body: "", author: "another-dev", base_ref: "main", head_ref: "feat/billing-module", base_sha: diff.base_sha, head_sha: "beefcafe00112233445566778899aabbccddeeff", state: "open", draft: false, url: "https://github.com/example/fixture-api/pull/44", labels: [], additions: 552, deletions: 149, changed_files: 14, opened_at: ago(50), updated_at: ago(33), latest_review: { id: ids.reviewLarge, status: "succeeded", merge_score: 4, finding_counts: {}, providers: ["mock:deterministic"], created_at: ago(35) } },
  { id: uuid(23), repo_id: ids.repoApi, repo: { id: ids.repoApi, provider: "github", owner: "example", name: "fixture-api" }, number: 40, title: "Bump tokio", body: "", author: "deps-bot", base_ref: "main", head_ref: "deps/tokio", base_sha: "x", head_sha: "w", state: "open", draft: true, url: null, labels: [], additions: 2, deletions: 2, changed_files: 1, opened_at: ago(900), updated_at: ago(900), latest_review: null },
];

export const findingList: FindingListItem[] = findings.map((f) => ({ ...f, pr: { id: ids.pr42, number: 42, title: pulls[0]!.title }, repo: pulls[0]!.repo }));

const days = (n: number) => Array.from({ length: n }, (_, i) => new Date(NOW - (n - 1 - i) * 86_400_000).toISOString().slice(0, 10));
const wave = (i: number, a: number, b = 0) => Math.max(0, Math.round(a + a * 0.6 * Math.sin(i / 2.3 + b)));

export const overview: AnalyticsOverview = {
  days: 30,
  reviews: 214,
  prs_reviewed: 163,
  findings_total: 389,
  findings_by_severity: { critical: 9, high: 41, medium: 118, low: 152, info: 69 },
  findings_by_category: { injection: 6, auth_z: 9, error_handling: 71, null_reference: 38, performance: 52, code_quality: 88, missing_tests: 47, regression: 21, style: 33, secret_exposure: 3, concurrency: 11, edge_case: 10 },
  addressed_rate: 0.62,
  runtime_reproduced: 14,
  upvotes: 132,
  downvotes: 27,
  top_repos: [
    { repo_id: ids.repoApi, full_name: "example/fixture-api", reviews: 151, findings: 270, addressed_rate: 0.66 },
    { repo_id: ids.repoWeb, full_name: "local/fixture-web", reviews: 63, findings: 119, addressed_rate: 0.51 },
  ],
};

export function timeseries(metric: string, n = 30): Timeseries {
  const d = days(n);
  if (metric === "findings")
    return { metric: "findings", series: ["critical", "high", "medium", "low", "info"], points: d.map((date, i) => ({ date, critical: i % 9 === 0 ? 1 : 0, high: wave(i, 1.3, 1), medium: wave(i, 4, 2), low: wave(i, 5, 3), info: wave(i, 2, 4) })) };
  if (metric === "addressed_rate") return { metric: "addressed_rate", series: ["value"], points: d.map((date, i) => ({ date, value: Math.min(1, 0.5 + 0.15 * Math.sin(i / 4) + i * 0.003) })) };
  if (metric === "feedback") return { metric: "feedback", series: ["upvotes", "downvotes"], points: d.map((date, i) => ({ date, upvotes: wave(i, 4, 1), downvotes: wave(i, 1, 2) })) };
  return { metric: "reviews", series: ["value"], points: d.map((date, i) => ({ date, value: wave(i, 7) })) };
}

export const jobs: Job[] = [
  { id: uuid(80), kind: "index_repo", payload: { repo_id: ids.repoWeb, index_run_id: uuid(73) }, status: "running", attempts: 1, last_error: null, created_at: ago(3), locked_at: ago(2.5), finished_at: null, label: "Index local/fixture-web" },
  { id: uuid(81), kind: "review_pr", payload: { pr_id: uuid(22), review_id: uuid(33) }, status: "running", attempts: 1, last_error: null, created_at: ago(2), locked_at: ago(1.8), finished_at: null, label: "Review local/fixture-web #3" },
  { id: uuid(82), kind: "rebuild_knowledge", payload: { repo_id: ids.repoApi }, status: "queued", attempts: 0, last_error: null, created_at: ago(1), finished_at: null, label: "Rebuild knowledge example/fixture-api" },
];

export const integrations: IntegrationsResponse = {
  github: { configured: true, app_slug: "mantis-fixture", app_id: "000000", install_url: "https://github.com/apps/mantis-fixture/installations/new", oauth_configured: true, installations: [{ id: uuid(90), external_id: "12345678", account: "example", status: "active", created_at: ago(60 * 24 * 21), repositories: [{ owner: "example", name: "fixture-api", private: true, connected: true }, { owner: "example", name: "fixture-docs", private: false, connected: false }] }] },
  webhook_url: "https://mantis.example.invalid/api/webhooks/github",
  webhook_secret_configured: true,
};

export const members: Member[] = [
  { user_id: ids.user, login: "fixture-dev", name: "Fixture Developer", avatar_url: null, role: "owner", created_at: ago(60 * 24 * 30) },
  { user_id: uuid(3), login: "another-dev", name: "Another Dev", avatar_url: null, role: "member", created_at: ago(60 * 24 * 9) },
  { user_id: uuid(4), login: "read-only-person", name: null, avatar_url: null, role: "viewer", created_at: ago(60 * 24 * 2) },
];

export const rules: Rule[] = [
  { id: uuid(50), repo_id: null, text: "All database access must go through the repository layer in src/db; handlers never build SQL.", scope: ["src/api/**"], severity: "high", enabled: true, origin: "user", hits: 12 },
  { id: uuid(51), repo_id: ids.repoApi, text: "Every /admin route must take the RequireAdmin extractor.", scope: ["src/api/handlers.rs"], severity: "critical", enabled: true, origin: "instruction_file", hits: 3 },
  { id: uuid(52), repo_id: ids.repoWeb, text: "Prefer named exports in React components.", scope: ["web/src/**/*.tsx"], severity: "low", enabled: false, origin: "learned", hits: 0 },
  // From an `@mantis remember …` comment on a pull request.
  { id: uuid(53), repo_id: ids.repoApi, text: "unwrap() on configuration read at startup in src/main.rs is fine; do not flag it.", scope: ["src/main.rs"], severity: "info", enabled: true, origin: "learned", hits: 4 },
];

export const knowledge: KnowledgeDoc[] = [
  { id: uuid(150), slug: "index", kind: "index", title: "fixture-api overview", generated_by: "static", source_sha: "9f3c2a1b7e6d", updated_at: ago(42), content: "# fixture-api\n\nAn HTTP API written in Rust (axum + sqlx).\n\n| Module | Files | Symbols |\n|---|---|---|\n| `src/api` | 14 | 212 |\n| `src/db` | 9 | 140 |\n| `src/billing` | 6 | 88 |\n\nEntry point: `src/main.rs` → `api::router()`." },
  { id: uuid(151), slug: "module:src/db", kind: "module", title: "src/db", generated_by: "mock:deterministic", source_sha: "9f3c2a1b7e6d", updated_at: ago(42), content: "## src/db\n\nRepository layer. All SQL lives here and uses bound parameters." },
  { id: uuid(152), slug: "conventions", kind: "conventions", title: "Conventions", generated_by: "user", source_sha: null, updated_at: ago(600), content: "- Errors use `crate::error::Result`.\n- Never `unwrap()` in handlers." },
  { id: uuid(153), slug: "instructions:AGENTS.md", kind: "instructions", title: "AGENTS.md", generated_by: "static", source_sha: "9f3c2a1b7e6d", updated_at: ago(42), content: "# Agent instructions\n\nRun `cargo test` before committing." },
];

export const settings: Partial<ReviewConfig> = {
  strictness: "medium",
  profile: "chill",
  maxComments: 20,
  fixLinks: true,
  missingTests: "summary",
  largePrLines: 500,
  largePrFiles: 10,
  skipReviewAboveLines: 0,
  resolveFixedThreads: true,
  autofix: true,
};

// ───── feedback learning (GET /repos/:id) ─────

export const learning: LearningStat[] = [
  { repo_id: ids.repoApi, category: "style", made: 9, addressed: 1, upvotes: 0, downvotes: 4 },
  { repo_id: ids.repoApi, category: "missing_tests", made: 6, addressed: 1, upvotes: 1, downvotes: 1 },
  { repo_id: ids.repoApi, category: "error_handling", made: 8, addressed: 6, upvotes: 3, downvotes: 0 },
  { repo_id: ids.repoApi, category: "injection", made: 3, addressed: 3, upvotes: 2, downvotes: 0 },
  { repo_id: ids.repoApi, category: "performance", made: 4, addressed: 2, upvotes: 1, downvotes: 1 },
  { repo_id: ids.repoApi, category: "logic_error", made: 5, addressed: 0, upvotes: 0, downvotes: 3 },
];

export const feedbackTuning: FeedbackTuning = {
  rejected: [
    { category: "style", title: "Prefer `if let` over `match` with a single arm", path: "src/api/handlers.rs", reason: "We don't enforce this; rustfmt and clippy cover style." },
    { category: "missing_tests", title: "No unit test for the new CLI flag", path: "src/bin/migrate.rs", reason: null },
    { category: "style", title: "Line exceeds 100 characters", path: "src/db/pool.rs", reason: "Not our convention" },
  ],
  endorsed: [
    { category: "error_handling", title: "Database error silently discarded", path: "src/db/users.rs", reason: "Exactly the kind of bug we miss" },
    { category: "injection", title: "SQL built with format! and executed", path: "src/db/users.rs", reason: null },
  ],
};

/** GET /repos/:id: the repository plus effective settings and feedback learning. */
export function repoDetail(id: string): RepositoryDetail {
  const repo = repos.find((x) => x.id === id) ?? repos[0]!;
  const api = repo.id === ids.repoApi;
  return {
    ...repo,
    latest_index_run: api ? indexRuns[0]! : null,
    effective_settings: { ...settings, ...repo.settings },
    learning: api ? learning : [],
    // style + missing_tests are ignored/net-downvoted; logic_error is downvoted but never suppressible.
    suppressed_categories: api ? ["style", "missing_tests"] : [],
    feedback_tuning: api ? feedbackTuning : { rejected: [], endorsed: [] },
  };
}

// ───── fix hand-off (GET /findings/:id/fix) ─────

const urlEncode = (s: string) => encodeURIComponent(s).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

const PATCHES: Record<string, string> = {
  [ids.f1]: [
    "--- a/src/db/users.rs",
    "+++ b/src/db/users.rs",
    "@@ -3,8 +3,7 @@",
    " ",
    " /// Look up a user by login. Returns None when no row matches.",
    " pub async fn find_by_login(pool: &Pool, login: &str) -> Result<Option<User>> {",
    `-    let sql = format!("SELECT id, login, email FROM users WHERE login = '{}'", login);`,
    "-    let row = pool.query_opt(&sql).await?;",
    '+    let row = pool.query_opt("SELECT id, login, email FROM users WHERE login = $1", &[&login]).await?;',
    "     Ok(row.map(User::from_row))",
    " }",
    " ",
    "",
  ].join("\n"),
  [ids.f2]: [
    "--- a/src/api/handlers.rs",
    "+++ b/src/api/handlers.rs",
    "@@ -87,7 +87,7 @@",
    " ",
    " ",
    ' #[get("/admin/users/:login")]',
    "-pub async fn admin_lookup(State(s): State<App>, Path(login): Path<String>) -> Response {",
    "+pub async fn admin_lookup(State(s): State<App>, _admin: RequireAdmin, Path(login): Path<String>) -> Response {",
    "     for _ in 0..3 {",
    "         let _ = users::find_by_login(&s.pool, &login).await;",
    "     }",
    "",
  ].join("\n"),
};

/** Mirrors `finding_fix` in the server: f1/f2 carry a patch, f3/f4 do not. */
export function findingFix(id: string): FindingFix | null {
  const f = [...findings, ...rejected].find((x) => x.id === id);
  if (!f) return null;
  const loc = f.location.lines.start === f.location.lines.end ? `${f.location.path}:${f.location.lines.start}` : `${f.location.path}:${f.location.lines.start}-${f.location.lines.end}`;
  const prompt = [
    `Fix this issue found by MANTIS code review in example/fixture-api (branch \`${pulls[0]!.head_ref}\`).`,
    "",
    `Issue: ${f.title}`,
    `Severity: ${f.severity[0]!.toUpperCase()}${f.severity.slice(1)}`,
    `Location: ${loc}`,
    "",
    "Details:",
    f.body,
    ...(f.suggested_fix ? ["", `Suggested fix: ${f.suggested_fix.description}`] : []),
    "",
    "Make the smallest change that fixes the issue. Verify the issue is real first; if it is not, explain why instead of changing code.",
  ].join("\n");
  return {
    finding_id: id,
    prompt,
    cursor_url: `cursor://anysphere.cursor-deeplink/prompt?text=${urlEncode(prompt)}`,
    cursor_web_url: `https://cursor.com/link/prompt?text=${urlEncode(prompt)}`,
    claude_code_command: `claude '${prompt.replace(/'/g, "'\\''")}'`,
    patch: PATCHES[id] ?? null,
    patch_filename: `mantis-fix-${id.replace(/-/g, "").slice(0, 8)}.patch`,
    branch: pulls[0]!.head_ref,
    head_sha: diff.head_sha,
  };
}

const chatThread = {
  id: uuid(70),
  org_id: ids.org,
  repo_id: ids.repoApi,
  pr_id: null,
  user_id: ids.user,
  origin: "dashboard",
  title: "Where is login handled?",
  created_at: ago(5),
  updated_at: ago(4),
};
const chatMessages = [
  { id: uuid(71), thread_id: uuid(70), role: "user", content: "Where is login handled?", sources: [], providers: [], status: "done", error: null, created_at: ago(5) },
  {
    id: uuid(72),
    thread_id: uuid(70),
    role: "assistant",
    content: "Login goes through `find_by_login`, which looks the user up by login name [src/db/users.rs:4-9]. The HTTP handler calls it from [src/api/handlers.rs:12-20].",
    sources: [
      { path: "src/db/users.rs", start_line: 4, end_line: 9, cited: true },
      { path: "src/api/handlers.rs", start_line: 12, end_line: 20, cited: true },
      { path: "src/lib.rs", start_line: 1, end_line: 8, cited: false },
    ],
    providers: ["mock:deterministic"],
    status: "done",
    error: null,
    created_at: ago(4),
  },
];

/** Resolves a fake API response for the Playwright suite. Returns null for unknown routes. */
export function resolveFixture(method: string, pathname: string, search: URLSearchParams): { status: number; body: unknown } | null {
  const p = pathname.replace(/^\/api/, "");
  const ok = (body: unknown) => ({ status: 200, body });
  if (method !== "GET") {
    if (p === "/auth/dev-login") return ok(me);
    if (method === "DELETE" && /^\/repos\/[^/]+\/learning$/.test(p)) {
      const scope = search.get("scope") ?? "feedback";
      return ok({ scope, removed: { feedback: scope === "rules" ? 0 : 23, stats: scope === "rules" ? 0 : 6, rules: scope === "feedback" ? 0 : 1 } });
    }
    if (/^\/repos\/[^/]+\/chat$/.test(p)) return { status: 202, body: { thread_id: uuid(70), question_id: uuid(71), answer_id: uuid(72) } };
    return ok({ ok: true, id: uuid(999) });
  }
  const m = (re: RegExp) => p.match(re);
  if (p === "/auth/me") return ok(me);
  if (p === "/settings/ai") return ok(aiSettings);
  if (p === "/settings") return ok(settings);
  if (p === "/health") return ok({ status: "ok", db: "ok", redis: "ok", docker: "unavailable" });
  if (p === "/repos") return ok(repos);
  if (p === "/pulls") return ok(pulls.filter((x) => (!search.get("repo") || x.repo_id === search.get("repo")) && (!search.get("state") || x.state === search.get("state"))));
  if (p === "/findings") return ok(findingList);
  if (p === "/rules") return ok(rules);
  if (p === "/org/members") return ok(members);
  if (p === "/integrations") return ok(integrations);
  if (m(/^\/repos\/[^/]+\/chat\/threads$/)) return ok(search.get("pr_id") ? [] : [chatThread]);
  if (p === `/chat/threads/${uuid(70)}`) return ok({ thread: chatThread, messages: chatMessages });
  if (p === "/github/repos")
    return ok({
      login: "fixture-dev",
      repositories: [
        { owner: "fixture-dev", name: "side-project", description: "A public repository of the signed-in user", private: false, fork: false, language: "TypeScript", stars: 3, pushed_at: ago(90), status: "available", repo_id: null, install_url: "https://github.com/apps/mantis-fixture/installations/new/permissions?suggested_target_id=1&repository_ids[]=2" },
        { owner: "fixture-dev", name: "dotfiles", description: null, private: false, fork: true, language: null, stars: 0, pushed_at: ago(4000), status: "connected", repo_id: uuid(12), install_url: null },
      ],
    });
  if (p === "/jobs") return ok(jobs.filter((j) => !search.get("status") || j.status === search.get("status")));
  if (p === "/analytics/overview") return ok(overview);
  if (p === "/analytics/timeseries") return ok(timeseries(search.get("metric") ?? "reviews", Number(search.get("days") ?? 30)));
  let r: RegExpMatchArray | null;
  if ((r = m(/^\/repos\/([^/]+)$/))) return ok(repoDetail(r[1]!));
  if (m(/^\/repos\/[^/]+\/index-runs$/)) return ok(indexRuns);
  if (m(/^\/repos\/[^/]+\/tree$/)) return ok(tree);
  if (m(/^\/repos\/[^/]+\/file$/)) return ok({ path: search.get("path"), language: "rust", content: usersRs, line_count: usersRs.split("\n").length });
  if (m(/^\/repos\/[^/]+\/symbols$/)) return ok(symbols);
  if (m(/^\/repos\/[^/]+\/graph$/)) return ok(graph);
  if (m(/^\/repos\/[^/]+\/branches$/)) return ok([{ name: "main", is_default: true }, { name: "feat/user-lookup" }]);
  if (m(/^\/repos\/[^/]+\/knowledge$/)) return ok(knowledge.map(({ content: _c, ...rest }) => rest));
  if ((r = m(/^\/repos\/[^/]+\/knowledge\/(.+)$/))) return ok(knowledge.find((k) => k.slug === decodeURIComponent(r![1]!)) ?? knowledge[0]);
  if ((r = m(/^\/pulls\/([^/]+)$/))) return ok(pulls.find((x) => x.id === r![1]) ?? pulls[0]);
  if ((r = m(/^\/pulls\/([^/]+)\/diff$/))) return ok(r[1] === ids.pr44 ? largeDiff : diff);
  if ((r = m(/^\/pulls\/([^/]+)\/reviews$/))) return ok(r[1] === ids.pr44 ? [reviewLarge] : [review, reviewOld]);
  if ((r = m(/^\/reviews\/([^/]+)$/))) return ok([review, reviewOld, reviewLarge].find((x) => x.id === r![1]) ?? review);
  if ((r = m(/^\/findings\/([^/]+)\/fix$/))) {
    const fx = findingFix(r[1]!);
    return fx ? ok(fx) : { status: 404, body: { error: { code: "not_found", message: "finding not found" } } };
  }
  if (m(/^\/reviews\/[^/]+\/test-runs$/)) return ok(testRuns);
  if ((r = m(/^\/reviews\/[^/]+\/tasks\/([^/]+)\/events$/))) return ok(taskEvents.map((e) => ({ ...e, task_id: r![1] })));
  if ((r = m(/^\/test-runs\/([^/]+)$/))) return ok(testRuns.find((t) => t.id === r![1]));
  return null;
}
