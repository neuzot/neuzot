#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
unset NEUZOT_TEST_CHILD
if [[ $# != 1 || ( $1 != --quick && $1 != --extractor-gui && $1 != --desktop-state && $1 != --drawer-stress && $1 != --keyhub-gui && $1 != --notify-osd && $1 != --native-ime && $1 != --memo-formats && $1 != --memo-markdown && $1 != --session-recovery ) ]]; then
    echo "usage: $0 [--quick|--extractor-gui|--desktop-state|--drawer-stress|--keyhub-gui|--notify-osd|--native-ime|--memo-markdown|--memo-formats|--session-recovery]. See tools/lab suites" >&2
    exit 2
fi
if [[ ${NEUZOT_LAB:-} != 1 ]]; then
    exec tools/lab run "${1#--}"
fi
export PATH="$HOME/.cache/neuzot-test/xvfb/bin:$PATH"
export NEUZOT_SMOKE_DIR="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/neuzot-gui-XXXXXXXX")"
echo "GUI artifacts: $NEUZOT_SMOKE_DIR"
exec > >(tee "$NEUZOT_SMOKE_DIR/run.log") 2>&1
trap 'echo "$?" > "$NEUZOT_SMOKE_DIR/exit-code"' EXIT
packages=(-p neuzot-comp)
runner=(/opt/lab)
args=(clients)
screen=1280x800x24
disable_clipboard=1
if [[ $1 == --extractor-gui ]]; then
    cargo build --locked --manifest-path tools/neuzot-keymap/Cargo.toml
    packages+=(-p neuzot-mouse -p neuzot-text-extractor
        --bin neuzot-comp --bin neuzot-mouse-popup
        --bin neuzot-extract --bin neuzot-extractord)
    runner=(dbus-run-session -- bash apps/neuzot-text-extractor/integration/desktop.sh /opt/lab)
    args+=(--extractor-gui)
elif [[ $1 == --desktop-state ]]; then
    packages+=(-p neuzot-drawer -p neuzot-store -p neuzot-notify -p neuzot-keyhub)
    runner=(dbus-run-session -- /opt/lab)
    args+=(--desktop-state)
    disable_clipboard=0
elif [[ $1 == --native-ime ]]; then
    args+=(--native-ime)
elif [[ $1 == --memo-markdown || $1 == --memo-formats ]]; then
    packages+=(-p neuzot-drawer)
    runner=(dbus-run-session -- /opt/lab)
    args+=("$1")
    disable_clipboard=0
elif [[ $1 == --session-recovery ]]; then
    args+=(--session-recovery)
elif [[ $1 == --drawer-stress ]]; then
    packages+=(-p neuzot-drawer -p neuzot-lock)
    args+=(--drawer-stress)
    screen=5120x2160x24
elif [[ $1 == --notify-osd ]]; then
    packages+=(-p neuzot-notify -p neuzot-drawer)
    runner=(dbus-run-session -- /opt/lab)
    args+=(--notify-osd)
    addon=apps/neuzot-notify/integration
    mkdir -p "$HOME/.local/share/fcitx5/addon"
    cp "$addon/neuzotosd.conf" "$HOME/.local/share/fcitx5/addon/"
    export FCITX_ADDON_DIRS="$(pkg-config --variable=libdir Fcitx5Core)/fcitx5:$NEUZOT_SMOKE_DIR"
    c++ -fuse-ld=bfd -std=c++20 -shared -fPIC "$addon/neuzotosd.cpp" \
        -o "$NEUZOT_SMOKE_DIR/libneuzotosd.so" $(pkg-config --cflags --libs Fcitx5Core)
elif [[ $1 == --keyhub-gui ]]; then
    # Require both current targets even if the checkout's build cache has old binaries.
    packages+=(-p neuzot-keyhub --bin neuzot-comp --bin neuzot-keyhub --bin neuzot-keyhub-prompt)
    args+=(--keyhub-gui)
fi
cargo build --locked "${packages[@]}"
runtime=$(mktemp -d)
XDG_RUNTIME_DIR="$runtime" NEUZOT_COMP_SOCK="$runtime/test.sock" \
    NEUZOT_DISABLE_CLIPBOARD_ADAPTER="$disable_clipboard" GTK_A11Y=none GSK_RENDERER=cairo \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/no-bus" LIBGL_ALWAYS_SOFTWARE=1 \
    LD_LIBRARY_PATH="$HOME/.cache/neuzot-test/xvfb/lib64" __GLX_VENDOR_LIBRARY_NAME=mesa \
    xvfb-run -a -e "$NEUZOT_SMOKE_DIR/xvfb.log" -s "-screen 0 $screen" "${runner[@]}" "${args[@]}"
