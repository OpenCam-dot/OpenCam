# OpenCam 내장 영상 도구

OpenCam 1.2.11의 Windows x64용 빌드는 동영상 작업에 쓰는 FFmpeg 9.1과 코덱을 하나의 실행 파일에 연결한다. PC에 설치된 FFmpeg를 검색하거나 실행 중에 코덱 파일을 풀지 않는다. 화면을 표시하려면 WebView2 Runtime이 필요하다.

## 동작과 지원 범위

- 녹화 영상은 H.264로, 선택한 PC 소리는 AAC로 압축하고 녹화가 끝날 때 MP4에 합친다. 기본으로 NVIDIA, Intel, AMD 순으로 한 장을 저장해 보고 사용할 수 없으면 CPU의 x264를 쓴다. GPU 사용에는 해당 장치와 드라이버가 필요하다. 설정에서 GPU 우선 사용을 끄면 바로 CPU를 쓴다.
- 편집한 영상은 MP4 외에 WebM(VP9)과 움직이는 AVIF(AV1)로 저장할 수 있다. 동영상을 편집기로 가져올 때는 영상 프레임만 읽는다.
- MP4·MOV·WebM·MKV·AVI·WMV·FLV·MPEG·TS 등의 파일을 읽는다. 대표적인 지원 압축 방식은 H.264, HEVC, VP8·VP9, AV1, MPEG-1·2·4, WMV, MJPEG, ProRes다. 일부 특수 코덱과 암호화된 파일은 열리지 않을 수 있다. 정확한 구성은 [compile.sh](compile.sh)에 있다.
- 앱은 현재 실행 파일을 `--opencam-media` 인수로 호출한다. 창과 전역 단축키를 만들기 전에 [lib.rs](lib.rs)에서 작업을 분리한다. 영상과 소리를 동시에 인코딩할 때는 각 작업마다 OpenCam 프로세스가 생긴다. 코덱의 전역 상태와 종료 처리가 분리되고, 기존 파이프와 취소 동작을 그대로 쓸 수 있다.
- NVIDIA에서 MP4만 저장하는 일부 60 FPS 녹화는 [GPU 작업 모드](gpu.cpp)를 쓴다. 본체는 `--opencam-gpu`로 시작한 프로세스에만 D3D11 공유 핸들을 복제해 준다. 화면은 GPU에 두고 파이프로는 시작 설정과 각 장의 반복 횟수만 보낸다. 이 작업 모드는 별도로 화면을 캡처하지 않는다. [조건과 실측](../docs/mp4-gpu-recording-2026-12-16.md)
- FFmpeg 명령 처리부의 진입점만 바꾸고 Rust가 전달한 UTF-8 인수를 사용한다. 파일과 파이프만 열도록 구성했다. 네트워크, 카메라와 마이크 입력, FFplay, FFprobe는 빌드에서 제외했다.

## 빌드와 검사

Windows x64, Git for Windows의 Bash, Python 3.11 이상, zstd를 지원하는 Windows tar, MSVC용 Rust와 Visual Studio C++ 빌드 도구, Node.js를 사용한다. FFmpeg의 빌드 도구가 긴 경로와 공백에 민감하므로 짧고 공백이 없는 경로에 저장소를 두는 편이 좋다.

```powershell
npm ci
npm run media:build
npm run build
cargo build --release --locked --manifest-path src-tauri/Cargo.toml --bin opencam --features tauri/custom-protocol
npm run media:check
```

- [packages.json](packages.json)의 원본과 도구를 받아 SHA-256을 확인한다. 다운로드는 `src-tauri/target/media/archives`, 구성마다 다른 빌드 폴더는 `src-tauri/target/media-*`, 연결할 라이브러리는 `src-tauri/target/media/out`에 둔다. 처음 한 번과 구성 변경 또는 빌드 폴더 정리 후에 `npm run media:build`를 실행한다. 확인한 다운로드가 있으면 다시 받지 않는다.
- `gpu.cpp`를 추가하거나 수정하면 `npm run media:build`를 다시 실행한다. 기존 FFmpeg 빌드와 함께 연결한다. MSVC용 `opencam_media.lib`는 Rust가 제공하는 rust-lld로 연결한다. 어셈블리 재조립은 코덱과 같은 LLVM-MinGW와 `libopencam_media.a`를 쓴다. 두 라이브러리는 빌드에만 필요하다. [재조립 안내](../docs/assembly.md)
- `media:check`는 각 실행 파일만 한글과 공백이 있는 임시 폴더에 복사하고 실행할 때 PATH를 비운다. 0.6초짜리 합성 화면과 신호음으로 저장·합치기·다시 읽기를 확인한다. 실제 화면과 소리 장치를 쓰지 않는다. NVIDIA 장치에서 가속 저장도 확인하려면 명령 끝에 `--nvidia`를 붙인다.

## 소스와 배포

이 빌드는 `--enable-gpl --enable-version3`를 사용하며 `--enable-nonfree`는 쓰지 않는다. FFmpeg 원본은 그대로 두고 [worker.mk](worker.mk), [entry.h](entry.h), [arguments.h](arguments.h)로 OpenCam에 연결한다.

- `npm run media:sources`는 [sources.json](sources.json)과 빌드용 목록에서 버전과 SHA-256을 확인해 `src-tauri/target/media/media-source.zip`을 만든다. FFmpeg 원본, MSYS2 라이브러리별 소스와 빌드 규칙·패치, GPU 헤더, MinGW-w64 소스, OpenCam의 연결 코드를 포함한다. 일부 소스 패키지는 원본 Git 저장소 형식이며 해당 패키지의 PKGBUILD에 쓸 커밋이 적혀 있다.
- 같은 릴리스의 OpenCam 전체 소스에 위 zip을 풀면 빌드 폴더에 원본 소스가 놓인다. 라이브러리를 직접 고치려면 해당 MSYS2 소스 패키지의 PKGBUILD로 CLANG64 패키지를 다시 만들고 [packages.json](packages.json)에 새 파일 위치와 해시를 지정해 다시 빌드한다. 도구 모음의 출처는 [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261202)다.
- 버전을 바꿀 때는 바이너리와 소스 목록, [저작권 고지](NOTICES.txt), 실제 빌드 구성을 함께 확인한다. [릴리스 절차](../README.md#직접-빌드하기)에 따라 해당 커밋 소스와 내장 부품 소스를 모두 제공한다. 외부 배포 전에는 배포 지역과 용도에 따른 코덱 특허 조건도 별도로 검토한다.
