#!/usr/bin/env bash
# Cargo/guppy가 실제로 해석한 의존성·feature 그래프로 Neuzot 핵심 아키텍처 불변식을 검사한다.
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
exec cargo run --quiet --locked --manifest-path "$root/Cargo.toml" -p neuzot-arch-check -- \
  check --manifest-path "$root/Cargo.toml" "$@"
