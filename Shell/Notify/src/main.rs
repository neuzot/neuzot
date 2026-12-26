mod display;
mod service;
mod sink;
mod store;

use std::process::ExitCode;
use std::sync::Arc;
use tokio::signal::unix::{SignalKind, signal};
use zbus::Connection;

use service::{NeuzotNotifyControl, NotificationsService, SharedState};
use tokio::sync::watch;
use store::NotificationRecord;

const BUS_NAME: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd) = args.first().map(String::as_str) {
        match run_cli(cmd, &args[1..]).await {
            Ok(()) => return ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("[neuzot-notify] {e}");
                return ExitCode::from(1);
            }
        }
    }

    if let Err(e) = serve_daemon().await {
        eprintln!("[neuzot-notify] fatal: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

async fn serve_daemon() -> zbus::Result<()> {
    let (notifications, pending) = watch::channel(None);
    let shared = Arc::new(SharedState::new(notifications));

    let _conn = zbus::connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, NotificationsService::new(Arc::clone(&shared)))?
        .serve_at(OBJECT_PATH, NeuzotNotifyControl::new(shared))?
        .build()
        .await?;

    eprintln!("[neuzot-notify] serving {BUS_NAME} at {OBJECT_PATH}");
    let mut sigterm = signal(SignalKind::terminate())?;
    let (frames, rx) = watch::channel(None);
    display::start(rx);
    tokio::select! {
        _ = sink::present(pending, frames) => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = sigterm.recv() => {}
    }
    Ok(())
}

async fn run_cli(cmd: &str, rest: &[String]) -> Result<(), String> {
    if cmd == "osd" {
        return sink::send_osd(rest);
    }
    let conn = Connection::session()
        .await
        .map_err(|e| format!("session bus connect failed: {e}"))?;
    let proxy = zbus::Proxy::new(&conn, BUS_NAME, OBJECT_PATH, "org.neuzot.Notifications")
        .await
        .map_err(|e| format!("proxy error: {e}"))?;

    match cmd {
        "history" => {
            let limit: u32 = rest.first().map(|s| s.parse::<u32>()).transpose().map_err(|_| "invalid history limit")?.unwrap_or(20);
            let raw: String = proxy
                .call("ListHistory", &(limit,))
                .await
                .map_err(|e| format!("ListHistory failed: {e}"))?;
            let items: Vec<NotificationRecord> = serde_json::from_str(&raw).map_err(|e| format!("invalid history response: {e}"))?;
            for item in items {
                println!("#{} [{}] {} — {}", item.id, item.app_name, item.summary, item.body);
            }
        }
        "clear" => {
            let _: () = proxy
                .call("ClearHistory", &())
                .await
                .map_err(|e| format!("ClearHistory failed: {e}"))?;
            println!("cleared");
        }
        "dnd" => match rest.first().map(String::as_str).unwrap_or("status") {
            "on" => {
                let _: () = proxy.call("SetDnd", &(true,)).await.map_err(|e| e.to_string())?;
                println!("dnd: on");
            }
            "off" => {
                let _: () = proxy.call("SetDnd", &(false,)).await.map_err(|e| e.to_string())?;
                println!("dnd: off");
            }
            "status" => {
                let on: bool = proxy.call("GetDnd", &()).await.map_err(|e| e.to_string())?;
                println!("dnd: {}", if on { "on" } else { "off" });
            }
            other => return Err(format!("usage: neuzot-notify dnd [on|off|status], got: {other}")),
        },
        other => return Err(format!("unknown command: {other} (try: history, clear, dnd, osd)")),
    }
    Ok(())
}
