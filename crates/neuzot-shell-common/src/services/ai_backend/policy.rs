//! Local, deterministic selection. A missing catalog entry is never permission
//! to change a user's choice, provider or model vendor.
use super::{AiEffort as Effort, AvailableModel as Model};
use crate::config::UiLanguage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProfile {
    pub agy_id: String,
    pub agy_effort: Option<Effort>,
    pub codex_model: Option<String>,
    pub codex_effort: Option<Effort>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    pub chat: ModelProfile,
    pub translation: ModelProfile,
}

impl ModelProfile {
    pub fn legacy(agy: &str, codex: Option<&str>) -> Self {
        let agy_id = agy.trim().to_owned();
        let agy_effort = agy_id
            .rsplit_once('-')
            .and_then(|(_, suffix)| Effort::parse(suffix));
        Self {
            agy_id,
            agy_effort,
            codex_model: codex
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            codex_effort: None,
        }
    }

    pub fn model(&self, provider: &str) -> Option<&str> {
        match provider {
            "codex" => self.codex_model.as_deref(),
            "agy" => Some(self.agy_id.as_str()),
            _ => None,
        }
        .filter(|id| !id.is_empty())
    }

    pub fn effort(&self, provider: &str) -> Option<Effort> {
        match provider {
            "codex" => self.codex_effort,
            "agy" => self.agy_effort,
            _ => None,
        }
    }

    pub fn set_effort(&mut self, provider: &str, effort: Option<Effort>) {
        match provider {
            "codex" => self.codex_effort = effort,
            "agy" => self.agy_effort = effort,
            _ => {}
        }
    }

    pub fn set_model(&mut self, provider: &str, model: Option<&Model>) {
        let id = model.and_then(|m| {
            m.variant(self.effort(provider))
                .or_else(|| m.variant(Some(Effort::Medium)))
                .or_else(|| m.variants.first().map(|(_, id)| id.as_str()))
        });
        match provider {
            "codex" => self.codex_model = id.map(str::to_owned),
            "agy" => self.agy_id = id.unwrap_or_default().to_owned(),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Task {
    Chat,
    Summary,
    Keymap,
    Translation,
    PreciseTranslation,
    Wiki,
    Improve,
    Review,
    Analysis,
}

impl Task {
    pub fn classify(input: &str, attached: usize) -> Self {
        let lower = input.to_lowercase();
        let prefix = lower.split_whitespace().next().unwrap_or_default();
        match prefix {
            "/keymap" => return Self::Keymap,
            "/summary" => return Self::Summary,
            _ => {}
        }
        let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
        // Reviewing a set of diffs does not by itself require cross-file analysis.
        if has(&[
            "아키텍처",
            "복잡한 코드",
            "교착",
            "동시성",
            "동시에 호출",
            "락 순서",
            "잠금 순서",
            "복구 순서",
            "원인 분석",
            "복합 장애",
            "설계 검토",
            "설계를 검토",
            "설계 분석",
            "설계해",
            "구조 설계",
            "경쟁 상태",
            "데드락",
            "architecture",
            "root cause analysis",
            "analyze this complex code",
            "lock order",
            "concurrency",
            "concurrent",
            "system design",
            "design review",
            "data race",
            "deadlock",
            "race condition",
        ]) || (attached > 1 && has(&["분석", "비교", "analyse", "analyze", "compare"]))
        {
            return Self::Analysis;
        }
        match prefix {
            "/review" => Self::Review,
            "/improve" => Self::Improve,
            _ if has(&["코드 리뷰", "코드 검토", "review this", "code review"])
                || (attached > 1 && has(&["리뷰", "검토", "review"])) =>
            {
                Self::Review
            }
            _ => Self::Chat,
        }
    }

    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Chat => lang.pick("일반 질문", "Chat"),
            Self::Summary => lang.pick("요약", "Summary"),
            Self::Keymap => lang.pick("단축키", "Shortcuts"),
            Self::Translation => lang.pick("번역", "Translation"),
            Self::PreciseTranslation => lang.pick("정밀 번역", "Precise translation"),
            Self::Wiki => lang.pick("Wiki 해설", "Wiki"),
            Self::Improve => lang.pick("개선 제안", "Suggestions"),
            Self::Review => lang.pick("코드 검토", "Review"),
            Self::Analysis => lang.pick("복합 분석", "Complex analysis"),
        }
    }

    fn candidates(self, provider: &str, source: Option<&str>) -> (&'static [&'static str], Effort) {
        use Effort::*;
        use Task::*;
        match (provider, self) {
            ("agy", Translation | Wiki)
                if source.is_none_or(crate::services::translate_provider::long_source) =>
            {
                (&["gemini-4-neon", "gemini-4-hydrogen"], Low)
            }
            ("agy", Chat | Summary | Keymap | Translation | Wiki) => {
                (&["gemini-4-hydrogen", "gemini-4-neon"], Low)
            }
            ("agy", Analysis) => (&["gemini-4-neon", "gemini-4-hydrogen"], High),
            ("agy", PreciseTranslation | Review | Improve) => {
                (&["gemini-4-neon", "gemini-4-hydrogen"], Medium)
            }
            (_, Chat | Summary | Keymap) => (
                &["gpt-6-luna", "gpt-5.6-luna", "gpt-6.1-terra", "gpt-6.2-sol"],
                Low,
            ),
            (_, Translation | PreciseTranslation | Wiki) => {
                (&["gpt-6.1-terra", "gpt-6-luna", "gpt-6.2-sol"], Low)
            }
            (_, Analysis) => (&["gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol"], High),
            (_, _) => (&["gpt-6.2-sol", "gpt-6.1-sol", "gpt-6.3-astra"], Medium),
        }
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub task: Task,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_reason: Option<TranslationReason>,
    pub model_fixed: bool,
    pub effort_fixed: bool,
    pub input_limit: Option<usize>,
}

impl Selection {
    pub fn default_for(provider: &str, task: Task) -> Self {
        Self {
            provider: provider.into(),
            model: None,
            effort: None,
            task,
            translation_reason: None,
            model_fixed: false,
            effort_fixed: false,
            input_limit: None,
        }
    }

