//! A calendar-specific journal. Never read or modify the user's other calendars.
use super::super::Event;
use super::{
    Error, Result,
    http::{escape, field, request},
    oauth,
};
use chrono::{DateTime, SecondsFormat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) const CALENDARS: &str = "https://www.googleapis.com/calendar/v3/calendars";

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Journal {
    pub key: Option<String>,
    pub calendar: Option<String>,
    slots: BTreeMap<String, Slot>,
}
#[derive(Serialize, Deserialize)]
struct Slot {
    id: String,
    until: u64,
    digest: Option<[u8; 32]>,
    etag: Option<String>,
    held: bool,
}

impl Journal {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(Error::Storage),
            Ok(data) => serde_json::from_slice(&data).map_err(|_| Error::Storage),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path.parent().ok_or(Error::Storage)?;
        fs::create_dir_all(dir).map_err(|_| Error::Storage)?;
        let temp = dir.join(oauth::random()?);
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|_| Error::Storage)?;
        let data = serde_json::to_vec(self).map_err(|_| Error::Storage)?;
        let saved = file
            .write_all(&data)
            .and_then(|_| file.sync_all())
            .and_then(|_| fs::rename(&temp, path));
        if saved.is_err() {
            let _ = fs::remove_file(&temp);
        }
        saved.map_err(|_| Error::Storage)
    }

    // Reuse the previous calendar only if this grant can still access it.
    pub fn attach(&mut self, access: &str, active: &mut impl FnMut() -> bool) -> Result<()> {
        if let Some(id) = &self.calendar {
            let url = format!("{CALENDARS}/{}", escape(id));
            let (code, _) = request(&url, "GET", Some(access), None, None)?;
            match code {
                200 => return Ok(()),
                404 | 410 => (),
                _ => return Err(failure(code)),
            }
        }
        if !active() {
            return Err(Error::Cancelled);
        }
        // No automatic retry of a non-idempotent calendar creation.
        let (code, v) = request(
            CALENDARS,
            "POST",
            Some(access),
            None,
            Some(r#"{"summary":"Neuzot 한도"}"#),
        )?;
        if !(200..300).contains(&code) {
            return Err(failure(code));
        }
        self.calendar = Some(field(&v, "id")?);
        self.slots.clear();
        Ok(())
    }
}

fn failure(code: u16) -> Error {
    match code {
        408 | 429 | 500..=599 => Error::Retry,
        401 | 403 => Error::Auth,
        _ => Error::Invalid,
    }
}

