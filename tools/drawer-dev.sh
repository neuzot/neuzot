#!/usr/bin/env bash
set -euo pipefail

unit=neuzot-drawer.service
local_dir="$HOME/.local/lib/neuzot-drawer-dev"
binary="$local_dir/neuzot-drawer"
runtime="${XDG_RUNTIME_DIR:?systemd 사용자 세션이 필요합니다}"
dropin="$runtime/systemd/user/$unit.d/90-drawer-watch.conf"
pending="$dropin.restoring"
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
    mv -fT "$stage" "$binary"
}

override() {
    printf '%s\n' '[Service]' 'ExecStart=' 'ExecStart=%h/.local/lib/neuzot-drawer-dev/neuzot-drawer --replace'
}

check_override() {
    [[ -f "$1" && ! -L "$1" ]] && cmp -s "$1" <(override) || fail "다른 설정을 보존합니다: $1"
}

restore() {
    if [[ -e "$dropin" ]]; then
        check_override "$dropin"
        [[ ! -e "$pending" ]] || fail "복구 중인 설정을 확인하세요: $pending"
        mv -T "$dropin" "$pending"
    fi
    # Keep a retry marker until systemd has applied the original configuration.
    [[ -e "$pending" ]] || return 0
    check_override "$pending"
    systemctl --user daemon-reload
    if [[ -e "$inactive" ]]; then
        systemctl --user stop "$unit"
    else
        systemctl --user restart "$unit"
    fi
    rm -f "$inactive" "$pending"
    echo '기존 Drawer 서비스로 복귀했습니다.'
}

finish_restart() {
    local result=$?
    if [[ -n "$stage" ]]; then rm -f "$stage"; fi
    if (( result != 0 )); then restore; fi
}

restart_drawer() {
    local pid
    [[ -x "$binary" ]] || fail '먼저 task drawer:install을 실행하세요.'
    [[ ! -e "$pending" ]] || fail '먼저 task drawer:restore를 실행하세요.'
    stage=''
    trap finish_restart EXIT
    if [[ -e "$dropin" ]]; then
        check_override "$dropin"
    else
        mkdir -p "$(dirname "$dropin")"
        if systemctl --user is-active --quiet "$unit"; then
            rm -f "$inactive"
        else
            touch "$inactive"
        fi
        stage=$(mktemp "$dropin.XXXXXXXX")
        override > "$stage"
        ln -T "$stage" "$dropin"
        systemctl --user daemon-reload
    fi
    systemctl --user restart "$unit"
    sleep 1
    pid=$(systemctl --user show "$unit" -p MainPID --value)
    [[ "/proc/$pid/exe" -ef "$binary" ]] || fail 'Drawer 서비스 실행 경로를 확인하세요.'
    echo "Drawer 적용 완료 (PID $pid)"
}

case "$1" in
    dev)
        lock_session
        command -v watchexec >/dev/null || fail 'Watchexec가 필요합니다.'
        [[ ! -e "$pending" ]] || fail '먼저 task drawer:restore를 실행하세요.'
        export DRAWER_WATCH_PID=$$
        trap 'trap "" INT TERM HUP; restore' EXIT
        trap 'exit 0' INT TERM HUP
        watchexec --watch Shell/Drawer --debounce 400ms --on-busy-update queue \
            --filter '*.rs' --filter '*.toml' --filter '*.wgsl' --filter '*.json' \
            --filter '**/assets/**' --ignore '**/target/**' --shell=none -- task drawer:apply
        ;;
    install|restart)
        # The watcher holds the lock across all its child tasks.
        if [[ -z ${DRAWER_WATCH_PID:-} ]]; then lock_session; fi
        "${1}_drawer"
        ;;
    restore) lock_session; restore ;;
    *) fail "알 수 없는 작업: $1" ;;
esac
