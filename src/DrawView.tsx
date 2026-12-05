// 그리기 화면 (D): 펜으로 그린 그림을 지금 프레임·선택 구간·전체에 덧씌운다.

import { MutableRefObject, useContext, useEffect, useRef, useState } from "react";
import {
  IconArrowUpRight,
  IconCircle,
  IconColorPicker,
  IconEraser,
  IconLine,
  IconPencil,
  IconRectangle,
} from "@tabler/icons-react";
import { FrameInfo, frameUrl, previewMaxW } from "./api";
import { Check, isModalOpen } from "./dialogs";
import SidePanel from "./SidePanel";
import { ColorInput, defaultScope, Field, FrameContext, PanelFoot, Scope, ScopePicker, scopeSel, Section, Slider, useReportDirty } from "./Panel";

type DrawKind = "pen" | "line" | "arrow" | "rect" | "ellipse";
type DrawTool = DrawKind | "erase" | "pick";

interface Stroke {
  kind?: DrawKind;
  fill?: boolean;
  points: [number, number][];
  color: string;
  size: number;
  opacity: number;
  soft: boolean;
  shadow: boolean;
  erase: boolean;
}

interface Props {
  frame: FrameInfo;
  scale: number;
  /** target: 덧씌울 프레임 번호 (빈 목록이면 전체, 여러 장이면 처음~끝 구간) */
  onApply: (rgba: Uint8Array, w: number, h: number, target: number[]) => Promise<boolean | void> | void;
  applyRef?: MutableRefObject<(() => Promise<boolean | void> | void) | null>;
  onCancel: () => void;
}

function snapPoint(kind: DrawKind, start: [number, number], cur: [number, number], shiftKey: boolean): [number, number] {
  if (!shiftKey) return cur;
  const dx = cur[0] - start[0];
  const dy = cur[1] - start[1];
  if (kind === "line" || kind === "arrow") {
    const len = Math.hypot(dx, dy);
    const ang = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
    return [start[0] + Math.cos(ang) * len, start[1] + Math.sin(ang) * len];
  }
  if (kind === "rect" || kind === "ellipse") {
    const d = Math.max(Math.abs(dx), Math.abs(dy));
    return [start[0] + (dx >= 0 ? d : -d), start[1] + (dy >= 0 ? d : -d)];
  }
  return cur;
}

function strokeBounds(s: Stroke): { x: number; y: number; w: number; h: number } {
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const [x, y] of s.points) {
    if (x < minX) minX = x;
    if (y < minY) minY = y;
    if (x > maxX) maxX = x;
    if (y > maxY) maxY = y;
  }
  const blurPad = s.soft ? Math.max(1, s.size / 4) * 3 : 0;
  const shadowPad = s.shadow && !s.erase ? s.size * 2.5 : 0;
  const arrowPad = s.kind === "arrow" ? Math.max(12, s.size * 3.2) : 0;
  const pad = Math.ceil(s.size / 2 + blurPad + shadowPad + arrowPad + 4);
  return {
    x: Math.floor(minX) - pad,
    y: Math.floor(minY) - pad,
    w: Math.ceil(maxX - minX) + pad * 2,
    h: Math.ceil(maxY - minY) + pad * 2,
  };
}

