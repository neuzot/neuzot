#!/usr/bin/env bash
set -euo pipefail
[[ ${NEUZOT_LAB:-} == 1 && $HOME == /home/agent && $PWD == /workspace && $1 == /opt/lab ]]
umask 077
export NEUZOT_TEXT_SOCKET="$XDG_RUNTIME_DIR/text.sock" XDG_SESSION_TYPE=wayland
export PATH="$HOME/bin:/target/debug:$PATH"
mkdir -p "$HOME/.config/rice-shell" "$HOME/bin"
printf '%s\n' '{"mode":"fast","target":"ko"}' > "$HOME/.config/rice-shell/translate_popup.json"
# Only the disposable Lab profile gets these two shortcuts.
mkdir -p "$HOME/.config/neuzot"
cat > "$HOME/.config/neuzot/keybinds.json" <<'JSON'
{
  "bindings": [
    {"mods": ["ctrl"], "key": "space", "action": "spawn neuzot-mouse-popup selection"},
    {"mods": ["ctrl", "shift"], "key": "space", "action": "spawn neuzot-mouse-popup cursor"}
  ]
}
JSON

cat > "$HOME/bin/neuzot-mouse-popup" <<'SH'
#!/bin/sh
set -eu
/target/debug/neuzot-mouse-popup "$@"
printf '%s\n' "$1" >> "$NEUZOT_SMOKE_DIR/commands"
SH
cat > "$HOME/bin/trans" <<'SH'
#!/bin/sh
set -eu
[ "$#" = 3 ] && [ "$1" = -b ] || exit 1
printf '%s\n' "$3" >> "$NEUZOT_SMOKE_DIR/translations"
printf 'local answer %s\n' "$3"
SH
cat > "$HOME/bin/wl-paste" <<'SH'
#!/bin/sh
for arg do
    case "$arg" in
        --primary|-p) echo PRIMARY >> "$NEUZOT_SMOKE_DIR/unexpected"; exit 1 ;;
    esac
done
exec /usr/bin/wl-paste "$@"
SH
cat > "$HOME/bin/grim" <<'SH'
#!/bin/sh
echo capture >> "$NEUZOT_SMOKE_DIR/unexpected"
exit 1
SH
chmod +x "$HOME"/bin/*
/usr/libexec/at-spi-bus-launcher --launch-immediately &
gdbus wait --session --timeout 5 org.a11y.Bus
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>'
/usr/libexec/at-spi2-registryd &
exec "$@"
