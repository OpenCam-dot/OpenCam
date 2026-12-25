import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { onScreen, pullOnScreen } from "../src/areaGeometry.ts";
import { createAreaQueue } from "../src/areaQueue.ts";
import { createSettingsSync } from "../src/settingsSync.ts";
import { open } from "./tsx.mjs";

const errText = String;
const tick = () => new Promise((resolve) => setTimeout(resolve));

/** Rust 설정과 녹화 창을 모의로 잇는다. replies: 저장마다 "디스크"(적용 안 됨) / "단축키"(적용됨) / 없음(성공) */
function harness(replies = []) {
  const rust = { fps: 30, captureCursor: true, recDirectSave: true, recDirectSaveAudio: true, recentFiles: ["옛 파일"] };
  const h = {
    rust, screen: { ...rust }, notices: [], sent: [], started: [], stops: 0, countdowns: 0, hold: null, canceling: false,
  };
  const recorder = open("Recorder.tsx");
  const api = {
    getSettings: async () => {
      await h.readHold;
      if (h.readError) throw h.readError;
      return structuredClone(rust);
    },
    updateSettings: async (patch) => {
      h.sent.push(structuredClone(patch));
      const reply = replies.shift();
      await h.hold;
      if (reply !== "디스크") Object.assign(rust, structuredClone(patch), { recentFiles: ["새 파일"] });
      if (reply) throw reply;
    },
    recStartEpoch: async () => h.epoch ?? 0,
    recStart: async (timer, audio, epoch) => {
      h.started.push({ ...structuredClone(rust), expectedAudio: audio, epoch, timer, hole: h.rustHole });
      await h.startHold;
    },
    recStop: async () => { h.stops++; },
  };
  const scope = {
    api, errText, createSettingsSync, setSettings: (s) => { h.screen = s; }, showNotice: (m) => h.notices.push(m),
    cancelCountdown: () => { h.countdowns++; },
  };
  let created = null;
  try {
    // useState(() => createSettingsSync(...))의 만드는 함수
    created = recorder.run(recorder.state("settingsSync"), scope)();
  } catch { /* 고치기 전 코드에는 없다 */ }
  scope.settingsSync = created;
  h.sync = created;
  h.save = recorder.run(recorder.variable("saveSettings"), scope);
  const startPending = { current: null };
  const begin = {
    ...scope, startPending, starting: { current: false }, selectedSec: 90,
    placing: { current: null }, lostRef: { current: false }, fullRef: { current: null },
    CANCELING: recorder.run(recorder.variable("CANCELING"), {}),
    setPreparing(v) { h.preparing = v; }, setCanceling(v) { h.canceling = v; },
    // 직접 입력 중인 해상도·FPS. h.first()를 부르면 실제 적용 함수를 잇는다.
    sizeInput: { current: null }, fpsInput: { current: null }, area: createAreaQueue(),
    applyInputsRef: { current: async (live) => live() },
  };
  begin.settleInputs = recorder.run(recorder.variable("settleInputs"), begin);
  begin.cancelStart = recorder.run(recorder.variable("cancelStart"), begin);
  h.close = recorder.run(recorder.click("win.close"), { ...begin, win: { close() {} } });
  recorder.run(recorder.effect("cancelStart"), {
    ...begin,
    listen(name, fn) {
      assert.equal(name, "rec-cancel-countdown");
      h.altF4 = fn;
      return Promise.resolve(() => {});
    },
  })();
  const start = recorder.variable("beginRecord");
  h.begin = () => recorder.run(start, { ...begin, settings: h.screen })();
  h.toggle = recorder.run(recorder.variable("toggleRecord"), {
    ...begin, recording: false, countdownTimer: { current: null }, invalidTimer: false, applyTimer() {},
    settings: { recCountdownSec: 0 }, layout: {}, beginRecord: h.begin,
  });
  h.ready = async () => { await created?.refresh(); };
  h.change = (patch) => h.save(patch);

  /** 처음 설정을 읽는 화면. 녹화 단추와 F2가 함께 쓰는 toggleRecord를 지금 화면 값으로 실행한다. */
  h.first = () => {
    Object.assign(h, {
      screen: null, loadError: null, layout: null, layoutError: null, layoutReads: 0,
      // holes: Rust에 보낸 구멍, rustHole: 그중 Rust가 마지막으로 적용해 녹화에 쓰는 것
      lost: false, holes: [], rustHole: null, fullRef: begin.fullRef, countdown: null, second: null,
      // resizes: 창에 요청한 크기
      sizeDraft: null, fpsDraft: null, resizes: [], detached: { current: null }, x: 100, y: 100,
    });
    begin.sizeInput.current = begin.fpsInput.current = null;
    begin.lostRef.current = false;
    begin.placing.current = null;
    const setHole = async (hole) => {
      h.holes.push(hole);
      const error = h.holeError;
      await h.holeHold;
      if (error) throw error;
      h.rustHole = hole;
    };
    const load = {
      ...begin, api: {
        ...api, setHole, setCaptureExcluded: async () => {},
        setFullCapture: async () => { if (h.fullError) throw h.fullError; },
        monitors: async () => [{ x: 0, y: 0, w: 1920, h: 1080 }, { x: 1920, y: 0, w: 2560, h: 1440 }],
        captureWindowBounds: async () => {
          await h.boundsHold;
          if (h.boundsError) throw h.boundsError;
          return { rect: { x: 100, y: 100, w: 700, h: 500 }, activated: true };
        },
      }, loaded: { get current() { return h.screen !== null; } },
      loadRun: { current: 0 }, relayoutRun: { current: 0 }, holeJob: { current: Promise.resolve() },
      setLoadError(e) { h.loadError = e; }, setLayoutError(e) { h.layoutError = e; }, setLayout(v) { h.layout = v; },
      setLayoutLost(v) { h.lost = v; },
      onScreen, pullOnScreen,
      win: {
        isMinimized: async () => h.minimized ?? false,
        scaleFactor: async () => {
          h.layoutReads++;
          const scale = h.scale ?? 1, error = h.scaleError;
          await h.windowHold;
          if (error) throw error;
          return scale;
        },
        innerSize: async () => {
          if (h.windowError) throw h.windowError;
          return { width: h.width ?? 820, height: h.height ?? 532 };
        },
        setSize: async ({ width, height }) => {
          h.resizes.push([width, height]);
          const error = h.sizeError;
          await h.sizeHold;
          if (error) throw error;
          Object.assign(h, { width: Math.min(width, h.maxWidth ?? width), height });
          h.resize();
        },
        // scaleAt이 있으면 배율이 다른 모니터로 옮길 때 Windows처럼 창 크기도 함께 바꾼다.
        setPosition: async ({ x, y }) => {
          await h.moveHold;
          Object.assign(h, { x, y });
          const old = h.scale ?? 1, scale = h.scaleAt?.(x) ?? old;
          if (scale === old) return;
          Object.assign(h, {
            scale, width: Math.round((h.width ?? 820) * scale / old), height: Math.round((h.height ?? 532) * scale / old),
          });
          h.resize();
        },
        innerPosition: async () => ({ x: h.x, y: h.y }),
        outerPosition: async () => ({ x: h.x, y: h.y }),
        onResized: async (fn) => { h.resize = fn; return () => {}; },
        onScaleChanged: async (fn) => { h.rescale = fn; return () => {}; },
      },
      detached: h.detached, frameOverride: { current: null }, setFullMonitor() {}, saveSettings: h.save,
      PhysicalSize: class { constructor(width, height) { Object.assign(this, { width, height }); } },
      PhysicalPosition: class { constructor(x, y) { Object.assign(this, { x, y }); } },
      barVisible: true, bottomRef: { current: false }, layoutRef: { current: null }, before: { current: null }, areaSize: { current: null },
      // h.second()를 부르면 카운트다운이 1초 지난다.
      countdownTimer: { current: null }, setCountdown(v) { h.countdown = v; },
      window: { setInterval(fn) { h.second = fn; return 1; }, clearInterval() { h.second = null; } },
    };
    load.cancelCountdown = recorder.run(recorder.variable("cancelCountdown"), load);
    load.cancelStart = recorder.run(recorder.variable("cancelStart"), load);
    load.sendHole = recorder.run(recorder.variable("sendHole"), load);
    /** 배치에 실패한 뒤 오류 자리만 남기는 useEffect */
    h.showFailure = () => recorder.run(recorder.effect("sendHole"), {
      ...load, recording: h.recording ?? false, layoutError: h.layoutError,
    })();
    for (const name of [
      "SIZE_HINT", "FPS_HINT", "readSize", "readFps", "positionKey", "overlaps", "clampTo", "TOOLBAR", "BORDER", "MIN_TOOLBAR",
      "FLOAT_BAR", "HANDLE_W", "HANDLE_H", "FULL_WIN_H", "DEFAULT_W", "DEFAULT_H",
    ]) load[name] = recorder.run(recorder.variable(name), {});
    const set = (name, ref) => (v) => { ref.current = h[name] = typeof v === "function" ? v(h[name]) : v; };
    load.setSizeDraft = set("sizeDraft", begin.sizeInput);
    load.setFpsDraft = set("fpsDraft", begin.fpsInput);
    load.loadSettings = recorder.run(recorder.variable("loadSettings"), load);
    load.closeSize = recorder.run(recorder.variable("closeSize"), load);
    load.relayout = recorder.run(recorder.variable("relayout"), load);
    load.syncLayout = recorder.run(recorder.variable("syncLayout"), load);
    /** 해상도 입력칸의 두 값을 고친다. 닫혀 있으면 먼저 연다. */
    h.typeSize = (w, height) => {
      if (!h.sizeDraft) load.setSizeDraft({ w: "", h: "", edited: false });
      now("editSize")({ w, h: height });
    };
    h.typeFps = load.setFpsDraft;
    h.setBottom = (v) => { load.bottomRef.current = v; };
    /** 지금 화면 값으로 Recorder의 함수를 만든다. */
    const now = (name, more) => recorder.run(recorder.variable(name), {
      ...load, layout: h.layout, fullMonitor: h.fullRef.current, sizeDraft: h.sizeDraft, fpsDraft: h.fpsDraft, ...more,
    });
    /** 영역을 바꾸는 실제 함수들. 모두 실제 changeArea와 한 대기열을 쓴다. */
    const areaTools = () => {
      const tools = { changeArea: now("changeArea"), disableFull: now("disableFull") };
      tools.setHoleSize = now("setHoleSize", tools);
      for (const name of ["fitRect", "resizeFrame", "fitMonitor", "fitFullMonitor", "resetFrame"]) tools[name] = now(name, tools);
      tools.fitWindow = now("fitWindow", tools);
      return tools;
    };
    const applySize = (...size) => now("applySize", areaTools())(...size);
    /** 영역 목록에서 고른다. 창 찾기와 드래그 선택은 열기만 하고 아무것도 고르지 않은 상태로 둔다. */
    h.pick = (value) => now("areaSelect", {
      ...areaTools(), React, settings: h.screen, captureSize: h.fullRef.current ?? h.layout.hole, presetValue: -1,
      chooseWindow() {}, chooseArea() {},
    }).props.onChange({ target: { value } });
    /** 툴바의 되돌리기 단추 */
    h.restore = () => recorder.run(recorder.click("changeArea"), areaTools())();
    /** 창 찾기에서 고른 창 */
    h.pickWindow = () => areaTools().fitWindow({ id: "1", pid: 1 });
    /** 드래그로 고른 영역이 도착한다. */
    h.dragArea = (payload) => recorder.run(recorder.effect("changeArea"), {
      ...areaTools(), listen(_name, fn) { fn({ payload }); return Promise.resolve(() => {}); },
    })();
    h.hotkey = (event) => now("onKey", {
      ...areaTools(), settings: h.screen, recording: false, chooseWindow() {}, chooseArea() {},
    })({ ctrlKey: true, shiftKey: false, altKey: false, metaKey: false, target: { tagName: "BODY" }, preventDefault() {}, ...event });
    begin.applyInputsRef.current = (live) => now("applyInputs", { applySize })(live);
    /** 입력칸의 Enter와 체크 단추 */
    h.enterSize = () => now("commitSize", { applySize })();
    h.enterFps = () => now("commitFps")();
    // 지금 화면의 오류로 다시 시도 단추와 단축키를 실행한다.
    h.retry = () => recorder.run(recorder.variable("retryLoad"), {
      ...load, loadError: h.loadError, layoutError: h.layoutError,
    })();
    h.key = () => recorder.run(recorder.variable("toggleRecord"), {
      ...load, recording: h.recording ?? false, invalidTimer: false, applyTimer() {},
      settings: h.screen, layout: h.layout, retryLoad: h.retry, beginRecord: h.begin,
    })();
    /** LoadPanel에 보이는 것. 녹화 틀을 그릴 수 있으면 null */
    h.panel = () => h.screen && h.layout && !(h.lost && !h.recording) ? null : recorder.run(recorder.variable("loadState"), {
      settings: h.screen, layout: h.layout, loadError: h.loadError, layoutError: h.layoutError, layoutLost: h.lost,
    });
    h.settingsChanged = load.loadSettings;
    recorder.run(recorder.effect("relayout"), load)();
    load.loadSettings();
  };
  return h;
}

