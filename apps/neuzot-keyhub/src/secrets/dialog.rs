//! One process and one anonymous socket per user-initiated form.
//! Background Secret Service calls never open a focused window.
use super::*;
use serde::{Deserialize, Serialize};
use std::{env, os::fd::OwnedFd, process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroize;

const LIMIT: usize = 65536;

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub(super) enum Form<'a> {
    Password {
        title: &'a str,
    },
    Create {
        title: &'a str,
    },
    Change {
        title: &'a str,
    },
    Api {
        title: &'a str,
    },
    Add {
        title: &'a str,
        kind: &'a str,
        existing: Vec<[&'a str; 3]>,
    },
    Edit {
        title: &'a str,
        kind: &'a str,
        name: &'a str,
        account: &'a str,
        site: &'a str,
    },
    Confirm {
        title: &'a str,
    },
    Reveal {
        title: &'a str,
        kind: &'a str,
        name: &'a str,
        account: &'a str,
        site: &'a str,
        value: &'a str,
    },
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Reply {
    pub name: Option<String>,
    pub account: Option<String>,
    pub site: Option<String>,
    pub keep_days: Option<u16>,
    value: Option<String>,
    current: Option<String>,
    confirmed: Option<bool>,
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.value.zeroize();
        self.current.zeroize();
    }
}

impl Reply {
    pub(super) fn secret(&mut self) -> io::Result<Bytes> {
        Self::take_secret(&mut self.value)
    }

    pub(super) fn current_secret(&mut self) -> io::Result<Bytes> {
        Self::take_secret(&mut self.current)
    }

    fn take_secret(field: &mut Option<String>) -> io::Result<Bytes> {
        let value = Zeroizing::new(field.take().ok_or_else(crypto::invalid)?.into_bytes());
        if value.is_empty()
            || value.len() > 4096
            || value.iter().any(|v| matches!(v, 0 | b'\r' | b'\n'))
        {
            return Err(crypto::invalid());
        }
        Ok(value)
    }
}

impl Form<'_> {
    fn decode(&self, bytes: &[u8]) -> io::Result<Reply> {
        let raw = bytes.strip_suffix(b"\n").ok_or_else(crypto::invalid)?;
        if bytes.len() > LIMIT || raw.contains(&b'\n') {
            return Err(crypto::invalid());
        }
        let reply: Reply = serde_json::from_slice(raw).map_err(|_| crypto::invalid())?;
        let has_value = !matches!(self, Self::Confirm { .. } | Self::Reveal { .. });
        let adding = matches!(self, Self::Add { .. });
        if reply.value.is_some() != has_value
            || reply.current.is_some() != matches!(self, Self::Change { .. })
            || reply.name.is_some() != adding
            || reply.account.is_some() != adding
            || reply.site.is_some() != adding
            || reply.keep_days.is_some()
                != matches!(
                    self,
                    Self::Edit {
                        kind: "password",
                        ..
                    }
                )
            || reply.keep_days.is_some_and(|days| days > 365)
            || reply.confirmed != matches!(self, Self::Confirm { .. }).then_some(true)
        {
            return Err(crypto::invalid());
        }
        Ok(reply)
    }

    async fn exchange(&self) -> io::Result<Reply> {
        let helper = env::current_exe()?.with_file_name("neuzot-keyhub-prompt");
        let meta = helper.symlink_metadata()?;
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file()
            || meta.mode() & 0o022 != 0
            || !(meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw())
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let (socket, child_socket) = std::os::unix::net::UnixStream::pair()?;
        socket.set_nonblocking(true)?;
        let mut stream = tokio::net::UnixStream::from_std(socket)?;
        let mut payload = Zeroizing::new(Vec::with_capacity(LIMIT));
        serde_json::to_writer(&mut *payload, self).map_err(|_| crypto::invalid())?;
        payload.push(b'\n');
        if payload.len() > LIMIT {
            return Err(crypto::invalid());
        }
        let mut cmd = tokio::process::Command::new(helper);
        cmd.env_clear();
        for name in [
            "HOME",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
            "XDG_DATA_DIRS",
            "WAYLAND_DISPLAY",
            "DBUS_SESSION_BUS_ADDRESS",
            "XCURSOR_THEME",
            "XCURSOR_SIZE",
            "XDG_CURRENT_DESKTOP",
        ] {
            if let Some(value) = env::var_os(name) {
                cmd.env(name, value);
            }
        }
        let mut child = cmd
            .stdin(Stdio::from(OwnedFd::from(child_socket)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        // Command retains its fd until dropped; otherwise EOF would never arrive.
        drop(cmd);
        stream.write_all(&payload).await?;
        drop(payload);
        let mut bytes = Zeroizing::new(Vec::with_capacity(LIMIT + 1));
        stream
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > LIMIT {
            return Err(crypto::invalid());
        }
        match child.wait().await?.code() {
            Some(0) => self.decode(&bytes),
            Some(2) => Err(cancelled()),
            _ => Err(io::Error::other("KeyHub input window failed")),
        }
    }

    pub(super) fn open(self, source: Option<&zbus::blocking::Proxy<'_>>) -> io::Result<Reply> {
        self.open_checked(source, None, None)
    }

    pub(super) fn open_checked(
        self,
        source: Option<&zbus::blocking::Proxy<'_>>,
        revision: Option<u64>,
        expires: Option<u64>,
    ) -> io::Result<Reply> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            let mut lease = session::Lease::acquire().await.map_err(|_| cancelled())?;
            let mut locked = None;
            let mut owners = None;
            if let Some(source) = source {
                let peer = source.inner();
                let proxy = zbus::Proxy::new(
                    peer.connection(),
                    peer.destination().clone(),
                    neuzot_shell_common::keyhub::credentials::OBJECT,
                    "org.neuzot.KeyHub1",
                )
                .await
                .map_err(|_| cancelled())?;
                locked = Some(
                    proxy
                        .receive_signal("Locked")
                        .await
                        .map_err(|_| cancelled())?,
                );
                owners = Some(
                    proxy
                        .receive_owner_changed()
                        .await
                        .map_err(|_| cancelled())?,
                );
                // Subscribe first. A lock between reauthentication and display
                // must also invalidate this request if the vault reopened.
                if let Some(revision) = revision {
                    let current: u64 = proxy.call("Revision",&()).await.map_err(|_| cancelled())?;
                    if current != revision {return Err(cancelled())}
                }
            }
            let lifetime = expires.map_or(120, |at| at.saturating_sub(vault::now()).min(120));
            if lifetime == 0 {return Err(cancelled())}
            let revoked = async {
                if let (Some(mut signal), Some(mut owner)) = (locked, owners) {
                    tokio::select! { _ = signal.next() => (), _ = owner.next() => () }
                } else {
                    std::future::pending::<()>().await
                }
            };
            let sensitive = matches!(
                self,
                Self::Password { .. } | Self::Change { .. } | Self::Confirm { .. } | Self::Reveal { .. }
            );
            tokio::select! {
                biased;
                _ = lease.expired() => Err(cancelled()),
                _ = revoked => Err(cancelled()),
                _ = tokio::time::sleep(Duration::from_secs(lifetime)), if sensitive => Err(cancelled()),
                result = self.exchange() => result,
            }
        })
    }
}

