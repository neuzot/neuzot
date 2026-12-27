//! A small schema-driven editor. Features supply their command vocabulary and
//! live status. A single-key lookup needs only the three settings files.
use crate::{Field, Kind, Resolved, Roots};
pub use eframe::egui;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub trait Page {
    const TITLE: &'static str;
    const APP_ID: &'static str;
    const PATH: &'static str;
    fn valid_command(key: &str, id: &str) -> bool;
    fn choices(_key: &str) -> Vec<String> {
        Vec::new()
    }
    /// Also used by --get, which runs without a page or a live desktop.
    fn load(roots: &Roots, previous: Option<&Resolved>) -> Resolved {
        roots.load(Self::PATH, previous)
    }
    fn status(&mut self, current: &Resolved) -> Vec<String>;
    fn header(&mut self, _ui: &mut egui::Ui) {}
    fn saved(&mut self, _key: &str, _current: &Resolved) -> io::Result<()> {
        Ok(())
    }
}

struct Draft {
    value: Value,
    // A save on another row refreshes the file. Keep the original comparison
    // for this row until it too is saved or the user explicitly reloads.
    original: Option<Value>,
}

struct Editor<P> {
    page: P,
    roots: Roots,
    current: Resolved,
    drafts: BTreeMap<String, Draft>,
    filter: String,
    status: Vec<String>,
    notice: String,
}

impl<P: Page> Editor<P> {
    fn refresh(&mut self) {
        self.current = P::load(&self.roots, Some(&self.current));
        self.status = self.current.issues.clone();
        self.status.extend(self.page.status(&self.current));
        self.drafts.clear();
    }

    fn save(&mut self, key: &str, value: Option<Value>) -> io::Result<()> {
        if let Some(draft) = self.drafts.get(key)
            && draft.original.as_ref() != self.current.user_value(key)
        {
            return Err(io::Error::other(
                "다른 편집기에서 변경됐습니다. 다시 불러오세요.",
            ));
        }
        self.roots
            .update_user(P::PATH, &self.current, key, value, P::valid_command)?;
        self.drafts.retain(|name, draft| {
            name != key && self.current.get(name).unwrap_or(&Value::Null) != &draft.value
        });
        self.current = P::load(&self.roots, Some(&self.current));
        let result = self.page.saved(key, &self.current);
        self.status = self.current.issues.clone();
        self.status.extend(self.page.status(&self.current));
        result
    }

    fn list(&self) -> io::Result<()> {
        for (key, field) in self.current.schema() {
            println!("{}", describe::<P>(&self.roots, &self.current, key, field));
        }
        for line in &self.status {
            eprintln!("{line}");
        }
        if self.current.schema().is_empty() {
            return Err(io::Error::other("설정 정의를 읽지 못했습니다."));
        }
        Ok(())
    }

    fn row(&mut self, ui: &mut egui::Ui, key: &str, field: &Field) {
        ui.strong(&field.description);
        ui.weak(format!("{}   ·   기본값 {}", key, field.default));
        let current = self.current.get(key);
        let draft = &mut self
            .drafts
            .entry(key.into())
            .or_insert_with(|| Draft {
                value: current.cloned().unwrap_or(Value::Null),
                original: self.current.user_value(key).cloned(),
            })
            .value;
        let mut edit = None;
        ui.horizontal_wrapped(|ui| {
            match field.kind {
                Kind::Boolean => {
                    let mut enabled = draft.as_bool().unwrap_or(false);
                    if ui.checkbox(&mut enabled, "사용").changed() {
                        *draft = enabled.into();
                    }
                }
                Kind::Integer => {
                    let mut value = draft.as_u64().unwrap_or_default();
                    let (min, max) = (field.min.unwrap(), field.max.unwrap());
                    if ui
                        .add(egui::DragValue::new(&mut value).range(min..=max))
                        .changed()
                    {
                        *draft = value.into();
                    }
                    ui.label(format!("{}  ({min}–{max})", field.unit));
                }
                Kind::Number => {
                    let mut value = draft.as_f64().unwrap_or_default();
                    let (min, max) = (field.min.unwrap(), field.max.unwrap());
                    if ui
                        .add(
                            egui::DragValue::new(&mut value)
                                .speed(0.1)
                                .range(min as f64..=max as f64),
                        )
                        .changed()
                    {
                        *draft = value.into();
                    }
                    ui.label(format!("{}  ({min}–{max})", field.unit));
                }
                Kind::Choice | Kind::Command => {
                    let command = field.kind == Kind::Command;
                    let choices = field_choices::<P>(key, field);
                    if command && choices.is_empty() {
                        let mut text = draft.as_str().unwrap_or_default().to_owned();
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut text)
                                    .desired_width(210.)
                                    .hint_text("Ctrl+C"),
                            )
                            .changed()
                        {
                            *draft = Value::String(text);
                        }
                        if ui.button("사용 안 함").clicked() {
                            *draft = false.into();
                        }
                    } else {
                        let label = draft.as_str().unwrap_or(if command && !draft.is_null() {
                            "사용 안 함"
                        } else {
                            "차단됨"
                        });
                        egui::ComboBox::from_id_salt(key)
                            .width(224.)
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                if command {
                                    ui.selectable_value(draft, false.into(), "사용 안 함");
                                }
                                for id in choices {
                                    ui.selectable_value(draft, id.clone().into(), id);
                                }
                            });
                    }
                }
            }
            if ui
                .add_enabled(!draft.is_null(), egui::Button::new("저장"))
                .clicked()
            {
                edit = Some(Some(draft.clone()));
            }
            if ui
                .add_enabled(
                    self.current.user_value(key).is_some(),
                    egui::Button::new("상속"),
                )
                .clicked()
            {
                edit = Some(None);
            }
            if current != Some(draft) && !draft.is_null() && ui.button("편집 취소").clicked() {
                *draft = current.cloned().unwrap_or(Value::Null);
            }
        });
        let label = current
            .map(Value::to_string)
            .unwrap_or_else(|| "차단됨".into());
        ui.small(format!(
            "{label}   ·   {}",
            self.current.path_for(key).display()
        ));
        if let Some(value) = edit {
            self.notice = match self.save(key, value) {
                Ok(()) => format!("{key} 저장 완료"),
                Err(e) => format!("{key} · {e}"),
            };
        }
    }
}

