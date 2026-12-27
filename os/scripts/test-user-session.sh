#!/usr/bin/env bash
# Run only against a private home and a fake compositor.
set -euo pipefail
cd "$(dirname "$0")"
sandbox=$(mktemp -d)
trap 'rm -rf -- "$sandbox"' EXIT
export HOME="$sandbox/home space" PATH="/usr/bin:/bin"
export XDG_CONFIG_HOME="$HOME/config space" XDG_RUNTIME_DIR="$sandbox"
export XDG_STATE_HOME="$sandbox/state space"
export NEUZOT_COMP_SOCK="$sandbox/comp.sock"
bin=$HOME/.local/bin
config=$XDG_CONFIG_HOME/neuzot
profiles=$config/profiles
units=$HOME/.config/systemd/user
session_state="$HOME/.local/state/neuzot"
mkdir -p "$bin" "$config" "$HOME/.config/neuzot"
echo 'old' > "$bin/neuzot-ctl"

# A managed home must never get an independent installation or backup.
expect_managed() {
    local result=0
    ./install-user-session.py --apply "$@" >"$sandbox/stdout" 2>"$sandbox/stderr" || result=$?
    [[ $result == 2 ]]
    grep -Fq 'Refusing --apply' "$sandbox/stderr"
    grep -qx old "$bin/neuzot-ctl"
    [[ ! -e "$units" ]]
    if compgen -G "$session_state/session-backup-*" >/dev/null; then exit 1; fi
}
mkdir -p "$XDG_STATE_HOME/neuzot/nz-update"
echo '{}' > "$XDG_STATE_HOME/neuzot/nz-update/core.json"
expect_managed
result=0
./install-user-session.py >"$sandbox/diff" || result=$?
[[ $result == 1 ]]
grep -Fxq '.local/bin/neuzot-ctl' "$sandbox/diff"

# The caller's state directory must not affect a different staging home.
stage="$sandbox/staging home"
./install-user-session.py --home "$stage" --apply >/dev/null
./install-user-session.py --home "$stage"
[[ ! -e "$stage/.local/state/neuzot" ]]
mkdir -p "$session_state"
mv "$XDG_STATE_HOME/neuzot/nz-update" "$session_state/"
unset XDG_STATE_HOME
ln -s "$HOME" "$sandbox/alias"
HOME="$stage" expect_managed --home "$sandbox/alias"
mv "$session_state/nz-update" "$sandbox/"
touch "$bin/nz"
expect_managed
rm "$bin/nz"

# A staging directory cannot redirect writes into another home's unit tree.
mkdir -p "$units"
mv "$stage/.config/systemd/user" "$sandbox/staged-units"
ln -s "$units" "$stage/.config/systemd/user"
if ./install-user-session.py --home "$stage" --apply 2>/dev/null; then exit 1; fi
[[ ! -e "$units/neuzot-drawer.service" ]]

# An unmanaged installation still backs up existing files.
./install-user-session.py --apply >/dev/null
grep -qx old "$HOME"/.local/state/neuzot/session-backup-*/.local/bin/neuzot-ctl
./install-user-session.py
# RPM-owned entries must never shadow the system installation in a fresh home.
for entry in "$units"/neuzot-{mouse,pingdial,wallpaper}.service \
             "$HOME"/.local/share/applications/org.neuzot.{Mouse,PingDial}Settings.desktop \
             "$HOME"/.local/share/applications/org.neuzot.ImageViewer.desktop \
             "$HOME"/.local/libexec/neuzot/{adaptive-theme,widget-colors,fcitx5-theme} \
             "$bin"/neuzot-{mouse,mouse-settings,pingdial,image-viewer,wallpaper}; do
    [[ ! -e "$entry" && ! -L "$entry" ]]
