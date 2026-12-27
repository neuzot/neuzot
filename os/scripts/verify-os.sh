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
for sh in os/scripts/*.sh Session/bin/neuzot-* Display/bin/neuzot-* Appearance/Wallpaper/bin/* Appearance/Wallpaper/libexec/*; do
    [[ $sh != */neuzot-profile ]] || continue
    bash -n "$sh"
    echo "PASS: bash -n $sh"
done

# 3. Check actual build inputs and installed paths, not binary names in comments.
for input in Cargo.toml Cargo.lock smithay/Cargo.toml smithay/build.rs smithay/src/lib.rs Compositor/Cargo.toml Shared/UI/Cargo.toml; do
    [[ -s "$input" ]] || { echo "FAIL: Missing builder input $input" >&2; exit 1; }
done
awk '
    $1 == "FROM" { builder = ($3 == "AS" && $4 == "builder"); runtime = ($2 ~ /fedora-bootc:/) }
    builder && $1 == "COPY" && $2 == "Cargo.toml" && $3 == "Cargo.lock" && $4 == "./" { manifest = 1 }
    builder && $1 == "COPY" && $2 == "smithay" && $3 == "./smithay" { patch = 1 }
    builder && $1 == "openssl-devel" { openssl_headers = 1 }
    builder && /^RUN cargo build --release --locked --workspace$/ { built = manifest && patch && openssl_headers }
    runtime && $1 == "openssl-libs" { openssl = 1 }
    runtime && $1 == "dbus-daemon" { dbus = 1 }
    runtime && $1 == "glib2" { gio = 1 }
    runtime && /^RUN systemctl enable greetd.service / { enabled = 1 }
    END { exit !(built && enabled && openssl && dbus && gio) }
' os/Containerfile || {
    echo "FAIL: Expected workspace inputs, OpenSSL, GIO, D-Bus and greetd" >&2
    exit 1
}
# Read the actual manifests without resolving dependencies on a clean CI runner.
workspace=$(python3 - <<'PYTHON'
from pathlib import Path
import tomllib

builder = Path('os/Containerfile').read_text().split('RUN cargo build', 1)[0].splitlines()
for member in tomllib.loads(Path('Cargo.toml').read_text())['workspace']['members']:
    folder = Path(member)
    top = folder.parts[0]
    if f'COPY {top} ./{top}' not in builder:
        raise SystemExit(f'Missing image input for {member}')
    manifest = tomllib.loads((folder / 'Cargo.toml').read_text())
    print(manifest['package']['name'], top)
    for target in manifest.get('bin', []):
        print(target['name'], top)
    for source in (folder / 'src/bin').glob('*.rs'):
        print(source.stem, top)
PYTHON
)
mapfile -t sources < <(awk '{print $2}' <<<"$workspace" | sort -u)
check_installed() {
    local bin=$1
    awk -v bin="$bin" '
        $1 == "FROM" { runtime = ($2 ~ /fedora-bootc:/) }
        runtime && $1 == "COPY" && $2 == "--from=builder" &&
            $3 == "/src/target/release/" bin && $4 == "/usr/bin/" bin { found = 1 }
        END { exit !found }
    ' os/Containerfile || {
        echo "FAIL: Missing runtime installation for $bin" >&2
        exit 1
    }
}
check_installed neuzot-image-viewer
grep -Fxq 'COPY Application/TranslatePopup/settings/popup.json /usr/share/neuzot/Application/TranslatePopup/popup.json' os/Containerfile
grep -Fxq 'COPY --chmod=0755 Session/bin/ /usr/bin/' os/Containerfile
grep -Fxq 'COPY --chmod=0755 Display/bin/neuzot-screenshot /usr/bin/' os/Containerfile
grep -Fxq "COPY Application/ImageViewer/install/org.neuzot.ImageViewer.desktop /usr/share/applications/" os/Containerfile
for bin in neuzot-comp neuzot-drawer neuzot-memo neuzot-store neuzot-portal neuzot-polkit neuzot-notify neuzot-tray neuzot-lock neuzot-keyhub neuzot-keyhub-prompt neuzot-mouse-popup neuzot-extract neuzot-extractord neuzot-native-host; do
    check_installed "$bin"
done
echo "PASS: Local Smithay, locked build, desktop binaries, drawer helpers and greetd"

# Keyring ownership must remain opt-in. The executable embeds the inactive
# templates, so a new image cannot unexpectedly replace a live provider.
for template in neuzot-keyhub-secrets.service neuzot-keyhub.portal; do
    test -s "Security/KeyHub/activation/$template"
done
if grep -R -qE 'org.freedesktop.impl.portal.Secret=neuzot-keyhub|neuzot-keyhub-secrets.service' os/rootfs; then
    echo "FAIL: KeyHub activation must be explicit" >&2
    exit 1
fi
echo "PASS: KeyHub dependencies and opt-in activation"

if grep -rInEi 'mango(wc|wm|nag)?|\bmmsg\b|NEUZOT_WM' "${sources[@]}" os \
    --exclude-dir=out --exclude-dir=target --exclude=verify-os.sh; then
    echo "FAIL: non-native compositor references" >&2
    exit 1
elif [[ $? != 1 ]]; then
    exit 1
fi
for helper in Display/bin/neuzot-screenshot Appearance/Wallpaper/bin/neuzot-wallpaper \
              Appearance/Wallpaper/libexec/{adaptive-theme,widget-colors,fcitx5-theme}; do
    [[ -x "$helper" ]] || { echo "FAIL: $helper is not executable" >&2; exit 1; }
