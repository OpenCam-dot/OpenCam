// 설정 창과 저장 창이 다른 창에서 바꾼 설정을 옛 값으로 되돌리지 않는지 확인한다.
import test from "node:test";
import assert from "node:assert/strict";
import React from "react";
import { harness } from "./editorHarness.mjs";
import { open } from "./tsx.mjs";

const tick = () => new Promise((resolve) => setTimeout(resolve));
const errText = String;
const START = {
  outputDir: "C:\\옛 폴더", fps: 30, captureCursor: true, recDirectSave: true, recDirectSaveAudio: true,
  hotkeyRecord: "F2", recentFiles: ["최근.gif"], enableUndo: true,
};

/**
 * 실제 편집 창과 설정 창을 모의 Rust 설정에 잇는다.
 * replies: 저장마다 "디스크"(적용 안 됨) / "단축키"(적용됨) / 없음(성공)
 */
async function settingsWindow(replies = []) {
  const rust = structuredClone(START), h = harness();
  const w = {
    h, rust, sent: [], closed: 0, readHold: null, readError: null, saveHold: null,
    imported: null, importHold: null, importError: null, importHotkeyError: null,
    // 저장이 적용되기 전에 멈추기, 가져온 설정을 적용한 뒤 응답 전에 멈추기
    applyHold: null, importReplyHold: null, picks: 0, pickHold: null, reads: 0, imports: 0,
  };
  const changed = () => h.events["settings-changed"]({ payload: false });
  /** 다른 창이 바꾼 설정. 편집 창에도 알린다. */
  w.other = (patch) => { Object.assign(rust, patch); changed(); };
  /** lib.rs의 change_settings와 같게 합친다. */
  const change = (patch) => {
    Object.assign(rust, structuredClone(patch), { recentFiles: rust.recentFiles });
    rust.recDirectSaveAudio &&= rust.recDirectSave;
    changed();
  };
  // api.ts의 실제 함수를 쓰고 Rust 명령의 응답만 모의한다. 저장·적용하지 못한 때만 오류다.
  const commands = {
    get_settings: async () => {
      w.reads++;
      const hold = w.readHold, error = w.readError;
      await hold;
      if (error) throw error;
      return structuredClone(rust);
    },
    update_settings: async ({ patch }) => {
      w.sent.push(structuredClone(patch));
      const reply = replies.shift();
      if (w.applyHold) await w.applyHold;
      if (reply !== "디스크") change(patch);
      await w.saveHold;
      if (reply === "디스크") throw reply;
      return reply ?? null;
    },
    import_settings: async () => {
      w.imports++;
      await w.importHold;
      if (w.importError) throw w.importError;
      change(w.imported);
      const reply = { settings: structuredClone(rust), hotkeyError: w.importHotkeyError };
      if (w.importReplyHold) await w.importReplyHold;
      return reply;
    },
  };
  const apiFile = open("api.ts");
  const real = apiFile.run(apiFile.variable("api"), { invoke: async (name, args) => commands[name](args) });
  const { getSettings, updateSettings, saveSettings, importSettings } = real;
  const pickFile = async () => {
    w.picks++;
    return w.pickHold ? w.pickHold : "설정.json";
  };
  Object.assign(h.api, { getSettings, updateSettings, saveSettings, importSettings, pickFile });
  h.draw();
  h.mount();
  await tick();

  const file = open("SettingsDialog.tsx");
  const names = ["Modal", "Section", "Field", "Check", "NumInput", "ColorInput", "LicenseDialog"];
  const mount = () => file.component("SettingsDialog", {
    ...Object.fromEntries(names.map((n) => [n, n])), React, errText, api: h.api, alertAsk() {},
    TABS: file.run(file.variable("TABS"), {}), bgrToHex: () => "#000000", hexToBgr: () => 0,
  });
  let render = mount();
  const all = (node) => [node].flat(9).flatMap((n) => (n?.props ? [n, ...all(n.props.children)] : []));
  const draw = () => all(render({
    settings: h.draw().settings, onSaving: h.draw().settingsSaving, onSaved: h.draw().settingsSaved,
    saving: h.draw().settingsBusy, onHold: h.draw().settingsHold, onClose: () => { w.closed++; },
  }));
  /** 편집 창이 설정 창을 먼저 닫은 뒤(새 녹화 등) 새 설정 창을 연다. */
  w.reopen = () => {
    render.unmount();
    render = mount();
    draw();
  };
  /** 응답을 기다리며 모은 조회 결과. 기다리지 않으면 null */
  w.kept = () => h.draw().readsSinceSave.current;
  /** Esc·배경과 취소 단추로 닫을 수 있나 */
  w.closable = () => [!find((n) => n.type === "Modal", "설정 창").cancelOnly, !w.button("취소").disabled];
  const find = (test, name) => {
    const found = draw().filter(test);
    assert.equal(found.length, 1, name);
    return found[0].props;
  };
  w.tab = (name) => find((n) => n.props.role === "tab" && n.key === name, name).onClick();
  w.field = (label) => find((n) => n.props.label === label && n.type !== "Field", label);
  /** 이름표가 붙은 줄의 글자 입력칸 */
  w.text = (label) => {
    const row = find((n) => n.type === "Field" && n.props.label === label, label);
    return all(row.children).find((n) => n.type === "input").props;
  };
  w.type = (label, value) => w.text(label).onChange({ target: { value } });
  w.button = (name) => find((n) => n.type === "button" && n.props.children === name, name);
  w.click = async (name) => {
    await w.button(name).onClick();
    await tick();
  };
  w.error = () => draw().find((n) => n.props.className === "error")?.props.children ?? null;
  return w;
}

