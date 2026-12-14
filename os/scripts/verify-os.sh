#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

echo "=== Verifying Neuzot 0S bootc Pipeline ==="

# 1. Zero symlinks rule under os/
if find os -type l | grep -q .; then
    echo "FAIL: Symlinks detected under os/" >&2
    find os -type l >&2
    exit 1
fi
echo "PASS: Zero symlinks under os/"

# 2. Shell syntax checks
for sh in os/scripts/*.sh os/rootfs/usr/local/bin/neuzot-session os/rootfs/usr/local/bin/neuzot-autostart os/rootfs/usr/local/bin/neuzot-ctl; do
    bash -n "$sh"
    echo "PASS: bash -n $sh"
done

# 3. Containerfile required directives
for token in "AS builder" "fedora-bootc" "neuzot-comp" "neuzot-drawer" "neuzot-store" "neuzot-portal" "neuzot-polkit" "neuzot-notify" "neuzot-tray" "neuzot-lock" "systemctl enable greetd.service"; do
    if ! grep -Fq "$token" os/Containerfile; then
        echo "FAIL: os/Containerfile missing '$token'" >&2
        exit 1
    fi
done
echo "PASS: os/Containerfile contains builder, fedora-bootc, all 8 neuzot-* binaries, and greetd enablement"

# 3b. Zero MangoWC / mmsg references under os/
if grep -rn -i "mango\|mmsg" os/ --exclude-dir=out --exclude="verify-os.sh" >/dev/null 2>&1; then
    echo "FAIL: MangoWC/mmsg references still exist under os/" >&2
    grep -rn -i "mango\|mmsg" os/ --exclude-dir=out --exclude="verify-os.sh" >&2
    exit 1
fi
echo "PASS: Zero MangoWC/mmsg references under os/"

# 4. Systemd user units ExecStart binary verification
for unit in os/rootfs/usr/lib/systemd/user/*.service; do
    awk '/^\[/ {section=$0} /^Restart=/ {if (section!="[Service]") exit 1; seen=1} END {if (!seen) exit 1}' "$unit" || {
        echo "FAIL: $unit needs Restart under [Service]" >&2
        exit 1
    }
    exec_bin="$(awk -F= '/^ExecStart=/{print $2}' "$unit" | awk '{print $1}')"
    bin_name="$(basename "$exec_bin")"
    if [[ ! -d "apps/$bin_name" ]]; then
        echo "FAIL: $unit references unknown workspace binary '$bin_name'" >&2
        exit 1
    fi
    echo "PASS: $unit -> apps/$bin_name"
done

# 5. Required rootfs session & portal files
for f in \
    os/config.toml \
    os/README.md \
    os/rootfs/etc/greetd/config.toml \
    os/rootfs/usr/share/wayland-sessions/neuzot.desktop \
    os/rootfs/usr/share/xdg-desktop-portal/neuzot-portals.conf \
    os/rootfs/usr/share/xdg-desktop-portal/portals/neuzot.portal \
    os/rootfs/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.neuzot.service \
    os/rootfs/usr/lib/systemd/user/neuzot-session.target; do
    if [[ ! -s "$f" ]]; then
        echo "FAIL: Missing or empty required file: $f" >&2
        exit 1
    fi
    echo "PASS: $f exists and is non-empty"
done

echo "=== All Neuzot 0S Pipeline Checks Passed ==="
