use crate::{gui, inputs, output};
use anyhow::{Result, ensure};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    process::Command,
};

const NS: [&str; 4] = ["net", "pid", "mnt", "ipc"];
fn namespaces() -> std::io::Result<Vec<PathBuf>> {
    NS.iter()
        .map(|n| fs::read_link(format!("/proc/self/ns/{n}")))
        .collect()
}

pub fn probe(host: &[PathBuf]) -> Result<()> {
    ensure!(host.len() == NS.len(), "missing host namespace IDs");
    for ((local, original), name) in namespaces()?.iter().zip(host).zip(NS) {
        ensure!(local != original, "shared host namespace: {name}");
    }
    for key in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "DBUS_SESSION_BUS_ADDRESS",
        "XAUTHORITY",
        "NEUZOT_TEST_CHILD",
        "SSH_AUTH_SOCK",
    ] {
        ensure!(env::var_os(key).is_none(), "inherited {key}");
    }
    for path in [
        "/dev/input",
        "/dev/dri",
        "/run/user",
        "/run/dbus",
        "/tmp/.X11-unix",
    ] {
        ensure!(
            !Path::new(path).try_exists()?,
            "unexpected device or socket path: {path}"
        );
    }
    let tmp = tempfile::tempdir()?;
    let addr = tmp.path().join("probe.sock");
    let listener = UnixListener::bind(&addr)?;
    UnixStream::connect(&addr)?.write_all(b"ok")?;
    let mut bytes = [0; 2];
    listener.accept()?.0.read_exact(&mut bytes)?;
    ensure!(&bytes == b"ok", "IPC mismatch");
    println!(
        "{}",
        output(Command::new("timeout").args([
            "6",
            "dbus-run-session",
            "--",
            "gdbus",
            "call",
            "--session",
            "--dest",
            "org.freedesktop.DBus",
            "--object-path",
            "/org/freedesktop/DBus",
            "--method",
            "org.freedesktop.DBus.ListNames"
        ]))?
    );
    for tool in ["cargo", "rustc"] {
        println!("{}", output(Command::new(tool).arg("--version"))?);
    }
    println!("PASS namespace separation, Unix IPC and private D-Bus");
    Ok(())
}

pub fn command(stage: &str, target: &Path, out: &Path, jobs: usize) -> Result<Command> {
    let home = PathBuf::from(env::var("HOME")?);
    let cargo = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cargo"));
    let mut cmd = Command::new("bwrap");
    cmd.args([
        "--unshare-all",
        "--new-session",
        "--die-with-parent",
        "--clearenv",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--symlink",
        "usr/bin",
        "/bin",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--dir",
        "/run",
        "--dir",
        "/var",
        "--dir",
        "/home/agent",
        "--dir",
        "/workspace",
        "--chdir",
        "/workspace",
        "--ro-bind",
    ])
    .arg(output(Command::new("rustc").args(["--print", "sysroot"]))?)
    .arg("/rust")
    .arg("--ro-bind")
    .arg(cargo.join("registry"))
    .arg("/home/agent/.cargo/registry")
    .arg("--ro-bind")
    .arg(env::current_exe()?)
    .arg("/opt/lab")
    .arg("--bind")
    .arg(target)
    .arg("/target")
    .arg("--bind")
    .arg(out)
    .arg("/out");
    for name in "fonts ld.so.cache passwd group nsswitch.conf hosts machine-id dbus-1 glvnd vulkan"
        .split_whitespace()
    {
        let path = format!("/etc/{name}");
        cmd.args(["--ro-bind-try", &path, &path]);
    }
    for name in inputs()? {
        cmd.arg("--ro-bind")
            .arg(env::current_dir()?.join(name))
            .arg(format!("/workspace/{name}"));
    }
    cmd.args(["--tmpfs", "/workspace/os/out"]);
    if gui::graphical(stage) {
        // Xwayland may drop the parent's EGL environment. Limit discovery at mount level.
        for driver in [
            "/usr/share/glvnd/egl_vendor.d/50_mesa.json",
            "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
        ] {
            cmd.arg("--tmpfs")
                .arg(Path::new(driver).parent().unwrap())
                .args(["--ro-bind", driver, driver]);
        }
        cmd.arg("--ro-bind-try")
            .arg(home.join(".cache/neuzot-test/xvfb"))
            .arg("/home/agent/.cache/neuzot-test/xvfb");
    }
    if matches!(stage, "gui" | "gui-extractor") {
        // The text extractor ships separately. Mount only the executables.
        for name in ["neuzot-extractord", "neuzot-extract"] {
            cmd.arg("--ro-bind-try")
                .arg(home.join(".local/bin").join(name))
                .arg(format!("/opt/bin/{name}"));
        }
    }
    if matches!(stage, "gui" | "gui-dashboard" | "gui-search" | "gui-memo" | "gui-files" | "gui-ai")
        && let Some(path) = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .map(|p| p.join("agent-desktop"))
            .find(|p| p.is_file())
    {
        cmd.arg("--ro-bind")
            .arg(path.canonicalize()?)
            .arg("/opt/bin/agent-desktop");
    }
    if matches!(stage, "gui" | "gui-ocr" | "gui-extractor") {
        for name in [
            "ppocrv5_mobile_det.rten",
            "ppocrv5_rec_korean.rten",
            "ppocrv5_dict_korean.txt",
        ] {
            let rel = format!(".local/share/rice-shell/rusto-models/{name}");
            cmd.arg("--ro-bind-try")
                .arg(home.join(&rel))
                .arg(format!("/home/agent/{rel}"));
        }
    }
    let jobs = jobs.to_string();
    for (key, value) in [
        ("HOME", "/home/agent"),
        ("PATH", "/rust/bin:/opt/bin:/usr/bin"),
        ("LANG", "C.UTF-8"),
        ("CARGO_TARGET_DIR", "/target"),
        ("CARGO_NET_OFFLINE", "true"),
        ("CARGO_BUILD_JOBS", &jobs),
        ("RUST_TEST_THREADS", &jobs),
        ("XDG_CACHE_HOME", "/out"),
        ("RUST_BACKTRACE", "1"),
        ("NEUZOT_DEFER_GUI", "1"),
        ("NEUZOT_LAB", "1"),
        ("PYTHONDONTWRITEBYTECODE", "1"),
    ] {
        cmd.args(["--setenv", key, value]);
    }
    match stage {
        "doctor"=>cmd.args(["/opt/lab","probe"]).args(namespaces()?),
        "services"=>cmd.args(["bash","-ec","cargo build --locked -p neuzot-store -p neuzot-notify -p neuzot-portal -p neuzot-tray && tools/services-smoke.sh /target/debug"]),
        "os"=>cmd.args(["bash","os/scripts/verify-os.sh"]),
        "quick"=>cmd.args(["tools/verify-gui.sh","--quick"]),
        "drawer-stress"=>cmd.args(["tools/verify-gui.sh","--drawer-stress"]),
        "gui"=>cmd.arg("tools/verify-gui.sh"),
        name => match gui::find(name) {
            Some(suite) => cmd.args(["tools/verify-gui.sh", name]).args(suite.bins),
            None => cmd.args(["tools/verify.sh", name]),
        },
    };
    Ok(cmd)
}
