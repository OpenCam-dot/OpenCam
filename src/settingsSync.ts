// 녹화 창에서 바꾼 설정을 차례로 저장하고, 화면을 Rust가 실제로 쓰는 설정과 맞춘다.

interface Io<T> {
  load: () => Promise<T>;
  store: (settings: T) => Promise<void>;
  show: (settings: T) => void;
  /** 단축키 등록만 실패했다면 true, 실제 설정을 다시 읽지 못했다면 null이다. */
  fail: (error: unknown, applied: boolean | null) => void;
}

export function createSettingsSync<T extends object>(io: Io<T>) {
  let shown: T | null = null;
  let waiting = 0;
  let reads = 0;
  let reading: Promise<T> | null = null;
  let unsure = true;
  let last: Promise<boolean> | null = null;

  const read = () => {
    const run = ++reads;
    unsure = true;
    const job = io.load().then((actual) => {
      // 읽는 사이에 바꾼 값이나 더 새로 읽은 값을 옛 값으로 덮지 않는다.
      if (run === reads && !waiting) {
        shown = actual;
        unsure = false;
        io.show(actual);
      }
      return actual;
    }).finally(() => {
      if (reading === job) reading = null;
    });
    reading = job;
    return job;
  };

  const store = async (next: T) => {
    try {
      await io.store(next);
      waiting--;
      if (!waiting) await read().catch(() => {});
      return true;
    } catch (e) {
      waiting--;
      const actual = await read().catch(() => null);
      const keys = Object.keys(next) as (keyof T)[];
      // 최근 파일 목록은 Rust가 따로 관리하므로 비교하지 않는다
      const applied = actual !== null &&
        keys.every((k) => k === "recentFiles" || JSON.stringify(next[k]) === JSON.stringify(actual[k]));
      // 뒤에 기다리는 저장에는 이 값도 들어 있다. 적용됐는지는 그 저장이 알린다.
      if (!waiting) io.fail(e, actual === null ? null : applied);
      return applied;
    }
  };

  return {
    /** 실제 설정을 읽어 보여 준다. 저장하는 중이면 마지막 저장이 끝날 때 읽는다. */
    refresh: async () => {
      if (!waiting) await read();
    },
    /** 바뀐 항목만 받아 화면에 바로 보이고 앞 저장이 끝난 뒤 저장한다. 실제로 적용됐으면 true. */
    save: (patch: Partial<T>): Promise<boolean> => {
      const next = { ...shown, ...patch } as T;
      shown = next;
      reads++;
      waiting++;
      io.show(next);
      const job: Promise<boolean> = (last ?? Promise.resolve(true)).then(() => store(next)).finally(() => {
        if (last === job) last = null;
      });
      last = job;
      return job;
    },
    /** 다른 창의 변경 알림까지 반영한 실제 설정. 기다리던 저장이 실패하면 이번 녹화는 취소한다. */
    settled: async (): Promise<T | null> => {
      let applied = true;
      while (last || reading || unsure) {
        if (last) applied = await last;
        else await (reading ?? read());
      }
      return applied ? shown : null;
    },
  };
}
