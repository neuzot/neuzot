# Neuzot 클린 아키텍처 기준서

> Neuzot은 각 기능을 독립적인 경량 헤드리스 백엔드로 분리하고, IPC와 선언적 UI 계약을 통해 Drawer를 중심으로 한 공통 UI 호스트에서 통합 렌더링하는 아키텍처를 지향한다.

**M1 · Track 1 · Track 2A · Track 2B · 전체 모듈 리팩토링·안정화(R1~R4) 마감 · 설치·배포 준비 완료 판정 보류**

`integration/modules`의 현행 운영 코드 기준은 `0a4fbcd`다(M1 기준 태그 `m1-clean-arch` / `6dc0624`). 워크스페이스 57개 멤버는 운영 패키지 55개(헤드리스 41개 + UI·컴포지터·표시 14개), 공개 API 경계 테스트 1개(`neuzot-boundaries`), 아키텍처 불변식·그래프 개발 도구 1개(`neuzot-arch-check`, 운영 RPM 미포함)다. 멤버 수로 실행 프로세스 수를 추정하지 않는다.

UI 프레임워크나 렌더러를 교체할 때 백엔드·도메인·계약 크레이트를 수정하지 않는 것이 설계 기준이다. 새 화면은 기본 비활성 상태다.

기능별 원본과 설치 후 반영 시점은 [RPM 소유권과 적용 경로](rpm-ownership.md)에 정리한다. 창 간격 변경의 저장과 적용을 구분하는 [설정 IPC 설계](settings-ipc.md)는 구현 전 계약이다.

## 1. 설계 원칙

### 1.1 책임과 의존 방향
1. **기능 모듈**이 업무 규칙, 상태 전이, 데이터 쓰기, 충돌·복구 판단과 논리적 화면 구성을 소유한다. 도메인 코드는 렌더러와 전송 형식을 모른다.
2. **기능별 계약과 설정**(`*/Protocol`, `*/Settings`)은 해당 기능이 호환성을 관리한다. 소비자가 여럿이어도 실행 파일과 UI·GPU 의존 없이 참조할 수 있게 둔다.
3. **공통 라이브러리**는 IPC 프레이밍, 버스 소유권, 설정 저장, 폼 모델, 헤드리스 LLM 실행 런타임, 입력·접근성 등 여러 기능에 같은 규칙이 적용되는 부분을 제공한다.
4. **UI 호스트**(`Drawer`, `neuzot-view`, 팝업)는 렌더링·입력·한글 IME·포커스·접근성을 맡는다. 조립부의 어댑터가 기능별 계약을 호스트 모델과 연결한다.

### 1.2 경계 선택과 변경 원칙
- 상태 소유자, 실행 수명, 장애·신뢰 경계와 통신 비용으로 프로세스 분리를 판단한다. 동기화·스트리밍·재연결은 기존 호스트·서비스와 공통 라이브러리에서 처리한다.
- **설정 관리 방식은 통일하고, 설정의 소유권은 분산한다.** `Shared/Config`가 경로·스키마 해석·잠금·원자적 저장·미지 필드 보존·복구·도메인 중립 실패 분류를 맡는다. 각 기능이 설정을 정의·검증·적용한다. 통합 설정 화면은 Drawer 시스템 탭을 중심으로 확장한다.
- 목록·검색은 `View1`(공개 1.0, 봉인된 `memfd`를 쓰는 비공개 1.1), 문서·폼은 로컬 `Shared/FormModel`과 기능별 IPC를 우선한다. 복수 제공자에서 한계가 입증될 때 `DocumentView1`을 재검토한다.
- 전용 UI는 공통 모델로 표현하기 어려운 화면 영역에 한정한다. 새 표현을 지원하면 공통 어댑터로 합칠 수 있도록 업무 로직을 분리한다.
- D-Bus 이름은 `DoNotQueue`로 기존 소유자를 유지한다. 이름을 잃으면 접수와 미확정 검토를 중단하고 종료한다. 실행 직전에 소유자를 다시 확인하며 승인·저장·전송 결과가 불명확할 때 자동 재실행하지 않는다.

### 1.3 테스트 코드 배치 및 자체 제작 툴 거버넌스
- **운영 코드와 테스트 코드는 파일 단위로 분리한다.** 운영 파일에는 테스트 함수나 테스트 전용 헬퍼를 인라인으로 작성하지 않는다.
- 단위 테스트와 테스트 전용 헬퍼는 대상 모듈의 별도 파일에 둔다. 예를 들어 `wayland.rs`에는 `#[cfg(test)] mod tests;` 선언만 추가하고, 테스트는 `wayland/tests.rs`에 작성한다.
- 통합 테스트는 별도 테스트 파일에 작성한다. 여러 모듈의 공개 API 경계를 검증하는 테스트는 `Integration/Boundaries`에 둔다.
- **자체 제작 툴 사전 판정 원칙**: 리팩토링·구현·검증 과정에서 저장소 내 자체 제작 스크립트·툴(`check-invariants.sh`, `tools/*`, `os/scripts/*` 등)을 관성적으로 재활용하지 않는다. 실행 전 아키텍처 승인자가 현행 구조와의 정합 여부를 검토해 재활용 적절·보완 후 사용·제외를 판정한다.

## 2. 현행 구조와 소유권 (M1 ~ R4)

