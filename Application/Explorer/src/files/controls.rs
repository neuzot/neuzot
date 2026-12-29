//! File-pane actions and forms are declared by the provider. Hosts determine
//! sizes, wrapping, focus and IME behaviour. No client-supplied command line or
//! renderer resource path is part of a control.
use neuzot_config::language::UiLanguage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Up,
    Home,
    Refresh,
    Retry,
    ToggleHidden,
    TogglePreview,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    PreviousPage,
    NextPage,
    TogglePlayback,
    Clear,
    Select(usize),
    SelectPreview(u64, usize),
    ColumnParent(u64),
    Activate(usize),
    Open,
    CopyPath,
    Terminal,
    Attach,
    NewFile,
    NewFolder,
    Rename,
    Trash,
    Confirm,
    Cancel,
}

impl Action {
    pub fn label(self, lang: UiLanguage) -> &'static str {
        use Action::*;
        match self {
            Up => lang.pick("상위로", "Up"),
            ColumnParent(_) => lang.pick("이전 열로", "Previous column"),
            Home => lang.pick("홈", "Home"),
            Refresh => lang.pick("새로고침", "Refresh"),
            Retry => lang.pick("다시 시도", "Retry"),
            ToggleHidden => lang.pick("숨김 파일 표시", "Show hidden files"),
            TogglePreview => lang.pick("미리보기", "Preview"),
            ZoomIn => lang.pick("확대", "Zoom in"),
            ZoomOut => lang.pick("축소", "Zoom out"),
            ZoomFit => lang.pick("화면에 맞추기", "Fit"),
            PreviousPage => lang.pick("이전 페이지", "Previous page"),
            NextPage => lang.pick("다음 페이지", "Next page"),
            TogglePlayback => lang.pick("재생", "Play"),
            Clear => lang.pick("파일 검색어 지우기", "Clear file search"),
            Select(_) | SelectPreview(..) => lang.pick("선택", "Select"),
            Open | Activate(_) => lang.pick("열기", "Open"),
            CopyPath => lang.pick("경로 복사", "Copy path"),
            Terminal => lang.pick("터미널에서 열기", "Open in terminal"),
            Attach => lang.pick("AI에 첨부", "Attach to AI"),
            NewFile => lang.pick("새 파일", "New file"),
            NewFolder => lang.pick("새 폴더", "New folder"),
            Rename => lang.pick("이름 변경", "Rename"),
            Trash => lang.pick("휴지통으로 이동", "Move to trash"),
            Confirm => lang.pick("확인", "Confirm"),
            Cancel => lang.pick("취소", "Cancel"),
        }
    }

    pub fn shortcut(self) -> &'static str {
        use Action::*;
        match self {
            Up => "Alt+↑",
            ColumnParent(_) => "←",
            Home => "Alt+Home",
            Refresh | Retry => "F5",
            ToggleHidden => "Ctrl+H",
            TogglePreview => "F3",
            ZoomIn => "Ctrl++",
            ZoomOut => "Ctrl+-",
            ZoomFit => "Ctrl+0",
            PreviousPage => "Alt+←",
            NextPage => "Alt+→",
            TogglePlayback => "F4",
            Open | Activate(_) | Confirm => "Enter",
            CopyPath => "Ctrl+Shift+C",
            Terminal => "Ctrl+T",
            Attach => "Ctrl+Shift+A",
            NewFile => "Ctrl+N",
            NewFolder => "Ctrl+Shift+N",
            Rename => "F2",
            Trash => "Del",
            Cancel | Clear => "Esc",
            _ => "",
        }
    }
}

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
