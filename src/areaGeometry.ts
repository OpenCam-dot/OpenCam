import type { Rect } from "./api";

export type Point = { x: number; y: number };
type Size = { width: number; height: number };

/** CSS 화면 좌표를 선택 창의 실제 물리 픽셀과 화면 위치로 변환한다. */
export function selectionRect(a: Point, b: Point, viewport: Size, origin: Point, physical: Size): Rect {
  if (!(viewport.width > 0 && viewport.height > 0 && physical.width > 0 && physical.height > 0))
    throw new Error("선택 창의 크기를 읽을 수 없습니다");
  const sx = physical.width / viewport.width, sy = physical.height / viewport.height;
  const x1 = Math.round(Math.min(a.x, b.x) * sx), y1 = Math.round(Math.min(a.y, b.y) * sy);
  const x2 = Math.round(Math.max(a.x, b.x) * sx), y2 = Math.round(Math.max(a.y, b.y) * sy);
  return { x: origin.x + x1, y: origin.y + y1, w: x2 - x1, h: y2 - y1 };
}

const sharedPixels = (a: Rect, b: Rect) =>
  Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)) *
  Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));

/** 녹화 영역이 모두 모니터 안에 있나 (여러 모니터에 걸쳐도 된다). 아니면 바깥 부분이 검게 녹화된다. */
export const onScreen = (r: Rect, monitors: Rect[]) =>
  monitors.reduce((sum, m) => sum + sharedPixels(r, m), 0) >= r.w * r.h;

/**
 * 화면 밖으로 나간 녹화 영역을 가장 많이 걸친 모니터(없으면 가장 가까운 모니터) 안으로 옮긴다. 다 보이면 그대로 돌려준다.
 * above·below: 영역 위아래에 툴바를 둘 자리. 모자라면 영역부터 화면에 넣는다. 모니터보다 큰 영역은 왼쪽 위를 맞춘다.
 */
export function pullOnScreen(r: Rect, monitors: Rect[], above: number, below: number): Rect {
  if (!monitors.length || onScreen(r, monitors)) return r;
  const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
  const away = (m: Rect) => Math.abs(r.x - clamp(r.x, m.x, m.x + m.w)) + Math.abs(r.y - clamp(r.y, m.y, m.y + m.h));
  const m = monitors.reduce((best, next) =>
    (sharedPixels(r, next) - sharedPixels(r, best) || away(best) - away(next)) > 0 ? next : best);
  const roomy = r.h + above + below <= m.h;
  const top = m.y + (roomy ? above : 0), bottom = m.y + m.h - r.h - (roomy ? below : 0);
  return { ...r, x: clamp(r.x, m.x, Math.max(m.x, m.x + m.w - r.w)), y: clamp(r.y, top, Math.max(top, bottom)) };
}
