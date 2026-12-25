# Neuzot 0S — Ecosystem Meta & Master Guide

> **Neuzot 0S**는 Fedora Linux (`bootc`)와 자체 Rust Wayland 컴포지터 (`neuzot-comp`) 위에 구축하는 **Zero GTK/Qt · Rust 네이티브 · No-Filesystem · 학습형(Adaptive) 데스크톱 OS 생태계**입니다.  
> 이 문서는 Neuzot 0S의 철학, 계층 구조, 모노레포 구성, 입력/세션 규약, 운영 도구를 정의하는 최상위 메타 문서입니다.

---

## 1. 핵심 설계 철학

1. **Strict Unidirectional DAG & Clean-Cut Isolation** ([ARCHITECTURE.md](./ARCHITECTURE.md))
   - `apps/*`는 다른 `apps/*`에 절대 직접 의존하지 않으며, 오직 `crates/*`만 의존한다.
   - 앱 간 통신은 **D-Bus (`org.neuzot.*`, `org.freedesktop.*`)** 또는 **Unix Domain Socket**으로만 수행한다.
   - 어떤 앱이든 `Cargo.toml`에서 1줄 제거 + 디렉터리 삭제로 깔끔하게 분리/교체할 수 있다.
2. **Process & cgroup Fault Isolation**
   - 모든 데스크톱 구성 요소는 독립 바이너리(`~/.local/bin/neuzot-*`)로 배포되며 `systemd --user` (`neuzot-session.target`)가 개별 감독한다.
   - 컴포지터(`neuzot-comp`)와 입력·셸 데몬을 분리하여, 데몬 장애나 재시작이 Wayland 세션이나 실행 중인 사용자 앱을 죽이지 않도록 보장한다.
   - 데몬 서비스는 `KillMode=process`를 유지하고, 사용자 앱 실행은 `app.slice` 독립 scope(`systemd-run --user --scope --slice=app.slice`)로 격리한다.
3. **Zero GTK/Qt Native Liquid Glass UI**
   - 툴킷 의존성 없이 Rust + `sctk` + `wgpu` + `glyphon` + `taffy` 기반의 자체 UI 키트(`neuzot-ui`)로 모든 시스템 GUI의 시각·레이아웃 일관성을 유지한다.
4. **No-Filesystem Object Store**
   - 전통적인 폴더 트리 중심 탐색에서 벗어나 객체·태그·Space/Flow 그래프 기반 저장소(`neuzot-store`, SQLite + FTS5 + D-Bus)를 데스크톱의 데이터 허브로 삼는다.
5. **Local-First Adaptive & Learning OS (학습형 운영체제)**
   - 정적인 설정 파일에만 의존하지 않고, 사용자의 반복 행동과 교정 피드백을 **100% 로컬(온디바이스)**에서 조용히 학습해 OS가 점진적으로 사용자에게 적응한다.
   - 적용 영역: 앱 실행·검색 빈도(`frecency`), `neuzot-store` 객체·Space·태그 자동 분류 및 연관 추천, `neuzot-ime` 무전환 한/영 교정 학습, 창 배치·워크스페이스 습관 적응.
   - 모든 학습 데이터는 투명하게 조회·수정·초기화할 수 있으며 외부 전송 없이 로컬 SQLite/설정에만 저장한다.
6. **Pragmatic Edge-Case Absorption (검증된 엣지케이스 솔루션 흡수)**
   - 자체 구현 컴포넌트(`neuzot-comp`, `neuzot-portal`, `neuzot-ime` 등)에서 앱 호환성 실패나 런타임 엣지케이스(예: `FileChooser` 옵션·경로 인코딩, NVIDIA DRM 동기화, XWayland/Electron/Flatpak 특이 동작)가 발생하면, 맨땅에서 추측해 땜질하지 않는다.
   - 기존 상용·성숙 생태계(`wlroots`, `xdg-desktop-portal-gtk`/`-wlr`, `Mutter`/`KWin`, `fcitx5` 등)가 수년간 검증해 축적한 **표준 엣지케이스 솔루션을 적극적으로 분석·흡수해 Neuzot 자체 구현에 내재화**하고 회귀 테스트로 고정한다.

