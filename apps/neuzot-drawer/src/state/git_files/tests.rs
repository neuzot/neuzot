use super::*;
use crate::config::UiLanguage::{En, Ko};

fn project(name: &str, paths: &[(&str, [u8; 2])]) -> Repository {
    Repository {
        name: Some(name.into()),
        root: Path::new("/work").join(name),
        changes: Some(paths.len()),
        tracking: Tracking::Unset,
        files: paths
            .iter()
            .map(|(path, xy)| LocalFile {
                path: path.into(),
                old_path: None,
                xy: *xy,
                conflict: false,
            })
            .collect(),
        ..Repository::default()
    }
}

fn changed(path: &str) -> Change {
    Change {
        path: path.into(),
        old_path: None,
        kind: b'M',
        commits: vec!["cafe123".into()],
    }
}

fn request(view: &mut GitView, repos: &[Repository]) -> Job {
    let mut job = None;
    view.schedule(repos, |item| {
        job = Some(item);
        true
    });
    job.expect("visible request")
}

#[test]
fn union_is_per_repository_and_search_and_copy_follow_the_displayed_order() {
    let mut app = project(
        "a",
        &[("둘 다.rs", *b"MM"), ("old", *b".D"), ("new", *b"??")],
    );
    app.tracking = Tracking::Tracked {
        ahead: 4,
        behind: 1,
    };
    let repos = [app, project("b", &[("둘 다.rs", *b".M"), ("x", *b"A.")])];
    let mut view = GitView::new(&repos, None, false);
    let job = request(&mut view, &repos);
    assert!(matches!(job.request, Request::Compare(false)));
    let changes = ["z", "둘 다.rs", "y"].map(changed);
    assert!(view.receive(
        &repos,
        job.token,
        Answer::Changes(0, false, Some(changes.into()))
    ));
    assert_eq!(&view.counts[..4], &[Some(7), Some(5), Some(3), Some(1)]);
    assert_eq!(view.rows[0].local_label(Ko), Some("부분 스테이징"));
    let (id, paths) = view.apply(&repos, Action::CopyAll).unwrap();
    assert_eq!(
        paths,
        "/work/a/둘 다.rs\n/work/a/new\n/work/a/old\n/work/b/x\n/work/b/둘 다.rs\n/work/a/y\n/work/a/z"
    );
    assert!(view.notice(En).is_none());
    assert!(view.copied(id, true));
    assert!(view.notice(Ko).unwrap().contains("7개"));
    let stale = Action::Copy(view.revision, 0);
    view.apply(&repos, Action::Untracked);
    assert_eq!(view.rows.len(), 6);
    assert_eq!(repos[0].changes, Some(3));
    assert!(view.apply(&repos, stale).is_none());
    view.apply(&repos, Action::Search);
    view.input.insert_text("둘 CAFE");
    view.sync_search(&repos, "");
    assert_eq!(view.rows.len(), 1);
    view.apply(&repos, Action::Filter(Filter::Both));
    assert_eq!(
        view.apply(&repos, Action::CopyAll).unwrap().1,
        "/work/a/둘 다.rs"
    );
    view.apply(&repos, Action::Reset);
    assert_eq!(view.rows.len(), 7);
    view.schedule(&repos, |_| panic!("filter must reuse the comparison"));
    view.apply(&repos, Action::Filter(Filter::Incoming));
    let job = request(&mut view, &repos);
    assert!(matches!(job.request, Request::Compare(true)));
    view.receive(
        &repos,
        job.token,
        Answer::Changes(0, true, Some(vec![changed("remote")])),
    );
    assert_eq!(view.counts[4], Some(1));
    assert_eq!(
        view.apply(&repos, Action::CopyAll).unwrap().1,
        "/work/a/remote"
    );
    assert!(view.rows[0].local.is_none());
}

#[test]
fn switching_or_closing_discards_pending_work_and_unavailable_is_not_zero() {
    let mut a = project("a", &[]);
    a.tracking = Tracking::Tracked {
        ahead: 2,
        behind: 0,
    };
    let repos = [a, project("b", &[("file", *b"??")])];
    let mut view = GitView::new(&repos, Some(0), false);
    let old = request(&mut view, &repos);
    view.apply(&repos, Action::Repository(Some(1)));
    assert!(old.token.upgrade().is_none());
    assert!(!view.receive(
        &repos,
        old.token,
        Answer::Changes(0, false, Some(vec![changed("wrong")]))
    ));
    assert_eq!(&view.counts[..4], &[Some(1), Some(1), None, None]);
    assert!(view.note(&repos, En).contains("No upstream"));
    view.apply(&repos, Action::File(view.revision, 0));
    assert_eq!(view.preview.as_ref().unwrap().diff, Some(Diff::Untracked));
    view.schedule(&repos, |_| panic!("never read an untracked file"));
    assert!(view.back());
    view.apply(&repos, Action::Reset);
    let in_flight = request(&mut view, &repos);
    drop(view);
    assert!(in_flight.token.upgrade().is_none());
}

