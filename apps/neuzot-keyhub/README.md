# 느좃키허브

드로어의 **시스템 → 키허브**에서 Gemini, AGY, Claude, Codex의 설치 상태를 보고 채팅과 심층 번역에 쓸 도구를 따로 고른다. 드로어 번역 탭과 마우스 팝업은 심층 번역 설정을 공유한다.

**기본값은 현재 키링 유지다.** 빌드, 바이너리 설치, 드로어 열기, 설정 변경은 키링 소유권을 바꾸지 않는다. 전환 명령과 복구 방법은 [전환 안내](TRANSITION.md)에 있다.

## 사용자 동작

- **로그인**은 Kitty에서 제공자의 CLI 인증을 시작한다. Codex는 `codex login`을 실행한다. 설치 표시는 로그인 성공 여부와 별개다.
- **키 추가**, **키 변경**, **삭제**는 개인 금고를 열면 표시된다. 기존 키허브 시스템 키링에 AI 키를 보관하던 경우에는 개인 금고를 만들기 전까지 해당 키링을 사용한다. 입력은 별도 가림 창에서 받는다. 삭제에는 확인이 필요하다. CLI를 제거한 뒤에도 등록한 키는 삭제할 수 있다.
- **새로고침**은 설치 상태와 키 등록 여부를 다시 읽는다. 키링이 잠기면 **잠금 해제**로 복구 암호를 입력한다. 잠긴 동안 등록 목록은 표시하지 않는다.
- 활성화한 키링에서 등록한 키를 가져오지 못하면 실행을 중단한다. 키를 등록하지 않은 제공자는 기존 CLI 로그인과 기존 환경 설정을 계속 사용한다. 개인 설정 파일을 자동으로 읽어 이관하거나 삭제하지 않는다.
- 채팅은 `$XDG_CONFIG_HOME/rice-shell/config.json`의 `ai.backend`, 심층 번역은 같은 디렉터리의 `keyhub.json`에 `translation`으로 저장한다. 첫 분리 전에는 같은 설정을 따른다. 채팅 기본값을 처음 변경할 때 이전 심층 번역 선택을 보존한다.

## 개인 금고

잠금을 해제한 다음 **시스템 → 키허브 → 개인 금고 → 금고 암호 변경**을 누른다. 터미널에서는 `neuzot-keyhub vault change-passphrase`로 같은 창을 연다. 현재 암호를 한 번, 새 암호를 두 번 입력한다. 저장한 값과 이전 비밀번호의 보관 기한은 유지된다. 변경 전에 만든 백업에는 당시 암호가 필요하다. 암호를 잊었을 때 초기화하는 기능은 없다.

1. **시스템 → 키허브 → 개인 금고**에서 금고를 만들고 고유한 암호를 두 번 입력한다. 한글과 공백 문자는 쓸 수 없으며 최대 4096바이트다. 이 암호를 잃으면 백업도 열 수 없다. 기존 키허브 앱 키링에 AI 키가 있으면 잠금을 풀고 **기존 AI 키를 복사해 금고 만들기**를 선택한다. 원본은 보존한다.
2. **비밀번호 추가** 또는 **토큰 추가**에서 이름, 계정, 사이트, 값을 입력한다. 같은 종류에서 이름·계정·사이트가 모두 같은 항목은 중복으로 만들 수 없다. 개인 항목은 표준 Secret Service와 앱 키링 검색에 노출되지 않는다.
3. 사이트에서 변경이 성공한 다음 해당 항목의 **변경**을 눌러 새 비밀번호를 저장한다. 사이트의 비밀번호는 키허브가 바꾸거나 변경 성공을 자동 감지하지 않는다. 이전 값의 보관 기간은 매번 1~365일로 지정하며 기본은 7일이다. **0일은 해당 항목의 모든 이전 비밀번호를 즉시 지운다.** 토큰과 AI 키에는 이력이 없다.
4. **보기**와 **이전 값 보기**는 금고 암호를 다시 확인한 뒤 가려진 값으로 연다. 로그인에 이전 값을 자동으로 쓰지 않는다. 드로어에는 값이 전달되지 않는다. 삭제 시 이력도 함께 삭제한다.
5. 이전 값은 각각의 만료 시각부터 조회할 수 없다. 금고가 열려 있을 때는 다음 만료 시각에 정리하고, 잠겨 있을 때는 다음에 열 때 목록을 표시하기 전에 정리한다. 이미 만든 백업에는 이전 값이 남을 수 있다.

