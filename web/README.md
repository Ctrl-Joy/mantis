# MANTIS web

React 18 + TypeScript frontend for MANTIS: Vite 5, Tailwind 3 with shadcn/ui components,
TanStack Query for server state, Zustand for client UI state, React Router 6 and Monaco.

```
src/
  api/            fetch client, typed TanStack Query hooks, API types
  components/ui/  shadcn/ui primitives (button.tsx, dialog.tsx, …) + index.tsx app-level kit
  stores/         Zustand stores (theme, pull-request workspace, layout)
  pages/          routes
  dev/fixtures.ts FAKE data for unit and e2e tests only (never imported by the app)
e2e/              Playwright suite
```

## Develop

```sh
pnpm install
pnpm dev            # http://localhost:5173, proxies /api to the server on :8080
```

Start the backend from the repository root (see the top-level README). `pnpm typecheck`
runs `tsc` over `src/`, `e2e/` and the configs.

### UI components

`components.json` is configured for the shadcn CLI (`new-york` style, `@/components/ui`,
`@/lib/utils`). The components are styled with the MANTIS tokens from `src/index.css`
(`bg-panel`, `text-fg-muted`, `border-border`, `bg-accent`, `sev-*`, …). The shadcn variable
names (`--background`, `--primary`, `--destructive`, `--ring`, …) are defined as aliases of
those tokens, so CLI-added components get the right palette in both themes. `accent` and
`muted` keep their MANTIS meanings (brand green, muted surface), so check `accent` classes
in anything the CLI generates. Pages import the app-level kit from `@/components/ui`
(`Button`, `Dialog`, `TabsList`, `Menu*`, `Panel`, …).

### State

Server data lives in TanStack Query (`src/api/hooks.ts`). Browser-only UI state lives in
Zustand stores under `src/stores/`: the theme preference (`mantis.theme` in localStorage,
also read by the inline script in `index.html` to avoid a flash), the PR workspace's live
SSE progress and diff layout (`mantis.diff.mode`), and the sidebar state.

## Test

```sh
pnpm test           # Vitest unit tests (src/**/*.test.ts[x])
pnpm e2e            # Playwright suite (e2e/*.spec.ts) on Chromium
pnpm screenshots    # regenerate e2e/screenshots/*.png, light and dark
```

The Playwright suite starts its own Vite server on port 5174 (`E2E_PORT` overrides this)
and answers every `/api/*` request from `src/dev/fixtures.ts` (see `e2e/support.ts`), so
no backend or database is needed. Each test also fails on uncaught page errors. Traces are
off by default; use `pnpm e2e --trace on` when debugging. If you need a browser, run
`pnpm exec playwright install chromium`. CI images that ship a browser for
`@playwright/test@1.63.0` only need `PLAYWRIGHT_BROWSERS_PATH` set.

## Build

```sh
pnpm build          # tsc + vite build → dist/
pnpm preview
```

In a single-host deployment the Rust server serves `dist/` (`MANTIS_WEB_DIST`) next to `/api`.

## Deploy the frontend on Vercel

`vercel.json` configures a Vite build (`pnpm build` → `dist`), a SPA fallback to
`/index.html`, and a rewrite that proxies `/api/*` (REST, SSE streams, the GitHub OAuth
login/callback and webhooks) to the backend:

1. Create a Vercel project with **Root Directory** set to `web`.
2. In `vercel.json`, replace the backend URL in the `/api/:path*` rewrite (this repository points it at
   its own Render service) with your backend origin.
3. Configure the backend for the Vercel URL, e.g. `https://mantis.vercel.app`:
   - `MANTIS_WEB_ORIGIN=https://mantis.vercel.app`. The CSRF origin check accepts this
     origin, and the server redirects here after login.
   - For GitHub login through the proxy, set `MANTIS_PUBLIC_URL` to the same Vercel URL and
     register `https://mantis.vercel.app/api/auth/github/callback` as the OAuth callback.
     The OAuth state cookie and the session cookie are then both set on the Vercel domain.

The rewrite keeps the browser on a single origin. The session cookie (`SameSite=Lax`)
therefore works without any CORS setup, and this is the recommended setup. Long-lived SSE
connections can be closed by the proxy's timeout. The client reconnects with backoff.

### Without the rewrite: `VITE_API_BASE_URL`

To call the backend directly, set the backend origin at build time:

```sh
VITE_API_BASE_URL=https://api.example.com pnpm build
```

The fetch client, the SSE streams and the GitHub login link then use that origin instead of
same-origin `/api`. Default is empty (same origin). Cross-origin mode needs these on the backend:

- CORS that allows the frontend origin with credentials (the server allows `MANTIS_WEB_ORIGIN`);
- a session cookie the browser sends on cross-origin `fetch`/`EventSource`. With
  `SameSite=Lax` that only happens when frontend and backend are on the same site (for
  example `app.example.com` and `api.example.com`). Fully cross-site setups would need
  `SameSite=None; Secure` cookies, which the backend does not set today.

Remove the `/api/:path*` rewrite from `vercel.json` when you use this mode.
