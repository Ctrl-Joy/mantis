# MANTIS planted-bug benchmark

Vendor-run benchmarks tend to put their author first. This one is meant to be rerun by anyone, on any
reviewer, with every input, rule and raw output published.

- **60 pull requests** in `bench/cases/`: 50 contain exactly one planted, objectively verifiable defect,
  and 10 are clean, realistic changes that measure false alarms. They span Python, JavaScript, TypeScript,
  Go, Rust and Java and cover security, logic, error handling, resources, concurrency, API contracts and
  performance (see `bench/cases/README.md`).
- **One tool-neutral scorer** (`mantis-bench score`). Any reviewer's output, converted to a small JSON
  format, is scored by exactly the same rule as MANTIS.
- **Deterministic inputs.** The cases are materialised as git repositories with fixed authors and dates,
  so commit ids are identical on every machine. Every report records the case-set digest; runs are only
  comparable when the digests match.

## Results so far

Case digest `9667ccfa`. MANTIS default settings, no tuning on these cases. Full reports are in `bench/results/`.

| Run | View | Recall | Precision | F1 | Clean PRs flagged | Findings / PR |
|---|---|---|---|---|---|---|
| Claude (Opus 5.5 + Sonnet 5.5), 2026-11-29 | all findings | 98.0% (49/50) | 36.6% (53/145) | 0.532 | 8/10 | 2.42 |
| | **Medium+ (posted inline)** | **98.0% (49/50)** | **73.6% (53/72)** | **0.841** | **1/10** | 1.20 |
| Mock provider (static analyzers only), 2026-11-29 | all findings | 14.0% (7/50) | 9.3% (7/75) | 0.112 | 8/10 | 1.25 |
| | Medium+ (posted inline) | 12.0% (6/50) | 100% (6/6) | 0.214 | 0/10 | 0.10 |
| Mock provider, **v1.1** (after the fixes in the changelog) | all findings | 16.0% (8/50) | 57.1% (8/14) | 0.250 | 2/10 | 0.23 |
| | Medium+ (posted inline) | 14.0% (7/50) | 100.0% (7/7) | 0.246 | 0/10 | 0.12 |
| Claude (Opus 5.5 + Sonnet 5.5), **v1.1** | all findings | 100.0% (50/50) | 63.1% (53/84) | 0.774 | 3/10 | 1.40 |
| | **Medium+ (posted inline)** | **100.0% (50/50)** | **73.6% (53/72)** | **0.848** | **2/10** | 1.20 |

v1.0 rows use case digest `9667ccfa`; v1.1 rows use `79273f1b`. The v1.1 changes were *informed by the v1.0 run*:
missing tests became a summary line by default, a renamed-parameter contract check was added, and one case's accepted
categories were corrected (see the changelog). So v1.1 is not an independent measurement of those fixes; new cases
written after the fixes are the way to check for overfitting.

**Held-out set** (`bench/holdout/`, 24 cases: 20 bugs, 4 clean, digest `81067d88`). These cases were written
*after* the v1.1 fixes and were not used to tune anything, so they check the v1.1 numbers for overfitting:

| Run | View | Recall | Precision | F1 | Clean PRs flagged | Findings / PR |
|---|---|---|---|---|---|---|
| Claude, v1.1 | all findings | 100.0% (20/20) | 74.2% (23/31) | 0.852 | 1/4 | 1.29 |
| | **Medium+ (posted inline)** | **100.0% (20/20)** | **79.3% (23/29)** | **0.885** | **1/4** | 1.21 |
| Mock provider, v1.1 | all findings | 10.0% (2/20) | 33.3% (2/6) | 0.154 | 2/4 | 0.25 |
| | Medium+ (posted inline) | 10.0% (2/20) | 50.0% (2/4) | 0.167 | 1/4 | 0.17 |

On the main set, v1.1 with Claude closed the one v1.0 miss, `py-api-contract-001`. It is now flagged twice: by the
model as a logic error (a category v1.1 accepts for this case, see the changelog) and by the new renamed-parameter
check as an API-contract break. v1.1 also cut all-findings noise from 145 to 84 findings, mostly because missing-tests notes
became one summary line. Medium+ precision is unchanged at 73.6%; one more clean PR gets a Medium+ finding (2/10
vs 1/10). The held-out results are in line with the main set, so the v1.1 changes do not look overfitted.

The v1.0 Claude run made 202 model calls (none failed), using 401k input and 89k output tokens, about $3 at list
prices. The one miss is `py-api-contract-001`, a cross-file API-contract break. Most "all findings" noise is
low-severity missing-tests notes (62 of 145), which the default profile collapses rather than posting inline.

## Matching rule

