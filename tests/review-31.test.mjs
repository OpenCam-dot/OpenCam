import test from "node:test";
import assert from "node:assert/strict";
import { harness } from "./editorHarness.mjs";

const tick = () => new Promise((resolve) => setImmediate(resolve));
const project = (revision, count = 3) => ({
  revision, frames: Array.from({ length: count }, (_, i) => ({ id: i + 1, delayMs: 40 })),
  dirty: false, selection: [], canUndo: false, canRedo: false,
});
const key = (h, k, ctrlKey = true, shiftKey = false) =>
  h.draw().shortcut.current({ key: k, ctrlKey, shiftKey, target: { tagName: "BODY" }, preventDefault() {} });

test("새 이름으로 내보내다가 파일 번호 확인이 실패해도 종료와 새 녹화에서 편집본을 보호한다", async () => {
  const h = harness();
  h.draw().setView(project(3));
  h.draw().setSel([0, 1]);
  h.draw().setDialog("exportFrames");
  h.api.exportFrames = async (...args) => {
    assert.deepEqual(args, [[0, 1], "폴더", "장면", "png", 3]);
    throw "파일 번호 확인 실패";
  };
  h.api.projectDirty = async () => true;
  await h.draw().exportFrames("폴더", "장면", "png", false);
  assert.equal(h.draw().view.dirty, true);
  assert.equal(h.draw().busy, false);
  h.draw().closeDialog();
  await h.close();
  await h.draw().backToRecorder();
  assert.deepEqual(h.steps, ["파일 번호 확인 실패", "버리고 끝내기", "버리고 돌아가기"]);
  h.answers.push(true);
  h.api.showRecorder = (expected) => {
    assert.deepEqual(expected, { revision: 3, dirty: true });
    return 4;
  };
  await h.draw().backToRecorder();
  assert.equal(h.draw().view.revision, 4);
});

test("녹화 설정을 기다리는 사이 열거나 닫은 편집 도구를 뒤늦은 저장 창으로 덮지 않는다", async () => {
  for (const action of ["크기", "그리기", "열었다 닫기", "대기"]) {
    const h = harness(), ready = Promise.withResolvers();
    h.draw();
    h.mount();
    await tick();
    h.api.getSettings = () => ready.promise;
    h.events["project-changed"]();
    const saving = h.events.recorded();
    await tick();
    if (action === "그리기") h.draw().setModeRaw("draw");
    if (action === "크기" || action === "열었다 닫기") h.draw().setDialog("resize");
    if (action === "크기") h.draw().reportDirty({}, true);
    if (action === "열었다 닫기") h.draw().cancelPanel();
    h.draw();
    ready.resolve({ gotoEditAfterRecording: false });
    await saving;
    assert.equal(h.draw().dialog, action === "크기" ? "resize" : action === "대기" ? "save" : null);
    assert.equal(h.draw().mode, action === "그리기" ? "draw" : null);
    assert.equal(h.draw().toolDirty.current.size, action === "크기" ? 1 : 0);
  }
});

test("미적용 그림이 있는 여러 장은 우클릭 내보내기 전에 확인하고 그림은 남긴다", async () => {
  const h = harness();
  h.draw().setView(project(1));
  h.draw().setModeRaw("draw");
  h.draw().setSel([0, 1, 2]);
  h.draw().reportDirty({}, true);
  for (const confirm of [false, true]) {
    h.answers.push(confirm);
    h.draw().frameAction("saveImage");
    await tick();
    assert.match(h.questions.at(-1), /변경 전 프레임/);
    assert.equal(h.draw().dialog, confirm ? "exportFrames" : null);
    assert.equal(h.draw().mode, "draw");
    assert.equal(h.draw().toolDirty.current.size, 1);
  }
});

test("Ctrl로 선택 해제한 장과 다른 한 장을 우클릭하면 누른 장의 이름과 번호를 쓴다", async () => {
  const h = harness();
  h.draw().setView(project(1));
  h.draw().selectFrame(0, {});
  h.draw().selectFrame(1, { ctrlKey: true });
  h.draw().selectFrame(1, { ctrlKey: true });
  assert.equal(h.draw().current, 1);
  assert.deepEqual(h.draw().sel, [0]);
  h.draw().onMenu(0, 30, 40);
  h.api.pickSaveFile = async (name) => {
    assert.match(name, /frame_0001.png$/);
    return [name, null, false];
  };
  h.api.saveFrameImage = async (i) => h.actions.push(i);
  h.api.projectDirty = async () => false;
  h.draw().frameAction("saveImage");
  await tick();
  assert.deepEqual(h.actions, [0]);
  h.draw().setSel([0, 1]);
  h.draw().onMenu(1, 30, 40);
  assert.deepEqual(h.draw().sel, [0, 1]);
});

