#!/usr/bin/env bash
# Publish the benchmark repositories as pull requests in ONE GitHub repository,
# so hosted reviewers (CodeRabbit, Greptile, Cursor Bugbot, Graphite, ...) can
# review every case. Repositories have opaque names (case-<hash>) so nothing
# reveals the planted defect; for each, branch `bench/<name>/base` holds the base
# and `bench/<name>/pr` the change, and a PR is opened from pr into base.
#
#   bench/scripts/publish-prs.sh <repos-dir from `mantis-bench generate`> <owner/repo>
#
# Requires git and an authenticated gh CLI with push access to <owner/repo>.
set -euo pipefail
SRC="${1:?repos dir}"; TARGET="${2:?owner/repo}"
REMOTE="https://github.com/${TARGET}.git"
for dir in "$SRC"/*/; do
  id="$(basename "$dir")"
  title="$(git -C "$dir" log -1 --format=%s pr)"
  body="$(git -C "$dir" log -1 --format=%b pr)"
  git -C "$dir" push -q --force "$REMOTE" "main:refs/heads/bench/$id/base" "pr:refs/heads/bench/$id/pr"
  if ! gh pr view --repo "$TARGET" "bench/$id/pr" >/dev/null 2>&1; then
    gh pr create --repo "$TARGET" --base "bench/$id/base" --head "bench/$id/pr" \
      --title "$title" --body "${body:-$title}" >/dev/null
  fi
  echo "published $id"
done
