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

**Making the App public.** Anyone can then install it, and every review uses this server's AI key. Limits apply before
any model call: `MANTIS_ALLOWED_ACCOUNTS` (owners allowed; empty = all), `MANTIS_DAILY_REVIEWS_PER_ACCOUNT` (default 10
per owner per 24 hours), `MANTIS_UNLIMITED_ACCOUNTS` (owners exempt from the daily limit) and
`MANTIS_MONTHLY_REVIEW_LIMIT` (default 300 per calendar month, whole server). A blocked pull request gets a summary
comment saying why; `@mantis review` runs it once the limit allows. Repositories of accounts outside the allowlist are
not cloned or indexed. Someone who installs the App before logging in to the dashboard joins the installation's
organization on their first login.

**Connecting repositories (Greptile-style).** After signing in with GitHub, *Connect repository → Your repositories*
lists your repositories and those of your public organizations. **Install app** opens GitHub with that repository
preselected (reviews then run on every pull request and are posted on GitHub); **Add read-only** indexes a public
repository right away without installing anything, and *Any public repository* takes any `owner/name` or GitHub link.
Read-only repositories get no webhooks: their *Pull requests* tab lists open PRs from GitHub with a **Review** button,
and results stay in the dashboard. When the owner later installs the App, the repository moves to the owner's
organization. `GITHUB_PUBLIC_TOKEN` (optional) raises GitHub's rate limit for read-only repositories;
`MANTIS_MAX_PUBLIC_REPO_MB` (default 300) caps their size.

**Ask MANTIS (codebase chat).** Every repository and pull request has an **Ask** tab. MANTIS searches the indexed
code (hybrid search, wider excerpts of the best files, the repository overview and, for a pull request, its review
and findings), may run one extra search when the excerpts are not enough, and answers with `[path:lines]` citations
that link to the Files tab; it says so when the code does not contain the answer. On GitHub, comment
`@mantis ask <question>` on a pull request for an answer in a reply, with links to the cited lines. Answers use the
`chat` model role and count against `MANTIS_DAILY_QUESTIONS_PER_ACCOUNT` (default 30 per organization per 24 hours)
and `MANTIS_MONTHLY_QUESTION_LIMIT` (default 1000 per month, whole server). Without a model configured, MANTIS lists
the most relevant code instead of writing an answer.

Per-repo configuration: `mantis.json` or `.mantis/config.json` (camelCase `ReviewConfig` + `rules`), layered
over org settings and repo settings from the UI.

## GitLab and Bitbucket Cloud
Connect a repository with an access token (stored encrypted): `POST /api/repos
{"provider":"gitlab","owner":"group/sub","name":"project","token":"glpat-…"}` or `{"provider":"bitbucket",
"owner":"<workspace>","name":"<repo_slug>","token":"…"}`, then point the provider's webhook at
`$MANTIS_PUBLIC_URL/api/webhooks/gitlab` (secret token = `GITLAB_WEBHOOK_SECRET`) or `/api/webhooks/bitbucket`
(secret = `BITBUCKET_WEBHOOK_SECRET`). Self-managed GitLab: set `GITLAB_URL`. Reviews, `@mantis` commands, the
in-place summary, inline comments and a commit status work as on GitHub; see [`docs/deploy.md`](docs/deploy.md)
for scopes and limitations (no reactions on Bitbucket).

## How reviews stay useful

Borrowed, deliberately, from the best reviewers (sources in `docs/research/competitor-features.md`):

- **Low noise by default (CodeRabbit).** `profile` decides what is posted inline: `quiet` (P0/P1 only),
  `chill` (default; P0–P2) or `assertive` (everything). At most `maxComments` (20) inline comments,
  highest-value first. Everything else goes to a collapsed *Minor notes* section of the summary. The same
  issue in several places becomes one comment listing the other locations. Lock files, generated code
  (including `linguist-generated` paths in `.gitattributes`) and minified files are skipped. Threads of
  findings fixed by a later push are resolved automatically.
- **Learns from 👍/👎 (Greptile).** React on GitHub or vote in the UI. A comment similar to one your team 👎'd is
  not raised again. Reply to say why, and the reason is shown to the agents. 👍'd kinds of comment get a
  lower confidence bar. A category that is ignored 3+ times or net-downvoted is muted. Critical findings and
  logic/security issues always surface. Each summary says how many comments feedback hid, and the repo page
  shows what MANTIS learned. `@mantis remember <rule>` adds a team rule. Admins can reset what was learned
  from the repo's Learning tab (or `DELETE /api/repos/:id/learning`), optionally including remembered rules.