test("다른 창이 끈 소리를 아직 못 읽었어도 커서나 FPS를 바꾸면 그 항목만 저장하고 소리를 되살리지 않는다", async () => {
  for (const patch of [{ captureCursor: false }, { fps: 24 }]) {
    const h = harness(), late = Promise.withResolvers();
    await h.ready();
    h.rust.recDirectSaveAudio = false;
    h.readHold = late.promise;
    const reading = h.sync.refresh();
    const saving = h.change(patch);
    await tick();
    assert.deepEqual(h.sent, [patch]);
    assert.equal(h.rust.recDirectSaveAudio, false);
    // 화면에는 아직 소리가 켜져 있다. 이때 누른 녹화는 시작하지 않고 실제 값을 보여 준다.
    assert.equal(h.screen.recDirectSaveAudio, true);
    const first = h.toggle();
    late.resolve();
    await Promise.all([reading, saving, first]);
    assert.equal(h.started.length, 0);
    assert.match(h.notices.join(), /소리 설정/);
    assert.deepEqual(h.screen, h.rust);
    await h.toggle();
    assert.deepEqual(h.started.map((s) => [s.expectedAudio, s.recDirectSaveAudio]), [[false, false]]);
  }
});

test("저장하는 사이 다른 창이 바꾼 값은 저장이 성공하거나 실패해도 남는다", async () => {
  for (const reply of [undefined, "디스크", "단축키"]) {
    const h = harness([reply]), saving = Promise.withResolvers();
    await h.ready();
    h.hold = saving.promise;
    const job = h.change({ fps: 24 });
    await tick();
    h.rust.recDirectSaveAudio = false;
    await h.sync.refresh();
    saving.resolve();
    assert.equal(await job, reply !== "디스크");
    assert.equal(h.rust.recDirectSaveAudio, false);
    assert.equal(h.rust.fps, reply === "디스크" ? 30 : 24);
    assert.deepEqual(h.screen, h.rust);
  }
});

test("앞 저장이 실패하면 사용자가 바꾼 항목만 다음 저장에 함께 보낸다", async () => {
  const h = harness(["디스크"]);
  await h.ready();
  const jobs = [h.change({ recDirectSaveAudio: false }), h.change({ fps: 24 })];
  h.rust.captureCursor = false;
  await Promise.all(jobs);
  assert.deepEqual(h.sent, [{ recDirectSaveAudio: false }, { recDirectSaveAudio: false, fps: 24 }]);
  assert.deepEqual([h.rust.recDirectSaveAudio, h.rust.captureCursor, h.rust.fps], [false, false, 24]);
  assert.deepEqual([h.screen, h.notices], [h.rust, []]);
});

test("저장 결과를 모르는 항목은 다음 저장에 다시 보내고 실제 값을 읽은 뒤에는 보내지 않는다", async () => {
  for (const reread of [false, true]) {
    const h = harness(["디스크"]);
    await h.ready();
    h.readError = "읽기 실패";
    assert.equal(await h.change({ recDirectSaveAudio: false }), false);
    h.readError = null;
    if (reread) await h.sync.refresh();
    assert.equal(await h.change({ fps: 24 }), true);
    assert.deepEqual(h.sent[1], reread ? { fps: 24 } : { recDirectSaveAudio: false, fps: 24 });
    assert.equal(h.rust.recDirectSaveAudio, reread);
    assert.deepEqual(h.screen, h.rust);
  }
});

const SOUND_ON = { recDirectSave: true, recDirectSaveAudio: true };
const ALL_OFF = { recDirectSave: false, recDirectSaveAudio: false };

test("녹음 켜기와 재조회가 실패한 뒤 FPS만 바꾸면 녹음을 되살리지 않고, 다시 켜면 녹음한다", async () => {
  for (const mp4 of [false, true]) {
    for (const other of [null, { recDirectSaveAudio: false }, ALL_OFF]) {
      const h = harness(["디스크"]), late = Promise.withResolvers();
      Object.assign(h.rust, { recDirectSave: mp4, recDirectSaveAudio: false });
      await h.ready();
      h.readError = "읽기 실패";
      assert.equal(await h.change(SOUND_ON), false);
      assert.match(h.notices.at(-1), /실제 설정을 확인하지 못했습니다/);
      h.readError = null;
      // 다른 창의 변경 알림을 받았지만 재조회가 늦는 동안 FPS를 바꾸고 녹화를 누른다.
      h.readHold = late.promise;
      if (other) Object.assign(h.rust, other);
      const reading = other && h.sync.refresh();
      const saving = h.change({ fps: 25 });
      const first = h.toggle();
      await tick();
      late.resolve();
      await Promise.all([reading, saving, first]);
      assert.deepEqual(h.sent, [SOUND_ON, { fps: 25 }]);
      assert.deepEqual([h.rust.recDirectSave, h.rust.recDirectSaveAudio, h.rust.fps], [other?.recDirectSave ?? mp4, false, 25]);
      assert.deepEqual(h.screen, h.rust);
      assert.equal(h.started.length, 0);
      assert.match(h.notices.at(-1), /소리 설정/);
      await h.toggle();
      assert.equal(await h.change(SOUND_ON), true);
      await h.toggle();
      assert.deepEqual(h.started.map((s) => [s.expectedAudio, s.recDirectSaveAudio]), [[false, false], [true, true]]);
    }
  }
});

