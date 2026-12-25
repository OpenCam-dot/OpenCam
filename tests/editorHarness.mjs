import { readFileSync } from "node:fs";
import ts from "typescript";
import { blocksProjectChange, createAppendGuard, invalidateAppend } from "../src/appendGuard.ts";
import { appendBlockMessage, appendShortcutAction, isProjectDialog } from "../src/appendLock.ts";
import { classifyOpenPaths } from "../src/dropHandling.ts";
import { range } from "../src/timeline.ts";

const editor = readFileSync(new URL("../src/Editor.tsx", import.meta.url), "utf8");
const dialogs = readFileSync(new URL("../src/dialogs.tsx", import.meta.url), "utf8");
const modal = dialogs.slice(dialogs.indexOf("const modalStack"), dialogs.indexOf("export function Modal(")).replace("export ", "");
const panelNames = editor.slice(editor.indexOf("const PANEL_DIALOGS"), editor.indexOf("type ImportRequest"));
const keyboard = editor.slice(editor.indexOf("const selectFrame ="), editor.indexOf("const scale = cur"));
const body = editor.slice(editor.indexOf("const EMPTY:"), editor.indexOf("const appendPaths ="))
  .replace("export default ", "").replace("import.meta.env.DEV", "true");
const source = ts.createSourceFile("Editor.tsx", editor, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
function handler(name, component) {
  function find(node) {
    if (ts.isJsxAttribute(node) && node.name.getText(source) === name &&
      (!component || node.parent.parent.tagName.getText(source) === component)) return node.initializer.expression.getText(source);
    return ts.forEachChild(node, find);
  }
  return find(source);
}
// 실제 편집 창의 열기·닫기·저장과 두 만들기 버튼을 실행한다. 작업 도중 다시 그려도 ref와 상태는 유지한다.
const { outputText } = ts.transpileModule(`${modal}
${panelNames}
${body}
${keyboard}
  return { load, openPaths, openSave, backToRecorder, fromRecorder, reportDirty, toolDirty, toolApplyRef,
    view, setView, mode, setModeRaw, dialog, setDialog, importReq, busy, busyText, toast, setSettings,
    syncDirty, setSaveUncertain, saveUncertain, cancelImport, exec, shortcut, modalStack, openNewDialog, closeDialog, making,
    loadError, replacePanel, saveImage, frameAction, setSel, sel, current, selectFrame, cancelTool, startDelete, finishDelete,
    settings, readSettings, settingsError, cancelPanel, menu, setMenu, run,
    onMenu: ${handler("onMenu", "FrameStrip")}, exportFrames: ${handler("onExport", "ExportFramesDialog")},
    recover: ${handler("onOpen", "RecoveryList")}, closeSettings: ${handler("onClose", "SettingsDialog")},
    settingsSaving: ${handler("onSaving", "SettingsDialog")}, settingsSaved: ${handler("onSaved", "SettingsDialog")},
    settingsBusy: ${handler("saving", "SettingsDialog")}, settingsHold: ${handler("onHold", "SettingsDialog")}, readsSinceSave,
    panel: { ${["ReduceDialog", "ResizeDialog", "UpscaleDialog", "TransitionDialog", "SummaryDialog"].map((name) => name + ": " + handler("onApply", name)).join(", ")} },
    apply: { ${["CropView", "DrawView", "FilterView", "ZoomView", "InsertView"].map((name) => name + ": " + handler("onApply", name)).join(", ")} },
    manageOpen: ${handler("onEdit", "ManageDialog")}, recentOpen: ${handler("onOpen", "RecentList")},
    video: ${handler("onImport", "VideoImportDialog")}, images: ${handler("onImport", "ImagesImportDialog")},
    newBlank: ${handler("onCreate")}, collage: ${handler("onMake")} };
}`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } });

export function harness() {
  const slots = [], events = {}, actions = [], questions = [], answers = [], steps = [];
  const picked = Promise.withResolvers(), probe = Promise.withResolvers(), files = Promise.withResolvers();
  let index = 0, mount;
  const useRef = (value) => slots[index++] ??= { current: value };
  const api = {
    getSettings: async () => ({ gotoEditAfterRecording: false }), takeStartupNotice: async () => null,
    pickOpenFiles: () => picked.promise, probeVideo: () => probe.promise,
    importFiles: () => { actions.push("열기"); return files.promise; },
    importVideo: () => { actions.push("동영상"); return files.promise; },
    newBlank: () => { actions.push("빈 영상"); return files.promise; },
    makeCollage: () => { actions.push("콜라주"); return files.promise; },
    projectView: async () => ({ revision: 1, frames: [{ delayMs: 50 }], dirty: true }), undoEnabled: async () => true,
    showRecorder: ({ revision }) => { steps.push("녹화"); actions.push("녹화 틀"); return revision + 1; },
    quitApp: () => { steps.push("종료"); actions.push("끝내기"); },
  };
  const scope = {
    api, blocksProjectChange, createAppendGuard, invalidateAppend, appendBlockMessage, appendShortcutAction, isProjectDialog, classifyOpenPaths, range,
    useRef, useMemo: (fn) => fn(), useLayoutEffect: (fn) => fn(),
    useCallback(fn, deps) {
      const slot = useRef({ fn, deps });
      if (deps.some((d, i) => !Object.is(slot.current.deps[i], d))) slot.current = { fn, deps };
      return slot.current.fn;
    },
    useState(value) {
      const ref = useRef(value);
      return [ref.current, (v) => { ref.current = typeof v === "function" ? v(ref.current) : v; }];
    },
    useEffect(fn) {
      if (fn.toString().includes("project-changed")) mount = fn;
      if (!events["close-requested"] && fn.toString().includes("close-requested")) fn();
    },
    listen(name, fn) { events[name] = fn; return Promise.resolve(() => {}); },
    confirmAsk: async (m, button) => { steps.push(button); questions.push(m); return answers.shift() ?? false; },
    alertAsk: async (m) => steps.push(m),
    window: { setTimeout() {} }, frameStarts: () => [0], errText: String, hexToRgb: () => [0, 0, 0],
  };
  const render = new Function(...Object.keys(scope), outputText + "\nreturn Editor;")(...Object.values(scope));
  const draw = () => { index = 0; return render(); };
  return { draw, mount: () => mount(), events, close: () => events["close-requested"](), api, picked, probe, files, actions, questions, answers, steps };
}
