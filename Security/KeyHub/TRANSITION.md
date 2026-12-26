# oo7에서 키허브로 전환하고 복구하기

아래 명령은 **향후 명시적으로 전환할 때** 사용하는 운영 절차다. 코드 통합과 빌드만으로는 어느 단계도 실행되지 않는다. 기본 제공자와 현재 자격 증명은 그대로 유지된다.

개인 금고와 AI 키 관리는 시스템 키링 전환 없이 사용할 수 있다. [개인 금고 안내](README.md#개인-금고)를 참고한다. 아래 전환과 복귀는 개인 금고를 변경하지 않는다.

## 1. 준비 조건

- 같은 릴리스의 `neuzot-keyhub`, `neuzot-keyhub-prompt`, `neuzot-comp`, `neuzot-drawer`, `neuzot-mouse-popup`이 한 디렉터리에 일반 실행 파일로 설치돼 있어야 한다. RPM용 `/usr/bin`에서는 다섯 파일 모두 root 소유여야 한다. 기존 설치 경로인 `~/.local/bin`과 `/usr/local/bin`도 지원한다. 새 드로어와 팝업을 사용하려면 설치 후 새 세션에서 시작한다.
- Neuzot 세션, 사용자 systemd, D-Bus, XDG Desktop Portal, OpenSSL과 TPM2가 필요하다. 이관에는 `/usr/libexec/oo7-daemon`, `/usr/bin/dbus-daemon`과 사용자 관리자가 로드할 수 있는 기존 `oo7.keyring-encryption-password`가 필요하다. [systemd 자격 증명](https://systemd.io/CREDENTIALS/)과 [systemd-creds](https://www.freedesktop.org/software/systemd/man/latest/systemd-creds.html)를 참고한다.
- 데이터 기본 경로는 `~/.local/share`, 설정 기본 경로는 `~/.config`다. 절대 경로인 `XDG_DATA_HOME`과 `XDG_CONFIG_HOME`을 지정했다면 준비·적용·복구에 같은 경로를 쓴다. 이 버전은 사용자 유닛에 넣을 경로를 영문, 숫자, `/`, `.`, `-`, `_`로 제한한다.
- 기존 키링과 시스템 자격 증명의 복구 수단을 보관한다. 기존 키링에 쓰는 앱을 마치고 동기화가 끝났는지 확인한다. 전환 중에는 Secret Service와 포털에 잠시 연결할 수 없다. 공유 세션의 다른 앱에도 영향을 줄 수 있다.

## 2. 준비와 확인

```sh
neuzot-keyhub transition status
neuzot-keyhub transition prepare
neuzot-keyhub transition status
```

`status`는 전환 기록을 읽는다. `prepare`는 oo7이 현재 제공자인지 검사한다. 새 복구 암호를 두 번 입력한다. 강한 고유 암호를 선택해 별도로 보관한다. 입력은 12바이트 이상이며 터미널에 표시하지 않는다. 호스트와 TPM2에 묶어 암호화하고 다시 검증한 자격 증명만 `$XDG_CONFIG_HOME/credstore.encrypted/neuzot-keyhub.password`에 저장한다. 하드웨어 보호가 실패하면 중단한다.

[oo7 파일 형식](https://docs.rs/oo7/latest/oo7/file/index.html)에 맞는 암호화된 `$XDG_DATA_HOME/keyrings/v1/*.keyring` 파일을 복사한다. 임시 홈과 서비스 자동 실행이 없는 별도 D-Bus에서 배포판의 oo7이 복사본을 읽는다. 키허브가 암호화된 세션으로 영속 항목을 받아 라벨, 속성, MIME 형식, 시각, 기본 컬렉션과 값을 옮긴다. 원본의 항목 수, 이관한 값, 새 저장소를 다시 열 수 있는지 검사한다. 기존 사용자 버스에서 키를 요청하거나 평문 내보내기 파일을 만들지 않는다.

- `Prepared`가 확인될 때까지 적용하지 않는다. 이 단계에서는 oo7과 기존 포털 설정을 유지한다.
- 일시적인 `session` 컬렉션, OAuth 로그인 파일, 기존 `secrets.env` 등은 이관 대상에서 제외한다. 암호가 다르거나 잠긴 컬렉션, 알 수 없는 형식·파일, 손상된 데이터, 항목 수 불일치가 있으면 중단한다. 임의의 추가 별칭은 열거하지 못한다.
- 기존 키링과 Secret Service가 전혀 없는 새 설치만 `neuzot-keyhub transition prepare --empty`를 사용할 수 있다. 이관 실패를 우회하는 용도로 사용하지 않는다.
- oo7 원본 변경, 준비 중단 또는 기존 설정 변경으로 다시 준비해야 하면 oo7이 실행 중일 때 `neuzot-keyhub transition refresh --confirm`을 사용한다. 이전 암호화 파일은 `archive-*`에 보관한다. 중간에 끊겼으면 같은 명령을 재실행한다. 이전 키허브에서 추가한 데이터는 새 oo7 스냅샷에 병합되지 않는다.

## 3. 실제 전환

**서비스를 교체하기로 결정한 경우에만** 실행한다.

```sh
neuzot-keyhub transition activate --confirm
neuzot-keyhub transition status
```

기존 키링과 복사본을 전환 직전과 oo7 중지 직후에 대조한다. 확인이 끝나야 활성화 표식을 만들고 `neuzot-keyhub-secrets.service`를 시작한다. 기존 oo7 패키지·자격 증명·저장소는 유지한다. 사용자 유닛의 시작 조건으로 중복 실행을 방지한다. [포털 설정](https://flatpak.github.io/xdg-desktop-portal/docs/portals.conf.html)은 Neuzot의 Secret 항목만 바꾼다. 실행 중이던 XDG 포털을 재시작하고 새 버스 소유자와 Secret 인터페이스를 검사한다. 실패하면 이전 상태로 복구를 시도한다.

`Active`와 **키허브 → 앱 키링**의 잠금 상태를 확인한 뒤 필요한 앱을 다시 열어 로그인 유지, 기존 앱의 저장·갱신, 샌드박스 앱, 새 로그인 세션을 확인한다. 키를 화면이나 로그에 출력하지 않는다. AI 키 등록은 [키 관리](README.md#키-관리)를 참고한다.

## 4. 이전 구성으로 복귀

```sh
neuzot-keyhub transition rollback --confirm
neuzot-keyhub transition status
```

`Active`, `Switching`, `Restoring` 단계에서 쓸 수 있다. 전환 중 전원이 끊긴 경우에도 같은 명령을 쓴다. 키허브를 해제하고 관리하던 파일과 기존 포털 선택을 복원한다. 최초 제공자가 oo7이면 다시 시작해 소유자를 확인한다. 전환 전에 실행 중이던 포털도 복원한다. 다른 변경과 충돌하면 임의로 덮어쓰지 않는다. 변경분을 보관하고 충돌 파일을 전환 기록에 적힌 상태로 되돌린 후 재시도한다.

**복귀 시점 이후 oo7에는 전환 전의 데이터가 보인다.** 키허브에서 전환 후 저장·갱신한 항목은 키허브의 암호화 파일에만 남는다. 두 데이터베이스를 자동 병합하지 않는다. 기존 자격 증명과 암호화 백업은 검증이 끝날 때까지 보관한다.

호스트나 TPM 변경으로 키허브의 자동 잠금 해제만 실패하면 키허브 데몬이 중지된 상태에서 `neuzot-keyhub transition reseal --confirm`을 사용할 수 있다. 기존 복구 암호로 저장소를 열어 검증하고 새 호스트에 묶인 자격 증명을 만든다. 이전 암호화 자격 증명은 별도로 보관한다. 이 명령은 서비스 소유권이나 저장소 파일을 바꾸지 않는다. 복구 암호와 유효한 자동 잠금 해제 수단을 모두 잃으면 데이터를 복원할 수 없다.

## 보관 위치

`$XDG_DATA_HOME/neuzot/keyhub/`은 사용자 전용 디렉터리다.

| 파일 | 용도 |
|---|---|
| `vault` | 키허브 암호화 저장소 |
| `oo7-backup/` | 이관 당시의 암호화된 oo7 파일 |
| `transition.json` | 전환 단계, 변경 대상, 원래 포털 설정 |
| `enabled` | 검증한 전환의 활성화 표식 |
| `archive-*/` | 새로 준비하기 전의 암호화 파일 |
| `credential-*.encrypted` | 재설정 전의 암호화 자격 증명 |

전환이 관리하는 설정은 `$XDG_CONFIG_HOME/systemd/user/`의 키허브 유닛과 두 oo7 유닛의 `90-neuzot-keyhub.conf`, `$XDG_CONFIG_HOME/xdg-desktop-portal/neuzot-portals.conf`, `$XDG_DATA_HOME/dbus-1/services/`의 두 활성화 파일, `$XDG_DATA_HOME/xdg-desktop-portal/portals/neuzot-keyhub.portal`이다. 적용 중에만 `$XDG_RUNTIME_DIR/neuzot-keyhub-switching`을 사용한다.
