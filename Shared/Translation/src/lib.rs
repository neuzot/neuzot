//! Translation rules shared by the popup, settings editor and Drawer.
//! Provider execution and consent checks stay with the shell.
mod options;
mod policy;
mod request;
pub mod store;

pub use options::{TargetLang, TranslateMode, TranslateTone};
pub use policy::{TranslatePolicy, detect_target_lang, long_source, should_use_deep_translate};
pub use request::{
    BrowserContext, TranslateRequest, build_deep_translate_prompt, matching_glossary,
};
