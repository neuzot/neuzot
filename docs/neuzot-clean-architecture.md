# Neuzot 클린 아키텍처 기준서

> Neuzot은 각 기능을 독립적인 경량 헤드리스 백엔드로 분리하고, IPC와 선언적 UI 계약을 통해 Drawer를 중심으로 한 공통 UI 호스트에서 통합 렌더링하는 아키텍처를 지향한다.

**M1 구조 개편 마감 · 설치·배포 준비 완료 판정 보류**

`integration/modules`의 운영 코드 기준은 `a6f63db`다. 워크스페이스 50개 멤버는 운영 패키지 49개와 공개 API 경계 테스트 1개다. 멤버 수로 실행 프로세스 수를 추정하지 않는다.

UI 프레임워크나 렌더러를 교체할 때 백엔드·도메인·계약 크레이트를 수정하지 않는 것이 설계 기준이다. 새 화면은 기본 비활성 상태다.

## 1. 설계 원칙

### 1.1 책임과 의존 방향
1. **기능 모듈**이 업무 규칙, 상태 전이, 데이터 쓰기, 충돌·복구 판단과 논리적 화면 구성을 소유한다. 도메인 코드는 렌더러와 전송 형식을 모른다.
2. **기능별 계약과 설정**(`*/Protocol`, `*/Settings`)은 해당 기능이 호환성을 관리한다. 소비자가 여럿이어도 실행 파일과 UI·GPU 의존 없이 참조할 수 있게 둔다.
3. **공통 라이브러리**는 IPC 프레이밍, 버스 소유권, 설정 저장, 폼 모델, 입력·접근성 등 여러 기능에 같은 규칙이 적용되는 부분을 제공한다.
4. **UI 호스트**(`Drawer`, `neuzot-view`, 팝업)는 렌더링·입력·한글 IME·포커스·접근성을 맡는다. 조립부의 어댑터가 기능별 계약을 호스트 모델과 연결한다.

### 1.2 경계 선택과 변경 원칙
- 상태 소유자, 실행 수명, 장애·신뢰 경계와 통신 비용으로 프로세스 분리를 판단한다. 동기화·스트리밍·재연결은 기존 호스트·서비스와 공통 라이브러리에서 처리한다.
- **설정 관리 방식은 통일하고, 설정의 소유권은 분산한다.** `Shared/Config`가 경로·스키마 해석·잠금·원자적 저장·미지 필드 보존·복구를 맡는다. 각 기능이 설정을 정의·검증·적용한다. 통합 설정 화면은 Drawer 시스템 탭을 중심으로 확장한다.
- 목록·검색은 `View1`(공개 1.0, 봉인된 `memfd`를 쓰는 비공개 1.1), 문서·폼은 로컬 `Shared/FormModel`과 기능별 IPC를 우선한다. 복수 제공자에서 한계가 입증될 때 `DocumentView1`을 재검토한다.
- 전용 UI는 공통 모델로 표현하기 어려운 화면 영역에 한정한다. 새 표현을 지원하면 공통 어댑터로 합칠 수 있도록 업무 로직을 분리한다.
- D-Bus 이름은 `DoNotQueue`로 기존 소유자를 유지한다. 이름을 잃으면 접수와 미확정 검토를 중단하고 종료한다. 실행 직전에 소유자를 다시 확인하며 승인·저장·전송 결과가 불명확할 때 자동 재실행하지 않는다.

## 2. M1 구조와 소유권

### 2.1 공통 기반
| 경로 | 역할 | 경계 / 비고 |
|---|---|---|
| `Shared/Protocol` | `View1`(`1.0`/`private 1.1`), `discovery`, `Transport1`, `framing`, 공용 IPC 타입 | 기본 필수 의존은 `serde`만 사용 |
| `Shared/Bus` | 세션 D-Bus 단일 소유(`DoNotQueue`), `NameLost`, 고유 소유자 고정·소켓 무효화 | 새 상주 조정기 없이 서비스·클라이언트 공용 |
| `Shared/Config`, `Shared/Config/Editor` | 경로, `UiLanguage`, 스키마 해석, 잠금, 원자적 저장·복구 / 선택 `eframe` 편집기 | `Shared/Config`에서 `eframe` 제거 완료 |
| `Shared/FormModel` | `std`-only 8종 순수 문서·폼 모델(`section`~`progress`), 검증, 불변 참조·변경분 | 외부 의존 0(도메인·`serde`·IPC·GPU·호스트 비의존) |
| `Shared/Formats` | 문서 형식·구문 분석·진단 기반 | `Explorer`·`Drawer`·`Memo` 공용 |
| `Shared/UI` | 레이아웃·토큰·테마·접근성·공통 입력 상태·`GlassRenderer`·`egui` 어댑터 | 렌더러·어댑터는 feature 분리 |
| `Shared/ViewHost/Core`, `Shared/ViewHost`, `Shared/ViewProvider` | `View1` 소비/제공 런타임 및 독립 창(`neuzot-view`) | `ViewHost/Core`는 기능·`eframe` 비의존 |
| `Shared/ShellCommon` | `framed_stream`, `clipboard`, `desktop` 구독, `AppConfig` 병합, 기존 `ai_backend` 어댑터 | `ui`와 `clipboard` 분리 · `application` 내 AI·설정 결합 잔존 |
| `Storage/FileSystem` | 파일시스템 유틸 및 읽기 전용 Git 조회·검색·취소 세션 | 무-UI/GPU/`calloop` |

