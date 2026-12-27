use neuzot_config::{
    Resolved,
    editor::{self, Page},
};
use neuzot_pingdial::{actions, settings};
use std::os::fd::AsFd;

struct PingDial;
impl Page for PingDial {
    const TITLE: &'static str = "PingDial";
    const APP_ID: &'static str = "org.neuzot.PingDialSettings";
    const PATH: &'static str = settings::RELATIVE_PATH;
    fn valid_command(key: &str, id: &str) -> bool {
        settings::valid_command(key, id)
    }
    fn choices(key: &str) -> Vec<String> {
        if key.starts_with("drawer.") {
            settings::DRAWER_COMMANDS
                .iter()
                .map(|(id, _)| id.to_string())
                .collect()
        } else if key.starts_with("browser.") {
            neuzot_proto::browser::BrowserCommand::ALL
                .into_iter()
                .map(|cmd| format!("browser.{}", cmd.name()))
                .chain(
                    [
                        "translate.selection",
                        "translate.cursor",
                        "browser.unavailable",
                    ]
                    .map(String::from),
                )
                .collect()
        } else {
            Vec::new()
        }
    }
    fn status(&mut self, current: &Resolved) -> Vec<String> {
        let mut notices = vec![];
        actions::dial_settings(current, &mut notices);
        notices
    }
}

pub fn run(args: &[String]) -> editor::Result<()> {
    editor::run(
        || {
            if let Ok(display) = wayland_client::Connection::connect_to_env() {
                let _ = actions::identify_session(display.as_fd());
            }
            PingDial
        },
        args,
    )
}
