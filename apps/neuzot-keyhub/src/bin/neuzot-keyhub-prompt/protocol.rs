use std::fmt;

use neuzot_ui::UiLanguage;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

pub const MAX_REQUEST_BYTES: usize = 65_536;
pub const MAX_SECRET_BYTES: usize = 4_096;
pub const MIN_CREATE_BYTES: usize = 12;
pub const MAX_PASTE_BYTES: usize = 65_536;
pub const MAX_TITLE_CHARS: usize = 256;
pub const MAX_NAME_CHARS: usize = 128;
pub const MAX_ACCOUNT_CHARS: usize = 256;
pub const MAX_SITE_CHARS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Password,
    Create,
    Api,
    Add,
    Edit,
    Confirm,
    Reveal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Password,
    Token,
}

impl ItemKind {
    pub const fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Password => lang.pick("비밀번호", "Password"),
            Self::Token => lang.pick("토큰", "Token"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    Empty,
    TooLarge,
    MissingNewline,
    InvalidJson,
    InvalidField,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRequest {
    op: Op,
    title: String,
    #[serde(default)]
    kind: Option<ItemKind>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    existing: Option<Vec<[String; 3]>>,
    #[serde(default)]
    value: Option<String>,
}

impl Drop for RawRequest {
    fn drop(&mut self) {
        if let Some(value) = self.value.as_mut() {
            value.zeroize();
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetSummary {
    pub kind: Option<ItemKind>,
    pub name: String,
    pub account: String,
    pub site: String,
}

impl TargetSummary {
    pub fn has_details(&self) -> bool {
        self.kind.is_some()
            || !self.name.is_empty()
            || !self.account.is_empty()
            || !self.site.is_empty()
    }
}

/// Structurally typed per-operation request contract so invalid field
/// combinations cannot exist past protocol parsing.
pub enum PromptSpec {
    Password,
    Create,
    Api,
    Add {
        kind: Option<ItemKind>,
        initial_name: String,
        initial_account: String,
        initial_site: String,
        existing: Vec<[String; 3]>,
    },
    Edit {
        target: TargetSummary,
    },
    EditPassword {
        target: TargetSummary,
    },
    Confirm {
        target: TargetSummary,
    },
    Reveal {
        target: TargetSummary,
        value: Zeroizing<String>,
    },
}

pub struct Request {
    pub title: String,
    pub spec: PromptSpec,
}

impl Request {
    pub fn op(&self) -> Op {
        match &self.spec {
            PromptSpec::Password => Op::Password,
            PromptSpec::Create => Op::Create,
            PromptSpec::Api => Op::Api,
            PromptSpec::Add { .. } => Op::Add,
            PromptSpec::Edit { .. } | PromptSpec::EditPassword { .. } => Op::Edit,
            PromptSpec::Confirm { .. } => Op::Confirm,
            PromptSpec::Reveal { .. } => Op::Reveal,
        }
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Request").field("op", &self.op()).finish()
    }
}

pub enum Response {
    Value(Zeroizing<String>),
    EditPassword {
        value: Zeroizing<String>,
        keep_days: u16,
    },
    Add {
        name: String,
        account: String,
        site: String,
        value: Zeroizing<String>,
    },
    Confirm,
    Reveal,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(_) => f.write_str("Response::Value([redacted])"),
            Self::EditPassword { keep_days, .. } => f
                .debug_struct("Response::EditPassword")
                .field("keep_days", keep_days)
                .finish(),
            Self::Add { .. } => f.write_str("Response::Add([redacted])"),
            Self::Confirm => f.write_str("Response::Confirm"),
            Self::Reveal => f.write_str("Response::Reveal"),
        }
    }
}

impl Response {
    pub fn serialize_line(&self) -> Result<Zeroizing<Vec<u8>>, ()> {
        #[derive(Serialize)]
        struct ValueOut<'a> {
            value: &'a str,
        }
        #[derive(Serialize)]
        struct EditPasswordOut<'a> {
            value: &'a str,
            keep_days: u16,
        }
        #[derive(Serialize)]
        struct AddOut<'a> {
            name: &'a str,
            account: &'a str,
            site: &'a str,
            value: &'a str,
        }
        #[derive(Serialize)]
        struct ConfirmOut {
            confirmed: bool,
        }
        #[derive(Serialize)]
        struct EmptyOut {}

        let mut buf = Zeroizing::new(match self {
            Self::Value(value) => serde_json::to_vec(&ValueOut { value }).map_err(|_| ())?,
            Self::EditPassword { value, keep_days } => serde_json::to_vec(&EditPasswordOut {
                value,
                keep_days: *keep_days,
            })
            .map_err(|_| ())?,
            Self::Add {
                name,
                account,
                site,
                value,
            } => serde_json::to_vec(&AddOut {
                name,
                account,
                site,
                value,
            })
            .map_err(|_| ())?,
            Self::Confirm => serde_json::to_vec(&ConfirmOut { confirmed: true }).map_err(|_| ())?,
            Self::Reveal => serde_json::to_vec(&EmptyOut {}).map_err(|_| ())?,
        });
        buf.push(b'\n');
        Ok(buf)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    NameEmpty,
    NameTooLong(usize),
    NameInvalidChars,
    AccountTooLong(usize),
    AccountInvalidChars,
    SiteTooLong(usize),
    SiteInvalidChars,
    DuplicateEntry,
    SecretEmpty,
    SecretTooShort { min: usize, actual: usize },
    SecretTooLong { max: usize, actual: usize },
    SecretControlChars,
    SecretMismatch,
    ApiKeySpaces,
    ApiKeyNonPrintableAscii,
    KeepDaysEmpty,
    KeepDaysInvalidFormat,
    KeepDaysOutOfRange,
    PasteControlChars,
    PasteTooLarge,
    PasteInvalidUtf8,
}

impl ValidationError {
    pub fn message(self, lang: UiLanguage) -> String {
        match self {
            Self::NameEmpty => lang.pick("이름을 입력하세요.", "Enter a name.").into(),
            Self::NameTooLong(actual) => match lang {
                UiLanguage::Ko => {
                    format!(
                        "이름은 최대 {MAX_NAME_CHARS}자까지 입력할 수 있습니다 (현재 {actual}자)."
                    )
                }
                UiLanguage::En => {
                    format!(
                        "Name must be at most {MAX_NAME_CHARS} characters (currently {actual})."
                    )
                }
            },
            Self::NameInvalidChars => lang
                .pick(
                    "이름에 제어 문자나 방향 제어 문자를 넣을 수 없습니다.",
                    "Name cannot contain control or bidirectional override characters.",
                )
                .into(),
            Self::AccountTooLong(actual) => match lang {
                UiLanguage::Ko => format!(
                    "계정은 최대 {MAX_ACCOUNT_CHARS}자까지 입력할 수 있습니다 (현재 {actual}자)."
                ),
                UiLanguage::En => format!(
                    "Account must be at most {MAX_ACCOUNT_CHARS} characters (currently {actual})."
                ),
            },
            Self::AccountInvalidChars => lang
                .pick(
                    "계정에 제어 문자나 방향 제어 문자를 넣을 수 없습니다.",
                    "Account cannot contain control or bidirectional override characters.",
                )
                .into(),
            Self::SiteTooLong(actual) => match lang {
                UiLanguage::Ko => {
                    format!(
                        "사이트는 최대 {MAX_SITE_CHARS}자까지 입력할 수 있습니다 (현재 {actual}자)."
                    )
                }
                UiLanguage::En => {
                    format!(
                        "Site must be at most {MAX_SITE_CHARS} characters (currently {actual})."
                    )
                }
            },
            Self::SiteInvalidChars => lang
                .pick(
                    "사이트에 제어 문자나 방향 제어 문자를 넣을 수 없습니다.",
                    "Site cannot contain control or bidirectional override characters.",
                )
                .into(),
            Self::DuplicateEntry => lang
                .pick(
                    "같은 이름·계정·사이트 조합이 이미 등록되어 있습니다.",
                    "An entry with the same name, account, and site already exists.",
                )
                .into(),
            Self::SecretEmpty => lang.pick("값을 입력하세요.", "Enter a value.").into(),
            Self::SecretTooShort { min, actual } => match lang {
                UiLanguage::Ko => {
                    format!("암호는 최소 {min}바이트 이상이어야 합니다 (현재 {actual}바이트).")
                }
                UiLanguage::En => {
                    format!("Passphrase must be at least {min} bytes (currently {actual}).")
                }
            },
            Self::SecretTooLong { max, actual } => match lang {
                UiLanguage::Ko => {
                    format!("값은 최대 {max}바이트까지 입력할 수 있습니다 (현재 {actual}바이트).")
                }
                UiLanguage::En => {
                    format!("Value must be at most {max} bytes (currently {actual}).")
                }
            },
            Self::SecretControlChars => lang
                .pick(
                    "값에 줄바꿈(CR/LF)이나 NUL 문자를 넣을 수 없습니다.",
                    "Value cannot contain line breaks (CR/LF) or NUL characters.",
                )
                .into(),
            Self::SecretMismatch => lang
                .pick("두 암호가 일치하지 않습니다.", "Passphrases do not match.")
                .into(),
            Self::ApiKeySpaces => lang
                .pick(
                    "API 키에는 공백을 포함할 수 없습니다.",
                    "API keys cannot contain spaces.",
                )
                .into(),
            Self::ApiKeyNonPrintableAscii => lang
                .pick(
                    "API 키는 공백 없는 인쇄 가능한 ASCII 문자만 허용합니다.",
                    "API keys must use printable ASCII characters without spaces.",
                )
                .into(),
            Self::KeepDaysEmpty => lang
                .pick(
                    "이전 비밀번호 보관 일수(0 또는 1~365)를 입력하세요.",
                    "Enter previous password retention days (0 or 1–365).",
                )
                .into(),
            Self::KeepDaysInvalidFormat => lang
                .pick(
                    "보관 일수는 0 또는 1~365 사이의 정수만 입력할 수 있습니다.",
                    "Retention days must be a whole number: 0 or 1–365.",
                )
                .into(),
            Self::KeepDaysOutOfRange => lang
                .pick(
                    "보관 일수는 0(즉시 삭제) 또는 1~365일 범위여야 합니다.",
                    "Retention days must be 0 (remove immediately) or between 1 and 365.",
                )
                .into(),
            Self::PasteControlChars => lang
                .pick(
                    "줄바꿈이나 NUL 문자가 포함된 값은 붙여넣을 수 없습니다.",
                    "Cannot paste values containing line breaks or NUL characters.",
                )
                .into(),
            Self::PasteTooLarge => lang
                .pick("붙여넣은 값이 너무 큽니다.", "Pasted value is too large.")
                .into(),
            Self::PasteInvalidUtf8 => lang
                .pick(
                    "클립보드 내용이 올바른 UTF-8 텍스트가 아닙니다.",
                    "Clipboard content is not valid UTF-8 text.",
                )
                .into(),
        }
    }
}

pub fn has_forbidden_display_chars(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

pub fn has_forbidden_secret_bytes(s: &str) -> bool {
    s.bytes().any(|b| matches!(b, 0 | b'\r' | b'\n'))
}

pub fn validate_personal_secret(s: &str) -> Result<(), ValidationError> {
    if s.is_empty() {
        return Err(ValidationError::SecretEmpty);
    }
    if has_forbidden_secret_bytes(s) {
        return Err(ValidationError::SecretControlChars);
    }
    if s.len() > MAX_SECRET_BYTES {
        return Err(ValidationError::SecretTooLong {
            max: MAX_SECRET_BYTES,
            actual: s.len(),
        });
    }
    Ok(())
}

pub fn validate_create_passphrase(first: &str, second: &str) -> Result<(), ValidationError> {
    if first.is_empty() {
        return Err(ValidationError::SecretEmpty);
    }
    if has_forbidden_secret_bytes(first) || has_forbidden_secret_bytes(second) {
        return Err(ValidationError::SecretControlChars);
    }
    if first.len() < MIN_CREATE_BYTES {
        return Err(ValidationError::SecretTooShort {
            min: MIN_CREATE_BYTES,
            actual: first.len(),
        });
    }
    if first.len() > MAX_SECRET_BYTES {
        return Err(ValidationError::SecretTooLong {
            max: MAX_SECRET_BYTES,
            actual: first.len(),
        });
    }
    if first.len() != second.len() || !openssl::memcmp::eq(first.as_bytes(), second.as_bytes()) {
        return Err(ValidationError::SecretMismatch);
    }
    Ok(())
}

pub fn validate_api_key(s: &str) -> Result<(), ValidationError> {
    if s.is_empty() {
        return Err(ValidationError::SecretEmpty);
    }
    if has_forbidden_secret_bytes(s) {
        return Err(ValidationError::SecretControlChars);
    }
    if s.len() > MAX_SECRET_BYTES {
        return Err(ValidationError::SecretTooLong {
            max: MAX_SECRET_BYTES,
            actual: s.len(),
        });
    }
    if s.bytes().any(|b| matches!(b, b' ' | b'\t')) {
        return Err(ValidationError::ApiKeySpaces);
    }
    if !s.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ValidationError::ApiKeyNonPrintableAscii);
    }
    Ok(())
}