---

## 2. 전체 생태계 아키텍처

```mermaid
flowchart TB
    subgraph HW["Hardware & Linux Kernel"]
        K_IN["evdev / libinput / udev"]
        K_GFX["DRM / KMS / Mesa / Vulkan"]
        K_AV["PipeWire / logind"]
    end

    subgraph INPUT["Input Layer (Isolated User Daemons)"]
        XREMAP["neuzot-xremap<br/>(Keyboard Only: Tap/Hold, Layers, App Keymaps)"]
        MOUSE["neuzot-mouse<br/>(Mouse Only: 8-Way Ping Dial & Chords)"]
        WHEEL["neuzot-wheel<br/>(Virtual uinput Wheel)"]
    end

    subgraph WM["Wayland Core"]
        COMP["neuzot-comp<br/>(Native Rust Wayland Compositor: Smithay)"]
        FCITX["fcitx5<br/>(IME: Korean/English)"]
    end

    subgraph SHELL["Neuzot 0S Desktop Daemons (session.slice)"]
        DRAWER["neuzot-drawer<br/>(Desktop Shell & Launcher)"]
        STORE["neuzot-store<br/>(No-FS Object Graph)"]
        PORTAL["neuzot-portal<br/>(XDG Portal)"]
        POLKIT["neuzot-polkit<br/>(Auth Agent)"]
        NOTIFY["neuzot-notify<br/>(Notifications)"]
        TRAY["neuzot-tray<br/>(StatusNotifier)"]
        LOCK["neuzot-lock<br/>(Lock & Idle)"]
    end

    subgraph APPS["User Apps (app.slice / Flatpak)"]
        USER_APPS["Kitty, Browser, Zed, Flatpak Apps..."]
    end

    K_IN --> XREMAP & MOUSE
    XREMAP --> WHEEL
    XREMAP & MOUSE & WHEEL --> COMP
    K_GFX --> COMP
    K_AV --> PORTAL
    COMP <--> FCITX
    COMP <--> SHELL
    COMP <--> APPS
    SHELL <-->|"D-Bus / Unix Socket"| APPS
```

---

## 3. 모노레포 구성 (`~/Projects/neuzot`)

### 3.1 공유 크레이트 (`crates/`)
| 크레이트 | 역할 | 주요 의존성 / 특징 |
|---|---|---|
| `neuzot-proto` | IPC / D-Bus 공용 계약 타입 | **Zero-Runtime** (`serde` 전용, GPU/DB/Wayland 비의존) |
| `neuzot-ui` | Liquid Glass UI 엔진 & 디자인 토큰 | `taffy` (Flex/Grid), draw command, hit-test, `wgpu`/`glyphon` 렌더러 |
| `neuzot-input` | 공용 텍스트 입력 버퍼와 단축키 해석 | 선택, Undo/Redo, IME Preedit, 키와 명령 검증 |

### 3.2 데스크톱 앱 & 데몬 (`apps/`)
| 바이너리 | 역할 | 프로토콜 / 인터페이스 | systemd 유닛 |
|---|---|---|---|
| `neuzot-drawer` | Liquid Glass 데스크톱 셸·드로어·앱 런처 | `wlr-layer-shell`, Unix Socket IPC | `neuzot-drawer.service` |
| `neuzot-store` | No-Filesystem 객체·태그·Space/Flow 저장소 | SQLite + FTS5, D-Bus | `neuzot-store.service` |
| `neuzot-portal` | XDG Desktop Portal 백엔드 (FileChooser/Settings) | D-Bus (`org.freedesktop.impl.portal.*`), GUI/TUI | `neuzot-portal.service` |
| `neuzot-polkit` | PolicyKit 인증 에이전트 (Zero GTK/Qt) | D-Bus (`org.freedesktop.PolicyKit1`), GUI/TUI | `neuzot-polkit.service` |
| `neuzot-notify` | 데스크톱 알림 데몬 & 히스토리 | D-Bus (`org.freedesktop.Notifications`), `wlr-layer-shell` | `neuzot-notify.service` |
| `neuzot-tray` | 시스템 트레이 호스트 | StatusNotifierWatcher (D-Bus) | `neuzot-tray.service` |
| `neuzot-lock` | 네이티브 화면 잠금 & 유휴 데몬 | `ext-session-lock-v1`, `ext-idle-notify-v1` | `neuzot-idle.service` |
| `neuzot-mouse` | 우클릭 8방향 방사형 Ping Dial 마우스 제스처 데몬 | `evdev` / `uinput`, `wlr-layer-shell` | `neuzot-mouse.service` |
| [`neuzot-extractord`](./apps/neuzot-text-extractor/README.md) | 팝업의 선택 영역과 포인터 아래 텍스트 추출 | Unix 소켓, AT-SPI, 브라우저 Native Messaging, OCR | `neuzot-text-extractor.service` |
| `neuzot-comp` | 기본 Rust `Smithay` 네이티브 Wayland 컴포지터 (DRM-KMS/Nested, XWayland, Dual Kawase 블러, Unix Socket IPC) | `xdg-shell`, `wlr-layer-shell`, `dmabuf`, `text-input-v3`, `session-lock`, `data-control`, Unix Socket | — |

