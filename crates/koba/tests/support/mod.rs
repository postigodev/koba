use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Start with committed files, then use write and git to arrange each scenario.
/// Both Git and Koba (including its Git subprocesses) get the same isolation.
pub struct Repo(PathBuf);

#[derive(Debug, PartialEq, Eq)]
pub struct State {
    pub status: String,
    pub index: String,
    pub history: String,
    files: Vec<(String, Vec<u8>)>,
}

impl Repo {
    pub fn new(paths: &[&str]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "koba-plan-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        repo.git(&["init", "--template=", "-b", "main"]);
        repo.git(&["config", "user.name", "Koba Test"]);
        repo.git(&["config", "user.email", "test@example.invalid"]);
        for path in paths {
            repo.write(path, &format!("baseline {path}\n"));
            repo.git(&["add", "--", path]);
        }
        repo.git(&["commit", "-m", "baseline"]);
        repo
    }

    pub fn remove(&self, path: &str) {
        fs::remove_file(self.0.join(path)).unwrap();
    }

    pub fn write(&self, path: &str, contents: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }

    fn run(&self, program: &str, args: &[&str]) -> String {
        let mut cmd = Command::new(program);
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        let output = cmd
            .current_dir(&self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.0.join(".git/empty-global"))
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    pub fn git(&self, args: &[&str]) -> String {
        self.run("git", args)
    }

    pub fn koba(&self, args: &[&str]) -> String {
        self.run(env!("CARGO_BIN_EXE_koba"), args)
    }

    /// Capture file bytes too: porcelain alone misses edits to already dirty files.
    pub fn state(&self) -> State {
        let status = self.git(&["status", "--porcelain=v1", "-z", "-uall"]);
        let files = self
            .git(&[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .split_terminator('\0')
            .filter(|name| self.0.join(name).is_file())
            .map(|name| (name.to_owned(), fs::read(self.0.join(name)).unwrap()))
            .collect();
        State {
            status,
            index: self.git(&["ls-files", "--stage", "-z"]),
            history: self.git(&["rev-list", "HEAD"]),
            files,
        }
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
