# What MANTIS borrows from CodeRabbit, Greptile, Cursor Bugbot and Graphite

Read from each vendor's own documentation on 2026-11-29. Each section lists what the product does,
then what MANTIS implements in response.

## CodeRabbit — low-noise defaults ("say less, but say it right")
Sources: docs.coderabbit.ai — *Set review strictness, tone and language* (`/pr-reviews/review-style`),
*Reduce review noise* (`/configuration/guides/reduce-noise`), *Choose which files are reviewed* (`/pr-reviews/which-files`).

- `reviews.profile` is the main volume control, with three values; **`chill` is the default**:
  - `quiet`: inline comments only for critical and major findings worth fixing; the rest are grouped in collapsed sections of the summary.
  - `chill`: critical, major and minor findings can appear inline; when inline feedback exceeds **20** findings, lower-priority ones move to collapsed sections.
  - `assertive`: every severity inline, including trivial and informational.
- Tone instructions change wording, not volume. Path instructions only guide the model, so the profile is the structural control.
- Recommended instruction: "Comment only on issues that block merging… Ignore style… **Mention a repeated pattern once**, at summary level."
- Files skipped by default: lock files (`package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `bun.lockb`, `Package.resolved`, `*.lock`), generated code (`generated`, `gen`, `__generated__` folders, `*.generated.*`, `*.tsbuildinfo`), minified/bundled output (`*.min.js`, `*.min.css`, hashed chunks).
- When filters exclude every changed file, the review is a successful no-op ("No files to review").

**MANTIS:** `profile: quiet | chill | assertive` (default `chill`) decides what is posted inline. Critical/High = "critical/major",
Medium = "minor", Low/Info = "trivial/informational". Overflow beyond 20 inline findings and below-profile findings are rendered
in a collapsed *Minor notes* section of the summary. The same finding at several locations becomes one comment that lists the
other locations. The default ignore list matches CodeRabbit's, and files marked `linguist-generated` in `.gitattributes` are skipped (from Bugbot).

## Greptile — 👍/👎 on each comment tunes what it says
Sources: greptile.com/docs — *Training the Learning System*, *Reducing Nitpicks*, *Memory and Learning*,
*Controlling Nitpickiness*, *Anatomy of a Review*, *Fix with your Agent*.

- 👍 = "make more comments like this"; 👎 = "stop making these comments"; no reaction = neutral, lower priority over time.
  Teams are asked to reply to a 👎 with the reason (e.g. "We don't enforce this in test files").
- It reads the first and last commit of a PR to see which comments were addressed. A comment type **ignored 3+ times** is suppressed
  **unless it is a critical bug**; security issues are always flagged and logic errors never suppressed.
- Per-type counters: `{ made, addressed, reactions }`. Analytics show addressed rate and upvote/downvote ratio.
- `strictness` 1–3 (default 2) filters by importance; `commentTypes` (`logic`, `syntax`, `style`) are all on by default.

**MANTIS:** in-app and GitHub-reaction votes feed three mechanisms, each bypassed by Critical findings and never applied to
logic/security categories:
1. *Similar-comment memory*: a 👎'd finding suppresses future findings of the same category whose title is similar. 👍 lowers the
   confidence bar for similar findings.
2. *Category learning*: suppress a category once it has been ignored 3+ times with under 20% addressed, or has 2+ downvotes outweighing upvotes.
3. *Prompt hints*: agents are told which kinds of comment the team rejected or valued.

Every review summary states how many comments feedback hid. Repo settings list the learned patterns, and they can be reset.
`@mantis remember <rule>` records a team rule (as Bugbot's `@cursor remember` does).

## Cursor Bugbot — one-click hand-off from comment to fix
Sources: cursor.com/docs — *Bugbot*, *Deeplinks* (`/reference/deeplinks`).

- Each comment carries **Fix in Cursor** (opens Cursor with the issue) and **Fix in Web** (opens a cloud agent).
- Prompt deeplinks: `cursor://anysphere.cursor-deeplink/prompt?text=<urlencoded>` or the web form
  `https://cursor.com/link/prompt?text=<urlencoded>`. The prompt is pre-filled and **never auto-executed**; the user confirms it.
- Autofix (optional) spawns a cloud agent and pushes to a new branch (recommended) or the PR branch, with at most 3 attempts per PR.
- Bugbot skips PRs larger than its size limit, posts a comment asking you to split the change, and excludes `linguist-generated` files.
  Learned rules come from merged/closed PRs and `@cursor remember`.

Greptile does the same with **Fix with your Agent** on every comment and **Fix All** in the summary. Its prompt includes file paths,
line numbers, the comment and the suggested change, and Greptile marks comments addressed when a push touches the flagged files.

**MANTIS:** every inline comment gets *Fix in Cursor* (the `https://cursor.com/link/prompt` form, since GitHub strips custom URL
schemes) and *Fix in MANTIS*, and the summary gets *Fix all*. `GET /api/findings/:id/fix` returns the agent prompt, a
`git apply`-able patch when there is a concrete replacement, the Cursor links and a `claude "<prompt>"` command. The UI offers
Copy prompt / Open in Cursor / Download patch. Fixed findings' threads are resolved automatically (GitHub GraphQL).
Autofix pushes are not implemented.

## Graphite — encourage small PRs
Sources: graphite.com/docs — *Squash, fold, and split changes* (`gt split`), *AI Reviews*, *Review comments*;
graphite.com/guides/best-practices-managing-pr-size.

- "Aim to keep pull requests under **200 lines**: research suggests that pull requests under 200 lines of code get merged much
  faster, with the ideal length being around **50 lines**." Teams "might agree to reject or flag PRs that exceed certain
  thresholds — e.g. more than **500 lines** of code or changes that affect more than **10 files**." Keep PRs atomic (one task).
- `gt split` splits a branch `--by-commit`, `--by-hunk` or `--by-file "<pathspec>"` (the matched files become a new parent branch).
- Stacks: small dependent PRs reviewed and merged in order.

**MANTIS:** every review records a size report: changed lines and files, excluding ignored/generated files, with buckets
XS ≤ 50, S ≤ 200, M ≤ 500, L ≤ 1000 and XL above that. Past 500 lines or 10 files (both configurable) the summary shows a
*Large PR* note and a suggested split. The split groups changed files by module, keeps tests with the code they test, and orders
the groups by the import graph (dependencies first). Each part gets a `gt split --by-file` command and a plain-git alternative.
`skipReviewAboveLines` (off by default) mirrors Bugbot's skip-and-ask-to-split.
