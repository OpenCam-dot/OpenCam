// 녹화 틀 창: 가운데가 뚫린 틀 + 툴바.
// 구멍은 Rust 쪽에서 SetWindowRgn으로 실제로 잘라내므로, 그 부분은 클릭도 아래 창으로 넘어간다.

import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow, PhysicalPosition, PhysicalSize } from "@tauri-apps/api/window";
import { emitTo, listen } from "@tauri-apps/api/event";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  IconAlertTriangleFilled,
  IconArrowBackUp,
  IconCamera,
  IconCheck,
  IconChevronDown,
  IconClock,
  IconFolderOpen,
  IconGauge,
  IconGripVertical,
  IconMarquee2,
  IconMenu2,
  IconMinus,
  IconMovie,
  IconPlayerPause,
  IconPlayerStopFilled,
  IconPointer,
  IconSettings,
  IconVolume,
  IconX,
} from "@tabler/icons-react";
import { api, errText, CaptureWindow, RecStatus, Rect, Settings, SpaceWarning } from "./api";
import { TIMER_PRESETS, recordingTime, remainingTime, timerFields, timerLabel, timerSeconds } from "./recorderTime";
import { onScreen, pullOnScreen } from "./areaGeometry";
import { createAreaQueue } from "./areaQueue";
import { createSettingsSync } from "./settingsSync";
import "./recorder.css";

const TOOLBAR = 40; // CSS px
const BORDER = 5; // CSS px
/** 툴바가 다 보이는 최소 너비 (CSS px, tauri.conf.json의 minWidth와 같게). 틀이 더 좁으면 툴바만 이만큼 넓다. */
const MIN_TOOLBAR = 400;
const FPS_LIST = [5, 10, 15, 20, 25, 30, 40, 50, 60];
/** 툴바를 틀에서 떼어 띄울 때(전체 화면, 창에 맞추기)의 가장 넓은 너비 (CSS px) */
const FLOAT_BAR = 1080;
/** 전체 화면에서 툴바를 숨겼을 때 위에 남기는 손잡이 (CSS px). 마우스를 대면 툴바가 내려온다. */
const HANDLE_W = 120;
const HANDLE_H = 6;
/** 전체 화면일 때 녹화 틀 창의 높이 (CSS px, tauri.conf.json의 minHeight와 같게). 창은 툴바만 담는 띠다. */
const FULL_WIN_H = 120;
/** 기본 녹화 틀 크기 (CSS px, tauri.conf.json의 녹화 창 크기와 같게) */
const DEFAULT_W = 820;
const DEFAULT_H = 532;

type ResizeDir = "North" | "South" | "East" | "West" | "NorthEast" | "NorthWest" | "SouthEast" | "SouthWest";

/**
 * normal: 툴바가 틀 위(또는 아래)에 붙어 있다.
 * full: 모니터 전체 녹화. 틀은 그리지 않고 툴바는 위 가운데에 숨겨 둔다.
 * detached: 창에 맞췄는데 툴바 놓을 자리가 없어(최대화한 창 등) 틀만 창에 맞추고 툴바는 있던 자리에 둔다.
 */
type Mode = "normal" | "full" | "detached";

interface Layout {
  dpr: number;
  mode: Mode;
  /** 툴바 (물리 픽셀, 창 기준) */
  bar: Rect;
  /** 틀 바깥쪽 (물리 픽셀, 창 기준). 전체 화면이면 null(그리지 않음). */
  frame: Rect | null;
  /** 구멍 (물리 픽셀, 창 기준) */
  hole: Rect;
  /** 툴바 높이 (물리 픽셀) */
  t: number;
  /** 테두리 두께 (물리 픽셀) */
  b: number;
  /** 전체 화면에서 툴바가 내려와 있는지 (아니면 손잡이만 보인다) */
  barShown: boolean;
}

const overlaps = (a: Rect, b: Rect) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const clampTo = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(Math.max(lo, hi), v));

const win = getCurrentWindow();

const SIZE_HINT = "가로·세로는 16 이상의 숫자로 입력해 주세요";
const FPS_HINT = "FPS는 1~100 사이로 입력해 주세요";
/** 해상도 입력칸. edited: 사용자가 값을 고쳤나. 열기만 한 칸의 값은 그때의 크기일 뿐이라 녹화할 때 적용하지 않는다. */
interface SizeDraft {
  w: string;
  h: string;
  edited: boolean;
}
/**
 * 직접 입력한 해상도와 FPS. 쓸 수 없는 값이면 null. Enter·체크와 녹화 시작이 같은 기준을 쓴다.
 * 해상도는 칸 전체가 정수여야 한다. 앞 숫자만 읽으면 한 칸에 붙여넣은 "1280×720"이 너비 1280으로 적용된다.
 */
const readSize = (draft: { w: string; h: string }): [number, number] | null => {
  const [w, h] = [draft.w, draft.h].map((text) => (/^\d+$/.test(text.trim()) ? Number(text) : NaN));
  return [w, h].every((v) => Number.isSafeInteger(v) && v >= 16) ? [w, h] : null;
};
const readFps = (draft: string): number | null => {
  const fps = Math.round(Number(draft));
  return fps >= 1 && fps <= 100 ? fps : null;
};

/**
 * 위치 단축키의 번호(1~4). 아니면 null. Shift를 누르면 숫자열의 글자가 !·@ 등으로 바뀌므로 누른 자리도 본다.
 * 글자가 이미 숫자면 그 숫자를 따른다 (숫자 키패드, 숫자 자리가 다른 자판).
 */
const positionKey = (e: KeyboardEvent): number | null => {
  // Ctrl+Alt는 일부 자판에서 글자를 넣는 키(AltGr)다
  if (!e.ctrlKey || e.altKey || e.metaKey) return null;
  const n = /^\d$/.test(e.key) ? Number(e.key) : Number(/^Digit(\d)$/.exec(e.code)?.[1]);
  return n >= 1 && n <= 4 ? n : null;
};

/** 취소한 준비를 정리하는 동안 다시 녹화를 눌렀을 때의 안내 (lib.rs의 START_CLEANUP과 같게) */
const CANCELING = "앞선 녹화 준비를 정리하는 중이라 시작하지 않았습니다. 잠시 뒤 다시 눌러 주세요";

/**
 * 설정이나 배치를 아직 읽지 못했을 때의 툴바. 창 가운데는 뚫려 있고 틀 둘레는 투명하므로,
 * 어떤 배치에서도 잘리지 않는 툴바 자리에만 그린다. 배치를 모르면(null) 창 맨 위에 그린다.
 */
const LoadPanel = ({ layout, what, error, onRetry, onClose }: {
  layout: Layout | null;
  what: string;
  /** null이면 읽는 중 */
  error: string | null;
  onRetry: () => void;
  onClose: () => void;
}) => {
  const css = (v: number) => v / (layout?.dpr ?? 1);
  const style = layout
    ? { left: css(layout.bar.x), top: css(layout.bar.y), width: css(layout.bar.w), height: css(layout.t) }
    : { left: 0, top: 0, width: "100%", height: TOOLBAR };
  const message = error === null ? `${what}을 불러오는 중입니다…` : `${what}을 불러오지 못했습니다. ${error}`;
  return (
    <div className="rec idle">
      <div className="rec-toolbar float" style={style} data-tauri-drag-region="">
        <span className={`rec-load ${error === null ? "" : "failed"}`} role={error === null ? "status" : "alert"} title={message}>
          {message}
        </span>
        {error !== null && (
          <button className="rec-btn" onClick={onRetry} title="다시 불러옵니다. 녹화는 시작하지 않습니다">다시 시도</button>
        )}
        <button className="rec-btn icon ghost close" onClick={onClose} title="닫기 (편집 창으로 돌아갑니다)">
          <IconX size={18} />
        </button>
      </div>
    </div>
  );
};

