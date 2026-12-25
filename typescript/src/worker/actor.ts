import { type ActorRef, addressOf, type Messages, typeName, watchTarget } from "../address.ts";
import { parseJson, writeJson } from "../json.ts";
import {
  type CreateOptions,
  type PayloadAnd,
  type RetryPolicy,
  type SendOptions,
  sendRequest,
  wireRetry,
} from "../send.ts";
import { canonicalJson } from "./canonical.ts";
import {
  type ActorCreate,
  actorCreate,
  type Control,
  id as messageId,
  part,
  retryPolicy,
  type TurnLease,
  type TurnMessage,
  type TurnReport,
  type TurnSend,
  turnSend,
  type WatchChange,
  watchChange,
} from "./leases.ts";
import { mayWatch } from "./notifications.ts";
import type { Contract } from "./source.ts";

/**
 * The JSON Schema of a value, which the node checks at a create and a send over HTTP, with the function that reads the
 * same value in the worker. `t` makes both from one definition.
 */
export interface Codec<T> {
  /** JSON Schema, as JSON. */
  schema: unknown;
  /**
   * Gives the value as `T`, or throws when it is none. A state is saved as the JSON of what this gives, so that must
   * hold all of it: a change inside a `Map`, which is `{}` in JSON, is lost without an error.
   */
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
 * `T` as it is written to a node and read by a client: an integer of 64 bits may be a `number` too, which is what a
 * client reads when a `number` can hold it.
 */
export type Plain<T> = T extends bigint
  ? number | bigint
  : T extends object
    ? { [K in keyof T]: Plain<T[K]> }
    : T;

/** The payloads of `M` by name, as {@link Plain} has them. */
export type PlainMessages<M extends MessageCodecs> = { [Name in keyof M & string]: Plain<PayloadOf<M, Name>> };

/**
 * One turn: what a handler can read and do. What it does is kept back until the handler returned, and then applied as
 * a whole. After an error nothing of it happens.
 *
 * What a call gets is copied at the call. One that cannot be done, such as a send of a value that JSON cannot hold,
 * throws a {@link PermanentFailure} there. Where a call takes an actor, a typed reference has the compiler check the
 * message and the state; `{ type, key }` and an address take any. A reference of a definition, `counter.ref("a")`,
 * checks them at the call too. No node checks what a turn sends and creates: with any other target a value that does not
 * fit shows at the receiver, whose message then fails.
 */
export interface Turn<S, M extends MessageCodecs> {
  /** The address of the actor, `type/key`. */
  readonly actor: string;
  /** The id of the worker that runs the turn. */
  readonly owner: string;
  /** The message with its id, headers, attempt and more. Give its `id` to a service that must do something once. */
  readonly message: Readonly<TurnMessage>;
  /** The store's time when the turn was claimed. It does not move while the handler runs. */
  readonly now: Date;
  /**
   * Aborts when the turn must end now: the grace period of a stop is over, the lease is lost, the time is over or an
   * operator cancelled the message. Pass it on to `fetch` and the like, and call `signal.throwIfAborted()` in a loop.
   */
  readonly signal: AbortSignal;
  /**
   * The state. Change it in place or assign a new one: what it is when the handler returns is saved. One that does not
   * fit then fails the message, without a retry.
   */
  state: S;

  /**
   * Sends a message to an actor, and gives its id. An actor that does not exist at the end fails the turn, unless its
   * type has a first state (`createOnSend`): then the message creates it.
   */
  send<P extends Messages = Messages, Name extends keyof P & string = keyof P & string>(
    to: ActorRef<unknown, P> | string,
    type: Name,
    ...rest: PayloadAnd<SendOptions, P[Name]>
  ): string;
  /** Sends a message to this actor itself, and gives its id. */
  sendSelf<Name extends keyof M & string>(
    type: Name,
    ...rest: PayloadAnd<SendOptions, Plain<PayloadOf<M, Name>>>
  ): string;
  /** Cancels a waiting message of this actor; one that waits no more is left alone. One of this turn is not sent. */
  cancel(id: string): void;

  /** Creates an actor, before the messages of this turn are sent. One that exists stays as it is. */
  create<State>(actor: ActorRef<State> | string, state: NoInfer<State>, options?: CreateOptions): void;
  /** As {@link create}, below this actor: when this one goes, the child goes too. */
  createChild<State>(actor: ActorRef<State> | string, state: NoInfer<State>, options?: CreateOptions): void;
  /** Deletes this actor at the end of the turn, with its messages and all actors below it. */
  stop(): void;

  /**
   * Has this actor told, with a `Failed`, when a message to `target` fails, and with a `Stopped` when it goes away.
   * `target` is an actor; or the start of type names such as `billing`, or `*`, which give a `Failed` only. The messages
   * of this type must have the `notifications`.
   */
  watch(target: ActorRef | string): void;
  /** As {@link watch}, of one actor; if it does not exist at the end of the turn, a `Stopped` says so. */
  watchExisting(actor: ActorRef | string): void;
  /** Ends a watch of this actor. */
  unwatch(target: ActorRef | string): void;

