# Neuzot 0S — Ecosystem Meta & Master Guide

> **Neuzot 0S**는 Fedora Linux (`bootc`)와 Wayland (`MangoWC`) 위에 구축하는 **Zero GTK/Qt · Rust 네이티브 · No-Filesystem 지향 데스크톱 OS 생태계**입니다.  
> 이 문서는 Neuzot 0S의 철학, 계층 구조, 모노레포 구성, 입력/세션 규약, 운영 도구를 정의하는 최상위 메타 문서입니다.

---

## 1. 핵심 설계 철학

1. **Strict Unidirectional DAG & Clean-Cut Isolation** ([ARCHITECTURE.md](./ARCHITECTURE.md))
   - `apps/*`는 다른 `apps/*`에 절대 직접 의존하지 않으며, 오직 `crates/*`만 의존한다.
   - 앱 간 통신은 **D-Bus (`org.neuzot.*`, `org.freedesktop.*`)** 또는 **Unix Domain Socket**으로만 수행한다.
   - 어떤 앱이든 `Cargo.toml`에서 1줄 제거 + 디렉터리 삭제로 깔끔하게 분리/교체할 수 있다.
2. **Process & cgroup Fault Isolation**
   - 모든 데스크톱 구성 요소는 독립 바이너리(`~/.local/bin/neuzot-*`)로 배포되며 `systemd --user` (`neuzot-session.target`)가 개별 감독한다.
   - 컴포지터(`MangoWC`)와 입력·셸 데몬을 분리하여, 데몬 장애나 재시작이 Wayland 세션이나 실행 중인 사용자 앱을 죽이지 않도록 보장한다.
   - 데몬 서비스는 `KillMode=process`를 유지하고, 사용자 앱 실행은 `app.slice` 독립 scope(`systemd-run --user --scope --slice=app.slice`)로 격리한다.
3. **Zero GTK/Qt Native Liquid Glass UI**
   - 툴킷 의존성 없이 Rust + `sctk` + `wgpu` + `glyphon` + `taffy` 기반의 자체 UI 키트(`neuzot-ui`)로 모든 시스템 GUI의 시각·레이아웃 일관성을 유지한다.
4. **No-Filesystem Object Store**
   - 전통적인 폴더 트리 중심 탐색에서 벗어나 객체·태그·Space/Flow 그래프 기반 저장소(`neuzot-store`, SQLite + FTS5 + D-Bus)를 데스크톱의 데이터 허브로 삼는다.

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
        MANGO["MangoWC<br/>(Wayland Compositor: wlroots / scenefx)"]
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
    XREMAP & MOUSE & WHEEL --> MANGO
    K_GFX --> MANGO
    K_AV --> PORTAL
    MANGO <--> FCITX
    MANGO <--> SHELL
    MANGO <--> APPS
    SHELL <-->|"D-Bus / Unix Socket"| APPS
