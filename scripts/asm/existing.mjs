// 이번 변경 직전과 작업 폴더의 실제 함수를 따로 컴파일한다. 양쪽의 기존 어셈블리는 켜 둔다.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readdirSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const base = "26387bc44aebf85c1ea9cbebdde3e8cb8889e311";
const forceRust = process.argv.includes("--force-rust");
const target = join(root, "src-tauri/target/asm/existing");
mkdirSync(target, { recursive: true });
const dir = mkdtempSync(join(target, "pair-"));
const env = { ...process.env, CARGO_TARGET_DIR: target, RAYON_NUM_THREADS: process.env.RAYON_NUM_THREADS || "3" };
const git = (args) => execFileSync("git", args, { cwd: root });
const deps = readFileSync(join(root, "src-tauri/Cargo.toml"), "utf8").split(/\r?\n/)
  .filter((line) => /^(serde|rayon|lz4_flex|fast_image_resize|imagequant|anyhow) = /.test(line));
const build = (name) => {
  const folder = join(dir, name);
  const src = join(folder, "src");
  const read = (file) => name === "before" ? git(["show", base + ":src-tauri/" + file]) : readFileSync(join(root, "src-tauri", file));
  mkdirSync(join(src, "simd"), { recursive: true });
  mkdirSync(join(folder, "models"));
  const files = name === "before" ? baseline : readdirSync(join(root, "src-tauri/src/simd")).filter((f) => /\.(s|rs)$/.test(f)).map((f) => "src-tauri/src/simd/" + f);
  for (const file of files) {
    const rel = file.slice("src-tauri/".length);
    writeFileSync(join(folder, rel), read(rel));
  }
  for (const f of ["effects", "filters", "superres", "frame"]) writeFileSync(join(src, f + ".rs"), read("src/" + f + ".rs"));
  for (const n of [2, 3, 4]) {
    const rel = "models/espcn_x" + n + ".bin";
    writeFileSync(join(folder, rel), read(rel));
  }
  // 장치와 창을 열지 않고 버퍼 계산 함수만 사용한다.
  const part = (file, start, end) => {
    const text = read("src/" + file + ".rs").toString().replaceAll("\r\n", "\n");
    const i = text.indexOf(start);
    const j = text.indexOf(end, i);
    if (i < 0 || j < 0) throw new Error(file + "에서 함수 범위를 찾지 못했습니다.");
    return text.slice(i, j);
  };
  writeFileSync(join(src, "project.rs"), part("project", "pub fn change_ratio(", "/// 두 이미지가 비슷한지 판정") +
    part("project", "pub fn resize_rgba(", "pub fn rotate_rgba("));
  const remap = part("export", "let table = palette_map(&pal, &palette);", "            }\n            idx")
    .split("\n").slice(1).join("\n");
  writeFileSync(join(src, "export.rs"), part("export", "struct GifColor {", "/// WebP 인코더는 프레임 시각") +
    part("export", "fn palette_map(", "/// APNG 프레임 시간은") +
    "pub fn remap(idx: &mut [u8], table: [u8; 256]) {\n" + remap + "}\n");
  writeFileSync(join(src, "audio.rs"), "#[derive(Clone, Copy, PartialEq, Debug)]\n" +
    part("audio", "enum Sample {", "/// Windows가 알려 준 장치"));
  writeFileSync(join(src, "lens.rs"), part("magnifier", "const ZOOM:", "static RUNNING:") +
    part("magnifier", "fn render(", "/// 커서 오른쪽"));
  writeFileSync(join(src, "cursor.rs"), "struct Rect { w: i32, h: i32 }\n" +
    part("capture", "fn blend_circle(", "#[derive(Clone, Copy, PartialEq, Eq)]\nstruct Pointer"));
  writeFileSync(join(src, "collage.rs"), part("collage", "/// 빈(한 색)", "/// 칸에 비율을 지켜 넣는다"));
  copyFileSync(join(here, "existing.rs"), join(src, "main.rs"));
  copyFileSync(join(root, "src-tauri/Cargo.lock"), join(folder, "Cargo.lock"));
  // 측정 폴더가 매번 달라져도 같은 이름의 지난 바이너리를 잘못 쓰지 않도록 내용으로 구분한다.
  const digest = createHash("sha256").update(JSON.stringify({ deps, forceRust }));
  for (const folder of [src, join(src, "simd"), join(src, "../models")]) {
    for (const f of readdirSync(folder, { withFileTypes: true })) {
      if (f.isFile()) digest.update(f.name).update(readFileSync(join(folder, f.name)));
    }
  }
  const id = name + "-" + digest.digest("hex").slice(0, 16);
  writeFileSync(join(folder, "Cargo.toml"), [
    "[package]", 'name = "' + id + '"', 'version = "0.0.0"', 'edition = "2024"', "publish = false",
    "[features]", "force-rust = []", "after = []", "[dependencies]", ...deps, "[profile.release]", "codegen-units = 1", 'panic = "abort"', "",
  ].join("\n"));
  const flags = forceRust ? ["--features", "force-rust"] : [];
  if (name === "after") flags.push("--features", "after");
  execFileSync("cargo", ["build", "--release", "--offline", ...flags], { cwd: folder, env, stdio: "inherit" });
  const exe = id + (process.platform === "win32" ? ".exe" : "");
  copyFileSync(join(target, "release", exe), join(dir, exe));
  return join(dir, exe);
};
const baseline = new Set(git(["ls-tree", "-r", "--name-only", base, "src-tauri/src/simd"]).toString().trim().split(/\r?\n/));
console.log("비교 기준", base, "검사 폴더", dir);
const bins = [build("before"), build("after")];
const repeat = process.argv.includes("--repeat") ? 3 : 1;
const rounds = process.argv.includes("--quick") ? 2 : 5;
const size = process.argv.includes("--4k") ? "4k" : "hd";
const filter = process.argv.find((a) => a.startsWith("--only="))?.slice(7) || "";
console.log(forceRust ? "Rust 대체 경로" : "기본 경로", size, "작업 스레드", env.RAYON_NUM_THREADS, "버전별 횟수", repeat * rounds * 2);
const results = new Map();
for (let k = 0; k < repeat; k++) {
  for (const i of [0, 1, 1, 0]) {
    const report = execFileSync(bins[i], [rounds, size, filter], { cwd: dir, env, encoding: "utf8" });
    if (!report.trim()) throw new Error("측정 항목이 없습니다. --only로 지정한 이름을 확인해 주세요.");
    for (const row of report.trim().split(/\r?\n/)) {
      const [label, hash, ...ns] = row.split("\t");
      if (ns.length !== rounds) throw new Error("측정값을 찾지 못했습니다. " + label);
      if (!results.has(label)) results.set(label, { hash, times: [[], []] });
      const item = results.get(label);
      if (hash !== item.hash) throw new Error(label + " 결과가 다릅니다.");
      item.times[i].push(...ns.map(Number));
    }
  }
}
function median(times) {
  if (times.length !== repeat * rounds * 2 || !times.every((n) => n > 0)) throw new Error("측정 횟수를 확인해 주세요.");
  const sorted = times.toSorted((a, b) => a - b);
  return (sorted[times.length / 2] + sorted[times.length / 2 - 1]) / 2e6;
}
console.log("항목\t기존(ms)\t변경(ms)\t시간 감소(%)");
for (const [label, { times }] of results) {
  const [a, b] = times.map(median);
  const gain = 100 * (1 - b / a);
  console.log([label, a.toFixed(4), b.toFixed(4), gain.toFixed(gain > 99 ? 3 : 1)].join("\t"));
}
writeFileSync(join(dir, "results.json"), JSON.stringify(Object.fromEntries(results)));
