// 필터 화면 (F): 여러 필터를 골라 지금 프레임으로 미리 보고, 선택 프레임이나 전체에 적용한다.

import { MutableRefObject, useContext, useEffect, useRef, useState } from "react";
import { IconEye } from "@tabler/icons-react";
import { api, Filter, FrameInfo, frameUrl, hexToRgb, previewMaxW, Region } from "./api";
import { Check, isModalOpen } from "./dialogs";
import { confirmAsk, promptAsk } from "./ask";
import SidePanel from "./SidePanel";
import { ColorInput, defaultScope, Field, FrameContext, PanelFoot, Scope, ScopePicker, scopeSel, Section, Slider, usePngPreview, useReportDirty } from "./Panel";

type Kind = Filter["kind"];

interface Param {
  key: string;
  label: string;
  min: number;
  max: number;
  step?: number;
  def: number;
  unit?: string;
}

interface Def {
  kind: Kind;
  label: string;
  params?: Param[];
  colors?: { key: string; label: string; def: string }[];
  checks?: { key: string; label: string; def: boolean }[];
  /** 일부 영역에만 쓸 수 있는 필터 */
  region?: boolean;
  /** 영역이 꼭 있어야 하는 필터 (지우개) */
  regionRequired?: boolean;
  /** 화면 값 → Rust 값으로 바꿀 때 더 손볼 것 */
  build?: (f: Record<string, unknown>) => void;
  hint?: string;
}

