import type { Settings } from "./api";

// 시간 제한은 실제 녹화 시작 시점의 설정에 적용된다.
export function recordingLimit(s: Pick<Settings, "recNoTimeLimit" | "recDirectSave" | "recDirectSaveNoTimeLimit" | "maxRecSec">, compact = false) {
  if (s.recNoTimeLimit || (s.recDirectSave && s.recDirectSaveNoTimeLimit)) return compact ? "무제한" : "시간 제한 없음";
  const sec = Math.min(3600, Math.max(1, s.maxRecSec));
  if (sec === 3600) return "최대 1시간";
  return sec % 60 === 0 ? `최대 ${sec / 60}분` : `최대 ${sec}초`;
}

export function recordingTime(ms: number) {
  const tenths = Math.floor(ms / 100);
  const seconds = Math.floor(tenths / 10);
  const pair = (v: number) => String(v).padStart(2, "0");
  const clock = `${pair(Math.floor(seconds / 60) % 60)}:${pair(seconds % 60)}`;
  return seconds < 3600 ? `${clock}.${tenths % 10}` : `${Math.floor(seconds / 3600)}:${clock}`;
}
