#!/usr/bin/env bash
set -euo pipefail

unit=neuzot-drawer.service
local_dir="$HOME/.local/lib/neuzot-drawer-dev"
binary="$local_dir/neuzot-drawer"
candidate="$binary.next"
runtime="${XDG_RUNTIME_DIR:?systemd 사용자 세션이 필요합니다}"
config="${XDG_CONFIG_HOME:-$HOME/.config}"
dropin="$config/systemd/user/$unit.d/90-drawer-watch.conf"
legacy="$runtime/systemd/user/$unit.d/90-drawer-watch.conf"
trial="$runtime/systemd/user/$unit.d/91-drawer-trial.conf"
inactive="$runtime/neuzot-drawer-dev.inactive"

fail() {
    echo "$*" >&2
    exit 1
}

lock_session() {
    exec 9>>"$runtime/neuzot-drawer-watch.lock"
    flock -n 9 || fail '이미 감시 중입니다. 기존 터미널에서 Ctrl+C로 종료하세요.'
}

install_drawer() {
    local name helper link
    mkdir -p "$local_dir"
    # Drawer locates these helpers next to its own executable.
    for name in neuzot-terminal neuzot-mouse-popup neuzot-keyhub; do
        helper="/usr/bin/$name"
        link="$local_dir/$name"
        [[ -x "$helper" ]] || fail "실행 파일이 없습니다: $helper"
        if [[ -L "$link" ]]; then
            [[ $(readlink "$link") == "$helper" ]] || fail "다른 링크가 있습니다: $link"
        else
            ln -sT "$helper" "$link"
        fi
    done
    stage=$(mktemp "$local_dir/.neuzot-drawer.XXXXXXXX")
    trap 'rm -f "$stage"' EXIT
    install -m755 "$DRAWER_TARGET/preview/neuzot-drawer" "$stage"
    # A standalone install must not change what the next login starts.
    mv -fT "$stage" "$candidate"
}

override() {
    printf '%s\n' '[Service]' 'ExecStart='
    if [[ $1 == "$trial" ]]; then
        printf '%s\n' 'ExecStart=%h/.local/lib/neuzot-drawer-dev/neuzot-drawer.next --replace' 'Restart=no'
    else
        printf '%s\n' 'ExecStart=%h/.local/lib/neuzot-drawer-dev/neuzot-drawer --replace'
    fi
}

write_override() {
    local tmp
    mkdir -p "${1%/*}"
    tmp=$(mktemp "$1.XXXXXXXX")
    override "$1" > "$tmp"
    ln -T "$tmp" "$1"
    rm -f "$tmp"
}

check_overrides() {
    local path file
    for path in "$dropin" "$legacy" "$trial"; do
        for file in "$path" "$path.restoring"; do
            [[ -e "$file" || -L "$file" ]] || continue
            [[ -f "$file" && ! -L "$file" ]] && cmp -s "$file" <(override "$path") ||
                fail "다른 설정을 보존합니다: $file"
        done
    done
}

# Keep retry markers until systemd has applied the original configuration.
recover() {
    local path
    check_overrides
    for path in "$trial" "$dropin" "$legacy"; do
        if [[ $1 != restore && $path != "$trial" && -x "$binary" ]]; then continue; fi
        if [[ -e "$path" ]]; then mv -T "$path" "$path.restoring"; fi
    done
    [[ -e "$trial.restoring" || -e "$dropin.restoring" || -e "$legacy.restoring" ]] || return 0
    systemctl --user daemon-reload
    systemctl --user reset-failed "$unit" 2>/dev/null || true
    if [[ ! -e "$dropin" && -e "$inactive" ]]; then
        systemctl --user stop "$unit"
    else
        systemctl --user restart "$unit"
    fi
    if [[ ! -e "$dropin" ]]; then rm -f "$inactive"; fi
    if [[ -e "$trial.restoring" ]]; then rm -f "$candidate"; fi
    rm -f "$trial.restoring" "$dropin.restoring" "$legacy.restoring"
}

check_ready() {
    check_overrides
    [[ ! -e "$dropin.restoring" && ! -e "$legacy" && ! -e "$legacy.restoring" ]] ||
        fail '먼저 task drawer:restore를 실행하세요.'
    # A killed watcher may leave a trial in the current login session.
    if [[ -e "$trial" || -e "$trial.restoring" || ( -e "$dropin" && ! -x "$binary" ) ]]; then
        recover previous
    fi
}

restart_drawer() {
    local pid
    [[ -x "$candidate" || -x "$binary" ]] || fail '먼저 task drawer:install을 실행하세요.'
    if [[ ! -e "$dropin" ]]; then
        if systemctl --user is-active --quiet "$unit"; then
            rm -f "$inactive"
        else
            touch "$inactive"
        fi
    fi

    # Only a verified executable may replace the next login's Drawer.
    if [[ ! -x "$candidate" ]]; then ln -T "$binary" "$candidate"; fi
    trap 'trap "" INT TERM HUP; recover previous' EXIT
    trap 'exit 1' INT TERM HUP
    write_override "$trial"
    systemctl --user daemon-reload
    systemctl --user restart "$unit"
    sleep 1
    pid=$(systemctl --user show "$unit" -p MainPID --value)
    [[ "/proc/$pid/exe" -ef "$candidate" ]] || fail 'Drawer 서비스 실행 경로를 확인하세요.'

    if [[ "$candidate" -ef "$binary" ]]; then
        rm -f "$candidate"
    else
        mv -fT "$candidate" "$binary"
    fi
    if [[ ! -e "$dropin" ]]; then write_override "$dropin"; fi
    check_overrides
    mv -T "$trial" "$trial.restoring"
    systemctl --user daemon-reload
    rm -f "$trial.restoring"
    trap - EXIT INT TERM HUP
    echo "Drawer 적용 완료 (PID $pid). 감시 종료와 재부팅 후에도 유지됩니다."
}

case "$1" in
    dev)
        lock_session
        command -v watchexec >/dev/null || fail 'Watchexec가 필요합니다.'
        check_ready
        export DRAWER_WATCH_PID=$$
        trap 'exit 0' INT TERM HUP
        watchexec --watch Shell/Drawer --debounce 1000ms --on-busy-update queue \
            --filter '*.rs' --filter '*.toml' --filter '*.wgsl' --filter '*.json' \
            --filter '**/assets/**' --ignore '**/target/**' --shell=none -- task drawer:apply
        ;;
    install|restart)
        # The watcher holds the lock across all its child tasks.
        if [[ -z ${DRAWER_WATCH_PID:-} ]]; then lock_session; fi
        check_ready
        "${1}_drawer"
        ;;
    restore) lock_session; recover restore ;;
    *) fail "알 수 없는 작업: $1" ;;
esac
