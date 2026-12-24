use crate::services::ai_backend::policy::{ModelProfile, Profiles};
use serde::{Deserialize, Serialize};

pub const APP_CONFIG_SCHEMA: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub backend: String,
    pub codex_model: Option<String>,
    pub agy_model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Profiles>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            backend: crate::services::ai_backend::DEFAULT_BACKEND_ID.to_string(),
            codex_model: None,
            agy_model: String::new(),
            profiles: None,
        }
    }
}

impl AiConfig {
    /// Legacy builds shared the selected model across chat and translation.
    /// Snapshot both once, before changing either of them.
    pub fn profiles(&self) -> Profiles {
        self.profiles.clone().unwrap_or_else(|| {
            let chat = ModelProfile::legacy(&self.agy_model, self.codex_model.as_deref());
            Profiles {
                translation: chat.clone(),
                chat,
            }
        })
    }

    pub fn set_profiles(&mut self, profiles: Profiles) {
        self.agy_model.clone_from(&profiles.chat.agy_id);
        self.codex_model.clone_from(&profiles.chat.codex_model);
        self.profiles = Some(profiles);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum AppsViewModeConfig {
    #[default]
    List,
    Grid,
    Files,
}

impl AppsViewModeConfig {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Grid => "grid",
            Self::Files => "files",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppsConfig {
    pub view_mode: AppsViewModeConfig,
    pub show_search: bool,
    pub show_hidden: bool,
    pub preview: bool,
}

impl Default for AppsConfig {
    fn default() -> Self {
        Self {
            view_mode: AppsViewModeConfig::List,
            show_search: true,
            show_hidden: false,
            preview: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TranslateConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawer_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub schema_version: u32,
    #[serde(alias = "cliBackend")]
    pub ai_backend_legacy: Option<String>,
    #[serde(alias = "agyModel")]
    pub agy_model_legacy: Option<String>,
    pub ai: AiConfig,
    pub apps: AppsConfig,
    pub translate: TranslateConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: APP_CONFIG_SCHEMA,
            ai_backend_legacy: None,
            agy_model_legacy: None,
            ai: AiConfig::default(),
            apps: AppsConfig::default(),
            translate: TranslateConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn normalize(mut self) -> Self {
        if self.schema_version == 0 {
            self.schema_version = APP_CONFIG_SCHEMA;
        }
        if let Some(legacy) = self.ai_backend_legacy.take() {
            let legacy = legacy.trim();
            if (!legacy.is_empty()
                && !crate::services::ai_backend::is_supported_backend(&self.ai.backend))
                || (self.ai.backend == crate::services::ai_backend::DEFAULT_BACKEND_ID
                    && crate::services::ai_backend::is_supported_backend(legacy))
            {
                self.ai.backend = legacy.to_string();
            }
        }
        if let Some(legacy) = self.agy_model_legacy.take() {
            let legacy = legacy.trim();
            if !legacy.is_empty() && self.ai.agy_model.trim().is_empty() {
                self.ai.agy_model = legacy.to_string();
            } else if self.ai.agy_model == "gemini-4-neon-medium" && !legacy.is_empty() {
                // Prefer explicit legacy key when present in old configs.
                self.ai.agy_model = legacy.to_string();
            }
        }
        if !crate::services::ai_backend::is_supported_backend(&self.ai.backend) {
            self.ai.backend = crate::services::ai_backend::DEFAULT_BACKEND_ID.to_string();
        }
        self
    }
}
