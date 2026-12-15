# OpenCam 어셈블리 다시 조립하기

이 폴더에서 아래 명령을 실행한다. Git 저장소, Cargo 의존성, npm 패키지는 필요 없다. 실행 파일이 같은 이름으로 다시 만들어지므로 수정 전 원본은 따로 보관한다.

## LLVM-MinGW로 조립하는 방법

내장 코덱과 같은 [LLVM-MinGW 20261202 UCRT](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261202)의 `bin` 폴더를 PATH에 넣는다. Windows에서 코덱을 준비했다면 저장소 루트에서 `python -X utf8 -B media/prepare.py --llvm-bin`으로 경로를 확인할 수 있다. Linux에서도 같은 명령으로 Windows 실행 파일을 만들 수 있다.

```sh
x86_64-w64-mingw32-clang -c -march=x86-64 -o opencam.o opencam.s
x86_64-w64-mingw32-clang "@link.txt" "-Wl,--no-insert-timestamp" -o OpenCam.exe
```

- 테스트 묶음은 마지막 파일 이름을 `OpenCam-tests.exe`로 바꾼다. `native.txt`가 있는 녹화기 묶음은 `OpenCam-native.exe`로 바꾼다. 녹화기는 WebView2가 필요 없다.
- `link.txt`에는 코드 한 묶음과 외부 라이브러리, Windows 리소스를 연결하는 순서가 들어 있다. `lib/`는 그대로 둔다.
- Windows 10·11 x64에서 일반 본체와 본체 테스트를 실행하려면 `WebView2Loader.dll`을 실행 파일 옆에 두고 WebView2 Runtime을 설치한다.
- `.\OpenCam-tests.exe --test-threads=1`은 PC에서 재생되는 소리를 잠깐 받는 검사 3개를 포함한다. 소리 장치 없이 검사하려면 `.\OpenCam-tests.exe --skip direct_recording_with_sound --skip real_device_gives --skip a_capture_that_never_finished --test-threads=1`을 실행한다.
- 서명하지 않은 실험 빌드다. 정식판과 설정·복구 폴더를 공유한다. 두 버전을 동시에 실행하지 말고 중요한 작업은 먼저 저장한다. FFmpeg는 `lib/libopencam_media.a`를 통해 실행 파일에 포함한다.

## 기호 찾기와 나눠서 편집하기

`opencam-symbols.tsv`와 `symbols.tsv`에 각각 OpenCam 관련 기호와 전체 기호의 원래 줄 번호가 있다. `opencam.s`는 AT&T 문법이다. 복사해 둔 뒤 고친다. Windows 예외 처리를 위한 `.seh_*` 지시문을 함께 보존한다.

한 파일이 너무 크면 **원본을 고치기 전에** Node.js 24로 `node parts.mjs`를 한 번 실행한다. `parts.s`와 `parts/`가 이미 있으면 이 단계는 건너뛴다. 기존 분할 파일은 덮어쓰지 않는다.

- `parts.tsv`에서 기호의 파일 이름과 파일 안의 줄 번호를 찾는다. `parts/kernels/`에 직접 작성한 x64 독립 함수가 모여 있다. 나머지 코드는 기호에 등장하는 모듈에 따라 나뉜다. 최적화 과정에서 다른 함수에 합쳐진 코드도 있다.
- `parts/`에서 수정한 다음 위 첫 명령의 마지막 인자를 `parts.s`로 바꾼다. 이 파일에 적힌 순서대로 모든 조각을 한 번에 조립한다. 원래의 `opencam.s`와 나눈 파일은 서로 자동으로 갱신되지 않는다.
- 재조립할 때 웹 화면은 처음 빌드한 내용이 리소스로 들어간다. React 화면이나 WebAssembly 원본을 바꿀 때는 프로젝트에서 `npm run asm:build`로 새 묶음을 만든다.

## Node.js로 두 명령을 한 번에 실행하기

- `node rebuild.mjs`로 LLVM-MinGW의 Clang을 부른다. 실행 파일의 경로는 환경 변수 `OPENCAM_ASM_CC`로도 지정할 수 있다.
- 별도 설치한 `llvm-mc`로 조립하려면 `node rebuild.mjs --llvm`을 쓴다. 조립기 경로는 `OPENCAM_ASM_MC`로 지정할 수 있다. 이때도 연결은 LLVM-MinGW로 한다.
- `llvm-mc --version`과 묶음의 `rustc.txt`에서 LLVM 버전을 비교한다. LLVM 23으로 만든 코드의 `.seh_startepilogue` 등을 LLVM 19가 읽지 못한다. 이 경우 LLVM 23을 쓰거나 `--llvm`만 빼고 기본 조립기로 다시 시도한다. 예외 처리 지시문은 지우지 않는다.
- 두 명령 모두 `--parts`를 덧붙이면 나눈 파일을 쓴다. 기본 입력은 `opencam.s`다.
