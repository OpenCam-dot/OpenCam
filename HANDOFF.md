갱신: 2026-12-06, Antigravity 담당 (0.2.7 뒤: 버그 수정·성능 최적화·사용성 개선·새 기능 4단계 반영)

# 인계

자세한 기록은 [docs/TODO.md](docs/TODO.md).

## 끝난 일

- **0.2.7 뒤 4단계 일괄 개선(로컬 main 커밋, 미배포)**:
  1. **버그 수정 (`47316e6`)**:
     - 캡처·오디오·돋보기(`capture.rs`, `audio.rs`, `magnifier.rs`): 멈춘 화면 첫 프레임 대기·모니터 재연결 fallback·`SM_SWAPBUTTON` 좌우 버튼·양손 동시 클릭, 오디오 50ms 이하 무음 타이밍 유지(`put_silence`)·5초 마무리 타임아웃(`finish_within`)·장치 복구/비호환 경고 정리, 돋보기 버퍼 초기화.
     - 설정·가져오기·내보내기·편집 백엔드(`settings.rs`, `import.rs`, `export.rs`, `project.rs`, `lib.rs`): 설정 임시 파일 이름 충돌 방지 및 락 직렬화, 움직이는 AVIF 길이 재계산, 홀수 크기 투명 WebM/MP4 처리, PNG 시퀀스 원자적 저장 및 취소 확인, 크기+회전 단일 undo(`resizeRotate`).
     - 프론트엔드(`Recorder.tsx`, `CropView.tsx`, `FilterView.tsx`, `ZoomView.tsx`, `DrawView.tsx`, `Editor.tsx`, `SaveDialog.tsx`, `SettingsDialog.tsx`, `ToolsDialogs.tsx`, `Panel.tsx`, `InsertView.tsx`): `openSettings` 창 숨김, `sizeDraft` 유효성·가림·`×` 취소, 툴바 너비 브레이크포인트 및 좁은 폭 정리, 도구 `Esc`/비율/영역/유효범위 수정, `close-requested` 중복 방지, 내보내기·저장·삭제 락, `usePngPreview` Blob URL 정리.
  2. **성능·메모리 최적화 (`107637b`)**:
     - `frame_png_from` `/w/<max_w>`, `filter_preview`/`zoom_preview` `max_w` 스케일링, 프론트엔드 `previewMaxW` 버킷 적용.
     - `DrawView` `scratchRef` 재사용 + 바운딩 박스 합성, `effects::Filter::Blur` 부분 영역(`±3*radius`) 흐림, `capture.rs` HDR 65536 LUT + 직접 RGBA 변환, `recorder.rs` `keep &&` 비교 생략, `project.rs` `map_all`/`apply_filters` 및 `export::prepare` 중복 프레임 공유·연속 `Afterimage` 메모리 파이프라인, `FrameStrip` rAF 스크롤·`loading="lazy"` 제거, `Editor.tsx` `prefixMs` O(1) 누적 시간 계산.
  3. **사용성 개선 (`ba0b25a`)**:
     - `thumb_size` 설정 + 편집 창 `소/중/대` 빠른 전환, 저장/`Ctrl+S` 전 열린 도구 미적용 확인 및 적용 후 저장(`applyRef`), `DrawView` `defaultScope`, `FilterView`/`ZoomView` 4모서리 손잡이+이동, `AreaSelector` 실시간 물리 `W × H` 배지, `InsertView` 키보드 단축키(`Delete`, 방향키, `Ctrl+D`, `Ctrl+V`) 및 복제 버튼, `ManageDialog` MP4/WebM/AVIF 미리보기.
  4. **새 기능 및 문서 갱신**:
     - `DrawView` 직선·화살표·사각형·타원 도형(채우기·Shift 스냅), 저장 완료 창 Windows `CF_HDROP` 파일 클립보드 복사(`copy_files_to_clipboard`), 녹화 카운트다운(`0/3/5초`, `rec-start-request`, `Esc` 취소), 빈 화면 최근 파일 목록(`RecentList`, 최대 8개 중복 제거).
- **자동 검증 통과(이번 작업 최종 상태)**:
  - `npx tsc --noEmit` 통과, `npm test` 67개 통과, `npm run build` 통과, `cargo test` 185개 통과.
- **0.2.7 이하 기존 이력**: [docs/TODO.md](docs/TODO.md)에 상세 보관.

## 남은 일

- **실제 Windows 앱에서 수동 확인이 필요한 항목**:
  - 이번 4단계 개선분(캡처 첫 프레임·HDR 색감·오디오 타임아웃·`CF_HDROP` 클립보드 탐색기 붙여넣기·3·2·1 카운트다운·파일 관리 MP4/WebM 미리보기·도형 그리기·최근 파일)의 실제 앱 동작 확인.
  - 기존 미확인 항목: 소리 장치 응답 없음/변경·긴 녹화 음질, 세로 모니터·다중 배율 모니터 녹화, 복구 동작 및 큰 영상 메모리 경계 등([docs/real-app-checklist.md](docs/real-app-checklist.md) 참고).
- **이번 범위 밖 대형 기능 후보** ([docs/next-features.md](docs/next-features.md) 참고):
  - `.ocam` 프로젝트 파일 저장/열기, 전역 단축키 오버레이, 클릭 시 자동 줌, 영어 UI 지원.
- **기타 참고**:
  - `AGENTS.md`에 적힌 Rust 테스트 개수(75)는 예전 숫자(현재 185개). 사용자 허락 없이 `AGENTS.md`는 바꾸지 않음.
  - 원격 저장소 `push` 및 새 버전 릴리스는 사용자 명시 요청 시 진행.

## 사용자가 정한 것

- 검토 보고서(`docs/project-review.md`) 문제는 PR #20에서 고쳤으며, 남긴 7건은 이슈 #21에 기록함 (2026-11-20).
- 소리 녹음은 "MP4 바로 저장"에만, PC에서 나는 소리만 먼저 만든다 (2026-11-17).
- 녹화 틀 툴바: 해상도 버튼 대신 영역 목록에 직접 입력·저장 크기를 두고, 스위치는 MP4 저장·녹음·커서 순으로 너비에 맞춰 드러난다 (2026-11-17).
- 썸네일 끌기로 프레임 이동은 없애고 잘라내기·붙여넣기·`Alt+←/→`를 쓰며, 효과 타임라인 1단계(기록 띠 + 범위 띠)를 유지한다 (2026-11-04).
- 용량에 맞추기는 변경 가능 항목(화질·FPS·크기)을 함께 같은 비율로 낮추고(기본 최소 25/10/25%), 저장 창은 WebP 기본·두 칸 배치로 둔다 (2026-11-03).
- 자동 업데이트·GitHub CI·코드 서명은 쓰지 않으며 검사는 로컬에서 직접 돌린다 (2026-11-03).
- `main` 브랜치에 바로 커밋할 수 있으나 강제 `push`는 금지하며, `push`는 사용자 명시 요청 시만 한다 (2026-11-03 / AGENTS.md).
