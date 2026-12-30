#!/usr/bin/env bash
# Cargo가 실제로 해석한 의존성 트리와 기본 feature를 기반으로
# Neuzot 고유의 아키텍처 불변식만 최소한으로 검사한다.
set -euo pipefail

host=$(rustc -vV | awk '/^host:/{print $2}')
[ -n "$host" ] || { echo "FAIL host-triple: unable to detect rustc host"; exit 1; }

meta=$(cargo metadata --format-version 1 --locked --filter-platform "$host")

# 워크스페이스 멤버 패키지명 수집
mapfile -t ws_pkgs < <(
  jq -r '
    ([.packages[] | {(.id): .name}] | add) as $names
    | .workspace_members[] | $names[.]
  ' <<<"$meta" | sort -u
)
[ "${#ws_pkgs[@]}" -gt 0 ] || { echo "FAIL workspace: no workspace members found"; exit 1; }

declare -A ws_set=()
for pkg in "${ws_pkgs[@]}"; do
  ws_set["$pkg"]=1
done

failures=0
fail() {
  echo "FAIL $1: $2"
  failures=$((failures + 1))
}

# 검사 대상·허용 목록에 명시된 패키지가 사라지거나 이름이 바뀌면 즉시 실패한다.
require_pkg() {
  local pkg
  for pkg in "$@"; do
    if [ -z "${ws_set[$pkg]:-}" ]; then
      fail "missing-package" "$pkg is not in workspace_members"
    fi
  done
}

# 지정 패키지의 실제 해석 의존성(운영 normal + 빌드 build, 개발 dev 제외) 크레이트명을 반환한다.
tree_crates() {
  local depth=$1
  shift
  local args=(cargo tree --locked --target "$host" -e normal,build --prefix none -f '{p}')
  [ -n "$depth" ] && args+=(--depth "$depth")
  "${args[@]}" "$@" | awk '!/^\[/ && NF { print $1 }' | sort -u
}

# 지정 패키지의 기본 feature 해석 결과를 반환한다(운영·빌드 기준, dev 제외).
default_features() {
  local pkg=$1
  cargo tree --locked --target "$host" -p "$pkg" -e normal,build --depth 0 --prefix none -f '{f}' \
    | tr ',' '\n' | awk 'NF' | sort -u
}

# UI·컴포지터·표시 계층으로 허용된 소수 패키지.
# 이 목록 외의 모든 비-테스트 운영 패키지는 자동으로 헤드리스 검사 대상이 된다.
ui_allowed_pkgs=(
  # 컴포지터 및 Wayland 전용 오버레이
  neuzot-comp
  neuzot-lock
  neuzot-notify
  # UI 호스트·전용 창·UI 기반 크레이트
  neuzot-drawer
  neuzot-translate-popup
  neuzot-keyhub-prompt
  neuzot-polkit
  neuzot-portal
  neuzot-image-viewer
  neuzot-mouse
  neuzot-view-host
  neuzot-view-host-core
  neuzot-config-editor
  neuzot-ui
)

# 핵심 계약·순수 도메인·기본 비활성 feature 검사 대상
contract_pkgs=(
  neuzot-proto
  neuzot-form-model
  neuzot-translation
  neuzot-llm
  neuzot-keyhub-client
)
feature_guard_pkgs=(
  neuzot-proto
  neuzot-shell-common
  neuzot-translation-client
  neuzot-ui
  neuzot-drawer
  neuzot-memo
  neuzot-ai-chat
  neuzot-view-host
)

require_pkg "${ui_allowed_pkgs[@]}" "${contract_pkgs[@]}" "${feature_guard_pkgs[@]}" neuzot-keyhub neuzot-agent-metrics
[ "$failures" -eq 0 ] || exit 1

