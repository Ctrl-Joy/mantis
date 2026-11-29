# Manual review of unmatched inline findings — Anthropic run 2026-11-29 (v1.0)

The scorer counts every finding that detects no planted bug as a false positive. This file reviews by hand the 18
**Medium+** findings (what MANTIS posts inline) that the scorer marked unmatched. The published metrics are
**not** changed by this review; it only explains what the "false positives" are.

| Verdict | Count | Findings |
|---|---|---|
| The planted bug itself, reported under a category the case doesn't accept | 4 | #1, #6, #8, #12 |
| Points at the cause of a cross-file planted bug (the definition), not the broken caller | 1 | #18 |
| Real secondary issue in the case code (true, but not the planted defect) | 9 distinct (10 findings) | #2, #3, #4/#5 (duplicate), #7, #10, #11, #14, #15, #17 |
| Debatable or low value | 3 | #9, #13, #16 (the only clean-case finding) |

Read strictly, the run's Medium+ precision is 53/72 (73.6%). Counting the planted-bug findings (#1, #6, #8, #12, #18)
and the real secondary issues as correct, only 3 of the 72 inline findings are noise. The hand count can't be
reproduced mechanically the way the scored number can, so the scored number stays the headline. The review does
point to two follow-ups:

1. **Categories.** MANTIS sometimes labels a correctly found bug with a neighbouring category: an inverted rate-limit
   check as `auth_z`, an unanchored redirect allowlist as `auth_z`, a fire-and-forget promise as `logic_error`, and a
   None dereference on login as `auth_n`. The case accepted-category lists are not widened from this, because that
   would be fitting the ground truth to one tool.
2. **Case hygiene.** Nine bug cases contain a real second weakness: a missing proxy setting, unchecked affected rows,
   an unbounded map, buffering before the size check, partial charges, CSV formula injection, a cookie cache not
   bound to the user, non-atomic token use, and a missing auth check. A future case revision may remove these so that
   every case has exactly one defect, as the benchmark rules intend.

| # | Case | Finding (severity, category, location) | Verdict |
|---|---|---|---|
| 1 | go-inverted-condition-001 | critical auth_z `ratelimit.go:17` Inverted rate-limit check lets over-limit requests through | planted bug, other category |
| 2 | go-tls-verify-001 | medium regression `client.go:19` Custom Transport drops proxy-from-environment / HTTP/2 defaults | real secondary |
| 3 | go-unchecked-error-001 | medium logic_error `transfer.go:26` Missing accounts silently ignored (rows affected unchecked) | real secondary |
| 4 | java-unsynchronized-map-001 | medium resource_leak `RequestStatsFilter.java:26` Unbounded map keyed by raw URI | real secondary |
| 5 | java-unsynchronized-map-001 | medium edge_case, same line, same issue | duplicate of #4 |
| 6 | js-regex-anchor-001 | high auth_z `returnTo.js:4` Unanchored allow-list regex permits open redirect | planted bug, other category |
| 7 | js-ssrf-001 | medium resource_leak `imageProxy.js:25` Size limit only after buffering; no timeout | real secondary |
| 8 | js-unhandled-rejection-001 | medium logic_error `signup.js:18` `sendWelcomeEmail` called without `await` | planted bug, other category |
| 9 | js-xss-001 | medium edge_case `comments.js:7` relativeTime throws on invalid date | debatable |
| 10 | py-money-split-001 | medium error_handling `split.py:20` Partial failure leaves payers charged, no rollback | real secondary |
| 11 | py-n-plus-one-001 | medium injection `orders_export.py:24` CSV formula injection via customer name | real secondary |
| 12 | py-none-deref-001 | high auth_n `auth.py:12` Unknown email → AttributeError (crash / enumeration) | planted bug, other category |
| 13 | py-none-deref-001 | medium api_contract `repository.py:21` signature changed (observation) | low value |
| 14 | py-pickle-001 | medium state_management `preferences.py:22` Cookie cache not bound to user | real secondary |
| 15 | py-random-token-001 | medium concurrency `reset.py:35` Token consumption not atomic | real secondary |
| 16 | rs-clean-duration-parse-001 (clean) | medium regression `config/mod.rs:11` Old `*_ms` config keys no longer accepted | debatable: a real compatibility note on an intentional change |
| 17 | rs-path-traversal-001 | high auth_z `attachments.rs:18` Attachment download lacks authorization | real secondary |
| 18 | ts-return-units-001 | high api_contract `duration.ts:7` `parseDuration` contract changed | cause of the cross-file bug |
