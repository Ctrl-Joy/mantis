//! `mantis-bench` — reproducible planted-bug benchmark for AI code reviewers.
//!
//! ```text
//! mantis-bench validate [--cases bench/cases]
//! mantis-bench generate --out DIR [--cases bench/cases]
//! mantis-bench run      [--cases bench/cases] [--out bench/results] [--label NAME] [--only ID,ID]
//! mantis-bench score    --findings FILE.json --tool NAME [--cases bench/cases] [--out bench/results] [--label NAME]
//! ```
//! See `bench/README.md` for the methodology and the findings file format.

mod case;
mod import;
mod report;
mod repos;
mod run;
mod score;

use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

struct Args {
    cmd: String,
    opts: HashMap<String, String>,
}

fn parse() -> Result<Args> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().unwrap_or_else(|| "help".into());
    let mut opts = HashMap::new();
    while let Some(a) = it.next() {
        let Some(k) = a.strip_prefix("--") else { bail!("unexpected argument {a:?}") };
        let v = it.next().with_context(|| format!("--{k} needs a value"))?;
        opts.insert(k.to_string(), v);
    }
    Ok(Args { cmd, opts })
}

impl Args {
    fn path(&self, k: &str, default: &str) -> PathBuf {
        PathBuf::from(self.opts.get(k).map(String::as_str).unwrap_or(default))
    }
}

/// The commit this binary was built from (set by `build.rs`), so the report
/// names the code that ran even if HEAD moves during a long run.
fn git_commit() -> Option<String> {
    option_env!("MANTIS_BUILD_COMMIT").map(str::to_string)
}

fn write_report(out: &std::path::Path, r: &report::Report) -> Result<()> {
    std::fs::create_dir_all(out)?;
    // Labels may contain dots (`v1.1`): append extensions instead of replacing one.
    let (json, md) = (out.join(format!("{}.json", r.meta.label)), out.join(format!("{}.md", r.meta.label)));
    std::fs::write(&json, serde_json::to_string_pretty(r)?)?;
    std::fs::write(&md, report::markdown(r))?;
    println!("wrote {} and {}", json.display(), md.display());
    Ok(())
}

fn print_summary(r: &report::Report) {
    let m = &r.metrics;
    println!(
        "all findings: recall {:.1}% ({}/{}) · precision {:.1}% · F1 {:.3} · clean PRs flagged {}/{} · findings/PR {:.2}",
        m.recall.pct(),
        m.recall.hit,
        m.recall.total,
        m.precision.pct(),
        m.f1,
        m.clean_pr_false_alarm.hit,
        m.clean_pr_false_alarm.total,
        m.findings_per_pr
    );
}

