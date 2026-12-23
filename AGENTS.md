# OpenCam 작업 안내

Windows용 화면 녹화·GIF 편집 앱이다. Tauri 2, Rust, React 19와 TypeScript를 사용한다. 시작할 때 이 문서와 [현재 인계](HANDOFF.md)를 읽고 아래에서 관련 항목만 찾는다.

| 작업 | 참고할 곳 |
|---|---|
| 화면·기능 변경 | `src/`의 `Editor.tsx`, `Recorder.tsx`, `AreaSelector.tsx`와 [동작 규칙](SPEC.md#동작-규칙) |
| 녹화·저장·복구 | `src/api.ts` → `src-tauri/src/lib.rs` → 해당 Rust 모듈. [검증 방법](docs/performance.md#다시-빌드하고-확인하기) |
| 재현·과거 결정 | [작업 기록](docs/TODO.md)에서 이슈 번호나 기능명으로 검색한다. 측정 조건은 해당 날짜 기준이다. |
| 신규 기획·배포 | 기획에는 [과거 제안](docs/next-features.md), 배포에는 [릴리스 순서](README.md#릴리스-만들기)를 본다. |

## 변경과 검사

- 쉬운 한국어로 화면·주석·문서·커밋을 쓴다. 파일과 커밋에 다른 화면 녹화 프로그램 이름을 넣지 않는다.
- 웹뷰의 `window.confirm`은 창 없이 승인될 수 있다. `src/ask.tsx`의 `confirmAsk`·`promptAsk`·`alertAsk`를 사용한다.
- 화면 검사는 `npm test`와 `npm run build`다. 실행은 `npm run tauri dev`다. 내장 코덱이 처음이거나 구성이 바뀌면 [빌드 안내](README.md#직접-빌드하기)를 따른다. 개발 서버와 Rust 빌드를 동시에 돌리지 않는다. [포트·단축키·메모리 문제](docs/performance.md#개발-중-확인할-문제)는 증상이 있을 때 본다.
- **실제 PC 소리 검사와 장시간 녹화는 새 요청이 있을 때만 한다.** Windows의 일반 `cargo test`와 `asm:test`에 실제 소리 장치 검사가 포함된다. Rust는 [장치 제외 명령](docs/performance.md#기본-rust-검사)을 쓴다. 어셈블리 검사 파일만 만들 때는 `npm run asm:test -- --no-run`을 쓴다.
- 버전은 `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`을 함께 맞춘다. 실제 앱에서 확인한 범위와 미확인 사항을 구분한다.

## 협업

이슈별로 브랜치를 분리한다. 담당자가 변경과 검증 결과를 인계하고, 오래 남길 재현 방법이나 측정만 관련 문서에 기록한다. 푸시는 명시 요청 시만 한다. PR 작성 요청에는 해당 작업 브랜치 푸시가 포함된다. 병합과 배포에는 각각 사용자 지시가 필요하다.
