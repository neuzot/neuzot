use super::repositories;
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "drawer-git-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        Self(root)
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("/usr/bin/git")
            .current_dir(&self.0)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .args([
                "--literal-pathspecs",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), data).unwrap();
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn git_finds_home_and_direct_worktrees_and_refreshes_without_new_commits() {
    let home = Sandbox::new();
    home.git(&["init", "-q", "--bare", "git"]);
    home.git(&["init", "-q", "--separate-git-dir=meta", "Projects/b"]);
    home.git(&["init", "-q", "Projects/a"]);
    home.git(&["init", "-q", "Projects/other/nested"]);
    home.git(&["-C", "Projects/a", "commit", "--allow-empty", "-qm", "base"]);
    home.git(&[
        "-C",
        "Projects/a",
        "worktree",
        "add",
        "-q",
        "-b",
        "linked",
        "../linked",
    ]);
    let repos = repositories(&home.0);
    assert_eq!(
        repos.iter().map(|r| r.name.as_deref()).collect::<Vec<_>>(),
        [None, Some("a"), Some("b"), Some("linked")]
    );
    assert!(repos.iter().all(|r| r.changes == Some(0)));
    assert_eq!(repos[0].git_dir, "git");
    assert_eq!(repos[3].branch.as_deref(), Some("linked"));
    home.write("new", "untracked at home");
    home.write("Projects/b/new", "new");
    home.write("Projects/linked/new", "other");
    let repos = repositories(&home.0);
    assert_eq!(repos[0].changes, Some(0));
    for repo in &repos[2..] {
        assert_eq!(repo.changes, Some(1));
        assert_eq!(repo.files[0].path, Path::new("new"));
        assert_eq!(repo.files[0].xy, *b"??");
    }
    assert_ne!(repos[2].root, repos[3].root);
}

#[test]
fn git_prefers_xdg_bare_home_repo_over_legacy_home_git() {
    let home = Sandbox::new();
    home.git(&["init", "-q", "--bare", ".local/share/git"]);
    let repos = repositories(&home.0);
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].name, None);
    assert_eq!(repos[0].git_dir, ".local/share/git");
    assert_eq!(repos[0].changes, Some(0));

    home.git(&["init", "-q", "--bare", "git"]);
    let repos = repositories(&home.0);
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].git_dir, ".local/share/git");
}
