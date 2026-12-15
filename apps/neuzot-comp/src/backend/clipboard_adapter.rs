//! Own just the adapter started for this compositor's Wayland socket.
use crate::handlers::CLIPBOARD_RESTORE_HINT;
use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tracing::{info, warn};

pub(super) struct ClipboardAdapter {
    child: Option<Child>,
    next_poll: Instant,
}

impl ClipboardAdapter {
    pub(super) fn start(socket_name: &str) -> Self {
        let mut adapter = Self {
            child: None,
            next_poll: Instant::now(),
        };
        if std::env::var("NEUZOT_DISABLE_CLIPBOARD_ADAPTER").as_deref() == Ok("1") {
            return adapter;
        }
        match Command::new("neuzot-store")
            .arg("clipboard-session")
            .env("WAYLAND_DISPLAY", socket_name)
            .env("NEUZOT_CLIPBOARD_RESTORE_HINT", CLIPBOARD_RESTORE_HINT)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
        {
            Ok(child) => {
                info!(pid = child.id(), "Started clipboard session adapter");
                adapter.child = Some(child);
            }
            Err(err) => warn!(%err,"Failed to start clipboard session adapter"),
        }
        adapter
    }

    pub(super) fn reap(&mut self) {
        let Some(child) = &mut self.child else { return };
        if Instant::now() < self.next_poll {
            return;
        }
        self.next_poll = Instant::now() + Duration::from_secs(1);
        match child.try_wait() {
            Ok(Some(status)) => {
                warn!(%status,"Clipboard session adapter exited");
                self.child = None;
            }
            Ok(None) => {}
            Err(err) => warn!(%err,"Failed to poll clipboard adapter"),
        }
    }
}

impl Drop for ClipboardAdapter {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // The Wayland display drops first. Allow the watcher to unregister
            // normally, even when it was waiting on a clipboard event.
            for _ in 0..25 {
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => return,
                    Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            if child.kill().is_ok() {
                let _ = child.wait();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaps_exited_adapter() {
        let mut adapter = ClipboardAdapter {
            child: Some(Command::new("true").spawn().unwrap()),
            next_poll: Instant::now(),
        };
        for _ in 0..100 {
            adapter.next_poll = Instant::now();
            adapter.reap();
            if adapter.child.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("adapter did not exit");
    }
}
