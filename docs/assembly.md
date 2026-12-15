# Windows x64 어셈블리 실험

기준은 OpenCam 0.2.8의 `bc44b6f`다. `experiment/x86-64-asm`에서 시작해 현재 `experiment/gpu-native-performance`에서 이어가는 실험이다. 정식판과 분리하고 원격 저장소에는 사용자가 직접 올린다.

## 어디까지 바꿨나

| 구분 | 현재 상태 | 고칠 곳 |
|---|---|---|
| Windows 본체 | 릴리스 실행 파일에 쓰이는 Rust 코드와 함께 최적화된 Rust 의존성을 하나의 x86-64 어셈블리 파일로 출력한다. 이 파일을 다시 조립하고 라이브러리를 연결해 실행 파일을 만든다. | 빌드 결과의 `opencam.s` 또는 원본 `src-tauri/src/` |
| 픽셀과 소리 계산 | 직접 쓴 x64 함수 64개와 인라인 어셈블리를 실제 편집·녹화·저장 경로에 연결했다. | [simd](../src-tauri/src/simd/)와 [bgra.rs](../src-tauri/src/capture/bgra.rs) |
| 편집 화면 | 재생 시간 누적, 선택 범위 양 끝, 정렬된 선택 구간 묶기, 효과 변화 지점을 WebAssembly로 계산한다. | [timeline.wat](../src/asm/timeline.wat) |
| 창, 메뉴와 입력 | React와 TypeScript가 WebView2에서 계속 실행된다. 화면 번들은 본체에 리소스로 들어간다. | [src](../src/) |

직접 작성한 어셈블리와 컴파일러가 생성한 코드는 구분한다. 창·장치 제어, 파일 읽기, 편집 이력 등의 원본 Rust는 유지했다. 최적화하면서 사라진 함수와 개발 전용 코드까지 기계적으로 일대일 변환한 것은 아니다. FFmpeg와 코덱은 [정적 라이브러리](../media/README.md)로 연결한다. 재조립 묶음에는 `lib/libopencam_media.a`가 들어간다.

## 원본 프로젝트에서 실행 파일 만들기

Node.js 24, Rust 2024판을 지원하는 도구 모음, [내장 코덱 빌드 도구](../media/README.md)가 필요하다. Windows에서는 `media:build`가 받은 LLVM-MinGW를 자동으로 찾는다. 내장 코덱과 같은 UCRT와 예외 처리 라이브러리를 쓰기 위해 조립판은 Rust의 `gnullvm` 대상을 사용한다. 일반 앱은 기존대로 MSVC로 만든다.

```sh
npm ci
npm run media:build
rustup target add x86_64-pc-windows-gnullvm
npm run asm:build
npm run asm:test -- --no-run
```

- `media:build`는 Windows x64에서 실행한다. 다른 운영체제에서는 준비한 `src-tauri/target/media/out/libopencam_media.a`를 같은 경로로 복사하고 [LLVM-MinGW 20261202 UCRT](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261202)의 `bin` 폴더를 PATH에 넣는다. 직접 지정하려면 환경 변수 `OPENCAM_ASM_CC`에 `x86_64-w64-mingw32-clang`의 경로를 적는다.
- `asm:build`는 화면을 빌드한 뒤 본체를 최적화하고 재조립한다. `src-tauri/target/asm/app-…`에 `OpenCam.exe`와 `WebView2Loader.dll`이 생긴다. 두 파일은 같은 폴더에 둔다. 실행하려면 Windows x64와 WebView2 Runtime이 필요하다.
- `asm:test`는 테스트가 포함된 본체를 따로 조립한다. Windows에서 `--no-run`을 빼면 `OpenCam-tests.exe`를 실행하며 실제 PC 소리를 잠깐 받는 검사도 포함된다. [소리 장치를 제외하는 명령](performance.md)을 참고한다. 다른 운영체제에서는 `tests-…` 폴더의 실행 파일을 Windows나 Wine으로 확인한다.
- `CARGO_TARGET_DIR`를 설정했으면 그 폴더 아래의 `asm`을 쓴다. 빌드마다 새 폴더를 만들어 수정 중인 어셈블리를 보존한다.
- 재조립 묶음의 `README.txt`에 저작권 고지와 라이선스를 모은다. 조립 방법은 `REBUILD.md`에서 확인한다.
- `npm run asm:build -- --force-rust`와 `npm run asm:test -- --force-rust`는 직접 쓴 x64 계산을 끈다. 일반 Cargo 빌드에서도 `--features force-rust`를 쓸 수 있다. 이 설정은 웹뷰 계산과 컴파일러 자체 최적화에는 영향을 주지 않는다.

