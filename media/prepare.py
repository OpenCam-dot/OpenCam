"""Windows x64용 OpenCam 내장 코덱을 준비한다. 내려받은 도구는 빌드 폴더 안에서만 사용한다."""
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
MEDIA = ROOT / "src-tauri/target/media"
CACHE = MEDIA / "archives"
PACKAGES = json.loads((HERE / "packages.json").read_text(encoding="utf-8"))
# 바뀐 구성으로 다시 빌드할 때 이전 버전의 헤더나 객체 파일이 섞이지 않게 한다.
RECIPE = ("packages.json", "compile.sh", "worker.mk", "entry.h", "arguments.h")
KEY = hashlib.sha256(b"".join((HERE / f).read_bytes() for f in RECIPE)).hexdigest()[:16]
WORK = MEDIA.with_name("media-" + KEY)
LLVM = WORK / Path(PACKAGES["llvm"][0]).stem
OUT = MEDIA / "out"


def download(item):
    label, (url, digest) = item
    output = CACHE / (url.rsplit("/", 1)[1] + (".tar.gz" if "/tar.gz/" in url else ""))

    def verify(path):
        with path.open("rb") as file:
            if hashlib.file_digest(file, "sha256").hexdigest() != digest:
                raise ValueError(f"{label}의 SHA-256 검증에 실패했습니다. {output.name}")

    if output.exists():
        verify(output)
    else:
        print("다운로드", label, flush=True)
        # 연결이 끊기거나 검증에 실패해도 덜 받은 파일을 남기지 않는다.
        with tempfile.TemporaryDirectory(dir=CACHE) as temp:
            src = Path(temp) / output.name
            with urllib.request.urlopen(url, timeout=100) as response, src.open("wb") as part:
                shutil.copyfileobj(response, part)
            verify(src)
            src.replace(output)
    return label, output


