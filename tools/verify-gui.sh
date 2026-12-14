#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
unset NEUZOT_TEST_CHILD PYTHONOPTIMIZE
if [[ ( ${1:-} == --quick || ${1:-} == --drawer-stress || ${1:-} == gui-* ) && ${NEUZOT_LAB:-} != 1 ]]; then
    [[ $# == 1 ]] || { echo "Use tools/lab run for multiple stages" >&2; exit 2; }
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
scope=gui
clients=(-p neuzot-drawer -p neuzot-keymap -p neuzot-notify -p neuzot-keyhub
         -p neuzot-portal -p neuzot-polkit -p neuzot-mouse -p neuzot-store)
bins=()
if (( $# )); then
    if [[ $1 != gui-* || ${NEUZOT_LAB:-} != 1 || $# -lt 2 ]]; then
        echo "usage: $0 [--quick|--drawer-stress|gui-<feature>]. See tools/lab suites" >&2
        exit 2
    fi
    scope=$1
    shift
    # The lab passes the validated stage and its client binaries together.
    for bin in "$@"; do bins+=(--bin "neuzot-$bin"); done
fi
echo "GUI scope: $scope"
for exe in Xvfb xvfb-run xauth xdotool Xwayland wayland-info grim; do
    command -v "$exe" >/dev/null || { echo "Missing $exe"; exit 1; }
done
python3 -c 'import gi, PIL; gi.require_version("Gtk", "4.0")'
case "$scope" in
    gui-dashboard|gui-search|gui-memo|gui-files)
        command -v agent-desktop >/dev/null || { echo "Missing agent-desktop on the lab launcher's PATH"; exit 1; };;
    gui-extractor)
        for exe in neuzot-extractord neuzot-extract; do
            command -v "$exe" >/dev/null || { echo "Missing $exe"; exit 1; }
        done;;
    gui-ocr)
        for model in ppocrv5_mobile_det.rten ppocrv5_rec_korean.rten ppocrv5_dict_korean.txt; do
            [[ -r "$HOME/.local/share/rice-shell/rusto-models/$model" ]] || { echo "Missing $model"; exit 1; }
        done;;
esac
if [[ $scope == gui || $scope == gui-terminal ]]; then
    python3 tools/test-terminal-probe.py
fi
# Build the compositor just as quick does. Combining it with different
# clients changes Cargo feature resolution and repeatedly rebuilds Smithay.
cargo build --locked -p neuzot-comp
cargo build --locked "${clients[@]}" "${bins[@]}"
bin=$(cargo metadata --locked --format-version 1 --no-deps | jq -r '.target_directory')/debug
python3 tools/nested-smoke.py "$bin/neuzot-comp" "$scope"
