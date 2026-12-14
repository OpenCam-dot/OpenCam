// 두 실행 파일 모두 같은 최적화와 CPU 옵션을 쓴다. 앞뒤 순서를 바꿔 한 번씩 잰다.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const dir = mkdtempSync(join(tmpdir(), "opencam-bench-"));
const exe = (mode) => join(dir, mode + (process.platform === "win32" ? ".exe" : ""));
const native = process.argv.includes("--native");
const large = process.argv.includes("--4k");
const repeats = process.argv.includes("--repeat") ? 3 : 1;
const samples = repeats * 14;
const args = ["--edition=2024", "-O", "-Ccodegen-units=1", "-Clto=true", join(here, "bench.rs")];
if (native) args.push("-Ctarget-cpu=native");
const run = (bin, args) => execFileSync(bin, args, { stdio: "inherit" });
run("rustc", ["--version"]);
console.log("기본 그림 크기", large ? "3840×2160" : "1920×1080");
console.log("측정 파일", dir);
console.log("항목별 측정 횟수", samples);
console.log(native ? "두 실행 파일 모두 현재 CPU용으로 최적화" : "두 실행 파일 모두 기본 CPU용으로 최적화");
run("rustc", [...args, "-o", exe("asm")]);
run("rustc", [...args, "--cfg", 'feature="force-rust"', "-o", exe("rust")]);
const results = new Map();
const order = Array.from({ length: repeats }, () => ["rust", "asm", "asm", "rust"]).flat();
for (const [i, mode] of order.entries()) {
  const path = join(dir, i + "-" + mode + ".tsv");
  run(exe(mode), [path, "7", large ? "4k" : "hd"]);
  for (const line of readFileSync(path, "utf8").trim().split(/\r?\n/)) {
    const [name, hash, ...times] = line.split("\t");
    if (!results.has(name)) results.set(name, { hash, rust: [], asm: [] });
    const item = results.get(name);
    if (hash !== item.hash) throw new Error(name + " 계산 결과가 다릅니다.");
    item[mode].push(...times.map(Number));
  }
}
function median(times) {
  if (times.length !== samples || !times.every((t) => t > 0)) throw new Error("측정값을 확인해 주세요.");
  times.sort((a, b) => a - b);
  return (times[samples / 2 - 1] + times[samples / 2]) / 2e6;
}
console.log("항목\tRust(ms)\t어셈블리 경로(ms)\tRust 시간 / 어셈블리 시간");
for (const [name, values] of results) {
  const rust = median(values.rust);
  const asm = median(values.asm);
  console.log([name, rust.toFixed(3), asm.toFixed(3), (rust / asm).toFixed(2)].join("\t"));
}