pub fn validate_add_fields(
    name: &str,
    account: &str,
    site: &str,
    secret: &str,
    existing: &[[String; 3]],
) -> Result<(String, String, String), ValidationError> {
    if has_forbidden_display_chars(name) {
        return Err(ValidationError::NameInvalidChars);
    }
    let name_t = name.trim();
    if name_t.is_empty() {
        return Err(ValidationError::NameEmpty);
    }
    let name_len = name_t.chars().count();
    if name_len > MAX_NAME_CHARS {
        return Err(ValidationError::NameTooLong(name_len));
    }

    if has_forbidden_display_chars(account) {
        return Err(ValidationError::AccountInvalidChars);
    }
    let account_t = account.trim();
    let account_len = account_t.chars().count();
    if account_len > MAX_ACCOUNT_CHARS {
        return Err(ValidationError::AccountTooLong(account_len));
    }

    if has_forbidden_display_chars(site) {
        return Err(ValidationError::SiteInvalidChars);
    }
    let site_t = site.trim();
    let site_len = site_t.chars().count();
    if site_len > MAX_SITE_CHARS {
        return Err(ValidationError::SiteTooLong(site_len));
    }

    if existing
        .iter()
        .any(|[en, ea, es]| en.trim() == name_t && ea.trim() == account_t && es.trim() == site_t)
    {
        return Err(ValidationError::DuplicateEntry);
    }

    validate_personal_secret(secret)?;

    Ok((name_t.to_owned(), account_t.to_owned(), site_t.to_owned()))
}