export default function Recorder() {
  const [settings, setSettings] = useState<Settings | null>(null);
  // 설정과 배치를 읽지 못한 까닭. 녹화 틀을 그리기 전이나 새 배치에 실패했을 때 보여 준다. 하나를 다시 읽어도 다른 하나의 오류는 남는다.
  const [loadError, setLoadError] = useState<string | null>(null);
  const [layoutError, setLayoutError] = useState<string | null>(null);
  const loadRun = useRef(0);
  const loaded = useRef(false);
  loaded.current = settings !== null;
  const [layout, setLayout] = useState<Layout | null>(null);
  const [status, setStatus] = useState<RecStatus | null>(null);
  const [fullMonitor, setFullMonitor] = useState<Rect | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [idleWarning, setIdleWarning] = useState<SpaceWarning | null>(null);
  const [spaceBanner, setSpaceBanner] = useState(false);
  const [resizing, setResizing] = useState(false);
  const [sizeDraft, setSizeDraft] = useState<SizeDraft | null>(null);
  // FPS 직접 입력 중이면 숫자 칸을 보여준다 (녹화 틀은 작아서 대화상자를 띄울 수 없다)
  const [fpsDraft, setFpsDraft] = useState<string | null>(null);
  // 카운트다운이 끝나거나 앞 저장을 기다린 뒤에도 그때 입력 중인 값을 본다
  const sizeInput = useRef(sizeDraft);
  sizeInput.current = sizeDraft;
  const fpsInput = useRef(fpsDraft);
  fpsInput.current = fpsDraft;
  /**
   * 녹화 영역 변경의 순서. 메뉴·단축키·창 맞추기·직접 입력 모두 changeArea로 여기에 세우고, 나중에 고른 것이 이긴다.
   * 창을 직접 끌어 바꾼 크기는 relayout이 areaSize와 비교해 알아낸다. 녹화는 모두 끝난 뒤 시작한다.
   */
  const [area] = useState(createAreaQueue);
  /** 마지막으로 확인한 녹화 영역의 크기. 모르면 null */
  const areaSize = useRef<{ w: number; h: number } | null>(null);
  /** draft 뒤에 영역이 정해졌으니 그 입력을 닫는다. 그 뒤에 새로 고친 값은 남기고, 열기만 한 칸은 옛 크기를 보이므로 닫는다. */
  const closeSize = useCallback((draft: SizeDraft | null) => {
    const stale = (cur: SizeDraft | null) => cur !== null && (cur === draft || !cur.edited);
    if (stale(sizeInput.current)) sizeInput.current = null;
    setSizeDraft((cur) => (stale(cur) ? null : cur));
  }, []);
  const [windowChoices, setWindowChoices] = useState<CaptureWindow[] | null>(null);
  const accel = useRef(0);
  // 틀을 툴바보다 좁게 만든 경우의 틀 너비(물리 픽셀). null이면 창 너비 그대로.
  const frameOverride = useRef<number | null>(null);
  // 알림은 이 버튼 오른쪽부터 덮는다 (녹화·일시정지는 늘 누를 수 있게)
  const pauseBtn = useRef<HTMLButtonElement>(null);
  // 툴바를 떼어 둔 창 맞추기: 구멍·틀·툴바 자리(물리 픽셀, 창 기준). null이면 보통 배치.
  const detached = useRef<{ hole: Rect; frame: Rect; bar: Rect } | null>(null);
  // 전체 화면에서 툴바를 내려 둘지. 마우스가 툴바 위에 있거나 목록·입력칸을 쓰는 중이면 숨기지 않는다.
  const [barOpen, setBarOpen] = useState(true);
  const barRef = useRef<HTMLDivElement>(null);
  const hover = useRef(false);
  const [preparing, setPreparing] = useState(false);
  const startPending = useRef<symbol | null>(null);
  // Rust에 보낸 시작 요청의 답을 기다리는 중인가. 취소해도 장치 정리가 끝나야 답이 온다.
  const starting = useRef(false);
  const [canceling, setCanceling] = useState(false);
  const [timerSec, setTimerSec] = useState<number | null>(null);
  const [timerDraft, setTimerDraft] = useState<ReturnType<typeof timerFields> | null>(null);
  const selectedSec = timerDraft ? timerSeconds(timerDraft) : timerSec;
  const invalidTimer = timerDraft !== null && selectedSec === null;
  const [countdown, setCountdown] = useState<number | null>(null);
  const countdownTimer = useRef<number | null>(null);
  const toggleRecordRef = useRef<() => Promise<void>>(async () => {});
  const hideTimer = useRef(0);
  // 전체 화면·창 맞추기·모니터 절반 등으로 바꾸기 전의 툴바 위아래 설정. 맞추기가 툴바를 반대쪽으로 옮겼어도
  // 되돌릴 때 원래대로 한다. 직접 끌거나 크기를 바꾸면 잊는다.
  const before = useRef<{ bottom: boolean } | null>(null);
  // 배치 계산과 차례를 기다린 영역 변경이 늘 최신 상태를 보게 한다 (화면이 다시 그려지기 전에 이어서 실행해도 옛 값을 쓰지 않게)
  const fullRef = useRef<Rect | null>(null);
  fullRef.current = fullMonitor;
  const bottom = settings?.recToolbarBottom ?? false;
  const bottomRef = useRef(bottom);
  bottomRef.current = bottom;
  /** relayout이 마지막으로 계산한 배치 */
  const layoutRef = useRef<Layout | null>(null);
  const recording = status?.recording ?? false;
  const warning = recording ? status?.spaceWarning : settings?.recDirectSave ? idleWarning : null;
  const spaceMessage = spaceBanner && warning ? warning.message : null;
  // 알림·입력칸·창 고르기가 떠 있으면 전체 화면에서도 툴바를 내려 둔다
  // 카운트다운 중에도 툴바를 띄워 둔다 (남은 초는 녹화 단추에만 보인다)
  const choosingAreaOrFps = sizeDraft !== null || fpsDraft !== null || windowChoices !== null;
  const pinned = notice !== null || spaceMessage !== null || choosingAreaOrFps || timerDraft !== null || countdown !== null || preparing || canceling || !settings;
  const barVisible = !fullMonitor || barOpen || pinned;

  const showNotice = useCallback((m: string) => {
    setNotice(m);
    // 긴 알림(오류 내용 등)은 읽을 시간을 더 준다
    window.setTimeout(() => setNotice((cur) => (cur === m ? null : cur)), Math.max(5000, m.length * 90));
  }, []);

  const [settingsSync] = useState(() => createSettingsSync<Settings>({
    load: api.getSettings,
    store: api.updateSettings,
    show: setSettings,
    // 실패한 녹음 켜기는 함께 켠 MP4까지 다시 보내지 않는다. 그사이 다른 창에서 끈 소리가 FPS만 바꿔도 되살아난다.
    retry: (failed) => {
      if (!failed.recDirectSaveAudio) return failed;
      const { recDirectSave: _mp4, recDirectSaveAudio: _sound, ...rest } = failed;
      return rest;
    },
    fail: (e, applied) => {
      if (applied) return showNotice(errText(e));
      // 끄려던 소리가 그대로 녹음되지 않게 카운트다운도 멈춘다
      cancelCountdown();
      if (applied === null) {
        showNotice(`실제 설정을 확인하지 못했습니다. 녹화를 누르면 먼저 설정을 다시 확인합니다 (${errText(e)})`);
        return;
      }
      showNotice(`설정을 저장하지 못해 이전 값으로 되돌렸습니다. 확인한 뒤 녹화해 주세요 (${errText(e)})`);
    },
  }));
  const saveSettings = settingsSync.save;

  /** 설정을 읽는다. 처음부터 읽지 못하면 틀이 없어 알림을 띄울 수 없으므로 LoadPanel에 까닭을 보여 준다. */
  const loadSettings = useCallback(() => {
    const run = ++loadRun.current;
    setLoadError(null);
    void settingsSync.refresh().catch((e) => {
      // 그사이 다시 읽기 시작했으면 새 결과만 보여 준다.
      if (run !== loadRun.current) return;
      setLoadError(errText(e));
      if (loaded.current) showNotice(errText(e));
    });
  }, [settingsSync, showNotice]);

  // 녹화 전에는 선택한 폴더를, 녹화 중에는 실제 녹화 파일이 있는 드라이브를 확인한다.
  useEffect(() => {
    setIdleWarning(null);
    if (!settings?.recDirectSave || recording) return;
    let disposed = false;
    let checking = false;
    let timer = 0;
    const check = async () => {
      if (disposed || checking) return;
      checking = true;
      window.clearTimeout(timer);
      try {
        const value = (await win.isVisible()) ? await api.recSpaceWarning() : null;
        if (!disposed) setIdleWarning(value);
      } catch {
        // 드라이브를 확인할 수 없어도 녹화 버튼은 쓸 수 있다.
      } finally {
        checking = false;
        if (!disposed) timer = window.setTimeout(check, 10_000);
      }
    };
    void check();
    // 편집 창에서 녹화 틀로 돌아오면 다음 주기까지 기다리지 않는다.
    const unlisten = win.onFocusChanged(({ payload }) => { if (payload) void check(); });
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      void unlisten.then((off) => off());
    };
  }, [recording, settings?.recDirectSave, settings?.outputDir]);

  // 남은 MB가 바뀔 때마다 툴바를 열지 않는다. 알림을 닫아도 녹화 버튼에는 경고를 남긴다.
  const level = warning ? (warning.urgent ? 2 : 1) : 0;
  useEffect(() => {
    setSpaceBanner(level > 0);
  }, [level, recording]);
  useEffect(() => {
    if (!spaceBanner || notice) return;
    const timer = window.setTimeout(() => setSpaceBanner(false), 8000);
    return () => window.clearTimeout(timer);
  }, [spaceBanner, level, notice]);

  const relayoutRun = useRef(0);
  /** 가장 새 배치를 Rust에 알리는 중이면 그 결과를 기다리는 함수들, 다 알렸거나 실패했으면 null */
  const placing = useRef<(() => void)[] | null>(null);
  /**
   * 마지막 배치를 Rust에 알리지 못했다. Rust에는 옛 영역이 남아 있으므로 다시 알릴 때까지 녹화하지 않는다.
   * F2는 화면이 다시 그려지기 전에도 올 수 있어 ref로도 둔다.
   */
  const lostRef = useRef(false);
  const [layoutLost, setLayoutLost] = useState(false);
  const holeJob = useRef<Promise<void>>(Promise.resolve());
  /** 구멍을 차례로 보낸다. 겹쳐 보낸 옛 구멍이 늦게 적용되어 새 구멍을 덮지 않게 한다. */
  const sendHole = useCallback((...args: Parameters<typeof api.setHole>) => {
    const job = holeJob.current.then(() => api.setHole(...args));
    holeJob.current = job.catch(() => {});
    return job;
  }, []);
  // 창 크기에서 구멍 위치를 계산해 Rust에 알린다.
  const relayout = useCallback(async () => {
    // 창 크기를 빠르게 여러 번 바꾸면 배치 계산이 겹친다. 늦게 끝난 옛 계산이 새 배치를 덮어쓰지 않게,
    // 기다리는 사이에 더 새 계산이 시작됐으면 그만둔다.
    const run = ++relayoutRun.current;
    placing.current ??= [];
    setLayoutError(null);
    const finish = (error: string | null) => {
      // 늦게 끝난 옛 계산이 새 계산의 결과를 가리지 않게 한다.
      if (run !== relayoutRun.current) return;
      // 전체 화면은 구멍이 아니라 모니터를 녹화하므로 실패해도 막지 않는다.
      const lost = error !== null && !fullRef.current;
      setLayoutError(error);
      lostRef.current = lost;
      setLayoutLost(lost);
      if (lost) {
        // 카운트다운과 기다리던 시작도 취소한다. 복구한 뒤 새로 눌러야 녹화한다.
        if (startPending.current && starting.current) void api.recStop().catch(() => {});
        cancelStart();
      }
      const waiting = placing.current ?? [];
      placing.current = null;
      waiting.forEach((go) => go());
    };
    const failed = (e: unknown): never => {
      // 영역을 바꾸다 실패하면 창이 어디까지 바뀌었는지 모른다. 복구할 때 읽은 크기를 사용자가 끌어 바꾼 것으로 보지 않는다.
      if (run === relayoutRun.current && area.busy()) areaSize.current = null;
      finish(errText(e));
      throw e;
    };
    /**
     * 새로 계산한 배치를 보인다. 고른 영역을 적용하는 중이 아닌데 크기가 달라졌으면 사용자가 창을 직접 바꾼 것이므로
     * 그 전의 해상도 입력을 닫는다. 앱이 바꾼 크기의 늦은 알림이나 같은 크기의 알림으로는 닫지 않는다.
     */
    const show = (next: Layout, { w, h }: Rect) => {
      const old = areaSize.current;
      areaSize.current = { w, h };
      if (old && (old.w !== w || old.h !== h) && !area.busy()) closeSize(sizeInput.current);
      layoutRef.current = next;
      setLayout(next);
    };
    const place = async (...args: Parameters<typeof api.setHole>) => {
      await sendHole(...args).catch(failed);
      finish(null);
    };
    // 크기를 읽는 사이에 최소화하거나 되살릴 수 있어 앞뒤로 확인한다.
    const [before, dpr, size, after] = await Promise.all([
      win.isMinimized(), win.scaleFactor(), win.innerSize(), win.isMinimized(),
    ]).catch(failed);
    if (run !== relayoutRun.current) return;
    // 최소화한 창은 작은 제목 표시줄 크기(199×34 등)로 읽힌다. 사용자가 정한 크기가 아니므로 틀과 입력을 그대로 둔다.
    // 되살리면 다시 알림이 온다.
    if (before || after || !size.width || !size.height) return finish(lostRef.current ? "창이 최소화되어 있습니다" : null);
    const b = Math.round(BORDER * dpr);
    const t = Math.round(TOOLBAR * dpr);
    if (fullRef.current) {
      // 녹화는 모니터 전체(set_full_capture)이고 이 창은 캡처에서 빠진다.
      // 창은 화면 위 가운데의 띠(fitFullMonitor)이고 그중 툴바만 남긴다. 구멍은 툴바 아래 전부.
      const w = Math.min(size.width, Math.round(FLOAT_BAR * dpr));
      const bar = { x: Math.round((size.width - w) / 2), y: 0, w, h: t };
      const hw = Math.round(HANDLE_W * dpr);
      const handle = { x: Math.round((size.width - hw) / 2), y: 0, w: hw, h: Math.round(HANDLE_H * dpr) };
      const hole = { x: 0, y: t, w: size.width, h: Math.max(1, size.height - t) };
      show({ dpr, mode: "full", bar, frame: null, hole, t, b, barShown: barVisible }, fullRef.current);
      await place(hole, [barVisible ? bar : handle]);
      return;
    }
    const d = detached.current;
    if (d) {
      show({ dpr, mode: "detached", bar: d.bar, frame: d.frame, hole: d.hole, t, b, barShown: true }, d.hole);
      // 툴바가 녹화 영역 위에 떠 있어도 잘리지 않게 구멍을 뚫은 뒤에 붙인다
      await place(d.hole, [d.frame], [d.bar]);
      return;
    }
    const minTb = Math.round(MIN_TOOLBAR * dpr);
    // 사용자가 창을 끌어 다른 크기로 바꿨으면 좁은 틀 설정은 끝
    if (frameOverride.current !== null && size.width !== Math.max(frameOverride.current, minTb))
      frameOverride.current = null;
    const frameW = Math.min(size.width, frameOverride.current ?? size.width);
    const toolbarBottom = bottomRef.current;
    const hole: Rect = {
      x: b,
      y: toolbarBottom ? b : t + b,
      w: Math.max(1, frameW - 2 * b),
      h: Math.max(1, size.height - t - 2 * b),
    };
    const bar = { x: 0, y: toolbarBottom ? size.height - t : 0, w: size.width, h: t };
    const frame = { x: 0, y: toolbarBottom ? 0 : t, w: frameW, h: size.height - t };
    show({ dpr, mode: "normal", bar, frame, hole, t, b, barShown: true }, hole);
    await place(hole, [bar, frame]);
  }, [bottom, fullMonitor, barVisible, sendHole, area, closeSize]);

  /** 지금 창으로 다시 배치하고, 그사이 시작된 더 새 배치까지 Rust에 반영되기를 기다린다. 반영하지 못하면 던진다. */
  const syncLayout = useCallback(async () => {
    await relayout();
    while (placing.current) await new Promise<void>((go) => placing.current?.push(go));
    // 까닭은 relayout이 layoutError에 남겼다
    if (lostRef.current) throw "";
  }, [relayout]);

  // 배치에 실패하면 창이 옛 크기로 잘려 있어 오류와 단추가 가려질 수 있다. 창 맨 위에 그 자리만 남긴다.
  // 정지 단추를 가리지 않게 녹화 중에는 두었다가 끝난 뒤 바꾼다. 다시 배치하는 중이면 새 구멍을 덮지 않는다.
  useEffect(() => {
    if (!lostRef.current || recording || layoutError === null || placing.current) return;
    // 화면 배율을 모르므로 가장 큰 배율(500%)에서도 툴바가 다 보이는 높이로 둔다
    const h = TOOLBAR * 5;
    void sendHole({ x: 0, y: h, w: 1, h: 1 }, [{ x: 0, y: 0, w: 30000, h }]).catch(() => {});
  }, [layoutLost, recording, layoutError, sendHole]);

  useEffect(() => {
    loadSettings();
    api.getFullCapture().then(setFullMonitor);
    // 처음 요청한 상태가 늦게 도착해서 더 최근 녹화 알림을 덮지 않게 한다.
    let updated = false;
    const statusEvents = listen<RecStatus>("rec-status", (e) => {
      updated = true;
      setStatus(e.payload);
    });
    void statusEvents.then(() => api.recStatus()).then((s) => { if (!updated) setStatus(s); });
    const un = [
      statusEvents,
      listen("rec-start-request", () => void toggleRecordRef.current()),
      listen<string>("notice", (e) => {
        void win.isVisible().then((v) => v && showNotice(e.payload));
      }),
      listen("settings-changed", loadSettings),
    ];
    return () => {
      updated = true;
      un.forEach((p) => p.then((f) => f()));
    };
  }, [showNotice, loadSettings]);

  /** 녹화 틀을 그리지 못했을 때 읽지 못한 것만 다시 읽는다. 읽는 중인 것은 기다린다. 성공해도 녹화는 시작하지 않는다. */
  const retryLoad = useCallback(() => {
    if (loadError !== null) loadSettings();
    if (layoutError !== null) void relayout().catch(() => {});
  }, [loadError, layoutError, loadSettings, relayout]);

  useEffect(() => {
    // 창 크기를 읽지 못한 까닭은 relayout이 layoutError에 남긴다.
    const place = () => { void relayout().catch(() => {}); };
    place();
    const un = [win.onResized(place), win.onScaleChanged(place)];
    return () => un.forEach((p) => p.then((f) => f()));
  }, [relayout]);

  useEffect(() => {
    if (!resizing) return;
    let done = false;
    let timer = 0;
    const check = async () => {
      try {
        const down = await api.resizeMouseDown();
        if (done) return;
        if (down) timer = window.setTimeout(check, 75);
        else setResizing(false);
      } catch {
        if (!done) setResizing(false);
      }
    };
    timer = window.setTimeout(check, 75);
    return () => { done = true; window.clearTimeout(timer); };
  }, [resizing]);

  // 전체 화면 툴바: 잠시 뒤 숨긴다. 마우스가 위에 있거나 툴바 안의 목록·입력칸을 쓰는 중이면 그대로 둔다.
  const scheduleHide = useCallback((ms: number) => {
    window.clearTimeout(hideTimer.current);
    hideTimer.current = window.setTimeout(() => {
      const active = document.activeElement;
      const busy = !!active && barRef.current?.contains(active) && (active.tagName === "SELECT" || active.tagName === "INPUT");
      if (!hover.current && !busy) setBarOpen(false);
    }, ms);
  }, []);

  // 전체 화면이 되면 툴바를 잠깐 보여 준 뒤 숨긴다
  useEffect(() => {
    if (!fullMonitor) return;
    setBarOpen(true);
    scheduleHide(2500);
  }, [fullMonitor, scheduleHide]);

  // 알림이 사라지거나 입력을 마치면 다시 숨길 준비 (막 사라졌을 때만)
  const wasPinned = useRef(false);
  useEffect(() => {
    if (fullMonitor && wasPinned.current && !pinned) scheduleHide(1200);
    wasPinned.current = pinned;
  }, [pinned, fullMonitor, scheduleHide]);

  useEffect(() => () => window.clearTimeout(hideTimer.current), []);

  /** 전체 화면·툴바 떼어 두기를 끝내고 보통 배치로 돌아갈 준비 (부른 쪽이 창 크기를 정하고 다시 배치한다) */
  const disableFull = useCallback(async () => {
    if (detached.current) {
      detached.current = null;
      await api.setCaptureExcluded(false).catch(() => {});
    }
    if (!fullRef.current) return;
    await api.setFullCapture(null);
    fullRef.current = null;
    setFullMonitor(null);
  }, []);

  // 아래 setHoleSize·fitRect·resizeFrame·fitMonitor·fitFullMonitor·resetFrame은 changeArea 안에서만 부른다. 앞 차례가 바꾼 상태를
  // 봐야 하므로 화면에 그린 값(layout·bottom 등) 대신 창과 ref에서 읽는다. 고른 대로 정확히 맞췄으면 true를 돌려준다.

  /**
   * 구멍 크기를 w×h(물리 픽셀)로 맞춘다. 틀이 툴바보다 좁으면 창은 툴바 너비로 두고 틀만 좁게.
   * at이 있으면 구멍을 그 자리에 놓는다. 창의 최소·최대 크기에 걸리는 등 정확히 맞추지 못했으면 false.
   */
  const setHoleSize = useCallback(
    async (w: number, h: number, at?: { x: number; y: number }): Promise<boolean> => {
      const full = fullRef.current;
      await disableFull();
      const nw = Math.max(16, Math.round(w));
      const nh = Math.max(16, Math.round(h));
      const to = at ?? (full && { x: full.x + Math.floor((full.w - nw) / 2), y: full.y + Math.floor((full.h - nh) / 2) });
      // 배율이 다른 모니터로 옮기면 창 크기가 달라진다. 먼저 옮긴 뒤 그 모니터의 배율로 크기를 정한다.
      if (to) await win.setPosition(new PhysicalPosition(to.x, to.y));
      const dpr = await win.scaleFactor();
      const b = Math.round(BORDER * dpr);
      const t = Math.round(TOOLBAR * dpr);
      const frameW = nw + 2 * b;
      const minTb = Math.round(MIN_TOOLBAR * dpr);
      const narrow = frameW < minTb ? frameW : null;
      const width = Math.max(frameW, minTb);
      const height = nh + t + 2 * b;
      frameOverride.current = narrow;
      await win.setSize(new PhysicalSize(width, height));
      if (to) await win.setPosition(new PhysicalPosition(Math.round(to.x - b), Math.round(to.y - (bottomRef.current ? b : t + b))));
      // 전체 화면을 끄면서 시작된 배치가 옛 창 크기를 보고 좁은 틀 설정을 지웠을 수 있다
      frameOverride.current = narrow;
      // 창 크기가 그대로면 크기 바뀜 알림이 안 오므로 직접 다시 계산
      await syncLayout();
      const [size, scale] = await Promise.all([win.innerSize(), win.scaleFactor()]);
      return size.width === width && size.height === height && scale === dpr && frameOverride.current === narrow;
    },
    [syncLayout, disableFull],
  );

  // 영역을 바꾼 뒤 "맞췄습니다" 같은 알림은 띄우지 않는다. 정확히 못 맞췄을 때 등 확인할 일만 알린다.
  const fitRect = useCallback(async (r: Rect, activated = true): Promise<boolean> => {
    before.current ??= { bottom: bottomRef.current };
    // 지금 툴바가 화면 어디에 있는지 (자리가 없을 때 툴바만 그 자리에 남긴다)
    const pos0 = await win.innerPosition();
    const shown = layoutRef.current?.bar;
    const bar0 = shown ? { x: pos0.x + shown.x, y: pos0.y + shown.y, w: shown.w } : null;
    await disableFull();
    // 먼저 대상 모니터로 이동하여 그 모니터의 배율을 얻는다.
    await win.setPosition(new PhysicalPosition(r.x, r.y));
    const dpr = await win.scaleFactor();
    const b = Math.round(BORDER * dpr);
    const t = Math.round(TOOLBAR * dpr);
    const frameW = r.w + 2 * b;
    const minTb = Math.round(MIN_TOOLBAR * dpr);
    // 최대화한 창이나 화면 맨 위 영역은 툴바가 모니터 밖으로 나간다. 그러면 반대쪽에 붙인다.
    const mons = await api.monitors();
    const overlap = (m: Rect) =>
      Math.max(0, Math.min(m.x + m.w, r.x + r.w) - Math.max(m.x, r.x)) *
      Math.max(0, Math.min(m.y + m.h, r.y + r.h) - Math.max(m.y, r.y));
    const mon = mons.reduce<Rect | null>((best, m) => (!best || overlap(m) > overlap(best) ? m : best), null);
    const fitsTop = !mon || r.y - b - t >= mon.y;
    const fitsBottom = !mon || r.y + r.h + b + t <= mon.y + mon.h;
    const wasBottom = bottomRef.current;
    let toolbarBottom = wasBottom;
    if (wasBottom ? !fitsBottom : !fitsTop) {
      if (wasBottom ? fitsTop : fitsBottom) {
        toolbarBottom = !wasBottom;
        // 툴바를 옮기지 못했으면 틀을 맞출 자리가 어긋나므로 그만둔다 (이유는 이미 알렸다)
        if (!(await saveSettings({ recToolbarBottom: toolbarBottom }))) {
          bottomRef.current = wasBottom;
          throw "";
        }
        bottomRef.current = toolbarBottom;
      } else if (mon) {
        // 위아래 모두 자리가 없다(최대화한 창 등): 틀만 창에 맞추고 툴바는 있던 자리에 둔다.
        const w = clampTo(bar0?.w ?? minTb, minTb, Math.min(mon.w, Math.round(FLOAT_BAR * dpr)));
        const bx = clampTo(bar0?.x ?? mon.x + Math.round((mon.w - w) / 2), mon.x, mon.x + mon.w - w);
        const by = clampTo(bar0?.y ?? mon.y, mon.y, mon.y + mon.h - t);
        const bar = { x: bx, y: by, w, h: t };
        const frame = { x: r.x - b, y: r.y - b, w: r.w + 2 * b, h: r.h + 2 * b };
        const ux = Math.min(frame.x, bar.x), uy = Math.min(frame.y, bar.y);
        const uw = Math.max(frame.x + frame.w, bar.x + bar.w) - ux;
        const uh = Math.max(frame.y + frame.h, bar.y + bar.h) - uy;
        const rel = (q: Rect) => ({ ...q, x: q.x - ux, y: q.y - uy });
        detached.current = { hole: rel(r), frame: rel(frame), bar: rel(bar) };
        frameOverride.current = null;
        await win.setSize(new PhysicalSize(uw, uh));
        await win.setPosition(new PhysicalPosition(ux, uy));
        await syncLayout();
        // 툴바가 녹화할 곳 위에 떠 있으면 같이 찍히지 않게 이 창을 캡처에서 뺀다
        const onTop = overlaps(bar, r);
        let excluded = true;
        await api.setCaptureExcluded(onTop).catch(() => { excluded = false; });
        const pos = await win.innerPosition();
        const size = await win.innerSize();
        if (pos.x !== ux || pos.y !== uy || size.width !== uw || size.height !== uh) return false;
        if (onTop && !excluded) showNotice("툴바가 녹화 영역 위에 있어 같이 찍힐 수 있습니다. 툴바 자리를 비워 두세요.");
        return true;
      }
    }
    frameOverride.current = frameW < minTb ? frameW : null;
    await win.setSize(new PhysicalSize(Math.max(frameW, minTb), r.h + t + 2 * b));
    await win.setPosition(new PhysicalPosition(r.x - b, r.y - (toolbarBottom ? b : t + b)));
    await syncLayout();
    const size = await win.innerSize();
    const pos = await win.innerPosition();
    const scale = await win.scaleFactor();
    const actualB = Math.round(BORDER * scale);
    const actualT = Math.round(TOOLBAR * scale);
    const actualW = Math.min(size.width, frameOverride.current ?? size.width) - 2 * actualB;
    const actualH = size.height - actualT - 2 * actualB;
    if (pos.x + actualB !== r.x || pos.y + (toolbarBottom ? actualB : actualT + actualB) !== r.y || actualW !== r.w || actualH !== r.h)
      return false;
    if (!activated) showNotice("창에 맞췄지만 앞으로 가져오지 못했습니다. 가린 창이 없는지 확인하세요.");
    return true;
  }, [saveSettings, syncLayout, showNotice, disableFull]);

  /**
   * 고른 해상도로 바꾼다. 지금 자리에서 화면 밖으로 나가면 드래그로 고른 영역처럼 화면 안에 맞춘다.
   * 모니터보다 커서 다 들어가지 않으면 바깥이 검게 녹화된다고 알린다.
   */
  const resizeFrame = useCallback(async (w: number, h: number): Promise<boolean> => {
    const [mons, pos, dpr] = await Promise.all([api.monitors(), win.innerPosition(), win.scaleFactor()]);
    const full = fullRef.current;
    const b = Math.round(BORDER * dpr);
    const bar = Math.round(TOOLBAR * dpr) + b;
    const [above, below] = bottomRef.current ? [0, bar] : [bar, 0];
    const now = full
      ? { x: full.x + Math.floor((full.w - w) / 2), y: full.y + Math.floor((full.h - h) / 2), w, h }
      : { x: pos.x + b, y: pos.y + (above || b), w, h };
    const to = pullOnScreen(now, mons, above, below);
    const exact = to === now ? await setHoleSize(w, h) : await fitRect(to);
    if (exact && !onScreen(to, mons)) showNotice("고른 크기가 화면보다 큽니다. 화면 밖으로 나간 부분은 검게 녹화됩니다");
    return exact;
  }, [setHoleSize, fitRect, showNotice]);

  const cancelCountdown = useCallback(() => {
    if (countdownTimer.current !== null) {
      window.clearInterval(countdownTimer.current);
      countdownTimer.current = null;
    }
    setCountdown(null);
  }, []);

  // 창은 닫아도 숨겨질 뿐이다. 설정을 기다리던 요청까지 취소해야 다시 열 때 시작하지 않는다.
  const cancelStart = useCallback(() => {
    cancelCountdown();
    startPending.current = null;
    setPreparing(false);
    // 이미 Rust로 넘어간 준비는 정리가 끝날 때까지 취소 중으로 보인다. 창을 닫았다 다시 열어도 같다.
    if (starting.current) setCanceling(true);
  }, [cancelCountdown]);

  useEffect(() => {
    // 창의 닫기 단추 외에 Alt+F4로 편집 창에 돌아가는 경우도 있다.
    const un = listen("rec-cancel-countdown", cancelStart);
    return () => {
      cancelStart();
      void un.then((f) => f());
    };
  }, [cancelStart]);
  // 시작 카운트다운을 취소하거나 준비에 실패하면 고른 시간을 그대로 둔다.
  useEffect(() => {
    if (recording) {
      cancelCountdown();
      setTimerSec(null);
    }
  }, [recording, cancelCountdown]);

  const applyTimer = useCallback(() => {
    if (!timerDraft || invalidTimer) return;
    setTimerSec(selectedSec);
    setTimerDraft(null);
  }, [timerDraft, invalidTimer, selectedSec]);

  /**
   * 사용자가 고른 녹화 영역을 차례대로 적용한다. 영역을 바꾸는 기능은 모두 이 함수를 거친다.
   * 적용하면 고르기 전의 해상도 입력을 닫는다. 바꾸지 못했으면 입력을 남기고, 기다리던 녹화와 카운트다운은 취소한다.
   * task: 고른 대로 맞췄으면 true, 바꿨지만 정확하지 않으면 false. 실패하면 던진다 (까닭을 이미 알렸으면 빈 글자).
   * typed: 직접 입력한 해상도. 정확히 맞추지 못했으면 고쳐서 다시 시도하게 입력을 남긴다.
   */
  const changeArea = useCallback((task: () => Promise<boolean>, typed = false): Promise<boolean> => {
    const draft = sizeInput.current;
    return area.run(async () => {
      try {
        const exact = await task();
        if (exact || !typed) closeSize(draft);
        if (exact) return true;
        showNotice(typed
          ? "창 크기가 제한되어 입력한 해상도로 맞추지 못했습니다. 녹화 영역을 확인해 주세요"
          : "창 크기 또는 위치가 제한되어 정확히 맞추지 못했습니다. 녹화 영역을 확인하세요.");
      } catch (e) {
        // 배치 실패는 오류 화면이 따로 보여 준다
        if (e !== "" && !lostRef.current)
          showNotice(`${typed ? "해상도를" : "녹화 영역을"} 바꾸지 못했습니다. 확인한 뒤 녹화해 주세요 (${errText(e)})`);
      }
      cancelCountdown();
      return false;
    });
  }, [area, closeSize, showNotice, cancelCountdown]);

  /** 입력한 해상도를 틀에 적용한다. 새 영역까지 반영했으면 true. 아니면 까닭을 알리고 false. */
  const applySize = useCallback(
    (w: number, h: number) => changeArea(() => resizeFrame(w, h), true),
    [changeArea, resizeFrame],
  );

  /**
   * 고른 영역을 모두 반영하고, Enter나 체크를 누르지 않은 해상도·FPS 입력을 녹화 전에 적용한다. 모두 적용했으면 true.
   * 잘못된 값이거나 적용하지 못하면 고쳐서 다시 누를 수 있게 입력을 남긴다.
   */
  const applyInputs = useCallback(async (live: () => boolean): Promise<boolean> => {
    while (live()) {
      if (!(await area.settled())) return false;
      if (!live()) return false;
      // 끌어서 바꾼 크기의 알림이 아직 오지 않았을 수 있다. 실제 창을 읽어 그 전의 입력이 새 크기를 덮지 않게 한다.
      if (!fullRef.current && !(await syncLayout().then(() => true, () => false))) return false;
      if (area.busy()) continue;
      const draft = sizeInput.current;
      if (!draft || !live()) break;
      if (draft.edited) {
        const size = readSize(draft);
        if (!size) {
          showNotice(SIZE_HINT);
          return false;
        }
        // 전체 화면이나 창 맞추기와 같은 크기를 입력했으면 그 배치를 풀지 않는다
        const kept = fullRef.current ?? detached.current?.hole;
        if (kept?.w !== size[0] || kept.h !== size[1]) {
          // 적용하면 입력이 닫힌다. 그사이 다른 영역을 골랐으면 그 결과를 기다린다.
          if (!(await applySize(...size)) && !area.busy()) return false;
          continue;
        }
      }
      closeSize(draft);
    }
    while (live() && fpsInput.current !== null) {
      const draft = fpsInput.current;
      const fps = readFps(draft);
      if (fps === null) {
        showNotice(FPS_HINT);
        return false;
      }
      // 저장하지 못한 까닭은 settingsSync가 알린다
      if (!(await saveSettings({ fps }))) return false;
      if (fpsInput.current === draft) fpsInput.current = null;
      setFpsDraft((cur) => (cur === draft ? null : cur));
    }
    return live();
  }, [area, syncLayout, closeSize, applySize, saveSettings, showNotice]);
  const applyInputsRef = useRef(applyInputs);
  applyInputsRef.current = applyInputs;

  /** 저장 중인 설정과 입력 중인 값을 모두 적용한 뒤의 실제 설정. 하나라도 실패했거나 취소했으면 null. */
  const settleInputs = useCallback(async (live: () => boolean): Promise<Settings | null> => {
    // 누른 순간 적용하던 영역이 설정을 읽는 사이에 실패해도 놓치지 않게 먼저 기다리기 시작한다.
    const chosen = area.settled();
    if (!(await settingsSync.settled()) || !(await chosen)) return null;
    if (!(await applyInputsRef.current(live))) return null;
    return settingsSync.settled();
  }, [settingsSync, area]);

  const beginRecord = useCallback(async () => {
    if (startPending.current || starting.current || !settings) return;
    const expectedAudio = settings.recDirectSave && settings.recDirectSaveAudio;
    const request = Symbol();
    startPending.current = request;
    try {
      setPreparing(true);
      const [epoch, actual] = await Promise.all([
        api.recStartEpoch(),
        settleInputs(() => startPending.current === request),
      ]);
      if (!actual || startPending.current !== request) return;
      // 버튼을 누를 때 보던 소리 설정이 달라졌다면 새 값을 보여 준 뒤 다시 시작하게 한다.
      if (expectedAudio !== (actual.recDirectSave && actual.recDirectSaveAudio)) {
        showNotice("소리 설정이 바뀌었습니다. 확인한 뒤 다시 녹화해 주세요");
        return;
      }
      // 그사이 영역이나 창 크기·배율이 또 바뀌었으면 새 영역을 Rust에 알린 뒤 시작한다. 알리지 못하면 relayout이 이 요청을 취소한다.
      while (area.busy() || (placing.current && !fullRef.current)) {
        if (!area.busy()) await new Promise<void>((go) => placing.current?.push(go));
        else if (!(await area.settled())) return;
      }
      if (startPending.current !== request) return;
      starting.current = true;
      try {
        await api.recStart(selectedSec, expectedAudio, epoch);
      } finally {
        starting.current = false;
        setCanceling(false);
      }
    } catch (e) {
      if (startPending.current === request) showNotice(errText(e));
    } finally {
      if (startPending.current === request) {
        startPending.current = null;
        setPreparing(false);
      }
    }
  }, [selectedSec, settings, settleInputs, showNotice, area]);

  const toggleRecord = useCallback(async () => {
    if (recording || startPending.current) {
      cancelStart();
      try {
        await api.recStop();
      } catch (e) {
        showNotice(errText(e));
      }
      return;
    }
    if (starting.current) return showNotice(CANCELING);
    if (countdownTimer.current !== null) {
      cancelCountdown();
      return;
    }
    // 설정을 모르면 소리를 넣을지, 배치를 모르면 어디를 녹화할지 알 수 없다.
    // 다시 읽기만 하고, 녹화는 화면이 나온 뒤 새로 눌러야 시작한다.
    if (!settings || !layout || lostRef.current) return retryLoad();
    if (invalidTimer) return;
    applyTimer();
    const sec = Math.max(0, Math.min(5, settings.recCountdownSec ?? 0));
    if (sec <= 0) {
      await beginRecord();
      return;
    }
    // 고른 영역과 입력 중인 값은 카운트다운 전에 적용해, 세는 동안 실제로 녹화할 틀을 보여 준다. 기다리는 동안 다시 누르면 취소한다.
    if (sizeInput.current || fpsInput.current !== null || area.busy()) {
      const request = Symbol();
      startPending.current = request;
      setPreparing(true);
      let ready = false;
      try {
        ready = (await settleInputs(() => startPending.current === request)) !== null;
      } catch (e) {
        if (startPending.current === request) showNotice(errText(e));
      }
      if (startPending.current !== request) return;
      startPending.current = null;
      setPreparing(false);
      if (!ready) return;
    }
    let left = sec;
    setCountdown(left);
    countdownTimer.current = window.setInterval(() => {
      left -= 1;
      if (left <= 0) {
        cancelCountdown();
        // 녹화 틀이 보이는지 준비 전후에 Rust 쪽에서 확인한다.
        void beginRecord();
      } else {
        setCountdown(left);
      }
    }, 1000);
  }, [recording, invalidTimer, applyTimer, settings, layout, retryLoad, cancelCountdown, cancelStart, settleInputs, beginRecord, showNotice, area]);
  toggleRecordRef.current = toggleRecord;

  const saveRecordingImage = useCallback(async () => {
    try {
      showNotice(`이미지를 저장했습니다: ${await api.recSaveImage()}`);
    } catch (e) {
      showNotice(errText(e));
    }
  }, [showNotice]);

  const fitMonitor = useCallback(
    async (div: number): Promise<boolean> => {
      before.current ??= { bottom: bottomRef.current };
      const mons = await api.monitors();
      const pos = await win.outerPosition();
      const m = mons.find((r) => pos.x >= r.x && pos.x < r.x + r.w && pos.y >= r.y && pos.y < r.y + r.h) ?? mons[0];
      if (!m) throw new Error("모니터를 찾을 수 없습니다");
      const dpr = await win.scaleFactor();
      const w = Math.floor(m.w / div);
      const h = Math.floor(m.h / div) - Math.round(TOOLBAR * dpr) - 2 * Math.round(BORDER * dpr);
      return setHoleSize(w, h, { x: m.x + Math.floor((m.w - w) / 2), y: m.y + Math.floor((m.h - h) / 2) });
    },
    [setHoleSize],
  );

  const fitFullMonitor = useCallback(async (): Promise<boolean> => {
    const mons = await api.monitors();
    const pos = await win.innerPosition();
    const m = mons.find((r) => pos.x >= r.x && pos.x < r.x + r.w && pos.y >= r.y && pos.y < r.y + r.h) ?? mons[0];
    if (!m) throw new Error("모니터를 찾을 수 없습니다");
    // 녹화 영역부터 정한다. 정하지 못하면 앞의 틀과 창이 그대로 남아, 툴바 띠만 한 크기로 녹화하지 않는다.
    await api.setFullCapture(m);
    before.current ??= { bottom: bottomRef.current };
    detached.current = null;
    frameOverride.current = null;
    fullRef.current = m;
    areaSize.current = { w: m.w, h: m.h };
    setFullMonitor(m);
    // 창으로 모니터를 통째로 덮지 않는다. 모니터만 한 창이 맨 위에 있으면 (구멍을 뚫어 놓아도) 웹 브라우저 같은
    // 프로그램이 자기가 가려진 줄 알고 화면 그리기를 멈춰, 동영상이 멈추거나 나오지 않는다.
    // 녹화 영역은 set_full_capture가 정하므로 창은 툴바만 담는 띠로 화면 위 가운데에 둔다.
    await win.setPosition(new PhysicalPosition(m.x, m.y));
    const dpr = await win.scaleFactor();
    const w = Math.min(m.w, Math.round(FLOAT_BAR * dpr));
    await win.setSize(new PhysicalSize(w, Math.round(FULL_WIN_H * dpr)));
    await win.setPosition(new PhysicalPosition(m.x + Math.round((m.w - w) / 2), m.y));
    return true;
  }, []);

  /**
   * 녹화 틀을 기본 크기로 지금 모니터 가운데에 놓는다 (되돌리기 단추, 영역 목록의 "기본 영역").
   * 예전 자리로 돌아가면 그 자리가 잘못 잡혔을 때 또 곤란해서, 늘 같은 기본 자리로 돌린다.
   */
  const resetFrame = useCallback(async (): Promise<boolean> => {
    // 툴바가 있는 모니터 (전체 화면이면 그 모니터)
    const mons = await api.monitors();
    const pos = await win.innerPosition();
    const bar = layoutRef.current?.bar;
    const cx = pos.x + (bar ? bar.x + Math.round(bar.w / 2) : 0);
    const cy = pos.y + (bar ? bar.y : 0);
    const m = mons.find((r) => cx >= r.x && cx < r.x + r.w && cy >= r.y && cy < r.y + r.h) ?? mons[0];
    if (!m) throw new Error("모니터를 찾을 수 없습니다");
    await disableFull();
    const now = bottomRef.current;
    const toolbarBottom = before.current?.bottom ?? now;
    // 툴바를 옮기지 못했으면 지금 자리에 둔다 (이유는 settingsSync가 알린다)
    if (toolbarBottom !== now)
      bottomRef.current = (await saveSettings({ recToolbarBottom: toolbarBottom })) ? toolbarBottom : now;
    // 먼저 그 모니터로 옮겨 배율을 얻은 뒤 크기를 정한다
    await win.setPosition(new PhysicalPosition(m.x, m.y));
    const dpr = await win.scaleFactor();
    const w = Math.min(m.w, Math.round(DEFAULT_W * dpr));
    const h = Math.min(m.h, Math.round(DEFAULT_H * dpr));
    frameOverride.current = null;
    await win.setSize(new PhysicalSize(w, h));
    await win.setPosition(new PhysicalPosition(m.x + Math.round((m.w - w) / 2), m.y + Math.round((m.h - h) / 2)));
    await syncLayout();
    before.current = null;
    return true;
  }, [saveSettings, disableFull, syncLayout]);

  const chooseWindow = useCallback(async () => {
    if (recording) return;
    try {
      const choices = await api.captureWindows();
      if (!choices.length) return showNotice("녹화할 수 있는 창이 없습니다");
      setWindowChoices(choices);
    } catch (e) {
      showNotice(errText(e));
    }
  }, [recording, showNotice]);

  const fitWindow = useCallback((target: CaptureWindow) => changeArea(async () => {
    const { rect, activated } = await api.captureWindowBounds(target.id, target.pid);
    return fitRect(rect, activated);
  }), [changeArea, fitRect]);

  const chooseArea = useCallback(async () => {
    if (recording) return;
    cancelStart();
    try { await api.beginAreaSelection(); }
    catch (e) { showNotice(errText(e)); }
  }, [recording, cancelStart, showNotice]);

  useEffect(() => {
    const un = listen<Rect>("area-selected", (e) => { void changeArea(() => fitRect(e.payload)); });
    return () => { void un.then((f) => f()); };
  }, [changeArea, fitRect]);

  // 키보드: 방향키 이동, Ctrl+1~4 위치 불러오기, Ctrl+Shift+1~4 위치 저장
  useEffect(() => {
    const onKey = async (e: KeyboardEvent) => {
      if (!settings || !layout) return;
      if (startPending.current) return;
      if (e.key === "Escape" && countdownTimer.current !== null) {
        e.preventDefault();
        cancelCountdown();
        return;
      }
      // 입력칸·목록에서 누른 키는 그 칸의 것이다 (목록에서 방향키로 고르는데 창이 움직이지 않게).
      // 다만 목록과 체크박스는 고른 뒤에도 초점이 남고 Ctrl+숫자를 쓰지 않으므로, 위치 단축키는 거기서도 받는다.
      const target = e.target as HTMLInputElement;
      const picker = target.tagName === "SELECT" || (target.tagName === "INPUT" && target.type === "checkbox");
      const slot = recording ? null : positionKey(e);
      if (picker ? slot === null : ["INPUT", "TEXTAREA"].includes(target.tagName)) return;
      if (!recording && e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        if (!e.repeat) await chooseWindow();
        return;
      }
      if (!recording && e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === "d") {
        e.preventDefault();
        if (!e.repeat) await chooseArea();
        return;
      }
      if (recording && e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (!e.repeat && !(settings.recGlobalSnapshotHotkey && await api.recSnapshotGlobalActive()))
          await saveRecordingImage();
        return;
      }
      const arrows: Record<string, [number, number]> = {
        ArrowLeft: [-1, 0],
        ArrowRight: [1, 0],
        ArrowUp: [0, -1],
        ArrowDown: [0, 1],
      };
      const dir = arrows[e.key];
      if (dir) {
        if (fullMonitor) return;
        if (recording && settings.ignoreArrowKeysWhileRecording) return;
        e.preventDefault();
        accel.current = e.repeat && settings.recArrowKeyAccel ? Math.min(accel.current + 1, 40) : 0;
        const step = 1 + Math.floor(accel.current / 2);
        const pos = await win.outerPosition();
        await win.setPosition(new PhysicalPosition(pos.x + dir[0] * step, pos.y + dir[1] * step));
        return;
      }
      if (slot !== null) {
        e.preventDefault();
        // 누르고 있는 동안 같은 위치를 거듭 저장하지 않는다
        if (e.shiftKey && e.repeat) return;
        const n = slot - 1;
        const positions = [...settings.savedPositions];
        while (positions.length < 4) positions.push(null);
        if (e.shiftKey) {
          // 막 고른 영역을 적용하는 중이면 끝난 뒤의 자리를 저장한다. 적용하지 못한 까닭은 changeArea가 알린다.
          if (!(await area.settled())) return;
          // 전체 화면에서는 창이 툴바 띠일 뿐이라 저장할 틀 위치가 없다
          if (fullRef.current) return showNotice("전체 화면에서는 위치를 저장할 수 없습니다");
          const { hole } = layoutRef.current ?? layout;
          const pos = await win.outerPosition();
          positions[n] = [pos.x + hole.x, pos.y + hole.y, hole.w, hole.h];
          if (await saveSettings({ savedPositions: positions })) showNotice(`위치 ${n + 1}에 저장했습니다`);
        } else if (positions[n]) {
          const [x, y, w, h] = positions[n]!;
          await changeArea(() => setHoleSize(w, h, { x, y }));
        } else {
          showNotice(`저장된 위치 ${n + 1}이 없습니다 (Ctrl+Shift+${n + 1}로 저장)`);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [settings, layout, recording, saveSettings, area, changeArea, setHoleSize, showNotice, saveRecordingImage, chooseWindow, chooseArea, fullMonitor]);

  /** 편집 창에서 파일 열기. 녹화 틀은 숨었다가, 취소하면 다시 나온다. */
  const openFiles = async () => {
    cancelStart();
    await win.hide();
    const main = await WebviewWindow.getByLabel("main");
    await main?.show();
    await main?.setFocus();
    await emitTo("main", "open-files");
  };

  /** ☰ 메뉴: 편집 창에서 대화상자를 연다. 녹화 틀은 숨었다가, 취소하면 다시 나온다. */
  const openMenu = async (name: string) => {
    cancelStart();
    await win.hide();
    const main = await WebviewWindow.getByLabel("main");
    await main?.show();
    await main?.setFocus();
    await emitTo("main", "open-dialog", name);
  };

  const openSettings = async () => {
    cancelStart();
    await win.hide();
    const main = await WebviewWindow.getByLabel("main");
    await main?.show();
    await main?.setFocus();
    await emitTo("main", "open-settings");
  };

  // 하나가 아직 읽는 중이어도 이미 실패한 쪽의 오류와 다시 시도를 먼저 보여 준다.
  const loadState =
    !settings && loadError !== null ? { what: "설정", error: loadError }
    : (!layout || layoutLost) && layoutError !== null ? { what: "녹화 틀", error: layoutError }
    : { what: settings ? "녹화 틀" : "설정", error: null };
  // 녹화 중에는 배치에 실패해도 정지 단추를 그대로 둔다.
  if (!layout || !settings || (layoutLost && !recording))
    return (
      <LoadPanel
        layout={layoutLost ? null : layout}
        {...loadState}
        onRetry={retryLoad}
        onClose={() => {
          cancelStart();
          void win.close().catch((e) => (settings ? setLayoutError : setLoadError)(errText(e)));
        }}
      />
    );
  const { dpr, hole, t, b, mode } = layout;
  const css = (v: number) => v / dpr;
  const frameStyle = layout.frame
    ? ({
        top: css(layout.frame.y),
        left: css(layout.frame.x),
        width: css(layout.frame.w),
        height: css(layout.frame.h),
        borderWidth: css(b),
        "--b": `${css(b)}px`,
      } as React.CSSProperties)
    : undefined;
  const barStyle = { left: css(layout.bar.x), top: css(layout.bar.y), width: css(layout.bar.w), height: css(t) };
  const grip = (dir: ResizeDir) => (e: React.MouseEvent) => {
    if (e.button !== 0 || recording || preparing || mode !== "normal") return;
    e.preventDefault();
    before.current = null;
    if (settings.useSemiTransparency) setResizing(true);
    if (settings.useMagnifier) void api.startMagnifier(layout.dpr).catch((error) => showNotice(errText(error)));
    void win.startResizeDragging(dir).catch((error) => { setResizing(false); showNotice(errText(error)); });
  };
  const state = recording ? (status?.paused ? "paused" : "recording") : "idle";
  // 툴바 너비에 따라 단계적으로 줄인다. (기준은 각 단계 버튼들이 다 들어가는 너비)
  //  1120 이상: 모두 / 820 이상: 열기, 설정은 ☰ 메뉴로 (MP4 저장·녹음·커서 스위치는 남는 자리만큼 보인다)
  //  620 이상: 단축키 글자를 빼고 영역은 아이콘만 / 그보다 좁으면: 영역·FPS 모두 아이콘 버튼
  const barW = css(layout.bar.w);
  const wide = barW >= 1120;
  const withHotkey = barW >= 820;
  const small = barW >= 620;
  const timerText = barW >= 520;
  // 되돌리기 단추 글자는 조금 더 좁을 때까지 보여 준다 (작게 드래그한 영역에서도 알아보게)
  const restoreText = barW >= 480;
  const captureSize = fullMonitor ?? hole;
  const presetValue = settings.sizePresets.findIndex(([w, h]) => w === captureSize.w && h === captureSize.h);
  // 녹음(PC 소리)은 바로 저장하는 MP4에만 들어간다: 녹음을 켜면 MP4 저장도 켜고, MP4 저장을 끄면 녹음도 끈다
  const soundOn = settings.recDirectSave && settings.recDirectSaveAudio;
  const timerMs = status?.timerMs ?? null;
  const elapsed = status?.elapsedMs ?? 0;
  const duration = timerLabel(recording ? (timerMs === null ? null : timerMs / 1000) : selectedSec);
  const timerTitle = invalidTimer ? "1초 이상 입력해 주세요. 분과 초는 각각 59까지입니다." : `녹화 타이머 · ${duration} (이번 녹화만)`;
  // MP4를 켤 때는 소리 값을 보내지 않는다. 다른 창이 바꾼 소리를 아직 못 읽은 화면 값으로 덮지 않는다.
  const setDirect = (on: boolean) =>
    saveSettings(on ? { recDirectSave: true } : { recDirectSave: false, recDirectSaveAudio: false });
  const setSound = (on: boolean) =>
    saveSettings(on ? { recDirectSave: true, recDirectSaveAudio: true } : { recDirectSaveAudio: false });
  const setCursor = (on: boolean) => saveSettings({ captureCursor: on });
  // 틀에서 떼어 둔 툴바는 끌어도 창 전체가 움직이므로 끌기를 막는다
  const drag = mode === "normal" ? "" : undefined;

  // 영역·FPS 목록. 넓으면 글자가 보이는 칸, 좁으면 아이콘 버튼 위에 투명하게 겹친다.
  // 영역 목록에는 녹화할 곳과 해상도(직접 입력, 저장해 둔 크기)가 함께 있다.
  const areaSelect = (
    <select
      className="narrow"
      value=""
      onChange={(e) => {
        const v = e.target.value;
        if (v === "window") chooseWindow();
        else if (v === "area") chooseArea();
        else if (v === "full") void changeArea(fitFullMonitor);
        else if (v === "half") void changeArea(() => fitMonitor(2));
        else if (v === "quarter") void changeArea(() => fitMonitor(4));
        else if (v === "default") void changeArea(resetFrame);
        else if (v === "custom") setSizeDraft({ w: String(captureSize.w), h: String(captureSize.h), edited: false });
        else if (v === "add") {
          if (!settings.sizePresets.some(([w, h]) => w === captureSize.w && h === captureSize.h))
            saveSettings({ sizePresets: [...settings.sizePresets, [captureSize.w, captureSize.h]] });
        } else if (v === "remove" && presetValue >= 0) {
          saveSettings({ sizePresets: settings.sizePresets.filter((_, i) => i !== presetValue) });
        } else if (v.startsWith("size:")) {
          const [w, h] = settings.sizePresets[Number(v.slice(5))];
          void changeArea(() => resizeFrame(w, h));
        }
      }}
    >
      <option value="" hidden>
        {fullMonitor ? "전체" : "영역"}
      </option>
      <option value="default">기본 영역 (화면 가운데)</option>
      <option value="window">창 찾아 맞추기 (Ctrl+Shift+F)</option>
      <option value="area">영역 드래그 선택 (Ctrl+Shift+D)</option>
      <option value="full">모니터 전체 화면</option>
      <option value="half">모니터 절반</option>
      <option value="quarter">모니터 1/4</option>
      <optgroup label={`해상도 (지금 ${captureSize.w} × ${captureSize.h})`}>
        <option value="custom">해상도 직접 입력…</option>
        {settings.sizePresets.map(([w, h], i) => (
          <option key={i} value={`size:${i}`}>
            {w} × {h}
          </option>
        ))}
        <option value="add">현재 크기를 목록에 추가</option>
        {presetValue >= 0 && <option value="remove">현재 크기를 목록에서 삭제</option>}
      </optgroup>
    </select>
  );
  const fpsSelect = (
    <select
      className="fps-narrow"
      value={settings.fps}
      onChange={(e) => {
        if (e.target.value === "custom") return setFpsDraft(String(settings.fps));
        saveSettings({ fps: Math.round(Number(e.target.value)) });
      }}
    >
      {FPS_LIST.map((f) => (
        <option key={f} value={f}>
          {f} FPS
        </option>
      ))}
      {!FPS_LIST.includes(settings.fps) && <option value={settings.fps}>{settings.fps} FPS</option>}
      <option value="custom">직접 입력…</option>
    </select>
  );
  const pick = (icon: React.ReactNode, title: string, iconOnly: boolean, select: React.ReactNode, showIcon = true) =>
    iconOnly ? (
      <label className="rec-btn icon menu" title={title}>
        {icon}
        {select}
      </label>
    ) : (
      <label className="rec-dd" title={title}>
        {showIcon && icon}
        {select}
        <IconChevronDown size={14} className="chev" />
      </label>
    );

  const toggle = (icon: React.ReactNode, name: string, title: string, on: boolean, set: (on: boolean) => void) => (
    <label className="rec-switch" title={title}>
      {icon}
      <span>{name}</span>
      <input type="checkbox" checked={on} onChange={(e) => set(e.target.checked)} />
      <i />
    </label>
  );

  // 스위치를 앞에서부터 차례로 드러낸다 (모양은 recorder.css).
  // 자리가 조금 생기면 첫 스위치가 이름 없이 "아이콘 토글"로 나오고, 넓어질수록 이름이 "M…"부터 드러난다.
  // 이름이 다 보인 뒤 남는 자리가 생기면 그다음 스위치가 같은 식으로 나온다. 좁아질 때는 거꾸로.
  // 안 보이는 스위치도 ☰ 메뉴에는 늘 있다.
  const reveal = (items: React.ReactNode[]): React.ReactNode =>
    items.length === 0 ? null : (
      <>
        {/* 너비 0인 첫 칸: 이게 있어야 자리가 없을 때 묶음이 아랫줄로 넘어가 통째로 가려진다 */}
        <i className="rec-wrap" />
        <span className="rec-group" data-tauri-drag-region={drag}>
          {items[0]}
          <span className="rec-more" data-tauri-drag-region={drag}>
            {reveal(items.slice(1))}
          </span>
        </span>
      </>
    );

  // 녹화 틀의 가운데는 실제로 뚫려 있어 영역·FPS와 같은 기본 목록을 쓴다.
  const timerPicker = (
    <label className={`rec-duration ${timerText ? "rec-dd" : "rec-btn icon"}${timerSec === null ? "" : " timed"}`} title={timerTitle}>
      {(small || !timerText) && <IconClock size={16} />}
      {timerText && <>{duration}<IconChevronDown size={14} className="chev" /></>}
      <select
        aria-label="녹화 타이머"
        value={timerSec ?? ""}
        disabled={preparing || countdown !== null}
        onChange={(e) => {
          const v = e.target.value;
          if (v === "custom") setTimerDraft(timerFields(timerSec ?? 0));
          else setTimerSec(v === "" ? null : Number(v));
        }}
      >
        <option value="">무제한</option>
        {TIMER_PRESETS.map((sec) => <option key={sec} value={sec}>{timerLabel(sec)}</option>)}
        {timerSec !== null && !TIMER_PRESETS.includes(timerSec) && <option value={timerSec}>{timerLabel(timerSec)}</option>}
        <option value="custom">직접 입력…</option>
      </select>
    </label>
  );

  const editSize = (part: { w?: string; h?: string }) => {
    if (sizeDraft) setSizeDraft({ ...sizeDraft, ...part, edited: true });
  };
  const commitSize = () => {
    if (!sizeDraft) return;
    const size = readSize(sizeDraft);
    closeSize(sizeDraft);
    if (size) void applySize(...size);
    else showNotice(SIZE_HINT);
  };
  const commitFps = () => {
    if (fpsDraft === null) return;
    const fps = readFps(fpsDraft);
    setFpsDraft(null);
    if (fps !== null) void saveSettings({ fps });
    else showNotice(FPS_HINT);
  };

  return (
    <div className={`rec ${state} ${resizing ? "resizing" : ""}`}>
      <div
        ref={barRef}
        className={`rec-toolbar ${small ? "" : "compact"} ${timerDraft ? "edit-time" : ""} ${mode === "normal" ? (bottom ? "bottom" : "") : mode === "full" ? "float top" : "float"}`}
        style={barStyle}
        data-tauri-drag-region={drag}
        onChange={(e) => {
            // 전체 화면: 스위치·목록을 쓰고 나면 포커스를 놓아 준다. 포커스가 남으면 "쓰는 중"으로 보여
            // 툴바가 다시 숨지 않고 화면 위를 계속 가렸다.
            const t = e.target as HTMLInputElement;
            if (mode === "full" && (t.tagName === "SELECT" || t.type === "checkbox")) t.blur();
        }}
        onMouseDownCapture={(e) => {
          if (e.button !== 0 || mode !== "normal" || !(e.target as HTMLElement).hasAttribute("data-tauri-drag-region")) return;
          before.current = null;
          if (settings.useSemiTransparency) setResizing(true);
        }}
        onMouseEnter={() => {
          hover.current = true;
          window.clearTimeout(hideTimer.current);
        }}
        onMouseLeave={() => {
          hover.current = false;
          if (fullMonitor) scheduleHide(600);
        }}
        onBlur={() => fullMonitor && !hover.current && scheduleHide(600)}
      >
        {mode === "normal" && (
          <span className="rec-grip" data-tauri-drag-region={drag} title="끌어서 옮기기">
            <IconGripVertical size={16} />
          </span>
        )}
        <button
          className={`rec-btn record ${recording ? "on" : ""}`}
          disabled={!recording && !preparing && !canceling && invalidTimer}
          aria-busy={canceling && !recording}
          onClick={toggleRecord}
          title={`${recording ? "정지" : preparing ? "녹화 준비 취소" : canceling ? "녹화 준비를 취소하는 중" : countdown !== null ? "카운트다운 취소" : "녹화"} (${settings.hotkeyRecord}) · ${timerTitle}${warning ? " · " + warning.message : ""}`}
        >
          {warning ? <IconAlertTriangleFilled size={16} color="#fde68a" aria-label={warning.message} /> :
            recording || preparing || countdown !== null ? <IconPlayerStopFilled size={14} /> :
              canceling ? <IconClock size={14} /> : <span className="dot" />}
          {recording ? "정지" : preparing ? "준비 취소" : canceling ? "취소 중…" : countdown !== null ? `${countdown}초…` : "녹화"}
          {withHotkey && countdown === null && (recording || !canceling) && <small>{settings.hotkeyRecord}</small>}
        </button>
        <button
          ref={pauseBtn}
          className={`rec-btn icon ${status?.paused ? "on" : ""}`}
          disabled={!recording}
          onClick={() => api.recPause()}
          title={`일시정지 (${settings.hotkeyPause})`}
        >
          <IconPlayerPause size={18} />
        </button>
        {recording && (
          <button className="rec-btn icon" onClick={saveRecordingImage} title="현재 화면을 PNG로 저장 (Ctrl+S)">
            <IconCamera size={18} />
          </button>
        )}
        {!recording && (small || (!choosingAreaOrFps && !timerDraft)) && (
          <button className={`rec-btn restore ${restoreText ? "" : "icon"}`} disabled={preparing} onClick={() => void changeArea(resetFrame)} title="녹화 틀을 기본 크기로 화면 가운데에 되돌리기">
            <IconArrowBackUp size={16} />
            {restoreText && "되돌리기"}
          </button>
        )}
        {/* 가운데 칸: 자리가 모자라면 여기만 잘려서 오른쪽 닫기 버튼은 늘 보인다 */}
        <div className="rec-mid" data-tauri-drag-region={drag} inert={preparing}>
          {recording ? (
            <>
              <span className="rec-timer" title={`${timerTitle} · 녹화한 시간 ${recordingTime(elapsed)}`} data-tauri-drag-region={drag}>
                {timerMs === null ? recordingTime(elapsed) : `남은 ${remainingTime(timerMs - elapsed)}`}
              </span>
              <span className={`rec-info${warning ? " space-low" : ""}`} title={warning?.message} data-tauri-drag-region={drag}>
                {warning?.message ?? (settings.recDirectSave && settings.recDirectOnly ? "MP4만 저장" : `${status?.frames ?? 0}장 · ${status?.memoryMb ?? 0}MB`)}
              </span>
            </>
          ) : timerDraft ? (
            <span className="rec-size rec-time-edit" title={invalidTimer ? timerTitle : "녹화 타이머 (Enter로 적용, Esc로 취소)"}
              onKeyDown={(e) => {
                if (e.key === "Escape") setTimerDraft(null);
                if (e.key === "Enter" && e.target instanceof HTMLInputElement) applyTimer();
              }}
            >
              {small && <IconClock size={16} />}
              {([["hours", "시간"], ["minutes", "분"], ["seconds", "초"]] as const).map(([key, unit]) => (
                <label key={key}>
                  <input
                    aria-label={`녹화 타이머 ${unit}`}
                    aria-invalid={key !== "hours" && Number(timerDraft[key]) > 59}
                    autoFocus={key === "minutes"}
                    inputMode="numeric"
                    maxLength={2}
                    placeholder="0"
                    value={timerDraft[key]}
                    onFocus={(e) => e.target.select()}
                    onChange={(e) => {
                      if (/^\d{0,2}$/.test(e.target.value)) setTimerDraft({ ...timerDraft, [key]: e.target.value });
                    }}
                  /> {unit}
                </label>
              ))}
              <button className="rec-btn icon small" disabled={invalidTimer} onClick={applyTimer} title="타이머 적용 (Enter)">
                <IconCheck size={15} />
              </button>
              <button className="rec-btn icon small" onClick={() => setTimerDraft(null)} title="타이머 취소 (Esc)">
                <IconX size={15} />
              </button>
            </span>
          ) : (
            <>
              {!choosingAreaOrFps && timerPicker}
              {small && !choosingAreaOrFps && <span className="rec-sep" />}
              {!sizeDraft &&
                pick(
                  <IconMarquee2 size={16} />,
                  `녹화할 곳·해상도 정하기 (지금: ${fullMonitor ? "전체 화면, " : ""}${captureSize.w} × ${captureSize.h})`,
                  !withHotkey,
                  areaSelect,
                )}
              {sizeDraft && (
                <span className="rec-size" title="녹화 영역 크기 (Enter로 적용, Esc로 취소)">
                  <input
                    autoFocus
                    value={sizeDraft.w}
                    onChange={(e) => editSize({ w: e.target.value })}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") commitSize();
                      else if (e.key === "Escape") setSizeDraft(null);
                    }}
                  />
                  ×
                  <input
                    value={sizeDraft.h}
                    onChange={(e) => editSize({ h: e.target.value })}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") commitSize();
                      else if (e.key === "Escape") setSizeDraft(null);
                    }}
                  />
                  <button className="rec-btn icon small" onClick={commitSize} title="적용">
                    <IconCheck size={14} />
                  </button>
                  <button className="rec-btn icon small" onClick={() => setSizeDraft(null)} title="취소 (Esc)">
                    <IconX size={14} />
                  </button>
                </span>
              )}
              {!sizeDraft &&
                (fpsDraft !== null ? (
                  <span className="rec-size" title="FPS (1~100), Enter로 적용, Esc로 취소">
                    <input
                      autoFocus
                      value={fpsDraft}
                      onChange={(e) => setFpsDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") commitFps();
                        else if (e.key === "Escape") setFpsDraft(null);
                      }}
                    />
                    FPS
                    <button className="rec-btn icon small" onClick={commitFps} title="적용">
                      <IconCheck size={14} />
                    </button>
                    <button className="rec-btn icon small" onClick={() => setFpsDraft(null)} title="취소 (Esc)">
                      <IconX size={14} />
                    </button>
                  </span>
                ) : (
                  pick(<IconGauge size={16} />, `초당 프레임 수 ${settings.fps} FPS`, !small, fpsSelect, false)
                ))}
            </>
          )}

        </div>
        {/* 빈칸(끌어서 옮기는 자리). 쉬는 중에는 여기에 스위치를 놓는다 (자리가 모자라면 줄어든다, 위 reveal). */}
        <span className="rec-spacer" data-tauri-drag-region={drag} inert={preparing}>
          {!recording &&
            reveal([
              toggle(<IconMovie size={16} />, "MP4 저장", "녹화하면서 MP4 파일로 바로 저장", settings.recDirectSave, setDirect),
              toggle(<IconVolume size={16} />, "녹음", "PC에서 나는 소리도 MP4에 넣기 (MP4 저장이 함께 켜집니다)", soundOn, setSound),
              toggle(<IconPointer size={16} />, "커서", "마우스 커서 녹화", settings.captureCursor, setCursor),
            ])}
        </span>
        {windowChoices && !recording && !preparing && (
          <select
            className="rec-select"
            autoFocus
            value=""
            aria-label="녹화할 창 선택"
            onBlur={() => setWindowChoices(null)}
            onKeyDown={(e) => { if (e.key === "Escape") setWindowChoices(null); }}
            onChange={(e) => {
              const target = windowChoices[Number(e.target.value)];
              setWindowChoices(null);
              if (target) void fitWindow(target);
            }}
          >
            <option value="">창 선택…</option>
            {windowChoices.map((c, i) => <option key={`${c.id}-${c.pid}`} value={i}>{c.title}</option>)}
          </select>
        )}
        {wide && (
          <>
            <button className="rec-btn icon ghost" disabled={recording || preparing} onClick={openFiles} title="파일 열기 (GIF·동영상·이미지)">
              <IconFolderOpen size={18} />
            </button>
            <button className="rec-btn icon ghost" disabled={recording || preparing} onClick={openSettings} title="설정">
              <IconSettings size={18} />
            </button>
          </>
        )}
        <label className={`rec-btn icon ghost menu ${recording || preparing ? "disabled" : ""}`} title="메뉴">
          <IconMenu2 size={18} />
          <select
            value=""
            disabled={recording || preparing}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "open") openFiles();
              else if (v === "window") chooseWindow();
              else if (v === "area") chooseArea();
              else if (v === "full") void changeArea(fitFullMonitor);
              else if (v === "default") void changeArea(resetFrame);
              else if (v === "settings") openSettings();
              else if (v === "mp4") setDirect(!settings.recDirectSave);
              else if (v === "sound") setSound(!soundOn);
              else if (v === "cursor") setCursor(!settings.captureCursor);
              else if (v) openMenu(v);
            }}
          >
            <option value="">메뉴</option>
            <option value="open">파일 열기…</option>
            <option value="window">창 찾아 맞추기 (Ctrl+Shift+F)</option>
            <option value="area">영역 드래그 선택 (Ctrl+Shift+D)</option>
            <option value="full">모니터 전체 화면</option>
            <option value="default">기본 영역 (화면 가운데)</option>
            <option value="newBlank">빈 이미지/영상 만들기…</option>
            <option value="collage">콜라주…</option>
            <option value="manage">파일 관리…</option>
            <option value="mp4">MP4 저장: {settings.recDirectSave ? "켜짐 → 끄기" : "꺼짐 → 켜기"}</option>
            <option value="sound">녹음 (PC 소리): {soundOn ? "켜짐 → 끄기" : "꺼짐 → 켜기"}</option>
            <option value="cursor">커서 녹화: {settings.captureCursor ? "켜짐 → 끄기" : "꺼짐 → 켜기"}</option>
            <option value="settings">설정…</option>
          </select>
        </label>
        <button className="rec-btn icon ghost" disabled={recording} onClick={() => win.minimize()} title={recording ? "녹화 중에는 최소화할 수 없습니다" : "최소화"}>
          <IconMinus size={18} />
        </button>
        <button className="rec-btn icon ghost close" disabled={recording} onClick={() => { cancelStart(); void win.close(); }} title={recording ? "녹화 중에는 닫을 수 없습니다" : "닫기 (편집 창으로 돌아갑니다)"}>
          <IconX size={18} />
        </button>
        {/* 틀이 좁으면 툴바 가운데에 자리가 없어서, 알림은 녹화·일시정지 버튼 오른쪽을 덮어 띄운다. 누르면 닫힌다. */}
        {(notice || spaceMessage) && (
          <div
            className={`rec-notice${notice ? "" : " space-banner"}${!notice && warning?.urgent ? " urgent" : ""}`}
            role="alert"
            title={notice ?? spaceMessage ?? ""}
            onClick={() => notice ? setNotice(null) : setSpaceBanner(false)}
            style={{ left: pauseBtn.current ? pauseBtn.current.offsetLeft + pauseBtn.current.offsetWidth + 6 : 84 }}
          >
            {notice ?? spaceMessage}
          </div>
        )}
      </div>

      {/* 전체 화면에서 툴바를 숨기면 위 가운데에 손잡이만 남는다. 마우스를 대면 툴바가 내려온다. */}
      {mode === "full" && !layout.barShown && (
        <div
          className="rec-handle"
          title="마우스를 대면 툴바가 나옵니다"
          style={{ left: css(layout.bar.x + (layout.bar.w - HANDLE_W * dpr) / 2), width: HANDLE_W, height: HANDLE_H }}
          onMouseEnter={() => {
            setBarOpen(true);
            scheduleHide(2500);
          }}
        />
      )}

      {/* 카운트다운은 녹화 단추에 "N초…"로 보인다. 녹화 구멍 안은 창에서 잘려 나가 아무것도 그려지지 않는다. */}
      {frameStyle && (
        <div className="rec-frame" style={frameStyle}>
          {/* 테두리를 잡고 크기를 바꾼다 */}
          <div className="grip n" onMouseDown={grip("North")} />
          <div className="grip s" onMouseDown={grip("South")} />
          <div className="grip e" onMouseDown={grip("East")} />
          <div className="grip w" onMouseDown={grip("West")} />
          <div className="grip ne" onMouseDown={grip("NorthEast")} />
          <div className="grip nw" onMouseDown={grip("NorthWest")} />
          <div className="grip se" onMouseDown={grip("SouthEast")} />
          <div className="grip sw" onMouseDown={grip("SouthWest")} />
        </div>
      )}
    </div>
  );
}