### 2.1 공통 기반
| 경로 | 역할 | 경계 / 비고 |
|---|---|---|
| `Shared/Protocol` | `View1`(`1.0`/`private 1.1`), `discovery`, `Transport1`, `framing`, 공용 IPC 타입 | 기본 필수 의존은 `serde`만 사용 |
| `Shared/Bus` | 세션 D-Bus 단일 소유(`DoNotQueue`), `NameLost`, 고유 소유자 고정·소켓 무효화 | 새 상주 조정기 없이 서비스·클라이언트 공용 |
| `Shared/Config`, `Shared/Config/Editor` | 경로, `UiLanguage`, 스키마 해석, 잠금, 원자적 저장·복구, 도메인 중립 `SaveFailure` 5종(`stage`·로컬 문맥 분리) / 선택 `eframe` 편집기 | `Shared/Config` 무-`eframe` · CLI/GUI 실패 지점 구분 완료 |
| `Shared/FormModel` | `std`-only 8종 순수 문서·폼 모델(`section`~`progress`), 검증, 불변 참조·변경분 | 외부 의존 0(도메인·`serde`·IPC·GPU·호스트 비의존) |
| `Shared/Formats` | 문서 형식·구문 분석·진단 기반 | `Explorer`·`Drawer`·`Memo` 공용 |
| `Shared/LLM` | 헤드리스 LLM 런타임(`neuzot-llm`): 제공자 등록·모델/추론 타입·스트리밍 디코더·프로세스 그룹 취소·stdout/stderr 각 8 MiB 상한·다중 키 마스킹·`CredentialProvider` 주입 | 직접 의존 `libc`·`serde`·`serde_json`·`zeroize`만 사용 · 무-UI/GPU/D-Bus |
| `Shared/UI` | 레이아웃·토큰·테마·접근성·공통 입력 상태·`GlassRenderer`·`egui` 어댑터 | 렌더러·어댑터는 feature 분리 |
| `Shared/ViewHost/Core`, `Shared/ViewHost`, `Shared/ViewProvider` | `View1` 소비/제공 런타임 및 독립 창(`neuzot-view`) | `ViewHost/Core`는 기능·`eframe` 비의존 |
| `Shared/ShellCommon` | `default = []` · `framed_stream`, `clipboard`, `desktop` 구독, `AppConfig` 병합(`APP_CONFIG_SCHEMA = 3` 일회성 v2→v3 이관·`keyhub.json` 읽기 전용 폴백), `ShellCredentials`(`secrets.env` 자동 주입 제거), 선택적 `ui`/`shortcuts` 어댑터 | 기본 feature UI·GPU·Wayland 의존 0건 · `keyhub*`·`translate_state*` 이관 완료 · KeyHub 키 부재(`Ok(None)`) 시에만 CLI 자체 OAuth 유지 |
| `Storage/FileSystem` | 파일시스템 유틸, 읽기 전용 Git 조회·검색·취소 세션, 선택한 프로젝트의 확인 후 Pull·Commit·Push | 무-UI/GPU/`calloop` |
| `tools/arch-check` (`neuzot-arch-check`) | `guppy` (`0.19.3`) Cargo V2 패키지·feature 불변식 검증기(`check-invariants.sh` 백엔드) 및 `graphviz-rust` (`0.9.10`) DOT/SVG/PNG 의존성 시각화 도구 | `publish = false` · 운영 RPM 미포함 · `neuzot-*` 및 UI·GPU 의존 0건 |

### 2.2 기능 모듈 · 백엔드 · 호스트
| 기능 | 소유 경로 (계약 · 설정 · 코어 · 서비스) | 호스트 / 전용 영역 · 비고 |
|---|---|---|
| **Explorer** | `Application/Explorer`(코어), `Explorer/Protocol`, `Explorer/Settings`, `Explorer/Service`(`neuzot-explorer`) | `View1` 목록 + `Files2` + `Catalog1`(메타데이터 7필드·ID 단건 실행) · 정상 서비스 시 Drawer `.desktop` 스캔 0건 · 서비스 미전달 시에만 fallback |
| **Translation** | `Shared/Translation`(순수 도메인, `serde`·`serde_json`만 의존), `Application/Translation/Protocol`, `Application/Translation/Client`(`default = []`, `service`/`ui` 분리), `Translation/Forms`(무-`ShellCommon`), `Application/Translation`(서비스), `Application/TranslatePopup(/Settings)` | `View1.1` 비공개 기록 + `Translation1`(`Edit::Backend` 공급자 변경·`Reply::Busy`/`Conflict`·`Draft→Plan+ticket→Approve`) + 단일 수락 게이트 60초 유휴 종료 · `TranslatePopup` 중복 `rusto` OCR 제거 및 `TextExtractor` 단일화(`Recommends: neuzot-text-extractor`) · `forms`/`trusted-review` 기본 OFF |
| **Memo** | `Application/Memo`(코어), `Memo/Protocol`, `Memo/Service`(`neuzot-memo`) | `--memo-ipc-v1` stdio · 코어·서비스 무-UI/GPU · 리치 서식·도표·이미지만 전용 · 기본 fallback 유지·`memo-projection` 기본 OFF |
| **Keyboard · Bindings** | `Input/Keyboard`(코어), `Keyboard/Protocol`, `Keyboard/Service`(`neuzot-keyboard`), `Input/Bindings` | `--keyboard-panel` stdio · 코어 무-UI/GPU · 배열 그림만 전용 · `Drawer` 3곳 호출 어댑터 격리 완료 |
| **Mouse · Input** | `Input/Mouse`, `Input/Text(/IME)` | 마우스·단축키·설정 진입 유지 |
| **Appearance · Compositor** | `Appearance/Settings`, `Appearance/Wallpaper`(일회성 CLI), `Compositor(/Settings)` | `Drawer` 시스템 탭 통합 설정 호스트 방향 · 일반 수치·색상 선언 이관 완료 |
| **Controls · Dashboard** | `Device/Controls`, `Storage/FileSystem`, `Shell/Drawer/metrics`(`neuzot-agent-metrics` 헤드리스 lib: `agent_metrics`+`quota` 소유, `rusqlite`/`prost`/`sha2`/`base64` 격리), `Shell/Drawer` `services/dashboard` | `Drawer` 직접 의존에서 `rusqlite`/`prost`/`sha2`/`base64`/`rustix` 제거 · `Drawer` 초대형 파일 6종 역할별 분할(최장 874행) 및 Clippy 0건 · 차트·연속 슬라이더만 전용 · 새 상주 서비스·신규 RPM 없음 |
| **AI Chat** | `Shell/Drawer/ai-chat`(헤드리스 lib: 채팅 정책·컨텍스트·카탈로그 소유, `worker` feature 기본 OFF), `Application/AiWorker`(`neuzot-ai-worker` 독립 헤드리스 바이너리·RPM), `Shell/Drawer` `state/ai_state/display` | UI에서 `ai_backend` 직접 참조 및 Drawer `--ai-chat-worker` 제거 완료 · `neuzot-ai-worker` UI·GPU·Wayland 의존 0건 · 형제 바이너리 전용 실행(`Requires: neuzot-ai-worker`) |
| **Terminal · 기타 앱** | `Application/Terminal(/Protocol)`, `Application/ImageViewer`, `Application/TextExtractor`, `Shell/Drawer` `zoom` | `neuzot-terminal-v2` 추상 소켓·`Frame.sensitive`·실시간 `Action::Probe`/`Event::Sensitive` · PTY `ICANON && !ECHO`(오류 시 fail-closed) 감지 → Drawer `text-pty` `"text": null` 강제 → `TextExtractor` `Failure::Forbidden` · `TextExtractor` OCR 경로 `NEUZOT_OCR_MODELS` 우선 + `$XDG_DATA_HOME/neuzot/rusto-models` 읽기 전용 폴백(`O_PATH\|O_NOFOLLOW` + `/proc/self/fd` 고정 + `RTEN` 헤더 검증) |
| **세션 · 셸 · 보안** | `Session/Store`, `Session/Portal`, `Session/bin`, `Shell/Notify`, `Shell/Tray`, `Security/{KeyHub, KeyHub/Client, KeyHub/Prompt, Lock, Polkit}` | `Store` 무-UI/GPU · `neuzot-profile` 선택적 팝업 처리 통합 · `KeyHub` 3크레이트 분리(`neuzot-keyhub-client` 순수 헤드리스 lib · `neuzot-keyhub` 순수 헤드리스 데몬/CLI · `neuzot-keyhub-prompt` GUI bin, 단일 RPM `neuzot-keyhub` 유지) · `Bus`/`Lock`/`Polkit`/`Store` 계약 테스트 61건 구축 및 `Polkit --out` 파일 권한·경로 인자 검증 보완 |
| **경계 통합 테스트** | `Integration/Boundaries` (`neuzot-boundaries`) | 공개 API 46건 · 프로토콜, 설정·v3 마이그레이션·실패 분류·용어집, 폼·IME, `Shared/LLM` 정책·마스킹, `ShellCredentials` 안 A 계약, `Catalog1`·번역 유휴·공급자 이관·전송 차단 |