done
grep -Fq ' /usr/bin/neuzot-notify' ../../Shell/Notify/integration/neuzot-clipboard-toast.service
grep -Fq ' %h/.local/bin/neuzot-notify' "$units/neuzot-clipboard-toast.service"
grep -Fxq "Exec='$bin/neuzot-store'" "$HOME/.local/share/dbus-1/services/org.neuzot.Store.service"
grep -Fxq 'ExecStart=%h/.local/bin/neuzot-drawer --replace' "$units/neuzot-drawer.service"
grep -Fxq 'ExecStart=%h/.local/bin/neuzot-store serve' "$units/neuzot-store.service"
grep -Fxq 'DelegateSubgroup=drawer' "$units/neuzot-drawer.service"
grep -Fxq 'ConditionPathExists=%h/.local/bin/neuzot-extractord' "$units/neuzot-text-extractor.service"
grep -Fq 'ExecStart=%h/.local/bin/neuzot-extractord ' "$units/neuzot-text-extractor.service"
grep -Fxq 'Environment=NEUZOT_OCR_MODELS=%D/neuzot/rusto-models' "$units/neuzot-text-extractor.service"
if grep -rF '/home/' "$units"; then exit 1; fi
# Previous systemd units had a final blank line. Keep them intact.
printf '\n' >> "$units/neuzot-tray.service"
./install-user-session.py
# The installer must reject an unexpected symlink before changing any other file.
mv "$bin/neuzot-doctor" "$sandbox/saved"
ln -s "$sandbox/saved" "$bin/neuzot-doctor"
if ./install-user-session.py --apply 2>/dev/null; then exit 1; fi
rm "$bin/neuzot-doctor"
mv "$sandbox/saved" "$bin/neuzot-doctor"
for unit in "$units"/*.service; do grep -q '^ExecStart=' "$unit"; done
for script in "$bin"/neuzot-{doctor,ws-cycle}; do bash -n "$script"; done
python3 -c 'import ast,sys; ast.parse(open(sys.argv[1]).read())' "$bin/neuzot-wheel-daemon"
profile="$bin/neuzot-profile"
[[ -z $("$profile" login) && ! -e $profiles ]]
printf '{"bindings":[]}\n' > "$config/keybinds.json"
echo '{"gap_inner":2}' > "$config/comp.json"
echo '{"hold_ms":300}' > "$HOME/.config/neuzot/mouse.json"
echo '{"language":"ko"}' > "$config/ui.json"
echo '{"target":"ko"}' > "$config/translate_popup.json"
touch "$config/google-calendar-client.json" "$config/config.json"
"$profile" new default
[[ $(stat -c %a "$profiles") == 700 && $(stat -c %a "$profiles/default/session.env") == 600 ]]
[[ ! -e $profiles/default/google-calendar-client.json && ! -e $profiles/default/config.json ]]
cmp "$config/ui.json" "$profiles/default/ui.json"
cmp "$config/translate_popup.json" "$profiles/default/translate_popup.json"
cat > "$profiles/default/session.env" <<'ENV'
QT_FONT_DPI=140
GTK_IM_MODULE=fcitx
XMODIFIERS=@im=fcitx
FCITX_ADDON_DIRS=/usr/lib64/fcitx5:${HOME}/.local/lib/fcitx5
ENV
"$profile" new work
if "$profile" new work 2>/dev/null || "$profile" use ../escape 2>/dev/null; then exit 1; fi
echo 'PATH=/untrusted' >> "$profiles/work/session.env"
if "$profile" use work 2>/dev/null; then exit 1; fi
sed -i '/^PATH=/d;s/140/112/' "$profiles/work/session.env"
echo '{"gap_inner":9}' > "$profiles/work/comp.json"
echo '{"language":"en"}' > "$profiles/work/ui.json"
echo '{"target":"en"}' > "$profiles/work/translate_popup.json"
"$profile" use work
"$profile" cancel
[[ ! -e $profiles/.next ]]
"$profile" use work
echo 'bad json' > "$profiles/work/comp.json"
"$profile" login 2>"$sandbox/error" | grep -Fx 'NEUZOT_PROFILE=default'
grep -q 'switch deferred' "$sandbox/error"
echo '{"gap_inner":9}' > "$profiles/work/comp.json"
echo '{"gap_inner":4}' > "$config/comp.json"
printf '%s\n' 'QT_QPA_PLATFORMTHEME=$(touch "$HOME/executed")' >> "$profiles/work/session.env"
# A legacy staged keymap must never override an explicitly selected profile.
echo '{"bindings":[{"mods":["super"],"key":"t","action":"spawn-terminal"}]}' > "$profiles/work/keybinds.json"
cp "$profiles/work/keybinds.json" "$config/keybinds.base"
echo '{"bindings":[],"version":2}' > "$config/keybinds.pending"
# Simulate a real session. The real systemd manager must never be contacted.
for name in systemctl dbus-update-activation-environment neuzot-wallpaper neuzot-store neuzot-drawer; do
    cat > "$bin/$name" <<'STUB'
#!/bin/bash
echo "${0##*/} $*" >> "$HOME/trace"
STUB
    chmod +x "$bin/$name"
done
cat > "$bin/neuzot-comp" <<'STUB'
#!/bin/bash
if [[ $* == "ipc status" ]]; then
    echo '{"ok":true,"socket":"neuzot-test","x11_display":":99"}'
elif [[ $* == "ipc session-start" ]]; then
    echo "$NEUZOT_PROFILE $WAYLAND_DISPLAY $DISPLAY $QT_FONT_DPI $GTK_IM_MODULE $XMODIFIERS $FCITX_ADDON_DIRS" > "$HOME/start"
else
    for _ in {1..100}; do
        if grep -q 'start --no-block neuzot-session.target' "$HOME/trace" 2>/dev/null; then exit 0; fi
        sleep 0.02
    done
    exit 1
fi
STUB
chmod +x "$bin/neuzot-comp"
python3 -c 'import os,socket; socket.socket(socket.AF_UNIX).bind(os.environ["NEUZOT_COMP_SOCK"])'
NEUZOT_SESSION_RESTORE=1 "$bin/neuzot-session"
grep -Fx "work neuzot-test :99 112 fcitx @im=fcitx /usr/lib64/fcitx5:$HOME/.local/lib/fcitx5" "$HOME/start"
[[ ! -e "$HOME/executed" ]]
cmp "$profiles/work/keybinds.json" "$HOME/Config/Input/Keyboard/keybinds.json"
cmp "$profiles/work/ui.json" "$HOME/Config/Shell/Drawer/ui.json"
cmp "$profiles/work/translate_popup.json" "$HOME/Config/Application/TranslatePopup/popup.json"
grep -Fx '{"bindings":[],"version":2}' "$config/keybinds.pending"
if grep -E 'neuzot-(store|drawer|wallpaper)' "$HOME/trace"; then exit 1; fi
grep -Fx '{"gap_inner":9}' "$HOME/Config/Compositor/comp.json"
grep -Fx '{"gap_inner":4}' "$profiles/default/comp.json"
"$profile" use default
"$profile" login | grep -Fx 'QT_FONT_DPI=140'
grep -Fx '{"gap_inner":4}' "$HOME/Config/Compositor/comp.json"
grep -Fx '{"bindings":[]}' "$HOME/Config/Input/Keyboard/keybinds.json"
echo '{"bindings":[],"custom":true}' > "$HOME/Config/Input/Keyboard/keybinds.json"
echo '{"bindings":[],"version":3}' > "$config/keybinds.pending"
"$bin/neuzot-session"
[[ -e $config/keybinds.pending ]]
grep -q custom "$HOME/Config/Input/Keyboard/keybinds.json"
echo 'PASS: user installation, private profiles, switch, recovery, keymap protection'
