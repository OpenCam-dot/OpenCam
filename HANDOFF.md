갱신 2026-12-16, Codex 담당

# 인계

## 끝난 일

- 2026-12-16 Codex가 [PR #28](https://github.com/OpenCam-dot/OpenCam/pull/28)의 Windows 앱 검증 기록을 반영하고 [OpenCam 1.2.10](https://github.com/OpenCam-dot/OpenCam/releases/tag/v1.2.10) 배포 파일을 만들었다. [사용 안내와 다운로드](README.md#다운로드), 버전 설정과 잠금 파일을 갱신했다.
- Windows x64 설치판·포터블판에서 본체와 안내문을 꺼내 비교했다. 두 본체 모두 내장 코덱의 MP4·AAC·WebM·AVIF와 NVIDIA 검사를 통과했다. 코덱 소스 묶음과 SHA-256을 대조했다. 화면 89개, 앱 348개, 공통 녹화 283개, 장치 추가 5개가 통과했다.
- [Windows 앱과 배포 검사](docs/TODO.md#L7)에 실제 녹화·편집·저장·복구 결과를 정리했다. 잔상 미리보기 #23과 GPU 편집 비교 #27은 요청한 확인을 마쳤다.

## 남은 일

- [#21](https://github.com/OpenCam-dot/OpenCam/issues/21)은 소리 장치·화면 연결·디스크 부족·장시간 녹화, [#24](https://github.com/OpenCam-dot/OpenCam/issues/24)는 새 설치 및 0.2.8에서 업그레이드 후 제거, [#25](https://github.com/OpenCam-dot/OpenCam/issues/25)는 실제 4K·소리 동기화, [#26](https://github.com/OpenCam-dot/OpenCam/issues/26)은 창 이동·스크롤과 여러 모니터 환경이 남았다. 실제 PC 소리나 장시간 녹화는 새 요청 없이 진행하지 않는다.
- [#29](https://github.com/OpenCam-dot/OpenCam/issues/29)와 [#30](https://github.com/OpenCam-dot/OpenCam/issues/30)은 저장본 변경 뒤 편집본 확인이 빠지는 예외로, 이번 배포에서 고치지 않았다. 무손실 WebP에서 아이폰 호환을 끄고 저장한 파일을 앱으로 다시 읽었을 때 RGB 차이가 최대 1인 경우도 검증 기록에 남겼다.
- 구버전도 같은 복구 폴더를 사용하므로 다시 실행하면 오래된 복구본을 지울 수 있다. 내장 코덱의 이전 빌드가 있는 개발 환경은 `npm run media:build`로 다시 연결한다.

## 사용자가 정한 것

- #29와 #30은 후속 이슈로만 남겨 둔다. 이번 검증에서 수정하지 않는다.
- 복구 기능과 자동 저장은 유지한다. 복구 목록에서 작업을 자동 삭제하지 않고 사용자가 직접 버리게 한다.
- 이슈를 별도 브랜치에서 하나씩 다룬다. 성능 변경은 실제로 빨라지는 경우에만 반영한다. #25는 실제 녹화에서 문제가 없고 성능이 좋아질 때 적용한다.
- 푸시는 명시 요청이 있을 때만 한다. PR 작성 요청에는 해당 작업 브랜치를 푸시하는 것까지 포함되므로 다시 묻지 않는다.
- 배포는 일반 앱 설치판과 포터블판 두 가지다. 별도 녹화기는 넣지 않는다. 자동 업데이트·GitHub CI·코드 서명은 사용하지 않는다.
- 라이선스는 배포 README와 설정에서 읽고 저장할 수 있게 한다. WebM·AVIF와 MP4 소리 합치기, 동영상 불러오기를 내장한다.
- 실제 녹음은 MP4 바로 저장의 PC 소리만 지원한다. 녹화 시간은 기본 무제한으로 두고 녹화창에서 타이머를 고른다. 기존 편집·저장 화면에 관한 결정은 [작업 기록](docs/TODO.md)과 [동작 규칙](SPEC.md)을 참고한다.
