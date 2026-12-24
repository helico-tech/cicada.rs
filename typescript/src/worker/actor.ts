import { type ActorRef, addressOf, typeName } from "../address.ts";
import { parseJson, writeJson } from "../json.ts";
import { type TurnLease, type TurnMessage, type TurnReport, type TurnSend, turnSend } from "./leases.ts";
import type { Contract } from "./source.ts";

/** The JSON Schema of a value, which the node checks, with the function that reads the same value in the worker. */
export interface Codec<T> {
  /** JSON Schema, as JSON. */
  schema: unknown;
  /** Gives the value as `T`, or throws when it is none. */
  parse(input: unknown): T;
}

/** The messages of a type, by name. */
export type MessageCodecs = Record<string, Codec<unknown>>;

/** The payload that the codec of a message gives. */
type PayloadOf<M extends MessageCodecs, Name extends keyof M> = ReturnType<M[Name]["parse"]>;

/** A message as a handler gets it: `type` tells the messages apart, and says what `payload` is. */
export type MessageOf<M extends MessageCodecs> = {
  [Name in keyof M & string]: { type: Name; payload: PayloadOf<M, Name> };
}[keyof M & string];

/**
 * One turn: what a handler can read and do. What it does is kept back until the handler returned, and then applied as
 * a whole. After an error nothing of it happens.
 *
 * A state and a payload are copied at the call. One that does not fit, or that JSON cannot hold, throws a
 * {@link PermanentFailure} there.
 */
export interface Turn<S, M extends MessageCodecs> {
  /** The address of the actor, `type/key`. */
  readonly actor: string;
  /** The id of the worker that runs the turn. */
  readonly owner: string;
  /** The state, as the last {@link setState} of this turn left it. */
  readonly state: S;
  /** The message with its id, headers, attempt and more. Give its `id` to a service that must do something once. */
  readonly message: Readonly<TurnMessage>;
  /**
   * Aborts when the turn must end now: the grace period of a stop is over, the lease is lost, the time is over or an
   * operator cancelled the message. Pass it on to `fetch` and the like, and call `signal.throwIfAborted()` in a loop.
   */
  readonly signal: AbortSignal;
  /** Replaces the state. A change inside `state` itself is not saved. */
  setState(next: S): void;
  /** Deletes the actor at the end of the turn. */
  stop(): void;
  /** Sends a message to an actor, and gives its id. */
  send(to: ActorRef | string, type: string, payload: unknown): string;
  /** Sends a message to this actor itself, and gives its id. */
  sendSelf<Name extends keyof M & string>(type: Name, payload: PayloadOf<M, Name>): string;
}

/** Throw this from a handler when a retry has no use: the message fails at once. */
export class PermanentFailure extends Error {}

/** How a handler ended. */
export interface HandlerEnd {
  /** What the worker reports. */
  report: TurnReport;
  /** What the handler threw. */
  error?: unknown;
  /** When it ended, by `performance.now()`. */
  at: number;
  /** The reason of the turn's signal when that aborted before the handler ended. */
  interruption: unknown;
}

/** An actor type that a {@link Worker} can host; {@link defineActor} makes it. */
export interface ActorDefinition {
  /** The type name. */
  readonly name: string;
  /** What the worker registers. */
  readonly contract: Contract;
  /** Runs one turn. It never rejects: a failure is in the report. */
  execute(lease: TurnLease, owner: string, signal: AbortSignal): Promise<HandlerEnd>;
}

/**
 * Defines an actor type. The types of its state and messages come from the codecs.
 *
 * `version` is 1 when absent. Raise it when a schema changes in a way that the handler still reads the old states and
 * messages: the new contract then replaces the registered one.
 */
export function defineActor<S, M extends MessageCodecs>(definition: {
  name: string;
  version?: number;
  state: Codec<S>;
  messages: M;
  handle(turn: Turn<S, M>, message: MessageOf<M>): void | Promise<void>;
}): ActorDefinition {
  const { version, state, messages, handle } = definition;
  const name = typeName(definition.name);

  const codecOf = (type: string): Codec<unknown> => {
    const codec = Object.hasOwn(messages, type) ? messages[type] : undefined;
    if (!codec) throw new Error(`${name} has no message '${type}'`);
    return codec;
  };

  async function run(lease: TurnLease, owner: string, signal: AbortSignal): Promise<Omit<HandlerEnd, "at">> {
    const failed = (cause: "state" | "message" | "handler" | "refused", error: unknown) => ({
      report: { kind: "failed", cause, retryable: cause === "handler", reason: reasonOf(error) } as const,
      error,
      interruption: signal.reason,
    });
    let current: S;
    try {
      current = state.parse(lease.state);
    } catch (error) {
      return failed("state", error);
    }
    const { type } = lease.message;
    let payload: unknown;
    try {
      payload = codecOf(type).parse(lease.message.payload);
    } catch (error) {
      return failed("message", error);
    }

    const sends: TurnSend[] = [];
    let next: Extract<TurnReport, { kind: "returned" }>["state"] = { kind: "unchanged" };
    const send = (to: string, type: string, payload: unknown): string => {
      const id = crypto.randomUUID();
      sends.push(turnSend(copy({ id, to, type, payload })));
      return id;
    };
    const turn: Turn<S, M> = {
      actor: lease.actor,
      owner,
      message: Object.freeze({ ...lease.message }),
      signal,
      get state() {
        return current;
      },
      setState: value =>
        fitting("setState", () => {
          const read = state.parse(copy(value));
          const saved = copy(read);
          current = read;
          if (next.kind !== "stop") next = { kind: "set", value: saved };
        }),
      stop() {
        next = { kind: "stop" };
      },
      send: (to, type, payload) => fitting("send", () => send(addressOf(to), type, payload)),
      sendSelf: (type, payload) =>
        fitting("sendSelf", () => send(lease.actor, type, codecOf(type).parse(copy(payload)))),
    };
    try {
      await handle(turn, { type, payload } as MessageOf<M>);
    } catch (error) {
      return failed(error instanceof PermanentFailure ? "refused" : "handler", error);
    }
    // A copy of the list: a send after the end must not get into a report that is sent again.
    return { report: { kind: "returned", state: next, effects: { sends: [...sends] } }, interruption: signal.reason };
  }

  return {
    name,
    contract: {
      state: state.schema,
      messages: Object.fromEntries(Object.entries(messages).map(([type, codec]) => [type, codec.schema])),
      ...(version !== undefined && { version }),
    },
    execute: async (lease, owner, signal) => ({ ...(await run(lease, owner, signal)), at: performance.now() }),
  };
}

/** `value` as it is now, by way of its JSON: what the caller changes in it later is not in the copy. */
function copy(value: unknown): unknown {
  // JSON has no text for undefined and for a function.
  const text: string | undefined = writeJson(value);
  if (text === undefined) throw new TypeError("expected a value that JSON can hold");
  return parseJson(text);
}

/** Does `work` with a value of the handler. One that does not fit will not fit in a retry either. */
function fitting<T>(call: string, work: () => T): T {
  try {
    return work();
  } catch (cause) {
    throw new PermanentFailure(`${call}: ${reasonOf(cause)}`, { cause });
  }
}

function reasonOf(error: unknown): string {
  // Half a surrogate pair would make a report that no node reads.
  return (error instanceof Error ? error.message || error.name : String(error)).toWellFormed();
}
