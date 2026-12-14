#!/usr/bin/env bash
# 불변식 1(apps 간 의존 금지), 2(neuzot-proto 순수성) 기계 검사. LLM 불필요.
set -euo pipefail
meta=$(cargo metadata --format-version 1 --no-deps)

# 불변식 1: apps/* -> apps/* 의존 금지
bad=$(echo "$meta" | jq -r '
  [.packages[] | {name, path: .manifest_path, deps: [.dependencies[].name]}] as $p
  | ($p | map(select(.path | test("/apps/"))) | map(.name)) as $apps
  | $p[] | select(.path | test("/apps/"))
  | . as $x | ($x.deps - ($x.deps - $apps))[] | "\($x.name) -> \(.)"')

# 불변식 2: neuzot-proto는 serde 계열만 (허용 목록은 필요 시 수정)
proto=$(echo "$meta" | jq -r '.packages[] | select(.name=="neuzot-proto")
  | .dependencies[] | select(.kind==null) | .name' | grep -vxE 'serde|serde_derive' || true)

[ -z "$bad" ]   || { echo "FAIL invariant-1:"; echo "$bad"; exit 1; }
[ -z "$proto" ] || { echo "FAIL invariant-2: $proto"; exit 1; }
echo "PASS invariants"
