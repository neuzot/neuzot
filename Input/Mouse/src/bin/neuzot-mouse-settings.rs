use neuzot_bindings::settings::{self, Settings};
use neuzot_config::{
    Resolved,
    editor::{self, Page, egui},
};
use neuzot_translate_popup::settings::{popup_enabled, set_popup_enabled};
use std::{fs, io, process::Command};

const SERVICE: &str = "neuzot-pingdial.service";

fn unit(action: &str) -> String {
    Command::new("systemctl")
        .args(["--user", action, SERVICE])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

// Only inspect the virtual output, never enumerate or grab physical devices.
fn registered() -> Option<evdev::AttributeSet<evdev::Key>> {
    for entry in fs::read_dir("/sys/class/input").ok()?.flatten() {
        if entry.file_name().as_encoded_bytes().starts_with(b"event")
            && fs::read_to_string(entry.path().join("device/name"))
                .is_ok_and(|name| name.trim() == "neuzot-mouse-out")
        {
            let output =
                evdev::Device::open(std::path::Path::new("/dev/input").join(entry.file_name()))
                    .ok()?;
            return Some(output.supported_keys()?.iter().collect());
        }
    }
    None
}

#[derive(Default)]
struct Mouse {
    popup: Option<bool>,
    notice: String,
}

impl Page for Mouse {
    const TITLE: &'static str = "마우스";
    const APP_ID: &'static str = "org.neuzot.MouseSettings";
    const PATH: &'static str = settings::RELATIVE_PATH;

    fn valid_command(key: &str, id: &str) -> bool {
        settings::valid_command(key, id)
    }

    fn status(&mut self, current: &Resolved) -> Vec<String> {
        let mut messages = vec![];
        let keys = registered();
        if keys.is_none() {
            messages
                .push("Mouse 출력 장치를 확인할 수 없어 단축키 등록 상태를 알 수 없습니다.".into());
        }
        let settings = Settings::from_resolved(current, None, keys.as_ref(), &mut messages);
        let enabled = unit("is-enabled");
        let running = unit("is-active");
        messages.push(format!(
            "PingDial  ·  우클릭 {}  ·  로그인 {enabled}  ·  서비스 {running}",
            if settings.dial_enabled {
                "허용"
            } else {
                "차단"
            }
        ));
        self.popup = match popup_enabled() {
            Ok(value) => Some(value),
            Err(e) => {
                messages.push(format!("팝업 설정 읽기 실패 · {e}"));
                None
            }
        };
        messages
    }

    fn saved(&mut self, key: &str, current: &Resolved) -> io::Result<()> {
        // Manual config edits and resets must never resurrect a stopped unit.
        // PingDial observes the off switch and drains a gesture before exiting.
        if key == "dial_enabled"
            && current.user_value(key).and_then(|v| v.as_bool()) == Some(false)
            && matches!(unit("is-enabled").as_str(), "enabled" | "enabled-runtime")
        {
            let out = Command::new("systemctl")
                .args(["--user", "disable", SERVICE])
                .output()?;
            if !out.status.success() {
                return Err(io::Error::other(format!(
                    "호출은 꺼졌지만 자동 시작 해제 실패 · {}",
                    String::from_utf8_lossy(&out.stderr)
                )));
            }
        }
        Ok(())
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("PingDial 설정 열기").clicked() {
                let result = std::env::current_exe().and_then(|exe| {
                    Command::new(exe.with_file_name("neuzot-pingdial"))
                        .arg("--settings")
                        .spawn()
                });
                match result {
                    Ok(mut child) => {
                        self.notice.clear();
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(e) => self.notice = format!("PingDial을 열 수 없습니다. {e}"),
                }
            }
            if ui.button("PingDial 자동 시작 및 실행").clicked() {
                self.notice = match Command::new("systemctl")
                    .args(["--user", "enable", "--now", SERVICE])
                    .output()
                {
                    Ok(out) if out.status.success() => {
                        "자동 시작 등록 완료. 우클릭 호출이 꺼져 있으면 실행이 종료됩니다.".into()
                    }
                    Ok(out) => String::from_utf8_lossy(&out.stderr).into_owned(),
                    Err(e) => e.to_string(),
                };
            }
            if let Some(previous) = self.popup {
                let mut value = previous;
                if ui.checkbox(&mut value, "번역 팝업").changed() {
                    match set_popup_enabled(previous, value) {
                        Ok(()) => {
                            self.popup = Some(value);
                            self.notice.clear();
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
            }
        });
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
    }
}

fn main() -> editor::Result<()> {
    editor::run(
        Mouse::default(),
        &std::env::args().skip(1).collect::<Vec<_>>(),
    )
}
