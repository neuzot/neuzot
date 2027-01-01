use neuzot_explorer_core::files::{Change, Directory, Error};
use neuzot_file_system::git::{self, Diff, Filter, ReadSession, ReadUpdate, Scope};
use neuzot_memo_core::storage;
use std::{ffi::OsStr, fs, io, process::Command};
use tempfile::tempdir;

#[test]
fn memo_preserves_the_saved_note_and_both_conflicting_edits() -> io::Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let name = OsStr::new("note.txt");
    let created = storage::save(root, name, None, "base")?;
    assert!(!created.recovered);
    let saved = storage::save(root, name, Some("base"), "latest")?;
    assert!(!saved.recovered);
    assert_eq!(saved.name.as_os_str(), name);

    let copy = storage::save(root, name, Some("base"), "stale edit")?;
    assert!(copy.recovered);
    let draft = storage::save(root, name, Some("base"), "unsent draft")?;
    assert!(draft.recovered);
    assert_ne!(copy.name, draft.name);
    assert_eq!(storage::read_text(&root.join(name))?, "latest");
    assert_eq!(storage::read_text(&root.join(copy.name))?, "stale edit");
    assert_eq!(storage::read_text(&root.join(draft.name))?, "unsent draft");
    Ok(())
}

#[test]
fn explorer_never_replaces_a_target_created_after_listing() -> io::Result<()> {
    let dir = tempdir()?;
    let source = dir.path().join("source");
    let target = dir.path().join("target");
    fs::write(&source, "original")?;
    let (directory, mut entries) = Directory::read(dir.path()).unwrap();
    fs::write(&target, "concurrent")?;

    for change in [
        Change::NewFile("target".into()),
        Change::Rename(entries.pop().unwrap(), "target".into()),
    ] {
        assert_eq!(
            directory.apply(&change),
            Err(Error::Io(io::ErrorKind::AlreadyExists))
        );
        assert_eq!(fs::read_to_string(&source)?, "original");
        assert_eq!(fs::read_to_string(&target)?, "concurrent");
    }
    Ok(())
}

#[test]
fn git_previews_are_read_only_and_ignore_cancelled_generations() -> io::Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let setup = |args: &[&str]| -> io::Result<()> {
        let result = Command::new("/usr/bin/git")
            .current_dir(root)
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(args)
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(())
    };
    setup(&["init", "--template="])?;
    let file = root.join("example");
    fs::write(&file, "staged\n")?;
    setup(&["add", "--", "example"])?;
    fs::write(&file, "worktree\n")?;
    let index = fs::read(root.join(".git/index"))?;
    let head = fs::read(root.join(".git/HEAD"))?;

    let repos = git::repositories(root);
    let mut session = ReadSession::default();
    let files = session.search(&repos, None, Filter::Local, false, "");
    assert_eq!(files.rows.len(), 1);
    let schedule = |session: &mut ReadSession| {
        let mut queued = None;
        let preview = Some((&files.rows[0], Scope::Worktree));
        session
            .schedule(&repos, None, Filter::Local, preview, |job| {
                queued = Some(job);
                true
            })
            .unwrap();
        queued.expect("preview must be queued")
    };
    let cancelled = schedule(&mut session);
    session.cancel();
    assert!(cancelled.execute().is_none());
    let (old_token, late) = schedule(&mut session).execute().unwrap();
    session.cancel();
    let current = schedule(&mut session);
    assert!(session.receive(old_token, late).is_none());
    let (token, answer) = current.execute().unwrap();
    assert!(matches!(
        session.receive(token, answer),
        Some(ReadUpdate::Preview(Diff::Text(patch)))
            if patch.contains("-staged\n+worktree")
    ));
    assert_eq!(fs::read(root.join(".git/index"))?, index);
    assert_eq!(fs::read(root.join(".git/HEAD"))?, head);
    assert_eq!(fs::read_to_string(file)?, "worktree\n");
    Ok(())
}
