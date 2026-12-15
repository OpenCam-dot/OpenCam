import { program } from "./timeline.generated.ts";
import type { Span } from "../timeline.ts";

interface Timeline {
  memory: WebAssembly.Memory;
  prefix(n: number): void;
  bounds(n: number): void;
  runs(n: number): number;
  changes(n: number, base: number): number;
}

let instance: Timeline | null | undefined;

// 작은 목록은 복사하는 시간이 더 길다. 웹뷰에서 모듈을 막거나 공간이 부족하면 기존 계산을 쓴다.
function workspace(n: number, bytes: number): Timeline | null {
  if (n < 256 || bytes > 16 * 1024 * 1024) return null;
  if (instance === undefined) {
    try {
      instance = new WebAssembly.Instance(new WebAssembly.Module(program)).exports as unknown as Timeline;
    } catch {
      instance = null;
    }
  }
  if (instance) {
    const need = bytes - instance.memory.buffer.byteLength;
    if (need > 0) {
      try {
        instance.memory.grow(Math.ceil(need / 65536));
      } catch {
        return null;
      }
    }
  }
  return instance;
}

export function starts(delays: number[]): Float64Array | null {
  const n = delays.length;
  // 이 표는 화면에서 오래 쓰기 위해 한 번 더 복사한다. 긴 녹화에서만 이득이 있다.
  if (n < 32768) return null;
  const wasm = workspace(n, (n + 1) * 8);
  if (!wasm) return null;
  const data = new Float64Array(wasm.memory.buffer, 0, n + 1);
  data.set(delays, 1);
  wasm.prefix(n);
  // 편집 창과 썸네일이 서로 다른 재생 시간 표를 오래 참조하므로 복사해서 돌려준다.
  return data.slice();
}

export function limits(indexes: number[]): Span | null {
  const n = indexes.length;
  const wasm = workspace(n, n * 8);
  if (!wasm) return null;
  const data = new Float64Array(wasm.memory.buffer, 0, n);
  data.set(indexes);
  wasm.bounds(n);
  return { start: data[0], end: data[1] };
}

export function sortedRuns(indexes: number[]): Span[] | null {
  const n = indexes.length;
  const wasm = workspace(n, n * 24);
  if (!wasm) return null;
  const data = new Float64Array(wasm.memory.buffer, 0, n * 3);
  data.set(indexes);
  const count = wasm.runs(n);
  if (count < 0) return null;
  const out: Span[] = [];
  for (let p = n; p < n + count * 2; p += 2) out.push({ start: data[p], end: data[p + 1] });
  return out;
}

export function effectSpans(tags: number[], effects: readonly { bit: number }[]): Span[][] | null {
  const n = tags.length;
  const base = Math.ceil(n / 4) * 4;
  const wasm = workspace(n, base + (n + 1) * 4);
  if (!wasm || effects.some((e) => e.bit > 255)) return null;
  new Uint8Array(wasm.memory.buffer, 0, n).set(tags);
  const count = wasm.changes(n, base);
  const events = new Uint32Array(wasm.memory.buffer, base, count);
  const spans: Span[][] = effects.map(() => []);
  const open = effects.map(() => -1);
  for (const event of events) {
    const frame = event >>> 8;
    for (let k = 0; k < effects.length; k++) {
      if (!(event & effects[k].bit)) continue;
      if (open[k] < 0) open[k] = frame;
      else {
        spans[k].push({ start: open[k], end: frame - 1 });
        open[k] = -1;
      }
    }
  }
  return spans;
}
