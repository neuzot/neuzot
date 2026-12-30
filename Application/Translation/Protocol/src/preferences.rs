//! Only the shape of a preference change lives here. The AI provider owns
//! its value types and the service validates them against its own catalog.
use neuzot_translation::TranslateMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Choice<Model, Effort> {
    Model(Option<Model>),
    Effort(Option<Effort>),
}

/// Each edit carries the value the user saw. Model and effort choices are
/// bound to both the observed provider and its translation profile.
/// Consent is written exclusively by a separately approved transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Edit<Profile, Model, Effort> {
    Mode { before: TranslateMode, next: TranslateMode },
    Backend { before: String, next: String },
    Profile { backend: String, before: Profile, choice: Choice<Model, Effort> },
}
