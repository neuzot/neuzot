"""Private Xvfb display + isolated runtime + real Wayland/Xwayland clients."""

import json
import os
import shutil
import subprocess as sp
import sys
import tempfile
import time
from pathlib import Path


def rgb_pixels(image):
    if hasattr(image, "get_flattened_data"):
        return image.get_flattened_data()
    return image.getdata()


def terminal_test(ui, gesture, wait, artifacts):
    from PIL import Image, ImageChops

    def capture(name):
        path = artifacts / (name + ".png")
        sp.run(["grim", str(path)], check=True, timeout=4)
        with Image.open(path) as image:
            return image.convert("RGB")

    def marker():
        nonlocal box
        image = capture("terminal")
        r, g, b = image.split()
        bright = lambda v: 255 if v > 180 else 0
        mask = ImageChops.multiply(r.point(bright), b.point(bright))
        box = ImageChops.multiply(mask, g.point(lambda v: 255 if v < 80 else 0)).getbbox()
        return box and box[2] - box[0] >= 64 and box[3] - box[1] >= 8

    def reports():
        log = artifacts / "mouse.log"
        return log.read_text().splitlines() if log.exists() else []

    ui("drawer open")
    wait(lambda: ui("drawer state") in ("focused", "open"), "drawer open")
    ui("tab term")
    box = None
    wait(marker, "terminal marker")
    time.sleep(0.5)
    assert marker(), "terminal disappeared"
    x, y, right, bottom = box
    cw, lh = (right - x) / 16, bottom - y

    def move(col, row):
        return ("mousemove", str(round(x + (col - 1.5) * cw)),
                str(round(y + (row - 1.5) * lh)))

    gesture(*move(10, 4))
    time.sleep(0.25)
    assert ui(f"drawer gesture-target {time.time_ns()}") == "drawer"
    baseline = capture("before")
    region = (x, y + 2 * lh, round(x + 22 * cw), y + 5 * lh)

    def unchanged(name):
        time.sleep(0.25)
        image = capture(name)
        diff = ImageChops.difference(baseline.crop(region), image.crop(region))
        # The probe intentionally draws no selection. Any persistent highlight
        # here belongs to the terminal, including one leaking into the left pane.
        count = sum(max(rgb) > 18 for rgb in rgb_pixels(diff))
        assert count < cw * lh, (name, "unexpected local selection", count)

    gesture("click", "--repeat", "2", "--delay", "90", "1")
    unchanged("double-click")
    clicks = ["0 10 4 M", "0 10 4 m"] * 2
    assert reports() == clicks, reports()
    time.sleep(0.4)
    gesture("mousedown", "1", "sleep", "0.12", *move(13, 5),
            "sleep", "0.12", *move(16, 6), "sleep", "0.12", "mouseup", "1")
    unchanged("drag")
    drag = reports()[4:]
    assert drag and drag[0] == "0 10 4 M" and drag[-1] == "0 16 6 m", drag
    assert "32 13 5 M" in drag and "32 16 6 M" in drag, drag
    assert all(event.startswith("32 ") for event in drag[1:-1]), drag
    print("PASS terminal double click, drag endpoints and no duplicate highlight", flush=True)
    ui("drawer close")
    wait(lambda: ui("drawer state") == "closed", "terminal closed")


