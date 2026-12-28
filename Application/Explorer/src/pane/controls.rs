//! File-pane actions and forms are declared by the provider. Hosts determine
//! sizes, wrapping, focus and IME behaviour. No client-supplied command line or
//! renderer resource path is part of a control.
use super::files::{Action, FilesState, Notice};
use neuzot_file_system::{Entry, Kind};
use neuzot_ui::UiLanguage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Primary(Action),
    Text(Action),
    Icon(Action),
}

impl Button {
    pub fn action(self) -> Action {
        match self { Self::Primary(a) | Self::Text(a) | Self::Icon(a) => a }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Editor { Name, ConfirmTrash }

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Form {
    pub action: Action,
    pub editor: Editor,
}

impl Form {
    pub fn confirm(self, lang: UiLanguage) -> &'static str {
        match self.action {
            Action::Rename => self.action.label(lang),
            Action::Trash => lang.pick("옮기기", "Trash"),
            _ => lang.pick("만들기", "Create"),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub leading: Vec<Action>,
    pub tools: Vec<Action>,
    pub selection: Vec<Button>,
    pub forms: Vec<Form>,
    pub preview: bool,
}

impl Controls {
    #[cfg(feature = "service")]
    pub(crate) fn explorer() -> Self {
        use Action::*;
        Self {
            leading: vec![Home, Up],
            tools: vec![NewFile, NewFolder, ToggleHidden, Refresh],
            selection: vec![Button::Primary(Open), Button::Icon(CopyPath), Button::Icon(Terminal),
                Button::Text(Attach), Button::Icon(Rename), Button::Icon(Trash)],
            forms: vec![
                Form { action: NewFile, editor: Editor::Name },
                Form { action: NewFolder, editor: Editor::Name },
                Form { action: Rename, editor: Editor::Name },
                Form { action: Trash, editor: Editor::ConfirmTrash },
            ],
            preview: true,
        }
    }

    pub fn form(&self, action: Action) -> Option<Form> {
        self.forms.iter().find(|form| form.action == action).copied()
    }

    pub(crate) fn valid(&self) -> bool {
        use Action::*;
        let mut seen = Vec::new();
        if self.leading.len() > 2 || self.tools.len() > 4 || self.selection.len() > 6
            || self.forms.len() > 4 { return false; }
        for group in [&self.leading, &self.tools] {
            for &action in group {
                if !matches!(action, Home | Up | NewFile | NewFolder | ToggleHidden | Refresh)
                    || seen.contains(&action) { return false; }
                seen.push(action);
            }
        }
        for &button in &self.selection {
            if !matches!(button, Button::Primary(Open) | Button::Text(Attach)
                | Button::Icon(CopyPath | Terminal | Rename | Trash))
                || seen.contains(&button.action()) { return false; }
            seen.push(button.action());
        }
        for (i, form) in self.forms.iter().enumerate() {
            if !matches!((form.action, form.editor),
                (NewFile | NewFolder | Rename, Editor::Name) | (Trash, Editor::ConfirmTrash))
                || self.forms[..i].iter().any(|prev| prev.action == form.action)
                || !seen.contains(&form.action) { return false; }
        }
        seen.iter().all(|&a| !matches!(a, NewFile | NewFolder | Rename | Trash) || self.form(a).is_some())
    }

    pub fn offers(&self, action: Action) -> bool {
        use Action::*;
        match action {
            NewFile | NewFolder | Rename | Trash => self.form(action).is_some(),
            CopyPath | Attach | Terminal | Open => self.selection.iter().any(|b| b.action() == action),
            TogglePreview => self.preview,
            _ => true,
        }
    }
}

impl<L: Default> FilesState<L> {
    pub fn active_control(&self, action: Action) -> bool {
        match action {
            Action::ToggleHidden => self.show_hidden,
            Action::TogglePreview => self.preview.enabled,
            Action::TogglePlayback => self.preview.playing,
            _ => false,
        }
    }

    pub fn glyph(&self, action: Action) -> &'static str {
        use Action::*;
        match action {
            Home => "home", Up => "arrow-up",
            NewFile => "file-plus", NewFolder => "folder-plus",
            ToggleHidden => "eye-off", Refresh => "refresh-cw", TogglePreview => "eye",
            CopyPath if self.notice == Some(Notice::Copied) => "check",
            CopyPath => "copy", Terminal => "terminal", Rename => "pencil", Trash => "trash",
            _ => "circle",
        }
    }

    pub fn selection_hint(&self, lang: UiLanguage) -> String {
        let Some(row) = self.target() else { return String::new() };
        if row.is_link() {
            format!("{} · {}", lang.pick("링크", "Link"), row.name())
        } else {
            row.size().map_or_else(|| row.name().into_owned(),
                |size| format!("{} · {}", size_label(size), row.name()))
        }
    }
}

pub fn entry_icon(entry: &Entry) -> &'static str {
    if entry.is_link() {
        "link"
    } else if entry.kind() == Kind::Folder {
        "folder"
    } else {
        "file"
    }
}

pub fn size_label(bytes: u64) -> String {
    let mut value = bytes as f64;
    for suffix in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1000. || suffix == "TB" {
            return if suffix == "B" || value >= 10. {
                format!("{value:.0} {suffix}")
            } else {
                format!("{value:.1} {suffix}")
            };
        }
        value /= 1000.;
    }
    unreachable!()
}

