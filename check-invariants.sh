#!/usr/bin/env bash
# 기능 디렉터리의 이름과 깊이에 의존하지 않고 Cargo의 실제 대상을 검사한다.
set -euo pipefail
meta=$(cargo metadata --format-version 1 --no-deps --locked)

# 실행 앱 간 직접 의존을 금지한다. 기존 번역 팝업의 설정 API만 공유한다.
bad=$(jq -r '
  [.packages[] | select(any(.targets[]; .kind | index("bin")))] as $apps
  | $apps[] as $from
  | $from.dependencies[] as $dep
  | select($apps | any(.name == $dep.name))
  | select(($dep.name == "neuzot-translate-popup" and
      (["neuzot-drawer","neuzot-mouse","neuzot-pingdial"] | index($from.name))) | not)
  | "\($from.name) -> \($dep.name)"' <<<"$meta")

# 기본 프로토콜은 serde만 필요하다. PingDial 전송 계층은 선택 기능이다.
proto=$(jq -r '
  .packages[] | select(.name=="neuzot-proto")
  | .dependencies[] | select(.kind==null)
  | select(.name != "serde" and .name != "serde_derive")
  | select((.optional and (.name == "rustix" or .name == "serde_json")) | not)
  | .name' <<<"$meta")

[ -z "$bad" ]   || { echo "FAIL invariant-1:"; echo "$bad"; exit 1; }
[ -z "$proto" ] || { echo "FAIL invariant-2: $proto"; exit 1; }
echo "PASS invariants"
