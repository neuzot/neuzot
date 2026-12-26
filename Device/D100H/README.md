# Neuzot에서 Ulanzi D100H 사용하기

듀얼모드판은 USB 데이터 케이블로 연결한다. 일반판은 Bluetooth 페어링이 필요하다.
기본 HID 설정에서 다이얼 회전과 누르기는 기존 Neuzot 볼륨과 음소거 단축키를 이용한다.
측면 편집 키는 앱으로 전달하고 상단 이전·재생/일시정지·다음 키만 xremap으로 처리한다.
재생 중인 MPRIS 앱을 우선하고 없으면 일시정지된 앱, 정지된 앱 순으로 선택한다.
Ulanzi Studio의 조명과 햅틱 설정은 지원하지 않는다.

이 사용자 환경에서 다음 명령으로 설치한다. 기존 Neuzot xremap 런처가 common/xremap-*.yml을 읽고
사용자 서비스 PATH에 ~/.local/bin이 포함되어 있어야 한다.

```bash
cd Device/D100H
bash test.sh
install -m755 neuzot-d100h ~/.local/bin/
install -m644 xremap-d100h.yml ~/.local/src/KBD/common/
xremap --allow-launch true --validate-config ~/.local/src/KBD/common/xremap-*.yml ~/.local/src/KBD/apps/*.yml
```

다음 로그인이나 neuzot-xremap.service 재시작 시 새 파일이 포함된다.
`neuzot-d100h status`로 입력 장치와 실행 인자를 확인한다.
장치 이름에 D100H 또는 d100h가 없거나 미디어 키가 별도 Consumer Control 장치에서 나오면
`xremap --list-devices`와 `journalctl --user -u neuzot-xremap.service`에서
실제 장치 이름 및 수집 여부를 확인한다. 키보드로 분류되지 않은 장치는 기본 런처가 건너뛸 수 있다.