test("다섯 오른쪽 패널은 실패 후 입력을 유지하고 성공한 뒤에 닫힌다", async () => {
  for (const [dialog, name, args] of [
    ["upscale", "UpscaleDialog", [4]], ["resize", "ResizeDialog", [{ op: "resize", w: 640, h: 360 }]],
    ["reduce", "ReduceDialog", [{ op: "reduce" }]], ["transition", "TransitionDialog", ["fade", 80]],
    ["summary", "SummaryDialog", [{}]],
  ]) {
    const h = harness(), pending = Promise.withResolvers();
    h.draw().setView(project(1));
    h.draw().setDialog(dialog);
    h.draw().reportDirty({}, true);
    h.api.edit = (op) => { h.actions.push(op); return pending.promise; };
    const first = h.draw().panel[name](...args);
    h.draw().cancelPanel();
    assert.equal(h.draw().dialog, dialog);
    pending.reject("편집 메모리 한도");
    await first;
    assert.equal(h.draw().dialog, dialog);
    assert.equal(h.draw().toolDirty.current.size, 1);
    assert.equal(h.draw().busy, false);
    assert.equal(h.draw().toast, "편집 메모리 한도");
    if (dialog === "upscale") assert.deepEqual(h.actions, [{ op: "upscale", factor: 4 }]);
    h.api.edit = async () => project(2);
    await h.draw().panel[name](...args);
    assert.equal(h.draw().dialog, null);
  }
});

test("시작할 때 설정 조회에 실패해도 취소 후 다시 읽어 원래 저장 창을 열 수 있다", async () => {
  const h = harness();
  h.api.getSettings = async () => { throw "설정 읽기 실패"; };
  h.draw();
  h.mount();
  await tick();
  assert.equal(h.draw().settingsError, "설정 읽기 실패");
  key(h, "s");
  assert.equal(h.draw().dialog, "save");
  h.draw().closeDialog();
  assert.equal(h.draw().dialog, null);
  key(h, "s");
  h.api.getSettings = async () => ({ fps: 30 });
  await h.draw().readSettings();
  assert.equal(h.draw().settingsError, null);
  assert.equal(h.draw().settings.fps, 30);
  assert.equal(h.draw().dialog, "save");
});

test("Ctrl+A와 Delete로 비운 타임라인은 빈 화면에서도 되돌리고 다시 실행할 수 있다", async () => {
  for (const n of [1, 6]) {
    const h = harness();
    const original = project(4, n);
    h.draw().setView(original);
    h.api.edit = async (op) => {
      h.actions.push(op);
      if (op.op === "undo") return { ...original, revision: 6, dirty: true, canRedo: true };
      return { ...project(5, 0), dirty: true, canUndo: true };
    };
    key(h, "a");
    key(h, "Delete", false);
    await tick();
    assert.deepEqual(h.actions, [{ op: "delete", sel: original.frames.map((_, i) => i) }]);
    assert.deepEqual(h.questions, []);
    assert.deepEqual(h.draw().sel, []);
    assert.equal(h.draw().view.frames.length, 0);
    await h.close();
    assert.equal(h.steps.at(-1), "버리고 끝내기");
    await h.draw().recover("다른 작업");
    assert.equal(h.steps.at(-1), "버리고 복구");
    key(h, "z");
    await tick();
    assert.deepEqual(h.draw().view.frames, original.frames);
    key(h, "y");
    await tick();
    assert.equal(h.draw().view.frames.length, 0);
    key(h, "v");
    await tick();
    assert.deepEqual(h.actions.slice(1), [{ op: "undo" }, { op: "redo" }, { op: "paste", at: 0 }]);
  }
});

test("되돌리기를 끈 경우 전체 삭제 전에만 확인하며 응답 중 새 작업으로 바뀌면 삭제하지 않는다", async () => {
  const h = harness(), answer = Promise.withResolvers();
  h.api.undoEnabled = async () => false;
  h.draw().setView(project(1));
  h.api.edit = async (op) => { h.actions.push(op); return project(2, 2); };
  await h.draw().run({ op: "delete", sel: [1] });
  assert.equal(h.questions.length, 0);
  h.answers.push(false, answer.promise);
  await h.draw().run({ op: "delete", sel: [0, 1] });
  assert.match(h.questions[0], /되돌리기가 꺼져/);
  const pending = h.draw().run({ op: "cut", sel: [0, 1] });
  await tick();
  h.api.projectView = async () => project(3);
  await h.draw().load();
  answer.resolve(true);
  await pending;
  assert.equal(h.questions.length, 2);
  assert.deepEqual(h.actions, [{ op: "delete", sel: [1] }]);
  assert.equal(h.draw().view.revision, 3);
});

