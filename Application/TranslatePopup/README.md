# 번역 팝업

`neuzot-mouse-popup`은 선택 영역이나 포인터 아래 단어를 추출하고 번역 결과를 표시한다.
요청 취소, 결과 복사, 사전 저장도 담당한다.

## 개인 설정

Drawer → 번역 → 설정 → 커서 옆 팝업 → **전체 설정 열기** 또는 `neuzot-ctl settings popup`으로 연다.
빠른 조절과 전체 편집기는 [같은 파일](Settings/src/lib.rs)을 읽고 쓴다. 다음 번역부터 반영된다.

```sh
neuzot-ctl settings popup --list
neuzot-ctl settings popup --get font_size
neuzot-ctl settings popup --set font_size 24.5
neuzot-ctl settings popup --set mode '"fast"'
neuzot-ctl settings popup --reset mode     # 이 키만 컴퓨터 설정 또는 기본값을 상속
```

- [설정 정의](settings/popup.json)에서 번역 방식·언어·말투, 대안 번역·용어집, 글자 크기·조작부·너비를 찾는다.
  `height`는 호환용으로 보존한다. [팝업 높이](src/tr_popup.rs)는 내용에 맞춰 자동으로 결정된다.
- 개인 파일은 `~/Config/Application/TranslatePopup/popup.json`이다. 이 파일이 없을 때만
  `$XDG_CONFIG_HOME/neuzot/translate_popup.json`(기본 `~/.config/neuzot/translate_popup.json`)을 읽는다.
  처음 저장할 때 유효한 항목만 새 파일로 옮기며 이전 파일은 유지한다.
  모든 키를 상속해도 새 파일의 `{}`를 남겨야 이전 설정이 다시 적용되지 않는다.
- 팝업 사용 여부는 마우스 버튼 편집기(`neuzot-ctl settings mouse`)에서 바꾼다.
  기존 설치와 호환되도록 `~/.config/neuzot/mouse.json`의 `popup_enabled`에 저장한다. 기본값은 켜짐이다.

## 팝업 실행

| 명령 | 동작 |
| --- | --- |
| `neuzot-mouse-popup selection` | Ctrl + 왼쪽 Space로 현재 선택한 글을 번역한다. 선택이 없으면 클립보드나 화면을 읽지 않고 기존 팝업도 그대로 둔다. |
| `neuzot-mouse-popup cursor` | Ctrl + Shift + 왼쪽 Space로 포인터 아래 단어를 번역한다. |
| `neuzot-mouse-popup close` | 현재 요청을 취소하고 팝업을 닫는다. |
| `neuzot-mouse-popup quit` | 팝업 프로세스를 종료한다. 다음 유효한 요청 시 다시 시작한다. |

유효한 요청이 들어오면 Wayland 디스플레이별로 팝업 프로세스 하나를 시작한다.
팝업을 끄면 새 번역을 시작하지 않는다. 이미 열려 있는 팝업은 Esc로 닫을 수 있다.

[PingDial](../PingDial/src/actions.rs)은 버튼을 누른 창의 ID를 `selection@<창ID>` 또는
`cursor@<창ID>`로 전달한다. 팝업의 수신 확인이 없거나 추출 전후에 원래 창을 확인할 수
없으면 요청을 취소한다. 창 지정 요청은 브라우저 확장이나 AT-SPI로만 처리한다.
창 ID를 뺀 명령, PRIMARY, 터미널 또는 OCR로 재시도하지 않는다.

## 배포와 호환성

팝업과 Drawer는 [설정 라이브러리](Settings/src/lib.rs)를 함께 쓴다.
[선택 항목](../../Shared/Translation/src/options.rs), [자동 언어·방식 결정](../../Shared/Translation/src/policy.rs),
[번역 요청과 브라우저 문맥](../../Shared/Translation/src/request.rs), [용어집·이력](../../Shared/Translation/src/store.rs)은 두 화면이 공유한다.
실제 실행 전 [전송 동의와 모델 선택](../../Shared/ShellCommon/src/translate_state/routing.rs)을 거쳐
[번역 제공자](../../Shared/ShellCommon/src/services/translate_provider.rs)를 호출한다.
Mouse 설정 화면과 PingDial의 기존 설정 가져오기는 [이전 mouse.json 호환 코드](Settings/src/legacy.rs)를 쓴다.
드로어와 다이얼이 종료된 상태에서도 팝업을 실행할 수 있다.
기존 `neuzot-drawer ipc translate popup`, `translate cursor`, `translate popup-close` 명령은
드로어 실행 파일과 같은 디렉터리의 `neuzot-mouse-popup`에 전달된다.
팝업과 추출기는 Mouse·PingDial RPM에 포함되지 않는다. 다이얼 번역을 사용하려면
팝업과 추출기 모두 창 ID를 지원해야 한다. 기존 드로어와 함께 업데이트할 때는 팝업을 먼저 설치한다.

