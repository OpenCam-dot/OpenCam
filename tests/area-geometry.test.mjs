import test from "node:test";
import assert from "node:assert/strict";
import { onScreen, pullOnScreen, selectionRect } from "../src/areaGeometry.ts";

test("selection uses physical pixels, including negative desktop origins and reverse drags", () => {
  const viewport = { width: 2000, height: 1000 };
  const physical = { width: 3000, height: 1250 };
  const origin = { x: -1920, y: -200 };
  const a = { x: 1500, y: 800 }, b = { x: 200, y: 100 };
  const expected = { x: -1620, y: -75, w: 1950, h: 875 };
  assert.deepEqual(selectionRect(a, b, viewport, origin, physical), expected);
  assert.deepEqual(selectionRect(b, a, viewport, origin, physical), expected);
});

test("selection rejects a zero viewport or physical window size", () => {
  const p = { x: 1, y: 2 }, size = { width: 100, height: 100 };
  assert.throws(() => selectionRect(p, p, { ...size, width: 0 }, p, size));
  assert.throws(() => selectionRect(p, p, size, p, { ...size, height: 0 }));
});

test("화면 밖 영역은 가장 많이 걸친 모니터로 옮기고, 모니터보다 크면 왼쪽 위를 맞춘다", () => {
  const monitors = [{ x: 0, y: 0, w: 1920, h: 1080 }, { x: -1280, y: 200, w: 1280, h: 720 }];
  const pull = (x, y, w, h) => {
    const to = pullOnScreen({ x, y, w, h }, monitors, 45, 0);
    return [to.x, to.y, onScreen(to, monitors)];
  };
  // 두 모니터의 높이가 달라 한쪽만 빈 곳에 걸친 영역
  assert.deepEqual(pull(-600, 0, 800, 400), [-800, 245, true]);
  assert.deepEqual(pull(-200, 0, 800, 400), [0, 45, true]);
  assert.deepEqual(pull(-200, 300, 800, 400), [-200, 300, true]);
  // 어디에도 걸치지 않으면 가장 가까운 모니터
  assert.deepEqual(pull(-5000, 300, 400, 300), [-1280, 300, true]);
  assert.deepEqual(pull(9000, 9000, 400, 300), [1520, 780, true]);
  // 툴바 자리가 없으면 영역부터 넣는다
  assert.deepEqual(pull(500, 500, 1920, 1080), [0, 0, true]);
  assert.deepEqual(pull(500, 500, 3000, 2000), [0, 0, false]);
});