/** 획 하나를 그린다. 한 획 안에서 겹친 부분이 진해지지 않게 따로 그린 뒤 투명도를 한 번에 준다. */
function paintStroke(ctx: CanvasRenderingContext2D, s: Stroke, w: number, h: number, scratch: HTMLCanvasElement) {
  if (s.points.length === 0) return;
  const raw = strokeBounds(s);
  const bx = Math.max(0, raw.x);
  const by = Math.max(0, raw.y);
  const bw = Math.min(w, raw.x + raw.w) - bx;
  const bh = Math.min(h, raw.y + raw.h) - by;
  if (bw <= 0 || bh <= 0) return;

  if (scratch.width !== w || scratch.height !== h) {
    scratch.width = w;
    scratch.height = h;
  }
  const t = scratch.getContext("2d")!;
  t.save();
  t.beginPath();
  t.rect(bx, by, bw, bh);
  t.clip();
  t.clearRect(bx, by, bw, bh);
  t.lineCap = "round";
  t.lineJoin = "round";
  t.strokeStyle = s.color;
  t.fillStyle = s.color;
  t.lineWidth = s.size;
  if (s.soft) t.filter = `blur(${Math.max(1, s.size / 4)}px)`;
  if (s.shadow && !s.erase) {
    t.shadowColor = "rgba(0,0,0,0.6)";
    t.shadowBlur = s.size;
    t.shadowOffsetX = s.size / 3;
    t.shadowOffsetY = s.size / 3;
  }
  const kind = s.kind ?? "pen";
  const [x0, y0] = s.points[0];
  if (kind === "pen") {
    t.beginPath();
    if (s.points.length === 1) {
      t.arc(x0, y0, s.size / 2, 0, Math.PI * 2);
      t.fill();
    } else {
      t.moveTo(x0, y0);
      for (const [x, y] of s.points.slice(1)) t.lineTo(x, y);
      t.stroke();
    }
  } else if (s.points.length >= 2) {
    const [x1, y1] = s.points[s.points.length - 1];
    if (kind === "line") {
      t.beginPath();
      t.moveTo(x0, y0);
      t.lineTo(x1, y1);
      t.stroke();
    } else if (kind === "arrow") {
      t.beginPath();
      t.moveTo(x0, y0);
      t.lineTo(x1, y1);
      t.stroke();
      const len = Math.max(12, s.size * 3.2);
      const ang = Math.atan2(y1 - y0, x1 - x0);
      const spread = Math.PI / 7;
      t.beginPath();
      t.moveTo(x1 - len * Math.cos(ang - spread), y1 - len * Math.sin(ang - spread));
      t.lineTo(x1, y1);
      t.lineTo(x1 - len * Math.cos(ang + spread), y1 - len * Math.sin(ang + spread));
      t.stroke();
    } else if (kind === "rect") {
      t.beginPath();
      t.rect(Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0));
      if (s.fill) t.fill();
      else t.stroke();
    } else if (kind === "ellipse") {
      t.beginPath();
      t.ellipse(
        (x0 + x1) / 2,
        (y0 + y1) / 2,
        Math.max(0.5, Math.abs(x1 - x0) / 2),
        Math.max(0.5, Math.abs(y1 - y0) / 2),
        0,
        0,
        Math.PI * 2,
      );
      if (s.fill) t.fill();
      else t.stroke();
    }
  }
  t.restore();

  ctx.save();
  ctx.globalAlpha = s.erase ? 1 : s.opacity;
  ctx.globalCompositeOperation = s.erase ? "destination-out" : "source-over";
  ctx.drawImage(scratch, bx, by, bw, bh, bx, by, bw, bh);
  ctx.restore();
}

