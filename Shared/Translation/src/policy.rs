use crate::{TargetLang, TranslateMode, TranslateTone};

/// Unified translation target & engine-mode policy shared by drawer and popup.
pub struct TranslatePolicy;

impl TranslatePolicy {
    pub fn resolve_target(force: TargetLang, text: &str) -> String {
        match force {
            TargetLang::Auto => detect_target_lang(text).to_string(),
            other => other.as_str().to_string(),
        }
    }

    pub fn resolve_mode(
        requested: TranslateMode,
        alt_mode: bool,
        has_glossary: bool,
        tone: TranslateTone,
        _target: &str,
        text: &str,
    ) -> String {
        match requested {
            TranslateMode::Fast => "fast".to_string(),
            TranslateMode::Papago => "papago".to_string(),
            TranslateMode::Deep => "deep".to_string(),
            TranslateMode::Wiki => "wiki".to_string(),
            _ => {
                if alt_mode
                    || has_glossary
                    || tone != TranslateTone::Default
                    || should_use_deep_translate(text)
                {
                    "deep".to_string()
                } else {
                    "fast".to_string()
                }
            }
        }
    }
}

pub fn detect_target_lang(text: &str) -> &'static str {
    let mut ko_count = 0usize;
    let mut alpha_num_count = 0usize;
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) || (0x3130..=0x318F).contains(&code) {
            ko_count += 1;
            alpha_num_count += 1;
        } else if ch.is_ascii_alphanumeric() {
            alpha_num_count += 1;
        }
    }
    if alpha_num_count > 0 && (ko_count as f32 / alpha_num_count as f32) >= 0.25 {
        "en"
    } else {
        "ko"
    }
}

pub fn long_source(text: &str) -> bool {
    text.lines().nth(8).is_some() || text.chars().nth(300).is_some()
}

pub fn should_use_deep_translate(text: &str) -> bool {
    if long_source(text) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    [
        "```",
        " => ",
        " -> ",
        "::",
        "fn ",
        "let mut ",
        "const ",
        "import ",
        "#include ",
        "def ",
        "function ",
        "0x",
        "traceback",
        "exception",
        "error:",
        "error[",
        "failed to ",
        "panic!",
        "panicked at",
        "segmentation fault",
        "permission denied",
        "stack trace",
        "errno",
        "http/",
        "api ",
        "sdk ",
        "json ",
        "sql ",
        "컴파일",
        "오류",
        "에러",
        "호출 스택",
        "엔드포인트",
        "프로토콜",
        "기술 문서",
    ]
    .iter()
    .any(|term| lower.contains(term))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_policy_auto_upgrades_to_deep_when_needed() {
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                false,
                false,
                TranslateTone::Default,
                "ko",
                "hello world"
            ),
            "fast"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                true,
                false,
                TranslateTone::Default,
                "ko",
                "hello"
            ),
            "deep"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                false,
                true,
                TranslateTone::Default,
                "ko",
                "hello"
            ),
            "deep"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                false,
                false,
                TranslateTone::Tech,
                "ko",
                "hello"
            ),
            "deep"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Papago,
                true,
                true,
                TranslateTone::Formal,
                "ko",
                "hello"
            ),
            "papago"
        );
    }

    #[test]
    fn detect_target_lang_switches_ko_and_en() {
        assert_eq!(detect_target_lang("안녕하세요 테스트"), "en");
        assert_eq!(detect_target_lang("Hello world"), "ko");
    }
}
