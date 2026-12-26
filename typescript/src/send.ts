import { type Duration, isoDuration } from "./duration.ts";
import type * as wire from "./wire.gen.ts";

/** What a create can carry besides the state. An actor that exists already keeps its own. */
export interface CreateOptions {
  /** Labels to list actors by. */
  labels?: Record<string, string>;
  /** The id of the one node or worker that may run its turns. */
  pinnedTo?: string;
}

/** When a message is tried again after its handler failed. */
export interface RetryPolicy {
  /** Runs of the handler in all, the first included: 1 to 100. */
  maxAttempts: number;
  /** The pause before each retry. `factor` is 2 by default. */
  backoff:
    | { kind: "exponential"; initial: Duration; factor?: number; max: Duration }
    | { kind: "fixed"; delay: Duration };
}

/** How long the record of a finished message stays. */
export type Keep = { kind: "remove" } | { kind: "for"; age: Duration } | { kind: "last"; count: number };

/** How long the record of a message stays, by how it ended; the node's own setting where absent. */
export interface Retention {
  done?: Keep;
  failed?: Keep;
}

/** What a send can carry besides the payload. */
export interface SendOptions {
  /** The id, by which the node knows a repeated send. The client makes one when absent. */
  id?: string;
  /** Deliver after this long; not together with `deliverAt`. */
  delay?: Duration;
  /** Deliver at this time: a `Date`, or ISO-8601 text. */
  deliverAt?: Date | string;
  /** Passed through to the handler. */
  correlationId?: string;
  /** Passed through to the handler. */
  headers?: Record<string, string>;
  /** When its handler fails. The policy of the actor's type where absent, which is one run unless the type says more. */
  retry?: RetryPolicy;
  retention?: Retention;
}

/** The last arguments of a send. The payload may be left out where `{}` is one: the node takes that then. */
export type PayloadAnd<Options, Payload> = {} extends Payload
  ? [payload?: Payload, options?: Options]
  : [payload: Payload, options?: Options];

/** `time` in ISO-8601. */
export function instant(time: Date | string): string {
  if (typeof time === "string") return time;
  if (Number.isNaN(time.getTime())) throw new TypeError("The time is an invalid Date");
  return time.toISOString();
}

/** The body of a send. What is undefined in it is not written. */
export function sendRequest(id: string, type: string, payload: unknown, options: SendOptions): wire.SendRequest {
  const { delay, deliverAt, correlationId, headers, retry, retention } = options;
  return {
    id,
    type,
    payload,
    ...(delay !== undefined && { delay: isoDuration(delay) }),
    ...(deliverAt !== undefined && { deliverAt: instant(deliverAt) }),
    ...(correlationId !== undefined && { correlationId }),
    ...(headers && { headers }),
    ...(retry && { retry: wireRetry(retry) }),
    ...(retention && {
      retention: {
        ...(retention.done && { done: wireKeep(retention.done) }),
        ...(retention.failed && { failed: wireKeep(retention.failed) }),
      },
    }),
  };
}

/** `policy` as it is sent. */
export function wireRetry(policy: RetryPolicy): wire.RetryPolicy {
  const { backoff } = policy;
  return {
    ...policy,
    backoff:
      backoff.kind === "fixed"
        ? { ...backoff, delay: isoDuration(backoff.delay) }
        : { ...backoff, initial: isoDuration(backoff.initial), max: isoDuration(backoff.max) },
  };
}

function wireKeep(keep: Keep): wire.Keep {
  return keep.kind === "for" ? { ...keep, age: isoDuration(keep.age) } : keep;
}

/**
 * Refuses a selection with a field that `call` does not take, or that JSON leaves out or the node reads as none. The
 * call would act on more messages or runs than the caller meant, and a dismissal has no undo.
 */
export function refuseLost(call: string, selection: object, takes: readonly string[]): void {
  for (const [name, value] of Object.entries(selection)) {
    if (!takes.includes(name)) throw new TypeError(`${call}: no filter "${name}"; it takes ${takes.join(", ")}`);
    if (value === null || ["undefined", "function", "symbol"].includes(typeof value)) {
      const what = value === null ? "null" : `of the type ${typeof value}`;
      throw new TypeError(`${call}: "${name}" is ${what}: leave it out to act without it`);
    }
  }
}

/**
 * The labels of a filter as pairs of name and value. Refuses a value that is no text, such as one that a lookup did not
 * find, and what is no plain object, such as a `Map`: JSON leaves both out, and `call` would take the runs of every
 * label.
 */
export function labelPairs(call: string, labels: unknown): [string, string][] {
  // Of another realm too: only the prototype of a plain object, or none, has none itself.
  const prototype = typeof labels === "object" && labels !== null ? Object.getPrototypeOf(labels) : undefined;
  if (prototype === undefined || (prototype !== null && Object.getPrototypeOf(prototype) !== null)) {
    throw new TypeError(`${call}: "labels" is no plain object of names and values, such as { tenant: "acme" }`);
  }
  return Object.entries(labels as object).map(([name, value]: [string, unknown]) => {
    if (typeof value === "string") return [name, value];
    const what = value === null ? "null" : `of the type ${typeof value}`;
    throw new TypeError(`${call}: the label "${name}" is ${what} and not a text: leave it out to act without it`);
  });
}
