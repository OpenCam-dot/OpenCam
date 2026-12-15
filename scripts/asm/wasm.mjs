// .wat를 수정할 때만 WABT의 wat2wasm이 필요하다. 평소에는 저장해 둔 바이트를 쓴다.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const dir = resolve(dirname(fileURLToPath(import.meta.url)), "../../src/asm");
const source = join(dir, "timeline.wat");
const out = join(mkdtempSync(join(tmpdir(), "opencam-wasm-")), "timeline.wasm");
execFileSync("wat2wasm", [source, "-o", out], { stdio: "inherit" });
const bytes = readFileSync(out);
if (!WebAssembly.validate(bytes)) throw new Error("타임라인 WebAssembly를 읽을 수 없습니다.");
const hash = createHash("sha256").update(readFileSync(source, "utf8").replaceAll("\r\n", "\n")).digest("hex");
const lines = [];
for (let i = 0; i < bytes.length; i += 24) lines.push("  " + [...bytes.subarray(i, i + 24)].join(", ") + ",");
writeFileSync(join(dir, "timeline.generated.ts"), [
  "// timeline.wat에서 만들었다. 원본을 고친 뒤 npm run asm:wasm으로 갱신한다.",
  'export const sourceHash = "' + hash + '";',
  "export const program = new Uint8Array([", ...lines, "]);", "",
].join("\n"));
console.log("타임라인 WebAssembly 크기", bytes.length, "바이트");
