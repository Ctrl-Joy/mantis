# Greptile: Competitive Analysis for MANTIS

Date of research: 2026-11-28
Purpose: factual understanding of Greptile's features, workflows and observable architecture, to inform an original, independently built product (MANTIS). No proprietary text, code or assets are reproduced here.

## 0. Research method and limitations (read first)

- The primary hosts `www.greptile.com` and `docs.greptile.com` could NOT be fetched from this session. WebFetch returned `getaddrinfo ENOTFOUND` for both, meaning they are outside the session's allowed network domains. Per the tool guidance, further fetch attempts were stopped.
- Everything below is therefore drawn from **WebSearch result snippets and search-result titles/URLs only**, not from reading full pages. Treat each fact as "reported by search snippet, verify against the page" until someone with network access re-fetches the cited URLs.
- Search snippets sometimes conflict with each other (noted inline). Where they conflict, both values are shown.
- Third-party sites (Qodo, DEV Community, Capterra, aggregator sites) are competitor or review content and are marked as such.
- **Action needed:** allow `www.greptile.com` (and `docs.greptile.com` if desired) in the session network settings, then re-run a fetch pass over the URLs in section 11. The docs index at `https://www.greptile.com/docs/llms.txt` and `https://www.greptile.com/docs/llms-full.txt` (both surfaced by search) would give the full doc set in one fetch and is the highest-value next step.

## 1. Product summary and positioning

