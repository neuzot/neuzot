//! Run with cargo test --locked --offline -p neuzot-boundaries --test boundaries.
#![forbid(unsafe_code)]

mod catalog;
mod forms;
mod llm;
mod model_policy;
mod protocol;
mod providers;
mod settings;
mod storage;
mod translation;

// Run only this case with a fresh HOME. Never replace process-wide variables in
// the parallel test harness. The private bus has no service activation paths.
fn in_temp_home(case: &str, bus: bool) -> bool {
    use std::{env, fs, process::Command};

    if let Some(root) = env::var_os("NEUZOT_BOUNDARY_HOME") {
        assert_eq!(env::current_dir().unwrap().as_os_str(), root);
        assert_eq!(env::var_os("HOME"), Some(root.clone()));
        if bus {
            let address = env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
            assert_eq!(address.split(',').next().unwrap(), format!("unix:path={}/bus", root.display()));
        }
        return true;
    }

    let dir = tempfile::Builder::new().prefix("nz-case-").tempdir_in("/tmp").unwrap();
    let root = dir.path();
    let exe = env::current_exe().unwrap();
    let mut cmd = if bus {
        let config = format!(r#"<busconfig>
            <type>session</type><listen>unix:path={}/bus</listen>
            <policy context="default">
                <allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>
            </policy></busconfig>"#, root.display());
        fs::write(root.join("bus.conf"), config).unwrap();
        let mut cmd = Command::new("/usr/bin/dbus-run-session");
        cmd.args(["--config-file=bus.conf", "--"]).arg(exe);
        cmd
    } else {
        Command::new(exe)
    };
    // Non-bus tests discover only the CLI fixtures installed by that case.
    let path = if bus { "/usr/bin".into() } else { root.join("bin") };
    let output = cmd.env_clear().current_dir(root)
        .env("PATH", path).env("HOME", root).env("XDG_RUNTIME_DIR", root)
        .env("XDG_DATA_DIRS", root.join("system"))
        .env("NEUZOT_BOUNDARY_HOME", root)
        .args(["--exact", case]).output().unwrap();
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && log.contains("1 passed"), "{log}\n{}",
        String::from_utf8_lossy(&output.stderr));
    false
}
