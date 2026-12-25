# neuzot-keymap

Corne v4의 41키 Colemak 배열을 기준으로 개발용 단축키를 검증하고 예제 파일을 생성합니다. 이 도구는 자체 Cargo 워크스페이스를 사용합니다. 데스크톱 빌드와 `nz update` 설치 목록에서 제외됩니다.

**개인 단축키의 원본은 `$XDG_CONFIG_HOME/neuzot/keybinds.json`입니다.** 기본 위치는 `~/.config/neuzot/keybinds.json`입니다. [keymap.toml](./keymap.toml)은 개발용 예제와 테스트의 입력입니다. 개인 설정이나 프로필을 갱신하지 않습니다.

## 사용법

저장소 루트에서 실행합니다.

```bash
cd tools/neuzot-keymap
cargo test --locked
cargo run --locked -- --check
cargo run --locked
```

현재 디렉터리에 `keymap.toml`이 있으면 그 파일을 읽고, 없으면 도구의 소스 디렉터리에서 읽습니다. 결과물은 입력 파일과 같은 디렉터리의 `out/`에 생성합니다.

| 실행 인자 | 동작 |
|---|---|
| `--check` | 필수 항목과 단축키 충돌 검사 |
| 생략 | `keybinds.json`, `qmk_hooks.inc`, `KEYMAP_SECTION.md` 생성 |
| `generate-comp` 또는 `--comp` | `keybinds.json`만 생성 |

`--apply`는 지원하지 않습니다. 개인 설정에는 예제에 없는 단축키와 설명이 들어 있을 수 있습니다. [추출기 테스트](../../apps/neuzot-text-extractor/integration/desktop.sh)는 생성한 파일을 Lab의 임시 홈에만 복사합니다.

## 단축키 편집

`physical`은 키보드에서 누르는 조합이고 `wire`는 컴포지터가 받는 조합입니다.
`action`에는 [neuzot-comp IPC 명령](../../apps/neuzot-comp/src/ipc.rs)을 그대로 씁니다.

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
