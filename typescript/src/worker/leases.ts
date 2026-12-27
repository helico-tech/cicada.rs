// The bodies of the lease routes: their types, and the readers that check them as `cicada::api::leases` does.
import { addressOf, typeName } from "../address.ts";
import { nanoseconds } from "../duration.ts";
import { Float, plain } from "../json.ts";
import type * as wire from "../wire.gen.ts";

/** An integer of 64 bits: a `bigint` when a `number` cannot hold it. */
export type Int64 = number | bigint;

/** The message of a leased turn. */
export type TurnMessage = Omit<wire.TurnMessageView, "seq"> & { seq: Int64 };
/** A leased turn: all that a worker needs to run it. */
export type TurnLease = Omit<wire.TurnLeaseView, "epoch" | "version" | "message"> & {
  /** Says which lease of the actor this is: every later call names it. */
  epoch: Int64;
  version: Int64;
  message: TurnMessage;
};
/** The answer to a request for turns. */
export type LeaseResult =
  | { result: "leased"; leases: TurnLease[] }
  | Extract<wire.LeaseTurnsResponse, { result: "contractMismatch" }>;
/** The answer to a renewal. */
export type RenewResult = wire.RenewTurnResponse;
/** How a turn ended: what a worker reports. */
export type TurnReport = wire.TurnReportView;
/** A message that a turn sends. */
export type TurnSend = wire.TurnSendView;
/** An actor that a turn creates. */
export type ActorCreate = wire.ActorCreateView;
/** A watch that a turn sets or removes. */
export type WatchChange = wire.WatchChangeView;
/** What a turn does to an actor: `pause`, `resume`, `purge` or `delete`. */
export type Control = wire.ControlView;
/** Why a turn failed. */
export type TurnFailure = wire.TurnFailureView;
type Completed = Extract<wire.CompleteTurnResponse, { result: "completed" }>;
/** The answer to a completion. */
export type CompleteResult =
  | (Omit<Completed, "version" | "sent"> & { version: Int64; sent: TurnMessage[] })
  | Exclude<wire.CompleteTurnResponse, Completed>;

/** Reads one value of a parsed body; a value that does not fit is a `TypeError`. */
type Read<T> = (value: unknown) => T;
type Fields<T> = { [K in keyof T]-?: Read<T[K]> };

export function expected(what: string): never {
  throw new TypeError(`expected ${what}`);
}

/** Reads a part, and names it in the error. */
export function part<T>(name: string | number, read: Read<T>, value: unknown): T {
  try {
    return read(value);
  } catch (error) {
    throw new TypeError(`${name}: ${error instanceof Error ? error.message : String(error)}`);
  }
}

export function fieldsOf(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value) || value instanceof Float) {
    return expected("an object");
  }
  return value as Record<string, unknown>;
}

/**
 * An object with `fields`. One that is absent is read as `undefined`, and left out when its reader gives that. An
 * unknown one is refused in what a worker sends and in a policy; in an answer it is `ignored`, as a newer node may
 * send more.
 */
export function object<T>(fields: Fields<T>, unknown: "refused" | "ignored" = "refused"): Read<T> {
  return value => {
    const given = fieldsOf(value);
    if (unknown === "refused") {
      for (const name of Object.keys(given)) if (!Object.hasOwn(fields, name)) expected(`no field '${name}'`);
    }
    const read: Partial<T> = {};
    for (const name in fields) {
      const field = part(name, fields[name], given[name]);
      if (field !== undefined) read[name] = field;
    }
    return read as T;
  };
}

/** One of several objects, which the text in its field `tag` tells apart. */
export function tagged<Tag extends string, T extends Record<Tag, string>>(
  tag: Tag,
  variants: { [K in T[Tag]]: Fields<Omit<Extract<T, Record<Tag, K>>, Tag>> },
  unknown?: "ignored",
): Read<T> {
  const kinds = new Map(
    Object.entries<Fields<unknown>>(variants).map(([kind, fields]) => [
      kind,
      object<unknown>({ [tag]: text, ...fields } as Fields<unknown>, unknown),
    ]),
  );
  return value => {
    const read = kinds.get(fieldsOf(value)[tag] as string);
    return read ? (read(value) as T) : expected(`${tag} to be one of ${[...kinds.keys()].join(", ")}`);
  };
}

export const list =
  <T>(read: Read<T>): Read<T[]> =>
  value =>
    Array.isArray(value) ? value.map((item, index) => part(index, read, item)) : expected("an array");
const map =
  <T>(read: Read<T>, name: Read<string> = text): Read<Record<string, T>> =>
  value =>
    Object.fromEntries(Object.entries(fieldsOf(value)).map(([key, item]) => [name(key), part(key, read, item)]));
/** What may be null, but not absent. */
export const nullable =
  <T>(read: Read<T>): Read<T | null> =>
  value =>
    value === null ? null : read(value);
/** What may be absent, or null for the same. */
export const optional =
  <T>(read: Read<T>): Read<T | undefined> =>
  value =>
    value == null ? undefined : read(value);
