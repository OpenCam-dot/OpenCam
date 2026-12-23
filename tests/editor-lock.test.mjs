import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import ts from "typescript";

// 웹뷰를 띄우지 않고 실제 버튼·단축키와 검사 함수의 연결도 확인한다.
const source = ts.createSourceFile(
  "Editor.tsx", readFileSync(new URL("../src/Editor.tsx", import.meta.url), "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX,
);

function findAll(node, predicate) {
  const found = [];
  function visit(current) {
    if (predicate(current)) found.push(current);
    ts.forEachChild(current, visit);
  }
  visit(node);
  return found;
}

function callback(name) {
  const declarations = findAll(source, (node) => ts.isVariableDeclaration(node) && node.name.getText(source) === name);
  assert.equal(declarations.length, 1, name);
  const call = declarations[0].initializer;
  assert.ok(ts.isCallExpression(call) && call.expression.getText(source) === "useCallback", name);
  return call.arguments[0];
}

function calls(node, name) {
  return findAll(node, (item) => ts.isCallExpression(item) && item.expression.getText(source) === name);
}

test("현재 저장본에 한 장만 남을 때만 알리고 취소하면 저장과 편집 상태를 그대로 둔다", async () => {
  const [action] = findAll(source, (node) => ts.isArrowFunction(node) && ts.isBlock(node.body) &&
    calls(node, "api.pickSaveFile").length > 0 && node.parameters.length === 0);
  const run = new Function("api", "confirmAsk", "syncDirty", "showToast", "setBusy", "setSaveUncertain",
    `const current = 2, settings = {}; return (${action.getText(source)})();`);
  for (const inProject of [true, false]) {
    for (const confirm of [false, true]) {
      const steps = [];
      const chosen = ["선택.webp", "파일 정보", inProject];
      const api = {
        async pickSaveFile() { return chosen; },
        async saveFrameImage(i, p) {
          assert.deepEqual([i, p], [2, chosen]);
          steps.push("저장");
        },
      };
      await run(api, async (message) => {
        assert.match(message, /한 장만/);
        steps.push("질문");
        return confirm;
      }, () => steps.push("상태 확인"), () => {}, () => {}, (v) => v && steps.push("보호"));
      assert.deepEqual(steps, inProject ? (confirm ? ["질문", "보호", "저장", "상태 확인"] : ["질문"]) : ["저장", "상태 확인"]);
    }
  }
});

test("덮어쓴 뒤 새 녹화와 종료 시 버릴지 묻고 전체를 다시 저장하거나 확인을 끄면 묻지 않는다", async () => {
  const value = (name) => findAll(source, (node) =>
    ts.isVariableDeclaration(node) && node.name.getText(source) === name)[0].initializer.getText(source);
  const [close] = calls(source, "listen").filter((node) => node.arguments[0].getText(source) === '"close-requested"');
  const [saved] = findAll(source, (node) => ts.isJsxAttribute(node) && node.name.getText(source) === "onSaveFinished");
  assert.equal(saved.initializer.expression.getText(source), "syncDirty");
  const run = new Function("api", "settings", "confirmAsk", `return (async () => {
    let view = { frames: Array(6), dirty: false }, saveUncertain = false;
    const EMPTY = {}, setView = (v) => { view = typeof v === "function" ? v(view) : v; };
    const setSaveUncertain = (v) => { saveUncertain = v; };
    const blockWhileAppending = () => false, discardToolChanges = async () => true;
    const closingRef = {}, fromRecorder = {}, saveWorkingRef = {}, appendGuard = {};
    const busy = false, blocksProjectChange = () => false, setModeRaw = () => {}, setDialog = () => {};
    const syncDirty = ${value("syncDirty")};
    await syncDirty();
    const askDiscard = ${value("askDiscard")};
    await (${close.arguments[1].getText(source)})();
    await (${callback("backToRecorder").getText(source)})();
  })()`);
  for (const [dirty, disabled] of [[true, false], [false, false], [true, true]]) {
    const steps = [];
    await run({
      projectDirty: async () => dirty, quitApp: () => steps.push("종료"), showRecorder: () => steps.push("녹화"),
    }, { doNotAskDiscardRecording: disabled }, async (_, button) => { steps.push(button); return false; });
    assert.deepEqual(steps, dirty && !disabled ? ["버리고 끝내기", "버리고 돌아가기"] : ["종료", "녹화"]);
  }
});

test("여러 장을 내보낼 때 저장본과 겹치면 한 번만 경고하고 저장 실패 후에도 상태를 확인한다", async () => {
  const [attr] = findAll(source, (node) => ts.isJsxAttribute(node) && node.name.getText(source) === "onExport");
  const run = new Function("api", "confirmAsk", "syncDirty", "alertAsk", "setSaveUncertain", `
    const busy = false, target = [1, 2], setBusy = () => {}, setBusyText = () => {}, errText = String;
    return (${attr.initializer.expression.getText(source)})("폴더", "선택", "png", false);`);
  for (const confirm of [false, true]) {
    const steps = [];
    const api = { async exportFrames(_target, _dir, prefix, _format, conflicts) {
      if (!conflicts) return { prefix, conflicts: { "선택_0002.png": "원본" }, inProject: true };
      steps.push("저장");
      throw "복원 실패";
    } };
    await run(api, async (message) => {
      assert.match(message, /한 장/);
      steps.push("질문");
      return confirm;
    }, () => steps.push("상태 확인"), (e) => steps.push(e), (v) => v && steps.push("보호"));
    assert.deepEqual(steps, confirm ? ["질문", "보호", "저장", "상태 확인", "복원 실패"] : ["질문"]);
  }
});

function savedFileDelete() {
  const dialog = ts.createSourceFile(
    "SaveDialog.tsx", readFileSync(new URL("../src/SaveDialog.tsx", import.meta.url), "utf8"),
    ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX,
  );
  const [remove] = findAll(dialog, (node) => ts.isArrowFunction(node) &&
    findAll(node, (n) => ts.isCallExpression(n) && n.expression.getText(dialog) === "api.deleteFile").length > 0);
  return new Function("api", "done", "confirmAsk", "setDeleting", "onDeleteConfirmed", "onClose", "setDone",
    "setError", "errText", `return (${remove.getText(dialog)})();`);
}

test("첫 파일이 교체·삭제돼도 편집본을 지키고 삭제 요청을 취소한 경우는 그대로 둔다", async () => {
  const run = savedFileDelete();
  for (const confirm of [false, true]) {
    const done = { paths: ["a.gif"], versions: { "a.gif": "원본" } };
    const steps = [];
    const api = { async deleteFile() { steps.push("삭제"); throw "바뀐 파일"; } };
    await run(api, done, async () => confirm, () => {}, () => steps.push("보호"),
      () => assert.fail("저장 창이 닫힘"), () => assert.fail("파일 목록 변경"), (msg) => steps.push(msg), String);
    assert.deepEqual(steps, confirm ? ["보호", "삭제", "바뀐 파일"] : []);
  }
});

test("파일 관리에서 현재 작업의 파일 삭제를 확인해야 편집본을 보호한다", async () => {
  const dialog = ts.createSourceFile(
    "ToolsDialogs.tsx", readFileSync(new URL("../src/ToolsDialogs.tsx", import.meta.url), "utf8"),
    ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX,
  );
  const [remove] = findAll(dialog, (node) => ts.isArrowFunction(node) && ts.isBlock(node.body) &&
    findAll(node, (n) => ts.isCallExpression(n) && n.expression.getText(dialog) === "api.deleteFile").length > 0);
  const run = new Function("api", "cur", "settings", "confirmAsk", "onDeleteConfirmed", "setDeleting", "setSel",
    "reload", `return (${remove.getText(dialog)})();`);
  const [manage] = findAll(source, (node) => ts.isJsxSelfClosingElement(node) && node.tagName.getText(source) === "ManageDialog");
  const guard = manage.attributes.properties.find((attr) => attr.name.getText(source) === "onDeleteConfirmed");
  const confirmDelete = new Function("setSaveUncertain", `return (${guard.initializer.expression.getText(source)})();`);
  for (const inProject of [true, false]) {
    for (const confirm of [true, false]) {
      const cur = { name: "그림.png", path: "그림.png", version: "현재 상태", inProject };
      const steps = [];
      const api = { async deleteFile(path, version) {
        assert.deepEqual([path, version], [cur.path, cur.version]);
        steps.push("삭제");
        throw new Error("잠김");
      } };
      const action = run(api, cur, {}, async () => confirm,
        () => confirmDelete((v) => { assert.equal(v, true); steps.push("보호"); }),
        (v) => steps.push(v), () => assert.fail("선택 해제"), () => assert.fail("목록 갱신"));
      if (confirm) await assert.rejects(action, /잠김/);
      else await action;
      assert.deepEqual(steps, confirm ? [...(inProject ? ["보호"] : []), true, "삭제", false] : []);
    }
  }
});

test("저장한 PNG 일부만 삭제되면 남은 파일 번호와 버리기 확인을 유지한다", async () => {
  const run = savedFileDelete();
  let done = { paths: ["1.png", "2.png", "3.png"], versions: { "1.png": "a", "2.png": "b", "3.png": "c" } };
  const sent = [];
  const api = { async deleteFile(path, version) {
    sent.push([path, version]);
    if (path === "2.png") throw "바뀐 파일";
  } };
  let discarded = false;
  let closed = false;
  const erase = () => run(api, done, async () => true, () => {}, () => { discarded = true; },
    () => { closed = true; }, (v) => { done = v; }, (e) => assert.equal(e, "바뀐 파일"), String);
  await erase();
  assert.equal(discarded, true);
  assert.equal(closed, false);
  assert.deepEqual(done.paths, ["2.png", "3.png"]);
  await erase();
  assert.deepEqual(sent, [["1.png", "a"], ["2.png", "b"], ["2.png", "b"]]);
  const [next] = findAll(source, (node) => ts.isJsxAttribute(node) && node.name.getText(source) === "onNewRecording");
  assert.equal(next.initializer.expression.getText(source), "backToRecorder");
  assert.equal(calls(callback("backToRecorder"), "confirmAsk").length, 1);
});

test("새 녹화·열기·새로 만들기 버튼은 처리 중일 때 모두 비활성화된다", () => {
  const controls = findAll(source, (node) =>
    (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) &&
    ["button", "select"].includes(node.tagName.getText(source)),
  );
  const projectControls = controls.filter((node) => node.attributes.properties.some((attr) =>
    ts.isJsxAttribute(attr) && ["onClick", "onChange"].includes(attr.name.getText(source)) &&
    /\b(backToRecorder|openPaths|openNewDialog)\b/.test(attr.initializer?.getText(source) ?? ""),
  ));
  assert.equal(projectControls.length, 7, "위쪽 세 곳과 빈 화면 네 곳을 모두 확인합니다");
  for (const control of projectControls) {
    const disabled = control.attributes.properties.find((attr) => ts.isJsxAttribute(attr) && attr.name.getText(source) === "disabled");
    assert.ok(disabled && ts.isJsxExpression(disabled.initializer), control.getText(source));
    assert.equal(disabled.initializer.expression.getText(source), "busy");
  }
});

test("새 녹화·열기는 첫 단계부터 잠금을 확인하고 빈 영상·콜라주도 같은 검사에 연결된다", () => {
  for (const name of ["backToRecorder", "openPaths"]) {
    const first = callback(name).body.statements[0];
    assert.ok(ts.isIfStatement(first), name);
    assert.equal(first.expression.getText(source), "blockWhileAppending()");
    assert.ok(ts.isReturnStatement(first.thenStatement), name);
  }
  const first = callback("openNewDialog").body.statements[0];
  assert.ok(ts.isIfStatement(first));
  assert.equal(calls(first.expression, "isProjectDialog").length, 1);
  assert.equal(calls(first.expression, "blockWhileAppending").length, 1);
  assert.ok(ts.isReturnStatement(first.thenStatement));
  const blocker = callback("blockWhileAppending");
  assert.equal(calls(blocker, "appendBlockMessage").length, 1);
  assert.equal(calls(blocker, "showToast")[0].arguments[0].getText(source), "message");
});

test("단축키는 입력 칸을 먼저 제외하고 붙이기 검사를 처리 중 검사보다 먼저 한다", () => {
  const declarations = findAll(source, (node) => ts.isVariableDeclaration(node) &&
    node.name.getText(source) === "onKey" && calls(node, "appendShortcutAction").length > 0);
  assert.equal(declarations.length, 1);
  const statements = declarations[0].initializer.body.statements;
  const inputCheck = statements.findIndex((node) => ts.isIfStatement(node) && node.expression.getText(source).includes('tag === "INPUT"'));
  const appendCheck = statements.findIndex((node) => calls(node, "appendShortcutAction").length > 0);
  const busyCheck = statements.findIndex((node) => ts.isIfStatement(node) && node.expression.getText(source).startsWith("busy ||"));
  assert.ok(inputCheck >= 0 && inputCheck < appendCheck && appendCheck < busyCheck);
  const blocked = statements[appendCheck + 1];
  assert.equal(blocked.expression.getText(source), 'appendAction !== "allow"');
  const notify = blocked.thenStatement.statements[0];
  assert.equal(notify.expression.getText(source), 'appendAction === "notify"');
  assert.equal(calls(notify, "e.preventDefault").length, 1);
  assert.equal(calls(notify, "blockWhileAppending").length, 1);
  assert.ok(ts.isReturnStatement(blocked.thenStatement.statements.at(-1)));
});

test("재생 중 키는 한 번만 등록하고 최신 선택 범위와 현재 장을 쓴다", () => {
  const text = source.getFullText();
  const shortcut = text.slice(text.indexOf("const shortcut = useRef"), text.indexOf("const scale = cur"));
  const { outputText } = ts.transpileModule(shortcut, { compilerOptions: { target: ts.ScriptTarget.ES2022 } });
  const render = new Function("window", "useRef", "useLayoutEffect", "useEffect", "current", "target", "run", `
    const frames = Array(60), appendGuard = {}, appendShortcutAction = () => "allow";
    const busy = false, dialog = null, menu = null, mode = null, isModalOpen = () => false;
    ${outputText}
  `);
  const ref = {}, win = new EventTarget(), commands = [];
  let cleanup, count = 0;
  const effect = (fn, deps) => {
    if (cleanup && deps?.length === 0) return;
    cleanup?.();
    cleanup = fn();
    count++;
  };
  const press = (key, ctrlKey = false) => win.dispatchEvent(Object.assign(new Event("keydown"), { key, ctrlKey }));
  for (let i = 0; i < 60; i++) {
    render(win, () => ref, (fn) => fn(), effect, i, [i, i + 2], (cmd) => commands.push(cmd));
    if (i === 2 || i === 56) {
      press("Delete");
      press("v", true);
    }
  }
  assert.equal(count, 1);
  cleanup();
  press("Delete");
  assert.deepEqual(commands, [
    { op: "delete", sel: [2, 4] }, { op: "paste", at: 3 },
    { op: "delete", sel: [56, 58] }, { op: "paste", at: 57 },
  ]);
});
