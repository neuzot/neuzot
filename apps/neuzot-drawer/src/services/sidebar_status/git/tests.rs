use super::*;
use crate::services::sidebar_status::repositories;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, symlink},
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

    fn project() -> Self {
        let repo = Self::new();
        repo.git(&["init", "-q", "-b", "topic"]);
        repo
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        Command::new("/usr/bin/git")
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
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }

    fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "fixture"]);
        self.git(&["rev-parse", "--short", "HEAD"])
    }

    fn sample(&self) -> Repository {
        repository(&self.0, ".git", Some("sample".into()))
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(diff: Diff) -> String {
    let Diff::Text(text) = diff else {
        panic!("expected a text patch, got {diff:?}");
    };
    text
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

#[test]
fn git_counts_paths_once_and_uses_the_current_upstream() {
    let data = b"# branch.oid 123abcd\0# branch.head topic\0# branch.upstream team/release\0# branch.ab +12 -3\0\
                 1 MM N... 100644 100644 100644 a b  tracked\0\
                 2 RM N... 100644 100644 100644 a b R100 new\0? old\0\
                 u UU N... 100644 100644 100644 100644 a b c conflict\0\
                 ? folder/new\nfile\xff\0! ignored\0";
    let repo = parse_git(data).unwrap();
    assert_eq!(repo.changes, Some(4));
    assert_eq!(
        repo.tracking,
        Tracking::Tracked {
            ahead: 12,
            behind: 3
        }
    );
    assert_eq!(repo.upstream.as_deref(), Some("team/release"));
    assert_eq!(repo.head.as_deref(), Some("123abcd"));
    assert_eq!(repo.files[0].path, Path::new(" tracked"));
    assert_eq!(repo.files[0].xy, *b"MM");
    assert_eq!(repo.files[1].old_path.as_deref(), Some(Path::new("? old")));
    assert_eq!(repo.files[1].xy, *b"RM");
    assert!(repo.files[2].conflict);
    assert_eq!(repo.files[2].xy, *b"UU");
    assert_eq!(
        repo.files[3].path.as_os_str().as_bytes(),
        b"folder/new\nfile\xff"
    );
}

#[test]
fn git_distinguishes_unset_upstream_from_missing_counts() {
    let project = Sandbox::project();
    project.write("new", "initial\n");
    project.git(&["add", "new"]);
    let first = project.sample();
    assert_eq!(first.head.as_deref(), Some("(initial)"));
    assert_eq!(first.tracking, Tracking::Unset);
    assert!(text(preview(&first, Scope::Staged, Path::new("new"), None)).contains("+initial"));
    project.commit();
    assert_eq!(project.sample().tracking, Tracking::Unset);
    project.git(&["branch", "team/release"]);
    project.git(&["branch", "--set-upstream-to=team/release"]);
    assert_eq!(
        project.sample().tracking,
        Tracking::Tracked {
            ahead: 0,
            behind: 0
        }
    );
    project.write("new", "temporary\n");
    project.commit();
    project.write("new", "initial\n");
    project.commit();
    assert_eq!(changes(&project.sample(), false, &|| true), Some(vec![]));
    project.git(&["branch", "-d", "team/release"]);
    project.write("new", "still local\n");
    let missing = project.sample();
    assert_eq!(missing.tracking, Tracking::Unknown);
    assert!(missing.upstream.is_some());
    assert_eq!(missing.changes, Some(1));
    assert!(changes(&missing, false, &|| true).is_none());
    assert!(
        text(preview(&missing, Scope::Worktree, Path::new("new"), None)).contains("+still local")
    );
    let failed = repository(&project.0, "absent", None);
    assert_eq!(failed.changes, None);
    assert_eq!(failed.tracking, Tracking::Unknown);
}

#[test]
fn git_unmerged_paths_keep_the_conflict_and_combined_patch() {
    let project = Sandbox::project();
    project.write("conflict", "base\n");
    project.commit();
    project.git(&["checkout", "-qb", "other"]);
    project.write("conflict", "theirs\n");
    project.commit();
    project.git(&["checkout", "-q", "topic"]);
    project.write("conflict", "ours\n");
    project.commit();
    assert_eq!(
        project.run(&["merge", "--no-edit", "other"]).status.code(),
        Some(1)
    );
    let repo = project.sample();
    assert_eq!(repo.changes, Some(1));
    assert!(repo.files[0].conflict);
    assert_eq!(repo.files[0].xy, *b"UU");
    let patch = text(preview(&repo, Scope::Worktree, Path::new("conflict"), None));
    assert!(patch.contains("ours") && patch.contains("theirs"));
}

#[test]
fn git_lists_net_paths_in_each_direction_and_previews_only_the_selected_scope() {
    let project = Sandbox::project();
    project.write(".gitignore", "*.tmp\n");
    project.write("tracked.tmp", "tracked\n");
    project.git(&["add", "-f", "tracked.tmp"]);
    project.write("*", "base\n");
    project.write("이전 이름\n", "old\nsecond\nthird\nfourth\n");
    project.write("gone", "removed upstream later\n");
    project.write("undo", "original\n");
    project.write("local-old", "local rename\n");
    project.write("delete", "local deletion\n");
    project.commit();
    project.git(&["checkout", "-qb", "team/release"]);
    project.write("incoming", "only incoming\n");
    project.commit();
    project.git(&["checkout", "-q", "topic"]);
    project.git(&["branch", "--set-upstream-to=team/release"]);

    project.write("*", "outgoing\n");
    project.write("이전 이름\n", "new\nsecond\nthird\nfourth\n");
    project.write("undo", "temporary\n");
    let first = project.commit();
    project.git(&["mv", "이전 이름\n", "deadbeef"]);
    fs::remove_file(project.0.join("gone")).unwrap();
    project.write("undo", "original\n");
    let second = project.commit();

    project.git(&["mv", "local-old", "새 이름"]);
    project.write("*", "staged\n");
    project.git(&["add", "--", "*"]);
    project.write("*", "working\n");
    fs::remove_file(project.0.join("delete")).unwrap();
    project.write("tracked.tmp", "changed despite ignore\n");
    project.write("ignored.tmp", "ignored\n");
    project.write("untracked", "untracked\n");

    let before = project.git(&["status", "--porcelain=v2", "-z", "-uall"]);
    let index = project.git(&["ls-files", "--stage", "-z"]);
    let repo = project.sample();
    assert_eq!(
        repo.tracking,
        Tracking::Tracked {
            ahead: 2,
            behind: 1
        }
    );
    assert_eq!(repo.changes, Some(5));
    let local = |name: &str| {
        repo.files
            .iter()
            .find(|f| f.path == Path::new(name))
            .unwrap()
    };
    assert_eq!(local("*").xy, *b"MM");
    assert_eq!(local("delete").xy, *b".D");
    assert_eq!(local("tracked.tmp").xy, *b".M");
    assert_eq!(local("untracked").xy, *b"??");
    let renamed = local("새 이름");
    assert_eq!(renamed.old_path.as_deref(), Some(Path::new("local-old")));
    assert!(
        text(preview(
            &repo,
            Scope::Staged,
            &renamed.path,
            renamed.old_path.as_deref()
        ))
        .contains("rename from")
    );
    assert_eq!(
        preview(&repo, Scope::Worktree, Path::new("untracked"), None),
        Diff::Untracked
    );

    assert!(changes(&repo, false, &|| false).is_none());
    let outgoing = changes(&repo, false, &|| true).unwrap();
    assert_eq!(outgoing.len(), 3);
    let both = outgoing
        .iter()
        .filter(|f| repo.files.iter().any(|local| local.path == f.path))
        .count();
    assert_eq!(both, 1);
    assert_eq!(repo.files.len() + outgoing.len() - both, 7);
    let remote = |name: &str| outgoing.iter().find(|f| f.path == Path::new(name)).unwrap();
    assert_eq!(remote("*").commits, [first.clone()]);
    assert_eq!(remote("gone").kind, b'D');
    let rename = remote("deadbeef");
    assert_eq!(rename.kind, b'R');
    assert_eq!(rename.old_path.as_deref(), Some(Path::new("이전 이름\n")));
    assert_eq!(rename.commits, [second, first]);
    assert!(
        text(preview(
            &repo,
            Scope::Outgoing,
            &rename.path,
            rename.old_path.as_deref()
        ))
        .contains("rename from")
    );
    let incoming = changes(&repo, true, &|| true).unwrap();
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].path, Path::new("incoming"));
    assert!(
        text(preview(&repo, Scope::Incoming, &incoming[0].path, None)).contains("+only incoming")
    );
    for (scope, lines) in [
        (Scope::Worktree, "-staged\n+working"),
        (Scope::Staged, "-outgoing\n+staged"),
        (Scope::Outgoing, "-base\n+outgoing"),
    ] {
        let patch = text(preview(&repo, scope, Path::new("*"), None));
        assert!(patch.contains(lines));
        assert_eq!(patch.matches("diff --git").count(), 1);
    }
    assert_eq!(
        project.git(&["status", "--porcelain=v2", "-z", "-uall"]),
        before
    );
    assert_eq!(project.git(&["ls-files", "--stage", "-z"]), index);
}

