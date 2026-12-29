# Neuzot 클린 아키텍처 기준서

> Neuzot은 각 기능을 독립적인 경량 헤드리스 백엔드로 분리하고, IPC와 선언적 UI 계약을 통해 Drawer를 중심으로 한 공통 UI 호스트에서 통합 렌더링하는 아키텍처를 지향한다.

---

## 1. 핵심 설계 원칙

### 1.1 계층과 단방향 의존
1. **공통 기반 (`Shared/*`, `Storage/FileSystem`)**: 범용 IPC 프레이밍, D-Bus 단일 소유권, 설정 저장·잠금, 순수 폼 모델, 공통 입력·렌더링·접근성. 기능 구현이나 앱 고유 상수를 역참조하지 않는다.
2. **기능 소유 계약·설정 (`*/Protocol`, `*/Settings`)**: 여러 소비자가 사용해도 규격·호환성 책임은 해당 기능이 소유하며, `bin`·UI·GPU 의존이 없는 경량 크레이트로 둔다.
3. **헤드리스 백엔드·도메인 (`*/Service`, `bin` 없는 코어, `Shared/Translation`)**: 업무 규칙, 상태 전이, 단일 쓰기, 충돌·복원 판단을 소유한다. 공통 UI·IPC 프로토콜이 바뀌어도 업무 로직은 영향받지 않는다.
4. **UI 호스트·조립부 (`Drawer`, `neuzot-view`, 팝업)**: 렌더링·입력·한글 IME·포커스·접근성을 담당한다. 호스트 코어는 기능 크레이트를 import하지 않고, 조립 지점과 얇은 어댑터에서만 기능 계약을 연결한다.

### 1.2 프로세스 · 설정 · UI · 프로토콜 원칙
- **프로세스 분리**: 범용 기능(IME·동기화·스트리밍·연결 복구)은 공통 라이브러리·UI 호스트·기존 필수 백엔드에 두고 불필요한 독립 서비스를 신설하지 않는다. 프로세스 분리는 응집도·상태·수명·장애/신뢰 경계로 판단한다.
- **설정 아키텍처**: **설정 관리 방식은 통일하고, 설정의 소유권은 분산한다.** `Shared/Config`는 경로·스키마 해석·잠금·원자적 저장·미지 필드 보존·복구를 담당하고, 각 기능 모듈이 설정 정의·검증·적용을 소유한다. 기존 `Drawer` 시스템 탭을 통합 사용자 설정 UI 호스트로 활용한다.
- **독립 창 번역 정책**: 독립 창에서도 기존 번역 기능을 그대로 실행한다. 기존 `needs_review` 정책을 유지해 일반 번역은 즉시 실행하고, 독립 창이라는 이유로 추가 승인을 덧붙이지 않는다.
- **전용 UI 예외**: 기능 전체가 아닌 **전용 구현이 꼭 필요한 화면 영역에만 한정**해 허용하고 공통 기능을 최대 재사용한다. 향후 공통 UI 규격이 충족되면 재통합할 수 있도록 경계를 유지한다.
- **프로토콜 진화**: 목록·검색은 `View1`(`1.0` 공개 / `1.1` 봉인 `memfd` 비공개), 문서·폼은 로컬 `Shared/FormModel` + 기존 전용 IPC를 우선 사용한다. `DocumentView1` 같은 신규 범용 IPC는 서로 다른 복수 제공자에서 기존 계약의 한계가 입증될 때만 도입한다.
- **정적 불변식**: 실행 앱(`bin`) 보유 패키지 간 직접 크레이트 의존 0건, `neuzot-proto` 기본(무기능) 필수 의존은 `serde` 단독, D-Bus 서비스는 `DoNotQueue` 단일 소유·`NameLost` 즉시 종료 및 실행 직전 소유자 재확인.

---

## 2. 현재 구조 지도 (`integration/modules` 기준)