/** What is `fallback` when absent, and never null. */
export const defaulted =
  <T>(read: Read<T>, fallback: T): Read<T> =>
  value =>
    value === undefined ? fallback : read(value);
const checked =
  <T>(read: Read<T>, fits: (value: T) => boolean, what: string): Read<T> =>
  value => {
    const result = read(value);
    return fits(result) ? result : expected(what);
  };

/** JSON of a user: a state, a payload or a schema. Its floats become plain numbers. */
export function data(value: unknown): unknown {
  return value === undefined ? expected("a value") : plain(value);
}
export function text(value: unknown): string {
  return typeof value === "string" ? value : expected("a text");
}
export function flag(value: unknown): boolean {
  return typeof value === "boolean" ? value : expected("true or false");
}
/** The id of a message. */
export const id = checked(text, value => /[^\p{White_Space}]/u.test(value), "a text that is not blank");
/** The id of a node or a worker, also as a pin. */
export const owner = checked(
  id,
  value => [...value].length <= 200 && !value.includes("\0"),
  "at most 200 characters, no NUL",
);
export const address: Read<string> = value => addressOf(text(value));
function int64(value: unknown): Int64 {
  const whole = typeof value === "bigint" ? BigInt.asIntN(64, value) === value : Number.isSafeInteger(value);
  return whole ? (value as Int64) : expected("an integer of 64 bits");
}
/** An integer that a `number` holds exactly. */
export const integer =
  (least: number, most: number): Read<number> =>
  value =>
    Number.isInteger(value) && (value as number) >= least && (value as number) <= most
      ? (value as number)
      : expected(`an integer from ${least} to ${most}`);
