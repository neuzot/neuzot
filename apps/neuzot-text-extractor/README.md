# 느좃 텍스트 추출기 (Neuzot Text Extractor)

[번역 팝업](../../Application/TranslatePopup/README.md)이 요청한 선택 영역이나 포인터 아래 글을 읽어 반환한다. Neuzot 워크스페이스에서 함께 빌드하고 별도 사용자 서비스로 실행한다. 아래 명령은 저장소 루트에서 실행한다.

## 동작 계약

아래 두 단축키는 [격리 연동 시험](#neuzot-격리-연동)에서만 등록한다. 시험을 실행해도 사용 중인 Neuzot의 키 설정은 바뀌지 않는다.

| 요청 | 동작 | 대상이 없을 때 |
| --- | --- | --- |
| Ctrl + Space | 현재 선택한 원문만 반환 | 클립보드 이력 조회, OCR, 번역, 알림, 기존 팝업 변경 없이 종료 |
| Ctrl + Shift + Space | 선택과 무관하게 포인터가 실제로 가리키는 단어 추출 | 가까운 다른 글자를 고르지 않고 종료 |

문장과 문단 단위는 별도 요청으로 지원한다. 두 단축키에서 다른 추출 방식으로 자동 전환하지 않는다.

## 구조

- [사용자 유닛](../../os/user/systemd/neuzot-text-extractor.service)이 `~/.local/bin/neuzot-extractord`를 실행한다. 팝업과 데몬은 Unix 소켓으로 통신한다. 사용자 유닛 설치와 활성화는 [사용자 세션 안내](../../os/user/README.md)를 참고한다.
- 요청 시점에만 동작한다. 포인터 대상 창과 키보드 포커스 창을 구분한다. 선택은 현재 선택 소유자와 변경 번호를, 포인터는 창 ID와 포인터 좌표를 검증한다. 응답 전에 대상이 바뀌거나 취소되면 결과를 버린다.
- 공통 결과에 원문, 요청 단위, 출처, 앱·창 ID를 담는다. 객체 역할, 화면 영역, 자연어, 코드 언어, URL, 인식 신뢰도는 실제로 확인할 수 있을 때만 제공한다. 필요한 범위의 원문만 반환한다.
- 대상 없음, 지원 안 됨, 접근 금지, 시간 초과, 추출 오류를 구별한다. 오류 문구를 번역 원문에 넣지 않는다. 비밀번호나 민감한 입력란은 즉시 중단하고 OCR로 우회하지 않는다. 원문과 화면 이미지를 로그나 파일에 남기지 않는다.

## 연결 지점

- [컴포지터](../neuzot-comp/src/ipc.rs)가 `text-target selection`과 `text-target pointer`로 대상 창과 좌표를 판정한다.
- [드로어](../neuzot-drawer/src/app/ipc_dispatch.rs)가 `text-pty`로 내장 터미널의 선택 상태와 원문을 제공한다.
- [팝업](../../Application/TranslatePopup/src/lookup.rs)이 추출기 소켓과 호환 경로를 선택한다. 팝업 자체의 [커서 OCR](../../Application/TranslatePopup/src/cursor_ocr.rs)도 남아 있다.
- 브라우저의 포인터 대상 판정과 선택 처리에는 [MouseTooltipTranslator](https://github.com/ttop32/MouseTooltipTranslator)를 참고했다.

## 빌드와 테스트

기본 빌드는 설치된 서비스와 같은 이름으로 실행 파일을 만들고 OCR을 포함한다. OCR을 제외하려면 이 패키지의 빌드에 `--no-default-features`를 지정한다.

```sh
cargo build --locked -p neuzot-text-extractor --bins
cargo fmt --check -p neuzot-text-extractor
tools/lab run neuzot-text-extractor --goal "텍스트 추출, 취소, 권한, 브라우저 호스트와 PTY 검증"
```

모의 서버는 데스크톱에 연결하지 않는다. 아래 예제에서 `--mock`을 `--empty`로 바꾸면 두 요청 모두 출력 없이 성공한다.

```sh
dir=$(mktemp -d)
bin=$(cargo metadata --no-deps --format-version 1 | jq -r .target_directory)/debug
"$bin/neuzot-extractord" "$dir/text.sock" --mock &
server=$!
while [ ! -S "$dir/text.sock" ] && kill -0 "$server" 2>/dev/null; do sleep 0.05; done
"$bin/neuzot-extract" "$dir/text.sock" selection
"$bin/neuzot-extract" "$dir/text.sock" word
kill "$server"
wait "$server"
rmdir "$dir"
```

### IPC

- 서버는 실행 사용자 소유의 비공개 디렉터리에서 새 Unix 소켓을 연다. 연결마다 요청과 응답이 하나씩 오간다. 클라이언트는 응답 전까지 쓰기 방향을 열어 둔다. 연결을 닫으면 서버가 요청을 취소한다. 이미 시작한 RustO 계산은 끝날 수 있지만 결과는 폐기한다.
- 프레임은 4바이트 빅 엔디언 길이와 UTF-8 JSON 본문이다. 요청은 `"selection"`, `"word"`, `"sentence"`, `"paragraph"` 중 하나이며 최대 128바이트다. 응답은 최대 1 MiB이고 `{"Ok": ...}` 또는 `{"Err":"no_target"}` 형태다. [Rust 타입](src/lib.rs)이 계약을 정의한다.
- `neuzot-extract`는 성공한 결과만 표준 출력으로 내보낸다. 대상 없음, 취소, 대상 변경은 조용히 끝난다. 그 밖의 오류는 표준 오류로 분리한다. 원문을 로그로 리디렉션하지 않는다.

## Neuzot 격리 연동

[Neuzot Lab](../../LAB.md)이 현재 워크스페이스의 컴포지터, 팝업과 추출기를 함께 빌드한다. [시험 스크립트](integration/desktop.sh)는 격리된 홈의 `keybinds.json`에 두 단축키만 등록하고 로컬 번역 대역을 사용한다.

```sh
tools/lab run neuzot-lab neuzot-text-extractor extractor-gui --goal "선택 영역과 포인터 단어로 팝업 번역 확인"
```

- 전용 Xvfb와 Wayland 세션에서 `neuzot-extractord --desktop`과 팝업을 실행한다. `Ctrl+Shift+Space`가 포인터 아래 단어 `bravo`를, `Ctrl+Space`가 선택한 `alpha bravo`를 한 번씩 전달해야 한다. 빈 선택은 열린 팝업을 바꾸지 않아야 한다. 다른 창으로 키보드 포커스를 옮긴 뒤에도 포인터 대상 창을 따로 확인한다.
- GTK 3 시험 창에서 AT-SPI로 글을 읽는다. PRIMARY 직접 읽기나 OCR 화면 캡처를 시도하면 실패한다. 실제 터미널이나 마우스 제스처, 이미지 OCR 전환은 이 시험의 범위 밖이다.

### 연동 경계

- `--desktop`은 `NEUZOT_COMP_SOCK` 또는 `$XDG_RUNTIME_DIR/neuzot-comp.sock`으로 컴포지터의 대상 정보를 조회한다. 팝업은 시험에서 지정한 `NEUZOT_TEXT_SOCKET`으로 요청한다. 배포 시 기본 경로는 `$XDG_RUNTIME_DIR/neuzot-text/extractor.sock`이다.
- 직접 PRIMARY를 제공한 Wayland 클라이언트의 창이 하나로 확인될 때만 선택을 조회한다. XWayland, 데이터 제어를 통한 대리 선택, 여러 소유 창은 확정하지 않는다. 포인터는 최상단 표면에 대응하는 관리 창과 논리 좌표를 사용하며 레이어나 하위 표면을 뒤쪽 창으로 대체하지 않는다.
- 내장 터미널은 활성 드로어의 Unix 소켓에서 PTY 선택 변경 번호, 입력 세대와 표면 ID를 확인한 뒤 원문만 읽는다. 주소는 `RICE_SHELL_SOCK` 또는 `$XDG_RUNTIME_DIR/rice-shell.sock`이다. 외부 터미널은 AT-SPI 선택과 현재 PRIMARY가 일치해야 한다. 일반 앱은 [일회성 AT-SPI 어댑터](src/atspi.py)에서 프로세스와 단일 창을 확인한다. 문자 영역을 주지 않는 앱에서는 포인터 추출이 제한된다. GTK 4 라벨 일부가 여기에 해당한다.
- 일반 앱의 접근성 조회에는 Python 3, PyGObject와 AT-SPI2가 필요하다. 외부 터미널의 선택 확인에는 `wl-paste`를 쓴다.

### 브라우저

```sh
app=apps/neuzot-text-extractor
bin=$(cargo metadata --no-deps --format-version 1 | jq -r .target_directory)/debug
bash "$app/tests/browser.sh"
python3 "$app/tests/native_browser.py" "$bin" firefox
python3 "$app/tests/native_browser.py" "$bin" chromium
python3 "$app/browser/package.py" "$bin/neuzot-native-host"
```

브라우저 테스트는 Firefox Developer Edition과 Chromium의 임시 프로필을 사용한다. `CHROMIUM`으로 Chromium 실행 파일 경로를 지정할 수 있다.

- `tests/browser.sh`는 Python Pillow로 테스트 페이지의 결과를 확인한다. DOM 범위, 공백, 입력 차단, 프레임, 확대와 앞뒤 문맥을 검사한다. Chromium 실행 파일이 없으면 이 스크립트는 Firefox만 검사한다.
- `tests/native_browser.py`는 로컬 HTTP 페이지, 실제 확장과 호스트, 모의 컴포지터, Rust 서버와 클라이언트를 연결해 선택한 글이 전달되는지 검사한다. 명령에 지정한 브라우저가 필요하다.

`browser/package.py`는 저장소 루트의 `target/neuzot-text-extractor/` 아래에 확장과 호스트 매니페스트를 만든다. `--output`으로 출력 경로를 바꿀 수 있다. 설치는 별도로 진행한다. 설치용 매니페스트를 만들 때는 설치된 호스트 실행 파일의 절대 경로를 사용하고, Chromium용 호스트 매니페스트가 필요하면 두 번째 인수로 실제 확장 ID를 전달한다.

브라우저가 호스트를 직접 실행하고 창이 하나일 때 지원한다. 다른 출처의 프레임, 입력 필드, 제한 페이지에서는 추출하지 않는다. 같은 블록에서 인라인 태그로 나뉜 단어를 이어 읽을 수 있다. 선택 영역이나 단어에 앞뒤 문맥이 있으면 각각 최대 120자까지 함께 반환한다.

### OCR

```sh
NEUZOT_OCR_MODELS="${XDG_DATA_HOME:-$HOME/.local/share}/neuzot/rusto-models" \
  cargo test --locked -p neuzot-text-extractor --lib synthetic_image -- --ignored
```

`ocr` 기능이 포함된 빌드에서 서버에 `NEUZOT_OCR_MODELS`를 지정해야 동작한다. 위 합성 이미지 시험에는 Python Pillow와 로컬 모델이 필요하다. 기존 한국어 PP-OCRv5 모델을 읽으며 다운로드하지 않는다. AT-SPI가 자식 없는 이미지나 캔버스로 확인한 영역에서 명시적 단어 요청만 처리한다. `grim`이 논리 픽셀로 잘라낸 PNG를 메모리에서 읽고 신뢰도 0.65 이상인 줄에서 직접 적중한 단어만 반환한다. 접근 금지, 미지원, 선택 없음은 OCR을 실행하지 않는다.
