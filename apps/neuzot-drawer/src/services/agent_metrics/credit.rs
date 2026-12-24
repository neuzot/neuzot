//! Read the organization balance once, independently of Codex API launch profiles.
//! The local T3 bridge checks KeyHub and never grants access to browser credentials.
use std::{
    fs,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            fs::MetadataExt,
            net::{SocketAddr, UnixDatagram},
        },
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, Debug, serde::Deserialize)]
pub struct Credit {
    /// Amounts in USD cents. Missing observations must not look like zero balance.
    pub remaining: Option<u64>,
    pub total: Option<u64>,
    /// Earliest upcoming expiration of a grant with a positive balance.
    pub expiry: Option<String>,
    #[serde(default)]
    pub updated_at: u64,
    pub locked: bool,
}

fn parse(payload: &[u8], now: u64) -> Option<Credit> {
    let credit: Credit = serde_json::from_slice(payload).ok()?;
    if credit.locked {
        return Some(Credit {
            locked: true,
            ..Credit::default()
        });
    }
    let total = credit.total?;
    if total == 0
        || credit.remaining? > total
        || now.checked_sub(credit.updated_at)? > 600
        || credit.expiry.as_ref().is_some_and(|s| {
            s.len() != 10 || chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_err()
        })
    {
        return None;
    }
    Some(credit)
}

fn query() -> Option<Credit> {
    let dir = neuzot_shell_common::paths::runtime_dir().join("t3-keyhub-usage");
    let meta = fs::symlink_metadata(&dir).ok()?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != fs::metadata("/proc/self").ok()?.uid()
    {
        return None;
    }
    // Connect a private datagram endpoint so only replies from this bridge are accepted.
    let name =
        SocketAddr::from_abstract_name(format!("neuzot-credit-{}", std::process::id())).ok()?;
    let sock = UnixDatagram::bind_addr(&name).ok()?;
    let timeout = Some(Duration::from_millis(250));
    sock.set_read_timeout(timeout).ok()?;
    sock.set_write_timeout(timeout).ok()?;
    sock.connect(dir.join("credit.sock")).ok()?;
    sock.send(b"credit-v1").ok()?;
    let mut buffer = [0; 512];
    let n = sock.recv(&mut buffer).ok()?;
    if n == buffer.len() {
        return None;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    parse(&buffer[..n], now)
}

pub fn read() -> Credit {
    query().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_locked_missing_or_stale_credit() {
        let locked = parse(br#"{"locked":true,"remaining":123,"total":456}"#, 1200).unwrap();
        assert!(locked.locked);
        assert!(locked.remaining.is_none());
        assert!(parse(br#"{"locked":false}"#, 1200).is_none());
        let raw = br#"{"locked":false,"remaining":0,"total":7500,"updated_at":1000}"#;
        assert_eq!(parse(raw, 1000).unwrap().remaining, Some(0));
        assert!(parse(raw, 1601).is_none());
        assert!(parse(raw, 999).is_none());
    }

    #[test]
    fn validates_amounts_and_grant_dates() {
        let raw = br#"{"locked":false,"remaining":989,"total":7500,"updated_at":1000,"expiry":"2027-01-12"}"#;
        let credit = parse(raw, 1200).unwrap();
        assert_eq!(credit.remaining, Some(989));
        assert_eq!(credit.expiry.as_deref(), Some("2027-01-12"));
        assert!(
            parse(
                br#"{"locked":false,"remaining":2,"total":1,"updated_at":1000}"#,
                1000
            )
            .is_none()
        );
        assert!(parse(br#"{"locked":false,"remaining":0,"total":1,"updated_at":1000,"expiry":"2027-02-30"}"#, 1000).is_none());
    }
}