Drawer에서 번역·설정, 메모·탐색기, 대시보드·제어, AI 표시부의 UI와 기능 어댑터를 분리했다. 실행 파일을 제공하는 패키지 간 직접 크레이트 의존은 0건이다. `forms`, `trusted-review`, `memo-projection`은 기본 비활성이다.

## 3. 보안과 전송 정책

- **KeyHub(Track 2B 적용 완료 경계 및 장기 방향)**:
  - **독립 통합 인증정보 관리자**: Drawer 종료 상태에서도 개인 금고·시스템 키링 데몬, `neuzot-keyhub-prompt`, CLI(`auth login`, `vault`, `keyring`, `api`, `policy`)가 독립 동작한다. AI 공급자 설정 소켓(`serve`)과 Drawer KeyHub 공급자 선택 쓰기는 제거했고, 채팅(`ai.backend`)·번역(`translate.backend`) 각 모듈이 공급자 선택을 독점 소유한다.
  - **3축 권한 정책과 암호화 저장**: `Principal × Resource × Action -> Allow | Ask | Deny`(기본값 fail-closed `Deny`) 모델을 개인 금고(`PersonalData`)와 시스템 키링(`Database`) AEAD 암호화 파일 내부에 저장한다(기존 `policy` 없는 금고 하위 호환). 기본 내장 규칙으로 `neuzot-ai-worker`·`neuzot-translation-service`에 API 키 `use-secret` `Allow`, `neuzot-drawer`에 메타데이터 `read-metadata` `Allow`(비밀 작업 `Deny`), `neuzot-mouse-popup` 및 미등록 주체는 `Status` 포함 `Deny`를 적용한다.
  - **데몬 주도 승인과 자동화 경계**: CLI 실행 자체를 사용자 승인으로 간주하지 않으며 무승인 우회 옵션(`api set --stdin`, `api delete --yes`, `api personal add/edit --stdin`)을 제거했다. 잠금 해제 상태 변경·열람·`Ask` 확인은 데몬이 자체 세션 환경에서 단일 프롬프트 세마포어와 락 해제 대기로 `neuzot-keyhub-prompt`를 직접 실행하며, `RevealPersonal` 원문은 데몬 밖으로 내보내지 않는다. `policy set|delete`는 마스터 암호 재인증을 요구하고, `vault lock`·`keyring lock`은 즉시 잠금을 유지하며 열린 프롬프트를 즉시 취소한다. 셸·스크립트 인터프리터·범용 런처·`neuzot-keyhub` CLI·UI 호스트·비-ELF·심볼릭링크·다중 하드링크·임시/쓰기 가능 경로에는 자동화(`Allow`)를 부여하지 않는다.
  - **기존 인증정보 보존(안 A)**: `ShellCredentials`에서 `~/.config/neuzot/secrets.env` 자동 주입을 제거하되 기존 파일과 CLI 자체 OAuth 로그인은 보존한다. KeyHub에 키가 없는 정상 응답(`Ok(None)`)일 때만 CLI 자체 OAuth를 사용하며 잠금·접근 거부·오류를 키 부재로 취급하지 않는다.
  - **장기 방향(이번 구현 범위 제외)**: 외부 프로그램(T3 Code·Paseo는 Codex/AGY CLI 경유 간접 클라이언트 우선, 브라우저 등) 연동은 표준 Linux Secret Service(`org.freedesktop.secrets`) 호환성을 우선하며, 실제 외부 앱 연동·권한 관리 GUI·OTP·SSH·시스템 키링 전환(`transition activate`)은 별도 후속 과제로 분리한다.
