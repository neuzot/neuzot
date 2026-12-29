use neuzot_form_model::{Choice, Delta, Error, Form, Kind, Node, Value};
use neuzot_ui::form::Input;

fn section(id: u32, children: Vec<Node<'static>>) -> Node<'static> {
    Node::new(id, "그룹", Kind::Section(children))
}

fn select(id: u32, count: u32) -> Node<'static> {
    let options = (1..=count).map(|n| Choice::new(n, n.to_string())).collect();
    Node::new(id, "선택", Kind::Select { options, selected: count })
}

#[test]
fn all_eight_kinds_validate_but_only_interactive_nodes_accept_matching_events() {
    let root = section(1, vec![
        Node::new(2, "안내", Kind::Label("내용".into())),
        Node::new(3, "입력", Kind::Multiline("한글")),
        Node::new(4, "결과", Kind::Readonly("한글")),
        select(5, 256),
        Node::new(6, "표시", Kind::Toggle(false)),
        Node::new(7, "확인", Kind::Button(42)),
        Node::new(8, "진행", Kind::Progress(Some(100))),
    ]);
    let form = Form::new(1, 1, root);
    assert_eq!(form.validate(&[42]), Ok(()));
    assert_eq!(form.validate(&[]), Err(Error::Action));
    let accepts = |id, value| form.accepts(&form.event(id, value), &[42]);
    let edit = Value::Edit(Delta::between("한글", "한글!"));
    assert_eq!(accepts(3, edit.clone()), Ok(()));
    assert_eq!(accepts(4, edit), Err(Error::Value));
    assert_eq!(accepts(5, Value::Select(1)), Ok(()));
    assert_eq!(accepts(5, Value::Select(257)), Err(Error::Value));
    assert_eq!(accepts(6, Value::Toggle(true)), Ok(()));
    assert_eq!(accepts(7, Value::Invoke(42)), Ok(()));
    assert_eq!(accepts(7, Value::Invoke(43)), Err(Error::Value));
}

#[test]
fn depth_and_node_counts_include_the_root_and_choices_are_counted_across_selects() {
    let validate = |root| Form::new(1, 1, root).validate(&[]);
    let leaf = |id| Node::new(id, "표시", Kind::Toggle(false));
    let nested = |depth| (1..depth).rev().fold(leaf(depth), |child, id| section(id, vec![child]));
    assert_eq!(validate(nested(4)), Ok(()));
    assert_eq!(validate(nested(5)), Err(Error::Limit));
    assert_eq!(validate(section(1, (2..=128).map(leaf).collect())), Ok(()));
    assert_eq!(validate(section(1, (2..=129).map(leaf).collect())), Err(Error::Limit));
    let choices = |count| section(1, vec![select(2, 128), select(3, count)]);
    assert_eq!(validate(choices(128)), Ok(()));
    assert_eq!(validate(choices(129)), Err(Error::Limit));
    let duplicate = section(1, vec![leaf(2), section(3, vec![leaf(2)])]);
    assert_eq!(validate(duplicate), Err(Error::Identity));
}

#[test]
fn korean_edits_require_utf8_boundaries_and_the_current_edit_sequence() {
    let form = Form::new(1, 7, Node::new(1, "입력", Kind::Multiline("한글!")));
    let mut body = String::from("한글!");
    for range in [4..6, 3..5] {
        let delta = Delta { range, insert: String::new() };
        let invalid = form.event(1, Value::Edit(delta.clone()));
        assert_eq!(form.accepts(&invalid, &[]), Err(Error::Value));
        assert_eq!(delta.apply(&mut body), Err(Error::Value));
        assert_eq!(body, "한글!");
    }
    let delta = Delta::between(&body, "한말!");
    assert_eq!(delta.range, 3..6);
    assert_eq!(delta.insert, "말");
    let event = form.event(1, Value::Edit(delta.clone()));
    assert_eq!(form.accepts(&event, &[]), Ok(()));
    let current = form.next_edit(event.edit_seq + 1);
    assert_eq!(current.accepts(&event, &[]), Err(Error::Stale));
    let fresh = current.event(1, Value::Edit(delta.clone()));
    assert_eq!(current.accepts(&fresh, &[]), Ok(()));
    delta.apply(&mut body).unwrap();
    assert_eq!(body, "한말!");
}

#[test]
fn ime_guards_enter_through_commit_and_reset_invalidates_delayed_input() {
    let mut input = Input::default();
    let focus = input.focus(1, 2, 3);
    assert!(!input.block_enter());
    assert!(input.update(focus, "한"));
    input.begin_batch();
    assert!(input.block_enter());
    assert!(input.commit(focus));
    assert!(input.preedit().is_empty());
    assert!(input.block_enter());
    input.begin_batch();
    assert!(!input.block_enter());

    assert!(input.update(focus, "글"));
    let fresh = input.reset().unwrap();
    assert_ne!(fresh.epoch, focus.epoch);
    assert!(input.preedit().is_empty());
    assert!(input.block_enter());
    input.begin_batch();
    assert!(!input.update(focus, "글"));
    assert!(!input.commit(focus));
    assert!(!input.block_enter());
    assert!(input.update(fresh, "새"));
    input.blur();
    assert_eq!(input.current(), None);
    assert!(!input.commit(fresh));
}
