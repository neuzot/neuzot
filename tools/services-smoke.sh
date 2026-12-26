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
services=(store notify tray portal)
for name in "${services[@]}"; do
    "$bin/neuzot-$name" &
    pids+=("$!")
done
for name in org.neuzot.Store org.neuzot.Clipboard org.freedesktop.Notifications org.neuzot.Tray org.freedesktop.impl.portal.desktop.neuzot; do
    gdbus wait --session --timeout 5 "$name"
done
call() {
    gdbus call --session --timeout 4 --dest "$1" --object-path "$2" --method "$3" "${@:4}"
}
threads() {
    local i key value n
    for i in "${!services[@]}"; do
        n=
        while read -r key value; do
            if [[ $key == Threads: ]]; then n=$value; break; fi
        done <"/proc/${pids[i]}/status"
        [[ $n =~ ^[1-9][0-9]*$ ]]
        printf 'service=%s phase=%s threads=%s\n' "${services[i]}" "$1" "$n"
    done
}
threads ready
call org.neuzot.Store /org/neuzot/Store org.neuzot.Store.RefreshDesktopDevices >/dev/null
call org.neuzot.Clipboard /org/neuzot/Clipboard org.neuzot.Clipboard.GetCurrent >/dev/null
[[ ! -e "$XDG_STATE_HOME/neuzot/store.db" ]]
[[ "$(timeout 5 "$bin/neuzot-tray" count)" == 0 ]]
bus=org.freedesktop.Notifications
path=/org/freedesktop/Notifications
notify_cli() { timeout 5 "$bin/neuzot-notify" "$@"; }
notify() {
    local result
    result=$(call "$bus" "$path" "$bus.Notify" Harness "$1" '' "$2" body '[]' '{}' "$3") || return 1
    [[ $result =~ ^\(uint32\ ([1-9][0-9]*),\)$ ]] || { echo "Invalid Notify reply: $result" >&2; return 1; }
    printf '%s\n' "${BASH_REMATCH[1]}"
}
close_notification() { call "$bus" "$path" "$bus.CloseNotification" "$1" >/dev/null; }
signals="$HOME/notifications.log"
: >"$signals"
stdbuf -oL gdbus monitor --session --dest "$bus" --object-path "$path" >"$signals" &
monitor=$!
pids+=("$monitor")
wait_signal() {
    local deadline=$((SECONDS + 6))
    until grep -Fq -- "$1" "$signals"; do
        if ! kill -0 "$monitor" 2>/dev/null || (( SECONDS >= deadline )); then
            echo "Missing notification event: $1" >&2
            cat "$signals" >&2
            return 1
        fi
        sleep 0.05
    done
}
wait_signal "$bus is owned by"
[[ $(notify_cli dnd status) == 'dnd: off' ]]
notify_cli dnd on
[[ $(notify_cli dnd status) == 'dnd: on' ]]
first=$(notify 0 TestSummary 0)
replacement=$(notify "$first" Replacement 200)
[[ $replacement == "$first" ]]
# Observe actual expiry before reusing the ID. Polling Notify itself would reset its timer.
wait_signal "NotificationClosed (uint32 $first, uint32 1)"
second=$(notify "$first" AfterExpiry 0)
[[ $second != "$first" ]]
close_notification "$second"
wait_signal "NotificationClosed (uint32 $second, uint32 3)"
close_notification "$second"
third=$(notify "$second" AfterClose 0)
[[ $third != "$second" && $third != "$first" ]]
close_notification "$third"
# The next ordered close signal is a barrier for checking duplicate closes.
wait_signal "NotificationClosed (uint32 $third, uint32 3)"
[[ $(grep -Fc 'NotificationClosed (' "$signals") == 3 ]]
notify_cli history | grep -q TestSummary
echo 'PASS notification replacement, expiry, ID renewal and idempotent close'

query_tray() {
    [[ $(call org.neuzot.Tray /org/neuzot/Tray org.neuzot.Tray.Count) == '(uint32 0,)' ]]
}
query_portal() {
    call org.freedesktop.impl.portal.desktop.neuzot /org/freedesktop/portal/desktop \
        org.freedesktop.impl.portal.Settings.ReadAll "['org.freedesktop.appearance']" | grep -q color-scheme
}
query_notify() {
    [[ $(call "$bus" "$path" org.neuzot.Notifications.GetDnd) == '(true,)' ]]
}
jobs=()
for query in query_tray query_portal query_notify; do
    (
        for ((i = 0; i < 8; i++)); do
            "$query" || { echo "$query failed on attempt $((i + 1))" >&2; exit 1; }
        done
    ) &
    jobs+=("$!")
done
for pid in "${jobs[@]}"; do wait "$pid"; done
threads after_queries
notify_cli dnd off
[[ $(notify_cli dnd status) == 'dnd: off' ]]
echo 'PASS concurrent Tray, Portal and Notifications queries (8 each) and DND transitions'
if notify_cli history invalid 2>/dev/null; then exit 1; else [[ $? == 1 ]]; fi
notify_cli clear | grep -q cleared
history_after_clear=$(notify_cli history)
[[ -z "$history_after_clear" ]]
echo 'PASS Store, Clipboard registration, Tray, Notifications and Portal settings'
TEST
