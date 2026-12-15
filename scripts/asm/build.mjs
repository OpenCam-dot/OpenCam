// OpenCam과 Rust 의존성을 한 묶음으로 최적화하고 텍스트 어셈블리부터 다시 조립한다.
// 기존에 수정한 .s를 덮어쓰지 않도록 매번 새 폴더를 만든다.
import { execFileSync } from "node:child_process";
import { closeSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { indexSymbols } from "./index.mjs";
import { distributionReadme } from "../readme.mjs";

const scripts = dirname(fileURLToPath(import.meta.url));
const root = resolve(scripts, "../..");
const tests = process.argv.includes("--tests");
const native = process.argv.includes("--native");
if (native && tests) throw new Error("네이티브 녹화기와 본체 검사는 따로 빌드해 주세요.");
// 내장 코덱과 같은 UCRT와 예외 처리 라이브러리를 쓰도록 LLVM-MinGW로 연결한다.
const target = "x86_64-pc-windows-gnullvm";
const base = resolve(root, process.env.CARGO_TARGET_DIR || "src-tauri/target");
const stage = join(base, "asm");
mkdirSync(stage, { recursive: true });
const dir = mkdtempSync(join(stage, native ? "native-" : tests ? "tests-" : "app-"));
const helper = join(dir, process.platform === "win32" ? "collect.exe" : "collect");
const compiler = "x86_64-w64-mingw32-clang";
function findCompiler() {
  if (process.env.OPENCAM_ASM_CC) return process.env.OPENCAM_ASM_CC;
  if (process.platform === "win32") {
    const bin = execFileSync("python", ["-X", "utf8", "-B", "media/prepare.py", "--llvm-bin"], { cwd: root, encoding: "utf8" }).trim();
    const cc = join(bin, compiler + ".exe");
    if (existsSync(cc)) return cc;
  }
  return compiler;
}
const cc = findCompiler();
const env = {
  ...process.env,
  OPENCAM_ASM_CC: cc,
  OPENCAM_ASM_OUT: dir,
  CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER: cc,
  CC_x86_64_pc_windows_gnullvm: cc,
  AR_x86_64_pc_windows_gnullvm: "llvm-ar",
  LIBWEBP_SYS_STATIC: "1",
};
// C 라이브러리와 Windows 리소스를 만들 때도 같은 도구를 먼저 찾는다.
if (dirname(cc) !== ".") {
  const key = Object.keys(env).find((k) => k.toUpperCase() === "PATH") || "PATH";
  env[key] = dirname(cc) + delimiter + (env[key] || "");
}
const run = (name, args) => execFileSync(name, args, { cwd: root, env, stdio: "inherit" });

console.log("어셈블리 출력 폴더", dir);
run(cc, ["--version"]);
run("rustc", ["--edition=2024", join(scripts, "collect.rs"), "-o", helper]);
if (native) writeFileSync(join(dir, "native.txt"), "OpenCam 네이티브 녹화기\n");
const manifest = native ? "native/Cargo.toml" : "src-tauri/Cargo.toml";
const mode = native ? ["--release", "--bin", "opencam-native"] : tests ? ["--profile", "bench", "--lib"] : ["--release", "--bin", "opencam", "--features", "tauri/custom-protocol"];
if (process.argv.includes("--force-rust")) mode.push("--features", "force-rust");
run("cargo", ["rustc", "--manifest-path", manifest, "--target", target, "--locked", ...mode,
  "--", "--emit=asm=" + join(dir, "opencam.s") + ",link", "-C", "linker-flavor=gcc", "-C", "linker=" + helper]);

// rustc가 새 오브젝트를 만들 때 자동으로 붙이는 COFF 머리말을 중복해서 정의하지 않는다.
const source = join(dir, "opencam.s");
const asm = readFileSync(source, "utf8");
const header = /^\s*\.def\s+@feat\.00;\s*\.scl\s+3;\s*\.type\s+0;\s*\.endef\s*\.globl\s+@feat\.00\s*@feat\.00\s*=\s*0\s*(?:\.att_syntax\s*)?/;
if (!header.test(asm)) throw new Error("COFF 머리말이 바뀌었습니다. 원본 opencam.s를 확인해 주세요.");
const body = asm.replace(header, "");
writeFileSync(source, body);
indexSymbols(dir, body, cc);
writeFileSync(join(dir, "README.txt"), distributionReadme());
for (const [from, to] of [
  ["scripts/asm/rebuild.mjs", "rebuild.mjs"],
  ["scripts/asm/parts.mjs", "parts.mjs"],
  ["scripts/asm/REBUILD.md", "REBUILD.md"],
]) copyFileSync(join(root, from), join(dir, to));
const versions = openSync(join(dir, "rustc.txt"), "w");
try {
  execFileSync("rustc", ["-vV"], { env, stdio: ["inherit", versions, "inherit"] });
  execFileSync(cc, ["--version"], { env, stdio: ["inherit", versions, "inherit"] });
} finally {
  closeSync(versions);
}
run(process.execPath, [join(dir, "rebuild.mjs"), ...(process.argv.includes("--llvm") ? ["--llvm"] : [])]);
if (tests && process.platform === "win32" && !process.argv.includes("--no-run")) {
  run(join(dir, "OpenCam-tests.exe"), ["--test-threads=1"]);
}