## 생성한 어셈블리를 수정해서 다시 조립하기

출력 폴더나 재조립 묶음을 푼 폴더에서 작업한다. **LLVM-MinGW의 `bin` 폴더를 PATH에 넣고** 다음 두 명령으로 본체를 다시 만들 수 있다. Windows에서 코덱을 준비한 뒤 저장소 루트에서 `python -X utf8 -B media/prepare.py --llvm-bin`을 실행하면 이 폴더의 경로가 나온다. 테스트 폴더에서는 마지막 파일 이름을 `OpenCam-tests.exe`로 바꾼다.

```sh
x86_64-w64-mingw32-clang -c -march=x86-64 -o opencam.o opencam.s
x86_64-w64-mingw32-clang "@link.txt" "-Wl,--no-insert-timestamp" -o OpenCam.exe
```

원하는 계산만 찾아 고치려면 다음 순서를 쓴다. [재조립 안내](../scripts/asm/REBUILD.md)는 빌드 결과에도 들어 있다.

1. `opencam-symbols.tsv`에서 함수 이름을 찾아 `opencam.s`의 해당 줄로 간다. `symbols.tsv`에는 의존성 기호도 들어 있다. 함수가 인라인되면 호출한 쪽에 코드가 합쳐진다. 줄 번호는 처음 만들었을 때 기준이다.
2. `opencam.s`를 복사해 둔다. 이 파일은 AT&T 문법이며 저장소의 직접 작성한 `.s`는 Intel 문법이다. 편집할 때 Windows 예외 처리에 필요한 `.seh_*` 지시문을 함께 보존한다.
3. 한 파일이 너무 크면 원본을 고치기 전에 `node parts.mjs`로 나눈다. 이미 `parts.s`가 있으면 이 단계는 생략한다. `parts.tsv`에서 기호를 찾아 해당 파일을 고친 뒤 위 조립 명령 마지막 인자로 `parts.s`를 쓴다. 원본과 나눈 파일은 서로 독립적이다.
4. 명령 두 개를 한 번에 실행할 때는 `node rebuild.mjs`를 쓴다. `--parts`를 덧붙이면 나눈 파일을 쓴다. 같은 폴더의 실행 파일이 새 결과로 바뀐다.

`rebuild.mjs`는 기본으로 Clang의 조립기를 사용한다. 별도로 설치한 `llvm-mc`를 쓰려면 `--llvm`을 붙인다. 이때 `rustc.txt`에 적힌 LLVM과 같은 버전대를 권장한다. LLVM 19는 LLVM 23으로 만든 코드의 일부 Windows 예외 처리 지시문을 읽지 못한다. 링커는 `link.txt`에 적힌 순서대로 `lib/` 안의 라이브러리와 리소스를 연결한다. 일반 컴파일 결과와 재조립 결과의 코드 배치나 바이트는 달라질 수 있다.

## 직접 작성한 계산

