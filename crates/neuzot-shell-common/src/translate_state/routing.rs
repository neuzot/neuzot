//! Resolve the method and ask for any missing consent before launching a CLI.
//! Both surfaces review the same immutable request. A retry is a new request.
use super::{TranslateMode, TranslatePolicy, TranslateTone};
use crate::{
    config::UiLanguage,
    services::{
        ai_backend::{
            AvailableModel, agy_turns, backend_display_name,
            context::fits_input,
            policy::{self, ChoiceError, ModelProfile, Selection, Task, TranslationReason},
            split_notice,
        },
        translate_provider::{
            TranslateRequest, build_deep_translate_prompt, long_source, matching_glossary,
        },
    },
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
            vendor: policy::vendor(backend, profile.model(backend)).into(),
        }
    }
    fn path() -> std::path::PathBuf {
        crate::paths::rice_config_file("translate_consent.json")
    }
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::path()).ok()?).ok()
    }
    pub fn save(&self) -> std::io::Result<()> {
        crate::config::update_json(Self::path(), |raw| {
            *raw = serde_json::to_value(self)?;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    pub backend: String,
    pub profile: ModelProfile,
    pub consent: Option<Consent>,
}

impl Setup {
    pub fn load() -> Self {
        Self {
            backend: crate::keyhub::translation_backend(),
            profile: crate::config::load_app_config().ai.profiles().translation,
            consent: Consent::load(),
        }
    }
    pub fn recipient(&self) -> String {
        let pair = Consent::pair(&self.backend, &self.profile);
        format!("{} ({})", backend_display_name(&self.backend), pair.vendor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Auto(Consent),
    Deep,
    Split(usize),
    Profile {
        reason: ChoiceError,
        profile: ModelProfile,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub req: TranslateRequest,
    pub selection: Selection,
    pub changes: Vec<Change>,
}

impl Plan {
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
        Task::Wiki
    } else if requested == TranslateMode::Deep || req.alt_mode {
        // A deliberate Deep selection or a request for three renderings
        // prioritizes fidelity. Auto may also choose AI just for code or length.
        Task::PreciseTranslation
    } else {
        Task::Translation
    };
    let mut pair = Consent::pair(&setup.backend, &setup.profile);
    let mut selection = match policy::select_for_input(
        provider,
        task,
        &setup.profile,
        catalog,
        Some(&req.source_text),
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
    selection.translation_reason = Some(if changes.contains(&Change::Deep) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::translate_provider::BrowserContext;

    fn request(source: &str) -> TranslateRequest {
        TranslateRequest {
            source_text: source.into(),
            mode: "auto".into(),
            target_lang: "ja".into(),
            tone: "default".into(),
            alt_mode: false,
            wiki_mode: false,
            wiki_context: "private".into(),
            browser_context: Some(Box::new(BrowserContext {
                before: "private".into(),
                ..Default::default()
            })),
            glossary: vec![
                ("cat".into(), "고양이".into()),
                ("drawer".into(), "드로어".into()),
            ],
            cli_backend: String::new(),
        }
    }
    #[test]
    fn short_source_uses_fast_variant_without_overriding_explicit_effort_or_model() {
        let catalog = crate::services::ai_backend::parse_agy_models(concat!(
            "gemini-4-neon-low\tGemini Neon (Low)\n",
            "gemini-4-neon-medium\tGemini Neon (Medium)\n",
            "gemini-4-hydrogen-low\tGemini Hydrogen (Low)",
        ));
        let mut setup = Setup {
            backend: "agy".into(),
            ..Default::default()
        };
        for mode in ["auto", "wiki"] {
            for (source, expected) in [
                (format!("cat {}", "글".repeat(296)), "gemini-4-hydrogen-low"),
                ("글".repeat(301), "gemini-4-neon-low"),
                ("line\n".repeat(9), "gemini-4-neon-low"),
            ] {
                let mut req = request(&source);
                req.mode = mode.into();
                let picked = prepare(req, &setup, &catalog).unwrap().selection;
                assert_eq!(picked.model.as_deref(), Some(expected));
                assert!(!picked.model_fixed && !picked.effort_fixed);
            }
        }
        setup.profile = ModelProfile::legacy("gemini-4-neon-medium", None);
        let picked = prepare(request("drawer"), &setup, &catalog)
            .unwrap()
            .selection;
        assert!(picked.model_fixed && picked.effort_fixed);
        assert_eq!(picked.model.as_deref(), Some("gemini-4-neon-medium"));
    }

    #[test]
    fn explicit_deep_and_alternatives_prefer_medium_but_keep_pins_and_consent() {
        let catalog = crate::services::ai_backend::parse_agy_models(concat!(
            "gemini-4-neon-low\tGemini Neon (Low)\n",
            "gemini-4-neon-medium\tGemini Neon (Medium)\n",
            "gemini-4-hydrogen-low\tGemini Hydrogen (Low)",
        ));
        let mut setup = Setup {
            backend: "agy".into(),
            ..Default::default()
        };
        for (mode, alt) in [("auto", true), ("deep", false), ("papago", true)] {
            let mut req = request("Please finish by Friday.");
            req.mode = mode.into();
            req.alt_mode = alt;
            let plan = prepare(req, &setup, &catalog).unwrap();
            assert_eq!(plan.selection.task, Task::PreciseTranslation);
            assert_eq!(
                plan.selection.model.as_deref(),
                Some("gemini-4-neon-medium")
            );
            match mode {
                "auto" => assert!(matches!(plan.changes.as_slice(), [Change::Auto(_)])),
                "papago" => assert_eq!(plan.changes, [Change::Deep]),
                _ => assert!(plan.changes.is_empty()),
            }
        }
        let mut req = request("cat");
        req.alt_mode = true;
        req.mode = "wiki".into();
        let wiki = prepare(req.clone(), &setup, &catalog).unwrap();
        assert_eq!(wiki.selection.task, Task::Wiki);
        assert_eq!(
            wiki.selection.model.as_deref(),
            Some("gemini-4-hydrogen-low")
        );
        req.mode = "deep".into();
        setup.profile = ModelProfile::legacy("gemini-4-hydrogen-low", None);
        let pinned = prepare(req.clone(), &setup, &catalog).unwrap();
        assert_eq!(
            pinned.selection.model.as_deref(),
            Some("gemini-4-hydrogen-low")
        );
        assert!(pinned.selection.model_fixed && pinned.selection.effort_fixed);
        setup.profile = ModelProfile::legacy("unavailable", None);
        let proposal = prepare(req, &setup, &catalog).unwrap();
        assert!(matches!(
            proposal.changes.as_slice(),
            [Change::Profile { .. }]
        ));
        assert_eq!(
            proposal.selection.model.as_deref(),
            Some("gemini-4-neon-medium")
        );
    }

    #[test]
    fn split_translation_requires_one_time_confirmation_only() {
        let models =
            crate::services::ai_backend::parse_agy_models("gemini-4-neon-low\tGemini Neon (Low)");
        let mut setup = Setup {
            backend: "agy".into(),
            ..Default::default()
        };
        let mut req = request(&"본문".repeat(40_000));
        req.mode = "deep".into();
        let plan = prepare(req, &setup, &models).unwrap();
        assert_eq!(plan.changes, [Change::Split(2)]);
        assert!(!plan.can_save());
        assert!(plan.explanation(UiLanguage::Ko).contains("AGY × 2"));
        let previous = setup.clone();
        let mut mode = TranslateMode::Deep;
        plan.remember(&mut setup, &mut mode);
        assert_eq!(setup, previous);
        assert_eq!(mode, TranslateMode::Deep);
    }

    #[test]
    fn consent_is_bound_to_service_and_vendor_and_explicit_modes_win() {
        let mut setup = Setup {
            backend: "gemini".into(),
            ..Default::default()
        };
        let plan = prepare(request("concatenate"), &setup, &[]).unwrap();
        assert_eq!(plan.selection.provider, "google");
        assert_eq!(plan.changes.len(), 1);
        assert!(plan.req.glossary.is_empty());
        assert!(plan.req.browser_context.is_none());
        plan.remember(&mut setup, &mut TranslateMode::Auto);
        let plan = prepare(request("Drawer!"), &setup, &[]).unwrap();
        assert!(plan.changes.is_empty());
        assert_eq!(plan.req.glossary, vec![("drawer".into(), "드로어".into())]);
        assert!(plan.req.wiki_context.is_empty());
        assert_eq!(plan.selection.provider, "gemini");
        setup.backend = "agy".into();
        let plan = prepare(request("hello"), &setup, &[]).unwrap();
        assert_eq!(plan.changes.len(), 1);
        plan.remember(&mut setup, &mut TranslateMode::Auto);
        setup.profile.agy_id = "claude-opus".into();
        assert_eq!(
            prepare(request("hello"), &setup, &[])
                .unwrap()
                .changes
                .len(),
            1
        );
        for mode in ["fast", "papago"] {
            let mut req = request("Error: too many files");
            req.mode = mode.into();
            let direct = prepare(req.clone(), &setup, &[]).unwrap();
            assert!(direct.changes.is_empty());
            assert_eq!(direct.req.mode, mode);
            setup.backend = "claude".into();
            req.alt_mode = true;
            let ask = prepare(req, &setup, &[]).unwrap();
            assert_eq!(ask.changes, vec![Change::Deep]);
            assert_eq!(ask.selection.provider, "claude");
        }
    }

    #[test]
    fn thresholds_are_unicode_and_only_explicit_wiki_gets_web_context() {
        let setup = Setup {
            backend: "gemini".into(),
            ..Default::default()
        };
        for (source, method) in [
            ("한".repeat(300), "fast"),
            ("한".repeat(301), "deep"),
            ("a\n".repeat(8), "fast"),
            ("a\n".repeat(9), "deep"),
            ("error[E0001]".into(), "deep"),
            ("fn main() {}".into(), "deep"),
        ] {
            assert_eq!(
                prepare(request(&source), &setup, &[]).unwrap().req.mode,
                method
            );
        }
        let mut req = request("DMA-BUF");
        req.mode = "deep".into();
        let plan = prepare(req.clone(), &setup, &[]).unwrap();
        assert!(!plan.req.wiki_mode);
        assert!(!build_deep_translate_prompt(&plan.req).contains("private"));
        assert_eq!(plan.req.target_lang, "ja");
        req.mode = "wiki".into();
        let plan = prepare(req, &setup, &[]).unwrap();
        assert!(plan.req.wiki_mode);
        assert_eq!(plan.req.target_lang, "ko");
        assert!(build_deep_translate_prompt(&plan.req).contains("private"));
    }

    #[test]
    fn details_explain_why_without_echoing_source_or_glossary() {
        use crate::services::ai_backend::execution::Report;
        let setup = Setup {
            backend: "gemini".into(),
            ..Setup::default()
        };
        for (text, expected) in [
            ("hello", TranslationReason::Simple),
            ("cat", TranslationReason::Glossary),
            ("error: invalid", TranslationReason::Technical),
            (&"z".repeat(301), TranslationReason::Long),
        ] {
            let plan = prepare(request(text), &setup, &[]).unwrap();
            assert_eq!(plan.selection.translation_reason, Some(expected));
            let details = Report::default().details(&plan.selection, UiLanguage::Ko);
            assert!(details.contains(expected.label(UiLanguage::Ko)));
            assert!(!details.contains(text) && !details.contains("고양이"));
        }
    }
}
