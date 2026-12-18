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

#[test]
fn diff_drag_maps_display_rows_to_original_text_in_both_directions() {
    let mut text = selection::PreviewText::default();
    let diff = "+가\tbcd\r\n\n-🙂\n";
    let hit = |_: String, _: f32, _: f32, dx: f32| dx as usize;
    text.layout("", diff, [10., 20., 100., 10.], 8.);
    let second = diff.find("cd").unwrap();
    let last = diff.find('-').unwrap();
    for row in [
        0..second,
        second..second + 2,
        last - 1..last - 1,
        last..diff.len() - 1,
    ] {
        text.push_row(row);
    }
    assert!(!text.point(10., 19., true, false, hit));
    for (from, to) in [((11., 22.), (15., 52.)), ((15., 52.), (11., 22.))] {
        assert!(text.point(from.0, from.1, true, false, hit));
        assert!(text.is_dragging());
        assert!(text.point(to.0, to.1, false, false, hit));
        assert!(text.end_drag());
        assert!(!text.point(11., 22., false, false, hit));
        assert_eq!(text.selected(), Some("가\tbcd\r\n\n-🙂"));
        assert_eq!(text.highlight(&(0..second)), Some(1..9));
        assert_eq!(text.highlight(&(second..second + 2)), Some(0..2));
    }
    assert!(text.point(14., 22., true, false, hit));
    assert!(text.selected().is_none());
    assert!(text.point(18., 22., false, false, hit));
    assert_eq!(text.selected(), Some("\t"));
    text.end_drag();
    assert!(text.point(14., 22., true, false, hit));
    text.end_drag();
    assert!(text.point(12., 32., true, true, hit));
    assert_eq!(text.selected(), Some("\tbcd"));
}

#[test]
fn whole_patch_survives_scroll_and_identical_refresh_but_not_changed_diff_or_scope() {
    let repos = [project("a", &[("test", *b"MM")])];
    let mut view = GitView::new(&repos, Some(0), false);
    view.apply(&repos, Action::File(view.revision, 0));
    let load = |view: &mut GitView, diff: &str| {
        view.refresh(&repos, &repos);
        let job = request(view, &repos);
        assert!(view.receive(&repos, job.token, Answer::Preview(Diff::Text(diff.into()))));
    };
    let select = |view: &GitView, diff: &str| {
        let mut text = view.preview.as_ref().unwrap().text.borrow_mut();
        text.layout("path\n\n", diff, [0., 0., 100., 12.], 10.);
        text.select_patch();
        text.layout("path\n\n", diff, [0., 0., 90., 14.], 12.);
    };
    let patch = "+one\n+two\n";
    load(&mut view, patch);
    select(&view, patch);
    view.apply(&repos, Action::Jump(1));
    load(&mut view, patch);
    assert_eq!(
        view.preview.as_ref().unwrap().text.borrow().selected(),
        Some(patch)
    );
    let (path_id, path) = view.apply(&repos, Action::CopyPreview).unwrap();
    assert_eq!(path, "/work/a/test");
    let (id, text) = view.apply(&repos, Action::CopySelection).unwrap();
    assert_eq!(text, patch);
    assert!(!view.copied(path_id, true));
    assert!(view.copied(id, true));
    assert_eq!(view.notice(Ko).as_deref(), Some("선택한 텍스트 복사됨"));
    let (id, _) = view.apply(&repos, Action::CopySelection).unwrap();
    assert!(view.copied(id, false));
    assert_eq!(view.notice(En).as_deref(), Some("Could not copy text"));
    load(&mut view, "+changed\n");
    assert!(
        view.preview
            .as_ref()
            .unwrap()
            .text
            .borrow()
            .selected()
            .is_none()
    );
    select(&view, "+changed\n");
    view.apply(&repos, Action::Scope(Scope::Staged));
    assert!(
        view.preview
            .as_ref()
            .unwrap()
            .text
            .borrow()
            .selected()
            .is_none()
    );
}
