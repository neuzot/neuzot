#!/usr/bin/env bash
# Read-only audit. --installed scans persistent startup files, never the active bus.
set -euo pipefail
cd "$(dirname "$0")/.."
pattern='clipboard[-]session|NEUZOT_CLIPBOARD_RESTORE[_]HINT|clipboard[_]session::|mod clipboard[_]session|wl[_]clipboard_rs|wl-clipboard[-]rs'
check_refs() {
    local rc=0
    grep -rIlE --exclude-dir=.git --exclude-dir=target --exclude-dir=node_modules \
        --exclude-dir=out --exclude-dir=.cache -- "$pattern" "$@" || rc=$?
    if ((rc == 0)); then echo "FAIL retired clipboard entry point found" >&2; return 1; fi
    if ((rc != 1)); then echo "FAIL incomplete clipboard startup scan" >&2; return "$rc"; fi
}
check_refs apps/neuzot-comp apps/neuzot-store
# Other programs have their own clipboard clients. Only the retired invocation
# and adapter environment switch matter for startup.
pattern='clipboard[-]session|NEUZOT_CLIPBOARD_RESTORE[_]HINT|clipboard[_]session::'
check_refs .
echo "PASS project sources, units, launchers, activation files and scripts"
case ${1:---project} in
    --project) exit 0 ;;
    --installed) ;;
    *) echo "usage: bash tools/check-clipboard-startup.sh [--project|--installed]" >&2; exit 2 ;;
esac
config=${XDG_CONFIG_HOME:-"$HOME/.config"}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
paths=(
    "$config"/{systemd,autostart,dbus-1,environment.d,neuzot,fish,plasma-workspace/env,uwsm}
    "$data"/{systemd,dbus-1,wayland-sessions,xsessions,applications}
    "$HOME"/{.local/bin,bin,.profile,.bashrc,.bash_profile,.bash_login,.zshrc,.zprofile,.zlogin,.xinitrc,.xprofile,.xsession,.xsessionrc}
    /etc/{systemd/user,systemd/user.control,dbus-1,xdg,profile,profile.d,environment,environment.d,X11/xinit,X11/xinitrc.d}
    /usr/{lib,lib64,local/lib,local/lib64,share,local/share}/systemd/user
    /usr/{lib,local/lib}/systemd/{user-generators,user-environment-generators}
    /usr/lib/environment.d
    /usr/{share,local/share}/{dbus-1,wayland-sessions,xsessions,applications}
    /usr/local/bin
)
IFS=: read -ra config_dirs <<< "${XDG_CONFIG_DIRS:-/etc/xdg}"
IFS=: read -ra data_dirs <<< "${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
for dir in "${config_dirs[@]}"; do paths+=("$dir"/{autostart,systemd/user,dbus-1}); done
for dir in "${data_dirs[@]}"; do paths+=("$dir"/{systemd/user,dbus-1/services,wayland-sessions,xsessions}); done
declare -A active=()
for path in "${paths[@]}"; do
    if [[ -e "$path" ]]; then active["$(realpath "$path")"]=1; fi
done
roots=("${!active[@]}")
check_refs "${roots[@]}"
# grep -r omits nested symlinks, including enabled user-service aliases.
while IFS= read -r -d '' path; do
    if [[ -f "$path" ]]; then active["$(realpath "$path")"]=1; fi
done < <(find "${roots[@]}" -type l -print0)
check_refs "${!active[@]}"
echo "PASS persistent user and system startup paths (${#roots[@]} unique roots plus linked files)"
