use std::future::Future;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::pin::Pin;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;

use crate::store::NotificationRecord;

/// Presentation is independent of history and notification lifetime.
pub trait NotificationSink: Send + Sync {
    fn show<'a>(
        &'a self,
        record: &'a NotificationRecord,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

pub struct DrawerToastSink {
    primary: PathBuf,
    legacy: Option<PathBuf>,
}

impl DrawerToastSink {
    pub fn new() -> Self {
        let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let (primary, legacy) = neuzot_proto::drawer::socket_paths(
            &runtime_dir,
            std::env::var_os("NEUZOT_DRAWER_SOCK"),
            std::env::var_os("RICE_SHELL_SOCK"),
        );
        Self { primary, legacy }
    }

    async fn connect(&self) -> io::Result<UnixStream> {
        match UnixStream::connect(&self.primary).await {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
                && let Some(path) = &self.legacy =>
            {
                UnixStream::connect(path).await
            }
            result => result,
        }
    }
}

pub fn format_toast_line(rec: &NotificationRecord, lang: neuzot_ui::UiLanguage) -> String {
    let prefix = if rec.urgency >= 2 { "[!] " } else { "" };
    let app = sanitize_single_line(&rec.app_name);
    let summary = sanitize_single_line(&rec.summary);
    let body = sanitize_single_line(&rec.body);

    let text = match (app.is_empty(), summary.is_empty(), body.is_empty()) {
        (_, false, false) => format!("{prefix}{summary} — {body}"),
        (_, false, true) => format!("{prefix}{summary}"),
        (false, true, false) => format!("{prefix}{app}: {body}"),
        (true, true, false) => format!("{prefix}{body}"),
        (false, true, true) => format!("{prefix}{app}"),
        (true, true, true) => format!("{prefix}{}", lang.pick("알림", "Notification")),
    };
    truncate_chars(&text, 120)
}

fn sanitize_single_line(s: &str) -> String {
    s.replace(['\r', '\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

impl NotificationSink for DrawerToastSink {
    fn show<'a>(
        &'a self,
        record: &'a NotificationRecord,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let line = format!("toast {}\n", format_toast_line(record, neuzot_ui::UiLanguage::current()));
            // Notification expiry and D-Bus replies must not depend on a busy drawer.
            let _ = tokio::time::timeout(std::time::Duration::from_millis(250), async {
                let mut stream = self.connect().await?;
                stream.write_all(line.as_bytes()).await?;
                stream.shutdown().await
            })
            .await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn explicit_drawer_never_falls_back_to_desktop() -> io::Result<()> {
        use neuzot_proto::drawer::socket_paths;
        use tokio::io::AsyncBufReadExt;
        use tokio::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("notify-socket-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let (primary, legacy) = socket_paths(&dir, None, None);
        let sink = DrawerToastSink { primary, legacy };
        let old = UnixListener::bind(dir.join("rice-shell.sock"))?;
        let (primary, legacy) = socket_paths(&dir, Some(dir.join("private").into()), None);
        let isolated = DrawerToastSink { primary, legacy };
        assert!(isolated.connect().await.is_err());
        let rec = NotificationRecord::new(1, "App".into(), "Previous".into(), "".into(), 1);
        sink.show(&rec).await;
        let mut line = String::new();
        let receive = async {
            let (stream, _) = old.accept().await?;
            tokio::io::BufReader::new(stream).read_line(&mut line).await
        };
        tokio::time::timeout(std::time::Duration::from_secs(1), receive).await??;
        assert_eq!(line, "toast Previous\n");
        let current = UnixListener::bind(&sink.primary)?;
        let conn = sink.connect().await?;
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), current.accept()).await??;
        drop(conn);
        std::fs::remove_file(&sink.primary)?;
        std::fs::remove_file(dir.join("rice-shell.sock"))?;
        std::fs::remove_dir(dir)
    }

    #[test]
    fn only_empty_notification_uses_shell_language() {
        use neuzot_ui::UiLanguage::{En, Ko};
        let mut item = NotificationRecord::new(1, "".into(), "".into(), "".into(), 1);
        assert_eq!(format_toast_line(&item, Ko), "알림");
        assert_eq!(format_toast_line(&item, En), "Notification");
        item.summary = "저장됨".into();
        assert_eq!(format_toast_line(&item, En), "저장됨");
    }

    #[test]
    fn formats_and_sanitizes_toast_text() {
        let rec = NotificationRecord::new(
            1,
            "Firefox".into(),
            "Download\nComplete".into(),
            "neuzot.iso\tready".into(),
            1,
        );
        assert_eq!(
            format_toast_line(&rec, neuzot_ui::UiLanguage::Ko),
            "Download Complete — neuzot.iso ready"
        );

        let crit = NotificationRecord::new(2, "System".into(), "Low Battery".into(), "".into(), 2);
        assert_eq!(format_toast_line(&crit, neuzot_ui::UiLanguage::Ko), "[!] Low Battery");
    }
}