- **Translation1**은 독립 창에서도 같은 정책을 적용한다. 일반 번역은 즉시 실행한다. `needs_review=true`이면 동일 스트림에서 `Draft → Plan + ticket → Approve → 재대조 → Accepted` 순서를 지킨다.
- 신뢰 검토 어댑터가 없으면 검토가 필요한 요청을 전송하지 않는다. 이름 상실·원문 또는 설정 변경·취소 시 검토를 폐기한다. 일반 뷰 이벤트에 승인·동의·키 제어권을 주지 않는다.
- `Compositor watch-desktop`은 Wayland 등록 주체의 FD를 확인한다. `TextExtractor text-pty`는 Drawer 활성 표면과 세대·일련번호에 더해 `neuzot-terminal-v2`의 실시간 PTY `termios`(`ICANON && !ECHO`, 조회 오류·단절·불일치 시 fail-closed) 민감 여부를 확인하며, 민감 시 Drawer가 `"text": null`을 강제하고 `TextExtractor`가 `status`·`read`·`ensure_current` 전 구간에서 `Failure::Forbidden`으로 차단한다.

## 4. 변경 기록

| 단계 · 상위 커밋 | 변경과 유지 조건 |
|---|---|
| M1 · `0db9440` | 구 테스트를 외부 아카이브로 격리했다. 일괄 복구하지 않는다. 현행 검증은 `Integration/Boundaries`와 `os/scripts/test-*`를 지정해 실행한다. |
| M1 · `a55cf7f` | `Security/Lock`의 rustix `Pid` 접근자를 `as_raw_pid()`로 수정했다. 피어 신원, 런타임 경로 소유·권한·심볼릭 링크 검사, `O_NOFOLLOW`, `0o600`, `try_lock`을 유지했다. |
| M1 · `b5409d7` | RPM 소스 준비 시 상위 커밋에 고정된 경로 의존을 수집하고 Git 원본별로 Cargo `[patch]`를 묶었다. 독립 창의 팝업 설정 정의를 포함했다. |
| M1 · `f506601` | Store·Clipboard의 D-Bus 활성화 경로를 같은 무인자 실행으로 맞추고 Clipboard 템플릿을 공통 rootfs로 통일했다. systemd의 `serve`도 같은 진입점으로 연결된다. |
| M1 · `e10fa1f` | 외부 프로젝트 PingDial의 gitlink·`.gitmodules`·Cargo `exclude`와 세션 등록·설정 진입·RPM spec·마우스 IPC 의존을 정리했다. 외부 원본과 과거 설정 백업 항목은 보존했다. |
| M1 · `a6f63db` | KeyHub가 단독 빌드에서도 사용하는 `neuzot-shell-common/application` feature를 명시했다. 권한·허용 목록은 유지했다. |
| Track 1A · `46aae63` | 기존 Drawer 번역·AI 탭(`AiAuth` 포함)의 조합 중·동일 배치 커밋 직후 Enter/Shift+Enter 제출·개행을 차단했다. `Shared/Config::SaveFailure` 도메인 중립 5종과 정적 `stage`·로컬 문맥을 분리하고 `Shared/Translation`(`ModeError<E>`) 순수 도메인을 유지했다. `Translation1` `Reply::Busy`/`Conflict`와 호스트별 `Pending`/`LockBusy` 안내를 구분했다. |
| Track 1B · `fbfd864` | `Session/bin/neuzot-profile` 원본에 선택적 팝업 처리를 통합하고 `os/rpm/neuzot-session-optional.patch`에서 깨진 프로필 hunk를 제거해 `--fuzz=0`·offset 0 적용을 복구했다. 패키징·세션 회귀 스크립트 4종을 현행 보안·운영 정책에 맞게 갱신했다. |
| Track 2A-1 · `fb7689f` | 헤드리스 `Shared/LLM`(`neuzot-llm`) 크레이트를 신설해 제공자·스트리밍·프로세스 그룹 취소·출력 상한·키 마스킹·`CredentialProvider` 주입을 집약했다. 채팅 정책·컨텍스트·카탈로그는 `Shell/Drawer/ai-chat`으로, 번역 정책·제공자는 `translate_state`/`Application/Translation`으로 분리하고 `StreamEvent`/`TranslationEvent`/`HostEvent`를 나눴다. `Security/KeyHub`·`Shared/Translation`은 무변경 유지. |
| Track 2A-2 · `f10d2d4` | `Application/Translation`에 `Translation1`·`View1.1` 단일 수락 게이트 기반 60초 유휴 종료를 적용했다. `Explorer`에 `org.neuzot.Explorer.Catalog1`(메타데이터 7필드·ID 단건 실행)을 추가해 정상 서비스 시 Drawer의 `.desktop` 중복 스캔을 제거하고 미전달 시에만 로컬 fallback을 유지했다. |
| Track 2B-1 · `0ea6d75` | 채팅·번역 공급자 설정을 각 모듈 독점 소유로 이관했다(`APP_CONFIG_SCHEMA = 3` 일회성 v2→v3 이관, `keyhub.json` 읽기 전용 폴백, 채팅의 번역 필드 쓰기 제거). `Translation1` `Edit::Backend`와 Drawer 번역 공급자 선택기를 추가하고 공급자 변경 시 이전 검토·모델 목록을 무효화했다. `neuzot-keyhub serve` 설정 소켓을 폐지하고 독립 `neuzot-keyhub auth login <id>`를 추가했다. |
| Track 2B-2a · `87a7c68` | 독립 헤드리스 `Application/AiWorker`(`neuzot-ai-worker` 바이너리·RPM, UI·GPU·Wayland 의존 0건)를 신설하고 `neuzot-drawer`의 `--ai-chat-worker` 제거·`neuzot-ai-chat` `worker` feature 격리·`Requires: neuzot-ai-worker`를 적용했다. `ShellCredentials`에서 `secrets.env` 자동 주입을 제거하고 기존 파일·OAuth 로그인을 보존하며 오류 시 OAuth 폴백을 차단했다. |
| Track 2B-2b · `e3e12b8` | `Security/KeyHub`에 3축 권한 정책(`Principal × Resource × Action -> Allow | Ask | Deny`), 두 암호화 금고 내부 저장(하위 호환), 데몬 주도 `neuzot-keyhub-prompt` 승인·재인증, `policy list|set|delete` CLI, 신뢰 식별 기반 직접 자동화 경계(`Store`/`Remove` 기본 `Deny`), 무승인 우회 옵션 제거, 즉시 잠금 유지, `125s` 대화형 D-Bus 타임아웃·`query_status`, `transition/host.rs` 코어 3종+선택 연동 3종 정합화를 적용했다. |
| Track 2B-3 · `1937cce` | `neuzot-terminal-protocol` 추상 소켓을 `neuzot-terminal-v2`로 상향하고 `Frame.sensitive`·실시간 읽기 전용 `Action::Probe`/`Event::Sensitive`를 추가했다. `neuzot-terminal`이 PTY `termios` `ICANON && !ECHO`(오류 시 fail-closed)를 감지하고, Drawer `text-pty`가 80ms 제한 실시간 조회 후 민감 시 `"text": null`을 강제해 `TextExtractor`가 전 구간 `Failure::Forbidden`으로 차단하도록 연결했다. |
| R1 (`#47`) · `512188d` | `Security/KeyHub` `neuzot-shell-common` `default-features = false` 적용으로 `wgpu`/`glyphon`/`glass-renderer` 유입을 제거했다. `Application/TranslatePopup` 중복 `cursor_ocr.rs`·`rusto`·`grim`을 제거하고 `TextExtractor`(`NEUZOT_OCR_MODELS` 우선 + `rusto-models` 읽기 전용 `O_PATH\|O_NOFOLLOW` + `RTEN` 헤더 검증)로 단일화했다(`neuzot-translate-popup.spec` Release 5·`Recommends: neuzot-text-extractor`). `Translation`/`Drawer`/`Shared/UI` 비-smithay 경고와 구 `PingDial` 주석을 정리했다. |
| R2 (`#48`) · `1d994e9` | `Shared/Bus`(8)·`Security/Lock`(12)·`Security/Polkit`(23)·`Session/Store`(18) 4개 핵심 모듈에 총 61건의 §1.3 분리 계약 테스트를 구축했다. 테스트 중 발견된 `Polkit --out` 기존 `0644`/하드링크/FIFO 기록 결함(`O_NOFOLLOW\|O_NONBLOCK` + `truncate(false)` + 메타데이터 검증 후 `set_len(0)`)과 `--out`/`--reply-socket` 공백·옵션 오인을 함께 보완했다. |
| 불변식 강화 (`#51`) · `f98a899` | `check-invariants.sh`를 Cargo 실제 해석 트리(`normal`/`build` vs `dev` 분리, 누락 패키지 실패, 기본 feature 유입 차단, 자동 헤드리스 검사) 기반으로 개편했다. |
| R3a (`#49`) · `ec621fc` | `Security/KeyHub`를 `neuzot-keyhub-client`(순수 lib)·`neuzot-keyhub`(순수 헤드리스 데몬/CLI, UI·GPU·Wayland·`wl-clipboard-rs` 0건)·`neuzot-keyhub-prompt`(GUI bin, 무-`wgpu`/`glyphon`) 3크레이트로 분리하고 단일 `neuzot-keyhub` RPM과 `build-rpm.py` 다중 `-p` 스테이징을 정합화했다. |
| R3b (`#49`) · `67a6fd8` | `Shared/ShellCommon`에서 `keyhub*`를 `Security/KeyHub/Client`(무-`ShellCommon`)로, `translate_state*`를 신규 통합 패키지 `Application/Translation/Client`(`default = []`, `service`/`ui` 분리)로 이관하고 `Shared/ShellCommon` `default = []` 전환을 완료했다(`Shared/Config`·`Shared/Translation` 무변경, `Forms` 무-`ShellCommon`, 불변식 임시 예외 0건). |
| R4a (`#50`) · `b882617` | `Shell/Drawer`의 `agent_metrics`(16파일)·`quota`(10파일)를 헤드리스 라이브러리 `Shell/Drawer/metrics`(`neuzot-agent-metrics`)로 분리하고 `Drawer` 직접 의존에서 `rusqlite`/`prost`/`sha2`/`base64`/`rustix`를 제거했다(단일 `neuzot-drawer` RPM `source_paths` 정합, §1.3 단위 테스트 28건 구축). |
| 불변식·시각화 도구 (`#51`) · `2080f5a` | `guppy`(`0.19.3`)와 `graphviz-rust`(`0.9.10`)를 도입한 전용 개발 도구 `tools/arch-check`(`neuzot-arch-check`, `publish = false`, 운영 RPM 미포함)를 신설하고 `check-invariants.sh` 백엔드로 전환했다. 패키지별 V2 독립 해석·최단 경로 추적·DOT/SVG/PNG 출력이 동작한다. |
| R4b (`#50`) · `0a4fbcd` | `Shell/Drawer` 초대형 파일 6종(`wayland.rs`, `ui/ai_tab.rs`, `ui/system_tab.rs`, `app/reducer.rs`, `ui/markdown.rs`, `main.rs`)을 동작 무변경으로 18개 역할별 하위 모듈(최장 874행)로 분할하고, 기존 `Drawer` Clippy 경고 8건(기본 6 + `forms.rs` 2)을 정리해 기본 및 `forms,trusted-review` 모두 0건을 달성했다. |

