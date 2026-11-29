# Planted-bug benchmark — holdout-mantis-mock-v1.1-2026-11-29

> **Deterministic mock provider — not real model analysis.** Every model role ran on MANTIS's mock provider, so these numbers measure the static analyzers only.

Tool `mantis` · 24 cases (digest `81067d88ec3cf4f758e723cf`) · started 2026-11-29T10:25:13.347571399+00:00 · providers: mock:deterministic · MANTIS commit 7a2a7cc

| Metric | All findings | Medium+ only |
|---|---|---|
| Recall (planted bugs found) | 10.0% (2/20) | 10.0% (2/20) |
| Precision (findings that detect a planted bug) | 33.3% (2/6) | 50.0% (2/4) |
| F1 | 0.154 | 0.167 |
| Near misses (right line, wrong reason) | 0 | 0 |
| Clean PRs with any finding | 50.0% (2/4) | 25.0% (1/4) |
| Findings per PR | 0.25 | 0.17 |
| Cases that errored | 0 | 0 |

Matching: a finding detects a bug when it is on the bug's file, its line range ±3 lines contains the bug's line, and its category is one of the bug's accepted categories (uncategorised findings match on location). Every other finding is a false positive. *Medium+ only* drops low/info findings, which MANTIS's default profile does not post inline. See `bench/README.md`.

## Recall by language

| Language | Recall |
|---|---|
| go | 33.3% (1/3) |
| java | 0.0% (0/2) |
| javascript | 25.0% (1/4) |
| python | 0.0% (0/5) |
| rust | 0.0% (0/2) |
| typescript | 0.0% (0/4) |

## Recall by category (primary ground-truth category)

| Category | Recall |
|---|---|
| api_contract | 0.0% (0/4) |
| auth_z | 0.0% (0/2) |
| concurrency | 0.0% (0/2) |
| error_handling | 50.0% (1/2) |
| injection | 0.0% (0/3) |
| insecure_config | 0.0% (0/1) |
| logic_error | 0.0% (0/3) |
| performance | 50.0% (1/2) |
| secret_exposure | 0.0% (0/1) |

## Per case (all findings)

| Case | Kind | Detected | Near miss | Findings | False positives |
|---|---|---|---|---|---|
| `ho-go-clean-backoff-jitter-001` | clean | — | — | 1 | 1 |
| `ho-go-goroutine-leak-001` | bug | no | — | 0 | 0 |
| `ho-go-ignored-copy-error-001` | bug | yes | — | 2 | 1 |
| `ho-go-range-length-001` | bug | no | — | 0 | 0 |
| `ho-java-boxed-compare-001` | bug | no | — | 0 | 0 |
| `ho-java-clean-in-clause-001` | clean | — | — | 0 | 0 |
| `ho-java-deserialize-001` | bug | no | — | 0 | 0 |
| `ho-js-date-utc-parse-001` | bug | no | — | 0 | 0 |
| `ho-js-n-plus-one-001` | bug | yes | — | 1 | 0 |
| `ho-js-nosql-operator-001` | bug | no | — | 0 | 0 |
| `ho-js-spread-reduce-001` | bug | no | — | 0 | 0 |
| `ho-py-cache-key-tenant-001` | bug | no | — | 0 | 0 |
| `ho-py-clean-slug-tests-001` | clean | — | — | 0 | 0 |
| `ho-py-open-redirect-001` | bug | no | — | 0 | 0 |
| `ho-py-page-base-contract-001` | bug | no | — | 0 | 0 |
| `ho-py-renamed-key-001` | bug | no | — | 0 | 0 |
| `ho-py-yaml-load-001` | bug | no | — | 0 | 0 |
| `ho-rs-debug-secret-log-001` | bug | no | — | 0 | 0 |
| `ho-rs-slice-panic-001` | bug | no | — | 0 | 0 |
| `ho-ts-check-then-act-001` | bug | no | — | 0 | 0 |
| `ho-ts-clean-param-rename-001` | clean | — | — | 1 | 1 |
| `ho-ts-cursor-direction-001` | bug | no | — | 0 | 0 |
| `ho-ts-flag-inverted-001` | bug | no | — | 1 | 1 |
| `ho-ts-idor-wrong-scope-001` | bug | no | — | 0 | 0 |
