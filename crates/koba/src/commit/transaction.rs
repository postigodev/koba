use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
};

use crate::git_status::{parse_porcelain_z, GitStatusEntry};

pub(super) struct Repository {
    pub root: PathBuf,
    dir: PathBuf,
}

#[derive(PartialEq)]
pub(super) struct Snapshot {
    pub branch: String,
    pub head: String,
    pub files: Vec<GitStatusEntry>,
    pub config: Option<String>,
    index: String,
    contents: String,
    modes: String,
}

fn git(root: &Path, index: Option<&Path>, args: &[&str], paths: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    let output = cmd
        .current_dir(root)
        .args(["--no-optional-locks", "--literal-pathspecs"])
        .args(args)
        .args(paths)
        .output()
        .map_err(|e| format!("git {}: {e}", args[0]))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|_| "Git returned non-UTF-8 data".into())
}

impl Repository {
    pub fn open() -> Result<Self, String> {
        if std::env::var_os("GIT_INDEX_FILE").is_some() {
            return Err("Cannot commit with an alternate Git index".into());
        }
        let info = git(
            Path::new("."),
            None,
            &["rev-parse", "--show-toplevel", "--absolute-git-dir"],
            &[],
        )?;
        let lines: Vec<_> = info.lines().collect();
        let [root, dir] = lines.as_slice() else {
            return Err("Cannot identify the worktree".into());
        };
        Ok(Self {
            root: PathBuf::from(root),
            dir: PathBuf::from(dir),
        })
    }

    fn read(&self, args: &[&str]) -> Result<String, String> {
        git(&self.root, None, args, &[])
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        for marker in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "REBASE_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "BISECT_LOG",
        ] {
            if self.dir.join(marker).exists() {
                return Err(format!("Finish the Git operation first ({marker})"));
            }
        }
        let branch = self
            .read(&["symbolic-ref", "-q", "HEAD"])
            .map_err(|_| "Detached HEAD: switch to a branch first")?;
        let head = self
            .read(&["rev-parse", "--verify", "HEAD"])
            .map_err(|_| "Create the initial commit with Git first")?
            .trim()
            .to_owned();
        let raw = self.read(&[
            "status",
            "--porcelain=v1",
            "-z",
            "-uall",
            "--ignore-submodules=none",
        ])?;
        let files = parse_porcelain_z(raw.as_bytes())?;
        let mut seen = std::collections::HashSet::new();
        let mut present = Vec::new();
        for file in &files {
            if file.index_status == 'U'
                || file.worktree_status == 'U'
                || matches!(file.short_status().as_str(), "AA" | "DD")
            {
                return Err("Resolve Git conflicts first".into());
            }
            if file.old_path.is_some() && file.index_status != 'R' {
                return Err("Review copies or unstaged renames with Git first".into());
            }
            for path in file.old_path.iter().chain([&file.path]) {
                if path.chars().any(char::is_control) || !seen.insert(path) {
                    return Err("Ambiguous or duplicate path. Review with Git first.".into());
                }
                match self.root.join(path).symlink_metadata() {
                    Ok(meta) if meta.is_file() && path == &file.path => present.push(path.as_str()),
                    Err(e)
                        if e.kind() == std::io::ErrorKind::NotFound
                            && (file.deleted || file.old_path.is_some()) => {}
                    _ => return Err(format!("Unsafe path, symlink or submodule: {path}")),
                }
            }
        }
        let contents = if present.is_empty() {
            String::new()
        } else {
            git(
                &self.root,
                None,
                &["hash-object", "--no-filters", "--"],
                &present,
            )?
        };
        let config = match fs::read_to_string(self.root.join("koba.yml")) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("Cannot read koba.yml: {e}")),
        };
        Ok(Snapshot {
            head,
            branch,
            files,
            config,
            contents,
            index: self.read(&["ls-files", "--stage", "-z"])?,
            modes: self.read(&["diff", "--raw", "-z", "--no-ext-diff", "HEAD"])?,
        })
    }

    pub fn verify(&self, before: &Snapshot) -> Result<(), String> {
        if self.snapshot()? != *before {
            return Err("Repository changed since preview. Run koba commit again.".into());
        }
        Ok(())
    }

    // Hold Git's normal index lock. Build the commit from HEAD, and prepare a
    // second index preserving every unrelated staged entry for publication.
    pub fn commit(
        &self,
        before: &Snapshot,
        paths: &[&str],
        message: &str,
    ) -> Result<String, String> {
        if paths.is_empty() {
            return Err("Empty commit plan".into());
        }
        let index = self.dir.join("index");
        let lock = self.dir.join("index.lock");
        File::create_new(&lock).map_err(|e| format!("Cannot lock Git index: {e}"))?;
        let mut guard = IndexLock(Some(lock.clone()));
        self.verify(before)?;
        let private = self.dir.join(format!("koba-index-{}", std::process::id()));
        if private.try_exists().map_err(|e| e.to_string())? {
            return Err("Temporary Git index already exists".into());
        }
        let _cleanup = IndexLock(Some(private.clone()));
        let staged = |args: &[&str], files: &[&str]| git(&self.root, Some(&private), args, files);
        staged(&["read-tree", &before.head], &[])?;
        staged(&["add", "--"], paths)?;
        let changed = staged(
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "-z",
                &before.head,
            ],
            &[],
        )?;
        let actual: std::collections::BTreeSet<_> = changed.split_terminator('\0').collect();
        if actual != paths.iter().copied().collect() {
            return Err("Staged paths differ from preview. Review with Git first.".into());
        }
        let tree = staged(&["write-tree"], &[])?;
        fs::copy(&index, &lock).map_err(|e| format!("Cannot prepare Git index: {e}"))?;
        // Staged deletions and rename sources are already absent from both
        // indexes. Git restore cannot match them. Only update unstaged entries.
        let pending: Vec<_> = before
            .files
            .iter()
            .filter(|f| !f.staged && paths.contains(&f.path.as_str()))
            .map(|f| f.path.as_str())
            .collect();
        if !pending.is_empty() {
            git(
                &self.root,
                Some(&lock),
                &["restore", "--staged", "--source", tree.trim(), "--"],
                &pending,
            )?;
        }
        git(
            &self.root,
            Some(&lock),
            &["diff", "--cached", "--quiet", tree.trim(), "--"],
            paths,
        )
        .map_err(|_| "Prepared commit differs from selected index entries")?;
        self.verify(before)?;
        staged(
            &["commit", "--quiet", "--cleanup=verbatim", "-m", message],
            &[],
        )?;
        let result = self.read(&["rev-parse", "HEAD", "HEAD^{tree}", "HEAD^"])?;
        let mut ids = result.lines();
        let head = ids.next().ok_or("Cannot read new commit")?;
        if ids.next() != Some(tree.trim()) || ids.next() != Some(&before.head) {
            return Err("HEAD changed unexpectedly during commit. Inspect git log and git status before continuing.".into());
        }
        fs::rename(&lock, &index).map_err(|e| {
            format!("Commit {head} created but index update failed: {e}. Inspect git status.")
        })?;
        guard.0 = None;
        Ok(head.to_owned())
    }
}

struct IndexLock(Option<PathBuf>);

impl Drop for IndexLock {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}
