#!/usr/bin/env bash
# Run the two test or release binaries together. No desktop sockets,
# input devices, user state or host D-Bus are mounted in the test namespace.
set -euo pipefail
cd "$(dirname "$0")/.."
bin_dir=${1:?usage: bash tools/test-clipboard-boundaries.sh BINARY_DIRECTORY}
compositor="$bin_dir/neuzot-comp"
backend="$bin_dir/neuzot-store"
[[ -x "$compositor" && -x "$backend" ]]
umask 077
private=$(mktemp -d)
trap 'rm -rf -- "$private"' EXIT
rustc --edition=2024 tools/clipboard-test-client.rs -o "$private/xclient"
cat > "$private/probe.sh" <<'END_TEST'
set -euo pipefail
export XDG_RUNTIME_DIR=/tmp/runtime XDG_STATE_HOME=/tmp/state XDG_CONFIG_HOME=/tmp/config
export DISPLAY=:90 GIO_USE_VFS=local NO_AT_BRIDGE=1 GDK_BACKEND=x11 GTK_IM_MODULE=simple
export __GLX_VENDOR_LIBRARY_NAME=mesa LIBGL_ALWAYS_SOFTWARE=1 XDG_CACHE_HOME=/tmp/cache
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME"
state="$XDG_STATE_HOME/neuzot/clipboard/state.json"
cleanup() {
    rc=$?
    if [[ $rc != 0 ]]; then
        for f in /tmp/*.log; do echo "===$f==="; tail -16 "$f" || true; done
        if [[ -f "$state" ]]; then jq '[.revision,.current.id,.current.formats,.history|length]' "$state" || true; fi
    fi
    jobs -pr | xargs -r kill >/dev/null 2>&1 || true
    exit "$rc"
}
trap cleanup EXIT
Xvfb "$DISPLAY" -nolisten tcp -ac -screen 0 900x640x24 > /tmp/x.log 2>&1 &
for ((i=0;i<80;i++)); do [[ -S /tmp/.X11-unix/X90 ]] && break; sleep .025; done
/opt/bin/neuzot-store serve >/tmp/store.log 2>&1 &
store_pid=$!
gdbus wait --session --timeout 6 org.neuzot.Clipboard
neuzot-comp --backend winit >/tmp/comp.log 2>&1 &
comp_pid=$!
for ((i=0;i<120;i++)); do
    if status=$(neuzot-comp ipc status 2>/dev/null) && [[ $(jq -r '.xwayland_display // empty' <<<"$status") =~ ^:[0-9]+$ ]]; then break; fi
    sleep .04
done
export WAYLAND_DISPLAY="$(jq -er '.socket' <<<"$status")"
export DISPLAY="$(jq -er '.xwayland_display' <<<"$status")"
[[ "$DISPLAY" != :90 && -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]
echo "Isolated protocol test $WAYLAND_DISPLAY / $DISPLAY"
readwl() { timeout 3 wl-paste --type 'text/plain;charset=utf-8' -n 2>/dev/null; }
readx() { timeout 4 /probe/xclient; }
vault() { jq -r '.current.preview' "$state"; }
revision() { jq -r .revision "$state"; }
clipcall() {
    busctl --user call org.neuzot.Clipboard /org/neuzot/Clipboard org.neuzot.Clipboard "$@"
}
expect() {
    local value=$1
    shift
    local result='' attempt
    for ((attempt=0;attempt<70;attempt++)); do
        if result=$("$@" 2>/dev/null) && [[ $result == "$value" ]]; then return 0; fi
        sleep .035
    done
    echo "FAIL $* expected '$value', actual '$result'" >&2
    return 1
}
live_text() {
    printf '%s' "$1" | wl-copy --foreground --type 'text/plain;charset=utf-8' &
    owner=$!
}
wait_file() {
    for ((step=0;step<125;step++)); do
        [[ -f "$1" ]] && return 0
        sleep .02
    done
    echo "FAIL missing barrier: $1" >&2
    return 1
}
empty_seat() {
    for ((step=0;step<30;step++)); do
        if ! timeout 2 wl-paste --list-types >/dev/null 2>&1; then break; fi
        sleep .025
    done
    sleep .35
    local wl_status=0 x_status=0
    timeout 2 wl-paste --list-types >/dev/null 2>/tmp/empty.err || wl_status=$?
    readx >/dev/null 2>&1 || x_status=$?
    # Failure to connect or a timeout is not evidence of a vacant seat.
    if [[ $wl_status != 1 || $x_status != 2 ]] || ! grep -Fq "Nothing is copied" /tmp/empty.err; then
        echo "FAIL expected empty clipboard, got Wayland status $wl_status and X11 status $x_status" >&2
        return 1
    fi
}
stop_owner() {
    kill "$1"
    wait "$1" || :
}
slow_copy() {
    rm -f /tmp/{reading,release,finished}
    /probe/xclient --slow &
    slow_pid=$!
    wait_file /tmp/reading
}
# A genuine Wayland copy, a genuine X11 copy, then a compositor-provided
# restore after the X11 application goes away.
[[ $(revision) == 0 ]]
live_text 'native-A-한글'
expect 'native-A-한글' vault
expect 'native-A-한글' readx
[[ $(revision) == 1 ]]
original=$(jq -er '.current.id' "$state")
/probe/xclient 'X11-C-🙂' &
xpid=$!
expect 'X11-C-🙂' vault
expect 'X11-C-🙂' readwl
[[ $(revision) == 2 ]]
chosen=$(jq -er '.current.id' "$state")
stop_owner "$xpid"
expect 'X11-C-🙂' readwl
expect 'X11-C-🙂' readx
sleep .35
[[ $(revision) == 2 ]]
echo 'PASS wayland_x11_restore_generations 0 -> 1 -> 2 -> 2 (+1,+1,+0)'

# The source disappears after the compositor asked for its data but
# before it wrote any bytes. A previous clipboard must not come back.
live_text 'native-A-한글'
expect 'native-A-한글' vault
a_revision=$(revision)
slow_copy
stop_owner "$slow_pid"
empty_seat
[[ $(revision) == "$a_revision" ]]
echo 'PASS incomplete_b_after_a_leaves_seat_empty'

# XFixes identifies an owner even if it never returns a list of formats.
live_text 'before-no-targets'
expect 'before-no-targets' vault
before=$(revision)
/probe/xclient --no-targets &
unresponsive=$!
wait_file /tmp/claimed
for step in {1..60}; do
    if ! kill -0 "$owner" 2>/dev/null; then break; fi
    sleep .02
done
! kill -0 "$owner" 2>/dev/null || exit 1
stop_owner "$unresponsive"
empty_seat
[[ $(revision) == "$before" ]]
echo 'PASS x11_owner_without_targets_invalidates_previous_copy'

# No valid payload and no eligible automatic restore for an excluded offer.
for mime in text/plain application/x-kde-passwordManagerHint; do
    live_text "complete-$mime"
    expect "complete-$mime" vault
    before=$(revision)
    if [[ "$mime" == text/plain ]]; then
        wl-copy --foreground --type "$mime" </dev/null &
    else
        wl-copy --foreground --type "$mime" 'secret-placeholder' &
    fi
    skipped=$!
    for i in {1..60}; do
        if ! kill -0 "$owner" 2>/dev/null; then break; fi
        sleep .02
    done
    ! kill -0 "$owner" 2>/dev/null || exit 1
    sleep .15
    stop_owner "$skipped"
    empty_seat
    [[ $(revision) == "$before" ]]
done
echo 'PASS failed_and_excluded_sources_do_not_resurrect_history'

# C comes from a separate D-Bus connection while B's writer is blocked.
# C must be published before B is released, well inside the 3 s read timeout.
live_text 'active-A'
expect 'active-A' vault
before=$(revision)
slow_copy
sleep .08
start=$(date +%s%3N)
clipcall RestoreHistory t "$chosen" >/dev/null
expect 'X11-C-🙂' readwl
delay=$(( $(date +%s%3N) - start ))
[[ "$delay" -lt 1500 && ! -e /tmp/finished ]]
touch /tmp/release
wait_file /tmp/finished
sleep .45
[[ "$(readwl)" == 'X11-C-🙂' && "$(readx)" == 'X11-C-🙂' ]]
[[ $(revision) == "$((before+1))" && $(jq -r .current.id "$state") == "$chosen" ]]
stop_owner "$slow_pid"
echo "PASS foreign_dbus_change_cancels_pending_read delay_ms=$delay late_B_discarded"

# Verify that an explicit restore creates exactly one broker revision and no
# further imports, even for two consecutive history selections.
before=$(revision)
clipcall RestoreHistory t "$original" >/dev/null
expect 'native-A-한글' readwl
expect 'native-A-한글' readx
clipcall RestoreHistory t "$chosen" >/dev/null
expect 'X11-C-🙂' readwl
expect 'X11-C-🙂' readx
sleep .45
[[ $(revision) == "$((before+2))" ]]
clipcall ClearCurrent >/dev/null
empty_seat
[[ $(revision) == "$((before+3))" ]]
[[ $(jq '[.history[] | select(all(.formats[]; .size_bytes == 0))] | length' "$state") == 0 ]]
echo 'PASS history_restore_and_clear_no_feedback'

live_text 'explicit-clear'
expect 'explicit-clear' vault
wl-copy --clear
empty_seat
echo 'PASS native_explicit_clear_does_not_restore'

# All process IDs below belong to the separate PID namespace created by bwrap.
# A hung persistence service must not fill an application pipe and block paste.
live_text 'pause-baseline'
expect 'pause-baseline' vault
kill -STOP "$store_pid"
head -c 2097152 /dev/urandom >/tmp/outage
wl-copy --foreground --type application/octet-stream </tmp/outage &
binary_owner=$!
for step in {1..60}; do
    if timeout 1 wl-paste --list-types | grep -qx application/octet-stream; then break; fi
    sleep .02
done
timeout 1 wl-paste -n --type application/octet-stream | cmp -s /tmp/outage -
echo 'PASS paused_broker_direct_paste 2097152 bytes'
# The broker is still stopped. Allow the client to finish the capture pipe,
# then terminate the source and require the exact bytes from compositor RAM.
sleep .25
stop_owner "$binary_owner"
sleep .1
timeout 1 wl-paste -n --type application/octet-stream | cmp -s /tmp/outage -
echo 'PASS memory_restore_after_owner_exit_with_broker_stopped 2097152 bytes'
kill -KILL "$store_pid"
wait "$store_pid" 2>/dev/null || :
timeout 1 wl-paste -n --type application/octet-stream | cmp -s /tmp/outage -
/opt/bin/neuzot-store serve >/tmp/store2.log 2>&1 &
store_pid=$!
timeout 1 wl-paste -n --type application/octet-stream | cmp -s /tmp/outage -
gdbus wait --session --timeout 6 org.neuzot.Clipboard
timeout 1 wl-paste -n --type application/octet-stream | cmp -s /tmp/outage -
echo 'PASS direct_paste_across_broker_restart 2097152 bytes'
# Establish that persistence has caught up before the next independent
# restart. D-Bus name acquisition alone does not mean a commit is complete.
archived_size() { jq -er '.current.formats[0].size_bytes' "$state"; }
expect 2097152 archived_size
cmp -s /tmp/outage "$(dirname "$state")/payloads/$(jq -er '.current.formats[0].file_name' "$state")"
echo 'PASS asynchronous_archive_after_reconnect 2097152 bytes'
live_text 'before-offline'
expect 'before-offline' vault
kill -KILL "$store_pid"
wait "$store_pid" 2>/dev/null || :
live_text 'live-only-한글'
expect 'live-only-한글' readx
/probe/xclient 'X11-live-only' &
expect 'X11-live-only' readwl
echo 'PASS direct_paste_with_no_broker'
# Force the external change before re-registration. The synthetic
# compositor cannot process a signal, reconnect or query until resumed.
kill -STOP "$comp_pid"
/opt/bin/neuzot-store serve >/tmp/store3.log 2>&1 &
gdbus wait --session --timeout 6 org.neuzot.Clipboard
clipcall RestoreHistory t "$original" >/dev/null
kill -CONT "$comp_pid"
expect 'native-A-한글' readwl
expect 'native-A-한글' readx
echo 'PASS external_copy_before_broker_reregistration'
live_text 'reconnected'
expect 'reconnected' vault
stop_owner "$owner"
expect 'reconnected' readx
expect 'reconnected' readwl
echo 'PASS broker_restart_recovers_and_restores'
END_TEST
timeout 90 bwrap --unshare-all --new-session --die-with-parent --clearenv \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --tmpfs /tmp --dir /run --dir /var --dir /home/agent --chdir /home/agent \
  --ro-bind /etc/fonts /etc/fonts --ro-bind /etc/ld.so.cache /etc/ld.so.cache --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group \
  --ro-bind /etc/nsswitch.conf /etc/nsswitch.conf --ro-bind /etc/hosts /etc/hosts --ro-bind /etc/machine-id /etc/machine-id --ro-bind /etc/dbus-1 /etc/dbus-1 \
  --tmpfs /usr/share/glvnd/egl_vendor.d --ro-bind /usr/share/glvnd/egl_vendor.d/50_mesa.json /usr/share/glvnd/egl_vendor.d/50_mesa.json \
  --ro-bind "$HOME/.cache/neuzot-test/xvfb" /xvfb --ro-bind "$private" /probe \
  --ro-bind "$compositor" /opt/bin/neuzot-comp \
  --ro-bind "$backend" /opt/bin/neuzot-store \
  --setenv HOME /home/agent --setenv PATH /opt/bin:/xvfb/bin:/usr/bin --setenv LANG C.UTF-8 \
  --setenv LD_LIBRARY_PATH /xvfb/lib64 -- dbus-run-session -- bash /probe/probe.sh