fn cancelled() -> io::Error {
    io::ErrorKind::Interrupted.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn success_requires_a_complete_response_for_the_requested_form() {
        let change = Form::Change { title: "Change" };
        let pair = b"{\"current\":\"old fixture\",\"value\":\"new\"}\n";
        assert!(Form::Create { title: "Create" }.decode(pair).is_err());
        assert!(change.decode(b"{\"value\":\"new\"}\n").is_err());
        let mut reply = change.decode(pair).unwrap();
        assert_eq!(&**reply.current_secret().unwrap(), b"old fixture");
        assert_eq!(&**reply.secret().unwrap(), b"new");
        let confirm = Form::Confirm { title: "Delete" };
        for bytes in [
            b"".as_slice(),
            b"{}\n",
            b"{\"confirmed\":false}\n",
            b"{\"confirmed\":true}",
            b"{\"confirmed\":true}\n{}\n",
        ] {
            assert!(confirm.decode(bytes).is_err());
        }
        assert!(confirm.decode(b"{\"confirmed\":true}\n").is_ok());
        let edit = Form::Edit {
            title: "Edit",
            kind: "password",
            name: "name",
            account: "",
            site: "",
        };
        assert!(edit.decode(b"{\"value\":\"test\"}\n").is_err());
        assert!(
            edit.decode(b"{\"value\":\"test\",\"keep_days\":366}\n")
                .is_err()
        );
        assert!(
            edit.decode(b"{\"value\":\"test\",\"keep_days\":7}\n")
                .is_ok()
        );
    }
}
