# Neuzot

Neuzot은 Rust로 만든 Wayland 데스크톱 환경입니다. 이 저장소는 컴포지터, Drawer, 기능별 서비스와 RPM 빌드에 사용할 [서브모듈](.gitmodules) 버전을 고정합니다.

## 시작하기

Rust와 Cargo를 준비하고 서브모듈까지 함께 받습니다. 이미 복제했다면 저장소 루트에서 `git submodule update --init --recursive`를 실행합니다.

```sh
git clone --recurse-submodules https://github.com/neuzot/neuzot.git
cd neuzot
bash check-invariants.sh
```

## Drawer 개발

Neuzot RPM이 설치된 systemd 사용자 세션에서 [Go Task v3](https://github.com/go-task/task/releases)와 [Watchexec v2](https://github.com/watchexec/watchexec/releases)를 사용합니다. Drawer를 재시작하면 내부 터미널이 끊길 수 있으므로 **Drawer 외부 터미널**에서 실행하세요.

- `task dev`는 시작할 때와 `Shell/Drawer` 소스를 저장할 때 테스트와 빌드를 실행합니다. 둘 다 통과하면 개발 버전을 적용하고, 재시작 확인에 실패하면 이전 버전으로 복구합니다.
- **Ctrl+C는 감시만 종료합니다.** 마지막으로 적용한 개발 버전은 재부팅하거나 RPM을 업데이트해도 우선 실행됩니다.
- 감시를 종료한 뒤 `task drawer:restore`를 실행하면 개발용 설정을 제거하고 설치된 RPM 버전으로 돌아갑니다.

서비스를 재시작하지 않고 테스트하려면 `task drawer:test`를 실행하세요. 전체 명령은 `task --list`로 확인합니다.

## 설계와 작업 관리

렌더러를 교체해도 기능 로직을 유지할 수 있도록 각 모듈이 상태와 저장을 책임지고 Drawer는 화면과 입력을 담당합니다. 프로세스 간에는 명시적인 계약을 사용합니다. 저장 결과가 불확실할 때는 중복 변경을 막기 위해 요청을 반복하지 않고 상태를 다시 조회합니다.

[의존성 검사 규칙](tools/arch-check/src/rules.rs)과 [통합 테스트](Integration/Boundaries/)로 경계를 검증합니다. 설계 배경은 [기능 분리](https://github.com/neuzot/neuzot/issues/44), [설정 IPC](https://github.com/neuzot/neuzot/issues/45), [RPM 패키지별 책임](https://github.com/neuzot/neuzot/issues/34)에서 확인할 수 있습니다.

제안과 결정은 [GitHub Issues](https://github.com/neuzot/neuzot/issues)에 기록하고, 진행 상황은 [GitHub Projects](https://github.com/orgs/neuzot/projects/1)에서 관리합니다.
