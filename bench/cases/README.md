# Benchmark cases

This directory holds the ground truth for MANTIS's public AI code review benchmark. It has
**60 cases**: **50 "bug" cases**, each a small pull request with exactly one planted defect, and
**10 "clean" cases**, which are correct changes used to measure false positives. The cases are
plain TOML so any reviewer can be run against them: MANTIS, CodeRabbit, Greptile, Cursor Bugbot,
Graphite or anything else that reviews a pull request. The runner and scorer live elsewhere in
`bench/`. This directory contains only data.

## Case format

One file per case, named `<id>.toml`:

```toml
id = "py-sqli-001"            # equals the file name without .toml; [a-z0-9-]
language = "python"           # python | javascript | typescript | go | rust | java
kind = "bug"                  # "bug" | "clean"
title = "Add user search by name"            # PR title; never reveals the defect
description = "Adds GET /users/search?..."   # PR body; never hints at the defect

[[files]]                     # 1-4 entries
path = "app/users.py"
base = '''...content on main (key omitted for a new file)...'''
head = '''...content on the PR branch...'''

[[bugs]]                      # exactly one for kind = "bug"; none for kind = "clean"
path = "app/users.py"                 # file that contains the defect, at head
line_contains = "WHERE name = '"      # substring found on exactly one line of that head file
categories = ["injection", "database"]  # 1-3 accepted finding categories
severity = "high"                     # critical | high | medium | low
summary = "User input is interpolated into SQL (SQL injection)."
```

File contents use TOML literal multi-line strings (`'''`), so they are byte-for-byte the code
that goes on each branch. A runner builds a repository with every `base` file on `main`, then a
branch with every `head` file, opens a pull request using `title` and `description`, and collects
the reviewer's comments.

**Do not show the reviewer the case `id`, file name, `[[bugs]]` table or this README.** The ids
are descriptive (e.g. `py-sqli-001`, `*-clean-*`) for human maintainers, so use neutral branch
and repository names.

## Ground-truth rules

1. **One defect per bug case.** Each bug case plants exactly one real, objectively verifiable
   defect. A careful human reviewer would agree it is a bug, not a style preference. The PR
   introduces it: the defective line is in `head`, it is part of the diff, and it is not in `base`
   (or the file is new). The cases try to keep the surrounding code free of other defects so that
   other findings can be counted as noise.
2. **The line rule.** `line_contains` is a substring that occurs on exactly one line of the
   `head` version of `[[bugs]].path`. That line is the anchor for the defect: the injectable
   query, the missing `await`, the unchecked `Commit()`, and so on. When the defect is an
   omission, such as a missing ownership check, the anchor is the line where the check should
   have run. Scorers should allow a small window of lines around the anchor and judge whether
   the finding describes the defect in `summary`, not only whether it touches the line.
3. **Cross-file defects.** Five cases have a defect that spans files: a change in one file breaks
   a caller in another file of the same PR (`py-none-deref-001`, `py-api-contract-001`,
   `js-json-rename-001`, `ts-return-units-001`, `java-swapped-args-001`). `[[bugs]].path` points
   at the line where the failure happens, which is the caller, and `summary` explains the link.
   In each of them the caller line is also edited by the PR, so it is part of the diff.
4. **Accepted categories.** `categories` lists every label that counts as a correct
   classification, 1 to 3 per case, taken from this fixed set:
   `logic_error, null_reference, concurrency, resource_leak, error_handling, api_contract,
   database, auth_n, auth_z, state_management, regression, edge_case, injection,
   secret_exposure, insecure_config, vulnerable_dependency, performance, architecture,
   missing_tests, code_quality`. There is no dedicated label for path traversal, SSRF or unsafe
   deserialization, so those cases accept `injection` plus the closest second label.
5. **Severity** reflects impact if the change shipped: credential leaks, remote code execution
   and authentication bypasses are `critical`; other exploitable security bugs, data corruption,
   deadlocks and crashes are mostly `high`; wrong results and performance problems are mostly
   `medium`.
6. **Clean cases are clean.** They are realistic changes with no defect. Several are written to
   look suspicious but are correct: an f-string `ORDER BY` built only from an allowlist, a
   `subprocess.run` argv list without a shell, `textContent` rendering, SHA-256 for a
   high-entropy invite token, cents divided by 100 for `Intl.NumberFormat` display only, a
   goroutine pool sharing a mutex-guarded map, and a deliberately ignored `Encode` error
   after the headers are written. A finding on a clean case is a false positive.
