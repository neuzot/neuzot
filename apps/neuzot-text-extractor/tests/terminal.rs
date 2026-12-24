use neuzot_text_extractor::*;
use serde_json::json;
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    process::Command,
    time::sleep,
};
#[tokio::test]
async fn terminal_revision_and_empty_selection() {
    let dir = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .unwrap();
    let comp = dir.path().join("comp");
    let drawer = dir.path().join("drawer");
    let server = dir.path().join("text");
    let listener = UnixListener::bind(&comp).unwrap();
    let shell = UnixListener::bind(&drawer).unwrap();
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_neuzot-extractord"))
        .env_clear()
        .env("NEUZOT_COMP_SOCK", comp)
        .env("RICE_SHELL_SOCK", drawer)
        .arg(&server)
        .arg("--desktop")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !server.exists() {
            sleep(Duration::from_millis(5)).await
        }
    })
    .await
    .unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut cmd = String::new();
            BufReader::new(&mut s).read_line(&mut cmd).await.unwrap();
            assert_eq!(cmd, "text-target selection\n");
            s.write_all(b"null\n").await.unwrap();
        }
    });
    let task = tokio::spawn(async move {
        for (expected, serial) in [
            ("status", 0),
            ("status", 1),
            ("read", 1),
            ("status", 1),
            ("status", 2),
            ("read", 2),
            ("status", 3),
        ] {
            let (mut s, _) = shell.accept().await.unwrap();
            let mut cmd = String::new();
            BufReader::new(&mut s).read_line(&mut cmd).await.unwrap();
            assert_eq!(cmd, format!("text-pty {expected}\n"));
            let response = if serial == 0 {
                json!(false)
            } else {
                json!({"serial":serial,"window":9,"epoch":2,"text":(expected=="read").then_some("선택\n원문")})
            };
            s.write_all(format!("{response}\n").as_bytes())
                .await
                .unwrap()
        }
    });
    assert_eq!(
        request(&server, Unit::Selection).await.err(),
        Some(Failure::NoTarget)
    );
    let result = request(&server, Unit::Selection).await.unwrap();
    assert_eq!(result.content.source, Source::Pty);
    assert_eq!(result.content.text, "선택\n원문");
    assert_eq!(
        request(&server, Unit::Selection).await.err(),
        Some(Failure::Stale)
    );
    task.await.unwrap();
    daemon.kill().await.unwrap();
}