### 3.3 Immutable OS 파이프라인 (`os/`)
- `quay.io/fedora/fedora-bootc` 기반 부팅 가능한 불변 OS OCI 이미지 및 QCOW2 VM 디스크 빌드 파이프라인 ([os/README.md](./os/README.md)).
- `greetd`/`tuigreet` + `neuzot-comp` + Neuzot 워크스페이스 바이너리 8종 + 시스템 전역 `neuzot-session.target` 유닛 내장.

---

## 4. 입력 생태계 & 안전모드

### 4.1 현재 입력 역할 분담
- 개인 단축키는 `$XDG_CONFIG_HOME/neuzot/keybinds.json`(기본값 `~/.config/neuzot/keybinds.json`)에서 관리한다. 컴포지터와 드로어는 [공용 로더](./crates/neuzot-input/src/shortcuts.rs)와 [명령 문법](./crates/neuzot-proto/src/command.rs)을 사용한다. 잘못된 항목은 건너뛰고 같은 조합에는 처음 유효한 동작을 쓴다. JSON을 읽지 못하면 직전 설정을 유지하고 파일을 삭제하면 개인 단축키를 해제한다. `neuzot-profile`은 프로필을 전환할 때 단축키를 저장하고 복원한다.
- [시스템 › 키보드](./apps/neuzot-drawer/src/ui/system_tab/keyboard.rs)에서 키를 선택하면 펌웨어, Linux 입력, 데스크톱 설정을 함께 볼 수 있다. 화살표로 다른 조합을 확인하고 복사 버튼으로 해당 원본의 경로를 복사한다. 같은 키를 다시 선택하면 전체 요약으로 돌아간다.
  - **펌웨어**는 [기기 목록과 키맵](./apps/neuzot-drawer/src/services/qmk_service.rs)에서 읽는다. `~/.local/src/KBD/keyboards.json`의 기기 ID에 맞는 [어댑터](./apps/neuzot-drawer/src/services/qmk_service/adapter.rs)가 배열과 각인을 결정한다. GMK70은 VIA 기기 읽기와 캐시, QMK 파일을 구분한다. M0110은 `layout_json`을 Vial 기기 정의에 연결하면 키맵 문서의 배열 옵션과 키 너비를 사용한다. 배열을 확인할 수 없으면 등록된 행 구성을 쓴다.
  - **Linux 입력**은 [설정 조회 코드](./apps/neuzot-drawer/src/services/keyboard_mapping.rs)가 KBD 아래 `common/xremap-*.yml`과 `apps/*.yml`에서 읽는다. xremap은 사용자 공간에서 실행된다. 기기·앱·모드 조건과 직접 실행을 구분한다. 화면은 설정상 가능한 경로를 보여주며 펌웨어 매크로, 활성 앱, 실제 입력 이벤트는 추적하지 않는다.
  - **데스크톱**은 Locus와 `/keymap`이 사용하는 단축키 목록을 공유한다. xremap이 프로그램을 직접 실행하는 경로는 해당 YAML에서 관리한다. 장치 목록이 없어도 단축키를 검색할 수 있다. 기기·펌웨어 파일은 새로고침으로 다시 읽고, 단축키와 xremap 설정 변경은 탭을 보는 동안 감지한다.