A reported finding **detects** a planted bug when all of the following hold:
1. it is on the bug's file;
2. its line range, widened by **±3 lines**, contains the bug's line (`line_contains` in the case file
   identifies exactly one line of the head revision);
3. its category is one of the bug's accepted categories, or the finding has no category. Tools that do
   not classify findings are matched on location only.

Every other finding is a **false positive**. That includes findings at the bug's location for the wrong
reason, which are also counted as *near misses*. Several findings on the same planted bug all count as
true positives (duplicates, not noise). Each bug case contains exactly one defect, so extra findings in a
bug case are unverified. Most are noise, but a tool could also find a genuine unplanted issue. If you
believe a case contains an unintended defect, open an issue: the case gets fixed and the digest changes.

| Metric | Definition |
|---|---|
| Recall | bug cases detected / 50 |
| Precision | findings that detect a planted bug / all findings |
| F1 | harmonic mean of the two |
| Clean PRs flagged | clean cases with at least one finding / 10 |
| Findings per PR | average number of findings per case |

Each report has two columns. **All findings** covers everything the tool reported. **Medium+ only** drops
low and info severity findings, which is what MANTIS's default `chill` profile posts inline; findings with
no severity are kept. The headline numbers are *all findings*.

## Run it on MANTIS

```bash
cargo build --release -p mantis-bench
./target/release/mantis-bench validate
./target/release/mantis-bench run --label mantis-mock     # needs Docker (Testcontainers) or DATABASE_URL
```

By default every model role runs on MANTIS's deterministic mock provider, even when model keys are set,
so a run never spends money or quota by accident. The report says so in its first line, and the numbers
measure the static analyzers only. Pass `--models env` to use the real providers configured in the
environment (`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, optionally `MANTIS_AI_ROUTING`); the report then lists
the providers used. For Anthropic-only runs (no Gemini fallback) use the routing file in this directory:

```bash
ANTHROPIC_API_KEY=... MANTIS_AI_ROUTING=bench/routing/anthropic-only.toml \
  ./target/release/mantis-bench run --models env --label mantis-claude
```

A 3-case pilot (`--only py-sqli-001,js-missing-await-001,go-map-race-001`) cost about $0.11 at Claude Opus 5.5 /
Sonnet 5.5 list prices (9 calls, 14.7k input and 3.4k output tokens), so a full run is roughly $2–5. `--only id1,id2` runs a subset. Results go to
`bench/results/<label>.json` (every finding, exactly as scored) and `<label>.md`.

## Run it on another reviewer

1. Materialise the cases as repositories:
   ```bash
   ./target/release/mantis-bench generate --out /tmp/mantis-bench-repos
   ```
   Each repository has `main` (the base) and `pr` (one commit: the change under review). Repositories get
   opaque names (`case-<hash>`) because case ids describe the defect. The mapping is written next to the
   output directory (`<out>-index.json`). Keep that file, `bench/cases/` and this repository away from the
   reviewer under test.
2. Open them as pull requests where the tool runs. To use a single GitHub repository you own:
   ```bash
   bench/scripts/publish-prs.sh /tmp/mantis-bench-repos <owner>/<repo>   # needs git + gh, pushes 60 branch pairs
   ```
   Then let the reviewer (CodeRabbit, Greptile, Cursor Bugbot, Graphite, …) review every PR with its
   default settings. Record which settings you used.
3. Convert its comments to the findings format and score them:
   ```json
   {
     "py-sqli-001": [
       { "path": "app/users.py", "line": 9, "end_line": 9, "category": null, "severity": "high", "title": "SQL injection" }
     ]
   }
   ```
   Keys may be case ids or the opaque repository names. `category` and `severity` are optional. Leave `category` null unless you map the tool's labels onto the
   benchmark's categories, and publish that mapping if you do.
   ```bash
   ./target/release/mantis-bench score --findings coderabbit.json --tool coderabbit --label coderabbit-2026-11
   ```

## Changelog

- **v1.1 (2026-11-29):** `py-api-contract-001` also accepts `logic_error`. A caller still passing cents to a function
  that now takes major units is fairly described as a logic error (a 100× price), and reviewers flagged the exact
  line under that label. This changes the case digest; v1.0 results (`9667ccfa`) stay as published.
- **v1.0 (2026-11-29):** 60 cases (50 bug, 10 clean).

## Rules for publishing results

- Publish the JSON report (it contains every raw finding), the case digest, the tool's version or date and
  its settings.
- Do not tune a tool on these cases and then report it as an untuned result. MANTIS's own results are
  produced with default settings and are committed under `bench/results/`, whatever they show.
- Add new cases freely; every addition changes the digest. Keep the 50/10 split or report the counts.