  /** Pauses an actor: messages wait, and no new turn starts. One that does not exist is left alone, as in the next. */
  pause(actor: ActorRef | string): void;
  /** Resumes a paused actor. */
  resume(actor: ActorRef | string): void;
  /** Drops the waiting messages of an actor, before the messages of this turn are sent. */
  purge(actor: ActorRef | string): void;
  /** Deletes another actor and all actors below it, before this turn creates any: so a create after it restarts one. */
  delete(actor: ActorRef | string): void;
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
  /** Settles when work has ended that the handler left behind. */
  rest?: Promise<unknown>;
}

/** An actor type that a {@link Worker} can host. */
export interface ActorDefinition {
  /** The type name. */
  readonly type: string;
  /** What the worker registers. */
  readonly contract: Contract;
  /**
   * Whether a turn is made to run again: a flow's is, as its steps are saved. One that took too long is then tried
   * again even when it returned. And the worker starts no turn of an actor while its code of an earlier one still runs.
   */
  readonly replays?: boolean;
  /** Runs one turn. It never rejects: a failure is in the report. */
  execute(lease: TurnLease, owner: string, signal: AbortSignal, settings?: ExecuteSettings): Promise<HandlerEnd>;
}

/** What a worker tells a turn that it runs. */
export interface ExecuteSettings {
  /** Is told what the report does not say, such as a step of a flow that is tried again. */
  log?: Log;
  /** The time that work has to end after its signal aborted; 5,000 ms by default. */
  cancelTimeoutMs?: number;
  /** The milliseconds that a turn measures its own length by; `performance.now` by default. A test gives a clock that stands still. */
  clock?: () => number;
}

/** Where a worker writes what goes wrong. */
export type Log = (text: string, error?: unknown) => void;

/** An actor type with the types of its state and messages; {@link defineActor} makes it. */
export interface ActorType<S, M extends MessageCodecs> extends ActorDefinition {
  readonly state: Codec<S>;
  readonly messages: M;
  /**
   * The actor of this type with this key, for the calls of a `Cicada` and of a turn. A turn checks what it sends to it
   * and creates it with; a copy such as `{ ...ref }` loses that.
   */
  ref(key: string): ActorRef<Plain<S>, PlainMessages<M>>;
}

/** What a definition knows of the values of its type. */
export interface Codecs {
  readonly state: Codec<unknown>;
  /** The codec of a message, or an error that names the message. */
  message(name: string): Codec<unknown>;
}

/** The definition behind a reference. Beside the reference and not in it: JSON, equality and a client do not see it. */
const definitions = new WeakMap<object, Codecs>();

export function codecsOf(actor: ActorRef | string): Codecs | undefined {
  return typeof actor === "string" ? undefined : definitions.get(actor);
}

/**
 * Defines an actor type. The types of its state and messages come from the codecs.
 *
 * `version` is 1 when absent. Raise it when a schema changes in a way that the handler still reads the old states and
 * messages: the new contract then replaces the registered one.
 *
 * With `createOnSend`, a message to an actor that does not exist creates it with this state; without it, such a message
 * is refused. It is part of the contract: adding, changing or removing it needs a higher `version` too.
 *
 * With `retry`, a message whose sender gave it no retry policy is tried again as this one says when its handler fails;
 * without it, such a message runs once. It is not part of the contract.
 */
export function defineActor<S, M extends MessageCodecs>(definition: {
  type: string;
  version?: number;
  state: Codec<S>;
  createOnSend?: NoInfer<Plain<S>>;
  retry?: RetryPolicy;
  messages: M;
  handle(turn: Turn<S, M>, message: MessageOf<M>): void | Promise<void>;
}): ActorType<S, M> {
  return makeActor(definition);
}

/** What an actor of this package knows of its turn beyond {@link Turn}. */
export interface Host {
  readonly lease: TurnLease;
  readonly log: Log;
  readonly cancelTimeoutMs: number;
  /** The milliseconds of the turn's own clock. */
  readonly clock: () => number;
  /** Holds back the next turn of the actor in this worker until `rest` settles, and not the report of this one. */
  leave(rest: Promise<unknown>): void;
}

/** {@link defineActor} for the actors of this package, which have a base version and see the lease. */
export function makeActor<S, M extends MessageCodecs>(definition: {
  type: string;
  version?: number;
  baseVersion?: number;
  replays?: boolean;
  state: Codec<S>;
  createOnSend?: NoInfer<Plain<S>>;
  retry?: RetryPolicy;
  messages: M;
  handle(turn: Turn<S, M>, message: MessageOf<M>, host: Host): void | Promise<void>;
}): ActorType<S, M> {
  const { version, baseVersion, replays, state, createOnSend, retry, messages, handle } = definition;
  const type = typeName(definition.type);
  const watches = mayWatch(messages);
  const first = createOnSend === undefined ? undefined : copy(createOnSend, "createOnSend");
  if (first === null) throw new TypeError("createOnSend: the state of an actor cannot be null");
  if (first !== undefined) part("createOnSend", given => state.parse(given), copy(first));
  const given = retry && part("retry", retryPolicy, wireRetry(retry));
  // One run is what a node does without a policy.
  const defaultRetry = given && given.maxAttempts > 1 ? given : undefined;

  const codecOf = (name: string): Codec<unknown> => {
    const codec = Object.hasOwn(messages, name) ? messages[name] : undefined;
    if (!codec) throw new Error(`${type} has no message '${name}'`);
    return codec;
  };
  const codecs: Codecs = { state, message: codecOf };

  async function run(
    lease: TurnLease,
    owner: string,
    signal: AbortSignal,
    { log = () => {}, cancelTimeoutMs = 5_000, clock = () => performance.now() }: ExecuteSettings,
  ): Promise<Omit<HandlerEnd, "at">> {
    const failed = (cause: "state" | "message" | "handler" | "refused", error: unknown) => {
      const retryable = cause === "handler";
      const reason = reasonOf(error);
      const policy = retryable && defaultRetry && { defaultRetry };
      const report = { kind: "failed", cause, retryable, reason, ...policy } as const;
      return { report, error, interruption: signal.reason };
    };
    let initial: S;
    let before: string;
    try {
      initial = state.parse(lease.state);
      // Not the text of the lease: a field that this worker does not know is no change, and stays.
      before = textOf(initial);
    } catch (error) {
      return failed("state", error);
    }
    let payload: unknown;
    try {
      payload = codecOf(lease.message.type).parse(lease.message.payload);
    } catch (error) {
      return failed("message", error);
    }

    let rest: Promise<unknown> | undefined;
    const leave = (left: Promise<unknown>) => void (rest = left);
    const effects = new Effects(lease, watches);
    const turn: Turn<S, M> = {
      actor: lease.actor,
      owner,
      message: Object.freeze({ ...lease.message }),
      get now() {
        return new Date(lease.claimedAt);
      },
      signal,
      state: initial,
      send: (to, name, ...rest) => fitting("send", () => effects.send(addressOf(to), name, rest, codecsOf(to))),
      sendSelf: (name, ...rest) => fitting("sendSelf", () => effects.send(lease.actor, name, rest, codecs)),
      cancel: id => fitting("cancel", () => effects.cancel(id)),
      create: (to, value, options) => fitting("create", () => effects.create(to, value, false, options)),
      createChild: (to, value, options) => fitting("createChild", () => effects.create(to, value, true, options)),
      stop: () => void (effects.stopped = true),
      watch: target => fitting("watch", () => effects.watch(watchTarget(target), true)),
      watchExisting: target => fitting("watchExisting", () => effects.watch(addressOf(target), true, true)),
      unwatch: target => fitting("unwatch", () => effects.watch(watchTarget(target), false)),
      pause: target => fitting("pause", () => effects.control("pause", target)),
      resume: target => fitting("resume", () => effects.control("resume", target)),
      purge: target => fitting("purge", () => effects.control("purge", target)),
      delete: target => fitting("delete", () => effects.control("delete", target)),
    };
    try {
      await handle(turn, { type: lease.message.type, payload } as MessageOf<M>, { lease, log, cancelTimeoutMs, clock, leave });
      const after = effects.stopped ? before : fitting("state", () => textOf(state.parse(copy(turn.state))));
      const next = after === before ? ({ kind: "unchanged" } as const) : { kind: "set" as const, value: parseJson(after) };
      return { report: effects.report(next), interruption: signal.reason };
    } catch (error) {
      return { ...failed(error instanceof PermanentFailure ? "refused" : "handler", error), ...(rest && { rest }) };
    }
  }

  return {
    type,
    state,
    messages,
    contract: {
      state: state.schema,
      messages: Object.fromEntries(Object.entries(messages).map(([name, codec]) => [name, codec.schema])),
      ...(version !== undefined && { version }),
      ...(baseVersion !== undefined && { baseVersion }),
      ...(first !== undefined && { createOnSend: first }),
    },
    ref(key) {
      const ref = { type, key };
      definitions.set(ref, codecs);
      return ref;
    },
    ...(replays && { replays }),
    execute: async (lease, owner, signal, settings = {}) => ({
      ...(await run(lease, owner, signal, settings)),
      at: performance.now(),
    }),
  };
}

type StateReport = Extract<TurnReport, { kind: "returned" }>["state"];

/** What the handler of a turn did so far, but for its state. Each call checks what a turn in Rust checks. */
class Effects {
  stopped = false;
  readonly #lease: TurnLease;
  readonly #watches: boolean;
  #sends: TurnSend[] = [];
  #creates: ActorCreate[] = [];
  #cancels: string[] = [];
  #changes: WatchChange[] = [];
  #controls: Control[] = [];