- **키보드 (`neuzot-xremap.service`)**: 키보드 전용 모드(`--mouse` 제거). `F14` 홀드(`F23` 가상 레이어), `Super` 단타(`F13` 드로어 토글), `한/영` 홀드(`Alt_L`), 앱별 키맵 담당. `neuzot-mouse-out`, `neuzot-virtual-wheel`은 명시적으로 `--ignore` 처리해 가상 장치 피드백 루프를 원천 차단.
- **마우스 (`neuzot-mouse.service`)**: 순수 마우스 장치만 단독 캡처해 8방향 핑 다이얼 및 마우스 제스처 처리.
- **가상 휠 (`neuzot-wheel.service`)**: 키보드 레이어(`F23-,` / `F23-.`)에서 호출하는 `uinput` 가상 휠 출력.
- **한/영 IME (`neuzot-fcitx5.service`)**: `fcitx5` 기반 텍스트 조합.

### 4.2 장기 로드맵 (컴포지터 & 입력 네이티브 통합)
- **Phase 0 (완료 — 결합도 최소화)**: 드로어와 마우스가 `neuzot-shell-common::comp_ipc`로 컴포지터를 직접 제어한다.
- **Phase 1 (완료 — `apps/neuzot-comp` 기본 컴포지터 전환)**:
  1. Nested 창 / DRM-KMS 멀티 출력 + `center_tile`/`tile`/`scroller` 타일링 구현
  2. `wlr-layer-shell`(`neuzot-drawer`, `neuzot-notify`) + Dual Kawase 배경 블러 셰이더 구현
  3. `fcitx5`(`text-input-v3`), `ext-session-lock-v1`(`neuzot-lock`), `XWayland`, `data-control` 구현
  4. `neuzot-comp ipc`로 호스트 세션(`neuzot-session`) 및 불변 OS 파이프라인(`os/`) 전환 완료
- **Phase 2 (`neuzot-inputd` — 단일 Rust 입력 데몬 통합)**:
  - `neuzot-comp`와 별도 프로세스 경계(장애 격리)는 유지하되, 분산된 `xremap` + `neuzot-mouse` + `neuzot-wheel`을 단일 Rust 입력 데몬으로 통합해 키보드+마우스 복합 제스처와 단일 상태머신을 구현한다.
- **Phase 3 (`neuzot-ime` — 자체 Rust 네이티브 IME & 자동 언어 판별)**:
  - `neuzot-comp` 내장 또는 독립 `input-method-v2` Rust 데몬으로 두벌식 오토마타 + `text-input-v3`를 직접 구현해 `fcitx5` 의존성을 제거한다.
  - Tacit 컨셉(한/영 키 없는 단어 단위 영어·한글 자동 판별, 영어+조사 분리, `Esc` 읽기 순환 및 로컬 학습)을 결합해 개발자 친화적 무전환 입력 경험을 제공한다. (XWayland XIM 호환은 선택적 브릿지 또는 단계적 대응)

### 4.3 운영 · 진단 CLI (`~/.local/bin/`)
| 도구 | 역할 |
|---|---|
| `neuzot-ctl` | Neuzot 서비스 및 No-FS 저장소 통합 제어 CLI |
| `neuzot-doctor` | systemd 실패 유닛, `/dev/input` 점유, 최근 에러 로그 원커맨드 진단 |

---

## 5. 세션 & 프로세스 수명 규약 (`systemd --user`)

- **세션 타깃**: `neuzot-session.target`
- **슬라이스 분리**:
  - `session.slice`: 상주 데스크톱 데몬 (`neuzot-drawer`, `neuzot-store`, `neuzot-xremap`, `neuzot-mouse` 등)
  - `app.slice`: 사용자가 실행한 일반 앱 (`kitty`, 브라우저, 에디터 등)
