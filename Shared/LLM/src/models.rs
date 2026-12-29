//! Model catalogs and constraints. Candidate order and effort come from the caller.
use crate::backend_display_name;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableModel {
    pub input_limit: Option<usize>,
    pub name: String,
    pub variants: Vec<(Option<Effort>, String)>,
}

impl AvailableModel {
    pub fn variant(&self, effort: Option<Effort>) -> Option<&str> {
        self.variants
            .iter()
            .find(|(level, _)| *level == effort)
            .map(|(_, id)| id.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    XHigh,
    Max,
    Ultra,
    Persistent,
}

impl Effort {
    pub const ALL: [Effort; 7] = [
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::XHigh,
        Effort::Max,
        Effort::Ultra,
        Effort::Persistent,
    ];

    pub fn parse(level: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.suffix() == level)
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
            Self::Max => "Max",
            Self::Ultra => "Ultra",
            Self::Persistent => "Persistent",
        }
    }

    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
            Self::Ultra => "ultra",
            Self::Persistent => "persistent",
        }
    }

    pub const fn is_high_tier(self) -> bool {
        !matches!(self, Self::Low | Self::Medium)
    }
}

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

/// One rule for the chat picker, translation picker and service-side check.
pub fn effort_choices(
    provider: &str,
    profile: &ModelProfile,
    catalog: &[AvailableModel],
) -> Vec<(usize, Effort)> {
    Effort::ALL
        .into_iter()
        .enumerate()
        .filter(|(_, effort)| {
            catalog.iter().any(|model| {
                let eligible = profile.model(provider).map_or_else(
                    || {
                        provider != "agy"
                            || model
                                .variants
                                .iter()
                                .any(|(_, id)| id.starts_with("gemini-"))
                    },
                    |id| model.contains(id),
                );
                eligible && model.supports(*effort)
            })
        })
        .collect()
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

    pub fn set_model(&mut self, provider: &str, model: Option<&AvailableModel>) {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection<T> {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub task: T,
    pub model_fixed: bool,
    pub effort_fixed: bool,
    pub input_limit: Option<usize>,
}

impl<T> Selection<T> {
    pub fn default_for(provider: &str, task: T) -> Self {
        Self {
            provider: provider.into(),
            model: None,
            effort: None,
            task,
            model_fixed: false,
            effort_fixed: false,
            input_limit: None,
        }
    }

    pub fn vendor(&self) -> &str {
        vendor(&self.provider, self.model.as_deref())
    }

    pub fn label(&self) -> String {
        let id = self
            .model
            .as_deref()
            .unwrap_or_else(|| backend_display_name(&self.provider));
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
        "gemini" => "Google",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChoiceError {
    NoCatalog,
    ModelUnavailable,
    EffortUnavailable,
    UnknownProvider,
}

impl AvailableModel {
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

pub fn select<T>(
    provider: &str,
    task: T,
    profile: &ModelProfile,
    catalog: &[AvailableModel],
    (preferred, level): (&[&str], Effort),
) -> Result<Selection<T>, ChoiceError> {
    let mut result = Selection::default_for(provider, task);
    match provider {
        "gemini" | "claude" => return Ok(result),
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
    let pick = |m: &AvailableModel| {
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
pub struct Alternative<T> {
    pub reason: ChoiceError,
    pub profile: ModelProfile,
    pub selection: Selection<T>,
}

pub fn alternative<T>(
    provider: &str,
    task: T,
    profile: &ModelProfile,
    catalog: &[AvailableModel],
    reason: ChoiceError,
    candidates: (&[&str], Effort),
) -> Option<Alternative<T>> {
    if !matches!(provider, "codex" | "agy") || catalog.is_empty() {
        return None;
    }
    let mut relaxed = profile.clone();
    if reason == ChoiceError::EffortUnavailable {
        relaxed.set_effort(provider, None);
    } else {
        relaxed.set_model(provider, None);
    }
    let selection = select(provider, task, &relaxed, catalog, candidates).ok()?;
    Some(Alternative {
        reason,
        profile: relaxed,
        selection,
    })
}

/// A preflight estimate, not measured token usage. Allow room for CLI instructions
/// and output. Never slice the current request or a selected file to fit it.
pub fn fits_input(text: &str, limit: Option<usize>) -> bool {
    fits_bytes(text.len(), limit)
}

pub fn fits_bytes(bytes: usize, limit: Option<usize>) -> bool {
    match limit {
        None => bytes <= 2 * 1024 * 1024,
        Some(n) => bytes.div_ceil(2) <= n.saturating_sub((n / 8).min(16_384)),
    }
}
