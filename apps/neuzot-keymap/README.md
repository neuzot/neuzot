# neuzot-keymap

Corne v4의 41키 Colemak 배열에 맞춘 Neuzot 단축키 생성기입니다.
[`keymap.toml`](./keymap.toml)에서 단축키를 편집하면 `neuzot-comp` 설정과 QMK 방향키 후크, 단축키 안내를 생성합니다. 외부 Rust 크레이트를 사용하지 않습니다.

## 사용법

현재 디렉터리에서 `keymap.toml`을 먼저 찾고, 없으면 `~/Projects/neuzot/apps/neuzot-keymap`에서 찾습니다.

```bash
cd ~/Projects/neuzot/apps/neuzot-keymap
cargo test
cargo run -- --check
cargo run
```

설치한 바이너리는 다음과 같이 사용합니다.

| 명령 | 프로젝트의 `out/` | 사용자 설정 디렉터리 |
| --- | --- | --- |
| `neuzot-keymap --check` | 단축키 충돌과 필수 항목만 검사 | 변경 없음 |
| `neuzot-keymap` | `keybinds.json`, `qmk_hooks.inc`, `KEYMAP_SECTION.md` 생성 | 변경 없음 |
| `neuzot-keymap generate-comp` 또는 `neuzot-keymap --comp` | `keybinds.json` 생성 | `keybinds.json` 교체 |
| `neuzot-keymap --apply` | 세 파일 모두 생성 | `keybinds.json` 교체 및 `KEYMAP.md` 갱신 |

사용자 설정 디렉터리는 `$XDG_CONFIG_HOME/neuzot`입니다. `XDG_CONFIG_HOME`이 없거나 상대 경로이면 `~/.config/neuzot`을 사용합니다.
**배포하면 기존 개인 단축키 파일 전체를 덮어씁니다.** 먼저 기본 명령으로 생성한 `out/keybinds.json`을 검토하세요.

`KEYMAP.md`가 없으면 새로 만듭니다. 기존 문서에서는 `<!-- BEGIN:neuzot-keymap -->`과 `<!-- END:neuzot-keymap -->` 사이만 교체합니다. 표식이 없으면 문서 갱신에 실패하며, 이때 단축키 파일은 이미 교체된 상태입니다.

## 단축키 편집

`physical`은 키보드에서 누르는 조합이고 `wire`는 컴포지터가 받는 조합입니다.
`action`에는 [neuzot-comp IPC 명령](../neuzot-comp/src/ipc.rs)을 그대로 씁니다.

```toml
[[bindings]]
category = "tile_move"
id = "resize_up"
physical = "LGUI + Shift + Up"
wire = "SUPER+CTRL+SHIFT,Up"
action = "resize-focused height 50"
desc = "현재 타일 높이 늘리기 (+50px)"
```

보조 키가 없는 경우 `NONE,Print`처럼 씁니다. 휠은 `SUPER,WheelUp`, `SUPER,WheelDown`처럼 방향키와 구분합니다.
`[workspaces]`는 숫자 1~9에 `SUPER`를 더하면 해당 워크스페이스를 보고, `SUPER+SHIFT`를 더하면 현재 창을 보내도록 설정합니다.

## Corne 방향키

컴포지터는 양쪽 메타 키를 모두 `SUPER`로 받습니다. QMK가 좌우 메타 키에 따라 다른 보조 키를 보내도록 `out/qmk_hooks.inc`의 방향키 처리 코드를 펌웨어의 `process_record_user()`에 반영합니다.
후크는 고정된 코드이므로 방향키 조합을 바꾸면 [후크](./src/main.rs)와 `keymap.toml`을 함께 확인하세요.

| 물리 조합 | 컴포지터에 전달되는 조합 | 동작 |
| --- | --- | --- |
| `RGUI + 좌우` | `SUPER + 좌우` | 타일 또는 드로어로 포커스 이동 |
| `RGUI + 상하` | `SUPER + ALT + 상하` | 이전 또는 다음 워크스페이스 보기 |
| `RGUI + Shift + 상하` | `SUPER + 상하` | 위아래 타일로 포커스 이동 |
| `LGUI + 방향키` | `SUPER + CTRL + 방향키` | 현재 타일 이동 |
| `LGUI + Shift + 방향키` | `SUPER + CTRL + SHIFT + 방향키` | 좌우로 너비 조절, 위아래로 높이 조절 |
| `LGUI + Alt + 상하` | `SUPER + SHIFT + 상하` | 현재 타일과 함께 이전 또는 다음 워크스페이스로 이동 |
