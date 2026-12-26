# 독립 알림과 OSD 전환

Desktop RPM과 OS 이미지는 복사 알림 유닛을 제공한다. 계정별 활성화와 Fcitx5 애드온 설치는 선택 사항이다. 실행 중인 이전 세션을 유지하려면 다음 로그인에 함께 적용한다. 새 프로세스는 같은 사용자 세션의 D-Bus, `WAYLAND_DISPLAY`, 절대 경로인 `XDG_RUNTIME_DIR`를 사용해야 한다.

## 배포 순서

1. 새 `neuzot-notify`를 먼저 시작한다. 실행 파일만 교체해도 기존 프로세스는 계속 옛 드로어에 토스트를 보낸다. `neuzot-notify dnd status`로 D-Bus 응답을 확인하고 `neuzot-notify osd copy`로 화면 위에 ✓가 한 번 나타나는지 확인한다. 이때 기존 드로어는 계속 자신의 IPC 요청을 처리할 수 있다.
2. 새 드로어로 전환한다. 이 버전은 자체 OSD를 그리지 않으므로 구형 알림 데몬과 조합하면 표시가 누락된다. 롤백할 때도 어댑터와 드로어를 먼저 되돌린다.
3. Fcitx5 개발 헤더가 있는 환경에서 이 디렉터리의 소스로 `c++ -fuse-ld=bfd -std=c++20 -shared -fPIC neuzotosd.cpp -o libneuzotosd.so $(pkg-config --cflags --libs Fcitx5Core)`를 실행한다. 기존 사용자 애드온과 같은 검색 경로에 `libneuzotosd.so` (`~/.local/lib/fcitx5/`)와 `neuzotosd.conf` (`~/.local/share/fcitx5/addon/`)를 설치한다. 기존 `toast` 애드온을 끄고 `neuzotosd`를 켠다. `~/.config/fcitx5/config`의 `[Behavior/DisabledAddons]` 목록이 비어 있으면 `0=toast`를 추가한다. 기존 항목이 있으면 이어지는 번호를 쓴다. Fcitx5 전역 설정의 `ShowInputMethodInformation`도 `False`로 바꿔 중복 표시를 막는다. 후보창, 조합, 키 매핑은 바꾸지 않는다. 포커스가 있는 입력 문맥에서 `keyboard-us` 계열과 `hangul` 또는 `colemakhangul` 사이의 실제 전환만 알린다.
4. 공용 설치로 전환할 때는 기존 홈 유닛을 검색 경로 밖에 보관하고 사용자 매니저에 다시 읽힌다. 복사 알림을 쓰던 계정은 `systemctl --user enable neuzot-clipboard-toast.service`로 다음 로그인부터 활성화한다. 홈 설치를 유지할 경우 [기존 설치기](../../../os/scripts/install-user-session.py)가 알림 실행 경로를 변환한다. 별도의 감시자를 추가하지 않는다. 기존 `wl-paste --watch`가 데이터 선택을 통지하면 표준 입력을 닫고 `neuzot-notify osd copy`로 ✓만 요청한다. 선택 해제는 무시한다. 클립보드 데이터는 전달·기록·저장하지 않는다. 기존 감시 방식과 마찬가지로 앱이 선택을 다시 등록하는 동작과 직접 복사를 구분하지 않는다.
5. 기존 음량 키의 `neuzot-drawer ipc volume up|down|mute|mic-mute` 호출은 유지한다. 밝기 키에는 `neuzot-drawer ipc brightness up`과 `neuzot-drawer ipc brightness down`을 연결할 수 있다. 외부 도구가 이미 장치를 조작하는 키에는 `volume show` 또는 `brightness show`만 연결한다. 장치 제어에는 `wpctl`, `brightnessctl`의 backlight 장치와 접근 권한, `timeout`이 필요하다.

## IPC와 표시

- 기존 드로어 스트림의 줄바꿈으로 끝나는 `toast TEXT`, `osd copy`, 음량 명령 및 별칭을 받는다. 새 `neuzot-drawer ipc`는 드로어 연결이 없거나 거절된 경우에만 토스트와 장치 요청을 직접 처리한다. 이 경우 드로어를 시작하지 않는다. 연결 후의 전송 실패나 표시 실패로 장치 조작을 반복하지 않는다.
- `neuzot-notify osd`는 표시 전용이다. `korean`, `english`, `copy`, `toast TEXT`, `volume N`, `muted N`, `brightness N`, `mic-live`, `mic-muted`, `volume-unknown`, `mic-unknown`, `brightness-unknown` 중 하나를 보낸다. 음량은 0–150, 밝기는 0–100의 정수다. `$XDG_RUNTIME_DIR/neuzot-notify.sock`에 줄바꿈 없는 UTF-8 데이터그램 하나를 보낸다. 최대 512바이트이며 성공은 소켓 전송까지 의미한다. 수신자가 없거나 큐가 가득 차면 나중에 재생하지 않는다.
- 표시 위치는 상단 가운데이며 키보드와 포인터 입력을 받지 않는다. OSD는 1.2초, 일반 토스트는 2.5초간 표시한다. 드로어와 복사 감시자의 확인이 겹치면 350ms 안에 들어온 ✓가 기존 확인이나 상세 토스트를 덮지 않는다. 그동안 가려진 알림은 시간이 남아 있어야 다시 보인다.
- `neuzot-notify history`에는 D-Bus 알림만 남는다. 방해금지 중에도 기록을 유지하고 긴급 알림은 표시한다. 만료 시간이 0인 알림도 배너는 5초 뒤에 사라지며 명시적으로 닫거나 교체할 수 있다.
