# Drawer 개발 모드

Neuzot 워크트리 루트에서 **Drawer 외부 터미널**로 실행한다. 개발 모드는 현재 로그인한 사용자의 Drawer를 재시작하므로 Drawer 안의 터미널 세션은 끊길 수 있다.

```sh
task dev
```

`task dev`와 `task drawer:dev`는 같은 명령이다. 시작할 때와 저장할 때 설정 관련 통합 테스트와 Drawer 단위 테스트를 실행한다. 터미널에 테스트별 이름과 결과, 각 묶음의 통과·실패 건수가 표시된다. 테스트와 빌드가 모두 성공해야 개발용 Drawer를 설치하고 재시작한다.

Watchexec가 `Shell/Drawer` 아래의 Rust, TOML, WGSL, JSON 파일과 `assets` 변경을 400ms 단위로 묶는다. 실행 중에 저장하면 작업이 끝난 뒤 한 번 더 실행한다. 테스트나 빌드가 실패해도 감시는 계속된다.

**Ctrl+C**로 종료하면 임시 설정을 제거하고 기존 서비스로 복귀한다. 시작 전에 서비스가 꺼져 있었다면 다시 정지한다. 강제 종료되었거나 복구 도중 오류가 발생하면 감시 프로세스가 종료된 뒤 다음 명령을 실행한다.

```sh
task drawer:restore
```

## 준비

Linux의 systemd 사용자 세션과 기존 Neuzot RPM, Drawer 빌드용 Rust 환경, Bash, flock이 필요하다. [Go Task v3](https://github.com/go-task/task/releases)와 [Watchexec v2](https://github.com/watchexec/watchexec/releases)에서 CPU에 맞는 Linux 압축 파일을 받아 각각 풀고, 각 압축을 푼 디렉터리에서 해당 실행 파일을 설치한다.

```sh
install -Dm755 task ~/.local/bin/task
install -Dm755 watchexec ~/.local/bin/watchexec
```

`~/.local/bin`을 PATH에 포함하고 `task --version`과 `watchexec --version`으로 확인한다. Taskwarrior도 `task` 명령을 사용하므로 기존 명령이 있으면 덮어쓰기 전에 확인한다. 저장소에서 `task --list`로 명령 목록을 볼 수 있다.

## 개별 실행

| 명령 | 동작 |
| --- | --- |
| `task drawer:test` | 서비스 변경 없이 설정과 Drawer 테스트만 실행 |
| `task drawer:build` | 현재 워크트리에서 Cargo의 `preview` 프로필로 빌드 |
| `task drawer:install` | 빌드 결과를 `~/.local/lib/neuzot-drawer-dev/`에 원자적으로 교체 |
| `task drawer:restart` | 임시 설정을 적용하고 서비스 재시작 후 실행 파일 확인 |
| `task drawer:apply` | 테스트, 빌드, 설치, 재시작을 순서대로 한 번 실행 |
| `task drawer:restore` | 임시 설정을 제거하고 기존 서비스 상태 복구 |

`apply`와 `restart`는 명령이 끝나도 개발용 Drawer를 유지한다. 작업을 마치면 `task drawer:restore`를 실행한다. 감시 중에는 다른 워크트리에서 별도로 설치하거나 재시작하지 않는다.

빌드 경로는 `CARGO_TARGET_DIR` 또는 기본값 `~/.cache/cargo-target`이다. 워크트리별로 분리하려면 `env CARGO_TARGET_DIR="$PWD/target" task drawer:dev`로 실행한다.

개발용 실행 파일 옆에 RPM의 터미널, 마우스 팝업, KeyHub 실행 파일을 심볼릭 링크로 연결한다. RPM 파일은 변경하지 않는다. 사용자 서비스의 임시 설정은 `$XDG_RUNTIME_DIR/systemd/user/neuzot-drawer.service.d/90-drawer-watch.conf`에만 작성한다. 기존 개인용 감시 스크립트와 같은 잠금을 사용하므로 먼저 기존 감시를 종료한다.
