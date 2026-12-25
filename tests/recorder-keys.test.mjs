import test from "node:test";
import assert from "node:assert/strict";
import { open } from "./tsx.mjs";

const recorder = open("Recorder.tsx");
const positionKey = recorder.run(recorder.variable("positionKey"), {});
const SAVED = [null, [100, 200, 640, 360], null, null];

/** 녹화 창의 키 처리를 그대로 실행하고 저장·불러오기·알림과 기본 동작 차단 여부를 모은다. */
async function press(event, state = {}) {
  const done = [];
  const onKey = recorder.run(recorder.variable("onKey"), {
    positionKey, settings: { savedPositions: SAVED }, layout: { hole: { x: 5, y: 45, w: 810, h: 482 } },
    layoutRef: { current: null }, fullRef: { current: null }, area: { settled: async () => true }, changeArea: (task) => task(),
    startPending: { current: null }, countdownTimer: { current: null }, accel: { current: 0 },
    recording: false, fullMonitor: null, win: { outerPosition: async () => ({ x: 10, y: 20 }) },
    saveSettings: async ({ savedPositions }) => { done.push(["저장", savedPositions]); return true; },
    setHoleSize: async (...size) => { done.push(["크기", ...size]); return true; },
    showNotice: (m) => { done.push(["알림", m]); },
    chooseWindow: async () => { done.push(["창 찾기"]); }, chooseArea: async () => { done.push(["영역 선택"]); },
    ...state,
  });
  let prevented = false;
  await onKey({
    key: "", code: "", ctrlKey: true, shiftKey: false, altKey: false, metaKey: false, repeat: false,
    target: { tagName: "BODY" }, preventDefault() { prevented = true; }, ...event,
  });
  return { done, prevented };
}

test("숫자열의 Ctrl+Shift+1~4는 글자가 !·@·#·$로 바뀌어도 그 번호에 위치를 저장한다", async () => {
  for (const keys of ["!@#$", "1234", "!\"§$"]) {
    for (let i = 0; i < 4; i++) {
      const { done, prevented } = await press({ key: keys[i], code: `Digit${i + 1}`, shiftKey: true });
      const positions = [...SAVED];
      positions[i] = [15, 65, 810, 482];
      assert.deepEqual(done, [["저장", positions], ["알림", `위치 ${i + 1}에 저장했습니다`]]);
      assert.equal(prevented, true);
    }
  }
  // 누르고 있어도 한 번만 저장한다.
  assert.deepEqual(await press({ key: "!", code: "Digit1", shiftKey: true, repeat: true }), { done: [], prevented: true });
});

test("Ctrl+1~4는 숫자열과 숫자 키패드에서 저장한 위치를 불러온다", async () => {
  for (const event of [{ key: "2", code: "Digit2" }, { key: "2", code: "Numpad2" }, { key: "é", code: "Digit2" }, { key: "2" }]) {
    assert.deepEqual((await press(event)).done, [["크기", 640, 360, { x: 100, y: 200 }]]);
  }
  const { done } = await press({ key: "1", code: "Digit1" });
  assert.match(done[0][1], /저장된 위치 1이 없습니다/);
});

const SELECT = { tagName: "SELECT", type: "select-one" }, CHECKBOX = { tagName: "INPUT", type: "checkbox" };

test("위치 단축키는 글자 입력칸·녹화 중·준비 중에는 쓰지 않고 전체 화면에서는 저장하지 않는다", async () => {
  const save = { key: "!", code: "Digit1", shiftKey: true }, load = { key: "2", code: "Digit2" };
  for (const event of [save, load]) {
    for (const target of [{ tagName: "INPUT", type: "text" }, { tagName: "INPUT", type: "number" }, { tagName: "INPUT" }, { tagName: "TEXTAREA" }])
      assert.deepEqual(await press({ ...event, target }), { done: [], prevented: false });
    for (const target of [{ tagName: "BODY" }, SELECT, CHECKBOX])
      for (const state of [{ recording: true }, { startPending: { current: Symbol() } }])
        assert.deepEqual(await press({ ...event, target }, state), { done: [], prevented: false });
  }
  const full = { x: 0, y: 0, w: 1920, h: 1080 };
  for (const target of [{ tagName: "BODY" }, SELECT, CHECKBOX]) {
    const { done } = await press({ ...save, target }, { fullMonitor: full, fullRef: { current: full } });
    assert.deepEqual(done, [["알림", "전체 화면에서는 위치를 저장할 수 없습니다"]]);
  }
});

