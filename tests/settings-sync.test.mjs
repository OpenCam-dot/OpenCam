import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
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
      h.started.push({ ...structuredClone(rust), expectedAudio: audio, epoch, timer });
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
    CANCELING: recorder.run(recorder.variable("CANCELING"), {}),
    setPreparing(v) { h.preparing = v; }, setCanceling(v) { h.canceling = v; },
  };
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
    h.screen = null;
    h.loadError = null;
    const load = {
      ...begin, loaded: { get current() { return h.screen !== null; } },
      setLoadError(e) { h.loadError = e; }, relayout: async () => { if (h.layoutError) throw h.layoutError; },
    };
    load.loadSettings = recorder.run(recorder.variable("loadSettings"), load);
    load.retryLoad = recorder.run(recorder.variable("retryLoad"), load);
    h.retry = load.retryLoad;
    h.key = () => recorder.run(recorder.variable("toggleRecord"), {
      ...load, recording: false, countdownTimer: { current: null }, invalidTimer: false, applyTimer() {},
      settings: h.screen, layout: {}, loadError: h.loadError, beginRecord: h.begin,
    })();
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
  const real = file.run(file.variable("api"), { invoke: async (...args) => calls.push(args) });
  await real.updateSettings({ fps: 24 });
  assert.deepEqual(calls, [["update_settings", { patch: { fps: 24 } }]]);
  const rust = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
  assert.match(rust, /#\[tauri::command\]\s*fn update_settings\([^)]*\bpatch: SettingsPatch\)/);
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
  h.layoutError = "창 조회 실패";
  h.first();
  await tick();
  h.retry();
  await tick();
  assert.equal(h.loadError, "창 조회 실패");
  h.layoutError = null;
  h.readError = "읽기 실패";
  h.retry();
  await tick();
  assert.deepEqual(h.notices, ["읽기 실패"]);
  assert.equal(h.started.length, 0);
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
  let draft, editor, error;
  const click = dialog.run(dialog.click("api.importSettings"), {
    api: {
      pickFile: async () => "설정.json", getSettings: async () => ({ fps: 30 }),
      importSettings: async () => applied,
    },
    setS: (s) => { draft = s; }, onSaved: (s) => { editor = s; },
    setError: (e) => { error = e; }, errText, alertAsk() {},
  });
  await click();
  assert.equal(error, null);
  assert.deepEqual(draft, applied);
  assert.deepEqual(editor, applied);
});

test("설정 가져오기가 단축키에서 실패하면 적용된 값을 보여 주고 다른 실패에서는 고치던 값을 남긴다", async () => {
  const dialog = open("SettingsDialog.tsx");
  for (const applied of [true, false]) {
    let rust = { fps: 30 }, draft = { fps: 12 }, editor = rust, error = null;
    const click = dialog.run(dialog.click("api.importSettings"), {
      api: {
        pickFile: async () => "설정.json", getSettings: async () => ({ ...rust }),
        importSettings: async () => { if (applied) rust = { fps: 60 }; throw "가져오기 오류"; },
      },
      setS: (s) => { draft = s; }, onSaved: (s) => { editor = s; }, setError: (e) => { error = e; }, errText,
      alertAsk: () => assert.fail("성공 알림"),
    });
    await click();
    assert.deepEqual([draft.fps, editor.fps], applied ? [60, 60] : [12, 30]);
    assert.equal(error, "가져오기 오류");
  }
});
