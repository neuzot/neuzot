//! Detect conflicting shortcut assignments without reading or writing settings.
use std::collections::{HashMap, hash_map::Entry};

#[derive(Default)]
pub struct ShortcutIndex {
    owners: HashMap<(Vec<String>, String), String>,
}

impl ShortcutIndex {
    /// Return the first binding's identifier on a collision, keeping it registered.
    pub fn register(&mut self, modifiers: &[String], key: &str, id: &str) -> Result<(), &str> {
        let mut mods: Vec<_> = modifiers
            .iter()
            .map(|m| match m.trim().to_ascii_lowercase().as_str() {
                // Match the aliases accepted by neuzot-comp.
                "logo" | "mod4" | "meta" => "super".to_owned(),
                "control" => "ctrl".to_owned(),
                "mod1" => "alt".to_owned(),
                other => other.to_owned(),
            })
            .collect();
        mods.sort_unstable();
        mods.dedup();
        match self.owners.entry((mods, key.trim().to_ascii_lowercase())) {
            Entry::Occupied(entry) => Err(entry.into_mut()),
            Entry::Vacant(entry) => {
                entry.insert(id.to_owned());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_aliases_and_keeps_the_first_assignment() {
        let mut index = ShortcutIndex::default();
        let mods = ["Super".into(), "CTRL".into()];
        index.register(&mods, "F17", "first").unwrap();
        let aliases = ["Control".into(), "mod4".into(), "Ctrl".into()];
        assert_eq!(index.register(&aliases, "f17", "second"), Err("first"));
        assert_eq!(index.register(&mods, "F17", "third"), Err("first"));
        assert!(index.register(&[], "F17", "unmodified").is_ok());
        assert!(index.register(&mods, "F11", "other").is_ok());
    }
}
