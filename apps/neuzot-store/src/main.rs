mod clipboard;
mod desktop;

use clipboard::{ClipboardService, ClipboardVault};
use desktop::Desktop;
use neuzot_proto::{BUS_CLIPBOARD, BUS_STORE, PATH_CLIPBOARD, PATH_STORE};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None | Some("serve"), None) => {}
        (Some("--help" | "-h"), None) => {
            println!("Usage: neuzot-store [serve]");
            return Ok(());
        }
        _ => return Err("Usage: neuzot-store [serve]".into()),
    }

    let clipboard = ClipboardService::new(ClipboardVault::open_default()?);
    let mut sigterm = signal(SignalKind::terminate())?;
    let _connection = zbus::connection::Builder::session()?
        .serve_at(PATH_STORE, Desktop::new())?
        .serve_at(PATH_CLIPBOARD, clipboard)?
        .name(BUS_CLIPBOARD)?
        .name(BUS_STORE)?
        .build()
        .await?;

    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = sigterm.recv() => {}
    }
    Ok(())
}
