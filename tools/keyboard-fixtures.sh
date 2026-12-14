#!/usr/bin/env bash
# Synthetic keyboards for an empty lab home. Never use the operator's settings.
set -eu
root=${1:?expected an empty temporary directory}
test -d "$root"
kbd=$root/.local/src/KBD
state=$root/.local/state/rice-shell
test ! -e "$kbd" && test ! -e "$state/via-cache-gmk70.json" || exit 1
mkdir -p "$kbd" "$state"
cat > "$kbd/keyboards.json" <<'JSON'
{"keyboards":[
  {"id":"corne","name":"Corne","format":"qmk","keymap":"corne.c","rows":[{"keys":2}]},
  {"id":"m0110","name":"M0110","format":"vial_text","keymap":"m0110.md","rows":[{"keys":2}]},
  {"id":"gmk70","name":"GMK70","vendor":"FFFF","product":"FFFE","via_layout":"via.json","rows":[{"keys":2}]}
]}
JSON
cat > "$kbd/corne.c" <<'QMK'
const uint16_t keymaps[][MATRIX_ROWS][MATRIX_COLS] = {
    [0] = LAYOUT(KC_A, MO(1)),
    [1] = LAYOUT(KC_F1, KC_F2)
};
QMK
cat > "$kbd/m0110.md" <<'VIAL'
# Layer 0
| R0 | KC_A | MO(1) |
# Layer 1
| R0 | KC_F1 | KC_F2 |
VIAL
echo '{"layouts":{"LAYOUT":{"layout":[{"matrix":[0,0]},{"matrix":[0,1]}]}}}' > "$kbd/via.json"
echo '{"protocol_version":12,"layers":[[4,5],[58,59]]}' > "$state/via-cache-gmk70.json"
