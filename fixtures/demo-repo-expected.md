# Demo repo — seeded defects (ground truth for QA)

Review `main...feature/discounts` of the repo created by `fixtures/make-demo-repo.sh`.

| # | File:line (head) | Category | Expected agent | Why it is a real defect |
|---|---|---|---|---|
| 1 | src/billing.js:3 | logic_error | Logic | `percent > 100 && percent < 0` can never be true → range validation removed |
| 2 | src/checkout.js:7 (caller) / src/billing.js:2 (definition) | regression / api_contract | Regression | `applyDiscount` now needs `currency`; `checkout.js` calls it with 2 args → `currency.toUpperCase()` throws TypeError at runtime |
| 3 | src/db.js:25 | injection | Security | `email` concatenated into a SQL string (violates AGENTS.md rule too) |
| 4 | src/config.js:3 | secret_exposure | Security | hardcoded `ghp_` token fallback |
| 5 | src/orders.js:7 | error_handling | Logic | `catch (e) {}` swallows DB errors; returns 0 total silently |
| 6 | src/billing.js (new `platinum` case, currency param) | missing_tests | Testing | no test covers currency handling or platinum tier |

Runtime: `npm test` (`node --test`) passes on `main` (2/2) and fails on the head (0/2): `applyDiscount(1000, 15)` without `currency` throws `TypeError` at `currency.toUpperCase()` inside `applyDiscount` (src/billing.js:6). With Docker available and runtime validation on, the Testing agent should attach this run as runtime evidence to the regression finding (no network needed: tests use only node built-ins).

Things that must NOT be reported as defects: `getUserById` / `getOrdersForUser` (parameterized, unchanged).
