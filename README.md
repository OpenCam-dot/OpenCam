# OpenCam

OpenCam은 한국어로 사용할 수 있는 Windows용 화면 녹화·편집 프로그램입니다. 창이나 화면 일부를 녹화한 뒤 필요한 장면만 남기고, 글자나 화살표를 넣어 GIF나 동영상으로 저장할 수 있습니다.

## 다운로드

**OpenCam 1.2.9**는 Windows 10·11 x64용입니다. 설치판과 포터블판 중 **하나만** 받으세요. 둘 다 녹화와 편집을 지원합니다.

| 다운로드 | 실행 방법 |
| --- | --- |
| **[설치판 (.exe)](https://github.com/OpenCam-dot/OpenCam/releases/download/v1.2.9/OpenCam_1.2.9_x64-setup.exe)** | 설치 파일을 실행한 뒤 시작 메뉴에서 OpenCam을 엽니다. |
| **[포터블판 (.zip)](https://github.com/OpenCam-dot/OpenCam/releases/download/v1.2.9/OpenCam_1.2.9_x64_portable.zip)** | ZIP 전체를 한 폴더에 풀고 `OpenCam.exe`를 실행합니다. `WebView2Loader.dll`도 같은 폴더에 두세요. |

[릴리스 노트](https://github.com/OpenCam-dot/OpenCam/releases/tag/v1.2.9) · [SHA-256 확인값](https://github.com/OpenCam-dot/OpenCam/releases/download/v1.2.9/SHA256SUMS.txt) · [모든 버전](https://github.com/OpenCam-dot/OpenCam/releases)

- PC에 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)이 없으면 설치판이 인터넷에서 받아 설치합니다. 포터블판을 쓸 때는 먼저 설치해 주세요.
- 코드 서명이 없어 Windows에서 보호 안내가 표시될 수 있습니다. 실행 전에 파일 출처를 확인하고 SHA-256 값을 위 목록과 대조하세요.

## 1.2.9에서 달라진 점

- **FFmpeg가 앱에 들어 있습니다.** 별도 설치 없이 동영상을 열고 MP4·WebM·AVIF로 저장할 수 있습니다. [지원하는 동영상 형식](media/README.md#동작과-지원-범위)
- **녹화 시간은 기본 무제한입니다.** 이전 버전에서 설정한 시간 제한은 적용되지 않습니다. 녹화 틀의 **무제한**을 누르면 이번 녹화의 길이를 정할 수 있습니다. [타이머와 저장 공간 경고](docs/performance.md#mp4를-1분-넘게-녹화하려면)
- **MP4로 저장할 때 GPU를 우선 사용합니다.** 사용할 수 있는 GPU 인코더가 없으면 CPU로 시작합니다. **설정 → 녹화**에서 GPU 우선 사용과 편집용 메모리 한도를 바꿀 수 있습니다.
- 큰 동영상도 파일 관리에서 첫 장면을 미리 볼 수 있습니다. 저장을 취소하거나 파일을 덮어쓸 때 원본을 보호하도록 처리 과정을 개선했습니다.

## 처음 녹화하기

1. 편집 창이 열려 있으면 **새 녹화**를 누르세요. 녹화 틀을 원하는 크기로 맞춥니다. `Ctrl+Shift+D`로 영역을 드래그하거나 `Ctrl+Shift+F`로 창을 고를 수 있습니다.
2. `F2`로 녹화를 시작하고, 멈추려면 다시 `F2`를 누릅니다. `F3`으로 잠시 멈췄다가 이어서 녹화할 수 있습니다.
3. 저장 창에서 형식을 골라 저장합니다. 편집부터 하려면 **설정 → 녹화 → 녹화가 끝나면 저장 창 없이 바로 편집하기**를 켜 두세요.

**PC 소리까지 녹음하려면** 녹화 전에 녹화 틀에서 **녹음**을 켜세요. **MP4 저장**도 함께 켜집니다. 소리는 녹화하면서 바로 저장한 MP4에만 들어갑니다. 편집 창으로 가져온 영상에는 소리가 없으며 마이크 녹음은 지원하지 않습니다.

긴 녹화를 **MP4 파일로만 남기려면** 설정 → 녹화에서 **녹화 중 MP4로 바로 저장하기**와 **MP4만 저장하고 편집용 프레임은 모으지 않기**를 켜세요. 편집용 복사본은 남지 않습니다. 저장 공간 경고가 뜨면 디스크가 가득 차기 전에 녹화를 끝내세요. [녹화 설정과 메모리 한도](docs/performance.md#opencam-녹화-설정)

## 주요 기능

| 작업 | 할 수 있는 일 |
| --- | --- |
| 녹화 | 화면 일부, 창, 모니터 전체 녹화. 시작 카운트다운, FPS와 커서 설정, 녹화 중 PNG 캡처 |
| 편집 | 구간 자르기, 프레임 삭제·복사·이동, 비슷한 장면 정리, 영상 요약, 재생 속도 조절, 역재생·왕복 재생 |
| 꾸미기 | 텍스트, 이미지, 말풍선, 스티커, 그림과 도형, 필터, 화면 전환, 줌 애니메이션 |
| 크기 조절 | 자르기, 회전, 크기 변경, 2·3·4배 확대 |
| 열기 | GIF, WebP, APNG, 동영상, 이미지 여러 장, 빈 영상, 콜라주 |
| 저장 | GIF, WebP, APNG, MP4, WebM, AVIF, PNG 연속 이미지 |

## 저장 위치와 복구

| 항목 | 위치 |
| --- | --- |
| 녹화·편집한 파일 | 기본 `사진\OpenCam` 폴더. **설정 → 일반**에서 변경 가능 |
| 설정 파일 | `%APPDATA%\OpenCam\settings.json` |
| 작업 복구 | `%LOCALAPPDATA%\OpenCam\recovery` |
| WebView2 데이터 | `%LOCALAPPDATA%\org.opencam.app` |

설치판과 포터블판은 같은 설정과 복구 폴더를 씁니다. 포터블판도 이 데이터를 PC에 남깁니다. 이전 버전과 번갈아 쓸 때는 작업을 먼저 저장하고 `settings.json`을 복사해 두세요.

**설정 → 일반 → 작업 자동 저장**을 켜 두면 예기치 않게 종료된 작업을 다음 실행 때 빈 편집 창에서 복구할 수 있습니다. 최근 작업 세 개가 먼저 보입니다. 더 오래된 작업은 **이전 작업 더 보기**로 확인하세요.

복구한 뒤에도 목록의 원본은 **버리기**를 누르고 확인할 때까지 PC에 남습니다. 녹화 화면이 들어 있고 디스크 공간을 차지하므로 필요 없는 복구본은 직접 지워 주세요. 정상 종료하거나 자동 저장을 끄면 이번 작업의 임시 파일만 지웁니다.

이전 버전 중에는 복구본을 세 개만 남기고 지우는 버전이 있습니다. 같은 PC에서 이전 버전을 다시 실행하기 전에 필요한 작업을 파일로 저장해 주세요.

녹화한 화면과 소리는 PC에서 처리합니다. **설정 → 일반 → 켤 때 새 버전 확인**을 켜면 시작할 때 GitHub에서 최신 버전 번호를 확인합니다. 새 버전은 안내에 따라 직접 받아 설치합니다.

## 단축키

### 녹화 틀

| 키 | 하는 일 |
|---|---|
| F2 | 녹화 / 정지 (녹화 틀이 떠 있을 때, 설정에서 바꿀 수 있음) |
| F3 | 일시정지 / 계속 |
| Ctrl+S | 녹화 중 지금 화면을 PNG로 저장 |
| Ctrl+Shift+F | 녹화할 창 찾아 맞추기 |
| Ctrl+Shift+D | 영역 드래그로 선택 |
| 방향키 | 녹화 틀 옮기기 (누르고 있으면 빨라짐) |
| Ctrl+Shift+1~4 / Ctrl+1~4 | 녹화 틀 위치 저장 / 불러오기 |

F2와 F3은 전역 단축키입니다. 다른 프로그램의 단축키와 겹치면 **설정 → 단축키**에서 바꾸세요.

### 편집 창

| 키 | 하는 일 |
|---|---|
| Space | 미리보기 재생 / 정지 |
| ← / →, Home / End | 이전·다음·처음·끝 프레임 (Shift를 같이 누르면 범위 선택) |
| Alt+← / Alt+→ | 선택한 프레임을 앞·뒤로 옮기기 |
| Delete | 선택한 프레임 지우기 |
| Ctrl+A / Esc | 모두 선택 / 선택 해제 |
| Ctrl+C / Ctrl+X / Ctrl+V | 프레임 복사 / 잘라내기 / 붙여넣기 |
| Ctrl+Z | 되돌리기 |
| Ctrl+Y / Ctrl+Shift+Z | 다시 실행 |
| Ctrl+S | 저장 |
| Ctrl+O | 파일 열기 |
| Ctrl+Shift+E | 프레임을 이미지로 내보내기 |
| Ctrl+휠 | 미리보기 확대 / 축소 |
| C · F · D · B | 자르기 · 필터 · 그리기 · 삽입(텍스트·이미지·스티커) |
| Q · X · R | 프레임 지우기(홀수·짝수·비슷한 프레임) · 구간만 남기기 · 크기·회전 |
| T · S · G | 화면 전환 · 영상 요약 · 콜라주 |

## 직접 빌드하기

Windows x64에서 Node.js 24, Rust(MSVC), Visual Studio C++ 빌드 도구, Git for Windows, Python 3.11 이상을 준비합니다. [내장 코덱 빌드 환경](media/README.md#빌드와-검사)을 먼저 확인하세요.

```powershell
npm ci
npm run media:build
npm run tauri build
```

- `npm run media:build`는 처음 빌드하거나 내장 코덱 구성이 바뀌었을 때 실행합니다. 개발용으로 실행하려면 `npm run tauri dev`를 사용합니다.
- 설치판은 `src-tauri/target/release/bundle/nsis/`에 생깁니다. 포터블판만 따로 묶으려면 본체 빌드 후 `node scripts/package-release.mjs --portable-only`를 실행하세요.
- 화면 코드는 `npm test`와 `npm run build`로 검사합니다. `cargo test`와 Windows의 `npm run asm:test`에는 실제 PC 소리를 받는 검사가 있습니다. [소리 장치 없이 검사하기](docs/performance.md#다시-빌드하고-확인하기)를 참고하세요.

[기능 명세](SPEC.md) · [어셈블리 실험](docs/assembly.md) · [재조립 방법](scripts/asm/REBUILD.md)

### 릴리스 만들기

1. `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`의 버전을 함께 올립니다. `package-lock.json`과 `src-tauri/Cargo.lock`의 앱 버전도 확인합니다.
2. 위 순서로 빌드한 다음 `npm run media:check`와 `node scripts/package-release.mjs`를 실행합니다.
3. 빌드한 커밋에 `v버전` 태그를 붙입니다. GitHub 릴리스에 같은 버전의 앱 소스와 `src-tauri/target/release/publish/`의 설치판, 포터블판, 내장 코덱 소스 ZIP, `SHA256SUMS.txt`를 제공합니다.
4. 이 문서의 다운로드 링크와 버전별 사용 안내를 새 릴리스에 맞게 갱신합니다.

## 라이선스

Copyright (C) 2026 JJ · [GPL-3.0-or-later](LICENSE)

설치판과 포터블판은 사용 안내와 라이선스 전문을 `README.txt`에 모아 제공합니다. **설정 → 정보 → 오픈소스 라이선스**에서 인터넷 연결 없이 검색하고 저장할 수 있습니다.

[OpenCam 1.2.9 소스](https://github.com/OpenCam-dot/OpenCam/tree/v1.2.9) · [내장 코덱 소스 ZIP](https://github.com/OpenCam-dot/OpenCam/releases/download/v1.2.9/OpenCam_1.2.9_media-source.zip)

[사용한 부품과 저작권 표시](THIRD_PARTY_NOTICES.md) · [라이선스 전문](THIRD_PARTY_LICENSES.txt) · [내장 코덱 고지](media/NOTICES.txt) · [초해상도 모델 라이선스](src-tauri/models/LICENSE-ESPCN.txt)

[빌드 스크립트](scripts/readme.mjs)가 위 원문들을 모으므로 수정할 때는 저장소의 원본을 고쳐 주세요.
