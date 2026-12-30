//! Resolve the method and ask for any missing consent before launching a CLI.
//! Both surfaces review the same immutable request. A retry is a new request.
use neuzot_config::language::UiLanguage;
use super::policy::Selection;
use neuzot_shell_common::services::ai_backend::{ChoiceMessage, split_notice};
use neuzot_llm::{ChoiceError, ModelProfile, backend_display_name, vendor};
use neuzot_translation::{TranslateMode, TranslateRequest};
#[cfg(feature = "service")]
use super::policy::{self, TranslationReason, TranslationTask};
#[cfg(feature = "service")]
use neuzot_llm::{AvailableModel, agy_turns, fits_input};
#[cfg(feature = "service")]
use neuzot_translation::{
    TranslatePolicy, TranslateTone, build_deep_translate_prompt, long_source, matching_glossary,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consent {
    general: String,
    backend: String,
    vendor: String,
}

impl Consent {
    pub fn pair(backend: &str, profile: &ModelProfile) -> Self {
        Self {
            general: "google".into(),
            backend: backend.into(),
            vendor: vendor(backend, profile.model(backend)).into(),
        }
    }
    fn path() -> std::path::PathBuf {
        neuzot_config::paths::config_path("translate_consent.json")
    }
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::path()).ok()?).ok()
    }
    #[cfg(feature = "service")]
    fn save_if_current(&self, previous: Option<&Self>) -> std::io::Result<()> {
        neuzot_config::try_update_json(Self::path(), |raw| {
            let current = if Self::path().try_exists()? {
                Some(serde_json::from_value::<Self>(raw.clone())?)
            } else {
                None
            };
            if current.as_ref() != previous {
                return Err(neuzot_config::SaveFailure::Stale.at("consent", ""));
            }
            let fields = raw.as_object_mut().ok_or(std::io::ErrorKind::InvalidData)?;
            fields.insert("general".into(), self.general.clone().into());
            fields.insert("backend".into(), self.backend.clone().into());
            fields.insert("vendor".into(), self.vendor.clone().into());
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    pub backend: String,
    pub profile: ModelProfile,
    pub consent: Option<Consent>,
}

impl Setup {
    pub fn load() -> Self {
        Self::from_config(&neuzot_shell_common::config::load_app_config())
    }

    pub(super) fn from_config(cfg: &neuzot_shell_common::config::AppConfig) -> Self {
        Self {
            backend: cfg.translation_backend(),
            profile: cfg.ai.profiles().translation,
            consent: Consent::load(),
        }
    }
    pub fn recipient(&self) -> String {
        let pair = Consent::pair(&self.backend, &self.profile);
        format!("{} ({})", backend_display_name(&self.backend), pair.vendor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Auto(Consent),
    Deep,
    Split(usize),
    Profile {
        reason: ChoiceError,
        profile: ModelProfile,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub req: TranslateRequest,
    pub selection: Selection,
    pub changes: Vec<Change>,
}

impl Plan {
    pub fn needs_review(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn can_save(&self) -> bool {
        self.changes.iter().any(|c| !matches!(c, Change::Split(_)))
    }

    pub fn explanation(&self, lang: UiLanguage) -> String {
        let mut lines = vec![];
        for change in &self.changes {
            lines.push(match change {
                Change::Auto(pair)=>format!("{} Google ↔ {} ({})",lang.pick("원문에 따라 자동 선택","Auto routing"),backend_display_name(&pair.backend),pair.vendor),
                Change::Deep=>lang.pick("선택한 번역기는 이 옵션을 지원하지 않습니다. 심층 번역으로 보낼까요?", "The selected service does not support these options. Use deep translation?").into(),
                Change::Profile{reason,..}=>reason.message(lang).into(),
                Change::Split(turns) => split_notice(*turns, lang),
            });
        }
        lines.push(format!(
            "{} {} · {}",
            lang.pick("이번 전송", "Send to"),
            self.selection.provider,
            self.selection.label()
        ));
        lines.join("\n")
    }

    pub fn remember(&self, setup: &mut Setup, mode: &mut TranslateMode) {
        for change in &self.changes {
            match change {
                Change::Auto(consent) => setup.consent = Some(consent.clone()),
                Change::Deep => *mode = TranslateMode::Deep,
                Change::Profile { profile, .. } => setup.profile = profile.clone(),
                Change::Split(_) => {}
            }
        }
    }

    /// A consent decision can update only the reviewed translation profile.
    /// Compare under the file lock so a newer settings edit always wins.
    #[cfg(feature = "service")]
    pub fn save_preferences(&self, previous: &Setup) -> std::io::Result<Setup> {
        self.save_preferences_if(previous, || Ok(()))
    }

    #[cfg(feature = "service")]
    pub fn save_preferences_if(
        &self, previous: &Setup, before_write: impl Fn() -> std::io::Result<()>,
    ) -> std::io::Result<Setup> {
        let mut next = previous.clone();
        let mut mode = TranslateMode::parse_or_default(&self.req.mode);
        self.remember(&mut next, &mut mode);
        if next.profile != previous.profile {
            super::preferences::save_profile_if(previous, &next.profile, &before_write)?;
        }
        if next.consent != previous.consent
            && let Some(consent) = &next.consent
        {
            before_write()?;
            consent.save_if_current(previous.consent.as_ref())?;
        }
        Ok(next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Choice(ChoiceError),
    TooLong,
}

impl Problem {
    pub fn message(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Choice(c) => c.message(lang),
            Self::TooLong => lang.pick(
                "입력 한도를 넘었습니다. 원문을 나눠서 번역하세요.",
                "Input too long. Split the source before translating.",
            ),
        }
    }
}

#[cfg(feature = "service")]
pub fn prepare(
    mut req: TranslateRequest,
    setup: &Setup,
    catalog: &[AvailableModel],
) -> Result<Plan, Problem> {
    let requested = TranslateMode::parse_or_default(&req.mode);
    let tone = TranslateTone::parse_or_default(&req.tone);
    req.cli_backend.clone_from(&setup.backend);
    req.glossary = matching_glossary(&req.source_text, &req.glossary);
    req.wiki_mode = requested == TranslateMode::Wiki;
    if !req.wiki_mode {
        req.browser_context = None;
        req.wiki_context.clear();
    } else {
        req.target_lang = "ko".into();
    }
    let mut changes = vec![];
    req.mode = TranslatePolicy::resolve_mode(
        requested,
        req.alt_mode,
        !req.glossary.is_empty(),
        tone,
        &req.target_lang,
        &req.source_text,
    );
    let tone_supported = tone == TranslateTone::Default
        || (requested == TranslateMode::Papago && tone == TranslateTone::Formal);
    if matches!(requested, TranslateMode::Fast | TranslateMode::Papago)
        && (req.alt_mode || !tone_supported)
    {
        changes.push(Change::Deep);
        req.mode = "deep".into();
    }
    let provider = match req.mode.as_str() {
        "fast" => "google",
        "papago" => "papago",
        _ => &setup.backend,
    };
    let task = if req.wiki_mode {
        TranslationTask::Wiki
    } else if requested == TranslateMode::Deep || req.alt_mode {
        // A deliberate Deep selection or a request for three renderings
        // prioritizes fidelity. Auto may also choose AI just for code or length.
        TranslationTask::PreciseTranslation
    } else {
        TranslationTask::Translation
    };
    let mut pair = Consent::pair(&setup.backend, &setup.profile);
    let route = match policy::select(
        provider,
        task,
        &setup.profile,
        catalog,
        &req.source_text,
    ) {
        Ok(choice) => choice,
        Err(reason) => {
            let proposal = policy::alternative(provider, task, &setup.profile, catalog, reason)
                .ok_or(Problem::Choice(reason))?;
            pair = Consent::pair(provider, &proposal.profile);
            changes.push(Change::Profile {
                reason,
                profile: proposal.profile,
            });
            proposal.selection
        }
    };
    let translation_reason = Some(if changes.contains(&Change::Deep) {
        TranslationReason::Unsupported
    } else if req.alt_mode && !req.wiki_mode {
        TranslationReason::Alternatives
    } else if requested != TranslateMode::Auto {
        TranslationReason::Manual
    } else if !req.glossary.is_empty() {
        TranslationReason::Glossary
    } else if tone != TranslateTone::Default {
        TranslationReason::Tone
    } else if req.mode == "fast" {
        TranslationReason::Simple
    } else if long_source(&req.source_text) {
        TranslationReason::Long
    } else {
        TranslationReason::Technical
    });
    let selection = Selection { route, translation_reason };
    if requested == TranslateMode::Auto && setup.consent.as_ref() != Some(&pair) {
        changes.push(Change::Auto(pair));
    }
    if matches!(provider, "google" | "papago") {
        req.glossary.clear();
        if req.source_text.len() >= 128 * 1024 || req.source_text.contains('\0') {
            return Err(Problem::TooLong);
        }
    } else {
        let prompt = build_deep_translate_prompt(&req);
        if !fits_input(&prompt, selection.input_limit) {
            return Err(Problem::TooLong);
        }
        let turns = agy_turns(provider, &prompt);
        if turns > 1 {
            changes.push(Change::Split(turns));
        }
    }
    Ok(Plan {
        req,
        selection,
        changes,
    })
}