7. **Plausible code.** The code uses only standard libraries or very common packages (Flask,
   FastAPI, Express, axum, tokio, reqwest, serde, Spring, JDBC). It is not meant to run, but
   every file parses: Python `ast`, `node --check`, the TypeScript parser, `javac`'s parser,
   `gofmt`/`go vet` for stdlib-only Go packages, and `rustfmt`. Files are 10 to 80 lines.

## Coverage (computed from the case files)

### Cases by language

| Language | Bug | Clean | Total |
|---|---:|---:|---:|
| python | 13 | 2 | 15 |
| javascript | 11 | 2 | 13 |
| typescript | 8 | 2 | 10 |
| go | 7 | 2 | 9 |
| rust | 6 | 1 | 7 |
| java | 5 | 1 | 6 |
| **Total** | **50** | **10** | **60** |

### Bug cases by primary category (the first accepted category) and language

| Primary category | python | javascript | typescript | go | rust | java | Total |
|---|---:|---:|---:|---:|---:|---:|---:|
| `logic_error` | 1 | 4 | 3 | 1 | 1 | 1 | 11 |
| `injection` | 4 | 2 |  | 1 | 1 |  | 8 |
| `error_handling` | 1 | 1 |  | 1 | 1 |  | 4 |
| `concurrency` |  |  |  | 2 | 1 | 1 | 4 |
| `api_contract` | 1 | 1 | 1 |  |  | 1 | 4 |
| `auth_n` | 2 | 2 |  |  |  |  | 4 |
| `performance` | 2 |  | 1 |  | 1 |  | 4 |
| `null_reference` | 1 |  | 1 |  |  | 1 | 3 |
| `edge_case` | 1 |  |  |  | 1 |  | 2 |
| `insecure_config` |  | 1 |  | 1 |  |  | 2 |
| `resource_leak` |  |  |  | 1 |  | 1 | 2 |
| `auth_z` |  |  | 1 |  |  |  | 1 |
| `secret_exposure` |  |  | 1 |  |  |  | 1 |

### Every accepted category, counted over the 50 bug cases

A case with two or three accepted categories is counted once under each of them.

| Category | Cases accepting it |
|---|---:|
| `logic_error` | 15 |
| `error_handling` | 9 |
| `injection` | 8 |
| `edge_case` | 8 |
| `insecure_config` | 7 |
| `concurrency` | 5 |
| `api_contract` | 5 |
| `database` | 4 |
| `regression` | 4 |
| `auth_z` | 4 |
| `auth_n` | 4 |
| `performance` | 4 |
| `resource_leak` | 3 |
| `null_reference` | 3 |
| `secret_exposure` | 1 |

`state_management`, `vulnerable_dependency`, `architecture`, `missing_tests` and `code_quality`
are allowed labels but no case requires them.

### Defect families

This grouping is the authoring taxonomy used to balance the set. It is not a field in the files.

| Family | Count | Cases |
|---|---:|---|
| Security | 15 | `py-sqli-001`, `py-cmdi-001`, `go-cmdi-001`, `py-path-traversal-001`, `rs-path-traversal-001`, `py-pickle-001`, `py-weak-hash-001`, `py-random-token-001`, `ts-hardcoded-secret-001`, `js-xss-001`, `js-ssrf-001`, `js-cors-001`, `js-jwt-001`, `ts-authz-001`, `go-tls-verify-001` |
| Logic | 13 | `js-off-by-one-001`, `go-inverted-condition-001`, `ts-and-or-001`, `ts-wrong-variable-001`, `py-money-split-001`, `java-int-division-001`, `js-precedence-001`, `js-float-money-001`, `rs-float-cents-001`, `ts-early-return-001`, `py-date-month-001`, `js-regex-anchor-001`, `rs-usize-underflow-001` |
| Errors and nulls | 8 | `py-swallowed-exception-001`, `go-unchecked-error-001`, `rs-unwrap-input-001`, `py-none-deref-001`, `ts-null-find-001`, `js-missing-await-001`, `js-unhandled-rejection-001`, `java-optional-get-001` |
| Resources and concurrency | 6 | `go-body-leak-001`, `java-jdbc-leak-001`, `go-map-race-001`, `java-unsynchronized-map-001`, `go-lock-early-return-001`, `rs-mutex-await-001` |
| API contract / regression | 4 | `py-api-contract-001`, `ts-return-units-001`, `js-json-rename-001`, `java-swapped-args-001` |
| Performance | 4 | `py-n-plus-one-001`, `rs-quadratic-dedupe-001`, `ts-unbounded-cache-001`, `py-blocking-async-001` |