| 위치 | 연결한 기능 |
|---|---|
| `capture/bgra.rs`, `screen.rs`, `scan.s`, `transpose.s`, `reverse.s` | 화면의 BGRA 변환, 커서 타일의 알파 보존, HDR 색상 표 읽기, 90도·180도·270도 돌린 모니터 일부 복사 |
| `screen.s` | MP4용 RGB24 변환과 현재 화면 복원, 직전 화면과 비교, 돋보기, 출력이 1MiB 이하일 때 픽셀을 섞지 않는 1/2·1/3·1/4 축소 |
| `compare.s`, `palette.s` | 영상 요약의 표본 비교, 녹화 화면 비교, 바뀐 픽셀 수, 투명 테두리 자르기, GIF 변경·삭제 영역과 연속 색 묶기, GIF·APNG 팔레트 검색 |
| `alpha.s`, `scale.rs`, `rotation.s` | 그리기·텍스트·이미지 합성, 등장·퇴장 때 투명도·배율·회전 변화, 줌, 알파 검사, 흐리기 전후 알파 계산, 콜라주, 동영상·JPEG·BMP 배경 처리 |
| `color.s`, `tone.s`, `scan.s` | 카툰 윤곽선, 반전, 흑백, 판화, 채도, 세피아, 단색·두 색, 밝기와 색상 표, 화이트밸런스, 크로마키, 지우개, 모자이크, 아스키 아트, 콜라주 모서리 |
| `mix.s`, `median.s`, `blur.s`, `shade.s` | 비네팅·배경 흐림·줌 그림자, 페이드와 화면 전환, 잔상, 선명하게, 틸트 시프트, 뽀샤시, 노이즈 감소, 상자 흐리기 |
| `transpose.s`, `reverse.s` | 90도·180도 회전, 좌우 반전, 흐리기용 행·열 교환 |
| `compute.s` | 1~8채널 정수·실수 소리를 16비트 스테레오로 변환, ESPCN 확대 모델의 곱셈과 누적 |
| `conv64.s`, `conv_three.s`, `restore.s` | 초해상도에서 반복되는 입력 읽기 줄이기, 모델이 계산한 밝기와 원본 색을 합치기 |

- CPU와 운영체제의 AVX2 지원을 실행 중 확인한다. 픽셀 수를 세는 경로는 POPCNT도 확인한다. 지원하지 않거나 한 묶음에 못 미치는 끝부분은 Rust로 계산한다.
- Rust에서 슬라이스 길이와 크기 곱을 확인한다. `x64.rs`의 독립 함수는 Windows x64 호출 규약을 따른다. 인라인 코드가 변경하는 레지스터는 컴파일러에 알려 준다.
- 흐리기에서는 알파를 먼저 곱한다. 정수 나눗셈은 나머지를 검사해 몫을 보정한다. GIF는 알파 128 경계, 비슷한 색 기준, 다음 프레임의 투명 영역, 팔레트의 같은 거리 처리 순서를 유지한다.
- MP4 전용 녹화는 일반 화면을 바로 RGB24로 바꾼다. 커서는 아이콘 영역만 GDI와 주고받고, 회전·HDR 변환은 최대 64줄씩 기존 계산을 거친다. 편집용 녹화는 같은 화면을 합칠 때만 직전 원본과 비교한다. 한 모니터에서 한 번에 채우는 일반 화면이고 커서 효과가 없을 때는 첫 차이를 찾을 때까지 쓰기를 미룬다.
- GIF는 한 줄에서 바뀐 부분과 지울 부분을 함께 구한다. 같은 색이 이어지는 구간은 4,096픽셀까지 색 번호와 길이를 4바이트에 담는다. 팔레트에서 반복되는 색은 한 번만 찾고, 처음부터 색이 대부분 다르거나 262,144색을 넘으면 목록 없이 직접 찾는다. AVX2에서 후보가 32색 이상이고 4,096번 이상 찾을 때만 최대 256KiB의 계산표를 만든다. 색을 줄일 때는 원본을 빌려 쓴다.
- 바뀐 영역은 직전 그림과 비교해야 해서 순서대로 찾는다. 작업 하나가 압축하는 동안 다른 작업은 다음 그림을 준비할 수 있다. 동시에 색을 줄일 원본은 최대 192MiB(4K 6장)로 제한하되 큰 그림 한 장은 허용한다. 압축 결과는 이 장수의 두 배까지 모아 원래 순서대로 쓴다. 압축기, 색 번호, 비교용 그림과 작업용 메모리는 별도다.
- GIF는 256픽셀 이상인 그림에서 여덟 곳을 살핀다. 같은 색이 평균 다섯 칸 이상 이어지면 이웃한 64쌍을 한 번에 비교한다. 표본은 방식만 고르며 실제 색이 바뀌는 자리는 모두 확인한다. 색이 너무 자주 바뀌거나 AVX2가 없으면 원래의 한 칸씩 확인하는 방법을 쓴다.
- GIF에서 화면 전체를 저장할 때와 APNG의 256색 팔레트를 만들 때는 압축을 푼 원본을 그대로 읽는다. APNG는 팔레트끼리 가장 비슷한 색을 찾는 계산을 가속하고 색 번호를 바꾸는 반복문은 Rust에 둔다.
- WebAssembly는 한 번에 최대 16 MiB의 작업 공간을 사용한다. 작은 목록, 지원하지 않는 웹뷰, 할당 실패에는 TypeScript 계산을 쓴다. 콘텐츠 보안 정책에는 WebAssembly 컴파일을 허용하는 `'wasm-unsafe-eval'`을 추가했다. JavaScript 문자열 실행은 계속 차단한다.
- `timeline.wat`를 고치면 WABT의 `wat2wasm`이 있는 환경에서 `npm run asm:wasm`으로 `timeline.generated.ts`를 갱신한다. 평소 빌드에는 WABT가 필요 없다.

