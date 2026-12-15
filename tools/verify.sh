#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."
if [[ ${NEUZOT_LAB:-0} == 1 && ${1:-} == neuzot-drawer ]]; then
    [[ $HOME == /home/agent ]] || exit 1
    bash tools/keyboard-fixtures.sh "$HOME"
fi
result=0
bash ./verify.sh "$@" || result=1
exit "$result"
