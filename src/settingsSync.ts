// 녹화 창에서 바꾼 항목만 차례로 저장하고, 화면을 Rust가 실제로 쓰는 설정과 맞춘다.

interface Io<T> {
  load: () => Promise<T>;
  /** 받은 항목만 실제 설정에 합친다. 화면의 나머지 값은 옛 값일 수 있어 보내지 않는다. */
  store: (patch: Partial<T>) => Promise<void>;
  show: (settings: T) => void;
  /** 단축키 등록만 실패했다면 true, 실제 설정을 다시 읽지 못했다면 null이다. */
  fail: (error: unknown, applied: boolean | null) => void;
  /** 실패한 항목 중 다음 저장에 함께 보내도 되는 것만 고른다. 없으면 모두 다시 보낸다. */
  retry?: (failed: Partial<T>) => Partial<T>;
}

export function createSettingsSync<T extends object>(io: Io<T>) {
  let shown: T | null = null;
  // 저장하는 중이거나 차례를 기다리는 변경. 맨 앞이 지금 저장하는 것이다.
  const queue: Partial<T>[] = [];
  let reads = 0;
  let reading: Promise<T> | null = null;
  let unsure = true;
  let last: Promise<boolean> | null = null;
  // 저장되지 않았거나 결과를 모르는 항목 중 다시 보내도 되는 것. 다음 저장에 함께 보낸다.
  let unsaved: Partial<T> = {};

  const read = () => {
    const run = ++reads;
    unsure = true;
    const job = io.load().then((actual) => {
      // 읽는 사이에 바꾼 값이나 더 새로 읽은 값을 옛 값으로 덮지 않는다.
      if (run === reads && !queue.length) {
        shown = actual;
        unsure = false;
        unsaved = {};
        io.show(actual);
      }
      return actual;
    }).finally(() => {
      if (reading === job) reading = null;
    });
    reading = job;
    return job;
  };

  const store = async (patch: Partial<T>) => {
    const request = { ...unsaved, ...patch };
    unsaved = {};
    try {
      await io.store(request);
      queue.shift();
      if (!queue.length) await read().catch(() => {});
      return true;
    } catch (e) {
      queue.shift();
      const retry = io.retry?.(request) ?? request;
      unsaved = retry;
      const actual = await read().catch(() => null);
      const keys = Object.keys(request) as (keyof T & string)[];
      const missed = keys.filter((k) => actual === null || JSON.stringify(request[k]) !== JSON.stringify(actual[k]));
      const applied = actual !== null && !missed.length;
      if (applied) unsaved = {};
      // 다시 보내지도 않고 뒤의 저장이 새로 정하지도 않는 항목은 여기서 실제 값으로 되돌려 보인다.
      const later = Object.keys(Object.assign({}, retry, ...queue));
      const lost = missed.filter((k) => !later.includes(k));
      if (queue.length && lost.length && actual !== null) {
        const next = { ...shown } as T;
        for (const k of lost) next[k] = actual[k];
        shown = next;
        io.show(next);
      }
      // 뒤의 저장이 함께 보내는 항목은 그 저장이 결과를 알린다. 다시 보내지 않는 항목은 지금 알린다.
      if (!queue.length || lost.length) io.fail(e, actual === null ? null : applied);
      return applied;
    }
  };

  return {
    /** 실제 설정을 읽어 보여 준다. 저장하는 중이면 마지막 저장이 끝날 때 읽는다. */
    refresh: async () => {
      if (!queue.length) await read();
    },
    /** 바뀐 항목만 받아 화면에 바로 보이고 앞 저장이 끝난 뒤 저장한다. 실제로 적용됐으면 true. */
    save: (patch: Partial<T>): Promise<boolean> => {
      const next = { ...shown, ...patch } as T;
      shown = next;
      reads++;
      queue.push(patch);
      io.show(next);
      const job: Promise<boolean> = (last ?? Promise.resolve(true)).then(() => store(patch)).finally(() => {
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
