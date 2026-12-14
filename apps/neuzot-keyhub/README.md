# 느좃키허브

드로어의 **시스템 → 키허브**에서 Gemini, AGY, Claude, Codex CLI의 설치 여부를 확인하고 채팅 및 심층 번역에 사용할 도구를 각각 선택한다. 드로어 번역 탭과 팝업은 심층 번역 설정을 공유한다.

- 로그인 버튼은 Kitty에서 각 CLI의 로그인 절차를 시작한다. Codex는 `codex login`을 실행하고 나머지는 대화형 CLI를 연다. 설치 표시는 로그인 여부를 나타내지 않는다.
- 인증은 CLI에서 관리한다. 키허브는 API 키나 세션 토큰을 받지 않는다.
- 채팅은 기존 `$XDG_CONFIG_HOME/rice-shell/config.json`의 `ai.backend`를 사용한다. 심층 번역은 같은 디렉터리의 `keyhub.json`에 `translation`으로 저장한다. XDG 설정이 없으면 `~/.config`가 기준이다.
- 처음에는 기존 채팅 설정을 따른다. 키허브에서 채팅을 처음 변경할 때 기존 심층 번역 설정을 따로 보존한다. 팝업과 드로어는 번역 시 파일을 직접 읽는다.

## 실행과 검증

드로어와 같은 디렉터리에 `neuzot-keyhub`를 설치한다. 관리 화면을 열면 클라이언트가 필요에 따라 `neuzot-keyhub serve`를 실행한다. 60초간 요청이 없으면 서비스가 종료된다. 기본 소켓은 `$XDG_RUNTIME_DIR/neuzot-keyhub.sock`이다. 테스트에서는 `NEUZOT_KEYHUB_SOCKET`을 사용자 소유 디렉터리 안의 절대 경로로 지정할 수 있다.

저장소 루트에서 `tools/verify.sh neuzot-keyhub`로 검증한다. 통합 테스트는 임시 홈과 모의 CLI를 사용해 자동 실행, 선택 유지, 로그인 명령, 심층 번역의 입력과 출력, 오프라인 조회를 확인한다.
