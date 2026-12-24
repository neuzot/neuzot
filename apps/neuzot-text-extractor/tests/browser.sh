#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/profile"
env -i PATH=/usr/bin:/bin HOME="$tmp" XDG_RUNTIME_DIR="$tmp" DBUS_SESSION_BUS_ADDRESS="unix:path=$tmp/none" \
    timeout 30 firefox-devedition -headless -no-remote -profile "$tmp/profile" -screenshot "$tmp/test.png" "file://$PWD/tests/browser.html"
python3 - "$tmp/test.png" <<'PY'
from PIL import Image
import sys
assert Image.open(sys.argv[1]).convert("RGB").getpixel((0,0)) == (0,119,0)
print("PASS Firefox DOM")
PY

chromium=${CHROMIUM:-/var/lib/flatpak/app/org.chromium.Chromium/current/active/files/chromium/chrome}
if test -x "$chromium"; then
    env -i PATH=/usr/bin:/bin HOME="$tmp" XDG_RUNTIME_DIR="$tmp" DBUS_SESSION_BUS_ADDRESS="unix:path=$tmp/none" \
        timeout 30 "$chromium" --headless --disable-background-networking --no-first-run --disable-gpu \
        --user-data-dir="$tmp/chromium" --screenshot="$tmp/chromium.png" "file://$PWD/tests/browser.html"
    python3 - "$tmp/chromium.png" <<'PY'
from PIL import Image
import sys
assert Image.open(sys.argv[1]).convert("RGB").getpixel((0,0)) == (0,119,0)
print("PASS Chromium DOM")
PY
fi