## 편집 효과를 추가할 때

- [프로젝트](../src-tauri/src/project.rs)에서 시간에 따라 결과가 바뀌지 않는 효과는 `map_unique`를 쓴다. 같은 압축 데이터를 공유하는 복제 프레임은 한 번만 처리하고, 시간과 효과 기록은 각각 유지한다. 애니메이션에는 각 프레임의 가운데 시각을 쓰는 `map_timed_now`가 있다. 두 함수 모두 호출하는 쪽에서 먼저 되돌리기 지점을 한 번 만든다.
- [그림 합성](../src-tauri/src/effects.rs)은 `Overlay::prepare`로 투명 여백을 한 번 찾는다. 배율과 각도가 그대로면 보이는 구간만 합치고, 완전히 불투명하면 그대로 복사한다. 그리기·삽입은 반올림하고 콜라주는 소수점 아래를 버린다.
- [확대·회전](../src-tauri/src/simd/scale.rs)은 Rust에서 원본 길이와 좌표 범위를 확인한다. 확대는 가로로 섞은 두 줄을 재사용한다. 회전은 가로·세로 번호를 원본 안으로 제한한 뒤 이웃 네 칸을 읽고, 그림 밖은 투명하게 처리한다. 투명 픽셀에 남은 색이 번지지 않게 알파를 곱한 뒤 섞고 마지막에 한 번 반올림한다.
- 픽셀마다 효과 세기가 다르면 [`mask_rgb`](../src-tauri/src/simd/mix.rs)에 한 줄의 세기를 넘긴다. 원본의 밝기를 바꾸거나 두 그림을 섞을 수 있다. 알파는 유지한다.

## 검사와 시간 비교

[기존 기능 속도 비교](assembly-measurements.md)에 바로 전 버전과 비교한 작업별 시간, 실제 저장 시간과 채택하지 않은 방법을 정리했다. 두 버전 모두 이미 쓰던 어셈블리를 켠 상태다.

```sh
npm run asm:check
npm run asm:compare
npm run asm:compare -- --overlays
npm run asm:compare -- --overlays --force-rust
npm run asm:compare -- --recent --wide-gif --apng --overlays --repeat
npm run asm:existing -- --repeat
npm run asm:existing -- --repeat --4k
npm run asm:existing -- --force-rust
npm run asm:bench -- --native --repeat
npm run asm:bench -- --native --repeat --4k
npm run asm:bench:web
```

