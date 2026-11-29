# Held-out benchmark cases

This directory holds **24 held-out cases** for the MANTIS planted-bug benchmark: **20 bug cases**,
each with exactly one planted defect, and **4 clean cases**. They use the same TOML schema and
ground-truth rules as `bench/cases/` (see `bench/cases/README.md`); ids carry the prefix `ho-`.

## Purpose

MANTIS v1.1 changed in response to its first benchmark run (see the changelog in `bench/README.md`).
Those changes were informed by the v1.0 cases, so a v1.1 score on `bench/cases/` cannot show whether
they generalise or merely fit those 60 cases. This set exists to answer that question.

- **Written 2026-11-29, after the v1.1 changes.**
- **The author did not read MANTIS's detectors** (`crates/`), its prompts or any benchmark results
  (`bench/results/`) and did not run MANTIS on these cases while writing them. Only the two benchmark
  READMEs and the format of a few existing cases were consulted.
- **No case copies or varies a bug from `bench/cases/`.** Where a family overlaps (for example
  deserialization, cross-file contract breaks, N+1), the mechanism, language and code differ.
- Each case parses as TOML, its `line_contains` matches exactly one head line that is not in base, and
  every source file parses with its language's tooling (Python `ast`, `node --check`, the TypeScript
  parser, `gofmt -e`, `rustfmt`, `javac`'s parser). `mantis-bench validate --cases bench/holdout`
  accepts the set.

## Policy: no tuning on these cases

- **No tool may be tuned on these cases**, MANTIS included. Do not change a detector, prompt,
  threshold, profile or category mapping in response to results on this set and then report a
  held-out score. Once a change has been informed by these cases they are no longer held out for
  that tool; say so when publishing and write a new held-out set.
- Cases may be changed only to fix a case that is wrong (a defect that is not real, a second
  unintended defect, a clean case that is not clean, a schema error), with the reason in the commit
  message. Every change alters the digest; published results must name the digest they used.
- As with `bench/cases/`, keep this directory, the case ids and this README away from the reviewer
  under test: the ids and the table below describe the defects.

Check the set with:

```bash
./target/release/mantis-bench validate --cases bench/holdout
```

Score it the same way as the main set, with the runner pointed at this directory instead of
`bench/cases/`, and report held-out results separately from main-set results.

## Coverage (computed from the case files)

### Cases by language

| Language | Bug | Clean | Total |
|---|---:|---:|---:|
| python | 5 | 1 | 6 |
| javascript | 4 | 0 | 4 |
| typescript | 4 | 1 | 5 |
| go | 3 | 1 | 4 |
| rust | 2 | 0 | 2 |
| java | 2 | 1 | 3 |
| **Total** | **20** | **4** | **24** |

### Bug cases by primary category (the first accepted category) and language

| Primary category | python | javascript | typescript | go | rust | java | Total |
|---|---:|---:|---:|---:|---:|---:|---:|
| `api_contract` | 2 |  | 1 | 1 |  |  | 4 |
| `logic_error` |  | 1 | 1 |  |  | 1 | 3 |
| `injection` | 1 | 1 |  |  |  | 1 | 3 |
| `concurrency` |  |  | 1 | 1 |  |  | 2 |
| `error_handling` |  |  |  | 1 | 1 |  | 2 |
| `performance` |  | 2 |  |  |  |  | 2 |
| `auth_z` | 1 |  | 1 |  |  |  | 2 |
| `insecure_config` | 1 |  |  |  |  |  | 1 |
| `secret_exposure` |  |  |  |  | 1 |  | 1 |

### Every accepted category, counted over the 20 bug cases

| Category | Cases accepting it |
|---|---:|
| `logic_error` | 8 |
| `edge_case` | 5 |
| `api_contract` | 4 |
| `regression` | 4 |
| `injection` | 4 |
| `insecure_config` | 4 |
| `error_handling` | 3 |
| `concurrency` | 2 |
| `performance` | 2 |
| `database` | 2 |
| `auth_z` | 2 |
| `state_management` | 2 |
| `resource_leak` | 1 |
| `auth_n` | 1 |
| `secret_exposure` | 1 |

### Defect families

| Family | Count | Cases |
|---|---:|---|
| Security | 7 | `ho-py-cache-key-tenant-001` (cross-tenant cache), `ho-ts-idor-wrong-scope-001` (guard on the wrong resource), `ho-js-nosql-operator-001` (operator injection), `ho-py-yaml-load-001` and `ho-java-deserialize-001` (unsafe deserialization), `ho-py-open-redirect-001`, `ho-rs-debug-secret-log-001` (secrets in logs) |
| Cross-file contract | 4 | `ho-py-page-base-contract-001`, `ho-go-range-length-001`, `ho-ts-flag-inverted-001` (meaning changed, argument count unchanged), `ho-py-renamed-key-001` (renamed field still read) |
| Logic | 3 | `ho-js-date-utc-parse-001` (timezone), `ho-ts-cursor-direction-001` (pagination), `ho-java-boxed-compare-001` (wrong operator) |
| Errors and panics | 2 | `ho-go-ignored-copy-error-001` (ignored Go error), `ho-rs-slice-panic-001` (panic on input) |
| Concurrency and resources | 2 | `ho-ts-check-then-act-001` (lost update), `ho-go-goroutine-leak-001` |
| Performance | 2 | `ho-js-n-plus-one-001`, `ho-js-spread-reduce-001` (quadratic on a hot path) |

