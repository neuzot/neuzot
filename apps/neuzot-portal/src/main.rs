mod backend;
mod gui_picker;
mod picker;
mod portal;
mod store_client;
mod uri;

use std::process::ExitCode;
use std::sync::Arc;

use backend::{KittyBuiltinBackend, NeuzotGlassGuiBackend, PickerBackend};
use portal::file_chooser::FileChooserPortal;
use portal::settings::SettingsPortal;

const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.neuzot";
const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(sub @ ("picker" | "gui-picker")) = args.first().map(String::as_str) {
        match picker::parse_picker_args(&args[1..]) {
            Ok(cli) => {
                let res = if sub == "gui-picker" {
                    gui_picker::run_gui_picker(cli)
                } else {
                    picker::run_picker(cli).map_err(|e| e.to_string())
                };
                match res {
                    Ok(true) => return ExitCode::SUCCESS,
                    Ok(false) => return ExitCode::from(1),
                    Err(e) => {
                        eprintln!("[neuzot-portal] {sub} failed: {e}");
                        return ExitCode::from(2);
                    }
                }
            }
            Err(e) => {
                eprintln!("[neuzot-portal] {e}");
                return ExitCode::from(2);
            }
        }
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("[neuzot-portal] tokio runtime error: {e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = rt.block_on(serve_portal()) {
        eprintln!("[neuzot-portal] fatal: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

async fn serve_portal() -> zbus::Result<()> {
    let backend: Arc<dyn PickerBackend> =
        if std::env::var("NEUZOT_PORTAL_UI").as_deref() == Ok("tui") {
            Arc::new(KittyBuiltinBackend::new())
        } else {
            Arc::new(NeuzotGlassGuiBackend::new())
        };
    let file_chooser = FileChooserPortal::new(backend);
    let settings = SettingsPortal::default();

    let _conn = zbus::connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, file_chooser)?
        .serve_at(OBJECT_PATH, settings)?
        .build()
        .await?;

    eprintln!("[neuzot-portal] serving {BUS_NAME} at {OBJECT_PATH}");
    let _ = tokio::signal::ctrl_c().await;
    Ok(())
}
