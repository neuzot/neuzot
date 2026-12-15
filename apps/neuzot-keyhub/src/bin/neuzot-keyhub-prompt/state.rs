use std::fmt;

use eframe::egui::{self, Event, ImeEvent, Key, Modifiers};
use zeroize::{Zeroize, Zeroizing};

use super::protocol::{
    DEFAULT_KEEP_DAYS, ItemKind, PromptSpec, Request, Response, TargetSummary, ValidationError,
    parse_keep_days, validate_add_fields, validate_api_key, validate_create_passphrase,
    validate_paste, validate_personal_secret,
};

#[derive(Default)]
pub struct SecretBuf(Zeroizing<String>);

impl SecretBuf {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn as_mut_string(&mut self) -> &mut String {
        &mut self.0
    }

    pub fn clone_zeroizing(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.as_str().to_owned())
    }

    pub fn zeroize_now(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBuf([redacted])")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusField {
    PrimaryInput,
    SecondaryInput,
    KeepDays,
    Name,
    Account,
    Site,
    Secret,
    Cancel,
    RevealToggle,
}

impl FocusField {
    pub fn egui_id(self) -> egui::Id {
        let tag = match self {
            Self::PrimaryInput => "keyhub_prompt_primary_input",
            Self::SecondaryInput => "keyhub_prompt_secondary_input",
            Self::KeepDays => "keyhub_prompt_keep_days",
            Self::Name => "keyhub_prompt_name",
            Self::Account => "keyhub_prompt_account",
            Self::Site => "keyhub_prompt_site",
            Self::Secret => "keyhub_prompt_secret",
            Self::Cancel => "keyhub_prompt_cancel",
            Self::RevealToggle => "keyhub_prompt_reveal_toggle",
        };
        egui::Id::NULL.with(tag)
    }
}

pub enum PromptForm {
    Password {
        secret: SecretBuf,
        show_secret: bool,
    },
    Create {
        current: Option<SecretBuf>,
        first: SecretBuf,
        confirm: SecretBuf,
        show_secret: bool,
    },
    Api {
        secret: SecretBuf,
        show_secret: bool,
    },
    Add {
        kind: Option<ItemKind>,
        name: String,
        account: String,
        site: String,
        secret: SecretBuf,
        existing: Vec<[String; 3]>,
        show_secret: bool,
    },
    Edit {
        target: TargetSummary,
        secret: SecretBuf,
        show_secret: bool,
    },
    EditPassword {
        target: TargetSummary,
        secret: SecretBuf,
        keep_days_input: String,
        show_secret: bool,
    },
    Confirm {
        target: TargetSummary,
    },
    Reveal {
        target: TargetSummary,
        value: Zeroizing<String>,
        revealed: bool,
    },
}

impl PromptForm {
    pub fn from_spec(spec: PromptSpec) -> Self {
        match spec {
            PromptSpec::Password => Self::Password {
                secret: SecretBuf::default(),
                show_secret: false,
            },
            PromptSpec::Create | PromptSpec::Change => Self::Create {
                current: matches!(spec, PromptSpec::Change).then(SecretBuf::default),
                first: SecretBuf::default(),
                confirm: SecretBuf::default(),
                show_secret: false,
            },
            PromptSpec::Api => Self::Api {
                secret: SecretBuf::default(),
                show_secret: false,
            },
            PromptSpec::Add {
                kind,
                initial_name,
                initial_account,
                initial_site,
                existing,
            } => Self::Add {
                kind,
                name: initial_name,
                account: initial_account,
                site: initial_site,
                secret: SecretBuf::default(),
                existing,
                show_secret: false,
            },
            PromptSpec::Edit { target } => Self::Edit {
                target,
                secret: SecretBuf::default(),
                show_secret: false,
            },
            PromptSpec::EditPassword { target } => Self::EditPassword {
                target,
                secret: SecretBuf::default(),
                keep_days_input: DEFAULT_KEEP_DAYS.to_string(),
                show_secret: false,
            },
            PromptSpec::Confirm { target } => Self::Confirm { target },
            PromptSpec::Reveal { target, value } => Self::Reveal {
                target,
                value,
                revealed: false,
            },
        }
    }

