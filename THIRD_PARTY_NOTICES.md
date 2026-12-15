# 함께 쓰는 부품과 라이선스 (Third-party notices)

OpenCam은 GPL-3.0-or-later로 배포합니다 ([LICENSE](LICENSE)). 아래 부품을 함께 씁니다.

| 부품 | 쓰는 곳 | 라이선스 |
|---|---|---|
| [libimagequant](https://github.com/ImageOptim/libimagequant) (`imagequant` crate) | GIF·APNG 256색 줄이기 | GPL-3.0-or-later |
| [TF-ESPCN](https://github.com/fannymonori/TF-ESPCN) 학습 가중치 | 고품질 확대(초해상도) | Apache-2.0 ([LICENSE-ESPCN.txt](src-tauri/models/LICENSE-ESPCN.txt)) |
| [Tabler Icons](https://github.com/tabler/tabler-icons) (`@tabler/icons-react`) | 화면 아이콘 | MIT, Copyright (c) 2020-2024 Paweł Kuna |
| [Tauri](https://tauri.app) | 창·웹뷰 | MIT 또는 Apache-2.0 |
| [React](https://react.dev) | 화면 | MIT, Copyright (c) Meta Platforms, Inc. and affiliates |
| [libwebp](https://chromium.googlesource.com/webm/libwebp) (`libwebp-sys2`, `webp-animation`) | WebP 저장 | BSD-3-Clause (Copyright (c) 2010, Google Inc.) / MIT 또는 Apache-2.0 |
| [image](https://github.com/image-rs/image), [gif](https://github.com/image-rs/image-gif), [png](https://github.com/image-rs/image-png) | 그림 읽기·쓰기 | MIT 또는 Apache-2.0 |
| [fast_image_resize](https://github.com/Cykooz/fast_image_resize) | 크기 바꾸기 | MIT 또는 Apache-2.0 |
| [windows](https://github.com/microsoft/windows-rs) | 화면 캡처·창 다루기 | MIT 또는 Apache-2.0 |
| [FFmpeg](https://ffmpeg.org/) 9.1 | 동영상 읽기·저장, AAC 변환, MP4에 소리 합치기 | 이 빌드는 GPL-3.0-or-later |
| [x264](https://www.videolan.org/developers/x264.html) | H.264 소프트웨어 저장 | GPL-2.0-or-later |
| libvpx, libaom | WebM의 VP9, AVIF의 AV1 | BSD 계열. 각 프로젝트의 PATENTS 포함 |
| zlib | 압축 | Zlib |
| Intel oneVPL, NVIDIA Video Codec SDK 헤더, AMD AMF 헤더 | 지원하는 그래픽 장치에서 H.264 저장 | MIT 및 동봉한 고지 |
| LLVM 런타임, MinGW-w64, winpthreads | Windows 실행 지원 | Apache-2.0 WITH LLVM-exception 및 각 부품의 고지 |

그 밖의 Rust·npm 부품은 `src-tauri/Cargo.lock`, `package-lock.json`에 적힌 버전을 씁니다. MIT·Apache-2.0이 대부분이고
BSD·Zlib·BSL-1.0·Unicode-3.0·MPL-2.0 부품도 있으며, 모두 GPL-3.0과 함께 배포할 수 있는 라이선스입니다.

설치판과 포터블판에서는 저작권 표시와 라이선스 전문을 `README.txt` 한 파일에서 읽을 수 있습니다.
일반 앱의 **설정 → 정보 → 오픈소스 라이선스**에서도 같은 문서를 읽고 저장할 수 있습니다.
위 표의 상대 경로는 소스 저장소 기준입니다. Rust·npm 부품을 바꾸면 `node scripts/third-party-licenses.mjs`로
[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt)를 다시 만듭니다.

FFmpeg와 영상 코덱은 실행 파일에 정적으로 연결합니다. [영상 도구 저작권과 라이선스](media/NOTICES.txt)도 `README.txt`에 포함합니다. 사용한 소스와 빌드 방법은 같은 버전의 OpenCam 소스와 릴리스의 `media-source.zip`에서 확인할 수 있습니다. [빌드 안내](media/README.md)
