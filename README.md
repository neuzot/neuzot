# Neuzot에서 바꿀 곳 찾기

코드는 기능 이름으로 찾는다. [Cargo.toml](Cargo.toml)은 실행 파일과 라이브러리가 속한 워크스페이스다.
`git log --follow -- 경로`로 이동 전 이력까지 확인한다. `cargo build`는 개발본만 만든다.

| 바꾸려는 것 | 먼저 볼 원본 | 연결 지점 |
|---|---|---|
| 로그인·시작·종료 | [Session/bin](Session/bin/) | [세션 타깃과 사용자 유닛](os/rootfs/usr/lib/systemd/user/), [D-Bus](os/rootfs/usr/share/dbus-1/services/) |
| 창·포커스·모니터·입력 전달 | [Compositor](Compositor/src/) | [화면 캡처](Display/bin/), [통신 규격](Shared/Protocol/src/) |
| 마우스·측면 버튼·다이얼 | [호출 조건](Input/Bindings/) · [장치](Input/Mouse/) · [PingDial](Application/PingDial/README.md) | [텍스트 입력과 단축키](Input/Text/), [D100H 장치](Device/D100H/) |
| 키보드·리매핑 | [QMK·Vial](Input/Keyboard/src/qmk_service.rs) · [VIA 장치](Input/Keyboard/src/via_hid.rs) · [xremap](Input/Keyboard/src/xremap.rs) | [입력기 미처리 키](Input/Text/src/keyboard.rs), [Drawer 경로 표시](Shell/Drawer/src/services/keyboard_mapping.rs) |
| 음량·밝기·미디어 | [장치별 오디오](Device/Controls/src/audio.rs) · [조절 키](Device/Controls/src/levels.rs) · [밝기](Device/Controls/src/brightness.rs) · [재생](Device/Controls/src/media.rs) | [상태 수집](Session/Store/src/desktop.rs), [화면 표시](Shell/Drawer/src/osd.rs) |
| 네트워크·블루투스·화면 모드 | [Wi-Fi](Device/Controls/src/network.rs) · [Bluetooth](Device/Controls/src/bluetooth.rs) · [화면 모드](Device/Controls/src/display.rs) | [Drawer 제어 요청](Shell/Drawer/src/services/control_backend.rs) |
| 번역 | [팝업](Application/TranslatePopup/README.md) · [팝업 설정](Application/TranslatePopup/Settings/src/lib.rs) · [텍스트 추출](Application/TextExtractor/README.md) | [Drawer 편집 화면](Shell/Drawer/src/ui/translate_tab.rs), [언어·엔진 선택](Shared/Translation/src/policy.rs) · [용어집·이력](Shared/Translation/src/store.rs) |
| 홈 화면·메모·알림 | [Drawer](Shell/Drawer/) · [Notify](Shell/Notify/) · [Tray](Shell/Tray/) | [클립보드·데스크톱 상태](Session/Store/), [문서 형식](Shared/Formats/) |
| 파일·이미지·배경화면 | [파일 연산](Storage/FileSystem/) · [이미지 뷰어](Application/ImageViewer/) · [배경화면](Appearance/Wallpaper/) | [파일 선택 포털](Session/Portal/), [그리기](Shared/UI/) |
| Git 상태·변경 내역 | [상태 조회와 차이 비교](Storage/FileSystem/src/git.rs) | [표시할 저장소 선택](Shell/Drawer/src/services/sidebar_status.rs) |
| 인증·권한·잠금 | [KeyHub](Security/KeyHub/) · [Polkit](Security/Polkit/) · [Lock](Security/Lock/) | [통신 상대 확인](Shared/ShellCommon/src/keyhub/credentials.rs) |
| 설치·업데이트·복구 | [RPM 명세](os/rpm/) · [설치 경로와 복구](os/user/README.md) | [OS 이미지](os/README.md), [빌드·시험](os/scripts/) |

## 설정과 설치본 구별하기

- Drawer → 시스템 → 포인터에서 **마우스 버튼** 또는 **PingDial 메뉴**를 연다.
  터미널과 에이전트도 [같은 편집기](Session/bin/neuzot-ctl)를 사용한다.
  `neuzot-ctl settings mouse --get open_px`는 호출 거리, `neuzot-ctl settings pingdial --get drawer.r`은
  Drawer에서 오른쪽으로 그었을 때의 명령을 보여 준다. `source`는 값을 가져온 파일이고
  `user_path`는 개인값을 저장할 파일이다. [키 조회와 편집](Shared/Config/src/editor.rs)은 두 기능이 공유한다.
- 설정 정의와 기본값은 각 기능의 `settings/`가 소유한다. 화면과 CLI는 같은 정의를 편집한다.
  새 형식에서는 원본 경로에서 `settings/`만 빼고 [공용 설정 코드](Shared/Config/src/lib.rs)가
  `/usr/share/neuzot` → `/etc/neuzot` → `~/Config` 순으로 키별 값을 합친다.
  예를 들어 `neuzot-mouse-settings --list`에서 본 개인값은 `~/Config/Input/Bindings/mouse.json`에 있다.
  모든 값을 상속하면 파일이 없어도 된다.
- 기존 컴포지터·단축키·번역 팝업은 [XDG 경로](Shared/Config/src/paths.rs)를 쓴다.
  키보드 원본은 [키보드 모듈](Input/Keyboard/src/lib.rs)이 정하는 `~/.local/src/KBD/`에 있다.
  XDG 기본 설정 위치는 `~/.config/neuzot/`이다. 인증 정보와 개인 자료는 배포 원본에서 제외한다.
- 설치 직전에는 `type -a 명령`, `rpm -qf 절대경로`, `systemctl --user show -p FragmentPath -p ExecStart 유닛`으로
  어느 사본이 선택되는지 확인한다. 홈의 같은 이름 유닛·데스크톱 항목·D-Bus 정의가 우선할 수 있다.
  `rpm -qi 패키지`에서 설치 원본 커밋을 확인한다. 계정별 선택 기능과 로그인 정책은 별개다.
