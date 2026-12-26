//! A small schema-driven editor. Features supply their command vocabulary and
//! live status. CLI operations do not start a window or touch input devices.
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
    status: Vec<String>,
    notice: String,
}

impl<P: Page> Editor<P> {
    fn refresh(&mut self) {
        self.current = self.roots.load(P::PATH, Some(&self.current));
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
        self.current = self.roots.load(P::PATH, Some(&self.current));
        let result = self.page.saved(key, &self.current);
        self.status = self.current.issues.clone();
        self.status.extend(self.page.status(&self.current));
        result
    }

    fn list(&self) -> io::Result<()> {
        for (key, field) in self.current.schema() {
            println!(
                "{}",
                json!({
                    "key":key, "value":self.current.get(key), "source":self.current.path_for(key),
                    "description":field.description, "min":field.min, "max":field.max,
                    "unit":field.unit, "default":field.default, "choices":P::choices(key),
                })
            );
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
                Kind::Command => {
                    let choices = P::choices(key);
                    if choices.is_empty() {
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
                        let label = draft.as_str().unwrap_or(if draft.is_null() {
                            "차단됨"
                        } else {
                            "사용 안 함"
                        });
                        egui::ComboBox::from_id_salt(key)
                            .width(224.)
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(draft, false.into(), "사용 안 함");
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
            if !self.notice.is_empty() {
                ui.label(&self.notice);
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for line in &self.status {
                    ui.label(line);
                }
                let schema = self.current.schema().clone();
                for (key, field) in &schema {
                    ui.separator();
                    ui.push_id(key, |ui| self.row(ui, key, field));
                }
            });
        });
    }
}

pub fn run<P: Page + 'static>(page: P, args: &[String]) -> Result<()> {
    let roots = Roots::installed()?;
    let mut editor = Editor {
        page,
        roots,
        current: Resolved::default(),
        drafts: BTreeMap::new(),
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
        _ => return Err("usage: --list | --set KEY JSON | --reset KEY".into()),
    }
    Ok(editor.list()?)
}
