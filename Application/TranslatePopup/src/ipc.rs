//! The socket carries commands only. Selected text stays inside the popup process.
use crate::lookup::Scope;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    env, fs, io,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixDatagram},
    },
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpcCommand {
    Lookup { scope: Scope, window: Option<u64> },
    TranslatePopupClose,
    Quit,
}

impl IpcCommand {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "close" => return Some(Self::TranslatePopupClose),
            "quit" => return Some(Self::Quit),
            _ => {}
        }
        let (verb, window) = match s.split_once('@') {
            Some((verb, raw)) => {
                let id = raw.parse::<u64>().ok()?;
                if id == 0 || raw != id.to_string() {
                    return None;
                }
                (verb, Some(id))
            }
            None => (s, None),
        };
        let scope = match verb {
            "selection" => Scope::Selection,
            "cursor" => Scope::Word,
            _ => return None,
        };
        Some(Self::Lookup { scope, window })
    }

    fn targeted(self) -> bool {
        matches!(
            self,
            Self::Lookup {
                window: Some(_),
                ..
            }
        )
    }
}

// Old residents silently ignore unknown datagrams. Require an acknowledgement
// from the connected server without leaving a reply socket on the filesystem.
const ACK: &[u8] = b"window-v1";

fn acknowledged(socket: &UnixDatagram) -> io::Result<()> {
    let mut buf = [0; 32];
    if socket.recv(&mut buf).is_ok_and(|n| &buf[..n] == ACK) {
        Ok(())
    } else {
        Err(io::Error::other(
            "popup did not acknowledge a window-specific request",
        ))
    }
}

pub fn listen(socket: UnixDatagram, tx: Sender<IpcCommand>) {
    std::thread::spawn(move || {
        if socket
            .set_write_timeout(Some(Duration::from_millis(150)))
            .is_err()
        {
            return;
        }
        // Even a truncated packet must be longer than the longest valid command.
        let mut buf = [0; 32];
        while let Ok((n, peer)) = socket.recv_from(&mut buf) {
            let Some(cmd) = std::str::from_utf8(&buf[..n])
                .ok()
                .and_then(IpcCommand::parse)
            else {
                continue;
            };
            // Discard requests whose client already timed out.
            if cmd.targeted()
                && (peer.as_abstract_name().is_none() || socket.send_to_addr(ACK, &peer).is_err())
            {
                continue;
            }
            if tx.send(cmd).is_err() {
                break;
            }
        }
    });
}

pub fn start() -> Result<(), Box<dyn std::error::Error>> {
    let arg = env::args().nth(1).unwrap_or_else(|| "selection".into());
    let dir =
        std::path::PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR missing")?);
    let display = env::var("WAYLAND_DISPLAY")
        .unwrap_or_else(|_| "wayland-0".into())
        .replace('/', "_");
    let path = dir.join(format!("neuzot-popup-{display}.sock"));
    if arg == "serve" {
        let lock = fs::File::create(path.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        let _ = fs::remove_file(&path);
        let socket = UnixDatagram::bind(&path)?;
        let result = crate::run(socket);
        let _ = fs::remove_file(path);
        return result;
    }
    let cmd = IpcCommand::parse(&arg).ok_or("invalid popup command or window ID")?;
    if let IpcCommand::Lookup { scope, window } = cmd {
        if matches!(neuzot_translate_popup::settings::popup_enabled(), Ok(false)) {
            if cmd.targeted() {
                return Err("translation popup disabled".into());
            }
            return Ok(());
        }
        if window.is_none() && scope == Scope::Selection && !crate::lookup::has_selection() {
            return Ok(());
        }
    }
    let socket = if cmd.targeted() {
        let name = format!("neuzot-popup-reply-{}", std::process::id());
        let client = UnixDatagram::bind_addr(&SocketAddr::from_abstract_name(name)?)?;
        client.set_read_timeout(Some(Duration::from_secs(1)))?;
        client
    } else {
        UnixDatagram::unbound()?
    };
    socket.set_write_timeout(Some(Duration::from_millis(150)))?;
    let send = || {
        socket.connect(&path)?;
        socket.send(arg.as_bytes())
    };
    let finish = || -> Result<(), Box<dyn std::error::Error>> {
        if cmd.targeted() {
            acknowledged(&socket)?;
        }
        Ok(())
    };
    match send() {
        Ok(_) => return finish(),
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(e.into());
        }
        _ => {}
    }
    if matches!(cmd, IpcCommand::TranslatePopupClose | IpcCommand::Quit) {
        return Ok(());
    }
    Command::new(env::current_exe()?)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(10));
        if send().is_ok() {
            return finish();
        }
    }
    Err("popup socket unavailable".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_commands_are_accepted() {
        assert_eq!(
            IpcCommand::parse("selection"),
            Some(IpcCommand::Lookup {
                scope: Scope::Selection,
                window: None
            })
        );
        assert_eq!(
            IpcCommand::parse("cursor"),
            Some(IpcCommand::Lookup {
                scope: Scope::Word,
                window: None
            })
        );
        for (cmd, scope) in [
            ("selection@17", Scope::Selection),
            ("cursor@17", Scope::Word),
        ] {
            assert_eq!(
                IpcCommand::parse(cmd),
                Some(IpcCommand::Lookup {
                    scope,
                    window: Some(17)
                })
            );
        }
        for raw in [
            "selection@",
            "selection@0",
            "selection@01",
            "cursor@+1",
            "cursor@-1",
            "selection@18446744073709551616",
            "close@1",
            "cursor@1@2",
            "",
            "tab translate",
            "selection text",
            "clipboard",
            "cursor\nquit",
        ] {
            assert_eq!(IpcCommand::parse(raw), None);
        }
    }

    #[test]
    fn legacy_resident_without_acknowledgement_is_not_success() {
        let (client, server) = UnixDatagram::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        client.send(b"selection@17").unwrap();
        server.recv(&mut [0; 32]).unwrap();
        assert!(acknowledged(&client).is_err());
        server.send(ACK).unwrap();
        acknowledged(&client).unwrap();
    }
}
