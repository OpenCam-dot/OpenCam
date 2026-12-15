// 실제 웹뷰를 띄우지 않고 타임라인 계산과 복사 비용을 같은 Node.js에서 잰다.
import { execFileSync } from "node:child_process";
import { closeSync, mkdtempSync, openSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import * as next from "../../src/timeline.ts";
import { limits, starts, effectSpans, sortedRuns } from "../../src/asm/timeline.ts";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const path = join(mkdtempSync(join(tmpdir(), "opencam-timeline-")), "original.mts");
const fd = openSync(path, "w");
try {
  execFileSync("git", ["show", "bc44b6f81e8ace73a1556fa59dd7f34ff9c2dd0d:src/timeline.ts"],
    { cwd: root, stdio: ["inherit", fd, "inherit"] });
} finally {
  closeSync(fd);
}
const base = await import(pathToFileURL(path).href);

let check = 0;
function bench(fn, input, times) {
  let result;
  const start = performance.now();
  for (let i = 0; i < times; i++) {
    result = fn(input);
    check += result.length ?? result.start;
  }
  check += result.length ? (result[result.length - 1].end ?? 0) : result.end;
  return (performance.now() - start) / times;
}
const median = (times) => times.sort((x, y) => x - y)[Math.floor(times.length / 2)];
let seed = 64;
function rand() {
  seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
  return seed;
}

console.log("프레임 수\t항목\t원본(ms)\t실험(ms)\t원본 시간 / 실험 시간");
for (const n of [4096, 65536, 300000]) {
  const indexes = Array.from({ length: n }, (_, i) => i);
  const intervals = indexes.map(() => 16 + rand() % 60);
  const tags = indexes.map((i) => (i >> 6) % 32);
  const hot = indexes.map((i) => (i * 17) % 32);
  const gaps = indexes.map((i) => Math.floor(i / 3) * 2);
  assert.ok(limits(indexes) && sortedRuns(indexes) && effectSpans(tags, next.EFFECT_TAGS));
  if (n >= 32768) assert.ok(starts(intervals));
  for (const [key, left, right, inputs] of [
    ["선택 끝점", base.bounds, next.bounds, indexes],
    ["시각 누적", base.prefixMs, next.frameStarts, intervals],
    ["정렬된 선택", base.runs, next.runs, indexes],
    ["떨어진 구간", base.runs, next.runs, gaps],
    ["64장마다 효과 변경", base.effectRows, next.effectRows, tags],
    ["매 장 효과 변경", base.effectRows, next.effectRows, hot],
  ]) {
    if (key === "시각 누적" && n < 32768) continue;
    if (inputs === hot && n > 65536) continue;
    if (right === next.frameStarts) assert.deepEqual(Array.from(right(inputs)), left(inputs));
    else assert.deepEqual(right(inputs), left(inputs));
    const a = [], b = [];
    const times = n === 4096 ? 16 : 1;
    for (let i = 0; i < 4; i++) {
      bench(left, inputs, times);
      bench(right, inputs, times);
    }
    globalThis.gc?.();
    for (let i = 0; i < 21; i++) {
      if (i % 2 === 0) a.push(bench(left, inputs, times));
      b.push(bench(right, inputs, times));
      if (i % 2 !== 0) a.push(bench(left, inputs, times));
    }
    const x = median(a), y = median(b);
    console.log([n, key, x.toFixed(5), y.toFixed(5), (x / y).toFixed(2)].join("\t"));
  }
}
assert.ok(check > 0);