- **격리 규칙**:
  - 앱을 띄울 수 있는 데몬(`neuzot-xremap.service`, `neuzot-drawer.service`)은 `KillMode=process`를 설정한다.
  - 런처 스크립트(`spawn_kitty_noncenter.sh` 등)는 `systemd-run --user --scope --quiet --slice=app.slice`로 앱을 독립 스코프에 배치한다.

---

## 6. 형상관리 · 설치 · 개발 워크플로우

- **형상관리 (`git bare` + `git worktree`)**: 심볼릭링크·`chezmoi`·템플릿 금지.
  - 홈 루트(`~`, `ruukr` 브랜치): `ho` (`git --git-dir=/home/han/git --work-tree=/home/han`)로 `~/.config/`, `~/.local/bin/`, `~/.local/share/` 직접 관리
  - 메인 모노레포: `~/Projects/neuzot` (`proj/*` 브랜치)
  - 시스템 스냅샷: `~/.local/share/system-backup/` (`system` 브랜치)
  - 개발일지: `~/Documents/Obsidian Vault/DE-Devlog/` (`devlog` 브랜치)
- **애플리케이션 설치 표준**
  - 일반 GUI 앱은 Flatpak으로 설치한다.
  - AI 에이전트와 개발 도구는 공식 패키지나 바이너리로 설치한다.
- **Rust 개발 루프**:
  - 반복 개발·검증: `cargo check` / `cargo test`
  - 배포 바이너리 빌드: `cargo build --release` → `~/.local/bin/neuzot-*`

---

## 7. 리팩터링 백로그 (Refactoring Backlog)

- [ ] **클립보드 감시·저장 `neuzot-store` 일원화 (관심사 분리)**
  - 현재 `neuzot-drawer`(UI 프론트엔드) 내부와 `neuzot-clipboard-toast.service`에 중복 상주 중인 `wl-paste --watch` 감시자 2개를 제거하고, **`neuzot-store`** 단일 데몬으로 통합.
  - `neuzot-drawer`는 순수 뷰(UI)로서 `org.neuzot.Store`에서 클립보드 히스토리를 조회·표시만 담당.
- [ ] **`neuzot-drawer` 앱 실행 cgroup 스코프 분리**
  - `apps/neuzot-drawer` 내부 앱 런처가 `systemd-run --user --scope --slice=app.slice`로 사용자 앱을 독립 실행하도록 통일.
- [x] **`neuzot-comp` → `neuzot-drawer` / 호스트 스크립트 / `os/` 파이프라인 전환**
  - 드로어, 마우스와 호스트 도구는 같은 `neuzot-comp` 소켓을 사용한다. 배경 선택과 팔레트는 `$XDG_CONFIG_HOME/neuzot/` 아래의 `current_wallpaper`, `colors.css`로 공유한다.
- [x] **`neuzot-comp` 핵심 프로토콜 & XWayland 클립보드 보강**
  - `wp_linux_drm_syncobj_v1` (Explicit Sync), `wlr-screencopy`, `idle-inhibit`, `xdg-activation`, `fractional-scale`, `viewporter`, `pointer-constraints`, `relative-pointer`, `keyboard-shortcuts-inhibit`, `cursor-shape`, XWayland ↔ Wayland 클립보드 브릿지 구현 완료.
- [ ] **단일 Rust 입력 데몬 (`neuzot-inputd`) 통합**
  - `xremap` + `neuzot-mouse` + `neuzot-wheel`을 단일 프로세스 상태머신으로 통합.
- [ ] **자체 Rust 네이티브 IME (`neuzot-ime`, 탈 `fcitx5`)**
  - 두벌식 오토마타 + `text-input-v3` 직접 연동 + Tacit 스타일 무전환 한/영 자동 판별·로컬 학습 구현.

---

## 8. 관련 문서
- [ARCHITECTURE.md](./ARCHITECTURE.md) — 워크스페이스 격리 원칙
- [os/README.md](./os/README.md) — Immutable `bootc` OS 이미지 빌드 가이드
- [로컬 프로필](./os/user/README.md#local-profiles) — 개인 단축키와 데스크톱 설정 보관 및 전환
