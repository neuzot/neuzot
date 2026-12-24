//! Bridge browser Native Messaging (native endian) to local IPC (big endian).
use std::{
    io::{self, Read, Write},
    os::unix::{fs::MetadataExt, net::UnixListener},
    path::PathBuf,
    time::Duration,
};
fn main() -> io::Result<()> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?);
    let md = dir.metadata()?;
    // SAFETY: these libc calls take no arguments.
    let (uid, pid) = unsafe { (libc::geteuid(), libc::getppid()) };
    if md.uid() != uid || md.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let path = dir.join(format!("neuzot-browser-{pid}.sock"));
    let listener = UnixListener::bind(&path)?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let mut header = [0; 4];
            if input.read_exact(&mut header).is_err() {
                break;
            }
            let n = u32::from_ne_bytes(header) as usize;
            if n > 524288 {
                break;
            }
            let mut bytes = vec![0; n];
            if input.read_exact(&mut bytes).is_err() || tx.send(bytes).is_err() {
                break;
            }
        }
        let _ = std::fs::remove_file(path);
        std::process::exit(0);
    });
    let mut out = io::stdout().lock();
    for (id, stream) in listener.incoming().enumerate() {
        let mut stream = stream?;
        let deadline = Duration::from_secs(2);
        stream.set_read_timeout(Some(deadline))?;
        stream.set_write_timeout(Some(deadline))?;
        let mut header = [0; 4];
        if stream.read_exact(&mut header).is_err() {
            continue;
        }
        let len = u32::from_be_bytes(header) as usize;
        if len > 16384 {
            continue;
        }
        let mut bytes = vec![0; len];
        if stream.read_exact(&mut bytes).is_err() {
            continue;
        }
        let Ok(mut msg) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if !msg.is_object() {
            continue;
        }
        msg["id"] = id.into();
        let bytes = serde_json::to_vec(&msg)?;
        out.write_all(&(bytes.len() as u32).to_ne_bytes())?;
        out.write_all(&bytes)?;
        out.flush()?;
        let start = std::time::Instant::now();
        while let Ok(bytes) = rx.recv_timeout(deadline.saturating_sub(start.elapsed())) {
            let Ok(reply) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };
            if reply["id"] != id {
                continue;
            }
            let data = serde_json::to_vec(&reply["result"])?;
            let _ = stream
                .write_all(&(data.len() as u32).to_be_bytes())
                .and_then(|_| stream.write_all(&data));
            break;
        }
    }
    Ok(())
}
