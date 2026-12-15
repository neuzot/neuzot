use unicode_script::{Script, UnicodeScript};

/// Apply this policy when setting a new passphrase. Existing vaults and backups
/// must remain accessible with their original passphrases.
pub fn valid_new_passphrase(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= neuzot_shell_common::keyhub::credentials::MAX_KEY
        && !value
            .chars()
            .any(|c| c == '\0' || c.is_whitespace() || c.script() == Script::Hangul)
}
