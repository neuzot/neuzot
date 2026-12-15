//! This module operates only on a private vault. Its collection is never
//! registered on the standard Secret Service object tree.
use super::*;
pub(super) use credentials::Entry;
use private::{PersonalData, PersonalItem};

fn valid_text(text: &str, limit: usize) -> bool {
    text.chars().count() <= limit
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

pub(in crate::secrets) fn valid(entry: &Entry) -> bool {
    !entry.name.trim().is_empty()
        && valid_text(&entry.name, 128)
        && valid_text(&entry.account, 256)
        && valid_text(&entry.site, 512)
        && matches!(entry.kind.as_str(), "password" | "token")
}

#[cfg(test)]
fn change(
    db: &mut PersonalData,
    key: &crypto::Key,
    entry: Entry,
    value: Option<Bytes>,
) -> io::Result<()> {
    change_at(db, key, entry, value, 0, vault::now())
}

fn change_at(
    db: &mut PersonalData,
    key: &crypto::Key,
    mut entry: Entry,
    value: Option<Bytes>,
    days: u16,
    now: u64,
) -> io::Result<()> {
    if !valid(&entry) || days > 365 || days > 0 && (entry.id == 0 || entry.kind != "password") {
        return Err(crypto::invalid());
    }
    if entry.id == 0 {
        if entry.revision != 0
            || value.is_none()
            || db.items.values().any(|i| {
                let e = &i.entry;
                e.kind == entry.kind
                    && e.name == entry.name
                    && e.account == entry.account
                    && e.site == entry.site
            })
        {
            return Err(crypto::invalid());
        }
        db.last_id = db.last_id.checked_add(1).ok_or_else(crypto::invalid)?;
        entry.id = db.last_id;
    } else if db.items.get(&entry.id).map(|i| &i.entry) != Some(&entry) {
        return Err(crypto::invalid());
    }
    if let Some(value) = value {
        entry.revision = entry.revision.checked_add(1).ok_or_else(crypto::invalid)?;
        let sealed = crypto::seal(key, &entry.id.to_be_bytes(), &value)?;
        let mut previous = std::collections::BTreeMap::new();
        if days > 0 {
            let old = db.items.remove(&entry.id).ok_or_else(crypto::invalid)?;
            previous = old.previous;
            previous.retain(|_, p| p.expires > now);
            let expires = now
                .checked_add(u64::from(days) * 86400)
                .ok_or_else(crypto::invalid)?;
            previous.insert(
                old.entry.revision,
                private::Previous {
                    replaced: now,
                    expires,
                    sealed: old.sealed,
                },
            );
        }
        db.items.insert(
            entry.id,
            PersonalItem {
                entry,
                sealed,
                previous,
            },
        );
    } else {
        db.items.remove(&entry.id).ok_or_else(crypto::invalid)?;
    }
    Ok(())
}

pub(super) async fn apply(
    shared: &Shared<PersonalData>,
    revision: u64,
    entry: Entry,
    value: Option<Bytes>,
    days: u16,
) -> Result<()> {
    let mut state = shared.lock().await;
    state.unlocked()?;
    if state.generation != revision {
        return Err(Error::AccessDenied);
    }
    state.vault.edit(true, |db, key| {
        change_at(db, key, entry, value, days, vault::now())
    })?;
    Ok(())
}

fn from_input(kind: &str) -> io::Result<(Entry, Bytes)> {
    let mut input = Zeroizing::new(Vec::with_capacity(8193));
    io::stdin().take(8193).read_to_end(&mut input)?;
    if input.len() > 8192 {
        return Err(crypto::invalid());
    }
    if input.last() == Some(&b'\n') {
        input.pop();
    }
    let mut lines = std::str::from_utf8(&input)
        .map_err(|_| crypto::invalid())?
        .splitn(4, '\n');
    let mut field = || lines.next().ok_or_else(crypto::invalid);
    let entry = Entry {
        id: 0,
        revision: 0,
        kind: kind.into(),
        name: field()?.trim().into(),
        account: field()?.into(),
        site: field()?.into(),
    };
    Ok((entry, Zeroizing::new(field()?.as_bytes().to_vec())))
}

pub(super) fn command(
    proxy: &zbus::blocking::Proxy<'_>,
    revision: u64,
    op: &str,
    args: &[String],
) -> io::Result<()> {
    let lang = UiLanguage::current();
    let items: Vec<credentials::PersonalSummary> = proxy
        .call("ListPersonal", &())
        .map_err(|_| crypto::invalid())?;
    let [arg, flags @ ..] = args else {
        return Err(crypto::invalid());
    };
    let store = |entry: &Entry, value: &[u8], keep_days: u16| {
        let metadata = serde_json::to_string(&(revision, entry, keep_days))?;
        credentials::send_value(proxy, "StorePersonal", &metadata, value)
    };
    if op == "add" && matches!(arg.as_str(), "password" | "token") {
        let (entry, value) = if flags == ["--stdin"] && !io::stdin().is_terminal() {
            from_input(arg)?
        } else if flags.is_empty() {
            let title = if arg == "password" {
                lang.pick("비밀번호 추가", "Add password")
            } else {
                lang.pick("토큰 추가", "Add token")
            };
            let existing = items
                .iter()
                .map(|i| &i.entry)
                .filter(|e| e.kind == *arg)
                .map(|e| [e.name.as_str(), e.account.as_str(), e.site.as_str()])
                .collect();
            let mut answer = dialog::Form::Add {
                title,
                kind: arg,
                existing,
            }
            .open(Some(proxy))?;
            let entry = Entry {
                id: 0,
                revision: 0,
                kind: arg.into(),
                name: answer
                    .name
                    .take()
                    .ok_or_else(crypto::invalid)?
                    .trim()
                    .into(),
                account: answer.account.take().ok_or_else(crypto::invalid)?,
                site: answer.site.take().ok_or_else(crypto::invalid)?,
            };
            (entry, answer.secret()?)
        } else {
            return Err(crypto::invalid());
        };
        return store(&entry, &value, 0);
    }
    let credentials::PersonalSummary {
        entry,
        previous: versions,
    } = items
        .into_iter()
        .find(|i| format!("{}:{}", i.entry.id, i.entry.revision) == *arg)
        .ok_or_else(crypto::invalid)?;
    let password = entry.kind == "password";
    let kind = if password {
        lang.pick("비밀번호", "Password")
    } else {
        lang.pick("토큰", "Token")
    };
    match op {
        "edit" if flags.is_empty() => {
            let title = if password {
                lang.pick("새 비밀번호 저장", "Save new password")
            } else {
                lang.pick("토큰 변경", "Change token")
            };
            let mut answer = dialog::Form::Edit {
                title,
                kind: &entry.kind,
                name: &entry.name,
                account: &entry.account,
                site: &entry.site,
            }
            .open(Some(proxy))?;
            let days = answer.keep_days.unwrap_or_default();
            store(&entry, &answer.secret()?, days)
        }
        "edit" if !io::stdin().is_terminal() && flags.first().is_some_and(|f| f == "--stdin") => {
            let days = match (&flags[1..], password) {
                ([flag, days], true) if flag == "--keep-days" => {
                    days.parse::<u16>().map_err(|_| crypto::invalid())?
                }
                ([], false) => 0,
                _ => return Err(crypto::invalid()),
            };
            let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_KEY + 2));
            io::stdin()
                .take((MAX_KEY + 2) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            store(&entry, &bytes, days)
        }
        "remove" if flags.is_empty() => {
            confirm_removal(proxy, &format!("{kind} · {}", entry.name))?;
            proxy
                .call("RemovePersonal", &(revision, entry))
                .map_err(|_| crypto::invalid())
        }
        "view" if flags.len() <= 1 => {
            let previous = flags
                .first()
                .map(|id| id.parse::<u64>().map_err(|_| crypto::invalid()))
                .transpose()?;
            let expires = previous
                .map(|version| {
                    versions
                        .iter()
                        .find(|p| p.revision == version && p.expires > vault::now())
                        .map(|p| p.expires)
                        .ok_or_else(crypto::invalid)
                })
                .transpose()?;
            let title = if previous.is_some() {
                lang.pick("이전 비밀번호", "Previous password")
            } else {
                kind
            };
            let question = match lang {
                UiLanguage::Ko => format!("{} · {title} 확인을 위한 금고 암호", entry.name),
                UiLanguage::En => format!("Vault passphrase to view {title} · {}", entry.name),
            };
            let pass = dialog::Form::Password { title: &question }
                .open(Some(proxy))?
                .secret()?;
            let (mut client, remote) = std::os::unix::net::UnixStream::pair()?;
            use std::io::Write;
            client.set_read_timeout(Some(TIMEOUT))?;
            client.set_write_timeout(Some(TIMEOUT))?;
            client.write_all(&pass)?;
            client.shutdown(std::net::Shutdown::Write)?;
            drop(pass);
            let fd = zbus::zvariant::OwnedFd::from(OwnedFd::from(remote));
            let metadata = serde_json::to_string(&(revision, &entry, previous))?;
            proxy
                .call::<_, _, ()>("RevealPersonal", &(metadata, fd))
                .map_err(|_| crypto::invalid())?;
            let mut value = Zeroizing::new(Vec::with_capacity(MAX_KEY + 1));
            client.take(MAX_KEY as u64 + 1).read_to_end(&mut value)?;
            if value.is_empty() || value.len() > MAX_KEY {
                return Err(crypto::invalid());
            }
            dialog::Form::Reveal {
                title,
                kind: &entry.kind,
                name: &entry.name,
                account: &entry.account,
                site: &entry.site,
                value: std::str::from_utf8(&value).map_err(|_| crypto::invalid())?,
            }
            .open_checked(Some(proxy), Some(revision), expires)?;
            Ok(())
        }
        _ => Err(crypto::invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_passphrase_reseals_all_records_and_preserves_history() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("personal");
        let file = path.join("vault");
        let old = "기존 암호 fixture".as_bytes();
        let new = b"tiny";
        let mut vault = vault::PersonalVault::create(path.clone(), old, |db, key| {
            db.api_keys.insert(
                "codex".into(),
                crypto::seal(key, b"api-key:codex", b"api-fixture")?,
            );
            for kind in ["password", "token"] {
                let entry = Entry {
                    id: 0,
                    revision: 0,
                    kind: kind.into(),
                    name: kind.into(),
                    account: String::new(),
                    site: String::new(),
                };
                change(
                    db,
                    key,
                    entry,
                    Some(Zeroizing::new(kind.as_bytes().to_vec())),
                )?;
            }
            let entry = db.items[&1].entry.clone();
            change_at(
                db,
                key,
                entry,
                Some(Zeroizing::new(b"updated".to_vec())),
                7,
                100,
            )
        })
        .unwrap();
        let before = std::fs::read(&file).unwrap();
        assert!(vault.change_passphrase(b"wrong", new).is_err());
        assert!(vault.change_passphrase(old, b"bad value").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), before);
        std::fs::write(&file, b"another writer").unwrap();
        assert!(vault.change_passphrase(old, new).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"another writer");
        std::fs::write(&file, &before).unwrap();
        vault.reauthenticate(old).unwrap();
        vault.lock();
        assert!(vault.change_passphrase(old, new).is_err());
        vault.unlock(old).unwrap();
        vault.change_passphrase(old, new).unwrap();
        assert!(vault.reauthenticate(old).is_err());
        vault.reauthenticate(new).unwrap();
        assert_eq!(&**vault.personal_value(1, None, 200).unwrap(), b"updated");
        drop(vault);
        assert!(vault::PersonalVault::load(path.clone(), old).is_err());
        let vault = vault::PersonalVault::load(path, new).unwrap();
        assert_eq!(&**vault.api_key("codex").unwrap().unwrap(), b"api-fixture");
        assert_eq!(&**vault.personal_value(1, None, 200).unwrap(), b"updated");
        assert_eq!(&**vault.personal_value(2, None, 200).unwrap(), b"token");
        assert_eq!(
            &**vault.personal_value(1, Some(1), 200).unwrap(),
            b"password"
        );
        assert_eq!(vault.next_expiry(), Some(100 + 7 * 86400));
    }

    #[test]
    fn password_revisions_expire_independently_and_do_not_survive_explicit_erasure() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("personal");
        let pass = b"password-test-only";
        let mut vault = vault::PersonalVault::create(path.clone(), pass, |_, _| Ok(())).unwrap();
        let new = Entry {
            id: 0,
            revision: 0,
            kind: "password".into(),
            name: "email".into(),
            account: String::new(),
            site: String::new(),
        };
        let write = |v: &mut vault::PersonalVault, bytes: &[u8], days, now| {
            let entry = v
                .data()
                .items
                .values()
                .next()
                .map(|i| i.entry.clone())
                .unwrap_or_else(|| new.clone());
            v.edit(true, |db, key| {
                change_at(
                    db,
                    key,
                    entry,
                    Some(Zeroizing::new(bytes.to_vec())),
                    days,
                    now,
                )
            })
        };
        write(&mut vault, b"pw-first-fixture", 0, 100).unwrap();
        let unchanged = std::fs::read(path.join("vault")).unwrap();
        assert!(write(&mut vault, b"invalid", 366, 101).is_err());
        assert_eq!(std::fs::read(path.join("vault")).unwrap(), unchanged);
        write(&mut vault, b"pw-second-fixture", 1, 200).unwrap();
        write(&mut vault, b"pw-latest-fixture", 365, 300).unwrap();
        let deadline = 200 + 86400;
        assert_eq!(vault.next_expiry(), Some(deadline));
        for value in ["pw-first-fixture", "pw-second-fixture", "pw-latest-fixture"] {
            assert!(
                !std::fs::read(path.join("vault"))
                    .unwrap()
                    .windows(value.len())
                    .any(|v| v == value.as_bytes())
            );
        }
        drop(vault);
        assert!(Vault::load(path.clone(), pass).is_err());
        let mut vault = vault::PersonalVault::load(path.clone(), pass).unwrap();
        assert_eq!(
            &**vault.personal_value(1, Some(1), deadline - 1).unwrap(),
            b"pw-first-fixture"
        );
        assert!(vault.personal_value(1, Some(1), deadline).is_err());
        assert_eq!(
            &**vault.personal_value(1, None, deadline).unwrap(),
            b"pw-latest-fixture"
        );
        vault.lock();
        assert!(vault.data().items.is_empty());
        vault.unlock(pass).unwrap();
        vault.purge_expired(deadline).unwrap();
        drop(vault);
        let mut vault = vault::PersonalVault::load(path.clone(), pass).unwrap();
        assert_eq!(vault.next_expiry(), Some(300 + 365 * 86400));
        assert_eq!(
            &**vault.personal_value(1, Some(2), deadline).unwrap(),
            b"pw-second-fixture"
        );
        assert!(vault.personal_value(1, Some(1), 0).is_err());
        write(&mut vault, b"fresh-after-incident", 0, deadline).unwrap();
        assert_eq!(vault.next_expiry(), None);
        assert!(vault.personal_value(1, Some(2), deadline).is_err());
        let previous = std::fs::read(path.join("vault")).unwrap();
        std::fs::write(path.join("vault"), b"concurrent change").unwrap();
        assert!(write(&mut vault, b"must-not-commit", 7, deadline).is_err());
        assert_eq!(
            &**vault.personal_value(1, None, deadline).unwrap(),
            b"fresh-after-incident"
        );
        assert_eq!(vault.next_expiry(), None);
        std::fs::write(path.join("vault"), previous).unwrap();
    }

    #[test]
    fn personal_lifecycle_preserves_spaces_and_rejects_stale_targets() {
        let mut db = PersonalData::default();
        let key = Zeroizing::new([7; 32]);
        for kind in ["password", "token"] {
            let new = Entry {
                id: 0,
                revision: 0,
                kind: kind.into(),
                name: "메일".into(),
                account: "한글".into(),
                site: "example.org".into(),
            };
            let value = || Zeroizing::new(" a b 한글 ".as_bytes().to_vec());
            change(&mut db, &key, new.clone(), Some(value())).unwrap();
            assert!(change(&mut db, &key, new, Some(value())).is_err());
            let entry = db.items.values().next().unwrap().entry.clone();
            let id = entry.id;
            assert_eq!(
                crypto::open(&key, &id.to_be_bytes(), &db.items[&id].sealed).unwrap(),
                value()
            );
            change(
                &mut db,
                &key,
                entry.clone(),
                Some(Zeroizing::new(b"new".to_vec())),
            )
            .unwrap();
            assert_eq!(
                &**crypto::open(&key, &id.to_be_bytes(), &db.items[&id].sealed).unwrap(),
                b"new"
            );
            assert!(change(&mut db, &key, entry.clone(), None).is_err());
            assert!(change(&mut db, &key, entry, Some(value())).is_err());
            let current = db.items.values().next().unwrap().entry.clone();
            change(&mut db, &key, current.clone(), None).unwrap();
            assert!(change(&mut db, &key, current, None).is_err());
        }
        assert!(db.items.is_empty());
    }
}
