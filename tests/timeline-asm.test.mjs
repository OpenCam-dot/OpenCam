import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { EFFECT_TAGS, bounds, effectRows, frameStarts, prefixMs, runs } from "../src/timeline.ts";
import { effectSpans, limits, sortedRuns, starts } from "../src/asm/timeline.ts";
import { program, sourceHash } from "../src/asm/timeline.generated.ts";

test("타임라인 어셈블리 원본과 빌드에 넣는 바이트가 함께 갱신됐다", () => {
  const wat = readFileSync(new URL("../src/asm/timeline.wat", import.meta.url), "utf8");
  assert.equal(createHash("sha256").update(wat.replaceAll("\r\n", "\n")).digest("hex"), sourceHash);
  assert.ok(WebAssembly.validate(program));
  assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(program)), []);
  const { app } = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
  assert.match(app.security.csp, /script-src 'self' 'wasm-unsafe-eval'/);
  assert.ok(!app.security.csp.includes("'unsafe-eval'"));
});

test("재생 시간은 실수 덧셈 순서를 지키고 다음 계산이 이전 결과를 덮어쓰지 않는다", () => {
  for (const n of [0, 7, 255, 256, 257, 8191, 8192, 8193, 32767, 32768, 32769, 65537]) {
    const a = Array.from({ length: n }, (_, i) => i % 5 === 0 ? 0.1 : 13 + i ** 2);
    const want = prefixMs(a);
    const got = frameStarts(a);
    assert.equal(starts(a) === null, n < 32768);
    frameStarts(a.map(() => 100));
    assert.deepEqual(Array.from(got), want);
  }
});

test("연속 구간은 중복·빈틈·정렬하지 않은 입력과 메모리 경계를 지킨다", () => {
  const values = Array.from({ length: 10000 }, (_, i) => Math.floor(i / 3) * 2);
  const expected = Array.from({ length: 3334 }, (_, i) => ({ start: 2 * i, end: 2 * i }));
  assert.deepEqual(sortedRuns(values), expected);
  assert.deepEqual(runs(values.slice().reverse()), expected);
  assert.equal(sortedRuns(values.slice().reverse()), null);
  values[23] = -5;
  values[77] = 2 ** 34;
  assert.deepEqual(limits(values), { start: -5, end: 2 ** 34 });
  assert.deepEqual(bounds(values), limits(values));
  assert.equal(sortedRuns(new Array(700000)), null);
  assert.equal(starts(new Array(2097152)), null);
});

test("효과가 매 장 달라져도 이름표별 시작과 끝이 정확하다", () => {
  for (const n of [256, 257, 258, 259, 65535, 65536, 65537]) {
    const tags = Array.from({ length: n }, (_, i) => i < 256 ? (i * 17) & 255 : i % 111 < 5 ? 31 : 0);
    tags[0] = 31;
    tags[n - 1] = 31;
    const expected = EFFECT_TAGS.map(({ bit }) => {
      const out = [];
      for (let i = 0; i < n; i++) {
        if (!(tags[i] & bit)) continue;
        const start = i;
        while (i + 1 < n && (tags[i + 1] & bit)) i++;
        out.push({ start, end: i });
      }
      return out;
    });
    assert.deepEqual(effectSpans(tags, EFFECT_TAGS), expected);
    assert.deepEqual(effectRows(tags).map((r) => r.spans), expected);
  }
  assert.deepEqual(effectRows(Array(5000).fill(0)), []);
  assert.deepEqual(effectRows(Array(5000).fill(8))[0].spans, [{ start: 0, end: 4999 }]);
});

test("선택 범위의 마지막 한 칸이 벡터에 안 들어가도 양 끝에 포함된다", () => {
  for (const n of [257, 511, 8191, 8193, 65537]) {
    const indexes = Array.from({length: n}, (_, i) => i % 37);
    indexes[n - 1] = 1000000;
    assert.deepEqual(limits(indexes), {start: 0, end: 1000000});
    indexes[n - 1] = -1;
    assert.deepEqual(limits(indexes), {start: -1, end: 36});
  }
});

test("웹뷰에서 WebAssembly를 차단했을 때 기존 계산 경로로 돌아간다", async () => {
  const blocked = await import("../src/asm/timeline.ts?blocked");
  const available = globalThis.WebAssembly;
  const values = Array(40000).fill(2);
  try {
    globalThis.WebAssembly = undefined;
    assert.equal(blocked.limits(values), null);
    assert.equal(blocked.sortedRuns(values), null);
    assert.equal(blocked.effectSpans(values, EFFECT_TAGS), null);
    assert.equal(blocked.starts(values), null);
  } finally {
    globalThis.WebAssembly = available;
  }
});
