//! Private bus contracts. No test changes the process-wide session address.
#![forbid(unsafe_code)]

mod fixture;
mod peer;

use fixture::{Bus, LIMIT};
use futures_lite::{StreamExt, future::poll_once};
use neuzot_bus::{claim, verify, verify_blocking, wait_for_owner};
use std::time::Duration;
use tokio::time::timeout;
use zbus::{
    Connection, MessageStream,
    fdo::{self, DBusProxy, RequestNameFlags, RequestNameReply},
};

const NAME: &str = "org.neuzot.TestService";

#[tokio::test]
async fn claim_neither_replaces_nor_queues() -> zbus::Result<()> {
    let bus = Bus::start();
    let first = claim(bus.builder(), NAME).await?.unwrap();
    let owner = first.connection();
    let proxy = DBusProxy::new(owner).await?;
    let other = timeout(LIMIT, claim(bus.builder(), NAME)).await.unwrap()?;
    assert!(other.is_none());
    let queue = proxy.list_queued_owners(NAME.try_into()?).await?;
    assert_eq!(queue.as_slice(), [owner.unique_name().unwrap().clone()]);
    assert!(owner.release_name(NAME).await?);
    assert!(!proxy.name_has_owner(NAME.try_into()?).await?);

    // A legacy owner may explicitly permit replacement. Never exploit it.
    let flags = RequestNameFlags::AllowReplacement | RequestNameFlags::DoNotQueue;
    assert_eq!(
        owner.request_name_with_flags(NAME, flags).await?,
        RequestNameReply::PrimaryOwner
    );
    assert!(claim(bus.builder(), NAME).await?.is_none());
    verify(owner, NAME).await?;
    assert!(owner.release_name(NAME).await?);
    assert!(!proxy.name_has_owner(NAME.try_into()?).await?);
    Ok(())
}

#[tokio::test]
async fn only_the_bus_can_signal_name_loss() -> zbus::Result<()> {
    let bus = Bus::start();
    let mut service = claim(bus.builder(), NAME).await?.unwrap();
    let owner = service.connection().clone();
    let sender = bus.builder().build().await?;
    // Unicast bypasses daemon-side broadcast filtering. Prove the signal
    // actually reached this connection before checking that lost() ignores it.
    let mut incoming = MessageStream::from(&owner);
    sender
        .emit_signal(
            owner.unique_name(),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameLost",
            &NAME,
        )
        .await?;
    let spoof = timeout(LIMIT, incoming.next()).await.unwrap().unwrap()?;
    assert_eq!(spoof.header().member().unwrap().as_str(), "NameLost");
    assert_eq!(
        spoof.header().sender().unwrap(),
        sender.unique_name().unwrap()
    );
    verify(&owner, NAME).await?;
    assert!(poll_once(service.lost()).await.is_none());
    assert!(owner.release_name(NAME).await?);
    timeout(LIMIT, service.lost()).await.unwrap();
    assert!(
        !DBusProxy::new(&owner)
            .await?
            .name_has_owner(NAME.try_into()?)
            .await?
    );
    Ok(())
}

#[tokio::test]
async fn wait_for_existing_and_late_owners() -> zbus::Result<()> {
    let bus = Bus::start();
    let observer = bus.builder().build().await?;
    let mut pending = std::pin::pin!(wait_for_owner(&observer, NAME));
    assert!(
        timeout(Duration::from_millis(30), &mut pending)
            .await
            .is_err()
    );
    let service = claim(bus.builder(), NAME).await?.unwrap();
    timeout(LIMIT, pending).await.unwrap()?;
    timeout(LIMIT, wait_for_owner(&observer, NAME))
        .await
        .unwrap()?;
    verify(service.connection(), NAME).await?;
    Ok(())
}

#[tokio::test]
async fn bus_disconnect_ends_owner_and_waiter() -> zbus::Result<()> {
    let bus = Bus::start();
    let mut service = claim(bus.builder(), NAME).await?.unwrap();
    let observer = bus.builder().build().await?;
    let mut waiting = std::pin::pin!(wait_for_owner(&observer, "org.neuzot.Absent"));
    assert!(
        timeout(Duration::from_millis(30), &mut waiting)
            .await
            .is_err()
    );
    assert!(poll_once(service.lost()).await.is_none());
    drop(bus);
    timeout(LIMIT, service.lost()).await.unwrap();
    assert!(timeout(LIMIT, waiting).await.unwrap().is_err());
    Ok(())
}

async fn check_owner(bus: &Connection, expected: bool) {
    let worker = bus.clone();
    let blocking = tokio::task::spawn_blocking(move || verify_blocking(&worker, NAME));
    for result in [verify(bus, NAME).await, blocking.await.unwrap()] {
        if expected {
            result.unwrap();
        } else {
            assert!(
                matches!(result, Err(fdo::Error::NameHasNoOwner(_))),
                "{result:?}"
            );
        }
    }
}

#[tokio::test]
async fn verification_tracks_the_current_unique_owner() -> zbus::Result<()> {
    let bus = Bus::start();
    let first = claim(bus.builder(), NAME).await?.unwrap();
    check_owner(first.connection(), true).await;
    assert!(first.connection().release_name(NAME).await?);
    check_owner(first.connection(), false).await;
    let next = claim(bus.builder(), NAME).await?.unwrap();
    check_owner(first.connection(), false).await;
    check_owner(next.connection(), true).await;
    Ok(())
}
