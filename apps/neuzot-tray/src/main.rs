mod control;
mod model;
mod watcher;

use std::{collections::BTreeMap, env, error::Error, future::poll_fn, pin::Pin, sync::Arc};

use control::{NeuzotTrayControl, TrayControlProxy};
use model::SharedItems;
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::RwLock,
};
use watcher::{StatusNotifierWatcher, StatusNotifierWatcherSignals};
use zbus::{
    Connection, export::futures_core::Stream, fdo, object_server::InterfaceRef,
};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const CONTROL_NAME: &str = "org.neuzot.Tray";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const CONTROL_PATH: &str = "/org/neuzot/Tray";

type AnyError = Box<dyn Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), AnyError> {
    match env::args().nth(1).as_deref() {
        None => run_daemon().await,
        Some("list") => {
            let connection = Connection::session().await?;
            let proxy = TrayControlProxy::new(&connection).await?;
            println!("{}", proxy.list_items().await?);
            Ok(())
        }
        Some("count") => {
            let connection = Connection::session().await?;
            let proxy = TrayControlProxy::new(&connection).await?;
            println!("{}", proxy.count().await?);
            Ok(())
        }
        Some(other) => Err(format!("unknown command: {other}").into()),
    }
}

async fn run_daemon() -> Result<(), AnyError> {
    let connection = Connection::session().await?;
    let items: SharedItems = Arc::new(RwLock::new(BTreeMap::new()));

    let server = connection.object_server();
    server
        .at(WATCHER_PATH, StatusNotifierWatcher::new(items.clone()))
        .await?;
    server
        .at(CONTROL_PATH, NeuzotTrayControl::new(items.clone()))
        .await?;

    connection.request_name(WATCHER_NAME).await?;
    connection.request_name(CONTROL_NAME).await?;

    let watcher_task = tokio::spawn(remove_vanished_items(connection.clone(), items));

    let mut sigint = signal(SignalKind::interrupt())?;
    let mut sigterm = signal(SignalKind::terminate())?;
    tokio::select! {
        _ = sigint.recv() => {}
        _ = sigterm.recv() => {}
    }

    watcher_task.abort();
    Ok(())
}

/// Watch `NameOwnerChanged` and drop items whose bus name lost its owner.
async fn remove_vanished_items(connection: Connection, items: SharedItems) -> zbus::Result<()> {
    let dbus = fdo::DBusProxy::new(&connection).await?;
    let mut changes = dbus.receive_name_owner_changed().await?;
    let watcher: InterfaceRef<StatusNotifierWatcher> = connection
        .object_server()
        .interface::<_, StatusNotifierWatcher>(WATCHER_PATH)
        .await?;

    while let Some(change) = poll_fn(|cx| Pin::new(&mut changes).poll_next(cx)).await {
        let args = change.args()?;
        if args.new_owner().is_some() {
            continue;
        }

        let bus_name = args.name().to_string();
        let removed: Vec<String> = {
            let mut items = items.write().await;
            let ids: Vec<String> = items
                .values()
                .filter(|item| item.bus_name == bus_name)
                .map(|item| item.full_id.clone())
                .collect();

            for id in &ids {
                items.remove(id);
            }
            ids
        };

        for id in removed {
            watcher.status_notifier_item_unregistered(&id).await?;
        }
    }

    Ok(())
}
