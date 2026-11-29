# MANTIS — Architecture

> Multi-Agent Navigation, Testing & Inspection System.
> Understand the code. Investigate the change. Catch what others miss.

Product research that informs this design: `docs/research/greptile-analysis.md`.

## 1. Shape of the system

```
GitHub ──webhook──▶ mantis-server (Axum)  ──┐            React app (web/)
                     │  REST + SSE  ◀────────┼──────────── /api/*
                     │  enqueue job          │
                     ▼                       │
               Postgres (jobs table, SKIP LOCKED) ◀── mantis-worker (Tokio)
                     │                              ├─ index_repo   → mantis-git → mantis-intel → mantis-db
                     │                              ├─ review_pr    → mantis-agents::Orchestrator
                     │                              │                    ├─ 7 agents (parallel, bounded)
                     │                              │                    ├─ mantis-ai ProviderRouter (mock | claude | gemini)
                     │                              │                    └─ mantis-sandbox (Docker) for runtime validation
                     │                              └─ post_review  → mantis-integrations (GitHub REST + GraphQL)
                     └── Redis: pub/sub (progress → SSE, job wake-ups), cache, cross-process leases
```

Two binaries from one crate (`mantis-server`): `mantis` (API + webhooks + SSE) and `mantis-worker` (job runner). `mantis --all-in-one` runs both in one process for single-machine dev. No other services.

### Technology decisions (and deviations from the brief)
| Decision | Why |
|---|---|
| **Postgres-backed job queue; Redis for coordination** | Jobs are durable rows (`FOR UPDATE SKIP LOCKED`, retries/backoff/dedupe in SQL), transactional with the data they mutate. Redis coordinates around that: enqueue wake-ups so idle workers start at once (polling is the fallback), cross-process leases (`SET NX PX` + compare-and-delete) that serialise `git fetch` per clone, a TTL cache (query embeddings, search results keyed by index revision), and progress pub/sub for SSE. Every Redis use degrades gracefully when it is absent. |
| **gitoxide (`gix`) for local git; git CLI for network** | Pure-Rust reads, rename-aware tree diffs, hunks (imara-diff, git-identical output verified against `git diff -M`), merge-base and history — no C library. Clone/fetch stay on the git CLI for its hardened credential handling: the token goes via `GIT_CONFIG_*` env (`http.extraHeader`), never argv or the remote URL. |
| **Hybrid retrieval: Tantivy + Postgres FTS/trigram + pgvector** | Four retrievers fused with weighted reciprocal-rank fusion: Tantivy BM25 with a code tokenizer (camelCase/snake_case aware), Postgres FTS, symbol-name trigram matching and pgvector cosine kNN (HNSW). Postgres is the source of truth; the Tantivy index is derived and rebuilt from `code_chunks` when missing. Embeddings come from a deterministic local hashing embedder by default (free, offline) or Gemini (`MANTIS_EMBEDDINGS=gemini`); each vector is tagged with its model, unchanged chunks keep their embeddings across re-indexes, and vector hits need a similarity floor so they complement rather than replace exact evidence. |
| **Validation at the edge** | Every typed request body and query string derives `validator::Validate`; the shared extractors refuse types that do not, so endpoints cannot skip validation. |
| **In-process petgraph per review** | Graph rows live in Postgres; the worker loads the repo's symbol/edge set into a `petgraph::StableGraph`, overlays re-parsed PR files, and walks it in memory (sub-ms traversals). |
| **Custom diff viewer, Monaco for file view** | Inline comment threads anchored to diff lines (GitHub-style) are awkward in Monaco's diff editor; a purpose-built React diff table is simpler and lighter. Monaco is used for the read-only file/source viewer. |
| **sqlx runtime queries (`query_as` + `FromRow`)** | No database needed at compile time; migrations embedded with `sqlx::migrate!`. |
| **Tests against real infrastructure** | DB/API tests run on real Postgres + pgvector (Testcontainers, or `MANTIS_TEST_DATABASE_URL`), vendor adapters against local mock HTTP servers, routing logic with mockall mocks, the UI with Playwright over fixture-intercepted APIs. |

