import test from "node:test";
import assert from "node:assert/strict";
import { open } from "./tsx.mjs";
import { harness } from "./editorHarness.mjs";

// 영구 삭제 경고에서 취소하면 Rust가 빈 오류를 돌려준다(lib.rs의 recycle_result).
const cancelled = async () => { throw ""; };
const errText = (e) => (typeof e === "string" ? e : e.message);

test("삭제 도중에는 작업을 바꿀 수 없고 취소하면 실제 편집 상태로 돌아간다", async () => {
  for (const dirty of [false, true]) {
    const h = harness(), check = Promise.withResolvers();
    h.draw().setView({ revision: 1, dirty: false, frames: [{ delayMs: 50 }] });
    h.api.projectDirty = () => check.promise;
    const ed = h.draw();
    ed.startDelete(true);
    assert.equal(h.draw().saveUncertain, true);
    const finished = ed.finishDelete();
    h.answers.push(true, true);
    await h.close();
    await ed.backToRecorder();
    await ed.openPaths(["open.png"]);
    ed.openNewDialog("newBlank");
    assert.deepEqual(h.steps, []);
    assert.equal(h.draw().making, null);
    check.resolve(dirty);
    await finished;
    assert.equal(h.draw().saveUncertain, false);
    await h.close();
    assert.deepEqual(h.steps, dirty ? ["버리고 끝내기", "종료"] : ["종료"]);
  }
});

test("삭제 도중 누를 수 있는 단추가 없어도 Tab은 맨 위 대화상자에 머문다", () => {
  const dialog = open("dialogs.tsx");
  for (const shiftKey of [false, true]) {
    const steps = [];
    const root = { current: { querySelectorAll: () => [], focus: () => steps.push("대화상자") } };
    const handler = dialog.run(dialog.variable("onKey"), {
      id: { current: 2 }, modalStack: [{ id: 1 }, { id: 2 }], root, document: { activeElement: null },
    });
    handler({ key: "Tab", shiftKey, preventDefault: () => steps.push("차단") });
    assert.deepEqual(steps, ["차단", "대화상자"]);
  }
});

test("파일 관리에서 영구 삭제를 취소하면 고른 파일이 남고 오류 글이 없다", async () => {
  const dialog = open("ToolsDialogs.tsx");
  let error = "앞 오류";
  const steps = [];
  const setError = (e) => { error = e; };
  const click = dialog.run(dialog.click("api.deleteFile"), {
    act: dialog.run(dialog.variable("act"), { setError, errText }),
    api: { deleteFile: cancelled }, cur: { name: "a.gif", path: "a.gif", version: "1", inProject: false },
    settings: { deleteToRecycleBin: true }, confirmAsk: async () => true, onDeleteConfirmed() {}, async onDeleteFinished() {},
    setDeleting: (v) => steps.push(v), setSel: () => assert.fail("선택 해제"), reload: () => assert.fail("목록 갱신"),
  });
  await click();
  assert.ok(!error);
  assert.deepEqual(steps, [true, false]);
});

test("저장 완료 창에서 영구 삭제를 취소하면 창과 남은 파일을 그대로 둔다", async () => {
  const dialog = open("SaveDialog.tsx");
  let done = { paths: ["1.png", "2.png"], versions: { "1.png": "a", "2.png": "b" }, size: 9 };
  let error = null;
  const click = dialog.run(dialog.click("api.deleteFile"), {
    api: { deleteFile: (path) => (path === "1.png" ? Promise.resolve() : cancelled()) }, done, errText,
    confirmAsk: async () => true, onDeleteConfirmed() {}, async onDeleteFinished() {}, setDeleting() {},
    onClose: () => assert.fail("저장 창이 닫힘"), setDone: (v) => { done = v; }, setError: (e) => { error = e; },
  });
  await click();
  assert.ok(!error);
  assert.deepEqual(done.paths, ["2.png"]);
});
