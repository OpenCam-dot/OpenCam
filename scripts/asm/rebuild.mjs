// 이 폴더에 있는 어셈블리와 라이브러리만으로 실행 파일을 다시 만든다.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = dirname(fileURLToPath(import.meta.url));
const cc = process.env.OPENCAM_ASM_CC || "x86_64-w64-mingw32-clang";
const source = process.argv.includes("--parts") ? "parts.s" : "opencam.s";
const run = (name, args) => execFileSync(name, args, { cwd: dir, stdio: "inherit" });
const args = readFileSync(join(dir, "link.txt"), "utf8").trim().split(/\r?\n/);
if (args.filter((a) => a === "opencam.o").length !== 1) throw new Error("조립할 본체가 한 개여야 합니다.");

mkdirSync(join(dir, "build"), { recursive: true });
if (process.argv.includes("--llvm")) {
  // x86-64를 지정해야 정렬용 빈 명령어의 길이도 rustc의 기본 설정과 같다.
  run(process.env.OPENCAM_ASM_MC || "llvm-mc", [
    "--triple=x86_64-pc-windows-gnu", "--mcpu=x86-64", "--filetype=obj", "-o", "build/opencam.o", source,
  ]);
} else {
  // LLVM-MinGW에 들어 있는 조립기를 쓴다. 재조립할 때는 Rust도 필요 없다.
  run(cc, ["-c", "-march=x86-64", "-o", "build/opencam.o", source]);
}
const output = existsSync(join(dir, "native.txt")) ? "OpenCam-native.exe" : args.includes("-Wl,--subsystem,windows") ? "OpenCam.exe" : "OpenCam-tests.exe";
run(cc, [...args.map((x) => x === "opencam.o" ? "build/opencam.o" : x), "-Wl,--no-insert-timestamp", "-o", output]);
console.log("조립과 링크 완료", join(dir, output));