    pub fn reason(&self, lang: UiLanguage) -> &'static str {
        if let Some(reason) = self.translation_reason {
            return reason.label(lang);
        }
        if self.model_fixed && self.effort_fixed {
            return lang.pick(
                "모델과 강도를 직접 지정",
                "Model and effort explicitly selected",
            );
        }
        if self.model.is_none() {
            return lang.pick("CLI 기본값 사용", "Using CLI defaults");
        }
        match self.task {
            Task::Analysis => lang.pick(
                "복합 문제의 추론 품질 우선",
                "Complex task, prioritize reasoning",
            ),
            Task::Review | Task::Improve => {
                lang.pick("변경 근거와 영향 검토", "Assess evidence and impact")
            }
            _ => lang.pick("짧은 응답 시간 우선", "Prioritize fast responses"),
        }
    }

    pub fn vendor(&self) -> &str {
        vendor(&self.provider, self.model.as_deref())
    }

    pub fn label(&self) -> String {
        let id = self
            .model
            .as_deref()
            .unwrap_or_else(|| match self.provider.as_str() {
                "google" => "Google",
                "papago" => "Papago",
                _ => super::backend_display_name(&self.provider),
            });
        if self.provider == "codex"
            && let Some(effort) = self.effort
        {
            format!("{id} · {}", effort.display_name())
        } else {
            id.to_owned()
        }
    }
}

