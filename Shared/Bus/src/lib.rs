//! Bind each service or request to one session-bus connection. A unique name
//! alone can be reused after the daemon restarts. Never reconnect in a lease.
#[cfg(feature = "framing")]
pub mod framed;
mod peer;
pub use peer::Peer;

use futures_lite::StreamExt;
use zbus::{Connection, MessageStream, connection::Builder, fdo};

const DBUS: &str = "org.freedesktop.DBus";

async fn signals(bus: &Connection, member: &'static str, name: &str) -> zbus::Result<MessageStream> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DBUS)?
        .path("/org/freedesktop/DBus")?
        .interface(DBUS)?
        .member(member)?
        .arg(0, name)?
        .build();
    MessageStream::for_match_rule(rule, bus, Some(8)).await
}

async fn lost(bus: &Connection, stream: &mut MessageStream) {
    loop {
        tokio::select! {
            _ = bus.closed() => return,
            item = stream.next() => match item {
                // MatchRule cannot resolve every well-known sender locally.
                Some(Ok(msg)) if msg.header().sender().is_none_or(|s| s.as_str() != DBUS) => {}
                _ => return,
            }
        }
    }
}

/// Observe an activation without requesting the name or starting a process.
/// Subscribe first so a fast winner cannot slip between the lookup and wait.
pub async fn wait_for_owner(bus: &Connection, name: &str) -> zbus::Result<()> {
    let mut changes = signals(bus, "NameOwnerChanged", name).await?;
    let proxy = fdo::DBusProxy::new(bus).await?;
    let name = zbus::names::BusName::try_from(name)?;
    while !proxy.name_has_owner(name.clone()).await? {
        match changes.next().await {
            Some(message) => {
                message?;
            }
            None => return Err(zbus::Error::Failure("Session bus closed".into())),
        }
    }
    Ok(())
}

/// Register interfaces before taking the name. Even if an older service
/// allows replacement, never take over or join a queue behind it.
pub async fn claim(builder: Builder<'_>, name: &'static str) -> zbus::Result<Option<Service>> {
    let bus = builder.build().await?;
    let stream = signals(&bus, "NameLost", name).await?;
    match bus
        .request_name_with_flags(name, fdo::RequestNameFlags::DoNotQueue.into())
        .await
    {
        Ok(fdo::RequestNameReply::PrimaryOwner) => Ok(Some(Service { bus, stream })),
        Err(zbus::Error::NameTaken) | Ok(fdo::RequestNameReply::Exists) => Ok(None),
        Ok(_) => Err(zbus::Error::Failure("Unexpected bus ownership state".into())),
        Err(error) => Err(error),
    }
}

pub struct Service {
    bus: Connection,
    stream: MessageStream,
}

impl Service {
    pub fn connection(&self) -> &Connection {
        &self.bus
    }

    pub async fn lost(&mut self) {
        lost(&self.bus, &mut self.stream).await;
    }
}

async fn current(bus: &Connection, name: &str) -> fdo::Result<zbus::names::OwnedUniqueName> {
    let name = zbus::names::BusName::try_from(name)
        .map_err(|_| fdo::Error::InvalidArgs("Invalid bus name".into()))?;
    fdo::DBusProxy::new(bus).await?.get_name_owner(name).await
}

/// Check the same connection which admitted the request, including after
/// blocking on user input or waiting for a worker slot.
pub async fn verify(bus: &Connection, name: &str) -> fdo::Result<()> {
    let owner = current(bus, name).await?;
    if bus.unique_name() != Some(&owner) {
        return Err(fdo::Error::NameHasNoOwner(name.into()));
    }
    Ok(())
}

/// For a service's spawn_blocking workers only.
pub fn verify_blocking(bus: &Connection, name: &str) -> fdo::Result<()> {
    tokio::runtime::Handle::current().block_on(verify(bus, name))
}

/// Async counterpart of Peer for clients that can select on the loss signal.
/// Keep this watch for exactly one Open reply and discard the channel on loss.
pub struct Owner {
    bus: Connection,
    name: &'static str,
    sender: zbus::names::OwnedUniqueName,
    changes: MessageStream,
}

impl Owner {
    pub async fn watch(
        bus: Connection,
        name: &'static str,
        reply: &zbus::Message,
    ) -> zbus::Result<Self> {
        let sender = reply
            .header()
            .sender()
            .ok_or_else(|| zbus::Error::Failure("Missing reply sender".into()))?
            .to_owned()
            .into();
        let changes = signals(&bus, "NameOwnerChanged", name).await?;
        let owner = Self {
            bus,
            name,
            sender,
            changes,
        };
        owner.check().await?;
        Ok(owner)
    }

    pub async fn check(&self) -> zbus::Result<()> {
        if current(&self.bus, self.name).await? != self.sender {
            return Err(zbus::Error::Failure("Service owner changed".into()));
        }
        Ok(())
    }

    pub async fn lost(&mut self) {
        lost(&self.bus, &mut self.changes).await;
    }
}