#[test]
fn preview_loads_only_the_chosen_scope_and_follows_uncommitted_updates() {
    let mut repo = project("a", &[("renamed", *b"RM")]);
    Arc::make_mut(&mut repo.files)[0].old_path = Some("old".into());
    let repos = [repo];
    let mut view = GitView::new(&repos, Some(0), false);
    view.apply(&repos, Action::File(view.revision, 0));
    let worktree = request(&mut view, &repos);
    assert!(
        matches!(worktree.request, Request::Preview(Scope::Worktree, path, None) if path == Path::new("renamed"))
    );
    view.apply(&repos, Action::Scope(Scope::Staged));
    assert!(worktree.token.upgrade().is_none());
    let staged = request(&mut view, &repos);
    assert!(
        matches!(staged.request, Request::Preview(Scope::Staged, path, Some(old))
        if path == Path::new("renamed") && old == Path::new("old"))
    );
    assert!(view.receive(
        &repos,
        staged.token,
        Answer::Preview(Diff::Text("diff".into()))
    ));
    view.schedule(&repos, |_| panic!("diff was already loaded"));
    let updated = [project("a", &[("changed", *b".M")])];
    view.refresh(&repos, &updated);
    assert!(view.preview.is_none());
    assert_eq!(
        view.apply(&updated, Action::CopyAll).unwrap().1,
        "/work/a/changed"
    );
}

#[test]
fn local_paths_stay_visible_if_outgoing_fails_or_branch_is_unborn() {
    let mut a = project("a", &[("tracked", *b"R.")]);
    a.tracking = Tracking::Tracked {
        ahead: 1,
        behind: 0,
    };
    let mut repos = [a];
    let mut view = GitView::new(&repos, None, false);
    let job = request(&mut view, &repos);
    view.receive(&repos, job.token, Answer::Changes(0, false, None));
    assert_eq!(view.counts, [Some(1), Some(1), None, None, Some(0)]);
    assert!(view.note(&repos, Ko).contains("비교 실패"));
    repos[0].tracking = Tracking::Unknown;
    repos[0].upstream = Some("team/missing".into());
    let view = GitView::new(&repos, Some(0), false);
    assert!(view.note(&repos, En).contains("Missing upstream"));
    repos[0].head = Some("(initial)".into());
    repos[0].name = None;
    let view = GitView::new(&repos, None, false);
    assert!(view.note(&repos, Ko).contains("첫 커밋 전"));
    assert!(view.note(&repos, Ko).contains("추적 파일만"));
}

#[test]
fn an_untracked_replacement_does_not_mask_an_outgoing_deletion() {
    let mut repo = project("repo", &[("again", *b"??")]);
    repo.tracking = Tracking::Tracked {
        ahead: 1,
        behind: 0,
    };
    let repos = [repo];
    let mut view = GitView::new(&repos, None, false);
    let compare = request(&mut view, &repos);
    let deletion = Change {
        kind: b'D',
        ..changed("again")
    };
    view.receive(
        &repos,
        compare.token,
        Answer::Changes(0, false, Some(vec![deletion])),
    );
    view.apply(&repos, Action::Filter(Filter::Outgoing));
    view.apply(&repos, Action::File(view.revision, 0));
    let job = request(&mut view, &repos);
    assert!(matches!(job.request, Request::Preview(Scope::Outgoing, ..)));
    view.apply(&repos, Action::Scope(Scope::Worktree));
    assert_eq!(view.preview.as_ref().unwrap().diff, Some(Diff::Untracked));
    view.refresh(&repos, &repos);
    view.schedule(&repos, |_| {
        panic!("untracked contents must not be requested")
    });
}

#[test]
fn opening_incoming_first_does_not_report_the_local_subset_as_the_union() {
    let mut app = project("app", &[("local", *b"MM")]);
    app.tracking = Tracking::Tracked {
        ahead: 1,
        behind: 1,
    };
    let repos = [app];
    let mut view = GitView::new(&repos, Some(0), true);
    let incoming = request(&mut view, &repos);
    assert!(matches!(incoming.request, Request::Compare(true)));
    view.receive(
        &repos,
        incoming.token,
        Answer::Changes(0, true, Some(vec![changed("incoming")])),
    );
    assert_eq!(view.counts, [None, Some(1), None, None, Some(1)]);
    view.schedule(&repos, |_| panic!("incoming must not fetch outgoing paths"));
    view.apply(&repos, Action::Filter(Filter::All));
    assert!(view.apply(&repos, Action::CopyAll).is_none());
    let pending = request(&mut view, &repos);
    view.receive(
        &repos,
        pending.token,
        Answer::Changes(0, false, Some(vec![changed("pushed")])),
    );
    assert_eq!(view.counts, [Some(2), Some(1), Some(1), Some(0), Some(1)]);
    assert_eq!(
        view.apply(&repos, Action::CopyAll).unwrap().1,
        "/work/app/local\n/work/app/pushed"
    );
}
