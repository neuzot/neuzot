//! Settings work without a running popup, extractor or Wayland connection.
use neuzot_config::{
    Resolved, Roots,
    editor::{self, Page, egui},
};

struct Popup;

impl Page for Popup {
    const TITLE: &'static str = "번역 팝업";
    const APP_ID: &'static str = "org.neuzot.TranslatePopupSettings";
    const PATH: &'static str = neuzot_popup_settings::RELATIVE_PATH;

    fn load(roots: &Roots, previous: Option<&Resolved>) -> Resolved {
        neuzot_popup_settings::settings(roots, previous)
    }

    fn valid_command(_: &str, _: &str) -> bool {
        false
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.label("다음 번역부터 적용됩니다.");
    }

    fn status(&mut self, current: &Resolved) -> Vec<String> {
        let mut messages = Vec::new();
        if let Some(path) = current.legacy_path() {
            messages.push(format!("이전 설정을 읽고 있습니다. 처음 저장할 때 유효한 항목을 개인 설정으로 옮깁니다. 원본은 유지됩니다. {}", path.display()));
        }
        messages
    }
}

pub fn run(args: &[String]) -> editor::Result<()> {
    editor::run(|| Popup, args)
}
