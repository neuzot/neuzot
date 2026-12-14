#!/usr/bin/env bash
# Run only against a new session bus and a disposable home directory.
set -euo pipefail
bin=$(realpath "${1:?expected build directory}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
env -i PATH=/usr/bin HOME="$tmp" XDG_RUNTIME_DIR="$tmp" XDG_STATE_HOME="$tmp/state" XDG_CONFIG_HOME="$tmp/config" \
  dbus-run-session -- bash -eu -o pipefail -s -- "$bin" <<'TEST'
bin=$1
pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    wait
}
trap cleanup EXIT
for name in store notify tray portal; do
    "$bin/neuzot-$name" &
    pids+=("$!")
done
for name in org.neuzot.Store org.neuzot.Clipboard org.freedesktop.Notifications org.neuzot.Tray org.freedesktop.impl.portal.desktop.neuzot; do
    gdbus wait --session --timeout 5 "$name"
done
call() {
    gdbus call --session --timeout 4 --dest "$1" --object-path "$2" --method "$3" "${@:4}"
}
store=(org.neuzot.Store /org/neuzot/Store)
call "${store[@]}" org.neuzot.Store.CreateSpace DesktopTest demo >/dev/null
call "${store[@]}" org.neuzot.Store.ListSpaces | grep -q DesktopTest
[[ "$("$bin/neuzot-tray" count)" == 0 ]]
"$bin/neuzot-notify" dnd on
call org.freedesktop.Notifications /org/freedesktop/Notifications org.freedesktop.Notifications.Notify \
    Harness 0 '' TestSummary body '[]' '{}' 100 >/dev/null
"$bin/neuzot-notify" history | grep -q TestSummary
if "$bin/neuzot-notify" history invalid 2>/dev/null; then exit 1; fi
"$bin/neuzot-notify" clear | grep -q cleared
history_after_clear=$("$bin/neuzot-notify" history)
[[ -z "$history_after_clear" ]]
call org.freedesktop.impl.portal.desktop.neuzot /org/freedesktop/portal/desktop org.freedesktop.impl.portal.Settings.ReadAll "['org.freedesktop.appearance']" | grep -q color-scheme
echo 'PASS Store, Clipboard registration, Tray, Notifications and Portal settings'
TEST
