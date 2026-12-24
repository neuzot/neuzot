"""Integration test with a disposable browser profile and a local fixture."""

import hashlib
import os
import json
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading
import time
import zipfile
from http.server import BaseHTTPRequestHandler, HTTPServer


class Page(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(
            b'<p lang="en">Before <em>alpha bravo</em> after.</p><script>getSelection().selectAllChildren(document.querySelector("em"))</script>'
        )


binaries = pathlib.Path(sys.argv[1]).resolve(strict=True)
kind = sys.argv[2] if len(sys.argv) > 2 else "firefox"
if kind not in ("firefox", "chromium"):
    raise SystemExit("use firefox or chromium")
packager = pathlib.Path(__file__).resolve().parents[1] / "browser/package.py"
with tempfile.TemporaryDirectory() as d, HTTPServer(("127.0.0.1", 0), Page) as http:
    root = pathlib.Path(d)
    package = root / "package"
    extension = package / "chromium"
    digest = hashlib.sha256(str(extension).encode()).hexdigest()[:32]
    extension_id = "".join(chr(97 + int(n, 16)) for n in digest)
    subprocess.run(
        [sys.executable, packager, binaries / "neuzot-native-host", extension_id, "--output", package],
        check=True,
    )
    t = threading.Thread(target=http.serve_forever, daemon=True)
    t.start()
    if kind == "firefox":
        host = root / ".mozilla/native-messaging-hosts"
        ext = root / "profile/extensions"
        ext.mkdir(parents=True)
        with zipfile.ZipFile(ext / "extractor@neuzot.local.xpi", "w") as z:
            for f in (package / "firefox").glob("*"):
                z.write(f, f.name)
        (
            root / "profile/user.js"
        ).write_text("""user_pref("xpinstall.signatures.required", false);
    user_pref("extensions.autoDisableScopes", 0);
    user_pref("extensions.enabledScopes", 15);
    user_pref("browser.shell.checkDefaultBrowser", false);
    user_pref("browser.startup.homepage_override.mstone", "ignore");
    user_pref("datareporting.policy.dataSubmissionEnabled", false);
    user_pref("browser.aboutwelcome.enabled",false);
    user_pref("extensions.update.enabled",false);""")
        command = [
            "firefox-devedition",
            "-headless",
            "-no-remote",
            "-profile",
            str(root / "profile"),
        ]
    else:
        host = root / ".config/chromium/NativeMessagingHosts"
        chromium = os.environ.get(
            "CHROMIUM",
            "/var/lib/flatpak/app/org.chromium.Chromium/current/active/files/chromium/chrome",
        )
        command = [
            chromium,
            "--headless",
            "--disable-background-networking",
            "--no-first-run",
            "--disable-gpu",
            f"--user-data-dir={root}/.config/chromium",
            f"--load-extension={extension}",
        ]
    host.mkdir(parents=True)
    (host / "org.neuzot.extractor.json").write_bytes(
        (package / f"{kind}-host.json").read_bytes()
    )
    env = dict(
        HOME=d,
        PATH="/usr/bin:/bin",
        XDG_RUNTIME_DIR=d,
        DBUS_SESSION_BUS_ADDRESS="unix:path=" + d + "/none",
    )
    p = subprocess.Popen(
        [*command, f"http://127.0.0.1:{http.server_port}/"],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        for _ in range(80):
            sockets = list(root.glob("neuzot-browser-*.sock"))
            if sockets:
                break
            time.sleep(0.1)
        assert len(sockets) == 1 and sockets[0].name == f"neuzot-browser-{p.pid}.sock"
        endpoint = root / "extract.sock"
        env["NEUZOT_COMP_SOCK"] = str(root / "comp.sock")
        with socket.socket(socket.AF_UNIX) as comp:
            comp.bind(env["NEUZOT_COMP_SOCK"])
            comp.listen()

            def snapshots():
                while True:
                    try:
                        conn, _ = comp.accept()
                    except OSError:
                        return
                    with conn:
                        assert conn.recv(128) == b"text-target selection\n"
                        result = dict(
                            identity=dict(app_id=kind, pid=p.pid, window_id="1"),
                            target=dict(selection=dict(owner="1", serial=1)),
                            sensitive=False,
                        )
                        conn.sendall(json.dumps(result).encode() + b"\n")

            threading.Thread(target=snapshots, daemon=True).start()
            daemon = subprocess.Popen(
                [binaries / "neuzot-extractord", endpoint, "--desktop"], env=env
            )
            try:
                for attempt in range(24):
                    time.sleep(0.2)
                    result = subprocess.run(
                        [binaries / "neuzot-extract", endpoint, "selection"],
                        env=env,
                        timeout=6,
                        capture_output=True,
                    )
                    if result.stdout:
                        content = json.loads(result.stdout)["content"]
                        assert (
                            content["text"] == "alpha bravo"
                            and content["source"] == "browser"
                            and content["metadata"]["context"] == {"before": "Before", "after": "after."}
                            and content["metadata"]["language"] == "en"
                        )
                        print("PASS", kind, "Native Messaging")
                        break
                else:
                    raise RuntimeError("Browser did not return a selection")
            finally:
                daemon.terminate()
                daemon.wait(timeout=5)
    finally:
        p.terminate()
        p.wait(timeout=10)
        http.shutdown()
