//! Issue #4 must provide real execution before we can test declined approval,
//! failed checks, excluding unrelated changes from an approved commit, or
//! separate commits for multiple approvals. Never execute preview text here.

mod support;

use support::Repo;

fn previews(repo: &Repo, expected_status: &str) -> (String, String) {
    let before = repo.state();
    assert_eq!(before.status, expected_status);
    assert_eq!(before.history.lines().count(), 1);
    let changes = repo.koba(&["changes"]);
    assert_eq!(repo.state(), before, "changes mutated the repository");
    let suggestion = repo.koba(&["suggest-commit"]);
    assert_eq!(
        repo.state(),
        before,
        "suggest-commit mutated the repository"
    );
    (changes, suggestion)
}

fn staging_commands(output: &str) -> Vec<&str> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("git add"))
        .collect()
}

#[test]
fn clean_baseline_has_no_plan() {
    let repo = Repo::new(&["README.md"]);
    let (changes, suggestion) = previews(&repo, "");
    assert!(changes.contains("No commit preparation needed"));
    assert!(suggestion.contains("Working tree is clean"));
    assert!(staging_commands(&changes).is_empty());
    assert!(staging_commands(&suggestion).is_empty());
}

#[test]
fn modified_docs_share_one_plan_with_quoted_paths() {
    let repo = Repo::new(&["docs/guide.md", "docs/setup notes.md"]);
    repo.write("docs/guide.md", "new guide\n");
    repo.write("docs/setup notes.md", "new notes\n");
    let (changes, suggestion) = previews(&repo, " M docs/guide.md\0 M docs/setup notes.md\0");
    assert!(changes.contains("Recommended commit"));
    for output in [changes, suggestion] {
        assert_eq!(
            staging_commands(&output),
            [r#"git add -- "docs/guide.md" "docs/setup notes.md""#]
        );
    }
}

#[test]
fn primary_suggestion_excludes_unrelated_partially_staged_file() {
    let repo = Repo::new(&["docs/guide.md"]);
    repo.write("docs/guide.md", "staged\n");
    repo.git(&["add", "--", "docs/guide.md"]);
    repo.write("docs/guide.md", "unstaged\n");
    repo.write("crates/koba/src/hooks.rs", "// new hooks\n");
    let (changes, suggestion) = previews(&repo, "MM docs/guide.md\0?? crates/koba/src/hooks.rs\0");
    assert!(changes.contains("Commit groups"));
    let hooks = r#"git add -- "crates/koba/src/hooks.rs""#;
    let docs = r#"git add -- "docs/guide.md""#;
    let groups = staging_commands(&changes);
    assert_eq!(groups.len(), 2);
    assert!(groups.contains(&hooks) && groups.contains(&docs));
    assert_eq!(staging_commands(&suggestion), [hooks]);
    assert!(suggestion.contains("Multiple areas changed"));
}

#[test]
fn staged_rename_and_unstaged_deletion_survive_both_previews() {
    let repo = Repo::new(&["old.md", "obsolete.md"]);
    repo.git(&["mv", "old.md", "new.md"]);
    repo.remove("obsolete.md");
    let (changes, suggestion) = previews(&repo, "R  new.md\0old.md\0 D obsolete.md\0");
    assert!(changes.contains("Recommended commit"));
    assert!(suggestion.contains("R new.md"));
    assert!(suggestion.contains("D obsolete.md"));
}
