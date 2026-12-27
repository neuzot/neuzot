#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateMode {
    Auto,
    Fast,
    Papago,
    Deep,
    Wiki,
}

impl TranslateMode {
    pub fn parse_or_default(s: &str) -> Self {
        match s {
            "fast" => Self::Fast,
            "papago" => Self::Papago,
            "deep" => Self::Deep,
            "wiki" => Self::Wiki,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fast => "fast",
            Self::Papago => "papago",
            Self::Deep => "deep",
            Self::Wiki => "wiki",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Fast,
            Self::Fast => Self::Papago,
            Self::Papago => Self::Deep,
            Self::Deep => Self::Wiki,
            Self::Wiki => Self::Auto,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Fast => "Google",
            Self::Papago => "Papago",
            Self::Deep => "LLM",
            Self::Wiki => "Wiki",
        }
    }

    pub fn drawer_label(self) -> &'static str {
        match self {
            Self::Auto => "엔진: Auto",
            Self::Fast => "엔진: Google",
            Self::Papago => "엔진: Papago",
            Self::Deep => "엔진: LLM",
            Self::Wiki => "Wiki",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetLang {
    Auto,
    En,
    Ko,
    Ja,
}

impl TargetLang {
    pub fn parse_or_default(s: &str) -> Self {
        match s {
            "en" => Self::En,
            "ko" => Self::Ko,
            "ja" => Self::Ja,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::En => "en",
            Self::Ko => "ko",
            Self::Ja => "ja",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::En,
            Self::En => Self::Ko,
            Self::Ko => Self::Ja,
            Self::Ja => Self::Auto,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::En => "EN",
            Self::Ko => "KO",
            Self::Ja => "JA",
        }
    }

    pub fn drawer_label(self) -> &'static str {
        match self {
            Self::Auto => "자동",
            Self::En => "영어",
            Self::Ko => "한국어",
            Self::Ja => "일본어",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateTone {
    Default,
    Formal,
    Tech,
    Casual,
}

impl TranslateTone {
    pub fn english_label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Formal => "Formal",
            Self::Tech => "Technical",
            Self::Casual => "Concise",
        }
    }

    pub fn parse_or_default(s: &str) -> Self {
        match s {
            "formal" => Self::Formal,
            "tech" => Self::Tech,
            "casual" => Self::Casual,
            _ => Self::Default,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Formal => "formal",
            Self::Tech => "tech",
            Self::Casual => "casual",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Default => Self::Formal,
            Self::Formal => Self::Tech,
            Self::Tech => Self::Casual,
            Self::Casual => Self::Default,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Default => "기본",
            Self::Formal => "격식",
            Self::Tech => "개발",
            Self::Casual => "간결",
        }
    }

    pub fn drawer_label(self) -> &'static str {
        match self {
            Self::Default => "말투: 기본",
            Self::Formal => "말투: 격식",
            Self::Tech => "말투: 개발",
            Self::Casual => "말투: 간결",
        }
    }
}