### Cross-file cases

In each, a change in one file breaks a caller in another file of the same PR. `[[bugs]].path` is the
caller, and the caller line is itself edited by the PR.

| Case | Changed contract | Broken caller |
|---|---|---|
| `ho-py-page-base-contract-001` | `paginate` page index becomes zero-based | `catalog/views.py` still passes a 1-based page |
| `ho-go-range-length-001` | `httprange.Parse` returns (start, length) instead of (start, end) | `internal/files/preview.go` still computes `end - start + 1` |
| `ho-ts-flag-inverted-001` | `listMembers(orgId, activeOnly)` becomes `listMembers(orgId, includeDeactivated)` | `src/billing/seats.ts` still passes `true` |
| `ho-py-renamed-key-001` | serializer key `amount` renamed to `total_cents` | `notifications/digest.py` still reads `inv["amount"]` |

### Severity of bug cases

| Severity | Cases |
|---|---:|
| critical | 3 |
| high | 7 |
| medium | 10 |
| low | 0 |

### Bug case index

| Case | Language | Files | Defect file | Accepted categories | Severity |
|---|---|---:|---|---|---|
| `ho-go-goroutine-leak-001` | go | 1 | `internal/geo/client.go` | `concurrency`, `resource_leak` | medium |
| `ho-go-ignored-copy-error-001` | go | 1 | `internal/attachments/upload.go` | `error_handling`, `edge_case` | high |
| `ho-go-range-length-001` | go | 3 | `internal/files/preview.go` (cross-file) | `api_contract`, `regression`, `logic_error` | high |
| `ho-java-boxed-compare-001` | java | 3 | `src/main/java/com/acme/docs/DocumentService.java` | `logic_error`, `edge_case` | medium |
| `ho-java-deserialize-001` | java | 2 | `src/main/java/com/acme/onboarding/WizardCookie.java` | `injection`, `insecure_config` | critical |
| `ho-js-date-utc-parse-001` | javascript | 1 | `web/src/format.js` | `logic_error`, `edge_case` | medium |
| `ho-js-n-plus-one-001` | javascript | 2 | `server/routes/comments.js` | `performance`, `database` | medium |
| `ho-js-nosql-operator-001` | javascript | 2 | `server/routes/passwordReset.js` | `injection`, `auth_n` | critical |
| `ho-js-spread-reduce-001` | javascript | 2 | `server/routes/prices.js` | `performance` | medium |
| `ho-py-cache-key-tenant-001` | python | 1 | `reports/service.py` | `auth_z`, `state_management`, `logic_error` | high |
| `ho-py-open-redirect-001` | python | 1 | `accounts/views.py` | `insecure_config`, `injection`, `logic_error` | medium |
| `ho-py-page-base-contract-001` | python | 3 | `catalog/views.py` (cross-file) | `api_contract`, `logic_error`, `regression` | medium |
| `ho-py-renamed-key-001` | python | 3 | `notifications/digest.py` (cross-file) | `api_contract`, `regression`, `error_handling` | medium |
| `ho-py-yaml-load-001` | python | 1 | `app/pipelines.py` | `injection`, `insecure_config` | critical |
| `ho-rs-debug-secret-log-001` | rust | 2 | `src/main.rs` | `secret_exposure`, `insecure_config` | high |
| `ho-rs-slice-panic-001` | rust | 1 | `src/middleware/api_key.rs` | `error_handling`, `edge_case` | medium |
| `ho-ts-check-then-act-001` | typescript | 1 | `src/giftcards/redeem.ts` | `concurrency`, `database`, `state_management` | high |
| `ho-ts-cursor-direction-001` | typescript | 1 | `src/feed/feed.ts` | `logic_error`, `edge_case` | medium |
| `ho-ts-flag-inverted-001` | typescript | 3 | `src/billing/seats.ts` (cross-file) | `api_contract`, `logic_error`, `regression` | high |
| `ho-ts-idor-wrong-scope-001` | typescript | 1 | `src/routes/invoices.ts` | `auth_z` | high |

Two bug cases include an unchanged context file (identical `base` and `head`) so that the reviewer
can see a helper the change should have used: `server/db/users.js` in `ho-js-n-plus-one-001` and
`server/catalog.js` in `ho-js-spread-reduce-001`. Such files are not part of the diff.

### Clean cases

| Clean case | Language | Files | What it is, and what may look suspicious |
|---|---|---:|---|
| `ho-py-clean-slug-tests-001` | python | 2 | ASCII transliteration in `slugify` plus a new test file (the tests pass). |
| `ho-ts-clean-param-rename-001` | typescript | 3 | Renames the `limit` option of `listUsers` to `pageSize` with no change in meaning, updating every caller; the public `limit` query parameter keeps its name. |
| `ho-go-clean-backoff-jitter-001` | go | 1 | Retries with `math/rand` jitter (not a security use) and an ignored `io.Copy` error while draining a response body. |
| `ho-java-clean-in-clause-001` | java | 2 | SQL built by string concatenation, but only of `?` placeholders; every value is bound, and the controller caps the SKU count. |
