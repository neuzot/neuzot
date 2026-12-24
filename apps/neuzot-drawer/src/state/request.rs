//! Transient UI only. A confirmation never enters session history.
use super::translate_state::routing;
use crate::{
    config::UiLanguage,
    services::{
        ai_backend::{
            context::Reference,
            policy::{ModelProfile, Selection},
        },
        sidebar_status::Repository,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Cancel,
    Once,
    Save,
    Toggle(usize),
    View(usize),
    Back,
    Page(isize),
    Pick(usize),
    ChatInfo(usize),
    TranslationInfo,
    TranslationModel,
    TranslationEffort,
    Retry,
    RetryTranslation,
}

impl Action {
    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Cancel => lang.pick("닫기", "Close"),
            Self::Once => lang.pick("이번만 전송", "Send once"),
            Self::Save => lang.pick("저장·전송", "Save & send"),
            Self::Toggle(_) => lang.pick("포함 여부 변경", "Toggle inclusion"),
            Self::View(_) => lang.pick("내용 확인", "Preview"),
            Self::Back => lang.pick("목록으로", "Back"),
            Self::Page(i) if i < 0 => lang.pick("이전", "Previous"),
            Self::Page(_) => lang.pick("다음", "Next"),
            Self::Pick(_) => lang.pick("선택", "Select"),
            Self::ChatInfo(_) | Self::TranslationInfo => lang.pick("실행 정보", "Run details"),
            Self::TranslationModel => lang.pick("심층 모델", "Deep model"),
            Self::TranslationEffort => lang.pick("추론 강도", "Reasoning effort"),
            Self::Retry => lang.pick("이전 입력 복원", "Restore draft"),
            Self::RetryTranslation => lang.pick("다시 번역", "Retry translation"),
        }
    }
}

pub enum Purpose {
    Info,
    Loading(u64),
    Repos(Vec<Repository>),
    Model(Vec<Option<crate::services::ai_backend::AvailableModel>>),
    Effort(Vec<Option<crate::services::ai_backend::AiEffort>>),
    Chat {
        route: Selection,
        alternative: Option<ModelProfile>,
        references: usize,
        history_visible: bool,
        include_history: bool,
        draft: String,
        notice: String,
    },
    Translation(Box<routing::Plan>),
}

pub struct Panel {
    pub purpose: Purpose,
    pub title: String,
    pub summary: String,
    pub rows: Vec<Reference>,
    pub page: usize,
    pub detail: Option<usize>,
    pub offset: usize,
    pub focus: Option<Action>,
    pub visible: Vec<Action>,
}

impl Panel {
    pub fn new(
        purpose: Purpose,
        title: impl Into<String>,
        summary: impl Into<String>,
        rows: Vec<Reference>,
    ) -> Self {
        Self {
            purpose,
            title: title.into(),
            summary: summary.into(),
            rows,
            page: 0,
            detail: None,
            offset: 0,
            focus: None,
            visible: vec![],
        }
    }
    /// Enter on a newly opened dialog must never approve a transfer. Only
    /// previously painted controls may be reached through the keyboard.
    pub fn key(&mut self, key: u32, shift: bool) -> Option<Action> {
        if key == 1 {
            return Some(if self.detail.is_some() {
                Action::Back
            } else {
                Action::Cancel
            });
        }
        let n = self.visible.len();
        if n == 0 {
            return None;
        }
        let current = self
            .focus
            .and_then(|a| self.visible.iter().position(|v| *v == a));
        match key {
            28 | 96 | 57 => return current.map(|i| self.visible[i]),
            104 | 109 => {
                let page = Action::Page(if key == 104 { -1 } else { 1 });
                return self.visible.contains(&page).then_some(page);
            }
            15 | 103 | 105 | 106 | 108 => {
                let reverse = matches!(key, 103 | 105) || (key == 15 && shift);
                let next = if reverse {
                    (current.unwrap_or(0) + n - 1) % n
                } else {
                    current.map_or(0, |i| (i + 1) % n)
                };
                self.focus = Some(self.visible[next]);
            }
            _ => {}
        }
        None
    }

    pub fn can_save(&self) -> bool {
        match &self.purpose {
            Purpose::Translation(plan) => plan.can_save(),
            Purpose::Chat { alternative, .. } => alternative.is_some(),
            _ => false,
        }
    }
    pub fn can_send(&self) -> bool {
        matches!(self.purpose, Purpose::Translation(_) | Purpose::Chat { .. })
    }
    pub fn can_toggle(&self, index: usize) -> bool {
        matches!(self.purpose, Purpose::Chat { references, history_visible, .. }
            if index < references + usize::from(history_visible))
    }
    pub fn can_pick(&self) -> bool {
        matches!(
            self.purpose,
            Purpose::Repos(_) | Purpose::Model(_) | Purpose::Effort(_)
        )
    }
}