fn medium_plus(cases: &[case::Case], findings: &BTreeMap<String, Vec<score::ReportedFinding>>) -> score::Metrics {
    let results: Vec<score::CaseResult> = cases
        .iter()
        .map(|c| {
            let fs: Vec<score::ReportedFinding> =
                findings.get(&c.id).map(|v| v.iter().filter(|f| f.medium_or_higher()).cloned().collect()).unwrap_or_default();
            score::score_case(c, &fs, None)
        })
        .collect();
    score::aggregate(&results)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = parse()?;
    let cases_dir = args.path("cases", "bench/cases");
    match args.cmd.as_str() {
        "validate" => {
            let cases = case::load_dir(&cases_dir)?;
            let bugs = cases.iter().filter(|c| !c.is_clean()).count();
            println!("{} cases OK ({} bug, {} clean) · digest {}", cases.len(), bugs, cases.len() - bugs, case::cases_digest(&cases));
        }
        "generate" => {
            let cases = case::load_dir(&cases_dir)?;
            let out = args.opts.get("out").map(PathBuf::from).context("--out DIR is required")?;
            std::fs::create_dir_all(&out)?;
            let mut index = BTreeMap::new();
            for c in &cases {
                let dir = repos::materialize(c, &out)?;
                index.insert(repos::opaque(&c.id), c.id.clone());
                println!("{}", dir.display());
            }
            // The answer key stays outside the repositories; keep it away from the reviewer.
            let key = out.with_file_name(format!("{}-index.json", out.file_name().and_then(|n| n.to_str()).unwrap_or("repos")));
            std::fs::write(&key, serde_json::to_string_pretty(&index)?)?;
            println!(
                "{} repositories (opaque names): branch `{}` = base, `{}` = the pull request\nopaque name → case id: {}",
                cases.len(),
                repos::BASE_BRANCH,
                repos::PR_BRANCH,
                key.display()
            );
        }
        "run" => {
            let mut cases = case::load_dir(&cases_dir)?;
            if let Some(only) = args.opts.get("only") {
                let ids: Vec<&str> = only.split(',').collect();
                cases.retain(|c| ids.contains(&c.id.as_str()));
            }
            let digest = case::cases_digest(&cases);
            let work = std::env::temp_dir().join(format!("mantis-bench-{}", std::process::id()));
            std::fs::create_dir_all(&work)?;
            let use_models = match args.opts.get("models").map(String::as_str) {
                None | Some("mock") => false,
                Some("env") => true,
                Some(other) => bail!("--models must be `mock` (default) or `env`, not {other:?}"),
            };
            if use_models {
                eprintln!("--models env: real model providers from the environment will be called (this can cost money)");
            }
            let runner = run::Runner::new(&work, use_models).await?;
            let started = chrono::Utc::now().to_rfc3339();
            let (mut results, mut findings, mut providers) = (Vec::new(), BTreeMap::new(), Vec::<String>::new());
            for (i, c) in cases.iter().enumerate() {
                let res = runner.review(c, &work.join("repos")).await;
                let (fs, err) = match res {
                    Ok((fs, p)) => {
                        for x in p {
                            if !providers.contains(&x) {
                                providers.push(x);
                            }
                        }
                        (fs, None)
                    }
                    Err(e) => (vec![], Some(format!("{e:#}"))),
                };
                let r = score::score_case(c, &fs, err);
                println!(
                    "[{:>2}/{}] {:<28} {:<5} {} findings={} fp={}{}",
                    i + 1,
                    cases.len(),
                    c.id,
                    c.kind,
                    if c.is_clean() {
                        "     "
                    } else if r.detected {
                        "FOUND"
                    } else {
                        "miss "
                    },
                    r.findings,
                    r.false_positives,
                    r.error.as_deref().map(|e| format!(" error: {e}")).unwrap_or_default()
                );
                results.push(r);
                findings.insert(c.id.clone(), fs);
            }
            if !use_models {
                providers = vec!["mock:deterministic".into()];
            }
            providers.sort();
            let mock_only = !use_models || providers.iter().all(|p| p.starts_with("mock:"));
            let label =
                args.opts.get("label").cloned().unwrap_or_else(|| {
                    format!("mantis-{}-{}", if mock_only { "mock" } else { "models" }, chrono::Utc::now().format("%Y%m%d"))
                });
            let rep = report::Report {
                meta: report::Meta {
                    tool: "mantis".into(),
                    label,
                    started_at: started,
                    cases: cases.len(),
                    cases_digest: digest,
                    mantis_commit: git_commit(),
                    providers,
                    mock_only,
                    line_tolerance: report::line_tolerance(),
                },
                metrics: score::aggregate(&results),
                metrics_medium_plus: medium_plus(&cases, &findings),
                results,
                findings,
            };
            print_summary(&rep);
            write_report(&args.path("out", "bench/results"), &rep)?;
            let _ = std::fs::remove_dir_all(&work);
        }
        "import-github" => {
            let repo = args.opts.get("repo").context("--repo OWNER/NAME is required")?;
            let bot = args.opts.get("bot").context("--bot LOGIN is required (e.g. coderabbitai[bot])")?;
            let out = args.opts.get("out").map(PathBuf::from).context("--out FILE.json is required")?;
            let token = std::env::var("GITHUB_TOKEN").context("GITHUB_TOKEN must be set (read access to the repository)")?;
            let api = args.opts.get("api").cloned().unwrap_or_else(|| "https://api.github.com".into());
            let findings = import::import(&api, repo, bot, &token).await?;
            let n: usize = findings.values().map(Vec::len).sum();
            std::fs::write(&out, serde_json::to_string_pretty(&findings)?)?;
            println!("imported {n} inline comments by {bot} across {} cases → {}", findings.len(), out.display());
            println!("next: mantis-bench score --findings {} --tool <name>", out.display());
        }
        "score" => {
            let cases = case::load_dir(&cases_dir)?;
            let file = args.opts.get("findings").context("--findings FILE.json is required")?;
            let tool = args.opts.get("tool").cloned().context("--tool NAME is required")?;
            let raw: HashMap<String, Vec<score::ReportedFinding>> = serde_json::from_str(&std::fs::read_to_string(file)?)
                .context("findings file: {\"<case id or opaque name>\": [finding, ...]}")?;
            // Keys may be case ids or the opaque repository names from `generate`.
            let by_opaque: HashMap<String, String> = cases.iter().map(|c| (repos::opaque(&c.id), c.id.clone())).collect();
            let map: HashMap<String, Vec<score::ReportedFinding>> =
                raw.into_iter().map(|(k, v)| (by_opaque.get(&k).cloned().unwrap_or(k), v)).collect();
            let results: Vec<score::CaseResult> =
                cases.iter().map(|c| score::score_case(c, map.get(&c.id).map(Vec::as_slice).unwrap_or(&[]), None)).collect();
            let label = args.opts.get("label").cloned().unwrap_or_else(|| format!("{tool}-{}", chrono::Utc::now().format("%Y%m%d")));
            let rep = report::Report {
                meta: report::Meta {
                    tool,
                    label,
                    started_at: chrono::Utc::now().to_rfc3339(),
                    cases: cases.len(),
                    cases_digest: case::cases_digest(&cases),
                    mantis_commit: None,
                    providers: vec![],
                    mock_only: false,
                    line_tolerance: report::line_tolerance(),
                },
                metrics: score::aggregate(&results),
                metrics_medium_plus: medium_plus(&cases, &map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                results,
                findings: cases.iter().map(|c| (c.id.clone(), map.get(&c.id).cloned().unwrap_or_default())).collect(),
            };
            print_summary(&rep);
            write_report(&args.path("out", "bench/results"), &rep)?;
        }
        _ => {
            println!(
                "mantis-bench — planted-bug benchmark for AI code reviewers\n\n\
                 validate [--cases DIR]                     check the case files\n\
                 generate --out DIR [--cases DIR]           write one git repo per case (main = base, pr = the change)\n\
                 run [--cases DIR] [--out DIR] [--label N] [--only ID,..] [--models mock|env]\n\
                 \x20                                          review every case with MANTIS and score it (models: mock by default)\n\
                 score --findings F.json --tool NAME [--cases DIR] [--out DIR] [--label N]   score another tool's findings\n\
                 import-github --repo OWNER/NAME --bot LOGIN --out F.json [--api URL]\n\
                 \x20                                          read a reviewer's inline PR comments (GITHUB_TOKEN) as findings\n\n\
                 See bench/README.md."
            );
        }
    }
    Ok(())
}