const DIR = "C:\\새 폴더", FOLDER = "저장 폴더", RULE_SOUND = "PC에서 나는 소리도 MP4에 넣기 (편집 창으로 가는 녹화에는 소리가 없습니다)";
const MP4 = "녹화 중 MP4로 바로 저장하기";

test("녹화 창에서 끈 소리를 늦게 읽거나 읽지 못해도 설정 창에서 폴더만 고치면 소리가 켜지지 않는다", async () => {
  for (const read of ["늦음", "저장 뒤 도착", "실패"]) {
    for (const opened of ["끈 뒤", "끄기 전"]) {
      const w = await settingsWindow(), late = Promise.withResolvers();
      if (read === "실패") w.readError = "읽기 실패";
      else w.readHold = late.promise;
      if (opened === "끄기 전") w.h.events["open-settings"]();
      w.other({ recDirectSaveAudio: false });
      if (opened === "끈 뒤") w.h.events["open-settings"]();
      assert.equal(w.h.draw().dialog, "settings");
      w.type(FOLDER, DIR);
      if (read === "늦음") {
        late.resolve();
        await tick();
        // 고치던 입력은 남고, 고치지 않은 소리는 실제 값으로 바뀐다.
        assert.equal(w.text(FOLDER).value, DIR);
        w.tab("녹화");
        assert.equal(w.field(RULE_SOUND).checked, false);
      }
      await w.click("저장");
      assert.deepEqual(w.sent, [{ outputDir: DIR }], `${read} ${opened}`);
      assert.deepEqual([w.rust.recDirectSaveAudio, w.rust.outputDir, w.closed], [false, DIR, 1]);
      late.resolve();
      w.readError = null;
      await tick();
      // 편집 창도 옛 사본으로 돌아가지 않는다.
      assert.equal(w.h.draw().settings.outputDir, DIR);
      if (read !== "실패") assert.deepEqual(w.h.draw().settings, w.rust);
    }
  }
});

test("단축키 등록만 실패하면 저장된 항목은 다시 보내지 않고, 다시 저장을 눌러 등록을 재시도한다", async () => {
  const w = await settingsWindow(["단축키", "단축키"]);
  w.type(FOLDER, DIR);
  w.tab("단축키");
  w.type("녹화 / 정지", "F9");
  await w.click("저장");
  assert.deepEqual([w.error(), w.closed, w.rust.hotkeyRecord], ["단축키", 0, "F9"]);
  // 창이 남아 있는 사이 다른 창이 바꾼 값은 다시 저장해도 그대로다.
  w.other({ outputDir: "C:\\다른 창", recDirectSaveAudio: false });
  await tick();
  assert.equal(w.text("녹화 / 정지").value, "F9");
  await w.click("저장");
  // 저장된 단축키를 이전 값으로 되돌리면 그 값을 보낸다.
  w.type("녹화 / 정지", "F2");
  await w.click("저장");
  assert.deepEqual(w.sent, [{ outputDir: DIR, hotkeyRecord: "F9" }, {}, { hotkeyRecord: "F2" }]);
  assert.deepEqual(w.rust, { ...START, outputDir: "C:\\다른 창", recDirectSaveAudio: false, hotkeyRecord: "F2" });
  assert.equal(w.closed, 1);
});

test("녹음을 켠 저장에서 단축키만 실패하면 다시 읽지 못해도, 다른 창이 끈 소리를 폴더 저장이 다시 켜지 않는다", async () => {
  for (const read of ["실패 뒤 성공", "늦음", "계속 실패"]) {
    const w = await settingsWindow(["단축키"]), late = Promise.withResolvers();
    w.other({ recDirectSaveAudio: false });
    await tick();
    if (read === "늦음") w.readHold = late.promise;
    else w.readError = "읽기 실패";
    w.tab("녹화");
    w.field(RULE_SOUND).onChange(true);
    await w.click("저장");
    assert.deepEqual([w.rust.recDirectSaveAudio, w.error(), w.closed], [true, "단축키", 0], read);
    assert.equal(w.field(RULE_SOUND).checked, true, "읽지 못해도 저장된 값을 보여 준다");
    if (read === "실패 뒤 성공") w.readError = null;
    w.other({ recDirectSaveAudio: false });
    await tick();
    if (read === "실패 뒤 성공") assert.equal(w.field(RULE_SOUND).checked, false);
    w.tab("일반");
    w.type(FOLDER, DIR);
    await w.click("저장");
    assert.deepEqual(w.sent, [{ recDirectSaveAudio: true, recDirectSave: true }, { outputDir: DIR }], read);
    assert.deepEqual([w.rust.recDirectSaveAudio, w.rust.outputDir, w.closed], [false, DIR, 1], read);
    late.resolve();
    w.readError = null;
    w.other({});
    await tick();
    assert.deepEqual(w.h.draw().settings, w.rust, read);
  }
});