test("녹음 켜기가 실패하면 뒤에 다른 저장이 기다려도 바로 알리고 실제 소리 상태를 보여 준다", async () => {
  for (const patch of [{ captureCursor: false }, { fps: 25 }]) {
    for (const unread of [false, true]) {
      const h = harness(["디스크"]), one = Promise.withResolvers(), two = Promise.withResolvers();
      Object.assign(h.rust, ALL_OFF);
      await h.ready();
      h.hold = one.promise;
      const jobs = [h.change(SOUND_ON), h.change(patch)];
      const first = h.toggle();
      await tick();
      h.hold = two.promise;
      if (unread) h.readError = "읽기 실패";
      one.resolve();
      await tick();
      // 뒤의 저장이 아직 끝나지 않았다.
      assert.deepEqual(h.sent, [SOUND_ON, patch]);
      assert.equal(h.notices.length, 1);
      assert.match(h.notices[0], unread ? /실제 설정을 확인하지 못했습니다/ : /되돌렸습니다.*디스크/);
      assert.equal(h.countdowns, 1);
      if (!unread) assert.deepEqual(h.screen, { ...h.screen, ...ALL_OFF, ...patch });
      h.readError = null;
      two.resolve();
      assert.deepEqual(await Promise.all(jobs), [false, true]);
      await first;
      assert.equal(h.started.length, 0);
      assert.deepEqual(h.screen, h.rust);
      assert.deepEqual(h.rust, { ...h.rust, ...ALL_OFF, ...patch });
      assert.equal(await h.change(SOUND_ON), true);
      await h.toggle();
      assert.deepEqual(h.started.map((s) => s.expectedAudio), [true]);
    }
  }
});

test("녹음 켜기에 실패해 실제 값을 읽는 동안 FPS를 바꿔도 실패를 알리고 녹음을 다시 켜지 않는다", async () => {
  const h = harness(["디스크"]), late = Promise.withResolvers();
  Object.assign(h.rust, ALL_OFF);
  await h.ready();
  h.readHold = late.promise;
  const jobs = [h.change(SOUND_ON)];
  await tick();
  jobs.push(h.change({ fps: 25 }));
  late.resolve();
  assert.deepEqual(await Promise.all(jobs), [false, true]);
  assert.deepEqual(h.sent, [SOUND_ON, { fps: 25 }]);
  assert.equal(h.notices.length, 1);
  assert.match(h.notices[0], /되돌렸습니다/);
  assert.deepEqual(h.screen, h.rust);
  assert.equal(h.rust.recDirectSaveAudio, false);
});

test("실패한 녹음 켜기만 빼고 나머지는 이어서 저장하며, 뒤에서 소리를 다시 정하면 그 값을 따른다", async () => {
  const cursor = { captureCursor: false }, fps = { fps: 25 };
  for (const [replies, patches, sent, sound, notices] of [
    // 앞서 실패한 커서는 계속 함께 보낸다.
    [["디스크", "디스크"], [cursor, SOUND_ON, fps], [cursor, { ...cursor, ...SOUND_ON }, { ...cursor, ...fps }], false, 1],
    // 뒤에 직접 끄거나 다시 켠 값이 기다리면 그 저장이 결과를 정한다.
    [["디스크"], [SOUND_ON, ALL_OFF], [SOUND_ON, ALL_OFF], false, 0],
    [["디스크"], [SOUND_ON, fps, SOUND_ON], [SOUND_ON, fps, SOUND_ON], true, 0],
    // 단축키만 실패했다면 녹음은 이미 켜졌다.
    [["단축키"], [SOUND_ON, fps], [SOUND_ON, fps], true, 0],
  ]) {
    const h = harness([...replies]);
    Object.assign(h.rust, ALL_OFF);
    await h.ready();
    await Promise.all(patches.map(h.change));
    assert.deepEqual(h.sent, sent);
    assert.equal(h.rust.recDirectSaveAudio, sound);
    assert.equal(h.notices.length, notices);
    assert.deepEqual(h.screen, h.rust);
    assert.deepEqual(h.rust, { ...h.rust, ...Object.assign({}, ...sent.slice(replies.length)) });
  }
});

