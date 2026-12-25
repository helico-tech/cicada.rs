// The state and the messages of a run, as the flow engine in Rust writes them (`crates/cicada-actors/src/flow.rs`): either
// engine goes on with a run that the other started.
import type { Codec } from "../worker/actor.ts";
import {
  address,
  data,
  defaulted,
  expected,
  fieldsOf,
  flag,
  id as messageId,
  instant,
  list,
  nullable,
  object,
  optional,
  tagged,
  text,
  uint32,
} from "../worker/leases.ts";
import { messageSchemas, replyToSchema, stateSchema } from "./contract.ts";

/** Where the reply to a request of a flow goes: the run that waits, and the id of the request. */
export interface ReplyTo {
  run: string;
  request: string;
}

/** Where a run sends its end: the flow that asked for it, or an actor. */
export type ReplyRoute = ReplyTo | { actor: string; correlation?: string };

/** A message that is kept to be sent later. */
export interface StoredMessage {
  type: string;
  payload: unknown;
}

/** Where a run is: its own code runs, its cleanup runs, or how it ended. */
export type FlowStatus = "running" | "cancelling" | "done" | "cancelled" | "failed";

/** What a run saved of one step. `at` is the store's time of the turn that saved it, or that closed the wait. */
export type JournalEntry = { id: string; at?: string } & (
  | { kind: "step"; result: unknown }
  | { kind: "stepFailed"; error: string; permanent: boolean }
  | { kind: "sleep"; until: string }
  | {
      kind: "send";
      to: string;
      /** The id of the message. */
      message: string;
      create: "independent" | "child" | null;
      /** Whether the run waits for a reply: then it is a request. */
      reply: boolean;
      onCancel?: StoredMessage;
    }
  | {
      kind: "wait";
      requests: string[];
      mode: "all" | "first";
      until: string | null;
      outcome: "received" | "timedOut" | null;
      received: string[];
    }
  | { kind: "signal"; until: string | null; outcome: "received" | "timedOut" | null; value?: unknown; dropped?: string }
);

/** The state of a run: `GET` it to see how far a run is, or list it with the projection `cicada.flow-runs`. */
export interface FlowState<I = unknown, O = unknown> {
  input: I;
  /** What the main code saved, in order. */
  journal: JournalEntry[];
  status: FlowStatus;
  /** The id of the `Continue` that runs the next turn. */
  armed: string | null;
  /** The replies that came. `retry` marks the failure of a run that is asked for once more. */
  replies: { request: string; value: unknown; retry?: true }[];
  /** What the cleanup saved, in order. */
  cleanup: JournalEntry[];
  /** What a run that is done gave. */
  output?: O;
  /** Why the run failed. */
  failure?: string;
  reply?: ReplyRoute;
  /** Whether the end was sent to `reply`. */
  replied?: true;
  /** Whether the next step may have run before without being saved. */
  rerun?: true;
  /** How often the next step failed, when it has a retry policy of its own. */
  tries?: number;
  /** The signals that no wait took yet. */
  signals?: { name: string; value: unknown }[];
  removesAt?: string;
  endedAt?: string;
  /** Whether it was the main code that failed, and not only the cleanup. */
  mainFailed?: true;
  /** The id of the step where the run failed. A retry goes back to it. */
  failedStep?: string;
  /** How often the run was retried. */
  retries?: number;
}

/** The messages of a run. `Continue` starts it. */
export type FlowMessages = {
  Cancel: Codec<Record<string, never>>;
  Continue: Codec<Record<string, never>>;
  Remove: Codec<Record<string, never>>;
  Reply: Codec<{ request: string; value: unknown }>;
  Retry: Codec<Record<string, never>>;
  Signal: Codec<{ name: string; value: unknown }>;
  Start: Codec<{ reply: ReplyRoute }>;
};

const oneOf =
  <const T extends string>(...values: T[]) =>
  (value: unknown): T =>
    values.includes(value as T) ? (value as T) : expected(`one of ${values.join(", ")}`);
