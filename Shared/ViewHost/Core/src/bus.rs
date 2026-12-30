//! Blocking transport for one worker. Only Open addresses a well-known name.
use super::Result;
use neuzot_bus::Peer;
use neuzot_proto::{
    transport::{self, Outcome, Receipt, Request, RequestId, Response, sealed},
    view::{Cursor, Event, INTERFACE, MAX_COMMAND, MAX_FRAME, Manifest, Open, PATH, Reply},
};
use serde::{Serialize, de::DeserializeOwned};
use zbus::{Message, blocking::{Connection, connection::Builder}, zvariant::OwnedFd};

enum Channel {
    View,
    Transport,
    Private,
}

pub(super) struct Bus {
    connection: Connection,
    peer: Peer,
    owner: String,
    channel: Channel,
    unanswered: Option<Receipt>,
}

fn connect() -> Result<Connection> {
    Builder::session().and_then(|b| b.method_timeout(transport::CALL_TIMEOUT).build())
        .map_err(|_| "세션 버스를 사용할 수 없습니다")
}

fn encode(value: &impl Serialize) -> Result<String> {
    let payload = serde_json::to_string(value).map_err(|_| "잘못된 요청")?;
    if payload.len() > MAX_COMMAND { return Err("요청이 너무 큽니다"); }
    Ok(payload)
}

fn sender(dest: &str, answer: &Message) -> Result<String> {
    let owner = answer.header().sender().ok_or("발신자가 없습니다")?.to_string();
    if !owner.starts_with(':') || (dest.starts_with(':') && owner != dest) {
        return Err("제공자가 변경되었습니다");
    }
    Ok(owner)
}

fn decode<T: DeserializeOwned>(dest: &str, answer: Message) -> Result<(String, T)> {
    let owner = sender(dest, &answer)?;
    let body = answer.body();
    let data: &str = body.deserialize().map_err(|_| "잘못된 응답")?;
    if data.len() > MAX_FRAME { return Err("응답이 너무 큽니다"); }
    Ok((owner, serde_json::from_str(data).map_err(|_| "지원하지 않는 화면입니다")?))
}

fn private_call(
    connection: &Connection, dest: &str, method: &str, payload: &str,
) -> Result<(String, Reply)> {
    let fd = OwnedFd::from(sealed::encode(payload, MAX_COMMAND)
        .map_err(|_| "비공개 요청을 만들 수 없습니다.")?);
    let reply = connection.call_method(Some(dest), PATH, Some(INTERFACE), method, &(fd,))
        .map_err(|_| "비공개 화면에 연결할 수 없습니다.")?;
    let owner = sender(dest, &reply)?;
    let fd: OwnedFd = reply.body().deserialize().map_err(|_| "잘못된 화면 응답입니다.")?;
    let data = sealed::decode(fd.into(), MAX_FRAME).map_err(|_| "화면 응답을 읽을 수 없습니다.")?;
    Ok((owner, serde_json::from_str(&data).map_err(|_| "지원하지 않는 화면입니다.")?))
}

fn call<T: DeserializeOwned>(
    conn: &Connection, owner: &str, interface: &str, method: &str, payload: &str,
) -> Result<T> {
    let reply = conn.call_method(Some(owner), PATH, Some(interface), method, &(payload,))
        .map_err(|_| "화면 제공자의 응답을 받지 못했습니다.")?;
    decode(owner, reply).map(|(_, value)| value)
}

impl Bus {
    fn check_owner(&self) -> Result<()> {
        self.peer.check().map_err(|_| "화면 연결이 끊겼습니다")
    }

    pub(super) fn open(provider: &Manifest, req: &Open) -> Result<(Self, Reply)> {
        let connection = connect()?;
        let dest = provider.bus.as_str();
        let payload = encode(req)?;
        // Decide before Open so a missing or older service never receives a
        // private query through the legacy string fallback.
        let (channel, (owner, reply)) = if provider.private {
            (Channel::Private, private_call(&connection, dest, "OpenFd", &payload)?)
        } else {
            Self::open_public(&connection, dest, &payload)?
        };
        // A unique name is meaningful only on the connection that received
        // Open. A subsequent loss invalidates this lease even if IDs repeat.
        let peer = Peer::watch(&connection, dest, &owner).map_err(|_| "제공자가 변경되었습니다")?;
        Ok((Self { connection, peer, owner, channel, unanswered: None }, reply))
    }