test("전체 삭제는 화면의 설정이 없거나 실제와 달라도 편집에 적용된 되돌리기 상태로 확인한다", async () => {
  for (const settings of [null, { enableUndo: true }, { enableUndo: false }]) {
    for (const [actual, question] of [[true, null], [false, /되돌리기가 꺼져/], ["실패", /확인하지 못했습니다/]]) {
      for (const op of ["delete", "cut"]) {
        const h = harness();
        h.draw().setSettings(settings);
        h.draw().setView(project(1));
        h.api.undoEnabled = async () => { if (actual === "실패") throw "상태 읽기 실패"; return actual; };
        h.api.edit = async (request) => { h.actions.push(request); return project(2, 0); };
        const all = { op, sel: [0, 1, 2] };
        if (question) {
          assert.equal(await h.draw().run(all), false);
          assert.equal(h.questions.length, 1);
          assert.match(h.questions[0], question);
          assert.deepEqual(h.actions, []);
          h.answers.push(true);
        }
        assert.equal(await h.draw().run(all), true);
        assert.equal(h.questions.length, question ? 2 : 0);
        // 동의한 요청에만 표시를 붙인다. Rust는 표시가 없는 되돌릴 수 없는 전체 삭제를 거절한다.
        assert.deepEqual(h.actions, [question ? { ...all, permanent: true } : all]);
      }
    }
  }
});

test("되돌리기 상태를 묻는 사이 새 작업으로 바뀌면 묻거나 지우지 않는다", async () => {
  const h = harness(), state = Promise.withResolvers();
  h.draw().setView(project(1));
  h.api.undoEnabled = () => state.promise;
  h.api.edit = async (op) => { h.actions.push(op); return project(2, 0); };
  const pending = h.draw().run({ op: "delete", sel: [0, 1, 2] });
  h.api.projectView = async () => project(3);
  await h.draw().load();
  h.draw();
  state.resolve(false);
  assert.equal(await pending, false);
  assert.deepEqual([h.questions, h.actions], [[], []]);
  assert.equal(h.draw().view.revision, 3);
});

test("되돌리기 상태를 묻는 동안에는 새 창과 다른 편집을 막고 반복한 전체 삭제는 한 번만 한다", async () => {
  for (const op of ["delete", "cut"]) {
    const h = harness(), state = Promise.withResolvers();
    let asked = 0;
    h.draw().setView(project(1));
    h.api.undoEnabled = () => { asked++; return state.promise; };
    h.api.edit = async (request) => { h.actions.push(request); return { ...project(2, 0), dirty: true, canUndo: true }; };
    key(h, "a");
    if (op === "delete") key(h, "Delete", false);
    else key(h, "x");
    assert.equal(h.draw().busy, true);
    // 화면이 다시 그려지기 전의 단추와 단축키로도 창을 열거나 편집을 겹칠 수 없다.
    await h.draw().replacePanel("settings");
    await h.draw().replacePanel("manage");
    await h.draw().openSave();
    h.draw().openNewDialog("newBlank");
    void h.draw().openPaths();
    key(h, "s");
    key(h, "Delete", false);
    key(h, "x");
    const all = { op, sel: [0, 1, 2] };
    assert.equal(await h.draw().run(all), false);
    assert.equal(await h.draw().run({ op: "reverse", sel: [] }), false);
    assert.deepEqual([h.draw().dialog, h.draw().making, asked, h.actions], [null, null, 1, []]);
    state.resolve(true);
    await tick();
    assert.deepEqual([h.actions, h.questions], [[all], []]);
    assert.equal(h.draw().view.frames.length, 0);
    assert.equal(h.draw().busy, false);
  }
});