test("디스크에 쓰지 못한 녹음 켜기는 다른 입력과 함께 다시 보내지 않고, 다시 고를 때만 켠다", async () => {
  for (const unread of [false, true]) {
    for (const again of [false, true]) {
      const w = await settingsWindow(["디스크"]);
      w.other({ recDirectSaveAudio: false });
      await tick();
      w.type(FOLDER, DIR);
      w.tab("녹화");
      w.field(RULE_SOUND).onChange(true);
      if (unread) w.readError = "읽기 실패";
      await w.click("저장");
      w.readError = null;
      assert.match(w.error(), /다시 켜 주세요.*디스크/);
      assert.equal(w.field(RULE_SOUND).checked, false);
      w.field("기본 FPS").onChange(24);
      if (again) w.field(RULE_SOUND).onChange(true);
      await w.click("저장");
      const sound = again && { recDirectSaveAudio: true, recDirectSave: true };
      assert.deepEqual(w.sent[1], { outputDir: DIR, fps: 24, ...sound });
      assert.deepEqual([w.rust.recDirectSaveAudio, w.rust.outputDir, w.rust.fps, w.closed], [again, DIR, 24, 1]);
    }
  }

  // 직접 켠 MP4 저장은 다른 입력처럼 남는다. 소리는 들어가지 않는다.
  const w = await settingsWindow(["디스크"]);
  w.other({ recDirectSave: false, recDirectSaveAudio: false });
  await tick();
  w.tab("녹화");
  w.field(MP4).onChange(true);
  w.field(RULE_SOUND).onChange(true);
  await w.click("저장");
  assert.deepEqual([w.field(MP4).checked, w.field(RULE_SOUND).checked], [true, false]);
  await w.click("저장");
  assert.deepEqual(w.sent[1], { recDirectSave: true });
  assert.deepEqual([w.rust.recDirectSave, w.rust.recDirectSaveAudio], [true, false]);
});

test("저장을 기다리는 동안 새로 고친 입력은 저장 결과와 상관없이 남고, 저장된 항목만 빠진다", async () => {
  for (const reply of ["단축키", "디스크"]) {
    for (const dir of ["C:\\또 고친 폴더", DIR]) {
      const w = await settingsWindow([reply]), late = Promise.withResolvers();
      w.other({ recDirectSaveAudio: false });
      await tick();
      w.type(FOLDER, DIR);
      w.tab("녹화");
      w.field("기본 FPS").onChange(24);
      w.field(RULE_SOUND).onChange(true);
      w.saveHold = late.promise;
      const saving = w.click("저장");
      await tick();
      assert.equal(w.button("저장").disabled, true);
      assert.deepEqual([w.field("기본 FPS").value, w.field(RULE_SOUND).checked], [24, true], "기다리는 동안에도 고른 값이 보인다");
      w.field(RULE_SOUND).onChange(false);
      w.tab("일반");
      // 같은 값을 다시 골라도 저장을 시작한 뒤의 입력이다.
      w.type(FOLDER, dir);
      late.resolve();
      await saving;
      assert.deepEqual([w.text(FOLDER).value, w.closed, w.button("저장").disabled], [dir, 0, false]);
      w.other({ outputDir: "C:\\다른 창" });
      await tick();
      await w.click("저장");
      const unsaved = reply === "디스크" && { fps: 24 };
      assert.deepEqual(w.sent[1], { outputDir: dir, recDirectSaveAudio: false, ...unsaved }, reply);
      assert.deepEqual([w.rust.outputDir, w.rust.recDirectSaveAudio, w.rust.fps], [dir, false, 24]);
    }
  }
});

test("늦은 저장이 성공해도 기다리는 동안 새로 고친 값이 있으면 창을 닫지 않고, 다시 저장할 때 그 값만 보낸다", async () => {
  const SECOND = "C:\\두 번째 폴더";
  for (const [edit, unsaved] of [
    [null, null],
    [(w) => w.type(FOLDER, SECOND), { outputDir: SECOND }],
    // 저장 중인 값을 다시 고르거나 다른 탭에서 고쳐도 새 입력이다.
    [(w) => w.type(FOLDER, DIR), { outputDir: DIR }],
    [(w) => { w.tab("녹화"); w.field(MP4).onChange(false); w.tab("일반"); }, { recDirectSave: false, recDirectSaveAudio: false }],
  ]) {
    const w = await settingsWindow(), late = Promise.withResolvers();
    w.type(FOLDER, DIR);
    w.saveHold = late.promise;
    const saving = w.click("저장");
    await tick();
    assert.deepEqual([w.button("저장").disabled, w.closed], [true, 0]);
    edit?.(w);
    late.resolve();
    await saving;
    assert.deepEqual(w.sent, [{ outputDir: DIR }], "새 값은 저절로 저장하지 않는다");
    assert.equal(w.rust.outputDir, DIR);
    if (!unsaved) {
      assert.deepEqual([w.closed, w.error()], [1, null]);
      continue;
    }
    assert.deepEqual([w.closed, w.button("저장").disabled], [0, false]);
    assert.match(w.error(), /저장을 다시 눌러/);
    assert.equal(w.text(FOLDER).value, unsaved.outputDir ?? DIR);
    w.other({ fps: 24 });
    await tick();
    await w.click("저장");
    assert.deepEqual([w.sent[1], w.closed], [unsaved, 1]);
    assert.deepEqual(w.rust, { ...START, outputDir: DIR, fps: 24, ...unsaved });
  }
});

