//! Native picker and pending edits. Persistence belongs to the service.
use super::{Choice, Edit, apply};
use crate::{TranslateState, ipc, remote::{self, TranslationEvent}, routing::Setup};
use neuzot_config::language::UiLanguage;
use neuzot_keyhub_client::{Provider, providers};
use neuzot_llm::{AvailableModel, effort_choices};
use neuzot_translation::{TranslateMode, document::OptionChange};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Writes {
    pub(crate) mode: Option<TranslateMode>,
    backend: bool,
    profile: bool,
}

impl Writes {
    pub(crate) fn provider_pending(&self) -> bool {
        self.backend || self.profile
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field { Mode, Backend, Profile }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List { Providers, Models, Efforts }

enum Row {
    Provider(Provider),
    Profile(Choice),
}

pub struct Picker {
    pub list: List,
    setup: Setup,
    choices: Vec<Row>,
    pub refresh: bool,
}

impl Picker {
    pub fn only_default(&self) -> bool { self.list != List::Providers && self.choices.len() == 1 }

    pub fn selected_provider(&self, row: usize) -> bool {
        matches!(self.choices.get(row), Some(Row::Provider(p)) if p.id == self.setup.backend)
    }

    pub fn labels(&self, lang: UiLanguage) -> impl Iterator<Item = String> + '_ {
        let backend = &self.setup.backend;
        let model = self.setup.profile.model(backend);
        let effort = self.setup.profile.effort(backend);
        let auto = lang.pick("자동", "Auto");
        self.choices.iter().map(move |choice| {
            let (active, text) = match choice {
                Row::Provider(p) => (p.id == *backend, p.name.as_str()),
                Row::Profile(Choice::Model(None)) => (model.is_none(), auto),
                Row::Profile(Choice::Model(Some(m))) => (model.is_some_and(|id| m.contains(id)), m.name.as_str()),
                Row::Profile(Choice::Effort(level)) => (*level == effort, level.map_or(auto, |e| e.display_name())),
            };
            if active { format!("✓ {text}") } else { text.into() }
        })
    }

    pub fn description(&self, lang: UiLanguage) -> String {
        let description = if self.list == List::Providers {
            if self.choices.is_empty() {
                lang.pick("설치된 지원 CLI가 없습니다.", "No supported CLI installed.")
            } else {
                lang.pick("드로어와 팝업의 심층 번역에 적용", "For deep translation in the drawer and popup")
            }
        } else if !matches!(self.setup.backend.as_str(), "agy" | "codex") {
            lang.pick("CLI 기본값을 사용합니다.", "Uses CLI defaults.")
        } else if self.refresh {
            lang.pick("목록이 비었습니다. 다시 열어 확인하세요.", "No models. Reopen to refresh.")
        } else {
            lang.pick("드로어와 팝업에 함께 적용", "Shared by drawer and popup")
        };
        format!("{} · {description}", self.setup.recipient())
    }
}

#[derive(PartialEq, Eq)]
pub enum CatalogUpdate { Ignore, Refresh, Ready }

#[derive(Default, PartialEq, Eq)]
pub(crate) enum CatalogLoad {
    #[default]
    Idle,
    Loading,
    Superseded,
}

impl TranslateState {
    pub fn with_preferences(mut self) -> Self {
        let cfg = neuzot_shell_common::config::load_app_config();
        self.setup = Setup::from_config(&cfg);
        self.document.force_mode = cfg.translate.mode();
        self
    }

    /// A review and a picker belong to the recipient that was shown.
    pub fn refresh_preferences(&mut self, tx: &Sender<TranslationEvent>) -> bool {
        let cfg = neuzot_shell_common::config::load_app_config();
        let setup = Setup::from_config(&cfg);
        let mode = if self.writes.mode.is_none() { cfg.translate.mode() } else { self.document.force_mode };
        let switched = self.setup.backend != setup.backend;
        let changed = self.replace_preferences(setup, mode);
        if switched && self.settings_open { self.load_catalog(tx.clone()); }
        changed
    }

    fn replace_preferences(&mut self, setup: Setup, mode: TranslateMode) -> bool {
        if self.setup == setup && self.document.force_mode == mode { return false; }
        self.cancel_review();
        if self.setup.backend != setup.backend {
            self.catalog.clear();
            // Drain the previous request before refreshing, even if the
            // user switches away and back to the same provider.
            if self.catalog_load == CatalogLoad::Loading {
                self.catalog_load = CatalogLoad::Superseded;
            }
        }
        self.setup = setup;
        self.document.force_mode = mode;
        true
    }

    pub fn change(&mut self, option: OptionChange) -> Option<Edit> {
        let before = self.document.force_mode;
        self.document.change(option);
        self.mode_edit(before)
    }

