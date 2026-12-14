`# AGENTS.md — Neuzot 0S Workspace`

## 에이전트 격리 검증

- 작업 시작 시 `tools/lab status`로 이전 작업의 목표와 증거를 확인한다. Git 설정이 미추적 파일을 숨길 수 있으므로 `git status --short -uall`도 확인한다.
- 개발 중에는 `tools/lab suites`에서 해당 기능을 골라 `tools/lab run <crate> gui-dashboard --goal "작업 목표"`처럼 격리 검증한다. 같은 빌드에서 화면만 재확인할 때는 크레이트 이름을 생략할 수 있다. 여러 기능은 `gui-sidebar gui-locus`처럼 나열한다.
- 최종 통합 직전에만 전체 GUI를 한 번 확인한다. `neuzot-scm verify <crate> ...`가 자동으로 전체 검증을 포함하므로 따로 반복하지 않는다. SCM을 쓰지 않을 때는 `tools/lab run <crate> ... gui --goal "작업 목표"`를 사용한다. 서비스와 OS 검사는 services, os를 추가한다.
- 격리 실패 시 호스트로 자동 전환하지 않는다. 복구, 증거 확인 및 워커 사용 기준은 [LAB.md](LAB.md) 참조.

`Neuzot 0S(No-Filesystem Wayland 데스크톱·OS) 통합 Rust 워크스페이스다. 상세 격리 규칙은 [ARCHITECTURE.md](ARCHITECTURE.md) (요청 시에만 참조; 불변식은 아래에 모두 있다).`

`## 검증 및 빌드 명령어`

` ```bash `

`tools/verify.sh <crate> # 기본 검증 (불변식+check+clippy+test, 출력 최소화)`

`cargo check --workspace # 최종 1회만 (개발 루프에서는 -p <crate>)`

`cargo test --workspace # 전체 단위 테스트`

`cargo clippy --workspace -- -D warnings # 린트 게이트 (경고 0건 목표)`

`cargo build --release -p <crate> # 개별 데몬 배포 바이너리 빌드`

` ``` `

``- 배포 경로: `~/.local/bin/neuzot-*` (단일 바이너리 복사, 심볼릭링크 금지)``

``- 서비스 관리: `systemd --user` (`neuzot-session.target`)``

`## 워크스페이스 맵`

``- **공유 크레이트 (`crates/`)**``

``- `crates/neuzot-proto`: IPC/D-Bus 계약 타입 (`serde` 단독 의존)``

``- `crates/neuzot-ui`: 공용 Liquid Glass UI 키트 (`theme.rs`, `glass.rs`, `layout.rs`, `node.rs`, `motion.rs`, `lucide.rs`, `shader/`)``

``- `crates/neuzot-input`: 텍스트 편집·선택·IME preedit 순수 로직``

``- **독립 앱·데몬 (`apps/`)**``

``- `apps/neuzot-comp`: Smithay 기반 자체 Rust Wayland 컴포지터 (`backend/`, `handlers.rs`, `ipc.rs`, `layout.rs`, `screencopy.rs`, `xwayland.rs`)``

``- `apps/neuzot-drawer`: Wayland 메인 서랍 셸 (`main.rs`, `renderer.rs`, `wayland.rs`, `locus_controller.rs`, `control_controller.rs`)``

``- `apps/neuzot-mouse`: 우클릭 8방향 방사형 Ping Dial 마우스 제스처 데몬 (`actions.rs`, `mango_ipc.rs`, `overlay.rs`)``

``- `apps/neuzot-store`: SQLite + FTS5 + FUSE + D-Bus 그래프 스토어 (`db.rs`, `fuse_fs.rs`, `service.rs`, `watcher.rs`)``

``- `apps/neuzot-portal`: XDG Desktop Portal 백엔드 및 GUI 피커 (`backend.rs`, `gui_picker.rs`, `store_client.rs`)``

``- `apps/neuzot-polkit`: Polkit 인증 에이전트 (`agent.rs`, `gui_prompt.rs`, `session.rs`)``

``- `apps/neuzot-notify`: 알림 데몬 (`service.rs`, `store.rs`, `sink.rs`)``

``- `apps/neuzot-tray`: StatusNotifier 트레이 데몬 (`watcher.rs`, `control.rs`)``

``- `apps/neuzot-lock`: ext-session-lock 잠금 화면 (`lock.rs`, `auth.rs`, `idle.rs`, `render.rs`)``

``- `apps/neuzot-keymap`: Corne v4(QMK) × `neuzot-comp` 단축키 SSOT 검증·생성기 (`keymap.toml`, `src/main.rs`)``

`` - **OS 이미지 (`os/`)**: `Containerfile`, `config.toml`, `rootfs/`, `scripts/` ``

`## 절대 불변식 (Invariants)`

