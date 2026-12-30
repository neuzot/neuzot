# Neuzot 기능 원본과 RPM 적용 경로

[#34](https://github.com/neuzot/neuzot/issues/34) · [배포 계획 #33](https://github.com/neuzot/neuzot/issues/33) · [아키텍처 기준](neuzot-clean-architecture.md)

기능을 고칠 때 아래 원본에서 시작한다. [워크스페이스](../Cargo.toml)의 멤버와 각 크레이트의 의존성이 빌드 범위를 결정한다. 예를 들어 `cargo tree --locked --workspace -i neuzot-file-system --depth 1`로 파일 시스템 라이브러리의 직접 소비자를 찾는다. 라이브러리 변경은 그 코드를 링크한 실행 파일을 다시 빌드해야 반영된다.

설치 경로와 의존성은 [RPM 명세](https://github.com/neuzot/neuzot-packages/tree/da25373891dcec2bc50b0235cb549ce6c93a9f72)의 `%install`, `%files`, `Requires`를 따른다. 아래 표의 각 패키지 이름은 해당 명세로 연결된다. 현재 33개 명세의 `Version`은 모두 `0.1.0`이며 숫자 `Release`와 원본 커밋은 패키지별로 확인한다. 예를 들어 `rpm -qf /usr/bin/neuzot-drawer`는 설치본, `neuzot-ctl status drawer`는 실행본과 교체 필요 여부를 보여 준다.

## 로그인에 필요한 패키지

[로그인 항목](https://github.com/neuzot/neuzot-os/blob/8897d23e26202d9384e1f30937ab2260af825728/rootfs/usr/share/wayland-sessions/neuzot.desktop)이 [neuzot-session](https://github.com/neuzot/neuzot-session/blob/bce6e73129a7764b99f1f3428b0d3afe1c32e551/neuzot-session)을 실행한다. 같은 디렉터리의 컴포지터가 준비되면 [neuzot-autostart](https://github.com/neuzot/neuzot-session/blob/bce6e73129a7764b99f1f3428b0d3afe1c32e551/neuzot-autostart)가 디스플레이 환경을 게시하고 [세션 타깃](https://github.com/neuzot/neuzot-os/blob/8897d23e26202d9384e1f30937ab2260af825728/rootfs/usr/lib/systemd/user/neuzot-session.target)을 시작한다. 로그인 시 시작하는 서비스는 각 RPM이 `neuzot-session.target.wants/`에 링크를 설치한다. `neuzot-settings`는 첫 요청에서 시작한다. 아래는 Fedora의 시스템 의존성을 제외하고 `neuzot-desktop`에서 필수 의존성을 따라간 7개다.

| 패키지 | 원본과 호출 경로 | 교체 후 적용 시점 |
|---|---|---|
| [neuzot-desktop](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-desktop.spec) | 세션과 Drawer를 요구하는 메타패키지. 나머지 화면·서비스는 권장 구성 | 패키지 설치·갱신 시 구성 선택 |
| [neuzot-session](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-session.spec) | [세션 스크립트](https://github.com/neuzot/neuzot-session/tree/bce6e73129a7764b99f1f3428b0d3afe1c32e551), 로그인 항목과 타깃 | 로그인 시 기동·프로필 적용. CLI는 다음 호출 |
| [neuzot-comp](https://github.com/neuzot/neuzot-packages/blob/da25373891dcec2bc50b0235cb549ce6c93a9f72/neuzot-comp.spec) | [컴포지터](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/src/main.rs)가 세션 수명과 배치를 맡는다. [설정 서비스](https://github.com/neuzot/neuzot-comp/blob/27abddd2274c34266ce3fd8087e730c9380565d7/Settings/Service/src/main.rs)와 D-Bus·systemd 활성화 파일도 포함한다. | 컴포지터는 다음 로그인, 설정 서비스는 다음 기동. 간격은 동작 중 재조회 |
| [neuzot-drawer](https://github.com/neuzot/neuzot-packages/blob/da25373891dcec2bc50b0235cb549ce6c93a9f72/neuzot-drawer.spec) | [사용자 서비스](https://github.com/neuzot/neuzot-os/blob/9d50543b2c584b2fdbb2c3aa8f397a0bfb911fdf/rootfs/usr/lib/systemd/user/neuzot-drawer.service)가 [Drawer](https://github.com/neuzot/neuzot-drawer/blob/61371d87ef044ab542d0a289db23a4f068436bfa/src/main.rs)를 기동한다. 창 간격 조작에 `neuzot-comp >= 0.1.0-3`이 필요하다. | 서비스 재기동 또는 다음 로그인 |
| [neuzot-filesystem](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-filesystem.spec) | 데이터·뷰·보조 명령·타깃 링크의 공용 디렉터리 소유 | 설치 즉시. 실행 프로세스 없음 |
| [neuzot-ai-worker](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-ai-worker.spec) | [채팅 클라이언트](https://github.com/neuzot/neuzot-drawer/blob/2ca32e4755b68a69d8880d92b7af6aa0cd2b052a/ai-chat/src/ipc.rs)가 [작업자](../Application/AiWorker/src/main.rs)를 실행 | 다음 작업자 기동 |
| [neuzot-translation-service](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-translation-service.spec) | Drawer·팝업이 [번역 서비스](../Application/Translation/src/main.rs)를 `org.neuzot.Translation`으로 호출 | 다음 D-Bus 기동 |

AI·번역 패키지가 필수로 설치돼도 로그인 때 두 프로세스를 모두 시작하지 않는다. 세션 타깃과 [서비스 재시작 처리](https://github.com/neuzot/neuzot-session/blob/bce6e73129a7764b99f1f3428b0d3afe1c32e551/neuzot-ctl)는 원본에 통합했다. 예전 RPM 패치를 적용한 타깃 및 CLI와 바이트가 일치한다. `restart all`은 설치된 기본 서비스만 대상으로 하며 유휴 잠금은 건드리지 않는다.

## 화면과 서비스

표에서 **세션**은 해당 RPM의 타깃 링크로 기동하는 사용자 서비스를 뜻한다. 새 실행 파일은 다음 서비스 기동이나 다음 로그인부터 사용한다. 선택 서비스는 설치와 사용자 활성화를 구분한다.

| 패키지 | 원본과 호출 경로 | 적용 단위와 시점 |
|---|---|---|
| [neuzot-store](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-store.spec) | [Store](https://github.com/neuzot/neuzot-store/tree/74c0b8d16cb463fd9f61e21f8e914a5caff73ff0/src) · `org.neuzot.Store`, `org.neuzot.Clipboard` | 세션 또는 D-Bus 기동 |
| [neuzot-portal](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-portal.spec) | [Portal](https://github.com/neuzot/neuzot-portal/tree/10b3f0750b255f53a558584c431d1fe60b20f11b/src) · XDG 포털의 Neuzot 백엔드 | 세션 또는 D-Bus 기동. 포털 선택 설정은 다음 세션 |
| [neuzot-notify](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-notify.spec) | [알림](https://github.com/neuzot/neuzot-notify/tree/5c0e6c6873d75e62dc30fed4a92044740cde6eb7/src)과 클립보드 토스트 유닛 | 세션. 토스트는 별도 활성화 |
| [neuzot-polkit](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-polkit.spec) | [인증 에이전트](https://github.com/neuzot/neuzot-polkit/tree/fd122d344622fbdc50357289c5e0a820020824e4/src) | 세션 |
| [neuzot-tray](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-tray.spec) | [트레이](https://github.com/neuzot/neuzot-tray/tree/dd0069bb2670fbda47a91e9b180a19d305e3b38f/src) | 세션 |
| [neuzot-wallpaper](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-wallpaper.spec) | [배경 스크립트](https://github.com/neuzot/neuzot-wallpaper/blob/26d45fa52d543bb7bf1a25cd51cb9be2a605209a/bin/neuzot-wallpaper)와 [테마 도구](https://github.com/neuzot/neuzot-wallpaper/tree/26d45fa52d543bb7bf1a25cd51cb9be2a605209a/libexec) | 세션 또는 다음 명령. Rust 재빌드 없이 교체 |
| [neuzot-lock](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-lock.spec) | [잠금](https://github.com/neuzot/neuzot-lock/tree/4d05f752189235a8e4c665cb058d150b9608b59a/src) · `neuzot-ctl lock`, `neuzot-idle.service` | 다음 명령·유휴 서비스 기동. bootc 이미지에서 활성화 |
| [neuzot-keyhub](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-keyhub.spec) | [KeyHub](https://github.com/neuzot/neuzot-keyhub/tree/31e961d94dec68e9df76b5de1d43715fec6ce32c) · `neuzot-keyhub`와 승인 창 `neuzot-keyhub-prompt` | 두 실행 파일을 함께 교체. 사용자 선택에 따라 기동 |
| [neuzot-explorer](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-explorer.spec) | Drawer·뷰 호스트 → [앱·파일 서비스](../Application/Explorer/Service/src) · `org.neuzot.Explorer` | 다음 D-Bus 기동 |
| [neuzot-view-host](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-view-host.spec) | [독립 창 호스트](../Shared/ViewHost/src/window.rs) · `neuzot-view`가 등록된 뷰 호출 | 다음 창 실행 |
| [neuzot-memo](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-memo.spec) | [메모 실행기](https://github.com/neuzot/neuzot-memo/blob/cf77b146ca8dbfb54fa0802e529a792870ca55b1/Service/src/main.rs) → Drawer 탭 또는 설정 조회 | 다음 실행. Drawer에 포함된 대체 서비스 변경은 Drawer도 재빌드 |
| [neuzot-terminal](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-terminal.spec) | [Drawer 클라이언트](https://github.com/neuzot/neuzot-drawer/blob/2ca32e4755b68a69d8880d92b7af6aa0cd2b052a/src/services/term_pty/session.rs) → [터미널 서비스](../Application/Terminal/src) | 다음 서비스 기동. 기존 PTY에 다시 붙으면 이전 서비스 유지 |
| [neuzot-image-viewer](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-image-viewer.spec) | [이미지 뷰어](https://github.com/neuzot/neuzot-image-viewer/blob/c6956e874ce892436746815cace3d71c37d0676a/Cargo.toml) · 데스크톱 항목 또는 명령 | 다음 실행. 개별 RPM 교체 가능하며 공용 UI 변경 시 뷰어 재빌드 |
| [neuzot-translate-popup](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-translate-popup.spec) | [팝업](https://github.com/neuzot/neuzot-translate-popup/blob/27907064f547800650ffa1d8da409f467667b38c/src/main.rs) · `neuzot-mouse-popup` → 번역 서비스 | 다음 프로세스 기동. 사용 여부는 다음 번역 요청 |
| [neuzot-text-extractor](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-text-extractor.spec) | [텍스트 추출](https://github.com/neuzot/neuzot-text-extractor/tree/c27c42b3be94b2af758fd1ea3b049bdc855551f0) · `neuzot-extract`, `neuzot-native-host`, `neuzot-extractord` | 다음 호출 또는 선택한 추출 서비스 기동 |
| [neuzot-screenshot](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-screenshot.spec) | [캡처 명령](https://github.com/neuzot/neuzot-screenshot/blob/9ee915743a837739b0a5a33a225614b4acd7b796/bin/neuzot-screenshot) → grim·slurp, 확대 모드는 Drawer | 다음 호출 |

## 입력 장치, 개인 도구와 배포 구성

| 패키지 | 원본과 호출 경로 | 적용 단위와 시점 |
|---|---|---|
| [neuzot-mouse](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-mouse.spec) | [마우스](https://github.com/neuzot/neuzot-mouse/tree/c8f19030a0afc2f4ca9e33a3f816a35e7c03bb57) · `neuzot-mouse`, `neuzot-mouse-settings`, [기본값](https://github.com/neuzot/neuzot-bindings/blob/04d39d91121ec0891d77304660270e51709fb22c/settings/mouse.json) | 다음 서비스·편집기 기동. PingDial은 분리된 프로젝트 |
| [neuzot-keyboard](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-keyboard.spec) | [선택형 xremap 실행기](https://github.com/neuzot/neuzot-keyboard/blob/74e53a4bd995a2b67e1dcb2ab27d2cef274dc81c/Service/src/main.rs) · `neuzot-xremap.service` | 서비스 시작 시 규칙 선택. 펌웨어와 사용자 xremap은 별도 |
| [neuzot-d100h](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-d100h.spec) | [장치 명령](https://github.com/neuzot/neuzot-d100h/blob/7e4cb59d5083e696b4e37113c244d107de45f251/neuzot-d100h) · 상태 확인과 MPRIS 제어 | 다음 호출. 예제 규칙은 문서로만 설치 |
| [neuzot-wheel](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-wheel.spec) | [가상 휠](https://github.com/neuzot/neuzot-user-tools/blob/26ae22e2be5a040a16883520fde9d70c5fb0c35a/bin/neuzot-wheel-daemon)과 `wheel-emit` | 선택 서비스 기동·다음 호출 |
| [neuzot-ws-cycle](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-ws-cycle.spec) | [개인 단축키용 명령](https://github.com/neuzot/neuzot-user-tools/blob/26ae22e2be5a040a16883520fde9d70c5fb0c35a/bin/neuzot-ws-cycle) → 컴포지터 | 다음 호출 |
| [neuzot-doctor](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-doctor.spec) | [진단 명령](https://github.com/neuzot/neuzot-user-tools/blob/26ae22e2be5a040a16883520fde9d70c5fb0c35a/bin/neuzot-doctor)과 데스크톱 항목 | 다음 호출 |
| [neuzot-bootc](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-bootc.spec) | [이미지 빌드](https://github.com/neuzot/neuzot-os/blob/8897d23e26202d9384e1f30937ab2260af825728/Containerfile)가 Desktop·잠금과 Fedora 의존성을 선택하는 메타패키지 | 이미지 조립 후 해당 이미지로 부팅 |
| [neuzot-desktop-devel](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-desktop-devel.spec) | 릴리스 도구와 IME 소스를 묶는 개발 메타패키지 | 설치·갱신 시 구성 선택 |
| [neuzot-release-tools](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-release-tools.spec) | [사전 검사](https://github.com/neuzot/neuzot-os/blob/8897d23e26202d9384e1f30937ab2260af825728/scripts/release-preflight.py) · `neuzot-release-preflight` | 다음 개발자 호출 |
| [neuzot-ime-devel](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-ime-devel.spec) | [한글 입력 라이브러리](https://github.com/neuzot/neuzot-input/tree/addc5b9e4818069f949afda22e20ddbc1f63c716/IME) 개발 소스 | 소비 프로그램을 다시 빌드한 뒤 적용 |

각 RPM은 명세의 버전 제약과 공개 계약이 맞으면 개별 교체할 수 있다. 세션·컴포지터·Drawer·포털 사이의 실행 인자, 활성화 방식 또는 IPC가 함께 바뀌면 호환되는 릴리스로 묶어 갱신한다. 특히 기존 터미널과 Drawer 조합은 [Drawer의 충돌 버전](https://github.com/neuzot/neuzot-packages/blob/a36f0a18e8d897586771db57a7d4fd4b6797db3b/neuzot-drawer.spec)을 확인한다.

## 설정과 동작을 추적하는 예

[neuzot-ctl settings --list](https://github.com/neuzot/neuzot-session/blob/bce6e73129a7764b99f1f3428b0d3afe1c32e551/neuzot-ctl)에서 설치된 편집기를 확인한다. 아래 CLI 열은 `neuzot-ctl` 뒤에 붙는 인자다. [프로필](https://github.com/neuzot/neuzot-session/blob/bce6e73129a7764b99f1f3428b0d3afe1c32e551/neuzot-profile)은 `use`로 예약하고 다음 로그인에서 컴포지터를 시작하기 전에 복원한다.

| 변경 | 정의·저장과 호출 | 프로필과 반영 |
|---|---|---|
| 번역 팝업 | [정의](https://github.com/neuzot/neuzot-translate-popup/blob/27907064f547800650ffa1d8da409f467667b38c/settings/popup.json)와 [쓰기](https://github.com/neuzot/neuzot-translate-popup/blob/27907064f547800650ffa1d8da409f467667b38c/Settings/src/edit.rs)를 [Drawer](https://github.com/neuzot/neuzot-drawer/blob/2ca32e4755b68a69d8880d92b7af6aa0cd2b052a/src/app/effects.rs)와 `settings popup`이 공유한다. [설정 해석](https://github.com/neuzot/neuzot-translate-popup/blob/27907064f547800650ffa1d8da409f467667b38c/Settings/src/lib.rs)은 `Application/TranslatePopup/popup.json`을 설치·호스트·개인 순서로 처리한다. | `translate_popup.json`에 개인값만 저장한다. 구형 `mouse.json`에서는 스위치만 가져오고 `null`은 상속이다. 팝업 도구가 없으면 해당 파일은 보존한다. |
| 메모 | [Drawer 탭](https://github.com/neuzot/neuzot-drawer/blob/2ca32e4755b68a69d8880d92b7af6aa0cd2b052a/src/state/memo.rs) → [메모 서비스](https://github.com/neuzot/neuzot-memo/blob/cf77b146ca8dbfb54fa0802e529a792870ca55b1/src/ipc.rs)가 목록 조회 때 보기 설정을 읽고 변경 시 [저장](https://github.com/neuzot/neuzot-memo/blob/cf77b146ca8dbfb54fa0802e529a792870ca55b1/src/lib.rs)한다. `settings memo`의 설정 조회는 읽기 전용이다. | `~/Config/Application/Memo/memo.json`과 [본문·첨부 경로](https://github.com/neuzot/neuzot-memo/blob/cf77b146ca8dbfb54fa0802e529a792870ca55b1/Protocol/src/lib.rs)는 프로필 밖에 있다. |
| 키보드 | [Drawer와 `settings keyboard`](https://github.com/neuzot/neuzot-drawer/blob/2ca32e4755b68a69d8880d92b7af6aa0cd2b052a/src/services/keyboard_mapping.rs)가 [장치 명세](https://github.com/neuzot/neuzot-keyboard/blob/74e53a4bd995a2b67e1dcb2ab27d2cef274dc81c/src/manifest.rs)와 [규칙 선택](https://github.com/neuzot/neuzot-keyboard/blob/74e53a4bd995a2b67e1dcb2ab27d2cef274dc81c/src/xremap.rs)을 공유한다. 모양은 [UI 설정](../Appearance/Settings/src/lib.rs), 단축키는 [입력 설정](https://github.com/neuzot/neuzot-input/blob/addc5b9e4818069f949afda22e20ddbc1f63c716/src/shortcuts.rs)이 소유한다. | `ui.json`과 `keybinds.json`만 해당한다. 기기 명세는 다시 조회하고 xremap 규칙과 펌웨어는 별도 관리한다. |
| 작업공간 | [Drawer](https://github.com/neuzot/neuzot-drawer/blob/2ca32e4755b68a69d8880d92b7af6aa0cd2b052a/src/app/effects.rs) → [공통 IPC](https://github.com/neuzot/neuzot-shell-common/blob/267c31c08f036ef8089501f2d7c2f8cc564829c4/src/comp_ipc.rs)와 `comp ws next`가 [컴포지터](https://github.com/neuzot/neuzot-comp/blob/0b09ba765f2809bc5404ad6177d2beeeb803627b/src/ipc.rs)에 상대 이동을 요청한다. | 요청 시 목적지를 계산한다. 현재 공간은 프로필에 저장하지 않는다. 창 간격은 [설정 IPC](settings-ipc.md)에서 저장값과 적용값을 구분한다. |
| 폴더 변경 | [파일 감시](https://github.com/neuzot/neuzot-file-system/blob/57e946f2d5f1416ffb0fdeec6b5cef324fa9580c/src/watch.rs)를 [Explorer](../Application/Explorer/src/files/watch.rs)와 [Portal](https://github.com/neuzot/neuzot-portal/blob/10b3f0750b255f53a558584c431d1fe60b20f11b/src/picker.rs)이 사용한다. Drawer는 Explorer의 알림을 구독한다. | 열린 폴더 변경 시 갱신한다. 설정 CLI와 프로필 대상이 아니다. |

프로필에는 배경 선택 `current_wallpaper`도 포함된다. [홈 설치기](https://github.com/neuzot/neuzot-os/blob/8897d23e26202d9384e1f30937ab2260af825728/scripts/install-user-session.py)와 [개인 세션 타깃](https://github.com/neuzot/neuzot-user-tools/blob/26ae22e2be5a040a16883520fde9d70c5fb0c35a/systemd/neuzot-session.target)은 기존 사용자 설치를 위한 별도 경로다. 새 계정의 RPM 세션은 이 경로를 호출하지 않는다. 기존 홈의 유닛은 시스템 유닛에 우선할 수 있어 `systemctl --user cat neuzot-session.target`으로 출처를 확인한다. 개인 명세가 없을 때의 `~/.local/src/KBD` 조회와 선택 서비스의 `~/.local/bin/xremap` 실행은 로그인 조건이 아니다.

## 확인 범위

[#34](https://github.com/neuzot/neuzot/issues/34) 당시 33개 명세의 설치 단계를 임시 경로에 전개해 파일 소유 규칙과 대조했다. Rust 실행 파일은 Cargo의 대상 이름으로 대체했다. 개발용 `neuzot-arch-check`를 제외한 24개 실행 대상이 포함됐고 설치 경로의 중복·누락은 없었다. 이후 #44에서 `neuzot-comp`에 설정 실행 파일을 추가해 Cargo의 운영 실행 대상은 25개가 됐다. 실제 Fedora 신규 계정 로그인과 설치·갱신·복귀는 [배포 검증 #37](https://github.com/neuzot/neuzot/issues/37)에 남긴다.
