"""Check the mouse recorder on a PTY without a display server."""
import os
import pty
import select
import subprocess
import tempfile
import time
from pathlib import Path

with tempfile.TemporaryDirectory() as tmp:
    master, slave = pty.openpty()
    probe = Path(__file__).resolve().with_name("terminal-probe.py")
    child = subprocess.Popen([probe], stdin=slave, stdout=slave,
                             env=dict(os.environ, NEUZOT_SMOKE_DIR=tmp))
    try:
        assert select.select([master], [], [], 3)[0], "probe startup"
        assert b"?1002h" in os.read(master, 4096)
        os.write(master, b"\x1b[<0;10;4M\x1b[<32;")
        time.sleep(0.03)
        os.write(master, b"13;5M\x1b[<0;13;5m")
        log = Path(tmp) / "mouse.log"
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            if log.exists() and len(log.read_text().splitlines()) >= 3:
                break
            time.sleep(0.01)
        assert log.read_text().splitlines() == ["0 10 4 M", "32 13 5 M", "0 13 5 m"]
        print("PASS PTY mouse recorder (fragmented and combined input)")
    finally:
        child.terminate()
        child.wait(timeout=3)
        os.close(master)
        os.close(slave)