### 2.2 기능 모듈 · 백엔드 · 호스트
| 기능 | 소유 경로 (계약 · 설정 · 코어 · 서비스) | 호스트 / 전용 영역 · 비고 |
|---|---|---|
| **Explorer** | `Application/Explorer`(코어), `Explorer/Protocol`, `Explorer/Settings`, `Explorer/Service`(`neuzot-explorer`) | `View1` 목록 + `Files2` · 서비스 무-UI/GPU · 로컬 카탈로그 포트 유지(이중 스캔 IPC 이월) |
| **Translation** | `Shared/Translation`(순수 도메인), `Application/Translation/Protocol`, `Translation/Forms`, `Application/Translation`(서비스), `Application/TranslatePopup(/Settings)` | `View1.1` 비공개 기록 + `Translation1`(12슬롯·64KiB 설정·`Draft→Plan+ticket→Approve`) · 서비스 무-UI/GPU · `forms`/`trusted-review` 기본 OFF |
| **Memo** | `Application/Memo`(코어), `Memo/Protocol`, `Memo/Service`(`neuzot-memo`) | `--memo-ipc-v1` stdio · 코어·서비스 무-UI/GPU · 리치 서식·도표·이미지만 전용 · 기본 fallback 유지·`memo-projection` 기본 OFF |
| **Keyboard · Bindings** | `Input/Keyboard`(코어), `Keyboard/Protocol`, `Keyboard/Service`(`neuzot-keyboard`), `Input/Bindings` | `--keyboard-panel` stdio · 코어 무-UI/GPU · 배열 그림만 전용 · `Drawer` 3곳 호출 어댑터 격리 완료 |
| **Mouse · Input** | `Input/Mouse`, `Input/Text(/IME)` | 마우스·단축키·설정 진입 유지 |
| **Appearance · Compositor** | `Appearance/Settings`, `Appearance/Wallpaper`(일회성 CLI), `Compositor(/Settings)` | `Drawer` 시스템 탭 통합 설정 호스트 방향 · 일반 수치·색상 선언 이관 완료 |
| **Controls · Dashboard** | `Device/Controls`, `Storage/FileSystem`, `Shell/Drawer` `services/dashboard` | 제어 초기화에서 `quota`·대시보드·Git 분리 · 차트·연속 슬라이더만 전용 · 새 상주 서비스 없음 |
| **AI Chat** | `Shell/Drawer/ai-chat`(헤드리스 lib), `Shell/Drawer` `state/ai_state/display` | UI에서 `ai_backend` 직접 참조 제거 완료 · `--ai-chat-worker` 동일 exe 유지 · 리치 텍스트·첨부 미리보기만 전용 |
| **Terminal · 기타 앱** | `Application/Terminal(/Protocol)`, `Application/ImageViewer`, `Application/TextExtractor`, `Shell/Drawer` `zoom` | PTY 셀/선택·Zoom 전용 표면 · `Terminal` `calloop` 주입·`AsyncFd` 안전화 완료 |
| **세션 · 셸 · 보안** | `Session/Store`, `Session/Portal`, `Shell/Notify`, `Shell/Tray`, `Security/{KeyHub, Lock, Polkit}` | `Store` 무-UI/GPU(Desktop+Clipboard 단일 시작점) · `Portal`·`Notify`는 비UI `lib` + 기존 전용 표면 바이너리 조립 |
| **경계 통합 테스트** | `Integration/Boundaries` (`neuzot-boundaries`) | 공개 API 19건 · 프로토콜, 설정·용어집, 폼·IME, 업무·복구·전송 차단 |

Drawer에서 번역·설정, 메모·탐색기, 대시보드·제어, AI 표시부의 UI와 기능 어댑터를 분리했다. 실행 파일을 제공하는 패키지 간 직접 크레이트 의존은 0건이다. `forms`, `trusted-review`, `memo-projection`은 기본 비활성이다.

## 3. 보안과 전송 정책