    pub(crate) fn mode_edit(&self, before: TranslateMode) -> Option<Edit> {
        let next = self.document.force_mode;
        (self.writes.mode.is_none() && before != next).then_some(Edit::Mode { before, next })
    }

    pub fn load_catalog(&mut self, tx: Sender<TranslationEvent>) {
        if self.catalog_load != CatalogLoad::Idle { return; }
        self.catalog_load = CatalogLoad::Loading;
        remote::catalog(self.setup.backend.clone(), tx);
    }

    pub fn apply_catalog(&mut self, backend: String, models: Vec<AvailableModel>) -> CatalogUpdate {
        match std::mem::take(&mut self.catalog_load) {
            CatalogLoad::Idle => return CatalogUpdate::Ignore,
            CatalogLoad::Superseded => return CatalogUpdate::Refresh,
            CatalogLoad::Loading if self.setup.backend != backend => return CatalogUpdate::Refresh,
            CatalogLoad::Loading => {}
        }
        self.catalog = models;
        if self.catalog.is_empty() { CatalogUpdate::Ignore } else { CatalogUpdate::Ready }
    }

    pub fn picker(&self, list: List) -> Picker {
        let models = &self.catalog;
        let backend = &self.setup.backend;
        let choices = match list {
            List::Providers => providers().into_iter().filter(|p| p.installed)
                .map(Row::Provider).collect(),
            List::Models => std::iter::once(None).chain(models.iter().cloned().map(Some))
                .map(Choice::Model).map(Row::Profile).collect(),
            List::Efforts => std::iter::once(None).chain(
                effort_choices(backend, &self.setup.profile, models).into_iter().map(|(_, e)| Some(e))
            ).map(Choice::Effort).map(Row::Profile).collect(),
        };
        Picker {
            list, choices, setup: self.setup.clone(),
            refresh: list != List::Providers && models.is_empty() && matches!(backend.as_str(), "agy" | "codex"),
        }
    }

    pub fn pick(&self, picker: &Picker, row: usize) -> Option<Edit> {
        if picker.setup != self.setup || self.writes.provider_pending() { return None; }
        match picker.choices.get(row)? {
            Row::Provider(p) => (p.id != self.setup.backend).then(|| Edit::Backend {
                before: self.setup.backend.clone(),
                next: p.id.clone(),
            }),
            Row::Profile(choice) => {
                apply(choice, &self.setup.backend, &self.setup.profile, &self.catalog)?;
                Some(Edit::Profile {
                    backend: self.setup.backend.clone(),
                    before: self.setup.profile.clone(),
                    choice: choice.clone(),
                })
            }
        }
    }

    pub fn save(&mut self, edit: Edit, tx: Sender<TranslationEvent>) {
        let field = match &edit {
            Edit::Mode { next, .. } => {
                if self.writes.mode.is_some() { return; }
                self.writes.mode = Some(*next);
                Field::Mode
            }
            Edit::Backend { .. } => {
                if self.writes.provider_pending() { return; }
                self.cancel_review();
                self.writes.backend = true;
                Field::Backend
            }
            Edit::Profile { .. } => {
                if self.writes.provider_pending() { return; }
                self.writes.profile = true;
                Field::Profile
            }
        };
        let notify = tx.clone();
        if let Err(error) = std::thread::Builder::new().name("translation-preference".into())
            .spawn(move || {
                let error = ipc::save_translation(&edit).err().as_ref().map(neuzot_config::SaveFailure::classify);
                let _ = notify.send(TranslationEvent::TranslatePreference { field, error });
            })
        {
            let _ = tx.send(TranslationEvent::TranslatePreference { field, error: Some(neuzot_config::SaveFailure::classify(&error)) });
        }
    }

    /// Coalesce rapid mode changes. Only a confirmed write can be the base
    /// of the next edit. A timeout, conflict or disconnect never retries.
    pub fn saved(&mut self, field: Field, ok: bool, tx: Sender<TranslationEvent>) -> bool {
        match field {
            Field::Mode => {
                let Some(confirmed) = self.writes.mode.take() else { return false };
                if ok && let Some(next) = self.mode_edit(confirmed) {
                    self.save(next, tx);
                    return false;
                }
            }
            Field::Backend => self.writes.backend = false,
            Field::Profile => self.writes.profile = false,
        }
        let changed = self.refresh_preferences(&tx);
        if !ok {
            // A rejected write may leave the same values on disk. Retire
            // the original review even if comparing those values is a no-op.
            self.cancel_review();
            return true;
        }
        if field == Field::Mode && !changed && self.document.preparing() {
            self.prepare(self.document.generation(), tx);
        }
        changed
    }
}