## 2. Crates and ownership

| Crate | Brief modules | Owns |
|---|---|---|
| `mantis-core` | shared types | IDs, Symbol/Edge/ParsedFile, ChangeSet, Finding/Severity/Confidence/Evidence, AgentTask/Result/Event, ReviewConfig/Rule, `CodeContext`, `ReviewSink`, `TestExecutor` traits. **Interface crate — additive changes only.** |
| `mantis-git` | `git_engine/` | clone/fetch, rev-parse, tree listing, blob read, diff → `ChangeSet`, worktree checkout for sandbox. |
| `mantis-intel` | `parser/ indexer/ code_graph/ retrieval/ knowledge_base/` | Tree-sitter parsing (Rust, Python, JS, TS, TSX, Go, Java), symbol/import/call extraction, incremental indexing plan, `CodeGraph` (petgraph), `RepoCodeContext: CodeContext`, static knowledge-base generation, instruction-file discovery. Pure logic; persistence through traits. |
| `mantis-ai` | `ai_providers/` | `LlmProvider` trait, `MockProvider` (deterministic), `AnthropicProvider`, `GeminiProvider`, `ProviderRouter` (role → provider chain, retries, timeouts, fallback, concurrency + token budgets). |
| `mantis-agents` | `orchestrator/ agents/ review_engine/ bug_detection/ security/ testing (coordination)` | Orchestrator, 7 agents, static analyzers, aggregation/dedup/conflict resolution/validation, summary + merge score + diagram. |
| `mantis-sandbox` | `testing/ (execution)` | `DockerExecutor: TestExecutor` — no network, memory/CPU/pids limits, read-only base, timeout, output caps. |
| `mantis-db` | `database/` | Pool, migrations, row models, queries, job queue (claim/complete/retry), Postgres `SearchBackend`. |
| `mantis-integrations` | `integrations/ repositories/ (SCM)` | `ScmProvider` trait; GitHub App (JWT RS256 → installation token), webhook HMAC verification, PR/diff/files fetch, review + inline comments + check runs + reactions; GitLab (REST v4: MR notes/discussions, commit statuses, award emoji) and Bitbucket Cloud (REST 2.0: PR comments, build statuses) behind the same trait, all through the shared rate-limit module. |
| `mantis-server` | `api/ auth/ workers/ analytics/ config/` | Axum routes, auth (GitHub OAuth + dev login), RBAC, SSE, worker loop + job handlers, analytics queries, env config. |
| `web/` | frontend | React + TS + Vite + Tailwind design system and all screens. |

## 3. Review pipeline (what actually happens)