**업그레이드 주의**
- 구 `neuzot-pingdial` RPM 자체가 이전 마우스 IPC 제공 여부를 검사한다. 설치된 경우 새 마우스 패키지와 충돌할 수 있어 업그레이드 전에 별도 제거가 필요하며(격리 RPM DB에서 재현 및 선제거 후 업그레이드 확인), 자동 삭제 규칙은 추가하지 않았다.
- `neuzot-drawer` Release 7은 `Requires: neuzot-ai-worker`와 `Conflicts: neuzot-terminal < 0.1.0-2`를 선언해 독립 AI 워커 부재 및 구 v1 터미널 소켓 불일치를 방지한다(`Suggests: neuzot-terminal` 선택 설치 유지).

**단독 체크아웃 빌드 정책** — 재귀 gitlink 33개 중 Cargo 루트 26개에서 말단 6개(`Security/Lock`, `Shared/Config`, `Shared/Formats`, `Shared/Protocol`, `Shared/Translation`, `Storage/FileSystem`)만 단독 오프라인 체크아웃 빌드를 지원한다. 통합 의존 모듈 19개와 `smithay`는 상위 `integration/modules` 핀(`Cargo.toml` `[patch]` + `Cargo.lock`) 및 `os/scripts/build-rpm.py` 스테이징을 공식 빌드 경로로 사용한다.