test("설정 저장과 가져오기는 서로 끝날 때까지 시작하지 않는다", async () => {
  const IMPORT = "환경 설정 가져오기";
  const disabled = (w) => [w.button("저장").disabled, w.button(IMPORT).disabled];
  const w = await settingsWindow(["단축키"]), saved = Promise.withResolvers();
  w.imported = { outputDir: "C:\\가져온 폴더" };
  w.type(FOLDER, DIR);
  w.saveHold = saved.promise;
  const saving = w.click("저장");
  await tick();
  assert.deepEqual(disabled(w), [true, true]);
  await w.click(IMPORT);
  assert.deepEqual([w.picks, w.rust.outputDir], [0, DIR]);
  saved.resolve();
  await saving;
  assert.deepEqual(disabled(w), [false, false]);

  // 파일을 고르는 동안과 가져오는 동안 모두 저장을 막는다.
  const picked = Promise.withResolvers(), imported = Promise.withResolvers();
  w.type(FOLDER, "C:\\고치던 폴더");
  Object.assign(w, { pickHold: picked.promise, importHold: imported.promise });
  const importing = w.click(IMPORT);
  for (const next of [picked, imported]) {
    await tick();
    assert.deepEqual(disabled(w), [true, true]);
    await w.click("저장");
    await w.click(IMPORT);
    assert.deepEqual([w.sent.length, w.picks, w.rust.outputDir], [1, 1, DIR]);
    next.resolve("설정.json");
  }
  await importing;
  assert.deepEqual([w.rust.outputDir, w.text(FOLDER).value, ...disabled(w)], ["C:\\가져온 폴더", "C:\\가져온 폴더", false, false]);

  // 파일 고르기를 취소하거나 가져오지 못해도 다시 저장할 수 있다.
  for (const [pickHold, importError] of [[Promise.resolve(null), null], [null, "잘못된 파일"]]) {
    Object.assign(w, { pickHold, importError });
    await w.click(IMPORT);
    assert.deepEqual(disabled(w), [false, false]);
  }
});

test("저장·가져오기 응답을 기다리는 동안 편집 창이 읽은 더 새로운 설정은 뒤이은 조회가 실패해도 덮지 않는다", async () => {
  const OFF = { recDirectSave: false, recDirectSaveAudio: false };
  const ON = { recDirectSave: true, recDirectSaveAudio: true };
  for (const way of ["저장", "환경 설정 가져오기"]) {
    for (const first of ["성공", "실패"]) {
      for (const last of ["성공", "실패"]) {
        const name = `${way} · 저장 뒤 첫 조회 ${first} · 응답 전 마지막 조회 ${last}`;
        const w = await settingsWindow(way === "저장" ? ["단축키"] : []), late = Promise.withResolvers();
        w.other(OFF);
        await tick();
        if (way === "저장") {
          w.tab("녹화");
          w.field(RULE_SOUND).onChange(true);
          w.tab("일반");
          w.type(FOLDER, DIR);
          w.saveHold = late.promise;
        } else {
          Object.assign(w, { imported: { ...ON, outputDir: DIR }, importHotkeyError: "단축키", importReplyHold: late.promise });
        }
        if (first === "실패") w.readError = "읽기 실패";
        const waiting = w.click(way);
        await tick();
        assert.deepEqual([w.rust.recDirectSaveAudio, w.rust.outputDir], [true, DIR], name);
        w.readError = null;
        const changed = { ...OFF, outputDir: "C:\\다른 창" };
        w.other(changed);
        await tick();
        assert.deepEqual(w.h.draw().settings, w.rust, name);
        w.readError = "읽기 실패";
        if (last === "실패") w.other({ fps: 24 });
        await tick();
        late.resolve();
        await waiting;
        // Rust에 남은 값 그대로다. 마지막에 못 읽은 FPS만 앞서 읽은 값이다.
        assert.deepEqual(w.h.draw().settings, { ...START, ...changed }, name);
        assert.deepEqual([w.text(FOLDER).value, w.error(), w.closed], ["C:\\다른 창", "단축키", 0], name);
        w.tab("녹화");
        assert.deepEqual([w.field(MP4).checked, w.field(RULE_SOUND).checked], [false, false], name);
        // 다시 저장하면 단축키만 다시 등록하고 이미 저장한 값은 보내지 않는다.
        w.readError = null;
        await w.click("저장");
        await tick();
        assert.deepEqual([w.sent.at(-1), w.closed], [{}, 1], name);
        assert.deepEqual(w.rust, { ...START, ...changed, ...(last === "실패" && { fps: 24 }) }, name);
        assert.deepEqual(w.h.draw().settings, w.rust, name);
      }
    }
  }
});

test("저장이 적용되기 전에 읽은 다른 창의 설정은 새 값으로 보지 않고, 저장 뒤 조회가 실패하면 저장한 값을 보여 준다", async () => {
  const w = await settingsWindow(["단축키"]), apply = Promise.withResolvers();
  w.other({ recDirectSaveAudio: false });
  await tick();
  w.type(FOLDER, DIR);
  w.tab("녹화");
  w.field(RULE_SOUND).onChange(true);
  w.applyHold = apply.promise;
  const saving = w.click("저장");
  await tick();
  w.other({ fps: 24 });
  await tick();
  assert.deepEqual(w.h.draw().settings, { ...START, recDirectSaveAudio: false, fps: 24 });
  w.readError = "읽기 실패";
  apply.resolve();
  await saving;
  assert.deepEqual([w.error(), w.closed], ["단축키", 0]);
  assert.deepEqual(w.rust, { ...START, outputDir: DIR, fps: 24 });
  assert.deepEqual(w.h.draw().settings, w.rust);
});

test("가져오기가 실패하면 그사이 다른 창이 설정을 바꿨어도 고치던 입력을 남긴다", async () => {
  for (const other of [{ fps: 24 }, { recDirectSaveAudio: false }]) {
    const w = await settingsWindow(), late = Promise.withResolvers();
    w.type(FOLDER, DIR);
    w.tab("녹화");
    w.field("커서 녹화").onChange(false);
    w.tab("일반");
    Object.assign(w, { importHold: late.promise, importError: "잘못된 파일" });
    const importing = w.click("환경 설정 가져오기");
    await tick();
    w.other(other);
    await tick();
    late.resolve();
    await importing;
    assert.deepEqual([w.text(FOLDER).value, w.error(), w.closed], [DIR, "잘못된 파일", 0]);
    w.tab("녹화");
    assert.equal(w.field("커서 녹화").checked, false);
    assert.deepEqual([w.field("기본 FPS").value, w.field(RULE_SOUND).checked], [w.rust.fps, w.rust.recDirectSaveAudio]);
    await w.click("저장");
    assert.deepEqual(w.sent, [{ outputDir: DIR, captureCursor: false }]);
    assert.deepEqual(w.rust, { ...START, ...other, outputDir: DIR, captureCursor: false });
  }
});

