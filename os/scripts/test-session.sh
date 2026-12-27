#!/usr/bin/env bash
# Exercise the actual image scripts with a private config and fake user manager.
set -euo pipefail
cd "$(dirname "$0")/../../Session/bin"
umask 077
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch" XDG_CONFIG_HOME="$scratch/config home" XDG_STATE_HOME="$scratch/state home" TRACE="$scratch/trace"
export PATH="$scratch:/usr/bin" NEUZOT_SESSION_RESTORE=1
export LINGER=yes REQUESTED=2
for name in systemctl systemd-run loginctl journalctl dbus-update-activation-environment \
            neuzot-comp neuzot-store neuzot-drawer neuzot-wallpaper sleep; do
    cat >"$scratch/$name" <<'STUB'
#!/bin/bash
set -eu
name=${0##*/}
echo "$name $*" >>"$TRACE"
case "$name ${1:-}" in
    'sleep .05') exec /usr/bin/sleep "$@" ;;
    'loginctl show-user') echo "$LINGER" ;;
    'systemd-run --user')
        printf '%s\0' "$@" >"$HOME/argv"
        [[ ${ADMISSION:-accept} == accept ]]
        ;;
    'systemctl --user')
        if [[ ${2:-} == show ]]; then
            if [[ ${MANAGER:-up} != up ]]; then exit 1; fi
            printf 'LoadState=%s\nActiveState=%s\nInvocationID=%s\n' \
                "${LOAD_STATE:-not-found}" "${ACTIVE_STATE:-inactive}" "${LIVE_INVOCATION:-}"
        fi
        ;;
    'neuzot-comp ipc')
        if [[ $REQUESTED == fail ]]; then exit 1; fi
        printf '{"ok":true,"requested":%s}\n' "$REQUESTED"
        ;;
esac
STUB
    chmod +x "$scratch/$name"
done

# Keep this test independent of the optional editors on the actual system.
mkdir "$scratch/editors"
sed 's|/usr/bin/neuzot-|$HOME/editors/neuzot-|g' neuzot-ctl >"$scratch/ctl"
for name in neuzot-mouse-settings neuzot-pingdial neuzot-mouse-popup neuzot-comp neuzot-drawer; do
    cat >"$scratch/editors/$name" <<'STUB'
#!/usr/bin/bash
printf '%s\0' "${0##*/}" "$@" >"$HOME/settings-argv"
STUB
    chmod +x "$scratch/editors/$name"
done
check_settings_list() {
    bash "$scratch/ctl" settings --list >"$scratch/settings-list"
    cmp - "$scratch/settings-list" <<EOF
{"id":"mouse","label":"Mouse buttons","available":$1}
{"id":"pingdial","label":"PingDial menu","available":$2}
{"id":"popup","label":"Translation popup","available":$3}
{"id":"compositor","label":"Windows and pointer","available":$4}
{"id":"shortcuts","label":"Keyboard shortcuts","available":$4}
{"id":"keyboard","label":"Keyboard layouts","available":$5}
{"id":"ui","label":"Drawer appearance","available":$5}
EOF
    test ! -e "$scratch/settings-argv"
}
check_settings_list true true true true true
for feature in compositor shortcuts; do
    bash "$scratch/ctl" settings "$feature" --get 'Super+q'
    printf '%s\0' neuzot-comp settings "$feature" --get 'Super+q' | cmp - "$scratch/settings-argv"
done
for feature in keyboard ui; do
    bash "$scratch/ctl" settings "$feature" --list
    printf '%s\0' neuzot-drawer "--$feature-settings" --list | cmp - "$scratch/settings-argv"
done
bash "$scratch/ctl" settings mouse --get open_px
printf '%s\0' neuzot-mouse-settings --get open_px | cmp - "$scratch/settings-argv"
bash "$scratch/ctl" settings pingdial --set browser.r '"two words"'
printf '%s\0' neuzot-pingdial --settings --set browser.r '"two words"' | cmp - "$scratch/settings-argv"
bash "$scratch/ctl" settings popup
printf '%s\0' neuzot-mouse-popup --settings | cmp - "$scratch/settings-argv"
bash "$scratch/ctl" settings popup --list
printf '%s\0' neuzot-mouse-popup --settings --list | cmp - "$scratch/settings-argv"
popup_args=(--set sample '"two words; $(echo literal) * $HOME"' '' $'한글\n"quotes"')
bash "$scratch/ctl" settings popup "${popup_args[@]}"
printf '%s\0' neuzot-mouse-popup --settings "${popup_args[@]}" | cmp - "$scratch/settings-argv"
rm -- "$scratch/settings-argv"
mv "$scratch/editors/neuzot-pingdial" "$scratch/"
check_settings_list true false true true true
cp "$scratch/editors/neuzot-mouse-popup" "$scratch/"
chmod -x "$scratch/editors/neuzot-mouse-popup"
mv "$scratch/editors/neuzot-mouse-settings" "$scratch/"
mkdir "$scratch/editors/neuzot-mouse-settings"
chmod -x "$scratch/editors/neuzot-comp" "$scratch/editors/neuzot-drawer"
check_settings_list false false false false false
for feature in mouse pingdial popup compositor shortcuts keyboard ui; do
    if bash "$scratch/ctl" settings "$feature" 2>/dev/null; then exit 1; else [[ $? == 127 ]]; fi
