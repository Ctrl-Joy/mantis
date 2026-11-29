# Planted-bug benchmark — holdout-mantis-claude-v1.1-2026-11-29

Tool `mantis` · 24 cases (digest `81067d88ec3cf4f758e723cf`) · started 2026-11-29T10:37:56.204625996+00:00 · providers: anthropic:claude-opus-5-5, anthropic:claude-sonnet-5-5, anthropic:claude-sonnet-5-5,anthropic:claude-opus-5-5 · MANTIS commit 9192c06

| Metric | All findings | Medium+ only |
|---|---|---|
| Recall (planted bugs found) | 100.0% (20/20) | 100.0% (20/20) |
| Precision (findings that detect a planted bug) | 74.2% (23/31) | 79.3% (23/29) |
| F1 | 0.852 | 0.885 |
| Near misses (right line, wrong reason) | 0 | 0 |
| Clean PRs with any finding | 25.0% (1/4) | 25.0% (1/4) |
| Findings per PR | 1.29 | 1.21 |
| Cases that errored | 0 | 0 |

Matching: a finding detects a bug when it is on the bug's file, its line range ±3 lines contains the bug's line, and its category is one of the bug's accepted categories (uncategorised findings match on location). Every other finding is a false positive. *Medium+ only* drops low/info findings, which MANTIS's default profile does not post inline. See `bench/README.md`.

## Recall by language

| Language | Recall |
|---|---|
| go | 100.0% (3/3) |
| java | 100.0% (2/2) |
| javascript | 100.0% (4/4) |
| python | 100.0% (5/5) |
| rust | 100.0% (2/2) |
| typescript | 100.0% (4/4) |

## Recall by category (primary ground-truth category)

| Category | Recall |
|---|---|
| api_contract | 100.0% (4/4) |
| auth_z | 100.0% (2/2) |
| concurrency | 100.0% (2/2) |
| error_handling | 100.0% (2/2) |
| injection | 100.0% (3/3) |
| insecure_config | 100.0% (1/1) |
| logic_error | 100.0% (3/3) |
| performance | 100.0% (2/2) |
| secret_exposure | 100.0% (1/1) |

## Per case (all findings)

| Case | Kind | Detected | Near miss | Findings | False positives |
|---|---|---|---|---|---|
| `ho-go-clean-backoff-jitter-001` | clean | — | — | 0 | 0 |
| `ho-go-goroutine-leak-001` | bug | yes | — | 1 | 0 |
| `ho-go-ignored-copy-error-001` | bug | yes | — | 2 | 1 |
| `ho-go-range-length-001` | bug | yes | — | 3 | 1 |
| `ho-java-boxed-compare-001` | bug | yes | — | 1 | 0 |
| `ho-java-clean-in-clause-001` | clean | — | — | 1 | 1 |
| `ho-java-deserialize-001` | bug | yes | — | 3 | 2 |
| `ho-js-date-utc-parse-001` | bug | yes | — | 1 | 0 |
| `ho-js-n-plus-one-001` | bug | yes | — | 1 | 0 |
| `ho-js-nosql-operator-001` | bug | yes | — | 1 | 0 |
| `ho-js-spread-reduce-001` | bug | yes | — | 1 | 0 |
| `ho-py-cache-key-tenant-001` | bug | yes | — | 1 | 0 |
| `ho-py-clean-slug-tests-001` | clean | — | — | 0 | 0 |
| `ho-py-open-redirect-001` | bug | yes | — | 2 | 0 |
| `ho-py-page-base-contract-001` | bug | yes | — | 2 | 1 |
| `ho-py-renamed-key-001` | bug | yes | — | 1 | 0 |
| `ho-py-yaml-load-001` | bug | yes | — | 1 | 0 |
| `ho-rs-debug-secret-log-001` | bug | yes | — | 1 | 0 |
| `ho-rs-slice-panic-001` | bug | yes | — | 1 | 0 |
| `ho-ts-check-then-act-001` | bug | yes | — | 2 | 1 |
| `ho-ts-clean-param-rename-001` | clean | — | — | 0 | 0 |
| `ho-ts-cursor-direction-001` | bug | yes | — | 1 | 0 |
| `ho-ts-flag-inverted-001` | bug | yes | — | 3 | 1 |
| `ho-ts-idor-wrong-scope-001` | bug | yes | — | 1 | 0 |
