use super::{Bus, LIMIT, NAME};
use neuzot_bus::Peer;
use std::{
    io::{ErrorKind, Read},
    os::unix::net::UnixStream,
};
use zbus::{
    blocking::Connection,
    fdo::{RequestNameFlags, RequestNameReply},
};

fn watch(client: &Connection, owner: &Connection) -> (Peer, UnixStream, UnixStream) {
    let peer = Peer::watch(client, NAME, owner.unique_name().unwrap().as_str()).unwrap();
    assert!(!peer.is_lost());
    peer.check().unwrap();
    let (local, remote) = UnixStream::pair().unwrap();
    peer.close_on_loss(&local).unwrap();
    (peer, local, remote)
}

fn assert_lost(peer: &Peer, mut local: &UnixStream, mut remote: &UnixStream) {
    // Both original FDs stay open. check() could itself cause shutdown;
    // observe EOF first to prove that the monitor wakes the blocked reader.
    local.set_read_timeout(Some(LIMIT)).unwrap();
    remote.set_read_timeout(Some(LIMIT)).unwrap();
    assert_eq!(local.read(&mut [0]).unwrap(), 0);
    assert_eq!(remote.read(&mut [0]).unwrap(), 0);
    assert!(peer.is_lost());
    assert!(peer.check().is_err());
    assert_eq!(
        peer.close_on_loss(local).unwrap_err().kind(),
        ErrorKind::ConnectionAborted
    );
}

#[test]
fn reacquiring_on_the_same_connection_cannot_revive_a_peer() -> zbus::Result<()> {
    let bus = Bus::start();
    let owner = bus.blocking();
    let client = bus.blocking();
    owner.request_name(NAME)?;
    assert!(Peer::watch(&client, NAME, client.unique_name().unwrap().as_str()).is_err());
    let (peer, local, remote) = watch(&client, &owner);
    assert!(owner.release_name(NAME)?);
    owner.request_name(NAME)?;
    assert_lost(&peer, &local, &remote);
    Peer::watch(&client, NAME, owner.unique_name().unwrap().as_str())?.check()?;
    assert!(peer.check().is_err());
    Ok(())
}

#[test]
fn replacement_permanently_closes_the_old_lease() -> zbus::Result<()> {
    let bus = Bus::start();
    let owner = bus.blocking();
    let client = bus.blocking();
    let replacement = bus.blocking();
    let flags = RequestNameFlags::AllowReplacement | RequestNameFlags::DoNotQueue;
    assert_eq!(
        owner.request_name_with_flags(NAME, flags)?,
        RequestNameReply::PrimaryOwner
    );
    let (peer, local, remote) = watch(&client, &owner);
    let flags = RequestNameFlags::ReplaceExisting | RequestNameFlags::DoNotQueue;
    assert_eq!(
        replacement.request_name_with_flags(NAME, flags)?,
        RequestNameReply::PrimaryOwner
    );
    assert_lost(&peer, &local, &remote);
    assert!(Peer::watch(&client, NAME, owner.unique_name().unwrap().as_str()).is_err());
    Peer::watch(&client, NAME, replacement.unique_name().unwrap().as_str())?.check()?;
    assert!(peer.check().is_err());
    Ok(())
}

#[test]
fn disconnect_wakes_pending_peer_io() -> zbus::Result<()> {
    let bus = Bus::start();
    let owner = bus.blocking();
    let client = bus.blocking();
    owner.request_name(NAME)?;
    let (peer, local, remote) = watch(&client, &owner);
    drop(bus);
    assert_lost(&peer, &local, &remote);
    Ok(())
}