```

---

## 3. 모노레포 구성 (`~/Projects/neuzot`)

### 3.1 공유 크레이트 (`crates/`)
| 크레이트 | 역할 | 주요 의존성 / 특징 |
|---|---|---|
| `neuzot-proto` | IPC / D-Bus 공용 계약 타입 | **Zero-Runtime** (`serde` 전용, GPU/DB/Wayland 비의존) |
| `neuzot-ui` | Liquid Glass UI 엔진 & 디자인 토큰 | `taffy` (Flex/Grid), draw command, hit-test, `wgpu`/`glyphon` 렌더러 |
| `neuzot-input` | 공용 텍스트 입력 버퍼 | 선택, Undo/Redo, IME Preedit 상태 처리 |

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
| `neuzot-comp` | Rust `Smithay` 네이티브 Wayland 컴포지터 (Nested/DRM-KMS, XWayland, Dual Kawase 블러, IPC) | `xdg-shell`, `wlr-layer-shell`, `dmabuf`, `text-input-v3`, `session-lock`, `data-control`, Unix Socket | — |
| `neuzot-keymap` | QMK(Corne v4) × MangoWC 키맵 SSOT 검증·생성기 | CLI 도구 ([README](./apps/neuzot-keymap/README.md)) | — |

### 3.3 Immutable OS 파이프라인 (`os/`)
- `quay.io/fedora/fedora-bootc` 기반 부팅 가능한 불변 OS OCI 이미지 및 QCOW2 VM 디스크 빌드 파이프라인 ([os/README.md](./os/README.md)).
- `greetd`/`tuigreet` + `MangoWC` + Neuzot 워크스페이스 바이너리 + 시스템 전역 `neuzot-session.target` 유닛 내장.

---

## 4. 입력 생태계 & 안전모드

### 4.1 현재 입력 역할 분담
- **키보드 (`neuzot-xremap.service`)**: 키보드 전용 모드(`--mouse` 제거). `F14` 홀드(`F23` 가상 레이어), `Super` 단타(`F13` 드로어 토글), `한/영` 홀드(`Alt_L`), 앱별 키맵 담당. `neuzot-mouse-out`, `neuzot-virtual-wheel`은 명시적으로 `--ignore` 처리해 가상 장치 피드백 루프를 원천 차단.
- **마우스 (`neuzot-mouse.service`)**: 순수 마우스 장치만 단독 캡처해 8방향 핑 다이얼 및 마우스 제스처 처리.
- **가상 휠 (`neuzot-wheel.service`)**: 키보드 레이어(`F23-,` / `F23-.`)에서 호출하는 `uinput` 가상 휠 출력.
- **한/영 IME (`neuzot-fcitx5.service`)**: `fcitx5` 기반 텍스트 조합.

### 4.2 장기 로드맵 (컴포지터 & 입력 네이티브 통합)
- **Phase 0 (현재 — 결합도 최소화)**: `MangoWC`를 안정적인 런타임으로 유지하되, `mmsg` 등 MangoWC 종속 호출은 `wm_adapter` 계층 뒤로 격리한다.
- **Phase 1 (`apps/neuzot-comp` — Rust `Smithay` PoC)**:
  1. Nested 창 / QEMU VM(`os/scripts/run-vm.sh`)에서 `kitty` 실행 + `center_tile`/`tile`/`scroller` 타일링 검증
  2. `wlr-layer-shell`(`neuzot-drawer`, `neuzot-notify`) + 커스텀 GLES/wgpu 배경 블러 셰이더 검증
  3. `fcitx5`(`text-input-v3`), `ext-session-lock-v1`(`neuzot-lock`), `XWayland`, `screencopy`(화면공유) 검증
  4. `neuzot-proto` 기반 네이티브 IPC로 `mmsg` 대체 후 `greetd` 세션을 `mango` → `neuzot-comp`로 전환 및 MangoWC 제거
- **Phase 2 (`neuzot-inputd` — 단일 Rust 입력 데몬 통합)**:
  - `MangoWC`/`neuzot-comp`와 별도 프로세스 경계(장애 격리)는 유지하되, 분산된 `xremap` + `neuzot-mouse` + `neuzot-wheel`을 단일 Rust 입력 데몬으로 통합해 키보드+마우스 복합 제스처와 단일 상태머신을 구현한다.

### 4.3 운영 · 진단 · 긴급 복구 CLI (`~/.local/bin/`)
| 도구 | 역할 |
|---|---|
| `neuzot-ctl` | Neuzot 서비스 및 No-FS 저장소 통합 제어 CLI |
| `neuzot-doctor` | 안전모드, systemd 실패 유닛, `/dev/input` 점유, 최근 에러 로그 원커맨드 진단 |
| `neuzot-panic` | 긴급 탈출 / 안전모드 제어 (`on`: 모든 입력 훅 중지 + `~/.config/neuzot/safe-mode` 생성 / `off`: 정상 복구 / `status`) |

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
- **애플리케이션 설치 표준**: `Flatpak` 고정.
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
- [ ] **`neuzot-comp` → `neuzot-drawer` IPC 어댑터 전환**
  - `apps/neuzot-drawer/src/services/wm_adapter.rs` 및 `neuzot-mouse`가 `mmsg` 대신 `neuzot-comp ipc`도 지원하도록 추상화.
- [ ] **`neuzot-comp` 시각 효과 & XWayland 클립보드 보강**
  - SDF 둥근 모서리(`corner_radius`), 드롭 섀도우, 비활성 창 디밍, XWayland ↔ Wayland 클립보드 브릿지(`XwmHandler::send_selection`/`new_selection`).
- [ ] **단일 Rust 입력 데몬 (`neuzot-inputd`) 통합**
  - `xremap` + `neuzot-mouse` + `neuzot-wheel`을 단일 프로세스 상태머신으로 통합.

---

## 8. 관련 문서
- [ARCHITECTURE.md](./ARCHITECTURE.md) — 워크스페이스 격리 원칙
- [os/README.md](./os/README.md) — Immutable `bootc` OS 이미지 빌드 가이드
- [apps/neuzot-keymap/README.md](./apps/neuzot-keymap/README.md) — QMK × MangoWC 키맵 SSOT 가이드