개인 금고는 `$XDG_DATA_HOME/neuzot/keyhub-personal/vault`에 저장된다. 앱 키링 전환과 복구는 이 파일을 건드리지 않는다. 개인 금고를 구성한 이후에는 잠금·손상 시 다른 키링으로 우회하지 않는다. 화면 잠금 또는 절전 시 열린 금고를 잠근다. 잠금을 해제한 후 금고를 다시 열어야 한다.

```sh
neuzot-keyhub vault status
neuzot-keyhub vault create
neuzot-keyhub vault lock
neuzot-keyhub vault unlock
neuzot-keyhub vault backup /absolute/path/to/new-backup
neuzot-keyhub vault restore /absolute/path/to/new-backup
```

백업은 새 파일로만 만들며, 복원은 개인 금고가 없는 프로필에서만 가능하다. 복원 시 원래 금고 암호로 검증한다. 기존 파일은 덮어쓰지 않는다. `--stdin`을 명시하면 보호된 입력 스트림을 사용할 수 있다. 비밀번호 수정 시에는 `api personal edit ID:REV --stdin --keep-days 7`처럼 보관 기간을 명시한다. 값은 인자로 넘기지 않는다.

## 앱 키링과 브라우저

- **앱 키링**은 키허브로 전환하여 잠금을 푼 경우 앱이 저장한 항목의 이름을 읽기 전용으로 보여 준다. 일반 앱의 로그인 항목은 개인 금고에서 편집할 수 없다. 앱의 잠금 해제 요청은 알림으로 안내한다.
- **앱 키링 → 브라우저 설정**은 키링 전환 없이 사용할 수 있다. 설치된 브라우저의 **저장된 계정** 또는 **쿠키·사이트 데이터** 설정으로 이동한다. Firefox에서는 개인 정보 및 보안 화면에서 사이트 데이터를 관리한다. 사용하는 프로필을 확인하고 변경한다. 사이트 데이터를 지우면 로그아웃될 수 있다. 브라우저의 계정과 로그인 토큰을 키링으로 가져오지 않는다.

## 키 관리

개인 금고 또는 기존 키허브 앱 키링을 구성하면 아래 명령을 사용할 수 있다. `api status`는 등록한 제공자 ID와 잠금 상태만 반환한다.

```sh
neuzot-keyhub api status
neuzot-keyhub api set codex
neuzot-keyhub api delete codex
neuzot-keyhub api unlock
```

자동화에서는 보호된 입력 스트림을 `api set <id> --stdin`에 연결한다. 터미널 입력, 빈 값, 공백, 여러 줄과 4096바이트 초과 값은 거부한다. 명령행 인자, 셸 기록, 설정 파일에 키를 쓰지 않는다. `api delete <id> --yes`는 대화상자를 생략한다. 키 원문을 출력하는 명령은 제공하지 않는다.

