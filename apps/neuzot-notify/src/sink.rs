use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;

use crate::store::NotificationRecord;

/// Strategy trait for presenting notifications on screen.
///
/// Phase 1: `RiceShellToastSink` sends single-line `toast ...` commands over
/// `$XDG_RUNTIME_DIR/rice-shell.sock` for zero-latency Liquid Glass OSD rendering.
/// Phase 2/3: swap in native `neuzot-ui` notification stack cards.
pub trait NotificationSink: Send + Sync {
    fn show<'a>(
        &'a self,
        record: &'a NotificationRecord,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

pub struct RiceShellToastSink {
    socket_path: PathBuf,
}

impl RiceShellToastSink {
    pub fn new() -> Self {
        let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Self {
            socket_path: runtime_dir.join("rice-shell.sock"),
        }
    }
}

pub fn format_toast_line(rec: &NotificationRecord) -> String {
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
        (true, true, true) => format!("{prefix}Notification"),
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

impl NotificationSink for RiceShellToastSink {
    fn show<'a>(
        &'a self,
        record: &'a NotificationRecord,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let line = format!("toast {}\n", format_toast_line(record));
            if let Ok(mut stream) = UnixStream::connect(&self.socket_path).await {
                let _ = stream.write_all(line.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_sanitizes_toast_text() {
        let rec = NotificationRecord::new(
            1,
            "Firefox".into(),
            "Download\nComplete".into(),
            "neuzot.iso\tready".into(),
            1,
        );
        assert_eq!(format_toast_line(&rec), "Download Complete — neuzot.iso ready");

        let crit = NotificationRecord::new(2, "System".into(), "Low Battery".into(), "".into(), 2);
        assert_eq!(format_toast_line(&crit), "[!] Low Battery");
    }
}