const IMPORT = "환경 설정 가져오기", IMPORTED = "C:\\가져온 폴더", BAD_FILE = "잘못된 파일";
/** 저장과 가져오기가 끝나는 모든 방법 */
const ENDINGS = [
  ["저장", null], ["저장", "단축키"], ["저장", "디스크"], [IMPORT, null], [IMPORT, "단축키"], [IMPORT, BAD_FILE],
];
/** 저장이나 가져오기를 눌러 응답을 기다리는 창 */
async function waitingWindow(way, reply) {
  const w = await settingsWindow(way === "저장" && reply ? [reply] : []), late = Promise.withResolvers();
  w.type(FOLDER, DIR);
  Object.assign(w, {
    saveHold: late.promise, importHold: late.promise, imported: { outputDir: IMPORTED },
    importError: reply === BAD_FILE ? reply : null, importHotkeyError: reply === "단축키" ? reply : null,
  });
  const waiting = w.click(way);
  await tick();
  return { w, finish: () => { late.resolve(); return waiting; } };
}

test("설정 저장과 가져오기가 어떻게 끝나도 조회 결과를 더 모으지 않고, 실패한 가져오기는 설정을 다시 읽지 않는다", async () => {
  for (const [way, reply] of ENDINGS) {
    const name = `${way} · ${reply ?? "성공"}`;
    const { w, finish } = await waitingWindow(way, reply);
    assert.ok(Array.isArray(w.kept()), name);
    assert.deepEqual(w.closable(), [false, false], `${name}: 끝날 때까지 닫지 못한다`);
    const reads = w.reads;
    await finish();
    if (reply === BAD_FILE) assert.equal(w.reads, reads, name);
    assert.deepEqual([w.kept(), w.h.draw().settingsBusy, ...w.closable()], [null, false, true, true], name);
    for (const fps of [24, 25, 26]) {
      w.other({ fps });
      await tick();
      assert.equal(w.kept(), null, name);
    }
    assert.deepEqual(w.h.draw().settings, w.rust, name);
  }
});

test("앞 설정 창의 늦은 응답은 다시 연 설정 창을 닫거나 새 입력을 지우지 않고, 끝나야 다시 저장한다", async () => {
  const NEW = "C:\\새 창에서 고친 폴더";
  for (const [way, reply] of ENDINGS) {
    const name = `${way} · ${reply ?? "성공"}`;
    const { w, finish } = await waitingWindow(way, reply);
    w.reopen();
    w.type(FOLDER, NEW);
    const before = [w.sent.length, w.picks];
    assert.deepEqual([w.button("저장").disabled, w.button(IMPORT).disabled], [true, true], name);
    await w.click("저장");
    await w.click(IMPORT);
    assert.deepEqual([w.sent.length, w.picks], before, name);
    assert.deepEqual(w.closable(), [true, true], `${name}: 새 창은 보낸 것이 없어 닫을 수 있다`);

    await finish();
    assert.deepEqual([w.closed, w.text(FOLDER).value, w.error()], [0, NEW, null], name);
    assert.deepEqual([w.kept(), w.button("저장").disabled, w.button(IMPORT).disabled], [null, false, false], name);
    await w.click("저장");
    assert.deepEqual([w.sent.at(-1), w.rust.outputDir, w.closed], [{ outputDir: NEW }, NEW, 1], name);
  }
});

test("가져올 파일을 고르는 사이 설정 창이 닫혔으면 가져오지 않고 다시 연 창의 저장을 방해하지 않는다", async () => {
  const w = await settingsWindow(), picked = Promise.withResolvers(), saved = Promise.withResolvers();
  Object.assign(w, { pickHold: picked.promise, imported: { outputDir: IMPORTED }, saveHold: saved.promise });
  const importing = w.click(IMPORT);
  await tick();
  assert.deepEqual(w.closable(), [false, false]);
  w.reopen();
  w.type(FOLDER, DIR);
  const saving = w.click("저장");
  await tick();
  picked.resolve("설정.json");
  await importing;
  // 앞 창이 끝나도 새 창의 저장은 계속 기다리며 조회 결과를 모은다.
  assert.deepEqual([w.imports, w.rust.outputDir, w.h.draw().settingsBusy], [0, DIR, true]);
  assert.ok(Array.isArray(w.kept()));
  saved.resolve();
  await saving;
  assert.deepEqual([w.closed, w.kept(), w.h.draw().settingsBusy], [1, null, false]);
});

const RULE_NAME = "파일 이름 규칙";
/** 저장할 것이 없는 편집 창. 녹화 틀에서 설정을 열었으면 비어 있고, 아니면 3프레임이다. */
function cleanProject(w, fromRecorder = false) {
  const frames = Array.from({ length: fromRecorder ? 0 : 3 }, () => ({ delayMs: 50 }));
  w.h.draw().setView({ revision: 1, frames, dirty: false, canUndo: false, canRedo: false });
  if (fromRecorder) w.h.events["open-settings"]();
  w.h.draw();
}

