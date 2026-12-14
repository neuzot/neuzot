#!/usr/bin/env bash
# Fedora test host: Xvfb, xauth, xdotool, python3-gobject, GTK4, Pillow, wayland-info,
# Xwayland, grim, mesa-dri-drivers, dbus-run-session and gdbus.
set -euo pipefail
cd "$(dirname "$0")/.."
unset NEUZOT_TEST_CHILD PYTHONOPTIMIZE
export PATH="$HOME/.cache/neuzot-test/xvfb/bin:$PATH"
for exe in Xvfb xvfb-run xauth xdotool Xwayland wayland-info grim dbus-run-session gdbus; do
    command -v "$exe" >/dev/null || { echo "Missing $exe" >&2; exit 1; }
done
bash check-invariants.sh
bash os/scripts/verify-os.sh
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
bin=$(cargo metadata --locked --format-version 1 --no-deps | jq -r '.target_directory')/debug
units=$(mktemp -d)
trap 'rm -rf -- "$units"' EXIT
for unit in os/rootfs/usr/lib/systemd/user/*; do
    sed "s|^ExecStart=/usr/local/bin/|ExecStart=$bin/|" "$unit" >"$units/${unit##*/}"
done
systemd-analyze --user verify "$units"/*
tools/services-smoke.sh "$bin"
for ((i=1; i<=${ROUNDS:-2}; i++)); do
    echo "Nested desktop test $i"
    python3 tools/nested-smoke.py "$bin/neuzot-comp"
done