### 2.1 공통 기반
| 경로 | 역할 | 경계 / 비고 |
|---|---|---|
| `Shared/Protocol` | `View1`(`1.0`/`private 1.1`), `discovery`, `Transport1`, `framing`, 공용 IPC 타입 | 기본 필수 `serde`만; `Explorer`·`PingDial` 제거 완료 |
| `Shared/Bus` | 세션 D-Bus 단일 소유(`DoNotQueue`), `NameLost`, 고유 소유자 고정·소켓 무효화 | 새 상주 조정기 없이 서비스·클라이언트 공용 |
| `Shared/Config`, `Shared/Config/Editor` | 경로, `UiLanguage`, 스키마 해석, 잠금, 원자적 저장·복구 / 선택 `eframe` 편집기 | `Shared/Config`에서 `eframe` 제거 완료 |
| `Shared/FormModel` | `std`-only 8종 순수 문서·폼 모델(`section`~`progress`), 검증, 불변 참조·변경분 | 외부 의존 0(도메인·`serde`·IPC·GPU·호스트 비의존) |
| `Shared/Formats` | 문서 형식·구문 분석·진단 기반 | `Explorer`·`Drawer`·`Memo` 공용 |
| `Shared/UI` | 레이아웃·토큰·테마·접근성·공통 입력 상태·`GlassRenderer`·`egui` 어댑터 | 렌더러·어댑터는 feature 분리 |
| `Shared/ViewHost/Core`, `Shared/ViewHost`, `Shared/ViewProvider` | `View1` 소비/제공 런타임 및 독립 창(`neuzot-view`) | `ViewHost/Core`는 기능·`eframe` 비의존 |
| `Shared/ShellCommon` | `framed_stream`, `clipboard`, `desktop` 구독, `AppConfig` 병합, 기존 `ai_backend` 어댑터 | `ui`/`clipboard` 절단 완료; `application` 내 AI·설정 결합은 후속 트랙 |
| `Storage/FileSystem` | 파일시스템 유틸 및 읽기 전용 Git 조회·검색·취소 세션 | 무-UI/GPU/`calloop` |

### 2.2 기능 모듈 · 백엔드 · 호스트
| 기능 | 소유 경로 (계약 · 설정 · 코어 · 서비스) | 호스트 / 전용 영역 · 비고 |
|---|---|---|
| **Explorer** | `Application/Explorer`(코어), `Explorer/Protocol`, `Explorer/Settings`, `Explorer/Service`(`neuzot-explorer`) | `View1` 목록 + `Files2`; 서비스 무-UI/GPU; 로컬 카탈로그 포트 유지(이중 스캔 IPC 이월) |
| **Translation** | `Shared/Translation`(순수 도메인), `Application/Translation/Protocol`, `Translation/Forms`, `Application/Translation`(서비스), `Application/TranslatePopup(/Settings)` | `View1.1` 비공개 기록 + `Translation1`(12슬롯·64KiB 설정·`Draft→Plan+ticket→Approve`); 서비스 무-UI/GPU; `forms`/`trusted-review` 기본 OFF |
| **Memo** | `Application/Memo`(코어), `Memo/Protocol`, `Memo/Service`(`neuzot-memo`) | `--memo-ipc-v1` stdio; 코어·서비스 무-UI/GPU; 리치 서식·도표·이미지만 전용; 기본 fallback 유지·`memo-projection` 기본 OFF |
| **Keyboard · Bindings** | `Input/Keyboard`(코어), `Keyboard/Protocol`, `Keyboard/Service`(`neuzot-keyboard`), `Input/Bindings` | `--keyboard-panel` stdio; 코어 무-UI/GPU; 배열 그림만 전용; `Drawer` 3곳 호출 어댑터 격리 완료 |
| **Mouse · Input** | `Input/Mouse`, `Input/Text(/IME)` | `PingDial` 연동·의존 절단 완료; 기본 마우스·단축키·설정 진입 유지 |
| **Appearance · Compositor** | `Appearance/Settings`, `Appearance/Wallpaper`(일회성 CLI), `Compositor(/Settings)` | `Drawer` 시스템 탭 통합 설정 호스트 방향; 일반 수치·색상 선언 이관 완료 |
| **Controls · Dashboard** | `Device/Controls`, `Storage/FileSystem`, `Shell/Drawer` `services/dashboard` | 제어 초기화에서 `quota`·대시보드·Git 분리; 차트·연속 슬라이더만 전용; 새 상주 서비스 없음 |
| **AI Chat** | `Shell/Drawer/ai-chat`(헤드리스 lib), `Shell/Drawer` `state/ai_state/display` | UI에서 `ai_backend` 직접 참조 제거 완료; `--ai-chat-worker` 동일 exe 유지; 리치 텍스트·첨부 미리보기만 전용 |
| **Terminal · 기타 앱** | `Application/Terminal(/Protocol)`, `Application/ImageViewer`, `Application/TextExtractor`, `Shell/Drawer` `zoom` | PTY 셀/선택·Zoom 전용 표면; `Terminal` `calloop` 주입·`AsyncFd` 안전화 완료 |
| **세션 · 셸 · 보안** | `Session/Store`, `Session/Portal`, `Shell/Notify`, `Shell/Tray`, `Security/{KeyHub, Lock, Polkit}` | `Store` 무-UI/GPU(Desktop+Clipboard 단일 시작점); `Portal`·`Notify`는 비UI `lib` + 기존 전용 표면 바이너리 조립 |
| **경계 통합 테스트** | `Integration/Boundaries` (`neuzot-boundaries`) | 공개 API 전용 4개 경계(프로토콜·설정/용어집·폼/IME·업무/복구/fail-closed) 19건 통과; 기존 `#[cfg(test)]`와 분리 |
| **제외 (`PingDial`)** | `Application/PingDial` *(외부 프로젝트 성격)* | 핵심 코드·`Input/Mouse`·루트 워크스페이스에서 절단·제외 완료(서브모듈·RPM/유닛 물리 정리는 이월) |