done
if bash "$scratch/ctl" settings unknown 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
if bash "$scratch/ctl" settings --list extra 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
test ! -e "$scratch/settings-argv"
echo "PASS: settings discovery, exact editor arguments and no PATH fallbacks"

startup() {
    : >"$TRACE"
    local output
    output=$(./neuzot-autostart)
    [[ -z $output ]]
    grep -qx 'systemctl --user start --no-block neuzot-session.target' "$TRACE"
    # The session target starts the daemons. Login must leave user data alone.
    if grep -Eq '^neuzot-(drawer|store|wallpaper) ' "$TRACE"; then exit 1; fi
}

startup
grep -qx 'neuzot-comp ipc session-start' "$TRACE"
grep -Eq '^dbus-update-activation-environment --systemd .*GTK_IM_MODULE.*QT_IM_MODULE.*XMODIFIERS' "$TRACE"
grep -Eq '^systemctl --user import-environment .*GTK_IM_MODULE.*QT_IM_MODULE.*XMODIFIERS' "$TRACE"
REQUESTED=0 startup
grep -qx 'neuzot-comp ipc session-start' "$TRACE"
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
test ! -e "$XDG_STATE_HOME/neuzot/jobs"
run=$(./neuzot-ctl job start compile --artifact "target/example output" -- /bin/example 'two words' '$HOME' '--flag' '' '100%s')
id=${run#Run ID: }
dir="$XDG_STATE_HOME/neuzot/jobs/$id"
mapfile -d '' -t args <"$scratch/argv"
[[ ${args[0]} == --user && ${args[1]} == --unit=neuzot-job-compile.service ]]
[[ ${args[-10]} == -- && ${args[-9]} == "$PWD/neuzot-ctl" && ${args[-8]} == _job-exec &&
   ${args[-7]} == "$dir" && ${args[-6]} == /bin/example && ${args[-5]} == 'two words' ]]
[[ ${args[-4]} == '$HOME' && ${args[-3]} == --flag && -z ${args[-2]} && ${args[-1]} == '100%s' ]]
for arg in --service-type=exec --slice=background.slice --same-dir --expand-environment=no \
           --property=StandardInput=null --property=StandardOutput=journal; do
    printf '%s\n' "${args[@]}" | grep -Fx -- "$arg" >/dev/null
done
[[ ${args[*]} == *'UnsetEnvironment=WAYLAND_DISPLAY '*NEUZOT_COMP_SOCK*QT_QPA_PLATFORM* ]]
[[ ${args[*]} != *--scope* && ${args[*]} != *--pty* && ${args[*]} != *session.target* ]]
./neuzot-ctl job list
./neuzot-ctl job logs before-records
./neuzot-ctl job status compile
./neuzot-ctl job stop compile
grep -Fx 'systemctl --user list-units --all --no-pager neuzot-job-*.service' "$TRACE" >/dev/null
grep -Fx 'journalctl --user --no-pager --unit=neuzot-job-before-records.service' "$TRACE" >/dev/null
grep -Fx 'systemctl --user --no-pager status neuzot-job-compile.service' "$TRACE" >/dev/null
grep -Fx 'systemctl --user stop neuzot-job-compile.service' "$TRACE" >/dev/null
echo 'PASS: Recovery, opt-out, autostart failures and independent background job arguments'

# Exercise the actual service entry point with a synthetic command; only
# service-manager admissions and observations are stubbed.
[[ $(stat -c %a "$dir") == 700 && $(stat -c %a "$dir/state" "$dir/output.log" | sort -u) == 600 ]]
./neuzot-ctl job inspect "$id" | grep -Fx 'state=pending' >/dev/null
./neuzot-ctl job inspect "$id" | grep -Fx "artifact=$PWD/target/example output" >/dev/null
grep -Fqx -- "$id"$'\tcompile\tpending' < <(./neuzot-ctl job runs compile)
if ./neuzot-ctl job runs compile extra >/dev/null; then exit 1; fi
if ./neuzot-ctl job inspect ../escape 2>/dev/null; then exit 1; fi
if ./neuzot-ctl job inspect run-20000101T000000000000000-NOTAREALRUN1 2>/dev/null; then exit 1; fi
INVOCATION_ID=first ./neuzot-ctl _job-exec "$dir" /usr/bin/printf '%s\n' 'synthetic build output'
./neuzot-ctl job inspect "$id" | grep -Fx 'state=finished' >/dev/null
./neuzot-ctl job inspect "$id" | grep -Fx 'detail=0' >/dev/null
[[ $(./neuzot-ctl job logs "$id") == 'synthetic build output' ]]
[[ $(./neuzot-ctl job logs compile) == 'synthetic build output' ]]
if grep -RFq -- '100%s' "$dir"; then exit 1; fi
# Receipt and logs remain after the fake manager stops answering.
MANAGER=down ./neuzot-ctl job inspect "$id" | grep -Fx 'state=finished' >/dev/null

second=$(./neuzot-ctl job start compile -- /usr/bin/false)
second=${second#Run ID: }
dir2="$XDG_STATE_HOME/neuzot/jobs/$second"
[[ $second != "$id" ]]
if INVOCATION_ID=second ./neuzot-ctl _job-exec "$dir2" /usr/bin/false; then exit 1; fi
./neuzot-ctl job inspect "$second" | grep -Fx 'state=failed' >/dev/null
./neuzot-ctl job inspect "$second" | grep -Fx 'detail=1' >/dev/null
bounded=$(./neuzot-ctl job runs --limit 1 compile)
[[ $bounded == "RUN ID"$'\tNAME\tSTATE\n'"$second"$'\tcompile\tfailed' ]]
if ./neuzot-ctl job runs --limit 0 >/dev/null; then exit 1; fi
[[ $(./neuzot-ctl job logs "$id") == 'synthetic build output' ]]

if ADMISSION=refuse ./neuzot-ctl job start refused -- /usr/bin/true >"$scratch/refused"; then exit 1; fi
refused=$(<"$scratch/refused")
./neuzot-ctl job inspect "${refused#Run ID: }" | grep -Fx 'detail=start-refused' >/dev/null

third=$(./neuzot-ctl job start monitor -- /usr/bin/true)
third=${third#Run ID: }
dir3="$XDG_STATE_HOME/neuzot/jobs/$third"
printf 'running\tmeasured-invocation\n' >"$dir3/state"
LOAD_STATE=loaded ACTIVE_STATE=active LIVE_INVOCATION=measured-invocation \
    ./neuzot-ctl job inspect "$third" | grep -Fx 'state=running' >/dev/null
LOAD_STATE=loaded ACTIVE_STATE=active LIVE_INVOCATION=another-invocation \
    ./neuzot-ctl job inspect "$third" | grep -Fx 'state=interrupted' >/dev/null
MANAGER=down ./neuzot-ctl job inspect "$third" | grep -Fx 'state=unverified' >/dev/null
printf '%s\n' 'boot-from-before-restart' >"$dir3/boot"
./neuzot-ctl job inspect "$third" | grep -Fx 'detail=reboot' >/dev/null
# Explicit artifact is a reference to a real synthetic output, not a copy.
ctl="$PWD/neuzot-ctl"
mkdir -p "$scratch/project"
artifact_run=$(cd "$scratch/project" && "$ctl" job start document --artifact "render result.txt" -- /usr/bin/true)
artifact_run=${artifact_run#Run ID: }
artifact_dir="$XDG_STATE_HOME/neuzot/jobs/$artifact_run"
(cd "$scratch/project" && INVOCATION_ID=render "$ctl" _job-exec "$artifact_dir" /usr/bin/bash -c \
    'printf "original result\n" > "render result.txt"')
artifact=$(./neuzot-ctl job inspect "$artifact_run" | sed -n 's/^artifact=//p')
[[ $artifact == "$scratch/project/render result.txt" && $(<"$artifact") == 'original result' ]]
[[ ! -e "$artifact_dir/render result.txt" ]]

fourth=$(./neuzot-ctl job start stop-me -- /usr/bin/true)
fourth=${fourth#Run ID: }
dir4="$XDG_STATE_HOME/neuzot/jobs/$fourth"
INVOCATION_ID=signal-test ./neuzot-ctl _job-exec "$dir4" /usr/bin/bash -c \
    'printf "synthetic progress\n"; while :; do /usr/bin/sleep .03; done' &
worker=$!
for (( n=0; n<100; n++ )); do
    [[ -s $dir4/output.log ]] && break
    /usr/bin/sleep .02
done
if [[ ! -s $dir4/output.log ]]; then kill -TERM "$worker"; wait "$worker" || true; exit 1; fi
LOAD_STATE=loaded ACTIVE_STATE=active LIVE_INVOCATION=signal-test \
    ./neuzot-ctl job inspect "$fourth" | grep -Fx 'state=running' >/dev/null
kill -TERM "$worker"
if wait "$worker"; then exit 1; else [[ $? == 143 ]]; fi
./neuzot-ctl job inspect "$fourth" | grep -Fx 'detail=signal' >/dev/null
[[ $(./neuzot-ctl job logs "$fourth") == 'synthetic progress' ]]

# A refused local-record write cannot start an unrecorded service.
: >"$scratch/not-a-directory"
before=$(wc -l <"$TRACE")
if XDG_STATE_HOME="$scratch/not-a-directory" ./neuzot-ctl job start unwritable -- /usr/bin/true 2>/dev/null; then exit 1; fi
if tail -n "+$((before+1))" "$TRACE" | grep 'systemd-run '; then exit 1; fi
# Bound binary log growth without killing or changing the original command.
log_cap=$((2 * 1024 * 1024))
large=$(./neuzot-ctl job start quota-large -- /usr/bin/true)
large=${large#Run ID: }
large_dir="$XDG_STATE_HOME/neuzot/jobs/$large"
if INVOCATION_ID=large ./neuzot-ctl _job-exec "$large_dir" /usr/bin/bash -c \
    '/usr/bin/head -c "$1" /dev/zero; printf reached >"$2"; exit 23' _ \
    "$((log_cap * 3 + 1))" "$scratch/continued-past-cap"
then
    exit 1
else
    [[ $? == 23 ]]
fi
[[ $(<"$scratch/continued-past-cap") == reached ]]
actual=$(wc -c <"$large_dir/output.log")
(( actual > log_cap && actual < log_cap + 160 ))
cmp -n "$log_cap" "$large_dir/output.log" /dev/zero
tail -c "+$((log_cap+1))" "$large_dir/output.log" | grep -F 'Neuzot: log truncated' >/dev/null
./neuzot-ctl job inspect "$large" | grep -Fx 'log_truncated=yes' >/dev/null
./neuzot-ctl job inspect "$large" | grep -Fx 'detail=23' >/dev/null
[[ ! -e $large_dir/.output && ! -e $large_dir/log-incomplete ]]

exact=$(./neuzot-ctl job start quota-exact -- /usr/bin/true)
exact=${exact#Run ID: }
exact_dir="$XDG_STATE_HOME/neuzot/jobs/$exact"
INVOCATION_ID=exact ./neuzot-ctl _job-exec "$exact_dir" \
    /usr/bin/head -c "$log_cap" /dev/zero
[[ $(wc -c <"$exact_dir/output.log") == "$log_cap" ]]
[[ ! -e $exact_dir/log-truncated && ! -e $exact_dir/log-incomplete ]]
./neuzot-ctl job inspect "$exact" | grep -Fx 'state=finished' >/dev/null

# Two concurrent admissions cannot claim the final slot. No old run is pruned.
export XDG_STATE_HOME="$scratch/quota state"
quota_root="$XDG_STATE_HOME/neuzot/jobs"
mkdir -p -- "$quota_root"
for (( i=1; i<=63; i++ )); do
    printf -v token '%012d' "$i"
    mkdir -- "$quota_root/run-20261216T030405123456789-$token"
done
sentinel="$quota_root/run-20261216T030405123456789-000000000001/output.log"
printf 'preserved\n' >"$sentinel"
./neuzot-ctl job start racer-a -- /usr/bin/true >"$scratch/racer-a" 2>&1 & a=$!
./neuzot-ctl job start racer-b -- /usr/bin/true >"$scratch/racer-b" 2>&1 & b=$!
winners=0
for racer in "$a" "$b"; do
    if wait "$racer"; then winners=$((winners+1)); fi
done
[[ $winners == 1 ]]
[[ $(find "$quota_root" -mindepth 1 -maxdepth 1 -type d | wc -l) == 64 ]]
[[ $(<"$sentinel") == preserved ]]
grep -F 'record limit reached' "$scratch"/racer-{a,b} >/dev/null
echo 'PASS: Bounded binary logs, exact limit, unaltered program exit and concurrent record quota'

echo 'PASS: Durable run IDs, private logs, explicit artifact reference and evidence-based job states'
