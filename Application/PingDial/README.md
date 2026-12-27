# PingDial

| 바꿀 동작 | 개인 설정 | 동작을 결정하는 원본 |
|---|---|---|
| 다이얼 열기 | `open_px`, `hold_ms` | [마우스 설정](../../Input/Bindings/settings/mouse.json)과 [호출 판정](../../Input/Bindings/src/gesture.rs). 거리 또는 시간 중 하나가 기준에 도달하면 열린다. |
| 뒤로 버튼 + 우클릭으로 복사 | `side.right_click` 기본값 `Ctrl+C` | [버튼 매핑](../../Input/Bindings/settings/mouse.json)과 [조합 판정](../../Input/Bindings/src/chord.rs). 등록되지 않은 출력 키를 추가하면 Mouse 재시작이 필요하다. |
| 열린 뒤 중앙 취소 영역 | `dead_px` | [다이얼 설정](settings/pingdial.json)과 [방향 판정](src/math.rs) |
| 오른쪽 명령 | `browser.r`, `drawer.r` | [대상](src/target.rs), [앱 분류](src/context.rs), [명령](src/actions.rs). Firefox와 Chromium은 브라우저 배치를 공유한다. Firefox만 바꾸는 설정은 아직 없다. |
| 번역 결과 크기 | Drawer → 번역 → 설정 → 커서 옆 팝업 | [TranslatePopup](../TranslatePopup/README.md). 드로어가 편집하고 팝업이 저장한다. |

Drawer → 시스템 → 포인터에서 **마우스 버튼**과 **PingDial 메뉴**를 연다.
`neuzot-ctl settings mouse`와 `neuzot-ctl settings pingdial`도 같은 화면을 연다.
키 하나를 찾을 때는 `--get side.right_click` 또는 `--get browser.r`을 해당 명령 뒤에 붙인다.
화면을 열지 않고 파일에서 해석한 값과 출처, 개인 설정 경로를 확인한다.
장치 등록과 실행 중인 제공자 상태는 `--list`의 진단도 확인한다.

Desktop 없이도 `neuzot-mouse-settings --list`로 호출과 버튼을, `neuzot-pingdial --settings --list`로 표시와 명령을 확인한다.
각 명령의 `--list` 대신 `--set KEY JSON`으로 개인값을 고정하거나 `--reset KEY`로 한 키만 상속으로 돌린다.
이전 개인값이 있었다면 그 값을 다시 설정한다. 저장 위치는 각각 `~/Config/Input/Bindings/mouse.json`,
`~/Config/Application/PingDial/pingdial.json`이며 상속만 쓰면 파일이 없어도 된다.

색과 효과는 [테마](src/theme.rs), 기본 화면은 [SHM](src/render.rs)에서 바꾼다.
`NEUZOT_MOUSE_VULKAN=1`일 때는 [GPU](src/gpu.rs)와 [셰이더](src/dial.wgsl)도 확인한다.
저장소에서 `cargo run --locked -p neuzot-pingdial -- --preview`로 미리 볼 수 있다.

다음 로그인부터 다이얼만 끄려면 `systemctl --user disable neuzot-pingdial.service`,
되돌리려면 `systemctl --user enable neuzot-pingdial.service`를 쓴다. 현재 실행 상태까지 바꾸려면
`--now`를 추가한다. Mouse는 그대로 두고 별도 장치용 neuzot-dial-desktop과 구분한다.

`rpm -qi neuzot-mouse neuzot-pingdial`은 설치 커밋을, `systemctl --user show -p FragmentPath -p ExecStart neuzot-{mouse,pingdial}.service`는 실제 경로를 보여준다.
[패키지 업데이트와 복귀](../../os/user/README.md#rpm-recovery)에는 같은 릴리스의 서명된 한 쌍을 쓴다.
[최초 홈 설치본 복귀](../../os/user/README.md#first-switch-from-the-home-installation)는 콘솔에서 그래픽 세션 종료 후 전환 전 실행 파일과 유닛을 함께 복원한다.
