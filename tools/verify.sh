#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."
if [[ ${NEUZOT_LAB:-0} == 1 && ${1:-} == neuzot-drawer ]]; then
    [[ $HOME == /home/agent ]] || exit 1
    bash tools/keyboard-fixtures.sh "$HOME"
fi
result=0
bash ./verify.sh "$@" || result=1
if [[ ${NEUZOT_RUN_GUI:-0} == 1 && ${NEUZOT_DEFER_GUI:-0} != 1 ]]; then
    bash tools/verify-gui.sh || result=1
fi
exit "$result"
