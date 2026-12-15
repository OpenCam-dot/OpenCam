// 큰 어셈블리 파일에서 기호 이름으로 줄 번호를 찾을 수 있게 한다.
// 도구가 없으면 원래 기호를 남겨 두고 재조립은 그대로 진행한다.
import { spawnSync } from "node:child_process";
import { closeSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

export function indexSymbols(dir, source, cc) {
  const symbols = [];
  let line = 1;
  let start = 0;
  for (let i = 0; i < source.length; i++) {
    if (source.charCodeAt(i) !== 10) continue;
    const end = source[i - 1] === "\r" ? i - 2 : i - 1;
    if (source[end] === ":" && (source.startsWith("_R", start) || source.startsWith("oc_", start) || source.startsWith("main:", start))) {
      symbols.push({ line, name: source.slice(start, end) });
    }
    start = i + 1;
    line++;
  }
  if (!symbols.length) return;
  const work = join(dir, "build");
  mkdirSync(work, { recursive: true });
  const input = join(work, "symbols.txt");
  const output = join(work, "names.txt");
  writeFileSync(input, symbols.map((s) => s.name).join("\n") + "\n");
  const inf = openSync(input, "r");
  const outf = openSync(output, "w");
  // 준비한 LLVM-MinGW 안에는 Rust 기호도 읽는 llvm-cxxfilt가 함께 들어 있다.
  const command = join(dirname(cc), process.platform === "win32" ? "llvm-cxxfilt.exe" : "llvm-cxxfilt");
  let result;
  try {
    result = spawnSync(command, ["--no-strip-underscore"], { stdio: [inf, outf, "inherit"] });
  } finally {
    closeSync(inf);
    closeSync(outf);
  }
  const names = result.status === 0 ? readFileSync(output, "utf8").trimEnd().split(/\r?\n/) : [];
  if (names.length !== symbols.length) console.warn("llvm-cxxfilt를 실행할 수 없어 조립 전 기호를 그대로 적었습니다.");
  const rows = symbols.map(({ line, name }, i) => [line, names.length === symbols.length ? names[i] : name]);
  const app = rows.filter(([, n]) => n.includes("opencam_lib") || n.includes("opencam_native") || n.startsWith("opencam::") || n.startsWith("oc_") || n === "main");
  for (const [file, data] of [["symbols.tsv", rows], ["opencam-symbols.tsv", app]]) {
    writeFileSync(join(dir, file), "opencam.s 줄 번호\t기호\n" + data.map((r) => r.join("\t")).join("\n") + "\n");
  }
  console.log("색인에 적은 기호 수", rows.length, "OpenCam 관련 기호 수", app.length);
}
