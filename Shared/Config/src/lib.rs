//! Resolve flat settings from the installed definition, host and user, in that order.
//! Command names and device-specific constraints belong to the consuming feature.

#[cfg(feature = "editor")]
pub mod editor;
pub mod paths;
mod store;
pub use store::{LegacyKey, update_json};

pub const BINDINGS_PATH: &str = "Input/Bindings/mouse.json";

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Integer,
    Number,
    Boolean,
    Choice,
    Command,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Field {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub default: Value,
    pub min: Option<u64>,
    pub max: Option<u64>,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub description: String,
}

impl Field {
    fn valid_definition(&self) -> bool {
        if self.kind == Kind::Choice {
            let mut seen = BTreeSet::new();
            for id in &self.choices {
                if id.trim().is_empty() || !seen.insert(id) {
                    return false;
                }
            }
        }
        self.accepts(&self.default)
    }

    pub fn accepts(&self, value: &Value) -> bool {
        match self.kind {
            Kind::Integer | Kind::Number => {
                let (Some(min), Some(max)) = (self.min, self.max) else {
                    return false;
                };
                if let Some(n) = value.as_u64() {
                    return (min..=max).contains(&n);
                }
                self.kind == Kind::Number
                    && value
                        .as_f64()
                        .is_some_and(|n| n.is_finite() && (min as f64..=max as f64).contains(&n))
            }
            Kind::Boolean => value.is_boolean(),
            Kind::Choice => value
                .as_str()
                .is_some_and(|id| self.choices.iter().any(|choice| choice == id)),
            Kind::Command => {
                value.as_bool() == Some(false)
                    || value.as_str().is_some_and(|s| !s.trim().is_empty())
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Roots {
    pub os: PathBuf,
    pub host: PathBuf,
    pub user: PathBuf,
}

impl Roots {
    pub fn installed() -> io::Result<Self> {
        let home = std::env::home_dir().ok_or_else(|| io::Error::other("No home directory"))?;
        Ok(Self {
            os: "/usr/share/neuzot".into(),
            host: "/etc/neuzot".into(),
            user: home.join("Config"),
        })
    }

    pub fn load(&self, relative: &str, previous: Option<&Resolved>) -> Resolved {
        merge(
            Document::read(self.os.join(relative), true),
            Document::read(self.host.join(relative), false),
            Document::read(self.user.join(relative), false),
            previous,
        )
    }
}

/// The in-memory equivalent of Roots::load. None means a missing override file.
pub fn resolve(
    schema: &str,
    host: Option<&str>,
    user: Option<&str>,
    previous: Option<&Resolved>,
) -> Resolved {
    merge(
        Document::parse("os".into(), schema),
        Document::parse("host".into(), host.unwrap_or("{}")),
        Document::parse("user".into(), user.unwrap_or("{}")),
        previous,
    )
}

struct Document {
    path: PathBuf,
    fields: Result<BTreeMap<String, Value>, String>,
}

impl Document {
    fn read(path: PathBuf, required: bool) -> Self {
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(path, &text),
            Err(e) if !required && e.kind() == io::ErrorKind::NotFound => Self::parse(path, "{}"),
            Err(e) => Self {
                path,
                fields: Err(format!("read failed ({})", e.kind())),
            },
        }
    }

    fn parse(path: PathBuf, text: &str) -> Self {
        // Deserializer error messages can contain the offending value.
        let fields = serde_json::from_str(text).map_err(|e| {
            format!(
                "invalid JSON object at line {}, column {}",
                e.line(),
                e.column()
            )
        });
        Self { path, fields }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    path: PathBuf,
    // None is a blocked command. An explicit false is a valid, disabled command.
    value: Option<Value>,
}

#[derive(Clone, Debug, Default)]
pub struct Resolved {
    definition: PathBuf,
    user_path: PathBuf,
    legacy_path: Option<PathBuf>,
    legacy_key: Option<LegacyKey>,
    user_values: BTreeMap<String, Value>,
    schema: BTreeMap<String, Field>,
    entries: BTreeMap<String, Entry>,
    pub issues: Vec<String>,
}

impl Resolved {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(key)?.value.as_ref()
    }

    /// Origin of the effective value, or the file that blocked this command.
    pub fn path_for(&self, key: &str) -> &Path {
        self.entries.get(key).map_or(&self.definition, |e| &e.path)
    }

    /// The explicit override, including disabled or invalid choices.
    pub fn user_value(&self, key: &str) -> Option<&Value> {
        self.user_values.get(key)
    }

    pub fn legacy_path(&self) -> Option<&Path> {
        self.legacy_path.as_deref()
    }

    pub fn schema(&self) -> &BTreeMap<String, Field> {
        &self.schema
    }
}

fn merge(
    schema: Document,
    host: Document,
    user: Document,
    previous: Option<&Resolved>,
) -> Resolved {
    let mut out = Resolved {
        definition: schema.path,
        user_path: user.path.clone(),
        ..Resolved::default()
    };
    let os = out.definition.display();
    let fields = match schema.fields {
        Ok(fields) if !fields.is_empty() => fields,
        result => {
            let reason = result.err().unwrap_or_else(|| "empty schema".into());
            out.issues
                .push(format!("{os} [*] {reason}, settings unavailable"));
            return out;
        }
    };

    for (key, raw) in fields {
        let field = serde_json::from_value::<Field>(raw)
            .ok()
            .filter(Field::valid_definition);
        let Some(field) = field else {
            out.issues
                .push(format!("{os} [{key}] invalid definition, key disabled"));
            continue;
        };
        let mut entry = Entry {
            path: out.definition.clone(),
            value: Some(field.default.clone()),
        };
        for layer in [&host, &user] {
            match &layer.fields {
                Ok(values) => match values.get(&key) {
                    None => continue,
                    Some(value) if field.accepts(value) => {
                        entry = Entry {
                            path: layer.path.clone(),
                            value: Some(value.clone()),
                        };
                        continue;
                    }
                    Some(_) => {}
                },
                // An unreadable override may contain a command we must not guess.
                Err(_) => {}
            }
            let effect = if field.kind == Kind::Command {
                entry = Entry {
                    path: layer.path.clone(),
                    value: None,
                };
                "command blocked"
            } else if let Some(old) = previous.and_then(|p| p.entries.get(&key))
                && old.value.as_ref().is_some_and(|v| field.accepts(v))
            {
                entry = old.clone();
                "kept last valid setting"
            } else {
                "inherited valid setting"
            };
            if layer.fields.is_ok() {
                out.issues.push(format!(
                    "{} [{key}] wrong type or range, {effect}",
                    layer.path.display()
                ));
            }
        }
        if let Some(value) = user.fields.as_ref().ok().and_then(|m| m.get(&key)) {
            out.user_values.insert(key.clone(), value.clone());
        }
        out.entries.insert(key.clone(), entry);
        out.schema.insert(key, field);
    }

    for layer in [host, user] {
        let path = layer.path.display();
        match layer.fields {
            Err(reason) => out.issues.push(format!(
                "{path} [*] {reason}, affected commands blocked and valid settings retained"
            )),
            Ok(values) => {
                for key in values.keys().filter(|k| !out.schema.contains_key(*k)) {
                    out.issues
                        .push(format!("{path} [{key}] unknown setting ignored"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = r#"{
        "open_px": {"type":"integer","default":47,"min":1,"max":80},
        "browser.u": {"type":"command","default":"browser.fullscreen"},
        "browser.r": {"type":"command","default":"browser.next"}
    }"#;
    const HOST: &str = r#"{"open_px":60}"#;

    #[test]
    fn choice_definitions_require_distinct_names_and_a_listed_default() {
        let schema = r#"{
            "valid":{"type":"choice","choices":["ko","en"],"default":"en"},
            "missing":{"type":"choice","default":"en"},
            "empty":{"type":"choice","choices":[],"default":"en"},
            "blank":{"type":"choice","choices":["en"," "],"default":"en"},
            "duplicate":{"type":"choice","choices":["en","en"],"default":"en"},
            "wrong_type":{"type":"choice","choices":["en",false],"default":"en"},
            "unlisted":{"type":"choice","choices":["ko"],"default":"en"}
        }"#;
        let current = resolve(schema, None, None, None);
        assert_eq!(current.schema().len(), 1);
        assert_eq!(current.get("valid").unwrap(), "en");
        assert_eq!(current.issues.len(), 6);
    }

    #[test]
    fn choices_and_numbers_inherit_valid_values_without_relaxing_integers() {
        let schema = r#"{
            "lang":{"type":"choice","choices":["ko","en"],"default":"en"},
            "size":{"type":"number","min":14,"max":44,"default":26.5},
            "count":{"type":"integer","min":1,"max":5,"default":2}
        }"#;
        let host = Some(r#"{"lang":"ko","size":18.25}"#);
        let user = Some(r#"{"lang":false,"size":44.1,"count":1.5}"#);
        let current = resolve(schema, host, user, None);
        assert_eq!(current.get("lang").unwrap(), "ko");
        assert_eq!(current.get("size").unwrap(), 18.25);
        assert_eq!(current.get("count").unwrap(), 2);
        assert_eq!(current.issues.len(), 3);
        let size = &current.schema()["size"];
        assert!(size.accepts(&Value::from(14)));
        assert!(size.accepts(&Value::from(44.0)));
        assert!(!size.accepts(&Value::from(13.99)));
        assert!(!size.accepts(&Value::from("24")));
        assert!(!current.schema()["lang"].accepts(&Value::from("unknown")));
    }

    #[test]
    fn explicit_value_survives_default_change() {
        let first = resolve(SCHEMA, None, None, None);
        assert_eq!(first.path_for("open_px"), Path::new("os"));
        let schema = SCHEMA.replace("47", "50");
        let user = Some(r#"{"open_px":47}"#);
        let pinned = resolve(&schema, Some(HOST), user, Some(&first));
        assert_eq!(pinned.get("open_px").unwrap(), 47);
        assert_eq!(pinned.path_for("open_px"), Path::new("user"));
        let reset = resolve(&schema, Some(HOST), Some("{}"), Some(&pinned));
        assert_eq!(reset.get("open_px").unwrap(), 60);
        assert_eq!(reset.path_for("open_px"), Path::new("host"));
    }

    #[test]
    fn invalid_command_blocks_only_its_slot() {
        let user = Some(r#"{"browser.u":true,"browser.r":false}"#);
        let blocked = resolve(SCHEMA, None, user, None);
        assert_eq!(blocked.get("browser.u"), None);
        assert_eq!(blocked.get("browser.r").unwrap(), false);
        assert_eq!(blocked.issues.len(), 1);
        let reset = resolve(SCHEMA, None, Some(r#"{"browser.r":false}"#), Some(&blocked));
        assert_eq!(reset.get("browser.u").unwrap(), "browser.fullscreen");
        assert_eq!(reset.get("browser.r").unwrap(), false);
    }

    #[test]
    fn malformed_override_preserves_settings_but_blocks_commands() {
        let previous = resolve(SCHEMA, Some(HOST), Some(r#"{"open_px":30}"#), None);
        let broken = resolve(SCHEMA, Some(HOST), Some("{"), Some(&previous));
        assert_eq!(broken.get("open_px").unwrap(), 30);
        assert!(broken.get("browser.r").is_none());
        assert!(!broken.issues.is_empty());
        let fresh = resolve(SCHEMA, Some(HOST), Some(r#"{"open_px":81}"#), None);
        assert_eq!(fresh.get("open_px").unwrap(), 60);
        assert_eq!(fresh.get("browser.r").unwrap(), "browser.next");
    }
}
