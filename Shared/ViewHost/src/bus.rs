//! Blocking transport for one worker. Only Open addresses a well-known name.
use super::Result;
use neuzot_proto::{
    transport::{self, Outcome, Receipt, Request, RequestId, Response},
    view::{Cursor, Event, INTERFACE, MAX_COMMAND, MAX_FRAME, Open, PATH, Reply},
};
use serde::{Serialize, de::DeserializeOwned};
use zbus::{Message, blocking::{Connection, connection::Builder}};

pub(super) struct Bus {
    connection: Connection,
    owner: String,
    extended: bool,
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

fn decode<T: DeserializeOwned>(dest: &str, answer: Message) -> Result<(String, T)> {
    let owner = answer.header().sender().ok_or("발신자가 없습니다")?.to_string();
    if !owner.starts_with(':') || (dest.starts_with(':') && owner != dest) {
        return Err("제공자가 변경되었습니다");
    }
    let body = answer.body();
    let data: &str = body.deserialize().map_err(|_| "잘못된 응답")?;
    if data.len() > MAX_FRAME { return Err("응답이 너무 큽니다"); }
    Ok((owner, serde_json::from_str(data).map_err(|_| "지원하지 않는 화면입니다")?))
}

fn call<T: DeserializeOwned>(
    conn: &Connection, owner: &str, interface: &str, method: &str, payload: &str,
) -> Result<T> {
    let reply = conn.call_method(Some(owner), PATH, Some(interface), method, &(payload,))
        .map_err(|_| "응답을 받지 못했습니다. 실행 결과를 확인하세요")?;
    decode(owner, reply).map(|(_, value)| value)
}

impl Bus {
    // A process can release its well-known name without disconnecting. Never
    // route an old event to the replacement, even if view numbers are reused.
    pub(super) fn check_owner(&self, provider: &str) -> Result<()> {
        let lost = "화면 연결이 끊겼습니다";
        let reply = self.connection.call_method(
            Some("org.freedesktop.DBus"), "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"), "GetNameOwner", &(provider,),
        ).map_err(|_| lost)?;
        let body = reply.body();
        let owner: &str = body.deserialize().map_err(|_| lost)?;
        if owner != self.owner { return Err(lost); }
        Ok(())
    }

    pub(super) fn open(dest: &str, req: &Open) -> Result<(Self, Reply)> {
        let connection = connect()?;
        let payload = encode(req)?;
        let open = |interface: &str| {
            connection.call_method(Some(dest), PATH, Some(interface), "Open", &(payload.as_str(),))
        };
        // Negotiate on the read only. A timeout or a lost command reply must
        // never cause another dispatch through a different interface.
        let (extended, answer) = match open(transport::INTERFACE) {
            Err(zbus::Error::MethodError(name, ..)) if matches!(name.as_str(),
                "org.freedesktop.DBus.Error.UnknownInterface" |
                "org.freedesktop.DBus.Error.UnknownMethod") => (false, open(INTERFACE)),
            result => (true, result),
        };
        let (owner, reply) = decode(dest, answer.map_err(|_| "화면을 열 수 없습니다")?)?;
        Ok((Self { connection, owner, extended, unanswered: None }, reply))
    }

    pub(super) fn snapshot(&self, cursor: &Cursor) -> Result<Reply> {
        call(&self.connection, &self.owner, INTERFACE, "Snapshot", &encode(cursor)?)
    }

    pub(super) fn event(&mut self, event: &Event) -> Result<Response<Reply>> {
        if !self.extended {
            // View1 has one outstanding call per lease, correlated by D-Bus.
            let result = call(&self.connection, &self.owner, INTERFACE, "Event", &encode(event)?)?;
            return Ok(Response { id: RequestId::from(event), result });
        }
        let request = Request::new(event.clone()).map_err(|_| "요청 ID를 만들 수 없습니다")?;
        let payload = encode(&request)?;
        self.unanswered = request.receipt();
        let response: Response<Reply> = call(
            &self.connection, &self.owner, transport::INTERFACE, "Exchange", &payload,
        )?;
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

    /// The old connection may already be gone. A new one can only read the
    /// receipt, not resume the lease or activate a replacement provider.
    pub(super) fn outcome(&self) -> Option<Outcome> {
        let receipt = self.unanswered?;
        let lookup = || -> Result<Response<Outcome>> {
            call(&connect()?, &self.owner, transport::INTERFACE, "Outcome", &encode(&receipt)?)
        };
        Some(lookup().ok().and_then(|reply| reply.for_request(receipt.id))
            .unwrap_or(Outcome::Unconfirmed))
    }

    pub(super) fn close(&self, cursor: &Cursor) {
        if let Ok(json) = encode(cursor) {
            let _ = self.connection.call_method(Some(self.owner.as_str()), PATH, Some(INTERFACE), "Close", &(json,));
        }
    }
}