const DEFS: Def[] = [
  { kind: "brightness", label: "밝기", params: [{ key: "value", label: "", min: -100, max: 100, def: 20 }] },
  { kind: "contrast", label: "대비", params: [{ key: "value", label: "", min: -100, max: 100, def: 20 }] },
  { kind: "gamma", label: "감마", params: [{ key: "value", label: "", min: 0.1, max: 3, step: 0.05, def: 1.2 }] },
  { kind: "saturation", label: "채도", params: [{ key: "value", label: "", min: -100, max: 100, def: 30 }] },
  { kind: "temperature", label: "색온도", params: [{ key: "value", label: "", min: -100, max: 100, def: 30 }] },
  { kind: "grayscale", label: "흑백" },
  { kind: "sepia", label: "세피아", params: [{ key: "amount", label: "", min: 0, max: 100, def: 100 }] },
  { kind: "invert", label: "색 반전" },
  { kind: "monotone", label: "모노톤", colors: [{ key: "color", label: "색", def: "#4f8cff" }] },
  {
    kind: "duotone",
    label: "듀오톤",
    colors: [
      { key: "dark", label: "어두운 색", def: "#1b1464" },
      { key: "light", label: "밝은 색", def: "#ffcf5c" },
    ],
  },
  { kind: "sharpen", label: "선명하게", params: [{ key: "amount", label: "", min: 0, max: 100, def: 40 }] },
  { kind: "blur", label: "흐리게", region: true, params: [{ key: "radius", label: "반경", min: 1, max: 50, def: 6 }] },
  { kind: "mosaic", label: "모자이크", region: true, params: [{ key: "size", label: "칸 크기", min: 2, max: 80, def: 12 }] },
  { kind: "vignette", label: "비네팅", params: [{ key: "amount", label: "", min: 0, max: 100, def: 60 }] },
  {
    kind: "tiltShift",
    label: "틸트시프트",
    params: [
      { key: "center", label: "위치", unit: "%", min: 0, max: 100, def: 50 },
      { key: "band", label: "또렷한 폭", unit: "%", min: 5, max: 100, def: 30 },
      { key: "radius", label: "흐림", min: 1, max: 40, def: 8 },
    ],
  },
  {
    kind: "scanline",
    label: "스캔라인",
    params: [
      { key: "gap", label: "간격", min: 2, max: 10, def: 3 },
      { key: "strength", label: "세기", min: 0, max: 100, def: 40 },
    ],
  },
  {
    kind: "irisBlur",
    label: "배경 흐림",
    params: [
      { key: "cx", label: "가로 위치", unit: "%", min: 0, max: 100, def: 50 },
      { key: "cy", label: "세로 위치", unit: "%", min: 0, max: 100, def: 50 },
      { key: "rx", label: "가로 크기", unit: "%", min: 5, max: 100, def: 30 },
      { key: "ry", label: "세로 크기", unit: "%", min: 5, max: 100, def: 30 },
      { key: "radius", label: "흐림", min: 1, max: 40, def: 8 },
      { key: "feather", label: "번짐", unit: "%", min: 1, max: 200, def: 40 },
    ],
  },
  {
    kind: "curve",
    label: "색상 곡선",
    params: [
      { key: "shadows", label: "어두운 곳", min: 0, max: 255, def: 50 },
      { key: "midtones", label: "중간", min: 0, max: 255, def: 128 },
      { key: "highlights", label: "밝은 곳", min: 0, max: 255, def: 205 },
    ],
  },
  {
    kind: "channels",
    label: "색상 채널",
    params: [
      { key: "brightness", label: "밝기", min: -100, max: 100, def: 0 },
      { key: "red", label: "빨강", min: -100, max: 100, def: 15 },
      { key: "green", label: "녹색", min: -100, max: 100, def: 0 },
      { key: "blue", label: "파랑", min: -100, max: 100, def: 0 },
    ],
  },
  {
    kind: "whiteBalance",
    label: "화이트밸런스",
    checks: [{ key: "auto", label: "자동으로 맞추기", def: true }],
    colors: [{ key: "reference", label: "기준 색 (이 색이 흰색이 됨)", def: "#f0f0e0" }],
    build: (f) => {
      if (f.auto) f.reference = null;
      delete f.auto;
    },
  },
  { kind: "denoise", label: "노이즈 감소", params: [{ key: "strength", label: "", min: 1, max: 3, def: 1 }] },
  {
    kind: "bloom",
    label: "뽀샤시",
    params: [
      { key: "radius", label: "블러", min: 1, max: 40, def: 10 },
      { key: "amount", label: "알파", min: 0, max: 100, def: 50 },
    ],
    checks: [{ key: "shiny", label: "화사하게 (끄면 부드럽게)", def: false }],
  },
  {
    kind: "cartoon",
    label: "카툰 효과",
    params: [
      { key: "edges", label: "윤곽선", min: 0, max: 100, def: 40 },
      { key: "levels", label: "색 단계", min: 2, max: 16, def: 6 },
    ],
  },
  { kind: "print", label: "판화 효과", params: [{ key: "threshold", label: "기준 밝기", min: 0, max: 100, def: 50 }] },
  {
    kind: "ascii",
    label: "아스키 아트",
    params: [{ key: "cell", label: "글자 크기", min: 4, max: 32, def: 10 }],
    checks: [{ key: "color", label: "글자를 원래 색으로", def: false }],
  },
  {
    kind: "afterimage",
    label: "잔상 효과",
    params: [{ key: "strength", label: "", min: 0, max: 95, def: 60 }],
    hint: "적용 범위 안에서 앞 장면을 겹칩니다. 미리보기는 앞 12장까지 사용합니다.",
  },
  {
    kind: "chromaKey",
    label: "크로마키",
    params: [{ key: "range", label: "색상 범위", min: 0, max: 100, def: 30 }],
    colors: [
      { key: "color", label: "크로마키 색상", def: "#00ff00" },
      { key: "replace", label: "대치할 색상", def: "#ffffff" },
    ],
    checks: [
      { key: "adjacent", label: "인접한 영역만 선택", def: false },
      { key: "transparent", label: "투명하게 (끄면 대치할 색상으로)", def: true },
    ],
    build: (f) => {
      if (f.transparent) f.replace = null;
      delete f.transparent;
    },
  },
  { kind: "eraser", label: "지우개", region: true, regionRequired: true, hint: "지울 곳을 미리보기에서 드래그하세요." },
];

/** 필터 분류 (긴 목록을 나눠 보여 준다) */
type Group = "basic" | "tone" | "blur" | "fx";
const GROUPS: [Group, string][] = [
  ["basic", "기본 보정"],
  ["tone", "색감"],
  ["blur", "흐림 · 가리기"],
  ["fx", "특수 효과"],
];
const GROUP_OF: Record<Kind, Group> = {
  brightness: "basic",
  contrast: "basic",
  saturation: "basic",
  temperature: "basic",
  gamma: "basic",
  sharpen: "basic",
  denoise: "basic",
  whiteBalance: "basic",
  curve: "basic",
  channels: "basic",
  grayscale: "tone",
  sepia: "tone",
  invert: "tone",
  monotone: "tone",
  duotone: "tone",
  blur: "blur",
  mosaic: "blur",
  irisBlur: "blur",
  tiltShift: "blur",
  vignette: "blur",
  eraser: "blur",
  bloom: "fx",
  cartoon: "fx",
  print: "fx",
  ascii: "fx",
  scanline: "fx",
  afterimage: "fx",
  chromaKey: "fx",
};
/** 자주 쓰는 보정: 기본 보정 맨 위에 막대로 바로 조절 (0이면 꺼짐) */
const QUICK: Kind[] = ["brightness", "contrast", "saturation", "temperature"];

