"""창을 띄우지 않고 배포용 실행 파일 하나로 저장·소리 합치기·다시 읽기를 검사한다."""
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent.parent
MEDIA = ROOT / "src-tauri/target/media"
WIDTH, HEIGHT, FRAMES = 320, 180, 6
VIDEO = b"".join(bytes((40 * n, 64, 192, 255)) * (WIDTH * HEIGHT) for n in range(FRAMES))
AUDIO = b"".join(struct.pack("<h", int(5000 * math.sin(i * math.pi / 60))) * 2
                 for i in range(4800 * FRAMES))


def check(source):
    if b"--opencam-media" not in source.read_bytes():
        raise ValueError(f"내장 코덱으로 빌드한 실행 파일을 지정하세요. {source}")
    with TemporaryDirectory(dir=MEDIA, prefix="한글 경로 ") as directory:
        folder = Path(directory)
        exe = folder / "OpenCam.exe"
        shutil.copyfile(source, exe)
        env = {**os.environ, "PATH": ""}
        env.pop("FFREPORT", None)
        print(f"{source.name} {exe.stat().st_size:,} 바이트", flush=True)

        def run(*args, data=b""):
            result = subprocess.run([exe, "--opencam-media", "-nostdin", "-v", "error", *args],
                                    input=data, capture_output=True, timeout=30, cwd=folder,
                                    env=env,
                                    creationflags=subprocess.CREATE_NO_WINDOW)
            if result.returncode:
                raise RuntimeError(result.stderr.decode("utf8", "replace")[-1500:])
            return result.stdout

        def encode(file, codec, pixels):
            run("-f", "rawvideo", "-pix_fmt", "rgba", "-s", f"{WIDTH}x{HEIGHT}", "-r", "10",
                "-i", "pipe:0", "-c:v", codec, "-pix_fmt", pixels, folder / file, data=VIDEO)

        def verify(file, track="0:v:0"):
            frames = run("-i", folder / file, "-map", track, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1")
            if len(frames) != len(VIDEO) or frames[-4] - frames[0] < 120:
                raise ValueError(f"{file}의 장면 수나 색상이 올바르지 않습니다.")

        encode("화면.mp4", "libx264", "yuv420p")
        run("-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "pipe:0",
            "-c:a", "aac", "-f", "mp4", "신호음.m4a", data=AUDIO)
        run("-i", "화면.mp4", "-i", "신호음.m4a", "-map", "0:v", "-map", "1:a",
            "-c", "copy", "-t", "0.6", "-movflags", "+faststart", "소리 포함.mp4")
        verify("소리 포함.mp4")
        audio = run("-i", "소리 포함.mp4", "-map", "0:a", "-f", "s16le", "pipe:1")
        if abs(len(audio) - len(AUDIO)) > 8192 or max((abs(v) for v, in struct.iter_unpack("<h", audio)), default=0) < 1000:
            raise ValueError("합친 MP4에서 신호음을 확인할 수 없습니다.")
        encode("투명.webm", "libvpx-vp9", "yuva420p")
        verify("투명.webm")
        encode("애니메이션.avif", "libaom-av1", "yuv420p")
        verify("애니메이션.avif", "0:v:1")
        if "--nvidia" in sys.argv:
            encode("가속.mp4", "h264_nvenc", "nv12")
            verify("가속.mp4")
            print("NVIDIA 저장·읽기 통과")
        if [f for f in folder.iterdir() if f != exe and f.suffix.lower() in (".dll", ".exe")]:
            raise ValueError("추가 실행 파일 또는 DLL이 생겼습니다.")
        print("MP4 영상·소리, WebM, 움직이는 AVIF 저장·읽기 통과")


if __name__ == "__main__":
    targets = [Path(arg).resolve() for arg in sys.argv[1:] if arg != "--nvidia"]
    for binary in targets or [ROOT / "src-tauri/target/release/opencam.exe"]:
        check(binary)