/** What is written only when it is true. */
const mark = (value: unknown): true | undefined => (value !== undefined && flag(value)) || undefined;
/** What is written only when it is not 0. */
const some = (value: unknown): number | undefined => (value === undefined ? undefined : uint32(value) || undefined);
/** What is written as null when there is none. */
const orNull = <T>(read: (value: unknown) => T) => defaulted(nullable(read), null);

const replyTo = object<ReplyTo>({ run: address, request: messageId }, "ignored");
const actorRoute = object<{ actor: string; correlation?: string }>({ actor: address, correlation: optional(text) }, "ignored");
const route = (value: unknown): ReplyRoute => ("run" in fieldsOf(value) ? replyTo(value) : actorRoute(value));

const outcome = orNull(oneOf("received", "timedOut"));
const at = optional(instant);
const entry = tagged<"kind", JournalEntry>(
  "kind",
  {
    step: { id: text, result: data, at },
    stepFailed: { id: text, error: text, permanent: flag, at },
    sleep: { id: text, until: instant, at },
    send: {
      id: text,
      to: address,
      message: messageId,
      create: orNull(oneOf("independent", "child")),
      reply: defaulted(flag, false),
      onCancel: optional(object<StoredMessage>({ type: text, payload: data }, "ignored")),
      at,
    },
    wait: {
      id: text,
      requests: list(messageId),
      mode: oneOf("all", "first"),
      until: orNull(instant),
      outcome,
      received: defaulted(list(messageId), []),
      at,
    },
    signal: { id: text, until: orNull(instant), outcome, value: optional(data), dropped: optional(text), at },
  },
  "ignored",
);

const signals = list(object<{ name: string; value: unknown }>({ name: text, value: data }, "ignored"));
const state = object<FlowState>(
  {
    input: data,
    journal: defaulted(list(entry), []),
    status: defaulted(oneOf("running", "cancelling", "done", "cancelled", "failed"), "running"),
    armed: orNull(messageId),
    replies: defaulted(
      list(object<FlowState["replies"][number]>({ request: messageId, value: data, retry: mark }, "ignored")),
      [],
    ),
    cleanup: defaulted(list(entry), []),
    output: value => value,
    failure: optional(text),
    reply: optional(route),
    replied: mark,
    rerun: mark,
    tries: some,
    signals: value => (value === undefined || signals(value).length === 0 ? undefined : signals(value)),
    removesAt: optional(instant),
    endedAt: optional(instant),
    mainFailed: mark,
    failedStep: optional(text),
    retries: some,
  },
  "ignored",
);

/** The codec of the state of a run. The input is checked and kept as it is: it holds what an older flow may not know. */
export function stateCodec<I, O>(input: Codec<unknown>, output: Codec<unknown>): Codec<FlowState<I, O>> {
  return {
    schema: stateSchema(input.schema, output.schema),
    parse(value) {
      const read = state(value);
      // An input may be what its codec changes, so the codec gets one of its own.
      input.parse(structuredClone(read.input));
      if (read.status === "done") read.output ??= null;
      else delete read.output;
      return read as FlowState<I, O>;
    },
  };
}

const nothing = object<Record<string, never>>({}, "ignored");

/** The codecs of the messages of a run. */
export const flowMessages: FlowMessages = {
  Cancel: { schema: messageSchemas.Cancel, parse: nothing },
  Continue: { schema: messageSchemas.Continue, parse: nothing },
  Remove: { schema: messageSchemas.Remove, parse: nothing },
  Reply: {
    schema: messageSchemas.Reply,
    parse: object<{ request: string; value: unknown }>({ request: messageId, value: data }, "ignored"),
  },
  Retry: { schema: messageSchemas.Retry, parse: nothing },
  Signal: {
    schema: messageSchemas.Signal,
    parse: object<{ name: string; value: unknown }>({ name: text, value: data }, "ignored"),
  },
  Start: { schema: messageSchemas.Start, parse: object<{ reply: ReplyRoute }>({ reply: route }, "ignored") },
};

/** The codec of the address that a request carries: take it into the message of an actor that answers a flow. */
export const replyToCodec: Codec<ReplyTo> = { schema: replyToSchema, parse: replyTo };
