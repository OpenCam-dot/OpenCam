import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { harness } from "./editorHarness.mjs";
import { open } from "./tsx.mjs";

const rust = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
const panels = readFileSync(new URL("../src/dialogs.tsx", import.meta.url), "utf8");
const imports = readFileSync(new URL("../src/ImportDialogs.tsx", import.meta.url), "utf8");
const modal = open("dialogs.tsx");
const ask = open("ask.tsx");

test("네 명령 모두 작업 전에 상태를 기억하고 공통 검사를 거쳐야 편집을 시작한다", () => {
  for (const name of ["new_blank", "make_collage", "import_files", "import_video"]) {
    const start = rust.indexOf(`fn ${name}(`);
    const command = rust.slice(start, rust.indexOf("\n}", start));
    assert.match(command, /begin_open\([\s\S]*(collage::blank|spawn_blocking)[\s\S]*start_editing\(/, name);
    assert.doesNotMatch(command, /show_editor\(|\.load\(|\.replace\(/);
  }
  const start = rust.indexOf("fn start_editing(");
  const finish = rust.slice(start, rust.indexOf("\n}", start));
  assert.match(finish, /with_idle_project\(/);
  assert.doesNotMatch(finish, /show_editor\(/);
});

test("녹화 틀에서 연 파일을 읽는 도중 X를 눌러도 취소하면 자리를 지킨다", async () => {
  const h = harness(), ed = h.draw();
  ed.fromRecorder.current = true;
  const pending = ed.openPaths(["a.png"]);
  await Promise.resolve();
  assert.equal(h.draw().busy, true);
  await h.close();
  assert.match(h.questions[0], /진행 중/);
  assert.deepEqual(h.actions, ["열기"]);
  h.files.resolve(null);
  await pending;
  assert.equal(h.draw().busy, false);
  assert.equal(h.draw().toast, null);
  assert.deepEqual(h.draw().view.frames, []);
});

test("새 녹화를 받은 뒤에는 늦게 도착한 이전 열기 응답을 무시한다", async () => {
  for (const result of [null, { frames: [], message: "옛 경고" }, new Error("옛 오류")]) {
    const h = harness(), ed = h.draw();
    const pending = ed.openPaths(["a.png"]);
    await Promise.resolve();
    await ed.load();
    if (result instanceof Error) h.files.reject(result);
    else h.files.resolve(result);
    await pending;
    assert.equal(h.draw().view.frames.length, 1);
    assert.equal(h.draw().toast, null);
    assert.equal(h.draw().busy, false);
  }
});

test("녹화 틀 복귀와 새 작업 받기에서 동영상·이미지 옵션을 닫는다", async () => {
  for (const path of ["a.mp4", "a.jpg"]) {
    for (const close of [true, false]) {
      const h = harness(), ed = h.draw();
      ed.fromRecorder.current = true;
      h.probe.resolve({});
      await ed.openPaths([path]);
      assert.ok(h.draw().importReq);
      if (close) await h.close();
      else await ed.load();
      assert.equal(h.draw().importReq, null);
      assert.deepEqual(h.actions, close ? ["녹화 틀"] : []);
    }
  }
});

test("새 작업을 받은 뒤 끝난 동영상 정보 확인은 옵션과 오류를 띄우지 않는다", async () => {
  for (const error of [true, false]) {
    const h = harness(), ed = h.draw();
    const pending = ed.openPaths(["a.mp4"]);
    await Promise.resolve();
    assert.equal(h.draw().busy, true);
    await ed.load();
    if (error) h.probe.reject("옛 오류");
    else h.probe.resolve({});
    await pending;
    assert.equal(h.draw().importReq, null);
    assert.equal(h.draw().toast, null);
  }
});

for (const action of ["열기", "녹화", "종료", "빈 영상", "콜라주"]) {
  test(`${action} 두 번째 확인에서 취소해도 그리기를 저장할 때 다시 묻는다`, async () => {
    const h = harness();
    await h.draw().load();
    h.draw().setModeRaw("draw");
    const ed = h.draw();
    ed.reportDirty({}, true);
    ed.toolApplyRef.current = () => assert.fail("취소한 그림 적용");
    h.answers.push(true, false);
    await ({
      열기: () => ed.openPaths(["a.png"]), 녹화: ed.backToRecorder, 종료: h.close,
      "빈 영상": ed.newBlank, 콜라주: () => ed.collage([], false),
    })[action]();
    assert.equal(h.questions.length, 2);
    assert.deepEqual(h.actions, []);
    await h.draw().openSave();
    assert.match(h.questions[2], /적용한 뒤 저장/);
    assert.equal(h.draw().mode, "draw");
  });
}

test("화면 전환과 고품질 확대도 처음과 달라진 값만 보고한다", () => {
  for (const [title, defaults, changed] of [
    ["화면 전환", { kind: "fadeIn", color: "Black", ms: 500 }, { kind: "flash", color: "White", ms: 300 }],
    ["고품질 확대", { factor: "2" }, { factor: "3" }],
  ]) {
    const modal = panels.split(`title="${title}"`)[1].split("\n    >")[0];
    const expr = modal.match(/dirty=\{(.+)\}/)?.[1];
    assert.ok(expr, title);
    const dirty = new Function(...Object.keys(defaults), `return ${expr}`);
    assert.equal(dirty(...Object.values(defaults)), false);
    for (const [key, value] of Object.entries(changed)) {
      assert.equal(dirty(...Object.values({ ...defaults, [key]: value })), true);
    }
  }
});

test("오른쪽 패널은 값이 달라졌을 때만 저장 전에 묻고 취소하면 그대로 둔다", async () => {
  for (const panel of ["reduce", "resize", "summary", "transition", "upscale"]) {
    const h = harness(), who = {};
    h.draw().setDialog(panel);
    h.draw().reportDirty(who, true);
    await h.draw().openSave();
    assert.equal(h.questions.length, 1);
    assert.equal(h.draw().dialog, panel);
    h.answers.push(true);
    await h.draw().openSave();
    assert.equal(h.questions.length, 2);
    assert.equal(h.draw().dialog, "save");
    h.draw().reportDirty(who, false);
    h.draw().setDialog(panel);
    await h.draw().openSave();
    assert.equal(h.questions.length, 2);
    assert.equal(h.draw().dialog, "save");
  }
});

test("파일을 고르는 동안 편집했으면 선택을 마친 뒤 새 상태로 버릴지 묻는다", async () => {
  const h = harness(), ed = h.draw();
  const pending = ed.openPaths();
  ed.setView({ frames: [{ delayMs: 50 }], dirty: true });
  h.draw();
  h.picked.resolve(["a.jpg"]);
  await pending;
  assert.match(h.questions[0], /저장하지 않은/);
  assert.equal(h.draw().importReq, null);
});

test("파일 고르기 창의 부모는 이 명령을 부른 편집 창이다", () => {
  const picker = rust.slice(rust.indexOf("fn pick_open_files("), rust.indexOf("async fn probe_video("));
  assert.match(picker, /window: WebviewWindow/);
  assert.match(picker, /\.set_parent\(&window\)[\s\S]*\.blocking_pick_files\(/);
});

const project = (revision, dirty = false) => ({
  revision, frames: [{ id: revision, delayMs: 100 }], dirty, selection: [], message: null,
});

for (const [kind, path] of [["images", "a.jpg"], ["video", "a.mp4"]]) {
  for (const [retry, finish] of [["파일 선택 취소", "불러오기"], ["버리기 취소", "취소"]]) {
    test(`${path} 옵션을 띄운 뒤 다시 열기를 시도해도 ${finish}가 된다 (${retry})`, async () => {
      const h = harness();
      h.draw().setView(project(1, true));
      const ed = h.draw();
      h.picked.resolve(null);
      await ed.openPaths();
      assert.equal(h.draw().importReq, null);
      h.answers.push(true, false);
      h.probe.resolve({});
      await ed.openPaths([path]);
      const options = h.draw();
      assert.equal(options.importReq.kind, kind);
      let picks = 0;
      h.api.pickOpenFiles = async () => { picks++; return null; };
      options.shortcut.current({ target: { tagName: "BUTTON" }, ctrlKey: true, key: "o", preventDefault() {} });
      // 앞 화면에 남은 열기 단추와 경로를 직접 넘기는 열기 모두 기존 창을 유지해야 한다.
      if (retry === "파일 선택 취소") await ed.openPaths();
      else await options.openPaths(["other.png"]);
      assert.equal(h.draw().importReq, options.importReq);
      h.files.resolve(project(2));
      if (finish === "불러오기") await options[kind]();
      else await options.cancelImport();
      assert.equal(h.draw().importReq, null);
      assert.deepEqual(h.draw().view, finish === "불러오기" ? project(2) : project(1, true));
      assert.equal(picks, 0);
      assert.equal(h.questions.length, 1);
    });
  }
}

test("파일 관리·시작 화면·최근 파일은 각 경로에서 열기 옵션을 다시 띄울 수 있다", async () => {
  const h = harness();
  h.draw().setDialog("manage");
  h.draw().manageOpen("manage.jpg");
  await Promise.resolve();
  assert.equal(h.draw().dialog, null);
  assert.deepEqual(h.draw().importReq.paths, ["manage.jpg"]);
  await h.draw().cancelImport();
  h.picked.resolve(["start.jpg"]);
  await h.draw().openPaths();
  assert.deepEqual(h.draw().importReq.paths, ["start.jpg"]);
  await h.draw().cancelImport();
  h.draw().recentOpen("recent.jpg");
  await Promise.resolve();
  assert.deepEqual(h.draw().importReq.paths, ["recent.jpg"]);
});

test("Esc로 버리기 확인만 취소하고, 다시 연 옵션은 Esc로 설정을 잃지 않고 취소 단추로 닫는다", async () => {
  const h = harness(), answer = Promise.withResolvers();
  h.draw().setView(project(1, true));
  h.answers.push(answer.promise, true);
  const first = h.draw().openPaths(["a.jpg"]);
  await Promise.resolve();
  const cancel = ask.run(ask.variable("cancel"), { cur: { kind: "confirm", resolve: answer.resolve }, done() {} });
  const key = (onClose, cancelOnly) => {
    const win = new EventTarget();
    win.addEventListener("keydown", modal.run(modal.variable("onKey"), {
      id: { current: 1 }, modalStack: [{ id: 1 }], cancelOnly, onClose,
    }));
    let closedTool = false;
    win.addEventListener("keydown", () => { closedTool = true; });
    const event = Object.assign(new Event("keydown", { cancelable: true }), { key: "Escape" });
    win.dispatchEvent(event);
    assert.ok(event.defaultPrevented);
    assert.equal(closedTool, false);
  };
  key(cancel, false);
  await first;
  assert.equal(h.draw().importReq, null);
  h.picked.resolve(null);
  h.probe.resolve({});
  h.answers.push(true);
  for (const [title, path] of [["이미지 열기", "a.jpg"], ["동영상 열기", "a.mp4"]]) {
    await h.draw().openPaths([path]);
    const options = h.draw();
    await options.openPaths();
    const props = imports.split(`title="${title}"`)[1].split("\n    >")[0];
    key(options.cancelImport, /\bcancelOnly\b/.test(props));
    assert.ok(h.draw().importReq);
    await options.cancelImport();
    assert.equal(h.draw().importReq, null);
    assert.deepEqual(h.draw().view, project(1, true));
  }
});

test("녹화 직후 저장은 새 프레임이 도착할 때까지 기다리고 이전 진행률도 무시한다", async () => {
  const h = harness();
  h.api.projectView = async () => project(1);
  h.draw();
  h.mount();
  await Promise.resolve();
  const pending = h.draw().openPaths(["a.png"]);
  await Promise.resolve();
  const progress = () => h.events["import-progress"]({ payload: { revision: 1, progress: 0.5, message: "읽는 중" } });
  progress();
  assert.equal(h.draw().busyText, "읽는 중 50%");
  const recording = Promise.withResolvers();
  h.api.projectView = () => recording.promise;
  h.events["project-changed"]();
  const saving = h.events.recorded();
  progress();
  h.files.reject("취소된 작업");
  await pending;
  assert.equal(h.draw().dialog, null);
  assert.equal(h.draw().busy, true);
  assert.equal(h.draw().busyText, "처리 중…");
  recording.resolve(project(3, true));
  await saving;
  assert.equal(h.draw().dialog, "save");
  assert.deepEqual(h.draw().view, project(3, true));
  assert.equal(h.draw().toast, null);
});

test("녹화 뒤 작업 조회가 실패하면 닫기와 전환을 막고, 다시 불러온 녹화본을 기준으로 묻는다", async () => {
  const h = harness(), recording = Promise.withResolvers();
  h.draw();
  h.mount();
  await Promise.resolve();
  h.answers.push(true);
  await h.draw().backToRecorder();
  assert.equal(h.draw().view.frames.length, 0);
  h.api.projectView = () => recording.promise;
  h.events["project-changed"]();
  const autoSave = h.events.recorded();
  await h.close();
  recording.reject("작업 읽기 실패");
  await autoSave;
  assert.equal(h.draw().loadError, "작업 읽기 실패");
  await h.close();
  await h.draw().backToRecorder();
  await h.draw().openPaths(["새 작업.png"]);
  assert.deepEqual(h.actions, ["녹화 틀"]);
  h.api.projectView = async () => project(3, true);
  assert.equal(await h.draw().load(), true);
  assert.equal(h.draw().loadError, null);
  assert.equal(h.draw().busy, false);
  await h.close();
  assert.equal(h.steps.at(-1), "버리고 끝내기");
  assert.deepEqual(h.actions, ["녹화 틀"]);
  h.api.quitApp = (expected) => {
    assert.deepEqual(expected, { revision: 3, dirty: true });
    throw "편집 내용이 바뀌었습니다";
  };
  h.answers.push(true);
  await h.close();
  assert.equal(h.draw().toast, "편집 내용이 바뀌었습니다");
});

test("적용이 실패한 다섯 도구는 미적용 내용을 유지하고 다시 적용한 뒤에만 저장 창을 연다", async () => {
  for (const [mode, name] of [["draw", "DrawView"], ["insert", "InsertView"], ["crop", "CropView"],
    ["zoom", "ZoomView"], ["filter", "FilterView"]]) {
    const h = harness(), pending = Promise.withResolvers();
    h.draw().setView(project(1));
    h.draw().setModeRaw(mode);
    h.draw().reportDirty({}, true);
    let tries = 0;
    h.api.edit = h.api.applyOverlay = h.api.applyOverlays = () => ++tries === 1 ? pending.promise : Promise.resolve(project(2, true));
    const tool = h.draw();
    tool.toolApplyRef.current = () => tool.apply[name]([]);
    h.answers.push(true, true);
    const saving = tool.openSave();
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(h.draw().busy, true, mode);
    h.draw().cancelTool();
    assert.equal(await tool.toolApplyRef.current(), false);
    pending.reject("적용 실패");
    await saving;
    assert.equal(h.draw().mode, mode);
    assert.equal(h.draw().toolDirty.current.size, 1);
    assert.equal(h.draw().dialog, null);
    assert.equal(h.draw().toast, "적용 실패");
    await h.draw().openSave();
    assert.equal(tries, 2);
    assert.equal(h.draw().mode, null);
    assert.equal(h.draw().dialog, "save");
    assert.equal(h.draw().view.revision, 2);
  }
});

test("입력한 오른쪽 패널을 바꾸기 전에 묻고 취소하면 패널과 변경 표시가 남는다", async () => {
  for (const dest of ["manage", "delay", "cut", "exportFrames", "settings"]) {
    const h = harness();
    h.draw().setDialog("resize");
    h.draw().reportDirty({}, true);
    h.draw().setSel([0, 1]);
    h.answers.push(false, true);
    const open = async () => {
      if (dest === "exportFrames") h.draw().frameAction("saveImage");
      else await h.draw().replacePanel(dest);
      await Promise.resolve();
    };
    await open();
    assert.equal(h.draw().dialog, "resize");
    assert.equal(h.draw().toolDirty.current.size, 1);
    await open();
    assert.equal(h.draw().dialog, dest);
    assert.equal(h.draw().toolDirty.current.size, 0);
    assert.equal(h.questions.length, 2);
  }
});

test("저장 경로나 덮어쓰기를 기다리는 동안 다른 작업으로 넘어가면 이전 저장을 실행하지 않는다", async () => {
  for (const conflict of [false, true]) {
    const h = harness(), picker = Promise.withResolvers(), answer = Promise.withResolvers();
    h.draw().setView(project(1));
    h.api.pickSaveFile = () => picker.promise;
    h.api.saveFrameImage = async () => h.actions.push("잘못 저장");
    h.answers.push(answer.promise);
    const saving = h.draw().saveImage();
    assert.equal(h.draw().busy, true);
    await h.draw().openPaths(["B.png"]);
    h.draw().openNewDialog("newBlank");
    await h.draw().backToRecorder();
    assert.equal(h.draw().making, null);
    if (conflict) {
      picker.resolve(["A.png", "1", true]);
      await Promise.resolve();
      assert.equal(h.questions.length, 1);
    }
    h.api.projectView = async () => project(2);
    await h.draw().load();
    const edit = h.draw().exec(() => h.files.promise);
    picker.resolve(["A.png", null, false]);
    answer.resolve(true);
    await saving;
    assert.equal(h.draw().busy, true, "새 작업의 잠금은 풀지 않는다");
    assert.equal(h.draw().saveUncertain, false);
    assert.deepEqual(h.actions, []);
    h.files.resolve(project(3));
    await edit;
    assert.equal(h.draw().busy, false);
  }
});

test("새 작업을 읽지 못하면 기존 프레임과 저장 보호, 미적용 그림을 지우지 않는다", async () => {
  const h = harness();
  h.draw().setView(project(1));
  h.draw().setSaveUncertain(true);
  h.draw().setModeRaw("draw");
  h.draw().reportDirty({}, true);
  h.api.projectView = async () => { throw "불러오기 실패"; };
  await h.draw().load();
  assert.equal(h.draw().toast, "불러오기 실패");
  assert.deepEqual(h.draw().view, project(1));
  assert.equal(h.draw().saveUncertain, true);
  assert.equal(h.draw().mode, "draw");
  assert.equal(h.draw().toolDirty.current.size, 1);
});

test("녹화 틀로 돌아가는 응답을 기다릴 때 먼저 도착한 이전 오류는 표시하지 않는다", async () => {
  const h = harness(), returning = Promise.withResolvers(), started = Promise.withResolvers();
  h.api.showRecorder = () => { started.resolve(); return returning.promise; };
  h.draw().fromRecorder.current = true;
  const pending = h.draw().openPaths(["a.png"]);
  await Promise.resolve();
  h.answers.push(true);
  const closing = h.close();
  await started.promise;
  h.files.reject("취소된 작업");
  await pending;
  assert.equal(h.draw().toast, null);
  returning.resolve(1);
  await closing;
  assert.equal(h.draw().busy, false);
  assert.equal(h.draw().view.revision, 1);
});

test("녹화 틀 복귀를 승인한 뒤 끝난 이전 불러오기는 다음 작업의 대기 표시와 결과를 건드리지 않는다", async () => {
  for (const late of ["성공", "오류"]) {
    const h = harness(), ed = h.draw();
    ed.fromRecorder.current = true;
    const first = ed.openPaths(["a.png"]);
    await Promise.resolve();
    // 다시 그리기 전 X를 눌러도 진행 중인 작업을 먼저 확인한다.
    h.answers.push(true);
    await h.close();
    assert.match(h.questions[0], /진행 중.*녹화 틀/);
    assert.deepEqual(h.actions, ["열기", "녹화 틀"]);
    await h.draw().load();
    const edit = Promise.withResolvers();
    const second = h.draw().exec(() => edit.promise);
    if (late === "성공") h.files.resolve({ ...project(99), message: "이전 경고" });
    else h.files.reject("이전 오류");
    await first;
    assert.equal(h.draw().busy, true);
    assert.equal(h.draw().toast, null);
    assert.equal(h.draw().view.revision, 1);
    edit.resolve(project(2, true));
    await second;
    assert.deepEqual(h.draw().view, project(2, true));
    assert.equal(h.draw().busy, false);
  }
});

test("닫기 확인을 기다리는 동안 불러오기가 끝나면 뒤늦은 승인으로 새 작업을 버리지 않는다", async () => {
  for (const recorder of [true, false]) {
    const h = harness(), ed = h.draw();
    ed.fromRecorder.current = recorder;
    const opening = ed.openPaths(["a.png"]);
    await Promise.resolve();
    const answer = Promise.withResolvers();
    h.answers.push(answer.promise);
    const closing = h.close();
    assert.match(h.questions[0], /진행 중/);
    h.files.resolve(project(2, true));
    await opening;
    answer.resolve(true);
    await closing;
    assert.deepEqual(h.actions, ["열기"]);
    assert.deepEqual(h.draw().view, project(2, true));
  }
});

test("새 작업이 들어오면 예전 열기 옵션의 불러오기와 취소 단추도 효력이 없다", async () => {
  for (const [path, action] of [["a.jpg", "images"], ["a.mp4", "video"]]) {
    const h = harness();
    h.probe.resolve({});
    await h.draw().openPaths([path]);
    const old = h.draw();
    assert.ok(old.importReq);
    await old.load();
    await old.cancelImport();
    old[action]();
    assert.deepEqual(h.actions, []);
    assert.equal(h.draw().importReq, null);
    assert.equal(h.draw().view.dirty, true);
  }
});

test("옵션 취소 뒤에는 이전 단추를 다시 눌러도 열지 않고 그림을 저장할 때 다시 묻는다", async () => {
  for (const [path, action] of [["a.jpg", "images"], ["a.mp4", "video"]]) {
    const h = harness();
    await h.draw().load();
    h.draw().setModeRaw("draw");
    h.draw().reportDirty({}, true);
    h.draw().toolApplyRef.current = () => assert.fail("그림 적용");
    h.probe.resolve({});
    h.answers.push(true, true);
    await h.draw().openPaths([path]);
    const old = h.draw();
    await old.cancelImport();
    old[action]();
    assert.deepEqual(h.actions, []);
    assert.equal(h.draw().importReq, null);
    await h.draw().openSave();
    assert.match(h.questions.at(-1), /적용한 뒤 저장/);
    assert.equal(h.draw().mode, "draw");
  }
});

test("불러오기·만들기·녹화 틀 전환에 실패하면 편집과 저장 보호가 유지된다", async () => {
  for (const action of ["열기", "빈 영상", "콜라주", "녹화 틀"]) {
    const h = harness();
    h.draw().setView(project(4));
    h.draw().setSaveUncertain(true);
    h.draw().setModeRaw("draw");
    const ed = h.draw();
    ed.reportDirty({}, true);
    ed.toolApplyRef.current = () => assert.fail("그림 적용");
    h.answers.push(true, true);
    const fail = async (expected) => {
      assert.deepEqual(expected, { revision: 4, dirty: true });
      throw "실패";
    };
    h.api.importFiles = h.api.newBlank = h.api.makeCollage = h.api.showRecorder = fail;
    await ({
      열기: () => ed.openPaths(["a.png"]), "빈 영상": ed.newBlank,
      콜라주: () => ed.collage([], false), "녹화 틀": ed.backToRecorder,
    })[action]();
    assert.equal(h.draw().toast, "실패");
    assert.equal(h.draw().busy, false);
    assert.deepEqual(h.draw().view, project(4));
    assert.equal(h.draw().saveUncertain, true);
    assert.equal(h.draw().mode, "draw");
    await h.draw().openSave();
    assert.match(h.questions[2], /적용한 뒤 저장/);
  }
});

test("이미지와 동영상 옵션은 확인한 작업 번호로 한 번만 불러오고 성공할 때 도구를 닫는다", async () => {
  for (const [path, action] of [["a.jpg", "images"], ["a.mp4", "video"]]) {
    const h = harness(), calls = [];
    h.draw().setView(project(7, true));
    h.draw().setModeRaw("draw");
    h.draw().reportDirty({}, true);
    h.api.importVideo = h.api.importFiles = (expected, source) => {
      calls.push([expected, source]);
      return h.files.promise;
    };
    h.answers.push(true, true);
    h.probe.resolve({});
    await h.draw().openPaths([path]);
    const ed = h.draw();
    const pending = ed[action]();
    ed[action]();
    assert.deepEqual(calls, [[{ revision: 7, dirty: true }, action === "video" ? path : [path]]]);
    assert.equal(h.draw().mode, "draw");
    h.files.resolve(project(8));
    await pending;
    assert.equal(h.draw().mode, null);
    assert.equal(h.draw().toolDirty.current.size, 0);
    assert.deepEqual(h.draw().view, project(8));
  }
});

test("파일 선택 중 새 녹화가 오면 이전 선택·취소·오류를 모두 무시한다", async () => {
  for (const result of [["a.jpg"], ["a.png"], null, new Error("이전 오류")]) {
    const h = harness(), ed = h.draw();
    ed.fromRecorder.current = true;
    const picking = ed.openPaths();
    await ed.load();
    if (result instanceof Error) h.picked.reject(result);
    else h.picked.resolve(result);
    await picking;
    assert.deepEqual(h.actions, []);
    assert.deepEqual(h.questions, []);
    assert.equal(h.draw().importReq, null);
    assert.equal(h.draw().toast, null);
    assert.equal(h.draw().view.dirty, true);
  }
});

test("파일 선택 뒤 저장본 보호와 설정을 다시 읽고 승인한 작업 번호를 열기 명령에 보낸다", async () => {
  for (const disabled of [true, false]) {
    const h = harness(), calls = [];
    h.draw().setView(project(1));
    const picking = h.draw().openPaths();
    h.draw().setView(project(2));
    h.draw().setSaveUncertain(true);
    h.draw().setSettings({ doNotAskDiscardRecording: disabled });
    h.draw();
    h.api.importFiles = async (target) => { calls.push(target); return project(3); };
    h.answers.push(true);
    h.picked.resolve(["a.gif"]);
    await picking;
    assert.equal(h.questions.length, disabled ? 0 : 1);
    assert.deepEqual(calls, [{ revision: 2, dirty: true }]);
    assert.equal(h.draw().saveUncertain, false);
    assert.deepEqual(h.draw().view, project(3));
  }
});

test("버리기를 묻는 동안 열기를 또 눌러도 처음 고른 파일을 연다", async () => {
  const h = harness(), answer = Promise.withResolvers();
  let picks = 0;
  h.api.pickOpenFiles = async () => { picks++; return null; };
  h.draw().setView(project(2, true));
  h.answers.push(answer.promise);
  const opening = h.draw().openPaths(["a.gif"]);
  await Promise.resolve();
  assert.match(h.questions[0], /저장하지 않은/);
  await h.draw().openPaths(); // 확인 창 뒤에 초점이 남은 열기 단추
  assert.equal(picks, 0);
  answer.resolve(true);
  h.files.resolve(project(3));
  await opening;
  assert.deepEqual(h.actions, ["열기"]);
  assert.deepEqual(h.draw().view, project(3));
  // 끝났거나 취소한 뒤에는 다시 열 수 있다.
  await h.draw().openPaths();
  await h.draw().openPaths();
  assert.equal(picks, 2);
});

test("이전 파일 선택이 끝나지 않았어도 새 작업에서는 열 수 있다", async () => {
  const h = harness();
  let picks = 0;
  const first = h.draw().openPaths();
  await h.draw().load();
  h.api.pickOpenFiles = async () => { picks++; return null; };
  await h.draw().openPaths();
  assert.equal(picks, 1);
  h.picked.resolve(["a.gif"]);
  await first;
  assert.deepEqual(h.actions, []);
});

test("불러오기 확인 중 도착한 새 녹화와 늦은 저장 결과가 서로 덮이지 않는다", async () => {
  const h = harness(), answer = Promise.withResolvers(), saved = Promise.withResolvers();
  h.api.projectDirty = () => saved.promise;
  h.draw().setView(project(2, true));
  const ed = h.draw();
  h.answers.push(answer.promise);
  const opening = ed.openPaths(["a.jpg"]);
  await Promise.resolve();
  assert.match(h.questions[0], /저장하지 않은/);
  const sync = ed.syncDirty();
  await ed.load();
  saved.resolve(false);
  answer.resolve(true);
  await Promise.all([opening, sync]);
  assert.equal(h.draw().importReq, null);
  assert.equal(h.draw().view.dirty, true);
});

test("오른쪽 패널 위에서 만들기를 취소하면 패널이 남고 Ctrl+S는 확인 창이 없을 때만 묻는다", async () => {
  for (const making of ["newBlank", "collage"]) {
    const h = harness();
    await h.draw().load();
    h.draw().setDialog("resize");
    h.draw().reportDirty({}, true);
    h.draw().openNewDialog(making);
    assert.equal(h.draw().making, making);
    assert.equal(h.draw().dialog, "resize");
    h.draw().closeDialog();
    const ed = h.draw();
    assert.equal(ed.dialog, "resize");
    const save = () => ed.shortcut.current({ target: { tagName: "INPUT" }, ctrlKey: true, key: "s", preventDefault() {} });
    ed.modalStack.push({ inPanel: true }, { inPanel: false });
    save();
    assert.equal(h.questions.length, 0);
    ed.modalStack.pop();
    save();
    assert.match(h.questions[0], /적용하지 않고/);
    await Promise.resolve();
    assert.equal(h.draw().dialog, "resize");
  }
});