# 1. 실행 앱(bin) 간 운영(normal)·빌드(build) 직접/전이 의존 금지 (dev 의존성 분리)
mapfile -t bin_candidates < <(
  jq -r '
    ([.packages[] | {(.id): .}] | add) as $pkgs
    | ([.resolve.nodes[] | {
        (.id): [
          .deps[]
          | select(.dep_kinds | any(.kind == null or .kind == "build"))
          | .pkg
        ]
      }] | add) as $adj
    | [.workspace_members[] | select($pkgs[.].targets | any(.kind | index("bin")))] as $bins
    | ([$bins[] | {(.): true}] | add // {}) as $bin_set
    | def reach($start):
        {seen: {}, frontier: [$start]}
        | until(.frontier | length == 0;
            .frontier as $f
            | .seen as $s
            | ([$f[] | ($adj[.] // [])[] | select($s[.] | not)] | unique) as $next
            | {seen: ($s + ([$next[] | {(.): true}] | add // {})), frontier: $next}
          )
        | .seen | keys;
      $bins[] as $from
      | reach($from)[] as $to
      | select($to != $from and $bin_set[$to])
      | "\($pkgs[$from].name)\t\($pkgs[$to].name)"
  ' <<<"$meta" | sort -u
)
if [ "${#bin_candidates[@]}" -gt 0 ]; then
  for pair in "${bin_candidates[@]}"; do
    from=${pair%%$'\t'*}
    to=${pair#*$'\t'}
    # 워크스페이스 전체 feature 통합으로 인한 오탐을 배제하기 위해 대상 패키지 단독 트리로 확정한다.
    if tree_crates "" -p "$from" | grep -qx "$to"; then
      fail "bin-to-bin" "$from reaches $to via normal/build dependencies"
    fi
  done
fi

# 2. 핵심 계약·순수 도메인 패키지의 기본 feature 운영·빌드 직접 의존 검사
check_direct_allowlist() {
  local pkg=$1
  shift
  local allowed_re="^(${pkg}"
  local item
  for item in "$@"; do
    allowed_re+="|${item}"
  done
  allowed_re+=")$"

  local bad
  bad=$(tree_crates 1 -p "$pkg" | grep -Ev "$allowed_re" || true)
  if [ -n "$bad" ]; then
    fail "contract-deps($pkg)" "unexpected default normal/build dep: $(tr '\n' ' ' <<<"$bad")"
  fi
}

check_direct_allowlist neuzot-form-model
check_direct_allowlist neuzot-proto serde
check_direct_allowlist neuzot-translation serde serde_json
check_direct_allowlist neuzot-llm libc serde serde_json zeroize
check_direct_allowlist neuzot-keyhub-client neuzot-config neuzot-llm serde serde_json unicode-script zbus zeroize
check_direct_allowlist neuzot-translation-client neuzot-config neuzot-keyhub-client neuzot-llm neuzot-shell-common neuzot-translation neuzot-translation-protocol serde serde_json

# neuzot-proto는 기본 feature에서 선택 의존성(framing→serde_json, view→rustix)이 전이 유입되지 않아야 한다.
proto_leaked=$(tree_crates "" -p neuzot-proto | grep -Ex 'rustix|serde_json' || true)
if [ -n "$proto_leaked" ]; then
  fail "default-optional(neuzot-proto)" "optional dep leaked by default: $(tr '\n' ' ' <<<"$proto_leaked")"
fi

# 3. 기본 비활성 feature가 default에 포함되지 않았는지 검사
check_features_off() {
  local pkg=$1
  shift
  local active
  active=$(default_features "$pkg")
  local feat
  for feat in "$@"; do
    if grep -qx "$feat" <<<"$active"; then
      fail "default-feature($pkg)" "feature '$feat' must stay OFF by default"
    fi
  done
}

check_features_off neuzot-proto framing view
check_features_off neuzot-shell-common ui
check_features_off neuzot-translation-client ui service
check_features_off neuzot-ui glass-renderer view-egui
check_features_off neuzot-drawer forms trusted-review
check_features_off neuzot-memo memo-projection
check_features_off neuzot-ai-chat worker
check_features_off neuzot-view-host window forms trusted-review

# 4. 헤드리스 패키지의 UI·GPU·Wayland 운영/빌드 의존성 유입 금지
ui_forbidden_re='^(eframe|egui|wgpu|glyphon|smithay|smithay-client-toolkit|wayland-client|wl-clipboard-rs|neuzot-ui)$'
gpu_forbidden_re='^(eframe|egui|wgpu|glyphon)$'
renderer_forbidden_re='^(eframe|egui|wgpu|glyphon|smithay|smithay-client-toolkit|wayland-client)$'

declare -A ui_allowed_set=()
for pkg in "${ui_allowed_pkgs[@]}"; do
  ui_allowed_set["$pkg"]=1
done

# 테스트 전용 패키지(neuzot-boundaries 등)를 제외한 모든 비-UI 운영 패키지를 자동 수집한다.
mapfile -t headless_pkgs < <(
  jq -r '
    ([.packages[] | {(.id): .}] | add) as $pkgs
    | .workspace_members[]
    | $pkgs[.]
    | select(.targets | any(.kind | any(. != "test")))
    | .name
  ' <<<"$meta" | sort -u | while IFS= read -r name; do
    [ -z "${ui_allowed_set[$name]:-}" ] && echo "$name"
  done
)
[ "${#headless_pkgs[@]}" -gt 0 ] || { echo "FAIL headless-set: no headless packages found"; exit 1; }

headless_args=()
for pkg in "${headless_pkgs[@]}"; do
  headless_args+=(-p "$pkg")
done

leaked_ui=$(tree_crates "" "${headless_args[@]}" | grep -E "$ui_forbidden_re" || true)
if [ -n "$leaked_ui" ]; then
  while IFS= read -r crate; do
    [ -n "$crate" ] || continue
    fail "headless-ui" "UI/GPU/Wayland crate '$crate' leaked into headless normal/build graph"
    cargo tree --locked --target "$host" -e normal,build -i "$crate" "${headless_args[@]}" | sed 's/^/  /'
  done <<<"$leaked_ui"
fi

# 비-GPU 표시·코어 크레이트의 렌더러·GPU 경계 검사
check_forbidden_tree() {
  local label=$1
  local regex=$2
  shift 2
  local pkg leaked
  for pkg in "$@"; do
    leaked=$(tree_crates "" -p "$pkg" | grep -E "$regex" || true)
    if [ -n "$leaked" ]; then
      fail "$label($pkg)" "forbidden normal/build dep: $(tr '\n' ' ' <<<"$leaked")"
    fi
  done
}

check_forbidden_tree "no-renderer" "$renderer_forbidden_re" neuzot-ui neuzot-view-host-core neuzot-view-host
check_forbidden_tree "no-gpu" "$gpu_forbidden_re" neuzot-lock neuzot-notify
check_forbidden_tree "no-wgpu-glyphon" '^(wgpu|glyphon)$' neuzot-keyhub-prompt

if [ "$failures" -gt 0 ]; then
  echo "FAILED invariants ($failures violation(s))"
  exit 1
fi
echo "PASS invariants (headless=${#headless_pkgs[@]}, ui_allowed=${#ui_allowed_pkgs[@]})"