pub const DEFAULT_KEEP_DAYS: u16 = 7;
pub const MAX_KEEP_DAYS: u16 = 365;

pub fn parse_keep_days(raw: &str) -> Result<u16, ValidationError> {
    if has_forbidden_display_chars(raw) {
        return Err(ValidationError::KeepDaysInvalidFormat);
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::KeepDaysEmpty);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ValidationError::KeepDaysInvalidFormat);
    }
    let days = trimmed
        .parse::<u16>()
        .map_err(|_| ValidationError::KeepDaysOutOfRange)?;
    if days > MAX_KEEP_DAYS {
        return Err(ValidationError::KeepDaysOutOfRange);
    }
    Ok(days)
}

pub fn validate_paste(text: &str) -> Result<(), ValidationError> {
    if text.len() > MAX_PASTE_BYTES {
        return Err(ValidationError::PasteTooLarge);
    }
    if has_forbidden_secret_bytes(text) {
        return Err(ValidationError::PasteControlChars);
    }
    Ok(())
}

fn validate_optional_text(raw: Option<String>, max_chars: usize) -> Result<String, ProtocolError> {
    let Some(s) = raw else {
        return Ok(String::new());
    };
    if has_forbidden_display_chars(&s) {
        return Err(ProtocolError::InvalidField);
    }
    let trimmed = s.trim();
    if trimmed.chars().count() > max_chars {
        return Err(ProtocolError::InvalidField);
    }
    Ok(trimmed.to_owned())
}