  constructor(lease: TurnLease, watches: boolean) {
    this.#lease = lease;
    this.#watches = watches;
  }

  send(to: string, type: string, rest: unknown[], codecs?: Codecs): string {
    // Left out, the payload is `{}`, as for a client. One that is given as undefined is a mistake.
    const [payload, options = {}] = (rest.length === 0 ? [{}] : rest) as [unknown, SendOptions?];
    const id = options.id ?? crypto.randomUUID();
    const given = copy(payload, "payload");
    // It is sent as it was given; only the receiver drops what it does not know. A copy, as a codec may change its input.
    codecs?.message(type).parse(copy(given));
    this.#sends.push(turnSend(copy({ to, ...sendRequest(id, type, given, options) })));
    return id;
  }

  cancel(id: string): void {
    messageId(id);
    if (id === this.#lease.message.id) throw new Error("a turn cannot cancel its own message");
    const others = this.#sends.filter(send => send.id !== id);
    if (others.length === this.#sends.length && !this.#cancels.includes(id)) this.#cancels.push(id);
    this.#sends = others;
  }

  create(actor: ActorRef | string, state: unknown, child: boolean, options: CreateOptions = {}): void {
    const { labels, pinnedTo } = options;
    const made = actorCreate(copy({ address: addressOf(actor), state, child, labels, pinnedTo }));
    if (made.state === null) throw new Error("the state of an actor cannot be null");
    codecsOf(actor)?.state.parse(copy(made.state));
    const { address, state: _, ...how } = made;
    const same = canonicalJson(writeJson(how));
    for (const { address: other, state: _, ...before } of this.#creates) {
      if (other !== address || canonicalJson(writeJson(before)) === same) continue;
      throw new Error(`this turn creates ${address} already, with another parent, pin or labels`);
    }
    this.#creates.push(made);
  }

  watch(target: string, set: boolean, existing?: boolean): void {
    if (set && !this.#watches) {
      const type = this.#lease.actor.split("/")[0];
      throw new Error(`${type} cannot watch: add \`...notifications\` to its messages, and name no other Failed or Stopped`);
    }
    this.#changes.push(watchChange({ target, set, existing }));
  }

  control(effect: Control["effect"], target: ActorRef | string): void {
    const actor = addressOf(target);
    if (effect === "delete") {
      if (actor === this.#lease.actor) throw new Error("a turn cannot delete its own actor: call stop()");
      if (this.#creates.some(create => create.address === actor)) {
        throw new Error(`this turn creates ${actor} already: to restart an actor, delete it first`);
      }
    }
    // Each effect once; of a pause and a resume the last one stands.
    const replaced = effect === "pause" || effect === "resume" ? ["pause", "resume"] : [effect];
    this.#controls = this.#controls.filter(other => other.actor !== actor || !replaced.includes(other.effect));
    this.#controls.push({ effect, actor });
  }

  /** The report of a handler that returned. It has copies: a call after the end must not get into it. */
  report(state: StateReport): TurnReport {
    return {
      kind: "returned",
      state: this.stopped ? { kind: "stop" } : state,
      effects: {
        sends: [...this.#sends],
        creates: [...this.#creates],
        cancels: [...this.#cancels],
        watches: [...this.#changes],
        controls: [...this.#controls],
      },
    };
  }
}

/** The JSON of `value`, which must have one: JSON has no text for undefined and for a function. */
function textOf(value: unknown, what?: string): string {
  const text: string | undefined = writeJson(value);
  if (text === undefined) throw new TypeError(`${what ? `${what}: ` : ""}expected a value that JSON can hold`);
  return text;
}

/** `value` as it is now, by way of its JSON: what the caller changes in it later is not in the copy. */
export function copy(value: unknown, what?: string): unknown {
  return parseJson(textOf(value, what));
}

/** Does `work` with a value of the handler. One that does not fit will not fit in a retry either. */
function fitting<T>(call: string, work: () => T): T {
  try {
    return work();
  } catch (cause) {
    throw new PermanentFailure(`${call}: ${reasonOf(cause)}`, { cause });
  }
}

/** The text of what was thrown. It never throws: a handler may throw anything, and its turn must still be reported. */
export function reasonOf(error: unknown): string {
  try {
    // Half a surrogate pair would make a report that no node reads.
    return String(error instanceof Error ? error.message || error.name : error).toWellFormed();
  } catch {
    return "an error that has no text";
  }
}
