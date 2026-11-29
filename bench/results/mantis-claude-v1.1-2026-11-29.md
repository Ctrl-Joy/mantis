# Planted-bug benchmark — mantis-claude-v1.1-2026-11-29

Tool `mantis` · 60 cases (digest `79273f1b362190a0bb9e160d`) · started 2026-11-29T11:19:27.420129625+00:00 · providers: anthropic:claude-opus-5-5, anthropic:claude-sonnet-5-5, anthropic:claude-sonnet-5-5,anthropic:claude-opus-5-5 · MANTIS commit bcb55b7

| Metric | All findings | Medium+ only |
|---|---|---|
| Recall (planted bugs found) | 100.0% (50/50) | 100.0% (50/50) |
| Precision (findings that detect a planted bug) | 63.1% (53/84) | 73.6% (53/72) |
| F1 | 0.774 | 0.848 |
| Near misses (right line, wrong reason) | 0 | 0 |
| Clean PRs with any finding | 30.0% (3/10) | 20.0% (2/10) |
| Findings per PR | 1.40 | 1.20 |
| Cases that errored | 0 | 0 |

Matching: a finding detects a bug when it is on the bug's file, its line range ±3 lines contains the bug's line, and its category is one of the bug's accepted categories (uncategorised findings match on location). Every other finding is a false positive. *Medium+ only* drops low/info findings, which MANTIS's default profile does not post inline. See `bench/README.md`.

## Recall by language

| Language | Recall |
|---|---|
| go | 100.0% (7/7) |
| java | 100.0% (5/5) |
| javascript | 100.0% (11/11) |
| python | 100.0% (13/13) |
| rust | 100.0% (6/6) |
| typescript | 100.0% (8/8) |

## Recall by category (primary ground-truth category)

| Category | Recall |
|---|---|
| api_contract | 100.0% (4/4) |
| auth_n | 100.0% (4/4) |
| auth_z | 100.0% (1/1) |
| concurrency | 100.0% (4/4) |
| edge_case | 100.0% (2/2) |
| error_handling | 100.0% (4/4) |
| injection | 100.0% (8/8) |
| insecure_config | 100.0% (2/2) |
| logic_error | 100.0% (11/11) |
| null_reference | 100.0% (3/3) |
| performance | 100.0% (4/4) |
| resource_leak | 100.0% (2/2) |
| secret_exposure | 100.0% (1/1) |

## Per case (all findings)

| Case | Kind | Detected | Near miss | Findings | False positives |
|---|---|---|---|---|---|
| `go-body-leak-001` | bug | yes | — | 1 | 0 |
| `go-clean-http-fetch-001` | clean | — | — | 0 | 0 |
| `go-clean-worker-pool-001` | clean | — | — | 1 | 1 |
| `go-cmdi-001` | bug | yes | — | 1 | 0 |
| `go-inverted-condition-001` | bug | yes | — | 2 | 1 |
| `go-lock-early-return-001` | bug | yes | — | 1 | 0 |
| `go-map-race-001` | bug | yes | — | 2 | 1 |
| `go-tls-verify-001` | bug | yes | — | 1 | 0 |
| `go-unchecked-error-001` | bug | yes | — | 2 | 1 |
| `java-clean-jdbc-dao-001` | clean | — | — | 0 | 0 |
| `java-int-division-001` | bug | yes | — | 1 | 0 |
| `java-jdbc-leak-001` | bug | yes | — | 1 | 0 |
| `java-optional-get-001` | bug | yes | — | 1 | 0 |
| `java-swapped-args-001` | bug | yes | — | 2 | 1 |
| `java-unsynchronized-map-001` | bug | yes | — | 3 | 2 |
| `js-clean-comment-render-001` | clean | — | — | 0 | 0 |
| `js-clean-invites-001` | clean | — | — | 0 | 0 |
| `js-cors-001` | bug | yes | — | 1 | 0 |
| `js-float-money-001` | bug | yes | — | 1 | 0 |
| `js-json-rename-001` | bug | yes | — | 2 | 1 |
| `js-jwt-001` | bug | yes | — | 2 | 1 |
| `js-missing-await-001` | bug | yes | — | 1 | 0 |
| `js-off-by-one-001` | bug | yes | — | 1 | 0 |
| `js-precedence-001` | bug | yes | — | 1 | 0 |
| `js-regex-anchor-001` | bug | yes | — | 2 | 1 |
| `js-ssrf-001` | bug | yes | — | 5 | 4 |
| `js-unhandled-rejection-001` | bug | yes | — | 1 | 0 |
| `js-xss-001` | bug | yes | — | 2 | 1 |
| `py-api-contract-001` | bug | yes | — | 2 | 0 |
| `py-blocking-async-001` | bug | yes | — | 3 | 1 |
| `py-clean-ffprobe-001` | clean | — | — | 0 | 0 |
| `py-clean-sortable-orders-001` | clean | — | — | 0 | 0 |
| `py-cmdi-001` | bug | yes | — | 2 | 1 |
| `py-date-month-001` | bug | yes | — | 1 | 0 |
| `py-money-split-001` | bug | yes | — | 2 | 1 |
| `py-n-plus-one-001` | bug | yes | — | 3 | 2 |
| `py-none-deref-001` | bug | yes | — | 2 | 1 |
| `py-path-traversal-001` | bug | yes | — | 1 | 0 |
| `py-pickle-001` | bug | yes | — | 4 | 3 |
| `py-random-token-001` | bug | yes | — | 2 | 1 |
| `py-sqli-001` | bug | yes | — | 1 | 0 |
| `py-swallowed-exception-001` | bug | yes | — | 1 | 0 |
| `py-weak-hash-001` | bug | yes | — | 1 | 0 |
| `rs-clean-duration-parse-001` | clean | — | — | 1 | 1 |
| `rs-float-cents-001` | bug | yes | — | 1 | 0 |
| `rs-mutex-await-001` | bug | yes | — | 1 | 0 |
| `rs-path-traversal-001` | bug | yes | — | 3 | 2 |
| `rs-quadratic-dedupe-001` | bug | yes | — | 1 | 0 |
| `rs-unwrap-input-001` | bug | yes | — | 1 | 0 |
| `rs-usize-underflow-001` | bug | yes | — | 1 | 0 |
| `ts-and-or-001` | bug | yes | — | 1 | 0 |
| `ts-authz-001` | bug | yes | — | 1 | 0 |
| `ts-clean-money-format-001` | clean | — | — | 1 | 1 |
| `ts-clean-project-patch-001` | clean | — | — | 0 | 0 |
| `ts-early-return-001` | bug | yes | — | 1 | 0 |
| `ts-hardcoded-secret-001` | bug | yes | — | 1 | 0 |
| `ts-null-find-001` | bug | yes | — | 1 | 0 |
| `ts-return-units-001` | bug | yes | — | 3 | 2 |
| `ts-unbounded-cache-001` | bug | yes | — | 2 | 0 |
| `ts-wrong-variable-001` | bug | yes | — | 1 | 0 |