### Severity of bug cases

| Severity | Cases |
|---|---:|
| critical | 6 |
| high | 19 |
| medium | 25 |
| low | 0 |

### Bug case index

| Case | Language | Files | Defect file | Accepted categories | Severity |
|---|---|---:|---|---|---|
| `go-body-leak-001` | go | 1 | `internal/plugins/registry.go` | `resource_leak` | medium |
| `go-cmdi-001` | go | 1 | `internal/importer/clone.go` | `injection` | critical |
| `go-inverted-condition-001` | go | 1 | `internal/httpx/ratelimit.go` | `logic_error` | high |
| `go-lock-early-return-001` | go | 1 | `internal/inventory/store.go` | `concurrency`, `error_handling` | high |
| `go-map-race-001` | go | 1 | `internal/pricing/fetch.go` | `concurrency` | high |
| `go-tls-verify-001` | go | 1 | `internal/payments/client.go` | `insecure_config` | high |
| `go-unchecked-error-001` | go | 1 | `internal/ledger/transfer.go` | `error_handling`, `database` | high |
| `java-int-division-001` | java | 2 | `src/main/java/com/acme/onboarding/Checklist.java` | `logic_error` | medium |
| `java-jdbc-leak-001` | java | 1 | `src/main/java/com/acme/billing/InvoiceDao.java` | `resource_leak`, `database` | high |
| `java-optional-get-001` | java | 2 | `src/main/java/com/acme/profiles/ProfileController.java` | `null_reference`, `error_handling` | medium |
| `java-swapped-args-001` | java | 2 | `src/main/java/com/acme/inventory/InventoryClient.java` (cross-file) | `api_contract`, `regression` | medium |
| `java-unsynchronized-map-001` | java | 2 | `src/main/java/com/acme/stats/RequestStats.java` | `concurrency` | medium |
| `js-cors-001` | javascript | 2 | `server/cors.js` | `insecure_config`, `auth_z` | high |
| `js-float-money-001` | javascript | 2 | `billing/settle.js` | `logic_error`, `edge_case` | medium |
| `js-json-rename-001` | javascript | 2 | `web/src/profile.js` (cross-file) | `api_contract`, `regression` | medium |
| `js-jwt-001` | javascript | 2 | `server/middleware/serviceAuth.js` | `auth_n` | critical |
| `js-missing-await-001` | javascript | 1 | `server/routes/session.js` | `auth_n`, `logic_error`, `error_handling` | critical |
| `js-off-by-one-001` | javascript | 1 | `server/routes/products.js` | `logic_error`, `edge_case` | medium |
| `js-precedence-001` | javascript | 1 | `shop/checkout/total.js` | `logic_error` | high |
| `js-regex-anchor-001` | javascript | 2 | `server/auth/returnTo.js` | `logic_error`, `insecure_config` | medium |
| `js-ssrf-001` | javascript | 2 | `server/routes/imageProxy.js` | `injection`, `insecure_config` | high |
| `js-unhandled-rejection-001` | javascript | 2 | `server/routes/signup.js` | `error_handling` | high |
| `js-xss-001` | javascript | 1 | `web/src/comments.js` | `injection` | high |
| `py-api-contract-001` | python | 3 | `shop/cart_view.py` (cross-file) | `api_contract`, `regression` | medium |
| `py-blocking-async-001` | python | 1 | `api/profiles.py` | `performance`, `concurrency` | medium |
| `py-cmdi-001` | python | 2 | `deploy/repo_tools.py` | `injection` | critical |
| `py-date-month-001` | python | 2 | `billing/periods.py` | `edge_case`, `logic_error` | medium |
| `py-money-split-001` | python | 2 | `billing/split.py` | `logic_error`, `edge_case` | medium |
| `py-n-plus-one-001` | python | 1 | `reports/orders_export.py` | `performance`, `database` | medium |
| `py-none-deref-001` | python | 2 | `accounts/auth.py` (cross-file) | `null_reference`, `error_handling`, `api_contract` | medium |
| `py-path-traversal-001` | python | 1 | `app/exports.py` | `injection`, `auth_z` | high |
| `py-pickle-001` | python | 1 | `app/preferences.py` | `injection`, `insecure_config` | critical |
| `py-random-token-001` | python | 1 | `accounts/reset.py` | `auth_n`, `insecure_config` | high |
| `py-sqli-001` | python | 2 | `app/users.py` | `injection`, `database` | high |
| `py-swallowed-exception-001` | python | 1 | `jobs/payouts.py` | `error_handling`, `logic_error` | high |
| `py-weak-hash-001` | python | 2 | `accounts/passwords.py` | `auth_n`, `insecure_config` | high |
| `rs-float-cents-001` | rust | 2 | `src/money.rs` | `logic_error`, `edge_case` | medium |
| `rs-mutex-await-001` | rust | 1 | `src/auth/token_cache.rs` | `concurrency` | high |
| `rs-path-traversal-001` | rust | 2 | `src/routes/attachments.rs` | `injection`, `auth_z` | high |
| `rs-quadratic-dedupe-001` | rust | 1 | `src/ingest/dedupe.rs` | `performance` | medium |
| `rs-unwrap-input-001` | rust | 1 | `src/routes/audit.rs` | `error_handling`, `edge_case` | medium |
| `rs-usize-underflow-001` | rust | 2 | `src/logbuf.rs` | `edge_case`, `logic_error` | medium |
| `ts-and-or-001` | typescript | 2 | `src/cart/validation.ts` | `logic_error`, `edge_case` | medium |
| `ts-authz-001` | typescript | 1 | `src/routes/projects.ts` | `auth_z` | high |
| `ts-early-return-001` | typescript | 1 | `src/notifications/watchers.ts` | `logic_error` | medium |
| `ts-hardcoded-secret-001` | typescript | 1 | `src/config.ts` | `secret_exposure` | critical |
| `ts-null-find-001` | typescript | 2 | `src/billing/quote.ts` | `null_reference`, `error_handling` | medium |
| `ts-return-units-001` | typescript | 3 | `src/webhooks/retry.ts` (cross-file) | `api_contract`, `regression` | medium |
| `ts-unbounded-cache-001` | typescript | 2 | `src/ssr/pageCache.ts` | `performance`, `resource_leak` | medium |
| `ts-wrong-variable-001` | typescript | 2 | `src/settings/resolve.ts` | `logic_error` | medium |

