// 편집 창: 미리보기 + 프레임 목록 + 편집 도구 + 저장.

import { ComponentType, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, EditOp, errText, formatBytes, formatMs, frameUrl, hexToRgb, OpenTarget, previewMaxW, ProjectView, Settings, VideoInfo } from "./api";
import { blocksProjectChange, createAppendGuard, invalidateAppend } from "./appendGuard";
import { appendBlockMessage, appendShortcutAction, isProjectDialog, runAppend } from "./appendLock";
import { classifyOpenPaths, DropKind, getDropKind, handleFileDrop } from "./dropHandling";
import {
  IconAdjustmentsHorizontal,
  IconArrowBackUp,
  IconArrowForwardUp,
  IconArrowsLeftRight,
  IconArrowsMaximize,
  IconCircleDot,
  IconClipboard,
  IconClock,
  IconCopy,
  IconCrop,
  IconCut,
  IconDeviceFloppy,
  IconDimensions,
  IconFolderOpen,
  IconFolders,
  IconGauge,
  IconHistory,
  IconLayoutGrid,
  IconMinus,
  IconPencil,
  IconPhotoDown,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlayerSkipBack,
  IconPlayerSkipForward,
  IconPlus,
  IconRepeat,
  IconScissors,
  IconSettings,
  IconStack2,
  IconStackPop,
  IconTransitionRight,
  IconTrash,
  IconTrashX,
  IconTypography,
  IconZoomInArea,
} from "@tabler/icons-react";
import {
  isModalOpen,
  Modal,
  CutRangeDialog,
  DelayDialog,
  ReduceDialog,
  ResizeDialog,
  SummaryDialog,
  TransitionDialog,
  UpscaleDialog,
} from "./dialogs";
import SaveDialog from "./SaveDialog";
import SettingsDialog from "./SettingsDialog";
import CropView from "./CropView";
import DrawView from "./DrawView";
import FilterView from "./FilterView";
import InsertView from "./InsertView";
import ZoomView from "./ZoomView";
import RecoveryList from "./RecoveryList";
import RecentList from "./RecentList";
import { ImagesImportDialog, VideoImportDialog } from "./ImportDialogs";
import { CollageDialog, ExportFramesDialog, ManageDialog, NewBlankDialog } from "./ToolsDialogs";
import FrameStrip from "./FrameStrip";
import "./editor.css";
import { alertAsk, AskHost, confirmAsk } from "./ask";
import { SidePanelTarget } from "./SidePanel";
import { ModalInPanel } from "./dialogs";
import { bandSelect, DirtyReport, FrameContext, TimelineContext, TimelineCtx } from "./Panel";
import { Band, frameStarts, range } from "./timeline";
import { checkForUpdate } from "./updater";

type Dialog = null | "reduce" | "resize" | "delay" | "cut" | "save" | "settings" | "transition" | "summary" | "upscale" | "newBlank" | "collage" | "manage" | "exportFrames";
/** 미리보기 자리를 차지하는 도구 화면 */
type Mode = null | "crop" | "filter" | "draw" | "insert" | "zoom";
type Icon = ComponentType<{ size?: number; stroke?: number }>;

/** 왼쪽 도구 목록: [id, 아이콘, 이름, 단축키]. id가 Mode면 도구 화면을, 아니면 대화상자를 연다. */
const RAIL: [Exclude<Mode | Dialog, null>, Icon, string, string][] = [
  ["reduce", IconStackPop, "프레임", "Q"],
  ["crop", IconCrop, "자르기", "C"],
  ["resize", IconDimensions, "크기 · 회전", "R"],
  ["filter", IconAdjustmentsHorizontal, "필터", "F"],
  ["draw", IconPencil, "그리기", "D"],
  ["insert", IconTypography, "텍스트 · 이미지", "B"],
  ["transition", IconTransitionRight, "화면 전환", "T"],
  ["zoom", IconZoomInArea, "줌", ""],
  ["summary", IconLayoutGrid, "영상 요약", "S"],
  ["upscale", IconArrowsMaximize, "고품질 확대", ""],
];
const MODES: string[] = ["crop", "filter", "draw", "insert", "zoom"];
/** 대화상자 대신 오른쪽 패널에 설정을 띄우는 도구 */
const PANEL_DIALOGS: string[] = ["reduce", "resize", "transition", "summary", "upscale"];
/** 열기에서 옵션을 물어봐야 하는 경우 */
type ImportRequest = null | ({ id: number; expected: OpenTarget } & (
  { kind: "video"; path: string; info: VideoInfo } | { kind: "images"; paths: string[] }
));

/** 프레임 작업 (오른쪽 패널 버튼과 썸네일 오른쪽 클릭 메뉴): [값, 이름, 아이콘, 단축키] */
const FRAME_ACTIONS: [string, string, Icon, string][] = [
  ["copy", "복사", IconCopy, "Ctrl+C"],
  ["cut", "잘라내기", IconCut, "Ctrl+X"],
  ["paste", "붙여넣기", IconClipboard, "Ctrl+V"],
  ["saveImage", "이미지로 저장", IconPhotoDown, ""],
];

/** 확대 배율 한계 */
const ZOOM_MIN = 0.05;
const ZOOM_MAX = 8;
// 재생할 때 미리 불러 둘 프레임 수 (프레임 그림을 만드는 스레드가 많아야 4개다)
const PRELOAD_AHEAD = 4;

const EMPTY: ProjectView = { revision: 0, frames: [], canUndo: false, canRedo: false, undoClears: false, redoClears: false, dirty: false, selection: null, message: null, memoryBytes: 0 };

