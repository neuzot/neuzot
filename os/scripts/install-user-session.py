#!/usr/bin/env python3
"""Compare session files with this checkout. Use nz update for nz-managed homes."""
import argparse
import configparser
import io
import os
from pathlib import Path
import shlex
import shutil
import sys
import tempfile

OS = Path(__file__).resolve().parents[1]
USR = OS / "rootfs/usr"
USER = OS / "user"


def local_service(path):
    # Shared units have single-valued directives. Reject duplicate keys rather
    # than silently dropping systemd's repeated directives during conversion.
    unit = configparser.ConfigParser(interpolation=None, delimiters=("=",))
    unit.optionxform = str
    unit.read_string(path.read_text())
    name = path.stem
    service = unit["Service"]
    command = service["ExecStart"]
    if not command.startswith("/usr/local/bin/neuzot-"):
        raise ValueError(f"Unexpected command in {path}")
    service["ExecStart"] = command.replace("/usr/local/bin/", "%h/.local/bin/", 1)
    service["Slice"] = "session.slice"
    if name == "neuzot-portal":
        unit["Unit"]["PartOf"] = "graphical-session.target"
        del service["RestartSec"]
    else:
        unit["Unit"]["PartOf"] = "neuzot-session.target"
        unit["Unit"]["After"] = "graphical-session-pre.target"
    if name == "neuzot-drawer":
        service["ExecStart"] += " --replace"
        service.update(KillMode="process", Delegate="yes", DelegateSubgroup="drawer")
    elif name == "neuzot-idle":
        service["ExecStart"] += " --lock-secs 300"
    elif name == "neuzot-store":
        service["ExecStart"] += " serve"
    if name in ("neuzot-polkit", "neuzot-idle"):
        service["RestartSec"] = "2"
    out = io.StringIO()
    unit.write(out, space_around_delimiters=False)
    return out.getvalue().encode()


def files(home):
    """Yield the session entries used by both nz update and standalone installs."""
    for folder in (USR / "local/bin", USER / "bin"):
        for path in sorted(folder.glob("neuzot-*")):
            yield Path(".local/bin") / path.name, path.read_bytes(), 0o755
    for path in sorted((USR / "local/libexec/neuzot").iterdir()):
        yield Path(".local/libexec/neuzot") / path.name, path.read_bytes(), 0o755
    for share in (USR / "share", USER / "share"):
        for path in sorted((share / "applications").glob("*.desktop")):
            yield Path(".local/share/applications") / path.name, path.read_bytes(), 0o644
        for path in sorted((share / "dbus-1/services").glob("*.service")):
            # D-Bus activation does not expand systemd's %h specifier.
            lines = path.read_text().splitlines(keepends=True)
            for index, line in enumerate(lines):
                if line.startswith("Exec=/usr/local/bin/"):
                    exe = home / ".local/bin" / Path(line.strip()).name
                    lines[index] = f"Exec={shlex.quote(str(exe))}\n"
            yield Path(".local/share/dbus-1/services") / path.name, "".join(lines).encode(), 0o644
    units = Path(".config/systemd/user")
    for path in sorted((USR / "lib/systemd/user").glob("neuzot-*.service")):
        yield units / path.name, local_service(path), 0o644
    for path in sorted((USER / "systemd").glob("neuzot-*")):
        yield units / path.name, path.read_bytes(), 0o644


def managed_by_nz(home):
    # An explicit staging home does not inherit the caller's installation.
    states = {home / ".local/state"}
    if home == Path.home().resolve() and os.environ.get("XDG_STATE_HOME"):
        states.add(Path(os.environ["XDG_STATE_HOME"]))
    return (home / ".local/bin/nz").is_file() or any(
        (state / "neuzot/nz-update").is_dir() for state in states
    )


def install(home, apply):
    if apply and managed_by_nz(home):
        print(
            f"Refusing --apply for {home}. Use nz update to install binaries "
            "and session files from main, or omit --apply to compare this checkout.",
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
        if path.exists() and path.read_bytes() == data and path.stat().st_mode & 0o777 == mode:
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
    parser.add_argument("--apply", action="store_true", help="install only in a home without nz")
    parser.add_argument("--home", type=Path, default=Path.home(), help="target home directory")
    args = parser.parse_args()
    raise SystemExit(install(args.home.resolve(), args.apply))