- **KeyHub**는 `CONSUMERS` 발신 PID·실행 파일·FD 피어 검증을 유지한다. 일반 UI 호스트에 키나 비밀을 중계하지 않는다. 번역 서비스의 `Provide` 거절(`AccessDenied`)과 AI 작업자의 동일 실행 파일 의존은 별도 설계 대상이다.
- **Translation1**은 독립 창에서도 같은 정책을 적용한다. 일반 번역은 즉시 실행한다. `needs_review=true`이면 동일 스트림에서 `Draft → Plan + ticket → Approve → 재대조 → Accepted` 순서를 지킨다.
- 신뢰 검토 어댑터가 없으면 검토가 필요한 요청을 전송하지 않는다. 이름 상실·원문 또는 설정 변경·취소 시 검토를 폐기한다. 일반 뷰 이벤트에 승인·동의·키 제어권을 주지 않는다.
- `Compositor watch-desktop`은 Wayland 등록 주체의 FD를, `TextExtractor text-pty`는 Drawer 활성 표면과 세대·일련번호를 확인한다.

## 4. M1 변경 기록

| 상위 커밋 | 변경과 유지 조건 |
|---|---|
| `0db9440` | 구 테스트를 외부 아카이브로 격리했다. 일괄 복구하지 않는다. 현행 검증은 `Integration/Boundaries`를 지정해 실행한다. |
| `a55cf7f` | `Security/Lock`의 rustix `Pid` 접근자를 `as_raw_pid()`로 수정했다. 피어 신원, 런타임 경로 소유·권한·심볼릭 링크 검사, `O_NOFOLLOW`, `0o600`, `try_lock`을 유지했다. |
| `b5409d7` | RPM 소스 준비 시 상위 커밋에 고정된 경로 의존을 수집하고 Git 원본별로 Cargo `[patch]`를 묶었다. 독립 창의 팝업 설정 정의를 포함했다. |
| `f506601` | Store·Clipboard의 D-Bus 활성화 경로를 같은 무인자 실행으로 맞추고 Clipboard 템플릿을 공통 rootfs로 통일했다. systemd의 `serve`도 같은 진입점으로 연결된다. |
| `e10fa1f` | 외부 프로젝트 PingDial의 gitlink·`.gitmodules`·Cargo `exclude`와 세션 등록·설정 진입·RPM spec·마우스 IPC 의존을 정리했다. 외부 원본과 과거 설정 백업 항목은 보존했다. |
| `a6f63db` | KeyHub가 단독 빌드에서도 사용하는 `neuzot-shell-common/application` feature를 명시했다. 권한·허용 목록은 유지했다. |

**업그레이드 주의** — 구 `neuzot-pingdial` RPM 자체가 이전 마우스 IPC 제공 여부를 검사한다. 설치된 경우 새 마우스 패키지와 충돌할 수 있어 업그레이드 전에 별도 제거가 필요할 수 있다. 자동 삭제 규칙은 추가하지 않았다.

## 5. 검증 결과와 한계

### 5.1 통과

| 단계·기준점 | 확인한 범위 | 결과 |
|---|---|---|
| 1~2 · `a55cf7f` | `cargo check --workspace --locked --offline` 및 `-p neuzot-boundaries --test boundaries` 별도 체크 | 운영 49개와 테스트 전용 1개, 총 50개 컴파일 확인. Drawer·Translation·Smithay 경고가 남았다. |
| 2 · `a55cf7f` | 주요 헤드리스 대상의 독립 `--no-default-features` 체크 | 17/17 통과. 해당 빌드 산출 목록에 UI·GPU·Wayland 의존 유입 없음. |
| 3 · `a6f63db` | 상위 기준으로 고정한 재귀 gitlink 33개, 운영 Cargo RPM `--plan`·`--prepare-only` 및 추출 소스를 spec 조건으로 개별 `cargo check --locked --offline` | 19/19 통과. 예상 바이너리 23개와 입력 파일을 대조했고 운영 RPM에서 `neuzot-boundaries` 제외를 확인했다. |
| 2·4 | `cargo test --locked --offline -p neuzot-boundaries --test boundaries` | 2단계 19/19. 4단계에서 기본 병렬 10회와 단일 스레드 10회 모두 매회 19/19. |

4단계는 `a6f63db`에서 소스를 읽기 전용으로 두고 홈·프로세스·네트워크를 격리했다. 임시 D-Bus, 가상 Wayland, 합성 데이터와 모의 제공자를 사용했다.