## 텍스트 추출기 연결

[사용자 서비스](../../os/rootfs/usr/lib/systemd/user/neuzot-text-extractor.service)가 같은 워크스페이스의 [텍스트 추출기](../TextExtractor/README.md) `neuzot-extractord`를 실행한다. 팝업은 `$XDG_RUNTIME_DIR/neuzot-text/extractor.sock`으로 요청을 보낸다.
컴포지터가 `text_target_version = 1`을 제공하면 브라우저 확장, 접근성 인터페이스(AT-SPI), 드로어 터미널의 텍스트를 추출기로 조회한다.

창 ID를 지정하지 않은 기존 키보드·드로어 요청에는 다음 호환 동작이 적용된다.

- XWayland 또는 같은 연결을 공유하는 여러 창 때문에 선택을 특정 창에 연결할 수 없을 때는 현재 PRIMARY 선택만 읽는다. 드로어 터미널이 활성화돼 있으면 터미널의 선택을 따른다. 읽는 도중 선택이 바뀌면 결과를 버린다.
- 추출기가 `unsupported`를 반환하고 해당 앱에 브라우저 연결과 AT-SPI 등록이 모두 없는 경우에만 호환 경로를 사용한다. 선택 번역은 PRIMARY를 읽고, 커서 번역은 해당 창과 모니터가 겹치는 포인터 주변만 메모리에서 OCR로 읽는다. 포인터가 바뀌거나 단어를 직접 가리키지 않으면 번역하지 않는다.
- 접근 거부, 민감한 대상, 빈 결과, 통신 오류에는 다시 읽지 않는다. 이전 컴포지터에서는 PRIMARY 선택과 명시적인 커서 OCR을 계속 지원한다.

테스트용 소켓 경로를 `NEUZOT_TEXT_SOCKET`으로 지정하면 해당 추출기의 응답만 사용한다. 빈 문자열은 구버전 호환 경로를 강제로 테스트할 때만 사용한다.
실제 분리형 키보드의 왼쪽 Space는 xremap을 통해 전달된다. 격리 테스트용 Ctrl+Space 바인딩은 일반 Space의 탭 전환과 충돌하므로 실제 키맵에 추가하지 않는다.

## 웹 문맥과 번역 캐시

브라우저 확장 0.2.0과 추출기가 지원하는 경우, 선택 영역과 포인터 단어 양옆에서 같은 블록의 보이는 글을 각각 120자까지 읽는다.
입력란과 숨긴 요소는 제외한다. 팝업은 원문, 콘텐츠 유형, 언어, 코드 언어, 앞뒤 문맥을 구분해 처리한다.
심층 번역의 Wiki 프롬프트에만 웹 문맥을 인용 데이터로 포함한다. 수동으로 적은 분야와 태그가 우선한다.
Google과 Papago는 원문만 받는다. 브라우저의 링크 주소와 화면 좌표는 프롬프트와 캐시 키에서 제외한다.

팝업 프로세스가 메모리에 성공한 번역을 최대 96건 보관한다. 요청과 결과를 합쳐 32KiB를 넘는 항목은 저장하지 않는다.
저장한 지 15분이 지난 항목은 다음 조회 때 제거한다. 다시 읽어도 만료 시각은 연장되지 않는다.
원문, 웹 문맥, 수동 문맥, 언어, 말투, 용어집, 번역 방식, 실제 제공자와 명시적인 모델 설정이 일치해야 재사용한다.
매번 현재 대상은 다시 확인한다. 선택 취소, 실패, 빈 응답과 이전 요청에서 늦게 도착한 응답은 저장하지 않는다.
팝업을 닫아도 캐시는 유지되며 `neuzot-mouse-popup quit`으로 프로세스가 종료되면 사라진다.