test("되돌리기 상태를 묻고 나면 확인을 취소하거나 조회에 실패해도 잠금이 풀린다", async () => {
  for (const actual of [false, "실패"]) {
    const h = harness(), answer = Promise.withResolvers();
    h.draw().setView(project(1));
    h.api.undoEnabled = async () => { if (actual === "실패") throw "상태 읽기 실패"; return actual; };
    h.api.edit = async (op) => { h.actions.push(op); return project(2, 0); };
    h.answers.push(answer.promise);
    const pending = h.draw().run({ op: "delete", sel: [0, 1, 2] });
    assert.equal(h.draw().busy, true);
    await tick();
    assert.equal(h.questions.length, 1);
    assert.equal(h.draw().busy, false);
    answer.resolve(false);
    assert.equal(await pending, false);
    await h.draw().replacePanel("settings");
    assert.equal(h.draw().dialog, "settings");
    assert.deepEqual(h.actions, []);
  }
});

test("되돌리기 상태를 묻는 사이 시작한 새 작업의 잠금은 뒤늦은 답이 풀지 않는다", async () => {
  const h = harness(), state = Promise.withResolvers(), next = Promise.withResolvers();
  h.draw().setView(project(1));
  h.api.undoEnabled = () => state.promise;
  h.api.edit = async (op) => { h.actions.push(op); return project(2, 0); };
  const pending = h.draw().run({ op: "delete", sel: [0, 1, 2] });
  h.api.projectView = () => next.promise;
  const loading = h.draw().load();
  state.resolve(true);
  assert.equal(await pending, false);
  assert.equal(h.draw().busy, true);
  next.resolve(project(3));
  await loading;
  assert.equal(h.draw().busy, false);
  assert.equal(h.draw().view.revision, 3);
  assert.deepEqual(h.actions, []);
});

test("전체 삭제 중 다른 창의 요청으로 설정 창이 열려도 닫지 않는다", async () => {
  const h = harness(), state = Promise.withResolvers();
  h.draw();
  h.mount();
  await tick();
  h.draw().setView(project(4));
  h.api.undoEnabled = () => state.promise;
  h.api.edit = async () => ({ ...project(5, 0), dirty: true, canUndo: true });
  const pending = h.draw().run({ op: "delete", sel: [0, 1, 2] });
  h.events["open-settings"]();
  h.draw();
  state.resolve(true);
  assert.equal(await pending, true);
  assert.equal(h.draw().view.frames.length, 0);
  assert.equal(h.draw().dialog, "settings");
});

test("되돌리기 사용 여부가 그대로인 설정 변경은 설정만 읽고 프레임 정보를 다시 받지 않는다", async () => {
  const h = harness();
  h.draw();
  h.mount();
  await tick();
  let reads = 0;
  h.api.projectView = async () => { reads++; return project(1); };
  h.api.getSettings = async () => ({ fps: 30 });
  h.events["settings-changed"]({ payload: false });
  await tick();
  assert.equal(h.draw().settings.fps, 30);
  assert.equal(reads, 0);
  h.events["settings-changed"]({ payload: true });
  await tick();
  assert.equal(reads, 1);
});

test("설정을 저장하거나 가져오면 되돌리기 표시만 실제 상태로 맞추고 입력하던 도구는 그대로 둔다", async () => {
  const h = harness();
  h.draw();
  h.mount();
  await tick();
  const before = { ...project(4), dirty: true, canUndo: true, canRedo: true, redoClears: true };
  h.draw().setView(before);
  h.draw().setSel([1]);
  h.draw().setDialog("resize");
  h.draw().reportDirty({}, true);
  h.draw();
  // 화면에는 이미 다음 편집이 반영됐는데 이전 판의 응답이 오면 쓰지 않는다.
  h.api.projectView = async () => project(3, 1);
  h.events["settings-changed"]({ payload: true });
  await tick();
  assert.deepEqual(h.draw().view, before);
  h.api.projectView = async () => ({ ...project(4), dirty: true, undoClears: false, redoClears: false, memoryBytes: 7 });
  h.events["settings-changed"]({ payload: true });
  await tick();
  const now = h.draw();
  assert.deepEqual([now.view.canUndo, now.view.canRedo, now.view.redoClears, now.view.memoryBytes], [false, false, false, 7]);
  assert.equal(now.view.frames, before.frames);
  assert.deepEqual([now.dialog, now.sel, now.toolDirty.current.size], ["resize", [1], 1]);
});

