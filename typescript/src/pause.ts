/** The longest time a timer takes, in milliseconds: one that is longer would fire at once. */
export const LONGEST_TIMER = 2 ** 31 - 1;

/** Waits `ms`, or until `signal` aborts: the caller looks at the signal afterwards. */
export function pause(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise(resolve => {
    if (signal?.aborted) return resolve();
    const done = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, Math.max(0, Math.min(ms, LONGEST_TIMER)));
    signal?.addEventListener("abort", done);
  });
}
