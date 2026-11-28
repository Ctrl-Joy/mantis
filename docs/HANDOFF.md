# MANTIS — session handoff (Phase 9 start)

State at handoff (2026-11-28): Phases 1–8 implemented and verified locally with the mock provider. Everything is on `main`. Read `docs/architecture.md`, `docs/e2e-report.md` first.

## Environment (cloud env `mantis`)
- `ANTHROPIC_API_KEY` — environment variable (visible to commands in the session).
- Gemini key — **network secret** injected by the proxy as `x-goog-api-key` for `generativelanguage.googleapis.com`. Inside the container the key does not exist: run MANTIS with `GEMINI_API_KEY=proxy-injected-placeholder` (the router only checks the variable is non-empty; the proxy replaces the header value).
- Gemini access verified: `gemini-3.8-flash` and `gemini-3-flash-preview` → 200. `gemini-3.1-pro-preview` / `gemini-pro-latest` → 429 quota (key's project likely on free tier); `gemini-2.5-*` retired for new users. Routing now uses `gemini-3.8-flash`.

## Local setup in a fresh container
```bash
apt-get install -y -q postgresql-16-pgvector            # also in the env setup script
mkdir -p .local && chown postgres .local                 # pgdata lives in .local/ (git-ignored)
su postgres -c "/usr/lib/postgresql/16/bin/initdb -D $PWD/.local/pgdata -U postgres --auth=trust"
su postgres -c "/usr/lib/postgresql/16/bin/pg_ctl -D $PWD/.local/pgdata -l $PWD/.local/pgdata/pg.log -o '-p 5432 -k /tmp -c listen_addresses=localhost' start"
psql -h localhost -U postgres -c "create database mantis" -c "create database mantis_test"
redis-server --daemonize yes
nohup dockerd >/tmp/dockerd.log 2>&1 &                    # sandbox; Docker Hub rate-limits: pull via mirror.gcr.io/library/<image> and docker tag
cargo build -p mantis-server && (cd web && pnpm install && pnpm build)
fixtures/make-demo-repo.sh                                # ~/mantis-demo with seeded defects
```
Run (`.env.example` lists all vars): `DATABASE_URL=postgres://postgres@localhost:5432/mantis MANTIS_AUTH_MODE=dev MANTIS_SECRET_KEY=$(openssl rand -hex 32) MANTIS_WEB_DIST=web/dist MANTIS_LOCAL_REPO_ROOTS=/root:/tmp:/home/user MANTIS_AI_ROUTING=config/ai-routing.example.toml GEMINI_API_KEY=proxy-injected-placeholder ./target/debug/mantis all-in-one`
API flow used for E2E (curl with cookie jar + `origin: http://localhost:8080` header): `POST /api/auth/dev-login` → `POST /api/repos {provider:"local",path}` → wait `status=ready` → `PATCH /api/repos/:id/settings {"runtimeValidation":true}` → `POST /api/repos/:id/pulls/local {base:"main",head:"feature/discounts",title}` → poll `GET /api/pulls/:id/reviews`, `GET /api/reviews/:id`.

## Phase 9 status (end of first session)
- Gemini path works end to end (TLS via system CA store fixed), but the key's free-tier **daily** quota was exhausted by 3 review runs; quality with real models is still unmeasured. See `docs/e2e-report.md` → Phase 9.
- Robustness verified: when every model call fails, reviews keep all static findings and say "Analysis degraded".
- Phase 10 partly done: `deploy/` (Dockerfile, compose, .env.example) + `docs/deploy.md`; web + Rust image stages build, release binary verified in a container. Runtime stage not built in the cloud container (Debian mirror blocked there).

## Phase 9 — next steps
1. **Verify the Anthropic adapter against current docs before the first real call** (invoke the `claude-api` skill): `crates/mantis-ai/src/ai_providers/anthropic.rs` pins `anthropic-version: 2026-10-21`, uses `output_config.format` json_schema for structured output and never sends `temperature`; default model `claude-opus-5-5`. Fix whatever the docs contradict.
2. Smoke-test both providers with one tiny request each, then run the demo review with real models. Baseline to beat (mock): 5/5 seeded defects, 0 false positives, regression runtime-reproduced.
3. With a real `testing` role, generated reproduction tests should now run in the sandbox — check `test_runs` kind `reproduction`.
4. Re-run the self-review (`5a11650..6f576db` on this repo) to measure false positives with real models (mock baseline: 0 High, 8 Low).
5. Record results in `docs/e2e-report.md` (Phase 9 section): findings vs ground truth, tokens/latency per role, provider fallbacks, cost notes.

## Then Phase 10
Docker Compose deployment (server image + web dist + Postgres/pgvector + Redis), GitHub App setup guide (permissions: Pull requests R/W, Contents R, Checks R/W, Issues R/W, Metadata R; events: pull_request, issue_comment, installation, installation_repositories, push), live GitHub test from a publicly reachable host.
