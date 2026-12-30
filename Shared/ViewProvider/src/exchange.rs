//! Transport1 and View1 share the same sender-bound leases and Surface state
//! machine. Only a receipt can cross a connection boundary, never a lease.
use super::{Provider, decode, encode, sender, unavailable};
use neuzot_proto::transport::{Outcome, Receipt, Request, RequestId, Response};
use std::{collections::VecDeque, sync::Mutex, time::Duration};
use tokio::sync::watch;
use zbus::{Connection, fdo, message::Header};

const HISTORY: usize = 128;
const WAIT: Duration = Duration::from_secs(2);

pub struct Transport {
    service: Provider,
    outcomes: Mutex<VecDeque<(Receipt, watch::Receiver<Outcome>)>>,
}

impl Transport {
    pub fn new(service: Provider) -> Self {
        Self { service, outcomes: Mutex::new(VecDeque::new()) }
    }

    fn track(&self, receipt: Receipt) -> fdo::Result<watch::Sender<Outcome>> {
        let mut outcomes = self.outcomes.lock().map_err(unavailable)?;
        if outcomes.iter().any(|(key, _)| *key == receipt) {
            return Err(fdo::Error::InvalidArgs("Duplicate command receipt".into()));
        }
        let (tx, rx) = watch::channel(Outcome::Unconfirmed);
        if outcomes.len() == HISTORY { outcomes.pop_front(); }
        outcomes.push_back((receipt, rx));
        Ok(tx)
    }
}

#[zbus::interface(name = "org.neuzot.Transport1")]
impl Transport {
    async fn open(
        &self, body: &str, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        self.service.open(body, bus, header).await
    }

    async fn exchange(
        &self, body: &str, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        self.service.require_channel(false)?;
        let request: Request = decode(body)?;
        let receipt = request.receipt();
        let event = request.into_event()
            .ok_or_else(|| fdo::Error::InvalidArgs("Wrong request type".into()))?;
        let id = RequestId::from(&event);
        let caller = sender(&header)?;
        let tx = receipt.map(|key| self.track(key)).transpose()?;
        let result = self.service.with_view((caller, id.view), bus, move |surface| {
            let reply = surface.event(event)?;
            // Publish in the worker before serializing or attempting delivery.
            // Losing the caller during a launch does not discard its outcome.
            if let Some(tx) = tx {
                let _ = tx.send(Outcome::from_reply(id, &reply));
            }
            Ok(reply)
        }).await?;
        encode(Response { id, result })
    }

    async fn outcome(&self, body: &str, #[zbus(connection)] bus: &Connection) -> fdo::Result<String> {
        self.service.require_channel(false)?;
        let receipt: Receipt = decode(body)?;
        neuzot_bus::verify(bus, &self.service.manifest.bus).await?;
        let pending = self.outcomes.lock().map_err(unavailable)?.iter()
            .find(|(key, _)| *key == receipt).map(|(_, rx)| rx.clone());
        let result = if let Some(mut rx) = pending {
            // Never hold a registry or view lock while a launch is finishing.
            let _ = tokio::time::timeout(WAIT, rx.changed()).await;
            *rx.borrow()
        } else {
            Outcome::Unconfirmed
        };
        encode(Response { id: receipt.id, result })
    }
}
