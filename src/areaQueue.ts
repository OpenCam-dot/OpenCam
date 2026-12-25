// 녹화 영역을 바꾸는 요청을 한 줄로 세운다. 겹쳐 실행하지 않으므로 늦게 끝난 앞 요청이 나중에 고른 영역을 덮지 못한다.

export function createAreaQueue() {
  let newest = 0;
  let last: Promise<boolean> | null = null;
  return {
    /** 적용하는 중이거나 차례를 기다리는 요청이 있나 */
    busy: () => last !== null,
    /**
     * 앞 요청이 끝난 뒤 실행한다. 기다리는 사이 더 나중에 고른 것이 있으면 실행하지 않고 false로 끝낸다.
     * task는 고른 대로 적용했으면 true를 돌려주고, 실패해도 던지지 않아야 한다.
     */
    run: (task: () => Promise<boolean>): Promise<boolean> => {
      const id = ++newest;
      const job: Promise<boolean> = (last ?? Promise.resolve(true))
        .then(() => id === newest && task())
        .finally(() => {
          if (last === job) last = null;
        });
      last = job;
      return job;
    },
    /** 고른 영역이 모두 적용되기를 기다린다. 마지막 요청이 실패했으면 false */
    settled: async (): Promise<boolean> => {
      let applied = true;
      while (last) applied = await last;
      return applied;
    },
  };
}
