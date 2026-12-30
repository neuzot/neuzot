//! Bind Translation1 edits to the current provider types. Only the service
//! checks the authoritative catalog and commits changes under the config lock.
use super::ipc;
use neuzot_llm::{Effort as AiEffort, AvailableModel, ModelProfile};
#[cfg(any(feature = "service", feature = "ui"))]
use neuzot_llm::effort_choices;
#[cfg(feature = "service")]
use super::routing::Setup;
#[cfg(feature = "service")]
use neuzot_shell_common::config::try_update_app_config;
#[cfg(feature = "service")]
use std::io;

#[cfg(feature = "ui")]
mod editor;
#[cfg(feature = "ui")]
pub use editor::{CatalogUpdate, Field, List, Picker};
#[cfg(feature = "ui")]
pub(super) use editor::{CatalogLoad, Writes};

pub type Choice = ipc::preferences::Choice<AvailableModel, AiEffort>;
pub type Edit = ipc::preferences::Edit<ModelProfile, AvailableModel, AiEffort>;

pub fn drawer_mode() -> neuzot_translation::TranslateMode {
    neuzot_shell_common::config::load_app_config().translate.mode()
}

#[cfg(any(feature = "service", feature = "ui"))]
fn apply(
    choice: &Choice, backend: &str, before: &ModelProfile, models: &[AvailableModel],
) -> Option<ModelProfile> {
    if !matches!(backend, "agy" | "codex") { return None; }
    let mut next = before.clone();
    match choice {
        Choice::Model(model) => {
            if model.as_ref().is_some_and(|m| !models.contains(m)) { return None; }
            next.set_model(backend, model.as_ref());
        }
        Choice::Effort(level) => {
            if let Some(effort) = level
                && !effort_choices(backend, before, models).iter().any(|(_, e)| e == effort)
            {
                return None;
            }
            next.set_effort(backend, *level);
            if backend == "agy"
                && let Some(model) = models.iter().find(|m| m.contains(&before.agy_id))
            {
                next.set_model(backend, Some(model));
            }
        }
    }
    Some(next)
}

#[cfg(feature = "service")]
pub fn commit_if(
    edit: Edit,
    catalog: impl FnOnce(&str) -> Vec<AvailableModel>,
    before_write: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match edit {
        Edit::Mode { before, next } => try_update_app_config(|cfg| {
            use neuzot_translation::ModeError;
            cfg.translate.set_mode_if(before, next, before_write).map_err(|error| match error {
                ModeError::Conflict => neuzot_config::SaveFailure::Stale.at("mode", ""),
                ModeError::BeforeWrite(error) => error,
            })
        }),
        Edit::Backend { before, next } => {
            if !neuzot_llm::is_supported_backend(&next)
                || !neuzot_keyhub_client::providers().iter().any(|p| p.id == next && p.installed)
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            try_update_app_config(|cfg| {
                if cfg.translation_backend() != before {
                    return Err(neuzot_config::SaveFailure::Stale.at("backend", ""));
                }
                before_write()?;
                cfg.translate.backend = Some(next);
                Ok(())
            })
        }
        Edit::Profile { backend, before, choice } => {
            let current = Setup::load();
            if current.backend != backend || current.profile != before {
                return Err(neuzot_config::SaveFailure::PreLockStale.at("profile", ""));
            }
            // Never use a caller-provided model or arbitrary backend to
            // select a command. Re-resolve against the service catalog.
            if !matches!(backend.as_str(), "agy" | "codex") {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let models = match choice {
                Choice::Model(None) => Vec::new(),
                _ => catalog(&backend),
            };
            let next = apply(&choice, &backend, &before, &models)
                .ok_or_else(|| neuzot_config::SaveFailure::PreLockStale.at("catalog", ""))?;
            save_profile_if(&current, &next, before_write)
        }
    }
}

/// Both remembered approvals and explicit changes compare the translation
/// profile under the existing config lock. Never replace a newer edit.
#[cfg(feature = "service")]
pub(super) fn save_profile_if(
    previous: &Setup, next: &ModelProfile, before_write: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    try_update_app_config(|cfg| {
        let mut profiles = cfg.ai.profiles();
        if profiles.translation != previous.profile
            || cfg.translation_backend() != previous.backend
        {
            return Err(neuzot_config::SaveFailure::Stale.at("profile", ""));
        }
        before_write()?;
        profiles.translation.clone_from(next);
        // Do not remirror the chat client's legacy model fields.
        cfg.ai.profiles = Some(profiles);
        Ok(())
    })
}
