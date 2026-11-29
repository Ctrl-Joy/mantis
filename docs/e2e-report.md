# End-to-end verification — demo repository

Date: 2026-11-28. Build: `mantis all-in-one` (debug) against Postgres 16 + pgvector, Redis 7, Docker 29.
AI provider: **deterministic mock** (no model analysis). Every finding below comes from MANTIS's static analyzers, code graph and the Docker sandbox. Nothing was hand-edited.

Reproduce:
```bash
fixtures/make-demo-repo.sh            # creates ~/mantis-demo with seeded defects on feature/discounts
# start MANTIS (see README), then in the UI: Dev login → Connect repository (local path) → Review local branches main ← feature/discounts
node fixtures/ui-smoke.cjs <pull-request-id>   # optional: screenshots of the live UI
```

## Flow exercised (all through the public HTTP API / UI)
dev login → connect local repo → full index → create local PR → review (auto-enqueued) → enable `runtimeValidation` in repo settings → re-review → findings, tasks, test runs, issues explorer, analytics, UI screenshots.

## Index
8 files, 8 symbols, 19 edges (7 call edges, all resolved; 4 import edges), 20 chunks, 0 parse errors.

## Review result vs ground truth (`fixtures/demo-repo-expected.md`)

| Seeded defect | MANTIS finding | Severity | Source |
|---|---|---|---|
| Hardcoded `ghp_` token — config.js:3 | Hardcoded GitHub token | critical | static |
| `applyDiscount` arity change, stale caller checkout.js:7 | Call sites still use the old signature (related: checkout.js:7) | high | **runtime_reproduced** |
| `percent > 100 && percent < 0` — billing.js:3 | Condition on `percent` is always false | high | static |
| SQL concatenation — db.js:25 | SQL query built from interpolated input | high | static |
| `catch (e) {}` — orders.js:7 | Error is caught and silently ignored | medium | static |
| Missing tests | 2 Info findings, filtered by strictness (visible in **Rejected**) | info | static |

**5/5 seeded defects reported, 0 false positives**, merge score 1/5. Unchanged parameterized queries were not flagged.

Runtime: the existing suite (`npm test`) ran in a `node:22-slim` container with `--network none`, read-only root, dropped capabilities. It failed at head with `TypeError` thrown inside `applyDiscount` (src/billing.js:6); the Testing agent attributed that run only to the regression finding. The logic finding in the same function was deliberately **not** marked runtime-reproduced (the failing frame is not on its line).

Agent tasks (9, all succeeded): logic, security, performance, architecture, quality, testing ×2 (coverage, runtime verification), regression ×2 (one per changed symbol with dependents). Review wall time 2.5 s including the sandbox run.

## Defects found during E2E and fixed
1. SQL-injection analyzer missed bare helper calls (`query("..." + x)`) — added bare-call sinks (keyword + interpolation still required). Unit tests added.
2. No analyzer for contradictory numeric ranges (`x > 100 && x < 0`, `x > 0 || x < 120`) — added `contradictory_range`. Unit tests cover valid ranges that must not fire.
3. Existing-suite failures were never linked to findings — added stack-frame attribution with strict rules (whole function only for regression/API-contract findings; ±2 lines otherwise). Unit tests for Node/Python/Rust frame parsing.
4. Fixture bug: `node --test test/` is not a valid invocation on Node 22, so the demo suite never actually ran. MANTIS correctly refused to attribute that failure to any finding. Fixed to `node --test` (main 2/2 pass, head 0/2).

## Not yet verified
- Real Anthropic / Gemini calls (adapters tested only against mocked HTTP) — Phase 9.
- Posting to a real GitHub App installation (request shapes tested against a mock server only).
- Large repositories / performance at scale.

Screenshots of the live UI from this run: `docs/e2e/`.

## Self-review: MANTIS reviewing its own codebase (no planted defects)

Index: 229 files, 38,277 lines (Rust, TS/TSX, JS), 2,597 symbols, 6,724 edges, 2,792 resolved calls, in **6 s**.
Review of commit range `5a11650..6f576db` (27 files changed; the code compiles and all tests pass, so any High finding is a false positive):

| | Before fix | After fix (`d963d88`) |
|---|---|---|
| High findings | 4 (all false: method calls `db.get_review(..)` mis-resolved to free handler `get_review`; unchanged arity flagged) | **0** |
| Missing-test findings | 20 (one per function, ignored inline `#[cfg(test)]`) | 6 (grouped per file) |
| Total reported | 25 | 8 (all Low) |

The demo-repo review was re-run after the fix: still 5/5 seeded defects, regression still runtime-reproduced.

## Phase 9 — first real-provider runs (Gemini, free-tier key)

Key verified (`gemini-3.8-flash`, `gemini-3-flash-preview` answer; Pro models and `gemini-2.5-*` unavailable to this key). Three real runs of the demo review surfaced three platform defects, all fixed:

| Run | What happened | Fix |
|---|---|---|
| 1 | All 32 model calls failed with a transport error while `curl` worked: the Rust TLS client only trusted its bundled roots, not the proxy/corporate CA in the system store | reqwest `rustls-tls-native-roots` (`cb60c10`) |
| 1 | Review still reported "succeeded" with no sign the model never ran | `llm_failed` stat + "Analysis degraded" summary notice (`cb60c10`) |
| 2 | Provider overloaded (503/429): Security task hit its 300 s timeout and its static SQL-injection + token findings were discarded | Static candidates stashed before model steps and recovered on timeout/failure; dependents run on partial input (`c8f4a2f`, scenario test g) |
| 3 | 33/33 calls rejected (429): free-tier **daily** request quota (`GenerateRequestsPerDayPerProjectPerModel-FreeTier`) exhausted | Throttled to 2 concurrent / 8 rpm (`29692be`). Result still 5/5 seeded defects, regression runtime-reproduced, summary flagged *Analysis degraded: 33 of 33 model call(s) failed* |

A demo review issues ~33 model calls, so a free-tier Gemini key supports only a few reviews per day. Real-model review quality is **not yet measured** — needs a paid-tier Gemini key or the Anthropic key (new session on the `mantis` environment).