pub fn parse_request(raw: &[u8]) -> Result<Request, ProtocolError> {
    if raw.is_empty() {
        return Err(ProtocolError::Empty);
    }
    if raw.len() > MAX_REQUEST_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    let Some(line) = raw.strip_suffix(b"\n") else {
        return Err(ProtocolError::MissingNewline);
    };
    if line.is_empty() || line.contains(&0) || line.contains(&b'\n') {
        return Err(ProtocolError::InvalidJson);
    }
    let mut parsed: RawRequest =
        serde_json::from_slice(line).map_err(|_| ProtocolError::InvalidJson)?;

    let title = parsed.title.trim().to_owned();
    if title.is_empty()
        || title.chars().count() > MAX_TITLE_CHARS
        || has_forbidden_display_chars(&title)
    {
        return Err(ProtocolError::InvalidField);
    }

    let name = validate_optional_text(parsed.name.take(), MAX_NAME_CHARS)?;
    let account = validate_optional_text(parsed.account.take(), MAX_ACCOUNT_CHARS)?;
    let site = validate_optional_text(parsed.site.take(), MAX_SITE_CHARS)?;

    let raw_existing = parsed.existing.take().unwrap_or_default();
    if parsed.op != Op::Add && !raw_existing.is_empty() {
        return Err(ProtocolError::InvalidField);
    }
    let mut existing = Vec::with_capacity(raw_existing.len());
    for [en, ea, es] in raw_existing {
        if has_forbidden_display_chars(&en)
            || has_forbidden_display_chars(&ea)
            || has_forbidden_display_chars(&es)
        {
            return Err(ProtocolError::InvalidField);
        }
        let n = en.trim().to_owned();
        let a = ea.trim().to_owned();
        let s = es.trim().to_owned();
        if n.chars().count() > MAX_NAME_CHARS
            || a.chars().count() > MAX_ACCOUNT_CHARS
            || s.chars().count() > MAX_SITE_CHARS
        {
            return Err(ProtocolError::InvalidField);
        }
        existing.push([n, a, s]);
    }

    let value = parsed.value.take().map(Zeroizing::new);
    if parsed.op != Op::Reveal && value.is_some() {
        return Err(ProtocolError::InvalidField);
    }

    let spec = match parsed.op {
        Op::Password => PromptSpec::Password,
        Op::Create => PromptSpec::Create,
        Op::Api => PromptSpec::Api,
        Op::Add => PromptSpec::Add {
            kind: parsed.kind,
            initial_name: name,
            initial_account: account,
            initial_site: site,
            existing,
        },
        Op::Edit if parsed.kind == Some(ItemKind::Password) => PromptSpec::EditPassword {
            target: TargetSummary {
                kind: parsed.kind,
                name,
                account,
                site,
            },
        },
        Op::Edit => PromptSpec::Edit {
            target: TargetSummary {
                kind: parsed.kind,
                name,
                account,
                site,
            },
        },
        Op::Confirm => PromptSpec::Confirm {
            target: TargetSummary {
                kind: parsed.kind,
                name,
                account,
                site,
            },
        },
        Op::Reveal => {
            let secret = value.ok_or(ProtocolError::InvalidField)?;
            validate_personal_secret(&secret).map_err(|_| ProtocolError::InvalidField)?;
            PromptSpec::Reveal {
                target: TargetSummary {
                    kind: parsed.kind,
                    name,
                    account,
                    site,
                },
                value: secret,
            }
        }
    };

    Ok(Request { title, spec })
}
