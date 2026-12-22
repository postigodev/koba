//! Test the actual CLI against Git. Never execute preview text.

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

#[test]
fn decline_quit_and_eof_leave_everything_untouched() {
    let repo = Repo::new(&["guide.md"]);
    repo.write("guide.md", "new\n");
    let before = repo.state();
    for input in ["n\n", "q\n", "\n", ""] {
        assert!(repo.review(input, true).contains("guide.md"));
        assert_eq!(repo.state(), before);
    }
}

#[test]
fn approving_one_group_preserves_unrelated_index_and_worktree() {
    let repo = Repo::new(&["guide.md", "other.md"]);
    repo.write("guide.md", "staged\n");
    repo.git(&["add", "--", "guide.md"]);
    repo.write("other.md", "unstaged\n");
    repo.write("crates/koba/src/hooks.rs", "// approved\n");
    let output = repo.review("e\nfeat: new hooks\ny\ns\n", true);
    assert!(output.contains("feat: new hooks"));
    assert_eq!(
        repo.git(&["log", "-1", "--format=%s"]).trim(),
        "feat: new hooks"
    );
    assert_eq!(
        repo.git(&["diff", "--name-only", "HEAD^", "HEAD"]).trim(),
        "crates/koba/src/hooks.rs"
    );
    assert_eq!(repo.git(&["show", ":guide.md"]), "staged\n");
    assert_eq!(repo.state().status, "M  guide.md\0 M other.md\0");
}

#[test]
fn approvals_create_separate_commits_with_literal_paths() {
    let repo = Repo::new(&["guide [1].md"]);
    repo.write("guide [1].md", "updated\n");
    repo.write("crates/koba/src/hooks.rs", "// new\n");
    repo.review("y\ny\n", true);
    assert_eq!(repo.state().history.lines().count(), 3);
    assert_eq!(
        repo.git(&["diff", "--name-only", "HEAD^^", "HEAD^"]).trim(),
        "crates/koba/src/hooks.rs"
    );
    assert_eq!(
        repo.git(&["diff", "--name-only", "HEAD^", "HEAD"]).trim(),
        "guide [1].md"
    );
    assert!(repo.state().status.is_empty());
}

#[test]
fn failed_pre_commit_check_stops_before_staging() {
    let repo = Repo::new(&["koba.yml", "guide.md"]);
    repo.write(
        "koba.yml",
        "checks:\n  preCommit:\n    - git rev-parse --verify refs/heads/missing\n",
    );
    repo.git(&["commit", "-am", "configure checks"]);
    repo.write("guide.md", "updated\n");
    let before = repo.state();
    assert!(repo
        .review("y\ny\n", false)
        .contains("check command failed"));
    assert_eq!(repo.state(), before);
}

#[test]
fn partially_staged_group_can_be_skipped_without_losing_either_version() {
    let path = "crates/koba/src/hooks.rs";
    let repo = Repo::new(&[path]);
    repo.write(path, "// staged\n");
    repo.git(&["add", "--", path]);
    repo.write(path, "// unstaged\n");
    repo.write("guide.md", "approved\n");
    let output = repo.review("s\ny\n", true);
    assert!(output.contains("partially staged"));
    assert_eq!(
        repo.git(&["show", ":crates/koba/src/hooks.rs"]),
        "// staged\n"
    );
    assert!(repo.git(&["diff"]).contains("+// unstaged"));
    assert_eq!(repo.state().status, "MM crates/koba/src/hooks.rs\0");
    assert_eq!(
        repo.git(&["diff", "--name-only", "HEAD^", "HEAD"]).trim(),
        "guide.md"
    );
}

#[test]
fn rename_and_deletions_commit_both_sides() {
    let repo = Repo::new(&["old.md", "gone.md", "removed.md"]);
    repo.git(&["mv", "old.md", "new name.md"]);
    repo.git(&["rm", "--", "gone.md"]);
    repo.remove("removed.md");
    let output = repo.review("y\n", true);
    assert!(output.contains("old.md -> new name.md"));
    assert_eq!(
        repo.git(&["ls-tree", "--name-only", "HEAD"]).trim(),
        "new name.md"
    );
    assert!(repo.state().status.is_empty());
}

#[test]
fn successful_check_cannot_substitute_new_contents_with_the_same_status() {
    let repo = Repo::new(&["guide.md", "koba.yml"]);
    repo.write(
        "koba.yml",
        "checks:\n  preCommit:\n    - echo replaced > guide.md\n",
    );
    repo.git(&["commit", "-am", "configure"]);
    repo.write("guide.md", "approved\n");
    let before = repo.state();
    assert!(repo
        .review("y\ny\n", false)
        .contains("changed since preview"));
    let after = repo.state();
    assert_eq!(before.history, after.history);
    assert_eq!(before.index, after.index);
    assert_eq!(before.status, after.status);
    assert!(repo.git(&["diff"]).contains("+replaced"));
}

#[test]
fn configured_checks_need_separate_approval_and_exclude_pre_push() {
    let repo = Repo::new(&["guide.md", "koba.yml"]);
    repo.write(
        "koba.yml",
        "checks:\n  preCommit:\n    - git rev-parse --verify HEAD\n  prePush:\n    - exit 1\n",
    );
    repo.git(&["commit", "-am", "configure"]);
    repo.write("guide.md", "updated\n");
    let before = repo.state();
    assert!(repo.review("y\nn\n", true).contains("Checks passed: 1"));
    assert_eq!(repo.state(), before);
    repo.review("y\ny\n", true);
    assert!(repo.state().status.is_empty());
}

#[test]
fn rejected_commit_preserves_original_index_and_stops_later_groups() {
    let repo = Repo::new(&["guide.md"]);
    repo.write("guide.md", "staged\n");
    repo.git(&["add", "--", "guide.md"]);
    repo.write("crates/koba/src/hooks.rs", "// first\n");
    repo.git(&["config", "user.name", ""]);
    let before = repo.state();
    let output = repo.review("y\ny\n", false);
    assert!(output.contains("git commit failed"), "{output}");
    assert!(!output.contains("Commit 2/2"));
    assert_eq!(repo.state(), before);
    repo.git(&["config", "user.name", "Test"]);
    repo.git(&["add", "--", "guide.md"]);
}

#[test]
fn detached_head_and_in_progress_merge_are_refused() {
    let repo = Repo::new(&["guide.md"]);
    repo.git(&["switch", "--detach"]);
    repo.write("guide.md", "changed\n");
    let before = repo.state();
    assert!(repo.review("y\n", false).contains("Detached HEAD"));
    repo.git(&["switch", "main"]);
    repo.write(".git/MERGE_HEAD", &repo.git(&["rev-parse", "HEAD"]));
    assert!(repo.review("y\n", false).contains("MERGE_HEAD"));
    assert_eq!(repo.state(), before);
}