test("설정 저장과 가져오기가 끝나기 전에는 창 X로도 끝내거나 녹화 틀로 가지 않고, 끝나면 다시 닫을 수 있다", async () => {
  for (const [way, reply] of ENDINGS) {
    for (const fromRecorder of [false, true]) {
      const name = `${way} · ${reply ?? "성공"} · ${fromRecorder ? "녹화 틀에서" : "3프레임"}`;
      const { w, finish } = await waitingWindow(way, reply);
      cleanProject(w, fromRecorder);
      w.type(RULE_NAME, "새 규칙");
      await w.h.close();
      await w.h.close();
      assert.deepEqual([w.h.actions, w.h.questions], [[], []], name);
      await finish();
      assert.deepEqual([w.text(RULE_NAME).value, w.closed, w.h.actions], ["새 규칙", 0, []], name);
      await w.h.close();
      assert.deepEqual(w.h.actions, [fromRecorder ? "녹화 틀" : "끝내기"], name);
    }
  }
});

test("가져올 파일을 고르는 동안에도 창 X로 닫히지 않고, 고르기를 취소하거나 실패하면 다시 닫을 수 있다", async () => {
  for (const failed of [false, true]) {
    const w = await settingsWindow(), picked = Promise.withResolvers();
    cleanProject(w);
    w.pickHold = picked.promise;
    const importing = w.click(IMPORT);
    // 화면이 다시 그려지기 전에 온 닫기 요청도 막는다.
    await w.h.close();
    await tick();
    w.type(RULE_NAME, "새 규칙");
    await w.h.close();
    assert.deepEqual(w.h.actions, []);
    if (failed) picked.reject("고르기 실패");
    else picked.resolve(null);
    await importing;
    assert.deepEqual([w.imports, w.text(RULE_NAME).value, w.error()], [0, "새 규칙", failed ? "고르기 실패" : null]);
    await w.h.close();
    assert.deepEqual(w.h.actions, ["끝내기"]);
  }
});

test("먼저 닫힌 설정 창의 요청은 창 X를 막지 않고, 늦게 끝나도 다시 연 창의 저장 보호를 풀지 않는다", async () => {
  const { w: idle, finish } = await waitingWindow("저장", null);
  cleanProject(idle);
  idle.reopen();
  await idle.h.close();
  assert.deepEqual(idle.h.actions, ["끝내기"]);
  await finish();

  const w = await settingsWindow(), picked = Promise.withResolvers(), saved = Promise.withResolvers();
  cleanProject(w);
  Object.assign(w, { pickHold: picked.promise, saveHold: saved.promise });
  const importing = w.click(IMPORT);
  await tick();
  w.reopen();
  w.type(FOLDER, DIR);
  const saving = w.click("저장");
  await tick();
  picked.resolve("설정.json");
  await importing;
  await w.h.close();
  assert.deepEqual(w.h.actions, []);
  saved.resolve();
  await saving;
  await w.h.close();
  assert.deepEqual(w.h.actions, ["끝내기"]);
});

test("끝낼지 묻는 사이 설정 저장을 시작했으면 끝내기에 동의해도 저장이 끝날 때까지 끝내지 않는다", async () => {
  const w = await settingsWindow(), answer = Promise.withResolvers(), saved = Promise.withResolvers();
  w.type(FOLDER, DIR);
  w.h.answers.push(answer.promise);
  const closing = w.h.close();
  await tick();
  assert.equal(w.h.questions.length, 1);
  w.saveHold = saved.promise;
  const saving = w.click("저장");
  await tick();
  answer.resolve(true);
  await closing;
  assert.deepEqual(w.h.actions, []);
  saved.resolve();
  await saving;
  w.h.answers.push(true);
  await w.h.close();
  assert.deepEqual(w.h.actions, ["끝내기"]);
});

test("가져오는 동안 새로 고친 값은 결과와 상관없이 남고, 그 전에 고치던 값은 가져왔을 때만 바뀐다", async () => {
  const RULE = "파일 이름 규칙";
  for (const reply of [null, "단축키", BAD_FILE]) {
    // 파일을 고르는 동안과 응답을 기다리는 동안, 앞서 고친 값을 똑같이 다시 고른 때도 새 입력이다.
    for (const [when, label, value, key] of [
      ["고르는 동안", RULE, "새 규칙", "fileNameRule"], ["기다리는 동안", RULE, "새 규칙", "fileNameRule"],
      ["기다리는 동안", FOLDER, DIR, "outputDir"],
    ]) {
      const name = `${reply ?? "성공"} · ${when} · ${label}`;
      const w = await settingsWindow(), picked = Promise.withResolvers(), late = Promise.withResolvers();
      w.type(FOLDER, DIR);
      w.tab("녹화");
      w.field("기본 FPS").onChange(24);
      w.tab("일반");
      Object.assign(w, {
        pickHold: picked.promise, importHold: late.promise,
        imported: { outputDir: IMPORTED, fps: 60, fileNameRule: "가져온 규칙" },
        importError: reply === BAD_FILE ? reply : null, importHotkeyError: reply === "단축키" ? reply : null,
      });
      const importing = w.click(IMPORT);
      await tick();
      if (when === "고르는 동안") w.type(label, value);
      picked.resolve("설정.json");
      await tick();
      if (when === "기다리는 동안") w.type(label, value);
      late.resolve();
      await importing;

      const draft = reply === BAD_FILE ? { outputDir: DIR, fps: 24 } : {};
      const shown = { ...w.rust, ...draft, [key]: value };
      assert.deepEqual([w.text(label).value, w.text(FOLDER).value, w.error()], [value, shown.outputDir, reply], name);
      w.tab("녹화");
      assert.equal(w.field("기본 FPS").value, shown.fps, name);
      await w.click("저장");
      assert.deepEqual([w.sent, w.closed], [[{ ...draft, [key]: value }], 1], name);
      assert.deepEqual(w.rust, shown, name);
    }
  }
});

