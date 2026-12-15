// 한 파일에 이어진 함수를 .def 경계에서 나눠서 읽기 편하게 만든다.
// 기호 참조와 예외 처리 표가 이어지므로 원래 순서로 함께 조립한다.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(fileURLToPath(import.meta.url));
if (["parts.s", "parts", "parts.tsv"].some((file) => existsSync(join(root, file)))) {
  throw new Error("이미 나눈 파일이 있습니다. 작업을 보존하려면 새 폴더에서 실행해 주세요.");
}
const source = readFileSync(join(root, "opencam.s"));
const entries = readFileSync(join(root, "symbols.tsv"), "utf8").trimEnd().split(/\r?\n/).slice(1);
const names = new Map(entries.map((row) => {
  const [line, name] = row.split("\t");
  return [Number(line), name];
}));

// 큰 자료를 포함한 200만 줄 이상을 문자열 배열로 한꺼번에 만들지 않는다.
const definitions = [];
const labels = new Map();
const symbols = [];
const marker = Buffer.from("\t.def\t");
let line = 1;
for (let start = 0; start < source.length; line++) {
  const nl = source.indexOf(10, start);
  const end = nl < 0 ? source.length : nl;
  if (source[start] === 9 && source.subarray(start, start + marker.length).equals(marker)) {
    const raw = source.toString("utf8", start + marker.length, end).trimEnd().replace(/;$/, "");
    definitions.push({ start, line, raw });
  }
  if (names.has(line)) {
    const raw = source.toString("utf8", start, end).trimEnd();
    if (!raw.endsWith(":")) throw new Error("기호 색인과 opencam.s의 줄 번호가 맞지 않습니다.");
    const info = { line, name: names.get(line) };
    labels.set(raw.slice(0, -1), info);
    symbols.push(info);
  }
  start = end + 1;
}
if (!definitions.length || names.size !== symbols.length) throw new Error("함수와 기호 색인을 확인해 주세요.");

const modules = new Set([
  "audio", "capture", "collage", "edit_memory", "effects", "export", "filters", "frame", "h264", "import", "magnifier",
  "project", "recorder", "recovery", "settings", "simd", "storage", "superres", "window_picker", "e2e_tests",
]);
function group(name) {
  if (name === "main" || name.startsWith("opencam::")) return "main";
  const part = name.match(/\bopencam_(?:lib|native)::(\w+)/)?.[1];
  if (part) return modules.has(part) ? part : "lib";
  return "dependencies";
}

const cuts = [{ start: 0, line: 1, dir: "kernels" }];
for (const { start, line, raw } of definitions) {
  const dir = group(labels.get(raw)?.name || "");
  const prev = cuts.at(-1);
  if (prev.dir !== dir || start - prev.start >= 256 * 1024) cuts.push({ start, line, dir });
}
// 마지막 함수 뒤에는 글자, 모형, 아이콘 등 큰 자료가 있다. 줄 중간은 자르지 않는다.
const last = definitions.at(-1);
const end = Math.max(source.indexOf("\n\t.seh_endproc", last.start), source.indexOf("\n.Lfunc_end", last.start));
if (end >= 0) {
  let n = last.line;
  for (let p = last.start; p < source.length; n++) {
    const nl = source.indexOf(10, p);
    if (nl < 0) break;
    const prev = cuts.at(-1);
    if (p > end + 1 && (prev.dir !== "data" || p - prev.start >= 512 * 1024)) {
      cuts.push({ start: p, line: n, dir: "data" });
    }
    p = nl + 1;
  }
}

mkdirSync(join(root, "parts"));
const includes = [];
const index = ["파일\t파일 줄 번호\topencam.s 줄 번호\t기호"];
let current = 0;
for (const [i, cut] of cuts.entries()) {
  const next = cuts[i + 1] || { start: source.length, line: Infinity };
  const path = "parts/" + cut.dir + "/" + String(i).padStart(4, "0") + ".s";
  mkdirSync(join(root, "parts", cut.dir), { recursive: true });
  writeFileSync(join(root, path), source.subarray(cut.start, next.start), { flag: "wx" });
  includes.push('.include "' + path + '"');
  while (current < symbols.length && symbols[current].line < next.line) {
    const { line, name } = symbols[current++];
    index.push([path, line - cut.line + 1, line, name].join("\t"));
  }
}
writeFileSync(join(root, "parts.s"), includes.join("\n") + "\n", { flag: "wx" });
writeFileSync(join(root, "parts.tsv"), index.join("\n") + "\n", { flag: "wx" });
console.log("나눈 파일 수", cuts.length, "기호 수", current);