    fn open_public(connection: &Connection, dest: &str, payload: &str) -> Result<(Channel, (String, Reply))> {
        let open = |interface: &str| {
            connection.call_method(Some(dest), PATH, Some(interface), "Open", &(payload,))
        };
        // Negotiate on the read only. A timeout or a lost command reply must
        // never cause another dispatch through a different interface.
        let (channel, answer) = match open(transport::INTERFACE) {
            Err(zbus::Error::MethodError(name, ..)) if matches!(name.as_str(),
                "org.freedesktop.DBus.Error.UnknownInterface" |
                "org.freedesktop.DBus.Error.UnknownMethod") => (Channel::View, open(INTERFACE)),
            result => (Channel::Transport, result),
        };
        Ok((channel, decode(dest, answer.map_err(|_| "화면을 열 수 없습니다")?)?))
    }

    pub(super) fn snapshot(&self, cursor: &Cursor) -> Result<Reply> {
        self.check_owner()?;
        let reply = if matches!(self.channel, Channel::Private) {
            private_call(&self.connection, &self.owner, "SnapshotFd", &encode(cursor)?)?.1
        } else {
            call(&self.connection, &self.owner, INTERFACE, "Snapshot", &encode(cursor)?)?
        };
        self.check_owner()?;
        Ok(reply)
    }

    pub(super) fn event(&mut self, event: &Event) -> Result<Response<Reply>> {
        if !matches!(self.channel, Channel::Transport) {
            // View1 has one outstanding call per lease, correlated by D-Bus.
            let payload = encode(event)?;
            self.check_owner()?;
            let result = if matches!(self.channel, Channel::Private) {
                private_call(&self.connection, &self.owner, "EventFd", &payload)?.1
            } else {
                call(&self.connection, &self.owner, INTERFACE, "Event", &payload)?
            };
            self.check_owner().map_err(|_| "제공자가 변경되어 처리 결과를 확인할 수 없습니다.")?;
            return Ok(Response { id: RequestId::from(event), result });
        }
        let request = Request::new(event.clone()).map_err(|_| "요청 ID를 만들 수 없습니다")?;
        let payload = encode(&request)?;
        self.check_owner()?;
        self.unanswered = request.receipt();
        let response: Response<Reply> = call(
            &self.connection, &self.owner, transport::INTERFACE, "Exchange", &payload,
        )?;
        self.check_owner()?;
        if response.id != RequestId::from(event)
            || matches!(&response.result, Reply::Spawned { .. } | Reply::Failed { .. })
                && matches!(Outcome::from_reply(response.id, &response.result), Outcome::Unconfirmed)
        {
            // Keep the receipt for an outcome lookup against the original owner.
            return Err("다른 요청에 대한 응답입니다");
        }
        self.unanswered = None;
        Ok(response)
    }

    /// A timeout can leave the original connection usable. Never resolve
    /// its receipt on a new bus, where the same unique name may be reused.
    pub(super) fn outcome(&self) -> Option<Outcome> {
        let receipt = self.unanswered?;
        let lookup = || -> Result<Response<Outcome>> {
            self.check_owner()?;
            let response = call(&self.connection, &self.owner, transport::INTERFACE, "Outcome", &encode(&receipt)?)?;
            self.check_owner()?;
            Ok(response)
        };
        Some(lookup().ok().and_then(|reply| reply.for_request(receipt.id))
            .unwrap_or(Outcome::Unconfirmed))
    }

    pub(super) fn close(&self, cursor: &Cursor) {
        if self.check_owner().is_err() { return; }
        if let Ok(json) = encode(cursor) {
            let dest = Some(self.owner.as_str());
            if matches!(self.channel, Channel::Private) {
                if let Ok(fd) = sealed::encode(&json, MAX_COMMAND) {
                    let _ = self.connection.call_method(dest, PATH, Some(INTERFACE), "CloseFd", &(OwnedFd::from(fd),));
                }
            } else {
                let _ = self.connection.call_method(dest, PATH, Some(INTERFACE), "Close", &(json,));
            }
        }
    }
}