    pub fn initial_focus(&self) -> FocusField {
        match self {
            Self::Create {
                current: Some(_), ..
            } => FocusField::Secret,
            Self::Password { .. }
            | Self::Create { .. }
            | Self::Api { .. }
            | Self::Edit { .. }
            | Self::EditPassword { .. } => FocusField::PrimaryInput,
            Self::Add { .. } => FocusField::Name,
            Self::Confirm { .. } => FocusField::Cancel,
            Self::Reveal { .. } => FocusField::RevealToggle,
        }
    }

    pub fn accepts_paste(&self) -> bool {
        !matches!(self, Self::Confirm { .. } | Self::Reveal { .. })
    }

    pub fn is_destructive(&self) -> bool {
        matches!(self, Self::Confirm { .. })
    }

    pub fn hide_secret(&mut self) {
        match self {
            Self::Password { show_secret, .. }
            | Self::Create { show_secret, .. }
            | Self::Api { show_secret, .. }
            | Self::Add { show_secret, .. }
            | Self::Edit { show_secret, .. }
            | Self::EditPassword { show_secret, .. } => {
                *show_secret = false;
            }
            Self::Reveal { revealed, .. } => {
                *revealed = false;
            }
            Self::Confirm { .. } => {}
        }
    }

    #[cfg(test)]
    pub fn is_secret_visible(&self) -> bool {
        match self {
            Self::Password { show_secret, .. }
            | Self::Create { show_secret, .. }
            | Self::Api { show_secret, .. }
            | Self::Add { show_secret, .. }
            | Self::Edit { show_secret, .. }
            | Self::EditPassword { show_secret, .. } => *show_secret,
            Self::Reveal { revealed, .. } => *revealed,
            Self::Confirm { .. } => false,
        }
    }

    pub fn zeroize_secrets(&mut self) {
        match self {
            Self::Password { secret, .. }
            | Self::Api { secret, .. }
            | Self::Add { secret, .. }
            | Self::Edit { secret, .. }
            | Self::EditPassword { secret, .. } => secret.zeroize_now(),
            Self::Create {
                current,
                first,
                confirm,
                ..
            } => {
                if let Some(current) = current {
                    current.zeroize_now();
                }
                first.zeroize_now();
                confirm.zeroize_now();
            }
            Self::Reveal { value, .. } => value.zeroize(),
            Self::Confirm { .. } => {}
        }
    }

    pub fn validate_and_build_response(&self) -> Result<Response, ValidationError> {
        match self {
            Self::Password { secret, .. } | Self::Edit { secret, .. } => {
                validate_personal_secret(secret.as_str())?;
                Ok(Response::Value(secret.clone_zeroizing()))
            }
            Self::EditPassword {
                secret,
                keep_days_input,
                ..
            } => {
                validate_personal_secret(secret.as_str())?;
                let keep_days = parse_keep_days(keep_days_input)?;
                Ok(Response::EditPassword {
                    value: secret.clone_zeroizing(),
                    keep_days,
                })
            }
            Self::Create {
                current,
                first,
                confirm,
                ..
            } => {
                if let Some(current) = current {
                    validate_personal_secret(current.as_str())?;
                }
                validate_create_passphrase(first.as_str(), confirm.as_str())?;
                let value = first.clone_zeroizing();
                Ok(match current {
                    Some(current) => Response::Change {
                        current: current.clone_zeroizing(),
                        value,
                    },
                    None => Response::Value(value),
                })
            }
            Self::Api { secret, .. } => {
                validate_api_key(secret.as_str())?;
                Ok(Response::Value(secret.clone_zeroizing()))
            }
            Self::Add {
                name,
                account,
                site,
                secret,
                existing,
                ..
            } => {
                let (name, account, site) =
                    validate_add_fields(name, account, site, secret.as_str(), existing)?;
                Ok(Response::Add {
                    name,
                    account,
                    site,
                    value: secret.clone_zeroizing(),
                })
            }
            Self::Confirm { .. } => Ok(Response::Confirm),
            Self::Reveal { .. } => Ok(Response::Reveal),
        }
    }

