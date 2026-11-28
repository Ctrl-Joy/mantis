#!/usr/bin/env bash
# Local development: ensure Postgres/Redis, migrate, run `mantis all-in-one` + Vite.
# Usage: scripts/dev.sh            (Ctrl-C stops everything)
set -euo pipefail
cd "$(dirname "$0")/.."

[ -f .env ] || { cp .env.example .env; echo "created .env from .env.example"; }
set -a; . ./.env; set +a
DATABASE_URL="${DATABASE_URL:-postgres://postgres@localhost:5432/mantis}"
REDIS_URL="${REDIS_URL:-redis://localhost:6379}"

have() { command -v "$1" >/dev/null 2>&1; }

# ── Postgres ──
if ! pg_isready -d "$DATABASE_URL" >/dev/null 2>&1; then
  if have docker; then
    echo "starting Postgres (pgvector) in docker…"
    docker start mantis-pg >/dev/null 2>&1 || docker run -d --name mantis-pg -p 5432:5432 \
      -e POSTGRES_HOST_AUTH_METHOD=trust -e POSTGRES_DB=mantis pgvector/pgvector:pg16 >/dev/null
    for _ in $(seq 1 30); do pg_isready -d "$DATABASE_URL" >/dev/null 2>&1 && break; sleep 1; done
  else
    echo "Postgres is not reachable at $DATABASE_URL and docker is unavailable" >&2; exit 1
  fi
fi
DB_NAME="${DATABASE_URL##*/}"; DB_NAME="${DB_NAME%%\?*}"
psql "${DATABASE_URL%/*}/postgres" -tAc "SELECT 1 FROM pg_database WHERE datname='$DB_NAME'" | grep -q 1 \
  || psql "${DATABASE_URL%/*}/postgres" -c "CREATE DATABASE \"$DB_NAME\"" >/dev/null

# ── Redis (optional) ──
if ! (have redis-cli && redis-cli -u "$REDIS_URL" ping >/dev/null 2>&1); then
  if have docker; then
    echo "starting Redis in docker…"
    docker start mantis-redis >/dev/null 2>&1 || docker run -d --name mantis-redis -p 6379:6379 redis:7-alpine >/dev/null || true
  else
    echo "Redis not reachable; continuing (in-process events + DB polling)"
  fi
fi

# ── backend ──
cargo build -p mantis-server
./target/debug/mantis migrate
./target/debug/mantis all-in-one &
API_PID=$!
trap 'kill $API_PID $WEB_PID 2>/dev/null || true' EXIT INT TERM

# ── frontend ──
WEB_PID=""
if [ -f web/package.json ] && have pnpm; then
  (cd web && { [ -d node_modules ] || pnpm install; } && pnpm dev) &
  WEB_PID=$!
  echo "UI: ${MANTIS_WEB_ORIGIN:-http://localhost:5173}   API: ${MANTIS_PUBLIC_URL:-http://localhost:8080}/api"
else
  echo "pnpm not found; API only at ${MANTIS_PUBLIC_URL:-http://localhost:8080}/api"
fi
wait