export default function Editor() {
  const [view, setView] = useState<ProjectView>(EMPTY);
  const [settings, setSettings] = useState<Settings | null>(null);
  const settingsRead = useRef(0);
  /**
   * 설정 저장·가져오기를 보낸 뒤 시작한 조회의 결과(시작한 차례). 실패했거나 끝나지 않았거나 다음 조회에 밀렸으면 null.
   * 가져온 값은 응답이 와야 알 수 있어 그때까지만 모은다. 응답을 기다리지 않을 때는 배열이 없다.
   */
  const readsSinceSave = useRef<(Settings | null)[] | null>(null);
  /** 설정 저장·가져오기의 응답을 기다리나. 설정 창이 닫혔다 다시 열려도 앞 요청이 끝나야 다음 요청을 보낸다. */
  const [savingSettings, setSavingSettings] = useState(false);
  const [settingsError, setSettingsError] = useState<string | null>(null);
  /** 떠 있는 설정 창이 저장하거나 가져오는 중인 표시. 파일을 고를 때부터 끝날 때까지 X와 Alt+F4도 막는다. */
  const settingsHolds = useRef(new Set<object>());
  /** 돌려준 함수는 요청이 끝나거나 설정 창이 먼저 닫히면 부른다. 창마다 따로 풀어 다시 연 창의 표시는 남긴다. */
  const holdSettings = () => {
    const hold = {};
    settingsHolds.current.add(hold);
    return () => { settingsHolds.current.delete(hold); };
  };
  const allowRecordedSave = useRef(false);
  const [sel, setSel] = useState<number[]>([]);
  const [anchor, setAnchor] = useState(0);
  const [current, setCurrent] = useState(0);
  const [playing, setPlaying] = useState(false);
  /** 재생을 시작하며 앞의 몇 장을 이미 불러 두었나 */
  // 재생 중 미리 불러 둔 그림 (프레임 번호 → 그림)
  const preloaded = useRef(new Map<number, HTMLImageElement>());
  // 재생 중 앞 프레임이 끝난 시각 (재생 중이 아니면 null)
  const playClock = useRef<number | null>(null);
  const [zoom, setZoom] = useState<number | "fit">("fit");
  const [dialog, setDialog] = useState<Dialog>(null);
  // 만들기 창에서 취소하면 열어 둔 패널과 입력값이 그대로 남아야 한다.
  const [making, setMaking] = useState<"newBlank" | "collage" | null>(null);
  const [mode, setModeRaw] = useState<Mode>(null);
  /** 열린 도구가 알려 준 적용 범위 (썸네일 줄 위 띠) */
  const [band, setBand] = useState<Band | null>(null);
  const [busy, setBusyState] = useState(false);
  // 닫기 요청은 화면이 다시 그려지기 전에도 올 수 있다.
  const busyRef = useRef(false);
  const setBusy = useCallback((value: boolean) => {
    busyRef.current = value;
    setBusyState(value);
  }, []);
  const openId = useRef(0);
  // 새 녹화본을 확인하기 전에는 이전 화면을 근거로 종료하거나 작업을 바꾸지 않는다.
  const loading = useRef(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const deletingRef = useRef(false);
  /** 파일을 고르거나 버릴지 묻는 중인 열기 번호. 새 작업이 오면 번호가 달라져 저절로 풀린다. */
  const pendingOpen = useRef(0);
  const returningRef = useRef(false);
  const importRevision = useRef<number | null>(null);
  const appendGuard = useRef(createAppendGuard());
  const saveWorkingRef = useRef(false);
  const closingRef = useRef(false);
  const [busyText, setBusyText] = useState("처리 중…");
  const [importReq, setImportState] = useState<ImportRequest>(null);
  // 이전 화면의 열기 단추나 이벤트도 옵션 창이 열리는 순간부터 같은 요청을 지킨다.
  const importOptionsOpen = useRef(false);
  const setImportReq = useCallback((request: ImportRequest) => {
    importOptionsOpen.current = request !== null;
    setImportState(request);
  }, []);
  const [toast, setToast] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  // 저장본을 지우거나 덮어쓰는 동안에도 종료 요청에서 편집본을 보호한다.
  const [saveUncertain, setSaveUncertain] = useState(false);
  /** 녹화 틀의 열기·☰ 메뉴·설정에서 넘어왔나. 그랬다면 취소할 때 녹화 틀로 돌아간다. */
  const fromRecorder = useRef(false);
  const [stage, setStage] = useState({ w: 800, h: 500 });
  /** 오른쪽 패널 자리. 도구 화면이 설정 패널을 여기로 옮겨 그린다. */
  const [sideEl, setSideEl] = useState<HTMLElement | null>(null);
  /** 열린 도구 패널 가운데 아직 적용하지 않은 변경이 있는 것들 (패널이 알려 준다) */
  const toolDirty = useRef(new Set<object>());
  const toolApplyRef = useRef<(() => Promise<boolean | void> | void) | null>(null);
  const reportDirty = useCallback((who: object, d: boolean) => {
    if (d) toolDirty.current.add(who);
    else toolDirty.current.delete(who);
  }, []);
  /** 열린 도구에 적용하지 않은 변경이 있으면 버려도 되는지 묻는다 (새로 열기·녹화 틀로 가기·끝내기 전에) */
  const discardToolChanges = useCallback(async () => {
    if (toolDirty.current.size === 0) return true;
    // 다음 확인이나 파일 읽기에서 취소·실패할 수 있다. 실제로 도구를 닫을 때만 표시를 지운다.
    return confirmAsk("열린 도구에 적용하지 않은 변경이 있습니다. 버릴까요?", "버리기");
  }, []);

  const frames = view.frames;
  const expected = { revision: view.revision, dirty: view.dirty || saveUncertain };
  const askDiscard = (frames.length > 0 || view.canUndo) && expected.dirty && !settings?.doNotAskDiscardRecording;
  // 파일 선택이 끝난 뒤에는 열기를 누른 시점의 값으로 판단하지 않는다.
  // untouched: 녹화 틀로 돌아가도 잃을 것이 없다. 비운 타임라인은 Ctrl+Z나 붙여넣기로 되살릴 수 있어 빈 것과 다르다.
  const state = {
    expected, askDiscard, empty: frames.length === 0,
    untouched: frames.length === 0 && !view.canUndo && !view.canRedo && !expected.dirty,
  };
  const latest = useRef(state);
  useLayoutEffect(() => {
    latest.current = state;
    if (dialog || mode || making || importReq || menu || busy) allowRecordedSave.current = false;
  });
  const cur = frames[Math.min(current, frames.length - 1)];
  const startMs = useMemo(() => frameStarts(frames.map((f) => f.delayMs)), [frames]);
  const total = startMs[frames.length] ?? 0;
  const curStart = startMs[Math.min(current, frames.length)] ?? 0;

  const showToast = useCallback((m: string) => {
    setToast(m);
    // 긴 알림(저장한 파일 경로 등)은 읽을 시간을 더 준다
    window.setTimeout(() => setToast((c) => (c === m ? null : c)), Math.max(4000, m.length * 90));
  }, []);

  const blockWhileAppending = useCallback(() => {
    const message = appendBlockMessage(appendGuard.current);
    if (!message) return false;
    showToast(message);
    return true;
  }, [showToast]);

  const openNewDialog = useCallback((d: Dialog) => {
    if (isProjectDialog(d) && blockWhileAppending()) return;
    if (deletingRef.current || busyRef.current) return;
    if (d === "newBlank" || d === "collage") setMaking(d);
    else setDialog(d);
  }, [blockWhileAppending]);

  const resetTools = useCallback(() => {
    fromRecorder.current = false;
    toolDirty.current.clear();
    setImportReq(null);
    setMaking(null);
    setDialog(null);
    setSaveUncertain(false);
    setSel([]);
    // 이전 작업에서 누른 프레임이 새 작업의 Shift 범위 선택 기준으로 남지 않게 한다.
    setAnchor(0);
    setCurrent(0);
    setPlaying(false);
    setModeRaw(null);
  }, [setImportReq]);

  const load = useCallback(async () => {
    const id = ++openId.current;
    allowRecordedSave.current = false;
    loading.current = true;
    setLoadError(null);
    appendGuard.current = invalidateAppend(appendGuard.current);
    fromRecorder.current = false;
    importRevision.current = null;
    setImportReq(null);
    setBusy(true);
    setBusyText("처리 중…");
    try {
      const v = await api.projectView();
      if (id !== openId.current) return false;
      resetTools();
      setView(v);
      loading.current = false;
      allowRecordedSave.current = true;
      setBusy(blocksProjectChange(appendGuard.current));
      return true;
    } catch (e) {
      if (id === openId.current) {
        showToast(errText(e));
        setLoadError(errText(e));
      }
      return false;
    }
  }, [resetTools, setBusy, setImportReq, showToast]);

  const readSettings = useCallback(async () => {
    const read = ++settingsRead.current;
    const reads = readsSinceSave.current;
    const at = reads ? reads.push(null) - 1 : 0;
    setSettingsError(null);
    try {
      const s = await api.getSettings();
      if (read !== settingsRead.current) return null;
      if (reads) reads[at] = s;
      setSettings(s);
      return s;
    } catch (e) {
      if (read === settingsRead.current) {
        setSettingsError(errText(e));
        showToast(`설정을 불러오지 못했습니다. ${errText(e)}`);
      }
      return null;
    }
  }, [showToast]);

  /** 설정 저장·가져오기를 보내기 직전에 부른다. 돌려준 함수는 성공하든 실패하든 끝나면 부른다. */
  const startSettingsSave = () => {
    readsSinceSave.current = [];
    setSavingSettings(true);
    return () => {
      readsSinceSave.current = null;
      setSavingSettings(false);
    };
  };

  /** 설정 창이 저장하거나 가져온 항목을 보이고, 다른 창이 바꾼 항목까지 실제 설정에서 다시 읽는다. */
  const showSaved = (changed: Partial<Settings>) => {
    const reads = readsSinceSave.current ?? [];
    // 응답이 늦는 사이 저장된 뒤의 실제 설정을 이미 읽었으면 그 값이 더 새것이다. 저장한 값을 다시 얹지 않는다.
    // 저장되면 조회가 한 번 시작된다. 결과를 모르거나 저장한 값이 들어 있는 첫 조회를 그 조회로 본다.
    // 그보다 앞서 끝난 조회는 저장되기 전의 값이다. 마지막 조회까지 성공했으면 어느 것이든 저장한 뒤의 값이다.
    const keys = Object.keys(changed) as (keyof Settings)[];
    const own = reads.findIndex((s) => !s || keys.every((k) => JSON.stringify(s[k]) === JSON.stringify(changed[k])));
    const newer = !!reads[reads.length - 1] || (own >= 0 && reads.slice(own).some(Boolean));
    if (!newer) setSettings((cur) => cur && { ...cur, ...changed });
    void readSettings();
  };

  // 설정에서 되돌리기를 끄면 기록이 줄어든다. 프레임·선택·열린 도구는 두고 되돌리기 상태만 맞춘다.
  const syncHistory = useCallback(async () => {
    const id = openId.current;
    const v = await api.projectView().catch(() => null);
    if (!v || id !== openId.current) return;
    const { revision, canUndo, canRedo, undoClears, redoClears, memoryBytes } = v;
    setView((cur) => (cur.revision === revision ? { ...cur, canUndo, canRedo, undoClears, redoClears, memoryBytes } : cur));
  }, []);

  useEffect(() => {
    void readSettings().then((s) => {
      if (s?.checkUpdates && !import.meta.env.DEV) checkForUpdate();
    });
    let loaded = load();
    // 프로그램을 켜면 편집 창이 먼저 뜨므로, 시작할 때 생긴 문제(단축키 등록 실패 등)는 여기서 알린다
    api.takeStartupNotice().then((m) => m && showToast(m));
    const un = [
      listen("project-changed", () => { loaded = load(); }),
      // 설정 저장과 가져오기 모두 이 이벤트로 알린다 (단축키 등록만 실패한 때도)
      // 값은 되돌리기 사용 여부가 바뀌었는지다. 그대로면 모든 프레임 정보를 다시 받지 않는다.
      listen<boolean>("settings-changed", (e) => {
        void readSettings();
        if (e.payload) void syncHistory();
      }),
      listen<string>("notice", (e) => showToast(e.payload)),
      listen("open-settings", () => {
        if (deletingRef.current) return;
        fromRecorder.current = true;
        setDialog("settings");
        // 녹화 창에서 바꾼 값을 앞서 읽지 못했을 수 있다. 설정 창은 고치지 않은 항목을 새 값으로 바꿔 보여 준다.
        void readSettings();
      }),
      listen<Dialog>("open-dialog", (e) => {
        if (blockWhileAppending() || deletingRef.current) return;
        fromRecorder.current = true;
        openNewDialog(e.payload);
      }),
      // 녹화가 끝나면 바로 저장 창 (설정에서 "바로 편집"을 켜면 편집만)
      listen("recorded", async () => {
        const id = openId.current;
        const [ready, s] = await Promise.all([loaded, readSettings()]);
        // 같은 녹화본이라도 이미 편집을 시작했으면 열린 도구와 입력값을 그대로 둔다.
        if (!ready || !s || s.gotoEditAfterRecording || id !== openId.current || !allowRecordedSave.current) return;
        if (busyRef.current || deletingRef.current || closingRef.current || toolDirty.current.size || isModalOpen()) return;
        allowRecordedSave.current = false;
        setDialog((d) => d ?? "save");
      }),
      listen<{ revision: number | null; progress: number; message: string }>("import-progress", (e) => {
        if (e.payload.revision !== importRevision.current) return;
        if (busyRef.current) setBusyText(`${e.payload.message} ${Math.round(e.payload.progress * 100)}%`);
      }),
    ];
    return () => un.forEach((p) => p.then((f) => f()));
  }, [load, readSettings, syncHistory, showToast, blockWhileAppending, openNewDialog]);

  // 미리보기 자리의 크기를 잰다 ("맞춤" 배율의 기준). 자리가 새로 그려져도 다시 붙고,
  // 창이 숨겨지거나 최소화되어 0이 될 때는 무시한다 (그 값이 남으면 맞춤이 5%가 됐다).
  // Ctrl+휠: 마우스가 가리키는 곳을 그대로 두고 확대·축소한다. 휠이 지금 배율을 알아야 해서 ref로 들고 있다.
  const scaleNow = useRef(1);
  const zoomAnchor = useRef<{ x: number; y: number; fx: number; fy: number } | null>(null);
  const stageCleanup = useRef<(() => void) | null>(null);
  const stageEl = useRef<HTMLElement | null>(null);
  const stageRef = useCallback((el: HTMLElement | null) => {
    stageCleanup.current?.();
    stageCleanup.current = null;
    stageEl.current = el;
    if (!el) return;
    const measure = () => {
      if (el.isConnected && el.clientWidth > 0 && el.clientHeight > 0) setStage({ w: el.clientWidth, h: el.clientHeight });
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    // 웹뷰 기본 동작(페이지 확대)을 막아야 해서 passive가 아닌 리스너를 직접 붙인다
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      const content = el.querySelector<HTMLElement>(".ed-canvas, .tool-box, .crop-box");
      if (!content) return;
      e.preventDefault();
      const r = content.getBoundingClientRect();
      zoomAnchor.current = { x: e.clientX, y: e.clientY, fx: (e.clientX - r.left) / r.width, fy: (e.clientY - r.top) / r.height };
      const next = scaleNow.current * (e.deltaY < 0 ? 1.1 : 1 / 1.1);
      setZoom(Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, next)));
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    stageCleanup.current = () => {
      ro.disconnect();
      el.removeEventListener("wheel", onWheel);
    };
  }, []);

  // 저장 중 편집하거나, 실패 뒤 원본을 되돌리지 못할 수 있어 실제 결과를 확인한다.
  const syncDirty = async () => {
    const id = openId.current;
    const dirty = await api.projectDirty().catch(() => true);
    if (id !== openId.current) return;
    setView((v) => ({ ...v, dirty }));
    setSaveUncertain(false);
  };

  const startDelete = (inProject: boolean) => {
    deletingRef.current = true;
    if (inProject) setSaveUncertain(true);
  };

  const finishDelete = async () => {
    try {
      await syncDirty();
    } finally {
      deletingRef.current = false;
    }
  };

  const showRecorder = useCallback(async (target: OpenTarget) => {
    if (returningRef.current || deletingRef.current || loading.current) return;
    returningRef.current = true;
    const id = openId.current;
    const wasBusy = busyRef.current;
    setBusy(true);
    try {
      const revision = await api.showRecorder(target);
      if (id !== openId.current) return;
      ++openId.current;
      importRevision.current = null;
      resetTools();
      setView({ ...EMPTY, revision });
      setBusy(false);
      setBusyText("처리 중…");
    } catch (e) {
      if (id === openId.current) {
        if (!wasBusy) setBusy(false);
        showToast(errText(e));
      }
    } finally {
      returningRef.current = false;
    }
  }, [resetTools, setBusy, showToast]);

  /**
   * 녹화 틀에서 넘어왔다가 아무것도 불러오지 않고 끝냈으면 녹화 틀로 돌아간다.
   * 녹화 틀의 요청이 삭제와 겹쳤을 수 있으므로, 되살릴 작업이 남아 있으면 묻지 않고 버리지 않게 편집 창에 머문다.
   */
  const returnToRecorderIfCancelled = useCallback(() => {
    if (blockWhileAppending() || !fromRecorder.current || !latest.current.untouched) return;
    return showRecorder(latest.current.expected);
  }, [blockWhileAppending, showRecorder]);

  /** 대화상자 닫기. 녹화 틀에서 열었던 경우(프레임 없음)에는 녹화 틀로 돌아간다. */
  const closeDialog = () => {
    if (deletingRef.current) return;
    if (making) setMaking(null);
    else setDialog(null);
    returnToRecorderIfCancelled();
  };

  const leaveTool = async () => {
    if (toolDirty.current.size === 0) return true;
    const id = openId.current;
    if (!(await confirmAsk("적용하지 않은 변경이 있습니다. 버리고 다른 도구로 바꿀까요?", "버리고 바꾸기"))) return false;
    if (id !== openId.current || busyRef.current) return false;
    toolDirty.current.clear();
    return true;
  };

  // 다른 창으로 대체되는 패널만 확인한다. 화면 위에 그대로 남는 그림 도구 등은 닫지 않는다.
  const replacePanel = async (next: "manage" | "cut" | "delay" | "settings" | "exportFrames") => {
    if (busyRef.current || deletingRef.current) return;
    if (next === "exportFrames" && mode && toolDirty.current.size) {
      const id = openId.current;
      if (!(await confirmAsk("아직 적용하지 않은 변경이 있습니다. 변경 전 프레임을 내보낼까요?", "변경 전 상태로 내보내기"))) return;
      if (id !== openId.current || busyRef.current || deletingRef.current) return;
    }
    if (dialog && PANEL_DIALOGS.includes(dialog) && !(await leaveTool())) return;
    setDialog(next);
  };

  /** 열린 도구의 미적용 변경을 묻고 저장 창을 연다 */
  const openSave = async () => {
    if (busyRef.current || deletingRef.current) return;
    const id = openId.current;
    if (toolDirty.current.size > 0) {
      if (toolApplyRef.current) {
        if (!(await confirmAsk("열린 도구의 편집이 아직 적용되지 않았습니다.\n적용한 뒤 저장할까요?", "적용하고 저장"))) return;
        if (id !== openId.current) return;
        // 적용이 실패하면 편집이 남아 있으니 "적용 안 함" 표시를 미리 지우지 않는다 (도구가 닫히면 저절로 지워진다)
        let ok: boolean | void = false;
        try {
          ok = await toolApplyRef.current?.();
        } catch (e) {
          showToast(errText(e));
          return;
        }
        if (ok !== true) return;
      } else {
        if (!(await confirmAsk("열린 도구에 아직 적용하지 않은 변경이 있습니다.\n적용하지 않고 지금 상태로 저장할까요?", "지금 상태로 저장"))) return;
        if (id !== openId.current) return;
        toolDirty.current.clear();
        setModeRaw(null);
      }
    }
    if (id === openId.current) setDialog("save");
  };

  /** 편집 창을 닫고 녹화 틀로 (저장 안 한 내용이 있으면 묻는다) */
  const backToRecorder = useCallback(async () => {
    if (blockWhileAppending()) return;
    const id = openId.current;
    if (busyRef.current || deletingRef.current || !(await discardToolChanges()) || id !== openId.current) return;
    const { askDiscard, expected } = latest.current;
    if (
      askDiscard &&
      !(await confirmAsk("저장하지 않은 내용이 있습니다. 버리고 녹화 화면으로 돌아갈까요?", "버리고 돌아가기"))
    )
      return;
    if (id !== openId.current || busyRef.current || deletingRef.current || blockWhileAppending()) return;
    await showRecorder(expected);
  }, [discardToolChanges, blockWhileAppending, showRecorder]);

  useEffect(() => {
    const un = listen("close-requested", async () => {
      // 설정 창의 요청이 끝나기 전에 닫으면 그사이 고친 값과 결과 안내를 잃는다. 까닭은 설정 창 아래에 보인다.
      if (closingRef.current || loading.current || deletingRef.current || settingsHolds.current.size) return;
      closingRef.current = true;
      try {
        const id = openId.current;
        const returning = fromRecorder.current && latest.current.untouched;
        if (busyRef.current || blocksProjectChange(appendGuard.current) || saveWorkingRef.current) {
          const ok = returning
            ? await confirmAsk("진행 중인 작업이 있습니다. 불러오기를 취소하고 녹화 틀로 돌아갈까요?", "돌아가기")
            : await confirmAsk("진행 중인 작업이 있습니다. 정말 프로그램을 끝낼까요?", "끝내기");
          // 묻는 사이 설정 창의 요청이 시작됐을 수 있다.
          if (!ok || id !== openId.current || settingsHolds.current.size) return;
        }
        if (returning) return await returnToRecorderIfCancelled();
        if (!(await discardToolChanges()) || id !== openId.current) return;
        const { askDiscard, expected } = latest.current;
        if (askDiscard && !(await confirmAsk("저장하지 않은 내용이 있습니다. 버리고 끝낼까요?", "버리고 끝내기"))) return;
        if (id === openId.current && !deletingRef.current && !settingsHolds.current.size) await api.quitApp(expected);
      } catch (e) {
        showToast(errText(e));
      } finally {
        closingRef.current = false;
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, [discardToolChanges, returnToRecorderIfCancelled, showToast]);

  const applyView = useCallback((v: ProjectView) => {
    setView(v);
    const n = v.frames.length;
    if (n > 0) fromRecorder.current = false;
    if (!n) {
      // 설정 창은 프레임과 상관없으므로 고치던 값을 그대로 둔다.
      setDialog((d) => (d === "settings" ? d : null));
      setModeRaw(null);
      setMenu(null);
      setAnchor(0);
      setSel([]);
    } else if (v.selection) setSel(v.selection);
    else setSel((s) => s.filter((i) => i < n));
    setCurrent((c) => Math.min(v.selection?.[0] ?? c, Math.max(0, n - 1)));
    if (v.message) showToast(v.message);
  }, [showToast]);

  /** 편집을 실행하고 결과로 화면을 갱신한다 */
  const exec = useCallback(
    async (task: () => Promise<ProjectView>, opening = false): Promise<boolean> => {
      if (blockWhileAppending() || busyRef.current || returningRef.current || deletingRef.current) return false;
      const id = opening ? ++openId.current : openId.current;
      if (opening) importRevision.current = latest.current.expected.revision;
      setBusy(true);
      setBusyText("처리 중…");
      setPlaying(false);
      try {
        const v = await task();
        if (id !== openId.current || !v) return false;
        if (opening) resetTools();
        applyView(v);
      } catch (e) {
        if (id === openId.current && !returningRef.current && e !== "") showToast(errText(e));
        return false;
      } finally {
        if (id === openId.current) {
          importRevision.current = null;
          setBusy(false);
          setBusyText("처리 중…");
        }
      }
      // 닫기 확인을 띄운 사이 불러오기가 끝났다면 이전 작업에 대한 답은 쓰지 않는다.
      if (opening) ++openId.current;
      return true;
    },
    [showToast, applyView, blockWhileAppending, resetTools, setBusy],
  );

  const run = useCallback(async (op: EditOp) => {
    const removing = op.op === "delete" || op.op === "cut";
    // 타임라인이 비면 열린 도구가 닫힌다. 되돌리기와 다시 실행으로 비는 때도 같다.
    const clears = op.op === "undo" ? view.undoClears : op.op === "redo" ? view.redoClears
      : removing && op.sel.length === frames.length;
    if (!clears || busyRef.current) return exec(() => api.edit(op));
    const id = openId.current;
    const changed = () => id !== openId.current || latest.current.expected.revision !== view.revision;
    // 화면의 설정은 못 읽었거나 늦을 수 있어 실제 편집 상태를 묻는다. 확인하지 못하면(null) 되돌릴 수 없다고 본다.
    let undoable: boolean | null = true;
    if (removing) {
      // 답을 기다리는 동안 새 창에 입력하거나 다른 편집을 시작하면 뒤늦은 삭제가 덮으므로 편집 중처럼 잠근다.
      setBusy(true);
      setPlaying(false);
      undoable = await api.undoEnabled().catch(() => null);
      // 그사이 새 작업을 불러왔다면 지금 잠금은 그 작업의 것이므로 풀지 않는다.
      if (id !== openId.current) return false;
      setBusy(false);
    }
    if (changed() || !(await discardToolChanges())) return false;
    if (!undoable) {
      const reason = undoable === null
        ? "되돌리기를 쓸 수 있는지 확인하지 못했습니다. 전체 삭제를 취소하지 못할 수 있습니다."
        : "되돌리기가 꺼져 있어 전체 삭제를 취소할 수 없습니다.";
      if (changed() || !(await confirmAsk(`${reason} 모두 지울까요?`, "모두 지우기"))) return false;
    }
    if (changed()) return false;
    const request: EditOp = removing && !undoable ? { ...op, permanent: true } : op;
    return exec(() => api.edit(request));
  }, [exec, discardToolChanges, setBusy, frames.length, view.revision, view.undoClears, view.redoClears]);

  // 실패하거나 다른 처리가 먼저 시작됐으면 도구와 입력한 내용을 그대로 둔다.
  const applyTool = async (task: () => Promise<ProjectView>) => {
    const id = openId.current;
    if (!(await exec(task)) || id !== openId.current) return false;
    setModeRaw(null);
    return true;
  };
  const cancelTool = () => {
    if (!busyRef.current) setModeRaw(null);
  };
  const applyPanel = async (op: EditOp) => {
    const id = openId.current;
    if (await exec(() => api.edit(op)) && id === openId.current) {
      setDialog((d) => d === dialog ? null : d);
    }
  };
  const cancelPanel = () => {
    if (!busyRef.current) setDialog(null);
  };

  /** 파일 열기: 동영상이면 구간을, 이미지 여러 장이면 옵션을 묻고, 움직이는 그림 하나면 바로 불러온다 */
  const openPaths = useCallback(
    async (picked?: string[] | null) => {
      if (blockWhileAppending()) return;
      if (busyRef.current || returningRef.current || deletingRef.current || importOptionsOpen.current) return;
      if (pendingOpen.current !== 0 && pendingOpen.current === openId.current) return;
      const id = ++openId.current;
      pendingOpen.current = id;
      try {
        let paths = picked;
        if (!paths) {
          try {
            paths = await api.pickOpenFiles();
          } catch (e) {
            if (id === openId.current && e !== "") showToast(errText(e));
            return;
          }
        }
        if (id !== openId.current || busyRef.current || deletingRef.current || blockWhileAppending()) return;
        if (!paths || paths.length === 0) {
          // 녹화 틀에서 열기를 눌렀다가 취소한 경우
          return returnToRecorderIfCancelled();
        }
        if (!(await discardToolChanges()) || id !== openId.current) return;
        const { askDiscard, expected } = latest.current;
        if (
          askDiscard &&
          !(await confirmAsk("저장하지 않은 내용이 있습니다. 버리고 새 파일을 열까요?", "버리고 열기"))
        )
          return;
        if (id !== openId.current || busyRef.current || deletingRef.current || blockWhileAppending()) return;
        const decision = classifyOpenPaths(paths);
        if (decision.kind === "reject") return showToast(decision.message);
        if (decision.kind === "video") {
          setBusy(true);
          try {
            const info = await api.probeVideo(decision.path);
            if (id === openId.current && !returningRef.current) setImportReq({ id, expected, kind: "video", path: decision.path, info });
          } catch (e) {
            if (id === openId.current && !returningRef.current && e !== "") showToast(errText(e));
          } finally {
            if (id === openId.current) setBusy(false);
          }
        } else if (decision.kind === "import") {
          await exec(() => api.importFiles(expected, decision.paths, 100, "contain"), true);
        } else {
          setImportReq({ id, expected, kind: "images", paths: decision.paths });
        }
      } finally {
        if (pendingOpen.current === id) pendingOpen.current = 0;
      }
    },
    [exec, showToast, blockWhileAppending, discardToolChanges, returnToRecorderIfCancelled, setBusy, setImportReq],
  );

  const cancelImport = () => {
    if (importReq?.id !== openId.current) return;
    ++openId.current;
    setImportReq(null);
    return returnToRecorderIfCancelled();
  };

  /** 끌어 놓은 파일을 편집 중인 프레임 맨 뒤에 붙인다 (파일 이름 순서, 되돌리기 한 번). 못 읽은 파일은 끝나고 한 번에 알린다. */
  const appendPaths = useCallback(
    (paths: string[]) => runAppend(paths, {
      guard: appendGuard,
      blockWhileAppending,
      setBusy,
      setPlaying,
      setBusyText,
      appendFiles: (sorted) => api.appendFiles(sorted),
      projectView: () => api.projectView(),
      applyStaleView: (v) => {
        setView(v);
        const n = v.frames.length;
        setSel((s) => s.filter((i) => i >= 0 && i < n));
        setCurrent((c) => Math.max(0, Math.min(c, n - 1)));
      },
      applyView,
      alert: alertAsk,
      showError: (e) => showToast(errText(e)),
    }),
    [applyView, showToast, blockWhileAppending],
  );

  // 녹화 틀의 열기 버튼
  useEffect(() => {
    const un = listen("open-files", () => {
      if (blockWhileAppending() || deletingRef.current || importOptionsOpen.current) return;
      fromRecorder.current = true;
      openPaths();
    });
    return () => {
      un.then((f) => f());
    };
  }, [openPaths, blockWhileAppending]);

  // 파일 끌어 놓기: 편집 중이면 맨 뒤에 붙이고, 아니면 연다.
  // 처리 중이거나 창·도구 화면이 떠 있으면 단축키처럼 받지 않는다. 한 번만 등록하고 지금 상태는 ref로 본다.
  const [dropHint, setDropHint] = useState<DropKind>(null);
  const drop = useRef<{ kind: () => DropKind; run: (paths: string[]) => void }>({ kind: () => null, run: () => {} });
  drop.current = {
    kind: () => getDropKind({ appending: blocksProjectChange(appendGuard.current), busy, dialog, importReq, menu, mode, isModalOpen, frameCount: frames.length }),
    run: (paths) => (frames.length > 0 ? appendPaths(paths) : openPaths(paths)),
  };
  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      handleFileDrop(e.payload, {
        kind: () => drop.current.kind(),
        setHint: setDropHint,
        run: (paths) => drop.current.run(paths),
        showToast,
      });
    });
    return () => {
      un.then((f) => f());
    };
  }, [showToast]);
  const setMode = (m: Mode) => {
    setPlaying(false);
    setModeRaw((cur) => (cur === m ? null : m));
  };

  // 재생: 프레임마다 자기 시간만큼 보여준다
  useEffect(() => {
    // 한 장뿐이면 재생할 것이 없다 (재생 단추가 "재생 중"으로 남지 않게 끈다)
    if (playing && frames.length < 2) setPlaying(false);
    if (!playing || frames.length < 2) return;
    const f = frames[current];
    // 앞으로 보일 몇 장을 미리 불러 둔다. 그림을 들고 있어야 불러오는 도중에 버려지지 않고, 다 왔는지도 알 수 있다.
    const pre = preloaded.current;
    const want = new Set<number>();
    for (let k = 1; k <= PRELOAD_AHEAD && k < frames.length; k++) want.add(frames[(current + k) % frames.length].id);
    for (const id of [...pre.keys()]) if (!want.has(id)) pre.delete(id);
    for (const id of want) {
      if (pre.has(id)) continue;
      const fr = frames.find((x) => x.id === id);
      const im = new Image();
      im.src = frameUrl(id, false, fr ? previewMaxW(fr.width, scaleNow.current) : undefined);
      pre.set(id, im);
    }
    const next = pre.get(frames[(current + 1) % frames.length].id)!;
    // 이 프레임이 끝날 시각. 앞 프레임이 끝난 시각에서 이어 세야 타이머가 조금씩 늦는 것이 쌓이지 않는다
    // (프레임마다 새로 세면 60FPS 녹화가 실제보다 8%쯤 느리게 재생됐다).
    const now = performance.now();
    const began = playClock.current !== null && now - playClock.current < 100 ? playClock.current : now;
    const end = began + Math.max(10, f?.delayMs ?? 100);
    let left = false;
    const go = () => {
      if (left) return;
      left = true;
      playClock.current = end;
      setCurrent((c) => (c + 1) % frames.length);
    };
    // 다음 그림이 아직 안 왔으면 올 때까지 지금 그림을 보여 준다. 기다리지 않고 넘기면 큰 녹화에서
    // 프레임 번호만 넘어가고 그림은 몇 초씩 멈춰 있었다 (불러오기 전에 다음 그림으로 또 바뀌어 한 장도 못 그림).
    let giveUp = 0;
    const t = window.setTimeout(
      () => {
        if (next.complete) return go();
        next.addEventListener("load", go);
        next.addEventListener("error", go);
        giveUp = window.setTimeout(go, 3000);
      },
      Math.max(0, end - now),
    );
    return () => {
      left = true;
      window.clearTimeout(t);
      window.clearTimeout(giveUp);
      next.removeEventListener("load", go);
      next.removeEventListener("error", go);
    };
  }, [playing, current, frames]);
  useEffect(() => {
    if (playing) return;
    preloaded.current.clear();
    playClock.current = null;
  }, [playing]);

  const selectFrame = useCallback(
    (i: number, e: { ctrlKey: boolean; shiftKey: boolean }) => {
      setPlaying(false);
      setCurrent(i);
      if (e.shiftKey) {
        // 프레임을 지워 수가 줄었으면 기준이 끝을 넘어가 있을 수 있다 (없는 프레임까지 고르지 않게)
        const from = Math.max(0, Math.min(anchor, frames.length - 1));
        const [a, b] = [Math.min(from, i), Math.max(from, i)];
        setSel(range(a, b));
      } else if (e.ctrlKey) {
        setSel((s) => (s.includes(i) ? s.filter((x) => x !== i) : [...s, i].sort((x, y) => x - y)));
        setAnchor(i);
      } else {
        setSel([i]);
        setAnchor(i);
      }
    },
    [anchor, frames.length],
  );

  /** 선택이 없으면 지금 보고 있는 프레임 */
  const target = sel.length > 0 ? sel : frames.length ? [current] : [];

  /** 프레임 작업 (오른쪽 패널 버튼과 썸네일 오른쪽 클릭 메뉴가 함께 쓴다) */
  const frameAction = (v: string) => {
    if (v === "delete") run({ op: "delete", sel: target });
    else if (v === "copy")
      // 편집 안에서 붙여넣을 프레임으로 기억하고, 지금 프레임은 다른 프로그램에 붙여넣게 클립보드에도
      run({ op: "copy", sel: target })
        .then((ok) => {
          if (!ok) return;
          return api.copyFrameImage(current).then(() => showToast(`${target.length}장 복사 (지금 프레임은 클립보드에도 복사되었습니다)`));
        })
        .catch((e) => showToast(errText(e)));
    else if (v === "cut") run({ op: "cut", sel: target });
    else if (v === "paste") run({ op: "paste", at: current + 1 });
    else if (v === "saveImage" && sel.length > 1) void replacePanel("exportFrames");
    else if (v === "saveImage") void saveImage();
  };

  const saveImage = async () => {
    if (busyRef.current || deletingRef.current) return;
    const id = openId.current;
    const revision = view.revision;
    const changed = () => id !== openId.current || latest.current.expected.revision !== revision;
    setBusy(true);
    setPlaying(false);
    try {
      if (toolDirty.current.size && !(await confirmAsk("아직 적용하지 않은 변경이 있습니다. 변경 전 프레임을 저장할까요?", "변경 전 상태로 저장"))) return;
      if (changed()) return;
      const name = `frame_${String(current + 1).padStart(4, "0")}.png`;
      const chosen = await api.pickSaveFile(`${settings?.outputDir ?? ""}\\${name}`, [
        ["PNG", ["png"]],
        ["JPG", ["jpg"]],
        ["WebP", ["webp"]],
        ["BMP", ["bmp"]],
      ]);
      if (!chosen || changed()) return;
      const [, , inProject] = chosen;
      if (inProject) {
        const warning = "현재 작업의 저장본입니다. 덮어쓰면 이 파일에는 움짤 전체 대신 선택한 한 장만 남습니다. 덮어쓸까요?";
        if (!(await confirmAsk(warning, "덮어쓰기")) || changed()) return;
        setSaveUncertain(true);
      }
      await api.saveFrameImage(current, chosen, revision).finally(syncDirty);
      if (!changed()) showToast("이미지로 저장했습니다");
    } catch (e) {
      // 원본을 보관한 폴더를 안내할 수 있으므로 사라지는 알림 대신 창으로 보여 준다.
      if (!changed()) await alertAsk(errText(e));
    } finally {
      if (id === openId.current) setBusy(false);
    }
  };

  // 단축키
  const shortcut = useRef<(e: KeyboardEvent) => void>(() => {});
  useLayoutEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement).tagName;
      const saveKey = (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "s";
      // 재생 위치 막대는 글자를 받지 않는다. 막대를 움직이는 키만 막대에 남기고 나머지는 편집 단축키로 쓴다.
      const scrubKey = !saveKey && tag === "INPUT" && (e.target as HTMLElement).classList.contains("ed-scrub") &&
        !/^(Arrow|Page|Home$|End$)/.test(e.key);
      // 입력칸의 키는 그 칸의 것이지만, 저장(Ctrl+S)은 도구의 굵기·글자 칸에 커서가 있어도 된다
      if (!saveKey && !scrubKey && (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA")) return;
      // 처리 중에는 버튼처럼 단축키도 막는다 (편집이 겹치지 않게)
      const appendAction = appendShortcutAction(appendGuard.current, e);
      if (appendAction !== "allow") {
        if (appendAction === "notify") {
          e.preventDefault();
          blockWhileAppending();
        }
        return;
      }
      const savePanel = saveKey && dialog !== null && PANEL_DIALOGS.includes(dialog);
      if (busy || (dialog && !savePanel) || menu || isModalOpen(savePanel)) return;
      const k = e.key.toLowerCase();
      const ctrl = e.ctrlKey || e.metaKey;
      if (ctrl && !e.altKey && !e.shiftKey && k === "s" && frames.length > 0) {
        e.preventDefault();
        void openSave();
        return;
      }
      if (mode) return; // 도구 화면이 자기 단축키를 처리한다
      // 전체 삭제·잘라내기 직후에는 빈 화면에서도 되돌리거나 다시 붙일 수 있다.
      if (frames.length === 0) {
        if (ctrl && k === "o") openPaths();
        else if (ctrl && view.canRedo && (k === "y" || (e.shiftKey && k === "z"))) run({ op: "redo" });
        else if (ctrl && view.canUndo && k === "z" && !e.shiftKey) run({ op: "undo" });
        else if (ctrl && view.dirty && k === "v") run({ op: "paste", at: 0 });
        else if (!ctrl && !e.altKey && k === "g") openNewDialog("collage");
        else return;
        e.preventDefault();
        return;
      }
      let handled = true;
      if (k === " ") setPlaying((p) => !p);
      else if (k === "delete") run({ op: "delete", sel: target });
      else if (ctrl && k === "a") setSel(frames.map((_, i) => i));
      else if (ctrl && k === "c") frameAction("copy");
      else if (ctrl && e.shiftKey && k === "e") void replacePanel("exportFrames");
      else if (ctrl && k === "x") run({ op: "cut", sel: target });
      else if (ctrl && k === "v") run({ op: "paste", at: current + 1 });
      else if (ctrl && (k === "y" || (e.shiftKey && k === "z"))) run({ op: "redo" });
      else if (ctrl && k === "z") run({ op: "undo" });
      else if (ctrl && k === "o") openPaths();
      else if (e.altKey && k === "arrowleft") run({ op: "move", sel: target, dir: -1 });
      else if (e.altKey && k === "arrowright") run({ op: "move", sel: target, dir: 1 });
      else if (k === "arrowleft" || k === "arrowright") {
        const i = Math.max(0, Math.min(frames.length - 1, current + (k === "arrowleft" ? -1 : 1)));
        selectFrame(i, { ctrlKey: false, shiftKey: e.shiftKey });
      } else if (k === "home") selectFrame(0, { ctrlKey: false, shiftKey: e.shiftKey });
      else if (k === "end") selectFrame(frames.length - 1, { ctrlKey: false, shiftKey: e.shiftKey });
      else if (!ctrl && k === "q") setDialog("reduce");
      else if (!ctrl && k === "c") setMode("crop");
      else if (!ctrl && k === "f") setMode("filter");
      else if (!ctrl && k === "d") setMode("draw");
      else if (!ctrl && k === "b") setMode("insert");
      else if (!ctrl && k === "t") setDialog("transition");
      else if (!ctrl && k === "s") setDialog("summary");
      else if (!ctrl && k === "g") openNewDialog("collage");
      else if (!ctrl && k === "r") setDialog("resize");
      else if (!ctrl && k === "x") setDialog("cut");
      else if (k === "escape") setSel([]);
      else handled = false;
      if (handled) e.preventDefault();
    };
    shortcut.current = onKey;
  });
  useEffect(() => {
    // 재생 중에는 현재 장과 선택 범위만 바뀐다. 창에는 한 번만 등록한다.
    const dispatch = (e: KeyboardEvent) => shortcut.current(e);
    window.addEventListener("keydown", dispatch);
    return () => window.removeEventListener("keydown", dispatch);
  }, []);

  const scale = cur
    ? zoom === "fit"
      ? Math.max(ZOOM_MIN, Math.min(1, (stage.w - 24) / cur.width, (stage.h - 24) / cur.height))
      : zoom
    : 1;
  scaleNow.current = scale;
  // 크기 감시는 화면을 그릴 때만 알려 주므로(숨은 창 등) 화면이 바뀔 때마다·창 크기가 바뀔 때도 직접 잰다.
  // 오른쪽 패널이 열리고 닫혀 자리가 바뀐 경우도 여기서 잡힌다.
  const remeasure = useCallback(() => {
    const el = stageEl.current;
    if (!el || el.clientWidth <= 0 || el.clientHeight <= 0) return;
    setStage((s) => (s.w === el.clientWidth && s.h === el.clientHeight ? s : { w: el.clientWidth, h: el.clientHeight }));
  }, []);
  useEffect(() => {
    window.addEventListener("resize", remeasure);
    document.addEventListener("visibilitychange", remeasure);
    return () => {
      window.removeEventListener("resize", remeasure);
      document.removeEventListener("visibilitychange", remeasure);
    };
  }, [remeasure]);
  // 배율이 바뀐 뒤, Ctrl+휠로 잡아 둔 지점이 다시 마우스 아래에 오도록 스크롤을 옮긴다
  // (그림을 담고 스크롤되는 칸은 그림 바로 바깥: 편집 화면은 미리보기 자리, 도구 화면은 도구 칸)
  useLayoutEffect(() => {
    const a = zoomAnchor.current;
    zoomAnchor.current = null;
    const content = stageEl.current?.querySelector<HTMLElement>(".ed-canvas, .tool-box, .crop-box");
    const area = content?.parentElement;
    if (!a || !content || !area) return;
    const r = content.getBoundingClientRect();
    area.scrollLeft += r.left + a.fx * r.width - a.x;
    area.scrollTop += r.top + a.fy * r.height - a.y;
  }, [scale]);


  const empty = frames.length === 0;

  /** 왼쪽 도구 목록 항목 열기 (같은 것을 다시 누르면 닫힌다) */
  const openTool = async (id: Exclude<Mode | Dialog, null>) => {
    if (!(await leaveTool())) return;
    if (MODES.includes(id)) {
      setDialog(null);
      setMode(id as Mode);
    } else {
      setModeRaw(null);
      setDialog((d) => (d === id ? null : (id as Dialog)));
    }
  };
  const activeTool: string | null = mode ?? dialog;
  const needsSettings = !settings && dialog !== null && ["save", "manage", "settings", "exportFrames", "reduce"].includes(dialog);
  const modalOpen = !!importReq || !!making || loadError !== null || needsSettings || (dialog !== null && !PANEL_DIALOGS.includes(dialog));
  /** 오른쪽 패널은 왼쪽 도구를 골랐을 때만 (그 도구의 세부 설정) */
  const showSide = !empty && (mode !== null || (dialog !== null && PANEL_DIALOGS.includes(dialog)));
  useLayoutEffect(remeasure, [showSide, empty, mode]);
  const thumbSize: Settings["thumbSize"] =
    settings?.thumbSize === "small" || settings?.thumbSize === "large" ? settings.thumbSize : "medium";
  const changeThumbSize = (sz: Settings["thumbSize"]) => {
    if (!settings || settings.thumbSize === sz) return;
    setSettings({ ...settings, thumbSize: sz });
    api.updateSettings({ thumbSize: sz }).catch((e) => showToast(errText(e)));
  };
  const frameCtx = useMemo(() => ({ current, total: frames.length, sel }), [current, frames.length, sel]);
  const timelineCtx = useMemo<TimelineCtx>(
    () => ({
      delays: frames.map((f) => f.delayMs),
      setBand,
      selectRange: (a, b) => {
        setSel(range(a, b));
        setAnchor(a);
      },
      setCurrent: (i) => {
        setPlaying(false);
        setCurrent(i);
      },
    }),
    [frames],
  );

  return (
    <SidePanelTarget.Provider value={sideEl}>
    <FrameContext.Provider value={frameCtx}>
    <TimelineContext.Provider value={timelineCtx}>
    <DirtyReport.Provider value={reportDirty}>
    <div className="ed" onPointerDownCapture={() => { allowRecordedSave.current = false; }}
      onKeyDownCapture={() => { allowRecordedSave.current = false; }}>
      <AskHost />
      {dropHint && (
        <div className="ed-drop">
          <span>{dropHint === "append" ? "놓으면 맨 뒤에 추가" : "놓으면 열기"}</span>
        </div>
      )}
      <header className="ed-top" inert={modalOpen}>
        <button className="rec" disabled={busy} onClick={backToRecorder} title="녹화 틀을 띄워 새로 녹화">
          <IconCircleDot size={18} />새 녹화
        </button>
        <button disabled={busy} onClick={() => openPaths()} title="GIF·WebP·APNG·동영상·이미지 열기 (Ctrl+O). 편집 중에 파일을 끌어 놓으면 맨 뒤에 붙습니다.">
          <IconFolderOpen size={18} />열기
        </button>
        <select
          disabled={busy}
          value=""
          onChange={(e) => {
            const v = e.target.value as Dialog;
            if (v) openNewDialog(v);
          }}
          title="새로 만들기"
        >
          <option value="">새로 만들기</option>
          <option value="newBlank">빈 이미지/영상…</option>
          <option value="collage">콜라주… (G)</option>
        </select>
        <button className="ghost" disabled={busy} onClick={() => void replacePanel("manage")} title="저장 폴더의 파일 관리">
          <IconFolders size={18} />
          <span className="lbl-wide">파일 관리</span>
        </button>
        <span className="sep" />
        <button className="ghost icon" disabled={!view.canUndo || busy || mode !== null} onClick={() => run({ op: "undo" })} title="되돌리기 (Ctrl+Z)">
          <IconArrowBackUp size={18} />
        </button>
        <button className="ghost icon" disabled={!view.canRedo || busy || mode !== null} onClick={() => run({ op: "redo" })} title="다시 실행 (Ctrl+Y)">
          <IconArrowForwardUp size={18} />
        </button>
        <button
          className="ghost icon"
          disabled={empty || busy || mode !== null}
          onClick={async () => (await confirmAsk("처음 상태로 되돌릴까요?")) && run({ op: "restoreInitial" })}
          title="처음 상태로"
        >
          <IconHistory size={18} />
        </button>
        <span className="sep" />
        {FRAME_ACTIONS.map(([v, label, Icon, key]) => (
          <button
            key={v}
            className="ghost"
            disabled={(empty && !(v === "paste" && view.dirty)) || busy || mode !== null}
            onClick={() => frameAction(v)}
            title={v === "saveImage" && sel.length > 1 ? "선택한 프레임을 이미지로 내보내기 (Ctrl+Shift+E)" : key ? `${label} (${key})` : label}
          >
            <Icon size={18} />
            <span className="lbl">{label}</span>
          </button>
        ))}
        <span className="grow" />
        <button className="primary" disabled={empty || busy} onClick={() => void openSave()} title="저장 (Ctrl+S)">
          <IconDeviceFloppy size={18} />저장
        </button>
      </header>

      <div className={`ed-body ${showSide ? "" : "no-side"}`} inert={busy || modalOpen}>
        <nav className="ed-rail">
          {RAIL.map(([id, Icon, label, key]) => (
            <button
              key={id}
              className={activeTool === id ? "on" : ""}
              disabled={empty || busy}
              onClick={() => openTool(id)}
              title={key ? `${label} (${key})` : label}
            >
              <Icon size={20} />
              <span>{label}</span>
              {key && <kbd>{key}</kbd>}
            </button>
          ))}
          <span className="grow" />
          <button
            className={dialog === "settings" ? "on" : ""}
            onClick={() => void replacePanel("settings")}
            title="설정"
          >
            <IconSettings size={20} />
            <span>설정</span>
          </button>
        </nav>

        <section className="ed-center">
          {!empty && cur && (
            <div className="ed-info">
              <b>
                {cur.width} × {cur.height}
              </b>
              <span>·</span>
              <span>{frames.length} 프레임</span>
              <span>·</span>
              <span>{formatMs(total)}</span>
              <span>·</span>
              <span title="편집에 쓰는 메모리 (되돌리기·다시 실행 기록 포함)">메모리 {formatBytes(view.memoryBytes)}</span>
            </div>
          )}
          <main className="ed-stage" ref={stageRef}>
            {empty ? (
              <div className="ed-empty">
                <p>{view.canUndo ? "타임라인을 비웠습니다. Ctrl+Z로 되돌릴 수 있습니다." : "녹화하거나 파일을 열어 시작하세요."}</p>
                <div className="row" style={{ justifyContent: "center" }}>
                  <button className="primary" disabled={busy} onClick={backToRecorder} title="녹화 틀을 띄워 녹화할 곳을 정합니다">
                    <IconCircleDot size={18} />녹화
                  </button>
                  <button disabled={busy} onClick={() => openPaths()}>
                    <IconFolderOpen size={18} />파일 열기
                  </button>
                  <button disabled={busy} onClick={() => openNewDialog("newBlank")}>빈 영상 만들기</button>
                  <button disabled={busy} onClick={() => openNewDialog("collage")}>콜라주</button>
                  <button onClick={() => void replacePanel("manage")}>
                    <IconFolders size={18} />파일 관리
                  </button>
                </div>
                <p className="hint">GIF·WebP·APNG·동영상·이미지 파일을 여기로 끌어 놓아도 됩니다.</p>
                <RecoveryList busy={busy} onOpen={async (id) => {
                  const request = openId.current;
                  if (askDiscard && !(await confirmAsk("삭제 전 편집 내용을 버리고 다른 작업을 복구할까요?", "버리고 복구"))) return;
                  if (request === openId.current && latest.current.empty && latest.current.expected.revision === view.revision)
                    await exec(() => api.recoveryOpen(id), true);
                }} onError={showToast} />
                <RecentList busy={busy} onOpen={(path) => void openPaths([path])} />
              </div>
            ) : mode === "crop" && cur ? (
              <CropView
                frame={cur}
                scale={scale}
                applyRef={toolApplyRef}
                onCancel={cancelTool}
                onApply={(r) => applyTool(() => api.edit({ op: "crop", ...r }))}
                onError={showToast}
              />
            ) : mode === "filter" && cur ? (
              <FilterView
                frame={cur}
                scale={scale}
                applyRef={toolApplyRef}
                onCancel={cancelTool}
                onApply={(filters, target) => applyTool(() => api.edit({ op: "filters", sel: target, filters }))}
                onError={showToast}
              />
            ) : mode === "draw" && cur ? (
              <DrawView
                frame={cur}
                scale={scale}
                applyRef={toolApplyRef}
                onCancel={cancelTool}
                onApply={(rgba, w, h, target) =>
                  applyTool(() =>
                    api.applyOverlay(rgba, { sel: target, w, h, x: 0, y: 0, animIn: "none", animOut: "none", inMs: 0, outMs: 0, kind: "draw" }),
                  )
                }
              />
            ) : mode === "zoom" && cur ? (
              <ZoomView
                frame={cur}
                index={current}
                remainMs={total - curStart}
                scale={scale}
                applyRef={toolApplyRef}
                onCancel={cancelTool}
                onApply={(zoom) => applyTool(() => api.edit({ op: "zoom", start: current, zoom }))}
                onError={showToast}
              />
            ) : mode === "insert" && cur ? (
              <InsertView
                frame={cur}
                scale={scale}
                applyRef={toolApplyRef}
                onCancel={cancelTool}
                onApply={(chunks, target) =>
                  applyTool(() => api.applyOverlays(chunks.map((c) => ({ rgba: c.rgba, meta: { ...c.meta, sel: target } }))))
                }
                onError={showToast}
              />
            ) : (
              cur && (
                <div className="ed-canvas" style={{ width: cur.width * scale, height: cur.height * scale }}>
                  <img
                    src={frameUrl(cur.id, false, previewMaxW(cur.width, scale))}
                    width={cur.width * scale}
                    height={cur.height * scale}
                    style={{ imageRendering: scale >= 2 ? "pixelated" : "auto" }}
                    draggable={false}
                  />
                </div>
              )
            )}
            {busy && <div className="ed-busy">{busyText}</div>}
            {toast && <div className="ed-toast">{toast}</div>}
          </main>

          {!empty && cur && (
            <div className="ed-transport">
              <button
                className="ghost icon"
                onClick={() => {
                  setPlaying(false);
                  setCurrent((c) => Math.max(0, c - 1));
                }}
                title="이전 프레임 (←)"
              >
                <IconPlayerSkipBack size={18} />
              </button>
              <button className="ghost icon" onClick={() => setPlaying((p) => !p)} title="재생/정지 (Space)">
                {playing ? <IconPlayerPause size={18} /> : <IconPlayerPlay size={18} />}
              </button>
              <button
                className="ghost icon"
                onClick={() => {
                  setPlaying(false);
                  setCurrent((c) => Math.min(frames.length - 1, c + 1));
                }}
                title="다음 프레임 (→)"
              >
                <IconPlayerSkipForward size={18} />
              </button>
              <span className="ed-time">
                {formatMs(curStart)} <span>/ {formatMs(total)}</span>
              </span>
              <input
                type="range"
                className="ed-scrub"
                min={0}
                max={Math.max(0, frames.length - 1)}
                value={current}
                onChange={(e) => {
                  setPlaying(false);
                  setCurrent(Number(e.target.value));
                }}
                aria-label="재생 위치"
              />
              <span className="ed-pos">
                {current + 1} / {frames.length}
              </span>
              <button className="ghost icon" onClick={() => setZoom((z) => Math.max(ZOOM_MIN, (z === "fit" ? scale : z) / 1.25))} title="축소 (Ctrl+휠)">
                <IconMinus size={18} />
              </button>
              <button onClick={() => setZoom((z) => (z === "fit" ? 1 : "fit"))} title="화면에 맞춤 ↔ 100% (Ctrl+휠로 확대·축소)" className="zoom">
                {zoom === "fit" ? `맞춤 ${Math.round(scale * 100)}%` : `${Math.round(scale * 100)}%`}
              </button>
              <button className="ghost icon" onClick={() => setZoom((z) => Math.min(ZOOM_MAX, (z === "fit" ? scale : z) * 1.25))} title="확대 (Ctrl+휠)">
                <IconPlus size={18} />
              </button>
            </div>
          )}

          {!empty && (
            <FrameStrip
              frames={frames}
              current={current}
              sel={sel}
              onSelect={selectFrame}
              threeDigit={settings?.frameTime3digit ?? false}
              size={thumbSize}
              band={band}
              onSeek={(i) => timelineCtx.setCurrent(i)}
              // 효과 기록 띠를 누르면 그 구간을 고른다 (같은 구간에 다른 효과를 입히기 쉽게)
              onPickRange={(a, b) => bandSelect(timelineCtx, a, b, "start", true)}
              onMenu={(i, x, y) => {
                // Ctrl로 선택을 해제하면 선택한 한 장과 미리 보는 장이 다를 수 있다.
                if (sel.length <= 1 || !sel.includes(i)) selectFrame(i, { ctrlKey: false, shiftKey: false });
                else setPlaying(false);
                setMenu({ x, y });
              }}
            />
          )}

          {!empty && (
            <div className="ed-ops">
              <button className="ghost" disabled={busy || mode !== null} onClick={() => run({ op: "delete", sel: target })} title="삭제 (Delete)">
                <IconTrash size={18} /><span className="lbl">삭제</span>
              </button>
              <button className="ghost" disabled={busy || mode !== null || sel.length === 0} onClick={() => run({ op: "deleteUnselected", sel })} title="선택하지 않은 프레임 삭제">
                <IconTrashX size={18} /><span className="lbl">선택 외 삭제</span>
              </button>
              <button className="ghost" disabled={busy || mode !== null} onClick={() => void replacePanel("cut")} title="구간만 남기기 (X)">
                <IconScissors size={18} /><span className="lbl">구간 잘라내기</span>
              </button>
              <button className="ghost" disabled={busy || mode !== null} onClick={() => void replacePanel("delay")} title="프레임 시간 설정">
                <IconClock size={18} /><span className="lbl">시간</span>
              </button>
              <span className="ed-speed" title="모든(선택) 프레임 속도">
                <IconGauge size={18} /><span className="lbl">속도</span>
                <button className="ghost icon" disabled={busy || mode !== null} onClick={() => run({ op: "scaleSpeed", sel, factor: 1.1 })} title="10% 느리게">
                  <IconMinus size={16} />
                </button>
                <button className="ghost icon" disabled={busy || mode !== null} onClick={() => run({ op: "scaleSpeed", sel, factor: 1 / 1.1 })} title="10% 빠르게">
                  <IconPlus size={16} />
                </button>
              </span>
              <button className="ghost" disabled={busy || mode !== null} onClick={() => run({ op: "reverse", sel })} title="선택 구간(없으면 전체)을 거꾸로">
                <IconArrowsLeftRight size={18} /><span className="lbl">역재생</span>
              </button>
              <button className="ghost" disabled={busy || mode !== null} onClick={() => run({ op: "yoyo", sel })} title="역재생 프레임을 뒤에 붙이기">
                <IconRepeat size={18} /><span className="lbl">왕복</span>
              </button>
              <button className="ghost" disabled={busy || mode !== null || sel.length < 2} onClick={() => run({ op: "merge", sel })} title="선택 프레임을 하나로">
                <IconStack2 size={18} /><span className="lbl">합치기</span>
              </button>
              <span className="grow" />
              <span className="ed-thumb-size" title="프레임 썸네일 크기">
                {(["small", "medium", "large"] as const).map((sz, idx) => (
                  <button
                    key={sz}
                    className={thumbSize === sz ? "on" : "ghost"}
                    disabled={busy}
                    onClick={() => changeThumbSize(sz)}
                    title={`썸네일 크기: ${["작게", "보통", "크게"][idx]}`}
                  >
                    {["소", "중", "대"][idx]}
                  </button>
                ))}
              </span>
              <span className={`ed-count ${sel.length ? "on" : ""}`}>{sel.length ? `${sel.length}장 선택` : "선택 없음"}</span>
            </div>
          )}
        </section>

        {showSide && <aside className="ed-side" ref={setSideEl} />}
      </div>

      {menu && (
        <FrameMenu
          x={menu.x}
          y={menu.y}
          busy={busy}
          onClose={() => setMenu(null)}
          onPick={(v) => {
            setMenu(null);
            frameAction(v);
          }}
        />
      )}

      {needsSettings && loadError === null && (
        <Modal title={settingsError === null ? "설정을 불러오는 중입니다" : "설정을 불러오지 못했습니다"}
          onClose={closeDialog} onOk={() => void readSettings()} okText="다시 불러오기" okDisabled={settingsError === null}>
          <p>{settingsError ?? "잠시 기다리거나 취소하고 편집을 계속할 수 있습니다."}</p>
        </Modal>
      )}
      {dialog === "reduce" && settings && (
        <ModalInPanel.Provider value={true}>
          <ReduceDialog
            settings={settings}
            selCount={sel.length}
            total={frames.length}
            onClose={cancelPanel}
            onApply={(op) => {
              // 2장 이상 골랐을 때만 그 안에서 (패널 안내와 같게)
              return applyPanel({ ...op, sel: sel.length > 1 ? sel : [] } as EditOp);
            }}
          />
        </ModalInPanel.Provider>
      )}
      {dialog === "resize" && cur && (
        <ModalInPanel.Provider value={true}>
          <ResizeDialog
            width={cur.width}
            height={cur.height}
            onClose={cancelPanel}
            onApply={applyPanel}
          />
        </ModalInPanel.Provider>
      )}
      {dialog === "delay" && cur && (
        <DelayDialog
          initial={cur.delayMs}
          selCount={sel.length}
          onClose={() => setDialog(null)}
          onApply={(ms) => {
            setDialog(null);
            run({ op: "setDelay", sel, ms });
          }}
        />
      )}
      {dialog === "cut" && (
        <CutRangeDialog
          count={frames.length}
          begin={sel.length ? sel[0] : 0}
          end={sel.length ? sel[sel.length - 1] : frames.length - 1}
          onClose={() => setDialog(null)}
          onApply={(begin, end) => {
            setDialog(null);
            run({ op: "cutRange", begin, end });
          }}
        />
      )}
      {dialog === "save" && settings && (
        <SaveDialog
          settings={settings}
          frames={frames}
          onClose={() => setDialog(null)}
          onSavingChange={(v) => {
            saveWorkingRef.current = v;
          }}
          onSaveFinished={syncDirty}
          onDeleteConfirmed={startDelete}
          onDeleteFinished={finishDelete}
          onNewRecording={backToRecorder}
        />
      )}
      {dialog === "upscale" && cur && (
        <ModalInPanel.Provider value={true}>
          <UpscaleDialog
            width={cur.width}
            height={cur.height}
            onClose={cancelPanel}
            onApply={(factor) => applyPanel({ op: "upscale", factor })}
          />
        </ModalInPanel.Provider>
      )}
      {dialog === "transition" && (
        <ModalInPanel.Provider value={true}>
          <TransitionDialog
            selCount={sel.length}
            onClose={cancelPanel}
            onApply={(kind, ms) => applyPanel({ op: "transition", sel: sel.length > 1 ? sel : [], kind, ms })}
          />
        </ModalInPanel.Provider>
      )}
      {importReq?.kind === "video" && (
        <VideoImportDialog
          path={importReq.path}
          info={importReq.info}
          defaultFps={settings?.fps ?? 15}
          onClose={cancelImport}
          onImport={(start, end, fps, w, h) => {
            if (importReq.id !== openId.current || blockWhileAppending()) return;
            const { expected, path } = importReq;
            setImportReq(null);
            return exec(() => api.importVideo(expected, path, start, end, fps, w, h), true);
          }}
        />
      )}
      {importReq?.kind === "images" && (
        <ImagesImportDialog
          paths={importReq.paths}
          onClose={cancelImport}
          onImport={(ms, fit) => {
            if (importReq.id !== openId.current || blockWhileAppending()) return;
            const { expected, paths } = importReq;
            setImportReq(null);
            return exec(() => api.importFiles(expected, paths, ms, fit), true);
          }}
        />
      )}
      {making === "newBlank" && (
        <NewBlankDialog
          defaultFps={settings?.fps ?? 15}
          onClose={closeDialog}
          onCreate={async (w, h, fps, sec, color, transparent) => {
            if (blockWhileAppending()) return;
            const id = openId.current;
            if (!(await discardToolChanges()) || id !== openId.current) return;
            if (askDiscard && !(await confirmAsk("저장하지 않은 내용이 있습니다. 버리고 새로 만들까요?", "버리고 만들기")))
              return;
            if (id !== openId.current || blockWhileAppending()) return;
            setMaking(null);
            await exec(() => api.newBlank(expected, w, h, fps, sec, hexToRgb(color), transparent), true);
          }}
        />
      )}
      {making === "collage" && (
        <CollageDialog
          current={cur ? { width: cur.width, height: cur.height, count: frames.length } : null}
          onClose={closeDialog}
          onError={showToast}
          onMake={async (paths, useCurrent, bg, o) => {
            if (blockWhileAppending()) return;
            const id = openId.current;
            if (!(await discardToolChanges()) || id !== openId.current) return;
            if (
              askDiscard &&
              !useCurrent &&
              !(await confirmAsk("저장하지 않은 내용이 있습니다. 버리고 콜라주를 만들까요?", "버리고 만들기"))
            )
              return;
            if (id !== openId.current || blockWhileAppending()) return;
            setMaking(null);
            await exec(() => api.makeCollage(expected, paths, useCurrent, bg, o), true);
          }}
        />
      )}
      {dialog === "manage" && settings && (
        <ManageDialog
          settings={settings}
          onClose={closeDialog}
          onRenameFailed={syncDirty}
          onDeleteConfirmed={startDelete}
          onDeleteFinished={finishDelete}
          onEdit={(path) => {
            if (blockWhileAppending()) return;
            // 다른 작업(저장·편집)이 도는 중에 새 파일을 열면 두 작업이 겹친다
            if (busy) return showToast("하던 작업이 끝난 뒤에 다시 해 주세요");
            setDialog(null);
            openPaths([path]);
          }}
        />
      )}
      {dialog === "exportFrames" && settings && (
        <ExportFramesDialog
          count={target.length}
          busy={busy}
          settings={settings}
          onClose={() => setDialog(null)}
          onExport={async (dir, prefix, format, openAfter) => {
            if (busyRef.current || deletingRef.current) return;
            const id = openId.current;
            const revision = view.revision;
            setBusy(true);
            setBusyText("이미지 내보내는 중…");
            try {
              let n = await api.exportFrames(target, dir, prefix, format, revision);
              if (id !== openId.current) return;
              if (typeof n !== "number") {
                const count = Object.keys(n.conflicts).length;
                const warning = n.inProject ? " 현재 작업의 저장본도 포함돼 있습니다. 덮어쓴 파일에는 각각 한 장만 남습니다." : "";
                if (!(await confirmAsk(`같은 이름의 파일이 ${count}개 있습니다.${warning} 덮어쓸까요?`, "덮어쓰기"))) return;
                if (id !== openId.current) return;
                if (n.inProject) setSaveUncertain(true);
                n = await api.exportFrames(target, dir, n.prefix, format, revision, n.conflicts);
              }
              if (id !== openId.current || typeof n !== "number") return;
              await syncDirty();
              if (id !== openId.current) return;
              setDialog(null);
              showToast(`${n}장을 내보냈습니다`);
              if (openAfter) await api.revealFile(dir);
            } catch (e) {
              // 같은 이름이 없으면 첫 요청에서 곧바로 쓴다. 이동 후 확인이 실패해도 보호 상태를 다시 읽는다.
              if (id === openId.current) await syncDirty();
              // 원본을 복원할 수 없을 때 안내하는 폴더를 읽고 복사할 수 있게 한다.
              if (id === openId.current) await alertAsk(errText(e));
            } finally {
              if (id === openId.current) {
                setBusy(false);
                setBusyText("처리 중…");
              }
            }
          }}
        />
      )}
      {dialog === "summary" && (
        <ModalInPanel.Provider value={true}>
          <SummaryDialog
            count={frames.length}
            totalMs={total}
            onClose={cancelPanel}
            onApply={(options) => applyPanel({ op: "summarize", options })}
          />
        </ModalInPanel.Provider>
      )}
      {loadError !== null && (
        <Modal title="작업을 불러오지 못했습니다" cancelOnly hideCancel onClose={() => {}} onOk={() => void load()} okText="다시 불러오기">
          <p>{loadError}</p>
          <p>작업을 보호하기 위해 편집과 종료를 잠시 중단했습니다.</p>
        </Modal>
      )}
      {dialog === "settings" && settings && (
        <SettingsDialog
          settings={settings}
          onClose={() => {
            setDialog(null);
            returnToRecorderIfCancelled();
          }}
          onHold={holdSettings}
          saving={savingSettings}
          onSaving={startSettingsSave}
          onSaved={showSaved}
        />
      )}
    </div>
    </DirtyReport.Provider>
    </TimelineContext.Provider>
    </FrameContext.Provider>
    </SidePanelTarget.Provider>
  );
}

/** 썸네일 오른쪽 클릭 메뉴. 목록이 화면 아래에 있으니 커서 위쪽으로 펼친다. */
function FrameMenu({ x, y, busy, onPick, onClose }: { x: number; y: number; busy: boolean; onPick: (v: string) => void; onClose: () => void }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        // 먼저 받아 멈춘다: 열린 도구 화면까지 Esc로 닫히지 않게
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  const items: [string, string, Icon, string][] = [...FRAME_ACTIONS, ["delete", "삭제", IconTrash, "Delete"]];
  return (
    <div className="ctx-back" onMouseDown={onClose} onContextMenu={(e) => { e.preventDefault(); onClose(); }}>
      <div
        className="ctx-menu"
        role="menu"
        style={{ left: Math.max(4, Math.min(x, window.innerWidth - 270)), bottom: Math.max(4, window.innerHeight - y) }}
        onMouseDown={(e) => e.stopPropagation()}
      >
        {items.map(([v, label, Icon, key]) => (
          <button key={v} role="menuitem" disabled={busy} onClick={() => onPick(v)}>
            <Icon size={16} />
            {label}
            {key && <kbd>{key}</kbd>}
          </button>
        ))}
      </div>
    </div>
  );
}
