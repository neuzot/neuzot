mod agent;
mod gui_prompt;
mod helper;
mod prompt;
mod session;
mod ui;

use std::process::ExitCode;
use std::sync::Arc;
use tokio::signal::unix::{SignalKind, signal};

use agent::{AGENT_OBJECT_PATH, NeuzotPolkitAgent, register_agent, unregister_agent};
use session::resolve_session_id;
use ui::{AuthUiBackend, KittyPromptBackend, NeuzotUiAuthBackend};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(sub @ ("prompt" | "gui-prompt")) = args.first().map(String::as_str) {
        match prompt::parse_prompt_args(&args[1..]) {
            Ok(cli) => {
                let res = if sub == "gui-prompt" {
                    gui_prompt::run_gui_prompt(cli)
                } else {
                    prompt::run_prompt(cli).map_err(|e| e.to_string())
                };
                match res {
                    Ok(true) => return ExitCode::SUCCESS,
                    Ok(false) => return ExitCode::from(1),
                    Err(e) => {
                        eprintln!("[neuzot-polkit] {sub} failed: {e}");
                        return ExitCode::from(2);
                    }
                }
            }
            Err(e) => {
                eprintln!("[neuzot-polkit] {e}");
                return ExitCode::from(2);
            }
        }
    }

    run_agent()
}

// Only the session agent needs an async runtime. The helper prompt runs its
// own UI loop and exits when the user answers or cancels.
#[tokio::main]
async fn run_agent() -> ExitCode {
    if let Err(e) = serve_agent().await {
        eprintln!("[neuzot-polkit] fatal: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

async fn serve_agent() -> Result<(), String> {
    let ui: Arc<dyn AuthUiBackend> =
        if std::env::var("NEUZOT_POLKIT_UI").as_deref() == Ok("tui") {
            Arc::new(KittyPromptBackend::new())
        } else {
            Arc::new(NeuzotUiAuthBackend::new())
        };
    let agent = NeuzotPolkitAgent::new(ui);

    let conn = zbus::connection::Builder::system()
        .map_err(|e| format!("system bus builder error: {e}"))?
        .serve_at(AGENT_OBJECT_PATH, agent)
        .map_err(|e| format!("serve_at error: {e}"))?
        .build()
        .await
        .map_err(|e| format!("system bus connect error: {e}"))?;

    let session_id = resolve_session_id(&conn).await?;
    let locale = std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".to_string());

    register_agent(&conn, session_id.clone(), &locale)
        .await
        .map_err(|e| format!("RegisterAuthenticationAgent failed: {e}"))?;

    eprintln!(
        "[neuzot-polkit] registered at {AGENT_OBJECT_PATH} for session {session_id}"
    );

    let mut sigterm =
        signal(SignalKind::terminate()).map_err(|e| format!("sigterm setup error: {e}"))?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = sigterm.recv() => {}
    }

    let _ = unregister_agent(&conn, session_id).await;
    Ok(())
}