- Greptile is an AI code review product that reviews pull requests and maintains a graph-based index of a customer's codebase, so reviews can reason beyond the diff. Marketing headline on the agent page: "The code reviewer that catches real bugs." (https://greptile.com/agent)
- Core pitch elements seen in snippets: (a) bug-catching accuracy, (b) codebase-wide context via a graph, (c) team-specific standards learned over time, (d) visual aids (sequence diagrams), (e) a PR summary plus merge-readiness score.
- Greptile's own v3 marketing claims it catches "3x more critical bugs" than v2. This is a vendor claim and is unverified. (https://greptile.com/blog/greptile-v3-agentic-code-review, search snippet)
- Third-party framing: Greptile is positioned as an "agentic" reviewer; competitor-authored comparisons (Qodo) argue it is noisy and lacks multi-repo, compliance and governance features. Competitor claim, unverified. (https://www.qodo.ai/blog/greptile-alternatives/)
- Greptile is a Y Combinator company (https://ycombinator.com/companies/greptile, search snippet).
- Customer case study: Anthropic publishes a Claude customer story saying Greptile rebuilt its review loop on the Claude Agent SDK (https://claude.com/customers/greptile, search snippet). Relevant to MANTIS as a signal that agent-SDK-based review loops are the current direction.

## 2. Onboarding flow

Documented steps (from quickstart, CLI onboarding and troubleshooting snippets):

1. Install the Greptile GitHub App and authorize it. Choose: grant access to all repos, or "selected repositories" (at least one must be selected in that mode). (https://www.greptile.com/docs/quickstart, https://www.greptile.com/docs/integrations/github-gitlab-integration)
2. GitHub redirects back to Greptile. Select the GitHub organization and link it. More orgs can be added later from the "Code Providers" area. (same sources)
3. Choose which repositories to enable. An "Enable All" option turns on every repo GitHub granted access to. (same sources)
4. First indexing takes "a couple of hours" per the docs snippet. (quickstart)
5. Post-onboarding repo changes: Settings -> Add/Remove Repos. (CLI onboarding / developer essentials)
- CLI path exists: a `greptile onboard` command re-runs onboarding. (https://www.greptile.com/docs/code-review/cli-onboarding)
- Known failure modes documented: the org list can spin while syncing a new org; authorizing Greptile is not enough, the GitHub App install must complete; if the org does not appear, install the Greptile app on the org first; if indexing stalls, check indexing status in the dashboard and contact support to trigger re-index. (https://greptile.com/docs/troubleshooting/common-issues)
- Code hosts: GitHub and GitLab are the documented providers; self-hosted GitLab behind reverse proxies is mentioned in the changelog. (https://www.greptile.com/docs/integrations/code-providers, https://greptile.com/docs/changelog)

What the user sees: a dashboard listing orgs, repos and indexing status. Exact screen-level detail was not retrieved.

## 3. Repository indexing and codebase graph

### 3.1 What is documented
- Greptile builds a **graph of the repository**: functions, classes, files, imports and dependencies, plus how they connect (for example, function calls). Reviews query this graph for a changed function's direct calls, imports and variable usage, to find ripple effects beyond the diff. (https://www.greptile.com/docs/how-greptile-works/graph-based-codebase-context, search snippet; https://www.greptile.com/code-context, search snippet)
- Per one snippet of the code-context page, the process is: (1) index the repo, (2) generate a short docstring-like description for each code element, (3) build a relationship graph (calls, etc.), then (4) let the review agent search that graph for context. Exact step numbering was not verified. (https://www.greptile.com/code-context)
- The homepage describes "build a graph index, then use parallel agents to assess changes beyond the diff." (https://www.greptile.com/, search snippet)
- Greptile says indexing covers the complete repository on signup: "every code element." (search snippet)

### 3.2 Not confirmed from snippets
- Parsing technology (tree-sitter or otherwise), exact supported language list, embedding model and vector store, incremental-update mechanics, and graph storage format were NOT surfaced. Treat as unknown. Check https://www.greptile.com/docs/how-greptile-works/* (directory surfaced by search).
- Snippets do not confirm whether reindexing is incremental per commit or full.

### 3.3 Indexing API surface (see section 6)
- Index: `POST /repositories` submits a repo for (re)processing.
- Status: `GET /repositories/{repositoryId}` where the id is URL-encoded `remote:branch:owner/repository`.
- Prerequisite: a repo must be indexed before it can be queried.
(https://docs.greptile.com/api-reference/introduction and related API reference pages, search snippets)

## 4. PR review workflow

### 4.1 Triggers
- Default: a review runs when a PR is opened, and whenever someone comments `@greptileai` on the PR. (https://www.greptile.com/docs/code-review-bot/trigger-code-review, search snippet)
- Dashboard: a "Re-trigger Greptile" button in the PR footer reruns a review without a tag. (same source)
- Settings under Code Review: "Auto-review on new commits" toggle and "Review draft pull requests" toggle, within a "When Greptile Reviews" section. Newer docs place this under Settings -> Code Review -> Greptile Review Configuration. (search snippet; dashboard paths may have changed)
- `greptile.json` option `skipReview` set to `AUTOMATIC` disables automatic reviews while still honoring `@`-mentions. (https://www.greptile.com/docs/code-review-bot/greptile-json, search snippet)
- Mention-based commands: tagging the bot with a request such as "class diagram" asks for a specific diagram type. (sequence diagrams page, search snippet)

### 4.2 What a review contains (as documented or snippeted)
- **PR summary**: plain-language purpose and effects of the PR, plus major improvements and issues found. (https://www.greptile.com/docs/code-review/key-features, search snippet)
- **Confidence / merge-readiness score**: a rating for merge readiness based on issue severity and count, change complexity, and fit with codebase patterns. One official-docs snippet says the scale is **0-5** with 5 labeled "production ready"; another Greptile page says **1-5**. The conflict is unresolved. (search snippets)
- **Per-comment confidence indicator**: reported by a third-party review (DEV Community). Not confirmed on an official page.
- **Sequence diagrams**: generated automatically for PRs involving multi-service interactions or API flows. Schema changes get entity-relationship diagrams. Trivial changes get no diagram. Conventions: solid arrows are requests, dashed arrows are responses, branches and loops are grouped. (https://www.greptile.com/sequence-diagrams, search snippet)
- **File-by-file overview**: referenced in snippets; exact format not verified.
- **Inline comments**: each finding is a comment on the diff.
- **Suggested fixes**: a `fixWithAI` flag in greptile.json is documented (search snippet); exact behavior (one-click apply vs. generated patch) not verified.
- **Severity**: findings are ranked **P0 (critical) through P2 (medium)**. Comment types are split into categories such as style and logic. (search snippet; full type list not found)

### 4.3 Comment formats and summary handling (greptile.json flags seen in snippets)
- `updateExistingSummaryComment`: update one summary comment instead of posting new ones.
- `updateSummaryOnly`: only update the summary.
- `shouldUpdateDescription`: write back to the PR description.
- `disabledLabels`: suppress certain labels.
(https://www.greptile.com/docs/code-review-bot/greptile-json, search snippet)

### 4.4 Re-review behavior and noise control
- Re-review on new commits is controlled by a toggle and `triggerOnUpdates` in greptile.json. (search snippet)
- Noise control documented: "controlling nitpickiness" page; a strictness control that trades off how many nitpicks are surfaced; comment-type filtering (example: reduce to logic-only). (https://www.greptile.com/docs/code-review/controlling-nitpickiness, search snippet)
- Dedupe mechanics across re-reviews: not confirmed from snippets. Only the existing-summary update flags are documented.
- Feedback loop: thumbs up/down on comments feeds quality tuning (section 5.4).

## 5. Configuration

### 5.1 Config files
- **`greptile.json`**: repo-root config, read from the PR's source branch. All parameters documented as optional. Repo-level settings override dashboard settings. (https://www.greptile.com/docs/code-review-bot/greptile-json, https://www.greptile.com/docs/code-review/greptile-json-reference)
- **`.greptile/` folder**: the newer, recommended format. Supports everything greptile.json does, plus cascading per-directory overrides. If both exist at repo root, `.greptile/` takes precedence and greptile.json is ignored. (https://www.greptile.com/docs/code-review/greptile-config-reference, search snippet)
- **`.greptile/config.json`**: documents tier selection per repo or directory. (search snippet)
- **Perforce**: a separate `greptile-json-perforce` page exists; the file is loaded from the project boundary path (nearest common parent that is onboarded). (https://www.greptile.com/docs/code-review/greptile-json-perforce)
- Precedence stated in one snippet: repo file (highest) > dashboard org defaults. Another snippet says teams inherit the org default and can override with their own review tier.

### 5.2 greptile.json fields seen in snippets (partial list; full reference not fetched)
- `ignorePatterns` (file include/exclude)
- `patternRepositories` (pattern/reference repos to learn from)
- `triggerOnUpdates`
- `shouldUpdateDescription`
- `disabledLabels`
- `updateExistingSummaryComment`
- `updateSummaryOnly`
- `fixWithAI`
- `skipReview` (values include `AUTOMATIC`)
- custom instructions, skip rules, comment types and review-trigger settings (changelog entry adding v3 config support, Nov 18 2025; search snippet)
- Tier (review depth) setting.

Full field list: NOT verified. Fetch https://www.greptile.com/docs/code-review/greptile-json-reference first.

### 5.3 Custom rules and instruction files
- **Structured rules**: JSON rules in `config.json`; each rule has a `rule` string plus optional `scope` (path), `severity`, and `id` (id can be disabled in child directories). Example in snippets uses medium severity with a path scope. (https://www.greptile.com/docs/code-review/custom-standards, https://www.greptile.com/custom-rules, search snippets)
- **Free-form rules**: markdown in `rules.md`. Both formats can coexist in one folder.
- **Imported instruction files as org-wide context**: `CLAUDE.md`, `.claude/rules/**/*.md`, `AGENTS.md`, `.cursorrules`, `.cursor/rules/**/*.mdc`. (https://www.greptile.com/docs/code-review-bot/custom-context, search snippet)
- Severity guidance from docs: start conservative, scope rules narrowly, then lower the threshold once the team trusts feedback. (https://www.greptile.com/docs/code-review-bot/best-practices, search snippet)

### 5.4 Learning and memory
- Thumbs up/down reactions on comments are feedback signals. (search snippets)
- Greptile infers rules from repeated patterns in team PR comments and replies, and proposes them as suggested rules. (https://www.greptile.com/learning, https://www.greptile.com/docs/how-greptile-works/memory-and-learning, search snippets)
- Memory learns from team comments, replies, reactions and commits. (memory-and-learning doc, search snippet)
- A "Memory" tab shows each learned rule with a **Usage** count (number of review comments that used the rule). (search snippet)
- Mechanism (model fine-tuning vs. retrieved rule store vs. prompt injection) is NOT documented in snippets. Unknown.

### 5.5 Scope hierarchy
- Organization defaults -> team overrides (tier and settings) -> repo `greptile.json` / `.greptile/` -> directory overrides in `.greptile/`. (search snippets; the exact precedence chain across teams vs. repo is not fully confirmed)

## 6. Integrations and API

### 6.1 Code hosts
- GitHub (GitHub App): primary. (quickstart)
- GitLab: supported, including self-hosted behind reverse proxy per changelog. (changelog)
- Perforce: supported via dedicated config page. (greptile-json-perforce)
- Bitbucket: NOT confirmed in any snippet. Treat as unknown.

### 6.2 Ticketing and context
- **Jira**: read-only connection. Finds Jira tickets linked to PRs and reviews the code against their requirements. Also reads Confluence pages through the same connection. Greptile does not write to Jira or Confluence. (https://www.greptile.com/docs/jira-integration, search snippet)
- **Linear**: docs say the integration is temporarily unavailable and "will return with enhanced features." (search snippet)
- **Notion and Google Docs**: reported by a third-party summary of v3 as additional context sources. Not confirmed on official pages.
- **External context**: a docs page "external context" exists (https://www.greptile.com/docs/integrations/external-context). Content not retrieved.

### 6.3 Slack
- No official Greptile Slack integration was found in Greptile's docs. Slack-related hits were third-party MCP wrappers (Runbear, Zapier). Treat as unverified.

### 6.4 MCP server
- Hosted MCP endpoint: `https://api.greptile.com/mcp`, authenticated with an API key, configurable in Claude Code and IDEs. (https://www.greptile.com/docs/mcp/setup, https://www.greptile.com/docs/mcp/setup-ides, https://www.greptile.com/docs/mcp-v2/tools, search snippets)
- MCP v2 tool list is at https://www.greptile.com/docs/mcp-v2/tools (not fetched).
- Third-party wrappers exist (Composio, Zapier). (search snippets)

### 6.5 REST API
- Base URL (per OpenAPI-based third-party listings): `https://api.greptile.com/v2`. Auth: `Authorization: Bearer <API_KEY>`.
- Documented endpoints seen:
  - `POST /repositories` : index/reprocess a repo.
  - `GET /repositories/{repositoryId}` : index status. ID = URL-encoded `remote:branch:owner/repository`.
  - `POST /query` : natural-language question over indexed repos. Request body uses an OpenAI-chat-style `messages` array. Returns an AI answer with source references.
  - `search` endpoint : returns source references only, no AI answer. (https://docs.greptile.com/api-reference/search, search snippet)
- Full request/response schemas and any review-trigger or PR-comment endpoints were NOT retrieved. The API reference index is at https://docs.greptile.com/api-reference/index.
- Zapier integration page exists (https://www.greptile.com/docs/api-reference/zapier).

### 6.6 Self-hosting
- Self-hosted deployment via Docker Compose; air-gapped deployment is supported, per snippet. (https://greptile.com/docs/selfhost, search snippet)
- Unknown from snippets: whether the MCP server, Jira connector and the agent SDK loop work identically in self-hosted mode; which LLM providers are configurable in self-hosted mode.

## 7. Dashboard and UI

Areas referenced in docs and snippets (not all visually verified):
- Onboarding / Code Providers: add orgs, link GitHub/GitLab.
- Repositories: enable/disable repos, indexing status, Add/Remove Repos.
- Code Review Settings / Greptile Review Configuration: review tier, auto-review on new commits, draft PR reviews, "When Greptile Reviews" section.
- Rules and Memory: custom rules, learned rules with Usage counts.
- Analytics Dashboard: a page exists (search snippet link), content not retrieved. Metrics not confirmed.
- Teams: per-team tier overrides inherit org default.
- Support/troubleshooting: indexing status view, re-index request via support.

Metrics shown in analytics: NOT confirmed. Do not assume.

## 8. Agent and multi-step investigation

- **v3 architecture (per Greptile blog snippet)**: v2 was described as a fixed flowchart; v3 is a ground-up rewrite where an agent investigates code across multiple steps ("detective" approach). Follows nested function calls, and can make many LLM calls and tool accesses. Greptile states its inference/tool-call budget is very high. (https://greptile.com/blog/greptile-v3-agentic-code-review, search snippet)
- **Runtime**: Greptile's review loop runs on the Claude Agent SDK, enabling multi-hop investigation across git history, similar functions and PR context. (https://claude.com/customers/greptile, search snippet)
- **Tools available to the agent (as reported)**: codebase search over the graph, learned rules, git history, similar-function lookup, PR context, and (per third-party summary) Jira/Notion/Google Docs. Tool-validation of findings (does it verify a finding before posting?) is NOT documented in snippets. Unknown.
- Versions: v3 (ground-up agentic rewrite, blog dated 2025-11-26; some third-party sources say Sept 2025); later versions referenced: v4 (third-party says early 2026), v5 (changelog lists August 2026). Current changelog: https://www.greptile.com/changelog. Dates conflict across sources; verify.

## 9. Pricing and limits

Pricing sources conflict. The official pricing page (https://www.greptile.com/pricing, https://www.greptile.com/pricing.md) appears to describe a **credit-based** model as of the snippet:
- **Starter**: free, one active developer, 50 credits/month, unlimited repositories.
- **Pro**: no seat fees, unlimited developers and agents, credits purchased at about **$1 per credit**.
- Review cost by depth: **Base review = 1 credit**, **Plus review = 3 credits**, **Apex review = 10 credits** (Apex from a third-party summary).
- **Enterprise**: custom, via sales.

Older/third-party descriptions: $30 per seat with 50 reviews per seat per month, extra reviews $1 each, change reportedly announced March 2026. These may be outdated. A docs page at https://www.greptile.com/docs/pricing describes API/web-chat pricing (separate product, $0/$20/$40 per seat per month per snippet). Billing unit for seats: https://www.greptile.com/docs/code-review-bot/billing-seats.

Limits beyond credits (rate limits, repo size caps, context limits): NOT confirmed.

## 10. Gaps and unknowns (explicit)

Not confirmed from any source retrieved:
1. Supported programming languages list.
2. Parser and graph implementation (tree-sitter or LSP or other), graph store, embedding model, vector DB.
3. Incremental vs. full re-index behavior and how a PR push is reflected in the graph.
4. Exact dedupe logic across re-reviews.
5. Full greptile.json and `.greptile/` field list and types (only a subset seen).
6. The complete comment-type taxonomy (only "style" and "logic" seen).
7. Confidence score scale: 0-5 vs 1-5 conflict unresolved.
8. Whether per-comment confidence exists officially.
9. Suggested-fix mechanics (one-click apply, commit suggestion, or patch).
10. How learned rules are stored and applied (prompt, retrieval, or training).
11. Analytics dashboard metrics.
12. Bitbucket support.
13. Slack integration (none found officially).
14. Linear return date.
15. Self-hosted feature parity and supported LLM providers.
16. Multi-repo or cross-repo review capability and governance/compliance features (competitor claims only).
17. Full REST API schemas, webhooks, rate limits, and whether review-posting is available via API.
18. Security posture: data retention, whether code is sent to third-party LLM providers, and SOC 2 status (not checked).
19. Accuracy claims: "3x critical bugs" and other benchmark numbers are vendor claims; no independent methodology retrieved.
20. Exact v3/v4/v5 release history and changelog contents.

## 11. URLs to fetch next (once network access is granted)

Priority order:
1. https://www.greptile.com/docs/llms-full.txt (entire docs in one fetch)
2. https://www.greptile.com/docs/how-greptile-works/graph-based-codebase-context
3. https://www.greptile.com/docs/how-greptile-works/memory-and-learning
4. https://www.greptile.com/docs/code-review/greptile-json-reference
5. https://www.greptile.com/docs/code-review/greptile-config-reference
6. https://www.greptile.com/docs/code-review/key-features
7. https://www.greptile.com/docs/code-review-bot/trigger-code-review
8. https://www.greptile.com/docs/code-review/controlling-nitpickiness
9. https://www.greptile.com/docs/code-review/custom-standards
10. https://www.greptile.com/docs/code-review-bot/custom-context
11. https://www.greptile.com/docs/code-review/review-tiers
12. https://www.greptile.com/docs/integrations/github-gitlab-integration
13. https://www.greptile.com/docs/integrations/code-providers
14. https://www.greptile.com/docs/jira-integration
15. https://www.greptile.com/docs/mcp/overview
16. https://www.greptile.com/docs/mcp-v2/tools
17. https://docs.greptile.com/api-reference/introduction
18. https://docs.greptile.com/api-reference/query
19. https://docs.greptile.com/api-reference/search
20. https://www.greptile.com/sequence-diagrams
21. https://www.greptile.com/blog/greptile-v3-agentic-code-review
22. https://www.greptile.com/changelog
23. https://www.greptile.com/pricing
24. https://www.greptile.com/docs/code-review-bot/billing-seats
25. https://greptile.com/docs/selfhost

## 12. Design-relevant takeaways for MANTIS (summary)

1. The graph index (functions, classes, imports, call edges) plus agent-driven multi-hop investigation is the core technical bet. MANTIS should specify graph schema and query tools first.
2. Two-level config (repo file + org dashboard) with cascading per-directory overrides is the documented pattern. Mirror the layering but keep the file format simple and versioned.
3. Import existing agent instruction files (CLAUDE.md, AGENTS.md, .cursor rules) as context. Low-cost adoption win.
4. Learned rules from reactions and repeated PR comments, with a visible usage count, are a differentiator to design carefully (transparency, deletion, scoping).
5. Noise control is a first-class setting (strictness, severity, comment-type filters, summary-only mode). Design this from day one.
6. Sequence and entity-relation diagrams auto-generated for multi-service and schema PRs are a distinctive output; scope them to avoid noise on trivial PRs.
7. Confidence/merge-readiness score plus P0-P2 severity gives a triage vocabulary; decide scale (0-5 vs 1-5) up front.
8. Read-only ticket context (Jira/Confluence) is a clear integration pattern; plan read-only first.
9. Expose the index via an MCP server and a search/query REST API in addition to the PR reviewer, since Greptile does both.
10. Credit-based pricing with per-depth review costs (1/3/10 credits) is one model to benchmark against; pricing is inconsistent across sources.
11. Self-hosting via Docker Compose with air-gapped support is table stakes for enterprise; plan it into the architecture.

Sources (all via WebSearch result listings; none fetched in full):
- https://www.greptile.com/docs/llms.txt
- https://www.greptile.com/docs/code-review-bot/greptile-json.md
- https://www.greptile.com/docs/code-review/greptile-config-reference.md
- https://www.greptile.com/docs/code-review/greptile-json-reference.md
- https://www.greptile.com/docs/code-review/customization-overview.md
- https://www.greptile.com/docs/llms-full.txt
- https://www.greptile.com/docs/code-review/key-features
- https://www.greptile.com/agent
- https://www.greptile.com/sequence-diagrams
- https://www.greptile.com/what-is-ai-code-review
- https://www.greptile.com/docs/code-review/cli-onboarding
- https://www.greptile.com/docs/quickstart
- https://www.greptile.com/docs/integrations/github-gitlab-integration
- https://www.greptile.com/docs/integrations/code-providers
- https://greptile.com/docs/troubleshooting/common-issues
- https://docs.greptile.com/api-reference/search
- https://docs.greptile.com/api-reference/query
- https://www.greptile.com/docs/api-reference/introduction
- https://www.greptile.com/code-context
- https://www.greptile.com/docs/how-greptile-works/graph-based-codebase-context
- https://www.greptile.com/docs/how-greptile-works/memory-and-learning
- https://www.greptile.com/learning
- https://www.greptile.com/custom-rules
- https://www.greptile.com/docs/code-review/custom-standards
- https://www.greptile.com/docs/code-review-bot/custom-context
- https://www.greptile.com/docs/code-review-bot/best-practices
- https://www.greptile.com/docs/code-review/controlling-nitpickiness
- https://www.greptile.com/docs/code-review-bot/trigger-code-review
- https://www.greptile.com/docs/code-review-bot/greptile-json
- https://www.greptile.com/docs/code-review/review-tiers
- https://www.greptile.com/docs/code-review/greptile-json-perforce
- https://www.greptile.com/docs/jira-integration
- https://www.greptile.com/docs/integrations/external-context
- https://www.greptile.com/docs/mcp/setup
- https://www.greptile.com/docs/mcp/setup-ides
- https://www.greptile.com/docs/mcp-v2/tools
- https://greptile.com/docs/selfhost
- https://greptile.com/blog/greptile-v3-agentic-code-review
- https://claude.com/customers/greptile
- https://www.greptile.com/changelog
- https://www.greptile.com/pricing
- https://www.greptile.com/docs/code-review-bot/billing-seats
- https://www.greptile.com/docs/pricing
- https://www.qodo.ai/blog/greptile-alternatives/ (competitor content)
- https://dev.to/jovan_chan_9500711396d4e6/greptile-review-2026-82-bug-catch-rate-the-1review-trap-and-who-should-pay-30month-4jao (third-party review)
- https://ycombinator.com/companies/greptile