test("가져오기에서 단축키만 실패하면 다시 읽지 못해도 실제 적용된 설정을 보여 주고 고치던 옛 입력을 보내지 않는다", async () => {
  for (const unread of [false, true]) {
    const w = await settingsWindow();
    w.type(FOLDER, DIR);
    if (unread) w.readError = "읽기 실패";
    Object.assign(w, {
      importHotkeyError: "단축키",
      imported: { outputDir: "C:\\가져온 폴더", recDirectSave: false, recDirectSaveAudio: true, recentFiles: ["남의 파일.gif"] },
    });
    await w.click("환경 설정 가져오기");
    assert.deepEqual([w.text(FOLDER).value, w.error(), w.closed], ["C:\\가져온 폴더", "단축키", 0]);
    assert.deepEqual(w.h.draw().settings, {
      ...START, outputDir: "C:\\가져온 폴더", recDirectSave: false, recDirectSaveAudio: false,
    });
    await w.click("저장");
    assert.deepEqual([w.sent, w.closed], [[{}], 1]);
  }
});

test("저장하지 못한 입력은 남아 다시 저장하고, 저장된 입력은 결과를 읽지 못해도 다시 보내지 않는다", async () => {
  for (const [reply, unread] of [["디스크", false], ["디스크", true], ["단축키", true]]) {
    const w = await settingsWindow([reply]);
    w.type(FOLDER, DIR);
    if (unread) w.readError = "읽기 실패";
    await w.click("저장");
    assert.deepEqual([w.text(FOLDER).value, w.error(), w.closed], [DIR, reply, 0]);
    w.readError = null;
    await w.click("저장");
    assert.deepEqual([w.rust.outputDir, w.closed], [DIR, 1]);
    assert.deepEqual(w.sent, [{ outputDir: DIR }, reply === "디스크" ? { outputDir: DIR } : {}]);
  }
});

test("저장 결과를 기다리는 동안 이전 값으로 되돌린 입력도 다음 저장에 보낸다", async () => {
  const w = await settingsWindow(["단축키"]), late = Promise.withResolvers();
  w.type(FOLDER, DIR);
  w.readHold = late.promise;
  const saving = w.click("저장");
  await tick();
  w.type(FOLDER, START.outputDir);
  late.resolve();
  await saving;
  await tick();
  assert.equal(w.text(FOLDER).value, START.outputDir);
  await w.click("저장");
  assert.deepEqual(w.sent.at(-1), { outputDir: START.outputDir });
  assert.equal(w.rust.outputDir, START.outputDir);
});

test("설정을 새로 읽은 뒤 이전 값으로 고친 입력은 사용자가 고른 값으로 저장한다", async () => {
  const w = await settingsWindow();
  w.tab("녹화");
  w.other({ fps: 24 });
  await tick();
  assert.equal(w.field("기본 FPS").value, 24);
  w.field("기본 FPS").onChange(30);
  await w.click("저장");
  assert.deepEqual([w.sent, w.rust.fps], [[{ fps: 30 }], 30]);
});

test("설정을 가져온 뒤 다시 저장해도 고치던 옛 값과 최근 파일로 덮지 않는다", async () => {
  const w = await settingsWindow();
  w.type(FOLDER, DIR);
  w.imported = { outputDir: "C:\\가져온 폴더", fps: 24, recDirectSave: false, recDirectSaveAudio: false };
  await w.click("환경 설정 가져오기");
  assert.equal(w.text(FOLDER).value, "C:\\가져온 폴더");
  w.other({ recentFiles: ["새 파일.gif"] });
  w.tab("녹화");
  w.field("커서 녹화").onChange(false);
  await w.click("저장");
  assert.deepEqual(w.sent, [{ captureCursor: false }]);
  assert.deepEqual(w.rust, { ...START, ...w.imported, captureCursor: false, recentFiles: ["새 파일.gif"] });
});

test("설정 창의 녹음은 MP4 저장과 함께 켜지고 꺼지며, 다른 창이 MP4를 껐어도 보이던 대로 저장한다", async () => {
  const w = await settingsWindow();
  w.tab("녹화");
  w.field(MP4).onChange(false);
  assert.deepEqual([w.field(MP4).checked, w.field(RULE_SOUND).checked, w.field(RULE_SOUND).disabled], [false, false, true]);
  w.field(MP4).onChange(true);
  assert.deepEqual([w.field(MP4).checked, w.field(RULE_SOUND).checked], [true, false]);
  await w.click("저장");
  assert.deepEqual([w.rust.recDirectSave, w.rust.recDirectSaveAudio], [true, false]);

  for (const keep of [true, false]) {
    const w = await settingsWindow();
    w.other({ recDirectSaveAudio: false });
    await tick();
    w.tab("녹화");
    w.field(RULE_SOUND).onChange(true);
    w.other({ recDirectSave: false });
    await tick();
    if (!keep) w.field(RULE_SOUND).onChange(false);
    assert.deepEqual([w.field(MP4).checked, w.field(RULE_SOUND).checked], [keep, keep]);
    await w.click("저장");
    // 소리를 도로 끄면 직접 고치지 않은 MP4 저장은 다른 창의 값을 따른다.
    assert.deepEqual([w.rust.recDirectSave, w.rust.recDirectSaveAudio], [keep, keep]);
  }
});