    pub fn error_focus_field(&self, err: ValidationError) -> FocusField {
        match (self, err) {
            (
                Self::Add { .. },
                ValidationError::NameEmpty
                | ValidationError::NameTooLong(_)
                | ValidationError::NameInvalidChars
                | ValidationError::DuplicateEntry,
            ) => FocusField::Name,
            (
                Self::Add { .. },
                ValidationError::AccountTooLong(_) | ValidationError::AccountInvalidChars,
            ) => FocusField::Account,
            (
                Self::Add { .. },
                ValidationError::SiteTooLong(_) | ValidationError::SiteInvalidChars,
            ) => FocusField::Site,
            (Self::Add { .. }, _) => FocusField::Secret,
            (
                Self::EditPassword { .. },
                ValidationError::KeepDaysEmpty
                | ValidationError::KeepDaysInvalidFormat
                | ValidationError::KeepDaysOutOfRange,
            ) => FocusField::KeepDays,
            (
                Self::Create {
                    current: Some(current),
                    ..
                },
                _,
            ) if validate_personal_secret(current.as_str()).is_err() => FocusField::Secret,
            (Self::Create { .. }, ValidationError::SecretMismatch) => FocusField::SecondaryInput,
            (Self::Create { .. }, _) => FocusField::PrimaryInput,
            (Self::Confirm { .. }, _) => FocusField::Cancel,
            (Self::Reveal { .. }, _) => FocusField::RevealToggle,
            _ => FocusField::PrimaryInput,
        }
    }

    pub fn initial_window_size(&self) -> [f32; 2] {
        match self {
            Self::Password { .. } | Self::Api { .. } => [460.0, 260.0],
            Self::Create {
                current: Some(_), ..
            } => [480.0, 480.0],
            Self::Create { .. } => [460.0, 364.0],
            Self::Edit { .. } => [460.0, 384.0],
            Self::EditPassword { .. } => [480.0, 484.0],
            Self::Add { .. } => [480.0, 504.0],
            Self::Confirm { .. } => [460.0, 320.0],
            Self::Reveal { .. } => [460.0, 416.0],
        }
    }
}

#[derive(Debug)]
pub enum Outcome {
    Submitted(Response),
    Cancelled,
}

pub struct PromptState {
    pub title: String,
    pub form: PromptForm,
    pub error: Option<ValidationError>,
    pub outcome: Option<Outcome>,
    pub focused: bool,
    pub initial_focus_done: bool,
    pub requested_focus: Option<FocusField>,
    pub ime_composing: bool,
    held_action_keys: [bool; 2], // [Enter, Space]
    pub enter_pressed_fresh: bool,
    pub esc_pressed_fresh: bool,
    pub paste_epoch: u64,
}

impl fmt::Debug for PromptState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptState")
            .field("focused", &self.focused)
            .field("has_error", &self.error.is_some())
            .field("has_outcome", &self.outcome.is_some())
            .finish()
    }
}

impl Drop for PromptState {
    fn drop(&mut self) {
        self.form.zeroize_secrets();
    }
}

impl PromptState {
    pub fn new(request: Request) -> Self {
        let form = PromptForm::from_spec(request.spec);
        Self {
            title: request.title,
            form,
            error: None,
            outcome: None,
            focused: true,
            initial_focus_done: false,
            requested_focus: None,
            ime_composing: false,
            held_action_keys: [false; 2],
            enter_pressed_fresh: false,
            esc_pressed_fresh: false,
            paste_epoch: 0,
        }
    }

