// The wait that `waitOutcome`, `waitState` and `FlowRun.result` share: read until what was read fits, with a deadline.
import { type Call } from "./http.ts";
import { isUnavailable, WaitTimeoutError } from "./errors.ts";
import { pause } from "./pause.ts";

/** The time the last read of a wait may take, at the deadline: enough for a node that answers at all. */
export const LAST_READ_MS = 2_000;

/**
 * Reads until `fits` is true of what was read, or nothing was there (`null`); for the last time at the deadline, which
 * is a `WaitTimeoutError` when that read does not fit either. `usualMs` is the time that a request may take. `read`
 * gets the limits of its request, and `left`, the time left in milliseconds, which is 0 or less for the last read. A
 * request that takes longer than its limit ends with a `ConnectionError`, which the wait goes over. No request before
 * the last read may outlast the deadline, so a node that does not answer holds the wait up by `LAST_READ_MS` at most.
 */
export async function waitFor<T>(
  usualMs: number,
  what: string,
  { timeoutMs = 30_000, signal }: { timeoutMs?: number; signal?: AbortSignal | undefined },
  read: (limits: Call, left: number) => Promise<T | null>,
  fits: (value: T) => boolean,
): Promise<T | null> {
  const deadline = performance.now() + timeoutMs;
  let last: T | undefined;
  let cause: unknown;
  for (let step = 50; ; step = Math.min(step * 2, 1_000)) {
    const left = deadline - performance.now();
    const limit = left > 0 ? left : LAST_READ_MS;
    let value: T | null | undefined;
    try {
      value = await read({ signal, timeoutMs: Math.min(usualMs, limit) }, left);
      cause = undefined;
    } catch (error) {
      if (!isUnavailable(error)) throw error;
      cause = error;
    }
    if (value === null) return null;
    if (value !== undefined) {
      if (fits(value)) return value;
      last = value;
    }
    // Only a read that began at the deadline has seen all that happened in time.
    if (!(left > 0)) throw new WaitTimeoutError(`${what} within ${timeoutMs} ms`, last, cause);
    await pause(Math.min(step, deadline - performance.now()), signal);
    signal?.throwIfAborted();
  }
}
