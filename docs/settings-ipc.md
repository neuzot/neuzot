# 창 간격 설정 IPC

[설계 #45](https://github.com/neuzot/neuzot/issues/45) · [구현 #44](https://github.com/neuzot/neuzot/issues/44) · [아키텍처 원칙](neuzot-clean-architecture.md#11-책임과-의존-방향)

첫 전환 대상은 창 사이와 화면 가장자리 간격이다. 안쪽 40px, 바깥쪽 8px에서 ‘창 사이 간격 줄이기’를 누르면 설정 프로세스가 안쪽만 38px로 저장한다. Drawer는 저장 결과를 먼저 표시하고 해당 세션의 컴포지터가 38px를 사용한다고 보고하면 적용 표시를 갱신한다.

## 실행 경로

[Drawer의 간격 조작](https://github.com/neuzot/neuzot-drawer/blob/61371d87ef044ab542d0a289db23a4f068436bfa/src/state/gaps.rs)과 [설정 CLI](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/src/settings_cli.rs)가 같은 [클라이언트](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Client/src/lib.rs)와 [Settings1 계약](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Protocol/src/lib.rs)을 사용한다. [설정 서비스](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Service/src/main.rs)는 [간격 규칙과 저장](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/src/gaps.rs)을 실행하고 [현재 배치](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Service/src/layout.rs)를 따로 확인한다.

`neuzot-comp` RPM에 `neuzot-settings`와 [활성화 파일](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Service/integration/org.neuzot.Settings.service)을 함께 설치한다. Drawer의 시스템 탭에서 창과 효과 설정을 펼치면 구독을 시작한다. 접으면 연결을 닫고, 마지막 구독이 사라지면 설정 서비스가 파일과 배치 조회를 멈춘다.

## 전환 전 경로

[PR #53 병합본 `e40d6c7`](https://github.com/neuzot/neuzot/commit/e40d6c7d54e9c0169e6284066aec223537d0a6df)과 같은 트리의 `67e2c45`를 분석했다. 고정 커밋은 Drawer `db1fb82`, Compositor `0b09ba7`, Session/bin `fcc3d81`, Shared/Config `ca63094`, Shared/Protocol `23c16a3`, Shared/ShellCommon `267c31c`이다.

| 주체 | 기존 호출 경로와 한계 |
|---|---|
| Drawer | [간격 두 행](https://github.com/neuzot/neuzot-drawer/blob/db1fb82e706e599e1a1a1e5f362ab7678d784f3f/src/ui/system_tab/appearance/controls.rs#L161)에서 `Gap::STEP`으로 증감 폭을 정한다. [클릭](https://github.com/neuzot/neuzot-drawer/blob/db1fb82e706e599e1a1a1e5f362ab7678d784f3f/src/app/reducer/click.rs#L685) → [step_gap](https://github.com/neuzot/neuzot-drawer/blob/db1fb82e706e599e1a1a1e5f362ab7678d784f3f/src/app/reducer/click/settings.rs#L135)이 메모리 값을 먼저 바꾼다. [SaveCompSettings](https://github.com/neuzot/neuzot-drawer/blob/db1fb82e706e599e1a1a1e5f362ab7678d784f3f/src/app/effects.rs#L590)가 동기 저장하고 실패 시 다시 읽는다. [ThemeState](https://github.com/neuzot/neuzot-drawer/blob/db1fb82e706e599e1a1a1e5f362ab7678d784f3f/src/state/theme_state.rs#L175)도 파일 변경을 확인한다. |
| CLI | [neuzot-ctl settings compositor](https://github.com/neuzot/neuzot-session/blob/fcc3d81254444e0b735b4ab8e7cd58c39697569a/neuzot-ctl#L74) → [neuzot-comp settings compositor](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/main.rs#L85) → [cli](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/Settings/src/lib.rs#L319)에서 `--get`, `--set`, `--reset`을 처리한다. 출력값은 파일을 병합한 결과다. |
| 저장 | [Files::edit](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/Settings/src/lib.rs#L202)가 [update_json](https://github.com/neuzot/neuzot-config/blob/ca63094d867fae060f0abfdd3cf75abddcea6ce6/src/store.rs#L162)의 잠금 안에서 대상 키의 이전 값과 최신 값을 비교하고 변경만 병합한다. [임시 파일 교체](https://github.com/neuzot/neuzot-config/blob/ca63094d867fae060f0abfdd3cf75abddcea6ce6/src/store.rs#L276) 후 다시 읽는다. |
| 적용 | [Reader](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/state/settings.rs#L14)가 500ms마다 변경을 확인한다. [apply_settings](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/state.rs#L877)가 `layout_config`를 갱신하고 다시 배치한다. [읽기 실패](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/config.rs#L13) 시 이전 값을 유지해도 [reload](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/ipc.rs#L164)에 `ok`가 올 수 있다. |

## 소유권과 변경 범위

- **설정 프로세스**는 사용자 서비스 관리자가 세션 D-Bus 요청으로 기동한다. 설정을 다시 시작해도 [로그인 수명을 결정하는 컴포지터](https://github.com/neuzot/neuzot-session/blob/fcc3d81254444e0b735b4ab8e7cd58c39697569a/neuzot-session#L92)는 유지된다. 로그아웃 시 세션과 함께 정리하며 창 간격 전용 데몬을 따로 만들지 않는다. [Gap](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/src/lib.rs#L24)의 0~64px, 한 단계 2px, 검증과 저장은 기존 `neuzot-comp-settings`가 소유한다.
- **Drawer**는 마지막으로 받은 값과 허용된 동작을 표시한다. 간격 값은 직접 계산하거나 저장하지 않는다. 버튼과 접근성 동작은 항목 ID와 방향만 전달한다. 나머지 포인터·장식 등의 기존 경로 때문에 Drawer 전체의 설정 의존은 남는다. 이 경로가 간격을 덮어쓰지 않도록 실제 편집한 키만 저장한다.
- **CLI**는 기존 진입점과 JSON 출력을 유지한다. 간격 조회·지정·초기화는 같은 계약을 사용한다. 단발 조회와 변경은 결과를 받은 뒤 스트림을 닫는다. 그래픽 환경이 없는 CLI에서 사용자 버스나 서비스 소유자가 없을 때만 전송 전에 같은 설정 로직을 단발 실행한다. 버전 오류·응답 지연·전송 후 단절에는 단발 쓰기를 금지한다. CLI는 저장 미확정 시 실패로 종료한다. 원본 편집과 다른 키는 이번 범위에서 유지한다.
- **의존성**은 `Compositor/Settings/Protocol`에 공개 타입과 버전을, `Compositor/Settings/Client`에 연결 처리를 둔다. Drawer 간격 어댑터는 이 둘만 사용한다. [Shared/Bus](../Shared/Bus/src/lib.rs)의 소유자 확인과 [Shared/Protocol](https://github.com/neuzot/neuzot-proto/blob/23c16a39e5ab81dfebc2247fe3b584fc87a2ae0e/src/framing.rs)의 프레이밍은 공용으로 남긴다. [기존 검사](../tools/arch-check/src/check.rs#L225)의 실행 파일 간 의존 금지와 [규칙](../tools/arch-check/src/rules.rs#L64)의 직접 의존 허용 목록을 활용한다. 계약은 `serde`만 허용하고 클라이언트의 일반·빌드 의존 트리에서 설정 구현과 서비스 패키지를 금지한다. Cargo 그래프로 같은 크레이트의 호출부까지 구분할 수 없으므로 간격 처리부의 직접 참조 제거는 변경 검토에서 확인한다.

## Settings1 계약

버스 이름 `org.neuzot.Settings`, 경로 `/org/neuzot/Settings`, 인터페이스 `org.neuzot.Settings1`의 `Open()`이 연결마다 전용 Unix 스트림 FD를 반환한다. [단일 소유권](../Shared/Bus/src/lib.rs#L57)과 [연결별 소유자 고정](../Shared/Bus/src/lib.rs#L109)을 적용한다. [길이 접두 JSON](../Shared/Bus/src/framed.rs)은 양방향 프레임당 16KiB로 제한한다. 손상·초과 시 연결을 닫는다. 1.x 추가 필드는 선택 사항이며 동작은 협상한 목록으로 제한한다. 호환되지 않는 변경은 새 주 버전을 사용한다.

| 메시지 | 의미 |
|---|---|
| `Subscribe(version, display?)` | 1.0부터 시작한다. 세션 표시 이름은 일치 여부를 확인하는 값이다. 구독 등록과 첫 전체 조회를 같은 순서로 처리해 그 사이의 변경을 놓치지 않는다. |
| `Snapshot(version, seq, items, read_error, effective)` | 최초 조회와 변경 알림 모두 전체 상태다. 항목은 `gap_inner` 또는 `gap_outer`, 저장값, 화면 표시값, 개인 재정의 여부, 대상 키별 수정 번호, 허용 동작을 갖는다. 예전 설정이 범위를 벗어나면 CLI는 원래 값을 유지하고 화면은 컴포지터와 같은 범위로 조정한 `display_value`를 쓴다. 읽기에 실패하면 마지막 값과 `read_error`를 보낸다. 적용값은 두 간격의 관측값 또는 미확인 사유다. |
| `Change(id, key, expected, action)` | `expected`는 마지막 대상 키 수정 번호와 값이다. 동작은 `Step(Decrease)`, `Step(Increase)`, `Set(px)`, `Reset` 중 하나다. 예를 들어 안쪽 40에서 감소 요청을 받으면 서비스가 38을 계산한다. 한 요청은 한 키만 바꾼다. |
| `Result(id, outcome, snapshot)` | 저장을 확인하면 `Saved`, 대상이 바뀌면 `Conflict`, 지원하지 않는 조작은 `Rejected`, 잠금 중에는 `Busy`, 쓰기 전 실패는 `SaveFailed`, 기록 여부가 불명확하면 `Unconfirmed`다. 최신 조회가 불가능하면 이전 상태에 읽기 오류를 표시한다. |

요청 ID는 스트림마다 1부터 증가한다. 한 번에 변경 하나만 보내고 이미 받은 ID는 재실행하지 않는다. 서버는 마지막 응답을 재사용하고 더 오래된 ID나 같은 ID의 다른 요청은 거절한다. 클라이언트는 응답과 알림의 `seq`를 같은 연결 안에서만 비교하며, 늦게 도착한 이전 상태로 화면을 되돌리지 않는다. 새 소유자에게 미확정 명령을 넘기지 않는다.

서비스는 변경 요청과 외부 변경 관측을 순서대로 처리한다. `seq`는 적용 상태를 포함한 전체 상태가 바뀔 때 증가한다. 키별 수정 번호는 서비스가 해당 키의 값·출처·개인 재정의 중 하나가 바뀐 것을 관측할 때만 증가한다. 두 번호 모두 메모리에만 두고 서비스가 교체되면 새 구독의 첫 상태를 기준으로 삼는다. 저장 직전의 재조회에도 같은 규칙을 적용한다. 다른 키의 변경이나 적용 보고만으로 충돌을 일으키지 않는다.

## 저장과 적용 확인

1. 서비스는 쓰기 직전에 소유권을 다시 확인하고 [try_update_json_checked](https://github.com/neuzot/neuzot-config/blob/4927a9557adad6847232fcb08c72b5f08bd5bdf0/src/store.rs#L180)으로 `comp.json.lock`을 획득한다. 파일을 다시 읽어 대상 키의 수정 번호·값·재정의 상태를 대조한다. 다른 키만 바뀌었다면 최신 문서에 요청한 키만 반영한다. 임시 파일을 동기화한 뒤 교체 직전에 소유권, 연결 상태, 기한과 원본을 다시 확인한다. 잘못된 문서와 경로는 건드리지 않는다. 교체 후 재조회에 실패하면 `Unconfirmed`로 둔다.
2. 원본 직접 편집도 반영한다. 구독 중에는 [OS·호스트·개인 경로](https://github.com/neuzot/neuzot-config/blob/4927a9557adad6847232fcb08c72b5f08bd5bdf0/src/lib.rs#L92)와 [이전 경로 선택](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/src/lib.rs#L198)을 확인한다. 파일 교체·생성·삭제와 내용 변경을 감지해 다시 읽고, 최초 접속·재접속·저장 직전에도 재조회한다. 파일 변경 시각이 같아도 교체를 감지하도록 기기·inode·변경 시각을 함께 확인하고, 기존 읽기 스레드가 놓친 변경에는 한 번만 재로드를 요청한다. 파싱 실패 시 마지막 정상값을 유지하고 쓰기를 막는다. 잠금을 무시하는 외부 편집기와의 동시 쓰기는 완전한 원자성을 보장할 수 없어 교체 직전 원본을 재확인하고 불일치 시 중단한다.
3. 적용은 [세션에서 게시한](https://github.com/neuzot/neuzot-session/blob/fcc3d81254444e0b735b4ab8e7cd58c39697569a/neuzot-autostart#L42) `NEUZOT_COMP_SOCK`에 읽기 전용 `settings-gaps-v1` 명령을 추가해 확인한다. 클라이언트가 소켓 경로를 지정할 수 없다. 소켓의 상대 UID가 세션 사용자와 일치해야 한다. 컴포지터는 이벤트 루프에서 현재 `socket_name`과 `layout_config`의 두 값을 함께 반환한다. 표시 이름이 없거나 일치하지 않으면 적용 여부는 미확인으로 둔다. 적용은 배치 입력값 기준이며 [작은 영역에서 추가 제한되는](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/layout.rs#L71) 실제 픽셀 거리는 별도다.
4. 파일 I/O와 통신은 작업 스레드에서 처리한다. [기존 구독](https://github.com/neuzot/neuzot-shell-common/blob/267c31c08f036ef8089501f2d7c2f8cc564829c4/src/desktop.rs#L130)에 맞춰 연결과 첫 상태를 5초까지 기다리고, 변경 응답은 [공통 채널](https://github.com/neuzot/neuzot-proto/blob/23c16a39e5ab81dfebc2247fe3b584fc87a2ae0e/src/framing.rs#L9) 기준 4초로 제한한다. 저장 직후 이전 적용값을 무효화하고 새 조회를 시작한다. [일반 소켓 조회](https://github.com/neuzot/neuzot-shell-common/blob/267c31c08f036ef8089501f2d7c2f8cc564829c4/src/comp_ipc.rs#L29)와 같은 500ms 단위로 확인하며 [확인 기한](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Service/src/layout.rs)인 3초가 지나면 지연 또는 불일치를 표시한다. 이후 미확인·불일치가 남아 있는 동안만 3초마다 조회하고 일치하면 멈춘다. 소켓이 교체되면 적용값을 무효화하고 다시 조회한다. 저장 뒤 첫 조회보다 앞선 응답은 폐기한다.

## 실패와 복구

| 상황 | 저장값과 적용값 | 화면과 다음 행동 |
|---|---|---|
| 정상 | 40/8 → 38/8 저장 후 38/8 관측 | ‘저장됨 · 적용 확인 중’에서 ‘적용됨’으로 바뀐다. |
| 같은 안쪽 값을 다른 곳에서 42로 변경 | 42를 보존한다. 적용은 따로 조회한다. | 충돌을 알리고 최신 상태로 갱신한다. 바깥쪽만 16으로 바뀌었다면 정상적으로 38/16을 저장한다. |
| 잠금·검증·저장 전 실패 | 요청으로 인한 변경이 없다. | 마지막 확인값과 사유를 표시한다. 다시 누르기 전까지 쓰지 않는다. |
| 저장 직후 단절 또는 시간 초과 | 38이 기록됐을 수 있다. 적용 여부도 미확인이다. | 해당 조작만 멈추고 재구독한다. 38을 읽어도 이전 요청의 성공을 추정하거나 감소를 반복해 36으로 만들지 않는다. |
| 컴포지터 부재·다른 세션·구형 소켓 | 38/8 저장은 가능하다. 적용은 미확인이다. | 원인을 구분해 표시한다. 연결 복구 시 적용값만 다시 조회한다. 40/8이 계속 관측되면 저장값과 나란히 표시한다. |
| 새 화면과 구형 설정 서비스 | 호환되지 않는 쓰기를 보내지 않는다. | 해당 조작만 비활성화한다. 구형 화면·CLI가 기존 형식으로 쓴 값은 외부 변경으로 읽는다. |

소유권 상실 시 서비스는 새 요청 접수를 중단하고 종료한다. 클라이언트는 기존 FD와 늦은 응답을 버린다. [기존 재접속 간격](https://github.com/neuzot/neuzot-shell-common/blob/267c31c08f036ef8089501f2d7c2f8cc564829c4/src/desktop.rs#L170)처럼 100ms부터 두 배씩 최대 3초까지 늘려 조회만 재시도한다. 새 전체 상태를 받으면 조작을 복구한다.

## 전환 판정과 복귀

[Drawer 테스트](https://github.com/neuzot/neuzot-drawer/blob/61371d87ef044ab542d0a289db23a4f068436bfa/src/ui/system_tab/appearance/tests.rs)에서 좁은 화면의 증감 버튼이 방향만 전달하고 연결이 끊겨도 다른 조작을 받는지 확인했다. [격리 세션 테스트](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Service/tests/session.rs)는 별도 프로세스에 40/8에서 안쪽 감소와 절대값 38 지정을 각각 요청해 같은 문서가 저장되는지 확인한다. 응답 지연은 모의 소켓으로 재현하고, [컴포지터 이벤트 루프 테스트](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/src/ipc/tests.rs)는 실제 배치 입력이 40/8에서 38/8로 바뀌는지 확인한다.

임시 홈과 독립 버스에서 CLI 저장·초기화, 서비스 활성화·중단·재접속과 중복 요청 방지를 확인했다. [버스가 없는 TTY](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/tests/settings_cli.rs)와 그래픽 세션의 오류 경로도 구분했다. 실제 로그인 환경에서 화면 조작, 설치·복귀, 장시간 반복과 성능 비교는 최종 안정화에 남긴다.

파일명, 계층 우선순위와 JSON 키를 유지한다. 복귀할 때 변경 접수를 멈추고 미확정 쓰기를 재조회한다. 새 서비스와 활성화 항목을 중지한 뒤 호환되는 기존 Drawer·컴포지터·CLI 조합으로 돌아간다. `~/Config/Compositor/comp.json`을 초기화하거나 예전 사본으로 덮지 않는다. 개인 키가 없는 경우와 값이 명시된 경우 모두 같은 값과 출처로 읽히는지 확인한다.
