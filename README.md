# Neuzot에서 바꿀 곳 찾기

아래 표는 각 기능 저장소의 `main`을 가리킨다. 로컬 경로는 [상위 목록](.gitmodules)과
[OS 하위 목록](https://github.com/neuzot/neuzot-os/blob/main/.gitmodules)에서 확인한다.
비공개 저장소 읽기 권한이 있는 계정으로 상위 저장소에서 다음 명령을 실행하면
상위 커밋이 지정한 버전으로 [워크스페이스](Cargo.toml)를 빌드한다. 설치본은 바뀌지 않는다.

```sh
git submodule update --init --recursive
cargo build
```

파일 이력은 해당 저장소에서 조회한다. 예를 들어 `git -C Application/Memo log --follow -- src/lib.rs`로 메모 설정의 변경을 찾는다.
기능 저장소에 변경을 먼저 푸시한 뒤 상위 저장소에서 해당 경로의 커밋을 갱신한다.
`os/rpm`과 `os/user`는 `os`에서 먼저 갱신한 뒤 상위 저장소에 반영한다.

개별 RPM은 [빌드 명령](https://github.com/neuzot/neuzot-os/blob/main/scripts/build-rpm.py)에
패키지 이름을 넘긴다. 예를 들어 `os/scripts/build-rpm.py --rustup neuzot-portal`은 Portal과
빌드에 필요한 모듈만 사용한다. Fedora의 Rust 패키지를 쓰면 `--rustup`을 생략한다.
[Desktop](https://github.com/neuzot/neuzot-packages/blob/main/neuzot-desktop.spec)은 설치할 기능을 지정한다.
[이미지 패키지](https://github.com/neuzot/neuzot-packages/blob/main/neuzot-bootc.spec)는 Desktop과 이미지 뷰어, Fedora 패키지를 지정한다.

| 바꾸려는 것 | 먼저 볼 원본 | 연결 지점 |
|---|---|---|
| 로그인·시작·종료 | [Session/bin](https://github.com/neuzot/neuzot-session) | [세션 타깃과 사용자 유닛](https://github.com/neuzot/neuzot-os/tree/main/rootfs/usr/lib/systemd/user), [D-Bus](https://github.com/neuzot/neuzot-os/tree/main/rootfs/usr/share/dbus-1/services) |
| 창·포커스·모니터·입력 전달 | [Compositor](https://github.com/neuzot/neuzot-comp/tree/main/src) | [화면 캡처](https://github.com/neuzot/neuzot-screenshot/tree/main/bin), [통신 규격](https://github.com/neuzot/neuzot-proto/tree/main/src) |
| 마우스·측면 버튼·다이얼 | [호출 조건](https://github.com/neuzot/neuzot-bindings) · [장치](https://github.com/neuzot/neuzot-mouse) · [PingDial](https://github.com/neuzot/neuzot-pingdial/blob/main/README.md) | [텍스트 입력과 단축키](https://github.com/neuzot/neuzot-input), [D100H 장치](https://github.com/neuzot/neuzot-d100h) |
| 키보드·리매핑 | [명세와 키맵 경로](https://github.com/neuzot/neuzot-keyboard/blob/main/src/manifest.rs) · [기기 선택과 QMK·Vial](https://github.com/neuzot/neuzot-keyboard/blob/main/src/qmk_service.rs) · [VIA 장치](https://github.com/neuzot/neuzot-keyboard/blob/main/src/via_hid.rs) · [xremap](https://github.com/neuzot/neuzot-keyboard/blob/main/src/xremap.rs) | [설정 조회](https://github.com/neuzot/neuzot-keyboard/blob/main/src/settings.rs), [Drawer 경로 표시](https://github.com/neuzot/neuzot-drawer/blob/main/src/services/keyboard_mapping.rs), [입력기 미처리 키](https://github.com/neuzot/neuzot-input/blob/main/src/keyboard.rs) |
| 음량·밝기·미디어 | [장치별 오디오](https://github.com/neuzot/neuzot-device-controls/blob/main/src/audio.rs) · [조절 키](https://github.com/neuzot/neuzot-device-controls/blob/main/src/levels.rs) · [밝기](https://github.com/neuzot/neuzot-device-controls/blob/main/src/brightness.rs) · [재생](https://github.com/neuzot/neuzot-device-controls/blob/main/src/media.rs) | [상태 수집](https://github.com/neuzot/neuzot-store/blob/main/src/desktop.rs), [화면 표시](https://github.com/neuzot/neuzot-drawer/blob/main/src/osd.rs) |
| 한글 입력 | [두벌식 조합](https://github.com/neuzot/neuzot-input/blob/main/IME/src/lib.rs) · [입력 세션](https://github.com/neuzot/neuzot-input/blob/main/IME/src/session.rs) | [입력창 연동](https://github.com/neuzot/neuzot-input/blob/main/src/lib.rs) · [비공개 소켓용 Wayland 전송](https://github.com/neuzot/neuzot-input/blob/main/IME/src/wayland.rs) |
| 네트워크·블루투스·화면 모드 | [Wi-Fi](https://github.com/neuzot/neuzot-device-controls/blob/main/src/network.rs) · [Bluetooth](https://github.com/neuzot/neuzot-device-controls/blob/main/src/bluetooth.rs) · [화면 모드 조회](https://github.com/neuzot/neuzot-device-controls/blob/main/src/display.rs) · [해상도·주사율 적용](https://github.com/neuzot/neuzot-comp/blob/main/src/backend/drm.rs) | [Drawer 제어 요청](https://github.com/neuzot/neuzot-drawer/blob/main/src/services/control_backend.rs) · [컴포지터 명령](https://github.com/neuzot/neuzot-proto/blob/main/src/command.rs) |
| 번역 | [팝업](https://github.com/neuzot/neuzot-translate-popup/blob/main/README.md) · [팝업 설정](https://github.com/neuzot/neuzot-translate-popup/blob/main/Settings/src/lib.rs) · [텍스트 추출](https://github.com/neuzot/neuzot-text-extractor/blob/main/README.md) | [Drawer 편집 화면](https://github.com/neuzot/neuzot-drawer/blob/main/src/ui/translate_tab.rs), [언어·엔진 선택](https://github.com/neuzot/neuzot-translation/blob/main/src/policy.rs) · [용어집·이력](https://github.com/neuzot/neuzot-translation/blob/main/src/store.rs) |
| 메모 | [보기 설정·본문 폴더](https://github.com/neuzot/neuzot-memo/blob/main/src/lib.rs) · [실행과 조회](https://github.com/neuzot/neuzot-memo/blob/main/src/main.rs) | [Drawer 편집·본문 저장](https://github.com/neuzot/neuzot-drawer/blob/main/src/state/memo.rs), [문서 형식](https://github.com/neuzot/neuzot-formats) |
| 홈 화면·알림 | [Drawer](https://github.com/neuzot/neuzot-drawer) · [Notify](https://github.com/neuzot/neuzot-notify) · [Tray](https://github.com/neuzot/neuzot-tray) | [클립보드·데스크톱 상태](https://github.com/neuzot/neuzot-store) |
| 파일·이미지·배경화면 | [파일 연산](https://github.com/neuzot/neuzot-file-system) · [이미지 뷰어](https://github.com/neuzot/neuzot-image-viewer) · [배경화면 선택·테마](https://github.com/neuzot/neuzot-wallpaper) · [배경화면 표시·GIF 재생](https://github.com/neuzot/neuzot-comp/blob/main/src/wallpaper.rs) | [파일 선택 포털](https://github.com/neuzot/neuzot-portal), [그리기](https://github.com/neuzot/neuzot-ui) |
| Git 상태·변경 내역 | [상태 조회와 차이 비교](https://github.com/neuzot/neuzot-file-system/blob/main/src/git.rs) | [표시할 저장소 선택](https://github.com/neuzot/neuzot-drawer/blob/main/src/services/sidebar_status.rs) |
| 인증·권한·잠금 | [KeyHub](https://github.com/neuzot/neuzot-keyhub) · [Polkit](https://github.com/neuzot/neuzot-polkit) · [Lock](https://github.com/neuzot/neuzot-lock) | [통신 상대 확인](https://github.com/neuzot/neuzot-shell-common/blob/main/src/keyhub/credentials.rs) |
| 설치·업데이트·복구 | [RPM 명세](https://github.com/neuzot/neuzot-packages) · [설치 경로와 복구](https://github.com/neuzot/neuzot-user-tools/blob/main/README.md) | [OS 이미지](https://github.com/neuzot/neuzot-os/blob/main/README.md) · [릴리스 범위와 파일 묶음 검사](https://github.com/neuzot/neuzot-os/blob/main/scripts/release-preflight.py) |
| 개인 도구 | [가상 데스크톱 이동](https://github.com/neuzot/neuzot-user-tools/blob/main/bin/neuzot-ws-cycle) · [진단](https://github.com/neuzot/neuzot-user-tools/blob/main/bin/neuzot-doctor) · [가상 휠](https://github.com/neuzot/neuzot-user-tools/blob/main/bin/neuzot-wheel-daemon) | [홈 설치기](https://github.com/neuzot/neuzot-os/blob/main/scripts/install-user-session.py) · [가상 데스크톱 전환 처리](https://github.com/neuzot/neuzot-comp/blob/main/src/ipc.rs) |

## 설정과 설치본 구별하기

[neuzot-ctl](https://github.com/neuzot/neuzot-session/blob/main/neuzot-ctl)의 `settings --list`로 편집기와 설치 여부를 확인한다.
마우스·PingDial·번역 팝업은 Drawer와 터미널에서 같은 [편집기](https://github.com/neuzot/neuzot-config/blob/main/src/editor.rs)를 연다.

| Drawer | `neuzot-ctl settings` 다음 인자 | 정의와 기본값 | 개인 설정 |
|---|---|---|---|
| 시스템 → 포인터 → 마우스 버튼 | `mouse` | [mouse.json](https://github.com/neuzot/neuzot-bindings/blob/main/settings/mouse.json) | `~/Config/Input/Bindings/mouse.json` |
| 시스템 → 포인터 → PingDial 메뉴 | `pingdial` | [pingdial.json](https://github.com/neuzot/neuzot-pingdial/blob/main/settings/pingdial.json) | `~/Config/Application/PingDial/pingdial.json` |
| 번역 → 설정 → 커서 옆 팝업 | `popup` | [사용 여부·번역 옵션·크기](https://github.com/neuzot/neuzot-translate-popup/blob/main/settings/popup.json) · [빠른 조절과 저장](https://github.com/neuzot/neuzot-translate-popup/blob/main/Settings/src/lib.rs) | `~/Config/Application/TranslatePopup/popup.json` |
| 메모 → ⋯ | `memo` | [보기 모드·기호·툴바](https://github.com/neuzot/neuzot-memo/blob/main/src/lib.rs) | `~/Config/Application/Memo/memo.json` |
| 시스템 → 창·포인터 | `compositor` | [창 설정](https://github.com/neuzot/neuzot-comp/blob/main/Settings/src/lib.rs) · [기본값](https://github.com/neuzot/neuzot-proto/blob/main/src/lib.rs) | `~/Config/Compositor/comp.json` |
| 시스템 → 키보드 → 단축키 | `shortcuts` | [키 조합과 동작](https://github.com/neuzot/neuzot-input/blob/main/src/shortcuts.rs) | `~/Config/Input/Keyboard/keybinds.json` |
| 시스템 → 키보드 | `keyboard` | [키보드 명세와 상대 경로](https://github.com/neuzot/neuzot-keyboard/blob/main/src/manifest.rs) | `~/Config/Input/Keyboard/KBD/keyboards.json` |
| 시스템 → 키보드 → xremap | `keyboard --get xremap` | [규칙 순서](https://github.com/neuzot/neuzot-keyboard/blob/main/src/xremap.rs) · [선택 서비스](https://github.com/neuzot/neuzot-keyboard/blob/main/integration/neuzot-xremap.service) | `~/Config/Input/Keyboard/xremap/` |
| 시스템 → 언어·화면 표시 | `ui` | [Drawer 표시 설정](https://github.com/neuzot/neuzot-shell-common/blob/main/src/config/ui_config.rs) | `~/Config/Shell/Drawer/ui.json` |

```sh
neuzot-ctl settings --list
neuzot-ctl settings mouse --get open_px       # 다이얼 호출 거리
neuzot-ctl settings pingdial --get drawer.r   # Drawer에서 오른쪽으로 그었을 때의 명령
neuzot-ctl settings popup --get popup_enabled
neuzot-ctl settings memo --get mode
neuzot-ctl settings compositor --get gap_inner
neuzot-ctl settings shortcuts --get Super+q
neuzot-ctl settings keyboard --get keyboards
neuzot-ctl settings keyboard --get xremap
neuzot-ctl settings ui --get language
```

- [공용 설정 코드](https://github.com/neuzot/neuzot-config/blob/main/src/lib.rs)는 원본 경로에서 `settings/`를 빼고
  `/usr/share/neuzot` → `/etc/neuzot` → `~/Config` 순으로 키별 값을 합친다.
  조회 결과에서 `source`는 적용된 값의 출처, `user_path`는 저장할 개인 파일이다.
  [번역 팝업](https://github.com/neuzot/neuzot-translate-popup/blob/main/README.md#개인-설정)은 다음 번역부터 변경을 적용한다.
- 컴포지터는 키별로 설정을 합친다. 단축키는 명령이 섞이지 않도록 개인 → 호스트 → OS 순으로 파일 하나를 읽는다.
  `memo`, `keyboard`, `ui`의 명령줄 조회는 읽기 전용이다. 키보드는 새 위치에 `keyboards.json`이 있을 때만
  해당 디렉터리의 키맵과 레이아웃을 사용하며, 그전에는 `~/.local/src/KBD/`를 계속 쓴다.
- `keyboard --get keyboards.<id>`는 명세에 적은 키맵과 레이아웃의 경로를 보여 준다. 파일을 수정하면
  Drawer 키보드 탭의 ↻로 다시 읽는다. 펌웨어 적용은 기기별로 따로 한다. 선택한 기기는
  `~/.local/state/neuzot/kbd-active.json`에, VIA에서 읽은 사본은 같은 폴더의 `via-cache-<id>.json`에 남는다.
- xremap은 개인 규칙 디렉터리가 없을 때만 키보드 원본 경로를 따른다. [실행기](https://github.com/neuzot/neuzot-keyboard/blob/main/src/bin/neuzot-xremap.rs)와
  Drawer는 `common/xremap-*.yml`을 먼저, `apps/*.yml`을 다음에 파일명 순서로 읽는다.
  빈 개인 디렉터리는 이전 규칙을 비활성화한다. 파일 추가·삭제나 경로 변경은 다음 서비스 시작 때 적용된다.
  이관 시 개인 규칙만 복사하고 펌웨어와 실행 스크립트는 그대로 둔다. 홈에 이전 유닛이 있으면
  RPM 유닛보다 우선하므로 `systemctl --user show neuzot-xremap.service -p FragmentPath -p ExecStart`로 확인한다.
  이전 RPM으로 복귀할 때는 기존 사용자 유닛과 활성화 링크를 함께 복원한다.
- 새 개인 파일이 없으면 [기존 설정](https://github.com/neuzot/neuzot-config/blob/main/src/paths.rs)(기본 `~/.config/neuzot/`)을 읽는다.
  배경화면 선택은 `~/Config/Appearance/Wallpaper/current_wallpaper`에 저장한다.
- 메모 보기 설정은 Drawer가 시작할 때 읽고 화면에서 바꾸면 바로 저장한다.
  [본문과 첨부 파일을 저장할 폴더](https://github.com/neuzot/neuzot-memo/blob/main/src/lib.rs)는 `NEUZOT_MEMO_DIR`로 지정하며 기본값은 `~/.local/share/neuzot-memo/`다.
- 개인 도구는 [선택 RPM](https://github.com/neuzot/neuzot-user-tools/blob/main/README.md#build-component-rpms)으로 설치할 수 있다.
  [기존 홈 설치기](https://github.com/neuzot/neuzot-os/blob/main/scripts/install-user-session.py)의 `~/.local/bin/` 사본과 홈 유닛이 우선할 수 있다.
  설치본을 교체하면 가상 데스크톱 이동과 진단은 다음 실행부터, 가상 휠은 [사용자 서비스](https://github.com/neuzot/neuzot-user-tools/blob/main/systemd/neuzot-wheel.service)를 다시 시작할 때 반영된다.
  Drawer 상단의 공간 번호를 누르거나 `neuzot-ws-cycle next`를 실행하면 컴포지터가 다음 공간을 선택한다.

### 누가 언제 설정을 바꾸는가

아래의 `~/.config`, `~/.local/share`, `~/.local/state`는 XDG 기본 경로다.
RPM 교체와 복귀는 패키지 소유 파일에 적용된다. 홈 파일은 남아도 읽는 경로와 기본값은 버전마다 달라질 수 있다.

| 범위 | 수정 원본과 쓰는 주체 | 읽는 시점과 보존 범위 |
|---|---|---|
| OS 기본값·세션 | 개발자는 위 표의 기본값, [실행기](https://github.com/neuzot/neuzot-session), [유닛](https://github.com/neuzot/neuzot-os/tree/main/rootfs/usr/lib/systemd/user)을 수정하고 RPM으로 설치한다. 관리자는 `/etc/neuzot`과 `/etc/greetd/config.toml`을 관리한다. | 설치하면 `/usr`의 패키지 파일이 교체된다. 실행 중인 프로세스는 이전 버전을 유지할 수 있다. 세션 구성은 다음 시작 때 읽고 호스트별 변경은 별도로 보존한다. |
| 창·단축키 | Drawer와 `neuzot-ctl settings`가 위 표의 개인 파일에 저장한다. | [컴포지터](https://github.com/neuzot/neuzot-comp/blob/main/src/state.rs)가 변경을 감지하거나 `reload` 요청을 받으면 읽는다. 둘 다 프로필 전환 대상이다. |
| 테마 | Drawer의 사용자 색상은 `~/Config/Shell/Drawer/ui.json`, 모드·강조색은 [drawer.state](https://github.com/neuzot/neuzot-drawer/blob/main/src/services/drawer_persistence.rs)에 저장한다. | [Store](https://github.com/neuzot/neuzot-store/blob/main/src/desktop.rs)가 외관 변경을 구독자에게 알린다. 프로필은 UI 설정만 교체한다. `~/.local/state/neuzot/drawer.state`와 `~/.config/neuzot/colors.css`는 유지한다. |
| 마우스 | 포인터 편집기와 CLI가 위 표의 버튼·다이얼 파일을 따로 저장한다. | [Mouse](https://github.com/neuzot/neuzot-mouse/blob/main/src/main.rs)는 시작 시와 1초마다 버튼 설정을 읽는다. 두 파일 모두 프로필 밖에 있다. |
| [프로필](https://github.com/neuzot/neuzot-session/blob/main/neuzot-profile) | `neuzot-profile new`와 `save`가 `~/.config/neuzot/profiles/<이름>/`에 지정한 파일만 저장한다. [번역 팝업 설정](https://github.com/neuzot/neuzot-translate-popup/blob/main/Settings/src/lib.rs)은 사용 여부를 포함해 `translate_popup.json`에 담는다. | 일반 로그인은 활성 프로필 환경만 읽는다. `neuzot-profile use 이름`으로 예약하면 다음 로그인 때 전환 전 값을 저장하고 선택한 스냅샷을 개인 경로에 적용한다. xremap 규칙은 유지한다. |
| [KeyHub](https://github.com/neuzot/neuzot-keyhub/blob/main/README.md) | 제공자 선택은 Drawer·KeyHub가 `~/.config/neuzot/config.json`의 `ai.backend`와 같은 폴더의 `keyhub.json`의 `translation`에 저장한다. | 채팅·심층 번역을 시작할 때 선택을 읽는다. 선택과 인증 자료는 프로필에서 제외한다. 앱 키링과 개인 금고는 별도로 보존하며 설정 Git에 넣지 않는다. |
| 에이전트 | 사용자 공통 지침은 `~/.AI/COMMON.md`에서만 수정한다. 프로필별 안내 파일은 로컬 `~/.AI/README.md`에 정리한다. | 일반 프로필은 새 세션에서 안내를 읽는다. Vanilla는 별도로 격리한다. `~/.AI`는 Neuzot RPM·프로필·`~/Config` 복원 범위 밖이다. |

### 업데이트와 복귀

- 이전 RPM은 XDG 단축키를 다시 읽을 수 있다. 복귀 전에 `git -C ~/Config status --short -uall`로 변경을 확인하고
  필요한 파일만 로컬에 커밋한다. 구버전에서 수정한 파일은 재설치 후 새 개인 파일과 비교해 필요한 항목을 옮긴다.
  개인 파일을 그대로 두면 새 버전에서 다시 우선한다. `neuzot-ctl settings shortcuts --path`로 확인한다.
- 복원 시험은 `scratch=$(mktemp -d)`로 만든 빈 디렉터리에서 한다.
  `(umask 077 && git clone --no-local ~/Config "$scratch/Config")`를 실행하고
  `HOME="$scratch" XDG_CONFIG_HOME="$scratch/.config" neuzot-ctl settings shortcuts --path`로 복원본이 선택되는지 확인한다.
  배경화면 파일에는 이미지 경로만 들어 있다.

### 소스·설치본·실행본이 다를 때

Portal을 예로 든다. 조회 중에는 설정값, 환경 전체, 인증 정보, 명령 인자를 공유하지 않는다.

1. `type -a neuzot-portal`과 `rpm -qf /usr/bin/neuzot-portal`로 경로와 소유 패키지를 찾는다.
   `rpm -qif /usr/bin/neuzot-portal`의 `Source commit`을 확인한다. 패키지별로 기준 커밋이 다를 수 있다.
2. 상위 저장소에서 `git diff --submodule=log <커밋> HEAD -- Session/Portal Storage/FileSystem`으로 설치 후 변경을 확인한다.
   작업 중인 파일과 미추적 파일은 `git -C Session/Portal status -sb -uall`처럼 해당 저장소에서 확인한다.
   `rpm -Vf /usr/bin/neuzot-portal`은 소유 패키지의 기록과 디스크를 비교한다. 차이가 나면 먼저 관리자가 의도한 수정인지 확인한다.
3. `systemctl --user show neuzot-portal.service -p FragmentPath -p DropInPaths -p MainPID`로 실제 유닛과 PID를 확인한다.
   실행 경로는 해당 유닛의 `ExecStart`와 D-Bus 등록에서 확인한다. 같은 이름의 홈 파일이 우선할 수 있다.
4. 직접 실행되는 바이너리는 `stat -Lc '%d:%i' /proc/<PID>/exe /usr/bin/neuzot-portal`로 장치 번호와 inode를 비교한다.
   다르면 구버전이 남았거나 다른 경로로 시작했는지 살핀다. 스크립트와 `exec` 실행기는 최종 실행 파일을 확인한다.
   기준 커밋 누락, PID 변경, 접근 제한은 미확인으로 남긴다.

### 파일 목록과 기록 복구

[Drawer](https://github.com/neuzot/neuzot-drawer/blob/main/src/app/files.rs)와 [Portal](https://github.com/neuzot/neuzot-portal/blob/main/src/picker.rs)은 [공통 파일 연산](https://github.com/neuzot/neuzot-file-system/blob/main/src/lib.rs)으로 로컬 폴더를 직접 읽는다.
열린 폴더의 생성·이동·삭제 알림으로 목록을 갱신한다. 감시를 쓸 수 없으면 F5로 다시 읽는다.
Portal은 열기·저장 경로를 돌려주며 실제 저장은 요청한 앱이 한다. [Store](https://github.com/neuzot/neuzot-store/blob/main/src/main.rs)는 클립보드와 데스크톱 상태를 제공한다.

- 현재 기록은 `~/.local/state/neuzot/clipboard/`의 `state.json`과 `payloads/`가 한 세트다. 복구할 때는 쓰기가 멈춘 상태에서 두 항목을 함께 보존한다.
- 이관한 홈의 `~/.local/state/neuzot/rollback/`에는 구형 Store의 `store.db`와 이전 Drawer의 `clipboard_history.json`을 둔다.
  DB에는 스니펫과 경로·분류 기록이 있을 수 있다. 원본 파일은 별도로 보존한다. 두 기록 모두 현재 Store가 자동으로 가져오지 않는다.
- 복구할 때는 별도 빈 경로에서 작업한다. 쓰기 중인 DB는 SQLite 백업 기능으로 사본을 만든다.
  [이전 스키마](https://github.com/neuzot/neuzot/blob/ac9294e51fb4ce1c5010e06358608eb06b8f0297/apps/neuzot-store/src/db.rs)를 참고해 필요한 기록만 꺼낸다.
  구형 앱으로 열 때의 상대 위치는 각각 `$XDG_STATE_HOME/neuzot/store.db`와 `$XDG_DATA_HOME/neuzot/clipboard_history.json`이다.
  현재 기록과 대조하고 필요한 항목의 복구가 끝날 때까지 원본과 로그인 복구 사본을 보존한다.