export const uint32 = integer(0, 2 ** 32 - 1);
const INSTANT =
  /^(\d{4}-\d\d-\d\d)[Tt ](?:[01]\d|2[0-3]):[0-5]\d:(?:[0-5]\d|60)(?:\.\d+)?(?:[Zz]|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/;
export const instant = checked(
  text,
  value => {
    const [, date] = INSTANT.exec(value) ?? [];
    const midnight = new Date(`${date}T00:00:00Z`);
    // A day that the month does not have moves the date on.
    return !Number.isNaN(midnight.getTime()) && midnight.toISOString().slice(0, 10) === date;
  },
  "an instant such as 2026-01-01T00:00:00Z",
);
const duration = checked(text, value => nanoseconds(value) >= 0n, "a duration");
const LONGEST_POLICY = 365_000n * 86_400n * 1_000_000_000n;
const policyDuration = checked(
  text,
  value => nanoseconds(value) > 0n && nanoseconds(value) <= LONGEST_POLICY,
  "a duration above 0 and at most 365000 days",
);

const backoff = checked(
  tagged<"kind", wire.Backoff>("kind", {
    exponential: {
      initial: policyDuration,
      factor: defaulted(value => {
        const factor = Number(plain(value));
        return typeof plain(value) === "number" && factor >= 1 ? factor : expected("a number of at least 1");
      }, 2),
      max: policyDuration,
    },
    fixed: { delay: policyDuration },
  }),
  value => value.kind === "fixed" || nanoseconds(`${value.max}`) >= nanoseconds(`${value.initial}`),
  "a max of at least the initial delay",
);
/** A retry policy, as a node reads it. */
export const retryPolicy = object<wire.RetryPolicy>({ maxAttempts: integer(1, 100), backoff });
const keep = tagged<"kind", wire.Keep>("kind", {
  remove: {},
  for: { age: policyDuration },
  last: { count: integer(1, 10_000) },
});
const retention = object<wire.Retention>({ done: optional(keep), failed: optional(keep) });
const cause: Read<TurnFailure["cause"]> = value => {
  switch (value) {
    case "handler":
    case "node":
    case "refused":
    case "timeout":
    case "message":
    case "state":
    case "commit":
    case "claim-limit":
      return value;
    default:
      return expected("the cause of a failure");
  }
};

// ---- requests ----

const oneDelivery = (value: Pick<TurnSend, "deliverAt" | "delay">): boolean =>
  value.deliverAt == null || value.delay == null;

/** A message that a turn sends. */
export const turnSend = checked(
  object<TurnSend>({
    id,
    to: address,
    type: text,
    payload: data,
    deliverAt: optional(instant),
    delay: optional(duration),
    correlationId: optional(text),
    headers: defaulted(map(text), {}),
    retry: optional(retryPolicy),
    retention: optional(retention),
    retryOf: optional(id),
  }),
  oneDelivery,
  "deliverAt or delay, not both",
);
const labels = checked(
  map(checked(text, value => /^[^\p{Cc}]{1,100}$/u.test(value), "1 to 100 characters, none of control"), typeName),
  value => Object.keys(value).length <= 16,
  "at most 16 labels",
);
/** An actor that a turn creates. */
export const actorCreate = object<ActorCreate>({
  address,
  state: data,
  child: flag,
  pinnedTo: optional(owner),
  labels: value => {
    const own = optional(labels)(value);
    return own && Object.keys(own).length > 0 ? own : undefined;
  },
});
/** A watch that a turn sets or removes. */
export const watchChange = checked(
  object<WatchChange>({
    target: value => (value === "*" ? value : text(value).includes("/") ? address(value) : typeName(value)),
    set: flag,
    existing: value => (value === undefined || !flag(value) ? undefined : true),
  }),
  value => !value.existing || (value.set && value.target.includes("/")),
  "existing only to set the watch of one actor",
);

const turnReport = tagged<"kind", TurnReport>("kind", {
  returned: {
    state: tagged<"kind", wire.StateReportView>("kind", { unchanged: {}, set: { value: data }, stop: {} }),
    effects: object<wire.TurnEffectsView>({
      sends: defaulted(list(turnSend), []),
      creates: defaulted(list(actorCreate), []),
      cancels: defaulted(list(id), []),
      watches: defaulted(list(watchChange), []),
      controls: defaulted(
        list(
          object<Control>({
            effect: value =>
              value === "pause" || value === "resume" || value === "purge" || value === "delete"
                ? value
                : expected("pause, resume, purge or delete"),
            actor: address,
          }),
        ),
        [],
      ),
    }),
  },
  failed: { cause, retryable: flag, reason: text, defaultRetry: optional(retryPolicy) },
  cancelled: {},
});

type Held<T> = Omit<T, "epoch"> & { epoch: Int64 };

/** What a worker says about itself, for the node's list of workers. Every field may be left out. */
export type WorkerAbout = wire.WorkerAbout;

const about = object<WorkerAbout>({
  label: optional(text),
  hostname: optional(text),
  runtime: optional(text),
  clientVersion: optional(text),
  appVersion: optional(text),
  concurrency: optional(uint32),
});

/** The bodies of the four requests. */
export const requests = {
  lease: object<wire.LeaseTurnsRequest>({
    owner,
    types: map(text, typeName),
    limit: integer(1, 100),
    about: optional(about),
  }),
  renew: object<Held<wire.RenewTurnRequest>>({ actor: address, epoch: int64 }),
  release: object<Held<wire.ReleaseTurnRequest>>({ actor: address, epoch: int64 }),
  complete: object<Held<wire.CompleteTurnRequest>>({
    actor: address,
    epoch: int64,
    messageId: id,
    report: turnReport,
  }),
};

// ---- answers ----

const message = object<TurnMessage>(
  {
    id,
    to: address,
    from: nullable(address),
    type: text,
    payload: data,
    deliverAt: instant,
    correlationId: nullable(text),
    headers: map(text),
    seq: int64,
    attempt: uint32,
    failures: uint32,
    lostClaims: uint32,
    lastError: nullable(text),
    retry: nullable(retryPolicy),
    causedBy: nullable(id),
    retention: nullable(retention),
    notification: flag,
  },
  "ignored",
);
const lease = object<TurnLease>(
  {
    actor: address,
    epoch: int64,
    message,
    state: data,
    version: int64,
    claimedAt: instant,
    leaseUntil: instant,
    ttl: duration,
  },
  "ignored",
);
const outcome = checked(
  tagged<"kind", wire.TurnOutcomeView>(
    "kind",
    {
      done: {},
      cancelled: {},
      failed: { error: text },
      rescheduled: { error: text, deliverAt: optional(instant), delay: optional(duration) },
    },
    "ignored",
  ),
  value => value.kind !== "rescheduled" || oneDelivery(value),
  "deliverAt or delay, not both",
);

/**
 * A type as it is registered, with its hash; `createOnSend` only when it has a first state. Without its pause, which a
 * worker need not know: the node leases no turn of a paused type.
 */
export type RegisteredType =
  & Required<Omit<wire.TypeView, "createOnSend" | "paused">>
  & Pick<wire.TypeView, "createOnSend">;

const typeView = object<RegisteredType>(
  {
    name: typeName,
    hash: text,
    state: data,
    messages: map(data),
    version: defaulted(uint32, 1),
    baseVersion: defaulted(uint32, 0),
    createOnSend: optional(data),
  },
  "ignored",
);

/** The bodies of the answers that have one. */
export const answers = {
  lease: tagged<"result", LeaseResult>(
    "result",
    {
      leased: { leases: list(lease) },
      contractMismatch: { type: typeName, registered: nullable(text), requested: text },
    },
    "ignored",
  ),
  renew: tagged<"result", RenewResult>(
    "result",
    { renewed: { leaseUntil: instant, ttl: duration, cancelRequested: flag }, leaseLost: {} },
    "ignored",
  ),
  complete: checked(
    tagged<"result", CompleteResult>(
      "result",
      {
        completed: { outcome, cause: nullable(cause), version: int64, sent: list(message), cancelled: list(id) },
        rejected: { failure: object<TurnFailure>({ cause, retryable: flag, reason: text }, "ignored") },
        leaseLost: {},
      },
      "ignored",
    ),
    value => value.result !== "completed" || (value.outcome.kind === "failed") === (value.cause !== null),
    "a cause exactly when the outcome is failed",
  ),
  type: typeView,
  types: object<{ items: RegisteredType[]; replacesContracts: boolean }>(
    { items: list(typeView), replacesContracts: defaulted(flag, false) },
    "ignored",
  ),
};
