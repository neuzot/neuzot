#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
xremap --allow-launch true --validate-config xremap-d100h.yml
# Keep all media calls off the real session bus.
mock=$(mktemp -d)
trap 'rm -f "$mock/busctl"; rmdir "$mock"' EXIT
cat > "$mock/busctl" <<'MOCK'
#!/usr/bin/env bash
    case "$3" in
        --list) printf '%s\n' org.mpris.MediaPlayer2.{idle,paused,broken,active} ;;
        get-property)
            case "$4" in
                *.idle) echo 's "Stopped"' ;;
                *.paused) echo 's "Paused"' ;;
                *.active) [[ ${paused_only:-0} == 0 ]] || exit 1; echo 's "Playing"' ;;
                *) exit 1 ;;
            esac ;;
        call) echo "$4 $7" ;;
        *) exit 2 ;;
    esac
MOCK
chmod +x "$mock/busctl"
export PATH="$mock:$PATH"
for pair in previous:Previous next:Next play-pause:PlayPause; do
    [[ $(./neuzot-d100h "${pair%:*}") == "org.mpris.MediaPlayer2.active ${pair#*:}" ]]
done
[[ $(paused_only=1 ./neuzot-d100h play-pause) == 'org.mpris.MediaPlayer2.paused PlayPause' ]]
if ./neuzot-d100h unknown 2>/dev/null; then exit 1; fi
echo 'D100H tests passed'