def fetch(packages):
    CACHE.mkdir(parents=True, exist_ok=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        return dict(pool.map(download, packages.items()))


def prepare():
    WORK.mkdir(parents=True, exist_ok=True)
    for name, archive in fetch(PACKAGES).items():
        done = WORK / (PACKAGES[name][1] + ".ok")
        if not done.exists():
            print("압축 해제", name, flush=True)
            subprocess.run(["tar", "-xf", archive, "-C", WORK], check=True)
            done.touch()
    jobs = str(min(os.cpu_count() or 2, 12))
    subprocess.run(["git", "-c", "alias.ocmedia=!bash media/compile.sh",
                    "ocmedia", WORK.name, jobs], check=True, cwd=ROOT)


def tool(name, *arguments, **options):
    return subprocess.run([LLVM / "bin" / f"llvm-{name}.exe", *arguments],
                          cwd=WORK, check=True, **options)


def combine():
    # LLVM의 COFF 라이브러리로 두 Windows 대상에서 같은 코덱을 쓴다.
    runtime = LLVM.relative_to(WORK) / "x86_64-w64-mingw32/lib"
    # FFmpeg 자체를 다시 컴파일하지 않고 GPU 녹화 연결 코드만 갱신할 수 있게 한다.
    subprocess.run([LLVM / "bin/clang++.exe", "-std=c++17", "-O2", "-fno-exceptions",
                    "-Ibuild", "-I" + Path(PACKAGES["ffmpeg"][0]).name.removesuffix(".tar.xz"),
                    "-c", HERE / "gpu.cpp", "-o", "out/gpu.o"],
                   cwd=WORK, check=True)
    tool("ar", "rcs", "out/gpu.a", "out/gpu.o")
    libs = [Path("out/worker.a"), Path("out/gpu.a")]
    for name in ("avdevice", "avfilter", "avformat", "avcodec", "swresample", "swscale", "avutil"):
        libs.append(Path(f"build/lib{name}/lib{name}.a"))
    libs += [Path(f"clang64/lib/lib{name}.a") for name in ("x264", "vpx", "aom", "z", "vpl")]
    libs += [runtime / f"lib{name}.a" for name in ("c++", "c++abi", "unwind")]
    libs += [next(LLVM.glob("lib/clang/*/lib/windows/libclang_rt.builtins-x86_64.a")).relative_to(WORK)]
    # 디버그 기호를 떼면 LLVM의 보조 주소 표가 가리키는 기호 번호도 바뀐다.
    strip = ["--strip-debug", "--remove-section=.llvm_addrsig"]
    for name in ("winpthread", "mingwex"):
        tool("objcopy", *strip, runtime / f"lib{name}.a", f"out/lib{name}.a")
    libs.append(Path("out/libwinpthread.a"))

    def archive(name, parts):
        script = f"create out/{name}\n"
        script += "".join(f"addlib {p.as_posix()}\n" for p in parts)
        tool("ar", "-M", input=(script + "save\nend\n").encode())

    gnu, msvc = "libopencam_media.a", "opencam_media.lib"
    archive(gnu, libs)
    # Tauri는 예외 처리 함수를 MSVC 런타임에서 직접 연결한다.
    # 같은 이름의 DLL 항목이 여럿이라 기호를 보고 해당 항목만 역순으로 뺀다.
    ucrt = Path("out/libucrt.a")
    shutil.copyfile(WORK / runtime / "libucrt.a", WORK / ucrt)
    dll = "api-ms-win-crt-private-l1-1-0.dll"
    symbols = tool("nm", ucrt, stdout=subprocess.PIPE, text=True).stdout
    entries = symbols.split("\n" + dll + ":")[1:]
    for i in range(len(entries), 0, -1):
        if "__NLG_" in entries[i - 1].split("\n\n")[0]:
            tool("ar", "dN", str(i), ucrt, dll)
    archive(msvc, [*libs, Path("out/libmingwex.a"), ucrt])
    # MSVC에 들어 있는 표준 입출력 설정 함수도 중복해서 넣지 않는다.
    names = tool("ar", "t", ucrt, stdout=subprocess.PIPE, text=True).stdout.splitlines()
    objects = [n for n in names if n.startswith("lib64_libucrt_extra_a-")]
    tool("ar", "d", "out/" + msvc, *objects)
    keep = [n for n in objects if not n.endswith(("_stdio_printf_options.o", "_stdio_scanf_options.o"))]
    tool("ar", "x", "--output", "out", ucrt, *keep)
    files = ["out/" + name for name in keep]
    tool("strip", *strip, *files)
    tool("ar", "rcs", "out/" + msvc, *files)
    OUT.mkdir(parents=True, exist_ok=True)
    for name in (gnu, msvc):
        (WORK / "out" / name).replace(OUT / name)
        print("정적 라이브러리", OUT / name)


def sources():
    packages = json.loads((HERE / "sources.json").read_text(encoding="utf-8"))
    for name in ("ffmpeg", "amf-headers"):
        packages[name] = PACKAGES[name]
    archives = fetch(packages)
    output = MEDIA / "media-source.zip"
    with zipfile.ZipFile(output, "w") as bundle:
        for file in archives.values():
            bundle.write(file, "src-tauri/target/media/archives/" + file.name)
        for name in (*RECIPE, "prepare.py", "check.py", "sources.json", "build.rs", "lib.rs", "gpu.cpp",
                     "Cargo.toml", "NOTICES.txt", "README.md"):
            bundle.write(HERE / name, "media/" + name)
        bundle.write(ROOT / "LICENSE", "LICENSE")
    print("내장 영상 도구 소스", output)


if __name__ == "__main__":
    if sys.argv[1:] == ["--sources"]:
        sources()
    elif sys.argv[1:] == ["--llvm-bin"]:
        print(LLVM / "bin")
    elif not sys.argv[1:]:
        prepare()
        combine()
    else:
        sys.exit("사용법: python media/prepare.py [--sources | --llvm-bin]")