## 5. 검증 결과와 한계

### 5.1 통과

| 단계 · 기준점 | 확인한 범위 | 결과 |
|---|---|---|
| M1 · `a55cf7f`~`a6f63db` | 워크스페이스 50멤버, 헤드리스 17종, RPM `--plan`/`--prepare-only` 19종, 격리 4단계(서비스 수명·3B 입력/표시/전송/저장·P2~W2), `neuzot-boundaries` 19/19 | 통과. |
| Track 1A · `46aae63` | `check-invariants.sh`, 워크스페이스, 헤드리스 7종 `--no-default-features`, `neuzot-translation` 의존 트리(`serde`·`serde_json`만 확인), `forms,trusted-review`, `neuzot-boundaries` 23/23(병렬·단일 각 10회), 분리 단위 테스트 3종 | 통과. 신규 경계 테스트에서 fork 직후 `LockBusy`를 관측해 별도 프로세스 격리 반영. |
| Track 1B · `fbfd864` | `test-build-rpm.py`(4/4), `test-release-preflight.py`(9/9), `test-profile.sh`, `test-user-session.sh`, `test-session.sh`, `check-invariants.sh`, 실제 `rpmbuild -ba` 32/32 RPM(호스트 DB 격리·빌드만 `--nodeps`, 92경로 `MANIFESTS` 충돌 0), 격리 RPM 신규 설치·업그레이드·제거·`PingDial` 충돌/선제거 업그레이드, `systemd-analyze --user verify`, 사설 D-Bus 활성화·연결 상실·계측 `NameLost` | 통과. |
| Track 1C (실사용 확인) | 사용자가 실세션·실환경 클라이언트에서 직접 실사용 검증 | 합격 판정. |
| Track 2A-1 · `fb7689f` | `check-invariants.sh`, 워크스페이스 51멤버, 헤드리스 8종 `--no-default-features`, `neuzot-llm` Clippy `-D warnings`·`fmt`·의존 트리, `forms,trusted-review`, `neuzot-boundaries` 37/37 + 분리 단위 28/28, 순수 `HEAD` `--prepare-only` 4종(`Shared/LLM` 포함·`Cargo.lock` 핀 일치) | 통과. 인라인 테스트 0건, 동결 경계 수정 0건. |
| Track 2A-2 · `f10d2d4` | `check-invariants.sh`, 워크스페이스, 헤드리스 12종 `--no-default-features`, `forms,trusted-review`, `neuzot-boundaries` 40/40 + 단위·통합 16건, 사설 D-Bus 번역 60초 유휴 종료/재활성화/단절 종료 및 Explorer `Catalog1` 파일 열기 0건·부재 fallback·직접 거절 비재실행, `test-build-rpm.py`(4/4), `test-release-preflight.py`(9/9), 순수 `HEAD` `--prepare-only` 3종 | 통과. |
| Track 2B-1 · `0ea6d75` | `check-invariants.sh`, 워크스페이스, 헤드리스 10종, `forms,trusted-review`, `neuzot-boundaries` 46/46, 관련 단위·통합 37/37(사설 D-Bus 공급자 변경 전 티켓 거절·320/440px 16조합 배치·모의 터미널 `auth login` 포함), 패키징 회귀 13/13, 순수 `HEAD` `--prepare-only` 3종(`neuzot-keyhub` 456핀·`neuzot-drawer` 433핀·`neuzot-translation-service` 337핀) | 통과. |
| Track 2B-2a · `87a7c68` | `check-invariants.sh`, 워크스페이스 52멤버, 헤드리스 8종, `neuzot-ai-worker` 의존 트리(UI/GPU/Wayland 0건)·`neuzot-drawer` `worker` feature 미활성화, Clippy `-D warnings`, `neuzot-boundaries` 46/46·워커 계약·채팅·LLM·RPM 회귀 13/13, `secrets.env` 미접근 검증, 순수 `HEAD` `--prepare-only` 2종(`neuzot-ai-worker` 337핀·`neuzot-drawer` 433핀) | 통과. |
| Track 2B-2b · `e3e12b8` | `check-invariants.sh`, 워크스페이스, 헤드리스 8종, `forms,trusted-review`, Clippy `-D warnings`(`--all-targets`), Rust 74/74(사설 D-Bus `tests/access`·`tests/auth`·구 금고 하위 호환·3.2초 지연 승인·즉시 잠금·OSTree 기준 경로 포함), 패키징 회귀 13/13, 순수 `HEAD` `--prepare-only` 4종(`neuzot-keyhub`·`neuzot-drawer`·`neuzot-ai-worker`·`neuzot-translation-service`) | 통과. |
| Track 2B-3 · `1937cce` | `check-invariants.sh`, 워크스페이스, 헤드리스 3종, `forms,trusted-review`, Clippy `-D warnings`(`--all-targets`), Rust 63/63(신규 15: `neuzot-terminal-v2` 프로토콜·`termios` 4조합 및 invalid fd·격리 실제 PTY 무출력 `stty -echo`/`echo`·Drawer `TextPty`·격리 `neuzot-extractord` 전 구간 `Forbidden` 포함), 패키징 회귀 13/13, 순수 `HEAD` `--prepare-only` 3종(`neuzot-terminal`·`neuzot-drawer`·`neuzot-text-extractor`) | 통과. |
| R1 (`#47`) · `512188d` | `check-invariants.sh`, `KeyHub` 무-`wgpu`/`glyphon`·`TranslatePopup` 무-`rusto`, 워크스페이스 전체 및 Drawer `forms,trusted-review` 비-smithay 경고 0건, 변경 5종 Clippy `-D warnings`, Rust 84/84(격리 KeyHub 포함)·RPM 회귀 13/13, 순수 `HEAD` `--prepare-only` 5/5 | 통과. |
| R2 (`#48`) · `1d994e9` | `check-invariants.sh`, 워크스페이스 비-smithay 경고 0건, 대상 4종 Clippy `-D warnings`, `Bus`(8)·`Lock`(12, 단독 오프라인 포함)·`Polkit`(23, `--out` 보안 보완 포함)·`Store`(18, 사설 버스 이중 이름·Clipboard 단독 재획득) = 61/61(8스레드 병렬 10회 포함), `neuzot-boundaries` 46/46, 순수 `HEAD` `--prepare-only` 3/3 | 통과. Store 혼합 빈 형식 차이는 호환성 판단 후속 기록. |
| R3 (`#49`) · `ec621fc`, `67a6fd8` | `check-invariants.sh`(임시 예외 0건 종료, `headless=40, ui_allowed=14`), `KeyHub` 순수 헤드리스·`ShellCommon`/`TranslationClient`/`KeyHubClient` 기본 헤드리스 트리, 워크스페이스·Drawer `forms,trusted-review` 비-smithay `rustc` 경고 0건, Drawer 제외 8종 및 `TranslationClient`(기본/`service`/`ui`) Clippy `-D warnings`, Rust 82/82(격리 KeyHub 12/12·편집기 2/2·Prompt 6/6·boundaries 46/46), `test-build-rpm.py` 6/6, 순수 `HEAD` `--prepare-only` 5/5(`cargo tree` 19/19) | 통과. |
| R4a (`#50`) · `b882617` | `check-invariants.sh`(`headless=41, ui_allowed=14`), `neuzot-agent-metrics` 무-UI/GPU/Wayland 및 Clippy `-D warnings`·단위 테스트 28/28(병렬 4·8·12회, `boundaries` 46/46 포함), 워크스페이스·Drawer `forms,trusted-review` 비-smithay `rustc` 경고 0건, 순수 `HEAD` `neuzot-drawer` `--prepare-only`(32멤버·436핀·metrics 37파일·구 사본 0건) | 통과. |
| 불변식·시각화 (`#51`) · `f98a899`, `2080f5a` | `CARGO_NET_OFFLINE=true bash check-invariants.sh`(`headless=42, ui_allowed=14`, ~0.49초), `neuzot-arch-check` Clippy `-D warnings` 및 단위 테스트 5/5(실 워크스페이스·누락 패키지·헤드리스/feature/계약 실패·합성 `bin→bin` normal/build vs dev·Graphviz DOT/SVG/PNG), `neuzot-boundaries` 46/46, 순수 `HEAD` `neuzot-drawer` `--prepare-only`에서 `tools/arch-check`/`guppy`/`graphviz-rust` 0건 확인 | 통과. |
| R4b (`#50`) · `0a4fbcd` | `check-invariants.sh`(`headless=42, ui_allowed=14`), `Drawer` 6개 초대형 파일 분할(최장 874행·원본 대조 일치) 및 기본/`forms,trusted-review` `--no-deps` Clippy `-D warnings` **0건**, Cargo 테스트 86/86 + 기능 조합 7/7, 순수 `HEAD` `neuzot-drawer` `--prepare-only` 32멤버·436핀·신규 18파일 일치(`guppy`/`graphviz-rust` 0건) | 통과. |