- **서비스 수명** — 격리 버스를 두 번 띄워 6개 서비스 이름에 매번 3건씩 동시 요청했고 36건 모두 성공했다. Store와 Clipboard는 한 PID였다. 후발 15건이 교체·대기 없이 종료했다. 강제 종료한 5개 서비스가 새 PID로 복구됐고 버스 종료 후 잔존 프로세스는 없었다.
- **3B 입력·표시** — 기본 빌드에서 신규 폼이 숨겨졌다. 선택 빌드의 두 호스트에서 한글 조합 중 Enter로 제출되지 않았고 `Ctrl+L` 뒤 이전 일련번호의 입력이 폐기됐다. 폭 320px 독립 창에서 탭 7개(합성 3개 포함)의 이동·자동 노출·전체 접근성 이름을 확인했다.
- **3B 전송·저장** — 일반 요청은 즉시 실행됐다. 두 호스트에서 검토 미연결·거절·검토 중 서비스 교체 시 모의 번역기 호출은 각각 0회, 한 번 승인 시 각 1회였다. 팝업 저장·충돌·응답 유실, UTF-8 출력 4 KiB 경계와 2 MiB 한도, 채널 제한과 복구를 확인했다.
- **P2~W2** — 메모 초안 복구·충돌 보존, 앱·파일 검색과 모의 실행·취소·만료 거절, 설정 CLI의 63개 항목 목록·조회 일치, 마우스 값 변경·거절·복원, 모의 AI 작업자 재접속·취소, 터미널 PTY 크기 변경·재접속·구 세대 거절을 확인했다.

### 5.2 실패와 원인 미확정 항목

- **재현된 결함 1건** — 기본 Drawer의 기존 번역 탭에서 한글 조합 문자열이 확정되기 전에 Enter가 앱까지 전달되면 번역 설정 확인 화면이 열린다. `Shell/Drawer/src/wayland.rs`(기준점 1325행)의 `TabId::Ai | TabId::Translate` 분기는 `commit_ime_preedit()` 직후 일반 Enter에 `SubmitActiveInput`을 보낸다. 번역 탭에서만 재현했고 승인·외부 전송은 없었다. 수정은 이월했다.
- **원인 미확정** — 과거 설정 저장의 `WouldBlock`은 반복 20회에서 재현되지 않았다. 잠금 경합과 관찰값 불일치가 같은 오류를 반환할 수 있어 원인이나 해결 여부를 단정하지 않는다.

### 5.3 환경 차단

실 컴포지터 단축키와 장치 적용, 실제 한글 입력기의 키 처리, 스크린리더의 최종 읽기 동작은 가상 환경에서 확인할 수 없었다. 접근성 검증은 모의 등록기를 통한 AT-SPI 객체 조회까지다.

### 5.4 미검증

- `rpmbuild`, 설치·제거·업그레이드, 로그인 및 실제 systemd 사용자 서비스, 실 KeyHub·외부 통신, 성능·메모리 측정은 수행하지 않았다.
- 상위 소스 트리에 의존하는 하위 저장소만 따로 복제했을 때의 빌드, 서비스에 강제로 `NameLost`를 전달하는 경로는 확인하지 않았다.
- 전용 TranslatePopup 전체 동작, Drawer 320px에서 7탭 동시 구성, 2 MiB 본문 직접 편집, 모든 스트림 중단 시점과 AI 화면 전체 동작은 남아 있다.

## 6. 마감 판정과 후속 순서

**M1은 구조 개편과 격리 검증 범위에서 마감한다. 설치·배포 준비 완료 판정은 보류한다.** 다음 순서로 진행하며 새 화면 활성화와 보안 정책 변경은 각각 별도 심의한다.

1. **실환경·패키징과 기존 입력 결함** — 기존 번역 탭에서 조합 확정과 제출을 구분하고 실제 IME로 재확인한다. 설정 오류 재발 시 실패 지점을 구분한다. 단독 체크아웃, RPM 빌드·업그레이드, systemd 활성화·중복 실행·복구, 실제 장치와 접근성을 확인한다.
2. **보안·백엔드** — KeyHub 호출자별 최소 권한을 설계한다. 헤드리스 라이브러리 `Shared/LLM`은 제공자 등록·스트리밍·취소·오류 처리를 맡고 자격은 `CredentialProvider`로 주입한다. AI와 번역은 설정·프롬프트·모델 선택·실행 정책을 소유한다. `text-pty`의 `sensitive` 전달, Explorer 카탈로그 중복 스캔, 번역 서비스 유휴 종료도 남아 있다.
3. **화면과 렌더러** — 미검증 UI 경로와 신뢰 검토 동작을 확인한 뒤 `5-B` 신규 화면 활성화를 심의한다. 프레임워크 선정·렌더러 통일·디자인 개편은 백엔드·도메인·계약의 변경 없이 진행한다.

최종 완료 기준은 저장 손실·미승인 전송·권한 확대·이중 실행 없이 장애를 격리하고 복구하는 것이다. 헤드리스 빌드와 패키지 의존 경계를 유지하며 핵심 통합 테스트, 격리 검증과 실제 패키징·업그레이드 검증을 통과해야 한다.