export default function DrawView({ frame, scale, onApply, applyRef, onCancel }: Props) {
  const frames = useContext(FrameContext);
  const W = frame.width;
  const H = frame.height;
  const canvas = useRef<HTMLCanvasElement>(null);
  const [strokes, setStrokes] = useState<Stroke[]>([]);
  /** 취소한 획 (다시 그리기용). 새로 그리면 비운다. */
  const [undone, setUndone] = useState<Stroke[]>([]);
  const live = useRef<Stroke | null>(null);
  const [color, setColor] = useState("#ff3b30");
  const [size, setSize] = useState(6);
  const [opacity, setOpacity] = useState(100);
  const [soft, setSoft] = useState(false);
  const [shadow, setShadow] = useState(false);
  const [fill, setFill] = useState(false);
  const [tool, setTool] = useState<DrawTool>("pen");
  const [scope, setScope] = useState<Scope>(() => defaultScope(frames));
  useReportDirty(strokes.length > 0);

  /** 다 그린 획들을 모아 둔 그림. 획 목록이 바뀔 때만 다시 만든다. */
  const done = useRef<{ strokes: Stroke[]; canvas: HTMLCanvasElement } | null>(null);
  const scratchRef = useRef<HTMLCanvasElement | null>(null);
  const getScratch = () => {
    if (!scratchRef.current) scratchRef.current = document.createElement("canvas");
    return scratchRef.current;
  };
  const redraw = (extra?: Stroke | null) => {
    const ctx = canvas.current?.getContext("2d");
    if (!ctx) return;
    const scratch = getScratch();
    // 마우스가 움직일 때마다 모든 획을 처음부터 다시 그리면 획이 많아질수록 느려진다.
    // 다 그린 획은 한 번만 그려 두고, 움직이는 동안에는 그 그림 위에 지금 긋는 획만 그린다.
    if (done.current?.strokes !== strokes || done.current.canvas.width !== W || done.current.canvas.height !== H) {
      const c = document.createElement("canvas");
      c.width = W;
      c.height = H;
      const g = c.getContext("2d")!;
      for (const s of strokes) paintStroke(g, s, W, H, scratch);
      done.current = { strokes, canvas: c };
    }
    ctx.clearRect(0, 0, W, H);
    ctx.drawImage(done.current.canvas, 0, 0);
    if (extra) paintStroke(ctx, extra, W, H, scratch);
  };

  useEffect(() => redraw(), [strokes, W, H]);

  const undoStroke = () => {
    if (strokes.length === 0) return;
    setUndone([...undone, strokes[strokes.length - 1]]);
    setStrokes(strokes.slice(0, -1));
  };
  const redoStroke = () => {
    if (undone.length === 0) return;
    setStrokes([...strokes, undone[undone.length - 1]]);
    setUndone(undone.slice(0, -1));
  };

  const toImage = (e: { clientX: number; clientY: number }): [number, number] => {
    const r = canvas.current!.getBoundingClientRect();
    return [(e.clientX - r.left) / scale, (e.clientY - r.top) / scale];
  };

  /** 스포이드: 지금 프레임에서 색을 읽는다 */
  const pick = (x: number, y: number) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      const c = document.createElement("canvas");
      c.width = 1;
      c.height = 1;
      const ctx = c.getContext("2d")!;
      ctx.drawImage(img, Math.floor(x), Math.floor(y), 1, 1, 0, 0, 1, 1);
      const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data;
      setColor("#" + [r, g, b].map((v) => v.toString(16).padStart(2, "0")).join(""));
      setTool("pen");
    };
    img.src = frameUrl(frame.id);
  };

  useEffect(() => {
    const onMove = (e: MouseEvent) => {
      const s = live.current;
      if (!s) return;
      const p = toImage(e);
      if (s.kind && s.kind !== "pen") {
        s.points = [s.points[0], snapPoint(s.kind, s.points[0], p, e.shiftKey)];
      } else {
        s.points.push(p);
      }
      redraw(s);
    };
    const onUp = () => {
      const s = live.current;
      live.current = null;
      if (s) {
        if (s.kind && s.kind !== "pen") {
          const [a, b] = s.points;
          if (!b || (Math.abs(a[0] - b[0]) < 1 && Math.abs(a[1] - b[1]) < 1)) {
            redraw();
            return;
          }
        }
        setStrokes((all) => [...all, s]);
        setUndone([]);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      // 위에 확인·설정 같은 대화상자가 떠 있으면 그 창의 키다 (Esc·Enter가 도구까지 닫거나 적용하지 않게)
      if (isModalOpen()) return;
      const tag = (e.target as HTMLElement).tagName;
      if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return;
      if (e.key === "Escape") onCancel();
      else if ((e.ctrlKey || e.metaKey) && (e.key.toLowerCase() === "y" || (e.shiftKey && e.key.toLowerCase() === "z"))) {
        e.preventDefault();
        redoStroke();
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        undoStroke();
      }
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      window.removeEventListener("keydown", onKey);
    };
  });

  const apply = () => {
    const ctx = canvas.current!.getContext("2d")!;
    const data = ctx.getImageData(0, 0, W, H).data;
    return onApply(new Uint8Array(data.buffer, data.byteOffset, data.byteLength), W, H, scopeSel(scope, frames));
  };

  useEffect(() => {
    if (!applyRef) return;
    applyRef.current = strokes.length === 0 ? null : apply;
    return () => {
      applyRef.current = null;
    };
  });

  return (
    <div className="tool">
      <div className="tool-area">
        <div className="tool-box" style={{ width: W * scale, height: H * scale }}>
          <img src={frameUrl(frame.id, false, previewMaxW(W, scale))} width={W * scale} height={H * scale} draggable={false} />
          <canvas
            ref={canvas}
            width={W}
            height={H}
            className="draw-canvas"
            style={{ width: W * scale, height: H * scale, cursor: tool === "pick" ? "copy" : "crosshair" }}
            onMouseDown={(e) => {
              if (e.button !== 0) return;
              e.preventDefault();
              const p = toImage(e);
              if (tool === "pick") return pick(p[0], p[1]);
              const kind: DrawKind = tool === "erase" ? "pen" : tool;
              live.current = {
                kind,
                fill: (kind === "rect" || kind === "ellipse") && fill,
                points: [p],
                color,
                size,
                opacity: opacity / 100,
                soft,
                shadow,
                erase: tool === "erase",
              };
              redraw(live.current);
            }}
          />
        </div>
      </div>

      <SidePanel
        title="그리기"
        desc="미리보기 위에 마우스로 그립니다."
        foot={
          <PanelFoot
            scope={<ScopePicker value={scope} onChange={setScope} span name="그리기" />}
            summary={strokes.length > 0 && `그린 획 ${strokes.length}개`}
            disabledReason={strokes.length === 0 ? "먼저 미리보기 위에 그리세요" : null}
            onCancel={onCancel}
            onApply={apply}
          />
        }
      >
        <Section title="도구">
          <div className="draw-tools" role="radiogroup" aria-label="그리기 도구">
            {(
              [
                ["pen", "펜", IconPencil],
                ["line", "직선", IconLine],
                ["arrow", "화살표", IconArrowUpRight],
                ["rect", "사각형", IconRectangle],
                ["ellipse", "타원", IconCircle],
                ["erase", "지우개", IconEraser],
                ["pick", "스포이드", IconColorPicker],
              ] as const
            ).map(([k, label, Icon]) => (
              <button
                key={k}
                role="radio"
                aria-checked={tool === k}
                className={tool === k ? "on" : ""}
                onClick={() => setTool(k)}
              >
                <Icon size={16} />
                <span>{label}</span>
              </button>
            ))}
          </div>
          <p className="hint">
            {tool === "pen"
              ? "끌어서 그립니다."
              : tool === "erase"
                ? "그린 획·도형을 지웁니다 (원래 화면은 지워지지 않음)."
                : tool === "pick"
                  ? "미리보기를 눌러 그 색을 펜 색으로 고릅니다."
                  : "끌어서 도형을 그립니다 (Shift를 누르면 45°·정비율)."}
          </p>
        </Section>
        <Section title="펜 · 도형 모양">
          <Field label="색">
            <ColorInput label="펜 색" value={color} onChange={setColor} />
          </Field>
          <Field label="굵기">
            <Slider value={size} min={1} max={80} unit="px" label="굵기" onChange={setSize} />
          </Field>
          <Field label="불투명도">
            <Slider value={opacity} min={5} max={100} unit="%" label="불투명도" onChange={setOpacity} />
          </Field>
          {(tool === "rect" || tool === "ellipse") && (
            <Check label="안쪽 채우기" checked={fill} onChange={setFill} />
          )}
          <Check label="부드러운 가장자리" checked={soft} onChange={setSoft} />
          <Check label="그림자" checked={shadow} onChange={setShadow} />
        </Section>
        <Section title="그린 획">
          <div className="row">
            <button disabled={strokes.length === 0} onClick={undoStroke}>
              한 획 취소 (Ctrl+Z)
            </button>
            <button disabled={undone.length === 0} onClick={redoStroke}>
              다시 그리기 (Ctrl+Y)
            </button>
            <button
              disabled={strokes.length === 0}
              onClick={() => {
                setStrokes([]);
                setUndone([]);
              }}
            >
              모두 지우기
            </button>
          </div>
          <p className="hint">적용하기 전까지는 원래 프레임이 바뀌지 않습니다.</p>
        </Section>
      </SidePanel>
    </div>
  );
}
