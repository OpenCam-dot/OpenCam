import test from "node:test";
import assert from "node:assert/strict";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createSettingsSync } from "../src/settingsSync.ts";
import { open } from "./tsx.mjs";

const errText = String;
const tick = () => new Promise((resolve) => setTimeout(resolve));

/** Rust 설정과 녹화 창을 모의로 잇는다. replies: 저장마다 "디스크"(적용 안 됨) / "단축키"(적용됨) / 없음(성공) */
function harness(replies = []) {
  const rust = { fps: 30, captureCursor: true, recDirectSave: true, recDirectSaveAudio: true, recentFiles: ["옛 파일"] };
  const h = { rust, screen: { ...rust }, notices: [], sent: [], started: [], stops: 0, countdowns: 0, hold: null };
  const recorder = open("Recorder.tsx");
  const api = {
    getSettings: async () => structuredClone(rust),
    setSettings: async (next) => {
      h.sent.push(structuredClone(next));
      const reply = replies.shift();
      await h.hold;
      if (reply !== "디스크") Object.assign(rust, structuredClone(next), { recentFiles: ["새 파일"] });
      if (reply) throw reply;
    },
    recStart: async () => { h.started.push(structuredClone(rust)); },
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
  const startPending = { current: false }, startCancelled = { current: false };
  const begin = { ...scope, startPending, startCancelled, setPreparing() {}, selectedSec: null };
  h.begin = recorder.run(recorder.variable("beginRecord"), begin);
  h.toggle = recorder.run(recorder.variable("toggleRecord"), {
    ...begin, recording: false, countdownTimer: { current: null }, invalidTimer: false, applyTimer() {},
    settings: { recCountdownSec: 0 }, beginRecord: h.begin,
  });
  h.ready = async () => { await created?.refresh(); };
  /** 화면에 보이는 값에서 하나만 바꾼다 */
  h.change = (patch) => h.save({ ...h.screen, ...patch });
  return h;
}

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
    store: async () => { throw "디스크"; }, show: (s) => { shown = s; }, fail: (_e, applied) => assert.equal(applied, false),
  });
  await sync.refresh();
  broken = true;
  assert.equal(await sync.save({ sound: false }), false);
  await assert.rejects(sync.settled(), /읽기 실패/);
  broken = false;
  assert.equal(await sync.settled(), true);
  assert.deepEqual(shown, { sound: true });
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