> `Drawer` 내부 `UI ↔ 기능 어댑터` 4축(번역·설정, 메모·탐색기, 대시보드·제어, AI 표시부) 분리 및 `bin` 보유 패키지 간 직접 의존 0건을 달성했다. 신규 화면(`forms`, `trusted-review`, `memo-projection`)은 기본 OFF를 유지한다.

---

## 3. 보안 · 신원 경계 (별도 결재 없이 변경 금지)
- **`KeyHub`**: `CONSUMERS` 발신 PID·실행 파일·FD 피어 검증을 유지한다. `neuzot-translation-service → KeyHub Provide` 거절(`AccessDenied`)과 `--ai-chat-worker` 동일 exe 의존은 별도 보안 설계 트랙에서 다룬다. 일반 UI 호스트에 키·비밀을 중계하지 않는다.
- **`Translation1` 승인**: 동일 스트림 `Draft → Plan+ticket → Approve → 재대조 → Accepted`를 유지한다. 이름 상실·원문/설정 변경·취소 시 즉시 폐기하며, 일반 뷰 이벤트로 승인·동의·키를 제어할 수 없다.
- **신원 결합 표면**: `Compositor watch-desktop`(Wayland 등록 주체 FD), `TextExtractor text-pty`(Drawer 활성 표면·epoch·serial 검증; `sensitive` 전달 누락은 후속 보완).

---

## 4. 남은 트랙과 완료 기준

### 4.1 후속 트랙
1. **일괄 검증 · 패키징 정합**:
   - 격리 실행 검증(`3B` 5건, `P2`~`W2` 동작·충돌/복구·설정 잠금 동시성 `WouldBlock` 확인·마우스 기본 동작·IME·AT-SPI·PTY·`systemd`/RPM)
   - 신설·이동 크레이트의 단독 체크아웃·`[patch]`·빌드 스크립트·RPM spec 정합(`neuzot-boundaries` 프로덕션 RPM 제외 및 `PingDial` 서브모듈·RPM/유닛 물리 정리 포함)
   - 기존 `#[cfg(test)]` 선별 처리(필요 시)
2. **백엔드 · 보안 별도 트랙**:
   - **`KeyHub` 권한 설계**: 실제 실행 주체별 최소 권한·발신자 검증 정합
   - **`Shared/LLM` 분리**: `AI Chat`·`Translation`은 각자 설정·프롬프트·에이전트 선택·실행 정책(비-LLM 번역 라우팅 포함)을 소유하고, 순수 헤드리스 `Shared/LLM`(`Provider Trait`·`Registry`·`Streaming`·`Cancellation`·`Error Handling`, `KeyHub`는 `CredentialProvider` 포트 주입, 에이전트 도구는 선택 확장 트레이트)으로 분리
   - 기타: `text-pty sensitive`, `Explorer` 이중 카탈로그 스캔 IPC, 번역 서비스 유휴 종료
3. **UI 후속 트랙**:
   - `5-B` 신규 `FormModel` 화면 기본 활성화 심의
   - UI 프레임워크 선정·렌더러 통일·디자인 개편(백엔드·계약 무수정 유지)

### 4.2 최종 완료 기준
- 확인된 저장 손실 0건, 미승인 전송·권한 확대·이중 실행 0건, 장애·단절 시 타 기능 격리 및 안전 복구.
- UI·렌더러 변경 시 백엔드·도메인·계약 크레이트 수정 0건, 헤드리스 백엔드 단독 빌드 무-UI/GPU 유지.
- `bin` 간 직접 의존 0건 및 핵심 통합 테스트·일괄 격리 검증·패키징 빌드 통과.

---

*참고: 초기 전환 기획서 전문(111 KB, 개편 전 기준선)은 Git 이력(`ad34883` 시점)에 보존되어 있으며, 이 문서는 마일스톤 마감 시점마다 현행 구조 기준으로만 갱신한다.*