| 제공자 | ID | 실행할 때 전달하는 환경 변수 |
|---|---|---|
| [Gemini CLI](https://google-gemini.github.io/gemini-cli/docs/get-started/authentication.html) | `gemini` | `GEMINI_API_KEY` |
| [Antigravity CLI](https://antigravity.google/docs/cli/install) | `agy` | `GEMINI_API_KEY`와 Gemini 제공자 설정 |
| [Claude Code](https://code.claude.com/docs/en/authentication) | `claude` | `ANTHROPIC_API_KEY` |
| [Codex exec](https://developers.openai.com/codex/noninteractive/) | `codex` | `CODEX_API_KEY` |

키 전달은 채팅과 심층 번역의 내장 CLI 실행 경로에 한정한다. Gemini와 AGY는 기존 OAuth 프로필과 분리한 `$XDG_DATA_HOME/rice-shell/<id>-api-home`을 사용한다. API 키 사용은 제공자 요금이 발생할 수 있고, CLI 버전과 계정 설정에 따라 추가 승인이 필요할 수 있다. 기존 OAuth 토큰과 CLI 설정은 각 도구에서 관리한다.

## 프로세스와 신뢰 범위

- `neuzot-keyhub serve`는 설정 전용 서비스다. 기본 소켓은 `$XDG_RUNTIME_DIR/neuzot-keyhub.sock`이고 60초간 요청이 없으면 종료한다. 이 소켓으로 키를 전송하지 않는다. 테스트에서는 `NEUZOT_KEYHUB_SOCKET`을 사용자 소유 디렉터리의 절대 경로로 지정할 수 있다.
- `neuzot-keyhub personal-service`는 개인 금고를 열 때만 시작한다. `org.neuzot.KeyHub.Personal`에서 별도로 동작한다. `neuzot-keyhub-prompt`는 사용자 요청에 따라 여는 일반 Wayland 창이다. 부모 프로세스와 익명 소켓으로 한 번 통신한다.
- `neuzot-keyhub secrets`는 별도 장기 실행 서비스다. [Secret Service](https://specifications.freedesktop.org/secret-service/latest/)의 서비스, 컬렉션, 항목, 세션, 프롬프트와 [Secret 포털](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.impl.portal.Secret.html)을 제공한다. 다른 서비스의 이름을 강제로 가져오거나 대기열에 등록하지 않는다.
- `login`과 사용자가 만든 컬렉션은 영속 저장한다. `session`은 메모리에만 유지한다. 잠금은 저장소 전체에 적용한다. 잠긴 상태에서도 일반 키링 검색용 메타데이터는 보일 수 있으므로 라벨이나 속성에 비밀값을 넣지 않는다. 세션의 소유자는 요청한 D-Bus 연결이다. 호환을 위해 [표준 DH 전송 방식](https://specifications.freedesktop.org/secret-service/latest/ch07s03.html)과 `plain`을 지원한다. 일반 데스크톱 앱은 잠금 해제된 표준 키링에 접근할 수 있다.
- 포털은 데스크톱 포털의 고유 버스 소유자만 호출할 수 있다. [oo7의 앱별 토큰 형식](https://github.com/linux-credentials/oo7/blob/0.7.3/portal/src/main.rs)을 유지한다. 앱 ID가 비어 있거나 같은 ID의 항목이 여럿이면 거부한다. 이관한 토큰은 64바이트 바이너리 형식을 검사한다.
- AI 키는 표준 검색과 분리한다. `org.neuzot.KeyHub1`은 호출자의 프로세스와 설치 파일을 확인하며, 연결된 Unix 소켓의 파일 디스크립터로 값을 전달한다. 같은 디렉터리의 키허브만 등록·삭제할 수 있고 드로어와 마우스 팝업만 실행용 키를 요청할 수 있다.
- 같은 계정의 모든 프로세스에 대한 완전한 격리를 제공하지 않는다. 사용자 설치 경로, CLI와 그 하위 프로세스를 신뢰해야 한다. 실행 중에는 해당 프로세스의 환경에 키가 존재한다. 표준 출력과 오류에서 원문을 가리지만 CLI가 자체 파일에 기록하거나 변환해 출력하는 정보까지 통제할 수는 없다.
- 저장소는 임의 salt와 scrypt(`N=131072, r=8, p=1`)로 키를 유도하고 각 값과 전체 파일을 AES-256-GCM으로 암호화한다. 매번 새 nonce를 생성한다. [OWASP 암호 저장 안내](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html)와 [암호화 저장 안내](https://cheatsheetseries.owasp.org/cheatsheets/Cryptographic_Storage_Cheat_Sheet.html)를 참고한다. 파일에는 단일 쓰기 잠금, 교체 전 원본 확인, 임시 파일 동기화와 원자적 교체를 적용한다. 항목은 최대 1 MiB, 영속 파일은 최대 64 MiB, 세션 데이터는 최대 8 MiB다.

## 격리 검증

저장소 루트에서 `tools/lab run neuzot-keyhub neuzot-shell-common neuzot-drawer neuzot-mouse neuzot-comp keyhub-gui services os --goal "Verify KeyHub"`를 사용한다. 테스트는 가짜 키, 임시 홈과 사설 버스를 쓴다. oo7 호환 검사는 설치된 `/usr/libexec/oo7-daemon`을 사용한다. 사용자 서비스 전환은 모의 관리자로 검사하고 생성한 유닛은 `systemd-analyze`로 오프라인 검증한다. 실제 사용자 세션, TPM, 유료 API에 대한 검증은 별도다.
