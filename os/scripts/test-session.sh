#!/usr/bin/env bash
# Exercise the actual image scripts with a private config and fake user manager.
set -euo pipefail
cd "$(dirname "$0")/../rootfs/usr/local/bin"
umask 077
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config home" TRACE="$scratch/trace"
export PATH="$scratch:/usr/bin" NEUZOT_SESSION_RESTORE=1
export LINGER=yes REQUESTED=2
for name in systemctl systemd-run loginctl journalctl dbus-update-activation-environment \
            neuzot-comp neuzot-store neuzot-drawer sleep; do
    cat >"$scratch/$name" <<'STUB'
#!/bin/bash
set -eu
name=${0##*/}
echo "$name $*" >>"$TRACE"
case "$name $1" in
    'loginctl show-user') echo "$LINGER" ;;
    'systemd-run --user') printf '%s\0' "$@" >"$HOME/argv" ;;
    'neuzot-comp ipc')
        if [[ $REQUESTED == fail ]]; then exit 1; fi
        printf '{"ok":true,"requested":%s}\n' "$REQUESTED"
        ;;
esac
STUB
    chmod +x "$scratch/$name"
done

startup() {
    : >"$TRACE"
    # Command substitution waits for the demo seed subshell's output pipe.
    local output
    output=$(./neuzot-autostart)
    grep -qx 'systemctl --user start --no-block neuzot-session.target' "$TRACE"
}

startup
grep -qx 'neuzot-comp ipc session-start' "$TRACE"
grep -Eq '^dbus-update-activation-environment --systemd .*GTK_IM_MODULE.*QT_IM_MODULE.*XMODIFIERS' "$TRACE"
grep -Eq '^systemctl --user import-environment .*GTK_IM_MODULE.*QT_IM_MODULE.*XMODIFIERS' "$TRACE"
if grep -q 'locus open' "$TRACE"; then exit 1; fi
REQUESTED=0 startup
grep -qx 'neuzot-drawer ipc locus open' "$TRACE"
REQUESTED=fail startup 2>"$scratch/failure"
grep -q 'recovery unavailable' "$scratch/failure"
./neuzot-ctl session disable >/dev/null
startup
if grep -q 'session-start' "$TRACE"; then exit 1; fi
./neuzot-ctl session enable >/dev/null
NEUZOT_SESSION_RESTORE=0 startup
if grep -q 'session-start' "$TRACE"; then exit 1; fi
startup
grep -qx 'neuzot-comp ipc session-start' "$TRACE"
grep -Eq '^dbus-update-activation-environment --systemd .*GTK_IM_MODULE.*QT_IM_MODULE.*XMODIFIERS' "$TRACE"
grep -Eq '^systemctl --user import-environment .*GTK_IM_MODULE.*QT_IM_MODULE.*XMODIFIERS' "$TRACE"
./neuzot-ctl session status >/dev/null
grep -qx 'neuzot-comp ipc session-status' "$TRACE"
if ./neuzot-ctl session disable unexpected 2>/dev/null; then exit 1; fi
test ! -e "$XDG_CONFIG_HOME/neuzot/session.disabled"

if LINGER=no ./neuzot-ctl job start compile -- make 2>"$scratch/error"; then exit 1; fi
grep -q 'job enable' "$scratch/error"
for bad in '' '--system' 'a/b' 'x y' '*.service' '..' 'x;true'; do
    if ./neuzot-ctl job start "$bad" -- make 2>/dev/null; then exit 1; fi
done
if ./neuzot-ctl job start compile -- 2>/dev/null; then exit 1; fi
if ./neuzot-ctl job start compile make 2>/dev/null; then exit 1; fi
if grep -qE 'enable-linger|^systemd-run ' "$TRACE"; then exit 1; fi
./neuzot-ctl job enable
grep -qx "loginctl enable-linger $UID" "$TRACE"
./neuzot-ctl job start compile -- /bin/example 'two words' '$HOME' '--flag' '' '100%s'
mapfile -d '' -t args <"$scratch/argv"
[[ ${args[0]} == --user && ${args[1]} == --unit=neuzot-job-compile.service ]]
[[ ${args[-7]} == -- && ${args[-6]} == /bin/example && ${args[-5]} == 'two words' ]]
[[ ${args[-4]} == '$HOME' && ${args[-3]} == --flag && -z ${args[-2]} && ${args[-1]} == '100%s' ]]
for arg in --service-type=exec --slice=background.slice --same-dir --expand-environment=no \
           --property=StandardInput=null --property=StandardOutput=journal; do
    printf '%s\n' "${args[@]}" | grep -Fx -- "$arg" >/dev/null
done
[[ ${args[*]} == *'UnsetEnvironment=WAYLAND_DISPLAY '*NEUZOT_COMP_SOCK*QT_QPA_PLATFORM* ]]
[[ ${args[*]} != *--scope* && ${args[*]} != *--pty* && ${args[*]} != *session.target* ]]
./neuzot-ctl job list
./neuzot-ctl job logs compile
./neuzot-ctl job status compile
./neuzot-ctl job stop compile
grep -Fx 'systemctl --user list-units --all --no-pager neuzot-job-*.service' "$TRACE" >/dev/null
grep -Fx 'journalctl --user --no-pager --unit=neuzot-job-compile.service' "$TRACE" >/dev/null
grep -Fx 'systemctl --user --no-pager status neuzot-job-compile.service' "$TRACE" >/dev/null
grep -Fx 'systemctl --user stop neuzot-job-compile.service' "$TRACE" >/dev/null
echo 'PASS: Recovery, opt-out, autostart failures and independent background job arguments'