### 5.2 해결 및 원인 미확정 항목

- **기존 번역 탭 IME Enter 결함 — 해결**: `46aae63`에서 `TabId::Translate`·`TabId::Ai`(`AiAuth` 포함)의 조합 중·동일 배치 커밋 직후 Enter/Shift+Enter를 차단했고, Track 1C 실환경 클라이언트 실사용 검증을 통과했다.
- **과거 설정 저장 `WouldBlock` — 실패 지점 계측 완료(과거 원인 미확정 유지)**: `46aae63`에서 잠금 경합(`LockBusy`), 로컬 진행 중(`Pending`), 잠금 전/후 관찰 충돌(`PreLockStale`/`Stale`), 미확인(`Unconfirmed`)을 타입·로그·UI 전 구간에서 구분하도록 보완했다. 과거 M1 시점 장애의 단발 원인은 단정하지 않는다.

### 5.3 전체 모듈 리팩토링 감사 결과 (`e3306c2`, 읽기 전용)

- **달성 확인**: 51개 운영 패키지의 개별 `cargo tree` 실측 기준 **36개 순수 헤드리스**(UI·Wayland·GPU·폰트 의존 0건), bin-to-bin 직접 의존 0건, 운영 파일 인라인 `#[test]` 0건(§1.3 준수), `TODO/FIXME/HACK` 0건.
- **발견된 주요 문제점**:
  1. **의존성 누수**: `Security/KeyHub/Cargo.toml`의 `neuzot-shell-common`에 `default-features = false`가 누락되어 불필요한 `wgpu`·`glyphon`·`neuzot-ui/glass-renderer`가 유입됨. 또한 헤드리스 데몬(`neuzot-keyhub`)과 `eframe` GUI(`neuzot-keyhub-prompt`)가 단일 크레이트에 결합됨.
  2. **중복 OCR 및 자동 다운로드**: `Application/TranslatePopup/src/cursor_ocr.rs`가 `Application/TextExtractor/src/ocr.rs`와 별도로 `rusto` OCR 엔진을 중복 내장하고 런타임에 모델을 자동 다운로드함.
  3. **비-smithay 컴파일 경고 11건 + 구 주석**: `Shell/Drawer`(9건), `Application/Translation/src/store.rs` 미사용 `export_glossary`/`restore_glossary`(2건), `Shared/UI/src/raster.rs`(테스트 2건), `check-invariants.sh` 구 `PingDial` 주석.
  4. **테스트 편중**: 전체 133,988 prod LOC 대비 5,089 test LOC(3.8%), 37/52 크레이트가 직접 테스트 0건(`Shared/Bus`, `Security/Lock`, `Security/Polkit`, `Session/Store`, `Compositor`, `Input/*`, `TranslatePopup` 등).
  5. **수평 결합 및 UI 호스트 비대화**: `Shared/ShellCommon`(4,904 LOC, 9개 역의존)이 `translate_state/*`·`keyhub/*`·`theme.rs` 등을 혼재하고 `default = ["ui"]`를 유지함. `Shell/Drawer`(53,304 prod LOC)가 `agent_metrics`+`quota`(4,246 LOC: `rusqlite`, `prost`, Google Calendar OAuth·HTTP)와 1,000+ LOC 초대형 파일을 다수 보유.
  6. **관찰 항목(이번 라운드 범위 외)**: `tools/feature.py` 메타데이터(12/52), `RICE_*`/`rice-input` 잔존 명명, `neuzot-mouse-popup` 바이너리명, 3개 UI 렌더링 스택(`eframe/egui`·`wgpu GlassRenderer`·CPU) 병존.