done
for target in os/rootfs/usr/lib/systemd/user/neuzot-session.target os/user/systemd/neuzot-session.target; do
    grep '^Wants=' "$target" | grep -Fwq neuzot-wallpaper.service
done
grep -Fxq 'ExecStart=/usr/bin/neuzot-wallpaper' Appearance/Wallpaper/install/neuzot-wallpaper.service
grep -Fxq 'COPY --chmod=0755 Appearance/Wallpaper/bin/neuzot-wallpaper /usr/bin/' os/Containerfile
grep -Fxq 'COPY --chmod=0755 Appearance/Wallpaper/libexec/ /usr/libexec/neuzot/' os/Containerfile
grep -Fxq 'COPY Appearance/Wallpaper/install/neuzot-wallpaper.service /usr/lib/systemd/user/' os/Containerfile
# Auto-lock is an image default and an opt-in on an existing host.
target=os/rootfs/usr/lib/systemd/user/neuzot-session.target
grep -Fxq 'After=graphical-session-pre.target' "$target"
grep -Fxq 'Wants=graphical-session-pre.target' "$target"
# Session cleanup stops neuzot-session.target even if another login remains.
grep '^Wants=' "$target" | grep -Fwq neuzot-portal.service
for owner in neuzot-session.target graphical-session.target; do
    grep '^PartOf=' os/rootfs/usr/lib/systemd/user/neuzot-portal.service | grep -Fwq "$owner"
done
if grep -Fq 'neuzot-idle.service' "$target"; then exit 1; fi
grep -Fxq 'WantedBy=neuzot-session.target' os/rootfs/usr/lib/systemd/user/neuzot-idle.service
grep -Fq 'systemctl --global enable neuzot-idle.service' os/Containerfile
grep -Fxq 'COPY Shell/Notify/integration/neuzot-clipboard-toast.service /usr/lib/systemd/user/' os/Containerfile
echo "PASS: native compositor commands and desktop helpers"

# 4. Systemd user units ExecStart binary verification
for unit in os/rootfs/usr/lib/systemd/user/*.service; do
    awk '/^\[/ {section=$0} /^Restart=/ {if (section!="[Service]") exit 1; seen=1} END {if (!seen) exit 1}' "$unit" || {
        echo "FAIL: $unit needs Restart under [Service]" >&2
        exit 1
    }
    exec_bin="$(awk -F= '/^ExecStart=/{print $2}' "$unit" | awk '{print $1}')"
    bin_name="$(basename "$exec_bin")"
    if [[ "$exec_bin" != "/usr/bin/$bin_name" ]] || ! grep -Fxq "$bin_name" < <(cut -d" " -f1 <<<"$workspace"); then
        echo "FAIL: $unit references an unknown workspace binary or path '$exec_bin'" >&2
        exit 1
    fi
    check_installed "$bin_name"
    echo "PASS: $unit -> $exec_bin"
done

# 5. Required rootfs session & portal files
for f in \
    os/config.toml \
    os/README.md \
    os/rootfs/usr/share/applications/org.neuzot.Memo.desktop \
    Application/ImageViewer/install/org.neuzot.ImageViewer.desktop \
    os/rootfs/etc/greetd/config.toml \
    os/rootfs/usr/share/wayland-sessions/neuzot.desktop \
    os/rootfs/usr/share/xdg-desktop-portal/neuzot-portals.conf \
    os/rootfs/usr/share/xdg-desktop-portal/portals/neuzot.portal \
    os/rootfs/usr/share/dbus-1/services/org.neuzot.Store.service \
    os/rootfs/usr/lib/systemd/user/neuzot-text-extractor.service \
    os/rootfs/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.neuzot.service \
    os/rootfs/usr/lib/systemd/user/neuzot-session.target; do
    if [[ ! -s "$f" ]]; then
        echo "FAIL: Missing or empty required file: $f" >&2
        exit 1
    fi
    echo "PASS: $f exists and is non-empty"
done

awk '
    /^\[/ {section=$0}
    section == "[terminal]" && /^vt = 1$/ { terminal = 1 }
    section == "[initial_session]" { automatic = 1 }
    section == "[default_session]" && /^command = "tuigreet .*--cmd \/usr\/bin\/neuzot-session"/ { greeter = 1 }
    END { exit !(terminal && greeter && !automatic) }
' os/rootfs/etc/greetd/config.toml || {
    echo "FAIL: Expected an authenticated Neuzot session on VT 1" >&2
    exit 1
}
grep -Fxq 'Exec=/usr/bin/neuzot-session' os/rootfs/usr/share/wayland-sessions/neuzot.desktop
grep -Fxq 'ConditionPathExists=/usr/bin/neuzot-extractord' os/rootfs/usr/lib/systemd/user/neuzot-text-extractor.service
for bus in os/rootfs/usr/share/dbus-1/services/*.service; do
    unit=$(sed -n 's/^SystemdService=//p' "$bus")
    executable=$(sed -n 's/^Exec=//p' "$bus")
    [[ "$executable" == /usr/bin/neuzot-* ]]
    grep -Fxq "$executable" < <(awk -F'[= ]' '/^ExecStart=/{print $2}' "os/rootfs/usr/lib/systemd/user/$unit")
done
bash os/scripts/test-session.sh
bash os/scripts/test-user-session.sh

echo "=== All Neuzot 0S Pipeline Checks Passed ==="
