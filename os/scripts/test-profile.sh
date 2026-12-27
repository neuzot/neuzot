#!/usr/bin/env bash
# Profile migration runs entirely in an isolated home, with no session services.
set -euo pipefail
cd "$(dirname "$0")/../.."
profile=Session/bin/neuzot-profile
sandbox=$(mktemp -d)
trap 'rm -rf -- "$sandbox"' EXIT
export HOME="$sandbox/home space" XDG_CONFIG_HOME="$sandbox/xdg space"
legacy=$XDG_CONFIG_HOME/neuzot
profiles=$legacy/profiles
native=$HOME/Config
mouse=$HOME/.config/neuzot/mouse.json
mkdir -p "$legacy" "${mouse%/*}" "$native"/{Compositor,Input/Keyboard,Input/Bindings} \
    "$native"/{Application/TranslatePopup,Application/PingDial,Appearance/Wallpaper,Shell/Drawer}

check_snapshot() {
    local folder=$profiles/$1
    cmp "$native/Compositor/comp.json" "$folder/comp.json"
    cmp "$native/Input/Keyboard/keybinds.json" "$folder/keybinds.json"
    cmp "$native/Application/TranslatePopup/popup.json" "$folder/translate_popup.json"
    cmp "$mouse" "$folder/mouse.json"
}

# The original snapshots use flat names, including the popup switch in mouse.json.
echo '{"gap_inner":5}' > "$legacy/comp.json"
echo '{"bindings":[{"key":"t","mods":[],"action":"spawn-terminal"}]}' > "$legacy/keybinds.json"
echo '{"target":"ko"}' > "$legacy/translate_popup.json"
echo '{"language":"ko"}' > "$legacy/ui.json"
echo '/old wall.png' > "$legacy/current_wallpaper"
echo '{"popup_enabled":false}' > "$mouse"
echo '{"hold_ms":321}' > "$native/Input/Bindings/mouse.json"
echo '{"dead_px":55}' > "$native/Application/PingDial/pingdial.json"
touch "$legacy/config.json" "$native/Shell/Drawer/config.json"
"$profile" new current
"$profile" new old
for name in comp.json keybinds.json ui.json translate_popup.json current_wallpaper; do
    cmp "$legacy/$name" "$profiles/old/$name"
done
cmp "$mouse" "$profiles/old/mouse.json"
[[ ! -e $profiles/old/config.json && ! -e $profiles/old/pingdial.json ]]
rm "$profiles/old/current_wallpaper"

# Explicit resets defeat even malformed fallbacks. A missing native UI file
# still reads the legacy value and must remain absent after a failed switch.
echo '{}' > "$native/Compositor/comp.json"
echo '{"bindings":[]}' > "$native/Input/Keyboard/keybinds.json"
echo '{}' > "$native/Application/TranslatePopup/popup.json"
echo '/new wall.png' > "$native/Appearance/Wallpaper/current_wallpaper"
echo '{"popup_enabled":true}' > "$mouse"
echo 'invalid' > "$legacy/comp.json"
echo '{"language":"en"}' > "$legacy/ui.json"
"$profile" save
check_snapshot current
cmp "$native/Appearance/Wallpaper/current_wallpaper" "$profiles/current/current_wallpaper"
cmp "$legacy/ui.json" "$profiles/current/ui.json"

"$profile" use old
# Fail the final marker write, after the live files have been replaced.
mv "$profiles/.active" "$profiles/active.saved"
ln -s active.saved "$profiles/.active"
"$profile" login 2>"$sandbox/error" | grep -Fx 'NEUZOT_PROFILE=current'
grep -q 'switch deferred' "$sandbox/error"
[[ ! -e $native/Shell/Drawer/ui.json && -f $profiles/.next ]]
check_snapshot current
mv -T "$profiles/active.saved" "$profiles/.active"

"$profile" login | grep -Fx 'NEUZOT_PROFILE=old'
check_snapshot old
cmp "$native/Shell/Drawer/ui.json" "$profiles/old/ui.json"
cmp "$native/Appearance/Wallpaper/current_wallpaper" "$profiles/current/current_wallpaper"
grep -Fxq 'invalid' "$legacy/comp.json"
grep -Fxq '{"language":"en"}' "$legacy/ui.json"
grep -Fxq '{"hold_ms":321}' "$native/Input/Bindings/mouse.json"
grep -Fxq '{"dead_px":55}' "$native/Application/PingDial/pingdial.json"

"$profile" use current
"$profile" login | grep -Fx 'NEUZOT_PROFILE=current'
grep -Fxq '{}' "$native/Application/TranslatePopup/popup.json"
grep -Fxq '{"target":"ko"}' "$legacy/translate_popup.json"
grep -Fxq '{"bindings":[]}' "$native/Input/Keyboard/keybinds.json"
grep -Fxq '{"language":"en"}' "$native/Shell/Drawer/ui.json"

# Native errors must never silently select an older valid file.
echo '{}' > "$native/Input/Keyboard/keybinds.json"
if "$profile" save 2>/dev/null; then exit 1; fi
cp "$profiles/current/keybinds.json" "$native/Input/Keyboard/keybinds.json"
cp "$profiles/old/comp.json" "$legacy/comp.json"
mv "$native/Compositor" "$sandbox/other"
ln -s "$sandbox/other" "$native/Compositor"
if "$profile" save 2>/dev/null; then exit 1; fi
echo 'PASS: legacy and native profiles, resets, isolation and rollback'