- `asm:check`는 캡처·픽셀·소리 계산을 기본 경로와 Rust 전용 경로로 각각 실행하고 화면 테스트를 돌린다. Linux와 Windows x64에서는 버퍼 양쪽에 접근을 막은 메모리를 두고 범위를 넘어 읽거나 쓰는지도 검사한다. Linux에 QEMU가 있으면 `-- --qemu`를 붙여 AVX2 지원 전후 CPU에서 비교한다. `--msvc`는 Rust의 x64·ARM64 Windows MSVC 대상을 설치한 경우 해당 계산 모듈을 오브젝트로도 컴파일한다.
- `asm:compare`에는 `bc44b6f` 기록이 있는 로컬 Git 저장소가 필요하다. 따로 받은 Git 번들을 복원해도 된다. 두 버전의 실제 화면 복사·소리 변환·편집·저장 코드를 임시 폴더에서 빌드하고 결과를 바이트별로 비교한다. GIF 저장은 실행 순서를 번갈아 바꾸며 10회 중앙값을 낸다. `-- --force-rust`로 실험판의 Rust 경로도 원본과 비교한다.
- `--overlays`를 붙이면 1920×1080 화면 12장에 그림을 얹거나 일부를 확대한다. 예열 한 번을 빼고 각 작업을 10회씩 번갈아 재며 매번 픽셀·표시 시간·효과 기록을 비교한다. 시간에는 프레임 압축 풀기와 다시 압축하기가 포함된다. 화면에서 그림을 보내는 시간, 미리보기와 되돌리기는 제외한다.
- `asm:bench`는 실험판 안에서 직접 쓴 어셈블리를 켰을 때와 껐을 때의 개별 계산을 비교한다. 두 실행 파일 모두 같은 최적화 수준을 쓰며 `--native`는 양쪽 모두에 현재 CPU의 명령어를 허용한다. 입력 복원과 출력 해시 검사는 측정에서 뺀다. 계산 결과의 해시가 다르면 멈춘다. 일반 화면은 1920×1080, `--4k`는 3840×2160이다. 일부 항목은 표시된 크기나 반복 횟수를 고정한다. 매번 순서를 바꿔 두 방식으로 7회씩 두 번 잰다. `--repeat`를 붙이면 이 과정을 3번 반복해 항목별로 42회 중앙값을 낸다.
- `asm:compare -- --recent`는 이번 최적화 직전인 `26387bc`와 비교한다. 두 버전의 어셈블리 이름이 겹치므로 검사용 복사본에서만 기준판 함수 이름에 접두어를 붙인다. `--wide-gif`는 매 프레임 전체가 달라지는 1280×720 화면 12장, `--apng`는 640×360 화면 24장을 256색 APNG로 저장해서 시간과 파일 내용을 비교한다. `--repeat`를 붙이면 저장과 그림 합성을 각 30회씩 잰다.
- `asm:existing`은 `26387bc`와 현재 소스의 같은 함수를 두 파일로 빌드한다. 기존 어셈블리도 양쪽에 켠다. 각 작업을 한 번 예열하고 실행 순서를 앞뒤로 바꿔 버전별 10회, `--repeat`면 30회의 중앙값을 낸다. 기존 결과와 해시가 다르면 멈춘다. 입력 준비와 결과 확인 시간은 뺀다. 기본은 1920×1080, `--4k`는 3840×2160이다. 돋보기·커서·소리·초해상도와 팔레트 표 만들기는 고정 크기를 쓴다. `--force-rust`는 두 버전 모두 앱의 어셈블리를 끈다. `--only=지우개,모자이크`처럼 범위를 좁힐 수도 있다. 로컬 Git 기록과 Cargo 빌드에 필요한 부품이 미리 준비되어 있어야 한다.
- `asm:bench:web`은 같은 로컬 Git 기록에서 타임라인 코드를 읽어 실험판과 비교한다. Node.js에서 4번 예열 후 21회 중앙값을 구한다. 화면 표시 시간은 포함하지 않는다.
- 실제 앱에서 확인할 항목과 측정값은 [작업 기록](TODO.md)에 있다. 실행 파일은 서명하지 않은 실험 빌드다. 정식판과 설정 폴더를 공유하므로 실제 녹화 비교 전에는 정식판을 종료하고 필요한 설정과 작업을 보관한다.
