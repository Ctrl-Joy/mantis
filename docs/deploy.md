# Deploying MANTIS

MANTIS is one Rust binary (`mantis all-in-one` = API + webhooks + worker) plus Postgres (pgvector), Redis (optional) and a Docker daemon for sandboxed test runs. Everything is in `deploy/docker-compose.yml`.

## What a host must provide
- An always-on machine (reviews run in the background; webhooks arrive any time). Serverless/sleeping free tiers do not fit.
- Docker. The sandbox runs untrusted repository code; it needs a Docker daemon. Compose runs a **separate** Docker-in-Docker daemon on an internal-only network so test containers never touch the host daemon.
- ≥ 2 vCPU / 4 GB RAM for small teams; disk for clones + sandbox images (20 GB+).
- A public HTTPS URL for GitHub webhooks (Cloudflare Tunnel needs no open ports or domain purchase).

## ₹0 option: Oracle Cloud Always Free + Cloudflare Tunnel
Oracle's Always Free tier includes Ampere (ARM) VMs (up to 4 OCPU / 24 GB RAM in total) and 200 GB block storage; the image builds natively on arm64. Caveats (check current terms — free tiers change): sign-up needs a card; ARM capacity is sometimes unavailable per region; Oracle may reclaim Always Free instances it deems idle. Untrusted-code execution on any free host is at your own risk — keep the sandbox limits on.

1. **VM**: create an Ubuntu 24.04 Ampere instance (e.g. 4 OCPU / 24 GB), boot volume ≥ 100 GB. SSH in.
2. **Docker**: `curl -fsSL https://get.docker.com | sh && sudo usermod -aG docker $USER` (re-login).
3. **Code**: `git clone https://github.com/Ctrl-Joy/mantis && cd mantis`
4. **Config**: `cp deploy/.env.example deploy/.env`, then set `POSTGRES_PASSWORD` and `MANTIS_SECRET_KEY` (`openssl rand -hex 32` each), AI keys, and the URLs from step 5.
5. **Tunnel**: Cloudflare dashboard → Zero Trust → Networks → Tunnels → Create (cloudflared) → copy the token into `CLOUDFLARE_TUNNEL_TOKEN`; add a public hostname routing to `http://app:8080`. Use that hostname for `MANTIS_PUBLIC_URL` / `MANTIS_WEB_ORIGIN`. (Without your own domain, a quick `cloudflared tunnel --url` gives a temporary trycloudflare.com URL — fine for testing, not for a GitHub App, since it changes.)
6. **Start**: `docker compose -f deploy/docker-compose.yml --env-file deploy/.env --profile tunnel up -d --build`
7. **Check**: `curl -s localhost:8080/api/health` → `"status":"ok"`, `"docker":true`.

## GitHub App
GitHub → Settings → Developer settings → GitHub Apps → New GitHub App:
- **Homepage URL**: `MANTIS_PUBLIC_URL`
- **Callback URL**: `MANTIS_PUBLIC_URL/api/auth/github/callback` (enable "Request user authorization (OAuth) during installation" only if you want it)
- **Webhook URL**: `MANTIS_PUBLIC_URL/api/webhooks/github`; **Webhook secret**: `openssl rand -hex 32` → `GITHUB_WEBHOOK_SECRET`
- **Repository permissions**: Pull requests — Read & write; Contents — Read; Checks — Read & write; Issues — Read & write (PR comments); Metadata — Read
- **Subscribe to events**: Pull request, Issue comment, Pull request review comment, Installation, Installation repositories, Push
- Create → note **App ID** and **slug**; generate a **private key** → save as `deploy/secrets/github-app.pem` (never commit it); create an OAuth **client secret** → `GITHUB_CLIENT_ID` / `GITHUB_CLIENT_SECRET`.
- Install the App on the repositories to review, then `docker compose ... up -d` again to load the settings. Open a PR: MANTIS reacts 👀, reviews, posts a summary + inline comments.

## Split option: frontend on Vercel, backend on a Docker host
**Frontend (Vercel).** Import the repository with root directory `web/` (`web/vercel.json` sets the Vite
build, SPA fallback and asset caching). Replace `https://mantis-api.example.com` in `web/vercel.json` with
the backend's public URL: Vercel proxies `/api/*` there, so the browser stays same-origin and the
`SameSite=Lax` session cookie keeps working (SSE streams included). On the backend set:
- `MANTIS_WEB_ORIGIN=https://<app>.vercel.app` (CORS + CSRF origin check, post-login redirect);
- for GitHub login through the proxy, `MANTIS_PUBLIC_URL=https://<app>.vercel.app` and register
  `https://<app>.vercel.app/api/auth/github/callback` as the OAuth callback, so the OAuth state cookie and
  the callback share a domain. Webhooks can still point straight at the backend.

Without the rewrite, build with `VITE_API_BASE_URL=https://api.example.com`; that cross-origin mode needs
CORS with credentials and a cookie that is valid cross-site, so the rewrite is recommended. See `web/README.md`.

**Backend.** Any host that runs the `deploy/Dockerfile` image and keeps it running (a VPS with Compose,
Fly.io, Render, Railway, ...). Database: any Postgres 16 with pgvector (e.g. Neon); Redis: any Redis 7
(e.g. Upstash) or none. Mount a persistent volume at `MANTIS_DATA_DIR` (clones, worktrees, the Tantivy
search index; the index is rebuilt from Postgres if the volume is lost). Set `MANTIS_SANDBOX_ENABLED=false`
where Docker is unavailable — runtime validation is then reported as *blocked*, never as passed.

**Semantic search.** `MANTIS_EMBEDDINGS=hashing` (default: local, free, deterministic) or `gemini` (uses
`GEMINI_API_KEY`; model `MANTIS_EMBEDDING_MODEL`, default `gemini-embedding-001`, 384 dimensions). Switching
models re-embeds chunks on the next index run; vectors from different models are never mixed.

## Operations
- Logs: `docker compose -f deploy/docker-compose.yml logs -f app` (JSON).
- Upgrade: `git pull && docker compose ... up -d --build` (migrations run automatically on start).
- Backup: `docker compose ... exec db pg_dump -U mantis mantis | gzip > mantis-$(date +%F).sql.gz`.
- Base-image rate limits: pass `--build-arg RUST_IMAGE=mirror.gcr.io/library/rust:1-bookworm` (and the NODE/RUNTIME/DOCKER_CLI equivalents) to `docker build`.
