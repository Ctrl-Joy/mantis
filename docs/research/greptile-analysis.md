# Greptile — Product & Architecture Analysis (Phase 1)

Status: **verified** against Greptile's public documentation (`https://www.greptile.com/docs/llms-full.txt`, fetched 2026-11-28; sections cited as `docs/<page>`). Items marked _[inferred]_ are our engineering inference, not documented fact. An earlier snippet-only pass is kept in `greptile-analysis-snippets.md` and is superseded by this file.

## 0. Method — REA / Ghidra applicability

Greptile is a hosted SaaS (plus a self-hosted Docker/K8s distribution shipped as private container images). There is **no publicly downloadable binary** to load in Ghidra, and decompiling private images would be both unavailable to us and inappropriate. REA's applicable surface is the *public website/docs*; the docs are far more informative than page bundles, so Phase 1 is documentation-driven. Ghidra/REA remain installed for later MANTIS work (e.g. inspecting compiled artifacts in repos under review). We copy no Greptile code, text or assets; MANTIS is an independent implementation of the same product category.

## 1. Product in one paragraph
AI code reviewer that posts a PR summary + inline comments on GitHub/GitLab/etc., using a pre-built **graph of the whole repository** (files, functions, classes, imports, calls) so the review reasons about callers, similar patterns and impact rather than the diff alone (`docs/how-greptile-works/graph-based-codebase-context`). Adjacent products: Security Review (threat-model driven), TREX (E2E testing agent in a sandbox), Knowledge Base (living repo docs), MCP server/IDE plugins, Analytics.

## 2. Observable internal architecture (self-hosted, `docs/self-hosting/system-architecture`)
| Service | Role |
|---|---|
| web (3000) / api (3001) / auth (3002) | UI, REST business logic, internal auth |
| webhook (3007) | validates + queues SCM webhooks |
| indexer-chunker | splits repos into chunks for indexing (CPU-bound) |
| indexer-summarizer | LLM summaries of repo/files (LLM-bound, scaled widest) |
| reviews (3005) | generates PR reviews with LLMs |
| jobs | scheduled analytics/cleanup |
| llmproxy (4000) | routes to configured LLM providers |
| Hatchet (+RabbitMQ, own Postgres) | durable workflow orchestration |
| Postgres + pgvector | all app data incl. embeddings (largest storage) ; Redis for cache/rate-limit (K8s) |

Data flow: webhook → queue → workflow engine dispatches to chunker/summarizer/reviews → workers call llmproxy → results in Postgres → posted back to SCM.

**MANTIS takeaway:** same logical separation, but as *one Rust binary with modules + a worker binary*, a Postgres-backed durable job queue instead of Hatchet+RabbitMQ (fewer moving parts, ₹0), and an in-process provider router instead of a separate LLM proxy.

## 3. Indexing (`graph-based-codebase-context`)
1. Scan: parse every file → directories, files, functions, classes, variables.
2. Relationship mapping: calls, imports, dependencies, variable usage.
3. Store graph; query at review time for: dependencies of changed fn, **usage sites / impact** ("changes affect 3 files"), **pattern consistency** (compare with sibling functions, e.g. parameterized SQL), similar functions.
- Index must exist before review; Knowledge Base rebuilt incrementally from changes (`knowledge-bases`).
- Cross-repo context: `context.repos` lists related repos to read during review (`greptile-config-reference`).

