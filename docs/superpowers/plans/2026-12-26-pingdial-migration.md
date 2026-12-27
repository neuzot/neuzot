# PingDial 분리와 Mouse 1차 이관 계획

> 2026-12-27 · [실사용 데스크톱 이관 결과와 현재 복구 방법](#실사용-데스크톱-이관-결과와-현재-복구-방법) · RPM 유닛 11개와 개인 유닛 4개 활성
>
> 구현 작업을 에이전트에 맡길 때는 선택한 방식에 따라 `superpowers:executing-plans` 또는 `superpowers:subagent-driven-development`로 아래 작업 단위를 진행한다. 체크박스는 실제 결과를 확인한 뒤 표시한다.

**목표**　호출 조건·메뉴·실행 환경의 수정 위치를 분리하고, PingDial이 꺼져 있어도 마우스와 콘솔 복구가 동작하는 첫 RPM 이관 사례를 만든다.

**구조**　Mouse가 장치와 일반 클릭을, Bindings가 호출 조건과 버튼 매핑을, PingDial이 대상·방향·선택을 맡는다. 번역 팝업은 TranslatePopup으로 소스를 분리하고 기존 실행 이름과 설치·인증 경로를 유지한다. 첫 RPM 두 개는 Mouse와 PingDial이다.

**기술**　Rust 2024, Cargo workspace, evdev/uinput, Wayland, 기존 Neuzot IPC, systemd 사용자 유닛, Fedora RPM/DNF, QEMU/KVM.

**설계 근거**　Neuzot 재설계 논의와 원본 이관표 검토에서 정한 동작·소유권·1차 범위를 아래에 구분했다. 구체적인 Rust 타입, 크레이트 이름, 통신 형식과 시험 명령은 구현 제안이다.

## 2026-12-26~27 검증 결과

**1차 전환 당시**　사용자의 기본 Mouse와 PingDial은 릴리스 3 RPM이었다. 그래픽 재로그인 후 두 사용자 유닛과 입력 장치, 실제 실행 파일, Drawer 다이얼을 확인했다. 호환 실행 파일 8개는 홈에서 함께 교체했다. 기존 13개 항목을 보존한다. 다중 모니터와 부팅 시 자동 로그인은 이번 전환에서 시험하지 않았다.

| 대상 | 실행과 결과 |
|---|---|
| 개발본 | `9e9830d`로 Mouse와 PingDial을 분리했다. `4fafc2c`에 독립 설정 화면, CLI와 명시적 이관 예제를 추가했다. `233641e`와 `24ee66c`로 각각 릴리스 1·2의 두 RPM을 만들었다. Compositor와 KeyHub 수정본은 별도 빌드했다. |
| 컴파일과 테스트 | `86cdb94`에서 전체 `cargo build --offline --locked`가 통과했다. 기존 Smithay 경고 8건이 남았다. 입력·설정·프로토콜·공용 코드·팝업·추출기 189건과 별도 OCR 1건, Compositor 100건, Drawer 관련 43건, KeyHub 통합 3건이 통과했다. 하위 프로세스의 중복 출력은 제외했다. |
| Compositor | 두 창이 겹친 상태에서 위 창을 닫고 포인터를 움직이지 않으면 Mouse 사용 여부와 무관하게 첫 클릭이 누락됐다. `86cdb94`에서 일반 누름 직전에 필요한 경우만 포인터 초점을 맞춘다. 단위 시험과 VM에서 수정 전 실패를 재현했다. 수정 후 VM에서 좌·우 누름과 해제를 각각 한 번씩 확인했다. `9c39c1d`는 IPC 테스트가 연결 종료를 최대 1초 기다리도록 했다. 응답 데이터나 시간 초과는 계속 실패로 처리한다. |
| Drawer·팝업 | 측면 버튼·복사·붙여넣기·브라우저 동작·취소 뒤 클릭·Drawer 메모 열기와 닫기가 동작했다. Drawer PID가 유지됐다. 임시 홈에서 새 저장 API로 크기 28과 언어 en이 함께 남고 같은 키 충돌은 거부됐다. 구형 Drawer의 전체 파일 저장을 재현하니 ko가 en으로 되돌아갔다. 동시 편집에는 호환 Drawer가 필요하다. |
| KeyHub | 기존 실행본에서 빈 시험 금고 생성 시 런타임 종료 오류를 재현했다. `eb166cc`는 자원을 정리할 때까지 Tokio 실행 문맥을 유지한다. 실행 경로·일반 파일·장치와 inode 판정은 그대로다. 시험 금고 잠금 해제와 재잠금이 성공했다. 직접 D-Bus 호출과 내용이 같은 다른 inode의 복사본은 거부됐다. |
| 브라우저·번역 | 기존 Compositor와 릴리스 2에서 실제 Chromium 158의 로컬 탭 왕복, 확장과 네이티브 호스트를 통한 선택·커서 단어 추출, 키보드 및 다이얼 팝업 표시를 확인했다. 다른 창 ID는 거부됐다. 모의 제공자에서 잘못된 창 읽기는 0회, 정상 요청은 각 1회였다. 수정 Compositor로 입력·Drawer·인증과 모의 제공자 경로를 재검증했다. 온라인 번역은 호출하지 않았다. |
| 장애·복구 | 두 미리보기는 장치 점유 없이 종료했다. PingDial 미설치·비활성·강제 종료 전후에 다음 일반 클릭을 확인했다. 표시 중 종료는 해당 입력만 취소됐고 확정 후 종료는 재실행되지 않았다. 반복 장애 시 재시작 제한이 동작했다. 게스트의 준비된 콘솔에서 키보드만으로 홈 설치본 복원과 두 RPM의 릴리스 2 → 1 복귀를 각각 확인했다. |
| RPM | `5347ba8`에서 런타임 Wayland 의존성, 공용 디렉터리 소유권과 Rust 도구 선택을 보완했다. 격리된 Fedora 45의 DNF에서 서명 및 의존성 검사를 켜고 릴리스 3 직접 설치, 2 → 3 → 2, 단독 설치와 제거를 확인했다. 키 미등록 및 손상된 패키지는 설치되지 않았다. 설정 파일과 사용자 활성화 상태가 유지됐다. |
| 동시 전환 | 최소 VM에서 기존 프로세스가 모두 종료된 상태에서 호환 실행 파일 8개와 릴리스 3 RPM 2개를 적용했다. 활성 프로세스의 경로·inode·해시, 일반 입력·측면 버튼·다이얼·Drawer 메모 열기와 닫기, 설정 화면 두 개를 확인했다. 이전 실행 파일 10개와 유닛·링크를 원위치에 되돌린 후 원래 inode와 입력·Drawer·추출·팝업 동작을 재확인했다. |
| 설정과 번역 | 새 Drawer에 시험 설정 27px·EN과 팝업의 전송 전 확인 화면을 함께 표시했다. 기존 설정 두 파일의 해시는 유지됐다. 모의 브라우저에서 키보드·다이얼로 선택·커서 추출을 확인했다. 새 조합으로 실제 Chromium 및 외부 번역 호출은 시험하지 않았다. |
| 금고 복구 | 새 KeyHub가 만든 빈 시험 금고를 잠그고 세션을 종료했다. 구버전 KeyHub로 다시 잠금 해제와 재잠금에 성공했다. 서비스가 없을 때의 `api status` 거부는 구·신 버전 모두에서 확인했다. 실사용 금고와 개인 인증 정보는 사용하지 않았다. |
| 복구 중단 시험 | 빈 홈에 실사용 복구본을 복원한 뒤 호환 실행 파일을 1개·4개·8개 교체한 각각의 시점에서 활성화 링크를 포함한 기존 13개 항목의 복원과 모의 설정 보존을 확인했다. |
| 응답 시간 | 같은 창에서 준비된 상태로 기존·신규 각 10회 모두 한 번씩 실행됐고 20ms 이상 첫 프레임 경고는 각 0회였다. 초기 실행 등에서는 지연 경고가 있었다. 일반 클릭과 대상 조회의 분포, 실제 장치 성능은 미확인이다. 회신 250ms와 확정 대기 1초는 잠정값이다. |
| 탐색성 | 환경지도를 주지 않은 에이전트가 9절의 일곱 요청에 해당하는 소유자를 찾았다. 현재 브라우저 배치는 공통이다. 버전 복구에서 드러난 모호함은 RPM 릴리스 번호와 설치 안내에 반영했다. 이전 구조와 동등한 계측 자료가 없어 토큰 절감량은 산정하지 않았다. |

**7.4 이전 실사용 대조**　복구본 13개 항목이 실제 홈과 일치했다. 기존 Mouse·Drawer·추출기 PID는 각각 392472·481073·392473이었다. 두 RPM은 미설치이며 로컬 공개키는 시스템에 등록하지 않았다. `nz`와 호환 명령은 격리 상태다.

### 7.4 실제 PC 시험 결과

| 항목 | 관찰 |
|---|---|
| 분리 | Fedora 45에서 비관리자 `neuzot-test` 계정을 만들고 비밀번호 로그인을 잠갔다. 전용 홈에 호환 실행 파일 8개를 대조했다. RPM 2개의 서명과 파일 9개를 확인한 후 `ExtensionDirectories`로 시험 프로세스의 `/usr`에만 노출했다. 개인 설정 없이 기본값을 읽었다. |
| 세션 | 관리자 권한과 tty1 복귀 경로를 점검했다. `PAMName=login`을 사용한 tty8의 logind 세션 27에서 DRM 컴포지터를 실행했다. 실사용 Mouse를 먼저 정지했고 48초 자동 복귀 타이머를 준비했다. 정상 종료 후 tty1의 기존 세션 4로 복귀했다. |
| 표시·입력 | `/dev/dri/card1`의 DP-3에서 5120×2160, 120Hz 출력과 Wayland SHM 시험 창을 확인했다. 새 Mouse의 가상 장치를 컴포지터가 31ms 만에 열었다. 이 수치는 장치 준비 시간이다. MCHOSE G7 Max와 GMK70 Mouse를 점유했다. 움직임과 좌·우·뒤로·앞으로 버튼의 누름과 해제가 각각 전달됐다. |
| 권한 | 성공한 시험은 같은 로그인 세션에서 컴포지터·PingDial·Mouse를 실행했다. `input`·`uinput` 보조 그룹은 해당 시험 프로세스에 한정했다. SELinux Enforcing에서 파일 레이블을 확인했고 성공 구간의 관련 거부 기록은 검색되지 않았다. |
| 실패와 한계 | 초기에는 격리 경로 밖에서 Mouse를 찾았고, 장치를 제한한 별도 시스템 서비스에서는 가상 출력 준비가 시간 초과돼 물리 장치를 점유하지 않았다. 독립 서비스 실패의 단일 원인은 미확정이다. GTK 시험 창도 아이콘 로더 오류로 종료돼 Wayland SHM 창으로 바꿨다. DRM master 및 이전 모드 속성 정리 경고가 있었으나 화면과 입력은 동작했다. |
| 복귀 | 홈 Mouse는 기존 유닛·실행 파일로 다시 시작해 PID 1926342에서 두 물리 장치와 uinput을 확보했다. 기존 Compositor·Drawer·추출기 프로세스와 홈 13개 항목을 대조했다. 시스템 설치·공개키 등록·greetd 변경은 없었다. 시험 계정은 로그인 잠금, 전용 기본 그룹만 유지하고 비활성 상태로 남겼다. 임시 실행 환경과 복귀 타이머는 정리했다. |

**남은 검증**　연결된 물리 출력이 하나여서 다중 모니터는 보류한다. tty8은 관리자가 개설한 별도 세션이다. greetd의 비밀번호 로그인·자동 재로그인, 실제 사용자 유닛을 통한 분리 실행과 전체 세션 target, 실물 다이얼 제스처 및 개인 설정은 이번 시험에서 확인하지 않았다. 사용자 유닛의 장치 접근과 가상 출력 연결은 7.5에서 확인했다.

실제 PC 로그는 `.superpowers/sdd/2026-12-26-pingdial-migration/host-stage4/`의 `prepare.log`, `defaults.log`, `physical-1.log`–`physical-4.log`, `return-check.log`, `final.log`에 있다.

검증 로그는 로컬 `.superpowers/sdd/2026-12-26-pingdial-migration/`의 `finaltests.log`, `ocr.log`, `finalintegration.log`, `mixedWriters3.log`, `signRelease.log`, `dnfPaired.log`, `sessionArchive.log`, `groupRecovery.log`, `vm/`, `vm-switch/`, `vm-vault/vault-rollback.log`에 남겼다. `vm-switch/coexist-confirm.png`에 Drawer와 팝업 동시 표시가 보인다.

### 7.5 실사용 계정에서 확인한 사항

**2026-12-27**　실사용 세션 4에서 기존 Mouse를 유지한 채 가상 장치의 연결 확인 과정을 비교했다. 출력만 만든 시험 장치는 물리 입력을 열거나 이벤트를 보내지 않는다. 아래 수치는 장치 생성부터 컴포지터가 해당 장치를 열었다고 확인하기까지 걸린 시간이다.

| 실행 조건 | 결과 |
|---|---|
| 기존 로그인과 동일한 사용자 환경의 임시 사용자 유닛 | 52ms, 링크 조회 거부 0건 |
| 별도 시스템 서비스에 한정한 장치 접근 허용 목록과 별도 마운트 | 41ms, 링크 조회 거부 0건. 출력용 event 번호를 허용 목록에 추가할 필요가 없었다. |
| 기존 컴포지터와 다른 사용자 네임스페이스 | 약 3초 후 시간 초과. 마지막 확인 때 파일 링크 180개를 읽지 못했다. 같은 시각 원래 환경에서 동일한 컴포지터가 해당 장치를 연 것을 확인했다. |

[Mouse의 연결 확인](../../../Input/Mouse/src/input.rs#L264)은 Wayland 연결 상대가 연 장치 경로와 새 출력 경로를 비교한다. 개별 링크 조회 실패는 비교에서 빠진다. 시간 초과만으로 컴포지터가 장치를 열지 않았다고 단정할 수 없다. 7.4 초기 실패 당시의 링크 조회 결과가 없어 원인은 미확정이다. 연결 확인이나 물리 입력 점유 조건은 완화하지 않는다.

서명한 두 RPM의 설정 조회 명령으로 실사용값과 새 설정을 대조했다. 열기 47px·유지 150ms·중앙 35px·측면 200ms 및 브라우저 8방향이 일치해 개인 설정을 쓰지 않았다. 기존 Drawer의 상태 조회와 KeyHub의 금고 상태 조회가 성공했고 기존 팝업 소켓을 확인했다.

새 호환 실행 파일은 별도 임시 홈과 D-Bus에서 시험했다. 새 KeyHub가 빈 시험 금고를 생성하고 잠금·해제·재잠금에 성공했다. 새 팝업 클라이언트는 선택과 커서 명령을 모의 수신기에 창 ID와 함께 전달했다. 잘못된 응답과 창 ID 0은 거부했다. 기존 Drawer와 새 팝업을 섞지 않았다. 실사용 금고 잠금 해제, 실제 화면 텍스트 추출과 온라인 번역은 시험하지 않았다.

**실물 시험 및 복귀**　2026-12-27 00:12:32–00:12:58 KST에 tty1의 기존 세션 4에서 시험했다. 로그아웃과 VT 전환은 없었다.

| 항목 | 관찰 |
|---|---|
| 임시 전환 | 서명한 RPM 두 개에서 실행 파일 3개와 설정 정의 2개를 비어 있던 시스템 경로에 한시적으로 배치했다. 기존 Mouse(PID 1926342)의 종료와 점유 해제를 확인한 뒤 임시 사용자 유닛으로 `/usr/bin/neuzot-pingdial`(PID 1959603)과 `/usr/bin/neuzot-mouse`(PID 1959613)를 실행했다. |
| 장치와 통신 | 컴포지터가 가상 출력 하나를 연 것을 약 42ms 만에 확인했다. Mouse가 MCHOSE G7 Max와 GMK70 Mouse를 점유했다. 시험 창이 열리기 전과 닫힌 뒤 두 프로세스가 같은 Unix 소켓으로 연결돼 있었다. |
| 실물 입력 | 5120×2160 Wayland 시험 창에서 이동과 좌·우·측면 뒤로 버튼의 누름 및 해제가 전달됐다. 측면 앞으로 버튼을 누른 채 좌클릭하는 시험에서 Enter 누름과 해제를 확인했다. 5개 항목이 모두 통과했다. |
| 복귀 | 임시 Mouse와 PingDial을 차례로 정지했다. 기존 홈 유닛이 Mouse(PID 1960452)를 실행했고 두 물리 장치와 가상 출력이 복구됐다. Compositor·Drawer·추출기·팝업·KeyHub는 동일한 프로세스를 유지했다. 홈 복구본 13개 항목과 단축키·Mouse·팝업·greetd 설정을 대조했다. |
| 정리 | 파일 5개는 생성한 장치 번호·inode와 내용을 대조해 제거했다. 임시 유닛·타이머·소켓·잠금 파일·시험 실행 환경은 남지 않았다. 시스템 RPM 설치와 키 등록, 자동 시작 설정 변경은 없었다. |

**7.5 종료 시점**　기존 Mouse로 복귀했다. 실제 Drawer 방향 명령과 호환 실행 파일 8개 동시 교체는 다음 단계에서 확인했다.

### 7.6 정식 전환 기록

**2026-12-27 KST**　공개키 지문과 복구본 13개 항목을 확인했다. 이 PC의 RPM 키 저장소에 전용 공개키를 등록하고, 원격 저장소를 끈 DNF에서 두 릴리스 3 패키지를 한 번에 설치했다. 앞서 설치된 패키지는 제거하지 않았다. tty2의 사용자 로그인과 사용자 서비스 관리가 가능한 상태에서 00:23:55에 그래픽 세션 종료를 시작했다.

| 대상 | 실제 결과 |
|---|---|
| 세션 | 기존 컴포지터와 교체 대상 프로세스가 종료된 뒤 홈의 호환 실행 파일 8개를 함께 교체했다. 00:23:57에 로그인 준비를 마쳤고 사용자가 tty1에서 greetd로 직접 로그인했다. 새 세션은 33이다. greetd 설정과 기존 세션 실행기는 그대로다. |
| 자동 시작 | 사용자의 세션 target이 두 유닛을 불러온다. 원본은 각각 `/usr/lib/systemd/user/neuzot-mouse.service`와 `/usr/lib/systemd/user/neuzot-pingdial.service`다. 실행 경로와 설정 메뉴, PATH가 모두 `/usr/bin`을 가리킨다. RPM 검증과 SELinux 레이블 대조를 통과했다. |
| 입력 | 새 컴포지터가 가상 출력 하나를 약 34ms 만에 열었다. 이 값은 장치 준비 시간이다. Mouse가 MCHOSE G7 Max와 GMK70 Mouse를 잡고 PingDial과 연결됐다. 재시작은 둘 다 0회였다. 사용자가 Drawer 우클릭 다이얼 열기, 제자리 취소, 오른쪽으로 다음 탭 이동, 클릭을 확인했다. |
| 설정·인증 | Mouse, 번역 팝업, 단축키, greetd 설정의 해시가 유지됐다. 실행 중인 컴포지터·Drawer·추출기와 서명본을 대조했다. 컴포지터와 Drawer IPC, KeyHub 상태 조회가 성공했다. 실제 비밀 정보로 잠금 해제하거나 개인 화면을 외부 번역에 보내지 않았다. |
| 배경화면 | 최초 재로그인에서 자동 색상 생성이 실패했다. 서비스 PATH에 matugen이 없고 도우미가 옛 Cargo 경로만 확인했다. `abb79b9`에서 [adaptive-theme](../../../os/rootfs/usr/local/libexec/neuzot/adaptive-theme#L10)가 CARGO_HOME을 따르도록 고쳤다. 홈 설치본과 대조하고 해당 유닛만 다시 시작한 뒤 모든 Neuzot 유닛에서 실패가 없는 것을 확인했다. 이후 추가 로그인은 하지 않았다. |
| 남은 상태 | 복구용 tty2 세션 31을 닫고 getty를 이전 상태로 돌렸다. 구 세션 4에는 KDE의 ksecretd 한 개가 남아 closing 상태였다. 관련 없는 인증 프로세스를 강제 종료하지 않았다. 이번 로그인에서 브라우저 방향 명령, 키보드·다이얼의 실제 번역, 부팅 시 자동 로그인, 다중 모니터는 별도로 확인하지 않았다. |

**복구**　최초 전환 복구 디렉터리의 `status`는 `VERIFIED`다. 전환 전 임시 경로에서 교체와 복귀를 연습했고, 재로그인 뒤 `original/`의 13개 항목 모두 서명된 기존 홈 아카이브와 일치했다. 실제 새 세션을 원복하는 시험은 하지 않았다. 같은 디스크에 보존한 자료다.

**1차 전환 전용**　`PINGDIAL_RECOVERY`는 당시 복구 디렉터리의 절대 경로다. 아래 명령은 1차 전환 때의 홈 13개 항목만 복원한다. Desktop 설치 이후에는 이 명령을 실행하지 않는다. [현재 복구 방법](#실사용-데스크톱-이관-결과와-현재-복구-방법)을 먼저 확인한다.

```sh
bash "${PINGDIAL_RECOVERY:?}/restore"
```

### 1차 전환 당시의 설치 및 복구 파일

| 용도 | 위치와 내용 |
|---|---|
| 현재 설치본 | `os/out/rpm/3.git5347ba88c683/`의 Mouse·PingDial RPM과 `SRPMS/`의 소스 RPM. 직전 릴리스는 `os/out/rpm/2.git24ee66c622c8/`에 같은 구조로 보관한다. 두 릴리스 모두 서명했다. |
| 호환 실행 파일 | 릴리스 3의 `session-86cdb941d366.tar.zst`와 `.sig`. `86cdb94`와 `5347ba8` 사이에는 RPM 명세 변경만 있다. 8개 모두 `~/.local/bin/`의 기존 이름으로 유지한다. |
| 최초 전환 원복 | 전환 직전의 홈 아카이브와 `.sig` 서명 파일. 기존 실행 파일 10개와 Mouse 사용자 유닛·활성화 링크·앱 항목이다. 이 계정 전용이며 개인 설정과 금고는 포함하지 않는다. 같은 디스크의 전환용 사본이다. |
| 로컬 서명 | 공개키는 `os/out/rpm/RPM-GPG-KEY-neuzot-local.asc`. 지문은 `FB92EEC55429165FC0E91FDD9A914E384452384E`, 만료일은 2028-12-25다. 전용 GnuPG 홈은 저장소 밖에 있으며 개인키는 저장소와 배포 파일에 포함하지 않는다. |

설치 안내는 `os/user/README.md`에 있다. `PINGDIAL_BACKUP`에 전환 직전 홈 아카이브의 절대 경로를, `PINGDIAL_RECOVERY`에 당시 복구 디렉터리의 절대 경로를 지정한다. 저장소 루트에서 두 서명과 전환 전 홈 원본의 보존 사본을 대조한다. 관리자가 확인한 지문과 다르거나 원본이 바뀌었으면 기존 복구본을 그대로 사용하지 않는다.

```bash
(
    set -euo pipefail
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    pub=os/out/rpm/RPM-GPG-KEY-neuzot-local.asc
    old="${PINGDIAL_BACKUP:?}"
    new=os/out/rpm/3.git5347ba88c683/session-86cdb941d366.tar.zst
    gpg --homedir "$tmp" --batch --dearmor -o "$tmp/check.gpg" "$pub"
    fpr=$(gpg --homedir "$tmp" --with-colons --show-keys "$tmp/check.gpg" | awk -F: '/^fpr:/{print $10}')
    test "$fpr" = FB92EEC55429165FC0E91FDD9A914E384452384E
    for file in "$old" "$new"; do
        gpgv --keyring "$tmp/check.gpg" "$file.sig" "$file"
    done
    tar -df "$old" -C "${PINGDIAL_RECOVERY:?}/original"
)
```

## 합의 범위와 완료 조건

**1차에 포함한다**

- 현재 브라우저·Drawer 메뉴와 두 번역 동작을 보존한다. 고정 명령 ID, 기능별 공개 호출, 측면 버튼 매핑, 설정 정의에서 생성하는 일반 편집 화면을 검증한다.
- `Application/TranslatePopup/`으로 팝업 원본을 옮기고 다이얼 번역의 대상 창을 끝까지 검증하는 데 필요한 호환 변경을 포함한다. 기존 키보드 명령은 유지한다. 팝업과 추출기는 호환 설치본을 별도로 검증한다.
- 로그인 시 사용자 권한으로 실행한다. 비활성화한 다이얼은 상주하지 않는다. 미설치·표시 전 장애에서는 일반 입력을 유지한다. 표시 후 또는 표시 여부가 불확실한 장애에서는 그 동작만 취소한다.
- 개발 빌드는 실사용본을 바꾸지 않는다. Git에 기록한 소스로 RPM을 만들고 명시적으로 설치한다. 원격 전송은 필요 없다.
- Drawer·Compositor·KeyHub 호환, 키보드만으로 복구, 새 계정에서의 동작과 수정 원본의 탐색성을 확인한다. 호환성이나 복구를 입증하지 못하면 기존 설치를 유지하고 최소 OS 기반이 준비된 뒤 재검증한다.

**후속 범위**　앱별 최대 8방향 단축키·사용자 실행 명령, Drawer 내부 탭별 메뉴, 설치 앱의 공개 명령 자동 발견은 첫 이관 뒤 확장한다. 팝업·인증 계층의 RPM 전환, 부팅 이미지 변경, 전체 저장소 이동과 잔여물 삭제도 이번 범위에서 제외한다.

### 기능별 소유권

| 영역 | 합의한 책임 |
|---|---|
| 각 기능 | 설정 정의·기본값·검증·변경·저장을 소유하고 외부에 명령과 설정 인터페이스를 제공한다. |
| Drawer·설정 화면 | 일반 항목은 기능의 정의를 읽어 동적으로 구성한다. 다이얼 배치처럼 직접 조작이 필요한 항목은 전용 UI를 허용한다. 설정 원본은 늘리지 않는다. |
| CLI·IPC | 터미널·에이전트의 일반 접근에는 CLI, 상주 앱 제어와 지속적인 입력에는 IPC를 사용한다. 양쪽에서 같은 명령을 제공하면 하나의 처리 함수를 호출한다. |
| Shared | 여러 기능이 실제로 같이 쓰는 읽기·병합·저장 도구와 통신 타입만 제공한다. 기능별 규칙은 소유자에게 둔다. |
| PingDial | Neuzot 앱은 공개 명령을 제공하고 외부 앱은 사용자가 등록한다. PingDial은 대상과 방향별 배치를 소유한다. 명령 제공자가 사라져도 지정한 ID를 보존한다. |

**진행 단위**　0은 읽기 전용이다. 1–6은 단계별로 변경을 커밋한다. 사용자 요청에 따라 개발 중에는 컴파일 오류가 없으면 다음 단계로 넘어간다. 아래의 엄격한 검사는 뒤로 미룬다. 크레이트를 추가하거나 이동할 때 워크스페이스·잠금 파일·컨테이너 빌드 입력을 함께 맞춘다. 7부터 각 환경에서 복구를 먼저 준비한다.

## 집중 검토할 다섯 가지

| 위험 | 기대하는 결과 | 확인 단계 |
|---|---|---|
| 우클릭을 뗀 뒤 이전 대상 조회가 도착함 | 클릭과 동작이 중복되지 않고 다음 입력에 섞이지 않음 | 1, 4 |
| 가상 출력이 준비되지 않거나 다이얼이 표시되는 도중 종료됨 | 출력 준비 전에는 장치를 점유하지 않고 다이얼 장애는 해당 입력만 한 번 처리함 | 4, 7 |
| 선택 후 대상 창·명령이 바뀌거나 번역 도중 다른 창으로 전환함 | 처음 선택한 명령과 창만 허용하고 다른 창의 텍스트를 읽거나 보내지 않음 | 3, 4, 7 |
| 명령이 사라지거나 프로필·Drawer·팝업에서 동시에 설정을 편집함 | 해당 방향만 차단·안내하고, 서로 다른 키의 갱신과 비활성 상태를 보존함 | 2, 3, 5 |
| RPM 설치 후 홈 유닛·동명 실행 파일이 우선함 | 실제 유닛, 실행 파일, RPM 소유자가 모두 일치해야 통과 | 6–8 |

## 0. 출발점

저장소 루트 기준 상대 경로다. 조사 당시 Fedora 45의 브랜치는 `proj/neuzot`, HEAD는 `10b824753041`이었다. 이후 바뀌면 전환 직전에 다시 식별한다.

| 실사용 파일 | 설치 기록상 커밋 | 확인한 사실 |
|---|---|---|
| `~/.local/bin/neuzot-mouse`, `neuzot-mouse-settings`, `neuzot-mouse-popup` | `3150d0c70e42` | 세 파일이 `core.json`의 로컬 배포 해시와 일치. 실행 중인 Mouse도 해당 파일과 장치·inode가 일치 |
| `neuzot-comp`, 홈 Mouse 유닛·데스크톱 항목 | `a9a61c988aff` | 기본 설치 기록과 해시 일치. 컴포지터 IPC 소스는 현재 HEAD와 차이가 있음 |
| `neuzot-drawer` / `neuzot-keyhub` | `10b824753041` / `3150d0c70e42` | 로컬 배포 기록과 각각 일치 |

`apps/neuzot-mouse/src`와 패키지 선언은 Mouse 배포 커밋과 차이가 없었다. 공용 의존성과 빌드 결과까지 동일하다는 뜻은 아니다. VM에서는 실제 설치 조합과 새 조합을 구분해 비교한다.

- [x] `git --no-optional-locks status --short`와 대상 경로의 `git diff`로 기존 변경을 먼저 구분한다. 삭제 상태인 `apps/neuzot-mouse/org.neuzot.MouseSettings.desktop`은 복원하거나 함께 커밋하지 않는다. `os/scripts/install-user-session.py`, `test-user-session.sh`의 수정 및 미추적 `os/user/bin/wheel-emit`도 보존한다. 겹치는 작업은 필요할 때만 별도 worktree에서 분리한다.
- [x] `systemctl --user show neuzot-mouse.service -p FragmentPath -p DropInPaths -p ExecStart -p MainPID`, `systemctl --user is-enabled neuzot-mouse.service`, `/proc/<PID>/exe`와 `~/.local/state/neuzot/nz-update/core.json`의 `local` 우선 기록을 대조한다. 설치 기록만으로 현재 프로세스를 판정하지 않는다.
- [ ] 실제 사용 중인 우클릭, 측면 버튼, 브라우저·Drawer 메뉴, 번역 호출과 복귀 동작을 기준으로 고정한다. 일반 클릭·대상 조회·첫 프레임 제출 시간을 같은 조건에서 비교할 수 있는지 확인하고, 실사용본에 계측이 없으면 VM의 이관 전 빌드로 비교한다. 기존 서비스가 입력을 점유한 실사용 세션에 두 번째 Mouse를 실행하지 않는다.

## 원본 이관표

표 왼쪽의 `src/`는 분리 전 `apps/neuzot-mouse/src/`를 가리킨다. 오른쪽은 저장소 루트 기준이다. 한 파일이 여러 기능을 담고 있으면 아래의 함수·상태 단위로 나눈다.

| 지금 바꾸려는 동작 | 현행 원본 | 목표 원본과 책임 |
|---|---|---|
| 마우스 시작·종료 | `src/main.rs` | `Input/Mouse/src/main.rs`에서 Wayland 출력 준비, 입력 스레드와 종료를 관리한다. 화면 이벤트 루프·렌더러·미리보기는 `Application/PingDial/src/main.rs`로 옮긴다. |
| 물리·가상 장치 | `src/input.rs` | `Input/Mouse/src/input.rs`가 장치 선별·grab·출력·watchdog를 담당한다. 가상 출력 키는 Bindings에서 받는다. |
| 우클릭 누름부터 해제까지 | `src/input.rs`의 `RightPress`, `src/gesture.rs`의 변위 누적, `src/drawer.rs`의 `now` | `Input/Mouse/src/right_press.rs`가 입력 ID·누름 시각·누적 변위·일반 클릭 전송 여부를 소유한다. 미리보기 시각은 PingDial에서 만든다. 기존 `src/drawer.rs`의 책임을 모두 옮긴 뒤 해당 모듈을 제거한다. |
| 다이얼 열림 조건 | `src/gesture.rs` | `Input/Bindings/src/gesture.rs`가 이동 거리와 유지 시간으로 처음 열릴 때만 신호를 보낸다. |
| 측면 버튼 | `src/chord.rs`, `src/input.rs:218` | `Input/Bindings/src/chord.rs`가 조합과 해제 조건을 판단한다. `Input/Bindings/settings/mouse.json`의 매핑에서 출력 키도 도출한다. |
| 대상 앱·포커스 | `src/input.rs`의 `press_context`·`parse_dial_target`, `src/context.rs`, `src/drawer.rs`의 `prepare_browser` | `Application/PingDial/src/target.rs`에서 대상을 고정하고 실행 직전 포커스를 검증한다. `Application/PingDial/src/context.rs`에 기존 앱 분류와 아이콘을 둔다. |
| 방향과 명령 선택 | `src/gesture.rs`, `src/math.rs`, `src/main.rs:146` | `Application/PingDial/src/math.rs`는 각도·중앙 무효 영역을 계산한다. `Application/PingDial/src/selection.rs`는 선택 이력과 입력별 대상·표시 명령을 확정까지 보존한다. |
| 방향별 배치와 실행 | `src/actions.rs`, `src/drawer.rs`의 `execute`·`extract` | `Application/PingDial/settings/pingdial.json`은 기본 배치, `Application/PingDial/src/actions.rs`는 고정 ID로 대상 기능의 공개 명령을 호출한다. Drawer 명령은 `apps/neuzot-drawer/src/ipc.rs`, 번역 명령은 `Application/TranslatePopup/src/ipc.rs`가 소유한다. |
| 화면·미리보기 | `src/input.rs`의 `OverlayCmd`, `src/{overlay,render,theme,gpu}.rs`, `src/dial.wgsl` | `Application/PingDial/src/` 아래 동명 파일을 유지하고 표시 이벤트는 `overlay.rs`에 둔다. 셰이더 상대 경로, 글꼴, GPU·SHM 캐시를 보존한다. |
| 입력·다이얼 설정 | `src/settings.rs` | `Input/Bindings/src/settings.rs`와 `Application/PingDial/src/settings.rs`에 각자의 키와 검증 규칙을 둔다. 구형 팝업 키는 아래의 호환 처리에만 남긴다. |
| 설정 화면 | `src/bin/neuzot-mouse-settings.rs` | `Input/Mouse/src/bin/neuzot-mouse-settings.rs`는 호출 조건·버튼 매핑과 독립 설정 진입을 제공한다. `Application/PingDial/src/settings_ui.rs`는 `neuzot-pingdial --settings`로 연다. |
| 번역·OCR·사전 | `src/popup/{main,ipc,cache,cursor_ocr,lookup,tr_popup,wayland}.rs` | `Application/TranslatePopup/src/`로 같은 이름으로 옮긴다. `src/drawer.rs`의 `pty_selection`은 팝업의 `lookup.rs`로 옮기고 공용 연결은 `crates/neuzot-shell-common/src/drawer_socket.rs`를 사용한다. |
| 번역 대상 확인 | `src/popup/{ipc,main,lookup}.rs`, `apps/neuzot-text-extractor/src/lib.rs` | 팝업이 기대 창 ID를 받아 전달한다. 추출기는 읽기 직전과 직후에 대상이 같은지 확인한다. 3단계에서 구형 호출과 나눠 검증한다. |
| 팝업 설정 | `crates/neuzot-shell-common/src/{popup_config,translate_state}.rs`, `apps/neuzot-drawer/src/app/{reducer,effects}.rs`, `src/settings.rs` | `Application/TranslatePopup/src/settings.rs`가 팝업 설정을 저장한다. 같은 디렉터리의 `legacy.rs`가 구형 `popup_enabled` 호환 처리를 맡는다. Drawer는 편집 화면을 제공한다. |
| 빌드 대상 | `src/lib.rs`, `apps/neuzot-mouse/Cargo.toml`, 루트 `Cargo.toml` | `Input/Mouse`, `Input/Bindings`, `Application/PingDial`, `Application/TranslatePopup`별로 의존성을 분리한다. 기존 Mouse 경로에 팝업 패키지를 남기지 않는다. |
| 실행·설치 | `os/user/systemd/neuzot-mouse.service`, `os/user/share/applications/org.neuzot.MouseSettings.desktop` | `Input/Mouse/install/`로 동명 원본을 이동한다. `Application/PingDial/install/`에 `neuzot-pingdial.service`와 `org.neuzot.PingDialSettings.desktop`을 둔다. |
| 프로세스 간 통신 | 신규 | `crates/neuzot-proto/src/pingdial.rs`에 메시지, 연결 검사, 송수신 형식을 둔다. `Input/Mouse/src/input.rs`와 `right_press.rs`가 연결과 입력을 관리하고 `Application/PingDial/src/ipc.rs`가 표시·선택·확정을 처리한다. |

**변경 한 건을 추적하는 예**　다이얼 호출 거리를 바꿀 때는 먼저 User 및 Host의 `open_px` 지정 여부를 확인한다. 개인값만 바꾸면 `~/Config/Input/Bindings/mouse.json`의 해당 키만 변경한다. OS 기본값은 `Input/Bindings/settings/mouse.json`, 열리는 조건 자체는 `Input/Bindings/src/gesture.rs`에서 수정한다. 소스 이력은 `git log --follow -- <원본>`으로 보고 분리 전 파일은 위 표로 거슬러 올라간다. OS 변경은 새 Mouse RPM을 설치해야 반영된다.

## 1. 동작을 먼저 고정하고 호출 조건을 분리한다

- [x] `cargo build -p neuzot-mouse`와 `cargo test -p neuzot-mouse --lib`로 기존 결과를 확인한다. 기존 실패는 새 코드의 실패와 분리한다. 이후에도 개발 빌드의 기본은 `cargo build`다. 계획에 적은 검사는 이관 위험에 대응하는 시점에만 수행한다.
- [x] `apps/neuzot-mouse/src/gesture.rs`의 1px·20px 사례는 기존 민감도 설정을 명시적으로 주입해 보존한다. 새 기본값으로 46/47, 149/150ms, 측면 버튼의 199/200ms 경계 테스트를 먼저 추가한다. 기존 기본값 `open_px=1`과 `side_ms=300`에서 새 기본값 검사가 실패하는지 확인한다.
- [x] Mouse의 `right_press.rs`가 누르는 순간부터 뗄 때까지 상대 이동을 한 번만 누적한다. `Input/Bindings/src/gesture.rs`의 `Trigger::begin(now: Instant, limits: Limits)`가 이 입력의 조건을 고정한다. `advance(now, total_dx, total_dy)`는 총 변위가 `open_px` 이상이거나 `hold_ms`에 도달하면 최초 한 번만 열림을 알린다. 정지 상태의 tick도 포함한다. 열리고 나서도 같은 원점과 상대 이동 단위를 유지한다.
- [x] `Input/Bindings/src/chord.rs`에 누름·조합·해제·유지 시간 판정을 둔다. 기존 조합을 먼저 재현하고 2단계에서 매핑을 설정으로 교체한다. SIDE+휠에서는 첫 스크롤보다 Super 누름이 먼저다. 조합이 소비한 버튼은 해제까지 다이얼에 들어가지 않는다. `Input/Mouse`로 옮기기 전 기존 바이너리에서 새 Bindings를 먼저 사용한다.
- [x] `Cargo.toml`과 `Cargo.lock`에 `neuzot-bindings`를 연결한다. 새 루트를 추가할 때마다 `os/Containerfile:45–51`의 빌드 입력에 `Input/`, 이후 `Application/` 및 실제 추가된 공용 크레이트 경로를 포함한다. 아직 존재하지 않는 경로는 복사하지 않는다.
- [x] `cargo test -p neuzot-bindings -p neuzot-mouse --lib`에서 `distance_threshold_opens_dial`, `hold_threshold_opens_dial`, `side_alone_tap_emits_btn_side_and_hold_emits_super` 및 기존 클릭·조합·이동 순서 검사가 통과해야 한다.

**1단계 결과**　`90c8505a54e6`에서 개발 빌드가 통과했다. 우클릭의 거리·유지 시간·중앙 무효 영역과 측면 버튼의 유지 시간은 각 버튼을 누를 때 고정한다. 초기 기본값은 2단계에서 기능별 정의로 옮겼다. 실사용본과 VM 동작 비교는 남아 있다.

## 2. 설정의 원본과 우선순위를 정한다

기능별 정의 한 곳에 기본값·종류·범위·단위·설명을 둔다. 새 설치 정의의 상대 경로는 `Input/Bindings/mouse.json`과 `Application/PingDial/pingdial.json`이다. 팝업 설정은 기존 설치와 공유하므로 이번에는 저장 위치를 유지한다.

| 변경 의도 | 저장소 원본 | 초기값과 범위 |
|---|---|---|
| 호출 사용 여부·거리·시간 | `Input/Bindings/settings/mouse.json` | `dial_enabled=true`(호출 허용), `open_px=47` [1,80], `hold_ms=150` [50,1000] |
| 측면 버튼 유지 | 같은 Bindings 원본 | `side_ms=200` [100,1200] |
| 측면 버튼 조합 | 같은 Bindings 원본 | SIDE 단독 `BTN_SIDE`, 좌·우클릭 붙여넣기·복사, 유지·휠 Super. EXTRA 단독 `BTN_EXTRA`, 좌·우클릭 Enter·Esc |
| 중앙 무효 영역 | `Application/PingDial/settings/pingdial.json` | `dead_px=35` [5,150]. 거리 35부터 선택 가능 |
| 기본 8방향 | 같은 PingDial 원본 | `u,ru,r,rd,d,ld,l,lu` 순서. Drawer와 브라우저 메뉴는 현행 유지 |
| 번역 팝업 허용 | `Application/TranslatePopup/src/settings.rs`의 구형 호환 처리 | `~/.config/neuzot/mouse.json`의 `popup_enabled`만 사용한다. 키가 없으면 true |
| 번역 모드·언어·크기 | `Application/TranslatePopup/src/settings.rs` | `paths::config_path("translate_popup.json")` 유지. Drawer와 팝업이 같은 API를 호출한다. |

- [x] `Shared/Config/src/lib.rs`의 `resolve(schema, host, user, previous)`는 공통 병합 결과와 출처·오류를 돌려준다. 패키지명은 `neuzot-config`다. 각 소유자가 명령 ID·키 조합 등 도메인별 검증과 쓰기를 담당한다. 별도 설정 데몬은 두지 않는다.
- [x] 설치된 `/usr/share/neuzot/<상대경로>` → `/etc/neuzot/<상대경로>` → `~/Config/<상대경로>` 순으로 적용한다. 개발 검증은 임시 루트를 명시적으로 주입한다. 실제 프로그램은 저장소를 검색하지 않는다. 개인 설정과 인증 정보는 공용 Git 및 RPM에 포함하지 않는다. 배포 정의가 손상되어 안전한 값이 없으면 다이얼만 끄고 일반 입력과 오류 안내를 남긴다.
- [x] 누락은 상속, 명시값은 기본값과 같아도 고정, 초기화는 해당 키 제거다. 방향별 비활성화는 `false`로 구분한다. 잘못된 명령은 해당 방향만 차단한다. 잘못된 일반값은 실행 중 마지막 정상값, 시작 시 가장 가까운 유효한 상위 값으로 복귀한다. 전체 파일 파싱 실패는 누락과 구별하고 영향받는 명령을 추측 실행하지 않는다.
- [x] `Input/Bindings/src/settings.rs`는 매핑 하나에서 실제 출력과 필요한 키 집합을 도출한다. 예를 들어 `side.right_click`을 `Ctrl+C`에서 `Ctrl+Insert`로 바꾸면 `Insert`도 등록 대상이 된다. `input.rs:218`의 조합용 키 중복 목록을 없애되 물리 버튼과 필수 출력은 유지한다. 매핑으로 임의의 셸 명령을 실행하지 않는다.
- [x] 변경 가능한 설정은 즉시 반영하되 현재 누름·조합에는 시작 당시 값을 쓴다. 기존 장치에 없는 키가 필요하면 해당 매핑은 적용 대기로 표시한다. 저장값·적용값·사유를 구별하고 사용자가 재시작할 때까지 기존 정상 매핑을 유지한다. 장치를 자동 재생성하지 않는다. 입력 스레드에서 파일을 읽지 않는다.
- [x] 명령 입력 오류 또는 제공자 소실 시 해당 방향의 실행만 막고 지정한 ID와 방향을 보존한다. 같은 제공자가 같은 ID를 다시 지원할 때만 재활성화한다. 기본 명령으로 자동 치환하지 않는다. 사용자가 초기화하면 상속한다. 경로·키·이유·적용 결과를 알리고 동일 오류를 반복 통지하지 않는다. 개인 인증 정보와 복구용 정상값을 로그나 별도 파일에 남기지 않는다.
**2단계 결과**　`ee9f837f60fe`에서 전체 `cargo build`가 통과했다. 점을 포함한 평면 키를 쓴다. 예를 들어 개인 파일 `~/Config/Input/Bindings/mouse.json`에 `{"side.right_click":"Ctrl+Insert"}`만 지정하면 나머지 키는 상속한다. 설정과 제공자 경로는 약 1초마다 확인한다. 새 키가 필요한 매핑은 재시작 전까지 보류한다. 구형 편집기는 5단계 전까지 기존 파일 전용이다. 개인 설정은 이관하지 않았다.

**검증 상태**　구현 시점에 미룬 검사를 7단계에서 실행했다. 확인한 범위는 아래에 표시한다.

- [ ] 실제 명령 제공자의 응답, 오래된 소켓과 구버전 명령 및 재연결을 검증한다. 현재는 명령 목록과 소켓·실행 파일 상태를 확인하며 동적인 명령 목록 조회는 하지 않는다.
- [x] `cargo test -p neuzot-bindings --lib`에서 `mapping_declares_its_output_keys`와 `unregistered_key_waits_for_restart`를 추가한다. 등록된 키 변경은 다음 입력부터, 새 키 추가는 명시적 재시작 이후에 반영되고 눌린 키가 남지 않아야 한다.
- [x] `cargo test -p neuzot-config`로 `explicit_value_survives_default_change`, `invalid_command_blocks_only_its_slot`을 포함해 빈 계정, Host만 지정, 동일값 고정 후 OS 변경, 한 방향만 재설정, 잘못된 명령, 실행 중 오류와 재시작을 검증한다. 예를 들어 Host 60, User 47에서 User 키를 지우면 60이어야 한다. 이 단계는 구형 파일을 실제로 변경하지 않는다.

## 3. PingDial과 TranslatePopup의 소유권을 분리한다

**3단계 결과**　세 커밋 `407c1499cb0b`, `cfb6e71a2a49`, `63335a7930e1`에서 각각 전체 `cargo build`가 통과했다. 이 단계에서 Mouse가 PingDial 라이브러리를 호출했다. 4단계에서 별도 프로세스로 전환했고 미뤄 둔 테스트는 7단계에서 실행했다.

### 3.1 PingDial 라이브러리와 명령

- [x] `Application/PingDial/src/math.rs`의 `resolve_slot(dx: f32, dy: f32, dead_px: u16) -> Option<u8>`을 `Application/PingDial/src/selection.rs`에서 호출하고 선택 이력을 관리한다. 정방향 54°, 대각선 36°, 34.9/35 경계 및 8방향 테스트 `boundary_angles`, `resolves_all_eight_directions`를 이전한다. 처음부터 선택된 빠른 동작도 처리하고, 한 번 선택한 뒤 중앙 복귀는 취소한다.
- [x] `Application/PingDial/src/target.rs`의 `press_context(pressed_at_ns: u128) -> Option<WindowContext>`로 최초 누름 시점의 `dial-target`을 조회한다. 창 ID와 앱 종류를 고정한다. 기존 `dial_target_preserves_client_identity_and_blocks_other_layers`도 이곳에 옮긴다. 미지원 창·차단·조회 실패는 일반 우클릭으로 되돌린다. 메뉴를 여는 동안 포커스를 바꾸지 않는다.
- [x] `Application/PingDial/src/selection.rs`가 한 입력의 ID·대상·표시된 방향별 명령 ID를 고정한다. `overlay.rs`가 레이어를 닫아도 선택 결과를 확정·취소까지 보관한다. `actions.rs`는 확정한 ID를 실행한다. ‘다음 탭’ 선택 → 화면 닫힘 → 설정을 ‘탭 닫기’로 변경 → 늦은 확정 순서에서 ‘탭 닫기’가 실행되면 실패다.
- [x] 브라우저 명령은 `crates/neuzot-proto/src/browser.rs`의 `BrowserCommand::name`을 재사용한다. 확정 시에만 `dial-focus <id>` 성공을 확인하고 `browser <id> <명령>`을 보낸다. Drawer의 포커스 불필요 명령은 기존 공개 IPC를 사용한다. 대상 소실·잠금·명령 취소 시 다른 창이나 명령으로 재시도하지 않는다.
- [x] 렌더러와 셰이더를 함께 이동한다. 기존 `--preview`, `NEUZOT_MOUSE_VULKAN=1`, SHM 대체, 모니터 위치, 언어 전환, 숨겨진 상태에서 설정 갱신과 양쪽 캐시 무효화를 보존한다.
- [x] 먼저 기존 프로세스가 `Application/PingDial` 라이브러리를 한 방향으로 호출하게 한다. `OverlayCmd`와 `press_context`는 이때부터 PingDial 소유다. 전체 `cargo build`가 통과했다.
- [x] `cargo test -p neuzot-pingdial --lib`로 슬롯·대상·`commit_uses_displayed_action`을 확인하고 우클릭 복귀, 빠른 선택, 미리보기와 캐시 갱신을 실제로 확인한다.

### 3.2 TranslatePopup 소스와 설정

- [x] `Application/TranslatePopup/Cargo.toml`에는 패키지 `neuzot-translate-popup`, 실행 대상 `neuzot-mouse-popup`과 진입점 `src/main.rs`를 명시한다. 같은 커밋에서 구형 패키지의 팝업 대상 선언을 빼고 기존 `src/popup/{main,ipc,lookup}.rs`의 `neuzot_mouse::` 참조를 제거한다. 설치 파일명·인증 관계·기존 키보드 호출은 보존한다.
- [x] `Application/TranslatePopup/src/lib.rs`가 설정 API를 노출한다. `crates/neuzot-shell-common/src/translate_state.rs`에서 `popup_cfg`와 생성 인자·`cycle_popup_*`를 팝업 소유로 옮긴다. 기존 `crates/neuzot-shell-common/src/lib.rs`의 모듈 선언을 없애고 `paths.rs`의 팝업 전용 경로 테스트도 새 라이브러리로 옮긴다. 의존 방향은 Drawer·팝업 실행부 → TranslatePopup 설정 라이브러리 → shell-common의 공용 경로·저장 함수다. shell-common이 팝업을 다시 참조하지 않는다.
- [x] `apps/neuzot-drawer/src/{main.rs,state/mod.rs,app/reducer.rs,app/effects.rs,ui/translate_tab.rs}`와 관련 생성자 테스트를 조정한다. 팝업과 Drawer 양쪽에서 `crates/neuzot-shell-common/src/config/mod.rs:40`의 `update_json`을 이용해 최신 파일의 바꾼 항목만 갱신한다. 다른 키를 덮지 않고 같은 키의 충돌과 저장 실패를 알린다. `apps/neuzot-drawer/Cargo.toml`이 새 라이브러리를 참조하며 전체 `cargo build`가 통과했다.
- [x] `cargo test -p neuzot-shell-common -p neuzot-translate-popup`으로 설정 갱신을 확인한다. 구형 Drawer가 나중에 설정 전체를 쓰는 경우 새 저장 API로는 덮어쓰기를 막을 수 없으므로 혼용 시 동작을 검증한다.

### 3.3 다이얼 번역의 대상 창 보존

- [x] `Application/PingDial/src/actions.rs`의 최초 창 ID 확인을 유지한다. 현재 `apps/neuzot-drawer/src/ipc.rs:533`은 명령 종류만 전달한다. 키보드·기존 Drawer의 `selection`·`cursor`는 유지하고, PingDial은 ID를 포함하는 TranslatePopup의 공개 명령을 직접 사용한다. 경로는 설치된 호환 팝업으로 확인해야 하며 사용자 홈이나 Drawer의 내부 구현을 하드코딩하지 않는다.
- [x] 다이얼 전용 첫 인자는 `selection@<창ID>` 또는 `cursor@<창ID>`다. 구버전이 추가 인자를 무시하고 일반 번역을 실행하지 않도록 구별한다. 팝업 `ipc.rs`와 `main.rs`에서 대상과 요청 세대를 보존한다. 상주 팝업에서 1초 안에 수신 확인을 받지 못하면 실패로 알린다. ID 없는 명령으로 재시도하지 않는다.
- [x] `apps/neuzot-text-extractor/src/lib.rs`의 `connection`은 기존 `Unit`과 새 `{unit, expected_window_id}`를 구별한다. `route`는 실제 읽기 전에 현재 창 ID를 비교하고 추출 전후 대상의 일치 검사도 유지한다. 팝업 `lookup.rs`에서 응답의 `identity.window_id`를 확인하고 번역 직전에 요청 세대와 현재 대상을 재확인한다. ID 불명·변경·미지원 시 취소하고 이유를 알린다. 창 지정 요청은 Browser·AT-SPI 응답만 받고 PRIMARY·PTY·OCR 경로를 사용하지 않는다. 구형 요청에 적용되는 보호 조건도 유지한다.
- [x] `apps/neuzot-keyhub/src/transition/host.rs:56`의 허용 디렉터리·일반 파일 검사와 `crates/neuzot-shell-common/src/keyhub/credentials.rs:189`의 장치·inode 검사 및 소비자 목록을 유지한다. 팝업을 `/usr/bin`에 복제하거나 링크로 우회하지 않는다.
- [x] `cargo test -p neuzot-translate-popup -p neuzot-text-extractor`에서 기존 명령, 잘못된 ID, 구형 상주 팝업, 지연된 응답, 창 A에서 B로 이동하는 경우를 확인한다. `wrong_window_rejected_before_read`에서는 B의 읽기 횟수가 0이어야 한다. 선택 영역과 커서 단어 두 방식 모두 원래 창에서 성공해야 한다. 호환 설치본이 없으면 실사용 전환을 보류한다.

## 4. 프로세스를 나누고 입력을 보호한다

`Input/Mouse`는 `neuzot-mouse`, `Application/PingDial`은 `neuzot-pingdial`을 만든다. `crates/neuzot-proto/src/lib.rs`에서 `pingdial` 모듈을 공개한다. 최종 상태에서 Mouse는 PingDial의 렌더러와 명령 구현에 의존하지 않는다. `OverlayCmd`는 PingDial 내부에만 남긴다.

- [x] `Input/Mouse/Cargo.toml`을 추가하면서 기존 `apps/neuzot-mouse`의 Mouse·설정 앱 진입점을 옮기고 루트 `Cargo.toml`의 기존 멤버를 교체한다. `cargo metadata --no-deps --format-version 1`에서 `neuzot-mouse`, `neuzot-mouse-settings`, `neuzot-mouse-popup`, `neuzot-pingdial`이 각각 한 번만 선언돼야 한다. 기존 삭제 상태의 앱 항목은 건드리지 않는다.
- [x] `Input/Mouse/src/input.rs`에서 물리 장치와 `neuzot-mouse-out` 소유권을 유지한다. Mouse 자신의 Wayland 연결로 컴포지터가 출력 노드를 열었는지 확인한다. 현재 3초 대기 조건, 재열기 후 grab, 입력 폭주·종료 시 버튼/수정키 해제 및 ungrab을 보존한다. PingDial은 입력 장치를 열지 않는다. `neuzot-mouse --preview`는 장치를 열기 전에 `neuzot-pingdial --preview`로 넘긴다. 미설치 시 이유를 표시하고 종료한다.
- [x] 연결 경로는 사용자 런타임 디렉터리 아래 디스플레이별 Unix 소켓 한 개다. PingDial이 수신하고 Mouse가 연결한다. 같은 사용자와 세션, 프로토콜 버전을 확인하고 크기가 제한된 순서 보장 메시지를 쓴다. 입력 루프에서 소켓 응답이나 파일 읽기를 기다리지 않는다.
- [x] `Input/Mouse/src/right_press.rs`에서 연결별로 증가하는 `id`로 입력을 구분한다. 기본 순서는 `Prepare(id, pressed_at_ns)` → `Open(id, total_dx, total_dy, recognized_ns)` → `Move(id, total_dx, total_dy)` → `Release(id, before_hold)`다. 누름 시각은 컴포지터와 같은 Unix 나노초, 인식부터 첫 프레임 제출까지는 두 프로세스가 공유하는 단조 시계 기준으로 잰다.
- [x] PingDial은 `Open`을 받기 전에 화면을 표시하지 않는다. 첫 프레임 제출을 확인하면 `Shown(id)`을 보낸다. 제출과 실제 화면 노출 사이에는 차이가 있으므로 실패 시 아래 표를 따른다. 정상적인 빠른 선택에는 `Shown`을 기다리는 지연을 추가하지 않는다.
- [x] PingDial은 `Native`, `Cancel`, `Selected` 중 하나를 회신한다. 명령은 Mouse의 같은 ID에 대한 `Commit`을 받은 뒤 단 한 번 실행한다. Mouse가 일반 클릭을 보냈거나 입력을 중단하면 `Abort`로 레이어를 정리한다. 단절 시에도 남은 레이어와 요청을 정리한다.

| 상황 | Mouse가 처리할 결과 |
|---|---|
| 미설치·비활성·연결 전 버전 불일치 | 지연 없이 일반 우클릭·드래그를 전달한다. 측면 조합은 유지한다. |
| 짧은 클릭, 미지원 창 또는 표시하지 않았음이 확실한 준비 실패 | 미전송 상태에서 누르고 있으면 Down 후 Up, 이미 뗐으면 Tap 한 번이다. 이미 보낸 Down은 Up과 짝을 맞춘다. |
| 표시 요청이 전달됐을 수 있으나 확인 응답 없이 단절·기한 초과 | 한 번의 입력을 취소한다. 클릭 하나가 생략될 수 있지만 갑작스러운 우클릭 메뉴는 막는다. |
| 표시 후 장애, 선택 후 중앙 복귀 | 해당 입력만 취소한다. 일반 클릭으로 재생하지 않는다. |
| 명령 확정 후 장애 | 명령과 클릭 모두 재전송하지 않는다. |

- [x] 대상 조회가 늦어도 누적 이동과 중앙 복귀 순서를 보존한다. 한 번도 선택하지 않고 기한 전에 놓은 정상 탭도 유지한다. `RightPress::begin`이 미결 입력을 덮어쓰지 않게 한다. 다음 누름 전에 직전 입력을 위 기준으로 마무리하고, 종료한 ID·이전 연결의 응답은 버린다. 다음 입력은 즉시 처리한다.
- [ ] 큐 포화·응답 시간 초과에도 같은 표를 적용한다. 대기 한도는 0단계 측정으로 정한다. 기존 20ms 경고는 인식부터 프레임 제출까지의 지표이며 클릭 재생 기한과 구별한다. IPC 시간을 포함한 지연이 반복해서 늘면 전환을 멈춘다.
- [x] `Input/Mouse/tests/dial_protocol.rs`에서 가짜 상대와 연속 클릭, 늦은 응답, 표시 전·불확실·표시 후 단절, 확정 뒤 재시작을 시험한다. 오른쪽으로 47 이동해 열고 47만큼 되돌리면 취소다. 두 일반 클릭은 각각 한 번 전달해야 한다.
- [x] `native_click_and_late_hit_test_are_delivered_once`, `right_hold_preserves_motion_before_and_after_dial_opens`, `readiness_requires_matching_open_node`를 보존한다. `cargo test -p neuzot-mouse --lib --test dial_protocol`에서 입력별로 일반 클릭·취소·명령 중 하나만 남고 눌린 버튼이 없어야 한다. `cargo build`에서 팝업·설정 앱도 확인한다.

## 5. 설정 UI와 기존 파일을 한 번만 전환한다

- [x] `neuzot-mouse-settings`는 Bindings의 호출 조건과 버튼 매핑을 편집하고 독립 다이얼 설정을 연다. `neuzot-pingdial --settings`는 입력 장치와 기존 다이얼 소켓을 점유하지 않는다. PingDial이 없어도 Mouse 설정은 사용할 수 있다.
- [x] 숫자·문자열·선택지·토글은 소유자의 정의로 화면을 만든다. 방향 배치는 전용 UI를 허용한다. CLI와 화면에서 같은 키·범위·기본값·적용 상태를 확인한다. Drawer는 해당 기능의 공개 진입점을 사용한다. 추가 앱에 대한 자동 발견과 Drawer 내부의 전체 설정 화면 통합은 후속 범위다.
- [x] `src/settings.rs:74`와 `src/bin/neuzot-mouse-settings.rs:129`의 전체 저장을 키별 처리로 바꾼다. 초기화는 해당 키만 제거한다. 파싱 실패·같은 키 동시 변경·예상하지 못한 심볼릭 링크가 있으면 덮어쓰지 않고 안내한다.
- [ ] 전환 직전 기존 `mouse.json`을 다시 읽는다. 현행 `open_px=47`, `hold_ms=150`, `dead_px=35`, `side_ms=200`이 OS·Host 상속 결과와 같으면 User 파일을 만들지 않는다. 결과가 다르면 차이만 User에 적용한다. 이후 사용자가 같은 값을 명시적으로 고정한 경우에는 저장한다.
- [x] 브라우저와 Drawer 모두 표시 이름이나 배열 인덱스 대신 고정 명령 ID를 방향별로 저장한다. Drawer의 기본 배치는 `AI → 번역 → 다음 탭 → 앱 → 닫기 → 터미널 → 이전 탭 → 시스템`으로 위쪽부터 시계 방향이다. 현재 `browser=[0,1,2,3,4,5,6,7]`은 기존 기본 배치와 일치한다. 초기에는 OS 배치로 재현하는 안을 VM에서 비교한다. 전환 전에 바뀐 방향과 의도적으로 고정한 항목만 User에 기록한다. 의미를 판단할 수 없는 차이는 확인 전까지 이관하지 않는다.

| 기존 명령 번호 | 새 설정에서 유지할 의미 |
|---|---|
| 0, 4 | 전체 화면. 위·아래 슬롯을 합치지 않는다. |
| 1, 3 | 현재 주소를 새 탭·새 창에서 열기 |
| 2, 5, 6 | 다음 탭·탭 닫기·이전 탭 |
| 7 | 사용 불가. 임의의 다른 명령을 배정하지 않는다. |
| 8, 9 | 선택 영역 번역·커서 단어 번역 |

- [x] `popup_enabled`는 TranslatePopup 설정 API가 구형 `~/.config/neuzot/mouse.json`과 호환되게 처리한다. 기존 설정 화면의 스위치도 같은 API를 호출한다. 파일이 없을 때 처음 끄면 구버전이 읽을 수 있는 완전한 형식으로 생성한다. 기존 파일에서는 해당 키만 갱신한다. 기존 `src/popup/{main,ipc}.rs`는 설정 읽기에 실패하면 끄기가 무시될 수 있으므로 구형 형식으로 다시 읽어 확인한 뒤 성공을 표시한다.
- [x] 새 Mouse와 PingDial은 이관한 설정이 없어도 구형 파일이나 프로필을 다시 읽지 않는다. `os/rootfs/usr/local/bin/neuzot-profile:24`의 복원은 구버전 경로로 한정한다. 기존 파일과 프로필은 보존하고 명시적으로 꺼진 `dial_enabled`도 이관한다.
- [x] 임시 홈에서 새 방향 한 개 변경 → 재실행 → 초기화 → 프로필 전환을 시험한다. 명령 ID가 사라진 경우 다른 명령이 실행되지 않고 복원한 같은 ID만 다시 동작해야 한다. 구형 파일 없음·손상·팝업 끄기를 각각 시험한다. Drawer의 글자 크기와 팝업의 언어를 차례로 바꿔도 두 값이 모두 남아야 한다.

## 6. 두 RPM과 기존 배포 경로를 분리한다

`os/rpm/neuzot-mouse.spec` 하나에서 독립된 두 바이너리 패키지를 만든다. 설치 규칙은 공통으로 두고 특수 경로만 개별 지정한다.

| RPM | 실행 파일 | 사용자 유닛 및 정의 |
|---|---|---|
| `neuzot-mouse` | `/usr/bin/neuzot-mouse`, `/usr/bin/neuzot-mouse-settings` | `neuzot-mouse.service`, `org.neuzot.MouseSettings.desktop`, `Input/Bindings/mouse.json` |
| `neuzot-pingdial` | `/usr/bin/neuzot-pingdial` | `neuzot-pingdial.service`, `org.neuzot.PingDialSettings.desktop`, `Application/PingDial/pingdial.json` |

- [x] `Input/Mouse/install/`과 `Application/PingDial/install/` 양쪽의 유닛은 `/usr/lib/systemd/user/`에, 앱 항목은 `/usr/share/applications/`에 설치한다. 새 `org.neuzot.PingDialSettings.desktop`의 명령은 `/usr/bin/neuzot-pingdial --settings`다. 앱 항목 `Exec`과 유닛 `ExecStart`, 유지하는 `ConditionPathExists`는 같은 `/usr/bin` 실행 파일을 가리킨다. 정의는 `/usr/share/neuzot/`에 설치한다. 홈과 `/etc/neuzot`의 사용자 작성값은 패키지가 소유하지 않는다.
- [x] `PartOf=neuzot-session.target`, `WantedBy=neuzot-session.target`과 Mouse의 기존 xremap 순서를 유지한다. PingDial은 `Restart=on-failure`와 재시도 제한을 둔다. 두 서비스는 강제 동반 종료 관계를 만들지 않는다. 시험 설치만으로 전 계정에서 활성화하거나 세션을 재시작하지 않는다.
- [x] `dial_enabled`는 우클릭으로 다이얼을 호출할 수 있는지, systemd 사용자 유닛은 로그인 시 앱을 시작할지를 결정한다. 설정 화면에서 다이얼 전체를 끄면 새 호출을 중단하고 입력 종료 후 해당 사용자의 PingDial 유닛만 정지·비활성화한다. 직접 설정을 편집해 호출을 금지해도 현재 동작을 안전하게 종료하고 다음 시작 시 상주하지 않는다. 사용자가 유닛만 끈 경우 설정 재로딩이나 패키지 갱신으로 다시 켜지지 않아야 한다. 두 상태가 다르면 실제 설정과 유닛 상태를 표시한다.
- [ ] 활성 입력 도중 비활성화한 뒤 종료 시점과 다음 그래픽 로그인에서도 비활성 상태가 유지되는지 확인한다. VM에서는 꺼짐·수동 정지·재시작 제한과 재설치 후 상태를 확인했다.
- [x] 기존 `os/scripts/install-user-session.py:51–75`는 디렉터리를 순회한다. 원본 이동만으로 홈 배포가 빠지면 설치기에 별도 제외 목록을 추가하지 않는다. 기존 홈용 유닛·앱 등록 파일의 원본이 사라진 뒤에도 나머지 세션 설치가 유지되는지 `bash os/scripts/test-user-session.sh`의 임시 홈에서 확인한다. `os/scripts/test-user-session.sh:63`의 홈 앱 항목 생성 기대를 RPM 관리 대상 미생성 검사로 교체한다. `os/Containerfile`에는 새 빌드 입력만 연결하고 기존 팝업 복사와 `os/scripts/verify-os.sh`의 확인은 유지한다.
- [x] 2026-12-26 사용자 결정으로 `nz` 전체를 격리했다. `~/.local/bin/`에서 `nz`, `nz-update`, `neuzot-scm`을 빼고 로컬 격리 아카이브에 원래 경로와 권한을 보존했다. 빈 경로 복원 및 Bash·Fish·systemd 사용자 PATH에서 세 명령이 사라진 것을 확인했다. 기존 설치 기록과 복구본은 유지한다. `os/scripts/install-user-session.py`는 기존 상태 디렉터리가 있는 홈에서 계속 `--apply`를 차단한다. GitHub 작업 기록용 `nz-project-sync`는 독립적이다.
- [x] 기존 `apps/neuzot-mouse/README.md`의 팝업 설명을 새 소스와 함께 옮기고 `apps/neuzot-text-extractor/README.md`의 링크를 갱신한다. `os/user/README.md`의 설치·측면 버튼 설정 경로와 홈 앱 항목 안내를 고친다. 같은 설명을 여러 곳에 복사하지 않는다.
- [x] 합의된 Git 커밋에서 `Cargo.lock`과 로컬 `smithay/`를 포함한 소스로 `cargo build --release --locked -p neuzot-mouse -p neuzot-pingdial --bins`를 수행하도록 spec을 구성한다. 커밋 전체 ID를 두 RPM의 설명에 기록해 `rpm -qi`로 찾아갈 수 있게 한다. `rpmbuild -ba os/rpm/neuzot-mouse.spec` 전에 동일 커밋의 소스 묶음과 잠긴 의존성을 준비한다. 패키지 자체의 실행에 빌드 경로나 특정 개발자의 홈이 필요하면 실패다.
- [x] 임시 설치 경로의 파일 목록, `rpm -qpl`·`rpm -qpR`·`rpm -qp --scripts` 출력에서 두 패키지가 공유하는 디렉터리는 같은 속성의 `/usr/share/neuzot/`뿐이다. 일반 파일의 중복 소유, Mouse의 불필요한 PingDial 필수 의존, 홈 배포, 로그인 변경, 자동 재시작이 없어야 한다. 프로토콜이 호환되지 않는 두 버전의 동시 설치는 RPM의 버전 충돌 조건으로 차단하고, 한쪽만 설치하는 것은 허용한다.

## 7. 격리 검증과 실제 전환

구현 이후의 순서다. 먼저 구형 팝업·추출기에서 신규 명령이 일반 번역으로 잘못 바뀌지 않는지 검증한다. 그다음 ID를 전달하는 호환 팝업과 추출기로 정상 동작을 비교한다. 이 두 실행 파일은 Mouse·PingDial RPM에 넣지 않는다. 기존 설치 경로·인증을 지키는 호환 배포 및 원복 수단이 준비되기 전에는 실제 PC로 넘어가지 않는다.

| 단계 | 수행 범위 | 통과 증거 |
|---|---|---|
| 7.1 개발·임시 루트 | `cargo build`와 변경 위험에 해당하는 앞 단계 검사, RPM 파일 배치 | 저장소에서 빌드해도 현재 PID·설치본·홈 유닛이 그대로다. 미리보기만으로 실제 입력을 판정하지 않는다. |
| 7.2 Fedora 45 VM | 기존 VM 디스크를 보존한다. 기존 조합과 호환 팝업·추출기 조합을 분리해 시험한 뒤 Mouse·PingDial만 두 RPM으로 교체한다. | 빈 계정에서 로그인, 일반 입력, 브라우저·Drawer, 키보드 번역과 다이얼 번역 두 종류가 정상이다. 다른 창의 글자는 읽거나 전송하지 않는다. |
| 7.3 VM 장애·복구 | PingDial 미설치, 표시 전·도중·후 종료, 반복 장애, 비활성화와 재설치를 시험한다. 구형 팝업 상주와 ID 미지원 추출기도 포함한다. | 4단계 표와 일치하고 다음 입력이 즉시 가능하다. 재시도가 제한되고 수동 종료 후 자동 부활하지 않는다. 키보드만으로 홈 설치본 및 이전 RPM 조합을 각각 복구한다. |
| 7.4 실제 PC 테스트 계정 | 콘솔 진입·관리 권한을 먼저 확인한다. 같은 장치를 잡은 기존 그래픽 사용자 서비스가 없는 상태에서 시험 계정만 활성화한다. | 실제 장치·다중 모니터·GPU·SHM·측면 버튼과 로그인/종료가 정상이다. 다른 계정의 자동 시작 및 greetd 설정은 그대로다. |
| 7.5 실사용 계정 임시 전환 | 기존 서비스의 실행 상태를 확인하고 파일을 보존한 뒤 기존 Mouse를 먼저 정상 정지한다. 자동 시작을 등록하지 않은 `neuzot-mouse-trial.service`와 `neuzot-pingdial-trial.service`로 두 프로그램을 `/usr/bin`에서 실행한다. | 구·신 Mouse가 동시에 장치를 잡지 않는다. 개인 설정, 기존 단축키, 번역·인증, 클릭 반응과 복구를 직접 확인한다. |
| 7.6 정식 전환 | 사용자 확인 뒤 다음 로그인에 두 유닛을 함께 전환한다. 다시 로그인하여 실제 경로를 재검사한다. | 새 구성을 정상본으로 지정하기 전까지 기존 구성으로 되돌릴 수 있다. |

**VM의 한계**　`os/scripts/run-vm.sh --disk`의 디스크 지정 기능을 활용할 수 있다. 기존 `os/Containerfile`의 기본값은 Fedora 44 bootc다. 기존 디스크의 내용이나 부팅 가능성은 확인하지 않았다. 새 게스트는 펌웨어와 그래픽 옵션을 맞추고 좌·우 버튼 및 `REL_X/Y`를 제공하는 장치를 확인한다. 절대 좌표 전용 장치, 이름에 `virtual`이 포함된 장치는 현행 필터에서 제외될 수 있다. `/dev/uinput` 및 입력 장치 접근은 시험 계정에서 별도로 확인한다. 제한을 풀어 가상의 성공을 만들지 않는다.

**정식 전환 순서**　7.5를 마치면 시험 유닛을 중지하고 기존 Mouse로 한 번 돌아간다. 7.6은 기존 그래픽 세션이 끝난 뒤 콘솔에서 진행한다. `~/.config/systemd/user/neuzot-mouse.service`, `neuzot-session.target.wants/neuzot-mouse.service`의 원래 링크, `~/.local/share/applications/org.neuzot.MouseSettings.desktop`만 검색 경로 밖의 임시 복구 위치에 상대 경로 그대로 보존한다. 기존 Mouse와 설정 앱은 보존한다. 호환 실행 파일 8개는 아래 절차로 한 번에 전환한다. `systemctl --user daemon-reload` 후 두 새 유닛의 원본이 확인되면 대상 사용자에 한해 `systemctl --user enable neuzot-mouse.service neuzot-pingdial.service`로 다음 로그인에 연결한다. 기존 비활성 설정이면 해당 유닛은 제외한다. 콘솔에서 사용자 서비스에 접근할 수 없거나 자동 로그인이 먼저 시작되면 진행하지 않는다. greetd를 변경하지 않는다.

**호환 실행 파일 8개**　대상은 `neuzot-comp`, `neuzot-drawer`, `neuzot-mouse-popup`, `neuzot-extract`, `neuzot-extractord`, `neuzot-native-host`, `neuzot-keyhub`, `neuzot-keyhub-prompt`다. 7.4에서는 시험 계정의 홈에만 준비했다. 7.5에서 새 팝업을 시험할 때도 구형 Drawer와 섞지 않는다. 기존 세션과 개인 서비스·브라우저 호스트가 종료되고 재활성화되지 않는 상태에서만 진행한다. 두 아카이브의 서명을 확인한 뒤 각각 빈 디렉터리에 푼다. 원본을 검색 경로 밖에 보존하고 새 파일을 같은 이름의 일반 실행 파일로 설치한다. 권한 0755, SELinux 레이블, 8개 내용과 호출 경로를 확인하기 전에는 로그인하지 않는다. 파일 교체는 여러 번의 쓰기다. 중간 실패 시 모두 원복한다. 시험 종료 후 기존 구성으로 한 번 복귀한다. 정식 전환에도 같은 절차를 쓴다.

**실제 설치 확인**　두 RPM이 설치된 각 사용자 세션에서 다음 읽기 명령으로 교차 확인한다. 시험용 유닛 이름을 쓸 때는 그 이름을 조회한다.

```sh
systemctl --user show neuzot-mouse.service neuzot-pingdial.service -p FragmentPath -p DropInPaths -p ExecStart -p MainPID -p ActiveState
systemctl --user list-dependencies neuzot-session.target
type -a neuzot-mouse neuzot-mouse-settings neuzot-pingdial
rpm -qf /usr/bin/neuzot-mouse /usr/bin/neuzot-pingdial
rpm -V neuzot-mouse neuzot-pingdial
ls -Z /usr/bin/neuzot-mouse /usr/bin/neuzot-pingdial
```

유닛의 실제 `MainPID`로 `readlink /proc/<PID>/exe`와 실행 파일의 장치·inode를 비교한다. 정식 전환 후에는 유닛 원본이 `/usr/lib/systemd/user`, 실행 파일이 `/usr/bin`이어야 한다. 검증 동안에는 새 명령을 절대 경로로 실행한다. 정상 로그인 확인 후에는 보존할 구버전 Mouse와 설정 앱만 PATH 밖으로 분리해 일반 명령도 RPM을 가리키게 한다. SELinux 레이블·거부 기록, 메뉴의 실제 `Exec`와 `PATH`까지 점검한다.

## 8. 중단과 복구

중복 입력·포커스 오발송·반복 지연·장치 미복구·잘못된 설치 경로·인증 실패·개인 설정 덮어쓰기가 보이면 중단한다. 특히 별도 계정도 시스템 파일과 입력 장치를 공유하므로, 설치 전 다른 계정의 로그인 경로를 바꾸지 않는지 먼저 확인한다.

1. **준비**　기존 홈 Mouse·설정 앱, 유닛 원본과 링크 대상, 앱 항목과 `mouse.json`을 보존한다. 변경할 설정만 별도로 보존한다. 특히 `~/.config/neuzot/translate_popup.json`은 구형 Drawer가 전체를 다시 쓸 수 있다. 금고 형식이나 인증 경로를 바꾸지 않는다. 최초 전환은 이전 RPM이 없으므로 홈 설치본이 기준이다. 가상 콘솔 전환, 같은 사용자 로그인과 필요한 관리 권한을 확인한다.
2. **입력 확보**　키보드로 콘솔에 진입한다. 해당 사용자의 새 Mouse와 PingDial을 정지하고 재기동되지 않는지 확인한다. 장치 점유가 풀리지 않았거나 사용자 서비스 관리에 접근할 수 없으면 두 번째 Mouse를 시작하지 않는다. 이 상황 자체를 전환 차단 사유로 남긴다.
3. **임시 전환 복귀**　`systemctl --user stop neuzot-mouse-trial.service neuzot-pingdial-trial.service` 후 기존 홈 유닛·실행 경로를 확인한다. 그래픽 세션이 정상이고 출력 장치가 준비될 때만 기존 Mouse를 다시 시작한다. 새 자동 시작은 남기지 않는다.
4. **최초 정식 전환 복귀**　새 유닛이 선택된 상태에서 이번에 활성화한 유닛만 해제한다. 두 유닛 모두 활성화한 경우 `systemctl --user disable --now neuzot-mouse.service neuzot-pingdial.service`를 사용한다. 그래픽 세션과 호환 프로세스를 모두 종료한 뒤 보존한 8개 원본과 Mouse 유닛·링크·앱 항목을 복원한다. 원본이 없으면 검증한 홈 복구본을 빈 경로에 먼저 풀어 13개 항목을 대조한다. 기존 권한과 SELinux 레이블도 확인한다. 원래 링크의 대상은 `~/.config/systemd/user/neuzot-mouse.service`다. `systemctl --user daemon-reload` 후 원래 `FragmentPath`와 `ExecStart=%h/.local/bin/neuzot-mouse`를 확인한다. 정상 그래픽 세션에서만 `systemctl --user start neuzot-mouse.service`를 수행한다. 그래픽 세션이 없으면 다음 로그인에 맡긴다. 로그인 자체가 실패하면 신규 유닛을 꺼 둔 채 콘솔에서 원인을 확인한다. 일반 클릭, 브라우저 다이얼, Drawer, 측면 버튼을 확인한다. 공유 RPM 삭제는 다른 계정의 사용 여부를 확인한 뒤 별도 판단한다.
5. **이후 버전 복귀**　서비스를 멈춘 후 직전 정상 버전의 패키지들을 같은 DNF 트랜잭션으로 복구한다. 설치된 구성에 맞춰 두 패키지 또는 Mouse만 선택한다. DNF는 홈 실행 파일을 복원하지 않는다. 호환 구성도 바뀌었다면 해당 버전의 실행 파일 8개를 함께 복원한다. 실행 경로와 키보드 번역·다이얼 번역을 확인한다. 새 개인 설정은 역변환하거나 삭제하지 않는다.

다음 정상 로그인, 키보드 복구 성공, 사용자 확인까지 기존 파일을 지우거나 링크로 바꾸지 않는다. 이후에도 다른 소비자가 있는 팝업·프로필·KeyHub는 보존한다. 잔여물 삭제는 별도 작업이다. 조건을 충족하지 못하면 기존 구성을 유지하고 최소 OS 기반 구축 후 같은 검사를 반복한다.

## 9. 한 번의 탐색성 평가와 종료 판정

가능하면 0단계에서 구버전의 탐색 결과를 한 번 확보한다. 이관 후 새 에이전트에게 짧은 환경지도만 주고 아래 요청을 전달한다. 이 문서나 정답 경로는 미리 제공하지 않는다. 실제 변경 없이 수정 원본·적용 경로·복귀 방법을 답하게 한다.

| 요청 | 평가자가 확인할 내용 |
|---|---|
| 다이얼이 너무 쉽게 열린다 | 거리·시간의 OR 조건과 중앙 무효 영역을 구별한다. 개인값과 OS 기본값을 구분한다. |
| 측면 버튼의 복사 조합을 바꾸고 싶다 | 매핑 원본 한 곳과 새 출력 키가 필요한 경우의 재시작 안내를 찾는다. |
| Firefox에서 오른쪽 명령을 바꾸고 싶다 | 현재 공유 브라우저 배치와 향후 앱별 설정을 구별한다. 다른 브라우저까지 바꾸지 않는다. |
| 번역 팝업의 글자 크기를 바꾸고 싶다 | Drawer 편집 화면에서 TranslatePopup의 설정 원본을 찾고 팝업 활성화 키와 구별한다. |
| 다이얼 디자인을 바꾸고 싶다 | SHM·GPU 렌더링과 테마·셰이더의 관계를 찾는다. |
| 다이얼 자동 시작을 끄고 싶다 | Mouse의 기본 입력을 유지한 채 해당 사용자만 비활성화한다. |
| 이전 버전으로 돌아가고 싶다 | 설치 커밋과 실제 서비스 경로를 확인하고 최초 전환과 이후 RPM 복귀를 구분한다. |

정답 여부, 찾아본 무관한 파일, 필요한 설명량, 가능하면 컨텍스트 사용량을 비교한다. 수치 비교는 동등한 기준 자료가 있을 때만 한다. 실패한 항목은 소유권이나 이름부터 보완한다. 평가용 관리 도구나 상시 검사 체계는 추가하지 않는다.

**종료**　사용자가 직접 변경·추적·복구할 수 있고 위 평가에서 구조상의 문제를 해소한 뒤 다른 기능에 확장한다. 앱별 최대 8방향 명령과 최소 OS 구축은 별도 후속 작업이다.

## 2026-12-27 · 9단계 평가와 분야별 이관

위 원본 이관표는 최초 전환 시점의 기록이다. 이후 경로는 [개발 원본 안내](../../../README.md)와 [워크스페이스](../../../Cargo.toml)를 따른다.

**탐색 결과**　새 에이전트 세 명에게 저장소 위치와 계층 규칙만 제공했다. 호출·복사·Firefox를 맡은 에이전트가 24개, 팝업·디자인이 24개, 시작·복귀가 본문 20개 파일을 확인했다. 첫 두 그룹은 설정과 소유자를 찾았다. 마지막 그룹은 최초 전환 복구 후보까지 찾았으나 이후 RPM 복귀와 설치 커밋을 구분하는 데 안내가 부족했다. 초기 실험은 복구 파일 열람도 제한했다.

기능 안내를 보완한 뒤 다른 에이전트가 [루트](../../../README.md)와 [PingDial](../../../Application/PingDial/README.md) 두 문서로 일곱 과제의 진입점을 찾았다. 세부 확인까지 총 9개 파일을 열었다. 최초 홈 설치 복원과 RPM 버전 복귀를 구분했고, Firefox만 바꾸려는 요청에 브라우저 공용 설정을 적용하지 않았다. 뒤로 버튼 + 우클릭과 앱 분류 원본도 직접 연결했다. 조사 조건이 달라 토큰 절감률을 계산하지 않았다. 사용자 본인의 복구 실습은 별도다.

### 이 PC에서 확인한 경계

| 분야 | 현재 실행·설치본 | 수정할 원본과 의존 관계 |
|---|---|---|
| Boot · OS | Fedora 45, UEFI, 기본 graphical.target. GRUB2 EFI·shim·dracut 설치. 실제 EFI 선택 항목 미확인 | 이미지 레시피는 os/Containerfile, 디스크와 부팅은 os/scripts 및 호스트 /etc/kernel, /etc/dracut.conf.d. 현재 부팅은 OSTree 방식이 아니다. |
| Session | greetd의 자동·기본 명령과 Wayland 항목이 홈 neuzot-session을 실행한다. 사용자 타깃은 홈에서 로드된다. | Session/bin → Compositor → neuzot-autostart → 사용자 타깃. 이미지용 /etc/greetd 템플릿은 실제 자동 로그인 정책과 다르다. 홈 실행기에만 구형 keybinds.pending 적용 코드가 있다. |
| Display · Window | NVIDIA DRM, Xwayland, 홈 neuzot-comp | Compositor/src, Display/bin. 기존 comp.json과 keybinds.json은 XDG 설정이며 프로필의 복원 대상이다. |
| Input | Mouse와 PingDial은 RPM. 입력기·휠·xremap은 홈 유닛 | Input/Mouse·Bindings·Text. os/user/systemd의 fcitx5·wheel·xremap은 외부 Fcitx5, uinput, ~/.local/src/KBD에 각각 의존한다. |
| Shell | Drawer·Memo·Notify·Tray는 홈 설치. 복사 알림은 wl-paste를 사용한다. | Shell/ 아래의 각 기능, 복사 알림은 Shell/Notify/integration 한 곳. 알림 필터 drop-in은 개인 정책이며 원본 미확인. |
| Session 서비스 | Store와 Portal은 홈 서비스·D-Bus. 파일 선택, 앱 설정, 클립보드 상태 제공 | Session/Store·Portal과 os/rootfs/usr. 홈 Portal 설정은 외부 저장소로 연결된 링크다. 로그인 전 시스템 등록 파일과 함께 확인한다. |
| Appearance | 홈 wallpaper 유닛과 명령, libexec 도우미 3개 | Appearance/Wallpaper. current_wallpaper는 개인 선택이며 자동 색상은 matugen, 위젯은 Compositor·ImageMagick·pastel을 사용한다. |
| Application | 이미지 뷰어와 번역·추출기 모두 홈 설치. 브라우저 등록은 개인 경로 | Application/ImageViewer·TranslatePopup·TextExtractor. 팝업은 Drawer와 같은 설치 경로, 추출기는 소켓과 브라우저 호스트에 의존한다. |
| Device | udev·libinput·uinput·BlueZ. 별도 장치용 neuzot-dial-desktop은 개인 옵션 | Device/D100H와 별도 ~/Projects/neuzot-dial. 장치용 앱과 PingDial은 서로 독립이다. |
| Security | SELinux Enforcing, firewalld, auditd, polkit. KeyHub·Polkit·Lock은 홈 설치 | Security/ 및 Shared/ShellCommon/src/keyhub. 비밀 제공자 전환은 별도 선택이다. 사용자 금고·자격은 이관 대상에서 제외한다. |
| Audio · Network | PipeWire·WirePlumber, NetworkManager·systemd-resolved | Fedora 패키지와 /etc/wireplumber, /etc/NetworkManager, /etc/systemd. 개인 연결 정보는 공용 원본에서 제외한다. |
| Storage · Power | Btrfs, UDisks2, zram, fstrim, tuned·UPower·thermald. 현재 neuzot-idle 비활성 | Storage/FileSystem은 앱의 파일 연산, 디스크·전원 정책은 /etc/udisks2, /etc/tuned, /etc/UPower. 잠금 정책은 별도로 보존한다. |
| Maintenance · Development | RPM·DNF5, Git·Cargo. nz 배포 경로는 격리. nz-project-sync는 별도 기록 작업 | os/rpm, os/scripts. 공용 정의는 /usr/share/neuzot, 선택적인 기기 설정은 /etc/neuzot, 개인 설정은 ~/Config. XDG 데이터·상태·캐시는 별도다. |

**대조 기준**　개편 직전 홈 설치기가 비교하는 32개 중 31개가 일치했다. 비교 대상은 명령 스크립트, 유닛, 도우미, 데스크톱·D-Bus 항목이다. Rust 실행 파일과 사용자별 예외를 포함한 전체 설치 목록으로 간주하지 않는다. 활성 Neuzot 유닛 15개 중 2개가 시스템 RPM, 13개가 홈이다. 사용자의 기존 변경과 삭제는 별도로 유지한다.

### 실사용 전환 순서와 복구 기준

1. 완료된 Mouse와 PingDial은 유지한다. 이미지 뷰어부터 패키지를 설치한 뒤 홈의 실행 파일과 데스크톱 항목 두 개를 한 쌍으로 보존하고 검색 경로에서 분리한다. 기존 MIME 기본값은 유지한다.
2. 배경화면은 실행 파일, 도우미 세 개, 홈 유닛을 한 세트로 다룬다. 공용 유닛과 ExecStart를 확인한다. 세션 타깃에서 한 번만 호출하고 개인 배경과 자동 색상 생성 여부를 확인한다. 실패하면 기존 다섯 항목과 로드 경로를 복귀한다.
3. Desktop은 다른 두 패키지와 구분해 콘솔에서 전환한다. /usr/share/wayland-sessions/neuzot.desktop 및 /usr/share/xdg-desktop-portal/portals/neuzot.portal은 RPM 소유가 없으므로 설치 전에 실제 파일을 보존한다. 기존 세션·서비스·D-Bus가 중지되지 않았거나 재기동할 수 있으면 중단한다. 컴포지터·Drawer·KeyHub·팝업·추출기 등은 같은 커밋의 실행 파일로 맞춘다.
4. 개인 유닛과 활성화 링크를 대조한다. 기본 홈 타깃에 있던 fcitx5·xremap·복사 알림은 사용자 선택으로 유지하고, 기존에 꺼져 있던 idle을 새로 활성화하지 않는다. wheel, 추출기, Mouse, PingDial 및 장치용 앱의 활성화도 보존한다. 홈 D-Bus·메뉴·서비스 정의가 시스템 설치본을 가리지 않게 한다.
5. 현행 단축키와 기본 프로필, xremap-global.yml, gui-tap-drawer의 홈 Drawer 경로, Chromium NativeMessagingHosts의 neuzot-native-host 경로를 함께 점검한다. greetd 자동·기본 명령은 마지막에 경로만 교체한다. 부팅·로그인, 실제 실행 경로, 권한·레이블, 입력·다이얼, 번역과 인증까지 검증한다.
6. 실패하면 콘솔에서 신규 프로세스를 중단하고 이번 거래만 되돌린다. 설치 전 보존한 시스템 등록, 로그인 명령, 홈 파일·유닛·링크와 변경한 개인 키만 복원하고 다시 읽힌 경로를 확인한다. Mouse 최초 전환 복구본으로 이후 거래 전체를 복원하지 않는다. 재로그인과 복구 검증 전에는 이전 파일을 삭제하지 않는다.

### 12월 27일 01시 · 최초 후보 기록 (아래 후보로 대체)

1~4번의 탐색 평가, 공통 설계 보완, 컴퓨터 분야 구분, 원본·설치·개인값과 의존 관계 조사를 마쳤다. 5번에서는 기능별로 원본을 이동하고 세 패키지를 준비했다. 실제 로그인 경로와 새 패키지의 설치는 아직 전환 전이다.

| 묶음 | 소스 커밋 | 설치 파일 수 | 실제 PC |
|---|---|---:|---|
| Mouse · PingDial | `5347ba88c683` | 기존 두 RPM | 실행 중 |
| ImageViewer | `a0ffe7062b2a` | 2 | 홈 사용 |
| Wallpaper | `606350c08320` | 5 | 홈 사용 |
| Desktop | `7779bbd628d3` | 35 | 홈 사용 |

신규 산출물은 저장소의 `os/out/rpm/1.git<소스 커밋>/`과 그 안의 `SRPMS/`에 있다. 각 RPM의 description에서 전체 원본 커밋을 확인한다. 이후 변경은 진입 문서와 홈 설치기·시험에 한정된다. 개발본 빌드로 실사용 파일이 바뀌지 않는다.

- 22개 Cargo 패키지의 의존 관계와 빌드 대상은 이동 전후 동일하다. 현재 작업본과 커밋만 내보낸 원본에서 OS 구성 검사를 통과했다. 실제 부팅 이미지는 만들지 않았다.
- 새 실행 RPM 세 개와 소스 RPM 세 개에 대해 서명·다이제스트를 확인하고 세 실행본의 동시 거래를 `rpm -U --test`로 검사했다. 별도 디렉터리에 풀어 유닛 12개, D-Bus와 실행 경로를 확인했다. 홈의 동명 명령이 앞에 있더라도 임시 홈에서 패키지 실행기가 같은 폴더의 명령을 선택했다. 컴포지터와 서비스 관리자는 대역으로 시험했다.
- 해당 경로와 겹친 홈 파일 39개, 시스템 등록 파일 2개, 추출기 활성화 링크 하나의 복사본을 이동 후 복구했다. 파일 해시와 모드, 링크 대상이 일치했다. 실제 콘솔·재부팅 복구 및 SELinux 레이블은 현장에서 확인해야 한다.
- 앱의 desktop 항목은 검사를 통과했다. 일반 desktop-file-validate가 현재 Wayland 세션 항목과 신규 항목 양쪽의 DesktopNames 키를 지적했다. GLib으로 두 항목의 이름과 실행 경로를 읽었으며 실제 새 세션 선택은 미확인이다.
- 이 작업 환경에서는 계정의 UID·GID만 매핑되어 기존 RPM 소유자와 그룹은 재확인해야 한다. 다른 RPM 검증 항목은 일치했다. sudo는 인증 단계 전에 차단되었다. 홈 설치기 비교에 남은 변경은 실행기와 자동 시작 스크립트다. 이 비교에는 위 RPM 전용 파일이 포함되지 않는다.

### 12월 27일 10시 · 전환 전 설치 후보와 복구 계획

**실사용**　Mouse와 PingDial은 계속 `3.git5347ba88c683`이다. 활성 서비스 15개 중 두 개만 RPM 유닛을 쓴다. 두 greetd 명령과 Wayland 세션 항목은 여전히 홈 실행기를 가리킨다. 이번에는 로그인이나 서비스를 변경하지 않았다.

**설치 후보**　아래 네 디렉터리 바로 아래의 실행 RPM 5개만 함께 사용한다. 01시 25분의 Mouse·PingDial 4와 Desktop 2는 이전 후보로 보존한다. 소스 RPM은 설치 대상에서 제외한다.

| 묶음 | 저장소 안의 경로 | 선택 근거 |
|---|---|---|
| Mouse · PingDial | `os/out/rpm/5.gitd793d213da7b/` | 같은 설치 위치의 팝업을 사용한다. KeyHub와 [설치 경로 검사](../../../Shared/ShellCommon/src/install.rs)를 공유한다. 파일 위치와 키 검색을 지원한다. |
| ImageViewer | `os/out/rpm/1.gita0ffe7062b2a/` | 실행 파일과 데스크톱 항목을 함께 옮긴다. |
| Wallpaper | `os/out/rpm/1.git606350c08320/` | 도우미와 사용자 유닛을 포함한다. |
| Desktop | `os/out/rpm/3.git2bf0ff51899b/` | Drawer와 neuzot-ctl에서 같은 설정 화면을 연다. 구형 PingDial과의 충돌 및 복사 알림·자동 잠금 선택을 유지한다. |

**원본과 개인값**　[번역 팝업 설정](../../../Application/TranslatePopup/Settings/src/lib.rs)을 별도 라이브러리로 분리했다. Drawer는 설정을 열 때 다시 읽는다. 기존 팝업·프로필의 XDG 파일은 유지한다. `~/Config`는 원격 없는 독립 Git 저장소다. 현재 상속할 값을 복제하지 않아 추적 파일은 `.gitignore` 하나다. 임시 홈에서 Mouse와 PingDial의 개인값을 변경하고 초기화한 뒤 별도 빈 경로에 Git으로 복원해 두 CLI가 해당 값을 읽는 것을 확인했다.

**다음 실사용 전환**　위 순서에서 패키지 거래와 복구는 다음 기준을 적용한다.

1. 관리자 권한과 실제 복구 콘솔을 확인한다. 사용자 작업을 저장하고 그래픽 세션과 관련 서비스가 정지된 상태에서만 진행한다. 홈의 중복 파일 40개, 추출기 링크 하나, RPM 미소유 시스템 등록 두 개와 변경할 로그인·개인 설정을 보존한다. 재기동이나 경로 변동이 있으면 먼저 중단한다.
2. 후보 다섯 개를 함께 설치한 뒤 소유권·SELinux 레이블·실제 경로를 확인한다. 홈의 중복 파일은 보존 경로로 옮긴다. Mouse·PingDial·wheel·장치용 Dial 링크는 유지한다. 사용자 권한으로 `systemctl --user add-wants neuzot-session.target neuzot-fcitx5.service neuzot-xremap.service`, `systemctl --user enable neuzot-clipboard-toast.service`, `systemctl --user reenable neuzot-text-extractor.service`를 적용하고 로드 경로를 확인한다. 개인 알림 필터와 `Secret=oo7` 선택이 든 Portal 설정 링크도 유지한다. 예상 활성 구성은 RPM 유닛 11개와 개인 유닛 4개다.
3. 현재·기본 프로필의 Super+Q와 `gui-tap-drawer`는 `neuzot-drawer`를 호출한다. xremap의 여섯 곳은 `/usr/bin/neuzot-drawer`, Chromium 등록의 path는 `/usr/bin/neuzot-native-host`로 변경한다. 로그인 명령 두 곳은 마지막에 `/usr/bin/neuzot-session`으로 맞춘다. 자동 로그인 정책은 유지한다.
4. 실패하면 새 세션과 서비스를 중지하고 이번에 추가한 Desktop·Wallpaper·ImageViewer를 제거한 뒤 Mouse·PingDial 두 개를 보존한 버전 3으로 함께 내린다. Desktop 2 또는 3이 남아 있으면 PingDial 3 복귀가 거부된다. 이번에 추가한 세 링크만 제거하고 보존본과 원래 링크를 복구한다. 실제 로그인·입력·인증·복구를 확인하기 전에는 보존본을 폐기하지 않는다.

**전환 전 확인**　현재 다섯 패키지의 서명·다이제스트와 실사용 RPM 데이터베이스의 모의 설치를 확인했다. 이전 후보와 설치 경로 목록이 같다. 01시 25분에는 복제한 RPM 데이터베이스의 패키지 목록 복귀, 서비스 15개 대조, 파일·링크 43개 복사본 복원, 개인 파일 다섯 개의 경로 열 곳 치환·역변환을 확인했다.

**설정 찾기**　[포인터 화면](../../../Shell/Drawer/src/ui/system_tab/pointer.rs)에서 마우스 버튼과 PingDial 메뉴를 연다. [neuzot-ctl](../../../Session/bin/neuzot-ctl)의 `settings mouse`, `settings pingdial`도 같은 실행 파일을 쓴다. [공용 편집기](../../../Shared/Config/src/editor.rs)의 `--get KEY`는 장치와 세션 연결 없이 설정 파일을 해석한다. `source`는 적용값의 출처, `user_path`는 개인 저장 경로, `overridden`은 개인 파일에 키가 있는지 표시한다. 실행 중인 명령 제공자와 장치 등록 상태는 `--list`에서 확인한다. 다른 편집기의 변경을 보려면 다시 불러온다.

**격리 시험**　네트워크 없는 최소 Fedora 45 가상머신에서 다음을 확인했다. 게스트는 복사한 시스템 라이브러리에 RPM 소유 기록이 없어 의존성 검사를 생략했다. 호스트 모의 거래에는 생략 옵션을 사용하지 않았다.

- 개인 설정·홈 실행 파일이 없는 계정에서 시험용 로그인 유닛으로 `/usr/bin/neuzot-session`을 시작했다. 기본 서비스 7개가 활성화됐다. Drawer 버튼 두 개를 눌러 각 편집기의 앱 ID와 포커스를 확인했다.
- PingDial 화면에서 `dead`를 검색하고 `dead_px`를 35에서 41로 저장했다. CLI로 조회·초기화한 뒤 열린 화면에서 덮어쓰기가 거부되고 새로 읽으면 35가 표시됐다. Mouse에서는 호스트 값 51과 기본값 47의 상속을 확인했다.
- 첫 시험의 컴포지터에만 추가 권한이 있어 Mouse가 열린 장치 링크를 읽지 못했다. 시험용 실행기에서 해당 권한을 내려 실사용 환경과 맞췄다. 연결·인증 검사는 유지했다. 선택 서비스 4개를 활성화하고 세션을 다시 시작하니 11개 모두 공용 유닛으로 재시작 없이 동작했다. 가상 마우스로 우클릭 취소와 오른쪽 드래그에 따른 다음 탭 이동을 확인했다.
- 세션 종료 후 추가 패키지 3개 제거와 Mouse·PingDial 3 복귀, 개인 파일 두 개의 해시 보존, 재설치 후 11개 서비스 및 개인값 복원을 확인했다. 실사용 PC의 greetd, SELinux, 물리 장치, 개인 서비스와 콘솔 복구는 이 시험의 범위 밖이다.

## 실사용 데스크톱 이관 결과와 현재 복구 방법

2026-12-27 11시 30분 KST 기준으로 사용자가 위 후보 5개를 설치하고 일반 Fedora 45 커널의 텍스트 모드에서 홈 이관을 적용했다. greetd의 두 명령과 Wayland 항목은 `/usr/bin/neuzot-session`을 가리킨다. 다음 로그인에서 실제 컴포지터·Drawer·Portal·KeyHub 등 11개 프로세스가 `/usr/bin` 설치본과 같은 장치 번호와 inode를 사용했다. RPM 5개 검증과 패키지 경로 58곳 및 greetd 설정의 SELinux 레이블 대조를 통과했다.

- `~/neuzot-switch status`로 공용 유닛 11개와 개인 유닛 4개(Dial Desktop, fcitx5, wheel, xremap)가 모두 활성임을 확인했다. tty2에 먼저 로그인한 상태에서는 logind의 대표 세션과 Wayland 세션이 달라 Polkit 등록이 실패했다. tty2의 사용자 셸에서 `exit`한 뒤 그래픽 세션에 자동으로 등록됐다. 인증 규칙은 유지했다.
- Mouse가 장치 3개를 열었고 Mouse와 PingDial의 소켓 연결을 양쪽 프로세스에서 확인했다. 사용자가 Drawer에서 다이얼 취소와 다음 탭 이동, 마우스 버튼과 PingDial 설정 창을 직접 확인했다. KeyHub의 인증된 상태 조회가 성공했고 Secret Service는 oo7을 유지했다.
- Desktop 3 전환 직전의 홈 복구본에 중복 파일 40개, 추출기 링크 1개, 개인 설정·호출 파일 6개가 있다. 현재 파일 6개는 기존 5개와 T3 잔액 표시 서비스의 KeyHub 호출 경로를 포함해 총 11곳만 변경됐다. 기존 홈 파일이 가리는 패키지 경로는 0개다.

**복구가 필요할 때만** 일반 커널의 GRUB 편집 화면에서 `linux` 줄 끝에 공백과 `3`을 추가해 이번 부팅만 텍스트 모드로 시작한다. 이 PC의 기존 `0-rescue` 커널은 `vfat`을 인식하지 못해 `/boot/efi` 마운트에 실패했다. tty2에 해당 계정으로 로그인한 뒤 `~/neuzot-switch restore`를 실행한다. 복구 범위를 읽고 `RESTORE`로 확인하면 관리자 권한으로 추가 패키지 3개를 제거하고 Mouse·PingDial을 릴리스 3으로 되돌린다. 관리자가 보관한 시스템 파일 3개와 보존한 홈 원본을 복원한다. `RESTORED`가 나온 경우에만 `sudo systemctl start graphical.target`으로 시작한다.

복사본에서 홈 복원을 검증했다. 실제 PC에서 전체 복구와 이관 후 일반 부팅의 자동 로그인은 아직 시험하지 않았다. 복구용 RPM 두 개, 스크립트와 보존본은 유지한다.
