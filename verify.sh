#!/usr/bin/env bash
# 사용법: tools/verify.sh <crate>   (워커 --verify-cmd 및 agy 리뷰용, 출력 최소화)
set -uo pipefail
export CARGO_TERM_COLOR=never RUST_BACKTRACE=${RUST_BACKTRACE:-0}
crate="${1:?usage: verify.sh <crate>}"
fail=0

run() {
  local name=$1; shift
  local out rc
  out=$("$@" 2>&1); rc=$?
  if [[ ${NEUZOT_LAB:-0} == 1 ]]; then
    printf '%s\n' "$out" > "/out/$name.log"
  fi
  if [ $rc -eq 0 ]; then echo "PASS $name"
  else
    echo "FAIL $name"
    echo "$out" | grep -E 'error|warning:|FAILED|panicked|failures:' | head -n 20
    fail=1
  fi
}

target=(-p "$crate")
if [[ $crate == neuzot-lab || $crate == neuzot-keymap ]]; then
  # Development tools use their own manifests outside the desktop workspace.
  target=(--manifest-path "tools/$crate/Cargo.toml" --all-targets)
fi
run invariants bash check-invariants.sh
run check      cargo check  --locked "${target[@]}" --message-format short
run clippy     cargo clippy --locked "${target[@]}" --message-format short -- -D warnings
run test       cargo test   --locked "${target[@]}" -q
if [[ ${NEUZOT_LAB:-0} != 1 ]]; then
  git diff --stat -- . ':!Cargo.lock' | tail -n 15
fi
exit $fail
