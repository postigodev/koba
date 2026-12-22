mod transaction;

use crate::{
    analysis::{self, WorkingTreeFile},
    commit_message::{CommitMessageGenerator, Heuristic},
    config, executor,
    run_checks::{checks_for_stage, Stage},
};
use std::io::{self, Write};
use transaction::{Repository, Snapshot};

fn prompt(label: &str) -> Result<Option<String>, String> {
    print!("{label} ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Ok(None);
    }
    Ok(Some(line.trim().to_owned()))
}

fn preview(message: &str, files: &[&WorkingTreeFile]) {
    println!("  {message}");
    for file in files {
        if let Some(old) = &file.old_path {
            println!("  R  {old} -> {}", file.path);
        } else {
            println!("  {:2} {}", file.short_status(), file.path);
        }
    }
}

enum Decision {
    Skip,
    Quit,
    Approved(String),
}

fn review(
    repo: &Repository,
    snapshot: &Snapshot,
    files: &[&WorkingTreeFile],
    mut message: String,
) -> Result<Decision, String> {
    preview(&message, files);
    if files.iter().any(|f| f.staged && f.unstaged) {
        println!("Blocked: partially staged changes. Resolve them in Git before retrying.");
        return match prompt("[s] skip  [q] quit")?.as_deref() {
            Some("s" | "S") => Ok(Decision::Skip),
            _ => Ok(Decision::Quit),
        };
    }

    let config = snapshot
        .config
        .as_deref()
        .map(config::parse)
        .transpose()
        .map_err(|e| format!("invalid koba.yml: {e}"))?;
    let checks = config
        .as_ref()
        .map(|c| checks_for_stage(c, Stage::PreCommit))
        .unwrap_or_default();
    for check in checks {
        println!("  Check: {}", check.command.escape_debug());
    }
    let mut checked = checks.is_empty();
    loop {
        let action = if checked {
            "Create commit?"
        } else {
            "Run checks?"
        };
        let Some(reply) = prompt(&format!("{action} [y] yes  [e] edit  [s] skip  [q] quit"))?
        else {
            return Ok(Decision::Quit);
        };
        match reply.to_ascii_lowercase().as_str() {
            "q" | "quit" => return Ok(Decision::Quit),
            "" | "n" | "no" | "s" | "skip" => return Ok(Decision::Skip),
            "e" | "edit" => {
                let Some(edit) = prompt("Message:")? else {
                    return Ok(Decision::Quit);
                };
                if edit.is_empty() || edit.chars().any(char::is_control) {
                    println!("Enter a nonempty single line. Message unchanged.");
                } else {
                    message = edit;
                }
                preview(&message, files);
            }
            "y" | "yes" if checked => return Ok(Decision::Approved(message)),
            "y" | "yes" => {
                repo.verify(snapshot)?;
                for check in checks {
                    executor::run_noninteractive(&repo.root, &check.command)?;
                }
                repo.verify(snapshot)?;
                println!("Checks passed: {}", checks.len());
                preview(&message, files);
                checked = true;
            }
            _ => println!("Choose y, e, s or q."),
        }
    }
}

pub fn run() -> Result<(), String> {
    let repo = Repository::open()?;
    let mut snapshot = repo.snapshot()?;
    let report = analysis::analyze(&repo.root, snapshot.files.clone());
    if report.is_clean {
        println!("Working tree is clean");
        return Ok(());
    }
    let count = report.commit_plans.len();
    for (i, plan) in report.commit_plans.iter().enumerate() {
        println!("Commit {}/{count}", i + 1);
        let files: Vec<_> = report
            .files
            .iter()
            .filter(|f| plan.files.contains(&f.path))
            .collect();
        let paths: Vec<_> = files
            .iter()
            .flat_map(|f| f.old_path.iter().chain([&f.path]))
            .map(String::as_str)
            .collect();
        let message = match review(&repo, &snapshot, &files, Heuristic.generate(plan))? {
            Decision::Skip => continue,
            Decision::Quit => break,
            Decision::Approved(message) => message,
        };
        let head = repo.commit(&snapshot, &paths, &message)?;
        println!("Created {} {message}", &head[..7]);
        if i + 1 < count {
            let next = repo.snapshot()?;
            let remaining: Vec<_> = snapshot
                .files
                .iter()
                .filter(|f| !plan.files.contains(&f.path))
                .collect();
            if next.head != head
                || next.branch != snapshot.branch
                || !next.files.iter().eq(remaining)
            {
                return Err(
                    "Repository changed after commit. Review remaining changes again.".into(),
                );
            }
            snapshot = next;
        }
    }
    Ok(())
}
