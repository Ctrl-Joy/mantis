mod common;

use common::{commit, git, write};
use mantis_core::ReviewConfig;
use mantis_git::GitRepo;
use mantis_intel::knowledge_base::MAX_INSTRUCTION_BYTES;
use mantis_intel::{discover_instruction_files, load_repo_config, merge_config};

#[test]
fn discovers_instruction_files_and_loads_config() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "README.md", "# x\n");
    let sha0 = commit(dir, "empty");
    let repo = GitRepo::open(dir).unwrap();
    assert!(load_repo_config(&repo, &sha0).unwrap().is_none());
    assert!(discover_instruction_files(&repo, &sha0).unwrap().is_empty());

    write(dir, "AGENTS.md", "Run cargo test before pushing.\n");
    write(dir, "web/CLAUDE.md", "Use pnpm.\n");
    write(dir, ".cursor/rules/style.mdc", "Prefer early returns.\n");
    write(dir, ".github/copilot-instructions.md", "No unwrap.\n");
    write(dir, "node_modules/pkg/AGENTS.md", "vendored, ignore\n");
    write(dir, "big/CONTRIBUTING.md", &"x".repeat(MAX_INSTRUCTION_BYTES + 10));
    write(dir, ".mantis/config.json", r#"{"strictness":"low","maxComments":3,"bogus":1}"#);
    let sha = commit(dir, "docs");

    let found = discover_instruction_files(&repo, &sha).unwrap();
    let paths: Vec<&str> = found.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(
        paths,
        vec!["AGENTS.md", ".github/copilot-instructions.md", "big/CONTRIBUTING.md", "web/CLAUDE.md", ".cursor/rules/style.mdc"]
    );
    assert_eq!(found[0].1, "Run cargo test before pushing.\n");
    assert!(found[2].1.ends_with("[truncated]"));
    assert!(found[2].1.len() < MAX_INSTRUCTION_BYTES + 20);

    let cfg = load_repo_config(&repo, &sha).unwrap().expect("config present");
    let (merged, warnings) = merge_config(&ReviewConfig::default(), &cfg);
    assert_eq!(merged.max_comments, 3);
    assert_eq!(warnings, vec!["unknown config field `bogus` ignored"]);

    // mantis.json at the root takes precedence; invalid JSON is an error.
    write(dir, "mantis.json", "{ not json");
    let sha2 = commit(dir, "bad");
    assert!(load_repo_config(&repo, &sha2).is_err());
}
