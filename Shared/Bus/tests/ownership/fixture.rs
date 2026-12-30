use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};
use zbus::{blocking, connection::Builder};

pub const LIMIT: Duration = Duration::from_secs(5);

pub struct Bus {
    daemon: Child,
    address: String,
    _home: tempfile::TempDir,
}

impl Bus {
    pub fn start() -> Self {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let address = format!("unix:path={}/bus", home.path().display());
        // No inherited configuration, activation directories or desktop services.
        fs::write(
            home.path().join("bus.conf"),
            format!(
                r#"<busconfig>
                    <type>session</type><listen>{address}</listen>
                    <policy context="default">
                        <allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>
                    </policy>
                </busconfig>"#
            ),
        )
        .unwrap();
        let daemon = Command::new("/usr/bin/dbus-daemon")
            .env_clear()
            .current_dir(home.path())
            .args(["--nofork", "--config-file=bus.conf", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut bus = Self {
            daemon,
            address,
            _home: home,
        };
        let mut ready = String::new();
        BufReader::new(bus.daemon.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready.trim().split(',').next(), Some(bus.address.as_str()));
        bus
    }

    pub fn builder(&self) -> Builder<'_> {
        Builder::address(self.address.as_str())
            .unwrap()
            .method_timeout(LIMIT)
    }

    pub fn blocking(&self) -> blocking::Connection {
        blocking::connection::Builder::address(self.address.as_str())
            .unwrap()
            .method_timeout(LIMIT)
            .build()
            .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