    pub fn on_focus_changed(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.form.hide_secret();
            self.held_action_keys = [false; 2];
            self.ime_composing = false;
            self.paste_epoch = self.paste_epoch.wrapping_add(1);
        }
    }

    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Single explicit submit path for both mouse and keyboard interactions.
    pub fn submit(&mut self) -> bool {
        if self.outcome.is_some() {
            return false;
        }
        match self.form.validate_and_build_response() {
            Ok(response) => {
                self.error = None;
                self.outcome = Some(Outcome::Submitted(response));
                true
            }
            Err(err) => {
                self.error = Some(err);
                self.requested_focus = Some(self.form.error_focus_field(err));
                false
            }
        }
    }

    pub fn cancel(&mut self) {
        if self.outcome.is_none() {
            self.outcome = Some(Outcome::Cancelled);
        }
    }

    /// Filters raw input before `egui::InputState::begin_pass`:
    /// - Updates focus state and remasks revealed secrets without losing drafts.
    /// - Tracks Korean IME composition state so `Esc` does not abort active preedit.
    /// - Strips `Copy`/`Cut` events unconditionally (no clipboard output).
    /// - Intercepts `Ctrl+V`/`Shift+Insert`/`Key::Paste` to trigger read-only
    ///   Wayland paste.
    /// - Rejects pasted text containing CR/LF/NUL or exceeding the safe cap
    ///   without silent truncation.
    /// - Never lets `Enter`/`Space` key repeats reach destructive actions.
    pub fn filter_raw_input(
        &mut self,
        raw_input: &mut egui::RawInput,
        focused_widget: Option<egui::Id>,
        mut on_paste_request: impl FnMut(egui::Id, u64),
    ) {
        self.enter_pressed_fresh = false;
        self.esc_pressed_fresh = false;

        let mut filtered = Vec::with_capacity(raw_input.events.len());
        let events = std::mem::take(&mut raw_input.events);

        for event in events {
            match event {
                Event::WindowFocused(focused) => {
                    self.on_focus_changed(focused);
                    filtered.push(Event::WindowFocused(focused));
                }
                Event::Ime(ref ime) => {
                    match ime {
                        ImeEvent::Preedit { text, .. } => {
                            self.ime_composing = !text.is_empty();
                        }
                        ImeEvent::Commit(_) => {
                            self.ime_composing = false;
                        }
                        _ => {}
                    }
                    filtered.push(event);
                }
                Event::Copy | Event::Cut => {
                    // Never allow clipboard output from the prompt window.
                }
                Event::Paste(mut text) => {
                    if !self.form.accepts_paste() {
                        text.zeroize();
                        continue;
                    }
                    match validate_paste(&text) {
                        Ok(()) => {
                            self.error = None;
                            filtered.push(Event::Paste(text));
                        }
                        Err(err) => {
                            text.zeroize();
                            self.error = Some(err);
                        }
                    }
                }
                Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers,
                } => {
                    if pressed && is_paste_shortcut(key, modifiers) {
                        if !repeat
                            && self.form.accepts_paste()
                            && let Some(target) = focused_widget
                        {
                            self.paste_epoch = self.paste_epoch.wrapping_add(1);
                            on_paste_request(target, self.paste_epoch);
                        }
                        continue;
                    }
                    if pressed && is_copy_or_cut_shortcut(key, modifiers) {
                        continue;
                    }

                    if matches!(key, Key::Enter | Key::Space) {
                        let idx = usize::from(key == Key::Space);
                        if pressed {
                            let is_repeat = repeat || self.held_action_keys[idx];
                            self.held_action_keys[idx] = true;
                            if self.form.is_destructive() && is_repeat {
                                continue;
                            }
                            if key == Key::Enter && !is_repeat && modifiers.is_none() {
                                self.enter_pressed_fresh = true;
                            }
                        } else {
                            self.held_action_keys[idx] = false;
                        }
                    } else if key == Key::Escape && pressed && !repeat && modifiers.is_none() {
                        if self.ime_composing {
                            // Keep focus and IME active during Korean composition.
                            continue;
                        }
                        self.esc_pressed_fresh = true;
                    }

                    filtered.push(Event::Key {
                        key,
                        physical_key,
                        pressed,
                        repeat,
                        modifiers,
                    });
                }
                other => filtered.push(other),
            }
        }

        raw_input.events = filtered;
    }

    pub fn inject_validated_paste(
        &mut self,
        raw_input: &mut egui::RawInput,
        focused_widget: Option<egui::Id>,
        target: egui::Id,
        epoch: u64,
        mut text: Zeroizing<String>,
    ) {
        if !self.focused
            || epoch != self.paste_epoch
            || focused_widget != Some(target)
            || !self.form.accepts_paste()
        {
            text.zeroize();
            return;
        }
        match validate_paste(&text) {
            Ok(()) => {
                self.error = None;
                let value = std::mem::take(&mut *text);
                raw_input.events.push(Event::Paste(value));
            }
            Err(err) => {
                text.zeroize();
                self.error = Some(err);
            }
        }
    }
}

fn is_paste_shortcut(key: Key, modifiers: Modifiers) -> bool {
    key == Key::Paste
        || (key == Key::V && modifiers.ctrl && !modifiers.alt && !modifiers.shift)
        || (key == Key::Insert && modifiers.shift && !modifiers.ctrl && !modifiers.alt)
}

fn is_copy_or_cut_shortcut(key: Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Copy | Key::Cut)
        || (matches!(key, Key::C | Key::X) && modifiers.ctrl && !modifiers.alt && !modifiers.shift)
        || (key == Key::Insert && modifiers.ctrl && !modifiers.alt && !modifiers.shift)
}