type RegionMode = "all" | "rect" | "ellipse";

interface State {
  on: Partial<Record<Kind, boolean>>;
  values: Record<string, number | string>;
  /** 영역이 있는 필터(흐리게·모자이크·지우개)가 각자 쓰는 영역 모드 */
  regionModes: Partial<Record<Kind, RegionMode>>;
  /** 예전 저장 설정 호환용 */
  regionMode?: RegionMode;
}

const PRESET_KEY = "opencam.filterPresets";

function initialState(): State {
  const values: State["values"] = {};
  for (const d of DEFS) {
    d.params?.forEach((p) => (values[`${d.kind}.${p.key}`] = p.def));
    d.colors?.forEach((c) => (values[`${d.kind}.${c.key}`] = c.def));
    d.checks?.forEach((c) => (values[`${d.kind}.${c.key}`] = c.def ? 1 : 0));
  }
  for (const k of QUICK) values[`${k}.value`] = 0;
  return { on: {}, values, regionModes: {} };
}

function modeOf(st: State, d: Def): RegionMode {
  const m = st.regionModes[d.kind] ?? st.regionMode ?? (d.regionRequired ? "rect" : "all");
  return d.regionRequired && m === "all" ? "rect" : m;
}

function loadPresets(): Record<string, State> {
  try {
    return JSON.parse(localStorage.getItem(PRESET_KEY) ?? "{}");
  } catch {
    return {};
  }
}

function buildFilters(st: State, region: Region): Filter[] {
  const out: Filter[] = [];
  for (const d of DEFS) {
    if (!st.on[d.kind]) continue;
    const f: Record<string, unknown> = { kind: d.kind };
    d.params?.forEach((p) => (f[p.key] = Number(st.values[`${d.kind}.${p.key}`])));
    d.colors?.forEach((c) => (f[c.key] = hexToRgb(String(st.values[`${d.kind}.${c.key}`]))));
    d.checks?.forEach((c) => (f[c.key] = Number(st.values[`${d.kind}.${c.key}`] ?? (c.def ? 1 : 0)) === 1));
    if (d.region) {
      const m = modeOf(st, d);
      f.region = m === "all" ? null : { ...region, ellipse: m === "ellipse" };
    }
    d.build?.(f);
    out.push(f as unknown as Filter);
  }
  return out;
}

interface Props {
  frame: FrameInfo;
  scale: number;
  /** target: 필터를 쓸 프레임 번호 (빈 목록이면 전체) */
  onApply: (filters: Filter[], target: number[]) => Promise<boolean | void> | void;
  applyRef?: MutableRefObject<(() => Promise<boolean | void> | void) | null>;
  onCancel: () => void;
  onError: (m: string) => void;
}

type RegionDrag =
  | { kind: "new" | "corner"; ax: number; ay: number }
  | { kind: "move"; dx: number; dy: number };

