#!/usr/bin/env python3
"""Compare legacy session files or stage them in a clean home."""
import argparse
import os
from pathlib import Path
import pwd
import shlex
import shutil
import sys
import tempfile

OS = Path(__file__).resolve().parents[1]
REPO = OS.parent
USR = OS / "rootfs/usr"
USER = OS / "user"


def local_service(path):
    # Only the prefix changes. The installed service policy lives in one template.
    text = path.read_text()
    command = next((s for s in text.splitlines() if s.startswith("ExecStart=")), "")
    if not (command.startswith("ExecStart=/usr/bin/neuzot-")
            or (path.name == "neuzot-clipboard-toast.service" and command.endswith(" /usr/bin/neuzot-notify"))):
        raise ValueError(f"Unexpected command in {path}")
    return text.replace("/usr/bin/neuzot-", "%h/.local/bin/neuzot-").encode()


def files(home):
    """Yield legacy session entries, excluding RPM-owned launchers and units."""
    for folder in (REPO / "Session/bin", REPO / "Display/bin", USER / "bin"):
        for path in sorted(folder.glob("neuzot-*")):
            yield Path(".local/bin") / path.name, path.read_bytes(), 0o755
    for share in (USR / "share", USER / "share"):
        for path in sorted((share / "applications").glob("*.desktop")):
            data = path.read_bytes().replace(b"Exec=/usr/bin/neuzot-", b"Exec=neuzot-")
            yield Path(".local/share/applications") / path.name, data, 0o644
        for path in sorted((share / "dbus-1/services").glob("*.service")):
            # D-Bus activation does not expand systemd's %h specifier.
            lines = path.read_text().splitlines(keepends=True)
            for index, line in enumerate(lines):
                if line.startswith("Exec=/usr/bin/neuzot-"):
                    exe = home / ".local/bin" / Path(line.strip()).name
                    lines[index] = f"Exec={shlex.quote(str(exe))}\n"
            yield Path(".local/share/dbus-1/services") / path.name, "".join(lines).encode(), 0o644
    units = Path(".config/systemd/user")
    toast = REPO / "Shell/Notify/integration/neuzot-clipboard-toast.service"
    yield units / toast.name, local_service(toast), 0o644
    for path in sorted((USR / "lib/systemd/user").glob("neuzot-*.service")):
        yield units / path.name, local_service(path), 0o644
    for path in sorted((USER / "systemd").glob("neuzot-*")):
        yield units / path.name, path.read_bytes(), 0o644


def managed_home(home):
    # An explicit staging home does not inherit the caller's installation.
    states = {home / ".local/state"}
    if home == Path.home().resolve() and os.environ.get("XDG_STATE_HOME"):
        states.add(Path(os.environ["XDG_STATE_HOME"]))
    # A test or staging process may set HOME to a temporary directory.
    # Still protect the account's real home if specified via --home.
    if Path("/usr/bin/neuzot-session").exists() and home == Path(pwd.getpwuid(os.getuid()).pw_dir).resolve():
        return True
    return (home / ".local/bin/nz").is_file() or any(
        (state / "neuzot/nz-update").is_dir() for state in states
    )


def install(home, apply):
    if apply and managed_home(home):
        print(
            f"Refusing --apply for {home} with a managed installation. "
            "Omit --apply to compare or stage in an empty --home DIR.",
            file=sys.stderr,
        )
        return 2

    changes = []
    seen = set()
    for rel, data, mode in files(home):
        path = home / rel
        if rel in seen or path.resolve() != path or (path.exists() and not path.is_file()):
            raise ValueError(f"Refusing duplicate or non-regular target: {path}")
        seen.add(rel)
        if path.exists() and path.stat().st_mode & 0o777 == mode:
            existing = path.read_bytes()
            if existing == data:
                continue
            # Older systemd templates rendered by ConfigParser end with a blank line.
            if rel.parent == Path(".config/systemd/user") and existing == data + b"\n":
                continue
        print(rel)
        changes.append((rel, data, mode))
    if not changes:
        print(f"{len(seen)} files match")
        return 0
    if not apply:
        return 1

    originals = [rel for rel, _, _ in changes if (home / rel).exists()]
    if originals:
        state = home / ".local/state/neuzot"
        state.mkdir(mode=0o700, parents=True, exist_ok=True)
        backup = Path(tempfile.mkdtemp(prefix="session-backup-", dir=state))
        print(f"Backup: {backup}")
        for rel in originals:
            (backup / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(home / rel, backup / rel)
    for rel, data, mode in changes:
        path = home / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
            tmp = Path(f.name)
            try:
                f.write(data)
                f.flush()
                tmp.chmod(mode)
                tmp.replace(path)
            finally:
                tmp.unlink(missing_ok=True)
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="install in an unmanaged home")
    parser.add_argument("--home", type=Path, default=Path.home(), help="target home directory")
    args = parser.parse_args()
    raise SystemExit(install(args.home.resolve(), args.apply))
