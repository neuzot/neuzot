# AGENTS.md — Neuzot 0S Workspace

Neuzot 0S(No-Filesystem Wayland 데스크톱·OS) 통합 Rust 워크스페이스다. 상세 격리 규칙은 [ARCHITECTURE.md](ARCHITECTURE.md)를 따른다.

## 검증 및 빌드 명령어
```bash
cargo check --workspace                    # 빠른 타입 체크 (개발 루프)
cargo test --workspace                     # 전체 단위 테스트
cargo clippy --workspace -- -D warnings    # 린트 게이트 (경고 0건 목표)
cargo build --release -p <crate>           # 개별 데몬 배포 바이너리 빌드
```
- 배포 경로: `~/.local/bin/neuzot-*` (단일 바이너리 복사, 심볼릭링크 금지)
- 서비스 관리: `systemd --user` (`neuzot-session.target`)

## 워크스페이스 맵
- **공유 크레이트 (`crates/`)**
  - `crates/neuzot-proto`: IPC/D-Bus 계약 타입 (`serde` 단독 의존)
  - `crates/neuzot-ui`: 공용 Liquid Glass UI 키트 (`theme.rs`, `glass.rs`, `layout.rs`, `node.rs`, `motion.rs`, `lucide.rs`, `shader/`)
  - `crates/neuzot-input`: 텍스트 편집·선택·IME preedit 순수 로직
- **독립 앱·데몬 (`apps/`)**
  - `apps/neuzot-comp`: Smithay 기반 자체 Rust Wayland 컴포지터 (`backend/`, `handlers.rs`, `ipc.rs`, `layout.rs`, `screencopy.rs`, `xwayland.rs`)
  - `apps/neuzot-drawer`: Wayland 메인 서랍 셸 (`main.rs`, `renderer.rs`, `wayland.rs`, `locus_controller.rs`, `control_controller.rs`)
  - `apps/neuzot-mouse`: 우클릭 8방향 방사형 Ping Dial 마우스 제스처 데몬 (`actions.rs`, `mango_ipc.rs`, `overlay.rs`)
  - `apps/neuzot-store`: SQLite + FTS5 + FUSE + D-Bus 그래프 스토어 (`db.rs`, `fuse_fs.rs`, `service.rs`, `watcher.rs`)
  - `apps/neuzot-portal`: XDG Desktop Portal 백엔드 및 GUI 피커 (`backend.rs`, `gui_picker.rs`, `store_client.rs`)
  - `apps/neuzot-polkit`: Polkit 인증 에이전트 (`agent.rs`, `gui_prompt.rs`, `session.rs`)
  - `apps/neuzot-notify`: 알림 데몬 (`service.rs`, `store.rs`, `sink.rs`)
  - `apps/neuzot-tray`: StatusNotifier 트레이 데몬 (`watcher.rs`, `control.rs`)
  - `apps/neuzot-lock`: ext-session-lock 잠금 화면 (`lock.rs`, `auth.rs`, `idle.rs`, `render.rs`)
  - `apps/neuzot-keymap`: Corne v4(QMK) × `neuzot-comp` 단축키 SSOT 검증·생성기 (`keymap.toml`, `src/main.rs`)
- **OS 이미지 (`os/`)**: `Containerfile`, `config.toml`, `rootfs/`, `scripts/`

## 절대 불변식 (Invariants)
1. **단방향 DAG 엄수**: `apps/*`는 절대로 다른 `apps/*`를 `Cargo.toml` 의존성에 추가하지 않는다. 앱 간 통신은 오직 D-Bus(`org.neuzot.*`, `org.freedesktop.*`) 또는 Unix 소켓으로만 수행한다.
2. **계약 크레이트 순수성**: `crates/neuzot-proto`에는 DB, GPU, Wayland, async 런타임 의존성을 넣지 않는다(`serde`만 허용).
3. **UI 토큰 단일 진실원**: 테마 토큰·글래스 셰이더·모션·아이콘은 각 앱에 중복 작성하지 말고 `crates/neuzot-ui`에서 공유한다.
4. **프로세스 장애 격리**: 한 데몬의 패닉·종료가 다른 데몬이나 셸을 함께 중단시키지 않도록 IPC 타임아웃·재연결을 방어적으로 처리한다.
5. **검증된 엣지케이스 솔루션 흡수 (Reference-Driven Fixing)**: 자체 구현 컴포넌트(`neuzot-comp`, `neuzot-portal`, `neuzot-ime` 등)에서 앱 호환성 실패나 미지원 옵션·프로토콜 엣지케이스가 발견되면 추측으로 임시 땜질하지 않는다. 구조화 로그(`~/.local/state/neuzot/portal-edgecases.jsonl`, `journalctl`)로 페이로드를 확보한 뒤, 검증된 레퍼런스 구현체(`niri`, `cosmic-comp`, `wlroots`, `xdg-desktop-portal-gtk`/`-wlr`, `fcitx5`)의 처리 방식을 분석·흡수해 내재화하고 반드시 `cargo test` 회귀 테스트로 고정한다.

## 워커 위임 (`big-pickle`) 주의사항
- `big-pickle`은 Flatpak 샌드박스이므로 워커 내부에서 `cargo` 실행을 금지하고, 호스트 래퍼의 자동 검증(`cargo check` / `--verify-cmd "cargo test -p <crate>"`)으로 통과 여부를 확인한다.
