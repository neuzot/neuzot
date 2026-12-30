//! Translation owns the routing reason and fidelity trade-offs. Only the
//! catalog constraint solver is shared with other CLI consumers.
use neuzot_config::language::UiLanguage;
use neuzot_shell_common::services::ai_backend::{SelectionDisplay, TaskDisplay};
#[cfg(feature = "service")]
use neuzot_llm::{AvailableModel, ChoiceError, Effort, ModelProfile};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TranslationTask {
    Translation,
    PreciseTranslation,
    Wiki,
}

impl TaskDisplay for TranslationTask {
    fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Translation => lang.pick("번역", "Translation"),
            Self::PreciseTranslation => lang.pick("정밀 번역", "Precise translation"),
            Self::Wiki => lang.pick("Wiki 해설", "Wiki"),
        }
    }
    fn reason(self, lang: UiLanguage) -> &'static str {
        lang.pick("짧은 응답 시간 우선", "Prioritize fast responses")
    }
}

/// Persist the policy reason only. Source text, glossary entries and
/// credentials do not belong in a run report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TranslationReason {
    Manual,
    Alternatives,
    Tone,
    Glossary,
    Long,
    Technical,
    Simple,
    Unsupported,
}

impl TranslationReason {
    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Manual => lang.pick("직접 선택한 번역 방식", "Explicit translation mode"),
            Self::Alternatives => lang.pick("대안 번역 3개 요청", "Three alternatives requested"),
            Self::Tone => lang.pick("말투 지정", "Custom tone"),
            Self::Glossary => lang.pick("원문에 용어집 항목 포함", "Glossary match"),
            Self::Long => lang.pick(
                "300자 초과 또는 9줄 이상",
                "Over 300 characters or at least 9 lines",
            ),
            Self::Technical => {
                lang.pick("기술 문서·코드·오류 표현", "Technical text, code or error")
            }
            Self::Simple => lang.pick("짧은 일반 문장", "Short general text"),
            Self::Unsupported => lang.pick(
                "기존 서비스에서 지원하지 않는 옵션",
                "Option not supported by the selected service",
            ),
        }
    }
}

type Route = neuzot_llm::Selection<TranslationTask>;

/// Keep the existing flat Translation1 plan representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    #[serde(flatten)]
    pub route: Route,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_reason: Option<TranslationReason>,
}

impl std::ops::Deref for Selection {
    type Target = Route;
    fn deref(&self) -> &Route {
        &self.route
    }
}

impl Selection {
    pub fn default_for(provider: &str, task: TranslationTask) -> Self {
        Self {
            route: Route::default_for(provider, task),
            translation_reason: None,
        }
    }

    pub fn label(&self) -> String {
        match self.provider.as_str() {
            "google" => "Google".into(),
            "papago" => "Papago".into(),
            _ => self.route.label(),
        }
    }
}

impl SelectionDisplay for Selection {
    type Task = TranslationTask;
    fn route(&self) -> &Route {
        &self.route
    }
    fn label(&self) -> String {
        self.label()
    }
    fn reason(&self, lang: UiLanguage) -> &'static str {
        self.translation_reason
            .map_or_else(|| self.route.reason(lang), |r| r.label(lang))
    }
}

#[cfg(feature = "service")]
impl TranslationTask {
    fn candidates(self, provider: &str, source: Option<&str>) -> (&'static [&'static str], Effort) {
        const NEON: &[&str] = &["gemini-4-neon", "gemini-4-hydrogen"];
        match (provider, self) {
            ("agy", Self::PreciseTranslation) => (NEON, Effort::Medium),
            ("agy", _) if source.is_none_or(neuzot_translation::long_source) => (NEON, Effort::Low),
            ("agy", _) => (&["gemini-4-hydrogen", "gemini-4-neon"], Effort::Low),
            _ => (&["gpt-6.1-terra", "gpt-6-luna", "gpt-6.2-sol"], Effort::Low),
        }
    }
}

#[cfg(feature = "service")]
pub(super) fn select(
    provider: &str,
    task: TranslationTask,
    profile: &ModelProfile,
    catalog: &[AvailableModel],
    source: &str,
) -> Result<Route, ChoiceError> {
    if matches!(provider, "google" | "papago") {
        return Ok(Route::default_for(provider, task));
    }
    neuzot_llm::select(
        provider,
        task,
        profile,
        catalog,
        task.candidates(provider, Some(source)),
    )
}

#[cfg(feature = "service")]
pub(super) fn alternative(
    provider: &str,
    task: TranslationTask,
    profile: &ModelProfile,
    catalog: &[AvailableModel],
    reason: ChoiceError,
) -> Option<neuzot_llm::Alternative<TranslationTask>> {
    neuzot_llm::alternative(
        provider,
        task,
        profile,
        catalog,
        reason,
        task.candidates(provider, None),
    )
}
