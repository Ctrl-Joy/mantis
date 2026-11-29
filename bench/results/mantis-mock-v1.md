# Planted-bug benchmark — mantis-mock-v1.1-2026-11-29

> **Deterministic mock provider — not real model analysis.** Every model role ran on MANTIS's mock provider, so these numbers measure the static analyzers only.

Tool `mantis` · 60 cases (digest `79273f1b362190a0bb9e160d`) · started 2026-11-29T10:07:06.576834771+00:00 · providers: mock:deterministic · MANTIS commit 6d33c43

| Metric | All findings | Medium+ only |
|---|---|---|
| Recall (planted bugs found) | 16.0% (8/50) | 14.0% (7/50) |
| Precision (findings that detect a planted bug) | 57.1% (8/14) | 100.0% (7/7) |
| F1 | 0.250 | 0.246 |
| Near misses (right line, wrong reason) | 1 | 0 |
| Clean PRs with any finding | 20.0% (2/10) | 0.0% (0/10) |
| Findings per PR | 0.23 | 0.12 |
| Cases that errored | 0 | 0 |

Matching: a finding detects a bug when it is on the bug's file, its line range ±3 lines contains the bug's line, and its category is one of the bug's accepted categories (uncategorised findings match on location). Every other finding is a false positive. *Medium+ only* drops low/info findings, which MANTIS's default profile does not post inline. See `bench/README.md`.

## Recall by language

| Language | Recall |
|---|---|
| go | 14.3% (1/7) |
| java | 0.0% (0/5) |
| javascript | 0.0% (0/11) |
| python | 38.5% (5/13) |
| rust | 33.3% (2/6) |
| typescript | 0.0% (0/8) |

## Recall by category (primary ground-truth category)

| Category | Recall |
|---|---|
| api_contract | 25.0% (1/4) |
| auth_n | 25.0% (1/4) |
| auth_z | 0.0% (0/1) |
| concurrency | 25.0% (1/4) |
| edge_case | 0.0% (0/2) |
| error_handling | 25.0% (1/4) |
| injection | 12.5% (1/8) |
| insecure_config | 50.0% (1/2) |
| logic_error | 0.0% (0/11) |
| null_reference | 0.0% (0/3) |
| performance | 50.0% (2/4) |
| resource_leak | 0.0% (0/2) |
| secret_exposure | 0.0% (0/1) |

## Per case (all findings)

| Case | Kind | Detected | Near miss | Findings | False positives |
|---|---|---|---|---|---|
| `go-body-leak-001` | bug | no | — | 0 | 0 |
| `go-clean-http-fetch-001` | clean | — | — | 0 | 0 |
| `go-clean-worker-pool-001` | clean | — | — | 1 | 1 |
| `go-cmdi-001` | bug | no | — | 0 | 0 |
| `go-inverted-condition-001` | bug | no | — | 0 | 0 |
| `go-lock-early-return-001` | bug | no | — | 0 | 0 |
| `go-map-race-001` | bug | no | — | 0 | 0 |
| `go-tls-verify-001` | bug | yes | — | 1 | 0 |
| `go-unchecked-error-001` | bug | no | — | 0 | 0 |
| `java-clean-jdbc-dao-001` | clean | — | — | 0 | 0 |
| `java-int-division-001` | bug | no | — | 0 | 0 |
| `java-jdbc-leak-001` | bug | no | — | 0 | 0 |
| `java-optional-get-001` | bug | no | — | 0 | 0 |
| `java-swapped-args-001` | bug | no | — | 0 | 0 |
| `java-unsynchronized-map-001` | bug | no | — | 0 | 0 |
| `js-clean-comment-render-001` | clean | — | — | 0 | 0 |
| `js-clean-invites-001` | clean | — | — | 0 | 0 |
| `js-cors-001` | bug | no | — | 0 | 0 |
| `js-float-money-001` | bug | no | — | 0 | 0 |
| `js-json-rename-001` | bug | no | — | 0 | 0 |
| `js-jwt-001` | bug | no | — | 0 | 0 |
| `js-missing-await-001` | bug | no | — | 0 | 0 |
| `js-off-by-one-001` | bug | no | — | 0 | 0 |
| `js-precedence-001` | bug | no | — | 0 | 0 |
| `js-regex-anchor-001` | bug | no | — | 0 | 0 |
| `js-ssrf-001` | bug | no | — | 0 | 0 |
| `js-unhandled-rejection-001` | bug | no | yes | 1 | 1 |
| `js-xss-001` | bug | no | — | 0 | 0 |
| `py-api-contract-001` | bug | yes | — | 2 | 1 |
| `py-blocking-async-001` | bug | yes | — | 1 | 0 |
| `py-clean-ffprobe-001` | clean | — | — | 0 | 0 |
| `py-clean-sortable-orders-001` | clean | — | — | 1 | 1 |
| `py-cmdi-001` | bug | no | — | 0 | 0 |
| `py-date-month-001` | bug | no | — | 0 | 0 |
| `py-money-split-001` | bug | no | — | 0 | 0 |
| `py-n-plus-one-001` | bug | yes | — | 1 | 0 |
| `py-none-deref-001` | bug | no | — | 1 | 1 |
| `py-path-traversal-001` | bug | yes | — | 1 | 0 |
| `py-pickle-001` | bug | no | — | 0 | 0 |
| `py-random-token-001` | bug | no | — | 0 | 0 |
| `py-sqli-001` | bug | no | — | 0 | 0 |
| `py-swallowed-exception-001` | bug | no | — | 0 | 0 |
| `py-weak-hash-001` | bug | yes | — | 1 | 0 |
| `rs-clean-duration-parse-001` | clean | — | — | 0 | 0 |
| `rs-float-cents-001` | bug | no | — | 0 | 0 |
| `rs-mutex-await-001` | bug | yes | — | 1 | 0 |
| `rs-path-traversal-001` | bug | no | — | 0 | 0 |
| `rs-quadratic-dedupe-001` | bug | no | — | 0 | 0 |
| `rs-unwrap-input-001` | bug | yes | — | 1 | 0 |
| `rs-usize-underflow-001` | bug | no | — | 0 | 0 |
| `ts-and-or-001` | bug | no | — | 0 | 0 |
| `ts-authz-001` | bug | no | — | 0 | 0 |
| `ts-clean-money-format-001` | clean | — | — | 0 | 0 |
| `ts-clean-project-patch-001` | clean | — | — | 0 | 0 |
| `ts-early-return-001` | bug | no | — | 0 | 0 |
| `ts-hardcoded-secret-001` | bug | no | — | 0 | 0 |
| `ts-null-find-001` | bug | no | — | 0 | 0 |
| `ts-return-units-001` | bug | no | — | 1 | 1 |
| `ts-unbounded-cache-001` | bug | no | — | 0 | 0 |
| `ts-wrong-variable-001` | bug | no | — | 0 | 0 |
