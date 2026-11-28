# MANTIS

**Multi-Agent Navigation, Testing & Inspection System** — a self-hostable, Rust-first AI code reviewer.
It indexes a repository into a code graph, reviews pull requests with seven specialised agents
(logic, security, performance, architecture, testing, regression, quality), validates findings
against real code (and optionally a Docker sandbox), and posts a summary + inline comments to GitHub.

Architecture: [`docs/architecture.md`](docs/architecture.md) · product research: [`docs/research/greptile-analysis.md`](docs/research/greptile-analysis.md).

## Mock vs. real AI — read this first

Without `ANTHROPIC_API_KEY` / `GEMINI_API_KEY`, every model role uses the **deterministic mock provider**.
Mock reviews are real in what they report — findings come from deterministic static analyzers that
parse your actual code, with evidence — but there is **no model reasoning**: summaries are templated
and the mock never invents findings. Such reviews are stored with `providers = ["mock:deterministic"]`,
labelled **"Mock AI — not real model analysis"** in the UI and in posted GitHub comments, and counted
separately in analytics. Runtime verdicts only come from actual sandbox runs; if Docker is unavailable
a run is recorded as `blocked`, never `passed`.

## Quickstart (local, no GitHub needed)

Requirements: Rust stable, Postgres 16 with `pgvector`, Node 22 + pnpm (UI), optional Redis 7 and Docker.

```bash
cp .env.example .env          # set MANTIS_SECRET_KEY (openssl rand -hex 32)
scripts/dev.sh                # starts pg/redis in docker if needed, migrates, runs API+worker and Vite
```

Open http://localhost:5173, click **Dev login**, then **Connect repository → Local** and give an absolute
path to any git repository under `$HOME` or `/tmp` (`MANTIS_LOCAL_REPO_ROOTS`). MANTIS indexes it;
choose two branches to open a local pull request and run a review.

Manual commands:

```bash
cargo build -p mantis-server
./target/debug/mantis migrate        # apply migrations
./target/debug/mantis all-in-one     # API + webhooks + SSE + job worker in one process
./target/debug/mantis serve          # API only      (default)
./target/debug/mantis worker         # job runner only (scale horizontally; jobs use SKIP LOCKED)
```

The same flow via the API:

```bash
B=http://localhost:8080/api; C="-s -b /tmp/cj -c /tmp/cj -H content-type:application/json"
curl $C -X POST $B/auth/dev-login -d '{}'
curl $C -X POST $B/repos -d '{"provider":"local","path":"/home/me/code/myrepo"}'     # → indexes
curl $C -X POST $B/repos/<repo_id>/pulls/local -d '{"base":"main","head":"feature","title":"My change","body":""}'
curl $C $B/reviews/<review_id>                 # findings, tasks, test runs
curl -N -b /tmp/cj $B/reviews/<review_id>/stream   # live progress (SSE)
```

## GitHub App

Create a GitHub App with permissions *Pull requests: read & write*, *Contents: read*, *Issues: read & write*,
*Checks: read & write*, *Metadata: read*; subscribe to `pull_request`, `issue_comment`,
`pull_request_review_comment`, `push`, `installation`, `installation_repositories`. Webhook URL:
`$MANTIS_PUBLIC_URL/api/webhooks/github`. Set `GITHUB_APP_ID`, `GITHUB_APP_SLUG`,
`GITHUB_APP_PRIVATE_KEY_PATH`, `GITHUB_WEBHOOK_SECRET` (and `GITHUB_CLIENT_ID/SECRET` with
`MANTIS_AUTH_MODE=github` for OAuth login). Installing the app syncs its repositories; PRs are reviewed on
open / ready-for-review, on push when `triggerOnUpdates`, and on `@mantis review` / `@mantis re-review`.
Inline comments use badges **P0** (critical) · **P1** (high) · **P2** (medium) · **P3** (low) · **Note** (info);
findings outside the diff go into the summary comment, which is updated in place.

Per-repo configuration: `mantis.json` or `.mantis/config.json` (camelCase `ReviewConfig` + `rules`), layered
over org settings and repo settings from the UI. GitLab and Bitbucket are not supported yet (the
`ScmProvider` trait is the extension point).

## Tests

```bash
createdb mantis_test   # integration tests use postgres://postgres@localhost:5432/mantis_test
cargo test             # DB, sandbox (Docker; skipped if unavailable), GitHub mock-server and API tests
cargo clippy --all-targets -- -D warnings
```

## Layout

| Path | What |
|---|---|
| `crates/mantis-core` | shared domain types and traits |
| `crates/mantis-git` · `mantis-intel` | git access · parsing, indexing, code graph, retrieval, knowledge base |
| `crates/mantis-ai` · `mantis-agents` | provider router (mock / Anthropic / Gemini) · orchestrator + 7 agents |
| `crates/mantis-sandbox` | Docker `TestExecutor` (no network, read-only, capped) |
| `crates/mantis-db` | Postgres models, queries, job queue, FTS search |
| `crates/mantis-integrations` | `ScmProvider`, GitHub App/OAuth/webhooks, comment rendering |
| `crates/mantis-server` | `mantis` binary: Axum API, auth/RBAC, SSE, workers, pipelines |
| `web/` | React + Vite frontend |
| `migrations/` | SQL schema |
