use neuzot_text_extractor::{receive, send};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    process::Command,
    time::timeout,
};

#[tokio::test]
async fn native_framing_and_stale_reply() {
    let dir = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir
        .path()
        .join(format!("neuzot-browser-{}.sock", std::process::id()));
    let mut host = Command::new(env!("CARGO_BIN_EXE_neuzot-native-host"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    timeout(Duration::from_secs(4), async {
        while !socket.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await
        }
        let mut local = UnixStream::connect(socket).await.unwrap();
        send(&mut local, &json!({"unit":"word"})).await.unwrap();
        let stdout = host.stdout.as_mut().unwrap();
        let mut header = [0; 4];
        stdout.read_exact(&mut header).await.unwrap();
        let mut data = vec![0; u32::from_ne_bytes(header) as usize];
        stdout.read_exact(&mut data).await.unwrap();
        let q: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(q["unit"], "word");
        let stdin = host.stdin.as_mut().unwrap();
        for (id, result) in [
            (json!(99), json!({"Err":"stale"})),
            (q["id"].clone(), json!({"Err":"forbidden"})),
        ] {
            let b = serde_json::to_vec(&json!({"id":id,"result":result})).unwrap();
            stdin
                .write_all(&(b.len() as u32).to_ne_bytes())
                .await
                .unwrap();
            stdin.write_all(&b).await.unwrap();
        }
        assert_eq!(
            receive::<Value>(&mut local, 1024).await.unwrap(),
            json!({"Err":"forbidden"})
        );
        drop(host.stdin.take());
        assert!(host.wait().await.unwrap().success())
    })
    .await
    .unwrap()
}