pub fn vendor<'a>(provider: &'a str, id: Option<&'a str>) -> &'a str {
    match provider {
        "codex" => "OpenAI",
        "gemini" | "google" => "Google",
        "claude" => "Anthropic",
        "agy" => match id {
            None => "Google",
            Some(s) if s.starts_with("gemini-") => "Google",
            Some(s) if s.starts_with("claude-") => "Anthropic",
            Some(s) if s.starts_with("gpt-") => "OpenAI",
            Some(s) => s,
        },
        _ => provider,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceError {
    NoCatalog,
    ModelUnavailable,
    EffortUnavailable,
    UnknownProvider,
}

impl ChoiceError {
    pub fn message(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::NoCatalog => lang.pick(
                "모델 목록을 확인할 수 없습니다. 다시 조회하세요.",
                "Model list unavailable. Refresh the list.",
            ),
            Self::ModelUnavailable => lang.pick(
                "선택한 모델을 사용할 수 없습니다. 다른 모델을 선택하세요.",
                "Model unavailable. Select another model.",
            ),
            Self::EffortUnavailable => lang.pick(
                "이 모델에서 지정한 추론 강도를 지원하지 않습니다.",
                "This model does not support that effort.",
            ),
            Self::UnknownProvider => {
                lang.pick("지원하지 않는 제공자입니다.", "Unsupported provider.")
            }
        }
    }
}

impl Model {
    pub fn contains(&self, id: &str) -> bool {
        self.variants.iter().any(|(_, v)| v == id)
    }
    pub fn supports(&self, effort: Effort) -> bool {
        self.variant(Some(effort)).is_some()
    }

    fn base_id(&self) -> &str {
        let Some((effort, id)) = self.variants.first() else {
            return "";
        };
        if let Some(effort) = effort
            && let Some((base, suffix)) = id.rsplit_once('-')
            && effort.suffix() == suffix
        {
            return base;
        }
        id
    }

    fn choose(&self, fixed: Option<Effort>, preferred: Effort) -> Option<(Option<Effort>, String)> {
        if let Some(level) = fixed {
            return self
                .variant(Some(level))
                .map(|id| (Some(level), id.to_string()));
        }
        [
            Some(preferred),
            Some(Effort::Medium),
            Some(Effort::Low),
            Some(Effort::High),
            None,
        ]
        .into_iter()
        .find_map(|level| {
            let id = self.variant(level)?;
            // An unfamiliar display suffix must not turn an extreme effort ID
            // into a safe unqualified default.
            if level.is_none()
                && let Some((_, suffix)) = id.rsplit_once('-')
                && matches!(
                    Effort::parse(suffix),
                    Some(Effort::XHigh | Effort::Max | Effort::Ultra | Effort::Persistent)
                )
            {
                return None;
            }
            Some((level, id.to_string()))
        })
    }
}

pub fn select(
    provider: &str,
    task: Task,
    profile: &ModelProfile,
    catalog: &[Model],
) -> Result<Selection, ChoiceError> {
    select_for_input(provider, task, profile, catalog, None)
}

pub(crate) fn select_for_input(
    provider: &str,
    task: Task,
    profile: &ModelProfile,
    catalog: &[Model],
    source: Option<&str>,
) -> Result<Selection, ChoiceError> {
    let mut result = Selection::default_for(provider, task);
    match provider {
        "gemini" | "claude" | "google" | "papago" => return Ok(result),
        "agy" | "codex" => {}
        _ => return Err(ChoiceError::UnknownProvider),
    }
    let fixed = profile.model(provider);
    let effort = profile.effort(provider);
    if catalog.is_empty() {
        // A CLI default is the only thing we can request on a clean Codex install.
        if provider == "codex" && fixed.is_none() && effort.is_none() {
            return Ok(result);
        }
        return Err(ChoiceError::NoCatalog);
    }
    let (preferred, level) = task.candidates(provider, source);
    let pick = |m: &Model| {
        m.choose(effort, level)
            .map(|(e, id)| (e, id, m.input_limit))
    };
    let (resolved, id, limit) = if let Some(id) = fixed {
        let model = catalog
            .iter()
            .find(|m| m.contains(id))
            .ok_or(ChoiceError::ModelUnavailable)?;
        pick(model).ok_or(ChoiceError::EffortUnavailable)?
    } else {
        // Auto is constrained to this provider's supported single-vendor candidates.
        preferred
            .iter()
            .filter_map(|base| catalog.iter().find(|m| m.base_id() == *base))
            .find_map(pick)
            .or_else(|| {
                catalog
                    .iter()
                    .filter(|m| {
                        m.base_id()
                            .starts_with(if provider == "agy" { "gemini-" } else { "gpt-" })
                            && !m.base_id().contains("orchestrator")
                    })
                    .find_map(pick)
            })
            .ok_or(if effort.is_some() {
                ChoiceError::EffortUnavailable
            } else {
                ChoiceError::ModelUnavailable
            })?
    };
    result.model = Some(id);
    result.effort = resolved;
    result.model_fixed = fixed.is_some();
    result.effort_fixed = effort.is_some();
    result.input_limit = limit;
    Ok(result)
}

/// The proposed change is displayed, never applied silently. Drop just the
/// conflicting constraint first. Keep a pinned model when only effort conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alternative {
    pub reason: ChoiceError,
    pub profile: ModelProfile,
    pub selection: Selection,
}

