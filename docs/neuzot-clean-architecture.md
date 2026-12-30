# Neuzot 클린 아키텍처 기준서

> Neuzot은 각 기능을 독립적인 경량 헤드리스 백엔드로 분리하고, IPC와 선언적 UI 계약을 통해 Drawer를 중심으로 한 공통 UI 호스트에서 통합 렌더링하는 아키텍처를 지향한다.

**M1 · Track 1 · Track 2A 마감 · Track 2B 진행 준비 · 설치·배포 준비 완료 판정 보류**

`integration/modules`의 현행 운영 코드 기준은 `f10d2d4`다(M1 기준 태그 `m1-clean-arch` / `6dc0624`). 워크스페이스 51개 멤버는 운영 패키지 50개와 공개 API 경계 테스트 1개(`neuzot-boundaries`)다. 멤버 수로 실행 프로세스 수를 추정하지 않는다.

UI 프레임워크나 렌더러를 교체할 때 백엔드·도메인·계약 크레이트를 수정하지 않는 것이 설계 기준이다. 새 화면은 기본 비활성 상태다.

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

### 1.3 테스트 코드 배치
- **운영 코드와 테스트 코드는 파일 단위로 분리한다.** 운영 파일에는 테스트 함수나 테스트 전용 헬퍼를 인라인으로 작성하지 않는다.
- 단위 테스트와 테스트 전용 헬퍼는 대상 모듈의 별도 파일에 둔다. 예를 들어 `wayland.rs`에는 `#[cfg(test)] mod tests;` 선언만 추가하고, 테스트는 `wayland/tests.rs`에 작성한다.
- 통합 테스트는 별도 테스트 파일에 작성한다. 여러 모듈의 공개 API 경계를 검증하는 테스트는 `Integration/Boundaries`에 둔다.

## 2. 현행 구조와 소유권 (M1 ~ Track 2A)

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
| `Shared/ShellCommon` | `framed_stream`, `clipboard`, `desktop` 구독, `AppConfig` 병합, `ShellCredentials`, 번역 상태·정책 | `StreamEvent` / `TranslationEvent` / `HostEvent` 분리 완료 |
| `Storage/FileSystem` | 파일시스템 유틸 및 읽기 전용 Git 조회·검색·취소 세션 | 무-UI/GPU/`calloop` |

### 2.2 기능 모듈 · 백엔드 · 호스트
| 기능 | 소유 경로 (계약 · 설정 · 코어 · 서비스) | 호스트 / 전용 영역 · 비고 |
|---|---|---|
| **Explorer** | `Application/Explorer`(코어), `Explorer/Protocol`, `Explorer/Settings`, `Explorer/Service`(`neuzot-explorer`) | `View1` 목록 + `Files2` + `Catalog1`(메타데이터 7필드·ID 단건 실행) · 정상 서비스 시 Drawer `.desktop` 스캔 0건 · 서비스 미전달 시에만 fallback |
| **Translation** | `Shared/Translation`(순수 도메인, `serde`·`serde_json`만 의존), `Application/Translation/Protocol`, `Translation/Forms`, `Application/Translation`(서비스), `Application/TranslatePopup(/Settings)` | `View1.1` 비공개 기록 + `Translation1`(`Reply::Busy`/`Conflict` 구분·`Draft→Plan+ticket→Approve`) + `Translation1`·`View1.1` 단일 수락 게이트 60초 유휴 종료 · `forms`/`trusted-review` 기본 OFF |
| **Memo** | `Application/Memo`(코어), `Memo/Protocol`, `Memo/Service`(`neuzot-memo`) | `--memo-ipc-v1` stdio · 코어·서비스 무-UI/GPU · 리치 서식·도표·이미지만 전용 · 기본 fallback 유지·`memo-projection` 기본 OFF |
| **Keyboard · Bindings** | `Input/Keyboard`(코어), `Keyboard/Protocol`, `Keyboard/Service`(`neuzot-keyboard`), `Input/Bindings` | `--keyboard-panel` stdio · 코어 무-UI/GPU · 배열 그림만 전용 · `Drawer` 3곳 호출 어댑터 격리 완료 |
| **Mouse · Input** | `Input/Mouse`, `Input/Text(/IME)` | 마우스·단축키·설정 진입 유지 |
| **Appearance · Compositor** | `Appearance/Settings`, `Appearance/Wallpaper`(일회성 CLI), `Compositor(/Settings)` | `Drawer` 시스템 탭 통합 설정 호스트 방향 · 일반 수치·색상 선언 이관 완료 |
| **Controls · Dashboard** | `Device/Controls`, `Storage/FileSystem`, `Shell/Drawer` `services/dashboard` | 제어 초기화에서 `quota`·대시보드·Git 분리 · 차트·연속 슬라이더만 전용 · 새 상주 서비스 없음 |
| **AI Chat** | `Shell/Drawer/ai-chat`(헤드리스 lib: 채팅 정책·컨텍스트·카탈로그 소유), `Shell/Drawer` `state/ai_state/display` | UI에서 `ai_backend` 직접 참조 제거 완료 · 독립 `neuzot-ai-worker` 분리는 Track 2B 대상 |
| **Terminal · 기타 앱** | `Application/Terminal(/Protocol)`, `Application/ImageViewer`, `Application/TextExtractor`, `Shell/Drawer` `zoom` | PTY 셀/선택·Zoom 전용 표면 · `Terminal` `calloop` 주입·`AsyncFd` 안전화 완료 |
| **세션 · 셸 · 보안** | `Session/Store`, `Session/Portal`, `Session/bin`, `Shell/Notify`, `Shell/Tray`, `Security/{KeyHub, Lock, Polkit}` | `Store` 무-UI/GPU(Desktop+Clipboard 단일 시작점) · `neuzot-profile` 선택적 팝업 처리 통합 · `KeyHub` 권한 재설계는 Track 2B 대상 |
| **경계 통합 테스트** | `Integration/Boundaries` (`neuzot-boundaries`) | 공개 API 40건 · 프로토콜, 설정·실패 분류·용어집, 폼·IME, `Shared/LLM` 정책·마스킹, `Catalog1`·번역 유휴·전송 차단 |