1. **Trigger** — webhook (`pull_request` opened/synchronize/reopened/ready_for_review, `issue_comment` with `@mantis review`) or UI "Run review" → `review_pr` job (dedupe key `review:<pr>:<head_sha>`).
2. **Prepare** — fetch repo, ensure base index exists (incremental index of base if stale), compute `ChangeSet(base..head)`, apply `ignore_patterns`, load rules (org + repo + `mantis.json` + instruction files), learning suppressions, previous open fingerprints.
3. **Context** — `RepoCodeContext` = indexed graph at base + re-parsed changed files at head. Changed symbols are diffed (added/modified/removed signature) and their dependents found via graph walk (depth 2).
4. **Plan** — orchestrator builds a task DAG: per agent, file-group tasks (≤ N files each) and symbol tasks for high-fan-in changed symbols. Regression tasks run per changed public symbol with dependents. Testing tasks depend on Logic/Security/Regression (they verify their High+ candidates).
5. **Execute** — Tokio `JoinSet` bounded by a semaphore (global + per-provider), per-task timeout, retry with backoff for retryable errors, `CancellationToken` for cancel. Each agent: (a) deterministic analyzers produce *candidates* with code evidence, (b) scoped retrieval expands context (callers, callees, similar functions, related tests), (c) the agent's model role judges candidates and may add findings, returning **strict JSON** validated against a schema, (d) every step is emitted as `AgentEvent`.
6. **Aggregate** — normalize → dedupe (same path, overlapping lines, same category family, or fingerprint match; merged findings keep all agents + evidence, max severity, combined confidence) → conflict resolution (evidence strength: runtime > static > llm; a "not a bug" verdict from the Testing agent's passed reproduction downgrades/rejects).
7. **Validate** — every finding must: point to a real file/line at head; quote code that matches the file; be anchorable in the diff or explicitly cross-file (related location in diff); have non-reasoning evidence if severity ≥ High; pass strictness/min-confidence/suppression filters; respect `max_comments` (ranked by severity × confidence). Failures go to `rejected` with the failed check, never silently dropped.
8. **Summarize** — summary (model role `summary`), per-file summaries, merge score 1–5 from severity/count/confidence, Mermaid diagram for multi-file flows.
9. **Persist & post** — findings with fingerprints; previous fingerprints no longer present → `resolved`. Post GitHub review (summary comment updated in place + inline comments with `suggestion` blocks + check run).

## 4. Agents

| Agent | Responsibility | Static analyzers (deterministic) | Context it retrieves | Model role |
|---|---|---|---|---|
| Logic & Correctness | wrong conditions, null/None/undefined, error handling, off-by-one, state bugs, edge cases | inverted/always-true conditions, unchecked `unwrap`/`!`/optional access after nullable return, swallowed errors (`catch {}`, `except: pass`, `let _ =`), missing await | changed hunks + enclosing function + callees' signatures | `logic` |
| Security | injection, secrets, authn/z, insecure config, vulnerable deps | SQL/command/path injection via string building, hardcoded secrets (entropy + known prefixes), disabled TLS verification, permissive CORS, weak crypto, route handlers missing auth middleware that siblings have, manifest diffs vs known-bad versions list | handler siblings, middleware, config files | `security` |
| Performance | N+1, quadratic loops, blocking in async, unbounded growth | query/await inside loops, `std::thread::sleep`/blocking IO in async fn, clone in hot loop, missing pagination | callers (hot paths), loop bodies | `performance` |
| Architecture & Dependency | layering violations, cyclic deps, contract changes | new import cycles (graph), imports crossing configured layers, public signature changes | importers, module map, knowledge base | `architecture` |
| Testing | coverage gaps, test generation, runtime validation | changed symbols without related tests | related tests, test command | `testing` |
| Regression | changes breaking dependents | removed/renamed exported symbols with remaining callers, arity/signature change vs call sites, changed return nullability | dependents (depth 2) with call-site code | `regression` |
| Code Quality | rules, conventions, duplication, dead code | custom rules (scoped), naming vs conventions, long functions, TODO/FIXME in added lines, debug prints | conventions, instruction files | `quality` |

Contracts: input `AgentInput { task, request: Arc<ReviewRequest>, ctx: Arc<dyn CodeContext>, prior: Vec<AgentResult> (dependency results), tools }`, output `AgentResult` (core). Agents never call providers directly — only via `ProviderRouter::for_role(role)`.

## 5. Honesty rules (enforced in code)

- Every finding carries `source` (`static` / `llm` / `runtime_reproduced`) and `provider` (e.g. `mock:deterministic`). Reviews store `providers[]`; the UI labels mock-produced reviews **"Mock AI — not real model analysis"**.
- The mock provider never invents findings: it echoes static candidates with their analyzer confidence and returns template summaries built from structured data.
- Runtime verdicts only come from actual sandbox runs; if Docker is unavailable the test run is recorded as `blocked` with the reason — never `passed`.
- Indexing stats, symbol counts and graphs come from real parsing of real files.

## 6. Configuration

Env (`.env.example`): `DATABASE_URL`, `REDIS_URL`, `MANTIS_BIND`, `MANTIS_PUBLIC_URL`, `MANTIS_DATA_DIR`, `MANTIS_SECRET_KEY`, `MANTIS_AUTH_MODE=dev|github`, `GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_PATH`, `GITHUB_WEBHOOK_SECRET`, `GITHUB_CLIENT_ID/SECRET`, `GITLAB_URL`, `GITLAB_WEBHOOK_SECRET`, `BITBUCKET_API_URL`, `BITBUCKET_WEBHOOK_SECRET`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `MANTIS_AI_ROUTING` (path to `ai-routing.toml`), `MANTIS_EMBEDDINGS` (`hashing` | `gemini` | `off`), `MANTIS_EMBEDDING_MODEL`, worker concurrency and sandbox limits.

AI routing (`config/ai-routing.toml`): roles → ordered provider/model list; unknown or unconfigured provider ⇒ falls back to mock with a logged warning and the review marked mock.

Repo config: `mantis.json` or `.mantis/config.json` (camelCase `ReviewConfig` fields + `rules`), cascading per directory like `.greptile/`; instruction files AGENTS.md, CLAUDE.md, `.cursorrules`, `.cursor/rules/*`, `.github/copilot-instructions.md` are read into the knowledge base and as rules context.

## 7. HTTP API (v1, JSON, cookie session; all under `/api`)

```
GET  /health                                  liveness + db/redis/docker status
GET  /auth/me | POST /auth/dev-login | POST /auth/logout | GET /auth/github/login | GET /auth/github/callback
GET  /org | PATCH /org | GET /org/members | POST /org/members | PATCH|DELETE /org/members/:user_id
GET  /repos | POST /repos {provider:"local",path} | {provider:"github",owner,name} | {provider:"gitlab"|"bitbucket",owner,name,token}
GET  /repos/:id | DELETE /repos/:id | PATCH /repos/:id/settings
DELETE /repos/:id/learning?scope=feedback|rules|all   (admin; forget votes/counters, `@mantis remember` rules, or both)
POST /repos/:id/index {mode?} | GET /repos/:id/index-runs
GET  /repos/:id/tree | /repos/:id/file?path= | /repos/:id/symbols?q=&path= | /repos/:id/graph?path=|symbol=&depth= | /repos/:id/search?q=
GET  /repos/:id/branches | POST /repos/:id/pulls/local {base,head,title,body}    (review two local branches; no GitHub needed)
GET  /repos/:id/knowledge | GET|PUT /repos/:id/knowledge/:slug | POST /repos/:id/knowledge/rebuild
GET  /pulls?repo=&state= | GET /pulls/:id | GET /pulls/:id/diff | GET /pulls/:id/reviews | POST /pulls/:id/reviews
GET  /reviews/:id (+findings, tasks) | GET /reviews/:id/stream (SSE) | POST /reviews/:id/cancel | POST /reviews/:id/post
GET  /reviews/:id/tasks/:task_id/events | GET /reviews/:id/test-runs | GET /test-runs/:id
GET  /findings?repo=&severity=&status=&category=&source=&q= | PATCH /findings/:id {status} | POST /findings/:id/feedback {kind,comment}
GET  /rules?repo= | POST /rules | PATCH|DELETE /rules/:id
GET  /analytics/overview?repo=&days= | GET /analytics/timeseries?metric=&repo=&days=
GET  /integrations | GET /settings | PATCH /settings | GET /settings/ai   (provider status; never keys)
GET  /jobs?status= | GET /events (SSE: global progress)
POST /webhooks/github                          (HMAC verified, idempotent on X-GitHub-Delivery)
POST /webhooks/gitlab                          (X-Gitlab-Token, idempotent on X-Gitlab-Event-UUID)
POST /webhooks/bitbucket                       (X-Hub-Signature HMAC when configured, idempotent on X-Request-UUID)
```
DTOs serialize the `mantis-core` types directly (snake_case enums). The TypeScript mirror lives in `web/src/api/types.ts`.

## 8. Running locally (₹0)
See `README.md`. Postgres 16 + pgvector, Redis 7, Docker (for sandboxed tests), Rust stable, Node 22.