#[test]
fn git_keeps_a_staged_deletion_visible_if_an_untracked_file_replaces_it() {
    let project = Sandbox::project();
    project.write("same", "tracked\n");
    project.commit();
    fs::remove_file(project.0.join("same")).unwrap();
    project.git(&["add", "-A"]);
    project.write("same", "new file\n");
    let repo = project.sample();
    assert_eq!(repo.changes, Some(1));
    assert_eq!(repo.files[0].xy, *b"D.");
    let patch = text(preview(&repo, Scope::Staged, Path::new("same"), None));
    assert!(patch.contains("-tracked"));
    assert!(!patch.contains("new file"));
}

#[test]
fn git_preview_bounds_output_and_ignores_external_drivers_and_link_targets() {
    let project = Sandbox::project();
    project.write(".gitattributes", "plain diff=blocked\n");
    project.git(&["config", "diff.blocked.command", "/usr/bin/false"]);
    project.git(&["config", "diff.blocked.textconv", "/usr/bin/false"]);
    for file in ["plain", "binary", "big", "link"] {
        project.write(file, "before\n");
    }
    project.commit();
    project.write("plain", "after\n");
    project.write("binary", b"data\0more");
    project.write("big", "x".repeat(128 * 1024));
    fs::remove_file(project.0.join("link")).unwrap();
    let outside = Sandbox::new();
    outside.write("target", "never show this\n");
    symlink(outside.0.join("target"), project.0.join("link")).unwrap();
    let repo = project.sample();
    let patch = |name: &str| preview(&repo, Scope::Worktree, Path::new(name), None);
    assert_eq!(patch("binary"), Diff::Binary);
    assert_eq!(patch("big"), Diff::TooLarge);
    assert!(text(patch("plain")).contains("+after"));
    assert!(!text(patch("link")).contains("never show this"));
    assert_eq!(patch("../target"), Diff::Unavailable);
}