impl<P: Page> eframe::App for Editor<P> {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(P::TITLE);
                if ui
                    .button("다시 불러오기")
                    .on_hover_text("미저장 변경을 버립니다.")
                    .clicked()
                {
                    self.refresh();
                    self.notice.clear();
                }
            });
            self.page.header(ui);
            ui.collapsing("설정 파일 위치", |ui| {
                for (label, root) in [
                    ("기본값", &self.roots.os),
                    ("컴퓨터", &self.roots.host),
                    ("개인 설정 저장 위치", &self.roots.user),
                ] {
                    ui.weak(label);
                    ui.monospace(root.join(P::PATH).display().to_string());
                }
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("설정 키 또는 설명 검색"),
                );
                if !self.filter.is_empty() && ui.button("지우기").clicked() {
                    self.filter.clear();
                }
            });
            if !self.notice.is_empty() {
                ui.label(&self.notice);
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for line in &self.status {
                    ui.label(line);
                }
                let schema = self.current.schema().clone();
                let query = self.filter.trim().to_lowercase();
                let mut found = false;
                for (key, field) in &schema {
                    if !query.is_empty()
                        && !key.to_lowercase().contains(&query)
                        && !field.description.to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    found = true;
                    ui.separator();
                    ui.push_id(key, |ui| self.row(ui, key, field));
                }
                if !found && !query.is_empty() {
                    ui.label("일치하는 설정이 없습니다.");
                }
            });
        });
    }
}

fn field_choices<P: Page>(key: &str, field: &Field) -> Vec<String> {
    match field.kind {
        Kind::Choice => field.choices.clone(),
        Kind::Command => P::choices(key),
        _ => Vec::new(),
    }
}

fn describe<P: Page>(roots: &Roots, current: &Resolved, key: &str, field: &Field) -> Value {
    let value = current.get(key).filter(|v| {
        field.kind != Kind::Command || v.as_str().is_none_or(|id| P::valid_command(key, id))
    });
    json!({
        "key": key, "type": field.kind, "value": value, "source": current.path_for(key),
        "description": field.description, "min": field.min, "max": field.max,
        "unit": field.unit, "default": field.default, "choices": field_choices::<P>(key, field),
        "os_path": roots.os.join(P::PATH),
        "host_path": roots.host.join(P::PATH),
        "user_path": roots.user.join(P::PATH),
        "overridden": current.user_value(key).is_some(),
    })
}

fn lookup<P: Page>(roots: &Roots, key: &str) -> io::Result<Value> {
    let current = P::load(roots, None);
    for issue in &current.issues {
        eprintln!("{issue}");
    }
    if current.schema().is_empty() {
        return Err(io::Error::other("설정 정의를 읽지 못했습니다."));
    }
    let field = current.schema().get(key).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{key} · 알 수 없는 설정 키입니다."),
        )
    })?;
    let info = describe::<P>(roots, &current, key, field);
    if info["value"].is_null() && current.get(key).is_some() {
        eprintln!(
            "{} [{key}] 지원하지 않는 명령입니다.",
            current.path_for(key).display()
        );
    }
    Ok(info)
}