fn time(t: u64) -> Option<String> {
    let dt = DateTime::from_timestamp(i64::try_from(t).ok()?, 0)?;
    (t <= 253402300799).then(|| dt.to_rfc3339_opts(SecondsFormat::Secs, true))
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Scheduled {
    title: String,
    until: u64,
    description: String,
}

impl Scheduled {
    pub fn same_slot(&self, other: &Self) -> bool {
        self.title == other.title
    }
    pub fn future(&self, now: u64) -> bool {
        self.until > now
    }
    pub fn from_event(e: Event) -> Option<Self> {
        if !super::super::GROUPS.contains(&e.group) || !super::super::PERIODS.contains(&e.period) {
            return None;
        }
        time(e.reset_at.checked_add(60)?)?;
        let pct = match e.remaining {
            Some(n) if n > 0. && n < 1. => "1% 미만".into(),
            Some(n) if (0.0..=100.0).contains(&n) => format!("{}%", n.round() as u8),
            _ => "미확인".into(),
        };
        let description = if e.period == "주간" {
            let cost = match e.cost_usd {
                Some(n) if n > 0. && n < 0.01 => "US$0.01 미만".into(),
                Some(n) if n.is_finite() && n >= 0. => format!("US${:.2}", n.abs()),
                _ => "미확인".into(),
            };
            format!("잔여 {pct}\n7일 API 추정치 {cost}")
        } else {
            format!("잔여 {pct}")
        };
        Some(Self {
            title: format!("{} · {}", e.group, e.period),
            until: e.reset_at,
            description,
        })
    }

    fn digest(&self) -> [u8; 32] {
        Sha256::digest(self.description.as_bytes()).into()
    }
    fn body(&self, id: &str) -> Value {
        json!({"id":id,"summary":self.title,"description":self.description,
            "start":{"dateTime":time(self.until)},"end":{"dateTime":time(self.until+60)},
            "visibility":"private","transparency":"transparent","reminders":{"useDefault":false}})
    }

    pub fn due(&self, j: &Journal, now: u64) -> bool {
        if self.until <= now {
            return false;
        }
        match j.slots.get(&self.title) {
            None => true,
            Some(s) if s.held => s.until != self.until,
            Some(s) => s.etag.is_none() || s.until != self.until || s.digest != Some(self.digest()),
        }
    }

    pub fn publish(
        &self,
        j: &mut Journal,
        path: &Path,
        access: &str,
        active: impl FnMut() -> bool,
    ) -> Result<()> {
        let calendar = escape(j.calendar.as_deref().ok_or(Error::Invalid)?);
        self.sync(j, path, super::now(), active, |id, tag, body| {
            let base = format!("{CALENDARS}/{calendar}/events");
            let (url, method) = if tag.is_some() {
                (format!("{base}/{}", escape(id)), "PUT")
            } else {
                (base, "POST")
            };
            request(&url, method, Some(access), tag, Some(&body.to_string()))
        })
    }

    fn sync(
        &self,
        j: &mut Journal,
        path: &Path,
        now: u64,
        mut active: impl FnMut() -> bool,
        mut send: impl FnMut(&str, Option<&str>, Value) -> Result<(u16, Value)>,
    ) -> Result<()> {
        if !self.due(j, now) {
            return Ok(());
        }
        let rollover = j.slots.get(&self.title).is_some_and(|s| s.until <= now);
        if let Some(s) = j.slots.get_mut(&self.title)
            && s.held
            && !rollover
        {
            s.until = self.until;
            return j.save(path);
        }
        // After a conflict on the previous cycle only, restart with a fresh ID.
        for attempt in 0..2 {
            if j.slots
                .get(&self.title)
                .is_none_or(|s| s.held || (rollover && s.etag.is_none()))
            {
                let slot = Slot {
                    id: oauth::random()?,
                    until: self.until,
                    digest: None,
                    etag: None,
                    held: false,
                };
                j.slots.insert(self.title.clone(), slot);
                j.save(path)?;
            }
            let s = j.slots.get_mut(&self.title).ok_or(Error::Storage)?;
            if !active() {
                return Err(Error::Cancelled);
            }
            let updating = s.etag.is_some();
            let (code, v) = send(&s.id, s.etag.as_deref(), self.body(&s.id))?;
            match code {
                200..=299 => {
                    s.etag = Some(field(&v, "etag")?);
                    s.digest = Some(self.digest());
                }
                404 | 410 | 412 if updating => {
                    s.held = true;
                    if rollover && attempt == 0 {
                        continue;
                    }
                }
                // An insert with a lost response may already exist. Never replace
                // remote content without a confirmed ETag.
                409 => s.held = true,
                _ => return Err(failure(code)),
            }
            s.until = self.until;
            return j.save(path);
        }
        Err(Error::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, path::PathBuf};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(oauth::random().unwrap()))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn event(until: u64, pct: f64) -> Scheduled {
        Scheduled::from_event(Event {
            group: "Gemini",
            period: "5시간",
            remaining: Some(pct),
            reset_at: until,
            cost_usd: None,
        })
        .unwrap()
    }
    #[test]
    fn payload_is_closed_and_rounding_is_display_only() {
        let s = event(100, 0.4);
        assert_eq!(
            s.body("id"),
            json!({"summary":"Gemini · 5시간","description":"잔여 1% 미만","id":"id",
            "start":{"dateTime":"1970-01-01T00:01:40Z"},"end":{"dateTime":"1970-01-01T00:02:40Z"},
            "visibility":"private","transparency":"transparent","reminders":{"useDefault":false}})
        );
        let mut source = Event {
            group: "Codex",
            period: "주간",
            remaining: Some(12.0),
            reset_at: 100,
            cost_usd: Some(0.),
        };
        assert_eq!(
            Scheduled::from_event(source.clone()).unwrap().description,
            "잔여 12%\n7일 API 추정치 US$0.00"
        );
        source.cost_usd = Some(0.0004);
        assert!(
            Scheduled::from_event(source.clone())
                .unwrap()
                .description
                .ends_with("US$0.01 미만")
        );
        source.cost_usd = None;
        assert!(
            Scheduled::from_event(source.clone())
                .unwrap()
                .description
                .ends_with("미확인")
        );
        source.group = "private title";
        assert!(Scheduled::from_event(source).is_none());
    }
    #[test]
    fn edit_or_deletion_is_held_until_after_reset() {
        for code in [404, 410, 412] {
            let path = Temp::new();
            let mut j = Journal::default();
            let mut old = String::new();
            event(100, 21.)
                .sync(
                    &mut j,
                    &path.0,
                    1,
                    || true,
                    |id, tag, _| {
                        assert!(tag.is_none());
                        old = id.into();
                        Ok((200, json!({"etag":"\"one\""})))
                    },
                )
                .unwrap();
            assert_eq!(
                fs::metadata(&path.0).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert!(!fs::read_to_string(&path.0).unwrap().contains("잔여"));
            let mut j = Journal::load(&path.0).unwrap();
            assert!(!event(100, 21.1).due(&j, 2));
            event(100, 19.)
                .sync(
                    &mut j,
                    &path.0,
                    2,
                    || true,
                    |id, tag, _| {
                        assert_eq!(old, id);
                        assert_eq!(tag, Some("\"one\""));
                        Ok((code, Value::Null))
                    },
                )
                .unwrap();
            assert!(!event(100, 18.).due(&j, 4));
            event(105, 18.)
                .sync(&mut j, &path.0, 4, || true, |_, _, _| panic!())
                .unwrap();
            let mut j = Journal::load(&path.0).unwrap();
            assert!(!event(105, 0.).due(&j, 104));
            event(300, 99.)
                .sync(
                    &mut j,
                    &path.0,
                    106,
                    || true,
                    |id, tag, _| {
                        assert_ne!(id, old);
                        assert!(tag.is_none());
                        Ok((200, json!({"etag":"\"two\""})))
                    },
                )
                .unwrap();
            assert!(!event(300, 99.).due(&j, 107));
        }
    }
    #[test]
    fn restart_after_network_error_reuses_pending_id_and_suppresses_duplicate() {
        let path = Temp::new();
        let mut j = Journal::default();
        let mut first = String::new();
        let e = event(100, 24.);
        assert_eq!(
            e.sync(
                &mut j,
                &path.0,
                1,
                || true,
                |id, _, _| {
                    first = id.into();
                    Err(Error::Retry)
                }
            ),
            Err(Error::Retry)
        );
        let mut j = Journal::load(&path.0).unwrap();
        assert!(!e.due(&j, 100));
        assert_eq!(
            e.sync(&mut j, &path.0, 2, || false, |_, _, _| panic!()),
            Err(Error::Cancelled)
        );
        event(100, 12.)
            .sync(
                &mut j,
                &path.0,
                3,
                || true,
                |id, _, _| {
                    assert_eq!(id, first);
                    Ok((409, Value::Null))
                },
            )
            .unwrap();
        assert!(!event(100, 3.).due(&j, 4));
    }
}