def main(comp, scope):
    # Select one suite per sandbox. Full runs share the desktop so that they
    # still exercise transitions between features.
    def wants(*names):
        return scope == "gui" or scope in names

    if not __debug__:
        raise RuntimeError("smoke assertions require normal Python mode")
    if "NEUZOT_TEST_CHILD" not in os.environ:
        artifacts = os.environ.get("NEUZOT_SMOKE_DIR") or tempfile.mkdtemp(prefix="nz-gui-")
        print("Screenshots:", artifacts, flush=True)
        with tempfile.TemporaryDirectory(prefix="nz-smoke-") as tmp:
            env = {
                "LD_LIBRARY_PATH": str(Path.home() / ".cache/neuzot-test/xvfb/lib64"),
                "GTK_A11Y": "none",
                "DBUS_SESSION_BUS_ADDRESS": "unix:path=" + tmp + "/no-bus",
                "PATH": str(comp.parent) + os.pathsep + os.environ["PATH"],
                "HOME": tmp,
                "NEUZOT_SMOKE_DIR": artifacts,
                "XDG_RUNTIME_DIR": tmp,
                "XDG_CONFIG_HOME": tmp + "/config",
                "XDG_STATE_HOME": tmp + "/state",
                "NEUZOT_COMP_SOCK": tmp + "/test.sock",
                "NEUZOT_TEST_CHILD": "1",
                "RUST_BACKTRACE": "1",
                "NEUZOT_DISABLE_CLIPBOARD_ADAPTER": "1",
                "LIBGL_ALWAYS_SOFTWARE": "1",
                "GSK_RENDERER": "cairo",
                "__GLX_VENDOR_LIBRARY_NAME": "mesa",
                "RUST_LOG": "warn",
            }
            models = Path.home() / ".local/share/rice-shell/rusto-models"
            if wants("gui-ocr", "gui-extractor") and all((models / file).exists() for file in (
                "ppocrv5_mobile_det.rten", "ppocrv5_rec_korean.rten", "ppocrv5_dict_korean.txt"
            )):
                shutil.copytree(models, Path(tmp) / ".local/share/rice-shell/rusto-models")
            mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json"
            if Path(mesa).exists():
                env["__EGL_VENDOR_LIBRARY_FILENAMES"] = mesa
            sp.run(
                [
                    "xvfb-run",
                    "-a",
                    "-e", str(Path(artifacts) / "xvfb.log"),
                    "-s",
                    "-screen 0 5120x2160x24",
                    sys.executable,
                    __file__,
                    str(comp),
                    scope,
                ],
                env=env,
                check=True,
                timeout=340,
            )
        return
    assert Path(os.environ["NEUZOT_COMP_SOCK"]).parent == Path.home()
    children = []

    def launch(*args, **kwargs):
        p = sp.Popen(args, **kwargs)
        children.append(p)
        return p

    def ipc(cmd):
        r = sp.check_output([comp, "ipc", *cmd.split()], text=True, timeout=4).strip()
        if r == "ok":
            return r
        if r.startswith("error:"):
            raise RuntimeError(f"compositor IPC {cmd!r}: {r}")
        return json.loads(r)

    def wait(predicate, reason, timeout=7):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if server.poll() is not None:
                raise RuntimeError("compositor exited")
            if predicate():
                return
            time.sleep(0.06)
        raise RuntimeError((reason, ipc("status"), ipc("clients")))

    # The test process never inherits the desktop session bus. Both the drawer
    # and the accessibility client share only this short-lived private bus.
    ax_env = {}
    def start_accessibility():
        bus = launch("dbus-daemon", "--session", "--nofork", "--print-address=1",
                     stdout=sp.PIPE, text=True)
        address = bus.stdout.readline().strip()
        assert address.startswith("unix:")
        ax_env.update(os.environ, DBUS_SESSION_BUS_ADDRESS=address, XDG_SESSION_TYPE="wayland")
        launcher_env = dict(ax_env, DISPLAY=outer_display)
        launch("/usr/libexec/at-spi-bus-launcher", "--launch-immediately", env=launcher_env)
        sp.run(["gdbus", "wait", "--session", "--timeout", "5", "org.a11y.Bus"],
               check=True, env=launcher_env)
        sp.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus",
                "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                "org.a11y.Status", "IsEnabled", "<true>"], check=True, env=launcher_env)
        launch("/usr/libexec/at-spi2-registryd", env=launcher_env)
        time.sleep(0.35)
        # Keep an assistive client connected between one-shot CLI invocations.
        launch(sys.executable, "-c", """
import gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
listener = Atspi.EventListener.new(lambda *args: None)
listener.register('window:activate')
Atspi.event_main()
""", env=ax_env)

    # All profiles use local provider probes, even before the AI tab opens.
    hub_probes = Path.home() / "hub-probes"
    hub_probes.mkdir()
    for command, body in {
        "agy": '[ "$1" = models ] || exit 1\nprintf "test-low\\tProbe (Low)\\nonly\\tOnly\\n"',
        "codex": "exit 1",
        "gemini": "exit 1",
        "claude": "exit 1",
        # Never touch an audio device. Exercise the unconfirmed mute state.
        "wpctl": 'if [ "$1" = set-mute ]; then echo "$2" >> "$HOME/mute-probe"; fi; exit 1',
        # Record terminal arguments without ever executing the login command.
        "kitty": 'printf "%s\\n" "$@" > "${NEUZOT_KEYHUB_SOCKET}.login"',
    }.items():
        stub = hub_probes / command
        stub.write_text("#!/bin/sh\n" + body + "\n")
        stub.chmod(0o755)

    hub_env = {}
    memo_env = {}

    def start_drawer(drawer, profile="drawer"):
        env = dict(
            os.environ,
            NEUZOT_DRAWER_SOCK=str(Path.home() / f"{profile}.sock"),
            NEUZOT_KEYHUB_SOCKET=str(Path.home() / f"{profile}-hub.sock"),
            PATH=str(hub_probes) + os.pathsep + os.environ["PATH"],
            SHELL=str(Path(__file__).resolve().with_name("terminal-probe.py")),
            WGPU_BACKEND="vulkan",
        )
        if Path("/usr/share/vulkan/icd.d/lvp_icd.x86_64.json").exists():
            env["VK_DRIVER_FILES"] = "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json"
        if profile.startswith("dock-"):
            # Bind the same private endpoint used by compositor-spawned shortcuts.
            env["NEUZOT_DRAWER_SOCK"] = str(Path.home() / "neuzot-drawer.sock")
        if profile in ("wide", "codex"):
            probes = Path.home() / "ai-probes"
            probes.mkdir(exist_ok=True)
            player = probes / "playerctl"
            player.write_text("#!/bin/sh\n[ \"$1\" = metadata ] || exit 1\nprintf 'Playing\\tprobe\\tSample track\\tArtist\\n'\n")
            player.chmod(0o755)
            env["PATH"] = str(probes) + os.pathsep + env["PATH"]
        if profile == "wide":
            env["DBUS_SESSION_BUS_ADDRESS"] = marker_env["DBUS_SESSION_BUS_ADDRESS"]
            env["XDG_STATE_HOME"] = str(Path.home() / "wide-state")
            env["XDG_CONFIG_HOME"] = str(Path.home() / "wide-config")
        if profile == "codex":
            if wants("gui-memo"):
                entry = (Path(__file__).resolve().parents[1] /
                         "os/rootfs/usr/share/applications/org.neuzot.Memo.desktop")
                apps_dir = Path.home() / ".local/share/applications"
                apps_dir.mkdir(parents=True, exist_ok=True)
                shutil.copy2(entry, apps_dir / entry.name)
                env["NEUZOT_MEMO_DIR"] = str(Path.home() / "memo-library")
            if wants("gui-files"):
                # Trace the exact arguments on this private display, never run
                # a desktop application or a real shell from a test document.
                probes = Path.home() / "ai-probes"
                for name, body in {
                    "xdg-open": 'test ! -e "$HOME/files-fail" && test "$#" = 1 && printf %s "$1" > "$HOME/files-open"',
                    "wl-copy": 'test ! -e "$HOME/files-fail" && exec /usr/bin/wl-copy "$@"',
                    "gio": 'test "$1" != trash || test ! -e "$HOME/files-fail" || exit 1\nexec /usr/bin/gio "$@"',
                    "files-shell": 'pwd > "$HOME/files-cwd"\nexec cat',
                }.items():
                    probe = probes / name
                    probe.write_text("#!/bin/sh\n" + body + "\n")
                    probe.chmod(0o755)
                env["SHELL"] = str(probes / "files-shell")
            if shutil.which("agent-desktop"):
                start_accessibility()
                env["DBUS_SESSION_BUS_ADDRESS"] = ax_env["DBUS_SESSION_BUS_ADDRESS"]
            env["XDG_CONFIG_HOME"] = str(Path.home() / "ai-config")
            env["CODEX_HOME"] = str(Path.home() / "codex")
            cache = Path(env["CODEX_HOME"]) / "models_cache.json"
            cache.parent.mkdir()
            sample = cache.parent / "sessions/2026/01/01/metrics.jsonl"
            sample.parent.mkdir(parents=True)
            sample.write_text("\n".join(json.dumps(event) for event in [
                {"type": "turn_context", "payload": {"model": "test-model-1"}},
                {"type": "event_msg", "payload": {"type": "token_count",
                    "info": {"model_context_window": 100000, "last_token_usage": {"total_tokens": 25000}},
                    "rate_limits": {"limit_id": "codex", "primary": {
                        "window_minutes": 300, "used_percent": 20, "resets_at": int(time.time()) + 3600}}}},
            ]))
            skill = cache.parent / "skills" / "probe" / "SKILL.md"
            skill.parent.mkdir(parents=True)
            skill.write_text("# probe")
            cache.write_text(json.dumps({"models": [
                {"slug": "hidden", "visibility": "hide"},
                *({"slug": f"test-model-{i}", "visibility": "list"} for i in range(9)),
            ]}))
        if profile in ("cursor", "extract"):
            # Keep all translation requests local to the nested session.
            if profile == "cursor":
                env["NEUZOT_TEXT_SOCKET"] = ""  # Pre-upgrade compositor path.
            else:
                env["DBUS_SESSION_BUS_ADDRESS"] = ax_env["DBUS_SESSION_BUS_ADDRESS"]
            probes = Path.home() / (profile + "-probes")
            probes.mkdir()
            for name, body in {
                "wl-paste": '[ "$1" = "--primary" ] || exec /usr/bin/wl-paste "$@"\ntouch "$HOME/selection-read"; exec /usr/bin/wl-paste "$@"',
                "grim": 'touch "$HOME/cursor-capture"\n' +
                        ('test -e "$HOME/sample.png" || exit 1\n' if profile == "cursor" else '') +
                        'exec /usr/bin/grim "$@"',
                "trans": 'echo "$3" >> "$HOME/translated"; if test -e "$HOME/long"; then seq 1 80; else echo "테스트 번역"; fi',
                "gemini": "exit 1",
                "agy": "exit 1",
            }.items():
                probe = probes / name
                probe.write_text("#!/bin/sh\n" + body + "\n")
                probe.chmod(0o755)
            env["PATH"] = str(probes) + os.pathsep + env["PATH"]
        if profile == "drawer" and wants("gui-sidebar"):
            # A synthetic vault, separate home and bus. No desktop keyring access.
            bus = launch("dbus-daemon", "--session", "--nofork", "--print-address=1",
                         stdout=sp.PIPE, text=True)
            address = bus.stdout.readline().strip()
            assert address.startswith("unix:")
            env["DBUS_SESSION_BUS_ADDRESS"] = address
            hub_env.update(env)
            credential = Path.home() / "neuzot-keyhub.password"
            credential.write_bytes(b"fixture-password")
            credential.chmod(0o600)
            daemon_env = dict(env, CREDENTIALS_DIRECTORY=str(Path.home()))
            manager = drawer.with_name("neuzot-keyhub")
            sp.run([manager, "init"], env=daemon_env, check=True, timeout=8)
            launch(manager, "secrets", env=daemon_env)
            sp.run(["gdbus", "wait", "--session", "--timeout", "8", "org.freedesktop.secrets"],
                   env=env, check=True, timeout=10)
            sp.run([manager, "api", "set", "codex", "--stdin"], input=b"fixture-for-drawer",
                   env=env, check=True, timeout=5)
            (Path.home() / ".local/share/neuzot/keyhub/enabled").touch()
        # Own the server for this profile so teardown also reaps it on failure.
        launch(drawer.with_name("neuzot-keyhub"), "serve", env=env)
        wait(Path(env["NEUZOT_KEYHUB_SOCKET"]).is_socket, f"{profile} keyhub socket")
        if profile in ("cursor", "extract"):
            # The popup owns its Wayland connection. No drawer or dial is running.
            popup = drawer.with_name("neuzot-mouse-popup")
            def popup_request(command):
                action = {"translate popup": "selection", "translate cursor": "cursor",
                          "translate popup-close": "close", "quit": "quit"}[command]
                sp.run([popup, action], env=env, check=True, timeout=4)
            popup_request("translate popup")
            assert not list(Path.home().glob("neuzot-popup-*.sock"))
            settings_file = Path.home() / ".config/neuzot/mouse.json"
            settings_file.parent.mkdir(parents=True, exist_ok=True)
            cfg = dict(open_px=1, hold_ms=150, dead_px=35, side_ms=300,
                       browser=list(range(8)), dial_enabled=True, popup_enabled=False)
            settings_file.write_text(json.dumps(cfg))
            popup_request("translate cursor")
            assert not list(Path.home().glob("neuzot-popup-*.sock"))
            cfg.update(dial_enabled=False, popup_enabled=True)
            settings_file.write_text(json.dumps(cfg))
            if profile == "cursor" and shutil.which("wl-copy"):
                # Test cold startup through an existing hotkey mapping without a drawer daemon.
                owner = launch("wl-copy", "--primary", "--foreground", "Cold selection")
                wait(lambda: ipc("cursor").get("primary_revision") is not None, "cold primary")
                sp.run([drawer, "ipc", "translate", "popup"], env=env, check=True, timeout=4)
                wait(lambda: calls.exists() and calls.read_text().strip() == "Cold selection",
                     "legacy popup launcher")
                assert not Path(env["NEUZOT_DRAWER_SOCK"]).exists()
                popup_request("quit")
                wait(lambda: not list(Path.home().glob("neuzot-popup-*.sock")), "cold popup quit")
                owner.terminate()
                owner.wait(timeout=3)
                wait(lambda: ipc("cursor").get("primary_revision") is None, "cold primary released")
                print("PASS legacy hotkey starts popup without drawer", flush=True)
            daemon = launch(popup, "serve", env=env)
            wait(lambda: list(Path.home().glob("neuzot-popup-*.sock")), "independent popup")
            print("PASS empty selection and disabled popup skip startup", flush=True)
            return daemon, popup_request
        if profile == "codex" and wants("gui-memo"):
            memo_env.update(env)
        daemon = launch(drawer, env=env)
        wait(lambda: Path(env["NEUZOT_DRAWER_SOCK"]).is_socket(), "drawer socket")
        def ui(command):
            return sp.check_output(
                [drawer, "ipc", *command.split()], env=env, timeout=5, text=True
            ).strip()
        return daemon, ui

    def wait_initial_focus(daemon, ui, description, timeout=7):
        # Cold frames may report busy. Missing or broken replies must fail.
        def ready():
            assert daemon.poll() is None, "drawer exited before focus"
            state = ui("drawer state")
            assert state in ("open", "closed", "focused", "busy"), state
            return state == "focused"
        wait(ready, description, timeout=timeout)

    def clients():
        return ipc("clients")["clients"]

    window_program = """import gi,sys
gi.require_version("Gtk","4.0")
from gi.repository import GLib
GLib.set_prgname("probe-" + sys.argv[1])
from gi.repository import Gtk
w=Gtk.Window(title=sys.argv[1])
w.set_default_size(240,160)
loop=GLib.MainLoop()
# The global window reference can outlive its surface. Stop the test
# main loop on the close request so the parent can collect the process.
w.connect("close-request",lambda *_: loop.quit())
w.present()
loop.run()"""

    def window(title, backend):
        env = dict(os.environ, GDK_BACKEND=backend)
        launch(sys.executable, "-c", window_program, title, env=env)
        wait(lambda: any(c["title"] == title for c in clients()), title)
        return next(c["id"] for c in clients() if c["title"] == title)

    try:
        server = launch(comp, "--backend", "winit")
        wait(lambda: Path(os.environ["NEUZOT_COMP_SOCK"]).is_socket(), "socket")
        status = ipc("status")
        os.environ["WAYLAND_DISPLAY"] = status["socket"]
        outer_display = os.environ.pop("DISPLAY")
        if not outer_display.startswith(":") or not outer_display[1:].isdigit():
            raise RuntimeError("private Xvfb display unavailable")
        print(status, ipc("monitors"), ipc("cursor"), flush=True)
        assert ipc("focused") is None
        info = sp.check_output(["wayland-info"], text=True, timeout=5)
        assert "xdg_wm_base" in info
        # Events go only to the outer private Xvfb display.
        input_env = dict(os.environ, DISPLAY=outer_display)

        def gesture(*args):
            sp.run(["xdotool", *args], check=True, timeout=3, env=input_env)

        if wants("gui-compositor", "gui-dock", "gui-dock-5k", "gui-extractor", "gui-osd"):
            spec = (
                Path(__file__).resolve().parents[1] / "apps/neuzot-keymap/keymap.toml"
            )
            # Xvfb has no split spacebar or hardware remapper. These aliases
            # exist only in the nested profile, preserving Ctrl+Space on the host.
            (Path.home() / "keymap.toml").write_text(spec.read_text() + """
[[bindings]]
category = "apps"
id = "extract_selection"
physical = "Ctrl + 왼쪽 Space"
wire = "CTRL,space"
dispatcher = "spawn"
arg = "neuzot-mouse-popup selection"
desc = "현재 선택한 원문 번역"

[[bindings]]
category = "apps"
id = "extract_word"
physical = "Ctrl + Shift + 왼쪽 Space"
wire = "CTRL+SHIFT,space"
dispatcher = "spawn"
arg = "neuzot-mouse-popup cursor"
desc = "포인터가 가리키는 단어 번역"
""")
            sp.run(
                [comp.with_name("neuzot-keymap"), "generate-comp"],
                cwd=Path.home(),
                check=True,
            )
            ipc("reload")
        gesture("search", "--onlyvisible", "--name", ".", "windowfocus")
        if wants("gui-compositor"):
            # Check a single detent before the OCR popup scroll initializes X11 smooth scrolling.
            gesture("mousemove", "200", "220", "key", "Super_L+2")
            wait(lambda: ipc("status")["workspace"] == 2, "Super+2")
            gesture("key", "Super_L+Alt_L+Up")
            wait(lambda: ipc("status")["workspace"] == 1, "previous workspace")
            time.sleep(0.25)  # Let the previous chord release before the wheel gesture.
            gesture("keydown", "Super_L", "sleep", "0.08", "click", "5", "sleep", "0.08", "keyup", "Super_L")
            wait(lambda: ipc("status")["workspace"] == 2, "workspace wheel")
            gesture("keydown", "Super_L", "sleep", "0.08", "click", "4", "sleep", "0.08", "keyup", "Super_L")
            wait(lambda: ipc("status")["workspace"] == 1, "reverse workspace wheel")
            print("PASS generated shortcuts and wheel input", flush=True)
        gesture("mousemove", "640", "400")
        wait(lambda: ipc("cursor")["x"] == 640 and ipc("cursor")["y"] == 400, "restore OCR cursor")
        from PIL import Image, ImageDraw, ImageFont
        home = Path.home()
        screenshots = Path(os.environ["NEUZOT_SMOKE_DIR"])
        assert status["layout"] == "floating"
        host = sp.check_output(["xdotool", "getwindowfocus"], env=input_env, text=True).strip()

        def dock_test(width, height, preset, rail, full):
            gesture("windowsize", host, str(width), str(height))
            def area(w):
                wait(lambda: ipc("status")["workarea"] == [0, 0, w, height], f"workarea {w}", 16)
            area(width)
            profile = f"dock-{width}"
            state_path = Path(os.environ["XDG_STATE_HOME"]) / "rice-shell/drawer.state"
            state_path.parent.mkdir(parents=True, exist_ok=True)
            if preset:
                assert not state_path.exists(), "wide first boot needs a clean profile"
            else:
                state_path.write_text("20 440 0 default none right\n")
            first = window("dock-a", "wayland")
            second = window("dock-b", "wayland")
            if preset:
                probe = home / "dock-launch.py"
                probe.write_text(
                    "import os, pathlib\n"
                    "pathlib.Path.home().joinpath('dock.pid').write_text(str(os.getpid()))\n"
                    + window_program
                )
                entry = home / ".local/share/applications/docklaunchprobe.desktop"
                entry.parent.mkdir(parents=True, exist_ok=True)
                entry.write_text("[Desktop Entry]\nType=Application\nName=Docklaunchprobe\n"
                                 f"Exec={sys.executable} {probe} dock-new\n")
            probes = []
            if not preset:
                apps = home / ".local/share/applications"
                apps.mkdir(parents=True, exist_ok=True)
                for i in range(32):
                    probe = apps / f"scrollprobe{i:02}.desktop"
                    probe.write_text("[Desktop Entry]\nType=Application\n"
                                     f"Name=Scroll probe {i:02}\nExec=/bin/true\n")
                    probes.append(probe)
            app, ui = start_drawer(comp.with_name("neuzot-drawer"), profile)
            area(width - rail)
            def ready():
                assert app.poll() is None, "drawer exited during compact boot"
                state = ui("drawer state")
                assert state in ("open", "closed", "focused", "busy"), state
                return state == "open"
            wait(ready, "compact boot", 24)
            assert ipc("status")["client_keyboard_focus"]
            def shot(name):
                time.sleep(0.6)
                path = screenshots / f"{profile}-{name}.png"
                sp.run(["grim", str(path)], check=True, timeout=8)
                with Image.open(path) as frame:
                    assert frame.size == (width, height)
                    return frame.convert("RGB")
            def geo(client=second):
                c = next(c for c in clients() if c["id"] == client)
                return tuple(c[k] for k in ("x", "y", "width", "height"))
            def drag(button, x, y, tx, ty):
                gesture("mousemove", str(x), str(y), "sleep", "0.16", "keydown", "Super_L",
                        "sleep", "0.1", "mousedown", str(button), "sleep", "0.15",
                        "mousemove", str(tx), str(ty), "sleep", "0.18", "mouseup", str(button),
                        "sleep", "0.12", "keyup", "Super_L")
                time.sleep(0.35)
            shot("boot")
            assert all(c["is_floating"] for c in clients())
            other = geo(first)
            x, y, w, h = geo()
            drag(1, x+80, y+80, 170, 166)
            wait(lambda: geo()[:2] == (90, 86), "free move")
            drag(3, 90+w-40, 86+h-40, 90+w-100, 86+h-90)
            wait(lambda: geo()[2:] == (w-60, h-50), "independent resize")
            saved = geo()
            ui("smart-width-adjust -40")
            wait(lambda: geo()[2] == saved[2] - 40, "keyboard floating width")
            gesture("key", "Super_L+Control_L+Shift_L+Down")
            wait(lambda: geo()[3] == saved[3] - 50, "keyboard floating height")
            ui("smart-width-adjust 40")
            gesture("key", "Super_L+Control_L+Shift_L+Up")
            wait(lambda: geo() == saved, "restore floating dimensions")
            assert other == geo(first) and saved[0]+saved[2] > other[0] and saved[1]+saved[3] > other[1]
            overlap = shot("overlap")
            # Check the lower-right corner over the second GTK window.
            edge = (saved[0]+saved[2], saved[1]+saved[3])
            def light(x, y):
                return overlap.getpixel((edge[0]+x, edge[1]+y))[0]
            assert light(-20, -3) > light(-1, -1) + 20, "corner mask"
            assert light(3, -32) < light(24, -32) - 8, "shadow"
            ipc("layout tile")
            wait(lambda: not ipc("focused")["is_floating"] and geo() != saved, "tile")
            tile_widths = geo()[2], geo(first)[2]
            ui("smart-width-cycle")
            assert not ipc("focused")["is_fullscreen"] and ui("drawer state") == "open"
            gesture("key", "Super_L+Control_L+Shift_L+Right")
            wait(lambda: (geo()[2], geo(first)[2]) == (tile_widths[0]+40, tile_widths[1]-40),
                 "shared keyboard tile boundary")
            gesture("key", "Super_L+Control_L+Shift_L+Left")
            wait(lambda: (geo()[2], geo(first)[2]) == tile_widths, "restore tile widths")
            third = window("dock-c", "wayland")
            wait(lambda: geo(third)[0] == geo()[0] and geo(third)[1] > geo()[1],
                 "two windows in the secondary stack")
            rows = geo()[3], geo(third)[3]
            gesture("key", "Super_L+Control_L+Shift_L+Up")
            wait(lambda: (geo()[3], geo(third)[3]) == (rows[0]-50, rows[1]+50),
                 "keyboard tile height")
            gesture("key", "Super_L+Control_L+Shift_L+Down")
            wait(lambda: (geo()[3], geo(third)[3]) == rows, "restore tile heights")
            ipc("close")
            wait(lambda: len(clients()) == 2, "close third tile")
            ipc(f"focus-id {second}")
            print(f"PASS {profile} keyboard resizing of floating and tiled windows", flush=True)
            shot("tile")
            ipc("layout floating")
            wait(lambda: geo() == saved and geo(first) == other, "restore floats")
            drag(1, 170, 166, width-rail-1, 240)
            def snapped(usable):
                wait(lambda: geo() == (usable//2, 0, usable-usable//2, height), "right snap")
            snapped(width-rail)
            shot("snap")
            gesture("mousemove", str(width - (50 if preset else 23)), str(45 if preset else 25), "click", "1")
            area(width-full)
            snapped(width-full)
            wait_initial_focus(app, ui, "mouse expand")
            from PIL import ImageChops
            def changed(a, b, region):
                diff = ImageChops.difference(a.crop(region), b.crop(region)).convert("L")
                return sum(diff.histogram()[60:])
            if not preset:
                for expanded in (900, 960, full):
                    gesture("key", "Super_L+a")
                    area(width-expanded)
                assert not any(c["is_fullscreen"] for c in clients())
                print("PASS Super+A cycles only the focused drawer", flush=True)
                # Use a populated, narrow drawer and exclude the scrollbar,
                # search cursor and tab strip from the content comparison.
                rows = (width-full+rail+16, 240, width-38, height-58)
                for tab, x in (("keyboard", width-10), ("apps", width-18)):
                    ui("tab " + tab)
                    wait_initial_focus(app, ui, "scroll " + tab)
                    top_rows = shot(tab + "-first")
                    if tab == "keyboard":
                        # This profile has no keymap. The two status lines
                        # belong below the device row and above the search box.
                        note = top_rows.crop((width-full+rail+15, 235, width-25, 271)).convert("L")
                        assert sum(note.histogram()[96:]) > 80, "missing keymap notice misplaced"
                        print("PASS keymap notice above shortcut search", flush=True)
                    gesture("mousemove", str(x), str(height-45), "sleep", "0.12", "click", "1")
                    assert changed(top_rows, shot(tab + "-last"), rows) > 800, tab + " track click"
                    gesture("mousedown", "1", "sleep", "0.1", "mousemove", str(x), "130",
                            "sleep", "0.2", "mouseup", "1", "mousemove", "700", "135")
                    assert changed(top_rows, shot(tab + "-drag"), rows) < 300, tab + " thumb drag"
                    assert ui("drawer state") == "focused"
                for probe in probes:
                    probe.unlink()
                print("PASS narrow keyboard and Apps scrollbar clicks and drags", flush=True)
            ui("tab ai")
            gesture("type", "--delay", "45", "dock-draft")
            box = (width-full+rail, height-250, width, height)
            if not preset:
                for n in range(2):
                    gesture("key", "--delay", "20",
                            *[k for i in range(8) for k in ("shift+Return", *([str(i+n)] * 8))])
                bottom = shot("draft-bottom")
                draft = (width-300, height-149, width-142, height-106)
                gesture("mousemove", str(width-20), str(height-136), "sleep", "0.1", "click", "1")
                assert changed(bottom, shot("draft-top"), draft) > 140, "AI editor track"
                gesture("mousedown", "1", "sleep", "0.1", "mousemove", str(width-20), str(height-85),
                        "sleep", "0.15", "mouseup", "1")
                assert changed(bottom, shot("draft-drag"), draft) < 100, "AI editor thumb"
                print("PASS AI draft scrollbar without moving the caret", flush=True)
                gesture("mousemove", str(width-160), str(height-135), "sleep", "0.2", "click", "4")
            before = shot("expanded")
            if not preset:
                moved = ImageChops.difference(bottom.crop(box), before.crop(box))
                assert sum(moved.convert("L").histogram()[50:]) > 200, "draft did not scroll"
            # The draft comparison below covers losing and reclaiming focus too.
            gesture("mousemove", "20", "20", "click", "1")
            wait(lambda: ipc("status")["client_keyboard_focus"], "background press releases drawer")
            wait(lambda: ui("drawer state") == "open", "draft remains open")
            ui("drawer focus")
            wait_initial_focus(app, ui, "explicit focus after outside press")
            ipc("overview")
            gesture("key", "Escape")
            assert ui("drawer state") == "focused", "overview cancellation lost the draft focus"
            ipc("overview")
            gesture("mousemove", str(width // 4), str(height // 2), "sleep", "0.12", "click", "1")
            wait(lambda: ipc("status")["client_keyboard_focus"] and ipc("focused")["id"] == first,
                 "overview selection returns keyboard to selected window")
            wait(lambda: ui("drawer state") == "open", "overview released drawer")
            ipc(f"focus-id {second}")
            ui("drawer focus")
            wait_initial_focus(app, ui, "restore draft after overview")
            print(f"PASS {profile} overview selection and cancel preserve keyboard routing", flush=True)
            gesture("mousemove", str(width- (83 if preset else 65)), str(32 if preset else 26), "click", "1")
            area(width-rail)
            snapped(width-rail)
            wait(lambda: ipc("status")["client_keyboard_focus"], "keyboard returned")
            gesture("mousemove", "20", "20", "click", "1")
            wait(lambda: ui("drawer state") == "open", "compact after outside press")
            assert ipc("status")["client_keyboard_focus"]
            area(width-rail)
            shot("folded")
            ui("tab ai")
            area(width-full)
            wait_initial_focus(app, ui, "tab expand")
            after = shot("restored")
            diff = ImageChops.difference(before.crop(box), after.crop(box))
            assert sum(diff.convert("L").histogram()[50:]) < 180, "composer changed"
            ipc("toggle-maximized")
            wait(lambda: geo() == (0, 0, width-full, height), "maximized")
            shot("max")
            gesture("key", "ctrl+Escape")
            area(width-rail)
            wait(lambda: geo() == (0, 0, width-rail, height), "compact maximized")
            shot("compact-max")
            if preset:
                ui("tab apps")
                wait_initial_focus(app, ui, "maximized Apps")
                gesture("type", "--delay", "50", "docklaunchprobe")
                time.sleep(0.45)
                gesture("key", "Return")
                wait(lambda: any(c["title"] == "dock-new" for c in clients()), "launch over maximized", 12)
                new_id = next(c["id"] for c in clients() if c["title"] == "dock-new")
                wait(lambda: ipc("status")["focused_id"] == new_id and ipc("status")["client_keyboard_focus"],
                     "new app receives keyboard")
                shot("launched")
                child_dir = Path("/proc") / (home / "dock.pid").read_text()
                parent = next(line for line in (child_dir / "status").read_text().splitlines()
                              if line.startswith("PPid:"))
                assert int(parent.split()[1]) == app.pid, "unexpected launch parent"
                ipc("close")
                wait(lambda: all(c["id"] != new_id for c in clients()), "launch probe closed")
                wait(lambda: not child_dir.exists(), "drawer must reap launched child", 5)
                assert app.poll() is None
                print("PASS launched child reaped while drawer stays alive", flush=True)
                entry.unlink()
                ipc(f"focus-id {second}")
                if geo() != (0, 0, width-full, height):
                    ipc("toggle-maximized")
                wait(lambda: geo() == (0, 0, width-full, height), "restore maximized probe")
                ui("tab ai")
                wait_initial_focus(app, ui, "return to expanded drawer")
                gesture("key", "ctrl+Escape")
                area(width-rail)
                print("PASS launch from Apps over maximized client", flush=True)
                gesture("mousemove", str(width-180), "688", "click", "1")
                wait(lambda: not ipc("status")["client_keyboard_focus"], "control keyboard")
                area(width-full)
                wait_initial_focus(app, ui, "notification tab focus")
                wait(lambda: geo() == (0, 0, width-full, height), "alerts inside expanded drawer")
                panel = shot("alerts").crop((width-full+rail, 120, width, 750))
                lo, hi = panel.convert("L").getextrema()
                assert hi - lo > 60
                gesture("key", "Escape")
                wait(lambda: ui("drawer state") == "open", "dock after alerts")
                area(width-rail)
                wait(lambda: ipc("status")["client_keyboard_focus"], "client focus after alerts")
            ui("drawer side left")
            wait(lambda: geo() == (rail, 0, width-rail, height), "left compact maximized")
            shot("left-max")
            ui("drawer close")
            area(width)
            # The overlay is centered and clamped to the nested output.
            # Compare card content only, excluding the scrollbar hover effect.
            ui("cheatsheet toggle")
            right, top = (width + min(width, 1360)) // 2, (height - 780) // 2
            scroll_x, end_y = str(right - 9), str(top + 737)
            cards = (width - right + 28, top + 97, right - 34, top + 740)
            wait(lambda: not ipc("status")["client_keyboard_focus"], "shortcut layer focus")
            # Focus can precede the first GPU buffer, especially with software rendering.
            def shortcut_visible():
                assert app.poll() is None, "drawer exited before displaying shortcuts"
                lo, hi = shot("keys-first").crop(cards).convert("L").getextrema()
                return hi - lo > 60
            wait(shortcut_visible, "shortcut cards visible", 10)
            with Image.open(screenshots / f"{profile}-keys-first.png") as image:
                first_page = image.convert("RGB")
            gesture("mousemove", scroll_x, end_y, "sleep", "0.1", "click", "1")
            last_page = shot("keys-last")
            assert changed(first_page, last_page, cards) > 1000, "shortcut track click"
            gesture("click", "--repeat", "5", "--delay", "50", "5", "key", "Up")
            assert changed(last_page, shot("keys-back"), cards) > 1000, "reverse overscroll with one arrow"
            gesture("key", "Down")
            assert changed(last_page, shot("keys-end"), cards) < 200, "end of shortcuts"
            gesture("mousedown", "1", "sleep", "0.12", "mousemove", scroll_x, str(top + 78),
                    "sleep", "0.2", "mouseup", "1", "mousemove", scroll_x, end_y)
            assert changed(first_page, shot("keys-drag"), cards) < 200, "thumb drag and release"
            print(f"PASS {profile} shortcut track, thumb drag, release and scroll bounds", flush=True)
            ui("cheatsheet toggle")
            time.sleep(0.25)
            ui("quit")
            app.wait(timeout=6)
            for client in (second, first):
                ipc(f"focus-id {client}")
                ipc("close")
                wait(lambda: all(c["id"] != client for c in clients()), "dock probe closed")
            state_path.unlink(missing_ok=True)
            print("PASS", profile, "compact, move, resize, overlap, tile, snap, draft, maximize", flush=True)

        if wants("gui-dock"):
            dock_test(1280, 800, 0, 120, 440)
        if wants("gui-dock-5k"):
            dock_test(5120, 2160, 2, 360, 1400)
            gesture("windowsize", host, "1280", "800", "mousemove", "640", "400")
        sample = home / "sample.png"
        calls = home / "translated"
        selected = home / "selection-read"
        capture = home / "cursor-capture"
        extractord = shutil.which("neuzot-extractord") or comp.with_name("extractord")
        extract = shutil.which("neuzot-extract") or comp.with_name("extract")
        if wants("gui-extractor") and Path(extractord).is_file() and Path(extract).is_file():
            # The popup pixel probe needs an uninterrupted light GTK backdrop.
            ipc("layout tile")
            start_accessibility()
            endpoint = home / "neuzot-text/extractor.sock"
            endpoint.parent.mkdir(mode=0o700)
            service = launch(extractord, endpoint, "--desktop", env=ax_env)
            wait(endpoint.is_socket, "text socket")
            probe, request = start_drawer(comp.with_name("neuzot-drawer"), "extract")
            def query(unit):
                return sp.run([extract, endpoint, unit], text=True,
                              capture_output=True, timeout=6)
            assert not query("selection").stdout
            gesture("key", "ctrl+space")
            time.sleep(0.5)
            assert not any(p.exists() for p in (calls, capture, selected))
            env = dict(ax_env, GTK_A11Y="atspi", GTK_MODULES="atk-bridge", GDK_BACKEND="wayland")
            editor = launch(sys.executable, "-c", """
import gi
gi.require_version("Gtk","3.0")
from gi.repository import Gtk, GLib
w=Gtk.Window(title="Extractor probe")
label=Gtk.Label(label="alpha bravo")
label.set_selectable(True)
label.set_markup('<span size="40000">alpha bravo</span>')
w.set_decorated(False); w.add(label); w.show_all()
w.present()
loop=GLib.MainLoop()
loop.run()
""", env=env)
            wait(lambda: len(clients()) == 1, "extractor test window")
            time.sleep(0.7)
            gesture("mousemove", "710", "400", "click", "1")
            wait(lambda: ipc("text-target selection") is None, "deselection")
            time.sleep(0.25)
            hit = ipc("text-target pointer")
            assert hit and hit["identity"]["window_id"] == str(clients()[0]["id"])
            result = query("word")
            print("Pointer check",hit,result.returncode,result.stderr,flush=True)
            assert result.stdout and json.loads(result.stdout)["content"]["text"] == "bravo"
            calls.unlink(missing_ok=True)
            gesture("key", "ctrl+shift+space")
            wait(calls.exists, "Shift word translation")
            assert calls.read_text().strip() == "bravo"
            def painted():
                sp.run(["grim", str(screenshots / "extract-word.png")], check=True)
                with Image.open(screenshots / "extract-word.png") as image:
                    return image.convert("L").getpixel((760, 430)) < 160
            wait(painted, "extractor popup painted")
            time.sleep(0.5)
            assert painted()
            gesture("key", "ctrl+space")
            time.sleep(0.6)
            assert calls.read_text().strip() == "bravo"
            assert not capture.exists() and not selected.exists()
            sp.run(["grim", str(screenshots / "extract-empty.png")], check=True)
            from PIL import ImageChops
            with Image.open(screenshots / "extract-word.png") as a, Image.open(screenshots / "extract-empty.png") as b:
                assert not ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox()
            request("translate popup-close")
            time.sleep(0.3)
            gesture("key", "ctrl+a")
            time.sleep(0.4)
            result = query("selection")
            print("Selection check",ipc("text-target selection"),result.returncode,result.stderr,flush=True)
            assert result.stdout and json.loads(result.stdout)["content"]["text"] == "alpha bravo"
            word = query("word")
            assert word.stdout and json.loads(word.stdout)["content"]["text"] == "bravo"
            calls.unlink()
            gesture("key", "ctrl+space")
            wait(calls.exists,"selection translation")
            assert calls.read_text().strip() == "alpha bravo"
            assert not capture.exists()
            # Exercise the real extractor and popup with a synthetic browser host.
            # The same word is translated once per context, independent of geometry.
            import socket
            request("translate popup-close")
            time.sleep(0.35)
            wait(lambda: ipc("text-target pointer") is not None, "return to test browser")
            popup_cfg = home / "config/rice-shell/translate_popup.json"
            previous = popup_cfg.read_bytes()
            popup_cfg.write_text(json.dumps({"mode":"deep"}))
            for cli in ("gemini", "agy"):
                (home / "extract-probes" / cli).write_text(
                    '#!/bin/sh\necho "$*" >> "$HOME/test-prompts"\ncase "$*" in *crime*) echo "범죄를 저지르다";; *) echo "커밋하다";; esac\n')
            prompts = home / "test-prompts"
            address = home / f"neuzot-browser-{editor.pid}.sock"
            def popup_pixels(name):
                path = screenshots / (name + ".png")
                sp.run(["grim", str(path)], check=True, timeout=4)
                with Image.open(path) as frame:
                    gray = frame.convert("L")
                # Exclude the compositor border and the full GTK selection row.
                return sum(sum(gray.crop(box).histogram()[:125])
                           for box in [(40, 40, 1240, 350), (40, 450, 1240, 760)])

            with socket.socket(socket.AF_UNIX) as host:
                host.bind(str(address))
                host.listen()
                host.settimeout(4)
                for index, (before, count) in enumerate([("git", 1), ("git", 1), ("crime", 2)]):
                    request("translate cursor")
                    with host.accept()[0] as conn:
                        conn.settimeout(3)
                        with conn.makefile("rb") as stream:
                            size = int.from_bytes(stream.read(4), "big")
                            msg = json.loads(stream.read(size))
                            assert msg["unit"] == "word"
                            point = msg["target"]["pointer"]["global"]
                            reply = json.dumps({"Ok": {"source":"browser", "text":"commit",
                                "metadata":{"role":"code", "language":"en", "code_language":"rust",
                                    "context":{"before":before, "after":"now"},
                                    "url":"https://not-forwarded.invalid/",
                                    "bounds":{**point, "width":index+2, "height":4}}}}).encode()
                            conn.sendall(len(reply).to_bytes(4, "big") + reply)
                    name = f"dom-cache-{index}"
                    wait(lambda: popup_pixels(name) > 25000, "DOM popup paint")
                    wait(lambda: prompts.exists() and prompts.read_text().count("웹 문맥(JSON)") >= count,
                         "context provider invocation")
                    time.sleep(0.35)
                    assert popup_pixels(name) > 25000
                    with Image.open(screenshots / (name + ".png")) as shot:
                        pixels = shot.convert("RGB").tobytes()
                        if index == 0:
                            first_result = pixels
                        else:
                            assert (first_result == pixels) == (index == 1), "cached result paint"
                    output = prompts.read_text()
                    assert output.count("웹 문맥(JSON)") == count and "not-forwarded" not in output
                    assert before in output and "rust" in output and "now" in output
                    request("translate popup-close")
                    wait(lambda: popup_pixels("dom-closed") < 1000, "popup closed")
            address.unlink()
            popup_cfg.write_bytes(previous)
            print("PASS DOM context and cache (3 requests, 2 provider calls)", flush=True)
            editor.terminate()
            wait(lambda: not clients(), "accessible client closed")

            # Exercise the actual v1 extractor with a client that has no AT-SPI
            # bridge. A second window shares the same Wayland connection.
            def wait_for_translation(name):
                wait(lambda: popup_pixels(name) > 25000, name + " painted")
                time.sleep(0.2)
                assert popup_pixels(name) > 25000

            # Exercise the Papago command path without network access.
            papago = home / ".local/share/rice-shell/papago"
            papago.mkdir(parents=True)
            node = home / "extract-probes/node"
            node.write_text('#!/bin/sh\n[ "$PWD" = "$HOME/.local/share/rice-shell/papago" ] || exit 1\n'
                            '[ "$1" = ./translate.js ] && [ "$2" = ko ] || exit 1\n'
                            'echo "$4" >> "$HOME/papago-text"\necho "테스트 번역"\n')
            node.chmod(0o755)
            translated = home / "papago-text"
            popup_cfg.write_text(json.dumps({"mode": "papago", "target": "ko"}))
            for count, backend in [(1, "wayland"), (2, "wayland"), (1, "x11")]:
                app_env = dict(os.environ, GDK_BACKEND=backend, NO_AT_BRIDGE="1")
                if backend == "x11":
                    app_env["DISPLAY"] = ipc("status")["xwayland_display"]
                fixture = launch(sys.executable, "-c", """
import sys, gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk
windows = []
for i in range(int(sys.argv[1])):
    win = Gtk.Window(title="Unregistered " + str(i))
    label = Gtk.Label()
    label.set_selectable(True)
    label.set_markup('<span size="30000">Hello amazing world ' + sys.argv[2] + str(i) + '</span>')
    win.set_decorated(False)
    win.add(label)
    win.show_all()
    windows.append(win)
Gtk.main()
""", str(count), "X" if backend == "x11" else "", env=app_env)
                # A newly mapped surface may still advertise a 1x1 placeholder.
                # Only aim at the label after the first tiled buffers arrive.
                def tiled():
                    windows = clients()
                    return len(windows) == count and all(
                        c["width"] > 400 and c["height"] > 600 and c["is_visible"] for c in windows)
                wait(tiled, "unregistered windows tiled")
                client = next(c for c in clients() if c["title"] == f"Unregistered {count-1}")
                ipc(f"focus-id {client['id']}")
                x, y = client["x"] + client["width"] // 2, client["y"] + client["height"] // 2
                gesture("mousemove", str(x), str(y), "click", "1")
                wait(lambda: (ipc("cursor")["x"], ipc("cursor")["y"]) == (x, y), "pointer over label")
                wait(lambda: ipc("cursor")["primary_revision"] is None, "clear initial selection")
                if backend == "wayland":
                    assert ipc("text-target pointer")["identity"]["pid"] == fixture.pid
                    assert "Unsupported" in query("word").stderr
                for marker in (calls, translated, capture, selected):
                    marker.unlink(missing_ok=True)
                if backend == "wayland" and count == 1:
                    # A connected browser can reject a restricted page even
                    # when the process has no AT-SPI registration.
                    blocked = home / f"neuzot-browser-{fixture.pid}.sock"
                    with socket.socket(socket.AF_UNIX) as native:
                        native.bind(str(blocked))
                        native.listen()
                        native.settimeout(4)
                        for reason in ("forbidden", "unsupported"):
                            request("translate cursor")
                            with native.accept()[0] as conn:
                                conn.settimeout(3)
                                with conn.makefile("rb") as stream:
                                    size = int.from_bytes(stream.read(4), "big")
                                    assert json.loads(stream.read(size))["unit"] == "word"
                                reply = json.dumps({"Err":reason}).encode()
                                conn.sendall(len(reply).to_bytes(4, "big") + reply)
                            time.sleep(0.45)
                            assert not any(p.exists() for p in (calls, translated, capture, selected))
                    blocked.unlink()
                    print("PASS browser refusal skips capture and translation", flush=True)
                gesture("key", "ctrl+a")
                wait(lambda: ipc("cursor")["primary_revision"] is not None, "fresh selection")
                assert (ipc("text-target selection") is None) == (count == 2 or backend == "x11")
                gesture("key", "ctrl+space")
                wait(lambda: translated.exists() and translated.stat().st_size,
                     f"{backend} PRIMARY translation ({count} windows)")
                suffix = "X0" if backend == "x11" else str(count-1)
                assert translated.read_text().strip() == f"Hello amazing world {suffix}"
                assert selected.exists() and not capture.exists() and not calls.exists()
                wait_for_translation(f"primary-{backend}-{count}")
                request("translate popup-close")
                wait(lambda: ipc("status")["client_keyboard_focus"], "return to selection owner")
                selected.unlink()
                translated.unlink()
                if backend == "wayland" and count == 1 and (home / ".local/share/rice-shell/rusto-models").exists():
                    wait(lambda: popup_pixels("primary-closed") < 1000, "selection popup closed")
                    gesture("click", "1")
                    wait(lambda: ipc("cursor")["primary_revision"] is None, "plain text before OCR")
                    gesture("key", "ctrl+shift+space")
                    wait(capture.exists, "unregistered pointer capture")
                    wait(lambda: translated.exists() and translated.stat().st_size, "unregistered pointer OCR", 12)
                    assert translated.read_text().strip() == "amazing"
                    assert capture.exists() and not selected.exists() and not calls.exists()
                    wait_for_translation("extract-ocr")
                    request("translate popup-close")
                    wait(lambda: ipc("status")["client_keyboard_focus"], "return after OCR")
                    print("PASS unregistered window OCR through v1", flush=True)
                fixture.terminate()
                wait(lambda: not clients(), "unregistered windows closed")
                wait(lambda: ipc("cursor")["primary_revision"] is None, "fixture PRIMARY released")
            popup_cfg.write_bytes(previous)
            print("PASS single and multi-window PRIMARY and XWayland through v1 and offline Papago", flush=True)
            request("quit")
            assert probe.wait(timeout=5) == 0
            service.terminate()
            wait(lambda: not clients(), "test client closed")
            gesture("mousemove", "640", "400")
            wait(lambda: ipc("cursor")["x"] == 640, "restore cursor")
            ax_env.clear()
            calls.unlink(missing_ok=True)
            ipc("layout floating")
            print("PASS extractor shortcuts and AT-SPI", flush=True)
        elif wants("gui-extractor"):
            print("SKIP gui-extractor requires neuzot-extractord and neuzot-extract", flush=True)

        if wants("gui-popup", "gui-ocr"):
            probe, request = start_drawer(comp.with_name("neuzot-drawer"), "cursor")
            def expect_no_selection():
                for marker in (calls, capture, selected):
                    marker.unlink(missing_ok=True)
                request("translate popup")
                time.sleep(0.55)
                assert not any(path.exists() for path in (calls, capture, selected)), "unexpected lookup"
                sp.run(["grim", str(screenshots / "no-selection.png")], check=True, timeout=4)
                print("PASS empty selection skips clipboard, capture and translation", flush=True)

            expect_no_selection()
            if wants("gui-ocr") and (home / ".local/share/rice-shell/rusto-models").exists():
                font = ImageFont.truetype(sp.check_output(["fc-match", "-f", "%{file}", "sans"], text=True), 34)
                import io
                selection = Path(os.environ["XDG_CONFIG_HOME"]) / "mango/current_wallpaper"
                selection.parent.mkdir(parents=True, exist_ok=True)
                # Capture the actual compositor output. The fixture and the display
                # are private, and the popup must calculate its own cursor crop.
                def ocr_wallpaper(text):
                    bitmap = Image.new("RGB", (1280, 800), "#0b0e14")
                    bitmap.paste("white", (0, 312, 1280, 488))
                    draw = ImageDraw.Draw(bitmap)
                    draw.text((640, 400), text, anchor="mm", font=font, fill="black")
                    bitmap.save(sample)
                    selection.write_text(str(sample) + "\n")
                    ipc("reload")
                    def ready():
                        data = sp.check_output(["grim", "-g", "600,380 80x40", "-"], timeout=4)
                        with Image.open(io.BytesIO(data)) as image:
                            lo, hi = image.convert("L").getextrema()
                            return hi > 200 and (lo < 60 if text else lo > 200)
                    wait(ready, "synthetic OCR wallpaper")
                ocr_wallpaper("Hello amazing world")
                def check_translation(cmd, expected, name):
                    calls.unlink(missing_ok=True)
                    request(cmd)
                    wait(lambda: calls.exists() and calls.stat().st_size, name)
                    actual = calls.read_text().strip()
                    print("Popup probe", name, repr(actual), flush=True)
                    assert actual == expected, (name, actual)
                    def rendered():
                        path = screenshots / (name + ".png")
                        sp.run(["grim", str(path)], check=True, timeout=4)
                        # Wait for the actual response, not the shorter loading label.
                        with Image.open(path) as image:
                            area = (673, 245, 725, 305) if name == "cursor-long" else (780, 500, 815, 542)
                            return image.convert("L").crop(area).getextrema()[1] > 150
                    wait(rendered, name + " result painted")
                check_translation("translate cursor", "amazing", "cursor-word")
                assert not selected.exists()
                request("translate popup")
                time.sleep(0.3)
                unchanged = screenshots / "cursor-preserved.png"
                sp.run(["grim", str(unchanged)], check=True, timeout=4)
                assert Image.open(unchanged).tobytes() == Image.open(screenshots / "cursor-word.png").tobytes()
                assert calls.read_text().strip() == "amazing" and not selected.exists()
                print("PASS empty selection preserves open popup", flush=True)
                # Switch target so this exercises a miss instead of the preceding cached word.
                popup_cfg = home / "config/rice-shell/translate_popup.json"
                previous = popup_cfg.read_bytes()
                popup_cfg.write_text(json.dumps({"target":"en"}))
                (home / "long").touch()
                check_translation("translate cursor", "amazing", "cursor-long")
                popup_cfg.write_bytes(previous)
                (home / "long").unlink()
                sp.run(["xdotool", "mousemove", "780", "335", "click", "5"],
                       env=dict(os.environ, DISPLAY=outer_display), check=True, timeout=4)
                from PIL import ImageChops
                before = Image.open(screenshots / "cursor-long.png").convert("RGB")
                def scrolled():
                    path = screenshots / "cursor-scroll.png"
                    sp.run(["grim", str(path)], check=True, timeout=4)
                    after = Image.open(path).convert("RGB")
                    diff = ImageChops.difference(before, after)
                    return diff.crop((670, 120, 735, 685)).getbbox() and not diff.crop((670, 25, 1000, 80)).getbbox()
                wait(scrolled, "popup scroll with fixed header")
                sp.run(["xdotool", "mousemove", "640", "400"],
                       env=dict(os.environ, DISPLAY=outer_display), check=True, timeout=4)
                request("translate popup-close")
                time.sleep(0.2)
                if shutil.which("wl-copy"):
                    owner = launch("wl-copy", "--primary", "--foreground", "Fresh selection")
                    wait(lambda: ipc("cursor").get("primary_revision") is not None, "primary offer")
                    capture.unlink(missing_ok=True)
                    # Exercise another language in the same popup process, without
                    # changing the selected text or the translation target.
                    popup_ui = popup_cfg.with_name("ui.json")
                    original_ui = popup_ui.read_bytes() if popup_ui.exists() else None
                    try:
                        popup_ui.write_text(json.dumps({"language": "en"}))
                        time.sleep(0.3)
                        check_translation("translate popup", "Fresh selection", "cursor-selection")
                    finally:
                        if original_ui is None:
                            popup_ui.unlink()
                        else:
                            popup_ui.write_bytes(original_ui)
                    assert selected.exists() and not capture.exists()
                    request("translate popup-close")
                    time.sleep(0.2)
                    selected.unlink()
                    sp.run(["xdotool", "click", "1"], env=dict(os.environ, DISPLAY=outer_display),
                           check=True, timeout=3)
                    wait(lambda: ipc("cursor")["primary_revision"] is None, "selection cleared")
                    expect_no_selection()
                    owner.terminate()
                    owner.wait(timeout=3)
                    print("PASS current PRIMARY takes precedence only while active", flush=True)
                ocr_wallpaper("")
                calls.unlink(missing_ok=True)
                capture.unlink(missing_ok=True)
                request("translate cursor")
                wait(capture.exists, "blank capture")
                time.sleep(1)
                assert not calls.exists() and not selected.exists()
                sp.run(["grim", str(screenshots / "cursor-blank.png")], check=True, timeout=4)
                selection.unlink()
                ipc("reload")
                print("PASS word and blank OCR with cached models via private Wayland capture", flush=True)
            elif wants("gui-ocr"):
                print("SKIP gui-ocr requires cached OCR models", flush=True)
            sample.unlink(missing_ok=True)
            capture.unlink(missing_ok=True)
            request("translate cursor")
            wait(capture.exists, "cursor capture")
            assert not selected.exists()
            time.sleep(0.7)
            sp.run(["grim", str(screenshots / "cursor-error.png")], check=True, timeout=4)
            request("quit")
            assert probe.wait(timeout=5) == 0
            assert not (home / "cursor.sock").exists()
            (home / ".config/neuzot/mouse.json").unlink()
            print("PASS popup without drawer or dial bypasses stale selection", flush=True)

        # All files, prompts and input belong to the private nested session.
        from PIL import ImageChops
        def localized_frame(name, language, modal=None, background=None):
            path = screenshots / f"{name}-{language}.png"
            def capture():
                sp.run(["grim", str(path)], check=True, timeout=5)
                if background is not None:
                    with Image.open(path) as frame:
                        diff = ImageChops.difference(background, frame.convert("RGB"))
                        return sum(diff.crop(osd_rect).convert("L").histogram()[45:]) > 250
                if name == "shortcuts":
                    # Focus can precede the first buffer. Check the left-hand
                    # shortcut cards away from both the title and the drawer.
                    with Image.open(path) as frame:
                        cards = frame.crop((24, 140, 620, 520)).convert("L").histogram()
                        return sum(cards[:125]) > 10000 and sum(cards[180:]) > 500
                if modal is None:
                    return True
                assert modal.poll() is None, f"{name} exited before first frame"
                # A newly mapped modal can still be a solid background while
                # its first GPU pipeline is being built. Wait for its labels.
                with Image.open(path) as frame:
                    x, y = frame.width // 2, frame.height // 2
                    center = frame.crop((x - 345, y - 245, x + 345, y + 245))
                    return sum(center.convert("L").histogram()[166:]) > 500
            wait(capture, f"{name} {language} first frame")
            if language == "en":
                with Image.open(screenshots / f"{name}-ko.png") as ko, Image.open(path) as en:
                    diff = ImageChops.difference(ko.convert("L"), en.convert("L"))
                    if background is not None:
                        diff = diff.crop(osd_rect)
                    assert sum(diff.histogram()[55:]) > 100, f"unchanged {name} labels"
                    if name == "shortcuts":
                        # The title alone must not pass if the XDG bindings are missing.
                        assert sum(diff.crop((20, 120, 1260, 700)).histogram()[55:]) > 500

        if wants("gui-dialogs", "gui-mouse"):
            config_home = home / "language-config"
            preference = config_home / "rice-shell/ui.json"
            preference.parent.mkdir(parents=True)
            modal_env = dict(os.environ, XDG_CONFIG_HOME=str(config_home), WGPU_BACKEND="vulkan")
        if wants("gui-dialogs"):
            fixture = home / "language-fixture"
            fixture.mkdir()
            (fixture / "notes.md").write_text("Test")
            for language in ("ko", "en"):
                preference.write_text(json.dumps({"language": language}))
                for name, args in [
                    ("portal", ["gui-picker", "--mode", "save", "--start-dir", str(fixture),
                                "--default-name", "notes.md"]),
                    ("polkit", ["gui-prompt"]),
                ]:
                    output = home / f"{name}-{language}.out"
                    modal = launch(comp.with_name("neuzot-" + name), *args, "--out", str(output),
                                   env=modal_env)
                    localized_frame(name, language, modal)
                    gesture("key", "Escape")
                    assert modal.wait(timeout=6) == 1 and not output.exists(), name
                    time.sleep(0.15)
            print("PASS localized file picker and authentication prompt cancellation", flush=True)
        if wants("gui-mouse"):
            mouse = comp.with_name("neuzot-mouse-settings")
            settings = launch(str(mouse))
            wait(lambda: any(c["title"] == "느좃마우스 설정" for c in clients()), "mouse settings")
            time.sleep(0.5)
            sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "mouse.png")], check=True)
            settings.terminate()
            settings.wait(timeout=4)
            wait(lambda: not clients(), "mouse settings closed")
            preference.write_text(json.dumps({"language": "en"}))
            settings = launch(str(mouse), env=modal_env)
            wait(lambda: any(c["title"] == "Neuzot Mouse Settings" for c in clients()), "English settings")
            time.sleep(0.5)
            sp.run(["grim", str(screenshots / "mouse-en.png")], check=True)
            settings.terminate()
            settings.wait(timeout=4)
            wait(lambda: not clients(), "English mouse settings closed")
            dial = launch(str(comp.with_name("neuzot-mouse")), "--preview")
            time.sleep(1.5)
            assert dial.poll() is None
            sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "dial.png")], check=True)
            # Preview sends Show immediately, before Wayland configure. Check submission.
            assert dial.wait(timeout=7) == 0
            dial = launch(str(comp.with_name("neuzot-mouse")), "--preview", env=modal_env)
            time.sleep(1.5)
            assert dial.poll() is None
            sp.run(["grim", str(screenshots / "dial-en.png")], check=True)
            assert dial.wait(timeout=7) == 0
            print("PASS mouse settings and dial preview", flush=True)

        if wants("gui-compositor", "gui-sidebar-5k"):
            monitor = ipc("monitors")["monitors"][0]
            w, h = monitor["width"], monitor["height"]
            backdrop = Image.new("RGB", (w, h), "red")
            backdrop.paste("blue", (0, h // 2, w, h))
            selection = Path(os.environ["XDG_CONFIG_HOME"]) / "mango/current_wallpaper"
            selection.parent.mkdir(parents=True, exist_ok=True)
            image = Path.home() / "split.png"
            backdrop.save(image)
            selection.write_text(str(image) + "\n")

            import io

            def sample(y):
                data = sp.check_output(["grim", "-g", f"32,{y} 32x32", "-"], timeout=4)
                return Image.open(io.BytesIO(data)).convert("RGB").getpixel((16, 16))

            wait(lambda: sample(32)[0] > 180, "native wallpaper loaded")
        if wants("gui-compositor"):
            image.write_bytes(b"broken")
            wait(lambda: max(sample(32)) < 60, "solid fallback after malformed image")
            backdrop.save(image)
            ipc("reload")
            wait(lambda: sample(32)[0] > 180, "wallpaper recovery")
            print("PASS native wallpaper, corrupt file fallback and reload", flush=True)
            for blur in (False, True):
                config = Path(os.environ["XDG_CONFIG_HOME"]) / "neuzot" / "comp.json"
                config.parent.mkdir(parents=True, exist_ok=True)
                config.write_text(json.dumps({"blur_enabled": blur}))
                ipc("reload")
                time.sleep(0.4)
                top, bottom = sample(32), sample(h - 64)
                print("capture", blur, top, bottom, flush=True)
                assert (
                    top[0] > 180 and bottom[2] > 180 and top[2] < 70 and bottom[0] < 70
                )
            sp.run(
                ["grim", "-c", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "pointer.png")],
                check=True, timeout=4,
            )
            print("PASS layer-shell, blur on/off, region capture", flush=True)
            config = Path(os.environ["XDG_CONFIG_HOME"]) / "neuzot" / "comp.json"
            config.parent.mkdir(parents=True, exist_ok=True)
            config.write_text(json.dumps({"default_layout": "scroller"}))
            ipc("reload")
            assert ipc("status")["layout"] == "scroller"
            config.write_text("{")
            ipc("reload")
            assert ipc("status")["layout"] == "scroller"
            config.write_text("{}")
            ipc("reload")
            assert ipc("status")["layout"] == "floating"
            print("PASS valid and interrupted config reload", flush=True)

        if wants("gui-dashboard", "gui-search", "gui-ai", "gui-memo", "gui-files"):
            gesture("search", "--onlyvisible", "--name", ".", "windowfocus")
            # The combined run exercises the default dark drawer. Use the
            # narrowest saved width and the light palette in the focused run.
            if scope == "gui-files":
                layout = Path(os.environ["XDG_STATE_HOME"]) / "rice-shell/drawer.state"
                layout.parent.mkdir(parents=True, exist_ok=True)
                layout.write_text("20 360 0 light none right\n")
            daemon, ui = start_drawer(comp.with_name("neuzot-drawer"), "codex")
            ui("drawer close")
            ui("tab ai")
            wait_initial_focus(daemon, ui, "AI model focus")
            time.sleep(0.75)
            if ax_env:
                def desktop(*args):
                    result = sp.run(["agent-desktop", *args], env=ax_env, capture_output=True, text=True, timeout=8)
                    assert result.returncode == 0, (result.stdout, result.stderr)
                    return json.loads(result.stdout)["data"]

                def snapshot(tag):
                    data = desktop("snapshot", "--app", "neuzot-drawer")
                    (Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"{tag}.json").write_text(json.dumps(data, ensure_ascii=False))
                    def walk(node):
                        yield node
                        for child in node.get("children", []):
                            yield from walk(child)
                    return {(n.get("name") or n.get("value")): n for n in walk(data["tree"])
                            if n.get("role") != "scrollarea"}

                if wants("gui-dashboard", "gui-search"):
                    initial = snapshot("initial")
                    assert "selected" in initial["AI"]["states"]
                    assert "disabled" in initial["메시지 전송"]["states"]
                    desktop("click", initial["사이드바 열기"]["ref_id"])
                    time.sleep(0.4)
                    opened = snapshot("opened")
                    for tree in (initial, opened):
                        side = tree["드로어 위치 전환"]
                        assert side["role"] == "button" and "Click" in side["available_actions"]
                    assert "사이드바 열기" not in opened
                    assert "일시 정지 · Sample track" in opened
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-media.png")],
                           check=True, timeout=4)
                    assert "사이드바 접기" not in opened and "모양 설정" not in opened
                if wants("gui-dashboard"):
                    desktop("click", opened["에이전트 대시보드 열기"]["ref_id"])
                    pref = Path.home() / "ai-config/rice-shell/ui.json"
                    pref.parent.mkdir(parents=True, exist_ok=True)
                    original_pref = json.loads(pref.read_text()) if pref.exists() else {}
                    for lang, close, quota in (("ko", "대시보드 닫기", "5시간 잔여 80%"),
                                               ("en", "Close dashboard", "5h left 80%"),
                                               ("ko", "대시보드 닫기", "5시간 잔여 80%")):
                        pref.write_text(json.dumps({**original_pref, "language": lang}))
                        tag = "dashboard-" + lang
                        wait(lambda: quota in snapshot(tag), tag)
                        info = snapshot(tag)
                        assert "Codex test-model-1" in info and "Git —" in info
                        assert "메시지 입력" not in info and "Message input" not in info
                        time.sleep(0.3)
                        sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"{tag}.png")],
                               check=True, timeout=4)
                    # Build two local branches with a shared ancestor and no network.
                    repo = Path.home() / "git"
                    repo.mkdir()
                    def git(*args):
                        return sp.check_output(["git", "--git-dir", str(repo), *args], input="",
                                               text=True, timeout=4).strip()
                    git("init", "--bare", "--quiet")
                    tree = git("mktree")
                    def commit(*parents):
                        return git("-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                                   "commit-tree", tree, *parents, "-m", "fixture")
                    root = commit()
                    for ref in ("remotes/origin/ruukr", "remotes/neuzot/main", "heads/ruukr"):
                        git("update-ref", "refs/" + ref, root)
                    git("update-ref", "refs/heads/proj/neuzot", commit("-p", root))
                    wait(lambda: "Git 2 커밋" in snapshot("dashboard-git"), "Git refresh", 12)
                    info = snapshot("dashboard-git")
                    assert "홈 1 · ↑0 미푸시" in info and "Neuzot 2 · ↑1 미푸시" in info
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "dashboard-git.png")],
                           check=True, timeout=4)
                    desktop("click", info[close]["ref_id"])
                    wait(lambda: "메시지 입력" in snapshot("dashboard-return"), "return to composer")
                    print("PASS dashboard ko/en, missing Git, branch counts, model and quota", flush=True)
                if wants("gui-search"):
                    desktop("click", snapshot("before-sidebar-menu")["메뉴"]["ref_id"])
                    time.sleep(0.4)
                    menu = snapshot("sidebar-menu")
                    assert "Omni-Locus 열기" not in opened and "Omni-Locus 열기" in menu
                    assert "창 전체 보기" not in initial and "창 전체 보기" not in opened
                    assert "창 전체 보기" in menu and "모양 설정" in menu
                    desktop("click", menu["사이드바 접기"]["ref_id"])
                    time.sleep(0.4)
                    assert "사이드바 열기" in snapshot("closed")
                    ui("tab apps")
                    gesture("type", "--delay", "50", "nzlive")
                    entry = Path.home() / ".local/share/applications/nzlive.desktop"
                    entry.parent.mkdir(parents=True, exist_ok=True)
                    for title in ("nzlive Alpha", "nzlive Beta"):
                        entry.write_text(f"[Desktop Entry]\nType=Application\nName={title}\nExec=/bin/true\n")
                        wait(lambda: title in snapshot("apps-live"), title)
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "apps-live.png")],
                           check=True, timeout=4)
                    entry.unlink()
                    wait(lambda: "nzlive Beta" not in snapshot("apps-removed"), "remove live app")
                    ui("drawer close")
                    wait(lambda: ui("drawer state") == "closed", "close filtered Apps")
                    ui("drawer open")
                    wait_initial_focus(daemon, ui, "reopen filtered Apps")
                    wait(lambda: snapshot("apps-resumed").get("앱 검색", {}).get("value") == "nzlive",
                         "recover app search")
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "apps-resumed.png")],
                           check=True, timeout=4)
                    apps_ui = Path.home() / "ai-config/rice-shell/ui.json"
                    apps_ui.parent.mkdir(parents=True, exist_ok=True)
                    settings = json.loads(apps_ui.read_text()) if apps_ui.exists() else {}
                    for lang, field, clear in (("en", "Search apps", "Clear app search"),
                                               ("ko", "앱 검색", "앱 검색어 지우기")):
                        apps_ui.write_text(json.dumps({**settings, "language": lang}))
                        tag = "apps-filtered-" + lang
                        wait(lambda: clear in snapshot(tag), f"{lang} app search controls")
                        controls = snapshot(tag)
                        assert controls[field]["value"] == "nzlive"
                        assert controls[clear]["role"] == "button"
                        sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"{tag}.png")],
                               check=True, timeout=4)
                    desktop("click", snapshot("apps-before-sidebar")["사이드바 열기"]["ref_id"])
                    wait(lambda: "사이드바 열기" not in snapshot("apps-sidebar"), "show sidebar with filter")
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "apps-sidebar.png")],
                           check=True, timeout=4)
                    gesture("key", "Escape")
                    wait(lambda: not snapshot("apps-cleared")["앱 검색"].get("value"), "clear app search")
                    assert "사이드바 열기" not in snapshot("apps-cleared")
                    assert ui("drawer state") == "focused"
                    gesture("key", "ctrl+z")
                    wait(lambda: snapshot("apps-undo")["앱 검색"].get("value") == "nzlive", "undo clear")
                    gesture("key", "Escape")
                    wait(lambda: not snapshot("apps-cleared-again")["앱 검색"].get("value"), "clear again")
                    gesture("key", "Escape")
                    wait(lambda: "사이드바 열기" in snapshot("apps-sidebar-closed"), "fold sidebar after search")
                    gesture("key", "ctrl+z")
                    wait(lambda: "앱 검색어 지우기" in snapshot("apps-after-sidebar"), "undo after fold")
                    desktop("click", snapshot("apps-clear-button")["앱 검색어 지우기"]["ref_id"])
                    wait(lambda: not snapshot("apps-click-cleared")["앱 검색"].get("value"), "clear button")
                    assert "앱 검색어 지우기" not in snapshot("apps-click-cleared")
                    ui("tab system")
                    wait(lambda: "모양" in snapshot("system-appearance"), "appearance settings")
                    gesture("type", "--delay", "50", "hidden")
                    gesture("key", "ctrl+f")
                    wait(lambda: "키보드 검색" in snapshot("shortcuts-empty"), "focus keyboard search")
                    assert not snapshot("shortcuts-empty")["키보드 검색"].get("value")
                    gesture("type", "--delay", "50", "ctrl")
                    wait(lambda: snapshot("shortcuts")["키보드 검색"].get("value") == "ctrl", "filter shortcuts")
                    for lang, field in (("en", "Search keyboard"), ("ko", "키보드 검색")):
                        apps_ui.write_text(json.dumps({**settings, "language": lang}))
                        tag = "keyboard-filtered-" + lang
                        wait(lambda: snapshot(tag).get(field, {}).get("value") == "ctrl",
                             f"preserve shortcut filter in {lang}")
                        sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"{tag}.png")],
                               check=True, timeout=4)
                    desktop("click", snapshot("shortcuts")["모양"]["ref_id"])
                    wait(lambda: "키보드 검색" not in snapshot("shortcuts-hidden"), "hide keyboard search")
                    gesture("type", "--delay", "50", "ignored")
                    ui("tab keyboard")
                    wait(lambda: snapshot("shortcuts-resumed").get("키보드 검색", {}).get("value") == "ctrl",
                         "preserve shortcuts across settings")
                    gesture("key", "Escape")
                    wait(lambda: not snapshot("shortcuts-cleared")["키보드 검색"].get("value"), "clear shortcuts")
                    assert ui("drawer state") == "focused"
                    gesture("key", "ctrl+z")
                    wait(lambda: snapshot("shortcuts-undo")["키보드 검색"].get("value") == "ctrl",
                         "undo shortcut clear")
                    print("PASS isolated keyboard search, Ctrl+F, Escape and undo", flush=True)
                    ui("tab ai")
                    time.sleep(0.35)
                    gesture("type", "--delay", "50", "/rev")
                    gesture("key", "Escape")
                    wait(lambda: snapshot("ai-slash").get("메시지 입력", {}).get("value") == "/rev",
                         "dismiss command palette without losing text")
                    assert ui("drawer state") == "focused"
                    gesture("key", "--delay", "80", "ctrl+a", "ctrl+Tab", "ctrl+shift+Tab", "BackSpace")
                    wait(lambda: not snapshot("ai-selection")["메시지 입력"].get("value"),
                         "restore text selection after tab cycling")
                    print("PASS live Apps install, rename and removal", flush=True)
                    print("PASS localized search resume, Escape before sidebar, clear, undo and AI draft selection", flush=True)
            elif scope == "gui":
                print("SKIP gui-dashboard requires agent-desktop", flush=True)
                print("SKIP gui-search requires agent-desktop", flush=True)
                print("SKIP gui-memo requires agent-desktop", flush=True)
                print("SKIP gui-files requires agent-desktop", flush=True)
            if wants("gui-ai"):
                gesture("mousemove", "1020", "700", "sleep", "0.15", "click", "1")
                gesture("type", "--delay", "40", "unsent-draft")
                # Choose Codex, then a model and workspace-write without sending the draft.
                for jump, row, shot in [(["Left"], 3, "ai-codex"), ([], 1, "ai-model"),
                                        (["Right"], 0, "ai-write"), (["Right"], 0, "ai-read")]:
                    gesture("key", "--delay", "60", "ctrl+m", *jump, *(["Down"] * row))
                    time.sleep(0.25)
                    if shot != "ai-read":
                        sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"{shot}-menu.png")],
                               check=True, timeout=4)
                    gesture("key", "Return")
                    time.sleep(0.25)
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"{shot}.png")],
                           check=True, timeout=4)
                    if ax_env:
                        controls = snapshot(shot)
                        assert controls["메시지 입력"]["value"] == "unsent-draft"
                        if shot in ("ai-write", "ai-read"):
                            assert "모델 · test-model-0" in controls
                            switch = controls["작업공간 쓰기"]
                            assert switch["role"] == "switch"
                            assert ("checked" in switch.get("states", [])) == (shot == "ai-write")
                gesture("mousemove", "1050", "770", "sleep", "0.3")
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "model-button-hover.png")],
                       check=True, timeout=4)
                # Click each trigger and switch directly to its neighbor with a menu open.
                for x, name in [(900, "provider"), (1050, "model"), (1240, "skills")]:
                    gesture("mousemove", str(x), "770", "sleep", "0.12", "click", "1")
                    time.sleep(0.3)
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"dropdown-{name}.png")],
                           check=True, timeout=4)
                if ax_env:
                    assert "probe" in snapshot("skills")
                gesture("key", "Escape")
                cfg = Path.home() / "ai-config/rice-shell/config.json"
                ai = json.loads(cfg.read_text())["ai"]
                assert ai["backend"] == "codex" and ai["codex_model"] == "test-model-0", ai
                gesture("key", "--delay", "75", "ctrl+m", "Left", "Down", "Return")
                time.sleep(0.6)
                gesture("key", "ctrl+m")
                time.sleep(0.3)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "agy-models.png")],
                       check=True, timeout=4)
                if ax_env:
                    models = snapshot("agy")
                    assert {k for k, v in models.items() if v["role"] == "menuitem"} == {"Probe", "Only"}
                    print("PASS AT-SPI sidebar, editor, permission switch, Skills and models", flush=True)
                else:
                    print("SKIP AI menu accessibility checks require agent-desktop", flush=True)
                print("PASS AI Chat Codex model selection", flush=True)
            if ax_env and wants("gui-memo"):
                if wants("gui-ai"):
                    gesture("key", "Escape")
                screenshots = Path(os.environ["NEUZOT_SMOKE_DIR"])
                ui("tab apps")
                wait(lambda: "앱 검색" in snapshot("memo-apps"), "app search for memo")
                gesture("key", "ctrl+a", "BackSpace")
                gesture("type", "--delay", "35", "neuzot-memo")
                wait(lambda: "느좃 메모장" in snapshot("memo-launcher"), "installed memo desktop entry")
                desktop("click", snapshot("memo-launcher")["느좃 메모장"]["ref_id"])
                wait(lambda: "새 메모" in snapshot("memo-initial"), "open memo from Apps")

                notes = Path(memo_env["NEUZOT_MEMO_DIR"])
                first = "Field notes"
                body = "Look for saffron"
                second = "Shopping list"
                for title, detail in [(first, body), (second, "Rice")]:
                    desktop("click", snapshot("memo-new")["새 메모"]["ref_id"])
                    wait(lambda: "메모 내용" in snapshot("memo-blank"), "new memo editor")
                    gesture("type", "--delay", "30", title)
                    gesture("key", "Return")
                    gesture("type", "--delay", "30", detail)
                    content = title + "\n" + detail
                    wait(lambda: any(p.read_text() == content for p in notes.glob("*.md")),
                         "portable multiline memo on disk")
                    gesture("key", "Escape")
                    wait(lambda: title in snapshot("memo-saved"), "return to saved memo in list")

                assert len(list(notes.glob("*.md"))) == 2
                gesture("type", "--delay", "40", "saffron")
                def filtered():
                    listing = snapshot("memo-filtered")
                    return (listing.get("메모 검색", {}).get("value") == "saffron"
                            and first in listing and second not in listing)
                wait(filtered, "find first memo by its body")
                sp.run(["grim", str(screenshots / "memo-list-ko.png")], check=True, timeout=4)
                desktop("click", snapshot("memo-filtered")[first]["ref_id"])
                content = first + "\n" + body
                wait(lambda: snapshot("memo-opened").get("메모 내용", {}).get("value") == content,
                     "selected memo matches file")
                prefs = Path(memo_env["XDG_CONFIG_HOME"]) / "rice-shell/ui.json"
                prefs.parent.mkdir(parents=True, exist_ok=True)
                previous = json.loads(prefs.read_text()) if prefs.exists() else {}
                prefs.write_text(json.dumps({**previous, "language": "en"}))
                wait(lambda: snapshot("memo-en").get("Memo text", {}).get("value") == content,
                     "switch memo language while editing")
                sp.run(["grim", str(screenshots / "memo-editor-en.png")], check=True, timeout=4)

                ui("quit")
                assert daemon.wait(timeout=5) == 0
                prefs.write_text(json.dumps(previous))
                daemon = launch(comp.with_name("neuzot-drawer"), env=memo_env)
                wait(lambda: Path(memo_env["NEUZOT_DRAWER_SOCK"]).is_socket(), "restarted drawer")
                sp.run([comp.with_name("neuzot-memo")], env=memo_env, check=True, timeout=5)
                wait_initial_focus(daemon, ui, "reopen memo from command")
                def both_restored():
                    listing = snapshot("memo-restarted")
                    return first in listing and second in listing
                wait(both_restored, "restore both notes from Markdown")
                desktop("click", snapshot("memo-restarted")[second]["ref_id"])
                wait(lambda: snapshot("memo-restored").get("메모 내용", {}).get("value") == second + "\nRice",
                     "reopen second memo after restarting drawer")
                # A disconnected sync folder must not discard a draft when the daemon is replaced.
                saved_library = notes.with_suffix(".away")
                notes.rename(saved_library)
                notes.write_text("offline")
                gesture("key", "ctrl+n")
                wait(lambda: not snapshot("memo-offline-new").get("메모 내용", {"value": "missing"}).get("value"),
                     "new offline draft")
                gesture("type", "--delay", "35", "Offline draft")
                wait(lambda: "다시 시도" in snapshot("memo-offline-error"), "show failed autosave")
                refused = sp.run([comp.with_name("neuzot-drawer"), "ipc", "quit"], env=memo_env,
                                 capture_output=True, text=True, timeout=5)
                assert refused.returncode != 0 and daemon.poll() is None
                notes.unlink()
                saved_library.rename(notes)
                gesture("key", "ctrl+s")
                wait(lambda: any(p.read_text() == "Offline draft" for p in notes.glob("*.md")),
                     "retry without losing draft")
                print("PASS drawer memo launcher, search, multiline autosave and reopen", flush=True)
            if ax_env and wants("gui-files"):
                # Everything, including the trash and the Store database, lives
                # under this Xvfb run's private HOME. The probes never open an app.
                library = home / "00-Documents"
                library.mkdir()
                (library / "Projects").mkdir()
                note = library / "Notes & plans.txt"
                note.write_text("Keep this file\n")
                (library / ".hidden").write_text("dotfile")
                (library / "여행 일정과 준비물 · 버스 및 열차 예약 내역.md").write_text("서울\n")
                for i in range(28):
                    (library / f"report-{i:02}.csv").write_text("sample,42\n")

                def files_tree(key, tag="files-latest"):
                    return key in snapshot(tag)

                def files_click(key):
                    wait(lambda: files_tree(key), "file control " + key)
                    desktop("click", snapshot("files-click")[key]["ref_id"])

                def files_shot(name):
                    time.sleep(0.32)
                    sp.run(["grim", str(screenshots / (name + ".png"))], check=True, timeout=5)
                    snapshot(name)

                def files_type(value):
                    gesture("type", "--delay", "32", value)

                ui("tab ai")
                wait(lambda: files_tree("메시지 입력"), "file attachment draft")
                gesture("key", "ctrl+a", "BackSpace")
                files_type("draft for files")
                ui("tab apps")
                wait(lambda: files_tree("앱 검색"), "apps before files")
                gesture("key", "ctrl+Tab")
                wait(lambda: files_tree("00-Documents"), "cycle from Apps into Files")
                files_click("열기 · 00-Documents")
                wait(lambda: files_tree(note.name), "browse a local directory")
                assert ".hidden" not in snapshot("files-no-hidden")
                gesture("key", "ctrl+h")
                wait(lambda: files_tree(".hidden"), "toggle hidden files")
                files_shot("files-local-ko")
                files_click(note.name)
                wait(lambda: "selected" in snapshot("files-selected")[note.name]["states"],
                     "a single click selects without launching")
                assert not (home / "files-open").exists()
                # Real pointer events on the first selected directory row.
                gesture("mousemove", "1040", "265", "click", "--repeat", "2", "--delay", "95", "1")
                wait(lambda: files_tree("빈 폴더입니다"), "double-click opens folder")
                gesture("key", "BackSpace")
                wait(lambda: files_tree(".hidden"), "backspace returns to parent without a search")
                gesture("key", "ctrl+h")
                wait(lambda: not files_tree(".hidden"), "hide dotfiles")
                gesture("key", "Next")
                wait(lambda: not files_tree("Projects"), "keyboard scroll through local entries")
                gesture("key", "Prior")
                wait(lambda: files_tree("Projects"), "return to start of directory")
                files_type("notes")
                wait(lambda: "Projects" not in snapshot("files-filter") and files_tree(note.name),
                     "filter case-insensitively")
                files_click("열기")
                wait(lambda: (home / "files-open").exists() and (home / "files-open").read_text() == str(note),
                     "default opener receives exactly one absolute path")
                fail_actions = home / "files-fail"
                fail_actions.touch()
                files_click("열기")
                wait(lambda: files_tree("파일을 열 수 없습니다"), "default application failed after launch")
                files_click("경로 복사")
                wait(lambda: files_tree("경로를 복사할 수 없습니다"), "clipboard publish failed")
                fail_actions.unlink()
                files_click("경로 복사")
                wait(lambda: files_tree("경로를 복사했습니다"), "clipboard published")
                assert sp.check_output(["wl-paste", "--no-newline"], text=True, timeout=3) == str(note)
                files_click("터미널에서 열기")
                wait(lambda: (home / "files-cwd").exists() and (home / "files-cwd").read_text().strip() == str(library),
                     "new PTY starts in file's directory")
                wait(lambda: files_tree("터미널 화면"), "show new terminal")
                gesture("key", "ctrl+shift+Tab")
                wait(lambda: snapshot("files-back").get("파일 검색", {}).get("value") == "notes",
                     "return from terminal without losing search")
                files_click("AI에 첨부")
                wait(lambda: "첨부 제거 · " + note.name in snapshot("files-attachment"), "attach file to AI")
                assert snapshot("files-draft")["메시지 입력"]["value"] == "draft for files"
                files_shot("files-attached")
                ui("tab files")
                wait(lambda: files_tree(note.name), "return from AI")
                gesture("key", "Escape")
                wait(lambda: files_tree("Projects"), "clear file search")
                # An external change must show up on refresh, with its native
                # name preserved even though the editor uses replacement text.
                raw_name = library / os.fsdecode(b"raw-\xff.dat")
                raw_name.write_bytes(b"raw")
                gesture("key", "F5")
                wait(lambda: files_tree("raw-\ufffd.dat"), "refresh after an external change")
                files_type("raw-")
                wait(lambda: snapshot("files-raw").get("파일 검색", {}).get("value") == "raw-"
                     and files_tree("raw-\ufffd.dat"), "filter a non-UTF-8 filename")
                gesture("key", "F2")
                wait(lambda: files_tree("이름"), "edit the display name")
                gesture("key", "Return")
                wait(lambda: files_tree("파일 검색"), "unchanged rename returns to search")
                assert raw_name.read_bytes() == b"raw" and not (library / "raw-\ufffd.dat").exists()
                gesture("key", "Escape")
                wait(lambda: files_tree("Projects"), "clear raw filename filter")
                gesture("key", "ctrl+shift+n")
                wait(lambda: files_tree("이름"), "create folder editor")
                files_type("work")
                gesture("key", "Return")
                folder = library / "work"
                wait(lambda: folder.is_dir() and files_tree("work"), "create folder")
                gesture("key", "Return")
                wait(lambda: files_tree("빈 폴더입니다"), "enter new empty folder")
                gesture("key", "ctrl+n")
                wait(lambda: files_tree("이름"), "new file editor")
                files_type("first.txt")
                gesture("key", "Return")
                first = folder / "first.txt"
                wait(lambda: first.exists() and files_tree(first.name), "create file")
                (folder / "taken.txt").write_text("original")
                gesture("key", "F2")
                wait(lambda: files_tree("이름"), "rename editor")
                files_type("taken.txt")
                gesture("key", "Return")
                wait(lambda: files_tree("이미 있는 이름입니다"), "reject overwrite")
                assert first.exists() and (folder / "taken.txt").read_text() == "original"
                assert snapshot("files-duplicate")["이름"]["value"] == "taken.txt"
                files_shot("files-conflict")
                gesture("key", "ctrl+a")
                files_type("renamed.txt")
                gesture("key", "Return")
                changed = folder / "renamed.txt"
                wait(lambda: changed.exists() and not first.exists() and files_tree(changed.name), "retry rename")
                gesture("key", "Delete")
                wait(lambda: files_tree("휴지통으로 이동 · renamed.txt"), "confirm before moving to trash")
                assert "이 파일을 휴지통으로 옮길까요? · renamed.txt" in snapshot("files-trash-target")
                files_shot("files-trash")
                gesture("key", "Escape")
                wait(lambda: files_tree(changed.name), "cancel trash")
                assert changed.exists()
                files_click("휴지통으로 이동")
                fail_actions.touch()
                files_click("휴지통으로 이동 · renamed.txt")
                wait(lambda: files_tree("휴지통으로 옮길 수 없습니다"), "trash offline")
                assert changed.exists()
                fail_actions.unlink()
                files_click("휴지통으로 이동 · renamed.txt")
                wait(lambda: not changed.exists() and files_tree("taken.txt"), "trash confirmed item only")
                assert (home / ".local/share/Trash/files/renamed.txt").exists()
                gesture("key", "alt+Up")
                wait(lambda: files_tree("work"), "go up")
                files_click("저장소")
                wait(lambda: files_tree("저장소에 연결할 수 없습니다"), "Store offline")
                files_shot("files-offline")
                store = comp.with_name("neuzot-store")
                sp.run([store, "space", "create", "FilesLab", "Test browsing"], env=ax_env, check=True, timeout=5)
                sp.run([store, "ingest", folder, "--space", "FilesLab"], env=ax_env, check=True, timeout=5)
                archive = home / "Archive"
                archive.mkdir()
                for i in range(205):
                    (archive / f"item-{i:03}.log").write_text("entry\n")
                sp.run([store, "space", "create", "Archive"], env=ax_env, check=True, timeout=5)
                sp.run([store, "ingest", archive, "--space", "Archive"], env=ax_env, check=True, timeout=12)
                server_store = launch(store, "serve", env=ax_env)
                sp.run(["gdbus", "wait", "--session", "--timeout", "5", "org.neuzot.Store"], env=ax_env, check=True)
                files_click("다시 시도")
                wait(lambda: files_tree("FilesLab"), "retry Store connection")
                files_click("열기 · Archive")
                files_click("더 보기")
                def archive_loaded():
                    nodes = snapshot("files-archive")
                    return ("더 보기" not in nodes and "불러오는 중…" not in nodes and
                            any(name and name.startswith("item-") for name in nodes))
                wait(archive_loaded, "expand a space with over 200 objects")
                files_type("item-204")
                wait(lambda: files_tree("item-204.log"), "filter all loaded objects")
                gesture("key", "alt+Up")
                files_click("열기 · FilesLab")
                wait(lambda: files_tree("taken.txt"), "list objects in selected Space")
                assert "이름 변경" not in snapshot("files-object")
                assert "Inbox" in sp.check_output(["gdbus", "call", "--session", "--dest", "org.neuzot.Store",
                    "--object-path", "/org/neuzot/Store", "--method", "org.neuzot.Store.GetActiveSpace"],
                    env=ax_env, text=True, timeout=5)
                files_shot("files-store")
                gesture("key", "ctrl+shift+c")
                wait(lambda: files_tree("경로를 복사했습니다"), "copy the object's real backing path")
                assert sp.check_output(["wl-paste", "--no-newline"], text=True, timeout=3) == str(folder / "taken.txt")
                files_type("taken")
                wait(lambda: snapshot("files-query").get("객체 검색", {}).get("value") == "taken",
                     "Store search")
                gesture("key", "Tab")
                wait(lambda: files_tree("Projects"), "return to local location")
                files_type("notes")
                gesture("key", "Tab")
                wait(lambda: snapshot("files-resumed").get("객체 검색", {}).get("value") == "taken"
                     and files_tree("taken.txt"), "Store remembers space and filter")
                gesture("key", "Tab")
                wait(lambda: files_tree(note.name), "local search still points to the note")
                # Other suites can leave the workspace sidebar expanded.
                if "사이드바 열기" in snapshot("files-before-sidebar"):
                    files_click("사이드바 열기")
                wait(lambda: files_tree("작업공간"), "workspace sidebar is expanded")
                prefs = home / "ai-config/rice-shell/ui.json"
                prefs.parent.mkdir(parents=True, exist_ok=True)
                previous = json.loads(prefs.read_text()) if prefs.exists() else {}
                prefs.write_text(json.dumps({**previous, "language": "en"}))
                wait(lambda: snapshot("files-en").get("Search files", {}).get("value") == "notes", "English filter")
                assert "Workspaces" in snapshot("files-sidebar-en")
                files_shot("files-narrow-en")
                gesture("key", "F2")
                wait(lambda: snapshot("files-edit-en").get("Name", {}).get("value") == note.name,
                     "English rename editor keeps the original name")
                files_shot("files-edit-en")
                gesture("key", "Escape")
                wait(lambda: snapshot("files-cancel-en").get("Search files", {}).get("value") == "notes",
                     "cancel inline rename without losing search")
                gesture("key", "Escape")
                wait(lambda: files_tree("Projects"), "clear filter before paging")
                gesture("key", "Next", "Next", "Next", "Next")
                wait(lambda: files_tree("여행 일정과 준비물 · 버스 및 열차 예약 내역.md"), "Korean file in English UI")
                files_shot("files-long-en")
                prefs.write_text(json.dumps(previous))
                wait(lambda: files_tree("파일 검색"), "restore Korean")
                files_click("홈")
                wait(lambda: files_tree("00-Documents"), "return home")
                server_store.terminate()
                server_store.wait(timeout=8)
                print("PASS Files local changes, trash, quick actions, Store recovery and drafts", flush=True)
            ui("quit")
            assert daemon.wait(timeout=5) == 0

        def point_at(client_id):
            c = next(c for c in clients() if c["id"] == client_id)
            gesture("mousemove", str(c["x"] + c["width"] // 2),
                    str(c["y"] + c["height"] // 2))
            def hit():
                target = ipc(f"dial-target {time.time_ns()}")
                return isinstance(target, dict) and target.get("id") == client_id
            wait(hit, "pointer dial target")

        if wants("gui-compositor"):
            for n in range(1, 10):
                ipc(f"ws {n}")
                assert ipc("status")["workspace"] == n
            ipc("ws 1")
        if wants("gui-compositor", "gui-sidebar", "gui-sidebar-5k", "gui-locus", "gui-osd"):
            a = window("alpha", "wayland")
            b = window("beta", "wayland")
        if wants("gui-compositor"):
            ipc("overview")
            time.sleep(0.3)
            from PIL import ImageGrab
            ImageGrab.grab(xdisplay=outer_display).save(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "overview.png")
            gesture("key", "Escape")
            time.sleep(0.15)
            assert len(clients()) == 2
            # Neither a background target nor a focused non-browser may receive keys.
            ipc(f"focus-id {b}")
            for target in (a, b, "focused"):
                result = sp.check_output([comp, "ipc", "browser", str(target), "open-tab"],
                                         text=True, timeout=4).strip()
                assert result == "blocked", (target, result)
            assert ipc("focused")["id"] == b and len(clients()) == 2
            for mode in ("center_tile", "tile", "scroller"):
                ipc("layout " + mode)
                assert ipc("status")["layout"] == mode
            def columns():
                return {c["id"]: (c["x"], c["width"]) for c in clients()}
            wait(lambda: columns()[a][0] < 0, "scroller reveals second column")
            right = columns()
            ipc(f"focus-id {a}")
            left = columns()
            assert left[a][0] > right[a][0], (left, right)
            wait(lambda: columns()[a][1] == columns()[b][1], "scroller widths")
            ipc("focus-dir right")
            wait(lambda: columns()[a][0] == right[a][0], "scroll back to second column")
            column_width = columns()[b][1]
            rejected = sp.run([comp, "ipc", "resize-focused", "height", "50"],
                              capture_output=True, text=True, timeout=5)
            assert rejected.returncode != 0 and "size unchanged" in rejected.stderr, rejected
            ipc("resize-focused width -40")
            wait(lambda: columns()[b][1] == column_width-40 and columns()[a][1] == column_width,
                 "independent scroller width")
            ipc("resize-focused width 40")
            wait(lambda: columns()[b][1] == column_width, "restore scroller width")
            ipc("layout next")
            ipc("layout tile")
            ipc(f"focus-id {a}")
            point_at(b)
            assert ipc("text-target pointer")["identity"]["window_id"] == str(b)
            assert ipc("focused")["id"] == a
            print("PASS text target independent of keyboard focus", flush=True)
            pressed = time.time_ns()
            point_at(a)
            assert ipc(f"dial-target {pressed}")["id"] == b
            assert ipc("focused")["id"] == a
            assert ipc(f"dial-focus {b}") == "ok"
            assert ipc("focused")["id"] == b
            ipc(f"focus-id {a}")
            ipc(f"map-drop {b} 2 end")
            assert ipc("focused")["id"] == a
            ipc(f"map-drop {b} 1 {a}")
            assert clients()[0]["id"] == b
            ipc(f"map-drop {b} 1 {a}")
            assert clients()[0]["id"] == a
            ipc("move-tile right")
            assert clients()[1]["id"] == a and ipc("focused")["id"] == a
            ipc("move-tile left")
            assert clients()[0]["id"] == a
            ipc("focus-dir right")
            assert ipc("focused")["id"] == b
            ipc(f"focus-id {a}")
            assert ipc("focused")["id"] == a
            ipc("focus next")
            assert ipc("focused")["id"] == b
            ipc("focus prev")
            assert ipc("focused")["id"] == a
            for feature in ("floating", "maximized", "fullscreen"):
                for value in (True, False):
                    ipc("toggle-" + feature)
                    assert ipc("focused")["is_" + feature] == value
            ipc(f"move-id {a} 2")
            ipc("ws 2")
            assert ipc("focused")["id"] == a
            ipc("ws 1")
            assert ipc("focused")["id"] == b
            ipc("ws prev-used")
            assert ipc("status")["workspace"] == 2
            ipc("move-ws next")
            assert ipc("status")["workspace"] == 3 and ipc("focused")["id"] == a
            ipc("ws next-used")
            assert ipc("status")["workspace"] == 1
            ipc("reload")
            print("PASS Wayland, layouts, workspaces, focus and toggles", flush=True)
            wait(lambda: ipc("status")["x11_display"], "XWayland")
            os.environ["DISPLAY"] = ipc("status")["x11_display"]
            x = window("legacy", "x11")
            ipc(f"focus-id {x}")
            ipc("close")
            wait(lambda: all(c["id"] != x for c in clients()), "X11 close")
            print("PASS XWayland", flush=True)
        elif wants("gui-sidebar", "gui-sidebar-5k", "gui-locus", "gui-osd"):
            # Recreate the layout the full compositor checks leave behind.
            ipc("layout tile")
            ipc(f"map-drop {a} 3 end")
            ipc(f"focus-id {b}")

        drawer = comp.with_name("neuzot-drawer")
        if wants("gui-sidebar-5k"):
            # Resize only the compositor's own X11 window on the private Xvfb.
            # The host display and the regular 440px fixture stay untouched.
            from PIL import ImageChops
            original = ipc("monitors")["monitors"][0]
            window_id = sp.check_output(
                ["xdotool", "getwindowfocus"], env=input_env, text=True, timeout=3
            ).strip()

            def resize_output(width, height):
                gesture("windowsize", window_id, str(width), str(height))
                def ready():
                    m = ipc("monitors")["monitors"][0]
                    return (m["width"], m["height"]) == (width, height)
                wait(ready, f"nested output {width}x{height}")

            wide_state = Path.home() / "wide-state/rice-shell/drawer.state"
            wide_state.parent.mkdir(parents=True, exist_ok=True)
            wide_state.write_text("32.00 1000 2 basic_dark none left\n")
            wide = None
            try:
                resize_output(5120, 2160)
                # Real notification service on a fresh private bus. No desktop delivery.
                bus = launch("dbus-daemon", "--session", "--nofork", "--print-address=1",
                             stdout=sp.PIPE, text=True)
                address = bus.stdout.readline().strip()
                assert address.startswith("unix:")
                marker_env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=address)
                notify = comp.with_name("neuzot-notify")
                service = launch(notify, env=marker_env)
                sp.run(["gdbus", "wait", "--session", "--timeout", "5", "org.freedesktop.Notifications"],
                       env=marker_env, check=True)
                sp.run([notify, "dnd", "on"], env=marker_env, check=True, timeout=4)
                entries = Path.home() / ".local/share/applications"
                entries.mkdir(parents=True, exist_ok=True)
                ids = {c["title"]: c["app_id"] for c in clients()}
                assert ids["alpha"] and ids["beta"] and ids["alpha"] != ids["beta"], ids
                for title, icon in [("alpha", "256x256/apps/kitty.png"),
                                    ("beta", "64x64/apps/firefox-devedition.png")]:
                    path = Path("/usr/share/icons/hicolor") / icon
                    if not path.exists():
                        path = Path.home() / (title + ".png")
                        Image.new("RGB", (32, 32), "#2486ed").save(path)
                    (entries / f"probe-{title}.desktop").write_text(
                        f"[Desktop Entry]\nType=Application\nName=Probe {title}\nExec=true\n"
                        f"Icon={path}\nStartupWMClass={ids[title]}\n")
                for app_name, summary in [("캘린더", "디자인 리뷰 회의가 곧 시작됩니다"),
                                          ("메신저", "새로운 메시지"), ("Firefox", "다운로드 완료")]:
                    sp.run(["gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications",
                            "--object-path", "/org/freedesktop/Notifications", "--method",
                            "org.freedesktop.Notifications.Notify", app_name, "0", "", summary, "Private body",
                            "[]", "{'desktop-entry': <'probe-beta'>}", "0"],
                           env=marker_env, check=True, timeout=5)
                wide, wide_ui = start_drawer(drawer, "wide")
                wide_ui("tab ai")
                wait_initial_focus(wide, wide_ui, "wide drawer focus", timeout=24)
                time.sleep(1)
                gesture("mousemove", "600", "400")

                def wide_shot(name, offset=0):
                    time.sleep(0.85)
                    path = screenshots / f"sidebar-wide-{name}.png"
                    sp.run(["grim", str(path)], check=True, timeout=10)
                    with Image.open(path) as frame:
                        assert frame.size == (5120, 2160), frame.size
                        return frame.crop((offset, 86, offset + 360, 435)).convert("RGB")

                def check_shared_background(name):
                    with Image.open(screenshots / f"sidebar-wide-{name}.png") as frame:
                        # Empty spans on both sides of the divider, above and below the wallpaper split.
                        for y in (447, 1480):
                            rail = frame.crop((180, y, 244, y + 32)).convert("RGB")
                            body = frame.crop((510, y, 574, y + 32)).convert("RGB")
                            diff = ImageChops.difference(rail, body)
                            assert max(hi for _, hi in diff.getextrema()) <= 6, (name, y, diff.getextrema())

                idle = wide_shot("map")
                # The active row has a uniform tint up to the first icon, without a bar.
                row_luma = idle.convert("L")
                lo, hi = row_luma.crop((23, 55, 35, 77)).getextrema()
                assert hi - lo < 8, "active workspace has a left bar"
                assert lo > row_luma.getpixel((30, 166)) + 5, "missing active row tint"
                # The focused beta marker has a notification at its upper right.
                def badge_pixels(frame):
                    return sum(1 for r, g, b in rgb_pixels(frame.crop((99, 26, 120, 47)))
                               if r > 170 and r - g > 55 and r - b > 55)
                assert badge_pixels(idle) > 5, "missing notification dot"
                assert not badge_pixels(idle.crop((0, 201, 360, 349))), "badge on unrelated app"
                assert any(b > r + 40 for r, g, b in rgb_pixels(idle.crop((61, 48, 99, 86)))), "app icon"
                check_shared_background("map")
                with Image.open(screenshots / "sidebar-wide-map.png") as frame:
                    # Inspect the composer at native scale, including its selector row.
                    composer = frame.crop((360, 1810, 1400, 2160)).convert("RGB")
                    composer.save(screenshots / "sidebar-wide-composer.png")
                    # The strip above the empty composer should have no shortcut labels.
                    strip = composer.crop((30, 60, 1010, 112))
                    assert max(hi - lo for lo, hi in strip.getextrema()) < 50, "shortcut row"
                    for start, end in [(130, 185), (215, 260), (295, 325)]:
                        band = composer.crop((0, start, composer.width, end))
                        assert max(hi - lo for lo, hi in band.getextrema()) > 50, (start, end)
                gesture("mousemove", "80", "152")
                hovered = wide_shot("hover")
                assert ImageChops.difference(idle, hovered).getbbox(), "wide minimap hover"
                # The unfocused icon has no idle rim. Hover changes the local
                # backdrop while the focused icon keeps its ring and badge.
                gesture("mousemove", "80", "353")
                over_app = wide_shot("icon-hover")
                hover_luma = over_app.convert("L")
                lo, hi = idle.crop((105, 262, 128, 272)).convert("L").getextrema()
                assert hi - lo < 8, "unfocused marker has a border"
                assert hover_luma.getpixel((105, 267)) > hover_luma.getpixel((134, 267)) + 3
                assert badge_pixels(over_app) > 5
                # The seven vacant slots share the same pitch on both axes.
                for frame in (idle, hovered):
                    for row in range(3):
                        for col in range(3):
                            if col == 0 and row != 1:
                                continue
                            cx, cy = 80 + 100 * col, 66 + 100 * row
                            patch = frame.crop((cx - 8, cy - 8, cx + 8, cy + 8)).convert("L")
                            lo, hi = patch.getextrema()
                            assert hi - lo > 10, (row, col, lo, hi)
                gesture("mousemove", "600", "400")
                wide_ui("drawer unfocus")
                wait(lambda: wide_ui("drawer state") == "open", "release wide drawer focus")
                wide_shot("unfocused")
                check_shared_background("unfocused")
                gesture("mousemove", "180", "1045", "click", "1")
                wait_initial_focus(wide, wide_ui, "notification history in System", timeout=18)
                wide_shot("view-all")
                with Image.open(screenshots / "sidebar-wide-view-all.png") as frame:
                    lo, hi = frame.crop((2100, 750, 3000, 1400)).convert("L").getextrema()
                    assert hi - lo <= 60, "unexpected floating control center"
                assert ipc("status")["workarea"] == [1400, 0, 3720, 2160]
                wide_ui("control close")
                wait(lambda: wide_ui("drawer state") == "open", "restore unfocused drawer")
                wide_shot("dismissed")
                gesture("mousemove", "600", "400")
                sp.run([notify, "clear"], env=marker_env, check=True, timeout=4)
                wait(lambda: not badge_pixels(wide_shot("cleared")), "cleared marker", timeout=12)
                with Image.open(screenshots / "sidebar-wide-unfocused.png") as populated, Image.open(screenshots / "sidebar-wide-cleared.png") as empty:
                    # The bell stays in place after clearing. Only the preview disappears.
                    bell = (28, 662, 76, 712)
                    preview = (32, 728, 326, 800)
                    def contrast(frame, box):
                        lo, hi = frame.crop(box).convert("L").getextrema()
                        return hi - lo
                    assert min(contrast(frame, bell) for frame in (populated, empty)) > 40
                    assert contrast(populated, preview) > 60 and contrast(empty, preview) < 30
                # Keep the rail on the inner edge of the right-anchored 1400px drawer.
                wide_settings = Path.home() / "wide-config/rice-shell/ui.json"
                wide_settings.parent.mkdir(parents=True, exist_ok=True)
                wide_settings.write_text(json.dumps({"language": "en"}))
                wide_ui("drawer side right")
                wide_ui("tab apps")
                wait_initial_focus(wide, wide_ui, "right drawer focus", timeout=12)
                assert wide_ui("drawer side") == "right"
                gesture("type", "--delay", "60", "probe")
                for tab in ("apps", "files", "keyboard"):
                    if tab == "files":
                        wide_ui("tab files")
                        time.sleep(0.35)
                    if tab == "keyboard":
                        wide_ui("tab keyboard")
                        time.sleep(0.35)
                        gesture("type", "--delay", "60", "ctrl")
                    rail = wide_shot("right-" + tab, 5120 - 1400)
                    red, _, blue = rail.crop((61, 48, 99, 86)).split()
                    assert ImageChops.subtract(blue, red).getextrema()[1] > 40, (tab, "right minimap")
                print("PASS 5120x2160 right drawer with app and shortcut searches", flush=True)
                service.terminate()
                wide_ui("quit")
                assert wide.wait(timeout=8) == 0
                print("PASS 5120x2160 sidebar minimap and hover", flush=True)
            finally:
                # Release the 1400px reservation before shrinking the output on test failure.
                if wide is not None and wide.poll() is None:
                    wide.terminate()
                    wide.wait(timeout=8)
                resize_output(original["width"], original["height"])

        if wants("gui-sidebar", "gui-locus", "gui-terminal", "gui-osd"):
            # Keep the fixture independent of the host's GTK font preferences.
            # Locus scales its entire centered surface with the drawer font.
            picker_font = 20
            drawer_state = Path(os.environ["XDG_STATE_HOME"]) / "rice-shell/drawer.state"
            drawer_state.parent.mkdir(parents=True, exist_ok=True)
            drawer_state.write_text(f"{picker_font} 440 0 default none right\n")
            daemon, ui = start_drawer(drawer)
            ui("drawer close")

            ui_config = Path(os.environ["XDG_CONFIG_HOME"]) / "rice-shell/ui.json"
            if wants("gui-sidebar"):
                ui("tab ai")
                wait_initial_focus(daemon, ui, "AI draft focus")
                monitor = ipc("monitors")["monitors"][0]
                previous_side = ui("drawer side")
                ui("drawer side left")
                time.sleep(0.3)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-before.png")],
                       check=True, timeout=4)
                # The drawer must keep its reserved space even without the sidebar.
                area = ipc("status")["workarea"]
                assert area[0] > 0, area
                ui("control open")
                wait_initial_focus(daemon, ui, "control inside focused drawer")
                time.sleep(0.6)
                sp.run(["grim", str(screenshots / "drawer-with-control.png")], check=True, timeout=5)
                assert ipc("status")["workarea"] == area
                ui("control close")
                wait_initial_focus(daemon, ui, "restore drawer focus after control")
                assert ipc("status")["workarea"] == area
                print("PASS control preserves drawer without sidebar", flush=True)
                gesture("mousemove", "28", "28", "click", "1")
                time.sleep(0.35)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-map.png")],
                       check=True, timeout=4)
                # Move the sole marker on row 3 before the first marker on row 1.
                def row_ids(tag):
                    return [c["id"] for c in clients() if c["workspace"] == tag]
                assert row_ids(3) == [a] and row_ids(1)[0] == b
                gesture("mousemove", "27", "135", "sleep", "0.15", "mousedown", "1",
                        "sleep", "0.1", "mousemove", "27", "69", "sleep", "0.25")
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-insert.png")],
                       check=True, timeout=4)
                with Image.open(screenshots / "sidebar-insert.png") as preview:
                    # Two markers should now sit together at the start of the first row.
                    for x in (27, 60):
                        lo, hi = preview.crop((x - 12, 56, x + 12, 82)).convert("L").getextrema()
                        assert hi - lo > 40, (x, lo, hi)
                gesture("mouseup", "1")
                wait(lambda: row_ids(1)[:2] == [a, b], "sidebar insert before anchor")
                time.sleep(0.4)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-placed.png")],
                       check=True, timeout=4)
                ipc(f"map-drop {a} 3 end")
                wait(lambda: row_ids(3) == [a], "restore workspace order")
                print("PASS sidebar minimap cross-workspace drag", flush=True)
                # Compare each tab's controls with the same reduced content width.
                for tab in ("translate", "apps", "files", "system", "term", "ai"):
                    ui(f"tab {tab}")
                    time.sleep(0.35)
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"sidebar-{tab}.png")],
                           check=True, timeout=4)
                    if tab == "system":
                        def hub_click(x, y):
                            gesture("mousemove", str(x), str(y), "sleep", "0.12", "click", "1")

                        gemini, agy, claude, codex = 305, 377, 450, 522

                        def hub_selection(name, chat, deep, language="ko"):
                            # Sample the button fills away from text, edges and hover.
                            gesture("mousemove", "510", "520")
                            path = screenshots / f"sidebar-keyhub{name}.png"
                            def selected():
                                sp.run(["grim", str(path)], check=True, timeout=4)
                                with Image.open(path) as shot:
                                    gray = shot.convert("L")
                                    buttons = [(245, "ko"), (345, "en")]
                                    if not all((gray.getpixel((x, 173)) > 145) == (lang == language)
                                               for x, lang in buttons):
                                        return False
                                    return all((gray.getpixel((x, y - 10)) > 145) == (y == chosen)
                                               for x, chosen in [(145, chat), (245, deep)]
                                               for y in (gemini, agy, claude, codex))
                            wait(selected, f"keyhub selection {chat}, {deep}")

                        def switch_language(language):
                            hub_click(380 if language == "en" else 280, 173)
                            wait(lambda: ui_config.exists() and
                                 json.loads(ui_config.read_text()).get("language") == language,
                                 f"saved display language {language}")
                            hub_selection(f"-{language}", gemini, gemini, language)

                        hub_click(395, 129)
                        time.sleep(0.45)
                        sp.run(["grim", str(screenshots / "sidebar-control.png")], check=True, timeout=5)
                        assert ipc("status")["workarea"] == area
                        hub_click(342, 129)
                        hub_selection("", gemini, gemini)
                        login = home / "drawer-hub.sock.login"
                        assert not login.exists()
                        hub_click(380, codex)
                        wait(lambda: login.exists() and login.stat().st_size, "mock Codex login")
                        args = login.read_text().splitlines()
                        assert args == ["--title", "Codex OAuth Login", "-e", "codex", "login"], args
                        hub_click(180, codex)
                        hub_click(280, agy)
                        hub_selection("-selected", codex, agy)
                        hub_click(180, gemini)
                        hub_click(280, gemini)
                        hub_selection("-restored", gemini, gemini)
                        print("PASS keyhub mock login, chat and deep translation", flush=True)

                        def keyring_status():
                            data = sp.check_output([drawer.with_name("neuzot-keyhub"), "api", "status"],
                                                   env=hub_env, timeout=5)
                            assert b"fixture-" not in data
                            return json.loads(data)

                        def configured():
                            return keyring_status()["configured"]

                        def hub_dialog():
                            return any(c["app_id"] == "zenity" for c in clients())

                        def focused_dialog():
                            return ipc("status")["client_keyboard_focus"] and any(
                                c["app_id"] == "zenity" and c["is_focused"] for c in clients())

                        assert configured() == ["codex"]
                        hub_click(380, gemini - 35)
                        wait(focused_dialog, "masked API key dialog with keyboard focus")
                        gesture("key", "Escape")
                        wait(lambda: not hub_dialog(), "cancel API key entry")
                        assert configured() == ["codex"]
                        time.sleep(0.3)
                        hub_click(393, codex - 35)
                        wait(focused_dialog, "confirm API key deletion with keyboard focus")
                        gesture("key", "Escape")
                        wait(lambda: not hub_dialog(), "cancel API key deletion")
                        assert configured() == ["codex"]
                        print("PASS KeyHub masked input and cancelled deletion", flush=True)
                        switch_language("en")
                        sp.run(["gdbus", "call", "--session", "--dest", "org.freedesktop.secrets",
                                "--object-path", "/org/freedesktop/secrets", "--method",
                                "org.freedesktop.Secret.Service.Lock",
                                "['/org/freedesktop/secrets/collection/login']"],
                               env=hub_env, timeout=4, check=True, stdout=sp.DEVNULL)
                        assert keyring_status() == {"locked": True, "configured": []}
                        hub_click(390, 212)
                        time.sleep(0.35)
                        sp.run(["grim", str(screenshots / "sidebar-keyhub-locked.png")], check=True, timeout=4)
                        hub_click(315, 212)
                        wait(focused_dialog, "keyring unlock prompt with keyboard focus")
                        gesture("type", "--delay", "30", "fixture-password")
                        gesture("key", "Return")
                        wait(lambda: not hub_dialog() and configured() == ["codex"], "KeyHub unlock")
                        print("PASS KeyHub lock, private prompt and unlock", flush=True)
                        time.sleep(0.3)
                        hub_click(380, gemini - 35)
                        wait(focused_dialog, "English API key dialog")
                        gesture("type", "--delay", "25", "drawerfixture909")
                        gesture("key", "Return")
                        wait(lambda: not hub_dialog() and configured() == ["codex", "gemini"],
                             "save a synthetic API key")
                        time.sleep(0.3)
                        assert not any("drawerfixture909" in f.read_text() for f in
                                       (home / "config/rice-shell").glob("*.json"))
                        sp.run(["grim", str(screenshots / "sidebar-keyhub-saved.png")], check=True, timeout=4)
                        print("PASS KeyHub masked entry saves only to the private vault", flush=True)
                        for page in ("ai", "translate", "apps", "files", "term"):
                            ui(f"tab {page}")
                            time.sleep(0.35)
                            sp.run(["grim", str(screenshots / f"sidebar-{page}-en.png")],
                                   check=True, timeout=4)
                        ui("tab system")
                        time.sleep(0.35)
                        hub_click(342, 129)
                        hub_selection("-return", gemini, gemini, "en")
                        switch_language("ko")
                        # Compare the title, away from the selected buttons and clock.
                        with Image.open(screenshots / "sidebar-keyhub-en.png") as en, \
                             Image.open(screenshots / "sidebar-keyhub-ko.png") as ko:
                            title = (130, 200, 300, 226)
                            diff = ImageChops.difference(en.crop(title).convert("L"),
                                                         ko.crop(title).convert("L"))
                            assert sum(diff.histogram()[50:]) > 50, "unchanged KeyHub title"
                        print("PASS Korean and English display language, tab switch and save", flush=True)
                # Capture the scramble animation after the initial 1.5-second hold.
                time.sleep(1.55)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "ai-welcome-animation.png")],
                       check=True, timeout=4)
                ui("theme light")
                time.sleep(0.4)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-light.png")],
                       check=True, timeout=4)
                gesture("key", "--delay", "60", "ctrl+m", "Left")
                time.sleep(0.3)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-light-provider.png")],
                       check=True, timeout=4)
                gesture("key", "Escape")
                # The first Escape must leave the sidebar and its menu accessible.
                gesture("mousemove", "96", "29", "sleep", "0.15", "click", "1")
                time.sleep(0.3)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-light-menu.png")],
                       check=True, timeout=4)
                # The settings entry now opens the existing System appearance tab.
                gesture("mousemove", "132", "132", "click", "1")
                time.sleep(0.45)
                sp.run(["grim", str(screenshots / "sidebar-appearance.png")], check=True, timeout=4)
                ui("tab ai")
                ui("theme default")
                # Switching the outer anchor must keep the sidebar left of the body.
                ui("drawer side right")
                time.sleep(0.35)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-right-anchor.png")],
                       check=True, timeout=4)
                ui("drawer side left")
                time.sleep(0.35)
                ui("drawer focus")
                wait(lambda: ui("drawer state") == "focused", "drawer focus before draft")
                gesture("type", "sidebar-draft")
                time.sleep(0.25)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "sidebar-draft.png")],
                       check=True, timeout=4)
                gesture("key", "ctrl+a", "BackSpace", "Escape")
                ui("drawer side " + previous_side)
                ui("drawer focus")
                wait(lambda: ui("drawer state") == "focused", "drawer focus before workspace shortcut")
                original = ipc("status")["workspace"]
                other = 9 if original != 9 else 8
                gesture("key", f"alt+{other}")
                wait(lambda: ipc("status")["workspace"] == other, "sidebar workspace switch")
                gesture("key", f"alt+{original}")
                wait(lambda: ipc("status")["workspace"] == original, "sidebar workspace return")
                gesture("type", "unsent-draft")
                gesture("key", "ctrl+Tab", "ctrl+shift+Tab")
                for tab in ("translate", "apps", "files", "system", "term"):
                    ui(f"tab {tab}")
                    time.sleep(0.35)
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / f"drawer-{tab}.png")],
                           check=True, timeout=4)
                    if tab == "translate":
                        gesture("type", "Translation draft")
                        time.sleep(0.25)
                        sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "translate-draft.png")],
                               check=True, timeout=4)
                        gesture("key", "ctrl+Tab", "ctrl+shift+Tab")
                        time.sleep(0.35)
                        sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "translate-return.png")],
                               check=True, timeout=4)
                ui("tab ai")
                time.sleep(0.25)
                sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "ai-draft.png")],
                       check=True, timeout=4)
                ui("drawer close")
                wait(lambda: ui("drawer state") == "closed", "draft drawer closed")

            if wants("gui-locus"):
                ui("drawer smart-toggle")
                wait(lambda: ui("drawer state") == "focused", "drawer focus")
                ui("drawer smart-toggle")
                wait(lambda: ui("drawer state") == "open", "release drawer focus")
                assert ipc("focused")["id"] == b
                monitor = ipc("monitors")["monitors"][0]
                scale = picker_font / 13
                # Close is centered 35px from the right and 27px below the top
                # of the 780x520 logical layout, before applying the font scale.
                close_x = round(monitor["width"] / 2 + (780 / 2 - 35) * scale)
                close_y = round(monitor["height"] / 2 - (520 / 2 - 27) * scale)

                def over_drawer():
                    return ui(f"drawer gesture-target {time.time_ns()}") == "drawer"

                # The overlay covers the drawer here. Check both transitions so
                # the next toggle cannot silently close a still-open picker.
                gesture("mousemove", str(close_x - 1), str(close_y))
                wait(over_drawer, "drawer under Locus close button")
                ui("locus open")
                wait(lambda: ui("locus state") == "open", "first Locus frame")
                time.sleep(0.2)
                gesture("mousemove", "640", "400", "sleep", "0.12", "mousemove", str(close_x), str(close_y))
                if shutil.which("grim"):
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "picker-open.png")],
                           check=True, timeout=4)
                wait(lambda: ipc(f"dial-target {time.time_ns()}") != "drawer", "picker covers header")
                assert not over_drawer()
                gesture("click", "1")
                time.sleep(0.2)
                gesture("mousemove", str(close_x - 1), str(close_y))
                wait(lambda: ui("locus state") == "closed", "close button dismisses Locus")
                wait(over_drawer, "pointer returns to drawer")
                assert ui("drawer state") == "open"
                assert ipc("focused")["id"] == b
                ui("locus toggle")
                wait(lambda: ui("locus state") == "open", "reopened Locus frame")
                time.sleep(0.2)
                gesture("mousemove", "640", "400", "sleep", "0.12", "mousemove", str(close_x), str(close_y))
                wait(lambda: not over_drawer(), "Locus reopened over drawer")
                if shutil.which("wl-copy") and shutil.which("wl-paste"):
                    owner = launch("wl-copy", "--foreground", "=alpha")
                    wait(lambda: sp.run(["wl-paste", "--no-newline"], capture_output=True,
                                        timeout=2).stdout == b"=alpha", "isolated clipboard ready")
                    gesture("type", "=beta")
                    gesture("key", "ctrl+a", "ctrl+v")
                else:
                    gesture("type", "=alpha")
                time.sleep(0.25)
                if shutil.which("grim"):
                    sp.run(["grim", str(Path(os.environ["NEUZOT_SMOKE_DIR"]) / "window-picker.png")],
                           check=True, timeout=4)
                gesture("key", "Return")
                wait(lambda: (ipc("focused") or {}).get("id") == a, "window picker")
                if shutil.which("wl-copy") and shutil.which("wl-paste"):
                    owner.terminate()
                    print("PASS replace window query by paste and activate result", flush=True)
                ipc(f"focus-id {b}")
                ui("drawer close")

                for attempt in range(3):
                    ui("drawer open")
                    wait(lambda: ui("drawer state") in ("focused", "open"), "drawer open")
                    wait(lambda: ui("drawer state") == "focused", "drawer keyboard focus")
                    point_at(b)
                    assert ui("drawer state") == "focused"
                    if attempt == 0:
                        assert ipc("status")["native_drawer_focus"]
                        gesture("click", "1")
                    else:
                        ui("drawer unfocus")
                    wait(lambda: ui("drawer state") == "open", "release drawer focus")
                    # The compositor applies the keyboard mode after the drawer commits it.
                    wait(lambda: ipc("status")["client_keyboard_focus"], "compositor releases drawer focus")
                    assert ipc(f"dial-focus {b}") == "ok"
                    monitor = ipc("monitors")["monitors"][0]
                    edge = 3 if ui("drawer side") == "left" else monitor["width"] - 3
                    gesture("mousemove", str(edge), str(monitor["height"] // 2))
                    wait(lambda: ipc(f"dial-target {time.time_ns()}") == "drawer",
                         "drawer hit while client focused")
                    assert ipc("focused")["id"] == b
                    wait(lambda: ui("drawer state") == "open", "hover leaves drawer unfocused")
                    assert ipc("status")["client_keyboard_focus"]
                    if attempt == 0:
                        gesture("click", "1")
                        wait_initial_focus(daemon, ui, "drawer press reclaims keyboard")
                        assert not ipc("status")["client_keyboard_focus"]
                        print("PASS outside press, hover and drawer keyboard reacquisition", flush=True)
                    for cmd in (
                        "tab apps",
                        "tab translate",
                        "drawer close",
                        "locus open",
                        "locus close",
                        "control open",
                        "control close",
                    ):
                        ui(cmd)
                        time.sleep(0.08)
                    wait(lambda: ui("drawer state") == "closed", "drawer closed")
            if wants("gui-terminal"):
                terminal_test(ui, gesture, wait, screenshots)
            if wants("gui-osd"):
                if not ui_config.exists():
                    ui_config.parent.mkdir(parents=True, exist_ok=True)
                    ui_config.write_text("{}")
                # Use the same running process for both languages. Opening the drawer
                # allows its ordinary settings watcher to pick up the fixture change.
                saved_ui = ui_config.read_bytes()
                try:
                    for language in ("ko", "en"):
                        ui_config.write_text(json.dumps({**json.loads(saved_ui), "language": language}))
                        ui("drawer open")
                        time.sleep(0.85)
                        ui("drawer close")
                        time.sleep(0.2)
                        wait(lambda: ui("drawer state") == "closed", "drawer closed before audio")
                        monitor = ipc("monitors")["monitors"][0]
                        x, y = monitor["width"] // 2, monitor["height"] - 125
                        osd_rect = (x - 160, y - 29, x + 160, y + 29)
                        gesture("mousemove", str(x), str(y))
                        time.sleep(0.12)
                        target = ipc(f"dial-target {time.time_ns()}")
                        assert target != "blocked", "expected a clear pointer target before OSD"
                        base = screenshots / f"before-audio-{language}.png"
                        sp.run(["grim", str(base)], check=True, timeout=5)
                        with Image.open(base) as frame:
                            ui("volume mic-mute")
                            localized_frame("mic-unknown", language, background=frame.convert("RGB"))
                        assert ipc(f"dial-target {time.time_ns()}") == target, "OSD intercepted pointer"
                        assert ui("drawer state") == "closed"
                        # The transient must disappear before checking other labels.
                        time.sleep(1.7)
                        for name, show, hide in [
                            ("control", "control audio", "control close"),
                            ("shortcuts", "cheatsheet toggle", "cheatsheet toggle"),
                            ("locus", "locus open", "locus close"),
                        ]:
                            if name == "shortcuts":
                                wait(lambda: ui("drawer state") == "closed" and ipc("status")["client_keyboard_focus"],
                                     "control closed before shortcuts")
                            ui(show)
                            if name != "shortcuts":
                                time.sleep(0.75)
                            localized_frame(name, language)
                            ui(hide)
                            time.sleep(0.22)
                finally:
                    ui_config.write_bytes(saved_ui)
                assert (home / "mute-probe").read_text().splitlines() == ["@DEFAULT_AUDIO_SOURCE@"] * 2
                print("PASS localized unconfirmed mute, no retry or pointer interception", flush=True)
                print("PASS live language reload in control center, shortcuts and Locus", flush=True)
            ui("quit")
            assert daemon.wait(timeout=5) == 0
            if scope == "gui":
                print("PASS drawer, Locus and embedded control lifecycle", flush=True)
        ipc("quit")
        assert server.wait(timeout=5) == 0
        frames = list(screenshots.glob("*.png"))
        if not frames:
            raise RuntimeError(f"no screenshots for GUI scope: {scope}")
        for path in frames:
            with Image.open(path) as frame:
                frame.verify()
    finally:
        for proc in reversed(children):
            if proc.poll() is None:
                proc.terminate()
            try:
                proc.wait(timeout=2)
            except sp.TimeoutExpired:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(), sys.argv[2] if len(sys.argv) > 2 else "gui")