pub fn run<P: Page + 'static>(make_page: impl FnOnce() -> P, args: &[String]) -> Result<()> {
    let roots = Roots::installed()?;
    if let [flag, key] = args
        && flag == "--get"
    {
        println!("{}", lookup::<P>(&roots, key)?);
        return Ok(());
    }
    let mut editor = Editor {
        page: make_page(),
        roots,
        current: Resolved::default(),
        drafts: BTreeMap::new(),
        filter: String::new(),
        status: vec![],
        notice: String::new(),
    };
    editor.refresh();
    match args {
        [] => {
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_inner_size([680., 710.])
                    .with_min_inner_size([480., 350.])
                    .with_app_id(P::APP_ID),
                ..Default::default()
            };
            eframe::run_native(P::TITLE, options, Box::new(move |_| Ok(Box::new(editor))))?;
            return Ok(());
        }
        [flag] if flag == "--list" => (),
        [flag, key] if flag == "--reset" => editor.save(key, None)?,
        [flag, key, text] if flag == "--set" => {
            editor.save(key, Some(serde_json::from_str(text)?))?
        }
        _ => return Err("usage: --list | --get KEY | --set KEY JSON | --reset KEY".into()),
    }
    Ok(editor.list()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Commands;
    impl Page for Commands {
        const TITLE: &'static str = "Test";
        const APP_ID: &'static str = "test";
        const PATH: &'static str = "test.json";
        fn valid_command(_: &str, id: &str) -> bool {
            id == "next"
        }
        fn choices(_: &str) -> Vec<String> {
            vec!["next".to_owned()]
        }
        fn status(&mut self, _: &Resolved) -> Vec<String> {
            panic!("reading a key should not probe the live desktop")
        }
    }

    fn test_roots(name: &str) -> Roots {
        let base = std::env::temp_dir().join(format!("neuzot-{name}-{}", std::process::id()));
        let roots = Roots {
            os: base.join("os"),
            host: base.join("host"),
            user: base.join("user"),
        };
        std::fs::create_dir(&base).unwrap();
        for dir in [&roots.os, &roots.host, &roots.user] {
            std::fs::create_dir(dir).unwrap();
        }
        roots
    }

    #[test]
    fn list_and_lookup_report_schema_choices_and_override_paths() {
        let roots = test_roots("choices");
        std::fs::write(
            roots.os.join(Commands::PATH),
            r#"{
                "lang":{"type":"choice","choices":["ko","en"],"default":"en"},
                "size":{"type":"number","min":14,"max":44,"default":26}
            }"#,
        )
        .unwrap();
        std::fs::write(roots.host.join(Commands::PATH), r#"{"lang":"ko"}"#).unwrap();
        let initial = Commands::load(&roots, None);
        let set = |key: &str, value: Value| {
            roots.update_user(
                Commands::PATH,
                &initial,
                key,
                Some(value),
                Commands::valid_command,
            )
        };
        assert!(set("lang", json!(false)).is_err());
        assert!(set("lang", json!("next")).is_err());
        set("lang", json!("en")).unwrap();
        set("size", json!(25.5)).unwrap();
        let current = Commands::load(&roots, None);
        let info = describe::<Commands>(&roots, &current, "lang", &current.schema()["lang"]);
        assert_eq!(lookup::<Commands>(&roots, "lang").unwrap(), info);
        assert_eq!(info["type"], "choice");
        assert_eq!(info["choices"], json!(["ko", "en"]));
        assert_eq!(info["value"], "en");
        assert_eq!(info["source"], info["user_path"]);
        assert_eq!(info["os_path"], json!(roots.os.join(Commands::PATH)));
        assert_eq!(info["host_path"], json!(roots.host.join(Commands::PATH)));
        assert_eq!(info["overridden"], true);
        let size = lookup::<Commands>(&roots, "size").unwrap();
        assert_eq!(size["type"], "number");
        assert_eq!(size["value"], 25.5);
        assert_eq!(size["choices"], json!([]));
        std::fs::remove_dir_all(roots.os.parent().unwrap()).unwrap();
    }

    #[test]
    fn lookup_distinguishes_inherited_disabled_and_blocked_commands() {
        let roots = test_roots("lookup");
        std::fs::write(
            roots.os.join(Commands::PATH),
            r#"{"slot":{"type":"command","default":false}}"#,
        )
        .unwrap();
        std::fs::write(roots.host.join(Commands::PATH), r#"{"slot":"next"}"#).unwrap();
        let path = roots.user.join(Commands::PATH);
        let read = || lookup::<Commands>(&roots, "slot").unwrap();
        let inherited = read();
        assert_eq!(inherited["value"], "next");
        assert_eq!(inherited["choices"], json!(["next"]));
        assert_eq!(inherited["source"], inherited["host_path"]);
        assert_eq!(inherited["user_path"], json!(path));
        assert_eq!(inherited["overridden"], false);
        assert!(!path.exists());
        std::fs::write(&path, r#"{"slot":false}"#).unwrap();
        let disabled = read();
        assert_eq!(disabled["overridden"], true);
        assert_eq!(disabled["source"], disabled["user_path"]);
        assert_eq!(disabled["value"], false);
        std::fs::write(&path, r#"{"slot":"unrecognized"}"#).unwrap();
        let blocked = read();
        assert!(blocked["value"].is_null());
        assert!(!blocked.to_string().contains("unrecognized"));
        let current = Commands::load(&roots, None);
        assert!(
            roots
                .update_user(
                    Commands::PATH,
                    &current,
                    "slot",
                    current.get("slot").cloned(),
                    Commands::valid_command,
                )
                .is_err()
        );
        assert!(lookup::<Commands>(&roots, "missing").is_err());
        std::fs::remove_dir_all(roots.os.parent().unwrap()).unwrap();
    }
}