const SAVE_KEYS = [
  "fitBySize", "fitTargetMb", "fitAllowQuality", "fitAllowFps", "fitAllowResize", "fitMinQuality", "fitMinFps", "fitMinResize",
  "limitFps", "skipSimilar", "skipSimilarTimeLimit", "resizePercent", "embedProgress",
];

/** 저장 단추를 실제 함수로 실행한다. */
function saveWindow(format, options, api) {
  const dialog = open("SaveDialog.tsx");
  const w = { done: null, error: null, finished: 0, saving: false, sent: [], job: { current: null } };
  w.save = dialog.run(dialog.variable("save"), {
    path: `C:\\저장\\그림.${format}`, format, FORMAT_EXT: { [format]: format }, withExt: (p) => p, nextJobId: 1, tooFast: false,
    // 저장 창을 연 때의 옛 사본. 소리가 켜져 있다.
    settings: { ...START, limitFpsValue: 15 }, fmt: { gifDither: true, webpLossless: true }, errText,
    saveJob: w.job, confirmedPath: { current: null }, stopEstimate: async () => {}, listen: async () => () => {},
    opts: () => ({ quality: 77, limitFps: null, skipSimilar: null, skipSimilarTimeLimitMs: null, resizePercent: 50, ...options }),
    fitting: false, fitBySize: true, targetMb: 12, allowQuality: true, allowFps: false, allowResize: true,
    minQuality: 20, minFps: NaN, minResize: 30, limitFps: options.limitFps != null, skipSimilar: options.skipSimilar != null,
    skipTime: true, progressBar: true, onSaveFinished: async () => { w.finished++; },
    confirmAsk: async () => true, chooseAsk: async () => 0,
    api: {
      exportConflicts: async () => ({}), exportProject: async () => ({ paths: ["그림"], versions: {}, size: 1 }),
      updateSettings: async (patch) => { w.sent.push(patch); }, ...api,
    },
    setPath() {}, setEstimate() {}, setCopied() {}, setProgress() {},
    setSaving: (v) => { w.saving = v; }, setDone: (v) => { w.done = v; }, setError: (e) => { w.error = e; },
  });
  return w;
}

test("저장을 마치고 새 녹화에서 끈 소리를 뒤늦은 저장 옵션 기억이 다시 켜지 않는다", async () => {
  const rust = { ...START, limitFpsValue: 15 }, late = Promise.withResolvers();
  const w = saveWindow("webp", {}, {
    getSettings: () => late.promise.then(() => ({ ...START })),
    updateSettings: async (patch) => { await late.promise; Object.assign(rust, patch); },
  });
  const saving = w.save();
  await tick();
  assert.ok(w.done, "저장을 마치면 기본값을 기억하기 전에도 새로 녹화할 수 있다");
  Object.assign(rust, { recDirectSaveAudio: false, fps: 60 });
  late.resolve();
  await saving;
  assert.deepEqual([rust.recDirectSaveAudio, rust.fps, rust.webpQuality, rust.limitFpsValue], [false, 60, 77, 15]);
  assert.deepEqual([w.error, w.saving, w.job.current, w.finished], [null, false, null, 1]);
});

test("저장 창은 고른 형식의 화질과 저장 옵션만 다음 기본값으로 보낸다", async () => {
  for (const [format, key] of [
    ["gif", "gifQuality"], ["webp", "webpQuality"], ["mp4", "mp4Quality"], ["webm", "webmQuality"], ["avif", "avifQuality"],
    ["apng", null], ["png", null],
  ]) {
    const w = saveWindow(format, {});
    await w.save();
    assert.deepEqual(Object.keys(w.sent[0]).sort(), [...SAVE_KEYS, "gifDither", "webpLossless", ...(key ? [key] : [])].sort());
    if (key) assert.equal(w.sent[0][key], 77);
    assert.deepEqual([w.sent[0].fitTargetMb, w.sent[0].fitMinFps, w.sent[0].resizePercent], [12, 10, 50]);
  }
  const w = saveWindow("gif", { limitFps: 20, skipSimilar: 5, skipSimilarTimeLimitMs: 100 });
  await w.save();
  const { limitFps, limitFpsValue, skipSimilar, skipSimilarPercent, skipSimilarTimeLimitMs } = w.sent[0];
  assert.deepEqual([limitFps, limitFpsValue, skipSimilar, skipSimilarPercent, skipSimilarTimeLimitMs], [true, 20, true, 5, 100]);
});

test("저장을 취소하거나 실패하면 기본값을 바꾸지 않고, 기본값만 기억하지 못하면 저장 완료를 유지한다", async () => {
  const failed = saveWindow("gif", {}, { exportProject: async () => { throw "저장 실패"; } });
  await failed.save();
  assert.deepEqual([failed.error, failed.done, failed.sent, failed.saving, failed.finished], ["저장 실패", null, [], false, 1]);

  const cancelled = saveWindow("gif", {}, {
    exportConflicts: async () => { cancelled.job.current.cancelled = true; return {}; },
    exportProject: () => assert.fail("취소한 저장"),
  });
  await cancelled.save();
  assert.deepEqual([cancelled.error, cancelled.done, cancelled.sent, cancelled.saving], [null, null, [], false]);

  const unremembered = saveWindow("gif", {}, { updateSettings: async () => { throw "단축키"; } });
  await unremembered.save();
  assert.deepEqual([unremembered.error, unremembered.done?.paths, unremembered.saving], [null, ["그림"], false]);
});