test("목록에서 고르거나 체크박스를 바꾼 뒤 초점이 남아 있어도 위치를 저장하고 불러온다", async () => {
  for (const target of [SELECT, CHECKBOX]) {
    for (let i = 0; i < 4; i++) {
      const { done, prevented } = await press({ key: "!@#$"[i], code: `Digit${i + 1}`, shiftKey: true, target });
      const positions = [...SAVED];
      positions[i] = [15, 65, 810, 482];
      assert.deepEqual([done, prevented], [[["저장", positions], ["알림", `위치 ${i + 1}에 저장했습니다`]], true]);
    }
    assert.deepEqual(await press({ key: "!", code: "Digit1", shiftKey: true, repeat: true, target }), { done: [], prevented: true });
    assert.deepEqual(await press({ key: "2", code: "Digit2", target }), {
      done: [["크기", 640, 360, { x: 100, y: 200 }]], prevented: true,
    });
  }
});

test("목록과 체크박스에서 누른 다른 키는 그 칸이 그대로 쓴다", async () => {
  for (const target of [SELECT, CHECKBOX]) {
    for (const event of [
      ...["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", " ", "Enter", "Escape", "Tab", "1"].map((key) => ({ key, ctrlKey: false })),
      { key: "1", code: "Digit1", altKey: true }, { key: "1", code: "Digit1", metaKey: true }, { key: "5", code: "Digit5" },
      { key: "F", code: "KeyF", shiftKey: true }, { key: "D", code: "KeyD", shiftKey: true },
    ]) assert.deepEqual(await press({ ...event, target }), { done: [], prevented: false }, JSON.stringify(event));
  }
});

test("영역을 적용하는 중에 누른 위치 저장은 끝난 뒤의 자리를 저장하고, 적용하지 못했으면 저장하지 않는다", async () => {
  const save = { key: "!", code: "Digit1", shiftKey: true };
  for (const applied of [true, false]) {
    const layoutRef = { current: null };
    const settled = async () => { layoutRef.current = { hole: { x: 5, y: 45, w: 640, h: 550 } }; return applied; };
    const { done } = await press(save, { layoutRef, area: { settled } });
    assert.deepEqual(done[0], applied ? ["저장", [[15, 65, 640, 550], ...SAVED.slice(1)]] : undefined);
  }
});

test("위치 단축키는 다른 번호와 Ctrl+Alt·Windows 키 조합, 글자 단축키를 가로채지 않는다", async () => {
  for (const event of [
    { key: "%", code: "Digit5", shiftKey: true }, { key: "5", code: "Digit5" }, { key: ")", code: "Digit0", shiftKey: true },
    { key: "!", code: "Digit1", shiftKey: true, ctrlKey: false }, { key: "1", code: "Digit1", ctrlKey: false },
    { key: "@", code: "Digit2", altKey: true }, { key: "1", code: "Digit1", metaKey: true },
    // 숫자 자리가 다른 자판에서는 실제로 입력되는 숫자를 따른다.
    { key: "7", code: "Digit1", shiftKey: true },
    { key: "End", code: "Numpad1", shiftKey: true },
  ]) assert.deepEqual(await press(event), { done: [], prevented: false }, JSON.stringify(event));
  assert.deepEqual((await press({ key: "F", code: "KeyF", shiftKey: true })).done, [["창 찾기"]]);
  assert.deepEqual((await press({ key: "D", code: "KeyD", shiftKey: true })).done, [["영역 선택"]]);
});
