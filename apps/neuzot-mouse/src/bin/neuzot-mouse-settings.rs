use eframe::egui::{self, RichText};
use neuzot_pingdial::actions::browser_choices;
use neuzot_mouse::legacy::{self as settings, DEFAULT, Settings};

use neuzot_ui::UiLanguage;

enum Notice {
    Saved,
    SaveFailed(std::io::Error),
    ReadFailed,
}

fn title(lang: UiLanguage) -> &'static str {
    lang.pick("느좃마우스 설정", "Neuzot Mouse Settings")
}

struct Editor {
    language: UiLanguage,
    draft: Settings,
    saved: Option<Settings>,
    message: Option<Notice>,
}

impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let lang = UiLanguage::current();
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        if self.language != lang {
            self.language = lang;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title(lang).into()));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Frame::new().inner_margin(16).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12., 9.);
                    ui.spacing_mut().interact_size.y = 29.;
                    ui.label(RichText::new(lang.pick("느좃마우스", "Neuzot Mouse")).size(25.).strong());
                    let before = self.draft;
                    let s = &mut self.draft;
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut s.dial_enabled, lang.pick("다이얼 메뉴", "Ping Dial"));
                        ui.checkbox(&mut s.popup_enabled, lang.pick("팝업 번역기", "Translation popup"));
                    });
                    ui.weak(lang.pick("우클릭 유지 또는 드래그로 다이얼 열기 · Ctrl + 왼쪽 Space로 선택 영역 번역", "Hold or drag the right button to open the dial. Ctrl + Left Space translates a selection."));
                    ui.add_space(4.);
                    ui.heading(lang.pick("제스처 감도", "Gesture sensitivity"));
                    ui.spacing_mut().slider_width = 300.;
                    egui::Grid::new("thresholds").show(ui, |ui| {
                        ui.label(lang.pick("우클릭 유지 시간", "Right hold time"));
                        ui.add(egui::Slider::new(&mut s.hold_ms, 50..=1000).suffix(" ms"));
                        ui.end_row();
                        ui.label(lang.pick("다이얼 열기 거리", "Drag distance"));
                        ui.add(egui::Slider::new(&mut s.open_px, 1..=80).suffix(" px"));
                        ui.end_row();
                        ui.label(lang.pick("중앙 취소 반경", "Cancel radius")).on_hover_text(
                            lang.pick("짧게 흔들고 놓으면 우클릭합니다. 방향 선택 후 중앙으로 돌아오거나 길게 누른 뒤 중앙에서 놓으면 취소합니다.", "Release after a small movement to right-click. Return to the center or release there after holding to cancel."),
                        );
                        ui.add(egui::Slider::new(&mut s.dead_px, 5..=150).suffix(" px"));
                        ui.end_row();
                        ui.label(lang.pick("측면 버튼 → Super", "Side button → Super"));
                        ui.add(egui::Slider::new(&mut s.side_ms, 100..=1200).suffix(" ms"));
                        ui.end_row();
                    });
                    ui.separator();
                    ui.heading(lang.pick("브라우저 다이얼", "Browser dial"));
                    let actions = browser_choices(lang);
                    let names = [
                        lang.pick("↑ 위", "↑ Up"),
                        lang.pick("↗ 오른쪽 위", "↗ Upper right"),
                        lang.pick("→ 오른쪽", "→ Right"),
                        lang.pick("↘ 오른쪽 아래", "↘ Lower right"),
                        lang.pick("↓ 아래", "↓ Down"),
                        lang.pick("↙ 왼쪽 아래", "↙ Lower left"),
                        lang.pick("← 왼쪽", "← Left"),
                        lang.pick("↖ 왼쪽 위", "↖ Upper left"),
                    ];
                    egui::Grid::new("dial").spacing([12., 10.]).show(ui, |ui| {
                        for (pos, i) in [7, 0, 1, 6, 8, 2, 5, 4, 3].into_iter().enumerate() {
                            if i == 8 {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(172., 52.),
                                    egui::Layout::centered_and_justified(
                                        egui::Direction::LeftToRight,
                                    ),
                                    |ui| {
                                        ui.strong(lang.pick("우클릭", "Right-click"));
                                    },
                                );
                            } else {
                                ui.vertical(|ui| {
                                    ui.set_width(172.);
                                    ui.weak(names[i]);
                                    let id = &mut s.browser[i];
                                    egui::ComboBox::from_id_salt(i)
                                        .width(172.)
                                        .selected_text(actions[*id].title)
                                        .show_ui(ui, |ui| {
                                            for j in [0, 1, 2, 3, 5, 6, 8, 9] {
                                                let value = if j == 0 && i == 4 { 4 } else { j };
                                                ui.selectable_value(id, value, actions[j].title);
                                            }
                                        });
                                });
                            }
                            if pos % 3 == 2 {
                                ui.end_row();
                            }
                        }
                    });
                    if before != *s {
                        self.message = None;
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button(lang.pick("기본값 복원", "Restore defaults")).clicked() {
                            *s = DEFAULT;
                            self.message = None;
                        }
                        if ui.button(lang.pick("되돌리기", "Revert")).clicked() {
                            *s = self.saved.unwrap_or(DEFAULT);
                            self.message = None;
                        }
                        if ui
                            .add_enabled(self.saved != Some(*s), egui::Button::new(lang.pick("   저장   ", "   Save   ")))
                            .clicked()
                        {
                            match settings::save(*s) {
                                Ok(()) => {
                                    self.saved = Some(*s);
                                    self.message = Some(Notice::Saved);
                                }
                                Err(e) => self.message = Some(Notice::SaveFailed(e)),
                            }
                        }
                        match &self.message {
                            Some(Notice::Saved) => { ui.label(lang.pick("저장했습니다.", "Saved.")); }
                            Some(Notice::ReadFailed) => { ui.label(lang.pick("읽기 실패 · 저장 시 덮어씁니다.", "Cannot read settings. Saving will overwrite them.")); }
                            Some(Notice::SaveFailed(e)) => { ui.label(format!("{} · {e}", lang.pick("저장 실패", "Save failed"))); }
                            None if self.saved != Some(*s) => { ui.weak(lang.pick("저장하지 않은 변경 사항", "Unsaved changes")); }
                            None => {}
                        }
                    });
                });
            });
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([620., 640.])
            .with_min_inner_size([610., 380.])
            .with_app_id("org.neuzot.MouseSettings"),
        ..Default::default()
    };
    let saved = settings::load().ok();
    let language = UiLanguage::current();
    eframe::run_native(
        title(language),
        options,
        Box::new(move |_| {
            Ok(Box::new(Editor {
                draft: saved.unwrap_or(DEFAULT),
                saved,
                language,
                message: saved.is_none().then_some(Notice::ReadFailed),
            }))
        }),
    )
}