Drawer에서 번역·설정, 메모·탐색기, 대시보드·제어, AI 표시부의 UI와 기능 어댑터를 분리했다. 실행 파일을 제공하는 패키지 간 직접 크레이트 의존은 0건이다. `forms`, `trusted-review`, `memo-projection`은 기본 비활성이다.

## 3. 보안과 전송 정책

- **KeyHub(현행 동결 경계 및 Track 2B 목표 경계)**:
  - 현행 동결 상태는 `CONSUMERS` 발신 PID·실행 파일·FD 피어 검증을 유지하며 일반 UI 호스트에 키나 비밀을 중계하지 않는다.
  - 확정된 목표 방향은 **Neuzot 데스크톱 전체에서 Drawer 종료 상태에서도 독립 동작하는 통합 인증정보 관리자**다. AI 공급자 선택·저장 책임은 채팅과 번역 각 모듈이 독점 관리하도록 이관하며, KeyHub는 공급자 선택과 독립적으로 **프로그램별·인증정보별 접근 권한**을 표현·판정한다.
  - **사용자 관리 CLI 실행과 실제 사용자 승인을 구분**해 다른 프로그램이 CLI를 실행하는 것만으로 관리 권한을 획득하지 못하게 설계한다. 기존 브라우저 OAuth 로그인·사용자 인증정보를 보존하며 시스템 키링 전환·외부 프로그램 연동(T3 Code, Paseo, Codex CLI, Claude Code, 브라우저 등)·OTP·SSH·권한 관리 GUI는 장기 목표로 두고 Track 2B에서는 책임 경계와 최소 범위만 확립한다.
- **Translation1**은 독립 창에서도 같은 정책을 적용한다. 일반 번역은 즉시 실행한다. `needs_review=true`이면 동일 스트림에서 `Draft → Plan + ticket → Approve → 재대조 → Accepted` 순서를 지킨다.
- 신뢰 검토 어댑터가 없으면 검토가 필요한 요청을 전송하지 않는다. 이름 상실·원문 또는 설정 변경·취소 시 검토를 폐기한다. 일반 뷰 이벤트에 승인·동의·키 제어권을 주지 않는다.
- `Compositor watch-desktop`은 Wayland 등록 주체의 FD를, `TextExtractor text-pty`는 Drawer 활성 표면과 세대·일련번호를 확인한다(`text-pty`의 `sensitive` 전달은 KeyHub 작업 완료 후 별도 단계에서 심의·적용한다).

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

