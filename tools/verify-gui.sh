#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
unset NEUZOT_TEST_CHILD PYTHONOPTIMIZE
if [[ ( ${1:-} == --quick || ${1:-} == --drawer-stress ) && ${NEUZOT_LAB:-} != 1 ]]; then
    exec tools/lab run "${1#--}"
fi
export PATH="$HOME/.cache/neuzot-test/xvfb/bin:$PATH"
export NEUZOT_SMOKE_DIR="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/neuzot-gui-XXXXXXXX")"
echo "GUI artifacts: $NEUZOT_SMOKE_DIR"
exec > >(tee "$NEUZOT_SMOKE_DIR/run.log") 2>&1
trap 'echo "$?" > "$NEUZOT_SMOKE_DIR/exit-code"' EXIT
if [[ ${1:-} == --quick || ${1:-} == --drawer-stress ]]; then
    packages=(-p neuzot-comp)
    args=(clients)
    screen=1280x800x24
    if [[ $1 == --drawer-stress ]]; then
        packages+=(-p neuzot-drawer -p neuzot-lock)
        args+=(--drawer-stress)
        screen=5120x2160x24
    fi
    cargo build --locked "${packages[@]}"
    runtime=$(mktemp -d)
    XDG_RUNTIME_DIR="$runtime" NEUZOT_COMP_SOCK="$runtime/test.sock" \
        NEUZOT_DISABLE_CLIPBOARD_ADAPTER=1 GTK_A11Y=none GSK_RENDERER=cairo \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/no-bus" LIBGL_ALWAYS_SOFTWARE=1 \
        LD_LIBRARY_PATH="$HOME/.cache/neuzot-test/xvfb/lib64" __GLX_VENDOR_LIBRARY_NAME=mesa \
        xvfb-run -a -e "$NEUZOT_SMOKE_DIR/xvfb.log" -s "-screen 0 $screen" /opt/lab "${args[@]}"
    exit 0
fi
[[ $# == 0 ]] || { echo "usage: $0 [--quick|--drawer-stress]" >&2; exit 2; }
for exe in Xvfb xvfb-run xauth xdotool Xwayland wayland-info grim; do
    command -v "$exe" >/dev/null || { echo "Missing $exe"; exit 1; }
done
python3 -c 'import gi, PIL; gi.require_version("Gtk", "4.0")'
python3 tools/test-terminal-probe.py
cargo build --locked -p neuzot-comp -p neuzot-drawer -p neuzot-keymap -p neuzot-notify -p neuzot-keyhub -p neuzot-portal -p neuzot-polkit
bin=$(cargo metadata --locked --format-version 1 --no-deps | jq -r '.target_directory')/debug
python3 tools/nested-smoke.py "$bin/neuzot-comp"
