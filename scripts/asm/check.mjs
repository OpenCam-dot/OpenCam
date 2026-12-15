// Windows 전용 라이브러리가 없는 컴퓨터에서도 같은 픽셀·소리 계산을 검사한다.
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const dir = mkdtempSync(join(tmpdir(), "opencam-check-"));
const run = (file, args) => execFileSync(file, args, { cwd: root, stdio: "inherit" });
const options = ["--edition=2024", "-O", "-Dwarnings"];
for (const [name, file] of [["simd", "simd/mod.rs"], ["bgra", "capture/bgra.rs"]]) {
  const source = join("src-tauri/src", file);
  for (const rust of [false, true]) {
    const out = join(dir, name + (rust ? "-rust" : "") + (process.platform === "win32" ? ".exe" : ""));
    const cfg = rust ? ["--cfg", 'feature="force-rust"'] : [];
    run("rustc", [...options, ...cfg, "--test", source, "-o", out]);
    run(out, []);
    if (!rust && process.argv.includes("--qemu")) {
      for (const cpu of ["Nehalem", "Haswell-noTSX"]) {
        console.log("가상 CPU", cpu);
        run("qemu-x86_64", ["-cpu", cpu, out, "--test-threads=1"]);
      }
    }
  }
  if (process.argv.includes("--msvc")) {
    for (const target of ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]) {
      console.log("컴파일 검사", target, source);
      run("rustc", [...options, "--target", target, "--crate-type=lib", "--emit=obj=" + join(dir, name + target + ".obj"), source]);
    }
  }
}
if (["linux", "win32"].includes(process.platform) && process.arch === "x64") {
  const guard = join(dir, process.platform === "win32" ? "guard.exe" : "guard");
  run("rustc", [...options, "scripts/asm/guard.rs", "-o", guard]);
  run(guard, []);
}
run(process.execPath, ["--test", "--test-isolation=none", "tests/*.test.mjs"]);
