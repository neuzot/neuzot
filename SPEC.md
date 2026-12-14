# SPEC
- 대상 크레이트: neuzot-xxx
- 수정 허용 파일: src/a.rs, src/b.rs   (이 밖은 읽기 전용)
- 목표: (한 문장)
- 수락 기준:
  - [ ] `cargo test -p neuzot-xxx <테스트이름>` 통과
  - [ ] `tools/verify.sh neuzot-xxx` 전부 PASS
- 비목표: (건드리지 말 것)
- 엣지케이스 레퍼런스 분석: 하지 않음   (필요하면 "niri의 xxx 처리 참고"처럼 명시)
- 보고: 10줄 이내, 변경 파일과 테스트 결과만