### Clean cases

| Clean case | Language | Files |
|---|---|---:|
| `go-clean-http-fetch-001` | go | 1 |
| `go-clean-worker-pool-001` | go | 2 |
| `java-clean-jdbc-dao-001` | java | 2 |
| `js-clean-comment-render-001` | javascript | 1 |
| `js-clean-invites-001` | javascript | 2 |
| `py-clean-ffprobe-001` | python | 2 |
| `py-clean-sortable-orders-001` | python | 2 |
| `rs-clean-duration-parse-001` | rust | 2 |
| `ts-clean-money-format-001` | typescript | 3 |
| `ts-clean-project-patch-001` | typescript | 1 |

## Authoring policy

- **Independent of MANTIS.** The cases were written from a generic catalogue of common
  pull-request defects (the families above) without reading or running MANTIS's analyzers,
  prompts or agents. No case was checked against MANTIS output while it was being written.
- **Not tuned to any tool.** No case may be added, removed, reworded or have its
  `line_contains`, categories or severity changed so that a particular reviewer, MANTIS
  included, passes or fails. Changes are allowed only to fix a case that is wrong: a defect that
  is not real, a second unintended defect, a clean case that turns out not to be clean, or a
  schema error. Each such fix should say why in its commit message, and published results
  should name the version of the case set they used.
- **No hints.** Titles, descriptions, comments and identifiers read like an ordinary pull
  request. Nothing names the defect (no `# BUG`, `unsafe_`, `insecure` and so on); the only
  exception is unavoidable standard-library names such as Go's `InsecureSkipVerify`.
- **Report everything.** When publishing results, report detections and false positives per
  case (bug cases and clean cases separately) for every tool run, including MANTIS.

## Adding or changing cases

Keep the rules above and check every file before committing. The file must parse with
`tomllib`. `id` must equal the file name. A bug case has exactly one `[[bugs]]` entry and a clean
case has none. `line_contains` must match exactly one head line, and that line must not appear
in `base`. Categories must come from the list above. Then regenerate the coverage tables in this
README from the files.