**업그레이드 주의** — 구 `neuzot-pingdial` RPM 자체가 이전 마우스 IPC 제공 여부를 검사한다. 설치된 경우 새 마우스 패키지와 충돌할 수 있어 업그레이드 전에 별도 제거가 필요하며(격리 RPM DB에서 재현 및 선제거 후 업그레이드 확인), 자동 삭제 규칙은 추가하지 않았다.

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

### 5.2 해결 및 원인 미확정 항목

- **기존 번역 탭 IME Enter 결함 — 해결**: `46aae63`에서 `TabId::Translate`·`TabId::Ai`(`AiAuth` 포함)의 조합 중·동일 배치 커밋 직후 Enter/Shift+Enter를 차단했고, Track 1C 실환경 클라이언트 실사용 검증을 통과했다.
- **과거 설정 저장 `WouldBlock` — 실패 지점 계측 완료(과거 원인 미확정 유지)**: `46aae63`에서 잠금 경합(`LockBusy`), 로컬 진행 중(`Pending`), 잠금 전/후 관찰 충돌(`PreLockStale`/`Stale`), 미확인(`Unconfirmed`)을 타입·로그·UI 전 구간에서 구분하도록 보완했다. 과거 M1 시점 장애의 단발 원인은 단정하지 않는다.

### 5.3 미검증 및 보류 범위

- 호스트 RPM DB 기준 `BuildRequires` 충족 확인, 실제 호스트 RPM 설치·제거·업그레이드, 실제 로그인·`systemd --user` 자동 복구, 실 KeyHub·외부 AI 통신은 실환경 변경 금지 원칙에 따라 미수행.
- Track 2B(KeyHub 공급자 이관·`neuzot-ai-worker` 분리·수정된 권한 정책·`text-pty` `sensitive`)와 Track 3(전용 `TranslatePopup` 전체 동작, Drawer 320px 7탭, 2 MiB 직접 편집, 스트림 중단 시점, AI 화면 전체 동작 및 `5-B` 신규 화면 활성화 심의)은 남아 있다.

## 6. 마감 판정과 후속 순서

**M1 · Track 1(로컬·격리·사용자 실사용 확인) · Track 2A를 마감한다. 설치·배포 준비 완료 판정은 보류하며, 원격 푸시·`main` 병합·실설치·실세션 변경은 사용자 명시 승인 전 금지한다.**

1. **Track 1 — 완료** (실제 RPM 배포·호스트 실설치는 배포 승인 게이트로 분리).
2. **Track 2A — 완료** (헤드리스 `Shared/LLM`, AI·번역 정책 분리, 번역 서비스 유휴 종료, Explorer `Catalog1` 단일화).
3. **Track 2B — 보안·백엔드 (진행 예정, 단계별 결재)**
   - **2B-1**: 채팅·번역 공급자 설정의 각 모듈 독점 이관(최초 마이그레이션 1회 분리, 채팅의 번역 설정 직접 수정 제거, KeyHub 설정 소켓 폐지).
   - **2B-2**: 수정된 KeyHub 권한 정책(프로그램별·인증정보별 ACL, CLI 실행 vs 실제 사용자 승인 구분) 및 기존 환경변수 파일(`secrets.env`) 주입 경로 정리안 **사용자 사전 승인** 후 `neuzot-ai-worker` 헤드리스 분리 및 정책 적용.
   - **2B-3**: `text-pty` `sensitive` 전달(KeyHub 작업 완료 후 별도 단계).
4. **Track 3 — 화면과 렌더러**: 미검증 UI 경로와 신뢰 검토 동작을 확인한 뒤 `5-B` 신규 화면 활성화를 심의한다. 프레임워크 선정·렌더러 통일·디자인 개편은 백엔드·도메인·계약의 변경 없이 진행한다.

최종 완료 기준은 저장 손실·미승인 전송·권한 확대·이중 실행 없이 장애를 격리하고 복구하는 것이다. 헤드리스 빌드와 패키지 의존 경계를 유지하며 핵심 통합 테스트, 격리 검증과 실제 패키징·업그레이드 검증을 통과해야 한다.
