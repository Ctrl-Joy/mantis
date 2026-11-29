# Deploy MANTIS for free: Vercel + Neon + Upstash + Render

| Part | Service (free tier) | What runs there |
|---|---|---|
| Frontend | **Vercel** (Hobby) | the React app (`web/`), proxying `/api/*` to the backend |
| Database | **Neon** | Postgres 16 with pgvector and pg_trgm: the source of truth and the job queue |
| Redis | **Upstash** (optional) | cache, locks, live-progress pub/sub; MANTIS works without it |
| Backend | **Render** (free web service) | the `mantis all-in-one` Docker image: API, webhooks, worker |

Free tiers change; check each provider's current limits. The only running cost is model usage. Real reviews
use your Anthropic key, and the benchmark averaged about 5¢ per PR; without a key, MANTIS runs its free
deterministic mock.

**What the free backend gives up** (the [Docker VM option](deploy.md) keeps all of these):
- it sleeps after about 15 minutes without traffic, fixed below with an uptime ping;
- no Docker daemon, so runtime test validation is off (reported as *blocked*, never *passed*);
- no persistent disk, so clones and the search index are rebuilt after a restart;
- about 512 MB of RAM, fine for small and medium repositories.

## 1. Neon (database)
1. Create a project at neon.tech, picking a region near your Render region.
2. Copy the **direct** connection string (not the pooled `-pooler` host; transaction pooling breaks prepared
   statements) and add `?sslmode=require` if it is missing:
   `postgres://USER:PASSWORD@ep-xxx.REGION.aws.neon.tech/neondb?sslmode=require`
3. Nothing else: MANTIS runs its migrations on start, which create the `vector` and `pg_trgm` extensions.

## 2. Upstash (Redis, optional)
Create a Redis database at upstash.com and copy its `rediss://default:PASSWORD@HOST:6379` URL. Skip this
step to run without Redis.

## 3. Render (backend)
1. Push this repository to GitHub, then in Render choose **New → Blueprint** and select it. `render.yaml`
   defines the service (Docker, free plan, health check `/api/health`).
2. Fill in the variables Render asks for: `DATABASE_URL` (Neon), `REDIS_URL` (Upstash, or leave it empty),
   `ANTHROPIC_API_KEY` (optional), and for now `MANTIS_PUBLIC_URL` / `MANTIS_WEB_ORIGIN` set to
   `https://<service>.onrender.com`. You'll change them to the Vercel URL in step 5. `MANTIS_SECRET_KEY` is generated.
3. Create the service, but don't expect it to come up yet: with `MANTIS_AUTH_MODE=github` the server refuses
   to start until the GitHub OAuth credentials and the App's private key from step 4 are in place. Don't
   switch to dev login to get past this; on a public host it lets anyone in.

## 4. GitHub App
GitHub → Settings → Developer settings → **New GitHub App**:
- **Homepage URL:** your Vercel URL (or the Render URL for now).
- **Callback URL:** `https://<your-app>.vercel.app/api/auth/github/callback`.
- **Webhook URL:** `https://<service>.onrender.com/api/webhooks/github`. Send webhooks straight to Render,
  not through Vercel. Set the **Webhook secret** to `openssl rand -hex 32`.
- **Repository permissions:** Pull requests read & write; Contents read (read & write to let `@mantis fix` push
  fix commits); Checks read & write; Issues read & write; Metadata read.
- **Events:** Pull request, Issue comment, Pull request review comment, Installation, Installation repositories, Push.

Create it, then:
1. Note the App ID and slug.
2. Generate a private key and upload it in Render as a **Secret File** named `github-app.pem`.
3. Create a client secret.
4. Set `GITHUB_APP_ID`, `GITHUB_APP_SLUG`, `GITHUB_WEBHOOK_SECRET`, `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET`
   in Render, and redeploy.
5. Open `https://<service>.onrender.com/api/health`. It should report `"db": true`.

`MANTIS_AUTH_MODE=github` is required on a public host: dev login would let anyone in.

## 5. Vercel (frontend)
1. In `web/vercel.json`, replace the backend URL in the `/api/:path*` rewrite (it points at this project's own
   Render service) with your Render URL, `https://<service>.onrender.com/api/:path*`, then commit.
2. In Vercel, choose **New Project**, pick this repository and set **Root Directory** to `web`. Deploy.
3. In Render, set `MANTIS_PUBLIC_URL` and `MANTIS_WEB_ORIGIN` to `https://<your-app>.vercel.app` and redeploy. Because the
   browser only talks to Vercel, the session cookie and the OAuth callback stay on one domain.

## 6. Keep the backend awake (free)
Render's free service sleeps after about 15 minutes without traffic, and GitHub gives up on a webhook after
about 10 seconds, so the first event after a nap can be missed. Two things cover it:
1. **An uptime ping.** Create a free monitor at UptimeRobot (or cron-job.org) for
   `https://<service>.onrender.com/api/health`, every 5–10 minutes. One always-on service fits Render's monthly
   free instance hours. A GitHub Actions schedule also works, but it can run late and is disabled after 60 days
   without repository activity.
2. **Built-in catch-up.** Every 5 minutes, and at start-up, MANTIS lists each repository's open PRs and reviews
   any head commit it has not reviewed yet, following the same rules as webhooks (auto-review, drafts,
   `triggerOnUpdates`). A missed webhook only delays a review; it never loses it.

## 7. Try it
Install the GitHub App on a repository and open a pull request. MANTIS reacts 👀 within seconds (a minute if it
was asleep), then posts the summary and inline comments. Run `@mantis help` in a PR comment for commands.

## Upgrade path
For the runtime test sandbox, no sleeping and a persistent disk, run `deploy/docker-compose.yml` on a VM
(for example a free Oracle Cloud Ampere instance). See [deploy.md](deploy.md); Postgres and Redis then run
on the same machine.