### 5.4 미검증 항목과 별도 후속 과제 구분

- **미검증 항목(실환경 승인 및 Track 3 대상)**:
  - 실환경 변경 금지 원칙에 따른 미수행: 호스트 RPM DB `BuildRequires`·실제 호스트 RPM 설치/업그레이드/제거, 실 로그인·`systemd --user` 복구, 실 KeyHub·시스템 키링 전환·외부 AI 통신, 실 Wayland `neuzot-keyhub-prompt`·`sudo`/`ssh` PTY, `main` 병합 및 CI 재실행.
  - R2 이후 후속 테스트 대상: `Compositor` · `Input/*` · `Application/Memo` · `Application/TranslatePopup` · `Shared/ViewHost` · `Shared/ViewProvider` · `Shell/Notify` · `Device/Controls`.
  - Track 3 UI 검증 대상: 전용 `TranslatePopup` 전체 동작, Drawer 320px 7탭, 2 MiB 직접 편집, 스트림 중단 시점, AI 화면 전체 동작, `5-B` 신규 화면(`forms`, `trusted-review`, `memo-projection`) 활성화 심의.
- **별도 후속 과제(이번 리팩토링·안정화 범위에서 제외)**:
  - 신규 기능 개발·제품 확장, 대규모 UI 디자인 개편 및 3개 UI 렌더러 통일.
  - KeyHub 장기 과제: 외부 프로그램 실제 연동(표준 Secret Service 우선)·권한 관리 GUI·OTP/SSH·시스템 키링 전환(`transition activate`).
  - R2~R4 중 발견된 경미 후속 검토 항목: `Session/Store` 혼합 빈 MIME 형식 처리 차이(`CommitCurrent` `InvalidSize` vs `ImportCurrent`/`SetCurrent` 저장, Wayland/X11 마커 MIME 호환성 검토), `Input/Keyboard`(`xremap.rs:359`)·`Application/Memo`(`document.rs:87`) 기존 Clippy 경고 각 1건.
  - 이번 라운드 미선택 정리 항목: `tools/feature.py` 전수 확장(`P1-4`), `Shell/Drawer` 내장 `memo-fallback`·`--keyboard-panel` 제거(`P1-5`), 레거시 명명 일괄 정리.

## 6. 마감 판정과 후속 순서

**M1 · Track 1(로컬·격리·사용자 실사용 확인) · Track 2A · Track 2B · 전체 모듈 리팩토링·안정화(R1~R4) 및 `guppy`/`graphviz-rust` 불변식·시각화 도구 도입을 로컬 마감한다. 설치·배포 준비 완료 판정은 보류하며, 코드 원격 푸시·PR·`main` 병합·실설치·실세션 변경은 사용자 명시 승인 전 금지한다.** (추적: GitHub `#44` 진행 중, 감사·계획 총괄 `#51` 및 단계별 이슈 `#47`~`#50` 프로젝트 `In review` 대기)

1. **Track 1 — 완료** (실제 RPM 배포·호스트 실설치는 배포 승인 게이트로 분리).
2. **Track 2A — 완료** (헤드리스 `Shared/LLM`, AI·번역 정책 분리, 번역 서비스 유휴 종료, Explorer `Catalog1` 단일화).
3. **Track 2B — 완료** (`2B-1` 채팅·번역 공급자 이관 및 KeyHub 설정 소켓 폐지, `2B-2` 독립 `neuzot-ai-worker`·안 A·KeyHub 3축 권한 정책·암호화 저장·데몬 주도 승인·재인증 CLI, `2B-3` `neuzot-terminal-v2` 및 `text-pty` `sensitive` 전달).
4. **Track 3 전 전체 모듈 리팩토링·안정화 (`R1~R4`, `#51`) — 로컬 완료 (`In review`)**
   - **R1 (`#47`, `512188d`)**: `KeyHub` 무-`wgpu`, `TranslatePopup` 중복 `rusto` OCR 제거·`TextExtractor` 단일화, 비-smithay 경고 정리 완료.
   - **R2 (`#48`, `1d994e9`)**: `Bus`·`Lock`·`Polkit`·`Store` 계약 테스트 61건 구축 및 `Polkit --out` 보안·인자 보완 완료.
   - **불변식·시각화 (`#51`, `f98a899`, `2080f5a`)**: `guppy` + `graphviz-rust` 기반 `tools/arch-check` 도입 및 `check-invariants.sh` 전환 완료.
   - **R3 (`#49`, `ec621fc`, `67a6fd8`)**: `KeyHub` 3크레이트 분리(단일 RPM) + `Shared/ShellCommon` 분해(`keyhub*`·`translate_state*` 이관, `default = []`) 완료.
   - **R4 (`#50`, `b882617`, `0a4fbcd`)**: `Shell/Drawer/metrics` 헤드리스 분리(28 테스트) + 초대형 파일 6종 분할(최장 874행) + Drawer Clippy 0건 완료.
5. **Track 3 — 검증·안정화 및 화면 심의 (사용자 승인 대기)**: `R1~R4` 로컬 마감 기준(`0a4fbcd`)에서 미검증 UI 경로, 실환경/배포 확인 및 `5-B` 신규 화면 활성화를 심의한다. 신규 기능 개발·제품 확장·대규모 UI 디자인 개편은 별도 후속 과제로 분리한다.

최종 완료 기준은 저장 손실·미승인 전송·권한 확대·이중 실행 없이 장애를 격리하고 복구하는 것이다. 헤드리스 빌드와 패키지 의존 경계를 유지하며 핵심 통합 테스트, 격리 검증과 실제 패키징·업그레이드 검증을 통과해야 한다.
