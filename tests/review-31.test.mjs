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
  h.draw().setSettings({ enableUndo: false });
  h.draw().setView(project(1));
  h.api.edit = async (op) => { h.actions.push(op); return project(2, 2); };
  await h.draw().run({ op: "delete", sel: [1] });
  assert.equal(h.questions.length, 0);
  h.answers.push(false, answer.promise);
  await h.draw().run({ op: "delete", sel: [0, 1] });
  assert.match(h.questions[0], /되돌리기가 꺼져/);
  const pending = h.draw().run({ op: "cut", sel: [0, 1] });
  h.api.projectView = async () => project(3);
  await h.draw().load();
  answer.resolve(true);
  await pending;
  assert.equal(h.questions.length, 2);
  assert.deepEqual(h.actions, [{ op: "delete", sel: [1] }]);
  assert.equal(h.draw().view.revision, 3);
});
