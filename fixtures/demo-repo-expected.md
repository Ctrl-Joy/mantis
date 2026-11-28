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

Runtime: `node --test test/` on the head fails (existing tests call `applyDiscount(1000, 15)` without currency → TypeError; and the >100% test no longer throws). With Docker available, the Testing agent should record this as runtime evidence (no network needed: tests use only node built-ins).

Things that must NOT be reported as defects: `getUserById` / `getOrdersForUser` (parameterized, unchanged).
