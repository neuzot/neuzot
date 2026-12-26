//! AccessKit bridge for a custom-rendered window. Build on the UI thread from
//! the last presented frame. The Unix adapter only queues events.
pub use accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Rect, Role, TreeId};
use accesskit::{
    ActionHandler, ActivationHandler, DeactivationHandler, TextPosition, TextSelection, TreeInfo,
    TreeUpdate,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const ROOT: NodeId = NodeId(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub enum Event {
    Activate,
    Deactivate,
    Request(ActionRequest),
}

#[derive(Clone)]
struct Notify(Arc<dyn Fn(Event) + Send + Sync>);
impl ActivationHandler for Notify {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        (self.0)(Event::Activate);
        None
    }
}
impl DeactivationHandler for Notify {
    fn deactivate_accessibility(&mut self) {
        (self.0)(Event::Deactivate);
    }
}
impl ActionHandler for Notify {
    fn do_action(&mut self, request: ActionRequest) {
        (self.0)(Event::Request(request));
    }
}

/// Keys are unique within a window. A removed key never regains its old
/// numeric ID, even if that control is opened again on a subsequent frame.
pub struct Frame<T> {
    keys: HashMap<String, NodeId>,
    nodes: HashMap<NodeId, Node>,
    targets: HashMap<NodeId, T>,
    focus: NodeId,
    previous: HashMap<String, NodeId>,
}

impl<T> Frame<T> {
    pub fn window(title: &str, bounds: Rect) -> Self {
        let mut root = Node::new(Role::Window);
        root.set_label(title);
        root.set_bounds(bounds);
        Self {
            keys: HashMap::new(),
            nodes: HashMap::from([(ROOT, root)]),
            targets: HashMap::new(),
            focus: ROOT,
            previous: HashMap::new(),
        }
    }

    pub fn add(&mut self, parent: NodeId, key: &str, mut node: Node, target: Option<T>) -> NodeId {
        if let Some(&id) = self.keys.get(key) {
            return id;
        }
        let id = self
            .previous
            .remove(key)
            .unwrap_or_else(|| NodeId(NEXT_ID.fetch_add(1, Ordering::Relaxed)));
        node.set_author_id(key);
        self.nodes
            .get_mut(&parent)
            .expect("add parent first")
            .push_child(id);
        self.nodes.insert(id, node);
        self.keys.insert(key.to_owned(), id);
        if let Some(target) = target {
            self.targets.insert(id, target);
        }
        id
    }

    pub fn focus(&mut self, id: NodeId) {
        if self.nodes.contains_key(&id) {
            self.focus = id;
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[&id]
    }

    pub fn id(&self, key: &str) -> Option<NodeId> {
        self.keys.get(key).copied()
    }

    /// A text run is needed for AT-SPI Text and EditableText. AccessKit uses
    /// character offsets while the editor uses UTF-8 byte offsets.
    pub fn text(
        &mut self,
        parent: NodeId,
        key: &str,
        value: &str,
        selection: Option<(usize, usize)>,
    ) {
        let mut run = Node::new(Role::TextRun);
        run.set_value(value);
        run.set_character_lengths(
            value
                .chars()
                .map(|c| c.len_utf8() as u8)
                .collect::<Vec<_>>(),
        );
        let id = self.add(parent, &format!("{key}.text"), run, None);
        if let Some((anchor, cursor)) = selection {
            let position = |byte: usize| TextPosition {
                node: id,
                character_index: value[..value.floor_char_boundary(byte.min(value.len()))]
                    .chars()
                    .count(),
            };
            let input = self.nodes.get_mut(&parent).unwrap();
            input.set_text_selection(TextSelection {
                anchor: position(anchor),
                focus: position(cursor),
            });
        }
    }

    pub fn target(&self, request: &ActionRequest) -> Option<&T> {
        let node = self.nodes.get(&request.target_node)?;
        if request.target_tree != TreeId::ROOT
            || !node.supports_action(request.action)
            || node.is_disabled()
        {
            return None;
        }
        self.targets.get(&request.target_node)
    }

    fn update(&self, old: Option<&Self>) -> TreeUpdate {
        let mut tree = TreeInfo::new(ROOT);
        tree.toolkit_name = Some("neuzot-ui".into());
        tree.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
        TreeUpdate {
            nodes: self
                .nodes
                .iter()
                .filter(|(id, node)| old.and_then(|f| f.nodes.get(id)) != Some(*node))
                .map(|(id, node)| (*id, node.clone()))
                .collect(),
            tree: old.is_none().then_some(tree),
            tree_id: TreeId::ROOT,
            focus: self.focus,
        }
    }
}

pub struct Window<T> {
    adapter: accesskit_unix::Adapter,
    frame: Option<Frame<T>>,
    focused: bool,
}

impl<T> Window<T> {
    pub fn new(notify: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let notify = Notify(Arc::new(notify));
        Self {
            adapter: accesskit_unix::Adapter::new(notify.clone(), notify.clone(), notify),
            frame: None,
            focused: false,
        }
    }

    pub fn invalidate(&mut self) {
        self.frame = None;
    }

    pub fn frame(&self) -> Option<&Frame<T>> {
        self.frame.as_ref()
    }

    pub fn present(
        &mut self,
        title: &str,
        bounds: Rect,
        focused: bool,
        build: impl FnOnce(&mut Frame<T>),
    ) {
        if self.focused != focused {
            self.adapter.update_window_focus_state(focused);
            self.focused = focused;
        }
        self.adapter.update_if_active(|| {
            let mut next = Frame::window(title, bounds);
            if let Some(old) = self.frame.as_mut() {
                next.previous = std::mem::take(&mut old.keys);
            }
            build(&mut next);
            next.previous.clear();
            let update = next.update(self.frame.as_ref());
            self.frame = Some(next);
            update
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_actions_and_utf8_caret() {
        let mut f = Frame::window("probe", Rect::ZERO);
        let mut editor = Node::new(Role::TextInput);
        editor.add_action(Action::SetValue);
        let id = f.add(ROOT, "input", editor, Some(42));
        f.text(id, "input", "한글a", Some((0, 6)));
        assert_eq!(
            f.node(id).text_selection().unwrap().focus.character_index,
            2
        );
        let req = ActionRequest {
            action: Action::SetValue,
            target_node: id,
            target_tree: TreeId::ROOT,
            data: None,
        };
        assert_eq!(f.target(&req), Some(&42));
        let empty = Frame::<i32>::window("probe", Rect::ZERO);
        assert!(empty.target(&req).is_none());
        assert_eq!(empty.update(Some(&f)).nodes.len(), 1);
        assert!(f.update(Some(&f)).nodes.is_empty());
    }
}