test("비운 뒤 되돌리기를 꺼도 남은 작업은 버리기 전에 묻고 Ctrl+Z로 되돌린다", async () => {
  const h = harness();
  h.draw();
  h.mount();
  await tick();
  const emptied = { ...project(5, 0), dirty: true, canUndo: true, undoClears: false, redoClears: false, memoryBytes: 1 };
  h.draw().setView(emptied);
  h.draw();
  h.api.getSettings = async () => ({ enableUndo: false });
  h.api.projectView = async () => emptied;
  h.events["settings-changed"]({ payload: true });
  await tick();
  assert.equal(h.draw().settings.enableUndo, false);
  await h.close();
  assert.equal(h.steps.at(-1), "버리고 끝내기");
  h.api.edit = async (op) => { h.actions.push(op); return { ...project(6), dirty: true, canRedo: true, redoClears: true }; };
  key(h, "z");
  await tick();
  assert.deepEqual(h.actions, [{ op: "undo" }]);
  assert.equal(h.draw().view.frames.length, 3);
});

test("되돌리기나 다시 실행으로 비기 전에 미적용 변경을 묻고 취소·실패하면 패널을 남긴다", async () => {
  for (const [op, flag] of [["undo", "undoClears"], ["redo", "redoClears"]]) {
    const h = harness(), shown = { ...project(1), canUndo: true, canRedo: true, [flag]: true };
    h.draw().setView(shown);
    h.draw().setDialog("resize");
    h.draw().reportDirty({}, true);
    let failing = true;
    h.api.edit = async (request) => {
      h.actions.push(request);
      if (failing) throw "편집 실패";
      return project(2, 0);
    };
    const kept = () => {
      assert.equal(h.draw().dialog, "resize", op);
      assert.equal(h.draw().toolDirty.current.size, 1);
      assert.deepEqual(h.draw().view, shown);
    };
    assert.equal(await h.draw().run({ op }), false);
    assert.match(h.questions[0], /적용하지 않은 변경/);
    assert.deepEqual(h.actions, []);
    kept();
    h.answers.push(true);
    assert.equal(await h.draw().run({ op }), false);
    assert.deepEqual(h.actions, [{ op }]);
    kept();
    failing = false;
    h.answers.push(true);
    assert.equal(await h.draw().run({ op }), true);
    assert.equal(h.draw().dialog, null);
    assert.equal(h.draw().view.frames.length, 0);
    assert.equal(h.questions.length, 3);
  }
});

test("미적용 변경을 묻는 동안 작업이 바뀌면 다시 실행하지 않는다", async () => {
  const h = harness(), answer = Promise.withResolvers();
  h.draw().setView({ ...project(1), canRedo: true, redoClears: true });
  h.draw().setDialog("resize");
  h.draw().reportDirty({}, true);
  h.api.edit = async (op) => { h.actions.push(op); return project(2, 0); };
  h.answers.push(answer.promise);
  const pending = h.draw().run({ op: "redo" });
  await tick();
  assert.equal(h.questions.length, 1);
  h.api.projectView = async () => project(3);
  await h.draw().load();
  answer.resolve(true);
  assert.equal(await pending, false);
  assert.deepEqual(h.actions, []);
  assert.equal(h.draw().view.revision, 3);
});

test("미적용 변경이 없거나 타임라인이 비지 않는 되돌리기·다시 실행은 묻지 않는다", async () => {
  for (const op of ["undo", "redo"]) {
    for (const dirty of [false, true]) {
      const h = harness();
      // 도구에 입력한 값이 있으면 비지 않는 이동만, 없으면 비는 이동도 바로 한다.
      h.draw().setView({ ...project(1), canUndo: true, canRedo: true, undoClears: !dirty, redoClears: !dirty });
      h.draw().setDialog("resize");
      if (dirty) h.draw().reportDirty({}, true);
      h.api.edit = async () => project(2, dirty ? 2 : 0);
      assert.equal(await h.draw().run({ op }), true);
      assert.deepEqual(h.questions, []);
      assert.equal(h.draw().dialog, dirty ? "resize" : null);
    }
  }
});

test("한 장 저장에 실패해 보관한 원본의 폴더를 안내하면 사라지지 않는 창으로 보여 준다", async () => {
  const h = harness();
  h.draw().setView(project(1));
  h.api.pickSaveFile = async () => ["그림.png", "1", false];
  h.api.saveFrameImage = async () => { throw "복구용 원본을 보관한 폴더 C:\\저장\\.opencam_saving_1_0"; };
  h.api.projectDirty = async () => true;
  await h.draw().saveImage();
  assert.deepEqual(h.steps, ["복구용 원본을 보관한 폴더 C:\\저장\\.opencam_saving_1_0"]);
  assert.equal(h.draw().toast, null);
  assert.equal(h.draw().view.dirty, true);
  assert.equal(h.draw().busy, false);
});
