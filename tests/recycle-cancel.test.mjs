import test from "node:test";
import assert from "node:assert/strict";
import { open } from "./tsx.mjs";

// 영구 삭제 경고에서 취소하면 Rust가 빈 오류를 돌려준다(lib.rs의 recycle_result).
const cancelled = async () => { throw ""; };
const errText = (e) => (typeof e === "string" ? e : e.message);

test("파일 관리에서 영구 삭제를 취소하면 고른 파일이 남고 오류 글이 없다", async () => {
  const dialog = open("ToolsDialogs.tsx");
  let error = "앞 오류";
  const steps = [];
  const setError = (e) => { error = e; };
  const click = dialog.run(dialog.click("api.deleteFile"), {
    act: dialog.run(dialog.variable("act"), { setError, errText }),
    api: { deleteFile: cancelled }, cur: { name: "a.gif", path: "a.gif", version: "1", inProject: false },
    settings: { deleteToRecycleBin: true }, confirmAsk: async () => true, onDeleteConfirmed() {},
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
    confirmAsk: async () => true, onDeleteConfirmed() {}, setDeleting() {},
    onClose: () => assert.fail("저장 창이 닫힘"), setDone: (v) => { done = v; }, setError: (e) => { error = e; },
  });
  await click();
  assert.ok(!error);
  assert.deepEqual(done.paths, ["2.png"]);
});
