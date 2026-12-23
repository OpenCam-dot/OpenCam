import test from "node:test";
import assert from "node:assert/strict";
import * as names from "../src/dropHandling.ts";
import { open } from "./tsx.mjs";

const dialog = open("SaveDialog.tsx");
const FORMAT_EXT = { gif: "gif", webp: "webp", apng: "png", png: "png" };

/** 저장을 누르고 덮어쓰기 확인까지 간 이름을 돌려준다. 확인창에서 취소한다. */
async function checkedName(path, format = "webp") {
  let shown = path;
  let checked;
  const save = dialog.run(dialog.variable("save"), {
    path, format, FORMAT_EXT, extOf: names.extOf, withExt: names.withExt, nextJobId: 1, tooFast: false, fmt: {},
    settings: {}, saveJob: { current: null }, confirmedPath: { current: null }, stopEstimate: async () => {},
    opts: () => ({}), confirmAsk: async () => false, errText: String,
    api: { exportConflicts: async (_options, target) => { checked = target; return { [target]: "있던 파일" }; } },
    setPath: (p) => { shown = p; }, setError: (e) => assert.equal(e, null),
    setEstimate() {}, setSaving() {}, setCopied() {}, setProgress() {},
  });
  await save();
  assert.equal(shown, checked, "화면에 보이는 이름과 확인한 이름이 같아야 한다");
  return checked;
}

test("이름에 든 점 뒤를 지우지 않고 덮어쓰기도 최종 이름으로 확인한다", async () => {
  for (const [typed, saved] of [
    ["C:\\저장\\발표 v1.2", "C:\\저장\\발표 v1.2.webp"],
    ["C:\\저장\\2026.10.29", "C:\\저장\\2026.10.29.webp"],
    ["C:\\v1.2\\발표", "C:\\v1.2\\발표.webp"],
    ["C:\\저장\\발표 v1.2.png", "C:\\저장\\발표 v1.2.webp"],
    ["C:\\저장\\그림.JPG", "C:\\저장\\그림.webp"],
    ["C:\\저장\\그림.WEBP", "C:\\저장\\그림.WEBP"],
  ]) assert.equal(await checkedName(typed), saved);
  assert.equal(await checkedName("C:\\저장\\화면 1.5", "png"), "C:\\저장\\화면 1.5.png");
});

test("형식을 바꿔도 이름에 든 점 뒤를 남긴다", () => {
  let path = "C:\\저장\\발표 v1.2";
  for (const [format, expected] of [["gif", "발표 v1.2.gif"], ["apng", "발표 v1.2.png"], ["webp", "발표 v1.2.webp"]]) {
    dialog.run(dialog.effect("setPath"), {
      format, path, settings: {}, FORMAT_EXT, withExt: names.withExt, defaultQuality: () => 90, setQuality() {},
      setPath: (change) => { path = change(path); },
    })();
    assert.equal(path, `C:\\저장\\${expected}`);
  }
});