## 4. Review workflow (`first-pr-review`, `greptile-config-reference`)
- Lifecycle signalled on PR: 👀 analyzing (~3 min) → 👍 complete / 😕 failed (mention to retry). Optional status check.
- Triggers: `autoReview: ["open"|"push"|"rebase"]` (default open), `@greptileai` mention, dashboard **Re-trigger**; drafts skipped by default. Filters: labels/disabledLabels, include/excludeAuthors, include/excludeBranches, include/ignoreKeywords, ignorePatterns (gitignore syntax). All support globs.
- **Summary comment**: plain-language summary; **confidence score 0–5** (5 merge, 4 minor polish, 3 issues, 2 significant bugs, 0–1 critical) computed from severity/quantity of issues, complexity, pattern alignment; findings list linking to inline comments; **auto diagram** chosen by change type (sequence / ER / class / flow; none for trivial); footer with review counter, last reviewed commit, re-trigger.
- **Inline comments**: severity badge **P0** (must fix: security, data loss, crash) / **P1** (bugs, edge cases) / **P2** (quality); comment types **logic / syntax / style** (`commentTypes`); suggested fix as diff/suggestion block; "fixWithAI" prompt for coding agents.
- Options: `updateSummaryOnly`, `shouldUpdateDescription`, output sections (`summarySection`, `issuesTableSection`, `confidenceScoreSection`, `sequenceDiagramSection` each with included/collapsible/defaultOpen).
- **Strictness** 1 (verbose) – 3 (critical only); **review tiers** base/plus/apex/auto (depth vs cost; auto by size/risk; rules e.g. "files changed > 30 → apex").
- **Auto-approve** clean 5/5 PRs under a risk ceiling with path/author/branch filters.

## 5. Configuration model
- `.greptile/` folder (config.json, rules.md, files.json) with **cascading per-directory overrides**; legacy `greptile.json`. Instructions concatenate down the tree; rules have `id`, `rule`, `scope` (globs), `severity`, `enabled`; children can `disabledRules`. Strictest-wins merge for auto-approve.
- Org/team settings in dashboard; repo file overrides dashboard.
- Imports agent instruction files (CLAUDE.md, AGENTS.md, .cursorrules etc. — `custom-standards`).

## 6. Learning / memory (`memory-and-learning`, `nitpicks`)
Signals: team PR comments (extract preferences → rules), replies to the bot (positive / context-setting / dismissive), 👍/👎 reactions, and **commit-based addressed analysis** (was the commented code changed between first and last commit?). Per-category counters `{made, addressed, reactions}` suppress low-value categories (e.g. style after repeated ignores) while **security and logic are never suppressed**. Learned rules visible/editable.

## 7. Dashboard (`review-interface`, `analytics`)
- PR view: **Tour** (stepwise grouped changes with explanations) vs **Full diff** with file tree; **Chat with PR** with selectable context and approvable PR actions; keyboard shortcuts (J/K next PR, H/L tabs, / search, Shift+C chat).
- Analytics: filters (team, repo, author, period), export; cards Total PRs, Total Reviews, Avg Merge Time, # bugs caught; charts PRs reviewed, bugs caught by severity, time to merge, top contributors, **addressed rate**, comment ratings (up/down); **Bugs Caught** searchable table.
- Settings: org, teams, SSO, billing, network rules; Security tab (threat models, findings by severity/repo); TREX tab per PR.

## 8. Security Review & TREX
- Security Review builds a **threat model per repo** in the background and uses it to judge PRs; "intelligent routing" skips PRs unlikely to affect security.
- TREX: determines affected user flows → boots the app in a sandbox from a configured environment → exercises flows → posts comment with Findings (P0–P2, inline when mappable), **Blockers** (e.g. missing env var), **What we tested** (Pass/Fail/Incomplete). Explicit rule: "No flows tested is not a pass". Evidence retained 30 days.
- **MANTIS takeaway:** our Testing agent mirrors this honesty model: `runtime_reproduced` vs `static` vs `llm` source on every finding; blockers reported as blockers, never as passes.

## 9. Integrations
GitHub App (primary), GitLab, Bitbucket, Gitea, Perforce (`code-providers`); Jira/Linear context; MCP server + Claude Code/Codex plugins; CLI reviews (local diff review, CI). Self-hosting via Docker Compose/K8s; SAML.

## 10. Not documented (do not assume)
Exact parser technology, chunking granularity, embedding model, graph storage engine, the agent loop internals (beyond "builds context from your entire codebase"), how confidence score is computed numerically, dedup algorithm. MANTIS designs these independently — see `docs/architecture.md`.