``1. **단방향 DAG 엄수**: `apps/*`는 절대로 다른 `apps/*`를 `Cargo.toml` 의존성에 추가하지 않는다. 앱 간 통신은 오직 D-Bus(`org.neuzot.*`, `org.freedesktop.*`) 또는 Unix 소켓으로만 수행한다.``

``2. **계약 크레이트 순수성**: `crates/neuzot-proto`에는 DB, GPU, Wayland, async 런타임 의존성을 넣지 않는다(`serde`만 허용).``

``3. **UI 토큰 단일 진실원**: 테마 토큰·글래스 셰이더·모션·아이콘은 각 앱에 중복 작성하지 말고 `crates/neuzot-ui`에서 공유한다.``

`4. **프로세스 장애 격리**: 한 데몬의 패닉·종료가 다른 데몬이나 셸을 함께 중단시키지 않도록 IPC 타임아웃·재연결을 방어적으로 처리한다.`

``5. **검증된 엣지케이스 솔루션 흡수 (Reference-Driven Fixing)**: 자체 구현 컴포넌트(`neuzot-comp`, `neuzot-portal`, `neuzot-ime` 등)에서 앱 호환성 실패나 미지원 옵션·프로토콜 엣지케이스가 발견되면 추측으로 임시 땜질하지 않는다. 구조화 로그(`~/.local/state/neuzot/portal-edgecases.jsonl`, `journalctl`)로 페이로드를 확보한 뒤, 검증된 레퍼런스 구현체(`niri`, `cosmic-comp`, `wlroots`, `xdg-desktop-portal-gtk`/`-wlr`, `fcitx5`)의 처리 방식을 분석·흡수해 내재화하고 반드시 `cargo test` 회귀 테스트로 고정한다.``

``## 워커 위임 (`big-pickle`) 주의사항``

``- `big-pickle`은 Flatpak 샌드박스이므로 워커 내부에서 `cargo` 실행을 금지하고, 호스트 래퍼의 자동 검증(`cargo check` / `--verify-cmd "cargo test -p <crate>"`)으로 통과 여부를 확인한다.``

`## 토큰 절약 규칙`

`- 작업 시작 시 SPEC.md를 읽는다. 사용자 경험 리뷰와 사용자에게 보이는 기능의 설계·개발·수정에는 루트 UX.md도 읽고 관련 기준을 적용한다. meta.md, ARCHITECTURE.md는 지시가 있을 때만 읽는다.`

`- 대상 크레이트 밖의 소스는 읽지 않는다. 필요하면 파일 경로와 이유를 먼저 보고한다.`

``- 크레이트 검증은 격리 실행기가 호출하는 `tools/verify.sh <crate>`만 사용한다. `--workspace`는 최종 1회만.``

`- 같은 에러가 3회 반복되면 중단하고 원인만 보고한다.`

`- 불변식 5(레퍼런스 분석)는 SPEC에 명시된 경우에만 수행한다.`

`- 보고는 10줄 이내(변경 파일, 테스트 결과).`
## 셸 표시 언어

- 새 화면의 고정 문구는 한국어와 영어를 함께 작성한다. [UI 키트의 UiLanguage](crates/neuzot-ui/src/language.rs)와 [표시 언어 지침](UX.md#셸-표시-언어)을 따른다. 설정 키는 `rice-shell/ui.json`의 `language` 하나다.
- 드로어는 `domain.theme.ui_config.language`, 독립 창은 `neuzot_ui::UiLanguage::current()`로 표시 시점의 언어를 얻는다. 같은 화면의 라벨, 버튼, 안내, 오류, 접근성 이름에 같은 값을 전달한다. 언어별 렌더 캐시는 언어를 키에 포함하거나 전환 시 비운다.
- 사용자 입력, 앱이 전달한 내용, 번역 결과, 단축키 조합, IPC 명령과 저장용 ID는 보존한다. 표시 문구를 동작 식별자로 사용하지 않는다.
- 새 문구의 양쪽 언어와 설정 변경을 테스트한다. GUI가 바뀌면 격리 화면에서 긴 라벨이 좁은 폭에서도 잘리지 않는지 확인한다.

## GUI 동작 검증
- 코드 수정 후 위 격리 실행기에서 크레이트 검증(`tools/verify.sh`)과 관련 화면 검사를 실행한다. `quick`, `drawer-stress`, `gui-*`는 부분 검사다. 건너뛴 항목(`SKIP`)은 검증한 범위에서 제외한다.
- GUI 변경 시 해당 동작을 tools/nested-smoke.py에 추가하거나 갱신한다. 전용 Xvfb에서만 입력을 보내고, 출력된 경로의 PNG와 run.log, exit-code를 확인한다. 실제 사용자 세션에 입력을 보내거나 재시작하지 않는다.
- 실행이 차단되거나 이미지가 없으면 GUI 미검증으로 보고하고 실패 지점과 로그 경로를 남긴다. 빌드나 단위 테스트만으로 GUI 통과 처리하지 않는다.