test("툴바 스위치는 바꾼 항목만 보내고 녹화 창과 Rust의 명령 이름과 인자가 맞는다", async () => {
  const recorder = open("Recorder.tsx"), sent = [];
  const saveSettings = (patch) => sent.push(patch);
  for (const name of ["setDirect", "setSound", "setCursor"])
    for (const on of [true, false]) recorder.run(recorder.variable(name), { saveSettings, soundOn: true })(on);
  assert.deepEqual(sent, [
    { recDirectSave: true }, { recDirectSave: false, recDirectSaveAudio: false },
    { recDirectSave: true, recDirectSaveAudio: true }, { recDirectSaveAudio: false },
    { captureCursor: true }, { captureCursor: false },
  ]);
  const calls = [], file = open("api.ts");
  let hotkeyError = null;
  const real = file.run(file.variable("api"), { invoke: async (...args) => { calls.push(args); return hotkeyError; } });
  await real.updateSettings({ fps: 24 });
  assert.deepEqual(calls, [["update_settings", { patch: { fps: 24 } }]]);
  // 저장한 뒤 단축키만 실패하면 녹화 창에는 예전처럼 오류로, 설정 창에는 결과로 알린다.
  hotkeyError = "단축키";
  await assert.rejects(real.updateSettings({ fps: 24 }), (e) => e === "단축키");
  assert.equal(await real.saveSettings({ fps: 24 }), "단축키");
  assert.deepEqual(calls[2], calls[0]);
  const rust = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
  assert.match(rust, /#\[tauri::command\]\s*fn update_settings\([^)]*\bpatch: SettingsPatch\) -> CmdResult<Option<String>>/);
  assert.match(rust, /#\[tauri::command\]\s*fn import_settings\([^)]*\) -> CmdResult<ImportedSettings>/);
  assert.match(rust.slice(rust.indexOf("generate_handler![")), /\bupdate_settings,/);
});

test("GPU 준비를 취소한 뒤에는 정리가 끝날 때까지 취소 중으로 보이고 다시 눌러도 겹쳐 시작하지 않는다", async () => {
  for (const cancel of ["toggle", "close", "altF4"]) {
    for (const failed of [false, true]) {
      const h = harness(), cleanup = Promise.withResolvers();
      await h.ready();
      h.startHold = cleanup.promise;
      const first = h.toggle();
      await tick();
      assert.deepEqual([h.started.length, h.preparing, h.canceling], [1, true, false]);
      await h[cancel]();
      assert.deepEqual([h.preparing, h.canceling], [false, true], cancel);
      // 창을 닫았다 다시 열어도 같은 화면이 남아 있다. 버튼과 F2는 모두 이 함수를 부른다.
      h.epoch = 1;
      await h.toggle();
      assert.equal(h.started.length, 1);
      assert.match(h.notices.at(-1), /정리하는 중/);
      assert.equal(h.canceling, true);
      const notices = h.notices.length;
      if (failed) cleanup.reject("취소된 준비의 오류");
      else cleanup.resolve();
      await first;
      assert.equal(h.canceling, false);
      assert.equal(h.notices.length, notices, "취소한 준비의 늦은 오류는 알리지 않는다");
      await tick();
      assert.equal(h.started.length, 1, "정리가 끝나도 저절로 시작하지 않는다");
      h.startHold = null;
      await h.toggle();
      assert.deepEqual(h.started.map((s) => [s.epoch, s.timer]), [[0, 90], [1, 90]]);
      assert.deepEqual([h.preparing, h.canceling], [false, false]);
    }
  }
});

test("Rust가 앞선 준비를 정리하는 중이라고 거절하면 까닭을 보여 준다", async () => {
  const h = harness();
  await h.ready();
  h.startHold = Promise.reject("앞선 녹화 준비를 정리하는 중");
  h.startHold.catch(() => {});
  await h.toggle();
  assert.deepEqual(h.notices, ["앞선 녹화 준비를 정리하는 중"]);
  assert.deepEqual([h.preparing, h.canceling], [false, false]);
});

test("처음 설정을 읽지 못하면 오류를 남기고 F2로는 다시 읽기만 하며 새로 눌러야 녹화한다", async () => {
  const h = harness();
  h.readError = "통신 실패";
  h.first();
  await h.key();
  assert.equal(h.loadError, null, "읽는 중에는 다시 요청하지 않는다");
  await tick();
  assert.equal(h.loadError, "통신 실패");
  assert.deepEqual([h.screen, h.notices], [null, []]);
  // 실패가 이어지면 오류도 다시 보인다.
  await h.key();
  assert.equal(h.loadError, null);
  await tick();
  assert.equal(h.loadError, "통신 실패");
  h.readError = null;
  h.rust.recDirectSaveAudio = false;
  await h.key();
  await tick();
  assert.deepEqual([h.loadError, h.screen, h.started], [null, h.rust, []]);
  await h.key();
  assert.deepEqual(h.started.map((s) => s.expectedAudio), [false]);
});

test("배치까지 읽지 못한 경우에도 까닭을 보여 주고, 화면이 나온 뒤의 설정 오류는 알림으로 띄운다", async () => {
  const h = harness();
  h.windowError = "창 조회 실패";
  h.first();
  await tick();
  h.retry();
  await tick();
  assert.equal(h.layoutError, "창 조회 실패");
  assert.deepEqual(h.panel(), { what: "녹화 틀", error: "창 조회 실패" });
  h.windowError = null;
  h.retry();
  await tick();
  assert.equal(h.panel(), null);
  h.readError = "읽기 실패";
  h.settingsChanged();
  await tick();
  assert.deepEqual(h.notices, ["읽기 실패"]);
  assert.equal(h.started.length, 0);
});

test("배치를 읽지 못한 뒤 설정이 바뀌어도 오류와 다시 시도가 남고, 단추나 F2로 창 크기를 바꾸지 않고 복구한다", async () => {
  for (const way of ["retry", "key"]) {
    const h = harness();
    h.windowError = "창 조회 실패";
    h.first();
    await tick();
    h.rust.fps = 24;
    h.settingsChanged();
    assert.deepEqual(h.panel(), { what: "녹화 틀", error: "창 조회 실패" });
    await tick();
    assert.equal(h.screen.fps, 24);
    assert.deepEqual(h.panel(), { what: "녹화 틀", error: "창 조회 실패" });
    h.windowError = null;
    await h[way]();
    // 읽는 중에 또 눌러도 겹쳐 읽지 않는다.
    assert.deepEqual(h.panel(), { what: "녹화 틀", error: null });
    await h[way]();
    assert.equal(h.layoutReads, 2);
    await tick();
    assert.equal(h.panel(), null);
    assert.deepEqual([h.layout.mode, h.layout.hole], ["normal", { x: 5, y: 45, w: 810, h: 482 }]);
    assert.equal(h.started.length, 0, "다시 읽기만으로 녹화하지 않는다");
    await h.key();
    assert.equal(h.started.length, 1);
  }
});

test("설정과 배치가 함께 실패하면 하나씩 복구돼도 남은 오류를 보여 주고, 기다리는 설정은 다시 요청하지 않는다", async () => {
  const h = harness();
  h.readError = "설정 실패";
  h.windowError = "창 실패";
  h.first();
  await tick();
  assert.deepEqual(h.panel(), { what: "설정", error: "설정 실패" });
  h.readError = null;
  h.retry();
  await tick();
  assert.deepEqual(h.panel(), { what: "녹화 틀", error: "창 실패" });
  Object.assign(h, { readError: "설정 실패", windowError: null });
  h.first();
  await tick();
  assert.ok(h.layout);
  assert.deepEqual(h.panel(), { what: "설정", error: "설정 실패" });

  // 설정이 늦어도 배치 오류와 다시 시도가 보인다. 배치만 다시 읽고 설정은 처음 응답을 쓴다.
  const slow = harness(), late = Promise.withResolvers();
  slow.readHold = late.promise;
  slow.windowError = "창 실패";
  slow.first();
  await tick();
  assert.deepEqual(slow.panel(), { what: "녹화 틀", error: "창 실패" });
  slow.windowError = null;
  slow.readHold = new Promise(() => {});
  await slow.key();
  await tick();
  assert.deepEqual(slow.panel(), { what: "설정", error: null });
  late.resolve();
  await tick();
  assert.equal(slow.panel(), null);
  assert.equal(slow.started.length, 0);
});

test("늦게 실패한 옛 설정·배치 응답은 새 결과를 오류로 바꾸지 않는다", async () => {
  for (const finished of [true, false]) {
    const h = harness(), read = Promise.withResolvers(), size = Promise.withResolvers();
    h.readHold = read.promise;
    h.windowHold = size.promise;
    h.first();
    await tick();
    const nextRead = Promise.withResolvers(), nextSize = Promise.withResolvers();
    h.readHold = nextRead.promise;
    h.windowHold = nextSize.promise;
    h.settingsChanged();
    h.resize();
    const next = async () => { nextRead.resolve(); nextSize.resolve(); await tick(); };
    if (finished) await next();
    read.reject("옛 설정 오류");
    size.reject("옛 배치 오류");
    await tick();
    assert.deepEqual([h.loadError, h.layoutError, h.notices], [null, null, []]);
    if (!finished) {
      assert.deepEqual(h.panel(), { what: "설정", error: null });
      await next();
    }
    assert.equal(h.panel(), null);
  }
});

/** 너비 1200인 녹화 틀이 다 나온 화면. Rust의 구멍 너비는 1190이다. */
async function wideFrame(settings = {}, replies = []) {
  const h = harness(replies);
  Object.assign(h.rust, settings);
  h.width = 1200;
  h.first();
  await tick();
  assert.deepEqual([h.panel(), h.rustHole.w], [null, 1190]);
  return h;
}
const recorded = (h) => h.started.map((s) => s.hole.w);

test("창 크기나 배율이 바뀐 직후 누른 녹화는 새 영역이 Rust에 반영된 뒤 한 번만 시작한다", async () => {
  for (const [event, change, width] of [["resize", { width: 600 }, 590], ["rescale", { scale: 1.5 }, 1184]]) {
    for (const slow of ["windowHold", "holeHold"]) {
      const h = await wideFrame(), late = Promise.withResolvers();
      Object.assign(h, change, { [slow]: late.promise });
      h[event]();
      const pressed = h.key();
      await tick();
      assert.deepEqual([recorded(h), h.rustHole.w, h.preparing, h.panel()], [[], 1190, true, null], `${event} ${slow}`);
      late.resolve();
      await pressed;
      assert.deepEqual([recorded(h), h.preparing], [[width], false], `${event} ${slow}`);
    }
  }
  // 기다리는 동안 다시 누르면 취소한다.
  const h = await wideFrame(), late = Promise.withResolvers();
  Object.assign(h, { width: 600, windowHold: late.promise });
  h.resize();
  const pressed = h.key();
  await tick();
  await h.key();
  late.resolve();
  await pressed;
  assert.deepEqual([recorded(h), h.stops, h.preparing], [[], 1, false]);
});

test("새 배치에 실패하면 옛 영역으로 녹화하지 않고 까닭을 보여 주며, 복구한 뒤 새로 눌러야 시작한다", async () => {
  for (const kind of ["windowError", "scaleError", "holeError"]) {
    for (const way of ["retry", "key"]) {
      const h = await wideFrame();
      Object.assign(h, { width: 600, [kind]: "배치 실패" });
      h.resize();
      await h.key();
      await tick();
      const failed = { what: "녹화 틀", error: "배치 실패" };
      assert.deepEqual([recorded(h), h.preparing, h.panel()], [[], false, failed], kind);
      // 실패가 이어져도 다시 읽기만 한다.
      await h[way]();
      await tick();
      assert.deepEqual([recorded(h), h.panel()], [[], failed], kind);
      h[kind] = null;
      await h[way]();
      assert.deepEqual(h.panel(), { what: "녹화 틀", error: null }, kind);
      await h.key();
      await tick();
      assert.deepEqual([recorded(h), h.panel(), h.rustHole.w], [[], null, 590], kind);
      await h.key();
      assert.deepEqual([recorded(h), h.stops], [[590], 0], kind);
    }
  }
});

test("겹친 배치는 마지막 것만 기다리고, 늦은 옛 구멍이나 옛 오류가 새 영역을 바꾸지 않는다", async () => {
  const h = await wideFrame(), first = Promise.withResolvers();
  Object.assign(h, { width: 900, holeHold: first.promise });
  h.resize();
  await tick();
  Object.assign(h, { width: 600, holeHold: null });
  h.resize();
  const pressed = h.key();
  await tick();
  assert.deepEqual([recorded(h), h.holes.map((r) => r.w)], [[], [1190, 890]], "앞 구멍이 끝나야 다음 구멍을 보낸다");
  first.resolve();
  await pressed;
  assert.deepEqual([recorded(h), h.rustHole.w], [[590], 590]);

  const late = await wideFrame(), old = Promise.withResolvers();
  Object.assign(late, { width: 900, windowHold: old.promise });
  late.resize();
  Object.assign(late, { width: 600, windowHold: null });
  late.resize();
  // 옛 크기 조회가 끝나지 않아도 새 배치가 반영됐으면 시작한다.
  await late.key();
  assert.deepEqual(recorded(late), [590]);
  old.reject("옛 오류");
  await tick();
  assert.deepEqual([late.panel(), late.layoutError, late.rustHole.w], [null, null, 590]);
});

test("설정 조회나 카운트다운을 기다리는 동안 창 크기가 바뀌면 새 영역으로 시작한다", async () => {
  const h = await wideFrame(), read = Promise.withResolvers(), size = Promise.withResolvers();
  h.readHold = read.promise;
  const reading = h.sync.refresh();
  const pressed = h.key();
  Object.assign(h, { width: 600, windowHold: size.promise });
  h.resize();
  read.resolve();
  await reading;
  await tick();
  assert.deepEqual(recorded(h), []);
  size.resolve();
  await pressed;
  assert.deepEqual(recorded(h), [590]);

  const c = await wideFrame({ recCountdownSec: 1 }), late = Promise.withResolvers();
  await c.key();
  Object.assign(c, { width: 600, windowHold: late.promise });
  c.resize();
  c.second();
  await tick();
  assert.deepEqual(recorded(c), []);
  late.resolve();
  await tick();
  assert.deepEqual(recorded(c), [590]);
});

test("기다리는 동안 배치에 실패하면 시작을 취소하고, 저절로 복구돼도 다시 누를 때까지 녹화하지 않는다", async () => {
  for (const countdown of [false, true]) {
    const h = await wideFrame(countdown ? { recCountdownSec: 1 } : {}), read = Promise.withResolvers();
    if (!countdown) h.readHold = read.promise;
    const reading = countdown ? null : h.sync.refresh();
    const pressed = h.key();
    await tick();
    assert.deepEqual([h.second !== null, h.preparing === true], [countdown, !countdown]);
    Object.assign(h, { width: 600, windowError: "창 조회 실패" });
    h.resize();
    await tick();
    assert.deepEqual([h.second, h.countdown, h.preparing], [null, null, false]);
    h.windowError = null;
    h.resize();
    await tick();
    read.resolve();
    await Promise.all([reading, pressed]);
    await tick();
    assert.deepEqual([h.panel(), recorded(h)], [null, []]);
    await h.key();
    h.second?.();
    await tick();
    assert.deepEqual(recorded(h), [590]);
  }

  // Rust가 장치를 준비하는 중이면 그 준비도 취소한다.
  const h = await wideFrame(), device = Promise.withResolvers();
  h.startHold = device.promise;
  const pressed = h.key();
  await tick();
  assert.equal(h.started.length, 1);
  h.windowError = "창 조회 실패";
  h.resize();
  await tick();
  assert.deepEqual([h.stops, h.preparing, h.canceling], [1, false, true]);
  device.resolve();
  await pressed;
  assert.equal(h.canceling, false);
});

test("배치 실패는 녹화 중 정지와 전체 화면 녹화를 막지 않고, 오류 자리는 녹화가 끝난 뒤에만 연다", async () => {
  const h = await wideFrame();
  Object.assign(h, { recording: true, width: 600, windowError: "창 조회 실패" });
  h.resize();
  await tick();
  h.showFailure();
  await tick();
  assert.deepEqual([h.panel(), h.holes.length], [null, 1]);
  await h.key();
  assert.equal(h.stops, 1);
  h.recording = false;
  assert.deepEqual(h.panel(), { what: "녹화 틀", error: "창 조회 실패" });
  h.showFailure();
  await tick();
  assert.deepEqual(h.holes.at(-1), { x: 0, y: 200, w: 1, h: 1 });
  // 다시 배치하는 중에는 새 구멍을 덮지 않는다.
  h.windowError = null;
  h.retry();
  h.showFailure();
  await tick();
  h.showFailure();
  await tick();
  assert.deepEqual([h.panel(), h.holes.length, h.rustHole.w], [null, 3, 590]);

  const full = await wideFrame();
  full.fullRef.current = { x: 0, y: 0, w: 1920, h: 1080 };
  full.windowError = "창 조회 실패";
  full.resize();
  await tick();
  assert.equal(full.panel(), null);
  await full.key();
  assert.equal(full.started.length, 1);
});

const shot = (h) => h.started.map((s) => [s.hole.w, s.hole.h, s.fps]);
/** 녹화를 누르고, 카운트다운이 시작됐으면 끝까지 센다. */
async function record(h) {
  await h.key();
  h.second?.();
  await tick();
}

test("해상도와 FPS를 입력하다 녹화를 누르면 둘 다 적용을 마친 뒤 한 번만 시작한다", async () => {
  for (const recCountdownSec of [0, 1]) {
    const h = await wideFrame({ recCountdownSec }), size = Promise.withResolvers(), save = Promise.withResolvers();
    h.typeSize("320", "180");
    h.typeFps("47");
    Object.assign(h, { sizeHold: size.promise, hold: save.promise });
    const pressed = h.key();
    await tick();
    assert.deepEqual([shot(h), h.preparing, h.countdown, h.sizeDraft], [[], true, null, { w: "320", h: "180", edited: true }]);
    size.resolve();
    await tick();
    assert.deepEqual([h.rustHole.w, h.rustHole.h, h.sent], [320, 180, [{ fps: 47 }]]);
    assert.deepEqual([shot(h), h.countdown, h.sizeDraft, h.fpsDraft], [[], null, null, "47"]);
    save.resolve();
    await pressed;
    if (recCountdownSec) {
      assert.deepEqual([shot(h), h.countdown, h.preparing], [[], 1, false]);
      h.second();
      await tick();
    }
    assert.deepEqual(shot(h), [[320, 180, 47]]);
    assert.deepEqual([h.fpsDraft, h.preparing, h.notices], [null, false, []]);
  }
});

test("잘못된 해상도나 FPS가 남아 있으면 까닭을 알리고 녹화하지 않으며, 고쳐서 다시 누르면 시작한다", async () => {
  for (const recCountdownSec of [0, 1]) {
    // 앞부분만 숫자인 값도 거른다. 끝의 둘은 정확히 나타낼 수 없는 큰 수와 무한대가 되는 수다.
    for (const bad of [
      "", "15", "글자", "1280×720", "640x480", "1280.5", "320px", "9007199254740993", "9".repeat(400),
    ]) {
      for (const [w, height] of [[bad, "180"], ["320", bad]]) {
        const h = await wideFrame({ recCountdownSec });
        h.typeSize(w, height);
        await record(h);
        assert.deepEqual([shot(h), h.resizes, h.preparing, h.countdown], [[], [], false, null], `${w} / ${height}`);
        assert.match(h.notices.join(), /16 이상/);
        assert.deepEqual(h.sizeDraft, { w, h: height, edited: true });
        // 앞뒤 공백은 있어도 된다.
        h.typeSize(" 320 ", "\t180 ");
        await record(h);
        assert.deepEqual(shot(h), [[320, 180, 30]]);
      }
    }
    for (const fps of ["", "0", "101", "글자"]) {
      const h = await wideFrame({ recCountdownSec });
      h.typeFps(fps);
      await record(h);
      assert.deepEqual([shot(h), h.sent, h.preparing, h.countdown, h.fpsDraft], [[], [], false, null, fps]);
      assert.match(h.notices.join(), /1~100/);
      h.typeFps("47");
      await record(h);
      assert.deepEqual(shot(h), [[1190, 482, 47]]);
    }
  }
});

test("입력한 값을 적용하지 못하면 옛 값으로 시작하지 않고 입력을 남겨 다시 시도할 수 있다", async () => {
  for (const recCountdownSec of [0, 1]) {
    // 창 크기를 바꾸지 못하거나, 바꿨어도 크기가 제한된 경우
    for (const [fail, fixed, notice] of [
      [{ sizeError: "창 오류" }, { sizeError: null }, /해상도를 바꾸지 못했습니다.*창 오류/],
      [{ maxWidth: 1000 }, { maxWidth: undefined }, /맞추지 못했습니다/],
    ]) {
      const h = await wideFrame({ recCountdownSec });
      h.typeSize("1500", "180");
      Object.assign(h, fail);
      await record(h);
      assert.deepEqual([shot(h), h.preparing, h.countdown, h.sizeDraft], [[], false, null, { w: "1500", h: "180", edited: true }]);
      assert.equal(h.notices.length, 1);
      assert.match(h.notices[0], notice);
      Object.assign(h, fixed);
      await record(h);
      assert.deepEqual([shot(h), h.sizeDraft], [[[1500, 180, 30]], null]);
    }

    const fps = await wideFrame({ recCountdownSec }, ["디스크"]);
    fps.typeFps("47");
    await record(fps);
    assert.deepEqual([shot(fps), fps.preparing, fps.countdown, fps.fpsDraft], [[], false, null, "47"]);
    assert.match(fps.notices.join(), /되돌렸습니다.*디스크/);
    await record(fps);
    assert.deepEqual([shot(fps), fps.fpsDraft], [[[1190, 482, 47]], null]);

    // 새 영역을 Rust에 알리지 못하면 오류 화면으로 바뀌고, 복구한 뒤에도 입력이 남아 있다.
    const lost = await wideFrame({ recCountdownSec });
    lost.typeSize("320", "180");
    lost.holeError = "배치 실패";
    await record(lost);
    assert.deepEqual([shot(lost), lost.preparing, lost.panel()], [[], false, { what: "녹화 틀", error: "배치 실패" }]);
    lost.holeError = null;
    await record(lost);
    assert.deepEqual([shot(lost), lost.panel(), lost.sizeDraft], [[], null, { w: "320", h: "180", edited: true }]);
    await record(lost);
    assert.deepEqual(shot(lost), [[320, 180, 30]]);
  }
});

test("입력한 값을 적용하는 동안 다시 누르면 취소하고, 그 뒤 새로 누른 요청만 한 번 시작한다", async () => {
  for (const recCountdownSec of [0, 1]) {
    for (const again of [false, true]) {
      const h = await wideFrame({ recCountdownSec }), size = Promise.withResolvers();
      h.typeSize("320", "180");
      h.typeFps("47");
      h.sizeHold = size.promise;
      const jobs = [h.key()];
      await tick();
      await h.key();
      assert.deepEqual([h.stops, h.preparing], [1, false]);
      // 앞서 요청한 크기 변경이 끝나기 전에 새로 눌러도 겹쳐 바꾸지 않는다.
      if (again) jobs.push(h.key());
      await tick();
      size.resolve();
      await Promise.all(jobs);
      if (!again) {
        assert.deepEqual([shot(h), h.countdown, h.sent, h.fpsDraft], [[], null, [], "47"]);
        await h.key();
      }
      h.second?.();
      await tick();
      assert.deepEqual([shot(h), h.resizes.length, h.preparing], [[[320, 180, 47]], 1, false]);
    }
  }
});

test("Enter로 해상도를 적용하는 중에 누른 녹화도 결과를 기다리고, 실패하면 시작하지 않는다", async () => {
  for (const recCountdownSec of [0, 1]) {
    for (const sizeError of [null, "창 오류"]) {
      const h = await wideFrame({ recCountdownSec }), size = Promise.withResolvers();
      Object.assign(h, { sizeHold: size.promise, sizeError });
      h.typeSize("320", "180");
      h.enterSize();
      assert.equal(h.sizeDraft, null);
      const pressed = h.key();
      await tick();
      assert.deepEqual([shot(h), h.countdown], [[], null]);
      size.resolve();
      await pressed;
      h.second?.();
      await tick();
      assert.deepEqual([shot(h), h.notices.length], sizeError ? [[], 1] : [[[320, 180, 30]], 0]);
    }
  }
  // Enter와 체크는 잘못된 값을 녹화 시작과 같은 기준으로 거른다.
  const h = await wideFrame();
  h.typeSize("15", "180");
  h.enterSize();
  h.typeFps("101");
  h.enterFps();
  assert.deepEqual([h.resizes, h.sent, h.sizeDraft, h.fpsDraft], [[], [], null, null]);
  assert.match(h.notices.join(), /16 이상.*1~100/);
  h.typeFps("47");
  h.enterFps();
  await h.key();
  assert.deepEqual(shot(h), [[1190, 482, 47]]);
});

test("카운트다운 중에 입력한 값도 시작 직전에 적용하고, 잘못된 값이면 시작하지 않는다", async () => {
  for (const [w, expected] of [["320", [[320, 180, 30]]], ["5", []]]) {
    const h = await wideFrame({ recCountdownSec: 1 });
    await h.key();
    h.typeSize(w, "180");
    h.second();
    await tick();
    assert.deepEqual([shot(h), h.notices.length, h.preparing], [expected, expected.length ? 0 : 1, false]);
  }
});

test("전체 화면과 창 맞추기는 입력칸만 열고 바꾸지 않았으면 유지하고, 바꿨으면 새 틀로 녹화한다", async () => {
  const area = { x: 0, y: 0, w: 1920, h: 1080 };
  for (const kind of ["fullRef", "detached"]) {
    for (const input of ["열기만", "같은 값", "다른 값"]) {
      const h = await wideFrame({ sizePresets: [] }), before = kind === "fullRef" ? area : { hole: area };
      h[kind].current = before;
      // 바뀐 배치가 화면에 나온 뒤 입력칸을 연다.
      h.resize();
      await tick();
      h.pick("custom");
      assert.deepEqual(h.sizeDraft, { w: "1920", h: "1080", edited: false });
      if (input === "같은 값") h.typeSize("1920", "1080");
      if (input === "다른 값") h.typeSize(...(kind === "detached" ? ["640", "360"] : ["320", "180"]));
      await h.key();
      assert.deepEqual([h.started.length, h.sizeDraft], [1, null], kind);
      if (input === "다른 값") {
        assert.equal(h[kind].current, null);
        assert.deepEqual(shot(h), [kind === "fullRef" ? [320, 180, 30] : [640, 360, 30]]);
      } else {
        assert.equal(h[kind].current, before);
        assert.deepEqual(h.resizes, []);
      }
    }
  }
});

/** 녹화 영역이 1190×550인 화면. 크기 목록에 640×550, 위치 2에 640×360이 있다. */
async function areaFrame(settings = {}) {
  const h = await wideFrame({ sizePresets: [[640, 550]], savedPositions: [null, [100, 200, 640, 360]], ...settings });
  h.height = 600;
  h.resize();
  await tick();
  assert.deepEqual([h.layout.hole.w, h.layout.hole.h], [1190, 550]);
  return h;
}
/** 실제로 녹화할 크기. 전체 화면이면 모니터, 아니면 Rust에 알린 구멍이다. */
const target = (h) => {
  const r = h.fullRef.current ?? h.rustHole;
  return [r.w, r.h];
};
const drag = (h, width, height) => { Object.assign(h, { width, height }); h.resize(); };
const CHOICES = {
  "전체 화면": [(h) => h.pick("full"), [1920, 1080]],
  "기본 영역": [(h) => h.pick("default"), [810, 482]],
  "되돌리기 단추": [(h) => h.restore(), [810, 482]],
  "모니터 절반": [(h) => h.pick("half"), [960, 490]],
  "모니터 1/4": [(h) => h.pick("quarter"), [480, 220]],
  "크기 목록": [(h) => h.pick("size:0"), [640, 550]],
  "위치 불러오기": [(h) => h.hotkey({ key: "2", code: "Digit2" }), [640, 360]],
  "창 맞추기": [(h) => h.pickWindow(), [700, 500]],
  "드래그 선택": [(h) => h.dragArea({ x: 200, y: 200, w: 500, h: 300 }), [500, 300]],
};
const NATIVE = {
  "창 끌기": [(h) => drag(h, 650, 600), [640, 550]],
  "화면 배율": [(h) => { h.scale = 2; h.rescale(); }, [1180, 500]],
};

test("해상도 입력칸을 열거나 고친 뒤 다른 영역을 정하면 입력을 닫고 나중에 정한 영역으로 녹화한다", async () => {
  for (const [name, [choose, size]] of Object.entries({ ...CHOICES, ...NATIVE })) {
    for (const recCountdownSec of [0, 1]) {
      for (const edited of [false, true]) {
        const h = await areaFrame({ recCountdownSec });
        h.pick("custom");
        assert.deepEqual(h.sizeDraft, { w: "1190", h: "550", edited: false });
        if (edited) h.typeSize("1000", "400");
        h.typeFps("47");
        choose(h);
        await tick();
        assert.deepEqual([h.sizeDraft, h.fpsDraft, target(h)], [null, "47", size], name);
        await record(h);
        assert.deepEqual([h.started.map((s) => s.fps), target(h), h.notices], [[47], size, []], name);
      }
    }
  }
});

test("고른 영역을 적용하는 중에 누른 녹화는 끝날 때까지 기다렸다가 새 영역으로 한 번만 시작한다", async () => {
  for (const [name, [choose, size]] of Object.entries(CHOICES)) {
    for (const recCountdownSec of [0, 1]) {
      const h = await areaFrame({ recCountdownSec }), late = Promise.withResolvers();
      h.typeSize("1000", "400");
      Object.assign(h, { sizeHold: late.promise, moveHold: late.promise });
      choose(h);
      const pressed = h.key();
      await tick();
      assert.deepEqual([h.started.length, h.countdown, h.preparing], [0, null, true], name);
      late.resolve();
      await pressed;
      h.second?.();
      await tick();
      assert.deepEqual([h.started.length, target(h), h.sizeDraft, h.notices], [1, size, null, []], name);
    }
  }
});

test("창을 끌어 바꾼 크기의 알림이 아직 오지 않았어도 옛 입력 대신 실제 창 크기로 녹화한다", async () => {
  for (const recCountdownSec of [0, 1]) {
    for (const edited of [false, true]) {
      const h = await areaFrame({ recCountdownSec });
      h.pick("custom");
      if (edited) h.typeSize("1000", "400");
      Object.assign(h, { width: 650, height: 600 });
      await record(h);
      assert.deepEqual([shot(h), h.resizes, h.sizeDraft], [[[640, 550, 30]], [], null]);
    }
  }
});

test("앱이 바꾼 크기의 늦은 알림, 같은 크기의 알림, 최소화와 취소한 선택은 입력 중인 값을 지우지 않는다", async () => {
  const h = await areaFrame();
  h.typeSize("320", "180");
  h.enterSize();
  await tick();
  assert.deepEqual([target(h), h.width, h.height], [[320, 180], 400, 230]);
  h.typeSize("500", "300");
  h.typeFps("47");
  const kept = () => assert.deepEqual([h.sizeDraft, h.fpsDraft], [{ w: "500", h: "300", edited: true }, "47"]);
  for (const event of ["resize", "rescale"]) {
    h[event]();
    await tick();
    kept();
  }
  // 최소화하면 작은 제목 표시줄 크기가 온다. 최소화한 동안에도, 되살린 뒤에도 툴바보다 좁은 틀이 그대로다.
  h.minimized = true;
  drag(h, 199, 34);
  await tick();
  kept();
  assert.deepEqual(target(h), [320, 180]);
  h.minimized = false;
  drag(h, 400, 230);
  await tick();
  kept();
  assert.deepEqual(target(h), [320, 180]);
  h.pick("window");
  h.pick("area");
  await tick();
  kept();
  await record(h);
  assert.deepEqual(shot(h), [[500, 300, 47]]);
});

test("고른 영역을 적용하지 못하면 알리고 녹화를 취소하며, 입력을 남겨 다시 누르면 적용한다", async () => {
  for (const recCountdownSec of [0, 1]) {
    for (const [choose, fail] of [
      [(h) => h.pick("size:0"), "sizeError"], [(h) => h.pickWindow(), "boundsError"], [(h) => h.pick("full"), "fullError"],
    ]) {
      const h = await areaFrame({ recCountdownSec });
      h.typeSize("500", "300");
      h.typeFps("47");
      h[fail] = "창 오류";
      choose(h);
      await record(h);
      assert.deepEqual([shot(h), h.preparing, h.countdown, h.fullRef.current], [[], false, null, null], fail);
      assert.deepEqual([h.sizeDraft, h.fpsDraft, target(h)], [{ w: "500", h: "300", edited: true }, "47", [1190, 550]]);
      assert.equal(h.notices.length, 1);
      assert.match(h.notices[0], /녹화 영역을 바꾸지 못했습니다.*창 오류/);
      h[fail] = null;
      await record(h);
      assert.deepEqual(shot(h), [[500, 300, 47]], fail);
    }
  }
  // 이미 세고 있던 카운트다운도 멈춘다.
  const h = await areaFrame({ recCountdownSec: 1 });
  await h.key();
  assert.equal(h.countdown, 1);
  h.boundsError = "창 오류";
  h.pickWindow();
  await tick();
  assert.deepEqual([h.second, h.countdown, h.started.length], [null, null, 0]);
});

test("고른 크기로 정확히 맞추지 못하면 한 번 확인하게 하고, 다시 누르면 화면에 보이는 영역으로 녹화한다", async () => {
  for (const recCountdownSec of [0, 1]) {
    const h = await areaFrame({ recCountdownSec });
    h.typeSize("1000", "400");
    h.maxWidth = 500;
    h.pick("size:0");
    await record(h);
    assert.deepEqual([shot(h), h.sizeDraft, h.notices.length], [[], null, 1]);
    assert.match(h.notices[0], /정확히 맞추지 못했습니다/);
    await record(h);
    assert.deepEqual(shot(h), [[490, 550, 30]]);
  }
});

test("영역을 잇달아 고르면 앞 선택의 응답이 늦어도 마지막에 고른 영역만 남는다", async () => {
  const h = await areaFrame(), bounds = Promise.withResolvers();
  h.boundsHold = bounds.promise;
  h.pickWindow();
  await tick();
  h.pick("size:0");
  const pressed = h.key();
  await tick();
  assert.equal(h.started.length, 0);
  bounds.resolve();
  await pressed;
  assert.deepEqual([shot(h), h.notices], [[[640, 550, 30]], []]);

  const many = await areaFrame(), move = Promise.withResolvers();
  many.moveHold = move.promise;
  many.pick("half");
  await tick();
  many.pick("full");
  many.pick("size:0");
  move.resolve();
  await tick();
  assert.deepEqual([many.fullRef.current, target(many)], [null, [640, 550]]);

  // 전체 화면이 적용되는 중에 고른 크기도 전체 화면을 끄고 적용한다.
  const full = await areaFrame(), slow = Promise.withResolvers();
  full.moveHold = slow.promise;
  full.pick("full");
  await tick();
  full.pick("size:0");
  slow.resolve();
  await tick();
  assert.deepEqual([full.fullRef.current, target(full)], [null, [640, 550]]);
});

test("영역을 고른 뒤 새로 고친 해상도는 적용이 늦게 끝나도 남아 녹화에 쓰고, 열기만 한 칸은 닫는다", async () => {
  for (const edited of [false, true]) {
    const h = await areaFrame(), late = Promise.withResolvers();
    h.sizeHold = late.promise;
    h.pick("size:0");
    await tick();
    h.pick("custom");
    if (edited) h.typeSize("500", "300");
    late.resolve();
    await tick();
    assert.deepEqual([h.sizeDraft, target(h)], [edited ? { w: "500", h: "300", edited: true } : null, [640, 550]]);
    await record(h);
    assert.deepEqual(shot(h), [edited ? [500, 300, 30] : [640, 550, 30]]);
  }
});

test("배율이 다른 모니터에 저장한 위치도 저장한 크기와 자리 그대로 불러온다", async () => {
  const h = await areaFrame({ savedPositions: [null, [2000, 100, 640, 360]] });
  h.scaleAt = (x) => (x >= 1920 ? 1.5 : 1);
  h.hotkey({ key: "2", code: "Digit2" });
  await record(h);
  assert.deepEqual([shot(h), h.notices], [[[640, 360, 30]], []]);
  assert.deepEqual([h.x + h.rustHole.x, h.y + h.rustHole.y], [2000, 100]);
});

test("화면 끝에서 크기를 고르거나 입력하면 툴바까지 화면 안으로 옮겨 녹화한다", async () => {
  const hole = (h) => [h.x + h.rustHole.x, h.y + h.rustHole.y, h.rustHole.w, h.rustHole.h];
  // 오른쪽 아래 끝: 두 번째 모니터는 x 1920~4480, y 0~1440
  for (const [x, y, bottom, expected] of [
    [4000, 1300, false, [3840, 890]], [4000, 1300, true, [3840, 845]], [4000, 100, false, [3840, 145]],
    [-300, 200, false, [0, 245]], [200, -500, false, [205, 45]],
  ]) {
    for (const choose of [(h) => h.pick("size:0"), (h) => h.typeSize("640", "550")]) {
      const h = await areaFrame();
      Object.assign(h, { x, y });
      h.setBottom(bottom);
      choose(h);
      await record(h);
      assert.deepEqual([hole(h), h.notices], [[...expected, 640, 550], []]);
      assert.deepEqual(shot(h), [[640, 550, 30]]);
    }
  }
  // 두 모니터에 걸쳐 다 보이는 영역은 옮기지 않는다.
  const h = await areaFrame();
  Object.assign(h, { x: 1600, y: 100 });
  h.pick("size:0");
  await record(h);
  assert.deepEqual([hole(h), h.notices], [[1605, 145, 640, 550], []]);
});

test("모니터만 한 크기는 화면에 꼭 맞추고, 화면보다 크면 검게 녹화될 부분이 있다고 알린다", async () => {
  const h = await areaFrame();
  h.typeSize("1920", "1080");
  await record(h);
  assert.deepEqual([h.x + h.rustHole.x, h.y + h.rustHole.y, shot(h), h.notices], [0, 0, [[1920, 1080, 30]], []]);
  // 툴바를 둘 자리가 없으면 녹화 영역 위에 띄우고 캡처에서 뺀다.
  assert.equal(h.detached.current !== null, true);

  const big = await areaFrame();
  big.typeSize("5000", "1000");
  await record(big);
  assert.deepEqual(shot(big), [[5000, 1000, 30]]);
  assert.match(big.notices.join(), /화면보다 큽니다/);
});

test("입력한 FPS를 저장하는 동안 다른 창에서 소리를 바꾸면 시작하지 않고 확인하게 한다", async () => {
  const h = await wideFrame(), save = Promise.withResolvers();
  h.typeFps("47");
  h.hold = save.promise;
  const pressed = h.key();
  await tick();
  h.rust.recDirectSaveAudio = false;
  save.resolve();
  await pressed;
  assert.deepEqual([shot(h), h.fpsDraft], [[], null]);
  assert.match(h.notices.join(), /소리 설정/);
  await h.key();
  assert.deepEqual(h.started.map((s) => [s.fps, s.expectedAudio]), [[47, false]]);
});

test("녹화 중에는 최소화와 닫기 단추를 누를 수 없고, 끝나면 다시 누를 수 있다", () => {
  const recorder = open("Recorder.tsx");
  const draw = (call, recording) => recorder.run(recorder.button(call), {
    React, recording, win: { minimize() {}, close() {} }, cancelStart() {}, IconMinus: () => null, IconX: () => null,
  }).props;
  for (const [call, idle, busy] of [["win.minimize", /^최소화$/, /최소화할 수 없습니다/], ["win.close", /^닫기/, /닫을 수 없습니다/]])
    for (const recording of [false, true, false]) {
      const { disabled, title } = draw(call, recording);
      assert.equal(disabled, recording);
      assert.match(title, recording ? busy : idle);
    }
});

test("설정을 못 읽은 화면은 좁은 툴바 자리에 오류와 다시 시도·닫기를 그린다", () => {
  const recorder = open("Recorder.tsx");
  const LoadPanel = recorder.run(recorder.variable("LoadPanel"), { React, TOOLBAR: 40, IconX: () => null });
  const layout = { dpr: 1.5, bar: { x: 30, y: 15, w: 600, h: 60 }, t: 60 };
  const calls = [];
  const draw = (layout, error) => LoadPanel({
    layout, what: "설정", error, onRetry: () => calls.push("다시"), onClose: () => calls.push("닫기"),
  });
  const failed = draw(layout, "통신 실패");
  const html = renderToStaticMarkup(failed);
  assert.match(html, /style="left:20px;top:10px;width:400px;height:40px"/);
  assert.match(html, /role="alert"[^>]*>설정을 불러오지 못했습니다\. 통신 실패</);
  const buttons = (node) => [node].flat(9).flatMap((n) =>
    !n?.props ? [] : n.type === "button" ? [n] : buttons(n.props.children ?? []));
  for (const button of buttons(failed)) button.props.onClick();
  assert.deepEqual(calls, ["다시", "닫기"]);
  // 배치를 모르면 창 맨 위에 그린다. 읽는 중에도 닫을 수 있다.
  assert.match(renderToStaticMarkup(draw(null, "통신 실패")), /style="left:0;top:0;width:100%;height:40px"/);
  assert.match(renderToStaticMarkup(draw(layout, null)), /role="status"[^>]*>설정을 불러오는 중입니다/);
  assert.equal(buttons(draw(layout, null)).length, 1);
});

test("설정을 읽거나 저장하는 동안 닫은 녹화 틀은 다시 열어도 새 요청만 시작한다", async () => {
  for (const cancel of ["close", "altF4"]) {
    for (const save of [false, true]) {
      const h = harness(), waiting = Promise.withResolvers();
      await h.ready();
      if (save) h.hold = waiting.promise;
      else h.readHold = waiting.promise;
      const io = save ? h.change({ fps: 60 }) : h.sync.refresh();
      const first = h.toggle();
      assert.equal(h.preparing, true);
      h[cancel]();
      assert.equal(h.preparing, false);
      h.epoch = 1;
      waiting.resolve();
      await Promise.all([io, first]);
      assert.equal(h.started.length, 0);
      await h.toggle();
      assert.deepEqual(h.started.map((s) => [s.epoch, s.expectedAudio]), [[1, true]]);
    }
  }
});

test("이전 시작 요청이 끝나도 다시 연 녹화 틀에서 누른 준비는 취소되지 않는다", async () => {
  const h = harness(), pending = Promise.withResolvers();
  await h.ready();
  h.readHold = pending.promise;
  const reading = h.sync.refresh();
  const first = h.toggle();
  h.close();
  h.epoch = 2;
  const second = h.toggle();
  pending.resolve();
  await Promise.all([reading, first, second]);
  assert.deepEqual(h.started.map((s) => s.epoch), [2]);
  assert.equal(h.preparing, false);
});

test("설정 파일에 쓰지 못하면 녹음 스위치가 실제 값으로 돌아오고 카운트다운을 멈춘다", async () => {
  const h = harness(["디스크"]);
  await h.ready();
  await h.change({ recDirectSaveAudio: false });
  assert.equal(h.rust.recDirectSaveAudio, true);
  assert.equal(h.screen.recDirectSaveAudio, true);
  assert.equal(h.countdowns, 1);
  assert.match(h.notices.join(), /되돌렸습니다.*디스크/);
});

test("단축키 등록만 실패하면 적용된 새 값을 보여 주고 녹화도 막지 않는다", async () => {
  const h = harness(["단축키"]);
  await h.ready();
  const saved = h.change({ recDirectSaveAudio: false });
  await h.begin();
  await saved;
  assert.equal(h.screen.recDirectSaveAudio, false);
  assert.deepEqual(h.screen.recentFiles, ["새 파일"]);
  assert.deepEqual(h.notices, ["단축키"]);
  assert.equal(h.countdowns, 0);
  assert.equal(h.started.length, 1);
  assert.equal(h.started[0].recDirectSaveAudio, false);
});

test("저장이 끝나기 전에 누른 녹화는 새 설정이 적용된 뒤 시작한다", async () => {
  const h = harness();
  await h.ready();
  const { promise, resolve } = Promise.withResolvers();
  h.hold = promise;
  h.change({ recDirectSaveAudio: false });
  const started = h.toggle();
  await tick();
  assert.equal(h.started.length, 0);
  resolve();
  await started;
  assert.equal(h.started[0].recDirectSaveAudio, false);
});

test("기다리던 저장이 실패하거나 그사이 정지를 누르면 녹화를 시작하지 않는다", async () => {
  for (const stop of [false, true]) {
    const h = harness(stop ? [] : ["디스크"]);
    await h.ready();
    const { promise, resolve } = Promise.withResolvers();
    h.hold = promise;
    h.change({ recDirectSaveAudio: false });
    const started = h.toggle();
    await tick();
    if (stop) await h.toggle();
    resolve();
    await started;
    assert.equal(h.started.length, 0);
    assert.equal(h.stops, stop ? 1 : 0);
    // 다음에 다시 누르면 시작한다
    await h.toggle();
    assert.equal(h.started.length, 1);
  }
});

test("빠르게 여러 번 바꾸면 차례로 저장하고 도중에 읽은 옛 값으로 되돌리지 않는다", async () => {
  const h = harness();
  await h.ready();
  const { promise, resolve } = Promise.withResolvers();
  h.hold = promise;
  const jobs = [h.save({ recDirectSaveAudio: false }), h.save({ captureCursor: false }), h.save({ fps: 24 })];
  await h.sync.refresh();
  await tick();
  assert.equal(h.sent.length, 1, "앞 저장이 끝나야 다음 저장을 보낸다");
  assert.deepEqual([h.screen.recDirectSaveAudio, h.screen.captureCursor, h.screen.fps], [false, false, 24]);
  resolve();
  assert.deepEqual(await Promise.all(jobs), [true, true, true]);
  assert.equal(h.sent.length, 3);
  assert.deepEqual(h.screen, h.rust);
  assert.deepEqual([h.rust.recDirectSaveAudio, h.rust.captureCursor, h.rust.fps], [false, false, 24]);
});

test("연속 저장에서 마지막 저장의 결과로 알리고 화면을 맞춘다", async () => {
  for (const [replies, sound, notices] of [[["디스크"], false, 0], [["디스크", "디스크"], true, 1], [[undefined, "디스크"], false, 1]]) {
    const h = harness([...replies]);
    await h.ready();
    const jobs = [h.save({ recDirectSaveAudio: false }), h.save({ captureCursor: false })];
    await Promise.all(jobs);
    assert.deepEqual(h.screen, h.rust);
    assert.equal(h.screen.recDirectSaveAudio, sound);
    assert.equal(h.notices.length, notices);
  }
});

test("실패한 뒤 실제 설정을 읽지 못하면 다시 읽을 때까지 녹화를 시작하지 않는다", async () => {
  let broken = false, shown;
  const sync = createSettingsSync({
    load: async () => { if (broken) throw "읽기 실패"; return { sound: true }; },
    store: async () => { throw "디스크"; }, show: (s) => { shown = s; }, fail: (_e, applied) => assert.equal(applied, null),
  });
  await sync.refresh();
  broken = true;
  assert.equal(await sync.save({ sound: false }), false);
  await assert.rejects(sync.settled(), /읽기 실패/);
  broken = false;
  assert.deepEqual(await sync.settled(), { sound: true });
  assert.deepEqual(shown, { sound: true });
});

test("다른 창의 설정을 기다리는 동안 녹음이 켜지면 첫 클릭은 취소하고 새 값을 확인한다", async () => {
  for (const changed of [false, true]) {
    const h = harness();
    h.rust.recDirectSaveAudio = false;
    await h.ready();
    const pending = Promise.withResolvers();
    h.readHold = pending.promise;
    h.rust.recDirectSaveAudio = changed;
    const refresh = h.sync.refresh();
    const first = h.begin();
    await tick();
    assert.equal(h.started.length, 0);
    pending.resolve();
    await Promise.all([refresh, first]);
    assert.equal(h.screen.recDirectSaveAudio, changed);
    if (changed) {
      assert.equal(h.started.length, 0);
      assert.match(h.notices.join(), /소리 설정/);
      await h.begin();
    }
    assert.deepEqual(h.started.map((s) => s.expectedAudio), [changed]);
  }
});

test("다른 창의 설정 읽기를 기다리다가 정지하면 늦은 응답이 와도 시작하지 않는다", async () => {
  const h = harness();
  await h.ready();
  const pending = Promise.withResolvers();
  h.readHold = pending.promise;
  const refresh = h.sync.refresh();
  const first = h.toggle();
  await tick();
  await h.toggle();
  pending.resolve();
  await Promise.all([refresh, first]);
  assert.equal(h.stops, 1);
  assert.equal(h.started.length, 0);
});

test("녹음 끄기 저장과 재조회가 모두 실패하면 다음 시작은 실제 상태만 확인한다", async () => {
  const h = harness(["디스크"]);
  await h.ready();
  h.readError = "읽기 실패";
  assert.equal(await h.change({ recDirectSaveAudio: false }), false);
  assert.equal(h.screen.recDirectSaveAudio, false);
  assert.match(h.notices.at(-1), /실제 설정을 확인하지 못했습니다/);
  h.readError = null;
  await h.toggle();
  assert.equal(h.started.length, 0);
  assert.equal(h.screen.recDirectSaveAudio, true);
  await h.toggle();
  assert.deepEqual(h.started.map((s) => s.expectedAudio), [true]);
});

test("목록에 없는 FPS를 쓰는 중에도 직접 입력을 다시 고를 수 있다", () => {
  const recorder = open("Recorder.tsx");
  const FPS_LIST = recorder.run(recorder.variable("FPS_LIST"), {});
  for (const fps of [24, 30]) {
    const drafts = [], saved = [];
    const select = recorder.run(recorder.variable("fpsSelect"), {
      React, FPS_LIST, settings: { fps }, setFpsDraft: (v) => drafts.push(v), saveSettings: (s) => saved.push(s.fps),
    });
    const html = renderToStaticMarkup(select);
    assert.match(html, new RegExp(`<option value="${fps}" selected="">${fps} FPS</option>`));
    assert.match(html, /<option value="custom">직접 입력/);
    assert.equal(html.split(`>${fps} FPS<`).length, 2, "지금 값은 한 번만 보인다");
    select.props.onChange({ target: { value: "custom" } });
    select.props.onChange({ target: { value: "60" } });
    assert.deepEqual([drafts, saved], [[String(fps)], [60]]);
  }
});

test("가져오기에 성공하면 설정 창과 편집 창 모두 실제 적용한 소리와 최근 파일을 쓴다", async () => {
  const dialog = open("SettingsDialog.tsx");
  const applied = { fps: 24, recDirectSave: false, recDirectSaveAudio: false, recentFiles: ["최근.gif"] };
  let edits = { fps: 12 }, editor, error;
  const click = dialog.run(dialog.click("api.importSettings"), {
    blocked: false, shown: { current: true }, editedSince: { current: {} }, setImporting() {}, onSaving: () => () => {},
    onHold: () => () => {}, release: { current: null },
    api: {
      pickFile: async () => "설정.json",
      importSettings: async () => ({ settings: applied, hotkeyError: null }),
    },
    setEdits: (v) => { edits = v; }, onSaved: (s) => { editor = s; },
    setError: (e) => { error = e; }, errText, alertAsk() {},
  });
  await click();
  assert.equal(error, null);
  // 설정 창은 편집 창의 설정 위에 고치던 항목을 얹어 보여 준다.
  assert.deepEqual({ ...editor, ...edits }, applied);
  assert.deepEqual(editor, applied);
});

test("설정 가져오기가 단축키에서 실패하면 적용된 값을 보여 주고 다른 실패에서는 고치던 값을 남긴다", async () => {
  const dialog = open("SettingsDialog.tsx");
  for (const applied of [true, false]) {
    let edits = { fps: 12 }, editor = { fps: 30 }, error = null;
    const click = dialog.run(dialog.click("api.importSettings"), {
      blocked: false, shown: { current: true }, editedSince: { current: {} }, setImporting() {}, onSaving: () => () => {},
      onHold: () => () => {}, release: { current: null },
      api: {
        pickFile: async () => "설정.json",
        importSettings: async () => {
          if (applied) return { settings: { fps: 60 }, hotkeyError: "가져오기 오류" };
          throw "가져오기 오류";
        },
      },
      setEdits: (v) => { edits = v; }, onSaved: (s) => { editor = s; }, setError: (e) => { error = e; }, errText,
      alertAsk: () => assert.fail("성공 알림"),
    });
    await click();
    assert.deepEqual([{ ...editor, ...edits }.fps, editor.fps], applied ? [60, 60] : [12, 30]);
    assert.equal(error, "가져오기 오류");
  }
});
