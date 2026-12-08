# neuzot-keymap — Corne v4 (QMK) × MangoWC (OS/WM) 단축키 단일 진실 공급원

일반 키보드 + QWERTY(`hjkl` / `ijkl`) 전제로 작성된 기존 단축키를 모두 걷어내고,
**분리형 Corne v4 (41키 Colemak 커스텀 QMK)** 물리 레이아웃에 맞춰 OS 시스템과 MangoWC WM의 모든 단축키를 정의·검증·생성하는 프로젝트입니다.

## 핵심 설계 원칙

1. **우메타(`RGUI`) + 방향키 = 포커싱 & 뷰 이동 (읽기/탐색 계층)**
   - 창(타일)이나 워크스페이스(태그)의 **시선(포커스/뷰)만 이동**하며, 창을 끌고 가지 않습니다.
   - `RGUI + Left / Right` → 좌/우 타일 포커스 이동 (`smart_focus.sh`)
   - `RGUI + Up / Down` → 인접 워크스페이스(태그) 상/하 이동 (`viewtoleft` / `viewtoright`)
   - `RGUI + Shift + Up / Down` → 상/하 타일 포커스 이동 (`focusdir up / down`)
2. **좌메타(`LGUI`) + 방향키 = 타일 이동 & 변형 (조작/배치 계층)**
   - 현재 포커스된 **타일 자체를 움직이거나 크기를 바꾸고 태그로 보냅니다.**
   - `LGUI + Left / Right / Up / Down` → 타일 위치 이동 (`move_client`)
   - `LGUI + Shift + Left / Right / Up / Down` → 타일/위젯 크기 조절 (`smart_window_adjust` / `smart-width-adjust`)
   - `LGUI + Alt + Up / Down` → 현재 타일을 인접 워크스페이스로 함께 이동 (`tagtoleft` / `tagtoright`)
3. **QMK → Wayland Wire Protocol 분리**
   - Wayland/MangoWC는 `LGUI`와 `RGUI`를 모두 `SUPER`로 합쳐서 받습니다.
   - 따라서 QMK 펌웨어(`keymap.c`)가 물리 `LGUI` / `RGUI` + 방향키를 서로 다른 논리 조합(`SUPER`, `SUPER+ALT`, `SUPER+CTRL`, `SUPER+CTRL+SHIFT`, `SUPER+SHIFT`)으로 인코딩해 전송하고, MangoWC는 해당 논리 조합만 깔끔하게 바인딩합니다.
4. **QWERTY 유산 제거**
   - `hjkl` / `ijkl` 중복 바인딩을 전부 제거하고, Corne v4의 물리 방향키(`UP`/`DOWN`/`LEFT`/`RIGHT`)와 엄지 클러스터(`LALT`/`LSFT`/`LGUI`/`RGUI`/`RSFT`/`RALT`)를 기준으로 단일화합니다.

## 파일 구조

```text
neuzot-keymap/
├── Cargo.toml          # Zero-dependency Rust 프로젝트 (외부 크레이트 0개)
├── README.md           # 설계 원칙 및 사용법
├── keymap.toml         # 단일 진실 공급원 (OS / WM / 레이아웃 / 태그 / 미디어 전체 정의)
├── src/
│   └── main.rs         # TOML 파서 · 충돌 검증기 · 산출물 생성기 · 단위 테스트
└── out/                # 실행 시 생성되는 산출물 (git 미추적, 검토 후 ruukr에 반영)
    ├── bind.conf       # MangoWC 키바인딩
    ├── keymodes.toml   # MangoWC 레이아웃 선택 키모드
    ├── qmk_hooks.inc   # QMK keymap.c용 좌/우 메타 방향키 분기 스니펫
    └── CHEATSHEET.md   # 물리 키 기준 전체 단축키표
```

## 사용법

```bash
cd ~/Projects/neuzot/apps/neuzot-keymap

# 개발 루프
cargo test
cargo run -- --check

# 배포 바이너리 실행 (~/.local/bin/neuzot-keymap)
neuzot-keymap            # 충돌 검증 + out/ 생성
neuzot-keymap --check    # 충돌 검증만 실행
```
