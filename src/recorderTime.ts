// 녹화창에서 고른 시간은 설정 파일에 저장하지 않는다. 단위는 초.
export const TIMER_PRESETS = [10, 30, 60, 180, 300, 600, 900, 1800, 3600, 7200];

export function timerFields(total: number) {
  return {
    hours: String(Math.floor(total / 3600)),
    minutes: String(Math.floor(total / 60) % 60),
    seconds: String(total % 60),
  };
}

export function timerSeconds(fields: ReturnType<typeof timerFields>) {
  if (!Object.values(fields).every((s) => /^\d{0,2}$/.test(s))) return null;
  const minutes = Number(fields.minutes);
  const seconds = Number(fields.seconds);
  if (minutes >= 60 || seconds >= 60) return null;
  const total = Number(fields.hours) * 3600 + minutes * 60 + seconds;
  return total > 0 ? total : null;
}

export function timerLabel(total: number | null) {
  if (total === null) return "무제한";
  if (total < 60) return `${total}초`;
  if (total % 3600 === 0) return `${total / 3600}시간`;
  if (total < 3600 && total % 60 === 0) return `${total / 60}분`;
  return remainingTime(total * 1000);
}

// 녹화가 끝나기 전에 00:00으로 보이지 않도록 남은 초는 올린다.
export function remainingTime(ms: number) {
  const { hours, minutes, seconds } = timerFields(Math.max(0, Math.ceil(ms / 1000)));
  const clock = `${minutes.padStart(2, "0")}:${seconds.padStart(2, "0")}`;
  return hours === "0" ? clock : `${hours}:${clock}`;
}

export function recordingTime(ms: number) {
  const tenths = Math.floor(ms / 100);
  const seconds = Math.floor(tenths / 10);
  const pair = (v: number) => String(v).padStart(2, "0");
  const clock = `${pair(Math.floor(seconds / 60) % 60)}:${pair(seconds % 60)}`;
  return seconds < 3600 ? `${clock}.${tenths % 10}` : `${Math.floor(seconds / 3600)}:${clock}`;
}