pub fn alternative(
    provider: &str,
    task: Task,
    profile: &ModelProfile,
    catalog: &[Model],
    reason: ChoiceError,
) -> Option<Alternative> {
    if !matches!(provider, "codex" | "agy") || catalog.is_empty() {
        return None;
    }
    let mut relaxed = profile.clone();
    if reason == ChoiceError::EffortUnavailable {
        relaxed.set_effort(provider, None);
    } else {
        relaxed.set_model(provider, None);
    }
    let selection = select(provider, task, &relaxed, catalog).ok()?;
    Some(Alternative {
        reason,
        profile: relaxed,
        selection,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{parse_agy_models, parse_codex_catalog};
    use super::*;
    const AGY: &str = "claude-super-high\tClaude (High)\ngemini-4-hydrogen-low\tHydrogen (Low)\ngemini-4-neon-high\tNeon (High)\ngemini-4-neon-medium\tNeon (Medium)\ngemini-4-neon-low\tNeon (Low)";
    #[test]
    fn local_routing_honors_independent_constraints() {
        let catalog = parse_agy_models(AGY);
        let mut p = ModelProfile::default();
        for (t, expected) in [
            (Task::Chat, "hydrogen-low"),
            (Task::Summary, "hydrogen-low"),
            (Task::Wiki, "neon-low"),
            (Task::Translation, "neon-low"),
            (Task::PreciseTranslation, "neon-medium"),
            (Task::Improve, "neon-medium"),
            (Task::Review, "neon-medium"),
            (Task::Analysis, "neon-high"),
        ] {
            let r = select("agy", t, &p, &catalog).unwrap();
            assert_eq!(r.vendor(), "Google");
            assert_eq!(r.model.unwrap(), format!("gemini-4-{expected}"));
        }
        p.set_effort("agy", Some(Effort::High));
        assert_eq!(
            select("agy", Task::Chat, &p, &catalog)
                .unwrap()
                .model
                .as_deref(),
            Some("gemini-4-neon-high")
        );
        p.set_model("agy", Some(&catalog[1]));
        assert_eq!(
            select("agy", Task::Chat, &p, &catalog),
            Err(ChoiceError::EffortUnavailable)
        );
        let change = alternative(
            "agy",
            Task::Chat,
            &p,
            &catalog,
            ChoiceError::EffortUnavailable,
        )
        .unwrap();
        assert_eq!(p.agy_effort, Some(Effort::High));
        assert_eq!(change.profile.agy_id, p.agy_id);
        assert_eq!(change.selection.effort, Some(Effort::Low));
        p.set_model("agy", Some(&catalog[0]));
        p.set_effort("agy", None);
        assert_eq!(
            select("agy", Task::Chat, &p, &catalog).unwrap().vendor(),
            "Anthropic"
        );
        assert_eq!(
            select("agy", Task::Chat, &ModelProfile::default(), &catalog[..1]),
            Err(ChoiceError::ModelUnavailable)
        );
        assert_eq!(
            select("agy", Task::Chat, &p, &catalog[1..]),
            Err(ChoiceError::ModelUnavailable)
        );
        assert_eq!(
            select("bogus", Task::Chat, &p, &[]),
            Err(ChoiceError::UnknownProvider)
        );
    }

    #[test]
    fn codex_only_uses_visible_levels_and_never_automatically_picks_above_high() {
        let catalog = parse_codex_catalog(br#"{"models":[
            {"slug":"gpt-6-luna","visibility":"list","context_window":131072,"supported_reasoning_levels":[{"effort":"low"},{"effort":"max"}]},
            {"slug":"gpt-6.1-terra","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]},
            {"slug":"gpt-6.2-sol","visibility":"list","supported_reasoning_levels":[{"effort":"medium"}]},
            {"slug":"gpt-6.3-astra","visibility":"list","supported_reasoning_levels":[{"effort":"high"},{"effort":"ultra"}]},
            {"slug":"secret","visibility":"hide"}]}"#);
        let mut p = ModelProfile::default();
        for (task, i, effort) in [
            (Task::Chat, 0, Effort::Low),
            (Task::Translation, 1, Effort::Low),
            (Task::PreciseTranslation, 1, Effort::Low),
            (Task::Review, 2, Effort::Medium),
            (Task::Analysis, 3, Effort::High),
        ] {
            let r = select("codex", task, &p, &catalog).unwrap();
            assert_eq!(r.model.as_deref(), Some(catalog[i].name.as_str()));
            assert_eq!(r.effort, Some(effort));
        }
        p.codex_effort = Some(Effort::Ultra);
        let r = select("codex", Task::Chat, &p, &catalog).unwrap();
        assert_eq!(r.model.as_deref(), Some("gpt-6.3-astra"));
        p.codex_model = Some("gpt-6-luna".into());
        assert_eq!(
            select("codex", Task::Chat, &p, &catalog),
            Err(ChoiceError::EffortUnavailable)
        );
        p.codex_effort = Some(Effort::Max);
        assert_eq!(
            select("codex", Task::Chat, &p, &catalog)
                .unwrap()
                .input_limit,
            Some(131072)
        );
        assert_eq!(
            select("codex", Task::Chat, &p, &[]),
            Err(ChoiceError::NoCatalog)
        );
        assert_eq!(
            select("claude", Task::Chat, &p, &catalog).unwrap().model,
            None
        );
    }

    #[test]
    fn new_profiles_are_auto_and_old_pins_survive_split_and_restart() {
        use crate::config::AppConfig;
        let fresh: AppConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(fresh.normalize().ai.profiles(), Profiles::default());
        let mut old=serde_json::from_str::<AppConfig>(r#"{"cliBackend":"agy","agyModel":"gemini-4-neon-medium","ai":{"codex_model":"specific"}}"#).unwrap().normalize();
        let mut profiles = old.ai.profiles();
        assert_eq!(profiles.translation.agy_effort, Some(Effort::Medium));
        profiles.chat.set_model("agy", None);
        profiles.chat.agy_effort = Some(Effort::High);
        profiles.chat.codex_model = None;
        profiles.translation.codex_effort = Some(Effort::Max);
        old.ai.set_profiles(profiles.clone());
        let after: AppConfig = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(after.normalize().ai.profiles(), profiles);
    }

    #[test]
    fn auto_does_not_treat_unknown_extreme_labels_as_defaults() {
        let models =
            parse_agy_models("gemini-4-neon-max\tNeon MAX\ngemini-4-neon-ultra\tNeon Ultra");
        assert_eq!(
            select("agy", Task::Analysis, &ModelProfile::default(), &models),
            Err(ChoiceError::ModelUnavailable)
        );
    }

    #[test]
    fn routine_reviews_stay_medium_across_files_and_complex_analysis_uses_high() {
        let catalog = parse_agy_models(AGY);
        let auto = ModelProfile::default();
        for (input, count, task, effort) in [
            ("/review 경로", 2, Task::Review, Effort::Medium),
            ("/improve 버튼 이름", 3, Task::Improve, Effort::Medium),
            ("코드 검토해 줘", 5, Task::Review, Effort::Medium),
            ("Review both changes", 2, Task::Review, Effort::Medium),
            ("두 모듈을 함께 분석해 줘", 2, Task::Analysis, Effort::High),
            ("/review 잠금 순서", 1, Task::Analysis, Effort::High),
            ("/improve system design", 2, Task::Analysis, Effort::High),
            (
                "복잡한 코드의 락 순서와 교착 상태를 분석해 줘",
                0,
                Task::Analysis,
                Effort::High,
            ),
        ] {
            let classified = Task::classify(input, count);
            assert_eq!(classified, task, "{input}");
            let route = select("agy", classified, &auto, &catalog).unwrap();
            assert_eq!(route.effort, Some(effort), "{input}");
        }
        assert_eq!(Task::classify("/summary architecture", 4), Task::Summary);
    }
}
