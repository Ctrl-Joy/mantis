# MANTIS — handoff

State on 2026-11-29. Everything below is on branch `mantis-v1` (PR
[Ctrl-Joy/mantis#2](https://github.com/Ctrl-Joy/mantis/pull/2)) and deployed from it. Read `README.md`,
`docs/architecture.md` and `bench/README.md` first.

## What is built

- **Review engine.** Rust backend (Axum, Tokio, SQLx, gix, Tree-sitter, petgraph, Tantivy, pgvector, Redis),
  seven agents, Claude + Gemini behind provider traits with routing, retries and fallback, and a deterministic
  mock provider.
- **Providers.** GitHub App (REST, GraphQL thread resolution, signed webhooks, 5-minute catch-up of missed PRs),
  GitLab and Bitbucket Cloud (token-based; webhook secrets required).
- **Review behaviour borrowed from competitors** (sources: `docs/research/competitor-features.md`):
  - CodeRabbit-style low-noise profiles (`quiet` / `chill` / `assertive`);
  - Greptile-style 👍/👎 learning, with a **Reset what MANTIS learned** button on the Learning tab
    (`DELETE /api/repos/:id/learning?scope=feedback|rules|all`, admin/owner only);
  - Cursor-Bugbot-style fix hand-off (Fix in Cursor, prompt, `claude` command, `git apply` patch);
  - Graphite-style PR-size report and stack-split suggestions.
- **Autofix (GitHub).** `@mantis fix` (reply on a finding) or `@mantis fix all` (PR comment). It refuses unless
  autofix is on, the requester has write access (collaborator-permission API), the branch is in the same repo
  and is not the default branch, and the head is still the reviewed commit. Fixes are the finding's suggested
  change or a `fix`-role model edit near the finding, in that file only. The commit is pushed through the Git
  Data API without force. Needs the App permission **Contents: Read & write**. GitLab/Bitbucket reply
  "GitHub-only for now".
- **Benchmark** (`bench/`): 60 cases (50 planted bugs, 10 clean) plus 24 held-out.
  - Claude v1.1: recall 50/50, Medium+ precision 73.6%, 2/10 clean PRs flagged.
  - Held-out: 20/20, 79.3%.
  - Full table and changelog: `bench/README.md`.
- **Web.** React + Vite + Tailwind + shadcn/ui + TanStack Query + Zustand + Monaco. Screenshots are in
  `docs/screenshots/`.
- **Tests.** 218 Rust tests (DB/API via Testcontainers), Vitest 68, Playwright e2e 24. CI is in
  `.github/workflows/ci.yml`.

## Live deployment (free tier)

| Part | Where | Notes |
|---|---|---|
| Frontend | Vercel project `mantis` → https://mantis-mauve.vercel.app | `/api/*` rewritten to Render (`web/vercel.json`). Deployment protection is off. |
| Backend | Render service `mantis` → https://mantis-k0ex.onrender.com | Docker, free plan, auto-deploys from `mantis-v1`; health `/api/health`. |
| Database | Neon project `mantis` (aws-us-west-2) | Direct (non-pooled) connection string in Render's `DATABASE_URL`. |
| GitHub App | `mantis-review-c8u5` (App ID 5977052) | Private key is the Render secret file `github-app.pem`. Client and webhook secrets are Render env vars. |
| Model | Claude | `ANTHROPIC_API_KEY` is set in Render. |

Secrets live only in Render (env vars and the secret file) and in each provider's dashboard. None are in the
repo. `web/public/setup-github-app.html` registers a new GitHub App from a manifest; it asks for the backend URL.

## Open items (owner actions)

1. **Merge PR #2.** Then point Render's branch at `main`, and let Vercel deploy production from `main`.
2. **Resolve the security threads on PR #1 (closed; replaced by #2).** Every finding is fixed in code and replied to. The threads were
   deliberately left open for the maintainer.
3. **Grant autofix's permission.** GitHub App settings → Permissions → Contents: **Read and write**, then accept
   the change on the installation. Until then `@mantis fix` replies asking for it.
4. **Keep Render awake.** Add an UptimeRobot (or similar) monitor on `/api/health` every 5 minutes. Catch-up
   covers missed PR reviews either way.
5. **Head-to-head with CodeRabbit.**
   - Create an empty public repo (e.g. `Ctrl-Joy/mantis-bench-arena`).
   - Install CodeRabbit and `mantis-review-c8u5` on it.
   - Publish the cases with `bench/scripts/publish-prs.sh`.
   - Import both tools' comments with `mantis-bench import-github`.
   - Score them with the same rule (see `bench/README.md` → "Run it on another reviewer").
   - Cost on the MANTIS side is about $2.50 of Claude usage.

## Known limits / not verified end to end

- Bitbucket fork PRs and the force-pushed-fork path have unit tests only; an end-to-end test needs a real
  Bitbucket host.
- GitLab webhook auto-retry after a 503 is undocumented. Check it on the GitLab version you use.
- The autofix job has no single server-level test (webhook → job → commit); its parts are tested separately. The
  model-written fix path has only run against the mock provider.
- Render's free plan has no Docker daemon, so runtime test validation reports "blocked". Use
  `deploy/docker-compose.yml` on a VM for the sandbox (`docs/deploy.md`).

## Local development

```bash
cp .env.example .env            # set MANTIS_SECRET_KEY (openssl rand -hex 32)
scripts/dev.sh                  # Postgres/Redis in Docker, migrations, API + worker, Vite
cargo test --workspace --all-features
(cd web && pnpm test && pnpm e2e)
```

Real-model benchmark: `ANTHROPIC_API_KEY=… MANTIS_AI_ROUTING=bench/routing/anthropic-only.toml
./target/release/mantis-bench run --models env --label <label>` (about $2.50 for 60 cases).