export default function FilterView({ frame, scale, onApply, applyRef, onCancel, onError }: Props) {
  const frames = useContext(FrameContext);
  const [st, setSt] = useState<State>(initialState);
  const [group, setGroup] = useState<Group>("basic");
  const [region, setRegion] = useState<Region>(() => ({
    x: Math.round(frame.width * 0.3),
    y: Math.round(frame.height * 0.3),
    w: Math.round(frame.width * 0.4),
    h: Math.round(frame.height * 0.4),
    ellipse: false,
  }));
  const [preview, setPreview] = useState<string | null>(null);
  const [showOriginal, setShowOriginal] = useState(false);
  const [scope, setScope] = useState<Scope>(() => defaultScope(frames));
  const [presets, setPresets] = useState(loadPresets);
  /** 방금 불러온 저장 설정의 이름 (지우기 단추를 보여 주려고) */
  const [loaded, setLoaded] = useState("");
  const drag = useRef<RegionDrag | null>(null);
  const box = useRef<HTMLDivElement>(null);

  const filters = buildFilters(st, region);
  const target = scopeSel(scope, frames);
  const inScope = !target.length || target.includes(frames.current);
  const history = filters.some((f) => f.kind === "afterimage") ? target : [];
  const key = JSON.stringify([filters, history, inScope]);
  useReportDirty(filters.length > 0);
  const activeRegionDefs = DEFS.filter((d) => d.region && st.on[d.kind] && modeOf(st, d) !== "all");
  const usesRegion = activeRegionDefs.length > 0;
  const previewEllipse = activeRegionDefs.some((d) => modeOf(st, d) === "ellipse");

  const W = frame.width;
  const H = frame.height;
  const maxW = previewMaxW(W, scale);
  // 필터가 바뀌면 잠깐 기다렸다가 미리보기를 새로 만든다. 필터가 하나도 없으면 원본을 보여 준다.
  useEffect(() => {
    if (!inScope || filters.length === 0) setPreview(null);
  }, [key]);
  usePngPreview(
    inScope && filters.length ? () => api.filterPreview(frame.id, filters, history, maxW) : null,
    setPreview,
    onError,
    [key, frame.id, maxW],
  );

  useEffect(() => {
    const toImage = (e: MouseEvent) => {
      const r = box.current!.getBoundingClientRect();
      return {
        x: Math.max(0, Math.min(frame.width, (e.clientX - r.left) / scale)),
        y: Math.max(0, Math.min(frame.height, (e.clientY - r.top) / scale)),
      };
    };
    const onMove = (e: MouseEvent) => {
      const d = drag.current;
      if (!d) return;
      const p = toImage(e);
      if (d.kind === "move") {
        setRegion((r) => ({
          ...r,
          x: Math.round(Math.max(0, Math.min(frame.width - r.w, p.x - d.dx))),
          y: Math.round(Math.max(0, Math.min(frame.height - r.h, p.y - d.dy))),
        }));
      } else {
        const w = Math.min(frame.width, Math.max(4, Math.round(Math.abs(p.x - d.ax))));
        const h = Math.min(frame.height, Math.max(4, Math.round(Math.abs(p.y - d.ay))));
        const x = Math.max(0, Math.min(Math.round(Math.min(d.ax, p.x)), frame.width - w));
        const y = Math.max(0, Math.min(Math.round(Math.min(d.ay, p.y)), frame.height - h));
        setRegion((r) => ({ ...r, x, y, w, h }));
      }
    };
    const onUp = () => (drag.current = null);
    const onKey = (e: KeyboardEvent) => {
      // 위에 확인·설정 같은 대화상자가 떠 있으면 그 창의 키다 (Esc·Enter가 도구까지 닫거나 적용하지 않게)
      if (isModalOpen()) return;
      const tag = (e.target as HTMLElement).tagName;
      if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return;
      if (e.key === "Escape") onCancel();
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      window.removeEventListener("keydown", onKey);
    };
  }, [frame, scale, onCancel]);

  const setOn = (k: Kind, v: boolean) => setSt((s) => ({ ...s, on: { ...s.on, [k]: v } }));
  const setVal = (k: string, v: number | string) => setSt((s) => ({ ...s, values: { ...s.values, [k]: v } }));
  /** 빠른 보정: 0이 아니면 켜진 것 */
  const setQuick = (k: Kind, v: number) =>
    setSt((s) => ({ ...s, values: { ...s.values, [`${k}.value`]: v }, on: { ...s.on, [k]: v !== 0 } }));

  const savePreset = async () => {
    const name = await promptAsk("필터 설정 이름");
    if (!name) return;
    const next = { ...presets, [name]: st };
    setPresets(next);
    try {
      localStorage.setItem(PRESET_KEY, JSON.stringify(next));
    } catch {
      onError("설정을 저장하지 못했습니다");
    }
  };

  const onNames = DEFS.filter((d) => st.on[d.kind]).map((d) => d.label);
  const countIn = (g: Group) => DEFS.filter((d) => GROUP_OF[d.kind] === g && st.on[d.kind]).length;
  const why = filters.length === 0 ? "필터를 하나 이상 켜세요" : null;

  useEffect(() => {
    if (!applyRef) return;
    applyRef.current = filters.length === 0 ? null : () => onApply(filters, target);
    return () => {
      applyRef.current = null;
    };
  });

  /** 필터 하나의 세부 값 (켰을 때만) */
  const detail = (d: Def) => (
    <div className="pfx-body">
      {d.params?.map((p) => {
        const k = `${d.kind}.${p.key}`;
        return (
          <Field key={k} label={p.label || "세기"}>
            <Slider
              value={Number(st.values[k])}
              min={p.min}
              max={p.max}
              step={p.step}
              unit={p.unit}
              label={`${d.label} ${p.label || "세기"}`}
              onChange={(v) => setVal(k, v)}
            />
          </Field>
        );
      })}
      {d.colors?.map((c) => {
        const k = `${d.kind}.${c.key}`;
        return (
          <Field key={k} label={c.label}>
            <ColorInput label={`${d.label} ${c.label}`} value={String(st.values[k])} onChange={(v) => setVal(k, v)} />
          </Field>
        );
      })}
      {d.checks?.map((c) => {
        const k = `${d.kind}.${c.key}`;
        return <Check key={k} label={c.label} checked={Number(st.values[k]) === 1} onChange={(v) => setVal(k, v ? 1 : 0)} />;
      })}
      {d.region && (
        <Field label="영역">
          {/* 영역이 꼭 있어야 하는 필터(지우개)는 "전체 화면" 없이 모양만 고른다. 예전에는 이 칸이 없어서,
              다른 필터에서 타원을 골라 둔 채로는 사각형으로 돌아올 수 없었다. */}
          <select
            aria-label="필터를 쓸 영역"
            value={modeOf(st, d)}
            onChange={(e) =>
              setSt((s) => ({ ...s, regionModes: { ...s.regionModes, [d.kind]: e.target.value as RegionMode } }))
            }
          >
            {!d.regionRequired && <option value="all">전체 화면</option>}
            <option value="rect">사각형 (미리보기에서 드래그)</option>
            <option value="ellipse">타원 (미리보기에서 드래그)</option>
          </select>
        </Field>
      )}
      {d.hint && <p className="hint">{d.hint}</p>}
    </div>
  );

  return (
    <div className="tool">
      <div className="tool-area">
        <div
          className="tool-box"
          ref={box}
          style={{ width: W * scale, height: H * scale, cursor: usesRegion ? "crosshair" : "default" }}
          onMouseDown={(e) => {
            if (!usesRegion || e.button !== 0) return;
            e.preventDefault();
            const r = box.current!.getBoundingClientRect();
            const x = Math.max(0, Math.min(W, (e.clientX - r.left) / scale));
            const y = Math.max(0, Math.min(H, (e.clientY - r.top) / scale));
            const near = 10 / scale;
            const corners = [
              [region.x, region.y, region.x + region.w, region.y + region.h],
              [region.x + region.w, region.y, region.x, region.y + region.h],
              [region.x, region.y + region.h, region.x + region.w, region.y],
              [region.x + region.w, region.y + region.h, region.x, region.y],
            ];
            const c = corners.find(([cx, cy]) => Math.abs(x - cx) < near && Math.abs(y - cy) < near);
            if (c) drag.current = { kind: "corner", ax: c[2], ay: c[3] };
            else if (x > region.x && x < region.x + region.w && y > region.y && y < region.y + region.h)
              drag.current = { kind: "move", dx: x - region.x, dy: y - region.y };
            else drag.current = { kind: "new", ax: x, ay: y };
          }}
        >
          <img
            src={showOriginal || !inScope || !preview ? frameUrl(frame.id, false, maxW) : preview}
            width={W * scale}
            height={H * scale}
            draggable={false}
          />
          {usesRegion && (
            <div
              className={`region ${previewEllipse ? "ellipse" : ""}`}
              style={{ left: region.x * scale, top: region.y * scale, width: region.w * scale, height: region.h * scale }}
            >
              <b className="h nw" />
              <b className="h ne" />
              <b className="h sw" />
              <b className="h se" />
            </div>
          )}
        </div>
      </div>

      <SidePanel
        title="필터"
        desc={`여러 필터를 함께 켤 수 있습니다. 미리보기는 지금 프레임(${frames.current + 1}번)으로 보여 줍니다.`}
        foot={
          <PanelFoot
            scope={<ScopePicker value={scope} onChange={setScope} span={false} name="필터" />}
            summary={onNames.length > 0 && `켠 필터 ${onNames.length}개: ${onNames.join(", ")}`}
            disabledReason={why}
            onCancel={onCancel}
            onApply={() => onApply(filters, target)}
          />
        }
      >
        <Section
          title="필터"
          action={
            <button
              disabled={filters.length === 0}
              title={filters.length === 0 ? "켠 필터가 없습니다" : "누르고 있는 동안 원본을 보여 줍니다"}
              onMouseDown={() => setShowOriginal(true)}
              onMouseUp={() => setShowOriginal(false)}
              onMouseLeave={() => setShowOriginal(false)}
            >
              <IconEye size={16} />
              원본 보기
            </button>
          }
        >
          <div className="ptabs" role="tablist" aria-label="필터 분류">
            {GROUPS.map(([g, label]) => (
              <button key={g} role="tab" aria-selected={group === g} className={group === g ? "on" : ""} onClick={() => setGroup(g)}>
                {label}
                {countIn(g) > 0 && <b>{countIn(g)}</b>}
              </button>
            ))}
          </div>
          {group === "basic" && (
            <div className="pquick">
              {QUICK.map((k) => {
                const d = DEFS.find((x) => x.kind === k)!;
                return (
                  <Field key={k} label={d.label}>
                    <Slider
                      value={Number(st.values[`${k}.value`])}
                      min={-100}
                      max={100}
                      label={d.label}
                      onChange={(v) => setQuick(k, v)}
                    />
                  </Field>
                );
              })}
              <p className="hint">0이면 꺼집니다.</p>
            </div>
          )}
          <div className="pfx-list">
            {DEFS.filter((d) => GROUP_OF[d.kind] === group && !QUICK.includes(d.kind)).map((d) => (
              <div key={d.kind} className={`pfx ${st.on[d.kind] ? "on" : ""}`}>
                <div className="pfx-head">
                  <Check label={d.label} checked={!!st.on[d.kind]} onChange={(v) => setOn(d.kind, v)} />
                </div>
                {st.on[d.kind] && detail(d)}
              </div>
            ))}
          </div>
        </Section>

        <Section title="설정 저장" collapsible defaultOpen={false} summary={`저장한 설정 ${Object.keys(presets).length}개`}>
          <div className="row">
            <button onClick={savePreset} disabled={filters.length === 0} title={filters.length === 0 ? "켠 필터가 없습니다" : undefined}>
              지금 설정 저장…
            </button>
            <button onClick={() => setSt(initialState())} disabled={filters.length === 0}>
              모두 끄기
            </button>
          </div>
          <Field label="불러오기">
            <select
              aria-label="저장한 설정 불러오기"
              value=""
              disabled={Object.keys(presets).length === 0}
              onChange={(e) => {
                const p = presets[e.target.value];
                if (!p) return;
                // 예전 버전에서 저장한 설정에는 그 뒤에 생긴 필터의 값이 없다. 없는 값은 기본값으로 채운다.
                const base = initialState();
                const legacy = p.regionMode && ["all", "rect", "ellipse"].includes(p.regionMode) ? p.regionMode : undefined;
                const regionModes = p.regionModes ?? (legacy ? { blur: legacy, mosaic: legacy, eraser: legacy === "all" ? "rect" : legacy } : {});
                setSt({
                  on: { ...p.on },
                  values: { ...base.values, ...p.values },
                  regionModes,
                });
                setLoaded(e.target.value);
              }}
            >
              <option value="">{Object.keys(presets).length ? "저장한 설정 고르기" : "저장한 설정 없음"}</option>
              {Object.keys(presets).map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </Field>
          {loaded && presets[loaded] && (
            <div className="row">
              <button
                onClick={async () => {
                  if (!(await confirmAsk(`저장한 설정 "${loaded}"을(를) 지울까요?`, "지우기"))) return;
                  const next = { ...presets };
                  delete next[loaded];
                  setPresets(next);
                  setLoaded("");
                  try {
                    localStorage.setItem(PRESET_KEY, JSON.stringify(next));
                  } catch {
                    onError("설정을 저장하지 못했습니다");
                  }
                }}
              >
                "{loaded}" 지우기
              </button>
            </div>
          )}
        </Section>
      </SidePanel>
    </div>
  );
}
