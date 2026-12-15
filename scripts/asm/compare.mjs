// 로컬 Git 기록에서 0.2.8을 읽고 같은 입력을 두 버전의 편집·저장 함수에 보낸다.
// 작업 중인 소스와 Cargo.lock은 건드리지 않는다. 웹뷰와 Windows 장치는 쓰지 않는다.
import { execFileSync } from "node:child_process";
import { closeSync, copyFileSync, cpSync, mkdirSync, mkdtempSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const recent = process.argv.includes("--recent");
const base = recent ? "26387bc44aebf85c1ea9cbebdde3e8cb8889e311" : "bc44b6f81e8ace73a1556fa59dd7f34ff9c2dd0d";
const original = recent ? "previous" : "original";
const parts = ["project", "import", "export", "collage", "filters", "effects", "frame", "superres", "settings"];
const work = mkdtempSync(join(tmpdir(), "opencam-compare-"));
const source = join(root, "src-tauri");
const cases = join(root, "scripts/asm/compare");
const deps = readFileSync(join(source, "Cargo.toml"), "utf8")
  .split("[dependencies]")[1].split("[dependencies.windows]")[0].trim().split(/\r?\n/)
  .filter((line) => !/^(tauri|arboard|opencam-media)/.test(line)).join("\n");

// Git에 들어 있는 바이너리와 소스를 같은 방식으로 파일에 직접 기록한다.
function copyFromBase(file, path) {
  const out = openSync(path, "w");
  try {
    execFileSync("git", ["show", base + ":src-tauri/" + file], { cwd: root, stdio: ["inherit", out, "inherit"] });
  } finally {
    closeSync(out);
  }
}

// Windows의 장치 열기는 제외하고 원본의 버퍼 처리 함수와 비교용 함수를 같은 모듈에 둔다.
function buffers(name, dir) {
  function read(file) {
    if (name === "trial") return readFileSync(join(source, "src", file), "utf8");
    const path = join(dir, file);
    copyFromBase("src/" + file, path);
    return readFileSync(path, "utf8");
  }
  function section(code, first, end, derive = false) {
    const from = code.indexOf(first);
    const start = derive ? code.lastIndexOf("#[derive(", from) : from;
    const stop = code.indexOf(end, from);
    const last = code.lastIndexOf("\n}", stop);
    if (start < 0 || from < 0 || stop < 0 || last < from) throw new Error("비교할 함수 범위를 확인해 주세요. " + first);
    return code.slice(start, last + 2);
  }
  const capture = section(read("capture.rs"), "struct Texture<'a>", "fn blend_circle(");
  const sound = section(read("audio.rs"), "enum Sample {", "unsafe fn mix_format(", true);
  if (name === "trial") copyFileSync(join(source, "src/capture/bgra.rs"), join(dir, "src/bgra.rs"));
  else if (recent) copyFromBase("src/capture/bgra.rs", join(dir, "src/bgra.rs"));
  writeFileSync(join(dir, "src/buffers.rs"), [
    "use anyhow::{anyhow, Result};", name === "trial" || recent ? "use crate::bgra::bgra_row_to_rgba;" : "",
    capture, sound, readFileSync(join(cases, "buffers.rs"), "utf8"),
  ].join("\n"));
}

console.log("기준 커밋", base, "비교 폴더", work);
for (const name of ["original", "trial"]) {
  const dir = join(work, name);
  mkdirSync(join(dir, "src"), { recursive: true });
  mkdirSync(join(dir, "models"));
  const modules = [...parts, "cases", "buffers"];
  buffers(name, dir);
  if (name === "trial" || recent) modules.push("simd", "bgra", "h264");
  if (name === "trial") {
    copyFileSync(join(source, "src/h264.rs"), join(dir, "src/h264.rs"));
    cpSync(join(source, "src/simd"), join(dir, "src/simd"), { recursive: true });
  } else if (recent) {
    // 지난 실험판에서 이미 쓰던 어셈블리와 내장 코덱도 켠 채 이번 변경만 비교한다.
    copyFromBase("src/h264.rs", join(dir, "src/h264.rs"));
    mkdirSync(join(dir, "src/simd"));
    const files = execFileSync("git", ["ls-tree", "--name-only", base + ":src-tauri/src/simd"], { cwd: root, encoding: "utf8" });
    for (const f of files.trim().split(/\r?\n/)) {
      // 두 버전을 하나의 검사 파일에 연결하므로 기준판의 외부 함수 이름만 구별한다.
      const code = execFileSync("git", ["show", base + ":src-tauri/src/simd/" + f], { cwd: root, encoding: "utf8" });
      writeFileSync(join(dir, "src/simd", f), code.replace(/\boc_/g, "previous_oc_"));
    }
  }
  copyFileSync(join(cases, "cases.rs"), join(dir, "src/cases.rs"));
  for (const file of [...parts.map((s) => "src/" + s + ".rs"), ...[2, 3, 4].map((n) => "models/espcn_x" + n + ".bin")]) {
    const path = join(dir, file);
    if (name === "trial") {
      copyFileSync(join(source, file), path);
    } else {
      copyFromBase(file, path);
    }
  }
  writeFileSync(join(dir, "src/lib.rs"), modules.map((m) => "pub mod " + m + ";").join("\n") + "\n");
  writeFileSync(join(dir, "Cargo.toml"), [
    "[package]", 'name = "' + (name === "trial" ? name : original) + '"', 'version = "0.0.0"', 'edition = "2024"', "publish = false",
    "[features]", "force-rust = []", "[dependencies]", deps,
    name === "trial" ? 'windows = { version = "0.62", features = ["Win32_Storage_FileSystem"] }' : "",
    name === "trial" || recent ? `opencam-media = { path = ${JSON.stringify(join(root, "media"))} }` : "",
  ].join("\n"));
}
copyFileSync(join(source, "Cargo.lock"), join(work, "Cargo.lock"));
copyFileSync(join(cases, "main.rs"), join(work, "main.rs"));
writeFileSync(join(work, "Cargo.toml"), [
  "[package]", 'name = "opencam-compare"', 'version = "0.0.0"', 'edition = "2024"', "publish = false",
  "[[bin]]", 'name = "compare"', 'path = "main.rs"',
  "[dependencies]", `original = { package = "${original}", path = "original" }`, 'trial = { path = "trial" }', "",
].join("\n"));
const env = {
  ...process.env,
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER: "rust-lld.exe",
  CARGO_TARGET_DIR: join(resolve(root, process.env.CARGO_TARGET_DIR || "src-tauri/target"), "asm", "compare-target"),
  RAYON_NUM_THREADS: process.env.RAYON_NUM_THREADS || "3",
  LIBWEBP_SYS_STATIC: "1",
};
const args = ["run", "--release"];
if (process.argv.includes("--force-rust")) args.push("--features", "trial/force-rust");
const options = ["--overlays", "--wide-gif", "--apng", "--repeat"].filter((s) => process.argv.includes(s));
if (options.length) args.push("--", ...options);
execFileSync("cargo", args, { cwd: work, stdio: "inherit", env });
