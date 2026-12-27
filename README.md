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

[neuzot-ctl](Session/bin/neuzot-ctl)의 `settings --list`로 편집기와 설치 여부를 확인한다.
마우스·PingDial·번역 팝업은 Drawer와 터미널에서 같은 [편집기](Shared/Config/src/editor.rs)를 연다.

| Drawer | `neuzot-ctl settings` 다음 인자 | 정의와 기본값 | 개인 설정 |
|---|---|---|---|
| 시스템 → 포인터 → 마우스 버튼 | `mouse` | [mouse.json](Input/Bindings/settings/mouse.json) | `~/Config/Input/Bindings/mouse.json` |
| 시스템 → 포인터 → PingDial 메뉴 | `pingdial` | [pingdial.json](Application/PingDial/settings/pingdial.json) | `~/Config/Application/PingDial/pingdial.json` |
| 번역 → 설정 → 커서 옆 팝업 → 전체 설정 열기 | `popup` | [popup.json](Application/TranslatePopup/settings/popup.json) | `~/Config/Application/TranslatePopup/popup.json` |
| 시스템 → 창·포인터 | `compositor` | [창 설정](Compositor/Settings/src/lib.rs) · [기본값](Shared/Protocol/src/lib.rs) | `~/Config/Compositor/comp.json` |
| 시스템 → 키보드 → 단축키 | `shortcuts` | [키 조합과 동작](Input/Text/src/shortcuts.rs) | `~/Config/Input/Keyboard/keybinds.json` |
| 시스템 → 키보드 | `keyboard` | [키보드 원본 선택](Input/Keyboard/src/lib.rs) | `~/Config/Input/Keyboard/KBD/keyboards.json` |
| 시스템 → 키보드 → xremap | `keyboard --get xremap` | [규칙 순서](Input/Keyboard/src/xremap.rs) · [선택 서비스](Input/Keyboard/integration/neuzot-xremap.service) | `~/Config/Input/Keyboard/xremap/` |
| 시스템 → 언어·화면 표시 | `ui` | [Drawer 표시 설정](Shared/ShellCommon/src/config/ui_config.rs) | `~/Config/Shell/Drawer/ui.json` |

```sh
neuzot-ctl settings --list
neuzot-ctl settings mouse --get open_px       # 다이얼 호출 거리
neuzot-ctl settings pingdial --get drawer.r   # Drawer에서 오른쪽으로 그었을 때의 명령
neuzot-ctl settings popup --list              # 번역 팝업 설정 전체
neuzot-ctl settings compositor --get gap_inner
neuzot-ctl settings shortcuts --get Super+q
neuzot-ctl settings keyboard --get xremap
neuzot-ctl settings ui --get language
```

- [공용 설정 코드](Shared/Config/src/lib.rs)는 원본 경로에서 `settings/`를 빼고
  `/usr/share/neuzot` → `/etc/neuzot` → `~/Config` 순으로 키별 값을 합친다.
  조회 결과에서 `source`는 적용된 값의 출처, `user_path`는 저장할 개인 파일이다.
  [번역 팝업](Application/TranslatePopup/README.md#개인-설정)은 첫 저장 전까지 이전 설정도 읽는다.
- 컴포지터는 키별로 설정을 합친다. 단축키는 명령이 섞이지 않도록 개인 → 호스트 → OS 순으로 파일 하나를 읽는다.
  `keyboard`와 `ui`의 명령줄 조회는 읽기 전용이다. 키보드는 새 위치에 `keyboards.json`이 있을 때만
  해당 디렉터리의 키맵과 레이아웃을 사용하며, 그전에는 `~/.local/src/KBD/`를 계속 쓴다.
- xremap은 개인 규칙 디렉터리가 없을 때만 키보드 원본 경로를 따른다. [실행기](Input/Keyboard/src/bin/neuzot-xremap.rs)와
  Drawer는 `common/xremap-*.yml`을 먼저, `apps/*.yml`을 다음에 파일명 순서로 읽는다.
  빈 개인 디렉터리는 이전 규칙을 비활성화한다. 파일 추가·삭제나 경로 변경은 다음 서비스 시작 때 적용된다.
  이관 시 개인 규칙만 복사하고 펌웨어와 실행 스크립트는 그대로 둔다. 홈에 이전 유닛이 있으면
  RPM 유닛보다 우선하므로 `systemctl --user show neuzot-xremap.service -p FragmentPath -p ExecStart`로 확인한다.
  이전 RPM으로 복귀할 때는 기존 사용자 유닛과 활성화 링크를 함께 복원한다.
- 새 개인 파일이 없으면 [기존 설정](Shared/Config/src/paths.rs)(기본 `~/.config/neuzot/`)을 읽는다.
  배경화면 선택은 `~/Config/Appearance/Wallpaper/current_wallpaper`, 메모 보기 설정은
  `~/Config/Application/Memo/memo.json`에 저장한다. 기존 [프로필](Session/bin/neuzot-profile)은
  이전 파일명으로 보관하고 전환할 때 새 위치에 적용한다. 마우스의 기존 팝업 스위치는 예전 위치를 유지한다.
  [KeyHub](Security/KeyHub/README.md)의 제공자 선택은 XDG의 `config.json`과 `keyhub.json`에서 관리한다.
  키링과 개인 금고, 인증 정보, 개인 자료는 설정 저장소와 프로필에서 제외한다.

### 업데이트와 복귀

- [로그인 실행기](Session/bin/neuzot-session)는 일반 로그인에서 활성 프로필의 환경만 읽는다.
  `neuzot-profile use 이름`을 실행하면 다음 로그인 때 기존 설정을 보관하고 선택한 프로필을 적용한다.
  [스냅샷 범위](os/user/README.md#local-profiles)에 없는 xremap 규칙과 Mouse·PingDial 개인 설정은 그대로 남는다.
- 이전 RPM은 XDG 단축키를 다시 읽을 수 있다. 복귀 전에 `git -C ~/Config status --short -uall`로 변경을 확인하고
  필요한 파일만 로컬에 커밋한다. 구버전에서 수정한 파일은 재설치 후 새 개인 파일과 비교해 필요한 항목을 옮긴다.
  개인 파일을 그대로 두면 새 버전에서 다시 우선한다. `neuzot-ctl settings shortcuts --path`로 확인한다.
- 복원 시험은 `scratch=$(mktemp -d)`로 만든 빈 디렉터리에서 한다.
  `(umask 077 && git clone --no-local ~/Config "$scratch/Config")`를 실행하고
  `HOME="$scratch" XDG_CONFIG_HOME="$scratch/.config" neuzot-ctl settings shortcuts --path`로 복원본이 선택되는지 확인한다.
  배경화면 파일에는 이미지 경로만 들어 있다.
- 설치 직전에는 `type -a 명령`, `rpm -qf 절대경로`, `systemctl --user show -p FragmentPath -p ExecStart 유닛`으로
  어느 사본이 선택되는지 확인한다. 홈의 같은 이름 유닛·데스크톱 항목·D-Bus 정의가 우선할 수 있다.
  `rpm -qi 패키지`에서 설치 원본 커밋을 확인한다. 계정별 선택 기능과 로그인 정책은 별개다.
- 업데이트 후 실행 파일을 교체했다면 `pid=$(systemctl --user show -p MainPID --value neuzot-portal.service)`로 PID를 구한다.
  `stat -Lc '%d:%i' "/proc/$pid/exe" /usr/bin/neuzot-portal`로 장치 번호와 inode를 비교한다.
  다르면 실행 경로와 재시작 필요 여부를 확인한다. PID가 바뀌거나 접근할 수 없으면 미확인으로 남긴다.
