# OpenCam

화면을 녹화해 GIF·WebP·APNG·MP4·WebM·AVIF로 저장하고 편집하는 Windows 프로그램입니다. (0.2.8)

*Screen recorder and GIF/video editor for Windows. The UI is in Korean.*

> Windows x64 녹화와 GIF 저장 성능을 확인하는 실험판입니다. **녹화는 기본 무제한**입니다. 녹화창의 **무제한**을 눌러 5분 등 원하는 시간을 고르면 이번 녹화만 자동으로 끝납니다. MP4 바로 저장 중에는 저장 공간이 부족해지면 알려 줍니다.
>
> 새 설정에서는 MP4를 저장할 때 사용할 수 있는 GPU를 먼저 찾고, 편집용 메모리 한도는 PC에 맞춰 자동으로 정합니다. 두 항목 모두 **설정 → 녹화**에서 바꿀 수 있습니다. 파일 관리에서 큰 동영상은 첫 장면으로 미리 볼 수 있습니다.
>
> [긴 녹화 설정과 저장 공간 경고](docs/performance.md#mp4를-1분-넘게-녹화하려면) · [GPU 가속과 녹화 설정](docs/performance.md) · [어셈블리 실험](docs/assembly.md) · [다시 조립하는 법](scripts/asm/REBUILD.md)
>
> 아래 다운로드는 정식판입니다.

## 다운로드

[Releases](https://github.com/OpenCam-dot/OpenCam/releases)에서 설치판과 포터블판 중 하나만 받으세요. 두 버전 모두 녹화와 편집을 지원합니다.

- `OpenCam_x.y.z_x64-setup.exe`: 설치 파일. 시작 메뉴에 등록되고 "앱 및 기능"에서 지울 수 있습니다.
- `OpenCam_x.y.z_x64_portable.zip`: 설치 없이 압축만 풀어 실행하는 버전.

**필요한 것**

- Windows 10·11 64비트
- Microsoft Edge WebView2 런타임: Windows 11에는 기본으로 들어 있습니다. 설치 파일은 없으면 인터넷으로 받아 함께 설치하고,
  포터블 버전은 미리 설치되어 있어야 합니다.

**처음 실행할 때 "Windows의 PC 보호" 창이 뜹니다.** 코드 서명을 하지 않은 프로그램이라서입니다.
"추가 정보 → 실행"을 누르면 됩니다.

**저장 위치**

- 저장한 GIF·영상: 기본 `사진\OpenCam` 폴더 (설정에서 바꿀 수 있음)
- 설정: `%APPDATA%\OpenCam\settings.json`. 화면 표시용 웹뷰 데이터는 `%LOCALAPPDATA%\org.opencam.app`에 생깁니다.
- 작업 자동 저장: 편집 중인 프레임을 `%LOCALAPPDATA%\OpenCam\recovery`에 임시로 써 둡니다. 정상적으로 끄면 지우고,
  프로그램이 갑자기 꺼졌으면 다음에 켤 때 빈 편집 화면에서 복구하거나 버릴 수 있습니다(최근 3개까지).
  설정 → 일반의 "작업 자동 저장"을 끄면 쓰지 않습니다.
- 포터블 버전도 설정·웹뷰 데이터·작업 자동 저장 폴더는 PC에 남으니, 완전히 지우려면 함께 지우세요.

실험판과 기존 0.2.8은 설정과 작업 자동 저장 폴더를 함께 씁니다. 두 버전을 번갈아 시험할 때는 작업을 먼저 저장하고 `settings.json`을 따로 복사해 두세요. 실험판에서 설정이 저장된 뒤 기존 버전으로 돌아가면 예전 녹화 시간 제한이 60초로 돌아갈 수 있습니다.

**업데이트**: 켤 때 GitHub 릴리스에서 새 버전이 있는지 확인하고, 있으면 알려 주며 받는 곳을 열어 줍니다.
받기와 설치는 직접 하면 됩니다(설정은 그대로 남습니다). 설정 → 일반의 "켤 때 새 버전 확인"을 끄면 확인하지 않습니다.

**개인정보**: 위의 새 버전 확인(GitHub에서 최신 버전 번호를 받아 오는 것) 말고는 인터넷에 접속하지 않으며,
화면이나 사용 기록 등 어떤 정보도 밖으로 보내지 않습니다.

## 주요 기능

- **녹화**: 가운데가 뚫린 녹화 틀로 영역 지정, 창 찾아 맞추기, 영역 드래그 선택, 모니터 전체 화면, FPS·커서 녹화 설정,
  일시정지, 녹화 중 현재 화면 PNG 저장, 녹화하면서 MP4로 바로 저장(PC 소리 포함 가능)
- **편집**: 프레임 삭제·복사·붙여넣기·순서 바꾸기(Alt+←/→), 홀수·짝수·N번째·비슷한 프레임 지우기, 구간 잘라내기, 시간·속도 조절,
  역재생·왕복, 자르기, 크기·회전, 필터 28종, 텍스트·이미지·말풍선·스티커(등장·퇴장 효과), 그리기, 화면 전환, 줌 애니메이션,
  영상 요약, 고품질 확대(2·3·4배)
- **열기**: GIF·WebP·APNG·동영상·이미지 여러 장, 빈 영상, 콜라주
- **저장**: GIF, WebP, APNG, MP4, WebM, AVIF, PNG 연속 이미지

## 단축키

**녹화 틀**

| 키 | 하는 일 |
|---|---|
| F2 | 녹화 / 정지 (녹화 틀이 떠 있을 때, 설정에서 바꿀 수 있음) |
| F3 | 일시정지 |
| Ctrl+S | 녹화 중 지금 화면을 PNG로 저장 |
| Ctrl+Shift+F | 녹화할 창 찾아 맞추기 |
| Ctrl+Shift+D | 영역 드래그로 선택 |
| 방향키 | 녹화 틀 옮기기 (누르고 있으면 빨라짐) |
| Ctrl+Shift+1~4 / Ctrl+1~4 | 녹화 틀 위치 저장 / 불러오기 |

F2·F3는 OpenCam이 켜져 있는 동안 다른 프로그램보다 먼저 받습니다(예: 탐색기의 F2 이름 바꾸기). 불편하면 설정에서 바꾸세요.

**편집 창**

| 키 | 하는 일 |
|---|---|
| Space | 미리보기 재생 / 정지 |
| ← / → , Home / End | 이전·다음·처음·끝 프레임 (Shift를 같이 누르면 범위 선택) |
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

## 실험판의 동영상 열기와 MP4·WebM·AVIF 저장

이 브랜치에서 빌드한 OpenCam은 [FFmpeg](https://ffmpeg.org)를 실행 파일에 포함합니다. MP4 녹화와 소리 합치기, 동영상 불러오기, WebM·AVIF 저장에 별도 설치나 호환 패치가 필요 없습니다.

- 영상이나 소리를 처리하는 동안 작업 관리자에 OpenCam이 여러 개 보일 수 있습니다. 작업이 끝나면 해당 프로세스도 종료됩니다.
- 동영상은 같은 확장자라도 압축 방식에 따라 열리지 않을 수 있습니다. [지원 범위와 빌드 방법](media/README.md)을 참고하세요.

## 직접 빌드하기

Windows x64에서 [Node.js](https://nodejs.org), [Rust](https://rustup.rs), Git for Windows, Python 3.11 이상을 사용합니다.

```
npm install
npm run media:build    # 처음 한 번, 또는 내장 영상 도구의 버전이나 구성이 바뀌었을 때
npm run tauri dev      # 개발용 실행
npm run tauri build    # 설치 파일 만들기 (src-tauri/target/release/bundle)
```

- 화면 코드는 `npm test`와 `npm run build`로 검사합니다.
- `cargo test`와 Windows의 `npm run asm:test`는 실제 PC에서 재생되는 소리를 잠깐 받는 검사 3개를 포함합니다. 소리 장치 없이 검사하는 명령은 [녹화·저장 검사 방법](docs/performance.md)에 있습니다.
- 배포용 본체를 빌드한 뒤 `node scripts/package-release.mjs --portable-only`를 실행하면 새 폴더에 포터블 ZIP만 만듭니다. 압축을 풀면 `OpenCam.exe`와 `README.txt`가 있습니다.
- 기능 목록과 동작 규칙은 [SPEC.md](SPEC.md)에 있습니다.

**릴리스 만들기** (관리자용)

1. `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`의 버전을 올립니다.
2. 빌드하고 릴리스 파일을 묶습니다.
   ```
   npm run media:build
   npm run tauri build
   npm run media:check
   node scripts/package-release.mjs
   ```
3. 빌드한 커밋에 `v버전` 태그를 붙입니다. 해당 GitHub 릴리스에서 같은 버전의 앱 소스와
   `src-tauri/target/release/publish/`의 설치 파일, 포터블 zip, 내장 영상 도구 소스 zip, `SHA256SUMS.txt`를 함께 제공합니다.
   켜져 있는 OpenCam은 최신 릴리스의 태그 번호를 보고 새 버전을 알립니다.

## 라이선스

Copyright (C) 2026 JJ

이 실험판의 설치판과 포터블판은 사용 안내, 저작권 고지와 라이선스 전문을 **README.txt** 하나로 제공합니다.
실행 파일만 옮겨도 **설정 → 정보 → 오픈소스 라이선스**에서 인터넷 연결 없이 문서 전체를 검색하고 저장할 수 있습니다.

[GPL-3.0-or-later](LICENSE). 함께 쓰는 부품과 그 라이선스는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에,
각 부품의 저작권 표시와 라이선스는 [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt), [내장 영상 도구 고지](media/NOTICES.txt), [초해상도 모델 라이선스](src-tauri/models/LICENSE-ESPCN.txt)에 있습니다.
[빌드 스크립트](scripts/readme.mjs)가 이 원문들을 모으므로 문서를 수정할 때는 저장소의 원본을 고쳐 주세요.