- **One click from comment to fix (Cursor Bugbot).** Every comment has *Fix in Cursor* (a prompt deeplink;
  Cursor asks before running it) and *Fix with your agent* (MANTIS page: copy the prompt or a
  `claude '<prompt>'` command, or download a `git apply`-able patch). The summary has *Fix all in Cursor*.
  On GitHub, reply `@mantis fix` on a comment (or comment `@mantis fix all`) and MANTIS commits the fix to the
  PR branch: the finding's own suggestion, or a small model-written change inside that finding's file. It only
  does this for people with write access, on branches in the same repository (never forks or the default
  branch), when the branch is still at the reviewed commit, and it never force-pushes. Turn it off with
  `autofix: false`. It needs the GitHub App permission *Contents: Read and write*.
- **Small PRs (Graphite).** Every review records the PR's size (XS ≤ 50, S ≤ 200, M ≤ 500, L ≤ 1000,
  XL more). Above `largePrLines` (500) or `largePrFiles` (10), the summary suggests a split into a stack of
  smaller PRs, ordered by the import graph, with `gt split --by-file` commands. `skipReviewAboveLines`
  (off by default) skips oversized PRs and asks for a split instead.

## Screenshots

From the fixture-backed UI (fake data; regenerate with `(cd web && pnpm screenshots:docs)`, then
`python3 scripts/compress-screenshots.py docs/screenshots`).

| | |
|---|---|
| ![Overview](docs/screenshots/overview.png) | ![Repositories](docs/screenshots/repositories.png) |
| **Overview** of recent reviews and findings | **Repositories** connected to MANTIS |
| ![Review with the Fix menu](docs/screenshots/review-fix-menu.png) | ![Large PR with a suggested split](docs/screenshots/pr-size-split.png) |
| **A review**, with evidence and the *Fix* hand-off menu | **PR size**: the split suggestion for a large PR |
| ![What MANTIS learned](docs/screenshots/repo-learning.png) | |
| **Learning**: what 👍/👎 taught MANTIS for a repository | |

## Benchmark

`bench/` is a reproducible benchmark of 60 pull requests (50 with one planted bug each, 10 clean) with a
tool-neutral scorer, so MANTIS and any other reviewer can be compared on the same inputs by the same rule.
See [`bench/README.md`](bench/README.md); results are committed under `bench/results/`.

## Tests

```bash
cargo test --workspace --all-features   # unit, DB, API, GitHub mock-server, sandbox tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cd web && pnpm test && pnpm e2e         # Vitest · Playwright (fixture-backed, no server needed)
```

DB and API tests start a throwaway `pgvector/pgvector:pg16` container with Testcontainers, so they only
need Docker; set `MANTIS_TEST_DATABASE_URL` to use an existing Postgres instead. Redis tests use
`MANTIS_TEST_REDIS_URL` (default `redis://127.0.0.1:6379`) and skip when it is unreachable. Sandbox tests
need the `alpine:3.20` image (`docker pull alpine:3.20`). CI (`.github/workflows/ci.yml`) runs all of it.

## Technology stack

| Layer | Used |
|---|---|
| Frontend | React 18, TypeScript, Vite, Tailwind CSS, shadcn/ui (Radix), TanStack Query, Zustand, Monaco, React Router |
| Backend | Rust: Axum, Tokio, Tower / tower-http, Serde, SQLx, Reqwest, Tracing, validator |
| Code intelligence | Tree-sitter, gitoxide (`gix`), petgraph, Tantivy, pgvector, Postgres FTS + pg_trgm |
| Data / infra | PostgreSQL (source of truth, job queue), Redis (cache, locks, pub/sub), Docker sandbox, Docker Compose |
| AI | Claude + Gemini behind Rust traits; configurable routing with retries, timeouts, fallback, JSON schemas; deterministic mock provider and local embedder |
| Integrations | REST + SSE, GitHub REST, GitHub GraphQL (review-thread resolution), signed webhooks |
| Quality | cargo test, tokio::test, mockall, Testcontainers, Playwright, Vitest, Clippy, rustfmt, GitHub Actions |
| Deploy | Docker / Compose, Vercel (frontend), any Docker host for the backend; env config, JSON logs, `/api/health` |

gRPC is not used: MANTIS is a modular monolith whose API and workers share Postgres/Redis, so there is no
internal service boundary for it to serve.

## Layout

| Path | What |
|---|---|
| `crates/mantis-core` | shared domain types and traits |
| `crates/mantis-git` · `mantis-intel` | git access (gitoxide) · parsing, indexing, code graph, Tantivy index, retrieval, knowledge base |
| `crates/mantis-ai` · `mantis-agents` | provider router (mock / Anthropic / Gemini), embeddings · orchestrator + 7 agents |
| `crates/mantis-sandbox` | Docker `TestExecutor` (no network, read-only, capped) |
| `crates/mantis-db` | Postgres models, queries, job queue, FTS + pgvector search, test DB provisioning |
| `crates/mantis-integrations` | `ScmProvider`, GitHub App/OAuth/webhooks, comment rendering |
| `crates/mantis-server` | `mantis` binary: Axum API, auth/RBAC, validation, SSE, workers, pipelines, hybrid search, Redis cache |
| `web/` | React + Vite frontend |
| `migrations/` | SQL schema |
